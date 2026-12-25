//! Host (controlled) side session engine.

use crate::auth::{
    commit_auth, plan_auth, ApprovalRequest, Approver, AuthDecision, AuthPlan, RateLimiter,
};
use crate::config::{unix_now, Config, Paths};
use crate::files::{sanitize_file_name, unique_destination, FileReceiver, MAX_FILE_SIZE};
use crate::log::{AuditLog, HistoryEntry};
use lrd_codec::{downscale, encode, supported_codecs, FrameDiffer};
use lrd_crypto::Identity;
use lrd_net::transport::send_msg;
use lrd_net::{peer_device_id, Endpoint, LineReader, SessionChannel};
use lrd_platform::{self, Capture, Input, Platform, PlatformError};
use lrd_proto::{
    fragment_frame, now_us, AuthRequest, Codec, ControlMessage, InputEvent, MonitorInfo, PeerInfo,
    Permissions, QualityUpdate, RawFrame, RemoteFileEntry, SessionRequest, VideoChunkHeader,
    FILE_PREAMBLE_LEN, MAX_CHAT_BYTES, MAX_RESOLUTION, MIN_RESOLUTION, PROTOCOL_VERSION,
};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;
use tokio::sync::{oneshot, Notify, Semaphore};

/// Upper bound of simultaneous interactive approval prompts.
pub const MAX_PENDING_APPROVALS: usize = 4;
/// Maximum time a local user has to answer an approval prompt.
pub const APPROVAL_TIMEOUT: Duration = Duration::from_secs(60);
/// Maximum simultaneous connections accepted by the host.
pub const MAX_CONNECTIONS: usize = 16;

pub type BackendFactory = Arc<dyn Fn() -> Result<Platform, PlatformError> + Send + Sync>;

/// Which capture backend the host uses. `Synthetic` and `Factory` exist for
/// automated tests and diagnostics only.
#[derive(Clone)]
pub enum BackendChoice {
    Native,
    Synthetic { width: u32, height: u32 },
    Factory(BackendFactory),
}

impl std::fmt::Debug for BackendChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BackendChoice::Native => write!(f, "Native"),
            BackendChoice::Synthetic { width, height } => {
                write!(f, "Synthetic {{ width: {width}, height: {height} }}")
            }
            BackendChoice::Factory(_) => write!(f, "Factory(..)"),
        }
    }
}

impl BackendChoice {
    fn is_native(&self) -> bool {
        matches!(self, BackendChoice::Native)
    }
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
    /// the host refreshes its policy from this value before each connection,
    /// before committing an authentication decision and on every policy
    /// tick, and writes trust changes back into it.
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
    /// Shared with capture threads: true while privacy mode is enabled.
    privacy: Arc<AtomicBool>,
}

fn emit(events: &Option<HostEventSink>, ev: HostEvent) {
    if let Some(sink) = events {
        sink(ev);
    }
}

impl HostShared {
    /// Merge policy changes made by the UI into the host snapshot. Caller
    /// holds the `HostShared` mutex; the live lock is taken and released
    /// while holding it. Lock order is always shared -> live in this module
    /// after the initial `refresh_cfg` takes them separately.
    fn sync_live_locked(&mut self) {
        if let Some(live) = &self.live_cfg {
            let fresh = live.lock().unwrap().clone();
            self.cfg = fresh;
        }
        self.privacy.store(self.cfg.privacy_mode, Ordering::Relaxed);
    }

