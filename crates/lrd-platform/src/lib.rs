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
//! Not implemented: Wayland capture/input (the XDG portal + PipeWire path is
//! detected and reported as unsupported), audio capture, Linux clipboard.

use lrd_proto::{Key, MonitorInfo, MouseButton, RawFrame};
use thiserror::Error;

#[cfg(target_os = "linux")]
pub mod linux;
pub mod synthetic;
#[cfg(windows)]
pub mod windows;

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
    /// Release every key and mouse button currently held. Must be safe to call
    /// at any time (including when nothing is held).
    fn release_all(&mut self) -> Result<(), PlatformError>;
}

pub trait Clipboard: Send {
    fn get_text(&mut self) -> Result<Option<String>, PlatformError>;
    fn set_text(&mut self, text: &str) -> Result<(), PlatformError>;
}

/// A complete set of platform backends for the current process.
pub struct Platform {
    pub display_server: DisplayServer,
    pub capture: Box<dyn Capture>,
    pub input: Box<dyn Input>,
    pub clipboard: Option<Box<dyn Clipboard>>,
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
    })
}

#[cfg(target_os = "linux")]
fn open_linux_x11() -> Result<Platform, PlatformError> {
    let capture = linux::X11Capture::new()?;
    let input = linux::X11Input::new()?;
    Ok(Platform {
        display_server: DisplayServer::X11,
        capture: Box::new(capture),
        input: Box::new(input),
        clipboard: None,
    })
}

#[cfg(not(target_os = "linux"))]
fn open_linux_x11() -> Result<Platform, PlatformError> {
    Err(PlatformError::Unsupported(
        "the X11 backend is only available on Linux".into(),
    ))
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

/// True when the current process has a display on which capture can work
/// (used to decide whether the synthetic backend may be used in tests).
pub fn has_display() -> bool {
    matches!(
        detect_display_server(),
        DisplayServer::Windows | DisplayServer::X11
    )
}
