//! Background tasks for the graphical application: the controller session
//! loop (with bounded automatic reconnection), the host approval bridge and
//! small helpers shared by the UI layer. Nothing in this file touches the
//! Slint UI directly; all results are sent to the UI thread as [`UiMsg`].

use lrd_core::auth::{ApprovalRequest, Approver};
use lrd_core::client::{self, ClientError, ClientEvent, ConnectParams, Recording};
use lrd_core::config::{unix_now, Config, Paths};
use lrd_core::host::HostEvent;
use lrd_core::reconnect::ReconnectPolicy;
use lrd_crypto::Identity;
use lrd_platform::Clipboard;
use lrd_proto::{
    AuthRequest, Codec, ControlMessage, InputEvent, MonitorInfo, Permissions, QualityUpdate,
    RemoteFileEntry,
};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc as tmpsc;

pub const VIEWER_CONNECTING: i32 = 0;
pub const VIEWER_CONNECTED: i32 = 2;
pub const VIEWER_RECONNECTING: i32 = 3;
pub const VIEWER_ERROR: i32 = 4;

/// One row in the monitor list sent to the UI.
#[derive(Debug, Clone)]
pub struct MonitorRowData {
    pub id: u32,
    pub label: String,
}

/// Messages from background tasks to the UI thread.
#[derive(Debug)]
pub enum UiMsg {
    /// An event from the embedded host (session started/ended, chat, files).
    Host(HostEvent),
    HostStopped(Result<(), String>),
    /// Literal text toast (already formatted by the sender).
    Toast {
        text: String,
        error: bool,
    },
    /// Localized toast: `tr(lang, key)` plus optional `detail`.
    ToastKey {
        key: String,
        detail: String,
        error: bool,
    },
    /// Ask the UI to rebuild device/history/event lists.
    Refresh,
    /// Progress of the connect dialog.
    ConnectProgress {
        busy: bool,
        status_key: String,
        detail: String,
        error_key: String,
        code: Option<String>,
    },
    /// Result of probing a host device ID for pairing.
    PairProbed {
        gen: u64,
        peer_id: String,
    },
    /// A controller session is established. `gen` identifies the attempt.
    Connected {
        gen: u64,
        peer_id: String,
        peer_name: String,
        paired: bool,
        addr_key: String,
    },
    ViewerState {
        state: i32,
        status_key: String,
        detail: String,
        error_key: String,
        can_reconnect: bool,
    },
    ViewerInfo {
        peer_name: String,
        peer_id: String,
        perms: String,
        codec: String,
        session_id: String,
        monitors: Vec<MonitorRowData>,
        monitor_id: u32,
        monitor_name: String,
    },
    Resolution {
        width: u32,
        height: u32,
    },
    Stats {
        fps: f32,
        kbps: f32,
        rtt: f64,
        dropped: u64,
        decode_ms: f32,
    },
    Chat {
        who: String,
        text: String,
        mine: bool,
    },
    RemoteFiles(Vec<RemoteFileEntry>),
    Progress {
        text: String,
        frac: f32,
    },
    ClearProgress,
    Recording {
        active: bool,
        path: String,
    },
    /// The controller session ended and no more attempts are made.
    SessionClosed {
        reason: String,
    },
}

/// Latest decoded frame shared between the session task and the UI timer.
/// The RGBA image is converted into a Slint image on the network task so the
/// UI thread only swaps a handle.
pub struct FrameSlot {
    pub seq: u64,
    pub width: u32,
    pub height: u32,
    /// Raw RGBA8 pixels. Kept as plain bytes so the slot is `Send + Sync`
    /// and can be filled from the network task and read on the UI thread.
    pub data: Vec<u8>,
}

impl FrameSlot {
    pub fn store(&mut self, width: u32, height: u32, data: &[u8]) {
        let expected = (width as usize) * (height as usize) * 4;
        if data.len() != expected || width == 0 || height == 0 {
            return;
        }
        self.data.clear();
        self.data.extend_from_slice(data);
        self.width = width;
        self.height = height;
        self.seq = self.seq.wrapping_add(1);
    }
}

/// State shared with background tasks (must be Send + Sync).
pub struct Shared {
    pub identity: Identity,
    pub local_id: String,
    pub name: Mutex<String>,
    pub paths: Paths,
    pub ui_tx: mpsc::Sender<UiMsg>,
    pub slot: Arc<Mutex<Option<FrameSlot>>>,
    pub clipboard_on: AtomicBool,
    pub recording_allowed: AtomicBool,
}

