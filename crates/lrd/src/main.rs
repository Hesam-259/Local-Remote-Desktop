//! `lrd` — controller CLI for Local Remote Desktop.
//!
//! All network traffic is direct QUIC on the local network. No cloud service
//! is contacted.

use clap::{Parser, Subcommand};
use lrd_core::client::{connect, send_file, ClientEvent, ConnectParams, DecodedFrame, Recording};
use lrd_core::config::{unix_now, Config, Paths};
use lrd_core::i18n::{tr, Lang};
use lrd_core::log::{AuditLog, HistoryEntry};
use lrd_core::secrets::load_or_create_identity;
use lrd_crypto::{hash_password, pairing_code, Identity};
use lrd_net::discovery::discover;
use lrd_proto::{
    format_addr, parse_addr, AuthRequest, Codec, ControlMessage, InputEvent, Key, MouseButton,
    Permissions,
};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

static STOP: AtomicBool = AtomicBool::new(false);

#[derive(Parser, Debug)]
#[command(
    name = "lrd",
    version,
    about = "Local Remote Desktop controller (LAN only, no internet)"
)]
struct Cli {
    /// Override the configuration directory.
    #[arg(long, global = true)]
    config_dir: Option<String>,
    /// Language: en or fa.
    #[arg(long, global = true)]
    lang: Option<String>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand, Debug)]
#[allow(clippy::large_enum_variant)]
enum Cmd {
    /// Show local identity, configuration and platform status.
    Status,
    /// Discover devices on the local network.
    Discover {
        #[arg(long, default_value_t = 3)]
        timeout: u64,
        #[arg(long)]
        json: bool,
    },
    /// Connect to a device and start a remote session.
    Connect {
        /// Target address: IP, host name, optionally with :port.
        addr: String,
        /// Authentication: approval, password or pair.
        #[arg(long, default_value = "approval")]
        auth: String,
        /// Password for --auth password (or set LRD_PASSWORD).
        #[arg(long)]
        password: Option<String>,
        /// Pairing code for --auth pair (six digits).
        #[arg(long)]
        code: Option<String>,
        /// Expected peer device ID (pins the TLS identity).
        #[arg(long)]
        expected: Option<String>,
        /// Requested permissions, comma separated (default: all configured).
        #[arg(long)]
        permissions: Option<String>,
        /// Monitor ID to capture.
        #[arg(long)]
        monitor: Option<u32>,
        /// Maximum frames per second.
        #[arg(long)]
        fps: Option<u32>,
        /// Maximum bitrate in kbit/s.
        #[arg(long)]
        bitrate: Option<u32>,
        /// Keep the session open for this many seconds.
        #[arg(long)]
        duration: Option<u64>,
        /// Record received frames to an .mjpeg file.
        #[arg(long)]
        record: Option<String>,
        /// Send a local file to the host after connecting.
        #[arg(long)]
        send_file: Option<String>,
        /// Send text to the host clipboard.
        #[arg(long)]
        set_clipboard: Option<String>,
        /// Read the host clipboard.
        #[arg(long)]
        get_clipboard: bool,
        /// Send a chat message.
        #[arg(long)]
        chat: Option<String>,
        /// Ask the host to lock its workstation.
        #[arg(long)]
        lock: bool,
        /// Switch the captured monitor.
        #[arg(long)]
        select_monitor: Option<u32>,
        /// Read control commands from stdin while the session runs.
        #[arg(long)]
        interactive: bool,
        /// Print session statistics as JSON lines.
        #[arg(long)]
        json: bool,
        /// Do not request a session with view permission only.
        #[arg(long)]
        view_only: bool,
    },
    /// Pair with a host using a pairing code.
    Pair {
        addr: String,
        /// Pairing code shown on the host.
        #[arg(long)]
        code: Option<String>,
        /// Approve the host identity without asking (for scripts).
        #[arg(long)]
        yes: bool,
    },
    /// Manage the access password (Argon2id hashed).
    Password {
        #[command(subcommand)]
        cmd: PasswordCmd,
    },
    /// Manage trusted devices.
    Trust {
        #[command(subcommand)]
        cmd: TrustCmd,
    },
    /// Block a device immediately (also revokes trust).
    Block {
        device_id: String,
        #[arg(long)]
        name: Option<String>,
    },
    /// Remove a device from the block list.
    Unblock { device_id: String },
    /// Show or clear the connection history.
    History {
        #[arg(long)]
        clear: bool,
        #[arg(long)]
        json: bool,
    },
    /// Show or manage the security log.
    Logs {
        /// Show only the last N events.
        #[arg(long)]
        limit: Option<usize>,
        /// Delete all security events.
        #[arg(long)]
        clear: bool,
        /// Rotate the security log now (keeps the old file as .log.1).
        #[arg(long)]
        rotate: bool,
        /// Case-insensitive filter on event, name, address and detail.
        #[arg(long)]
        search: Option<String>,
        /// Export security events and connection history to a file.
        #[arg(long, value_name = "FILE")]
        export: Option<String>,
        /// Print events as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Run local diagnostics.
    Diagnostics,
}

#[derive(Subcommand, Debug)]
enum PasswordCmd {
    /// Set the access password.
    Set {
        #[arg(long)]
        password: Option<String>,
    },
    /// Remove the access password.
    Clear,
    /// Show whether a password is configured (never shows the hash).
    Status,
}

#[derive(Subcommand, Debug)]
enum TrustCmd {
    List,
    /// Add or update a trusted device.
    Add {
        device_id: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long, default_value = "control")]
        permissions: String,
    },
    /// Revoke trust for a device.
    Remove {
        device_id: String,
    },
}

struct Ctx {
    paths: Paths,
    cfg: Config,
    identity: Identity,
    lang: Lang,
}

