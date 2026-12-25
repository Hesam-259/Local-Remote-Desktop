//! Hardening regression tests for the host engine.
//!
//! These tests use the real QUIC transport with an injected test platform
//! (custom monitors, injected input recorder, injected resolution callback).
//! They do not touch a real display server or real input devices.

use lrd_core::auth::{AllowAll, ApprovalRequest, Approver};
use lrd_core::client::{connect, upload_file_stream, ClientEvent, ClientSession, ConnectParams};
use lrd_core::config::Config;
use lrd_core::host::{run_host, BackendChoice, HostOptions};
use lrd_core::log::AuditLog;
use lrd_crypto::Identity;
use lrd_platform::{Capture, DisplayServer, Input, Platform, PlatformError};
use lrd_proto::{
    AuthRequest, Codec, ControlMessage, InputEvent, Key, MonitorInfo, MouseButton, Permissions,
    RawFrame,
};
use std::collections::HashSet;
use std::net::{SocketAddr, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::oneshot;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "lrd-hard-{tag}-{}-{}",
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
    live: Arc<Mutex<Config>>,
    dir: PathBuf,
    shutdown: Option<oneshot::Sender<()>>,
    task: Option<tokio::task::JoinHandle<Result<(), String>>>,
}

impl HostHandle {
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

async fn start_custom(
    tag: &str,
    configure: impl FnOnce(&mut Config),
    approver: Arc<dyn Approver>,
    make_platform: impl Fn() -> Result<Platform, PlatformError> + Send + Sync + 'static,
) -> HostHandle {
    let dir = temp_dir(tag);
    let port = free_udp_port();
    let identity = Identity::generate();
    let mut cfg = Config {
        device_name: format!("Host {tag}"),
        port,
        max_fps: 60,
        max_bitrate_kbps: 20_000,
        jpeg_quality: 70,
        ..Config::default()
    };
    configure(&mut cfg);
    let live = Arc::new(Mutex::new(cfg.clone()));
    let paths = lrd_core::config::Paths {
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
    let factory = Arc::new(make_platform);
    let task = tokio::spawn(run_host(
        HostOptions {
            identity,
            bind,
            cfg,
            paths,
            approver,
            backend: BackendChoice::Factory(factory),
            audit,
            events: None,
            live_cfg: Some(live.clone()),
        },
        rx,
    ));
    tokio::time::sleep(Duration::from_millis(250)).await;
    HostHandle {
        addr: bind,
        live,
        dir,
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
        name: "Hardening Controller",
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

async fn next_frame(
    session: &mut ClientSession,
    timeout: Duration,
) -> Option<lrd_core::client::DecodedFrame> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        match tokio::time::timeout_at(deadline, session.next_event()).await {
            Ok(Ok(Some(ClientEvent::Frame(f)))) => return Some(f),
            Ok(Ok(Some(ClientEvent::Message(_)))) => continue,
            _ => return None,
        }
    }
}

/// Capture with two monitors whose size can change through a shared cell.
struct TwoMonitorCapture {
    dims: Arc<Mutex<(u32, u32)>>,
    tick: u32,
}

impl Capture for TwoMonitorCapture {
    fn backend_name(&self) -> &'static str {
        "test-two-monitor"
    }

    fn monitors(&self) -> Result<Vec<MonitorInfo>, PlatformError> {
        let (w, h) = *self.dims.lock().unwrap();
        Ok(vec![
            MonitorInfo {
                id: 0,
                name: "Primary".into(),
                x: 0,
                y: 0,
                width: w,
                height: h,
                primary: true,
                scale: 1.0,
            },
            MonitorInfo {
                id: 1,
                name: "Secondary".into(),
                x: -320,
                y: 100,
                width: 320,
                height: 200,
                primary: false,
                scale: 1.0,
            },
        ])
    }

    fn capture(&mut self, monitor_id: u32) -> Result<RawFrame, PlatformError> {
        let mons = self.monitors()?;
        let m = mons
            .into_iter()
            .find(|m| m.id == monitor_id)
            .ok_or(PlatformError::NoSuchMonitor(monitor_id))?;
        self.tick = self.tick.wrapping_add(1);
        let (w, h) = (m.width, m.height);
        let mut data = vec![0u8; (w * h * 4) as usize];
        let bar = (self.tick * 5) % w.max(1);
        for y in 0..h {
            for x in 0..w {
                let o = ((y * w + x) * 4) as usize;
                let moving = x >= bar && x < bar + 8;
                data[o] = if moving { 255 } else { (x % 256) as u8 };
                data[o + 1] = if moving { 255 } else { (y % 256) as u8 };
                data[o + 2] = 10;
                data[o + 3] = 255;
            }
        }
        Ok(RawFrame::new(w, h, data))
    }
}

/// Input recorder with optional failures.
struct RecordingInput {
    log: Arc<Mutex<Vec<String>>>,
    held: HashSet<String>,
    release_calls: Arc<AtomicUsize>,
    fail_move: bool,
    text_unsupported: bool,
}

impl Input for RecordingInput {
    fn mouse_move(&mut self, monitor: &MonitorInfo, x: i32, y: i32) -> Result<(), PlatformError> {
        if self.fail_move {
            return Err(PlatformError::Other("simulated move failure".into()));
        }
        self.log
            .lock()
            .unwrap()
            .push(format!("move mon={} {x} {y}", monitor.id));
        Ok(())
    }

