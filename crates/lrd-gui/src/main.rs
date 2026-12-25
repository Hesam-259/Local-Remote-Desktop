//! Local Remote Desktop — graphical desktop application (Slint).
//!
//! The window is a thin, explicit view over the real host and controller
//! engines in `lrd-core`: every control calls a handler here, which changes
//! the configuration or sends a command to a background task. Background
//! tasks report back through `backend::UiMsg`.

mod backend;

use backend::*;
use clap::Parser;
use lrd_core::config::{unix_now, Config, Paths};
use lrd_core::host::{BackendChoice, HostEvent, HostOptions};
use lrd_core::i18n::{tr, Lang};
use lrd_core::log::AuditLog;
use lrd_crypto::{hash_password, pairing_code, Identity};
use lrd_net::discovery::PeerRegistry;
use lrd_platform::Clipboard;
use lrd_proto::{format_addr, InputEvent};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashSet};
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc as tmpsc;

slint::include_modules!();
include!(concat!(env!("OUT_DIR"), "/strings_gen.rs"));

#[derive(Parser, Debug, Clone)]
#[command(
    name = "lrd-desktop",
    version,
    about = "Local Remote Desktop graphical application"
)]
struct Args {
    /// Use this configuration directory instead of the default one.
    #[arg(long)]
    config_dir: Option<String>,
    /// Testing/diagnostics only: use the synthetic capture backend (WxH).
    #[arg(long)]
    synthetic: Option<String>,
    /// Do not create the system tray icon.
    #[arg(long)]
    no_tray: bool,
    /// Automated scenario driver (smoke, host, controller, tour).
    #[arg(long)]
    scenario: Option<String>,
    /// Peer address for the controller/tour scenarios.
    #[arg(long)]
    peer: Option<String>,
    /// Authentication mode for the controller scenario: approval, password, pair.
    #[arg(long)]
    auth: Option<String>,
    /// Password for the password scenario (tests only).
    #[arg(long)]
    password: Option<String>,
    /// Hold time for host/controller scenarios in milliseconds.
    #[arg(long)]
    hold_ms: Option<u64>,
    /// Approve incoming connection requests automatically (tests only).
    #[arg(long)]
    auto_approve: bool,
    /// Output directory for tour screenshots.
    #[arg(long)]
    out: Option<String>,
    /// Initial language: en or fa.
    #[arg(long)]
    lang: Option<String>,
    /// Initial theme: dark, light or system.
    #[arg(long)]
    theme: Option<String>,
    /// Start in the system tray without showing the main window.
    #[arg(long)]
    start_minimized: bool,
}

#[derive(Clone)]
struct DeviceRowData {
    device_id: String,
    name: String,
    address: String,
    unattended: bool,
    paired: bool,
    favorite: bool,
    permissions: String,
    discovered: bool,
}

struct DiagRowData {
    label: String,
    value: String,
    ok: i32,
}

#[derive(Clone)]
struct SessionInfo {
    name: String,
    address: String,
    permissions: String,
    since: u64,
}

struct Scenario {
    name: String,
    step: usize,
    at: Instant,
    phase: u32,
    conn_at: Option<Instant>,
    started: Instant,
    done: bool,
}

struct AppInner {
    ui: slint::Weak<AppWindow>,
    paths: Paths,
    identity: Identity,
    cfg: Arc<Mutex<Config>>,
    audit: Arc<AuditLog>,
    registry: Arc<PeerRegistry>,
    rt: tokio::runtime::Runtime,
    shared: Arc<Shared>,
    ui_tx: mpsc::Sender<UiMsg>,
    ui_rx: RefCell<mpsc::Receiver<UiMsg>>,
    approval_tx: mpsc::Sender<ApprovalJob>,
    approval_rx: RefCell<mpsc::Receiver<ApprovalJob>>,
    pending_approval: RefCell<Option<mpsc::SyncSender<bool>>>,
    slot: Arc<Mutex<Option<FrameSlot>>>,
    last_frame_seq: Cell<u64>,
    frame_dims: Cell<(u32, u32)>,
    host_stop: RefCell<Option<tokio::sync::oneshot::Sender<()>>>,
    hosting: Cell<bool>,
    host_warning: String,
    host_display: String,
    synthetic: Option<(u32, u32)>,
    backend_choice: BackendChoice,
    discovery_enabled: Arc<AtomicBool>,
    ui_clipboard: RefCell<Option<Box<dyn Clipboard>>>,
    session_cmd: RefCell<Option<tmpsc::UnboundedSender<SessionCmd>>>,
    last_spec: RefCell<Option<ConnectSpec>>,
    connect_gen: Cell<u64>,
    sessions: RefCell<BTreeMap<String, SessionInfo>>,
    chat: RefCell<Vec<ChatRow>>,
    search: RefCell<String>,
    tray: RefCell<Option<AppTray>>,
    scenario: RefCell<Option<Scenario>>,
    args: Args,
    quitting: Cell<bool>,
    locale: Cell<Lang>,
}

impl AppInner {
    fn ui(&self) -> Option<AppWindow> {
        self.ui.upgrade()
    }
}

// ---------------------------------------------------------------------------
// Small platform helpers
// ---------------------------------------------------------------------------

fn local_ipv4() -> Option<IpAddr> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("192.0.2.1:9").ok()?;
    let ip = sock.local_addr().ok()?.ip();
    if ip.is_unspecified() {
        None
    } else {
        Some(ip)
    }
}

fn system_prefers_dark() -> bool {
    #[cfg(windows)]
    {
        if let Ok(out) = std::process::Command::new("reg")
            .args([
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
                "/v",
                "AppsUseLightTheme",
            ])
            .output()
        {
            let text = String::from_utf8_lossy(&out.stdout);
            if let Some(rest) = text.split("REG_DWORD").nth(1) {
                return rest.trim().starts_with("0x0");
            }
        }
        true
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(out) = std::process::Command::new("gsettings")
            .args(["get", "org.gnome.desktop.interface", "color-scheme"])
            .output()
        {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                if text.contains("prefer-dark") {
                    return true;
                }
                if text.contains("prefer-light") || text.contains("default") {
                    return false;
                }
            }
        }
        // No desktop preference visible: use the dark design.
        true
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        true
    }
}

/// Enable or disable launching the application at sign-in.
fn set_autostart(enabled: bool) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let home = std::env::var("HOME").map_err(|_| "HOME is not set".to_string())?;
        let xdg = std::env::var("XDG_CONFIG_HOME")
            .ok()
            .filter(|p| !p.trim().is_empty())
            .unwrap_or_else(|| format!("{home}/.config"));
        let dir = PathBuf::from(xdg).join("autostart");
        let file = dir.join("lrd-desktop.desktop");
        if enabled {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let content = format!(
                "[Desktop Entry]\nType=Application\nName=Local Remote Desktop\nComment=LAN-only remote desktop\nExec=\"{}\" --start-minimized\nIcon=lrd-desktop\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
                exe.display()
            );
            std::fs::write(&file, content).map_err(|e| e.to_string())?;
        } else if file.exists() {
            std::fs::remove_file(&file).map_err(|e| e.to_string())?;
        }
        Ok(())
    }
    #[cfg(windows)]
    {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let value = format!("\"{}\" --start-minimized", exe.display());
        let status = if enabled {
            std::process::Command::new("reg")
                .args([
                    "add",
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                    "/v",
                    "LRDDesktop",
                    "/t",
                    "REG_SZ",
                    "/d",
                    &value,
                    "/f",
                ])
                .status()
        } else {
            std::process::Command::new("reg")
                .args([
                    "delete",
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                    "/v",
                    "LRDDesktop",
                    "/f",
                ])
                .status()
        };
        match status {
            Ok(s) if s.success() => Ok(()),
            _ => Err("registry update failed".into()),
        }
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = enabled;
        Err("autostart is not supported on this system".into())
    }
}

fn default_receive_dir(paths: &Paths, cfg: &Config) -> PathBuf {
    cfg.receive_dir
        .as_ref()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| paths.receive_dir())
}

fn default_share_dir(paths: &Paths, cfg: &Config) -> PathBuf {
    cfg.share_dir
        .as_ref()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| paths.share_dir())
}

fn default_record_dir(paths: &Paths, cfg: &Config) -> PathBuf {
    cfg.recording_dir
        .as_ref()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| paths.recordings_dir())
}

// ---------------------------------------------------------------------------
// UI state synchronization
// ---------------------------------------------------------------------------

fn save_cfg(app: &AppInner) -> bool {
    let cfg = app.cfg.lock().unwrap().clone();
    match cfg.save(&app.paths.config_file()) {
        Ok(()) => true,
        Err(e) => {
            eprintln!("lrd-desktop: cannot save configuration: {e}");
            false
        }
    }
}

fn push_toast(app: &AppInner, text: &str, error: bool) {
    if let Some(ui) = app.ui() {
        let seq = ui.get_toast_seq().wrapping_add(1);
        ui.set_toast_text(text.into());
        ui.set_toast_error(error);
        ui.set_toast_seq(seq);
    }
}

fn toast_key(app: &AppInner, key: &str, detail: &str, error: bool) {
    let lang = app.locale.get();
    let text = if detail.is_empty() {
        tr(lang, key).to_string()
    } else {
        format!("{}: {detail}", tr(lang, key))
    };
    push_toast(app, &text, error);
}

fn localize_error(lang: Lang, key: &str) -> String {
    if key.is_empty() {
        return String::new();
    }
    tr(lang, key).to_string()
}

fn apply_locale(app: &AppInner) {
    let Some(ui) = app.ui() else { return };
    let lang = Lang::parse(&ui.get_lang_code());
    app.locale.set(lang);
    {
        let strings = ui.global::<Strings>();
        apply_strings(&strings, lang);
        let theme = ui.global::<Theme>();
        theme.set_rtl(lang.is_rtl());
    }
    refresh_lists(app);
}

fn apply_theme(app: &AppInner) {
    let Some(ui) = app.ui() else { return };
    let mode = app.cfg.lock().unwrap().theme.clone();
    let dark = match mode.as_str() {
        "dark" => true,
        "light" => false,
        _ => system_prefers_dark(),
    };
    ui.global::<Theme>().set_dark(dark);
    ui.set_dark(dark);
    ui.set_theme_mode(mode.as_str().into());
}

fn sync_config_props(app: &AppInner) {
    let Some(ui) = app.ui() else { return };
    let cfg = app.cfg.lock().unwrap().clone();
    ui.set_device_name(cfg.device_name.as_str().into());
    ui.set_password_set(cfg.password_hash.is_some());
    ui.set_cfg_unattended(cfg.unattended);
    ui.set_cfg_require_trusted(cfg.unattended_require_trusted);
    ui.set_cfg_allow_pairing(cfg.allow_pairing);
    ui.set_cfg_clipboard(cfg.clipboard_sync);
    ui.set_cfg_file_transfer(cfg.file_transfer_enabled);
    ui.set_cfg_startup(cfg.startup_enabled);
    ui.set_cfg_privacy(cfg.privacy_mode);
    ui.set_cfg_recording(cfg.recording_enabled);
    let (c, cl, f, d, s) = permission_toggles(cfg.default_permissions);
    ui.set_dp_view(true);
    ui.set_dp_mouse(c);
    ui.set_dp_keyboard(c);
    ui.set_dp_clipboard(cl);
    ui.set_dp_file(f);
    ui.set_dp_display(d);
    ui.set_dp_system(s);
    let (c, cl, f, d, s) = permission_toggles(cfg.trusted_permissions);
    ui.set_tp_view(true);
    ui.set_tp_mouse(c);
    ui.set_tp_keyboard(c);
    ui.set_tp_clipboard(cl);
    ui.set_tp_file(f);
    ui.set_tp_display(d);
    ui.set_tp_system(s);
    let ip = local_ipv4().map(|i| format_addr(&i.to_string(), cfg.port));
    ui.set_local_address(
        ip.unwrap_or_else(|| format_addr("0.0.0.0", cfg.port))
            .into(),
    );
}

fn load_settings_form(app: &AppInner) {
    let Some(ui) = app.ui() else { return };
    let cfg = app.cfg.lock().unwrap().clone();
    ui.set_form_device_name(cfg.device_name.as_str().into());
    ui.set_form_port(cfg.port.to_string().into());
    ui.set_form_fps(cfg.max_fps as i32);
    ui.set_form_quality(cfg.jpeg_quality as i32);
    ui.set_form_bitrate(cfg.max_bitrate_kbps.to_string().into());
    ui.set_form_receive_dir(
        default_receive_dir(&app.paths, &cfg)
            .display()
            .to_string()
            .into(),
    );
    ui.set_form_share_dir(
        default_share_dir(&app.paths, &cfg)
            .display()
            .to_string()
            .into(),
    );
    ui.set_form_record_dir(
        default_record_dir(&app.paths, &cfg)
            .display()
            .to_string()
            .into(),
    );
    ui.set_form_new_password("".into());
    ui.set_form_confirm_password("".into());
}