fn load_ctx(cli: &Cli) -> Result<Ctx, String> {
    let mut paths = Paths::resolve();
    if let Some(dir) = &cli.config_dir {
        paths.config_dir = std::path::PathBuf::from(dir);
        paths.data_dir = paths.config_dir.join("data");
    }
    let (cfg, warn) = Config::load(&paths.config_file());
    if let Some(w) = warn {
        eprintln!("warning: {w}");
    }
    let identity =
        load_or_create_identity(&paths).map_err(|e| format!("cannot load identity: {e}"))?;
    let lang = cli
        .lang
        .as_deref()
        .map(Lang::parse)
        .unwrap_or_else(|| Lang::parse(&cfg.language));
    Ok(Ctx {
        paths,
        cfg,
        identity,
        lang,
    })
}

async fn resolve_addr(s: &str) -> Result<SocketAddr, String> {
    let (host, port) = parse_addr(s).ok_or_else(|| format!("invalid address: {s}"))?;
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return Ok(SocketAddr::new(ip, port));
    }
    let mut addrs = tokio::net::lookup_host((host.as_str(), port))
        .await
        .map_err(|e| format!("cannot resolve {host}: {e}"))?;
    addrs.next().ok_or_else(|| format!("cannot resolve {host}"))
}

fn client_bind_for(addr: &SocketAddr) -> SocketAddr {
    if addr.is_ipv6() {
        "[::]:0".parse().expect("valid bind")
    } else {
        "0.0.0.0:0".parse().expect("valid bind")
    }
}

async fn fetch_peer_id(identity: &Identity, addr: SocketAddr) -> Result<String, String> {
    let ep = lrd_net::Endpoint::client(identity, client_bind_for(&addr))
        .map_err(|e| format!("cannot open network endpoint: {e}"))?;
    let (conn, id) = tokio::time::timeout(Duration::from_secs(10), ep.connect(addr, None))
        .await
        .map_err(|_| "connection timed out".to_string())?
        .map_err(|e| format!("connection failed: {e}"))?;
    conn.close(0u32.into(), b"probe");
    Ok(id)
}

fn key_from_name(name: &str) -> Option<Key> {
    let table: &[(&str, Key)] = &[
        ("a", Key::A),
        ("b", Key::B),
        ("c", Key::C),
        ("d", Key::D),
        ("e", Key::E),
        ("f", Key::F),
        ("g", Key::G),
        ("h", Key::H),
        ("i", Key::I),
        ("j", Key::J),
        ("k", Key::K),
        ("l", Key::L),
        ("m", Key::M),
        ("n", Key::N),
        ("o", Key::O),
        ("p", Key::P),
        ("q", Key::Q),
        ("r", Key::R),
        ("s", Key::S),
        ("t", Key::T),
        ("u", Key::U),
        ("v", Key::V),
        ("w", Key::W),
        ("x", Key::X),
        ("y", Key::Y),
        ("z", Key::Z),
        ("0", Key::Digit0),
        ("1", Key::Digit1),
        ("2", Key::Digit2),
        ("3", Key::Digit3),
        ("4", Key::Digit4),
        ("5", Key::Digit5),
        ("6", Key::Digit6),
        ("7", Key::Digit7),
        ("8", Key::Digit8),
        ("9", Key::Digit9),
        ("enter", Key::Enter),
        ("return", Key::Enter),
        ("esc", Key::Escape),
        ("escape", Key::Escape),
        ("tab", Key::Tab),
        ("space", Key::Space),
        ("backspace", Key::Backspace),
        ("delete", Key::Delete),
        ("del", Key::Delete),
        ("insert", Key::Insert),
        ("home", Key::Home),
        ("end", Key::End),
        ("pageup", Key::PageUp),
        ("pagedown", Key::PageDown),
        ("up", Key::ArrowUp),
        ("down", Key::ArrowDown),
        ("left", Key::ArrowLeft),
        ("right", Key::ArrowRight),
        ("shift", Key::ShiftLeft),
        ("ctrl", Key::ControlLeft),
        ("control", Key::ControlLeft),
        ("alt", Key::AltLeft),
        ("meta", Key::MetaLeft),
        ("win", Key::MetaLeft),
        ("super", Key::MetaLeft),
        ("capslock", Key::CapsLock),
        ("minus", Key::Minus),
        ("equal", Key::Equal),
        ("comma", Key::Comma),
        ("period", Key::Period),
        ("slash", Key::Slash),
        ("backslash", Key::Backslash),
        ("semicolon", Key::Semicolon),
        ("quote", Key::Quote),
        ("backquote", Key::Backquote),
        ("bracketleft", Key::BracketLeft),
        ("bracketright", Key::BracketRight),
        ("f1", Key::F1),
        ("f2", Key::F2),
        ("f3", Key::F3),
        ("f4", Key::F4),
        ("f5", Key::F5),
        ("f6", Key::F6),
        ("f7", Key::F7),
        ("f8", Key::F8),
        ("f9", Key::F9),
        ("f10", Key::F10),
        ("f11", Key::F11),
        ("f12", Key::F12),
    ];
    table
        .iter()
        .find(|(n, _)| *n == name.to_lowercase())
        .map(|(_, k)| *k)
}