    fn mouse_button(&mut self, button: MouseButton, pressed: bool) -> Result<(), PlatformError> {
        let k = format!("{button:?}");
        if pressed {
            self.held.insert(k.clone());
        } else {
            self.held.remove(&k);
        }
        self.log
            .lock()
            .unwrap()
            .push(format!("button {k} {pressed}"));
        Ok(())
    }

    fn scroll(&mut self, dx: i32, dy: i32) -> Result<(), PlatformError> {
        self.log.lock().unwrap().push(format!("scroll {dx} {dy}"));
        Ok(())
    }

    fn key(&mut self, key: Key, pressed: bool) -> Result<(), PlatformError> {
        let k = format!("{key:?}");
        if pressed {
            self.held.insert(k.clone());
        } else {
            self.held.remove(&k);
        }
        self.log.lock().unwrap().push(format!("key {k} {pressed}"));
        Ok(())
    }

    fn text(&mut self, text: &str) -> Result<(), PlatformError> {
        if self.text_unsupported {
            return Err(PlatformError::Unsupported(
                "no direct text injection".into(),
            ));
        }
        self.log.lock().unwrap().push(format!("text {text}"));
        Ok(())
    }

    fn release_all(&mut self) -> Result<(), PlatformError> {
        self.release_calls.fetch_add(1, Ordering::SeqCst);
        let keys: Vec<String> = self.held.drain().collect();
        let buttons: Vec<String> = self.held.drain().collect();
        for k in keys {
            self.log.lock().unwrap().push(format!("key {k} false"));
        }
        for b in buttons {
            self.log.lock().unwrap().push(format!("button {b} false"));
        }
        Ok(())
    }
}

fn synthetic_factory() -> impl Fn() -> Result<Platform, PlatformError> + Send + Sync + 'static {
    || Ok(lrd_platform::synthetic::platform(160, 120))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn monitor_selection_maps_input_and_rejects_unknown_monitor() {
    let log: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let dims = Arc::new(Mutex::new((160u32, 120u32)));
    let log2 = log.clone();
    let dims2 = dims.clone();
    let host = start_custom(
        "monitors",
        |_| {},
        Arc::new(AllowAll),
        move || {
            Ok(Platform {
                display_server: DisplayServer::None,
                capture: Box::new(TwoMonitorCapture {
                    dims: dims2.clone(),
                    tick: 0,
                }),
                input: Box::new(RecordingInput {
                    log: log2.clone(),
                    held: HashSet::new(),
                    release_calls: Arc::new(AtomicUsize::new(0)),
                    fail_move: false,
                    text_unsupported: false,
                }),
                clipboard: Some(Box::new(lrd_platform::synthetic::MemoryClipboard::default())),
                set_resolution: None,
            })
        },
    )
    .await;
    let id = Identity::generate();
    let mut session = connect(client_params(
        &id,
        host.addr,
        AuthRequest::Approval,
        Permissions::VIEW
            .union(Permissions::REMOTE_CONTROL)
            .union(Permissions::DISPLAY),
    ))
    .await
    .expect("connect");
    assert_eq!(session.server_hello_monitors.len(), 2);
    assert_eq!(session.monitor.id, 0);

    session.select_monitor(1).await.unwrap();
    let started = loop {
        match next_message(&mut session, Duration::from_secs(5)).await {
            Some(ControlMessage::SessionStarted { monitor, .. }) => break monitor,
            Some(_) => continue,
            None => panic!("no SessionStarted for monitor switch"),
        }
    };
    assert_eq!(started.id, 1);
    assert_eq!((started.width, started.height), (320, 200));

    session
        .send_input(InputEvent::MouseMove { x: 12, y: 34 })
        .await
        .unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if log.lock().unwrap().iter().any(|e| e == "move mon=1 12 34") {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "input not delivered"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    session.select_monitor(7).await.unwrap();
    let err = loop {
        match next_message(&mut session, Duration::from_secs(5)).await {
            Some(ControlMessage::Error { code, .. }) => break code,
            Some(_) => continue,
            None => panic!("no error for unknown monitor"),
        }
    };
    assert_eq!(err, "no_such_monitor");

    drop(session);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn display_operations_require_display_permission() {
    let host = start_custom("perm", |_| {}, Arc::new(AllowAll), synthetic_factory()).await;
    let id = Identity::generate();
    let mut session = connect(client_params(
        &id,
        host.addr,
        AuthRequest::Approval,
        Permissions::VIEW,
    ))
    .await
    .expect("connect");
    assert!(!session.permissions.contains(Permissions::DISPLAY));

    for msg in [
        ControlMessage::SelectMonitor { id: 0 },
        ControlMessage::SetQuality {
            quality: lrd_proto::QualityUpdate::default(),
        },
        ControlMessage::SetResolution {
            width: 800,
            height: 600,
        },
    ] {
        session.send(&msg).await.unwrap();
        let code = loop {
            match next_message(&mut session, Duration::from_secs(5)).await {
                Some(ControlMessage::Error { code, .. }) => break code,
                Some(_) => continue,
                None => panic!("no permission error"),
            }
        };
        assert_eq!(code, "permission_denied");
    }
    drop(session);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn input_errors_are_deduplicated_released_and_text_falls_back() {
    let log: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let releases = Arc::new(AtomicUsize::new(0));
    let log2 = log.clone();
    let releases2 = releases.clone();
    let host = start_custom(
        "input",
        |_| {},
        Arc::new(AllowAll),
        move || {
            Ok(Platform {
                display_server: DisplayServer::None,
                capture: Box::new(TwoMonitorCapture {
                    dims: Arc::new(Mutex::new((160, 120))),
                    tick: 0,
                }),
                input: Box::new(RecordingInput {
                    log: log2.clone(),
                    held: HashSet::new(),
                    release_calls: releases2.clone(),
                    fail_move: true,
                    text_unsupported: true,
                }),
                clipboard: None,
                set_resolution: None,
            })
        },
    )
    .await;
    let id = Identity::generate();
    let mut session = connect(client_params(
        &id,
        host.addr,
        AuthRequest::Approval,
        Permissions::REMOTE_CONTROL,
    ))
    .await
    .expect("connect");

    // Two identical failing moves must produce one error and release held state.
    session
        .send_input(InputEvent::MouseMove { x: 1, y: 1 })
        .await
        .unwrap();
    let first = loop {
        match next_message(&mut session, Duration::from_secs(5)).await {
            Some(ControlMessage::Error { code, message }) => break (code, message),
            Some(_) => continue,
            None => panic!("no input error"),
        }
    };
    assert_eq!(first.0, "input_failed");
    assert!(first.1.contains("simulated move failure"));
    session
        .send_input(InputEvent::MouseMove { x: 1, y: 1 })
        .await
        .unwrap();
    // No duplicate error for the same failure while frames keep arriving.
    if let Some(ControlMessage::Error { code, .. }) =
        next_message(&mut session, Duration::from_millis(500)).await
    {
        panic!("duplicate input error was sent: {code}");
    }
    assert!(releases.load(Ordering::SeqCst) >= 1);

    // Text with Unsupported falls back to ASCII key mapping with shift release.
    session
        .send_input(InputEvent::Text { text: "aB".into() })
        .await
        .unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let done = {
            let events = log.lock().unwrap();
            let has_a = events.iter().any(|e| e == "key A true");
            let has_shift_dn = events.iter().any(|e| e == "key ShiftLeft true");
            let has_shift_up = events
                .iter()
                .filter(|e| **e == "key ShiftLeft false")
                .count()
                >= 1;
            has_a && has_shift_dn && has_shift_up
        };
        if done {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "text fallback missing"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    // Holding a key and disconnecting must release it.
    session
        .send_input(InputEvent::Key {
            key: Key::A,
            pressed: true,
        })
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(150)).await;
    session.connection.close(0u32.into(), b"test");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let held_released = {
            let events = log.lock().unwrap();
            events.iter().filter(|e| **e == "key A false").count() >= 2
        };
        if held_released {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "held key was not released on disconnect"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn privacy_mode_sends_black_frames_and_follows_live_toggle() {
    let host = start_custom(
        "privacy",
        |c| c.privacy_mode = true,
        Arc::new(AllowAll),
        synthetic_factory(),
    )
    .await;
    let id = Identity::generate();
    let mut session = connect(client_params(
        &id,
        host.addr,
        AuthRequest::Approval,
        Permissions::VIEW,
    ))
    .await
    .expect("connect");

    let black = next_frame(&mut session, Duration::from_secs(8))
        .await
        .expect("black frame");
    assert_eq!((black.image.width, black.image.height), (160, 120));
    assert!(black
        .image
        .data
        .as_chunks::<4>()
        .0
        .iter()
        .all(|px| px[0] == 0 && px[1] == 0 && px[2] == 0 && px[3] == 255));

    host.live.lock().unwrap().privacy_mode = false;
    let live = next_frame(&mut session, Duration::from_secs(8))
        .await
        .expect("live frame after privacy off");
    assert!(
        live.image
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[0] != 0 || px[1] != 0 || px[2] != 0),
        "frame after privacy off must show live content"
    );

    host.live.lock().unwrap().privacy_mode = true;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    let mut saw_black = false;
    while tokio::time::Instant::now() < deadline {
        if let Some(f) = next_frame(&mut session, Duration::from_millis(500)).await {
            if f.image
                .data
                .as_chunks::<4>()
                .0
                .iter()
                .all(|px| px[0] == 0 && px[1] == 0 && px[2] == 0 && px[3] == 255)
            {
                saw_black = true;
                break;
            }
        }
    }
    assert!(saw_black, "privacy on must produce black frames again");

    drop(session);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resolution_change_success_validation_and_unsupported() {
    let dims = Arc::new(Mutex::new((160u32, 120u32)));
    let dims_cap = dims.clone();
    let dims_res = dims.clone();
    let host = start_custom(
        "resolution",
        |_| {},
        Arc::new(AllowAll),
        move || {
            let dims = dims_cap.clone();
            let on_set = dims_res.clone();
            Ok(Platform {
                display_server: DisplayServer::None,
                capture: Box::new(TwoMonitorCapture { dims, tick: 0 }),
                input: Box::new(RecordingInput {
                    log: Arc::new(Mutex::new(Vec::new())),
                    held: HashSet::new(),
                    release_calls: Arc::new(AtomicUsize::new(0)),
                    fail_move: false,
                    text_unsupported: false,
                }),
                clipboard: None,
                set_resolution: Some(Arc::new(move |_id, w, h| {
                    if w == 4000 || h == 4000 {
                        return Err(PlatformError::Unsupported("mode not available".into()));
                    }
                    *on_set.lock().unwrap() = (w, h);
                    Ok(())
                })),
            })
        },
    )
    .await;
    let id = Identity::generate();
    let mut session = connect(client_params(
        &id,
        host.addr,
        AuthRequest::Approval,
        Permissions::VIEW.union(Permissions::DISPLAY),
    ))
    .await
    .expect("connect");

    // Client-side range validation.
    assert!(session.send_set_resolution(100, 100).await.is_err());

    session.send_set_resolution(800, 600).await.unwrap();
    let started = loop {
        match next_message(&mut session, Duration::from_secs(8)).await {
            Some(ControlMessage::SessionStarted { width, height, .. }) => break (width, height),
            Some(_) => continue,
            None => panic!("no SessionStarted after resolution change"),
        }
    };
    assert_eq!(started, (800, 600));
    assert_eq!(*dims.lock().unwrap(), (800, 600));

    // Server-side range validation.
    session
        .send(&ControlMessage::SetResolution {
            width: 100,
            height: 100,
        })
        .await
        .unwrap();
    let code = loop {
        match next_message(&mut session, Duration::from_secs(5)).await {
            Some(ControlMessage::Error { code, .. }) => break code,
            Some(_) => continue,
            None => panic!("no invalid resolution error"),
        }
    };
    assert_eq!(code, "invalid_resolution");

    // Unsupported platform operation is reported, not faked.
    session.send_set_resolution(4000, 4000).await.unwrap();
    let code = loop {
        match next_message(&mut session, Duration::from_secs(5)).await {
            Some(ControlMessage::Error { code, .. }) => break code,
            Some(_) => continue,
            None => panic!("no resolution_unsupported error"),
        }
    };
    assert_eq!(code, "resolution_unsupported");
    assert_eq!(*dims.lock().unwrap(), (800, 600));

    drop(session);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn file_transfer_slot_cancel_preamble_and_checksum_hardening() {
    let share = temp_dir("share");
    let receive = temp_dir("recv");
    let share_cfg = share.clone();
    let receive_cfg = receive.clone();
    let host = start_custom(
        "files",
        move |c| {
            c.share_dir = Some(share_cfg.display().to_string());
            c.receive_dir = Some(receive_cfg.display().to_string());
            c.file_transfer_enabled = true;
            c.clipboard_sync = false;
        },
        Arc::new(AllowAll),
        synthetic_factory(),
    )
    .await;

    // Share file for download after the failure cases.
    std::fs::write(share.join("note.txt"), b"hello download").unwrap();

    let id = Identity::generate();
    let mut session = connect(client_params(
        &id,
        host.addr,
        AuthRequest::Approval,
        Permissions::VIEW.union(Permissions::FILE_TRANSFER),
    ))
    .await
    .expect("connect");

    // 1. Non-zero offset (resume) is rejected explicitly.
    let id1: u64 = 101;
    session
        .send(&ControlMessage::FileOffer {
            transfer_id: id1,
            name: "a.bin".into(),
            size: 10,
            offset: 5,
            sha256: "0".repeat(64),
        })
        .await
        .unwrap();
    let reason = loop {
        match next_message(&mut session, Duration::from_secs(5)).await {
            Some(ControlMessage::FileReject {
                transfer_id,
                reason,
            }) if transfer_id == id1 => break reason,
            Some(_) => continue,
            None => panic!("no reject for resume offer"),
        }
    };
    assert_eq!(reason, "resume_not_supported");

    // 2. Start an upload that never opens its data stream; a second offer is
    //    rejected as transfer_in_progress.
    let id2: u64 = 102;
    session
        .send(&ControlMessage::FileOffer {
            transfer_id: id2,
            name: "stalled.bin".into(),
            size: 1000,
            offset: 0,
            sha256: "0".repeat(64),
        })
        .await
        .unwrap();
    loop {
        match next_message(&mut session, Duration::from_secs(5)).await {
            Some(ControlMessage::FileAccept { transfer_id, .. }) if transfer_id == id2 => break,
            Some(ControlMessage::Error { code, message }) => {
                panic!("unexpected error: {code}: {message}")
            }
            Some(_) => continue,
            None => panic!("no accept"),
        }
    }
    let id3: u64 = 103;
    session
        .send(&ControlMessage::FileOffer {
            transfer_id: id3,
            name: "second.bin".into(),
            size: 10,
            offset: 0,
            sha256: "0".repeat(64),
        })
        .await
        .unwrap();
    let reason = loop {
        match next_message(&mut session, Duration::from_secs(5)).await {
            Some(ControlMessage::FileReject {
                transfer_id,
                reason,
            }) if transfer_id == id3 => break reason,
            Some(_) => continue,
            None => panic!("no reject for concurrent offer"),
        }
    };
    assert_eq!(reason, "transfer_in_progress");

    // 3. Cancel the stalled transfer; slot must be released.
    session.cancel_file_transfer(id2).await.unwrap();
    let done = loop {
        match next_message(&mut session, Duration::from_secs(8)).await {
            Some(ControlMessage::FileDone {
                transfer_id,
                ok,
                reason,
            }) if transfer_id == id2 => break (ok, reason),
            Some(_) => continue,
            None => panic!("no FileDone for cancelled transfer"),
        }
    };
    assert!(!done.0);
    assert_eq!(done.1.as_deref(), Some("cancelled"));

    // 4. Wrong preamble on the data stream is rejected and clears the slot.
    let id4: u64 = 104;
    session
        .send(&ControlMessage::FileOffer {
            transfer_id: id4,
            name: "wrong-preamble.bin".into(),
            size: 4,
            offset: 0,
            sha256: "0".repeat(64),
        })
        .await
        .unwrap();
    loop {
        match next_message(&mut session, Duration::from_secs(5)).await {
            Some(ControlMessage::FileAccept { transfer_id, .. }) if transfer_id == id4 => break,
            Some(_) => continue,
            None => panic!("no accept for preamble test"),
        }
    }
    let mut uni = session.connection.open_uni().await.unwrap();
    uni.write_all(&lrd_proto::encode_file_preamble(id4 + 999))
        .await
        .unwrap();
    uni.write_all(b"data").await.unwrap();
    let _ = uni.finish();
    let done = loop {
        match next_message(&mut session, Duration::from_secs(8)).await {
            Some(ControlMessage::FileDone {
                transfer_id,
                ok,
                reason,
            }) if transfer_id == id4 => break (ok, reason),
            Some(_) => continue,
            None => panic!("no FileDone for preamble mismatch"),
        }
    };
    assert!(!done.0);
    assert_eq!(done.1.as_deref(), Some("transfer_id_mismatch"));
    assert!(!receive.join("wrong-preamble.bin").exists());

    // 5. Checksum mismatch fails and leaves no final file; slot recovers.
    let src = temp_dir("src");
    let src_file = src.join("payload.bin");
    let payload = vec![7u8; 4096];
    std::fs::write(&src_file, &payload).unwrap();
    let id5: u64 = 105;
    session
        .send(&ControlMessage::FileOffer {
            transfer_id: id5,
            name: "payload.bin".into(),
            size: payload.len() as u64,
            offset: 0,
            sha256: "0".repeat(64),
        })
        .await
        .unwrap();
    loop {
        match next_message(&mut session, Duration::from_secs(5)).await {
            Some(ControlMessage::FileAccept { transfer_id, .. }) if transfer_id == id5 => break,
            Some(_) => continue,
            None => panic!("no accept for checksum test"),
        }
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let upload = upload_file_stream(
        session.connection.clone(),
        src_file.clone(),
        id5,
        payload.len() as u64,
        cancel,
        |_, _| {},
    )
    .await;
    let _ = upload;
    let done = loop {
        match next_message(&mut session, Duration::from_secs(8)).await {
            Some(ControlMessage::FileDone {
                transfer_id,
                ok,
                reason,
            }) if transfer_id == id5 => break (ok, reason),
            Some(_) => continue,
            None => panic!("no FileDone for checksum failure"),
        }
    };
    assert!(!done.0);
    assert!(
        done.1
            .as_deref()
            .unwrap_or("")
            .to_lowercase()
            .contains("checksum"),
        "unexpected reason: {:?}",
        done.1
    );
    let leftover: Vec<_> = std::fs::read_dir(&receive)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    assert!(
        leftover.is_empty(),
        "failed transfer left files behind: {leftover:?}"
    );

    // 6. After all failures the slot is free: a normal upload succeeds.
    let ok_name = lrd_core::client::send_file(&mut session, &src_file)
        .await
        .expect("upload after failure recovery");
    assert_eq!(ok_name, "payload.bin");
    assert_eq!(std::fs::read(receive.join("payload.bin")).unwrap(), payload);

    // 7. A download still works after the upload.
    let dest = temp_dir("dest");
    let downloaded =
        lrd_core::client::download_file(&mut session, "note.txt", &dest, &mut |_, _| {})
            .await
            .expect("download");
    assert_eq!(std::fs::read(&downloaded).unwrap(), b"hello download");

    drop(session);
    let _ = std::fs::remove_dir_all(&src);
    let _ = std::fs::remove_dir_all(&dest);
    let _ = std::fs::remove_dir_all(&share);
    let _ = std::fs::remove_dir_all(&receive);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn slow_approval_does_not_block_fast_approval() {
    // Custom approver: first request blocks on a channel, second approves now.
    struct GatedApprover {
        calls: AtomicUsize,
        release: Mutex<Option<oneshot::Receiver<bool>>>,
        blocked_started: Arc<tokio::sync::Notify>,
    }
    impl Approver for GatedApprover {
        fn approve(&self, _req: &ApprovalRequest) -> bool {
            let n = self.calls.fetch_add(1, Ordering::SeqCst);
            if n == 0 {
                self.blocked_started.notify_one();
                if let Some(rx) = self.release.lock().unwrap().take() {
                    return rx.blocking_recv().unwrap_or(false);
                }
                false
            } else {
                true
            }
        }
    }
    let (tx, rx) = oneshot::channel::<bool>();
    let blocked = Arc::new(tokio::sync::Notify::new());
    let approver = Arc::new(GatedApprover {
        calls: AtomicUsize::new(0),
        release: Mutex::new(Some(rx)),
        blocked_started: blocked.clone(),
    });
    let host = start_custom("approval-parallel", |_| {}, approver, synthetic_factory()).await;

    let id1 = Identity::generate();
    let id1_copy = id1.device_id();
    let id2 = Identity::generate();
    let addr = host.addr;
    let first = tokio::spawn(async move {
        let p = client_params(&id1, addr, AuthRequest::Approval, Permissions::VIEW);
        connect(p).await
    });
    // Wait until the first approval prompt is really pending.
    let _ = tokio::time::timeout(Duration::from_secs(5), blocked.notified()).await;
    let t0 = std::time::Instant::now();
    let second = connect(client_params(
        &id2,
        host.addr,
        AuthRequest::Approval,
        Permissions::VIEW,
    ))
    .await
    .expect("second connection must be approved without waiting for the first");
    assert!(
        t0.elapsed() < Duration::from_secs(3),
        "second approval was blocked by the first"
    );

    // Policy change during approval: block the second device, then release
    // the first prompt. The first connection must be denied because its
    // device was blocked while the prompt was open.
    {
        let mut live = host.live.lock().unwrap();
        live.block(&id1_copy, "Blocked during approval", 1);
    }
    let _ = tx.send(true);
    let first_res = tokio::time::timeout(Duration::from_secs(8), first)
        .await
        .expect("first task timed out")
        .expect("join");
    assert!(
        first_res.is_err(),
        "blocking the device during approval must deny the session"
    );

    drop(second);
    host.stop().await;
}