impl Shared {
    pub fn send(&self, msg: UiMsg) {
        let _ = self.ui_tx.send(msg);
    }
    pub fn device_name(&self) -> String {
        self.name.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

/// How the controller authenticates to the host.
#[derive(Clone, Debug)]
pub enum AuthMode {
    Approval,
    Password(String),
    /// Pairing code derived from both device IDs. The peer ID is taken from
    /// `ConnectSpec::expected_device_id` or probed before connecting.
    Pair,
}

/// Everything needed to open (and reconnect) a controller session.
#[derive(Clone, Debug)]
pub struct ConnectSpec {
    pub address: String,
    pub expected_device_id: Option<String>,
    pub auth: AuthMode,
    pub permissions: Permissions,
    pub max_fps: u32,
    pub max_bitrate_kbps: u32,
}

/// Commands for a live controller session.
#[derive(Debug)]
pub enum SessionCmd {
    Input(InputEvent),
    SetQuality(QualityUpdate),
    Chat(String),
    ClipboardGet,
    ClipboardSet,
    ListFiles,
    Download { name: String, dir: String },
    SendFile(String),
    SelectMonitor(u32),
    Lock,
    RecordToggle,
    Disconnect,
}

enum SessionEnd {
    Deliberate,
    RemoteEnded,
    Closed,
    Failed(String),
}

/// A request from the host engine to the local user. The host thread blocks
/// on `reply` until the user answers or the timeout expires (reject).
pub struct ApprovalJob {
    pub req: ApprovalRequest,
    pub reply: mpsc::SyncSender<bool>,
}

/// Approver implementation that asks the graphical user.
pub struct GuiApprover {
    pub job_tx: mpsc::Sender<ApprovalJob>,
    pub wait: Duration,
}

impl Approver for GuiApprover {
    fn approve(&self, req: &ApprovalRequest) -> bool {
        let (tx, rx) = mpsc::sync_channel::<bool>(1);
        if self
            .job_tx
            .send(ApprovalJob {
                req: req.clone(),
                reply: tx,
            })
            .is_err()
        {
            return false;
        }
        rx.recv_timeout(self.wait).unwrap_or(false)
    }
}

// ---------------------------------------------------------------------------
// Address / identity helpers
// ---------------------------------------------------------------------------

/// Resolve user input ("192.168.1.5", "host", "host:port") to a socket
/// address. Returns an i18n error key on failure.
pub async fn resolve_target(raw: &str) -> Result<SocketAddr, String> {
    let (host, port) =
        lrd_proto::parse_addr(raw.trim()).ok_or_else(|| "err_invalid_address".to_string())?;
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(SocketAddr::new(ip, port));
    }
    let mut addrs = tokio::net::lookup_host((host.as_str(), port))
        .await
        .map_err(|_| "err_invalid_address".to_string())?;
    addrs
        .next()
        .ok_or_else(|| "err_invalid_address".to_string())
}

/// Connect to a peer only to read its authenticated device ID (used to show
/// the pairing code before pairing). Returns the peer device ID.
pub async fn probe_peer_id(identity: &Identity, addr: SocketAddr) -> Result<String, String> {
    let bind: SocketAddr = if addr.is_ipv6() {
        "[::]:0".parse().expect("valid v6 bind")
    } else {
        "0.0.0.0:0".parse().expect("valid v4 bind")
    };
    let ep = lrd_net::Endpoint::client(identity, bind).map_err(|_| "err_connection".to_string())?;
    let (conn, id) = tokio::time::timeout(Duration::from_secs(10), ep.connect(addr, None))
        .await
        .map_err(|_| "err_connection".to_string())?
        .map_err(|_| "err_connection".to_string())?;
    conn.close(0u32.into(), b"probe");
    Ok(id)
}

/// Translate a client error into a localization key.
pub fn map_client_error(err: &ClientError) -> String {
    match err {
        ClientError::Auth(reason) => {
            let r = reason.to_lowercase();
            if r.contains("blocked") {
                "err_blocked".into()
            } else if r.contains("pairing is disabled") {
                "err_pairing_disabled".into()
            } else if r.contains("pairing code does not match") {
                "err_wrong_pairing_code".into()
            } else if r.contains("pairing code is required") {
                "err_pairing_code_required".into()
            } else if r.contains("rejected") {
                "err_rejected".into()
            } else if r.contains("not configured") {
                "err_password_not_configured".into()
            } else if r.contains("invalid password") {
                "wrong_password".into()
            } else if r.contains("too many") {
                "too_many_attempts".into()
            } else if r.contains("did not answer") || r.contains("closed the connection") {
                "err_rejected".into()
            } else {
                "connection_failed".into()
            }
        }
        ClientError::Connect(msg) => {
            let m = msg.to_lowercase();
            if m.contains("identity") || m.contains("does not match") {
                "err_identity".into()
            } else {
                "err_connection".into()
            }
        }
        ClientError::Codec(_) => "err_unsupported".into(),
        ClientError::Protocol(m) if m.to_lowercase().contains("identity") => "err_identity".into(),
        ClientError::Protocol(_)
        | ClientError::Closed(_)
        | ClientError::FileTransfer(_)
        | ClientError::Io(_) => "err_connection".into(),
    }
}

pub fn monitor_label(m: &MonitorInfo) -> String {
    format!(
        "#{}  {}x{}{}",
        m.id,
        m.width,
        m.height,
        if m.primary { "  ★" } else { "" }
    )
}

/// Localized label for a list of permission wire names ("mouse, keyboard").
pub fn format_permission_names(names: &str, lang: lrd_core::i18n::Lang) -> String {
    let parts: Vec<String> = names
        .split(',')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|name| {
            let key = format!("perm_{name}");
            let t = lrd_core::i18n::tr(lang, &key);
            if t == key {
                name.to_string()
            } else {
                t.to_string()
            }
        })
        .collect();
    parts.join("، ")
}

pub fn format_permissions(p: Permissions, lang: lrd_core::i18n::Lang) -> String {
    format_permission_names(&p.names().join(","), lang)
}

/// Permissions requested by the connect dialog.
pub fn requested_permissions(
    view_only: bool,
    control: bool,
    clipboard: bool,
    files: bool,
    system: bool,
) -> Permissions {
    let mut p = Permissions::VIEW;
    if !view_only {
        if control {
            p = p
                .union(Permissions::MOUSE)
                .union(Permissions::KEYBOARD)
                .union(Permissions::DISPLAY);
        }
        if clipboard {
            p = p.union(Permissions::CLIPBOARD);
        }
        if files {
            p = p.union(Permissions::FILE_TRANSFER);
        }
        if system {
            p = p.union(Permissions::SYSTEM);
        }
    }
    p
}

/// Permissions from the host policy / trusted-device permission toggles.
pub fn toggled_permissions(
    control: bool,
    clipboard: bool,
    files: bool,
    display: bool,
    system: bool,
) -> Permissions {
    let mut p = Permissions::VIEW;
    if control {
        p = p.union(Permissions::MOUSE).union(Permissions::KEYBOARD);
    }
    if clipboard {
        p = p.union(Permissions::CLIPBOARD);
    }
    if files {
        p = p.union(Permissions::FILE_TRANSFER);
    }
    if display {
        p = p.union(Permissions::DISPLAY);
    }
    if system {
        p = p.union(Permissions::SYSTEM);
    }
    p
}

