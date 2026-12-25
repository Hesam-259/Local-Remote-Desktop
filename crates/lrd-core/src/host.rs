//! Host (controlled) side session engine.

use crate::auth::{evaluate, ApprovalRequest, Approver, AuthDecision, RateLimiter};
use crate::config::{unix_now, Config, Paths};
use crate::log::{AuditLog, HistoryEntry};
use lrd_codec::{downscale, encode, supported_codecs, FrameDiffer};
use lrd_crypto::Identity;
use lrd_net::transport::send_msg;
use lrd_net::{peer_device_id, Endpoint, LineReader, SessionChannel};
use lrd_platform::{self, Capture, Input, Platform};
use lrd_proto::{
    fragment_frame, now_us, AuthRequest, Codec, ControlMessage, InputEvent, MonitorInfo, PeerInfo,
    Permissions, QualityUpdate, RemoteFileEntry, SessionRequest, VideoChunkHeader,
    PROTOCOL_VERSION,
};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

/// Which capture backend the host uses. `Synthetic` exists for automated
/// tests and diagnostics only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendChoice {
    Native,
    Synthetic { width: u32, height: u32 },
}

/// Events the host reports to an embedding UI. The CLI ignores them.
#[derive(Debug, Clone)]
pub enum HostEvent {
    SessionStarted {
        peer_id: String,
        name: String,
        addr: String,
        permissions: Permissions,
        session_id: String,
    },
    SessionEnded {
        peer_id: String,
        name: String,
        addr: String,
        reason: String,
    },
    Chat {
        name: String,
        text: String,
    },
    FileReceived {
        name: String,
        size: u64,
        dir: String,
    },
    FileFailed {
        name: String,
        reason: String,
    },
    FileSent {
        name: String,
        size: u64,
    },
}

pub type HostEventSink = Arc<dyn Fn(HostEvent) + Send + Sync>;

pub struct HostOptions {
    pub identity: Identity,
    pub bind: SocketAddr,
    pub cfg: Config,
    pub paths: Paths,
    pub approver: Arc<dyn Approver>,
    pub backend: BackendChoice,
    pub audit: Arc<AuditLog>,
    /// Optional event sink for a graphical host UI.
    pub events: Option<HostEventSink>,
    /// Optional live configuration shared with an embedding UI. When set,
    /// the host refreshes its policy from this value before each connection
    /// and writes trust changes back into it, so GUI changes (trust, block,
    /// policy toggles) apply without restarting the host.
    pub live_cfg: Option<Arc<Mutex<Config>>>,
}

struct HostShared {
    cfg: Config,
    limiter: RateLimiter,
    paths: Paths,
    approver: Arc<dyn Approver>,
    audit: Arc<AuditLog>,
    backend: BackendChoice,
    identity: Identity,
    app_version: &'static str,
    events: Option<HostEventSink>,
    live_cfg: Option<Arc<Mutex<Config>>>,
}

fn emit(events: &Option<HostEventSink>, ev: HostEvent) {
    if let Some(sink) = events {
        sink(ev);
    }
}

impl HostShared {
    fn save(&self) {
        if let Some(live) = &self.live_cfg {
            // Only trust/known-device changes are made by the host. Merge
            // them into the live configuration so UI changes are preserved.
            let mut g = live.lock().unwrap();
            g.trusted_devices = self.cfg.trusted_devices.clone();
            g.known_devices = self.cfg.known_devices.clone();
            if let Err(e) = g.save(&self.paths.config_file()) {
                eprintln!("warning: cannot save configuration: {e}");
            }
        } else if let Err(e) = self.cfg.save(&self.paths.config_file()) {
            eprintln!("warning: cannot save configuration: {e}");
        }
    }
}

fn refresh_cfg(shared: &Arc<Mutex<HostShared>>) {
    let live = shared.lock().unwrap().live_cfg.clone();
    if let Some(live) = live {
        let fresh = live.lock().unwrap().clone();
        shared.lock().unwrap().cfg = fresh;
    }
}

fn open_backend(choice: BackendChoice) -> Result<Platform, lrd_platform::PlatformError> {
    match choice {
        BackendChoice::Native => lrd_platform::open(),
        BackendChoice::Synthetic { width, height } => {
            Ok(lrd_platform::synthetic::platform(width, height))
        }
    }
}

pub type SendHandle = Arc<tokio::sync::Mutex<quinn::SendStream>>;

async fn send_control(send: &SendHandle, msg: &ControlMessage) -> bool {
    let mut guard = send.lock().await;
    send_msg(&mut guard, msg).await.is_ok()
}