fn empty_model<T: Clone + 'static>() -> ModelRc<T> {
    ModelRc::new(VecModel::<T>::from(Vec::new()))
}

fn event_tone(event: &str) -> i32 {
    match event {
        "auth_failure"
        | "rejected"
        | "identity_mismatch"
        | "file_receive_failed"
        | "file_send_failed" => 2,
        "pairing_added" | "remote_lock" | "host_started" => 1,
        _ => 0,
    }
}

fn device_to_row(r: &DeviceRowData) -> DeviceRow {
    DeviceRow {
        device_id: r.device_id.as_str().into(),
        name: r.name.as_str().into(),
        address: r.address.as_str().into(),
        unattended: r.unattended,
        paired: r.paired,
        favorite: r.favorite,
        permissions: r.permissions.as_str().into(),
        discovered: r.discovered,
    }
}

fn refresh_lists(app: &AppInner) {
    let Some(ui) = app.ui() else { return };
    let lang = app.locale.get();
    let now = unix_now();
    let cfg = app.cfg.lock().unwrap().clone();
    let own_id = app.identity.device_id();
    let search = app.search.borrow().to_lowercase();
    let discovered = app.registry.list();

    // --- Nearby / known devices -------------------------------------------
    let mut rows: Vec<DeviceRowData> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut discovered_sorted = discovered.clone();
    discovered_sorted.sort_by_key(|a| a.name.to_lowercase());
    for p in &discovered_sorted {
        if p.device_id == own_id || cfg.is_blocked(&p.device_id) {
            continue;
        }
        let name = cfg
            .known_devices
            .get(&p.device_id)
            .map(|k| k.name.clone())
            .unwrap_or_else(|| p.name.clone());
        let trusted = cfg.is_trusted(&p.device_id, now);
        rows.push(DeviceRowData {
            device_id: p.device_id.clone(),
            name,
            address: p.addr.to_string(),
            unattended: p.unattended,
            paired: trusted.is_some(),
            favorite: cfg.is_favorite(&p.device_id),
            permissions: trusted
                .map(|t| format_permissions(t.permissions, lang))
                .unwrap_or_default(),
            discovered: true,
        });
        seen.insert(p.device_id.clone());
    }
    let mut known: Vec<&lrd_core::config::KnownDevice> = cfg.known_devices.values().collect();
    known.sort_by_key(|a| a.name.to_lowercase());
    for k in known {
        if k.device_id == own_id || seen.contains(&k.device_id) || cfg.is_blocked(&k.device_id) {
            continue;
        }
        if k.last_addr.is_empty() {
            continue;
        }
        let trusted = cfg.is_trusted(&k.device_id, now);
        rows.push(DeviceRowData {
            device_id: k.device_id.clone(),
            name: k.name.clone(),
            address: k.last_addr.clone(),
            unattended: false,
            paired: trusted.is_some(),
            favorite: cfg.is_favorite(&k.device_id),
            permissions: trusted
                .map(|t| format_permissions(t.permissions, lang))
                .unwrap_or_default(),
            discovered: false,
        });
    }
    if !search.is_empty() {
        rows.retain(|r| {
            r.name.to_lowercase().contains(&search)
                || r.device_id.to_lowercase().contains(&search)
                || r.address.to_lowercase().contains(&search)
        });
    }
    let devices_model: Vec<DeviceRow> = rows.iter().map(device_to_row).collect();
    let fav_model: Vec<DeviceRow> = rows
        .iter()
        .filter(|r| r.favorite)
        .map(device_to_row)
        .collect();

    // --- Trusted devices ---------------------------------------------------
    let trusted_model: Vec<DeviceRow> = cfg
        .trusted_devices
        .iter()
        .map(|t| {
            let peer = app.registry.get(&t.device_id);
            let address = peer
                .as_ref()
                .map(|p| p.addr.to_string())
                .or_else(|| {
                    cfg.known_devices
                        .get(&t.device_id)
                        .map(|k| k.last_addr.clone())
                })
                .unwrap_or_default();
            DeviceRowData {
                device_id: t.device_id.clone(),
                name: t.name.clone(),
                address,
                unattended: peer.map(|p| p.unattended).unwrap_or(false),
                paired: true,
                favorite: cfg.is_favorite(&t.device_id),
                permissions: format_permissions(t.permissions, lang),
                discovered: app.registry.get(&t.device_id).is_some(),
            }
        })
        .collect::<Vec<_>>()
        .iter()
        .map(device_to_row)
        .collect();

    // --- Blocked devices ---------------------------------------------------
    let blocked_model: Vec<DeviceRow> = cfg
        .blocked_devices
        .iter()
        .map(|b| {
            let known = cfg.known_devices.get(&b.device_id);
            device_to_row(&DeviceRowData {
                device_id: b.device_id.clone(),
                name: b.name.clone(),
                address: known.map(|k| k.last_addr.clone()).unwrap_or_default(),
                unattended: false,
                paired: false,
                favorite: false,
                permissions: String::new(),
                discovered: false,
            })
        })
        .collect();

    ui.set_devices(ModelRc::new(VecModel::from(devices_model)));
    ui.set_favorites(ModelRc::new(VecModel::from(fav_model)));
    ui.set_trusted(ModelRc::new(VecModel::from(trusted_model)));
    ui.set_blocked(ModelRc::new(VecModel::from(blocked_model)));

    // --- History -----------------------------------------------------------
    let mut history = app.audit.read_history();
    history.reverse();
    history.truncate(40);
    let history_model: Vec<HistoryRow> = history
        .iter()
        .map(|h| HistoryRow {
            title: h.name.as_str().into(),
            subtitle: format!("{} · {}", h.addr, h.outcome).into(),
            when: relative_time(h.ts, now).into(),
            ok: h.outcome == "connected",
        })
        .collect();
    ui.set_history(ModelRc::new(VecModel::from(history_model)));

    // --- Security events ---------------------------------------------------
    let mut events = app.audit.read_security();
    events.reverse();
    events.truncate(50);
    let event_model: Vec<EventRow> = events
        .iter()
        .map(|e| {
            let mut parts: Vec<String> = Vec::new();
            if let Some(n) = &e.name {
                parts.push(n.clone());
            }
            if let Some(a) = &e.addr {
                parts.push(a.clone());
            }
            if let Some(d) = &e.detail {
                parts.push(d.clone());
            }
            EventRow {
                time: format_timestamp(e.ts).into(),
                event: e.event.replace('_', " ").into(),
                detail: parts.join(" · ").into(),
                tone: event_tone(&e.event),
            }
        })
        .collect();
    ui.set_events(ModelRc::new(VecModel::from(event_model)));

    // --- Sessions ----------------------------------------------------------
    let sessions = app.sessions.borrow();
    let session_model: Vec<SessionRow> = sessions
        .values()
        .map(|s| SessionRow {
            name: s.name.as_str().into(),
            address: s.address.as_str().into(),
            permissions: s.permissions.as_str().into(),
            since: format_timestamp(s.since).into(),
        })
        .collect();
    drop(sessions);
    ui.set_sessions(ModelRc::new(VecModel::from(session_model)));
    ui.set_active_session_count(app.sessions.borrow().len() as i32);

    // --- Identity / host summary ------------------------------------------
    ui.set_device_id(own_id.as_str().into());
    let short = if own_id.len() > 14 {
        format!("{}…{}", &own_id[..8], &own_id[own_id.len() - 6..])
    } else {
        own_id.clone()
    };
    ui.set_device_id_short(short.into());
    ui.set_hosting(app.hosting.get());
    ui.set_host_config_path(app.paths.config_file().display().to_string().into());
    ui.set_host_display(app.host_display.clone().into());

    // --- Tray --------------------------------------------------------------
    if let Some(tray) = app.tray.borrow().as_ref() {
        let hosting = app.hosting.get();
        tray.set_hosting(hosting);
        let count = app.sessions.borrow().len();
        tray.set_sessions(count as i32);
        let tip = if hosting {
            if count > 0 {
                format!(
                    "{} ({} {})",
                    tr(lang, "tray_tooltip_on"),
                    count,
                    tr(lang, "session_info")
                )
            } else {
                tr(lang, "tray_tooltip_on").to_string()
            }
        } else {
            tr(lang, "tray_tooltip_off").to_string()
        };
        tray.set_tooltip_text(tip.into());
    }
}

// ---------------------------------------------------------------------------
// Host control
// ---------------------------------------------------------------------------

fn start_host(app: &Rc<AppInner>) {
    if app.hosting.get() {
        return;
    }
    let cfg = app.cfg.lock().unwrap().clone();
    let bind = SocketAddr::new(IpAddr::from([0, 0, 0, 0]), cfg.port);
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let events_tx = app.ui_tx.clone();
    let events: lrd_core::host::HostEventSink = Arc::new(move |ev| {
        let _ = events_tx.send(UiMsg::Host(ev));
    });
    let approver: Arc<dyn lrd_core::Approver> = Arc::new(GuiApprover {
        job_tx: app.approval_tx.clone(),
        wait: Duration::from_secs(115),
    });
    let opts = HostOptions {
        identity: app.identity.clone(),
        bind,
        cfg,
        paths: app.paths.clone(),
        approver,
        backend: app.backend_choice.clone(),
        audit: app.audit.clone(),
        events: Some(events),
        live_cfg: Some(app.cfg.clone()),
    };
    let done_tx = app.ui_tx.clone();
    app.rt.spawn(async move {
        let res = lrd_core::run_host(opts, rx).await;
        let _ = done_tx.send(UiMsg::HostStopped(res));
    });
    *app.host_stop.borrow_mut() = Some(tx);
    app.hosting.set(true);
    app.discovery_enabled.store(true, Ordering::Relaxed);
    refresh_lists(app);
    toast_key(app, "host_turned_on", "", false);
}

fn stop_host(app: &Rc<AppInner>, silent: bool) {
    let had = app.hosting.get();
    if let Some(tx) = app.host_stop.borrow_mut().take() {
        let _ = tx.send(());
    }
    app.hosting.set(false);
    app.discovery_enabled.store(false, Ordering::Relaxed);
    app.sessions.borrow_mut().clear();
    if had {
        refresh_lists(app);
        if !silent {
            toast_key(app, "host_turned_off", "", false);
        }
    }
}

fn toggle_hosting(app: &Rc<AppInner>) {
    if app.hosting.get() {
        stop_host(app, false);
    } else {
        start_host(app);
    }
}

fn handle_host_stopped(app: &Rc<AppInner>, res: Result<(), String>) {
    match res {
        Ok(()) => {
            if app.hosting.get() {
                // Stopped without a request from the UI.
                app.hosting.set(false);
                *app.host_stop.borrow_mut() = None;
                app.discovery_enabled.store(false, Ordering::Relaxed);
                app.sessions.borrow_mut().clear();
                refresh_lists(app);
            }
        }
        Err(e) => {
            app.hosting.set(false);
            *app.host_stop.borrow_mut() = None;
            app.discovery_enabled.store(false, Ordering::Relaxed);
            app.sessions.borrow_mut().clear();
            refresh_lists(app);
            toast_key(app, "host_error", &e, true);
        }
    }
}

fn handle_host_event(app: &Rc<AppInner>, ev: HostEvent) {
    let lang = app.locale.get();
    match ev {
        HostEvent::SessionStarted {
            peer_id: _,
            name,
            addr,
            permissions,
            session_id,
        } => {
            let perms = format_permissions(permissions, lang);
            app.sessions.borrow_mut().insert(
                session_id,
                SessionInfo {
                    name: name.clone(),
                    address: addr,
                    permissions: perms.clone(),
                    since: unix_now(),
                },
            );
            refresh_lists(app);
            toast_key(
                app,
                "incoming_session_notice",
                &format!("{name} · {perms}"),
                false,
            );
        }
        HostEvent::SessionEnded {
            peer_id: _, name, ..
        } => {
            // Find and remove the newest session for this peer.
            let mut sessions = app.sessions.borrow_mut();
            let key = sessions
                .iter()
                .filter(|(_, s)| s.name == name)
                .map(|(k, _)| k.clone())
                .next();
            if let Some(k) = key {
                sessions.remove(&k);
            }
            drop(sessions);
            refresh_lists(app);
            toast_key(app, "session_ended", &name, false);
        }
        HostEvent::Chat { name, text } => {
            toast_key(app, "chat_from", &format!("{name}: {text}"), false);
        }
        HostEvent::FileReceived { name, size, dir } => {
            toast_key(
                app,
                "file_received",
                &format!("{name} ({}) → {dir}", format_size(size)),
                false,
            );
            refresh_lists(app);
        }
        HostEvent::FileFailed { name, reason } => {
            toast_key(app, "file_failed", &format!("{name}: {reason}"), true);
        }
        HostEvent::FileSent { name, size } => {
            toast_key(
                app,
                "file_sent",
                &format!("{name} ({})", format_size(size)),
                false,
            );
            refresh_lists(app);
        }
    }
}

