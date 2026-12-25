//! Platform abstraction for screen capture, input injection, clipboard and
//! display management.
//!
//! Implemented backends:
//!  * Linux X11 (pure-Rust X protocol via `x11rb`): RandR monitor discovery,
//!    XShm or GetImage capture, XTest input injection.
//!  * Windows: GDI BitBlt capture, `SendInput`/`SetCursorPos` input,
//!    clipboard, `LockWorkStation`.
//!  * `synthetic`: deterministic test-pattern backend used by automated tests
//!    on machines without a display server. It is never selected by default.
//!
//! Implemented clipboard: Windows CF_UNICODETEXT and Linux X11 CLIPBOARD
//! (pure-Rust selection owner).
//! Not implemented: Wayland capture/input (the XDG portal + PipeWire path is
//! detected and reported as unsupported) and audio capture.

use lrd_proto::{Key, MonitorInfo, MouseButton, RawFrame};
use thiserror::Error;

pub mod clipboard_text;
#[cfg(target_os = "linux")]
pub mod linux;
pub mod pixel;
pub mod synthetic;
#[cfg(windows)]
pub mod windows;
#[cfg(target_os = "linux")]
pub mod x11_clipboard;

/// Secret protection helpers for the current OS. On Windows this is DPAPI
/// (`protect`/`unprotect`).
#[cfg(windows)]
pub mod protect {
    use crate::PlatformError;
    pub fn protect_secret(plain: &[u8]) -> Result<Vec<u8>, PlatformError> {
        crate::windows::protect_secret(plain)
    }
    pub fn unprotect_secret(blob: &[u8]) -> Result<Vec<u8>, PlatformError> {
        crate::windows::unprotect_secret(blob)
    }
}