/// Run the host: accept QUIC connections and serve remote sessions until
/// `shutdown` fires.
pub async fn run_host(
    opts: HostOptions,
    mut shutdown: oneshot::Receiver<()>,
) -> Result<(), String> {
    let endpoint = Endpoint::server(&opts.identity, opts.bind)
        .map_err(|e| format!("cannot start host endpoint: {e}"))?;
    opts.audit.security(
        "host_started",
        Some(&opts.identity.device_id()),
        None,
        Some(&opts.bind.to_string()),
        None,
    );
    let shared = Arc::new(Mutex::new(HostShared {
        cfg: opts.cfg,
        limiter: RateLimiter::new(),
        paths: opts.paths,
        approver: opts.approver,
        audit: opts.audit,
        backend: opts.backend,
        identity: opts.identity,
        app_version: env!("CARGO_PKG_VERSION"),
        events: opts.events,
        live_cfg: opts.live_cfg,
    }));
    // Bound concurrent connections so a flood cannot spawn unbounded tasks and
    // capture threads. Extra handshakes are refused immediately.
    let conn_slots = Arc::new(tokio::sync::Semaphore::new(16));

    loop {
        tokio::select! {
            _ = &mut shutdown => break,
            incoming = endpoint.endpoint.accept() => {
                let Some(incoming) = incoming else { break };
                let Ok(permit) = conn_slots.clone().try_acquire_owned() else {
                    eprintln!("host: connection limit reached; refusing new connection");
                    incoming.refuse();
                    continue;
                };
                let shared = shared.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    match tokio::time::timeout(Duration::from_secs(10), incoming).await {
                        Ok(Ok(conn)) => {
                            if let Err(e) = handle_connection(conn, shared).await {
                                eprintln!("host: connection ended with error: {e}");
                            }
                        }
                        Ok(Err(e)) => eprintln!("host: handshake failed: {e}"),
                        Err(_) => eprintln!("host: handshake timed out"),
                    }
                });
            }
        }
    }
    endpoint.endpoint.close(0u32.into(), b"shutdown");
    endpoint.endpoint.wait_idle().await;
    Ok(())
}