    /// Persist trust changes by merging them into the live configuration so
    /// UI policy changes are preserved.
    fn save_locked(&self) {
        if let Some(live) = &self.live_cfg {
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
        let mut s = shared.lock().unwrap();
        s.cfg = fresh;
        s.privacy.store(s.cfg.privacy_mode, Ordering::Relaxed);
    }
}

fn open_backend(choice: &BackendChoice) -> Result<Platform, PlatformError> {
    match choice {
        BackendChoice::Native => lrd_platform::open(),
        BackendChoice::Synthetic { width, height } => {
            Ok(lrd_platform::synthetic::platform(*width, *height))
        }
        BackendChoice::Factory(f) => f(),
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
    let shutting_down = Arc::new(AtomicBool::new(false));
    let shutdown_notify = Arc::new(Notify::new());
    let privacy = Arc::new(AtomicBool::new(opts.cfg.privacy_mode));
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
        privacy,
    }));
    // Bound concurrent connections so a flood cannot spawn unbounded tasks and
    // capture threads. Extra handshakes are refused immediately.
    let conn_slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let approval_slots = Arc::new(Semaphore::new(MAX_PENDING_APPROVALS));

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
                let approvals = approval_slots.clone();
                let sd = shutting_down.clone();
                let notify = shutdown_notify.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    match tokio::time::timeout(Duration::from_secs(10), incoming).await {
                        Ok(Ok(conn)) => {
                            if let Err(e) = handle_connection(conn, shared, approvals, sd, notify).await {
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
    shutting_down.store(true, Ordering::SeqCst);
    shutdown_notify.notify_waiters();
    endpoint.endpoint.close(0u32.into(), b"shutdown");
    let _ = tokio::time::timeout(Duration::from_secs(3), endpoint.endpoint.wait_idle()).await;
    Ok(())
}

async fn handle_connection(
    conn: quinn::Connection,
    shared: Arc<Mutex<HostShared>>,
    approvals: Arc<Semaphore>,
    shutting_down: Arc<AtomicBool>,
    shutdown_notify: Arc<Notify>,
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
    // Validate request fields before any allocation or backend work.
    if !request.permissions.is_valid() {
        audit.security(
            "bad_request",
            Some(&peer_id),
            Some(&peer.name),
            Some(&addr_key),
            Some("invalid permission bits"),
        );
        let _ = send_control(
            &send,
            &ControlMessage::Error {
                code: "bad_request".into(),
                message: "request contains invalid permission bits".into(),
            },
        )
        .await;
        close_gracefully(&conn).await;
        return Ok(());
    }
    if let Some((w, h)) = request.monitor_resolution {
        if !(MIN_RESOLUTION..=MAX_RESOLUTION).contains(&w)
            || !(MIN_RESOLUTION..=MAX_RESOLUTION).contains(&h)
        {
            let _ = send_control(
                &send,
                &ControlMessage::Error {
                    code: "bad_request".into(),
                    message: "requested monitor resolution is out of range".into(),
                },
            )
            .await;
            close_gracefully(&conn).await;
            return Ok(());
        }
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
    let backend_choice = { shared.lock().unwrap().backend.clone() };
    let mut platform = match open_backend(&backend_choice) {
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
            s.cfg.is_trusted(&peer_id, unix_now()).is_none(),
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
    // Step 1: non-interactive policy decision under a short lock. No user
    // interaction happens while the host mutex is held.
    let (plan, snapshot, was_trusted) = {
        let mut guard = shared.lock().unwrap();
        guard.sync_live_locked();
        let own_id = guard.identity.device_id();
        let HostShared { cfg, limiter, .. } = &mut *guard;
        let was_trusted = cfg.is_trusted(&peer_id, unix_now()).is_some();
        let (plan, snapshot) = plan_auth(
            cfg, limiter, &own_id, ip, &peer_id, &peer.name, &addr_key, &auth,
        );
        (plan, snapshot, was_trusted)
    };

    // Step 2: interactive approval without holding any lock.
    let mut deny_override: Option<(&'static str, String)> = None;
    let approved = match &plan {
        AuthPlan::NeedsApproval { request, .. } => {
            if shutting_down.load(Ordering::SeqCst) {
                deny_override = Some(("host_shutting_down", "the host is shutting down".into()));
                None
            } else {
                match approvals.clone().try_acquire_owned() {
                    Err(_) => {
                        deny_override = Some((
                            "too_many_pending_approvals",
                            "too many approval requests are pending; try again later".into(),
                        ));
                        None
                    }
                    Ok(permit) => {
                        let approver = shared.lock().unwrap().approver.clone();
                        let req = request.clone();
                        let mut handle = tokio::task::spawn_blocking(move || {
                            // Keep the semaphore permit until the blocking
                            // prompt really ends, so abandoned prompts cannot
                            // pile up without bound.
                            let _permit = permit;
                            approver.approve(&req)
                        });
                        let mut reason: Option<(&'static str, String)> = None;
                        let result = tokio::select! {
                            res = &mut handle => res.unwrap_or(false),
                            _ = conn.closed() => {
                                reason = Some(("connection_closed", "the controller disconnected while waiting for approval".into()));
                                false
                            }
                            _ = shutdown_notify.notified() => {
                                reason = Some(("host_shutting_down", "the host is shutting down".into()));
                                false
                            }
                            _ = tokio::time::sleep(APPROVAL_TIMEOUT) => {
                                reason = Some(("approval_timeout", "the host did not answer the approval request in time".into()));
                                false
                            }
                        };
                        if let Some(r) = reason {
                            deny_override = Some(r);
                        }
                        Some(result)
                    }
                }
            }
        }
        _ => None,
    };

    // Step 3: commit under a short lock, re-validating against the live
    // configuration so changes made during the prompt are respected.
    let decision = {
        let mut guard = shared.lock().unwrap();
        guard.sync_live_locked();
        let decision = if let Some((code, message)) = deny_override {
            AuthDecision::Deny {
                code: code.to_string(),
                message,
            }
        } else if shutting_down.load(Ordering::SeqCst) {
            AuthDecision::Deny {
                code: "host_shutting_down".into(),
                message: "the host is shutting down".into(),
            }
        } else {
            let HostShared { cfg, limiter, .. } = &mut *guard;
            commit_auth(
                cfg,
                limiter,
                ip,
                &peer_id,
                &peer.name,
                &addr_key,
                &auth,
                plan,
                &snapshot,
                approved,
                unix_now(),
            )
        };
        guard.save_locked();
        decision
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
    let active_monitor = Arc::new(Mutex::new(monitor.clone()));
    let privacy = shared.lock().unwrap().privacy.clone();
    let resolution_fn = platform.set_resolution.take();
    let capture_thread = {
        let conn = conn.clone();
        let stop = stop.clone();
        let active_monitor = active_monitor.clone();
        let privacy = privacy.clone();
        std::thread::Builder::new()
            .name("lrd-capture".into())
            .spawn(move || {
                capture_loop(
                    conn,
                    capture,
                    active_monitor,
                    privacy,
                    resolution_fn,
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
    let mut last_input_error: Option<(String, String)> = None;
    let end_reason: String;

    // Single active file transfer per session. A transfer id is bound to
    // its data stream through a 16-byte preamble; the slot stays occupied
    // until the transfer task really finishes (success, error or cancel).
    let (transfer_done_tx, mut transfer_done_rx) = tokio::sync::mpsc::channel::<TransferEvent>(8);
    let mut active_transfer: Option<ActiveTransfer> = None;

    let mut clip_tick = tokio::time::interval(Duration::from_millis(600));
    clip_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // Re-check the live configuration and shutdown state so blocking a
    // device, revoking trust or stopping the host ends the session promptly.
    let mut policy_tick = tokio::time::interval(Duration::from_millis(600));
    policy_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            _ = policy_tick.tick() => {
                if shutting_down.load(Ordering::SeqCst) {
                    end_reason = "host shutting down".into();
                    break;
                }
                {
                    let mut s = shared.lock().unwrap();
                    s.sync_live_locked();
                }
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
            ev = transfer_done_rx.recv() => {
                if let Some(ev) = ev {
                    match ev {
                        TransferEvent::Cleared { transfer_id } => {
                            if active_transfer.as_ref().map(|t| t.id) == Some(transfer_id) {
                                active_transfer = None;
                            }
                        }
                        TransferEvent::Done { transfer_id, kind, name, size, result } => {
                            if active_transfer.as_ref().map(|t| t.id) == Some(transfer_id) {
                                active_transfer = None;
                            }
                            let (ok, reason) = match &result {
                                Ok(dest) => {
                                    match kind {
                                        TransferKind::Upload => {
                                            audit.security("file_received", Some(&peer_id), Some(&peer.name), Some(&addr_key), Some(&format!("size={size}")));
                                            eprintln!("host: file saved to {}", dest.display());
                                            emit(&events, HostEvent::FileReceived {
                                                name: name.clone(),
                                                size,
                                                dir: dest.parent().map(|p| p.display().to_string()).unwrap_or_default(),
                                            });
                                        }
                                        TransferKind::Download => {
                                            audit.security("file_sent", Some(&peer_id), Some(&peer.name), Some(&addr_key), Some(&format!("size={size}")));
                                            emit(&events, HostEvent::FileSent { name: name.clone(), size });
                                        }
                                    }
                                    (true, None)
                                }
                                Err(e) => {
                                    let event_name = if kind == TransferKind::Upload { "file_receive_failed" } else { "file_send_failed" };
                                    audit.security(event_name, Some(&peer_id), Some(&peer.name), Some(&addr_key), Some(e));
                                    emit(&events, HostEvent::FileFailed { name: name.clone(), reason: e.clone() });
                                    (false, Some(e.clone()))
                                }
                            };
                            let _ = send_control(&send, &ControlMessage::FileDone { transfer_id, ok, reason }).await;
                        }
                    }
                }
            }
            _ = clip_tick.tick(), if clipboard_allowed => {
                if let Some(clip) = clipboard.as_mut() {
                    if let Ok(Some(text)) = clip.get_text() {
                        if Some(&text) != last_clipboard.as_ref()
                            && !text.is_empty()
                            && text.len() <= 4 * 1024 * 1024
                        {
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
                        let mon = active_monitor.lock().unwrap().clone();
                        match apply_input(input, &mon, &event, granted) {
                            Ok(()) => {
                                last_input_error = None;
                            }
                            Err(failure) => {
                                let key = (failure.code.to_string(), failure.message.clone());
                                if last_input_error.as_ref() != Some(&key) {
                                    last_input_error = Some(key);
                                    let _ = send_control(&send, &ControlMessage::Error {
                                        code: failure.code.to_string(),
                                        message: failure.message,
                                    }).await;
                                }
                            }
                        }
                    }
                    ControlMessage::ReleaseInput => {
                        if let Err(e) = input.release_all() {
                            let failure = map_input_error(e);
                            let _ = send_control(&send, &ControlMessage::Error {
                                code: failure.code.to_string(),
                                message: failure.message,
                            }).await;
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
                            let _ = send_control(&send, &ControlMessage::Error { code: "clipboard_unavailable".into(), message: "clipboard integration is not available on this host".into() }).await;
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
                        } else {
                            let _ = send_control(&send, &ControlMessage::Error { code: "clipboard_too_large".into(), message: "clipboard text is too large".into() }).await;
                        }
                    }
                    ControlMessage::Chat { text } => {
                        let flat: String = text.lines().take(50).collect::<Vec<_>>().join(" ");
                        let flat = truncate_utf8(&flat, MAX_CHAT_BYTES);
                        println!("\n[chat from {}]: {}\n", peer.name, flat);
                        emit(&events, HostEvent::Chat { name: peer.name.clone(), text: flat });
                    }
                    ControlMessage::SelectMonitor { id } => {
                        if !granted.contains(Permissions::DISPLAY) {
                            send_permission_denied(&send, "display permission is not granted").await;
                        } else {
                            // Refresh the monitor list from the capture thread
                            // so removals and topology changes are noticed.
                            let list = capture_cmd(
                                &cmd_tx,
                                CaptureCmd::Enumerate,
                                Duration::from_secs(3),
                            ).await;
                            match list {
                                Ok(list) => match list.into_iter().find(|m| m.id == id) {
                                    Some(m) => {
                                        let _ = cmd_tx.send(CaptureCmd::SelectMonitor(m.clone()));
                                        *active_monitor.lock().unwrap() = m.clone();
                                        let _ = send_control(&send, &ControlMessage::SessionStarted {
                                            session_id: session_id.clone(),
                                            codec,
                                            monitor: m.clone(),
                                            width: m.width,
                                            height: m.height,
                                        }).await;
                                    }
                                    None => {
                                        let _ = send_control(&send, &ControlMessage::Error { code: "no_such_monitor".into(), message: format!("monitor {id} does not exist") }).await;
                                    }
                                },
                                Err(e) => {
                                    let _ = send_control(&send, &ControlMessage::Error { code: "capture_unavailable".into(), message: e }).await;
                                }
                            }
                        }
                    }
                    ControlMessage::SetQuality { quality } => {
                        if granted.contains(Permissions::DISPLAY) {
                            let _ = cmd_tx.send(CaptureCmd::Quality(quality));
                        } else {
                            send_permission_denied(&send, "display permission is not granted").await;
                        }
                    }
                    ControlMessage::SetResolution { width, height } => {
                        if !granted.contains(Permissions::DISPLAY) {
                            send_permission_denied(&send, "display permission is not granted").await;
                        } else if !(MIN_RESOLUTION..=MAX_RESOLUTION).contains(&width)
                            || !(MIN_RESOLUTION..=MAX_RESOLUTION).contains(&height)
                        {
                            let _ = send_control(&send, &ControlMessage::Error {
                                code: "invalid_resolution".into(),
                                message: format!("resolution must be between {MIN_RESOLUTION} and {MAX_RESOLUTION}"),
                            }).await;
                        } else {
                            let current = active_monitor.lock().unwrap().clone();
                            match capture_cmd(
                                &cmd_tx,
                                |reply| CaptureCmd::Resolution { monitor_id: current.id, width, height, reply },
                                Duration::from_secs(12),
                            ).await {
                                Ok(Ok(m)) => {
                                    *active_monitor.lock().unwrap() = m.clone();
                                    audit.security("resolution_changed", Some(&peer_id), Some(&peer.name), Some(&addr_key), Some(&format!("monitor={} {width}x{height}", m.id)));
                                    let _ = send_control(&send, &ControlMessage::SessionStarted {
                                        session_id: session_id.clone(),
                                        codec,
                                        monitor: m.clone(),
                                        width: m.width,
                                        height: m.height,
                                    }).await;
                                }
                                Ok(Err((code, message))) => {
                                    let _ = send_control(&send, &ControlMessage::Error { code: code.to_string(), message }).await;
                                }
                                Err(e) => {
                                    let _ = send_control(&send, &ControlMessage::Error { code: "resolution_failed".into(), message: e }).await;
                                }
                            }
                        }
                    }
                    ControlMessage::LockRemote => {
                        if !granted.contains(Permissions::SYSTEM) {
                            send_permission_denied(&send, "system permission is not granted").await;
                        } else {
                            let res = if backend_choice.is_native() {
                                lrd_platform::lock_workstation()
                            } else {
                                Ok(())
                            };
                            if let Err(e) = res {
                                let _ = send_control(&send, &ControlMessage::Error { code: "lock_failed".into(), message: e.to_string() }).await;
                            } else {
                                audit.security("remote_lock", Some(&peer_id), Some(&peer.name), Some(&addr_key), None);
                            }
                        }
                    }
                    ControlMessage::FileOffer { transfer_id, name, size, offset, sha256 } => {
                        if !granted.contains(Permissions::FILE_TRANSFER) {
                            let _ = send_control(&send, &ControlMessage::FileReject { transfer_id, reason: "permission_denied".into() }).await;
                        } else if offset != 0 {
                            let _ = send_control(&send, &ControlMessage::FileReject { transfer_id, reason: "resume_not_supported".into() }).await;
                        } else if size > MAX_FILE_SIZE {
                            let _ = send_control(&send, &ControlMessage::FileReject { transfer_id, reason: "file_too_large".into() }).await;
                        } else if sanitize_file_name(&name).is_err() {
                            let _ = send_control(&send, &ControlMessage::FileReject { transfer_id, reason: "invalid_name".into() }).await;
                        } else if active_transfer.as_ref().map(|t| t.id) == Some(transfer_id) {
                            let _ = send_control(&send, &ControlMessage::FileReject { transfer_id, reason: "duplicate_transfer_id".into() }).await;
                        } else if active_transfer.is_some() {
                            let _ = send_control(&send, &ControlMessage::FileReject { transfer_id, reason: "transfer_in_progress".into() }).await;
                        } else {
                            let (receive_dir, enabled) = {
                                let s = shared.lock().unwrap();
                                (
                                    s.cfg.receive_dir.as_ref().map(PathBuf::from).unwrap_or_else(|| s.paths.receive_dir()),
                                    s.cfg.file_transfer_enabled,
                                )
                            };
                            if !enabled {
                                let _ = send_control(&send, &ControlMessage::FileReject { transfer_id, reason: "file_transfer_disabled".into() }).await;
                            } else {
                                // Preflight: verify the destination directory is usable and
                                // the name is acceptable before accepting the offer.
                                let pre = {
                                    let dir = receive_dir.clone();
                                    let n = name.clone();
                                    tokio::task::spawn_blocking(move || unique_destination(&dir, &n)).await
                                };
                                match pre {
                                    Ok(Ok(_)) => {
                                        let cancel = Arc::new(AtomicBool::new(false));
                                        let task = {
                                            let conn2 = conn.clone();
                                            let events_tx = transfer_done_tx.clone();
                                            let dir = receive_dir.clone();
                                            let name2 = name.clone();
                                            let sha = sha256.clone();
                                            let cancel2 = cancel.clone();
                                            tokio::spawn(async move {
                                                let result = receive_file(
                                                    conn2,
                                                    &dir,
                                                    &name2,
                                                    size,
                                                    &sha,
                                                    transfer_id,
                                                    cancel2,
                                                ).await;
                                                let _ = events_tx.send(TransferEvent::Done {
                                                    transfer_id,
                                                    kind: TransferKind::Upload,
                                                    name: name2,
                                                    size,
                                                    result,
                                                }).await;
                                            })
                                        };
                                        if send_control(&send, &ControlMessage::FileAccept { transfer_id, offset: 0 }).await {
                                            active_transfer = Some(ActiveTransfer { id: transfer_id, kind: TransferKind::Upload, cancel, task });
                                        } else {
                                            cancel.store(true, Ordering::SeqCst);
                                            task.abort();
                                        }
                                    }
                                    Ok(Err(e)) => {
                                        let reason = match &e {
                                            crate::files::FileError::InvalidName(_) => "invalid_name".to_string(),
                                            crate::files::FileError::TooLarge => "file_too_large".to_string(),
                                            crate::files::FileError::Io(_) => "destination_unavailable".to_string(),
                                            other => other.to_string(),
                                        };
                                        let _ = send_control(&send, &ControlMessage::FileReject { transfer_id, reason }).await;
                                    }
                                    Err(_) => {
                                        let _ = send_control(&send, &ControlMessage::FileReject { transfer_id, reason: "destination_unavailable".into() }).await;
                                    }
                                }
                            }
                        }
                    }
                    ControlMessage::FileListRequest { transfer_id } => {
                        let allowed = granted.contains(Permissions::FILE_TRANSFER)
                            && shared.lock().unwrap().cfg.file_transfer_enabled;
                        if !allowed {
                            let _ = send_control(&send, &ControlMessage::FileReject {
                                transfer_id,
                                reason: "permission_denied".into(),
                            }).await;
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
                            let _ = send_control(&send, &ControlMessage::FileReject {
                                transfer_id,
                                reason: "permission_denied".into(),
                            }).await;
                        } else if active_transfer.as_ref().map(|t| t.id) == Some(transfer_id) {
                            let _ = send_control(&send, &ControlMessage::FileReject { transfer_id, reason: "duplicate_transfer_id".into() }).await;
                        } else if active_transfer.is_some() {
                            let _ = send_control(&send, &ControlMessage::FileReject { transfer_id, reason: "transfer_in_progress".into() }).await;
                        } else {
                            let dir = {
                                let s = shared.lock().unwrap();
                                share_dir_for(&s.cfg, &s.paths)
                            };
                            let cancel = Arc::new(AtomicBool::new(false));
                            let events_tx = transfer_done_tx.clone();
                            let task = {
                                let conn2 = conn.clone();
                                let send2 = send.clone();
                                let cancel2 = cancel.clone();
                                let name2 = name.clone();
                                tokio::spawn(async move {
                                    send_file_task(
                                        conn2,
                                        send2,
                                        dir,
                                        name2,
                                        transfer_id,
                                        cancel2,
                                        events_tx,
                                    ).await;
                                })
                            };
                            active_transfer = Some(ActiveTransfer { id: transfer_id, kind: TransferKind::Download, cancel, task });
                        }
                    }
                    ControlMessage::FileCancel { transfer_id } => {
                        if let Some(t) = active_transfer.as_ref() {
                            if t.id == transfer_id {
                                t.cancel.store(true, Ordering::SeqCst);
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
    if let Some(t) = active_transfer.take() {
        t.cancel.store(true, Ordering::SeqCst);
        t.task.abort();
    }
    stop.store(true, Ordering::SeqCst);
    let _ = cmd_tx.send(CaptureCmd::Stop);
    if let Err(e) = input.release_all() {
        eprintln!("host: release_all on disconnect failed: {e}");
    }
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

async fn send_permission_denied(send: &SendHandle, message: &str) {
    let _ = send_control(
        send,
        &ControlMessage::Error {
            code: "permission_denied".into(),
            message: message.to_string(),
        },
    )
    .await;
}

fn truncate_utf8(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TransferKind {
    Upload,
    Download,
}

enum TransferEvent {
    /// Clear the transfer slot without sending a control message (the task
    /// already sent FileReject or the connection is gone).
    Cleared { transfer_id: u64 },
    /// The transfer lifecycle ended; the control loop sends FileDone.
    Done {
        transfer_id: u64,
        kind: TransferKind,
        name: String,
        size: u64,
        result: Result<PathBuf, String>,
    },
}

struct ActiveTransfer {
    id: u64,
    #[allow(dead_code)]
    kind: TransferKind,
    cancel: Arc<AtomicBool>,
    task: tokio::task::JoinHandle<()>,
}

async fn capture_cmd<T>(
    cmd_tx: &mpsc::Sender<CaptureCmd>,
    make: impl FnOnce(oneshot::Sender<T>) -> CaptureCmd,
    timeout: Duration,
) -> Result<T, String> {
    let (tx, rx) = oneshot::channel();
    cmd_tx
        .send(make(tx))
        .map_err(|_| "capture thread stopped".to_string())?;
    tokio::time::timeout(timeout, rx)
        .await
        .map_err(|_| "capture thread did not answer".to_string())?
        .map_err(|_| "capture thread stopped".to_string())
}

/// Receive an uploaded file on the transfer stream identified by the 16-byte
/// transfer-id preamble. Returns the final path after SHA-256 verification.
async fn receive_file(
    conn: quinn::Connection,
    dir: &std::path::Path,
    name: &str,
    size: u64,
    sha256: &str,
    transfer_id: u64,
    cancel: Arc<AtomicBool>,
) -> Result<PathBuf, String> {
    // 1. Wait for the unidirectional stream (bounded, cancellable).
    let wait_deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    let mut uni = loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        let now = tokio::time::Instant::now();
        if now >= wait_deadline {
            return Err("timed out waiting for the file stream".into());
        }
        let step = (wait_deadline - now).min(Duration::from_millis(200));
        match tokio::time::timeout(step, conn.accept_uni()).await {
            Ok(Ok(uni)) => break uni,
            Ok(Err(e)) => return Err(e.to_string()),
            Err(_) => continue,
        }
    };
    // 2. Verify the transfer preamble so a stream can never be paired with the
    //    wrong offer.
    let mut preamble = [0u8; FILE_PREAMBLE_LEN];
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = uni.stop(2u32.into());
            return Err("cancelled".into());
        }
        let now = tokio::time::Instant::now();
        if now >= deadline {
            let _ = uni.stop(1u32.into());
            return Err("timed out reading the transfer preamble".into());
        }
        let step = (deadline - now).min(Duration::from_millis(200));
        match tokio::time::timeout(step, uni.read_exact(&mut preamble)).await {
            Ok(Ok(_)) => break,
            Ok(Err(e)) => return Err(format!("missing transfer preamble: {e}")),
            Err(_) => continue,
        }
    }
    match lrd_proto::decode_file_preamble(&preamble) {
        Some(id) if id == transfer_id => {}
        _ => {
            let _ = uni.stop(3u32.into());
            return Err("transfer_id_mismatch".into());
        }
    }
    // 3. Create the safe temporary receiver and read the content.
    let mut receiver = FileReceiver::new(dir, name, size).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut last_data = tokio::time::Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = uni.stop(2u32.into());
            return Err("cancelled".into());
        }
        if receiver.written >= receiver.size {
            break;
        }
        let remaining = receiver.size - receiver.written;
        let want = buf.len().min(remaining as usize);
        let read = tokio::time::timeout(Duration::from_secs(30), uni.read(&mut buf[..want])).await;
        match read {
            Ok(Ok(Some(n))) if n > 0 => {
                last_data = tokio::time::Instant::now();
                receiver.write_chunk(&buf[..n]).map_err(|e| e.to_string())?;
            }
            Ok(Ok(_)) => break,
            Ok(Err(e)) => return Err(e.to_string()),
            Err(_) => {
                if last_data.elapsed() > Duration::from_secs(30) {
                    let _ = uni.stop(1u32.into());
                    return Err("receive timed out".into());
                }
            }
        }
    }
    // 4. Make sure the sender finished and did not send more than offered.
    let mut extra = [0u8; 1];
    match tokio::time::timeout(Duration::from_secs(10), uni.read(&mut extra)).await {
        Ok(Ok(Some(_))) => {
            let _ = uni.stop(4u32.into());
            return Err("controller sent more data than offered".into());
        }
        Ok(Ok(None)) => {}
        Ok(Err(e)) => return Err(e.to_string()),
        Err(_) => {
            let _ = uni.stop(1u32.into());
            return Err("receive timed out".into());
        }
    }
    // 5. Verify checksum/size and finalize without overwriting a file.
    receiver.finish(sha256).map_err(|e| e.to_string())
}

/// Serve one download: resolve the requested share file, hash it off the
/// async thread, send FileGetOffer, then stream the content with the transfer
/// preamble. Errors before the offer become FileReject; errors after it are
/// reported through TransferEvent::Done.
async fn send_file_task(
    conn: quinn::Connection,
    send: SendHandle,
    dir: PathBuf,
    name: String,
    transfer_id: u64,
    cancel: Arc<AtomicBool>,
    events_tx: tokio::sync::mpsc::Sender<TransferEvent>,
) {
    let resolve_name = name.clone();
    let resolved =
        tokio::task::spawn_blocking(move || resolve_shared_file(&dir, &resolve_name)).await;
    let path = match resolved {
        Ok(Ok(path)) => path,
        Ok(Err(reason)) => {
            let _ = send_control(
                &send,
                &ControlMessage::FileReject {
                    transfer_id,
                    reason,
                },
            )
            .await;
            let _ = events_tx.send(TransferEvent::Cleared { transfer_id }).await;
            return;
        }
        Err(_) => {
            let _ = send_control(
                &send,
                &ControlMessage::FileReject {
                    transfer_id,
                    reason: "destination_unavailable".into(),
                },
            )
            .await;
            let _ = events_tx.send(TransferEvent::Cleared { transfer_id }).await;
            return;
        }
    };
    // Hash off the async runtime so the session stays responsive.
    let hash_path = path.clone();
    let hashed = tokio::task::spawn_blocking(move || {
        crate::files::sha256_file(&hash_path).map(|(size, sha)| (hash_path, size, sha))
    })
    .await;
    let (path, size, sha256) = match hashed {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => {
            let _ = send_control(
                &send,
                &ControlMessage::FileReject {
                    transfer_id,
                    reason: format!("cannot read file: {e}"),
                },
            )
            .await;
            let _ = events_tx.send(TransferEvent::Cleared { transfer_id }).await;
            return;
        }
        Err(_) => {
            let _ = send_control(
                &send,
                &ControlMessage::FileReject {
                    transfer_id,
                    reason: "destination_unavailable".into(),
                },
            )
            .await;
            let _ = events_tx.send(TransferEvent::Cleared { transfer_id }).await;
            return;
        }
    };
    if cancel.load(Ordering::Relaxed) {
        let _ = send_control(
            &send,
            &ControlMessage::FileReject {
                transfer_id,
                reason: "cancelled".into(),
            },
        )
        .await;
        let _ = events_tx.send(TransferEvent::Cleared { transfer_id }).await;
        return;
    }
    if !send_control(
        &send,
        &ControlMessage::FileGetOffer {
            transfer_id,
            name: name.clone(),
            size,
            sha256,
        },
    )
    .await
    {
        let _ = events_tx.send(TransferEvent::Cleared { transfer_id }).await;
        return;
    }
    // Open the stream, write the preamble and stream the file.
    let result: Result<PathBuf, String> = async {
        let mut uni = conn.open_uni().await.map_err(|e| e.to_string())?;
        let preamble = lrd_proto::encode_file_preamble(transfer_id);
        uni.write_all(&preamble).await.map_err(|e| e.to_string())?;
        let mut file = tokio::fs::File::open(&path)
            .await
            .map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; 64 * 1024];
        let mut sent = 0u64;
        loop {
            if cancel.load(Ordering::Relaxed) {
                let _ = uni.reset(2u32.into());
                return Err("cancelled".into());
            }
            let n = file.read(&mut buf).await.map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            sent = sent.saturating_add(n as u64);
            if sent > size {
                let _ = uni.reset(1u32.into());
                return Err("the file changed during the transfer".into());
            }
            uni.write_all(&buf[..n]).await.map_err(|e| e.to_string())?;
        }
        if sent != size {
            let _ = uni.reset(1u32.into());
            return Err("the file changed during the transfer".into());
        }
        uni.finish().map_err(|e| e.to_string())?;
        let stopped = tokio::time::timeout(Duration::from_secs(30), uni.stopped())
            .await
            .map_err(|_| "controller did not acknowledge the file stream".to_string())?;
        match stopped {
            Ok(None) => Ok(path),
            Ok(Some(code)) => Err(format!(
                "controller reset the transfer stream (code {code})"
            )),
            Err(e) => Err(e.to_string()),
        }
    }
    .await;
    let _ = events_tx
        .send(TransferEvent::Done {
            transfer_id,
            kind: TransferKind::Download,
            name,
            size,
            result,
        })
        .await;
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

struct InputFailure {
    code: &'static str,
    message: String,
}

fn map_input_error(e: PlatformError) -> InputFailure {
    match e {
        PlatformError::Unsupported(m) => InputFailure {
            code: "input_unsupported",
            message: m,
        },
        PlatformError::Permission(m) => InputFailure {
            code: "input_permission_denied",
            message: m,
        },
        PlatformError::NoSuchMonitor(id) => InputFailure {
            code: "input_failed",
            message: format!("monitor {id} is not available"),
        },
        PlatformError::Other(m) => InputFailure {
            code: "input_failed",
            message: m,
        },
    }
}

fn perm_denied(what: &str) -> InputFailure {
    InputFailure {
        code: "permission_denied",
        message: format!("{what} permission is not granted"),
    }
}

/// Apply one input event. Permission failures, unsupported operations and
/// native errors are all returned to the caller; held state is released when
/// an operation fails so keys/buttons can never stay stuck.
fn apply_input(
    input: &mut dyn Input,
    monitor: &MonitorInfo,
    event: &InputEvent,
    granted: Permissions,
) -> Result<(), InputFailure> {
    match event {
        InputEvent::MouseMove { x, y } => {
            if !granted.contains(Permissions::MOUSE) {
                return Err(perm_denied("mouse"));
            }
            input.mouse_move(monitor, *x, *y).map_err(|e| {
                let _ = input.release_all();
                map_input_error(e)
            })?;
        }
        InputEvent::MouseButton { button, pressed } => {
            if !granted.contains(Permissions::MOUSE) {
                return Err(perm_denied("mouse"));
            }
            input.mouse_button(*button, *pressed).map_err(|e| {
                let _ = input.release_all();
                map_input_error(e)
            })?;
        }
        InputEvent::MouseScroll { dx, dy } => {
            if !granted.contains(Permissions::MOUSE) {
                return Err(perm_denied("mouse"));
            }
            input.scroll(*dx, *dy).map_err(|e| {
                let _ = input.release_all();
                map_input_error(e)
            })?;
        }
        InputEvent::Key { key, pressed } => {
            if !granted.contains(Permissions::KEYBOARD) {
                return Err(perm_denied("keyboard"));
            }
            input.key(*key, *pressed).map_err(|e| {
                let _ = input.release_all();
                map_input_error(e)
            })?;
        }
        InputEvent::Text { text } => {
            if !granted.contains(Permissions::KEYBOARD) {
                return Err(perm_denied("keyboard"));
            }
            // The platform backend injects Unicode text directly (X11 dynamic
            // keysym remapping, Windows KEYEVENTF_UNICODE). Text is capped so a
            // single message cannot flood the input queue.
            let capped: String = text.chars().take(1024).collect();
            match input.text(&capped) {
                Ok(()) => {}
                Err(PlatformError::Unsupported(_)) => {
                    // Fallback for backends without direct text injection.
                    for ch in capped.chars() {
                        if let Some((key, shift)) = crate::textmap::ascii_to_key(ch) {
                            if shift {
                                if let Err(e) = input.key(lrd_proto::Key::ShiftLeft, true) {
                                    let _ = input.release_all();
                                    return Err(map_input_error(e));
                                }
                            }
                            let press = input.key(key, true);
                            let release = input.key(key, false);
                            if shift {
                                let _ = input.key(lrd_proto::Key::ShiftLeft, false);
                            }
                            if let Err(e) = press.and(release) {
                                let _ = input.release_all();
                                return Err(map_input_error(e));
                            }
                        }
                    }
                }
                Err(e) => {
                    let _ = input.release_all();
                    return Err(map_input_error(e));
                }
            }
        }
    }
    Ok(())
}

enum CaptureCmd {
    SelectMonitor(MonitorInfo),
    Quality(QualityUpdate),
    Stop,
    Enumerate(oneshot::Sender<Vec<MonitorInfo>>),
    Resolution {
        monitor_id: u32,
        width: u32,
        height: u32,
        reply: oneshot::Sender<Result<MonitorInfo, (&'static str, String)>>,
    },
}

#[allow(clippy::too_many_arguments)]
fn capture_loop(
    conn: quinn::Connection,
    mut capture: Box<dyn Capture>,
    active_monitor: Arc<Mutex<MonitorInfo>>,
    privacy: Arc<AtomicBool>,
    resolution_fn: Option<lrd_platform::ResolutionFn>,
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
    let mut was_private = false;

    while !stop.load(Ordering::Relaxed) {
        loop {
            match cmd_rx.try_recv() {
                Ok(CaptureCmd::Stop) => return,
                Ok(CaptureCmd::SelectMonitor(m)) => {
                    *active_monitor.lock().unwrap() = m;
                    differ.reset();
                }
                Ok(CaptureCmd::Enumerate(reply)) => {
                    let _ = reply.send(capture.monitors().unwrap_or_default());
                }
                Ok(CaptureCmd::Resolution {
                    monitor_id,
                    width,
                    height,
                    reply,
                }) => {
                    let res = perform_resolution(
                        &mut capture,
                        &active_monitor,
                        resolution_fn.as_ref(),
                        monitor_id,
                        width,
                        height,
                    );
                    if res.is_ok() {
                        differ.reset();
                    }
                    let _ = reply.send(res);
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
        let monitor = active_monitor.lock().unwrap().clone();

        let t0 = Instant::now();
        let private = privacy.load(Ordering::Relaxed);
        let frame = if private {
            if !was_private {
                differ.reset();
                was_private = true;
            }
            black_frame(monitor.width, monitor.height)
        } else {
            was_private = false;
            match capture.capture(monitor.id) {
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

fn perform_resolution(
    capture: &mut Box<dyn Capture>,
    active_monitor: &Arc<Mutex<MonitorInfo>>,
    resolution_fn: Option<&lrd_platform::ResolutionFn>,
    monitor_id: u32,
    width: u32,
    height: u32,
) -> Result<MonitorInfo, (&'static str, String)> {
    let current = active_monitor.lock().unwrap().clone();
    if current.id != monitor_id {
        return Err(("no_such_monitor", "the active monitor changed".into()));
    }
    let res = lrd_platform::set_monitor_resolution_with(monitor_id, width, height, resolution_fn);
    match res {
        Ok(()) => {}
        Err(PlatformError::Unsupported(m)) => {
            return Err(("resolution_unsupported", m));
        }
        Err(PlatformError::NoSuchMonitor(id)) => {
            return Err(("no_such_monitor", format!("monitor {id} does not exist")));
        }
        Err(e) => return Err(("resolution_failed", e.to_string())),
    }
    // Re-enumerate and verify the monitor really changed.
    let monitors = capture
        .monitors()
        .map_err(|e| ("resolution_failed", e.to_string()))?;
    let updated = monitors
        .into_iter()
        .find(|m| m.id == monitor_id)
        .ok_or(("no_such_monitor", "the monitor disappeared".to_string()))?;
    if updated.width != width || updated.height != height {
        return Err((
            "resolution_failed",
            format!(
                "the display server kept {}x{} instead of {width}x{height}",
                updated.width, updated.height
            ),
        ));
    }
    *active_monitor.lock().unwrap() = updated.clone();
    Ok(updated)
}

/// Solid opaque black RGBA frame used while privacy mode is enabled.
fn black_frame(width: u32, height: u32) -> RawFrame {
    let mut data = Vec::new();
    if let Some(len) = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
    {
        data.resize(len, 0);
        for px in data.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
    }
    RawFrame::new(width, height, data)
}

fn share_dir_for(cfg: &Config, paths: &Paths) -> PathBuf {
    cfg.share_dir
        .as_ref()
        .map(PathBuf::from)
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
fn resolve_shared_file(dir: &std::path::Path, name: &str) -> Result<PathBuf, String> {
    let safe = sanitize_file_name(name).map_err(|e| e.to_string())?;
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