fn parse_command_line(
    line: &str,
    lang: Lang,
) -> Option<std::result::Result<InputEvent, ControlMessage>> {
    let mut parts = line.splitn(2, ' ');
    let cmd = parts.next()?.trim();
    let rest = parts.next().unwrap_or("").trim();
    match cmd {
        "move" => {
            let mut it = rest.split_whitespace();
            let x: i32 = it.next()?.parse().ok()?;
            let y: i32 = it.next()?.parse().ok()?;
            Some(Ok(InputEvent::MouseMove { x, y }))
        }
        "click" | "button" => {
            let mut it = rest.split_whitespace();
            let btn = match it.next()?.to_lowercase().as_str() {
                "left" | "l" => MouseButton::Left,
                "right" | "r" => MouseButton::Right,
                "middle" | "m" => MouseButton::Middle,
                "back" => MouseButton::Back,
                "forward" => MouseButton::Forward,
                _ => return None,
            };
            let pressed = match it.next().unwrap_or("down").to_lowercase().as_str() {
                "down" | "press" => true,
                "up" | "release" => false,
                _ => return None,
            };
            Some(Ok(InputEvent::MouseButton {
                button: btn,
                pressed,
            }))
        }
        "scroll" => {
            let mut it = rest.split_whitespace();
            let dx: i32 = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
            let dy: i32 = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
            Some(Ok(InputEvent::MouseScroll { dx, dy }))
        }
        "key" => {
            let mut it = rest.split_whitespace();
            let key = key_from_name(it.next()?)?;
            let pressed = match it.next().unwrap_or("down").to_lowercase().as_str() {
                "down" | "press" => true,
                "up" | "release" => false,
                _ => return None,
            };
            Some(Ok(InputEvent::Key { key, pressed }))
        }
        "text" => Some(Ok(InputEvent::Text {
            text: rest.to_string(),
        })),
        "chat" => Some(Err(ControlMessage::Chat {
            text: rest.to_string(),
        })),
        "lock" => Some(Err(ControlMessage::LockRemote)),
        "monitor" => {
            let id: u32 = rest.parse().ok()?;
            Some(Err(ControlMessage::SelectMonitor { id }))
        }
        "clip-get" => Some(Err(ControlMessage::ClipboardGet)),
        "clip-set" => Some(Err(ControlMessage::ClipboardSet {
            text: rest.to_string(),
        })),
        "release" => Some(Err(ControlMessage::ReleaseInput)),
        "resolution" => {
            let mut it = rest.split_whitespace();
            let w: u32 = it.next()?.parse().ok()?;
            let h: u32 = it.next()?.parse().ok()?;
            Some(Err(ControlMessage::SetResolution {
                width: w,
                height: h,
            }))
        }
        "quit" | "exit" => {
            let _ = lang;
            None
        }
        _ => None,
    }
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    if let Err(e) = run(cli).await {
        eprintln!("lrd: error: {e}");
        std::process::exit(1);
    }
}

async fn run(cli: Cli) -> Result<(), String> {
    // Reborrow fields because `cli` is moved into match arms.
    let ctx = load_ctx(&cli)?;
    match cli.cmd {
        Cmd::Status => cmd_status(&ctx),
        Cmd::Discover { timeout, json } => cmd_discover(&ctx, timeout, json).await,
        Cmd::Connect {
            addr,
            auth,
            password,
            code,
            expected,
            permissions,
            monitor,
            fps,
            bitrate,
            duration,
            record,
            send_file: send_file_path,
            set_clipboard,
            get_clipboard,
            chat,
            lock,
            select_monitor,
            interactive,
            json,
            view_only,
        } => {
            cmd_connect(
                ctx,
                addr,
                auth,
                password,
                code,
                expected,
                permissions,
                monitor,
                fps,
                bitrate,
                duration,
                record,
                send_file_path,
                set_clipboard,
                get_clipboard,
                chat,
                lock,
                select_monitor,
                interactive,
                json,
                view_only,
            )
            .await
        }
        Cmd::Pair { addr, code, yes } => cmd_pair(ctx, addr, code, yes).await,
        Cmd::Password { cmd } => cmd_password(ctx, cmd),
        Cmd::Trust { cmd } => cmd_trust(ctx, cmd),
        Cmd::Block { device_id, name } => {
            let mut ctx = ctx;
            ctx.cfg.block(
                &device_id,
                name.as_deref()
                    .unwrap_or(&device_id[..device_id.len().min(16)]),
                unix_now(),
            );
            save_cfg(&ctx)?;
            println!("blocked {}", device_id);
            Ok(())
        }
        Cmd::Unblock { device_id } => {
            let mut ctx = ctx;
            if ctx.cfg.unblock(&device_id) {
                save_cfg(&ctx)?;
                println!("unblocked {}", device_id);
                Ok(())
            } else {
                Err("device was not blocked".into())
            }
        }
        Cmd::History { clear, json } => cmd_history(&ctx, clear, json),
        Cmd::Logs {
            limit,
            clear,
            rotate,
            search,
            export,
            json,
        } => cmd_logs(
            &ctx,
            limit,
            clear,
            rotate,
            search.as_deref(),
            export.as_deref(),
            json,
        ),
        Cmd::Diagnostics => cmd_diagnostics(&ctx).await,
    }
}

fn save_cfg(ctx: &Ctx) -> Result<(), String> {
    ctx.cfg
        .save(&ctx.paths.config_file())
        .map_err(|e| format!("cannot save configuration: {e}"))
}

fn audit(ctx: &Ctx) -> AuditLog {
    AuditLog::new(
        ctx.paths.security_log(),
        ctx.paths.history_file(),
        ctx.cfg.history_limit,
    )
}