async fn handle_connection(
    conn: quinn::Connection,
    shared: Arc<Mutex<HostShared>>,
) -> Result<(), String> {
    refresh_cfg(&shared);
    let peer_id = peer_device_id(&conn).ok_or("client certificate has no device identity")?;
    let addr = conn.remote_address();
    let addr_key = addr.to_string();
    let ip = addr.ip();
    let (audit, events) = {
        let s = shared.lock().unwrap();
        (s.audit.clone(), s.events.clone())
    };

    let channel = tokio::time::timeout(
        Duration::from_secs(10),
        SessionChannel::accept(conn.clone()),
    )
    .await
    .map_err(|_| "control stream timeout".to_string())?
    .map_err(|e| e.to_string())?;
    let SessionChannel { send, recv, .. } = channel;
    let send: SendHandle = Arc::new(tokio::sync::Mutex::new(send));
    let mut reader = LineReader::new(recv);

    // --- Hello -----------------------------------------------------------
    let first = tokio::time::timeout(Duration::from_secs(10), reader.next_msg())
        .await
        .map_err(|_| "hello timeout".to_string())?
        .map_err(|e| e.to_string())?;
    let Some(ControlMessage::Hello {
        peer,
        request,
        auth,
    }) = first
    else {
        let _ = send_control(
            &send,
            &ControlMessage::Error {
                code: "bad_hello".into(),
                message: "expected hello message".into(),
            },
        )
        .await;
        return Ok(());
    };
    if peer.protocol_version != PROTOCOL_VERSION {
        let _ = send_control(
            &send,
            &ControlMessage::Error {
                code: "unsupported_version".into(),
                message: format!(
                    "protocol version {} is not supported",
                    peer.protocol_version
                ),
            },
        )
        .await;
        return Ok(());
    }
    if peer.device_id != peer_id {
        audit.security(
            "identity_mismatch",
            Some(&peer_id),
            Some(&peer.name),
            Some(&addr_key),
            Some("claimed device id differs from TLS identity"),
        );
        let _ = send_control(
            &send,
            &ControlMessage::Error {
                code: "identity_mismatch".into(),
                message: "claimed device identity does not match the TLS certificate".into(),
            },
        )
        .await;
        close_gracefully(&conn).await;
        return Ok(());
    }
    audit.security(
        "connection_attempt",
        Some(&peer_id),
        Some(&peer.name),
        Some(&addr_key),
        None,
    );

    // --- Open platform backends ------------------------------------------
    let backend_choice = { shared.lock().unwrap().backend };
    let mut platform = match open_backend(backend_choice) {
        Ok(p) => p,
        Err(e) => {
            let _ = send_control(
                &send,
                &ControlMessage::Error {
                    code: "unsupported".into(),
                    message: e.to_string(),
                },
            )
            .await;
            close_gracefully(&conn).await;
            return Ok(());
        }
    };
    let monitors = match platform.capture.monitors() {
        Ok(m) if !m.is_empty() => m,
        Ok(_) => vec![],
        Err(e) => {
            let _ = send_control(
                &send,
                &ControlMessage::Error {
                    code: "capture_unavailable".into(),
                    message: e.to_string(),
                },
            )
            .await;
            close_gracefully(&conn).await;
            return Ok(());
        }
    };

    let (server_peer, needs_approval_hint, unattended_hint) = {
        let s = shared.lock().unwrap();
        (
            PeerInfo {
                device_id: s.identity.device_id(),
                name: s.cfg.device_name.clone(),
                app_version: s.app_version.to_string(),
                protocol_version: PROTOCOL_VERSION,
            },
            !s.cfg.is_trusted(&peer_id, unix_now()).is_some(),
            s.cfg.unattended,
        )
    };
    let _sent = send_control(
        &send,
        &ControlMessage::ServerHello {
            peer: server_peer.clone(),
            codecs: supported_codecs(),
            monitors: monitors.clone(),
            needs_approval: needs_approval_hint,
            unattended: unattended_hint,
        },
    )
    .await;

    // --- Authentication --------------------------------------------------
    let (decision, was_trusted) = {
        let mut guard = shared.lock().unwrap();
        let s = &mut *guard;
        let approver = s.approver.clone();
        let own_id = s.identity.device_id();
        let HostShared {
            cfg,
            limiter,
            audit,
            ..
        } = s;
        let was_trusted = cfg.is_trusted(&peer_id, unix_now()).is_some();
        // The approver waits for a local user answer through a blocking
        // channel. On a multi-threaded runtime, tell Tokio that this worker
        // blocks so I/O driver tasks keep running while the prompt is shown.
        let mut run = || {
            evaluate(
                cfg,
                limiter,
                &own_id,
                ip,
                &peer_id,
                &peer.name,
                &addr_key,
                &auth,
                approver.as_ref(),
            )
        };
        let decision = match tokio::runtime::Handle::try_current() {
            Ok(h) if h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => {
                tokio::task::block_in_place(&mut run)
            }
            _ => run(),
        };
        match &decision {
            AuthDecision::Grant {
                paired_now,
                permissions,
                ..
            } => {
                audit.security(
                    if *paired_now {
                        "pairing_added"
                    } else {
                        "auth_success"
                    },
                    Some(&peer_id),
                    Some(&peer.name),
                    Some(&addr_key),
                    Some(&format!("permissions={}", permissions.names().join(","))),
                );
            }
            AuthDecision::Deny { code, .. } => {
                audit.security(
                    "auth_failure",
                    Some(&peer_id),
                    Some(&peer.name),
                    Some(&addr_key),
                    Some(code),
                );
            }
        }
        s.save();
        (decision, was_trusted)
    };
    // Pick up trust/known-device updates made by the evaluation above.
    refresh_cfg(&shared);

    // Extract peer name for history on rejection too.
    let start_time = Instant::now();

    let (granted, paired_now) = match decision {
        AuthDecision::Grant {
            permissions,
            paired_now,
            ..
        } => (permissions, paired_now),
        AuthDecision::Deny { code, message } => {
            audit.security(
                "rejected",
                Some(&peer_id),
                Some(&peer.name),
                Some(&addr_key),
                Some(&code),
            );
            send_control(
                &send,
                &ControlMessage::AuthResult {
                    ok: false,
                    reason: Some(message.clone()),
                    permissions: Permissions::NONE,
                    paired: false,
                },
            )
            .await;
            close_gracefully(&conn).await;
            return Ok(());
        }
    };

    let mut granted = granted.intersect(request.permissions);
    // Even if the user granted mouse/keyboard, viewing is implied.
    if !granted.contains(Permissions::VIEW) {
        granted = granted.union(Permissions::VIEW);
    }

    let _ = send_control(
        &send,
        &ControlMessage::AuthResult {
            ok: true,
            reason: None,
            permissions: granted,
            paired: paired_now,
        },
    )
    .await;

    // --- Negotiate codec and monitor -------------------------------------
    let codecs = supported_codecs();
    let Some(codec) = lrd_codec::negotiate(&codecs, &request.codecs) else {
        send_control(
            &send,
            &ControlMessage::Error {
                code: "no_common_codec".into(),
                message: "no video codec is supported by both devices".into(),
            },
        )
        .await;
        close_gracefully(&conn).await;
        return Ok(());
    };

    let monitor = request
        .monitor
        .and_then(|id| monitors.iter().find(|m| m.id == id).cloned())
        .or_else(|| monitors.iter().find(|m| m.primary).cloned())
        .or_else(|| monitors.first().cloned())
        .ok_or("no monitor available")?;

    let session_id = new_session_id();
    let (max_fps, quality_target, bitrate_cap) = {
        let s = shared.lock().unwrap();
        (
            s.cfg.max_fps.min(request.max_fps.max(1)).clamp(1, 120),
            s.cfg.jpeg_quality,
            s.cfg
                .max_bitrate_kbps
                .min(if request.max_bitrate_kbps == 0 {
                    u32::MAX
                } else {
                    request.max_bitrate_kbps
                }),
        )
    };

    send_control(
        &send,
        &ControlMessage::SessionStarted {
            session_id: session_id.clone(),
            codec,
            monitor: monitor.clone(),
            width: monitor.width,
            height: monitor.height,
        },
    )
    .await;
    emit(
        &events,
        HostEvent::SessionStarted {
            peer_id: peer_id.clone(),
            name: peer.name.clone(),
            addr: addr_key.clone(),
            permissions: granted,
            session_id: session_id.clone(),
        },
    );

    // --- Start capture thread --------------------------------------------
    let stop = Arc::new(AtomicBool::new(false));
    let (cmd_tx, cmd_rx) = mpsc::channel::<CaptureCmd>();
    let placeholder: Box<dyn Capture> =
        Box::new(lrd_platform::synthetic::SyntheticCapture::new(1, 1));
    let capture = std::mem::replace(&mut platform.capture, placeholder);
    let capture_thread = {
        let conn = conn.clone();
        let stop = stop.clone();
        let monitor = monitor.clone();
        std::thread::Builder::new()
            .name("lrd-capture".into())
            .spawn(move || {
                capture_loop(
                    conn,
                    capture,
                    monitor,
                    codec,
                    max_fps,
                    quality_target,
                    bitrate_cap,
                    stop,
                    cmd_rx,
                )
            })
            .map_err(|e| format!("cannot start capture thread: {e}"))?
    };

    // --- Control loop ----------------------------------------------------
    let input = &mut *platform.input;
    let mut clipboard = platform.clipboard;
    let clipboard_allowed =
        granted.contains(Permissions::CLIPBOARD) && shared.lock().unwrap().cfg.clipboard_sync;
    let mut last_clipboard: Option<String> =
        clipboard.as_mut().and_then(|c| c.get_text().ok().flatten());
    let mut last_error_code: Option<String> = None;
    // One upload/download at a time per session. QUIC unidirectional streams
    // carry no transfer id, so concurrent transfers could otherwise pair a
    // stream with the wrong file offer.
    let file_busy = Arc::new(AtomicBool::new(false));
    let end_reason: String;

    let mut clip_tick = tokio::time::interval(Duration::from_millis(600));
    clip_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // Re-check the live configuration so that blocking a device or revoking
    // its trust ends an active session promptly.
    let mut policy_tick = tokio::time::interval(Duration::from_millis(600));
    policy_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            _ = policy_tick.tick() => {
                let live = shared.lock().unwrap().live_cfg.clone();
                if let Some(live) = live {
                    let (blocked, still_trusted) = {
                        let c = live.lock().unwrap();
                        (
                            c.is_blocked(&peer_id),
                            c.is_trusted(&peer_id, unix_now()).is_some(),
                        )
                    };
                    if blocked {
                        end_reason = "blocked by host".into();
                        break;
                    }
                    if was_trusted && !still_trusted {
                        end_reason = "trust revoked by host".into();
                        break;
                    }
                }
            }
            _ = clip_tick.tick(), if clipboard_allowed => {
                if let Some(clip) = clipboard.as_mut() {
                    if let Ok(Some(text)) = clip.get_text() {
                        if Some(&text) != last_clipboard.as_ref() && !text.is_empty() && text.len() <= 1024 * 1024 {
                            last_clipboard = Some(text.clone());
                            let _ = send_control(&send, &ControlMessage::ClipboardSet { text }).await;
                        }
                    }
                }
            }
            msg = reader.next_msg() => {
                let msg = match msg {
                    Ok(Some(m)) => m,
                    Ok(None) => { end_reason = "controller disconnected".into(); break; }
                    Err(e) => {
                        eprintln!("host: control stream error: {e}");
                        end_reason = "connection lost".into();
                        break;
                    }
                };
                match msg {
                    ControlMessage::Input { event } => {
                        if let Some(code) = apply_input(input, &monitor, &event, granted) {
                            if last_error_code.as_deref() != Some(code) {
                                last_error_code = Some(code.to_string());
                                send_control(&send, &ControlMessage::Error {
                                    code: code.to_string(),
                                    message: "the requested permission is not granted".into(),
                                }).await;
                            }
                        } else {
                            last_error_code = None;
                        }
                    }
                    ControlMessage::ClipboardGet => {
                        if !clipboard_allowed {
                            send_control(&send, &ControlMessage::Error { code: "permission_denied".into(), message: "clipboard permission is not granted".into() }).await;
                        } else if let Some(clip) = clipboard.as_mut() {
                            match clip.get_text() {
                                Ok(text) => { let _ = send_control(&send, &ControlMessage::ClipboardData { text }).await; }
                                Err(e) => { let _ = send_control(&send, &ControlMessage::Error { code: "clipboard_error".into(), message: e.to_string() }).await; }
                            }
                        } else {
                            send_control(&send, &ControlMessage::Error { code: "clipboard_unavailable".into(), message: "clipboard integration is not available on this host".into() }).await;
                        }
                    }
                    ControlMessage::ClipboardSet { text } => {
                        if !clipboard_allowed {
                            send_control(&send, &ControlMessage::Error { code: "permission_denied".into(), message: "clipboard permission is not granted".into() }).await;
                        } else if text.len() <= 4 * 1024 * 1024 {
                            last_clipboard = Some(text.clone());
                            if let Some(clip) = clipboard.as_mut() {
                                if let Err(e) = clip.set_text(&text) {
                                    let _ = send_control(&send, &ControlMessage::Error { code: "clipboard_error".into(), message: e.to_string() }).await;
                                }
                            }
                        }
                    }
                    ControlMessage::Chat { text } => {
                        let flat: String = text.lines().take(50).collect::<Vec<_>>().join(" ");
                        println!("\n[chat from {}]: {}\n", peer.name, flat);
                        emit(&events, HostEvent::Chat { name: peer.name.clone(), text: flat });
                    }
                    ControlMessage::SelectMonitor { id } => {
                        if let Some(m) = monitors.iter().find(|m| m.id == id).cloned() {
                            let _ = cmd_tx.send(CaptureCmd::SelectMonitor(m.clone()));
                            let _ = send_control(&send, &ControlMessage::SessionStarted {
                                session_id: session_id.clone(),
                                codec,
                                monitor: m.clone(),
                                width: m.width,
                                height: m.height,
                            }).await;
                        } else {
                            let _ = send_control(&send, &ControlMessage::Error { code: "no_such_monitor".into(), message: format!("monitor {id} does not exist") }).await;
                        }
                    }
                    ControlMessage::SetQuality { quality } => {
                        if granted.contains(Permissions::DISPLAY) {
                            let _ = cmd_tx.send(CaptureCmd::Quality(quality));
                        }
                    }
                    ControlMessage::LockRemote => {
                        if !granted.contains(Permissions::SYSTEM) {
                            send_control(&send, &ControlMessage::Error { code: "permission_denied".into(), message: "system permission is not granted".into() }).await;
                        } else {
                            let res = if backend_choice == BackendChoice::Native {
                                lrd_platform::lock_workstation()
                            } else {
                                Ok(())
                            };
                            if let Err(e) = res {
                                send_control(&send, &ControlMessage::Error { code: "lock_failed".into(), message: e.to_string() }).await;
                            } else {
                                audit.security("remote_lock", Some(&peer_id), Some(&peer.name), Some(&addr_key), None);
                            }
                        }
                    }
                    ControlMessage::FileOffer { transfer_id, name, size, offset, sha256 } => {
                        if !granted.contains(Permissions::FILE_TRANSFER) {
                            send_control(&send, &ControlMessage::FileReject { transfer_id, reason: "permission_denied".into() }).await;
                        } else if offset != 0 {
                            send_control(&send, &ControlMessage::FileReject { transfer_id, reason: "resume_not_supported".into() }).await;
                        } else if file_busy.swap(true, Ordering::SeqCst) {
                            send_control(&send, &ControlMessage::FileReject { transfer_id, reason: "transfer_in_progress".into() }).await;
                        } else {
                            let (receive_dir, enabled) = {
                                let s = shared.lock().unwrap();
                                (
                                    s.cfg.receive_dir.as_ref().map(std::path::PathBuf::from).unwrap_or_else(|| s.paths.receive_dir()),
                                    s.cfg.file_transfer_enabled,
                                )
                            };
                            if !enabled {
                                file_busy.store(false, Ordering::SeqCst);
                                send_control(&send, &ControlMessage::FileReject { transfer_id, reason: "file_transfer_disabled".into() }).await;
                            } else {
                                let accepted = lrd_core_files_prepare(&receive_dir, &name, size);
                                match accepted {
                                    Ok(_) => {
                                        send_control(&send, &ControlMessage::FileAccept { transfer_id, offset: 0 }).await;
                                        let conn2 = conn.clone();
                                        let send2 = send.clone();
                                        let audit2 = audit.clone();
                                        let events2 = events.clone();
                                        let name2 = name.clone();
                                        let pid = peer_id.clone();
                                        let pname = peer.name.clone();
                                        let akey = addr_key.clone();
                                        let busy2 = file_busy.clone();
                                        tokio::spawn(async move {
                                            let result = receive_file(conn2, &receive_dir, name, size, sha256, busy2).await;
                                            let (ok, reason) = match &result {
                                                Ok(path) => {
                                                    audit2.security("file_received", Some(&pid), Some(&pname), Some(&akey), Some(&format!("size={size}")));
                                                    eprintln!("host: file saved to {}", path.display());
                                                    emit(&events2, HostEvent::FileReceived {
                                                        name: name2.clone(),
                                                        size,
                                                        dir: path.parent().map(|p| p.display().to_string()).unwrap_or_default(),
                                                    });
                                                    (true, None)
                                                }
                                                Err(e) => {
                                                    audit2.security("file_receive_failed", Some(&pid), Some(&pname), Some(&akey), Some(e));
                                                    emit(&events2, HostEvent::FileFailed { name: name2.clone(), reason: e.clone() });
                                                    (false, Some(e.clone()))
                                                }
                                            };
                                            let _ = send_control(&send2, &ControlMessage::FileDone { transfer_id, ok, reason }).await;
                                        });
                                    }
                                    Err(reason) => {
                                        file_busy.store(false, Ordering::SeqCst);
                                        send_control(&send, &ControlMessage::FileReject { transfer_id, reason }).await;
                                    }
                                }
                            }
                        }
                    }
                    ControlMessage::FileListRequest { transfer_id } => {
                        let allowed = granted.contains(Permissions::FILE_TRANSFER)
                            && shared.lock().unwrap().cfg.file_transfer_enabled;
                        if !allowed {
                            send_control(&send, &ControlMessage::FileReject {
                                transfer_id,
                                reason: "permission_denied".into(),
                            })
                            .await;
                        } else {
                            let dir = {
                                let s = shared.lock().unwrap();
                                share_dir_for(&s.cfg, &s.paths)
                            };
                            let entries = tokio::task::spawn_blocking(move || list_share(&dir))
                                .await
                                .unwrap_or_default();
                            let _ = send_control(&send, &ControlMessage::FileList { transfer_id, entries }).await;
                        }
                    }
                    ControlMessage::FileGet { transfer_id, name } => {
                        let allowed = granted.contains(Permissions::FILE_TRANSFER)
                            && shared.lock().unwrap().cfg.file_transfer_enabled;
                        if !allowed {
                            send_control(&send, &ControlMessage::FileReject {
                                transfer_id,
                                reason: "permission_denied".into(),
                            })
                            .await;
                        } else if file_busy.swap(true, Ordering::SeqCst) {
                            send_control(&send, &ControlMessage::FileReject { transfer_id, reason: "transfer_in_progress".into() }).await;
                        } else {
                            let dir = {
                                let s = shared.lock().unwrap();
                                share_dir_for(&s.cfg, &s.paths)
                            };
                            match resolve_shared_file(&dir, &name) {
                                Err(reason) => {
                                    file_busy.store(false, Ordering::SeqCst);
                                    send_control(&send, &ControlMessage::FileReject { transfer_id, reason }).await;
                                }
                                Ok(path) => {
                                    let hashed = tokio::task::spawn_blocking(move || {
                                        crate::files::sha256_file(&path).map(|(size, sha)| (path, size, sha))
                                    })
                                    .await
                                    .unwrap_or_else(|e| Err(crate::files::FileError::Io(std::io::Error::other(e))));
                                    match hashed {
                                        Ok((path, size, sha256)) => {
                                            if send_control(&send, &ControlMessage::FileGetOffer {
                                                transfer_id,
                                                name: name.clone(),
                                                size,
                                                sha256,
                                            })
                                            .await
                                            {
                                                let conn2 = conn.clone();
                                                let audit2 = audit.clone();
                                                let events2 = events.clone();
                                                let pid = peer_id.clone();
                                                let pname = peer.name.clone();
                                                let akey = addr_key.clone();
                                                let fname = name.clone();
                                                let busy2 = file_busy.clone();
                                                tokio::spawn(async move {
                                                    let res: Result<(), String> = async {
                                                        // Hold the busy flag only until the
                                                        // unidirectional stream exists; after
                                                        // that its bytes belong to this file.
                                                        let guard = FileBusyGuard(busy2);
                                                        let open = conn2.open_uni().await;
                                                        drop(guard);
                                                        let mut uni = open.map_err(|e| e.to_string())?;
                                                        let mut file = tokio::fs::File::open(&path).await.map_err(|e| e.to_string())?;
                                                        tokio::io::copy(&mut file, &mut uni).await.map_err(|e| e.to_string())?;
                                                        uni.finish().map_err(|e| e.to_string())?;
                                                        tokio::time::sleep(Duration::from_millis(50)).await;
                                                        Ok(())
                                                    }
                                                    .await;
                                                    match res {
                                                        Ok(()) => {
                                                            audit2.security("file_sent", Some(&pid), Some(&pname), Some(&akey), Some(&format!("size={size}")));
                                                            emit(&events2, HostEvent::FileSent { name: fname, size });
                                                        }
                                                        Err(e) => {
                                                            audit2.security("file_send_failed", Some(&pid), Some(&pname), Some(&akey), Some(&e));
                                                            emit(&events2, HostEvent::FileFailed { name: fname, reason: e });
                                                        }
                                                    }
                                                });
                                            } else {
                                                file_busy.store(false, Ordering::SeqCst);
                                            }
                                        }
                                        Err(e) => {
                                            file_busy.store(false, Ordering::SeqCst);
                                            send_control(&send, &ControlMessage::FileReject {
                                                transfer_id,
                                                reason: format!("cannot read file: {e}"),
                                            })
                                            .await;
                                        }
                                    }
                                }
                            }
                        }
                    }
                    ControlMessage::EndSession { reason } => {
                        end_reason = reason.unwrap_or_else(|| "ended by controller".into());
                        break;
                    }
                    ControlMessage::Hello { .. } | ControlMessage::ServerHello { .. } | ControlMessage::AuthResult { .. } | ControlMessage::SessionStarted { .. } | ControlMessage::ClipboardData { .. } | ControlMessage::Stats { .. } | ControlMessage::SessionEnded { .. } | ControlMessage::Error { .. } | ControlMessage::FileAccept { .. } | ControlMessage::FileReject { .. } | ControlMessage::FileDone { .. } | ControlMessage::FileList { .. } | ControlMessage::FileGetOffer { .. } | ControlMessage::PairRequest { .. } | ControlMessage::PairResult { .. } => {
                        // Messages that are not valid from a controller, or that the
                        // host never receives. Ignore unknown direction messages.
                    }
                }
            }
        }
    }

    // --- Cleanup ---------------------------------------------------------
    stop.store(true, Ordering::SeqCst);
    let _ = cmd_tx.send(CaptureCmd::Stop);
    let _ = input.release_all();
    let _ = capture_thread.join();
    let _ = send_control(
        &send,
        &ControlMessage::SessionEnded {
            reason: end_reason.clone(),
        },
    )
    .await;
    audit.security(
        "session_ended",
        Some(&peer_id),
        Some(&peer.name),
        Some(&addr_key),
        Some(&end_reason),
    );
    audit.history(&HistoryEntry {
        ts: unix_now(),
        direction: "incoming".into(),
        device_id: peer_id.clone(),
        name: peer.name.clone(),
        addr: addr_key.clone(),
        outcome: "connected".into(),
        duration_secs: start_time.elapsed().as_secs(),
    });
    emit(
        &events,
        HostEvent::SessionEnded {
            peer_id: peer_id.clone(),
            name: peer.name.clone(),
            addr: addr_key.clone(),
            reason: end_reason.clone(),
        },
    );
    close_gracefully(&conn).await;
    Ok(())
}

