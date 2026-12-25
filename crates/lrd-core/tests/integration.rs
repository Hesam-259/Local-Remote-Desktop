//! Cross-process / loopback integration tests for the LRD core.
//!
//! These tests run a real QUIC/TLS 1.3 host and a real controller over the
//! loopback interface with the synthetic capture backend. They exercise the
//! actual protocol, encryption, authentication, permission enforcement and
//! file transfer code. They do NOT test real screen capture or real input
//! injection (no display server is available in CI).

use lrd_core::auth::{ApprovalRequest, Approver, RateLimiter};
use lrd_core::client::{
    connect, download_file, list_remote_files, send_file, ClientError, ClientEvent, ClientSession,
    ConnectParams, Recording,
};
use lrd_core::config::{unix_now, Config, Paths};
use lrd_core::host::{run_host, BackendChoice, HostOptions};
use lrd_core::log::AuditLog;
use lrd_crypto::{hash_password, pairing_code, Identity};
use lrd_net::discovery::DiscoveryService;
use lrd_proto::{AuthRequest, Codec, ControlMessage, InputEvent, Key, MouseButton, Permissions};
use std::net::{SocketAddr, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::oneshot;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "lrd-it-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn free_udp_port() -> u16 {
    let s = UdpSocket::bind("127.0.0.1:0").unwrap();
    s.local_addr().unwrap().port()
}

struct HostHandle {
    addr: SocketAddr,
    id: String,
    dir: PathBuf,
    live: Arc<std::sync::Mutex<Config>>,
    shutdown: Option<oneshot::Sender<()>>,
    task: Option<tokio::task::JoinHandle<Result<(), String>>>,
}

impl HostHandle {
    #[allow(dead_code)]
    fn paths(&self) -> Paths {
        Paths {
            config_dir: self.dir.clone(),
            data_dir: self.dir.join("data"),
        }
    }
    fn audit(&self) -> AuditLog {
        AuditLog::new(
            self.dir.join("data/security.log"),
            self.dir.join("data/history.jsonl"),
            100,
        )
    }
    async fn stop(mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        if let Some(task) = self.task.take() {
            let _ = tokio::time::timeout(Duration::from_secs(5), task).await;
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

async fn start_host(
    tag: &str,
    configure: impl FnOnce(&mut Config),
    approver: Arc<dyn Approver>,
) -> HostHandle {
    let dir = temp_dir(tag);
    let port = free_udp_port();
    let identity = Identity::generate();
    let id = identity.device_id();
    let mut cfg = Config {
        device_name: format!("Host {tag}"),
        port,
        max_fps: 60,
        max_bitrate_kbps: 20_000,
        jpeg_quality: 70,
        ..Config::default()
    };
    configure(&mut cfg);
    let live = Arc::new(std::sync::Mutex::new(cfg.clone()));
    let paths = Paths {
        config_dir: dir.clone(),
        data_dir: dir.join("data"),
    };
    let audit = Arc::new(AuditLog::new(
        paths.security_log(),
        paths.history_file(),
        100,
    ));
    let (tx, rx) = oneshot::channel();
    let bind: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
    let task = tokio::spawn(run_host(
        HostOptions {
            identity,
            bind,
            cfg,
            paths,
            approver,
            backend: BackendChoice::Synthetic {
                width: 160,
                height: 120,
            },
            audit,
            events: None,
            live_cfg: Some(live.clone()),
        },
        rx,
    ));
    // Wait until the endpoint responds to a UDP probe / short settle time.
    tokio::time::sleep(Duration::from_millis(250)).await;
    HostHandle {
        addr: bind,
        id,
        dir,
        live,
        shutdown: Some(tx),
        task: Some(task),
    }
}

fn client_params<'a>(
    identity: &'a Identity,
    addr: SocketAddr,
    auth: AuthRequest,
    permissions: Permissions,
) -> ConnectParams<'a> {
    ConnectParams {
        identity,
        name: "Test Controller",
        addr,
        expected_device_id: None,
        auth,
        permissions,
        max_fps: 60,
        max_bitrate_kbps: 20_000,
        codecs: vec![Codec::Mjpeg],
        monitor: None,
    }
}

/// Collect frames until `n` frames arrived or timeout.
async fn collect_frames(
    session: &mut ClientSession,
    n: usize,
    timeout: Duration,
) -> Vec<lrd_core::client::DecodedFrame> {
    let deadline = tokio::time::Instant::now() + timeout;
    let mut out = Vec::new();
    while out.len() < n {
        match tokio::time::timeout_at(deadline, session.next_event()).await {
            Ok(Ok(Some(ClientEvent::Frame(f)))) => out.push(f),
            Ok(Ok(Some(ClientEvent::Message(_)))) => continue,
            Ok(Ok(None)) => break,
            Ok(Err(_)) => break,
            Err(_) => break,
        }
    }
    out
}

/// Read the next control message, skipping frames, until timeout.
async fn next_message(session: &mut ClientSession, timeout: Duration) -> Option<ControlMessage> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        match tokio::time::timeout_at(deadline, session.next_event()).await {
            Ok(Ok(Some(ClientEvent::Message(m)))) => return Some(m),
            Ok(Ok(Some(ClientEvent::Frame(_)))) => continue,
            _ => return None,
        }
    }
}