fn cmd_status(ctx: &Ctx) -> Result<(), String> {
    println!("{} {}", tr(ctx.lang, "app_name"), env!("CARGO_PKG_VERSION"));
    println!("  {}: {}", tr(ctx.lang, "device_name"), ctx.cfg.device_name);
    println!(
        "  {}: {}",
        tr(ctx.lang, "device_id"),
        ctx.identity.device_id()
    );
    println!("  Port: {}", ctx.cfg.port);
    println!(
        "  Password authentication: {}",
        if ctx.cfg.password_hash.is_some() {
            "configured"
        } else {
            "not configured"
        }
    );
    println!(
        "  Unattended access: {}",
        if ctx.cfg.unattended {
            "enabled"
        } else {
            "disabled"
        }
    );
    println!("  Trusted devices: {}", ctx.cfg.trusted_devices.len());
    println!("  Blocked devices: {}", ctx.cfg.blocked_devices.len());
    println!(
        "  FPS: {}  Bitrate cap: {} kbit/s  JPEG quality: {}",
        ctx.cfg.max_fps, ctx.cfg.max_bitrate_kbps, ctx.cfg.jpeg_quality
    );
    println!(
        "  Language: {} ({})  Theme: {}",
        ctx.lang.code(),
        ctx.lang.dir(),
        ctx.cfg.theme
    );
    println!(
        "  Privacy mode (black frames to controller only): {}",
        if ctx.cfg.privacy_mode { "on" } else { "off" }
    );
    println!(
        "  Display server: {}",
        lrd_platform::detect_display_server().as_str()
    );
    println!("  Codecs: {:?}", lrd_codec::supported_codecs());
    println!("  Config: {}", ctx.paths.config_file().display());
    Ok(())
}