fn lrd_core_files_prepare(dir: &std::path::Path, name: &str, size: u64) -> Result<(), String> {
    lrd_core_prepare_file(dir, name, size).map(|_| ())
}

fn lrd_core_prepare_file(
    dir: &std::path::Path,
    name: &str,
    size: u64,
) -> Result<std::path::PathBuf, String> {
    use crate::files::unique_destination;
    if size > crate::files::MAX_FILE_SIZE {
        return Err("file_too_large".into());
    }
    unique_destination(dir, name).map_err(|e| e.to_string())
}

async fn receive_file(
    conn: quinn::Connection,
    dir: &std::path::Path,
    name: String,
    size: u64,
    sha256: String,
    busy: Arc<AtomicBool>,
) -> Result<std::path::PathBuf, String> {
    use crate::files::FileReceiver;
    let guard = FileBusyGuard(busy);
    let mut receiver = FileReceiver::new(dir, &name, size, 0).map_err(|e| e.to_string())?;
    let mut uni = tokio::time::timeout(Duration::from_secs(15), conn.accept_uni())
        .await
        .map_err(|_| "timed out waiting for file stream".to_string())?
        .map_err(|e| e.to_string())?;
    // The stream is now paired with this offer; allow the next transfer.
    drop(guard);
    let mut buf = vec![0u8; 64 * 1024];
    let result = async {
        loop {
            if receiver.written >= receiver.size {
                break;
            }
            let n = uni.read(&mut buf).await.map_err(|e| e.to_string())?;
            let Some(n) = n else { break };
            if n == 0 {
                break;
            }
            receiver.write_chunk(&buf[..n]).map_err(|e| e.to_string())?;
        }
        receiver.finish(&sha256).map_err(|e| e.to_string())
    }
    .await;
    if result.is_err() {
        // FileReceiver is consumed by finish on success; on error it was moved
        // too, and the .part file was removed by finish. Nothing else to do.
    }
    result
}

