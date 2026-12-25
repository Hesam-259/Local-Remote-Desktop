//! `lrdd` — headless host agent for Local Remote Desktop.
//!
//! Runs the LAN discovery responder and the QUIC session host. Incoming
//! connections are shown in the terminal and must be approved, unless the
//! device is paired or unattended access with password authentication is
//! configured.

use clap::Parser;
use lrd_core::auth::{ApprovalRequest, Approver};
use lrd_core::config::{Config, Paths};
use lrd_core::host::{describe_approval, BackendChoice, HostOptions};
use lrd_core::i18n::{tr, Lang};
use lrd_core::log::AuditLog;
use lrd_core::secrets::load_or_create_identity;
use lrd_net::discovery::{Announcement, DiscoveryService, PeerRegistry};
use lrd_proto::format_addr;
use std::io::{IsTerminal, Write};
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::Arc;

#[derive(Parser, Debug)]
#[command(
    name = "lrdd",
    version,
    about = "Local Remote Desktop host agent (LAN only, no internet)"
)]
struct Args {
    /// Override the configuration directory.
    #[arg(long)]
    config_dir: Option<String>,
    /// Override the device name (saved to the configuration).
    #[arg(long)]
    name: Option<String>,
    /// Listen address. Default 0.0.0.0:<config port>.
    #[arg(long)]
    bind: Option<String>,
    /// Use the synthetic test-pattern capture backend instead of the real screen.
    #[arg(long, value_name = "WxH", hide = true)]
    synthetic: Option<String>,
    /// Approve every incoming request without asking. Insecure; for tests and
    /// explicitly isolated lab networks only.
    #[arg(long, hide = true)]
    approve_all: bool,
    /// Do not prompt; reject requests that need approval.
    #[arg(long)]
    deny_all: bool,
    /// Language for terminal messages: en or fa.
    #[arg(long)]
    lang: Option<String>,
    /// Delete all security log events and exit.
    #[arg(long)]
    clear_logs: bool,
    /// Rotate the security log (keep the old file as .log.1) and exit.
    #[arg(long)]
    rotate_logs: bool,
    /// Export security events and connection history to a file and exit.
    #[arg(long, value_name = "FILE")]
    export_logs: Option<String>,
}

struct TerminalApprover {
    lang: Lang,
    interactive: bool,
    approve_all: bool,
    deny_all: bool,
}

impl Approver for TerminalApprover {
    fn approve(&self, req: &ApprovalRequest) -> bool {
        if self.approve_all && !self.deny_all {
            return true;
        }
        if self.deny_all || !self.interactive {
            return false;
        }
        println!("\n=== {} ===", tr(self.lang, "incoming_request"));
        println!("{}", describe_approval(req));
        print!("{} [y/N]: ", tr(self.lang, "approve"));
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        let n = std::io::stdin().read_line(&mut line).unwrap_or(0);
        if n == 0 {
            // stdin closed: fall back to /dev/tty where available.
            #[cfg(unix)]
            {
                if let Ok(mut tty) = std::fs::OpenOptions::new().read(true).open("/dev/tty") {
                    use std::io::BufRead;
                    let mut l = String::new();
                    if std::io::BufReader::new(&mut tty)
                        .read_line(&mut l)
                        .unwrap_or(0)
                        > 0
                    {
                        let ans = l.trim().to_lowercase();
                        return ans == "y" || ans == "yes";
                    }
                }
                return false;
            }
            #[cfg(not(unix))]
            {
                return false;
            }
        }
        let ans = line.trim().to_lowercase();
        ans == "y" || ans == "yes"
    }
}

fn local_ipv4_addresses() -> Vec<IpAddr> {
    // Determine the primary outbound address without sending any packet.
    let mut out = Vec::new();
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("192.0.2.1:9").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                if !addr.ip().is_unspecified() && !out.contains(&addr.ip()) {
                    out.push(addr.ip());
                }
            }
        }
    }
    out
}

#[tokio::main]
async fn main() {
    let args = Args::parse();
    if let Err(e) = run(args).await {
        eprintln!("lrdd: error: {e}");
        std::process::exit(1);
    }
}