async fn cmd_discover(ctx: &Ctx, timeout: u64, json: bool) -> Result<(), String> {
    eprintln!("{}", tr(ctx.lang, "discovering"));
    let peers = discover(&ctx.identity, Duration::from_secs(timeout.clamp(1, 60)))
        .await
        .map_err(|e| format!("discovery failed: {e}"))?;
    if json {
        let arr: Vec<serde_json::Value> = peers
            .iter()
            .map(|p| {
                serde_json::json!({
                    "device_id": p.device_id,
                    "name": p.name,
                    "address": format_addr(&p.addr.ip().to_string(), p.addr.port()),
                    "port": p.addr.port(),
                    "unattended": p.unattended,
                    "codecs": p.codecs,
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&arr).unwrap_or_else(|_| "[]".into())
        );
        return Ok(());
    }
    if peers.is_empty() {
        println!("{}", tr(ctx.lang, "no_devices"));
        return Ok(());
    }
    println!("{}:", tr(ctx.lang, "devices_found"));
    for p in peers {
        println!(
            "  {}  [{}]  {}  ({})",
            p.name,
            &p.device_id[..12],
            format_addr(&p.addr.ip().to_string(), p.addr.port()),
            if p.unattended {
                "unattended"
            } else {
                "approval"
            }
        );
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn cmd_connect(
    mut ctx: Ctx,
    addr: String,
    auth: String,
    password: Option<String>,
    code: Option<String>,
    expected: Option<String>,
    permissions: Option<String>,
    monitor: Option<u32>,
    fps: Option<u32>,
    bitrate: Option<u32>,
    duration: Option<u64>,
    record: Option<String>,
    send_file_path: Option<String>,
    set_clipboard: Option<String>,
    get_clipboard: bool,
    chat: Option<String>,
    lock: bool,
    select_monitor: Option<u32>,
    interactive: bool,
    json: bool,
    view_only: bool,
) -> Result<(), String> {
    let sock_addr = resolve_addr(&addr).await?;
    let audit_log = audit(&ctx);

    // Pick the expected peer ID from CLI, discovered/trusted records.
    let addr_key = sock_addr.to_string();
    let mut expected_id = expected.clone();
    if expected_id.is_none() {
        if let Some(k) = ctx
            .cfg
            .known_devices
            .values()
            .find(|k| k.last_addr == addr_key)
        {
            expected_id = Some(k.device_id.clone());
        }
    }

    let auth_request = match auth.to_lowercase().as_str() {
        "approval" => AuthRequest::Approval,
        "password" => {
            let pw = match password.or_else(|| std::env::var("LRD_PASSWORD").ok()) {
                Some(p) => p,
                None => {
                    use std::io::Write;
                    print!("{}: ", tr(ctx.lang, "password"));
                    let _ = std::io::stdout().flush();
                    let mut line = String::new();
                    std::io::stdin()
                        .read_line(&mut line)
                        .map_err(|e| format!("cannot read password: {e}"))?;
                    line.trim_end_matches(['\r', '\n']).to_string()
                }
            };
            AuthRequest::Password { password: pw }
        }
        "pair" => {
            if expected_id.is_none() {
                expected_id = Some(fetch_peer_id(&ctx.identity, sock_addr).await?);
            }
            let pair_code = match code {
                Some(c) => c,
                None => {
                    use std::io::Write;
                    println!(
                        "Pairing code shown on the host: {}",
                        pairing_code(
                            expected_id.as_deref().unwrap_or(""),
                            &ctx.identity.device_id()
                        )
                    );
                    print!("Enter the pairing code: ");
                    let _ = std::io::stdout().flush();
                    let mut line = String::new();
                    std::io::stdin()
                        .read_line(&mut line)
                        .map_err(|e| format!("cannot read code: {e}"))?;
                    line.trim().to_string()
                }
            };
            AuthRequest::Pair {
                code: Some(pair_code),
            }
        }
        other => {
            return Err(format!(
                "unknown auth mode '{other}' (use approval, password or pair)"
            ))
        }
    };

    let requested = if view_only {
        Permissions::VIEW
    } else if let Some(p) = &permissions {
        let names: Vec<&str> = p
            .split(',')
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect();
        Permissions::from_names(&names)
    } else {
        ctx.cfg.default_permissions
    };

    let params = ConnectParams {
        identity: &ctx.identity,
        name: &ctx.cfg.device_name,
        addr: sock_addr,
        expected_device_id: expected_id.clone(),
        auth: auth_request,
        permissions: requested,
        max_fps: fps.unwrap_or(ctx.cfg.max_fps).clamp(1, 120),
        max_bitrate_kbps: bitrate
            .unwrap_or(ctx.cfg.max_bitrate_kbps)
            .clamp(256, 200_000),
        codecs: vec![Codec::Mjpeg],
        monitor,
    };

    let mut session = match connect(params).await {
        Ok(s) => s,
        Err(e) => {
            audit_log.security(
                "connect_failed",
                expected_id.as_deref(),
                None,
                Some(&addr_key),
                Some(&e.to_string()),
            );
            return Err(format!("connection failed: {e}"));
        }
    };

    let peer_id = session.server.device_id.clone();
    let peer_name = session.server.name.clone();
    ctx.cfg
        .remember_device(&peer_id, &peer_name, &addr_key, unix_now());
    if session.paired {
        ctx.cfg.trust(
            &peer_id,
            &peer_name,
            Permissions::REMOTE_CONTROL,
            unix_now(),
        );
    }
    let _ = save_cfg(&ctx);
    audit_log.security(
        "connected",
        Some(&peer_id),
        Some(&peer_name),
        Some(&addr_key),
        Some(&format!(
            "permissions={}",
            session.permissions.names().join(",")
        )),
    );
    audit_log.history(&HistoryEntry {
        ts: unix_now(),
        direction: "outgoing".into(),
        device_id: peer_id.clone(),
        name: peer_name.clone(),
        addr: addr_key.clone(),
        outcome: "connected".into(),
        duration_secs: 0,
    });

    println!(
        "Connected to {} ({})  session={}  codec={:?}  {}x{}  permissions=[{}]{}",
        peer_name,
        &peer_id[..12],
        session.session_id,
        session.codec,
        session.frame_width,
        session.frame_height,
        session.permissions.names().join(", "),
        if session.paired { "  (paired)" } else { "" }
    );

    // One-shot actions before the receive loop.
    if let Some(text) = chat {
        session.send_chat(&text).await.map_err(|e| e.to_string())?;
        println!("chat sent");
    }
    if let Some(text) = &set_clipboard {
        session
            .set_clipboard(text)
            .await
            .map_err(|e| e.to_string())?;
        println!("clipboard sent");
    }
    if get_clipboard {
        match session.get_clipboard().await {
            Ok(Some(text)) => println!("clipboard: {text}"),
            Ok(None) => println!("clipboard: (empty)"),
            Err(e) => eprintln!("clipboard error: {e}"),
        }
    }
    if lock {
        session.lock_remote().await.map_err(|e| e.to_string())?;
        println!("lock requested");
    }
    if let Some(id) = select_monitor {
        session
            .select_monitor(id)
            .await
            .map_err(|e| e.to_string())?;
        println!("monitor switch requested");
    }
    if let Some(path) = &send_file_path {
        match send_file(&mut session, std::path::Path::new(path)).await {
            Ok(name) => println!("file sent: {name}"),
            Err(e) => {
                eprintln!("file transfer failed: {e}");
                let _ = session
                    .end_session(Some("file transfer failed".into()))
                    .await;
                return Err(e.to_string());
            }
        }
    }

    let one_shot_only = duration.is_none() && !interactive && record.is_none() && !json;
    if one_shot_only {
        session.end_session(None).await.map_err(|e| e.to_string())?;
        println!("session closed");
        return Ok(());
    }

    // Recording.
    let mut recording = match &record {
        Some(path) => {
            session.keep_encoded = true;
            Some(
                Recording::create(std::path::Path::new(path))
                    .map_err(|e| format!("cannot create recording: {e}"))?,
            )
        }
        None => None,
    };

    // Interactive input thread.
    let (cmd_tx, cmd_rx) = std::sync::mpsc::channel::<String>();
    if interactive {
        std::thread::spawn(move || {
            use std::io::BufRead;
            let stdin = std::io::stdin();
            for line in stdin.lock().lines() {
                match line {
                    Ok(l) => {
                        if cmd_tx.send(l).is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        });
        eprintln!("Interactive commands: move X Y | click left|right|middle down|up | scroll DX DY | key NAME down|up | text ... | chat ... | clip-get | clip-set ... | monitor ID | release | resolution W H | lock | quit");
    }

    // Ctrl+C handler.
    tokio::spawn(async {
        let _ = tokio::signal::ctrl_c().await;
        STOP.store(true, Ordering::SeqCst);
    });

    let start = Instant::now();
    let deadline = duration.map(|d| start + Duration::from_secs(d));
    let mut frames_window: u64 = 0;
    let mut bytes_window: u64 = 0;
    let mut frames_total: u64 = 0;
    let mut decode_ms_sum: f64 = 0.0;
    let mut last_stats = Instant::now();
    let mut end_reason = "completed".to_string();
    let mut pending_quit = false;

    loop {
        if STOP.load(Ordering::SeqCst) {
            end_reason = "interrupted".into();
            break;
        }
        if let Some(dl) = deadline {
            if Instant::now() >= dl {
                break;
            }
        }
        // Drain interactive commands.
        while let Ok(line) = cmd_rx.try_recv() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            match parse_command_line(trimmed, ctx.lang) {
                Some(Ok(ev)) => {
                    if let Err(e) = session.send_input(ev).await {
                        eprintln!("input error: {e}");
                    }
                }
                Some(Err(msg)) => {
                    if let Err(e) = session.send(&msg).await {
                        eprintln!("send error: {e}");
                    }
                }
                None => {
                    if matches!(trimmed, "quit" | "exit") {
                        pending_quit = true;
                    } else {
                        eprintln!("unknown command: {trimmed}");
                    }
                }
            }
        }
        if pending_quit {
            end_reason = "quit".into();
            break;
        }

        match tokio::time::timeout(Duration::from_millis(150), session.next_event()).await {
            Ok(Ok(Some(ClientEvent::Frame(frame)))) => {
                frames_window += 1;
                frames_total += 1;
                bytes_window += frame.encoded_len as u64;
                decode_ms_sum += frame.decode_ms as f64;
                if let Some(rec) = recording.as_mut() {
                    if let Some(jpeg) = &frame.encoded {
                        if let Err(e) = rec.write_jpeg(jpeg) {
                            eprintln!("recording error: {e}");
                            recording = None;
                        }
                    }
                }
                if json && frames_total == 1 {
                    print_frame_json(&frame);
                }
            }
            Ok(Ok(Some(ClientEvent::Message(msg)))) => match msg {
                ControlMessage::Error { code, message } => {
                    eprintln!("host error [{code}]: {message}");
                    if matches!(
                        code.as_str(),
                        "permission_denied" | "identity_mismatch" | "unsupported"
                    ) {
                        // Keep the session open for permission errors; the
                        // caller may continue with allowed operations.
                    }
                    if code == "unsupported" || code == "no_common_codec" {
                        end_reason = format!("host error: {code}");
                        break;
                    }
                }
                ControlMessage::SessionEnded { reason } => {
                    end_reason = format!("host ended session: {reason}");
                    break;
                }
                ControlMessage::SessionStarted {
                    monitor,
                    width,
                    height,
                    codec,
                    ..
                } => {
                    println!(
                        "switched: monitor {} {}x{} codec {:?}",
                        monitor.name, width, height, codec
                    );
                }
                ControlMessage::Chat { text } => {
                    println!("\n[chat from {}]: {text}", session.server.name)
                }
                ControlMessage::ClipboardSet { text } => {
                    println!("\n[clipboard from host]: {text}\n")
                }
                ControlMessage::ClipboardData { text } => {
                    println!("clipboard: {}", text.unwrap_or_default())
                }
                ControlMessage::FileDone { ok, reason, .. } => {
                    println!(
                        "file transfer {}: {}",
                        if ok { "done" } else { "failed" },
                        reason.unwrap_or_default()
                    );
                }
                other => {
                    if json {
                        eprintln!("message: {other:?}");
                    }
                }
            },
            Ok(Ok(None)) => {
                end_reason = "host closed connection".into();
                break;
            }
            Ok(Err(e)) => {
                end_reason = format!("connection error: {e}");
                break;
            }
            Err(_) => {} // timeout tick
        }

        if last_stats.elapsed() >= Duration::from_secs(1) {
            let elapsed = last_stats.elapsed().as_secs_f64();
            let fps = frames_window as f64 / elapsed;
            let kbps = bytes_window as f64 * 8.0 / 1000.0 / elapsed;
            let avg_decode = if frames_window > 0 {
                decode_ms_sum / frames_window as f64
            } else {
                0.0
            };
            let rtt = session.rtt_ms();
            let dropped = session.dropped_frames();
            if json {
                println!(
                    "{}",
                    serde_json::json!({
                        "type": "stats",
                        "fps": round1(fps),
                        "kbps": round1(kbps),
                        "rtt_ms": round1(rtt),
                        "resolution": format!("{}x{}", session.frame_width, session.frame_height),
                        "dropped_frames": dropped,
                        "decode_ms": round1(avg_decode),
                        "total_frames": frames_total,
                    })
                );
            } else {
                println!(
                    "fps={fps:.1} kbps={kbps:.0} ping={rtt:.1}ms res={}x{} dropped={dropped} decode={avg_decode:.1}ms frames={frames_total}",
                    session.frame_width, session.frame_height
                );
            }
            frames_window = 0;
            bytes_window = 0;
            decode_ms_sum = 0.0;
            last_stats = Instant::now();
        }
    }

    if let Some(rec) = recording {
        match rec.finish() {
            Ok(path) => println!("recording saved: {} (frames, see file)", path.display()),
            Err(e) => eprintln!("recording finalize error: {e}"),
        }
    }

    let duration_secs = start.elapsed().as_secs();
    let _ = session.end_session(None).await;
    let avg_fps = if duration_secs > 0 {
        frames_total as f64 / start.elapsed().as_secs_f64()
    } else {
        0.0
    };
    audit_log.security(
        "session_ended",
        Some(&peer_id),
        Some(&peer_name),
        Some(&addr_key),
        Some(&end_reason),
    );
    audit_log.history(&HistoryEntry {
        ts: unix_now(),
        direction: "outgoing".into(),
        device_id: peer_id,
        name: peer_name,
        addr: addr_key,
        outcome: "ended".into(),
        duration_secs,
    });
    if json {
        println!(
            "{}",
            serde_json::json!({
                "type": "summary",
                "frames": frames_total,
                "avg_fps": round1(avg_fps),
                "duration_secs": duration_secs,
                "end_reason": end_reason,
                "dropped_frames": session.dropped_frames(),
            })
        );
    } else {
        println!("session ended ({end_reason}): frames={frames_total} avg_fps={avg_fps:.1} duration={duration_secs}s");
    }
    Ok(())
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

fn print_frame_json(frame: &DecodedFrame) {
    println!(
        "{}",
        serde_json::json!({
            "type": "frame",
            "width": frame.image.width,
            "height": frame.image.height,
            "codec": frame.header.codec,
            "frame_id": frame.header.frame_id,
            "encoded_bytes": frame.encoded_len,
            "decode_ms": round1(frame.decode_ms as f64),
            "network_age_ms": round1(frame.network_age_us as f64 / 1000.0),
        })
    );
}

async fn cmd_pair(
    mut ctx: Ctx,
    addr: String,
    code: Option<String>,
    yes: bool,
) -> Result<(), String> {
    let sock_addr = resolve_addr(&addr).await?;
    let peer_id = fetch_peer_id(&ctx.identity, sock_addr).await?;
    let expected_code = pairing_code(&peer_id, &ctx.identity.device_id());
    let code = match code {
        Some(c) => c,
        None => {
            println!("Host: {} ({})", &peer_id[..12], sock_addr);
            println!("Pairing code: {}", expected_code);
            if !yes {
                use std::io::Write;
                print!("Confirm the host shows the same code and you approved the request [y/N]: ");
                let _ = std::io::stdout().flush();
                let mut line = String::new();
                std::io::stdin()
                    .read_line(&mut line)
                    .map_err(|e| e.to_string())?;
                let a = line.trim().to_lowercase();
                if a != "y" && a != "yes" {
                    return Err("pairing cancelled".into());
                }
            }
            expected_code
        }
    };
    let params = ConnectParams {
        identity: &ctx.identity,
        name: &ctx.cfg.device_name,
        addr: sock_addr,
        expected_device_id: Some(peer_id.clone()),
        auth: AuthRequest::Pair { code: Some(code) },
        permissions: Permissions::REMOTE_CONTROL,
        max_fps: 30,
        max_bitrate_kbps: 8000,
        codecs: vec![Codec::Mjpeg],
        monitor: None,
    };
    let mut session = connect(params)
        .await
        .map_err(|e| format!("pairing failed: {e}"))?;
    let name = session.server.name.clone();
    ctx.cfg
        .trust(&peer_id, &name, Permissions::REMOTE_CONTROL, unix_now());
    ctx.cfg
        .remember_device(&peer_id, &name, &sock_addr.to_string(), unix_now());
    save_cfg(&ctx)?;
    audit(&ctx).security(
        "pairing_added",
        Some(&peer_id),
        Some(&name),
        Some(&sock_addr.to_string()),
        None,
    );
    println!(
        "{}: {} ({})",
        tr(ctx.lang, "pair_success"),
        name,
        &peer_id[..12]
    );
    let _ = session.end_session(Some("pairing complete".into())).await;
    Ok(())
}

fn cmd_password(ctx: Ctx, cmd: PasswordCmd) -> Result<(), String> {
    let mut ctx = ctx;
    match cmd {
        PasswordCmd::Set { password } => {
            let pw = match password.or_else(|| std::env::var("LRD_PASSWORD").ok()) {
                Some(p) => p,
                None => {
                    use std::io::Write;
                    print!("New access password: ");
                    let _ = std::io::stdout().flush();
                    let mut line = String::new();
                    std::io::stdin()
                        .read_line(&mut line)
                        .map_err(|e| e.to_string())?;
                    line.trim_end_matches(['\r', '\n']).to_string()
                }
            };
            if pw.len() < 8 {
                return Err("password must be at least 8 characters".into());
            }
            let hash = hash_password(&pw).map_err(|e| format!("hashing failed: {e}"))?;
            ctx.cfg.password_hash = Some(hash);
            save_cfg(&ctx)?;
            println!("access password set (stored as Argon2id hash)");
            Ok(())
        }
        PasswordCmd::Clear => {
            ctx.cfg.password_hash = None;
            save_cfg(&ctx)?;
            println!("access password removed");
            Ok(())
        }
        PasswordCmd::Status => {
            println!(
                "password authentication: {}",
                if ctx.cfg.password_hash.is_some() {
                    "configured"
                } else {
                    "not configured"
                }
            );
            Ok(())
        }
    }
}

fn cmd_trust(ctx: Ctx, cmd: TrustCmd) -> Result<(), String> {
    let mut ctx = ctx;
    match cmd {
        TrustCmd::List => {
            if ctx.cfg.trusted_devices.is_empty() && ctx.cfg.blocked_devices.is_empty() {
                println!("no trusted or blocked devices");
                return Ok(());
            }
            for d in &ctx.cfg.trusted_devices {
                let expired = d.expires_at.map(|e| e <= unix_now()).unwrap_or(false);
                println!(
                    "trusted  {}  {}  permissions=[{}]  paired_at={}{}",
                    &d.device_id[..d.device_id.len().min(16)],
                    d.name,
                    d.permissions.names().join(", "),
                    d.paired_at,
                    if expired { "  (expired)" } else { "" }
                );
            }
            for d in &ctx.cfg.blocked_devices {
                println!(
                    "blocked  {}  {}  blocked_at={}",
                    &d.device_id[..d.device_id.len().min(16)],
                    d.name,
                    d.blocked_at
                );
            }
            Ok(())
        }
        TrustCmd::Add {
            device_id,
            name,
            permissions,
        } => {
            if device_id.len() != 64 || !device_id.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err("device id must be 64 hex characters".into());
            }
            let names: Vec<&str> = permissions
                .split(',')
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .collect();
            let perms = Permissions::from_names(&names);
            ctx.cfg.trust(
                &device_id,
                name.as_deref().unwrap_or("Trusted device"),
                perms,
                unix_now(),
            );
            save_cfg(&ctx)?;
            println!("device added to trusted list");
            Ok(())
        }
        TrustCmd::Remove { device_id } => {
            if ctx.cfg.revoke(&device_id) {
                save_cfg(&ctx)?;
                println!("device trust revoked");
                Ok(())
            } else {
                Err("device was not trusted".into())
            }
        }
    }
}

fn cmd_history(ctx: &Ctx, clear: bool, json: bool) -> Result<(), String> {
    let log = audit(ctx);
    if clear {
        log.clear_history();
        println!("history cleared");
        return Ok(());
    }
    let entries = log.read_history();
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&entries).unwrap_or_else(|_| "[]".into())
        );
        return Ok(());
    }
    if entries.is_empty() {
        println!("no connection history");
        return Ok(());
    }
    for e in entries {
        println!(
            "{}  {}  {} ({})  {}  {}s  {}",
            e.ts,
            e.direction,
            e.name,
            &e.device_id[..e.device_id.len().min(12)],
            e.addr,
            e.duration_secs,
            e.outcome
        );
    }
    Ok(())
}

fn cmd_logs(
    ctx: &Ctx,
    limit: Option<usize>,
    clear: bool,
    rotate: bool,
    search: Option<&str>,
    export: Option<&str>,
    json: bool,
) -> Result<(), String> {
    let log = audit(ctx);
    if clear {
        log.clear_security()
            .map_err(|e| format!("cannot clear security log: {e}"))?;
        println!("security log cleared");
        return Ok(());
    }
    if rotate {
        log.rotate_security()
            .map_err(|e| format!("cannot rotate security log: {e}"))?;
        println!("security log rotated");
        return Ok(());
    }
    if let Some(path) = export {
        let text = log.export_text();
        std::fs::write(path, &text).map_err(|e| format!("cannot write {path}: {e}"))?;
        println!("logs exported to {path}");
        return Ok(());
    }
    let events = match search {
        Some(q) => log.search_security(q),
        None => log.read_security(),
    };
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&events).unwrap_or_else(|_| "[]".into())
        );
        return Ok(());
    }
    let len = events.len();
    let start = limit.map(|l| len.saturating_sub(l)).unwrap_or(0);
    for e in &events[start..] {
        let mut parts = vec![format!("{}  {}", e.ts, e.event)];
        if let Some(d) = &e.device_id {
            parts.push(format!("device={}", &d[..d.len().min(12)]));
        }
        if let Some(n) = &e.name {
            parts.push(format!("name={n}"));
        }
        if let Some(a) = &e.addr {
            parts.push(format!("addr={a}"));
        }
        if let Some(d) = &e.detail {
            parts.push(format!("detail={d}"));
        }
        println!("{}", parts.join("  "));
    }
    if events.is_empty() {
        println!("no security events recorded");
    }
    Ok(())
}