struct CountingApprover {
    calls: Arc<AtomicUsize>,
    allow_first: bool,
}

impl Approver for CountingApprover {
    fn approve(&self, _req: &ApprovalRequest) -> bool {
        let n = self.calls.fetch_add(1, Ordering::SeqCst);
        if self.allow_first {
            n == 0
        } else {
            false
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn approval_session_streams_frames_and_accepts_input() {
    let host = start_host("approval", |_| {}, Arc::new(lrd_core::auth::AllowAll)).await;
    let client_id = Identity::generate();
    let mut session = connect(client_params(
        &client_id,
        host.addr,
        AuthRequest::Approval,
        Permissions::REMOTE_CONTROL
            .union(Permissions::CLIPBOARD)
            .union(Permissions::FILE_TRANSFER)
            .union(Permissions::DISPLAY)
            .union(Permissions::SYSTEM),
    ))
    .await
    .expect("connect");

    assert_eq!(session.server.device_id, host.id);
    assert!(session.permissions.contains(Permissions::REMOTE_CONTROL));
    assert!(session.permissions.contains(Permissions::FILE_TRANSFER));
    assert_eq!(session.server_hello_monitors.len(), 1);
    assert_eq!(session.codec, Codec::Mjpeg);
    assert_eq!(session.monitor.width, 160);

    let frames = collect_frames(&mut session, 3, Duration::from_secs(8)).await;
    assert_eq!(frames.len(), 3, "expected at least 3 streamed frames");
    for f in &frames {
        assert_eq!((f.image.width, f.image.height), (160, 120));
        assert_eq!(f.image.data.len(), 160 * 120 * 4);
        assert!(f.encoded_len > 100);
        assert!(f.header.keyframe);
    }
    assert_ne!(frames[0].header.frame_id, frames[1].header.frame_id);
    assert!(
        frames[0].image.data != frames[1].image.data,
        "frames should differ"
    );

    // Input events are accepted with the granted permissions: no error reply.
    session
        .send_input(InputEvent::MouseMove { x: 10, y: 10 })
        .await
        .unwrap();
    session
        .send_input(InputEvent::MouseButton {
            button: MouseButton::Left,
            pressed: true,
        })
        .await
        .unwrap();
    session
        .send_input(InputEvent::MouseButton {
            button: MouseButton::Left,
            pressed: false,
        })
        .await
        .unwrap();
    session
        .send_input(InputEvent::Key {
            key: Key::A,
            pressed: true,
        })
        .await
        .unwrap();
    session
        .send_input(InputEvent::Key {
            key: Key::A,
            pressed: false,
        })
        .await
        .unwrap();
    session
        .send_input(InputEvent::Text { text: "Hi!".into() })
        .await
        .unwrap();
    session
        .send_input(InputEvent::MouseScroll { dx: 0, dy: 2 })
        .await
        .unwrap();

    // Switching monitors works and reports the new monitor.
    session.select_monitor(0).await.unwrap();
    let msg = next_message(&mut session, Duration::from_secs(5))
        .await
        .expect("monitor switch reply");
    assert!(
        matches!(msg, ControlMessage::SessionStarted { .. }),
        "got {msg:?}"
    );

    // Unknown monitor is rejected.
    session.select_monitor(99).await.unwrap();
    let msg = next_message(&mut session, Duration::from_secs(5))
        .await
        .expect("error reply");
    match msg {
        ControlMessage::Error { code, .. } => assert_eq!(code, "no_such_monitor"),
        other => panic!("expected no_such_monitor error, got {other:?}"),
    }

    // Chat is accepted (no error).
    session.send_chat("hello host").await.unwrap();

    // Remote lock works with SYSTEM permission (synthetic backend: no-op).
    session.lock_remote().await.unwrap();

    // RTT is measurable.
    assert!(session.rtt_ms() >= 0.0);

    session.end_session(None).await.unwrap();
    drop(session);
    tokio::time::sleep(Duration::from_millis(200)).await;

    // Security log and history were written.
    let events = host.audit().read_security();
    assert!(events.iter().any(|e| e.event == "connection_attempt"));
    assert!(events.iter().any(|e| e.event == "auth_success"));
    assert!(events.iter().any(|e| e.event == "remote_lock"));
    let history = host.audit().read_history();
    assert!(history
        .iter()
        .any(|h| h.direction == "incoming" && h.device_id == client_id.device_id()));

    host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn view_only_permissions_are_enforced_by_host() {
    let host = start_host("viewonly", |_| {}, Arc::new(lrd_core::auth::AllowAll)).await;
    let client_id = Identity::generate();
    let mut session = connect(client_params(
        &client_id,
        host.addr,
        AuthRequest::Approval,
        Permissions::VIEW,
    ))
    .await
    .expect("connect");
    assert_eq!(session.permissions, Permissions::VIEW);

    // Input must be refused.
    session
        .send_input(InputEvent::MouseMove { x: 5, y: 5 })
        .await
        .unwrap();
    let msg = next_message(&mut session, Duration::from_secs(5))
        .await
        .expect("permission error");
    match msg {
        ControlMessage::Error { code, .. } => assert_eq!(code, "permission_denied"),
        other => panic!("expected permission_denied, got {other:?}"),
    }

    // Clipboard must be refused.
    session.send(&ControlMessage::ClipboardGet).await.unwrap();
    let msg = next_message(&mut session, Duration::from_secs(5))
        .await
        .expect("clipboard error");
    match msg {
        ControlMessage::Error { code, .. } => assert_eq!(code, "permission_denied"),
        other => panic!("expected permission_denied, got {other:?}"),
    }

    // File transfer must be refused.
    session
        .send(&ControlMessage::FileOffer {
            transfer_id: 1,
            name: "x.txt".into(),
            size: 1,
            offset: 0,
            sha256: "0".repeat(64),
        })
        .await
        .unwrap();
    let msg = next_message(&mut session, Duration::from_secs(5))
        .await
        .expect("file reject");
    match msg {
        ControlMessage::FileReject { reason, .. } => assert_eq!(reason, "permission_denied"),
        other => panic!("expected FileReject, got {other:?}"),
    }

    // Remote lock must be refused.
    session.lock_remote().await.unwrap();
    let msg = next_message(&mut session, Duration::from_secs(5))
        .await
        .expect("lock error");
    match msg {
        ControlMessage::Error { code, .. } => assert_eq!(code, "permission_denied"),
        other => panic!("expected permission_denied, got {other:?}"),
    }

    session.end_session(None).await.unwrap();
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn approval_rejection_fails_authentication() {
    let host = start_host("reject", |_| {}, Arc::new(lrd_core::auth::DenyAll)).await;
    let client_id = Identity::generate();
    let err = connect(client_params(
        &client_id,
        host.addr,
        AuthRequest::Approval,
        Permissions::VIEW,
    ))
    .await
    .err()
    .expect("connection must be rejected");
    let text = err.to_string();
    assert!(text.contains("rejected"), "unexpected error: {text}");
    let events = host.audit().read_security();
    assert!(events.iter().any(|e| e.event == "rejected"
        || (e.event == "auth_failure" && e.detail.as_deref() == Some("rejected"))));
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn password_auth_and_rate_limiting() {
    let pw_hash = hash_password("correct-horse-9").unwrap();
    let host = start_host(
        "password",
        move |cfg| {
            cfg.password_hash = Some(pw_hash);
            cfg.unattended = true;
            cfg.unattended_require_trusted = false;
            cfg.default_permissions = Permissions::REMOTE_CONTROL;
        },
        Arc::new(lrd_core::auth::DenyAll),
    )
    .await;
    let client_id = Identity::generate();

    // Correct password grants access without a prompt (unattended).
    let session = connect(client_params(
        &client_id,
        host.addr,
        AuthRequest::Password {
            password: "correct-horse-9".into(),
        },
        Permissions::REMOTE_CONTROL,
    ))
    .await
    .expect("password auth should succeed");
    assert_eq!(session.permissions, Permissions::REMOTE_CONTROL);
    drop(session);

    // Wrong password is rejected.
    let err = connect(client_params(
        &client_id,
        host.addr,
        AuthRequest::Password {
            password: "wrong".into(),
        },
        Permissions::VIEW,
    ))
    .await
    .err()
    .expect("wrong password must fail");
    assert!(err.to_string().contains("invalid password"), "{err}");

    // After MAX_FAILURES failures the address is locked out, even with the
    // right password.
    for _ in 0..4 {
        let _ = connect(client_params(
            &client_id,
            host.addr,
            AuthRequest::Password {
                password: "wrong".into(),
            },
            Permissions::VIEW,
        ))
        .await;
    }
    let err = connect(client_params(
        &client_id,
        host.addr,
        AuthRequest::Password {
            password: "correct-horse-9".into(),
        },
        Permissions::VIEW,
    ))
    .await
    .err()
    .expect("locked out");
    assert!(err.to_string().contains("too many"), "{err}");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pairing_flow_and_trusted_reconnect() {
    let calls = Arc::new(AtomicUsize::new(0));
    let approver = Arc::new(CountingApprover {
        calls: calls.clone(),
        allow_first: true,
    });
    let host = start_host(
        "pairing",
        |cfg| {
            cfg.trusted_permissions = Permissions::REMOTE_CONTROL;
            cfg.default_permissions = Permissions::VIEW;
        },
        approver,
    )
    .await;
    let client_id = Identity::generate();
    let code = pairing_code(&host.id, &client_id.device_id());

    // Wrong pairing code fails and does not consume the prompt.
    let err = connect(client_params(
        &client_id,
        host.addr,
        AuthRequest::Pair {
            code: Some("000001".into()),
        },
        Permissions::REMOTE_CONTROL,
    ))
    .await
    .err()
    .expect("wrong pairing code must fail");
    if code != "000001" {
        assert!(err.to_string().contains("does not match"), "{err}");
    }

    // Correct code pairs the device.
    if code != "000001" {
        let session = connect(client_params(
            &client_id,
            host.addr,
            AuthRequest::Pair { code: Some(code) },
            Permissions::REMOTE_CONTROL,
        ))
        .await
        .expect("pairing should succeed");
        assert!(session.paired);
        assert_eq!(session.permissions, Permissions::REMOTE_CONTROL);
        drop(session);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // Second connection as a trusted device: no approval prompt is shown
        // (the approver denies everything after the first call, yet the
        // connection succeeds with the trusted permission profile).
        let session = connect(client_params(
            &client_id,
            host.addr,
            AuthRequest::Approval,
            Permissions::REMOTE_CONTROL.union(Permissions::CLIPBOARD),
        ))
        .await
        .expect("trusted device should connect without a prompt");
        assert!(!session.paired);
        assert_eq!(session.permissions, Permissions::REMOTE_CONTROL);
        drop(session);
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "approver must not be asked again"
        );
    }
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pre_trusted_device_skips_approval_and_blocked_device_is_denied() {
    let client_id = Identity::generate();
    let trusted_id = client_id.device_id();
    let host = start_host(
        "trusted",
        move |cfg| {
            cfg.trust(
                &trusted_id,
                "Test Controller",
                Permissions::REMOTE_CONTROL,
                unix_now(),
            );
        },
        Arc::new(lrd_core::auth::DenyAll),
    )
    .await;
    let session = connect(client_params(
        &client_id,
        host.addr,
        AuthRequest::Approval,
        Permissions::REMOTE_CONTROL,
    ))
    .await
    .expect("trusted device connects without prompt");
    assert_eq!(session.permissions, Permissions::REMOTE_CONTROL);
    drop(session);
    host.stop().await;

    let blocked_id = client_id.device_id();
    let host2 = start_host(
        "blocked",
        move |cfg| {
            cfg.block(&blocked_id, "Blocked", unix_now());
        },
        Arc::new(lrd_core::auth::AllowAll),
    )
    .await;
    let err = connect(client_params(
        &client_id,
        host2.addr,
        AuthRequest::Approval,
        Permissions::VIEW,
    ))
    .await
    .err()
    .expect("blocked device must be denied");
    assert!(err.to_string().contains("blocked"), "{err}");
    host2.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn clipboard_and_file_transfer() {
    let recv_dir = temp_dir("recv");
    let recv_dir_clone = recv_dir.clone();
    let host = start_host(
        "files",
        move |cfg| {
            cfg.receive_dir = Some(recv_dir_clone.to_string_lossy().to_string());
        },
        Arc::new(lrd_core::auth::AllowAll),
    )
    .await;
    let client_id = Identity::generate();
    let mut session = connect(client_params(
        &client_id,
        host.addr,
        AuthRequest::Approval,
        Permissions::REMOTE_CONTROL
            .union(Permissions::CLIPBOARD)
            .union(Permissions::FILE_TRANSFER),
    ))
    .await
    .expect("connect");

    // Clipboard: initially empty.
    assert_eq!(session.get_clipboard().await.unwrap(), None);
    // Set Persian + English multiline text; read it back.
    let text = "سلام دنیا\nHello world\nline 3";
    session.set_clipboard(text).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        session.get_clipboard().await.unwrap().as_deref(),
        Some(text)
    );

    // File transfer.
    let local_dir = temp_dir("local");
    let local_file = local_dir.join("report.txt");
    let content = b"the quick brown fox jumps over the lazy dog\n".repeat(100);
    std::fs::write(&local_file, &content).unwrap();
    let name = send_file(&mut session, &local_file)
        .await
        .expect("send_file");
    assert_eq!(name, "report.txt");
    let received = recv_dir.join("report.txt");
    assert_eq!(std::fs::read(&received).unwrap(), content);

    // Sending a file with the same name must not overwrite: a new name is used.
    let name2 = send_file(&mut session, &local_file)
        .await
        .expect("second send_file");
    assert_eq!(name2, "report.txt");
    assert!(
        recv_dir.join("report (1).txt").exists(),
        "second copy must get a new name"
    );
    assert_eq!(
        std::fs::read(recv_dir.join("report (1).txt")).unwrap(),
        content
    );

    // Path traversal attempts are rejected by the host.
    session
        .send(&ControlMessage::FileOffer {
            transfer_id: 777,
            name: "../escape.sh".into(),
            size: 4,
            offset: 0,
            sha256: "0".repeat(64),
        })
        .await
        .unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let mut rejected = false;
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout_at(deadline, session.next_event()).await {
            Ok(Ok(Some(ClientEvent::Message(ControlMessage::FileReject {
                transfer_id: 777,
                ..
            })))) => {
                rejected = true;
                break;
            }
            Ok(Ok(Some(_))) => continue,
            _ => break,
        }
    }
    assert!(rejected, "path traversal file offer must be rejected");
    assert!(!host.dir.join("escape.sh").exists());

    session.end_session(None).await.unwrap();
    host.stop().await;
    let _ = std::fs::remove_dir_all(&recv_dir);
    let _ = std::fs::remove_dir_all(&local_dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pinned_identity_mismatch_is_rejected() {
    let host = start_host("pin", |_| {}, Arc::new(lrd_core::auth::AllowAll)).await;
    let client_id = Identity::generate();

    // Correct pin works.
    let mut params = client_params(
        &client_id,
        host.addr,
        AuthRequest::Approval,
        Permissions::VIEW,
    );
    params.expected_device_id = Some(host.id.clone());
    let session = connect(params).await.expect("pinned identity should match");
    assert_eq!(session.server.device_id, host.id);
    drop(session);

    // Wrong pin fails during the TLS handshake.
    let mut params = client_params(
        &client_id,
        host.addr,
        AuthRequest::Approval,
        Permissions::VIEW,
    );
    params.expected_device_id = Some("0".repeat(64));
    let err = connect(params).await.err().expect("wrong pin must fail");
    let text = err.to_string();
    assert!(
        text.contains("mismatch") || text.contains("identity") || text.contains("connect"),
        "{text}"
    );
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn spoofed_device_identity_in_hello_is_rejected() {
    use lrd_net::Endpoint;
    let host = start_host("spoof", |_| {}, Arc::new(lrd_core::auth::AllowAll)).await;
    let client_id = Identity::generate();
    let ep = Endpoint::client(&client_id, "0.0.0.0:0".parse().unwrap()).unwrap();
    let (conn, _real_id) = ep.connect(host.addr, None).await.unwrap();
    let channel = lrd_net::SessionChannel::open(conn.clone()).await.unwrap();
    let lrd_net::SessionChannel {
        mut send, mut recv, ..
    } = channel;
    let fake = lrd_proto::PeerInfo {
        device_id: "f".repeat(64),
        name: "Spoof".into(),
        app_version: "0".into(),
        protocol_version: lrd_proto::PROTOCOL_VERSION,
    };
    lrd_net::transport::send_msg(
        &mut send,
        &ControlMessage::Hello {
            peer: fake,
            request: lrd_proto::SessionRequest {
                permissions: Permissions::VIEW,
                monitor: None,
                codecs: vec![Codec::Mjpeg],
                max_fps: 30,
                max_bitrate_kbps: 1000,
                monitor_resolution: None,
            },
            auth: AuthRequest::Approval,
        },
    )
    .await
    .unwrap();
    let mut buf = vec![0u8; 4096];
    let n = recv.read(&mut buf).await.unwrap().unwrap_or(0);
    let msg = ControlMessage::decode(buf[..n].trim_ascii_end()).expect("error message");
    match msg {
        ControlMessage::Error { code, .. } => assert_eq!(code, "identity_mismatch"),
        other => panic!("expected identity_mismatch, got {other:?}"),
    }
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recording_captures_jpeg_frames() {
    let host = start_host("record", |_| {}, Arc::new(lrd_core::auth::AllowAll)).await;
    let client_id = Identity::generate();
    let mut session = connect(client_params(
        &client_id,
        host.addr,
        AuthRequest::Approval,
        Permissions::VIEW,
    ))
    .await
    .expect("connect");
    session.keep_encoded = true;
    let dir = temp_dir("recording");
    let path = dir.join("session.mjpeg");
    let mut rec = Recording::create(&path).unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    let mut written = 0;
    while written < 3 && tokio::time::Instant::now() < deadline {
        if let Ok(Ok(Some(ClientEvent::Frame(f)))) =
            tokio::time::timeout_at(deadline, session.next_event()).await
        {
            let jpeg = f.encoded.expect("encoded payload kept");
            rec.write_jpeg(&jpeg).unwrap();
            written += 1;
        }
    }
    assert!(written >= 3);
    let final_path = rec.finish().unwrap();
    let data = std::fs::read(&final_path).unwrap();
    assert_eq!(&data[..2], &[0xff, 0xd8]);
    // Count JPEG SOI markers.
    let soi = data.windows(2).filter(|w| *w == [0xff, 0xd8]).count();
    assert!(soi >= 3, "expected at least 3 JPEG images, found {soi}");
    session.end_session(None).await.unwrap();
    host.stop().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn remote_file_list_and_download_from_share_folder() {
    let share = temp_dir("share-src");
    let outside = temp_dir("share-outside");
    std::fs::write(share.join("notes.txt"), b"hello from the host share").unwrap();
    std::fs::write(share.join("داده.bin"), vec![7u8; 10_000]).unwrap();
    std::fs::write(outside.join("secret.txt"), b"must not leak").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.join("secret.txt"), share.join("link.txt")).unwrap();
    let share_for_host = share.clone();
    let host = start_host(
        "share",
        move |cfg| {
            cfg.share_dir = Some(share_for_host.display().to_string());
        },
        Arc::new(lrd_core::auth::AllowAll),
    )
    .await;
    let client_id = Identity::generate();
    let mut session = connect(client_params(
        &client_id,
        host.addr,
        AuthRequest::Approval,
        Permissions::REMOTE_CONTROL.union(Permissions::FILE_TRANSFER),
    ))
    .await
    .expect("connect");

    let entries = list_remote_files(&mut session).await.expect("list");
    let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
    assert!(names.contains(&"notes.txt"), "entries={names:?}");
    assert!(names.contains(&"داده.bin"));
    #[cfg(unix)]
    assert!(!names.contains(&"link.txt"), "symlinks must not be listed");
    let notes = entries.iter().find(|e| e.name == "notes.txt").unwrap();
    assert_eq!(notes.size, 25);

    let dest = temp_dir("downloads");
    let progress_calls = std::sync::atomic::AtomicU32::new(0);
    let mut progress = |written: u64, total: u64| {
        assert!(written <= total);
        progress_calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    };
    let path = download_file(&mut session, "داده.bin", &dest, &mut progress)
        .await
        .expect("download");
    assert_eq!(std::fs::read(&path).unwrap(), vec![7u8; 10_000]);
    let after_first = progress_calls.load(std::sync::atomic::Ordering::Relaxed);
    assert!(after_first >= 2, "progress callback must report progress");

    // A second download never overwrites the first.
    let path2 = download_file(&mut session, "داده.bin", &dest, &mut progress)
        .await
        .expect("second download");
    assert_ne!(path, path2);
    assert_eq!(std::fs::read(&path2).unwrap().len(), 10_000);

    // Traversal and symlink escapes are rejected by the host.
    assert!(
        download_file(&mut session, "../outside.txt", &dest, &mut progress)
            .await
            .is_err()
    );
    #[cfg(unix)]
    assert!(
        download_file(&mut session, "link.txt", &dest, &mut progress)
            .await
            .is_err()
    );
    assert!(!dest.join("secret.txt").exists());
    assert!(progress_calls.load(std::sync::atomic::Ordering::Relaxed) >= after_first);

    session.end_session(None).await.unwrap();
    host.stop().await;
    let _ = std::fs::remove_dir_all(&share);
    let _ = std::fs::remove_dir_all(&outside);
    let _ = std::fs::remove_dir_all(&dest);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn file_listing_requires_file_transfer_permission() {
    let host = start_host("share-perm", |_| {}, Arc::new(lrd_core::auth::AllowAll)).await;
    let client_id = Identity::generate();
    let mut session = connect(client_params(
        &client_id,
        host.addr,
        AuthRequest::Approval,
        Permissions::VIEW,
    ))
    .await
    .expect("connect");
    assert!(list_remote_files(&mut session).await.is_err());
    let dest = temp_dir("downloads-denied");
    let mut progress = |_: u64, _: u64| {};
    assert!(download_file(&mut session, "x.txt", &dest, &mut progress)
        .await
        .is_err());
    session.end_session(None).await.unwrap();
    host.stop().await;
    let _ = std::fs::remove_dir_all(&dest);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn discovery_finds_running_service() {
    let service_id = Identity::generate();
    let own_id = Identity::generate();
    let registry = Arc::new(lrd_net::discovery::PeerRegistry::new());
    let service = DiscoveryService::new(
        service_id.clone(),
        "Discovery Host".into(),
        47821,
        vec![Codec::Mjpeg],
        false,
        registry,
    );
    let task = tokio::spawn(service.run());
    tokio::time::sleep(Duration::from_millis(200)).await;
    let peers = lrd_net::discovery::discover(&own_id, Duration::from_millis(1500))
        .await
        .expect("discover");
    task.abort();
    let found = peers.iter().find(|p| p.device_id == service_id.device_id());
    assert!(
        found.is_some(),
        "service was not discovered; peers={peers:?}"
    );
    let found = found.unwrap();
    assert_eq!(found.name, "Discovery Host");
    assert_eq!(found.port, 47821);
    assert_eq!(found.codecs, vec![Codec::Mjpeg]);
    // Discovery must not report this device itself.
    assert!(peers.iter().all(|p| p.device_id != own_id.device_id()));
}

/// A malicious or broken host that sends an unbounded control line must not
/// grow controller memory; the handshake must fail with a protocol error.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn oversized_server_control_line_is_rejected() {
    use lrd_net::Endpoint;
    let server_id = Identity::generate();
    let server_ep = Endpoint::server(&server_id, "127.0.0.1:0".parse().unwrap()).unwrap();
    let addr = server_ep.local_addr().unwrap();
    tokio::spawn(async move {
        if let Some(incoming) = server_ep.endpoint.accept().await {
            if let Ok(conn) = incoming.await {
                if let Ok((mut send, mut recv)) = conn.accept_bi().await {
                    let mut buf = [0u8; 4096];
                    let _ = recv.read(&mut buf).await;
                    let big = vec![b' '; lrd_proto::MAX_CONTROL_LINE + 16 * 1024];
                    let _ = send.write_all(&big).await;
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    conn.close(0u32.into(), b"test");
                }
            }
        }
    });
    let client_id = Identity::generate();
    let params = client_params(&client_id, addr, AuthRequest::Approval, Permissions::VIEW);
    let err = connect(params)
        .await
        .err()
        .expect("oversized server control line must fail");
    assert!(
        matches!(err, ClientError::Protocol(ref m) if m.contains("too large")),
        "unexpected error: {err}"
    );
}

/// Only one file transfer may run at a time per session. A second offer while
/// the first stream is still pending must be rejected, so unidirectional
/// streams can never be paired with the wrong file.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_file_offers_are_serialized() {
    let host = start_host("fileserial", |_| {}, Arc::new(lrd_core::auth::AllowAll)).await;
    let controller = Identity::generate();
    let mut session = connect(client_params(
        &controller,
        host.addr,
        AuthRequest::Approval,
        Permissions::REMOTE_CONTROL.union(Permissions::FILE_TRANSFER),
    ))
    .await
    .expect("connect");
    let sha = "0".repeat(64);
    session
        .send(&ControlMessage::FileOffer {
            transfer_id: 1,
            name: "one.bin".into(),
            size: 3,
            offset: 0,
            sha256: sha.clone(),
        })
        .await
        .unwrap();
    let mut accepted = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        if let Ok(Ok(Some(ClientEvent::Message(ControlMessage::FileAccept {
            transfer_id: 1,
            ..
        })))) = tokio::time::timeout_at(deadline, session.next_event()).await
        {
            accepted = true;
            break;
        }
    }
    assert!(accepted, "first file offer should be accepted");

    session
        .send(&ControlMessage::FileOffer {
            transfer_id: 2,
            name: "two.bin".into(),
            size: 3,
            offset: 0,
            sha256: sha,
        })
        .await
        .unwrap();
    let mut rejected_reason = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout_at(deadline, session.next_event()).await {
            Ok(Ok(Some(ClientEvent::Message(ControlMessage::FileReject {
                transfer_id: 2,
                reason,
            })))) => {
                rejected_reason = Some(reason);
                break;
            }
            Ok(Ok(Some(_))) => continue,
            _ => break,
        }
    }
    assert_eq!(rejected_reason.as_deref(), Some("transfer_in_progress"));
    session.end_session(None).await.unwrap();
    drop(session);
    host.stop().await;
}

#[test]
fn rate_limiter_unit() {
    let rl = RateLimiter::new();
    let ip = "10.0.0.1".parse().unwrap();
    for _ in 0..5 {
        rl.record_failure(ip);
    }
    assert!(rl.check(ip).is_err());
}

/// Blocking a device in the live configuration must end its active session.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn blocking_device_ends_active_session() {
    let host = start_host("blocklive", |_| {}, Arc::new(lrd_core::auth::AllowAll)).await;
    let controller = Identity::generate();
    let cid = controller.device_id();
    let mut session = connect(client_params(
        &controller,
        host.addr,
        AuthRequest::Approval,
        Permissions::REMOTE_CONTROL,
    ))
    .await
    .expect("connect");

    // Let the session get going, then block the controller device.
    let _ = collect_frames(&mut session, 1, Duration::from_secs(5)).await;
    {
        let mut cfg = host.live.lock().unwrap();
        cfg.block(&cid, "Test Controller", unix_now());
    }

    // The host policy check runs every 600 ms; the session must end soon.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let mut ended = false;
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout_at(deadline, session.next_event()).await {
            Ok(Ok(Some(ClientEvent::Message(ControlMessage::SessionEnded { reason, .. })))) => {
                assert_eq!(reason, "blocked by host");
                ended = true;
                break;
            }
            Ok(Ok(Some(_))) => continue,
            Ok(Ok(None)) | Ok(Err(_)) => {
                ended = true;
                break;
            }
            Err(_) => break,
        }
    }
    assert!(
        ended,
        "active session was not ended after the device was blocked"
    );
    host.stop().await;
}