fn poll_approvals(app: &Rc<AppInner>) {
    loop {
        let job = match app.approval_rx.borrow().try_recv() {
            Ok(j) => j,
            Err(mpsc::TryRecvError::Empty) => break,
            Err(mpsc::TryRecvError::Disconnected) => break,
        };
        let mut pending = app.pending_approval.borrow_mut();
        if pending.is_some() {
            // One prompt at a time: reject additional requests.
            let _ = job.reply.send(false);
            continue;
        }
        *pending = Some(job.reply.clone());
        drop(pending);
        let req = &job.req;
        if let Some(ui) = app.ui() {
            let lang = app.locale.get();
            let perms = format_permission_names(&req.permissions.names().join(","), lang);
            ui.set_approval_name(req.device_name.as_str().into());
            ui.set_approval_id(req.device_id.as_str().into());
            ui.set_approval_addr(req.addr.as_str().into());
            ui.set_approval_perms(perms.as_str().into());
            ui.set_approval_kind(req.kind.into());
            ui.set_approval_code(req.pairing_code.clone().unwrap_or_default().into());
            ui.set_approval_message(req.message.as_str().into());
            ui.set_approval_visible(true);
            let _ = ui.show();
            ui.window().set_minimized(false);
        }
    }
}

fn respond_approval(app: &Rc<AppInner>, ok: bool) {
    if let Some(reply) = app.pending_approval.borrow_mut().take() {
        let _ = reply.send(ok);
    }
    if let Some(ui) = app.ui() {
        ui.set_approval_visible(false);
    }
}

// ---------------------------------------------------------------------------
// Controller session control
// ---------------------------------------------------------------------------

fn send_cmd(app: &AppInner, cmd: SessionCmd) {
    let tx = app.session_cmd.borrow().as_ref().cloned();
    if let Some(tx) = tx {
        let _ = tx.send(cmd);
    }
}

fn start_controller(app: &Rc<AppInner>, spec: ConnectSpec, gen: u64) {
    let (tx, rx) = tmpsc::unbounded_channel::<SessionCmd>();
    *app.session_cmd.borrow_mut() = Some(tx);
    *app.last_spec.borrow_mut() = Some(spec.clone());
    app.connect_gen.set(gen);
    let shared = app.shared.clone();
    app.rt.spawn(controller_task(shared, spec, gen, rx));
}

fn reset_viewer_ui(app: &AppInner) {
    let Some(ui) = app.ui() else { return };
    ui.set_viewer_has_image(false);
    ui.set_viewer_source_width(0);
    ui.set_viewer_source_height(0);
    ui.set_viewer_state(VIEWER_CONNECTING);
    ui.set_viewer_state_text("".into());
    ui.set_viewer_error("".into());
    ui.set_viewer_can_reconnect(false);
    ui.set_viewer_side_panel(0);
    ui.set_viewer_tab(1);
    ui.set_viewer_recording(false);
    ui.set_viewer_record_path("".into());
    ui.set_viewer_progress_text("".into());
    ui.set_viewer_progress(0.0);
    ui.set_viewer_chat_draft("".into());
    ui.set_viewer_file_path("".into());
    ui.set_chat(empty_model::<ChatRow>());
    ui.set_remote_files(empty_model::<RemoteFileRow>());
    ui.set_monitors(empty_model::<MonitorRow>());
    ui.set_viewer_fullscreen(false);
    ui.window().set_fullscreen(false);
    app.chat.borrow_mut().clear();
    app.last_frame_seq.set(0);
    app.frame_dims.set((0, 0));
    if let Ok(mut slot) = app.slot.lock() {
        *slot = None;
    }
}

fn close_viewer(app: &Rc<AppInner>) {
    let Some(ui) = app.ui() else { return };
    if ui.get_current_view() == 5 {
        ui.set_current_view(0);
    }
    reset_viewer_ui(app);
    *app.session_cmd.borrow_mut() = None;
    *app.last_spec.borrow_mut() = None;
    refresh_lists(app);
}

fn submit_connect(app: &Rc<AppInner>) {
    let Some(ui) = app.ui() else { return };
    let lang = app.locale.get();
    let address = ui.get_connect_address().trim().to_string();
    let device_id = ui.get_connect_device_id().trim().to_string();
    let auth_idx = ui.get_connect_auth();
    let pair_mode = ui.get_connect_pair_mode();
    let view_only = ui.get_connect_view_only();
    let req_control = ui.get_req_control();
    let req_clipboard = ui.get_req_clipboard();
    let req_files = ui.get_req_files();
    let req_system = ui.get_req_system();

    if address.is_empty() {
        ui.set_connect_error(tr(lang, "err_invalid_address").into());
        return;
    }
    if auth_idx == 1 && ui.get_connect_password().is_empty() {
        ui.set_connect_error(tr(lang, "err_password_required").into());
        return;
    }
    if auth_idx == 2 && device_id.is_empty() {
        // Pairing needs the host device ID to compute the code. Probe it,
        // fill the ID and code, and ask the user to press Pair again.
        let gen = app.connect_gen.get().wrapping_add(1);
        app.connect_gen.set(gen);
        ui.set_connect_busy(true);
        ui.set_connect_busy_text(tr(lang, "connecting").into());
        ui.set_connect_error("".into());
        let idc = app.identity.clone();
        let own = app.identity.device_id();
        let tx = app.ui_tx.clone();
        let addr = address.clone();
        app.rt.spawn(async move {
            let res = match resolve_target(&addr).await {
                Ok(sock) => probe_peer_id(&idc, sock).await,
                Err(k) => Err(k),
            };
            match res {
                Ok(pid) => {
                    let code = pairing_code(&pid, &own);
                    let _ = tx.send(UiMsg::ConnectProgress {
                        busy: false,
                        status_key: String::new(),
                        detail: String::new(),
                        error_key: "pairing_code_ready".into(),
                        code: Some(code),
                    });
                    let _ = tx.send(UiMsg::PairProbed { gen, peer_id: pid });
                }
                Err(key) => {
                    let _ = tx.send(UiMsg::ConnectProgress {
                        busy: false,
                        status_key: String::new(),
                        detail: String::new(),
                        error_key: key,
                        code: None,
                    });
                }
            }
        });
        return;
    }

    let auth = match auth_idx {
        1 => AuthMode::Password(ui.get_connect_password().to_string()),
        2 => AuthMode::Pair,
        _ => AuthMode::Approval,
    };
    let cfg = app.cfg.lock().unwrap().clone();
    let spec = ConnectSpec {
        address,
        expected_device_id: if device_id.is_empty() {
            None
        } else {
            Some(device_id)
        },
        auth,
        permissions: requested_permissions(
            view_only,
            req_control,
            req_clipboard,
            req_files,
            req_system,
        ),
        max_fps: cfg.max_fps,
        max_bitrate_kbps: cfg.max_bitrate_kbps,
    };
    let _ = pair_mode;
    let gen = app.connect_gen.get().wrapping_add(1);
    ui.set_connect_busy(true);
    ui.set_connect_busy_text(tr(lang, "connecting").into());
    ui.set_connect_error("".into());
    start_controller(app, spec, gen);
}

fn show_connect_dialog(app: &AppInner, device_id: &str, address: &str, name: &str, pair: bool) {
    let Some(ui) = app.ui() else { return };
    let cfg = app.cfg.lock().unwrap().clone();
    let (c, cl, f, d, s) = permission_toggles(cfg.default_permissions);
    ui.set_connect_device_id(device_id.into());
    ui.set_connect_address(address.into());
    ui.set_connect_target_name(name.into());
    ui.set_connect_auth(if pair { 2 } else { 0 });
    ui.set_connect_password("".into());
    let code = if pair && !device_id.is_empty() {
        pairing_code(device_id, &app.identity.device_id())
    } else {
        String::new()
    };
    ui.set_connect_code(code.as_str().into());
    ui.set_connect_pair_mode(pair);
    ui.set_connect_view_only(false);
    ui.set_req_control(c);
    ui.set_req_clipboard(cl);
    ui.set_req_files(f);
    ui.set_req_system(d || s);
    ui.set_connect_busy(false);
    ui.set_connect_busy_text("".into());
    ui.set_connect_error("".into());
    ui.set_connect_visible(true);
}

fn device_info(app: &AppInner, device_id: &str) -> (String, String) {
    let cfg = app.cfg.lock().unwrap();
    let reg_addr = app.registry.get(device_id).map(|p| p.addr.to_string());
    if let Some(t) = cfg
        .trusted_devices
        .iter()
        .find(|d| d.device_id == device_id)
    {
        let addr = reg_addr
            .or_else(|| {
                cfg.known_devices
                    .get(device_id)
                    .map(|k| k.last_addr.clone())
            })
            .unwrap_or_default();
        return (t.name.clone(), addr);
    }
    if let Some(b) = cfg
        .blocked_devices
        .iter()
        .find(|d| d.device_id == device_id)
    {
        let addr = reg_addr
            .or_else(|| {
                cfg.known_devices
                    .get(device_id)
                    .map(|k| k.last_addr.clone())
            })
            .unwrap_or_default();
        return (b.name.clone(), addr);
    }
    if let Some(k) = cfg.known_devices.get(device_id) {
        return (
            k.name.clone(),
            reg_addr.unwrap_or_else(|| k.last_addr.clone()),
        );
    }
    if let Some(p) = app.registry.get(device_id) {
        return (p.name.clone(), p.addr.to_string());
    }
    (device_id.chars().take(8).collect(), String::new())
}

// ---------------------------------------------------------------------------
// Diagnostics
// ---------------------------------------------------------------------------

fn crop_frame(frame: &lrd_proto::RawFrame, x: u32, y: u32, w: u32, h: u32) -> lrd_proto::RawFrame {
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for row in 0..h {
        let sy = (y + row) as usize;
        let start = sy * frame.stride + (x as usize) * 4;
        let end = start + (w as usize) * 4;
        if end <= frame.data.len() {
            data.extend_from_slice(&frame.data[start..end]);
        } else {
            data.extend(std::iter::repeat_n(0u8, (w as usize) * 4));
        }
    }
    lrd_proto::RawFrame::new(w, h, data)
}

fn run_diag(app: &AppInner) -> Vec<DiagRowData> {
    let lang = app.locale.get();
    let cfg = app.cfg.lock().unwrap().clone();
    let mut rows = Vec::new();
    rows.push(DiagRowData {
        label: tr(lang, "diag_version").into(),
        value: env!("CARGO_PKG_VERSION").into(),
        ok: 0,
    });
    rows.push(DiagRowData {
        label: tr(lang, "diag_os").into(),
        value: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
        ok: 0,
    });
    rows.push(DiagRowData {
        label: tr(lang, "diag_display").into(),
        value: app.host_display.clone(),
        ok: if app.host_display == "Wayland" || app.host_display == "none" {
            -1
        } else {
            0
        },
    });
    rows.push(DiagRowData {
        label: tr(lang, "diag_codecs").into(),
        value: "MJPEG".into(),
        ok: 0,
    });
    // Codec self-test.
    let frame = lrd_proto::RawFrame::new(64, 48, vec![128; 64 * 48 * 4]);
    let codec_ok = lrd_codec::encode(lrd_proto::Codec::Mjpeg, &frame, 75)
        .ok()
        .and_then(|jpeg| lrd_codec::decode(lrd_proto::Codec::Mjpeg, &jpeg).ok())
        .map(|f| f.width == 64 && f.height == 48)
        .unwrap_or(false);
    rows.push(DiagRowData {
        label: tr(lang, "diag_codec_ok").into(),
        value: if codec_ok {
            "OK".into()
        } else {
            tr(lang, "diag_codec_fail").into()
        },
        ok: if codec_ok { 1 } else { -1 },
    });
    // Session port.
    if app.hosting.get() {
        rows.push(DiagRowData {
            label: tr(lang, "diag_port_check").into(),
            value: format!("{} — {}", cfg.port, tr(lang, "remote_access_on")),
            ok: 1,
        });
    } else {
        match UdpSocket::bind(("0.0.0.0", cfg.port)) {
            Ok(_) => rows.push(DiagRowData {
                label: tr(lang, "diag_port_check").into(),
                value: format!("{} — {}", cfg.port, tr(lang, "diag_port_free")),
                ok: 1,
            }),
            Err(_) => rows.push(DiagRowData {
                label: tr(lang, "diag_port_check").into(),
                value: format!("{} — {}", cfg.port, tr(lang, "diag_port_busy")),
                ok: -1,
            }),
        }
    }
    // Capture + clipboard.
    let platform = match app.synthetic {
        Some((w, h)) => Ok(lrd_platform::synthetic::platform(w, h)),
        None => lrd_platform::open(),
    };
    match platform {
        Ok(mut p) => {
            let backend = p.capture.backend_name().to_string();
            let mut capture_row = DiagRowData {
                label: tr(lang, "diag_capture").into(),
                value: tr(lang, "diag_capture_fail").into(),
                ok: -1,
            };
            match p.capture.monitors() {
                Ok(monitors) if !monitors.is_empty() => {
                    let id = monitors
                        .iter()
                        .find(|m| m.primary)
                        .map(|m| m.id)
                        .unwrap_or(monitors[0].id);
                    match p.capture.capture(id) {
                        Ok(f) => {
                            capture_row.value = format!(
                                "{} ({}x{}, {backend})",
                                tr(lang, "diag_capture_ok"),
                                f.width,
                                f.height
                            );
                            capture_row.ok = 1;
                        }
                        Err(e) => {
                            capture_row.value = format!("{}: {e}", tr(lang, "diag_capture_fail"))
                        }
                    }
                }
                Ok(_) => capture_row.value = tr(lang, "diag_capture_fail").to_string(),
                Err(e) => capture_row.value = format!("{}: {e}", tr(lang, "diag_capture_fail")),
            }
            rows.push(capture_row);
            let clip_row = match p.clipboard.as_mut() {
                Some(c) => match c.get_text() {
                    Ok(_) => DiagRowData {
                        label: tr(lang, "diag_clipboard").into(),
                        value: tr(lang, "diag_clipboard_ok").into(),
                        ok: 1,
                    },
                    Err(e) => DiagRowData {
                        label: tr(lang, "diag_clipboard").into(),
                        value: format!("{}: {e}", tr(lang, "diag_clipboard_unavailable")),
                        ok: -1,
                    },
                },
                None => DiagRowData {
                    label: tr(lang, "diag_clipboard").into(),
                    value: tr(lang, "diag_clipboard_unavailable").into(),
                    ok: -1,
                },
            };
            rows.push(clip_row);
        }
        Err(e) => {
            rows.push(DiagRowData {
                label: tr(lang, "diag_capture").into(),
                value: format!("{}: {e}", tr(lang, "diag_capture_fail")),
                ok: -1,
            });
            rows.push(DiagRowData {
                label: tr(lang, "diag_clipboard").into(),
                value: tr(lang, "diag_clipboard_unavailable").into(),
                ok: -1,
            });
        }
    }
    rows.push(DiagRowData {
        label: tr(lang, "diag_network").into(),
        value: format!(
            "UDP {} + {}",
            lrd_proto::DISCOVERY_PORT,
            lrd_proto::DISCOVERY_GROUP_V4
        ),
        ok: 0,
    });
    rows
}