/// (control, clipboard, files, display, system) toggles for a permission set.
pub fn permission_toggles(p: Permissions) -> (bool, bool, bool, bool, bool) {
    (
        p.contains(Permissions::MOUSE) && p.contains(Permissions::KEYBOARD),
        p.contains(Permissions::CLIPBOARD),
        p.contains(Permissions::FILE_TRANSFER),
        p.contains(Permissions::DISPLAY),
        p.contains(Permissions::SYSTEM),
    )
}

/// Set or clear one permission bit by its wire name.
pub fn set_permission_bit(p: &mut Permissions, name: &str, value: bool) {
    let bit = match name {
        "view" => Permissions::VIEW,
        "mouse" => Permissions::MOUSE,
        "keyboard" => Permissions::KEYBOARD,
        "clipboard" => Permissions::CLIPBOARD,
        "file_transfer" => Permissions::FILE_TRANSFER,
        "audio" => Permissions::AUDIO,
        "recording" => Permissions::RECORDING,
        "display" => Permissions::DISPLAY,
        "system" => Permissions::SYSTEM,
        _ => return,
    };
    if value {
        *p = p.union(bit);
    } else {
        *p = Permissions(p.0 & !bit.0);
    }
}

/// Map a Slint keyboard event to protocol input events.
///
/// Printable text without Ctrl/Alt/Meta is sent as `InputEvent::Text` so the
/// remote layout produces the right character. Named keys (Enter, Tab,
/// arrows, F1-F12, ...) and modifier shortcuts are sent as physical keys.
pub fn key_events(
    text: &str,
    pressed: bool,
    ctrl: bool,
    alt: bool,
    shift: bool,
    meta: bool,
) -> Vec<InputEvent> {
    use lrd_proto::Key;
    if text.is_empty() {
        return Vec::new();
    }
    let named: Option<Key> = match text {
        "\u{8}" => Some(Key::Backspace),
        "\u{9}" => Some(Key::Tab),
        "\u{a}" | "\u{d}" => Some(Key::Enter),
        "\u{1b}" => Some(Key::Escape),
        "\u{7f}" => Some(Key::Delete),
        "\u{F700}" => Some(Key::ArrowUp),
        "\u{F701}" => Some(Key::ArrowDown),
        "\u{F702}" => Some(Key::ArrowLeft),
        "\u{F703}" => Some(Key::ArrowRight),
        "\u{F704}" => Some(Key::F1),
        "\u{F705}" => Some(Key::F2),
        "\u{F706}" => Some(Key::F3),
        "\u{F707}" => Some(Key::F4),
        "\u{F708}" => Some(Key::F5),
        "\u{F709}" => Some(Key::F6),
        "\u{F70A}" => Some(Key::F7),
        "\u{F70B}" => Some(Key::F8),
        "\u{F70C}" => Some(Key::F9),
        "\u{F70D}" => Some(Key::F10),
        "\u{F70E}" => Some(Key::F11),
        "\u{F70F}" => Some(Key::F12),
        "\u{20}" => Some(Key::Space),
        _ => None,
    };
    if let Some(key) = named {
        return vec![InputEvent::Key { key, pressed }];
    }
    let chars: Vec<char> = text.chars().collect();
    if (ctrl || alt || meta) && chars.len() == 1 {
        if let Some(key) = key_from_char(chars[0]) {
            let mut ev = Vec::new();
            if pressed {
                if ctrl {
                    ev.push(InputEvent::Key {
                        key: Key::ControlLeft,
                        pressed: true,
                    });
                }
                if alt {
                    ev.push(InputEvent::Key {
                        key: Key::AltLeft,
                        pressed: true,
                    });
                }
                if meta {
                    ev.push(InputEvent::Key {
                        key: Key::MetaLeft,
                        pressed: true,
                    });
                }
                if shift {
                    ev.push(InputEvent::Key {
                        key: Key::ShiftLeft,
                        pressed: true,
                    });
                }
                ev.push(InputEvent::Key { key, pressed: true });
                ev.push(InputEvent::Key {
                    key,
                    pressed: false,
                });
                if shift {
                    ev.push(InputEvent::Key {
                        key: Key::ShiftLeft,
                        pressed: false,
                    });
                }
                if meta {
                    ev.push(InputEvent::Key {
                        key: Key::MetaLeft,
                        pressed: false,
                    });
                }
                if alt {
                    ev.push(InputEvent::Key {
                        key: Key::AltLeft,
                        pressed: false,
                    });
                }
                if ctrl {
                    ev.push(InputEvent::Key {
                        key: Key::ControlLeft,
                        pressed: false,
                    });
                }
            }
            return ev;
        }
        return Vec::new();
    }
    // Printable text (including space and non-ASCII input for Text mode).
    if pressed && !ctrl && !alt && !meta {
        vec![InputEvent::Text {
            text: text.to_string(),
        }]
    } else {
        Vec::new()
    }
}