async fn run(args: Args) -> Result<(), String> {
    let mut paths = Paths::resolve();
    if let Some(dir) = &args.config_dir {
        paths.config_dir = std::path::PathBuf::from(dir);
        paths.data_dir = paths.config_dir.join("data");
    }
    let (mut cfg, warn) = Config::load(&paths.config_file());
    if let Some(w) = warn {
        eprintln!("lrdd: {w}");
    }
    let mut dirty = false;
    if let Some(name) = &args.name {
        if !name.trim().is_empty() {
            cfg.device_name = name.trim().chars().take(64).collect();
            dirty = true;
        }
    }
    if let Some(lang) = &args.lang {
        cfg.language = Lang::parse(lang).code().to_string();
        dirty = true;
    }
    if dirty {
        cfg.save(&paths.config_file())
            .map_err(|e| format!("cannot save configuration: {e}"))?;
    }
    let lang = Lang::parse(&cfg.language);

    let identity =
        load_or_create_identity(&paths).map_err(|e| format!("cannot load identity: {e}"))?;
    let audit = Arc::new(AuditLog::new(
        paths.security_log(),
        paths.history_file(),
        cfg.history_limit,
    ));

    // Log management actions run and exit before starting the host.
    if args.clear_logs {
        audit
            .clear_security()
            .map_err(|e| format!("cannot clear security log: {e}"))?;
        println!("security log cleared");
        return Ok(());
    }
    if args.rotate_logs {
        audit
            .rotate_security()
            .map_err(|e| format!("cannot rotate security log: {e}"))?;
        println!("security log rotated");
        return Ok(());
    }
    if let Some(path) = &args.export_logs {
        let text = audit.export_text();
        std::fs::write(path, &text).map_err(|e| format!("cannot write {path}: {e}"))?;
        println!("logs exported to {path}");
        return Ok(());
    }

    let backend = match &args.synthetic {
        Some(spec) => {
            let (w, h) = spec
                .split_once('x')
                .and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))
                .unwrap_or((640, 360));
            eprintln!(
                "lrdd: WARNING: synthetic test backend active ({w}x{h}); this is NOT a real screen"
            );
            BackendChoice::Synthetic {
                width: w.clamp(16, 3840),
                height: h.clamp(16, 2160),
            }
        }
        None => BackendChoice::Native,
    };

    // Report platform capability early (non-fatal for explicit synthetic mode).
    if matches!(&backend, BackendChoice::Native) {
        match lrd_platform::detect_display_server() {
            lrd_platform::DisplayServer::X11 | lrd_platform::DisplayServer::Windows => {}
            lrd_platform::DisplayServer::Wayland => {
                eprintln!("lrdd: WARNING: {}", tr(lang, "wayland_unsupported"));
            }
            lrd_platform::DisplayServer::None => {
                eprintln!("lrdd: WARNING: no display server detected; capture will fail unless --synthetic is used");
            }
        }
    }

    let port = cfg.port;
    let bind: SocketAddr = match &args.bind {
        Some(b) => {
            let (host, p) =
                lrd_proto::parse_addr(b).ok_or_else(|| format!("invalid bind address {b}"))?;
            let ip: IpAddr = host
                .parse()
                .map_err(|_| format!("invalid bind IP {host}"))?;
            SocketAddr::new(ip, p)
        }
        None => SocketAddr::new(IpAddr::from([0, 0, 0, 0]), port),
    };

    let interactive = std::io::stdin().is_terminal() || std::env::var("LRD_FORCE_TTY").is_ok();
    let approver = Arc::new(TerminalApprover {
        lang,
        interactive,
        approve_all: args.approve_all,
        deny_all: args.deny_all,
    });

    // Discovery responder.
    let registry = Arc::new(PeerRegistry::new());
    let announcement = Announcement {
        device_id: identity.device_id(),
        name: cfg.device_name.clone(),
        port,
        public_key: hex::encode(identity.verifying_key()),
        codecs: lrd_codec::supported_codecs(),
        unattended: cfg.unattended,
    };
    let discovery = DiscoveryService::new(
        identity.clone(),
        cfg.device_name.clone(),
        port,
        announcement.codecs.clone(),
        cfg.unattended,
        registry.clone(),
    );
    tokio::spawn(discovery.run());

    // Print dashboard summary.
    println!("{} {}", tr(lang, "app_name"), env!("CARGO_PKG_VERSION"));
    println!("  {}: {}", tr(lang, "device_name"), cfg.device_name);
    println!("  {}: {}", tr(lang, "device_id"), identity.device_id());
    println!(
        "  {}: {}",
        tr(lang, "address"),
        format_addr(&bind.ip().to_string(), port)
    );
    for ip in local_ipv4_addresses() {
        println!("  LAN IP: {}", format_addr(&ip.to_string(), port));
    }
    println!(
        "  Status: {}",
        if cfg.unattended {
            tr(lang, "unattended_on")
        } else {
            tr(lang, "unattended_off")
        }
    );
    println!(
        "  Password authentication: {}",
        if cfg.password_hash.is_some() {
            "configured"
        } else {
            "not configured"
        }
    );
    if args.deny_all || !interactive && !args.approve_all {
        println!("  Note: approval prompts are disabled in this terminal; only paired devices can connect.");
    }
    println!("Press Ctrl+C to stop.\n");

    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let host_identity = identity.clone();
    let host_paths = paths.clone();
    let host_cfg = cfg.clone();
    let host_audit = audit.clone();

    let host_task = tokio::spawn(async move {
        lrd_core::run_host(
            HostOptions {
                identity: host_identity,
                bind,
                cfg: host_cfg,
                paths: host_paths,
                approver,
                backend,
                audit: host_audit,
                events: None,
                live_cfg: None,
            },
            rx,
        )
        .await
    });

    // Wait for Ctrl+C.
    let _ = tokio::signal::ctrl_c().await;
    println!("\nlrdd: shutting down...");
    let _ = tx.send(());
    match tokio::time::timeout(std::time::Duration::from_secs(5), host_task).await {
        Ok(Ok(Ok(()))) => {}
        Ok(Ok(Err(e))) => {
            eprintln!("lrdd: host stopped with error: {e}");
            std::process::exit(1);
        }
        Ok(Err(e)) => {
            eprintln!("lrdd: host task failed: {e}");
            std::process::exit(1);
        }
        Err(_) => eprintln!("lrdd: warning: shutdown timed out"),
    }
    Ok(())
}