async fn close_gracefully(conn: &quinn::Connection) {
    // Give buffered control messages a moment to flush before closing.
    tokio::time::sleep(Duration::from_millis(60)).await;
    conn.close(0u32.into(), b"done");
}

fn new_session_id() -> String {
    let mut b = [0u8; 16];
    use rand_core::RngCore;
    rand_core::OsRng.fill_bytes(&mut b);
    hex::encode(b)
}

fn apply_input(
    input: &mut dyn Input,
    monitor: &MonitorInfo,
    event: &InputEvent,
    granted: Permissions,
) -> Option<&'static str> {
    match event {
        InputEvent::MouseMove { x, y } => {
            if !granted.contains(Permissions::MOUSE) {
                return Some("permission_denied");
            }
            let _ = input.mouse_move(monitor, *x, *y);
        }
        InputEvent::MouseButton { button, pressed } => {
            if !granted.contains(Permissions::MOUSE) {
                return Some("permission_denied");
            }
            let _ = input.mouse_button(*button, *pressed);
        }
        InputEvent::MouseScroll { dx, dy } => {
            if !granted.contains(Permissions::MOUSE) {
                return Some("permission_denied");
            }
            let _ = input.scroll(*dx, *dy);
        }
        InputEvent::Key { key, pressed } => {
            if !granted.contains(Permissions::KEYBOARD) {
                return Some("permission_denied");
            }
            let _ = input.key(*key, *pressed);
        }
        InputEvent::Text { text } => {
            if !granted.contains(Permissions::KEYBOARD) {
                return Some("permission_denied");
            }
            // The platform backend injects Unicode text directly (X11 dynamic
            // keysym remapping, Windows KEYEVENTF_UNICODE). Text is capped so a
            // single message cannot flood the input queue.
            let capped: String = text.chars().take(1024).collect();
            if input.text(&capped).is_err() {
                // Fallback for backends without direct text injection.
                for ch in capped.chars() {
                    if let Some((key, shift)) = crate::textmap::ascii_to_key(ch) {
                        if shift {
                            let _ = input.key(lrd_proto::Key::ShiftLeft, true);
                        }
                        let _ = input.key(key, true);
                        let _ = input.key(key, false);
                        if shift {
                            let _ = input.key(lrd_proto::Key::ShiftLeft, false);
                        }
                    }
                }
            }
        }
    }
    None
}