/// Logical key for a single printable ASCII character (US layout).
pub fn key_from_char(c: char) -> Option<lrd_proto::Key> {
    use lrd_proto::Key;
    let lower = c.to_ascii_lowercase();
    Some(match lower {
        'a' => Key::A,
        'b' => Key::B,
        'c' => Key::C,
        'd' => Key::D,
        'e' => Key::E,
        'f' => Key::F,
        'g' => Key::G,
        'h' => Key::H,
        'i' => Key::I,
        'j' => Key::J,
        'k' => Key::K,
        'l' => Key::L,
        'm' => Key::M,
        'n' => Key::N,
        'o' => Key::O,
        'p' => Key::P,
        'q' => Key::Q,
        'r' => Key::R,
        's' => Key::S,
        't' => Key::T,
        'u' => Key::U,
        'v' => Key::V,
        'w' => Key::W,
        'x' => Key::X,
        'y' => Key::Y,
        'z' => Key::Z,
        '0' => Key::Digit0,
        '1' => Key::Digit1,
        '2' => Key::Digit2,
        '3' => Key::Digit3,
        '4' => Key::Digit4,
        '5' => Key::Digit5,
        '6' => Key::Digit6,
        '7' => Key::Digit7,
        '8' => Key::Digit8,
        '9' => Key::Digit9,
        '-' => Key::Minus,
        '=' => Key::Equal,
        '[' => Key::BracketLeft,
        ']' => Key::BracketRight,
        '\\' => Key::Backslash,
        ';' => Key::Semicolon,
        '\'' => Key::Quote,
        '`' => Key::Backquote,
        ',' => Key::Comma,
        '.' => Key::Period,
        '/' => Key::Slash,
        _ => return None,
    })
}

// ---------------------------------------------------------------------------
// File-size formatting
// ---------------------------------------------------------------------------

pub fn format_size(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    let b = bytes as f64;
    if b < KIB {
        format!("{bytes} B")
    } else if b < KIB * KIB {
        format!("{:.1} KB", b / KIB)
    } else if b < KIB * KIB * KIB {
        format!("{:.1} MB", b / (KIB * KIB))
    } else {
        format!("{:.2} GB", b / (KIB * KIB * KIB))
    }
}

/// UTC timestamp formatted as `YYYY-MM-DD HH:MM:SS`.
pub fn format_timestamp(ts: u64) -> String {
    let days = (ts / 86_400) as i64;
    let secs = ts % 86_400;
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
        secs / 3600,
        (secs % 3600) / 60,
        secs % 60
    )
}

/// Short relative time ("12s", "5m", "3h") for recent lists.
pub fn relative_time(ts: u64, now: u64) -> String {
    let delta = now.saturating_sub(ts);
    if delta < 60 {
        format!("{delta}s")
    } else if delta < 3600 {
        format!("{}m", delta / 60)
    } else if delta < 86_400 {
        format!("{}h", delta / 3600)
    } else {
        format!("{}d", delta / 86_400)
    }
}

/// Howard Hinnant's civil-from-days algorithm (days since 1970-01-01).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

// ---------------------------------------------------------------------------
// Controller session task
// ---------------------------------------------------------------------------

async fn wait_or_disconnect(
    cmd_rx: &mut tmpsc::UnboundedReceiver<SessionCmd>,
    delay: Duration,
) -> bool {
    let deadline = tokio::time::Instant::now() + delay;
    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => return true,
            c = cmd_rx.recv() => match c {
                Some(SessionCmd::Disconnect) | None => return false,
                Some(_) => {}
            }
        }
    }
}