async fn cmd_diagnostics(ctx: &Ctx) -> Result<(), String> {
    println!("Local Remote Desktop diagnostics");
    println!("  version: {}", env!("CARGO_PKG_VERSION"));
    println!("  os: {} {}", std::env::consts::OS, std::env::consts::ARCH);
    println!(
        "  display server detected: {}",
        lrd_platform::detect_display_server().as_str()
    );
    println!("  codecs supported: {:?}", lrd_codec::supported_codecs());
    println!("  listening port (config): {}", ctx.cfg.port);
    // Port availability.
    match std::net::UdpSocket::bind(("0.0.0.0", ctx.cfg.port)) {
        Ok(_) => println!("  UDP port {}: free (agent not running?)", ctx.cfg.port),
        Err(e) => println!("  UDP port {}: in use or unavailable ({e})", ctx.cfg.port),
    }
    // Encoder/decoder self test.
    let frame = lrd_proto::RawFrame::new(64, 48, vec![128; 64 * 48 * 4]);
    match lrd_codec::encode(Codec::Mjpeg, &frame, 75) {
        Ok(jpeg) => {
            let started = Instant::now();
            match lrd_codec::decode(Codec::Mjpeg, &jpeg) {
                Ok(decoded) => {
                    let ms = started.elapsed().as_secs_f64() * 1000.0;
                    println!(
                        "  MJPEG encode/decode: ok ({} bytes, decode {:.2} ms, {}x{})",
                        jpeg.len(),
                        ms,
                        decoded.width,
                        decoded.height
                    );
                }
                Err(e) => println!("  MJPEG decode: FAILED ({e})"),
            }
        }
        Err(e) => println!("  MJPEG encode: FAILED ({e})"),
    }
    match lrd_platform::open() {
        Ok(mut platform) => {
            println!("  capture backend: {}", platform.capture.backend_name());
            match platform.capture.monitors() {
                Ok(monitors) => {
                    for m in &monitors {
                        println!(
                            "  monitor {}: {} {}x{} at {},{}{}",
                            m.id,
                            m.name,
                            m.width,
                            m.height,
                            m.x,
                            m.y,
                            if m.primary { " (primary)" } else { "" }
                        );
                    }
                    let id = monitors
                        .iter()
                        .find(|m| m.primary)
                        .map(|m| m.id)
                        .unwrap_or(0);
                    let started = Instant::now();
                    match platform.capture.capture(id) {
                        Ok(f) => println!(
                            "  test capture: ok {}x{} in {:.1} ms",
                            f.width,
                            f.height,
                            started.elapsed().as_secs_f64() * 1000.0
                        ),
                        Err(e) => println!("  test capture: FAILED ({e})"),
                    }
                }
                Err(e) => println!("  monitor enumeration failed: {e}"),
            }
            match &mut platform.clipboard {
                Some(clip) => match clip.get_text() {
                    Ok(Some(t)) => println!("  clipboard: available ({} chars)", t.chars().count()),
                    Ok(None) => println!("  clipboard: available (empty)"),
                    Err(e) => println!("  clipboard: error ({e})"),
                },
                None => println!("  clipboard: not available on this platform backend"),
            }
        }
        Err(e) => println!("  capture backend: unavailable ({e})"),
    }
    println!(
        "  discovery: UDP {} broadcast + multicast {}+loopback",
        lrd_proto::DISCOVERY_PORT,
        lrd_proto::DISCOVERY_GROUP_V4
    );
    println!(
        "  firewall: allow UDP {} (discovery) and UDP {} (sessions) on the local network",
        lrd_proto::DISCOVERY_PORT,
        ctx.cfg.port
    );
    Ok(())
}