#[derive(Debug, Error)]
pub enum PlatformError {
    #[error("display server unsupported: {0}")]
    Unsupported(String),
    #[error("platform error: {0}")]
    Other(String),
    #[error("permission denied: {0}")]
    Permission(String),
    #[error("monitor {0} not found")]
    NoSuchMonitor(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayServer {
    X11,
    Wayland,
    Windows,
    None,
}

impl DisplayServer {
    pub fn as_str(&self) -> &'static str {
        match self {
            DisplayServer::X11 => "x11",
            DisplayServer::Wayland => "wayland",
            DisplayServer::Windows => "windows",
            DisplayServer::None => "none",
        }
    }
}

/// Screen capture backend.
pub trait Capture: Send {
    fn backend_name(&self) -> &'static str;
    fn monitors(&self) -> Result<Vec<MonitorInfo>, PlatformError>;
    /// Capture one frame of `monitor_id` as RGBA8.
    fn capture(&mut self, monitor_id: u32) -> Result<RawFrame, PlatformError>;
}

/// Input injection backend. Implementations track pressed keys and buttons so
/// [`Input::release_all`] can release everything on disconnect.
pub trait Input: Send {
    fn mouse_move(&mut self, monitor: &MonitorInfo, x: i32, y: i32) -> Result<(), PlatformError>;
    fn mouse_button(&mut self, button: MouseButton, pressed: bool) -> Result<(), PlatformError>;
    /// `dy > 0` scrolls up, `dx > 0` scrolls right.
    fn scroll(&mut self, dx: i32, dy: i32) -> Result<(), PlatformError>;
    fn key(&mut self, key: Key, pressed: bool) -> Result<(), PlatformError>;
    /// Inject Unicode text as if typed by the user. Backends that cannot do
    /// this return `PlatformError::Unsupported`; the host then falls back to
    /// ASCII key mapping.
    fn text(&mut self, _text: &str) -> Result<(), PlatformError> {
        Err(PlatformError::Unsupported(
            "direct Unicode text input is not implemented by this backend".into(),
        ))
    }
    /// Release every key and mouse button currently held. Must be safe to call
    /// at any time (including when nothing is held).
    fn release_all(&mut self) -> Result<(), PlatformError>;
}

pub trait Clipboard: Send {
    fn get_text(&mut self) -> Result<Option<String>, PlatformError>;
    fn set_text(&mut self, text: &str) -> Result<(), PlatformError>;
}

/// Optional native resolution-change operation, injectable for tests.
pub type ResolutionFn =
    std::sync::Arc<dyn Fn(u32, u32, u32) -> Result<(), PlatformError> + Send + Sync>;

/// A complete set of platform backends for the current process.
pub struct Platform {
    pub display_server: DisplayServer,
    pub capture: Box<dyn Capture>,
    pub input: Box<dyn Input>,
    pub clipboard: Option<Box<dyn Clipboard>>,
    /// Overrides the built-in resolution implementation when set (tests).
    pub set_resolution: Option<ResolutionFn>,
}

/// Detect the display server from the environment without opening devices.
pub fn detect_display_server() -> DisplayServer {
    #[cfg(windows)]
    {
        DisplayServer::Windows
    }
    #[cfg(target_os = "linux")]
    {
        let session = std::env::var("XDG_SESSION_TYPE")
            .unwrap_or_default()
            .to_lowercase();
        let wayland = std::env::var("WAYLAND_DISPLAY")
            .map(|v| !v.is_empty())
            .unwrap_or(false);
        let display = std::env::var("DISPLAY")
            .map(|v| !v.is_empty())
            .unwrap_or(false);
        if (session == "wayland" || wayland) && !display {
            DisplayServer::Wayland
        } else if display {
            DisplayServer::X11
        } else if wayland {
            DisplayServer::Wayland
        } else {
            DisplayServer::None
        }
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        DisplayServer::None
    }
}

/// Open the native platform backends for the current display session.
pub fn open() -> Result<Platform, PlatformError> {
    match detect_display_server() {
        DisplayServer::Windows => open_windows(),
        DisplayServer::X11 => open_linux_x11(),
        DisplayServer::Wayland => Err(PlatformError::Unsupported(
            "Wayland sessions are detected but the XDG portal/PipeWire capture backend is not implemented; \
             log into an X11 (Xorg) session to use remote desktop on this machine"
                .into(),
        )),
        DisplayServer::None => Err(PlatformError::Unsupported(
            "no display server found (DISPLAY is not set)".into(),
        )),
    }
}

#[cfg(not(windows))]
fn open_windows() -> Result<Platform, PlatformError> {
    Err(PlatformError::Unsupported(
        "Windows backend is not available on this OS".into(),
    ))
}

#[cfg(windows)]
fn open_windows() -> Result<Platform, PlatformError> {
    let capture = windows::WindowsCapture::new()?;
    let input = windows::WindowsInput::new();
    let clipboard = windows::WindowsClipboard::new();
    Ok(Platform {
        display_server: DisplayServer::Windows,
        capture: Box::new(capture),
        input: Box::new(input),
        clipboard: Some(Box::new(clipboard)),
        set_resolution: None,
    })
}

#[cfg(target_os = "linux")]
fn open_linux_x11() -> Result<Platform, PlatformError> {
    let capture = linux::X11Capture::new()?;
    let input = linux::X11Input::new()?;
    // Clipboard is optional: a session without CLIPBOARD support still works.
    let clipboard = match linux::X11Clipboard::new() {
        Ok(c) => Some(Box::new(c) as Box<dyn Clipboard>),
        Err(e) => {
            eprintln!("platform: X11 clipboard unavailable: {e}");
            None
        }
    };
    Ok(Platform {
        display_server: DisplayServer::X11,
        capture: Box::new(capture),
        input: Box::new(input),
        clipboard,
        set_resolution: None,
    })
}

#[cfg(not(target_os = "linux"))]
fn open_linux_x11() -> Result<Platform, PlatformError> {
    Err(PlatformError::Unsupported(
        "the X11 backend is only available on Linux".into(),
    ))
}

/// Open only the clipboard backend, without screen capture or input.
/// Used by the controller to synchronize the local clipboard.
pub fn open_clipboard() -> Option<Box<dyn Clipboard>> {
    #[cfg(target_os = "linux")]
    {
        linux::X11Clipboard::new()
            .ok()
            .map(|c| Box::new(c) as Box<dyn Clipboard>)
    }
    #[cfg(windows)]
    {
        Some(Box::new(windows::WindowsClipboard::new()) as Box<dyn Clipboard>)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        None
    }
}

/// Lock the local workstation. Fails cleanly when the OS does not permit it.
pub fn lock_workstation() -> Result<(), PlatformError> {
    #[cfg(windows)]
    {
        windows::lock_workstation()
    }
    #[cfg(target_os = "linux")]
    {
        let status = std::process::Command::new("loginctl")
            .arg("lock-session")
            .status()
            .map_err(|e| PlatformError::Unsupported(format!("loginctl not available: {e}")))?;
        if status.success() {
            Ok(())
        } else {
            Err(PlatformError::Other("loginctl lock-session failed".into()))
        }
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        Err(PlatformError::Unsupported(
            "locking is not supported on this OS".into(),
        ))
    }
}

/// Request a new resolution for one monitor. Returns `Unsupported` when the
/// platform cannot change display modes. This is a best-effort operation:
/// callers must check the result and tell the user when it fails.
pub fn set_monitor_resolution(
    monitor_id: u32,
    width: u32,
    height: u32,
) -> Result<(), PlatformError> {
    set_monitor_resolution_with(monitor_id, width, height, None)
}

/// As [`set_monitor_resolution`], optionally using an injected implementation.
pub fn set_monitor_resolution_with(
    monitor_id: u32,
    width: u32,
    height: u32,
    resolution_fn: Option<&ResolutionFn>,
) -> Result<(), PlatformError> {
    if !(lrd_proto::MIN_RESOLUTION..=lrd_proto::MAX_RESOLUTION).contains(&width)
        || !(lrd_proto::MIN_RESOLUTION..=lrd_proto::MAX_RESOLUTION).contains(&height)
    {
        return Err(PlatformError::Other(format!(
            "resolution {width}x{height} is out of range"
        )));
    }
    if let Some(f) = resolution_fn {
        return f(monitor_id, width, height);
    }
    #[cfg(target_os = "linux")]
    {
        linux::set_resolution(monitor_id, width, height)
    }
    #[cfg(windows)]
    {
        let _ = (monitor_id, width, height);
        Err(PlatformError::Unsupported(
            "changing the display resolution is not implemented on Windows".into(),
        ))
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = (monitor_id, width, height);
        Err(PlatformError::Unsupported(
            "changing the display resolution is not supported on this OS".into(),
        ))
    }
}

/// True when the current process has a display on which capture can work
/// (used to decide whether the synthetic backend may be used in tests).
pub fn has_display() -> bool {
    matches!(
        detect_display_server(),
        DisplayServer::Windows | DisplayServer::X11
    )
}