/// Run one controller connection attempt sequence, including bounded
/// automatic reconnection after an established session is lost.
pub async fn controller_task(
    shared: Arc<Shared>,
    spec: ConnectSpec,
    gen: u64,
    mut cmd_rx: tmpsc::UnboundedReceiver<SessionCmd>,
) {
    let policy = ReconnectPolicy::new(5);
    let mut attempt: u32 = 0;
    let mut ever_connected = false;

    'outer: loop {
        if !ever_connected {
            shared.send(UiMsg::ConnectProgress {
                busy: true,
                status_key: if attempt == 0 {
                    "connecting".into()
                } else {
                    "reconnecting".into()
                },
                detail: if attempt == 0 {
                    String::new()
                } else {
                    format!("({attempt}/{})", policy.max_attempts)
                },
                error_key: String::new(),
                code: None,
            });
        } else {
            shared.send(UiMsg::ViewerState {
                state: VIEWER_RECONNECTING,
                status_key: "reconnecting".into(),
                detail: format!("({attempt}/{})", policy.max_attempts),
                error_key: String::new(),
                can_reconnect: false,
            });
        }

        // 1. Resolve the address (re-resolved on every attempt so DNS changes
        //    and interface changes are picked up).
        let sock = match resolve_target(&spec.address).await {
            Ok(a) => a,
            Err(key) => {
                finish_failure(&shared, ever_connected, &key, false);
                return;
            }
        };

        // 2. Prepare authentication (pairing may probe the peer ID first).
        let mut expected = spec.expected_device_id.clone();
        let auth = match &spec.auth {
            AuthMode::Approval => AuthRequest::Approval,
            AuthMode::Password(pw) => AuthRequest::Password {
                password: pw.clone(),
            },
            AuthMode::Pair => {
                if expected.is_none() {
                    match probe_peer_id(&shared.identity, sock).await {
                        Ok(id) => expected = Some(id),
                        Err(key) => {
                            if let Some(next) = next_attempt(&policy, attempt) {
                                attempt = next;
                                if !wait_or_disconnect(
                                    &mut cmd_rx,
                                    policy.delay_for(attempt).unwrap_or_default(),
                                )
                                .await
                                {
                                    close_manual(&shared);
                                    return;
                                }
                                continue 'outer;
                            }
                            finish_failure(&shared, ever_connected, &key, false);
                            return;
                        }
                    }
                }
                let peer = expected.clone().unwrap_or_default();
                let code = lrd_crypto::pairing_code(&peer, &shared.local_id);
                AuthRequest::Pair { code: Some(code) }
            }
        };

        let name = shared.device_name();
        let mut connect_fut = Box::pin(client::connect(ConnectParams {
            identity: &shared.identity,
            name: &name,
            addr: sock,
            expected_device_id: expected.clone(),
            auth,
            permissions: spec.permissions,
            max_fps: spec.max_fps,
            max_bitrate_kbps: spec.max_bitrate_kbps,
            codecs: vec![Codec::Mjpeg],
            monitor: None,
        }));
        let connect_result = loop {
            tokio::select! {
                r = &mut connect_fut => break r,
                c = cmd_rx.recv() => match c {
                    Some(SessionCmd::Disconnect) | None => {
                        close_manual(&shared);
                        return;
                    }
                    Some(_) => {}
                }
            }
        };

        let mut session = match connect_result {
            Ok(s) => s,
            Err(e) => {
                let key = map_client_error(&e);
                let retryable = policy.should_retry_error(&e);
                if retryable {
                    if let Some(next) = next_attempt(&policy, attempt) {
                        attempt = next;
                        let delay = policy.delay_for(attempt).unwrap_or_default();
                        if !wait_or_disconnect(&mut cmd_rx, delay).await {
                            close_manual(&shared);
                            return;
                        }
                        continue 'outer;
                    }
                }
                finish_failure(&shared, ever_connected, &key, retryable);
                return;
            }
        };

        // --- Connected -----------------------------------------------------
        attempt = 0;
        ever_connected = true;
        let peer_id = session.server.device_id.clone();
        let peer_name = session.server.name.clone();
        shared.send(UiMsg::Connected {
            gen,
            peer_id: peer_id.clone(),
            peer_name: peer_name.clone(),
            paired: session.paired,
            addr_key: sock.to_string(),
        });
        let monitors: Vec<MonitorRowData> = session
            .server_hello_monitors
            .iter()
            .map(|m| MonitorRowData {
                id: m.id,
                label: monitor_label(m),
            })
            .collect();
        shared.send(UiMsg::ViewerInfo {
            peer_name: peer_name.clone(),
            peer_id: peer_id.clone(),
            perms: session.permissions.names().join(","),
            codec: format!("{:?}", session.codec).to_uppercase(),
            session_id: session.session_id.clone(),
            monitors,
            monitor_id: session.monitor.id,
            monitor_name: monitor_label(&session.monitor),
        });
        shared.send(UiMsg::ViewerState {
            state: VIEWER_CONNECTED,
            status_key: "connected".into(),
            detail: String::new(),
            error_key: String::new(),
            can_reconnect: false,
        });
        shared.send(UiMsg::Resolution {
            width: session.frame_width,
            height: session.frame_height,
        });

        let mut recording: Option<Recording> = None;
        let mut local_clip: Option<Box<dyn Clipboard>> = lrd_platform::open_clipboard();
        let mut frames: u32 = 0;
        let mut bytes: u64 = 0;
        let mut stat_at = Instant::now();
        let mut last_dims = (session.frame_width, session.frame_height);
        let end: SessionEnd;

        loop {
            tokio::select! {
                ev = session.next_event() => {
                    match ev {
                        Ok(Some(ClientEvent::Frame(frame))) => {
                            let (w, h) = (frame.image.width, frame.image.height);
                            if let Ok(mut slot) = shared.slot.lock() {
                                let s = slot.get_or_insert_with(|| FrameSlot { seq: 0, width: 0, height: 0, data: Vec::new() });
                                s.store(w, h, &frame.image.data);
                            }
                            if let Some(rec) = recording.as_mut() {
                                if let Some(jpeg) = &frame.encoded {
                                    let _ = rec.write_jpeg(jpeg);
                                }
                            }
                            frames += 1;
                            bytes += frame.encoded_len as u64;
                            if (w, h) != last_dims {
                                last_dims = (w, h);
                                shared.send(UiMsg::Resolution { width: w, height: h });
                            }
                            if stat_at.elapsed() >= Duration::from_millis(600) {
                                let secs = stat_at.elapsed().as_secs_f32().max(0.001);
                                shared.send(UiMsg::Stats {
                                    fps: frames as f32 / secs,
                                    kbps: (bytes as f32 * 8.0 / 1000.0) / secs,
                                    rtt: session.rtt_ms(),
                                    dropped: session.dropped_frames(),
                                    decode_ms: frame.decode_ms,
                                });
                                frames = 0;
                                bytes = 0;
                                stat_at = Instant::now();
                            }
                        }
                        Ok(Some(ClientEvent::Message(msg))) => {
                            match msg {
                                ControlMessage::ClipboardSet { text } => {
                                    if shared.clipboard_on.load(Ordering::Relaxed) && !text.is_empty() {
                                        if let Some(c) = local_clip.as_mut() {
                                            let _ = c.set_text(&text);
                                        }
                                    }
                                }
                                ControlMessage::ClipboardData { text } => {
                                    match text {
                                        Some(t) => {
                                            if let Some(c) = local_clip.as_mut() {
                                                let _ = c.set_text(&t);
                                            }
                                            shared.send(UiMsg::ToastKey { key: "clipboard_received".into(), detail: String::new(), error: false });
                                        }
                                        None => shared.send(UiMsg::ToastKey { key: "clipboard_empty".into(), detail: String::new(), error: false }),
                                    }
                                }
                                ControlMessage::Chat { text } => {
                                    shared.send(UiMsg::Chat { who: peer_name.clone(), text, mine: false });
                                }
                                ControlMessage::SessionStarted { session_id, codec, monitor, width, height } => {
                                    let monitors: Vec<MonitorRowData> = session.server_hello_monitors.iter().map(|m| MonitorRowData { id: m.id, label: monitor_label(m) }).collect();
                                    shared.send(UiMsg::ViewerInfo {
                                        peer_name: peer_name.clone(),
                                        peer_id: peer_id.clone(),
                                        perms: session.permissions.names().join(","),
                                        codec: format!("{codec:?}").to_uppercase(),
                                        session_id,
                                        monitors,
                                        monitor_id: monitor.id,
                                        monitor_name: monitor_label(&monitor),
                                    });
                                    shared.send(UiMsg::Resolution { width, height });
                                }
                                ControlMessage::SessionEnded { .. } => {
                                    end = SessionEnd::RemoteEnded;
                                    break;
                                }
                                ControlMessage::Error { code, message } => {
                                    let key = format!("err_{code}");
                                    let known = lrd_core::i18n::tr(lrd_core::i18n::Lang::En, &key);
                                    if known != key {
                                        shared.send(UiMsg::ToastKey { key, detail: String::new(), error: true });
                                    } else {
                                        shared.send(UiMsg::Toast { text: format!("{code}: {message}"), error: true });
                                    }
                                }
                                _ => {}
                            }
                        }
                        Ok(None) => { end = SessionEnd::Closed; break; }
                        Err(e) => { end = SessionEnd::Failed(map_client_error(&e)); break; }
                    }
                }
                cmd = cmd_rx.recv() => {
                    let Some(cmd) = cmd else {
                        let _ = session.end_session(Some("ended by controller".into())).await;
                        end = SessionEnd::Deliberate;
                        break;
                    };
                    match cmd {
                        SessionCmd::Disconnect => {
                            let _ = session.end_session(Some("ended by controller".into())).await;
                            end = SessionEnd::Deliberate;
                            break;
                        }
                        SessionCmd::Input(ev) => {
                            if let Err(e) = session.send_input(ev).await {
                                end = SessionEnd::Failed(map_client_error(&e));
                                break;
                            }
                        }
                        SessionCmd::SetQuality(q) => {
                            let _ = session.set_quality(q).await;
                        }
                        SessionCmd::Chat(text) => {
                            let text = text.trim().to_string();
                            if !text.is_empty() {
                                match session.send_chat(&text).await {
                                    Ok(()) => shared.send(UiMsg::Chat { who: "you".into(), text, mine: true }),
                                    Err(e) => shared.send(UiMsg::Toast { text: e.to_string(), error: true }),
                                }
                            }
                        }
                        SessionCmd::ClipboardGet => {
                            match session.get_clipboard().await {
                                Ok(Some(text)) => {
                                    if let Some(c) = local_clip.as_mut() {
                                        if c.set_text(&text).is_ok() {
                                            shared.send(UiMsg::ToastKey { key: "clipboard_received".into(), detail: String::new(), error: false });
                                        }
                                    }
                                }
                                Ok(None) => shared.send(UiMsg::ToastKey { key: "clipboard_empty".into(), detail: String::new(), error: false }),
                                Err(e) => shared.send(UiMsg::Toast { text: e.to_string(), error: true }),
                            }
                        }
                        SessionCmd::ClipboardSet => {
                            let text = local_clip.as_mut().and_then(|c| c.get_text().ok().flatten());
                            match text {
                                Some(t) if !t.is_empty() => {
                                    match session.set_clipboard(&t).await {
                                        Ok(()) => shared.send(UiMsg::ToastKey { key: "clipboard_sent".into(), detail: String::new(), error: false }),
                                        Err(e) => shared.send(UiMsg::Toast { text: e.to_string(), error: true }),
                                    }
                                }
                                _ => shared.send(UiMsg::ToastKey { key: "clipboard_empty".into(), detail: String::new(), error: false }),
                            }
                        }
                        SessionCmd::ListFiles => {
                            match client::list_remote_files(&mut session).await {
                                Ok(entries) => shared.send(UiMsg::RemoteFiles(entries)),
                                Err(e) => shared.send(UiMsg::Toast { text: e.to_string(), error: true }),
                            }
                        }
                        SessionCmd::Download { name, dir } => {
                            let dir = PathBuf::from(dir);
                            if let Err(e) = std::fs::create_dir_all(&dir) {
                                shared.send(UiMsg::Toast { text: e.to_string(), error: true });
                            } else {
                                let mut last_at = Instant::now() - Duration::from_secs(1);
                                let mut last_pct = -1i32;
                                let name2 = name.clone();
                                let mut progress = |w: u64, t: u64| {
                                    let pct = (w.min(t) * 100).checked_div(t).map(|v| v as i32).unwrap_or(100);
                                    if pct != last_pct || last_at.elapsed() > Duration::from_millis(150) {
                                        last_pct = pct;
                                        last_at = Instant::now();
                                        shared.send(UiMsg::Progress {
                                            text: format!("{name2}: {pct}%"),
                                            frac: (pct as f32 / 100.0).clamp(0.0, 1.0),
                                        });
                                    }
                                };
                                let res = client::download_file(&mut session, &name, &dir, &mut progress).await;
                                shared.send(UiMsg::ClearProgress);
                                match res {
                                    Ok(path) => shared.send(UiMsg::ToastKey { key: "downloaded_notice".into(), detail: path.display().to_string(), error: false }),
                                    Err(e) => shared.send(UiMsg::Toast { text: e.to_string(), error: true }),
                                }
                            }
                        }
                        SessionCmd::SendFile(path) => {
                            match client::send_file(&mut session, std::path::Path::new(&path)).await {
                                Ok(dest) => shared.send(UiMsg::ToastKey { key: "file_sent".into(), detail: dest, error: false }),
                                Err(e) => shared.send(UiMsg::ToastKey { key: "file_failed".into(), detail: e.to_string(), error: true }),
                            }
                        }
                        SessionCmd::SelectMonitor(id) => {
                            if let Err(e) = session.select_monitor(id).await {
                                shared.send(UiMsg::Toast { text: e.to_string(), error: true });
                            }
                        }
                        SessionCmd::Lock => {
                            if let Err(e) = session.lock_remote().await {
                                shared.send(UiMsg::Toast { text: e.to_string(), error: true });
                            }
                        }
                        SessionCmd::RecordToggle => {
                            if let Some(rec) = recording.take() {
                                session.keep_encoded = false;
                                match rec.finish() {
                                    Ok(p) => shared.send(UiMsg::ToastKey { key: "saved_at".into(), detail: p.display().to_string(), error: false }),
                                    Err(e) => shared.send(UiMsg::Toast { text: e.to_string(), error: true }),
                                }
                                shared.send(UiMsg::Recording { active: false, path: String::new() });
                            } else if !shared.recording_allowed.load(Ordering::Relaxed) {
                                shared.send(UiMsg::ToastKey { key: "recording_disabled".into(), detail: String::new(), error: true });
                            } else {
                                let dir = shared.paths.recordings_dir();
                                let _ = std::fs::create_dir_all(&dir);
                                let path = dir.join(format!("session-{}.mjpeg", unix_now()));
                                match Recording::create(&path) {
                                    Ok(rec) => {
                                        recording = Some(rec);
                                        session.keep_encoded = true;
                                        shared.send(UiMsg::Recording { active: true, path: path.display().to_string() });
                                        shared.send(UiMsg::ToastKey { key: "recording_started".into(), detail: String::new(), error: false });
                                    }
                                    Err(e) => shared.send(UiMsg::ToastKey { key: "recording_failed".into(), detail: e.to_string(), error: true }),
                                }
                            }
                        }
                    }
                }
            }
        }

        if let Some(rec) = recording.take() {
            session.keep_encoded = false;
            match rec.finish() {
                Ok(p) => shared.send(UiMsg::ToastKey {
                    key: "saved_at".into(),
                    detail: p.display().to_string(),
                    error: false,
                }),
                Err(e) => shared.send(UiMsg::Toast {
                    text: e.to_string(),
                    error: true,
                }),
            }
            shared.send(UiMsg::Recording {
                active: false,
                path: String::new(),
            });
        }

        match end {
            SessionEnd::Deliberate => {
                shared.send(UiMsg::SessionClosed {
                    reason: "manual".into(),
                });
                return;
            }
            other => {
                if policy.should_retry_disconnect(false) {
                    if let Some(next) = next_attempt(&policy, attempt) {
                        attempt = next;
                        let delay = policy.delay_for(attempt).unwrap_or_default();
                        if !wait_or_disconnect(&mut cmd_rx, delay).await {
                            close_manual(&shared);
                            return;
                        }
                        continue 'outer;
                    }
                }
                let error_key = match other {
                    SessionEnd::RemoteEnded => "session_ended_remote".to_string(),
                    SessionEnd::Failed(k) => k,
                    SessionEnd::Closed => "err_connection".to_string(),
                    SessionEnd::Deliberate => unreachable!(),
                };
                shared.send(UiMsg::ViewerState {
                    state: VIEWER_ERROR,
                    status_key: String::new(),
                    detail: String::new(),
                    error_key,
                    can_reconnect: true,
                });
                return;
            }
        }
    }
}