enum CaptureCmd {
    SelectMonitor(MonitorInfo),
    Quality(QualityUpdate),
    Stop,
}

/// Clears the per-session "file transfer busy" flag when dropped.
struct FileBusyGuard(Arc<AtomicBool>);

impl Drop for FileBusyGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

#[allow(clippy::too_many_arguments)]
fn capture_loop(
    conn: quinn::Connection,
    mut capture: Box<dyn Capture>,
    mut monitor: MonitorInfo,
    codec: Codec,
    max_fps: u32,
    target_quality: u8,
    bitrate_cap_kbps: u32,
    stop: Arc<AtomicBool>,
    cmd_rx: mpsc::Receiver<CaptureCmd>,
) {
    let mut differ = FrameDiffer::new();
    let mut quality = target_quality.clamp(10, 95);
    let mut scale: u32 = 1;
    let mut fps = max_fps.clamp(1, 120);
    let mut bitrate_cap = bitrate_cap_kbps.max(256);
    let mut frame_id = 0u32;
    let mut sent_chunks = 0u64;
    let mut dropped_chunks = 0u64;
    let mut bytes_window = 0u64;
    let mut frames_window = 0u32;
    let mut encode_ms_ema = 0.0f64;
    let mut last_adapt = Instant::now();
    let mut next_frame = Instant::now();
    let mut consecutive_errors = 0u32;

    while !stop.load(Ordering::Relaxed) {
        loop {
            match cmd_rx.try_recv() {
                Ok(CaptureCmd::Stop) => return,
                Ok(CaptureCmd::SelectMonitor(m)) => {
                    monitor = m;
                    differ.reset();
                }
                Ok(CaptureCmd::Quality(q)) => {
                    if let Some(v) = q.max_fps {
                        fps = v.clamp(1, 120);
                    }
                    if let Some(v) = q.max_bitrate_kbps {
                        bitrate_cap = v.clamp(256, 200_000);
                    }
                    if let Some(v) = q.jpeg_quality {
                        quality = v.clamp(10, 95);
                    }
                    if let Some(v) = q.scale {
                        scale = if v >= 0.99 {
                            1
                        } else if v >= 0.49 {
                            2
                        } else {
                            4
                        };
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => return,
            }
        }
        let now = Instant::now();
        if now < next_frame {
            std::thread::sleep((next_frame - now).min(Duration::from_millis(10)));
            continue;
        }
        next_frame = Instant::now() + Duration::from_secs_f64(1.0 / fps as f64);

        let t0 = Instant::now();
        let frame = match capture.capture(monitor.id) {
            Ok(f) => {
                consecutive_errors = 0;
                f
            }
            Err(e) => {
                consecutive_errors += 1;
                if consecutive_errors == 1 || consecutive_errors.is_multiple_of(20) {
                    eprintln!("host: capture error: {e}");
                }
                differ.reset();
                std::thread::sleep(Duration::from_millis(200));
                continue;
            }
        };
        if !differ.is_changed(&frame) {
            continue;
        }
        let scaled = downscale(&frame, scale);
        let payload = match encode(codec, &scaled, quality) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("host: encode error: {e}");
                continue;
            }
        };
        let encode_ms = t0.elapsed().as_secs_f64() * 1000.0;
        encode_ms_ema = if encode_ms_ema == 0.0 {
            encode_ms
        } else {
            encode_ms_ema * 0.9 + encode_ms * 0.1
        };

        let header = VideoChunkHeader {
            codec,
            monitor_id: monitor.id as u16,
            width: scaled.width as u16,
            height: scaled.height as u16,
            frame_id,
            chunk_index: 0,
            chunk_count: 0,
            timestamp_us: now_us(),
            keyframe: true,
        };
        let chunks = fragment_frame(header, &payload);
        for chunk in &chunks {
            sent_chunks += 1;
            if conn.send_datagram(chunk.clone().into()).is_err() {
                dropped_chunks += 1;
            }
        }
        bytes_window += payload.len() as u64;
        frames_window += 1;
        frame_id = frame_id.wrapping_add(1);

        // Adaptive control once per second.
        if last_adapt.elapsed() >= Duration::from_secs(1) {
            let sent = sent_chunks.max(1);
            let drop_ratio = dropped_chunks as f64 / sent as f64;
            let actual_kbps =
                (bytes_window as f64 * 8.0 / 1000.0) / last_adapt.elapsed().as_secs_f64();
            let over_budget = actual_kbps > bitrate_cap as f64;
            if drop_ratio > 0.02 || over_budget {
                quality = quality.saturating_sub(10).max(30);
                if (over_budget || drop_ratio > 0.10) && scale < 4 && quality <= 40 {
                    scale *= 2;
                    differ.reset();
                }
                if drop_ratio > 0.05 {
                    fps = ((fps as f64) * 0.85).round().max(10.0) as u32;
                }
            } else if dropped_chunks == 0 {
                if quality < target_quality {
                    quality = (quality + 4).min(target_quality);
                } else if scale > 1 && actual_kbps < bitrate_cap as f64 * 0.5 {
                    scale /= 2;
                    differ.reset();
                }
            }
            if frames_window > 0 && std::env::var("LRD_VERBOSE").is_ok() {
                eprintln!(
                    "host: {frames_window} fps, {:.0} kbps, q={quality}, scale={scale}, encode={encode_ms_ema:.1}ms, dropped={dropped_chunks}",
                    actual_kbps
                );
            }
            sent_chunks = 0;
            dropped_chunks = 0;
            bytes_window = 0;
            frames_window = 0;
            last_adapt = Instant::now();
        }
    }
}