fn present_diag(app: &AppInner, rows: &[DiagRowData]) {
    let Some(ui) = app.ui() else { return };
    let model: Vec<DiagRow> = rows
        .iter()
        .map(|r| DiagRow {
            label: r.label.as_str().into(),
            value: r.value.as_str().into(),
            ok: r.ok,
        })
        .collect();
    ui.set_diag(ModelRc::new(VecModel::from(model)));
}

// ---------------------------------------------------------------------------
// Background message handling
// ---------------------------------------------------------------------------

fn handle_ui_msg(app: &Rc<AppInner>, msg: UiMsg) {
    let Some(ui) = app.ui() else { return };
    let lang = app.locale.get();
    match msg {
        UiMsg::Host(ev) => handle_host_event(app, ev),
        UiMsg::HostStopped(res) => handle_host_stopped(app, res),
        UiMsg::Refresh => refresh_lists(app),
        UiMsg::Toast { text, error } => push_toast(app, &text, error),
        UiMsg::ToastKey { key, detail, error } => toast_key(app, &key, &detail, error),
        UiMsg::ConnectProgress {
            busy,
            status_key,
            detail,
            error_key,
            code,
        } => {
            if let Some(c) = code {
                ui.set_connect_code(c.into());
            }
            if busy {
                ui.set_connect_busy(true);
                let text = format!("{} {detail}", tr(lang, &status_key))
                    .trim()
                    .to_string();
                ui.set_connect_busy_text(text.into());
                ui.set_connect_error("".into());
            } else {
                ui.set_connect_busy(false);
                ui.set_connect_busy_text("".into());
                if !error_key.is_empty() {
                    ui.set_connect_error(localize_error(lang, &error_key).into());
                }
            }
        }
        UiMsg::PairProbed { gen, peer_id } => {
            if gen == app.connect_gen.get() {
                ui.set_connect_device_id(peer_id.as_str().into());
                ui.set_connect_target_name(peer_id.as_str().into());
            }
        }
        UiMsg::Connected {
            gen,
            peer_id,
            peer_name,
            paired,
            addr_key,
        } => {
            if gen != app.connect_gen.get() {
                return;
            }
            let now = unix_now();
            {
                let mut cfg = app.cfg.lock().unwrap();
                cfg.remember_device(&peer_id, &peer_name, &addr_key, now);
                if paired {
                    let perms = cfg.default_permissions;
                    cfg.trust(&peer_id, &peer_name, perms, now);
                }
                let cfg_snapshot = cfg.clone();
                let _ = cfg_snapshot.save(&app.paths.config_file());
            }
            if paired {
                toast_key(app, "pairing_added", &peer_name, false);
            }
            ui.set_connect_visible(false);
            ui.set_connect_busy(false);
            ui.set_connect_password("".into());
            ui.set_connect_code("".into());
            ui.set_connect_error("".into());
            reset_viewer_ui(app);
            let (cfg, recv_dir) = {
                let cfg = app.cfg.lock().unwrap().clone();
                let recv = default_receive_dir(&app.paths, &cfg);
                (cfg, recv)
            };
            app.shared
                .clipboard_on
                .store(cfg.clipboard_sync, Ordering::Relaxed);
            ui.set_viewer_clipboard_on(cfg.clipboard_sync);
            ui.set_viewer_fps_setting(cfg.max_fps as i32);
            ui.set_viewer_quality_setting(cfg.jpeg_quality as i32);
            ui.set_viewer_bitrate_setting(cfg.max_bitrate_kbps.to_string().into());
            ui.set_viewer_download_dir(recv_dir.display().to_string().into());
            ui.set_viewer_fps("0".into());
            ui.set_viewer_kbps("0".into());
            ui.set_viewer_rtt("0".into());
            ui.set_viewer_dropped("0".into());
            ui.set_viewer_decode("0".into());
            ui.set_viewer_res("".into());
            ui.set_viewer_state(VIEWER_CONNECTING);
            ui.set_viewer_state_text(tr(lang, "connecting").into());
            ui.set_viewer_error("".into());
            ui.set_viewer_can_reconnect(false);
            ui.set_current_view(5);
            refresh_lists(app);
        }
        UiMsg::ViewerState {
            state,
            status_key,
            detail,
            error_key,
            can_reconnect,
        } => {
            ui.set_viewer_state(state);
            if !status_key.is_empty() {
                let text = format!("{} {detail}", tr(lang, &status_key))
                    .trim()
                    .to_string();
                ui.set_viewer_state_text(text.into());
            }
            if state == VIEWER_CONNECTED {
                ui.set_viewer_error("".into());
                ui.set_viewer_can_reconnect(false);
            } else if state == VIEWER_ERROR {
                ui.set_viewer_error(localize_error(lang, &error_key).into());
                ui.set_viewer_can_reconnect(can_reconnect);
                ui.set_viewer_state_text(tr(lang, "error").into());
            } else if state == VIEWER_RECONNECTING {
                ui.set_viewer_can_reconnect(false);
            }
        }
        UiMsg::ViewerInfo {
            peer_name,
            peer_id,
            perms,
            codec,
            session_id,
            monitors,
            monitor_id,
            monitor_name,
        } => {
            ui.set_viewer_peer_name(peer_name.into());
            ui.set_viewer_peer_id(peer_id.into());
            ui.set_viewer_perms(format_permission_names(&perms, lang).into());
            ui.set_viewer_codec(codec.into());
            ui.set_viewer_session_id(session_id.into());
            let model: Vec<MonitorRow> = monitors
                .iter()
                .map(|m| MonitorRow {
                    id: m.id as i32,
                    label: m.label.as_str().into(),
                })
                .collect();
            ui.set_monitors(ModelRc::new(VecModel::from(model)));
            let _ = monitor_id;
            ui.set_viewer_monitor_name(monitor_name.into());
        }
        UiMsg::Resolution { width, height } => {
            ui.set_viewer_source_width(width as i32);
            ui.set_viewer_source_height(height as i32);
            ui.set_viewer_res(format!("{width}x{height}").into());
            app.frame_dims.set((width, height));
        }
        UiMsg::Stats {
            fps,
            kbps,
            rtt,
            dropped,
            decode_ms,
        } => {
            ui.set_viewer_fps(format!("{fps:.0}").into());
            ui.set_viewer_kbps(format!("{kbps:.0}").into());
            ui.set_viewer_rtt(format!("{rtt:.0}").into());
            ui.set_viewer_dropped(dropped.to_string().into());
            ui.set_viewer_decode(format!("{decode_ms:.1}").into());
        }
        UiMsg::Chat { who, text, mine } => {
            let who = if who == "you" && mine {
                tr(lang, "you").to_string()
            } else {
                who
            };
            let row = ChatRow {
                who: who.as_str().into(),
                text: text.as_str().into(),
                mine,
            };
            let mut chat = app.chat.borrow_mut();
            chat.push(row);
            if chat.len() > 300 {
                chat.remove(0);
            }
            let model: Vec<ChatRow> = chat.clone();
            drop(chat);
            ui.set_chat(ModelRc::new(VecModel::from(model)));
            if !mine {
                toast_key(app, "chat_from", &format!("{who}: {text}"), false);
            }
        }
        UiMsg::RemoteFiles(entries) => {
            let mut entries = entries;
            entries.sort_by_key(|a| a.name.to_lowercase());
            let model: Vec<RemoteFileRow> = entries
                .iter()
                .map(|e| RemoteFileRow {
                    name: e.name.as_str().into(),
                    size: format_size(e.size).into(),
                })
                .collect();
            ui.set_remote_files(ModelRc::new(VecModel::from(model)));
        }
        UiMsg::Progress { text, frac } => {
            ui.set_viewer_progress_text(text.into());
            ui.set_viewer_progress(frac);
        }
        UiMsg::ClearProgress => {
            ui.set_viewer_progress_text("".into());
            ui.set_viewer_progress(0.0);
        }
        UiMsg::Recording { active, path } => {
            ui.set_viewer_recording(active);
            ui.set_viewer_record_path(path.into());
        }
        UiMsg::SessionClosed { reason } => {
            let _ = reason;
            if ui.get_current_view() == 5 {
                close_viewer(app);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Screenshot capture for the tour scenario (real X image of this window)
// ---------------------------------------------------------------------------

fn capture_window(app: &AppInner, dir: &Path, name: &str) -> Result<PathBuf, String> {
    let ui = app.ui().ok_or_else(|| "window closed".to_string())?;
    let mut platform = lrd_platform::open().map_err(|e| e.to_string())?;
    let monitors = platform.capture.monitors().map_err(|e| e.to_string())?;
    let monitor = monitors
        .iter()
        .find(|m| m.primary)
        .or_else(|| monitors.first())
        .ok_or_else(|| "no monitor".to_string())?
        .clone();
    let frame = platform
        .capture
        .capture(monitor.id)
        .map_err(|e| e.to_string())?;
    let sz = ui.window().size();
    let scale = ui.window().scale_factor();
    let w = ((sz.width as f32 * scale).round() as u32).clamp(1, frame.width);
    let h = ((sz.height as f32 * scale).round() as u32).clamp(1, frame.height);
    let cropped = crop_frame(&frame, 0, 0, w, h);
    let jpeg =
        lrd_codec::encode(lrd_proto::Codec::Mjpeg, &cropped, 90).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{name}.jpg"));
    std::fs::write(&path, jpeg).map_err(|e| e.to_string())?;
    Ok(path)
}

// ---------------------------------------------------------------------------
// Scenario driver for automated GUI tests and documentation screenshots
// ---------------------------------------------------------------------------

fn sc_log(msg: &str) {
    println!("LRD_SCENARIO: {msg}");
}

fn scenario_quit(app: &Rc<AppInner>) {
    if app.quitting.replace(true) {
        return;
    }
    if let Some(tx) = app.session_cmd.borrow_mut().take() {
        let _ = tx.send(SessionCmd::Disconnect);
    }
    if let Some(tx) = app.host_stop.borrow_mut().take() {
        let _ = tx.send(());
    }
    let _ = slint::quit_event_loop();
}

fn scenario_tick(app: &Rc<AppInner>) {
    let Some(ui) = app.ui() else { return };
    let now = Instant::now();
    let name = match app.scenario.borrow().as_ref() {
        Some(sc) if !sc.done => sc.name.clone(),
        _ => return,
    };
    let (step, at, started, conn_at, phase) = {
        let sc = app.scenario.borrow();
        let sc = sc.as_ref().unwrap();
        (sc.step, sc.at, sc.started, sc.conn_at, sc.phase)
    };
    // Auto-approve must run even while the host scenario waits for its hold
    // period, because approval prompts arrive asynchronously.
    if name == "host" && app.args.auto_approve && ui.get_approval_visible() {
        sc_log("APPROVING");
        respond_approval(app, true);
    }
    if now < at {
        return;
    }
    match name.as_str() {
        "smoke" => {
            let mut advance = true;
            match step {
                0 => sc_log("START"),
                1 => app.handle_select_view(1, &ui),
                2 => app.handle_select_view(2, &ui),
                3 => app.handle_select_view(3, &ui),
                4 => {
                    app.handle_select_view(4, &ui);
                    let rows = run_diag(app);
                    present_diag(app, &rows);
                    sc_log(&format!("DIAG_ROWS {}", rows.len()));
                }
                5 => {
                    let rows = ui.get_diag().iter().count();
                    sc_log(&format!(
                        "CHECK diag_rows={}",
                        if rows >= 5 { "pass" } else { "fail" }
                    ));
                    app.handle_select_view(0, &ui);
                }
                6 => app.handle_open_manual_connect(),
                7 => {
                    sc_log(&format!(
                        "CHECK connect_dialog={}",
                        if ui.get_connect_visible() {
                            "pass"
                        } else {
                            "fail"
                        }
                    ));
                    app.handle_close_connect();
                }
                8 => app.handle_set_language("fa".into()),
                9 => {
                    let rtl = ui.global::<Theme>().get_rtl();
                    let title = ui.global::<Strings>().get_nav_dashboard().to_string();
                    let ok = rtl && title.contains('د');
                    sc_log(&format!(
                        "CHECK persian_rtl={} title={title}",
                        if ok { "pass" } else { "fail" }
                    ));
                    app.handle_set_language("en".into());
                }
                10 => app.handle_set_theme("light".into()),
                11 => {
                    let ok = !ui.get_dark() && !ui.global::<Theme>().get_dark();
                    sc_log(&format!(
                        "CHECK light_theme={}",
                        if ok { "pass" } else { "fail" }
                    ));
                    app.handle_set_theme("dark".into());
                }
                12 => {
                    let ok = ui.get_dark();
                    sc_log(&format!(
                        "CHECK dark_theme={}",
                        if ok { "pass" } else { "fail" }
                    ));
                    let cfg_ok = app.cfg.lock().unwrap().theme == "dark";
                    sc_log(&format!(
                        "CHECK theme_persisted={}",
                        if cfg_ok { "pass" } else { "fail" }
                    ));
                    sc_log("SMOKE_OK");
                    scenario_quit(app);
                    advance = false;
                }
                _ => {
                    advance = false;
                }
            }
            if advance {
                let sc_gap = match step {
                    0 | 8 | 10 => 900,
                    1 | 2 | 3 | 4 | 6 => 550,
                    _ => 450,
                };
                if let Some(sc) = app.scenario.borrow_mut().as_mut() {
                    sc.step += 1;
                    sc.at = now + Duration::from_millis(sc_gap);
                }
            }
        }
        "host" => {
            let hold = Duration::from_millis(app.args.hold_ms.unwrap_or(6000));
            match step {
                0 => {
                    toggle_hosting(app);
                    if let Some(sc) = app.scenario.borrow_mut().as_mut() {
                        sc.step = 1;
                        sc.at = now + Duration::from_millis(600);
                    }
                }
                1 => {
                    if app.hosting.get() {
                        sc_log(&format!("HOST_ON {}", ui.get_local_address()));
                        if let Some(sc) = app.scenario.borrow_mut().as_mut() {
                            sc.step = 2;
                            sc.at = now + hold;
                        }
                    } else {
                        sc_log("HOST_FAIL");
                        scenario_quit(app);
                    }
                }
                2 => {
                    sc_log(&format!("HOST_OK sessions={}", app.sessions.borrow().len()));
                    scenario_quit(app);
                }
                _ => {}
            }
        }
        "controller" => {
            let hold = Duration::from_millis(app.args.hold_ms.unwrap_or(2500));
            let peer = app.args.peer.clone().unwrap_or_default();
            match step {
                0 => {
                    app.handle_open_manual_connect();
                    ui.set_connect_address(peer.as_str().into());
                    let auth = app.args.auth.clone().unwrap_or_else(|| "approval".into());
                    match auth.as_str() {
                        "password" => {
                            ui.set_connect_auth(1);
                            ui.set_connect_password(
                                app.args
                                    .password
                                    .clone()
                                    .unwrap_or_default()
                                    .as_str()
                                    .into(),
                            );
                        }
                        "pair" => {
                            ui.set_connect_auth(2);
                            ui.set_connect_code("".into());
                        }
                        _ => ui.set_connect_auth(0),
                    }
                    submit_connect(app);
                    if let Some(sc) = app.scenario.borrow_mut().as_mut() {
                        sc.step = 1;
                        sc.at = now + Duration::from_millis(300);
                    }
                }
                1 => {
                    // Pairing with manual address probes first: submit again
                    // once the code and device ID are filled in.
                    if ui.get_connect_visible()
                        && !ui.get_connect_busy()
                        && ui.get_connect_auth() == 2
                        && !ui.get_connect_device_id().is_empty()
                        && ui.get_connect_error() != ""
                    {
                        sc_log("PAIR_CODE_READY");
                        submit_connect(app);
                    }
                    if ui.get_current_view() != 5
                        && !ui.get_connect_busy()
                        && !ui.get_connect_error().is_empty()
                        && ui.get_connect_error() != tr(app.locale.get(), "pairing_code_ready")
                    {
                        sc_log(&format!("CONNECT_FAIL {}", ui.get_connect_error()));
                        scenario_quit(app);
                        return;
                    }
                    if ui.get_current_view() == 5 {
                        sc_log(&format!("CONNECTED {}", ui.get_viewer_peer_name()));
                        if let Some(sc) = app.scenario.borrow_mut().as_mut() {
                            sc.step = 2;
                            sc.phase = 0;
                            sc.conn_at = Some(now);
                            sc.at = now + Duration::from_millis(700);
                        }
                    } else if now.duration_since(started) > Duration::from_secs(30) {
                        sc_log("CONNECT_TIMEOUT");
                        scenario_quit(app);
                    } else if let Some(sc) = app.scenario.borrow_mut().as_mut() {
                        sc.at = now + Duration::from_millis(120);
                    }
                }
                2 => match phase {
                    0 => {
                        let has = ui.get_viewer_has_image();
                        sc_log(&format!(
                            "CHECK first_frame={}",
                            if has { "pass" } else { "fail" }
                        ));
                        ui.set_viewer_chat_draft("hello from the GUI".into());
                        app.handle_viewer_send_chat();
                        app.handle_viewer_list_files();
                        if let Some(sc) = app.scenario.borrow_mut().as_mut() {
                            sc.phase = 1;
                            sc.at = now + Duration::from_millis(900);
                        }
                    }
                    1 => {
                        sc_log(&format!(
                            "STATS fps={} kbps={} rtt={} dropped={} res={}",
                            ui.get_viewer_fps(),
                            ui.get_viewer_kbps(),
                            ui.get_viewer_rtt(),
                            ui.get_viewer_dropped(),
                            ui.get_viewer_res()
                        ));
                        sc_log(&format!(
                            "CHECK chat_messages={}",
                            if !app.chat.borrow().is_empty() {
                                "pass"
                            } else {
                                "fail"
                            }
                        ));
                        app.handle_viewer_disconnect();
                        if let Some(sc) = app.scenario.borrow_mut().as_mut() {
                            sc.phase = 2;
                            sc.at = now + Duration::from_millis(500);
                        }
                    }
                    _ => {
                        let back = ui.get_current_view() == 0;
                        sc_log(&format!(
                            "CHECK disconnected={}",
                            if back { "pass" } else { "fail" }
                        ));
                        sc_log("CONTROLLER_OK");
                        scenario_quit(app);
                    }
                },
                _ => {}
            }
            let _ = conn_at;
            let _ = hold;
        }
        "tour" => {
            let out_dir = app
                .args
                .out
                .clone()
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("screenshots"));
            let shot = |app: &Rc<AppInner>, sc_step: usize, label: &str| {
                match capture_window(app, &out_dir, label) {
                    Ok(p) => sc_log(&format!("SHOT {label} {}", p.display())),
                    Err(e) => sc_log(&format!("SHOT_FAIL {label} {e}")),
                }
                let _ = sc_step;
            };
            let mut advance = true;
            match step {
                0 => shot(app, step, "01-dashboard-dark-en"),
                1 => app.handle_select_view(1, &ui),
                2 => shot(app, step, "02-devices-dark-en"),
                3 => app.handle_select_view(2, &ui),
                4 => shot(app, step, "03-host-dark-en"),
                5 => app.handle_select_view(3, &ui),
                6 => shot(app, step, "04-settings-dark-en"),
                7 => {
                    app.handle_select_view(4, &ui);
                    let rows = run_diag(app);
                    present_diag(app, &rows);
                }
                8 => shot(app, step, "05-diagnostics-dark-en"),
                9 => {
                    app.handle_select_view(0, &ui);
                    app.handle_open_manual_connect();
                }
                10 => shot(app, step, "06-connect-dialog-dark-en"),
                11 => {
                    app.handle_close_connect();
                    app.handle_set_language("fa".into());
                }
                12 => shot(app, step, "07-dashboard-dark-fa"),
                13 => app.handle_select_view(2, &ui),
                14 => shot(app, step, "08-host-dark-fa"),
                15 => app.handle_select_view(3, &ui),
                16 => shot(app, step, "09-settings-dark-fa"),
                17 => {
                    app.handle_select_view(0, &ui);
                    app.handle_set_theme("light".into());
                    app.handle_set_language("en".into());
                }
                18 => shot(app, step, "10-dashboard-light-en"),
                19 => app.handle_select_view(2, &ui),
                20 => shot(app, step, "11-host-light-en"),
                21 => {
                    app.handle_select_view(0, &ui);
                    app.handle_set_theme("dark".into());
                    app.handle_set_language("en".into());
                    *app.search.borrow_mut() = String::new();
                    app.handle_search_changed("".into());
                }
                22 => {
                    if let Some(peer) = app.args.peer.clone() {
                        app.handle_open_manual_connect();
                        ui.set_connect_address(peer.as_str().into());
                        ui.set_connect_auth(0);
                        submit_connect(app);
                        if let Some(sc) = app.scenario.borrow_mut().as_mut() {
                            sc.phase = 1;
                            sc.step = 23;
                            sc.at = now + Duration::from_millis(300);
                        }
                    } else {
                        sc_log("TOUR_OK");
                        scenario_quit(app);
                        advance = false;
                    }
                }
                23 => {
                    advance = false;
                    let hold = Duration::from_millis(app.args.hold_ms.unwrap_or(2500));
                    match phase {
                        1 => {
                            if ui.get_current_view() == 5
                                && ui.get_viewer_state() == VIEWER_CONNECTED
                                && ui.get_viewer_has_image()
                            {
                                if let Some(sc) = app.scenario.borrow_mut().as_mut() {
                                    sc.phase = 2;
                                    sc.at = now + Duration::from_millis(1200);
                                }
                            } else if now.duration_since(started) > Duration::from_secs(25)
                                || (!ui.get_connect_busy()
                                    && ui.get_current_view() != 5
                                    && !ui.get_connect_error().is_empty())
                            {
                                sc_log("TOUR_CONNECT_FAIL");
                                scenario_quit(app);
                            } else if let Some(sc) = app.scenario.borrow_mut().as_mut() {
                                sc.at = now + Duration::from_millis(150);
                            }
                        }
                        2 => {
                            shot(app, step, "12-viewer-dark-en");
                            app.handle_viewer_set_side(2);
                            app.handle_viewer_list_files();
                            if let Some(sc) = app.scenario.borrow_mut().as_mut() {
                                sc.phase = 3;
                                sc.at = now + Duration::from_millis(900);
                            }
                        }
                        3 => {
                            shot(app, step, "13-viewer-files-dark-en");
                            app.handle_viewer_set_side(3);
                            if let Some(sc) = app.scenario.borrow_mut().as_mut() {
                                sc.phase = 4;
                                sc.at = now + Duration::from_millis(700);
                            }
                        }
                        4 => {
                            shot(app, step, "14-viewer-session-dark-en");
                            app.handle_viewer_set_side(1);
                            ui.set_viewer_chat_draft("Hello from the controller".into());
                            app.handle_viewer_send_chat();
                            if let Some(sc) = app.scenario.borrow_mut().as_mut() {
                                sc.phase = 5;
                                sc.at = now + Duration::from_millis(700);
                            }
                        }
                        5 => {
                            shot(app, step, "15-viewer-chat-dark-en");
                            app.handle_viewer_disconnect();
                            if let Some(sc) = app.scenario.borrow_mut().as_mut() {
                                sc.phase = 6;
                                sc.at = now + Duration::from_millis(600);
                            }
                        }
                        _ => {
                            let _ = hold;
                            sc_log("TOUR_OK");
                            scenario_quit(app);
                            advance = false;
                        }
                    }
                }
                _ => {
                    sc_log("TOUR_OK");
                    scenario_quit(app);
                    advance = false;
                }
            }
            if advance {
                let gap = match step {
                    0 | 12 | 18 | 8 => 700,
                    1 | 3 | 5 | 13 | 15 | 19 => 700,
                    9 => 650,
                    21 => 900,
                    _ => 450,
                };
                if step != 22 {
                    if let Some(sc) = app.scenario.borrow_mut().as_mut() {
                        sc.step += 1;
                        sc.at = now + Duration::from_millis(gap);
                    }
                }
            }
        }
        "noop" => {
            if now.duration_since(started) > Duration::from_millis(app.args.hold_ms.unwrap_or(3000))
            {
                sc_log("NOOP_OK");
                scenario_quit(app);
            } else if let Some(sc) = app.scenario.borrow_mut().as_mut() {
                sc.at = now + Duration::from_millis(100);
            }
        }
        _ => {
            sc_log(&format!("UNKNOWN_SCENARIO {name}"));
            scenario_quit(app);
        }
    }
}

impl AppInner {
    // Handler methods shared by the UI callbacks and the scenario driver.

    fn handle_select_view(&self, view: i32, ui: &AppWindow) {
        let view = view.clamp(0, 5);
        ui.set_current_view(view);
        if view == 3 {
            load_settings_form(self);
        }
        if view == 4 {
            let rows = run_diag(self);
            present_diag(self, &rows);
        }
        if view != 5 {
            refresh_lists(self);
        }
    }

    fn handle_set_language(&self, code: SharedString) {
        let lang = Lang::parse(code.as_str());
        {
            let mut cfg = self.cfg.lock().unwrap();
            cfg.language = lang.code().to_string();
        }
        if let Some(ui) = self.ui() {
            ui.set_lang_code(lang.code().into());
        }
        save_cfg(self);
        apply_locale(self);
        sync_config_props(self);
    }

    fn handle_set_theme(&self, mode: SharedString) {
        let mode_str = match mode.as_str() {
            "dark" => "dark",
            "light" => "light",
            "system" => "system",
            _ => return,
        };
        {
            let mut cfg = self.cfg.lock().unwrap();
            cfg.theme = mode_str.to_string();
        }
        save_cfg(self);
        apply_theme(self);
    }

    fn handle_open_manual_connect(&self) {
        show_connect_dialog(self, "", "", "", false);
    }

    fn handle_open_connect(
        &self,
        device_id: SharedString,
        address: SharedString,
        name: SharedString,
    ) {
        show_connect_dialog(
            self,
            device_id.as_str(),
            address.as_str(),
            name.as_str(),
            false,
        );
    }

    fn handle_open_pair(&self, device_id: SharedString, address: SharedString, name: SharedString) {
        show_connect_dialog(
            self,
            device_id.as_str(),
            address.as_str(),
            name.as_str(),
            true,
        );
    }

    fn handle_close_connect(&self) {
        if let Some(ui) = self.ui() {
            ui.set_connect_visible(false);
            ui.set_connect_busy(false);
            ui.set_connect_busy_text("".into());
            ui.set_connect_password("".into());
            ui.set_connect_code("".into());
            ui.set_connect_error("".into());
        }
        if self
            .ui()
            .map(|ui| ui.get_current_view() != 5)
            .unwrap_or(true)
        {
            self.connect_gen.set(self.connect_gen.get().wrapping_add(1));
            *self.session_cmd.borrow_mut() = None;
        }
    }

    fn handle_approval_response(self: &Rc<Self>, ok: bool) {
        respond_approval_rc(self, ok);
    }

    fn handle_viewer_disconnect(self: &Rc<Self>) {
        // Drop the command channel first so the session task ends without
        // attempting a reconnect.
        let tx = self.session_cmd.borrow_mut().take();
        if let Some(tx) = tx {
            let _ = tx.send(SessionCmd::Disconnect);
        }
        close_viewer_rc(self);
    }

    fn handle_viewer_toggle_fullscreen(&self) {
        if let Some(ui) = self.ui() {
            let new = !ui.get_viewer_fullscreen();
            ui.set_viewer_fullscreen(new);
            ui.window().set_fullscreen(new);
        }
    }

    fn handle_viewer_set_side(&self, tab: i32) {
        if let Some(ui) = self.ui() {
            if ui.get_viewer_side_panel() == tab {
                ui.set_viewer_side_panel(0);
            } else {
                let tab = tab.clamp(1, 3);
                ui.set_viewer_tab(tab);
                ui.set_viewer_side_panel(tab);
            }
        }
    }

    fn handle_viewer_send_chat(&self) {
        if let Some(ui) = self.ui() {
            let text = ui.get_viewer_chat_draft().trim().to_string();
            if text.is_empty() {
                return;
            }
            ui.set_viewer_chat_draft("".into());
            send_cmd(self, SessionCmd::Chat(text));
        }
    }

    fn handle_viewer_send_file(&self) {
        if let Some(ui) = self.ui() {
            let path = ui.get_viewer_file_path().trim().to_string();
            if path.is_empty() {
                toast_key(self, "file_path_missing", "", true);
                return;
            }
            if !Path::new(&path).is_file() {
                toast_key(self, "file_path_missing", &path, true);
                return;
            }
            ui.set_viewer_file_path("".into());
            send_cmd(self, SessionCmd::SendFile(path));
        }
    }

    fn handle_viewer_list_files(&self) {
        send_cmd(self, SessionCmd::ListFiles);
    }

    fn handle_viewer_download(&self, name: SharedString) {
        if let Some(ui) = self.ui() {
            let dir = ui.get_viewer_download_dir().trim().to_string();
            let dir = if dir.is_empty() {
                let cfg = self.cfg.lock().unwrap().clone();
                default_receive_dir(&self.paths, &cfg).display().to_string()
            } else {
                dir
            };
            send_cmd(
                self,
                SessionCmd::Download {
                    name: name.to_string(),
                    dir,
                },
            );
        }
    }

    fn handle_viewer_record_toggle(&self) {
        send_cmd(self, SessionCmd::RecordToggle);
    }

    fn handle_viewer_apply_resolution(&self) {
        if let Some(ui) = self.ui() {
            let w = ui.get_viewer_res_w().trim().parse::<u32>();
            let h = ui.get_viewer_res_h().trim().parse::<u32>();
            match (w, h) {
                (Ok(w), Ok(h))
                    if (lrd_proto::MIN_RESOLUTION..=lrd_proto::MAX_RESOLUTION).contains(&w)
                        && (lrd_proto::MIN_RESOLUTION..=lrd_proto::MAX_RESOLUTION).contains(&h) =>
                {
                    send_cmd(
                        self,
                        SessionCmd::SetResolution {
                            width: w,
                            height: h,
                        },
                    );
                }
                _ => toast_key(self, "err_invalid_value", "", true),
            }
        }
    }

    fn handle_viewer_apply_bitrate(&self) {
        if let Some(ui) = self.ui() {
            match ui.get_viewer_bitrate_setting().trim().parse::<u32>() {
                Ok(v) if (256..=200_000).contains(&v) => {
                    send_cmd(
                        self,
                        SessionCmd::SetQuality(lrd_proto::QualityUpdate {
                            max_bitrate_kbps: Some(v),
                            ..Default::default()
                        }),
                    );
                }
                _ => toast_key(self, "err_invalid_value", "", true),
            }
        }
    }

    fn handle_viewer_quality(&self, key: SharedString, value: i32) {
        let q = match key.as_str() {
            "fps" => lrd_proto::QualityUpdate {
                max_fps: Some(value.clamp(1, 120) as u32),
                ..Default::default()
            },
            "quality" => lrd_proto::QualityUpdate {
                jpeg_quality: Some(value.clamp(10, 100) as u8),
                ..Default::default()
            },
            _ => return,
        };
        send_cmd(self, SessionCmd::SetQuality(q));
    }

    fn handle_search_changed(&self, t: SharedString) {
        *self.search.borrow_mut() = t.to_string();
        refresh_lists(self);
    }

    fn handle_device_toggle_favorite(&self, device_id: SharedString) {
        let favorite = {
            let mut cfg = self.cfg.lock().unwrap();
            cfg.toggle_favorite(device_id.as_str())
        };
        save_cfg(self);
        refresh_lists(self);
        toast_key(
            self,
            if favorite {
                "favorite_added"
            } else {
                "favorite_removed"
            },
            "",
            false,
        );
    }

    fn handle_device_block(&self, device_id: SharedString) {
        let (name, _) = device_info(self, device_id.as_str());
        let now = unix_now();
        {
            let mut cfg = self.cfg.lock().unwrap();
            cfg.block(device_id.as_str(), &name, now);
        }
        save_cfg(self);
        refresh_lists(self);
        toast_key(self, "blocked_notice", &name, false);
    }

    fn handle_device_unblock(&self, device_id: SharedString) {
        let changed = {
            let mut cfg = self.cfg.lock().unwrap();
            cfg.unblock(device_id.as_str())
        };
        save_cfg(self);
        refresh_lists(self);
        if changed {
            toast_key(self, "unblocked_notice", "", false);
        }
    }

    fn handle_device_revoke(&self, device_id: SharedString) {
        let (name, _) = device_info(self, device_id.as_str());
        let changed = {
            let mut cfg = self.cfg.lock().unwrap();
            cfg.revoke(device_id.as_str())
        };
        save_cfg(self);
        refresh_lists(self);
        if changed {
            toast_key(self, "deleting_trusted", &name, false);
        }
    }

    fn handle_policy_toggle(&self, key: SharedString, value: bool) {
        let mut startup_changed = None;
        {
            let mut cfg = self.cfg.lock().unwrap();
            match key.as_str() {
                "unattended" => cfg.unattended = value,
                "require_trusted" => cfg.unattended_require_trusted = value,
                "allow_pairing" => cfg.allow_pairing = value,
                "clipboard" => cfg.clipboard_sync = value,
                "file_transfer" => cfg.file_transfer_enabled = value,
                "recording" => cfg.recording_enabled = value,
                "privacy" => cfg.privacy_mode = value,
                "startup" => match set_autostart(value) {
                    Ok(()) => cfg.startup_enabled = value,
                    Err(_) => {
                        startup_changed = Some(value);
                    }
                },
                _ => {}
            }
            if let Some(requested) = startup_changed {
                // Revert: autostart could not be changed on this system.
                let _ = requested;
                if let Some(ui) = self.ui() {
                    ui.set_cfg_startup(cfg.startup_enabled);
                }
                drop(cfg);
                toast_key(self, "startup_failed", "", true);
                return;
            }
            let snapshot = cfg.clone();
            sync_runtime_flags(&self.shared, &snapshot);
        }
        save_cfg(self);
        sync_config_props(self);
        refresh_lists(self);
    }

    fn handle_policy_perm(&self, group: SharedString, perm: SharedString, value: bool) {
        {
            let mut cfg = self.cfg.lock().unwrap();
            let perms = if group.as_str() == "trusted" {
                &mut cfg.trusted_permissions
            } else {
                &mut cfg.default_permissions
            };
            set_permission_bit(perms, perm.as_str(), value);
        }
        save_cfg(self);
    }
}

// Wrappers that take Rc so handlers and callbacks share one implementation.
fn respond_approval_rc(app: &Rc<AppInner>, ok: bool) {
    respond_approval(app, ok);
}

fn close_viewer_rc(app: &Rc<AppInner>) {
    close_viewer(app);
}

// ---------------------------------------------------------------------------
// Wiring
// ---------------------------------------------------------------------------

fn wire_callbacks(app: &Rc<AppInner>, ui: &AppWindow) {
    // Navigation
    {
        let a = app.clone();
        ui.on_select_view(move |v| {
            if let Some(ui) = a.ui() {
                a.handle_select_view(v, &ui);
            }
        });
    }
    {
        let a = app.clone();
        ui.on_set_language(move |code| a.handle_set_language(code));
    }
    {
        let a = app.clone();
        ui.on_set_theme(move |mode| a.handle_set_theme(mode));
    }
    {
        let a = app.clone();
        ui.on_toggle_hosting(move || toggle_hosting(&a));
    }
    {
        let a = app.clone();
        ui.on_refresh_discovered(move || {
            let identity = a.identity.clone();
            let registry = a.registry.clone();
            let tx = a.ui_tx.clone();
            let own = a.identity.device_id();
            a.rt.spawn(async move {
                if let Ok(peers) =
                    lrd_net::discovery::discover(&identity, Duration::from_millis(900)).await
                {
                    for p in peers {
                        if p.device_id != own {
                            registry.update(p);
                        }
                    }
                }
                let _ = tx.send(UiMsg::Refresh);
            });
            toast_key(&a, "discovered_toast", "", false);
        });
    }
    {
        let a = app.clone();
        ui.on_copy_device_id(move || {
            let id = a.identity.device_id();
            let mut clip = a.ui_clipboard.borrow_mut();
            if clip.is_none() {
                *clip = lrd_platform::open_clipboard();
            }
            let ok = clip.as_mut().and_then(|c| c.set_text(&id).ok()).is_some();
            drop(clip);
            if ok {
                toast_key(&a, "copied", "", false);
            } else {
                toast_key(&a, "err_clipboard_unavailable", "", true);
            }
        });
    }
    // Connect dialog
    {
        let a = app.clone();
        ui.on_open_manual_connect(move || a.handle_open_manual_connect());
    }
    {
        let a = app.clone();
        ui.on_open_connect(move |id, addr, name| a.handle_open_connect(id, addr, name));
    }
    {
        let a = app.clone();
        ui.on_open_pair(move |id, addr, name| a.handle_open_pair(id, addr, name));
    }
    {
        let a = app.clone();
        ui.on_close_connect(move || a.handle_close_connect());
    }
    {
        let a = app.clone();
        ui.on_submit_connect(move || submit_connect(&a));
    }
    {
        let a = app.clone();
        ui.on_set_connect_auth(move |i| {
            if let Some(ui) = a.ui() {
                ui.set_connect_auth(i.clamp(0, 2));
            }
        });
    }
    {
        let a = app.clone();
        ui.on_approval_response(move |ok| a.handle_approval_response(ok));
    }
    // Devices page
    {
        let a = app.clone();
        ui.on_device_toggle_favorite(move |id| a.handle_device_toggle_favorite(id));
    }
    {
        let a = app.clone();
        ui.on_device_block(move |id| a.handle_device_block(id));
    }
    {
        let a = app.clone();
        ui.on_device_unblock(move |id| a.handle_device_unblock(id));
    }
    {
        let a = app.clone();
        ui.on_device_revoke(move |id| a.handle_device_revoke(id));
    }
    {
        let a = app.clone();
        ui.on_open_rename(move |id, name| {
            if let Some(ui) = a.ui() {
                ui.set_rename_device_id(id);
                ui.set_rename_value(name);
                ui.set_rename_visible(true);
            }
        });
    }
    {
        let a = app.clone();
        ui.on_close_rename(move || {
            if let Some(ui) = a.ui() {
                ui.set_rename_visible(false);
            }
        });
    }
    {
        let a = app.clone();
        ui.on_submit_rename(move || {
            let Some(ui) = a.ui() else { return };
            let id = ui.get_rename_device_id().to_string();
            let name = ui.get_rename_value().trim().to_string();
            if name.is_empty() {
                return;
            }
            let changed = {
                let mut cfg = a.cfg.lock().unwrap();
                cfg.rename_device(&id, &name)
            };
            ui.set_rename_visible(false);
            if changed {
                save_cfg(&a);
                refresh_lists(&a);
                toast_key(&a, "renamed_notice", &name, false);
            }
        });
    }
    {
        let a = app.clone();
        ui.on_open_perms(move |id, name| {
            let toggles = {
                let cfg = a.cfg.lock().unwrap();
                cfg.trusted_devices
                    .iter()
                    .find(|d| d.device_id == id.as_str())
                    .map(|d| permission_toggles(d.permissions))
            };
            if let (Some(ui), Some((c, cl, f, d, s))) = (a.ui(), toggles) {
                ui.set_perm_device_id(id);
                ui.set_perm_device_name(name);
                ui.set_pm_control(c);
                ui.set_pm_clipboard(cl);
                ui.set_pm_files(f);
                ui.set_pm_display(d);
                ui.set_pm_system(s);
                ui.set_perm_visible(true);
            }
        });
    }
    {
        let a = app.clone();
        ui.on_close_perms(move || {
            if let Some(ui) = a.ui() {
                ui.set_perm_visible(false);
            }
        });
    }
    {
        let a = app.clone();
        ui.on_submit_perms(move || {
            let Some(ui) = a.ui() else { return };
            let id = ui.get_perm_device_id().to_string();
            let perms = toggled_permissions(
                ui.get_pm_control(),
                ui.get_pm_clipboard(),
                ui.get_pm_files(),
                ui.get_pm_display(),
                ui.get_pm_system(),
            );
            let changed = {
                let mut cfg = a.cfg.lock().unwrap();
                cfg.set_trusted_permissions(&id, perms)
            };
            ui.set_perm_visible(false);
            if changed {
                save_cfg(&a);
                refresh_lists(&a);
                toast_key(&a, "settings_saved", "", false);
            }
        });
    }
    {
        let a = app.clone();
        ui.on_search_changed(move |t| a.handle_search_changed(t));
    }
    // Host / policy
    {
        let a = app.clone();
        ui.on_policy_toggle(move |key, value| a.handle_policy_toggle(key, value));
    }
    {
        let a = app.clone();
        ui.on_policy_perm(move |group, perm, value| a.handle_policy_perm(group, perm, value));
    }
    // Settings
    {
        let a = app.clone();
        ui.on_rename_self(move || {
            let Some(ui) = a.ui() else { return };
            let name: String = ui.get_form_device_name().trim().chars().take(64).collect();
            if name.is_empty() {
                return;
            }
            {
                let mut cfg = a.cfg.lock().unwrap();
                cfg.device_name = name.clone();
                if let Ok(mut n) = a.shared.name.lock() {
                    *n = name.clone();
                }
            }
            save_cfg(&a);
            sync_config_props(&a);
            refresh_lists(&a);
            toast_key(&a, "renamed_notice", &name, false);
        });
    }
    {
        let a = app.clone();
        ui.on_apply_port(move || {
            let Some(ui) = a.ui() else { return };
            match ui.get_form_port().trim().parse::<u16>() {
                Ok(port) if port > 0 => {
                    let was_hosting = a.hosting.get();
                    if was_hosting {
                        stop_host(&a, true);
                    }
                    {
                        let mut cfg = a.cfg.lock().unwrap();
                        cfg.port = port;
                    }
                    save_cfg(&a);
                    if was_hosting {
                        start_host(&a);
                    }
                    sync_config_props(&a);
                    refresh_lists(&a);
                    toast_key(&a, "settings_saved", "", false);
                }
                _ => toast_key(&a, "err_invalid_port", "", true),
            }
        });
    }
    {
        let a = app.clone();
        ui.on_set_password(move || {
            let Some(ui) = a.ui() else { return };
            let p1 = ui.get_form_new_password().to_string();
            let p2 = ui.get_form_confirm_password().to_string();
            if p1.chars().count() < 8 {
                toast_key(&a, "password_too_short", "", true);
                return;
            }
            if p1 != p2 {
                toast_key(&a, "password_mismatch", "", true);
                return;
            }
            match hash_password(&p1) {
                Ok(hash) => {
                    {
                        let mut cfg = a.cfg.lock().unwrap();
                        cfg.password_hash = Some(hash);
                    }
                    save_cfg(&a);
                    ui.set_form_new_password("".into());
                    ui.set_form_confirm_password("".into());
                    sync_config_props(&a);
                    refresh_lists(&a);
                    toast_key(&a, "password_updated", "", false);
                }
                Err(e) => push_toast(&a, &e.to_string(), true),
            }
        });
    }
    {
        let a = app.clone();
        ui.on_clear_password(move || {
            {
                let mut cfg = a.cfg.lock().unwrap();
                cfg.password_hash = None;
            }
            save_cfg(&a);
            sync_config_props(&a);
            refresh_lists(&a);
            toast_key(&a, "password_cleared", "", false);
        });
    }
    {
        let a = app.clone();
        ui.on_save_stream(move |key, v| {
            {
                let mut cfg = a.cfg.lock().unwrap();
                match key.as_str() {
                    "fps" => cfg.max_fps = v.clamp(1, 120) as u32,
                    "quality" => cfg.jpeg_quality = v.clamp(10, 100) as u8,
                    _ => return,
                }
            }
            save_cfg(&a);
        });
    }
    {
        let a = app.clone();
        ui.on_apply_bitrate(move || {
            let Some(ui) = a.ui() else { return };
            match ui.get_form_bitrate().trim().parse::<u32>() {
                Ok(v) if (256..=200_000).contains(&v) => {
                    {
                        let mut cfg = a.cfg.lock().unwrap();
                        cfg.max_bitrate_kbps = v;
                    }
                    save_cfg(&a);
                    toast_key(&a, "settings_saved", "", false);
                }
                _ => toast_key(&a, "err_invalid_value", "", true),
            }
        });
    }
    {
        let a = app.clone();
        ui.on_save_path(move |kind| {
            let Some(ui) = a.ui() else { return };
            let (raw, key) = match kind.as_str() {
                "receive" => (ui.get_form_receive_dir().trim().to_string(), "receive"),
                "share" => (ui.get_form_share_dir().trim().to_string(), "share"),
                "record" => (ui.get_form_record_dir().trim().to_string(), "record"),
                _ => return,
            };
            let value = if raw.is_empty() { None } else { Some(raw) };
            {
                let mut cfg = a.cfg.lock().unwrap();
                match key {
                    "receive" => cfg.receive_dir = value,
                    "share" => cfg.share_dir = value,
                    "record" => cfg.recording_dir = value,
                    _ => {}
                }
            }
            save_cfg(&a);
            load_settings_form(&a);
            toast_key(&a, "settings_saved", "", false);
        });
    }
    {
        let a = app.clone();
        ui.on_run_diagnostics(move || {
            let rows = run_diag(&a);
            present_diag(&a, &rows);
        });
    }
    {
        let a = app.clone();
        ui.on_clear_history(move || {
            a.audit.clear_history();
            refresh_lists(&a);
            toast_key(&a, "history_cleared", "", false);
        });
    }
    // Viewer
    {
        let a = app.clone();
        ui.on_viewer_input_move(move |nx, ny| {
            let (w, h) = a.frame_dims.get();
            if w == 0 || h == 0 {
                return;
            }
            let x = (nx.clamp(0.0, 1.0) * w as f32).round() as i32;
            let y = (ny.clamp(0.0, 1.0) * h as f32).round() as i32;
            send_cmd(
                &a,
                SessionCmd::Input(InputEvent::MouseMove {
                    x: x.clamp(0, w as i32 - 1),
                    y: y.clamp(0, h as i32 - 1),
                }),
            );
        });
    }
    {
        let a = app.clone();
        ui.on_viewer_mouse_button(move |button, pressed| {
            let button = match button {
                1 => lrd_proto::MouseButton::Right,
                2 => lrd_proto::MouseButton::Middle,
                _ => lrd_proto::MouseButton::Left,
            };
            send_cmd(
                &a,
                SessionCmd::Input(InputEvent::MouseButton { button, pressed }),
            );
        });
    }
    {
        let a = app.clone();
        ui.on_viewer_scroll(move |dx, dy| {
            send_cmd(
                &a,
                SessionCmd::Input(InputEvent::MouseScroll {
                    dx: dx.round() as i32,
                    dy: dy.round() as i32,
                }),
            );
        });
    }
    {
        let a = app.clone();
        ui.on_viewer_key(move |text, pressed, ctrl, alt, shift, meta| {
            let Some(ui) = a.ui() else { return };
            let s = text.as_str();
            if s == "\u{1b}" && ui.get_viewer_fullscreen() {
                if pressed {
                    a.handle_viewer_toggle_fullscreen();
                }
                return;
            }
            for ev in key_events(s, pressed, ctrl, alt, shift, meta) {
                send_cmd(&a, SessionCmd::Input(ev));
            }
        });
    }
    {
        let a = app.clone();
        ui.on_viewer_set_fit(move |fit| {
            if let Some(ui) = a.ui() {
                ui.set_viewer_fit(fit);
            }
        });
    }
    {
        let a = app.clone();
        ui.on_viewer_toggle_fullscreen(move || a.handle_viewer_toggle_fullscreen());
    }
    {
        let a = app.clone();
        ui.on_viewer_set_side(move |tab| a.handle_viewer_set_side(tab));
    }
    {
        let a = app.clone();
        ui.on_viewer_disconnect(move || a.handle_viewer_disconnect());
    }
    {
        let a = app.clone();
        ui.on_viewer_reconnect(move || {
            let Some(ui) = a.ui() else { return };
            let spec = a.last_spec.borrow().clone();
            match spec {
                Some(spec) => {
                    let gen = a.connect_gen.get().wrapping_add(1);
                    ui.set_viewer_state(VIEWER_CONNECTING);
                    ui.set_viewer_state_text(tr(a.locale.get(), "connecting").into());
                    ui.set_viewer_error("".into());
                    ui.set_viewer_can_reconnect(false);
                    start_controller(&a, spec, gen);
                }
                None => toast_key(&a, "connection_failed", "", true),
            }
        });
    }
    {
        let a = app.clone();
        ui.on_viewer_select_monitor(move |id| {
            send_cmd(&a, SessionCmd::SelectMonitor(id.max(0) as u32));
        });
    }
    {
        let a = app.clone();
        ui.on_viewer_quality(move |key, v| a.handle_viewer_quality(key, v));
    }
    {
        let a = app.clone();
        ui.on_viewer_apply_bitrate(move || a.handle_viewer_apply_bitrate());
    }
    {
        let a = app.clone();
        ui.on_viewer_toggle_clipboard(move |on| {
            if let Some(ui) = a.ui() {
                ui.set_viewer_clipboard_on(on);
            }
            a.shared.clipboard_on.store(on, Ordering::Relaxed);
        });
    }
    {
        let a = app.clone();
        ui.on_viewer_send_chat(move || a.handle_viewer_send_chat());
    }
    {
        let a = app.clone();
        ui.on_viewer_send_file(move || a.handle_viewer_send_file());
    }
    {
        let a = app.clone();
        ui.on_viewer_list_files(move || a.handle_viewer_list_files());
    }
    {
        let a = app.clone();
        ui.on_viewer_download(move |name| a.handle_viewer_download(name));
    }
    {
        let a = app.clone();
        ui.on_viewer_record_toggle(move || a.handle_viewer_record_toggle());
    }
    {
        let a = app.clone();
        ui.on_viewer_clipboard_get(move || send_cmd(&a, SessionCmd::ClipboardGet));
    }
    {
        let a = app.clone();
        ui.on_viewer_clipboard_send(move || send_cmd(&a, SessionCmd::ClipboardSet));
    }
    {
        let a = app.clone();
        ui.on_viewer_lock(move || send_cmd(&a, SessionCmd::Lock));
    }
    {
        let a = app.clone();
        ui.on_viewer_cancel_transfer(move || send_cmd(&a, SessionCmd::CancelTransfer));
    }
    {
        let a = app.clone();
        ui.on_viewer_release_keys(move || send_cmd(&a, SessionCmd::ReleaseKeys));
    }
    {
        let a = app.clone();
        ui.on_viewer_apply_resolution(move || a.handle_viewer_apply_resolution());
    }
}

/// Stop background work, save configuration and leave the event loop.
fn request_quit(app: &Rc<AppInner>) {
    if app.quitting.replace(true) {
        return;
    }
    let _ = app.cfg.lock().unwrap().save(&app.paths.config_file());
    let tx = app.session_cmd.borrow_mut().take();
    if let Some(tx) = tx {
        let _ = tx.send(SessionCmd::Disconnect);
    }
    let tx = app.host_stop.borrow_mut().take();
    if let Some(tx) = tx {
        let _ = tx.send(());
    }
    let _ = slint::quit_event_loop();
}

fn show_window(app: &Rc<AppInner>) {
    if let Some(ui) = app.ui() {
        let _ = ui.show();
        ui.window().set_minimized(false);
    }
}

// ---------------------------------------------------------------------------
// main
// ---------------------------------------------------------------------------

fn main() {
    let args = Args::parse();
    let mut paths = Paths::resolve();
    if let Some(dir) = &args.config_dir {
        paths.config_dir = PathBuf::from(dir);
        paths.data_dir = paths.config_dir.join("data");
    }
    let (mut cfg, warn) = Config::load(&paths.config_file());
    if let Some(w) = warn {
        eprintln!("lrd-desktop: {w}");
    }
    if let Some(lang) = &args.lang {
        cfg.language = Lang::parse(lang).code().to_string();
    }
    if let Some(theme) = &args.theme {
        if matches!(theme.as_str(), "dark" | "light" | "system") {
            cfg.theme = theme.clone();
        }
    }
    let cfg = cfg.normalize();
    let _ = cfg.save(&paths.config_file());

    let identity = match lrd_core::secrets::load_or_create_identity(&paths) {
        Ok(id) => id,
        Err(e) => {
            eprintln!("lrd-desktop: cannot load device identity: {e}");
            std::process::exit(1);
        }
    };
    let audit = Arc::new(AuditLog::new(
        paths.security_log(),
        paths.history_file(),
        cfg.history_limit,
    ));
    let registry = Arc::new(PeerRegistry::new());

    let synthetic = args.synthetic.as_deref().map(parse_synthetic);
    let backend_choice = match synthetic {
        Some((w, h)) => BackendChoice::Synthetic {
            width: w,
            height: h,
        },
        None => BackendChoice::Native,
    };
    let display = lrd_platform::detect_display_server();
    let host_display = display.as_str().to_string();
    let mut host_warning = String::new();
    if synthetic.is_some() {
        host_warning = tr(Lang::parse(&cfg.language), "synthetic_warning").to_string();
    } else if display == lrd_platform::DisplayServer::Wayland {
        host_warning = tr(Lang::parse(&cfg.language), "wayland_unsupported").to_string();
    } else if display == lrd_platform::DisplayServer::None {
        host_warning = tr(Lang::parse(&cfg.language), "diag_capture_fail").to_string();
    }

    let rt = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(3)
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("lrd-desktop: cannot start runtime: {e}");
            std::process::exit(1);
        }
    };

    let (ui_tx, ui_rx) = mpsc::channel::<UiMsg>();
    let (approval_tx, approval_rx) = mpsc::channel::<ApprovalJob>();
    let slot: Arc<Mutex<Option<FrameSlot>>> = Arc::new(Mutex::new(None));
    let cfg_live = Arc::new(Mutex::new(cfg.clone()));
    let discovery_enabled = Arc::new(AtomicBool::new(false));
    let shared = Arc::new(Shared {
        identity: identity.clone(),
        local_id: identity.device_id(),
        name: Mutex::new(cfg.device_name.clone()),
        paths: paths.clone(),
        ui_tx: ui_tx.clone(),
        slot: slot.clone(),
        clipboard_on: AtomicBool::new(cfg.clipboard_sync),
        recording_allowed: AtomicBool::new(cfg.recording_enabled),
    });

    let ui = match AppWindow::new() {
        Ok(ui) => ui,
        Err(e) => {
            eprintln!("lrd-desktop: cannot create window: {e}");
            std::process::exit(1);
        }
    };

    let scenario = args.scenario.clone().map(|name| Scenario {
        name,
        step: 0,
        at: Instant::now() + Duration::from_millis(1400),
        phase: 0,
        conn_at: None,
        started: Instant::now(),
        done: false,
    });

    let app = Rc::new(AppInner {
        ui: ui.as_weak(),
        paths: paths.clone(),
        identity: identity.clone(),
        cfg: cfg_live.clone(),
        audit: audit.clone(),
        registry: registry.clone(),
        rt,
        shared: shared.clone(),
        ui_tx: ui_tx.clone(),
        ui_rx: RefCell::new(ui_rx),
        approval_tx: approval_tx.clone(),
        approval_rx: RefCell::new(approval_rx),
        pending_approval: RefCell::new(None),
        slot: slot.clone(),
        last_frame_seq: Cell::new(0),
        frame_dims: Cell::new((0, 0)),
        host_stop: RefCell::new(None),
        hosting: Cell::new(false),
        host_warning,
        host_display: host_display.clone(),
        synthetic,
        backend_choice,
        discovery_enabled: discovery_enabled.clone(),
        ui_clipboard: RefCell::new(None),
        session_cmd: RefCell::new(None),
        last_spec: RefCell::new(None),
        connect_gen: Cell::new(0),
        sessions: RefCell::new(BTreeMap::new()),
        chat: RefCell::new(Vec::new()),
        search: RefCell::new(String::new()),
        tray: RefCell::new(None),
        scenario: RefCell::new(scenario),
        args: args.clone(),
        quitting: Cell::new(false),
        locale: Cell::new(Lang::parse(&cfg.language)),
    });

    // Initial UI state.
    ui.set_version_text(env!("CARGO_PKG_VERSION").into());
    ui.set_lang_code(cfg.language.as_str().into());
    ui.set_host_warning(app.host_warning.clone().into());
    ui.set_host_display(host_display.clone().into());
    ui.set_host_config_path(paths.config_file().display().to_string().into());
    apply_locale(&app);
    apply_theme(&app);
    sync_config_props(&app);
    load_settings_form(&app);
    refresh_lists(&app);

    wire_callbacks(&app, &ui);

    // System tray.
    if !args.no_tray {
        match AppTray::new() {
            Ok(tray) => {
                let weak = Rc::downgrade(&app);
                {
                    let w = weak.clone();
                    tray.on_open_window(move || {
                        if let Some(a) = w.upgrade() {
                            show_window(&a);
                        }
                    });
                }
                {
                    let w = weak.clone();
                    tray.on_toggle_hosting(move || {
                        if let Some(a) = w.upgrade() {
                            toggle_hosting(&a);
                        }
                    });
                }
                {
                    let w = weak.clone();
                    tray.on_open_settings(move || {
                        if let Some(a) = w.upgrade() {
                            show_window(&a);
                            if let Some(ui) = a.ui() {
                                a.handle_select_view(3, &ui);
                            }
                        }
                    });
                }
                {
                    let w = weak.clone();
                    tray.on_quit_app(move || {
                        if let Some(a) = w.upgrade() {
                            request_quit(&a);
                        }
                    });
                }
                let hosting = false;
                tray.set_hosting(hosting);
                tray.set_tooltip_text(tr(app.locale.get(), "tray_tooltip_off").into());
                *app.tray.borrow_mut() = Some(tray);
            }
            Err(e) => eprintln!("lrd-desktop: system tray is not available: {e}"),
        }
    }

    // Closing the window hides it to the tray when a tray exists. Without a
    // tray (or in automated scenarios) closing ends the application, so the
    // process can never stay alive with no visible window and no way to quit.
    {
        let w = Rc::downgrade(&app);
        ui.window().on_close_requested(move || {
            if let Some(a) = w.upgrade() {
                if a.tray.borrow().is_some() && a.args.scenario.is_none() {
                    return slint::CloseRequestResponse::HideWindow;
                }
                request_quit(&a);
            }
            slint::CloseRequestResponse::HideWindow
        });
    }

    // Discovery service (announces only while hosting; always listens).
    {
        let identity = identity.clone();
        let registry = registry.clone();
        let enabled = discovery_enabled.clone();
        let name = cfg.device_name.clone();
        let port = cfg.port;
        let unattended = cfg.unattended;
        app.rt.spawn(async move {
            lrd_net::discovery::DiscoveryService::new(
                identity,
                name,
                port,
                lrd_codec::supported_codecs(),
                unattended,
                registry,
            )
            .with_enabled(enabled)
            .run()
            .await;
        });
    }

    // Timer 1: frame handoff (about 60 Hz while the viewer is open).
    {
        let w = Rc::downgrade(&app);
        let timer = slint::Timer::default();
        timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(16),
            move || {
                let Some(a) = w.upgrade() else { return };
                let Some(ui) = a.ui() else { return };
                if ui.get_current_view() != 5 {
                    return;
                }
                let next = {
                    let Ok(guard) = a.slot.lock() else { return };
                    let Some(slot) = guard.as_ref() else { return };
                    if slot.seq == a.last_frame_seq.get() {
                        return;
                    }
                    Some((slot.seq, slot.width, slot.height, slot.data.clone()))
                };
                if let Some((seq, width, height, data)) = next {
                    let mut buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(width, height);
                    let expected = (width as usize) * (height as usize) * 4;
                    if data.len() < expected {
                        return;
                    }
                    buf.make_mut_bytes().copy_from_slice(&data[..expected]);
                    let img = slint::Image::from_rgba8(buf);
                    a.last_frame_seq.set(seq);
                    a.frame_dims.set((width, height));
                    ui.set_viewer_source_width(width as i32);
                    ui.set_viewer_source_height(height as i32);
                    ui.set_viewer_res(format!("{width}x{height}").into());
                    ui.set_viewer_image(img);
                    ui.set_viewer_has_image(true);
                }
            },
        );
        std::mem::forget(timer);
    }

    // Timer 2: background messages, approval prompts, refresh, scenario.
    {
        let w = Rc::downgrade(&app);
        let timer = slint::Timer::default();
        let mut last_refresh = Instant::now();
        timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(50),
            move || {
                let Some(a) = w.upgrade() else { return };
                loop {
                    let msg = match a.ui_rx.borrow().try_recv() {
                        Ok(m) => m,
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => break,
                    };
                    handle_ui_msg(&a, msg);
                }
                poll_approvals(&a);
                if last_refresh.elapsed() >= Duration::from_millis(700) {
                    last_refresh = Instant::now();
                    if let Some(ui) = a.ui() {
                        if ui.get_current_view() != 5 {
                            sync_config_props(&a);
                            refresh_lists(&a);
                        }
                    }
                }
                scenario_tick(&a);
            },
        );
        std::mem::forget(timer);
    }

    if app.args.start_minimized && app.args.scenario.is_none() && app.tray.borrow().is_some() {
        let _ = ui.hide();
    }
    let result = ui.run();
    // Stop the host task when the event loop ends.
    if let Some(tx) = app.host_stop.borrow_mut().take() {
        let _ = tx.send(());
    }
    let tx = app.session_cmd.borrow_mut().take();
    if let Some(tx) = tx {
        let _ = tx.send(SessionCmd::Disconnect);
    }
    if let Err(e) = result {
        eprintln!("lrd-desktop: event loop error: {e}");
        std::process::exit(1);
    }
}