fn next_attempt(policy: &ReconnectPolicy, current: u32) -> Option<u32> {
    let next = current + 1;
    if next <= policy.max_attempts {
        Some(next)
    } else {
        None
    }
}

fn close_manual(shared: &Shared) {
    shared.send(UiMsg::SessionClosed {
        reason: "manual".into(),
    });
}

fn finish_failure(shared: &Shared, ever_connected: bool, error_key: &str, can_reconnect: bool) {
    if ever_connected {
        shared.send(UiMsg::ViewerState {
            state: VIEWER_ERROR,
            status_key: String::new(),
            detail: String::new(),
            error_key: error_key.to_string(),
            can_reconnect,
        });
    } else {
        shared.send(UiMsg::ConnectProgress {
            busy: false,
            status_key: String::new(),
            detail: String::new(),
            error_key: error_key.to_string(),
            code: None,
        });
    }
}

/// Parse "WxH" for the synthetic test backend.
pub fn parse_synthetic(spec: &str) -> (u32, u32) {
    spec.split_once('x')
        .and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))
        .map(|(w, h)| (w.clamp(16, 3840), h.clamp(16, 2160)))
        .unwrap_or((1280, 720))
}

/// Settings that must be kept in sync between the UI config and the host.
pub fn sync_runtime_flags(shared: &Shared, cfg: &Config) {
    shared
        .clipboard_on
        .store(cfg.clipboard_sync, Ordering::Relaxed);
    shared
        .recording_allowed
        .store(cfg.recording_enabled, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_mapping_sends_text_for_printable_and_keys_for_named() {
        let ev = key_events("a", true, false, false, false, false);
        assert!(matches!(ev.as_slice(), [InputEvent::Text { text }] if text == "a"));
        // Releasing a printable key sends nothing (text input is stateless).
        assert!(key_events("a", false, false, false, false, false).is_empty());
        // Named keys are physical keys with press and release.
        let ev = key_events("\u{8}", true, false, false, false, false);
        assert!(matches!(
            ev.as_slice(),
            [InputEvent::Key {
                key: lrd_proto::Key::Backspace,
                pressed: true
            }]
        ));
        let ev = key_events("\u{F700}", false, false, false, false, false);
        assert!(matches!(
            ev.as_slice(),
            [InputEvent::Key {
                key: lrd_proto::Key::ArrowUp,
                pressed: false
            }]
        ));
        let ev = key_events("\u{F704}", true, false, false, false, false);
        assert!(matches!(
            ev.as_slice(),
            [InputEvent::Key {
                key: lrd_proto::Key::F1,
                pressed: true
            }]
        ));
    }

    #[test]
    fn ctrl_shortcut_presses_modifier_and_key() {
        let ev = key_events("c", true, true, false, false, false);
        assert_eq!(ev.len(), 4);
        assert!(matches!(
            ev[0],
            InputEvent::Key {
                key: lrd_proto::Key::ControlLeft,
                pressed: true
            }
        ));
        assert!(matches!(
            ev[1],
            InputEvent::Key {
                key: lrd_proto::Key::C,
                pressed: true
            }
        ));
        assert!(matches!(
            ev[2],
            InputEvent::Key {
                key: lrd_proto::Key::C,
                pressed: false
            }
        ));
        assert!(matches!(
            ev[3],
            InputEvent::Key {
                key: lrd_proto::Key::ControlLeft,
                pressed: false
            }
        ));
        // The matching release event must not send anything twice.
        assert!(key_events("c", false, true, false, false, false).is_empty());
    }

    #[test]
    fn permissions_roundtrip() {
        let p = requested_permissions(false, true, true, false, false);
        assert!(p.contains(Permissions::VIEW));
        assert!(p.contains(Permissions::MOUSE));
        assert!(p.contains(Permissions::KEYBOARD));
        assert!(p.contains(Permissions::DISPLAY));
        assert!(p.contains(Permissions::CLIPBOARD));
        assert!(!p.contains(Permissions::FILE_TRANSFER));
        assert!(!p.contains(Permissions::SYSTEM));
        let view = requested_permissions(true, true, true, true, true);
        assert_eq!(view, Permissions::VIEW);

        let mut q = toggled_permissions(true, false, true, true, false);
        assert_eq!(permission_toggles(q), (true, false, true, true, false));
        set_permission_bit(&mut q, "clipboard", true);
        assert!(q.contains(Permissions::CLIPBOARD));
        set_permission_bit(&mut q, "mouse", false);
        assert!(!q.contains(Permissions::MOUSE));
        assert!(q.contains(Permissions::KEYBOARD));
        assert!(!permission_toggles(q).0);
    }

    #[test]
    fn permission_labels_follow_language() {
        let en = format_permission_names("view,mouse,file_transfer", lrd_core::i18n::Lang::En);
        assert_eq!(en, "View screen، Control mouse، Transfer files");
        let fa = format_permission_names("view,clipboard", lrd_core::i18n::Lang::Fa);
        assert!(fa.contains("دیدن صفحه"));
        assert!(fa.contains('،'));
        assert_eq!(
            format_permission_names("unknown_name", lrd_core::i18n::Lang::En),
            "unknown_name"
        );
    }

    #[test]
    fn error_mapping_covers_auth_reasons() {
        let cases = [
            (
                ClientError::Auth("this device is blocked".into()),
                "err_blocked",
            ),
            (
                ClientError::Auth("the pairing code does not match".into()),
                "err_wrong_pairing_code",
            ),
            (
                ClientError::Auth("invalid password".into()),
                "wrong_password",
            ),
            (
                ClientError::Auth("too many failed attempts; try again in 60s".into()),
                "too_many_attempts",
            ),
            (
                ClientError::Auth("connection was rejected by the remote user".into()),
                "err_rejected",
            ),
            (
                ClientError::Auth(
                    "password authentication is not configured on this device".into(),
                ),
                "err_password_not_configured",
            ),
            (
                ClientError::Auth("pairing is disabled on this device".into()),
                "err_pairing_disabled",
            ),
            (
                ClientError::Connect("peer identity ab does not match expected cd".into()),
                "err_identity",
            ),
            (
                ClientError::Connect("connection timed out".into()),
                "err_connection",
            ),
            (ClientError::Closed("x".into()), "err_connection"),
            (ClientError::Protocol("bad frame".into()), "err_connection"),
            (ClientError::Codec("bad".into()), "err_unsupported"),
        ];
        for (err, key) in cases {
            assert_eq!(map_client_error(&err), key, "for {err}");
        }
    }

    #[test]
    fn sizes_and_timestamps() {
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(2048), "2.0 KB");
        assert_eq!(format_size(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(format_timestamp(0), "1970-01-01 00:00:00");
        assert_eq!(format_timestamp(1_700_000_000), "2023-11-14 22:13:20");
        assert_eq!(relative_time(100, 130), "30s");
        assert_eq!(relative_time(100, 400), "5m");
        assert_eq!(relative_time(100, 100 + 7200), "2h");
    }

    #[test]
    fn synthetic_spec_parsing() {
        assert_eq!(parse_synthetic("800x600"), (800, 600));
        assert_eq!(parse_synthetic("bogus"), (1280, 720));
        assert_eq!(parse_synthetic("1x1"), (16, 16));
    }

    #[test]
    fn resolve_target_parses_and_rejects() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let addr = rt
            .block_on(resolve_target("192.168.1.20"))
            .expect("valid address");
        assert_eq!(addr.port(), lrd_proto::DEFAULT_PORT);
        let addr = rt
            .block_on(resolve_target("127.0.0.1:5555"))
            .expect("valid address");
        assert_eq!(addr.port(), 5555);
        assert_eq!(
            rt.block_on(resolve_target("")),
            Err("err_invalid_address".into())
        );
        assert_eq!(
            rt.block_on(resolve_target("not a host name !!!")),
            Err("err_invalid_address".into())
        );
    }

    #[test]
    fn frame_slot_stores_and_counts() {
        let mut slot = FrameSlot {
            seq: 0,
            width: 0,
            height: 0,
            data: Vec::new(),
        };
        slot.store(2, 1, &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(slot.seq, 1);
        assert_eq!(slot.width, 2);
        assert_eq!(slot.data, vec![1, 2, 3, 4, 5, 6, 7, 8]);
        // Wrong-sized data is ignored.
        slot.store(2, 2, &[1, 2, 3, 4]);
        assert_eq!(slot.seq, 1);
        slot.store(1, 1, &[9, 9, 9, 9]);
        assert_eq!(slot.seq, 2);
    }
}