fn share_dir_for(cfg: &Config, paths: &Paths) -> std::path::PathBuf {
    cfg.share_dir
        .as_ref()
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| paths.share_dir())
}

fn list_share(dir: &std::path::Path) -> Vec<RemoteFileEntry> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for ent in rd.flatten().take(2000) {
        let Ok(ft) = ent.file_type() else { continue };
        if !ft.is_file() {
            continue;
        }
        let name = ent.file_name().to_string_lossy().to_string();
        if crate::files::sanitize_file_name(&name).is_err() {
            continue;
        }
        let Ok(meta) = ent.metadata() else { continue };
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        out.push(RemoteFileEntry {
            name,
            size: meta.len(),
            modified,
        });
        if out.len() >= 500 {
            break;
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Resolve a requested share file name to a path inside `dir`. Rejects
/// traversal, absolute paths, reserved names and anything that is not a
/// regular file after canonicalization.
fn resolve_shared_file(dir: &std::path::Path, name: &str) -> Result<std::path::PathBuf, String> {
    let safe = crate::files::sanitize_file_name(name).map_err(|e| e.to_string())?;
    let canonical_dir =
        std::fs::canonicalize(dir).map_err(|_| "share folder is not available".to_string())?;
    let candidate = canonical_dir.join(&safe);
    let canonical = std::fs::canonicalize(&candidate).map_err(|_| "file_not_found".to_string())?;
    if !canonical.starts_with(&canonical_dir) {
        return Err("invalid_name".into());
    }
    if !canonical.is_file() {
        return Err("not_a_file".into());
    }
    Ok(canonical)
}

/// Pairing code a controller must enter to pair with this device.
pub fn code_for_pairing(host_id: &str, controller_id: &str) -> String {
    lrd_crypto::pairing_code(host_id, controller_id)
}

/// Build a default approval request printer for the CLI.
pub fn describe_approval(req: &ApprovalRequest) -> String {
    let mut s = format!(
        "{}\n  device: {} ({})\n  from: {}\n  requested permissions: {}\n",
        req.message,
        req.device_name,
        req.device_id,
        req.addr,
        req.permissions.names().join(", ")
    );
    if let Some(code) = &req.pairing_code {
        s.push_str(&format!("  pairing code: {code}\n"));
    }
    s
}

pub fn auth_kind_name(auth: &AuthRequest) -> &'static str {
    match auth {
        AuthRequest::Approval => "approval",
        AuthRequest::Password { .. } => "password",
        AuthRequest::Pair { .. } => "pairing",
    }
}

pub fn request_summary(request: &SessionRequest) -> String {
    format!(
        "fps={} bitrate={}kbps permissions={}",
        request.max_fps,
        request.max_bitrate_kbps,
        request.permissions.names().join(",")
    )
}
