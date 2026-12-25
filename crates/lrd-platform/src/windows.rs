//! Windows backends: GDI screen capture, `SendInput`/`SetCursorPos` input,
//! clipboard and workstation locking.
//!
//! The application runs as a normal per-user interactive process; it never
//! needs Administrator rights and does not try to capture or control the UAC
//! secure desktop.

use crate::{Capture, Clipboard, Input, PlatformError};
use lrd_proto::{Key, MonitorInfo, MouseButton, RawFrame};
use std::collections::HashSet;
use windows_sys::Win32::Foundation::{
    CloseHandle, GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, RECT,
};
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, EnumDisplayMonitors,
    GetDC, GetMonitorInfoW, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HDC, HGDIOBJ, HMONITOR, MONITORINFOEXW, SRCCOPY,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MOUSEEVENTF_HWHEEL,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN,
    MOUSEEVENTF_XUP, MOUSEINPUT, MOUSE_EVENT_FLAGS, VIRTUAL_KEY,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

const CF_UNICODETEXT: u32 = 13;
const WHEEL_DELTA: i32 = 120;
const MONITORINFOF_PRIMARY: u32 = 1;
const XBUTTON1: u32 = 1;
const XBUTTON2: u32 = 2;

#[link(name = "user32")]
extern "system" {
    fn SetCursorPos(x: i32, y: i32) -> i32;
    fn LockWorkStation() -> i32;
}

// ---------------------------------------------------------------------------
// Capture
// ---------------------------------------------------------------------------

pub struct WindowsCapture;

impl WindowsCapture {
    pub fn new() -> Result<Self, PlatformError> {
        Ok(WindowsCapture)
    }
}

struct MonitorEnumState {
    monitors: Vec<MonitorInfo>,
    origin: (i32, i32),
}

unsafe extern "system" fn enum_monitor_proc(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> windows_sys::Win32::Foundation::BOOL {
    let state = &mut *(lparam as *mut MonitorEnumState);
    let mut info: MONITORINFOEXW = std::mem::zeroed();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(hmonitor, &mut info.monitorInfo as *mut _ as *mut _) != 0 {
        let device = &info.szDevice;
        let len = device.iter().position(|&c| c == 0).unwrap_or(device.len());
        let name = String::from_utf16_lossy(&device[..len]);
        let r = info.monitorInfo.rcMonitor;
        let id = state.monitors.len() as u32;
        state.monitors.push(MonitorInfo {
            id,
            name: if name.is_empty() {
                format!("Display {id}")
            } else {
                name
            },
            x: r.left - state.origin.0,
            y: r.top - state.origin.1,
            width: (r.right - r.left).max(0) as u32,
            height: (r.bottom - r.top).max(0) as u32,
            primary: (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0,
            scale: 1.0,
        });
    }
    1
}

fn enumerate_monitors() -> Result<Vec<MonitorInfo>, PlatformError> {
    let origin = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
        )
    };
    let mut state = MonitorEnumState {
        monitors: Vec::new(),
        origin,
    };
    let ok = unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(enum_monitor_proc),
            &mut state as *mut _ as LPARAM,
        )
    };
    if ok == 0 || state.monitors.is_empty() {
        return Err(PlatformError::Other("EnumDisplayMonitors failed".into()));
    }
    Ok(state.monitors)
}

impl Capture for WindowsCapture {
    fn backend_name(&self) -> &'static str {
        "windows-gdi"
    }

    fn monitors(&self) -> Result<Vec<MonitorInfo>, PlatformError> {
        enumerate_monitors()
    }

    fn capture(&mut self, monitor_id: u32) -> Result<RawFrame, PlatformError> {
        let m = enumerate_monitors()?
            .into_iter()
            .find(|m| m.id == monitor_id)
            .ok_or(PlatformError::NoSuchMonitor(monitor_id))?;
        let (w, h) = (m.width as i32, m.height as i32);
        if w <= 0 || h <= 0 {
            return Err(PlatformError::Other("empty monitor".into()));
        }
        let origin = unsafe {
            (
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
            )
        };
        let src_x = m.x + origin.0;
        let src_y = m.y + origin.1;
        let bytes = (w as usize)
            .checked_mul(h as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| PlatformError::Other("monitor is too large".into()))?;

        // RAII wrappers: every GDI object and DC is released on every exit
        // path, including early errors.
        struct ScreenDc(HDC);
        impl Drop for ScreenDc {
            fn drop(&mut self) {
                if !self.0.is_null() {
                    unsafe { ReleaseDC(std::ptr::null_mut(), self.0) };
                }
            }
        }
        struct MemDc(HDC);
        impl Drop for MemDc {
            fn drop(&mut self) {
                if !self.0.is_null() {
                    unsafe { DeleteDC(self.0) };
                }
            }
        }
        struct Bitmap(HGDIOBJ);
        impl Drop for Bitmap {
            fn drop(&mut self) {
                if !self.0.is_null() {
                    unsafe { DeleteObject(self.0) };
                }
            }
        }

        // A top-down 32-bit DIBSection lets BitBlt write directly into a buffer
        // we own. GetDIBits is not used at all, avoiding its rule that the
        // bitmap must not be selected into a DC.
        let mut bi: BITMAPINFO = unsafe { std::mem::zeroed() };
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w;
        bi.bmiHeader.biHeight = -h; // top-down rows
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB;

        let screen_dc = ScreenDc(unsafe { GetDC(std::ptr::null_mut()) });
        if screen_dc.0.is_null() {
            return Err(PlatformError::Other("GetDC failed".into()));
        }
        let mem_dc = MemDc(unsafe { CreateCompatibleDC(screen_dc.0) });
        if mem_dc.0.is_null() {
            return Err(PlatformError::Other("CreateCompatibleDC failed".into()));
        }
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let bitmap_raw = unsafe {
            CreateDIBSection(
                mem_dc.0,
                &bi,
                DIB_RGB_COLORS,
                &mut bits,
                std::ptr::null_mut(),
                0,
            )
        };
        if bitmap_raw.is_null() || bits.is_null() {
            return Err(PlatformError::Other("CreateDIBSection failed".into()));
        }
        let bitmap = Bitmap(bitmap_raw);
        // Select into the memory DC only for BitBlt, then restore it.
        let old = unsafe { SelectObject(mem_dc.0, bitmap.0) };
        if old.is_null() || old as isize == -1 {
            return Err(PlatformError::Other("SelectObject failed".into()));
        }
        let blt = unsafe { BitBlt(mem_dc.0, 0, 0, w, h, screen_dc.0, src_x, src_y, SRCCOPY) };
        let restored = unsafe { SelectObject(mem_dc.0, old) };
        if blt == 0 {
            return Err(PlatformError::Other("BitBlt failed".into()));
        }
        if restored.is_null() || restored as isize == -1 {
            return Err(PlatformError::Other("SelectObject restore failed".into()));
        }
        // SAFETY: the DIBSection buffer is valid for `bytes` (w*h*4) and is no
        // longer selected into a DC after the restore above.
        let mut buf = unsafe { std::slice::from_raw_parts(bits as *const u8, bytes).to_vec() };
        // BGRA -> RGBA, force opaque alpha.
        for px in buf.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
            px[3] = 255;
        }
        Ok(RawFrame::new(w as u32, h as u32, buf))
    }
}

// ---------------------------------------------------------------------------
// Input
// ---------------------------------------------------------------------------

pub struct WindowsInput {
    held_keys: HashSet<u16>,
    held_buttons: HashSet<(MOUSE_EVENT_FLAGS, u32)>,
}

impl Default for WindowsInput {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowsInput {
    pub fn new() -> Self {
        WindowsInput {
            held_keys: HashSet::new(),
            held_buttons: HashSet::new(),
        }
    }

    fn send_mouse(
        flags: MOUSE_EVENT_FLAGS,
        dx: i32,
        dy: i32,
        data: u32,
    ) -> Result<(), PlatformError> {
        let input = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx,
                    dy,
                    mouseData: data,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        let n = unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) };
        if n != 1 {
            return Err(PlatformError::Other("SendInput(mouse) failed".into()));
        }
        Ok(())
    }

    fn send_key(vk: u16, up: bool) -> Result<(), PlatformError> {
        let mut flags: KEYBD_EVENT_FLAGS = 0;
        if up {
            flags |= KEYEVENTF_KEYUP;
        }
        if is_extended_key(vk) {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        let input = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk as VIRTUAL_KEY,
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        let n = unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) };
        if n != 1 {
            return Err(PlatformError::Other("SendInput(key) failed".into()));
        }
        Ok(())
    }
}

fn is_extended_key(vk: u16) -> bool {
    matches!(
        vk,
        0x21 | 0x22
            | 0x23
            | 0x24
            | 0x25
            | 0x26
            | 0x27
            | 0x28
            | 0x2D
            | 0x2E
            | 0x90
            | 0x2C
            | 0x6F
            | 0xA3
            | 0xA5
    )
}

impl Input for WindowsInput {
    fn mouse_move(&mut self, monitor: &MonitorInfo, x: i32, y: i32) -> Result<(), PlatformError> {
        let origin = unsafe {
            (
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
            )
        };
        let rx = monitor.x + origin.0 + x.clamp(0, monitor.width.saturating_sub(1) as i32);
        let ry = monitor.y + origin.1 + y.clamp(0, monitor.height.saturating_sub(1) as i32);
        let ok = unsafe { SetCursorPos(rx, ry) };
        if ok == 0 {
            return Err(PlatformError::Other("SetCursorPos failed".into()));
        }
        Ok(())
    }

    fn mouse_button(&mut self, button: MouseButton, pressed: bool) -> Result<(), PlatformError> {
        let (flags, data) = match (button, pressed) {
            (MouseButton::Left, true) => (MOUSEEVENTF_LEFTDOWN, 0),
            (MouseButton::Left, false) => (MOUSEEVENTF_LEFTUP, 0),
            (MouseButton::Right, true) => (MOUSEEVENTF_RIGHTDOWN, 0),
            (MouseButton::Right, false) => (MOUSEEVENTF_RIGHTUP, 0),
            (MouseButton::Middle, true) => (MOUSEEVENTF_MIDDLEDOWN, 0),
            (MouseButton::Middle, false) => (MOUSEEVENTF_MIDDLEUP, 0),
            (MouseButton::Back, true) => (MOUSEEVENTF_XDOWN, XBUTTON1),
            (MouseButton::Back, false) => (MOUSEEVENTF_XUP, XBUTTON1),
            (MouseButton::Forward, true) => (MOUSEEVENTF_XDOWN, XBUTTON2),
            (MouseButton::Forward, false) => (MOUSEEVENTF_XUP, XBUTTON2),
        };
        if pressed {
            self.held_buttons.insert((flags, data));
        } else {
            let down = match flags {
                MOUSEEVENTF_LEFTUP => MOUSEEVENTF_LEFTDOWN,
                MOUSEEVENTF_RIGHTUP => MOUSEEVENTF_RIGHTDOWN,
                MOUSEEVENTF_MIDDLEUP => MOUSEEVENTF_MIDDLEDOWN,
                _ => MOUSEEVENTF_XDOWN,
            };
            self.held_buttons.remove(&(down, data));
        }
        Self::send_mouse(flags, 0, 0, data)
    }

    fn scroll(&mut self, dx: i32, dy: i32) -> Result<(), PlatformError> {
        if dy != 0 {
            let amount = dy.clamp(-50, 50) * WHEEL_DELTA;
            Self::send_mouse(MOUSEEVENTF_WHEEL, 0, 0, amount as u32)?;
        }
        if dx != 0 {
            let amount = dx.clamp(-50, 50) * WHEEL_DELTA;
            Self::send_mouse(MOUSEEVENTF_HWHEEL, 0, 0, amount as u32)?;
        }
        Ok(())
    }

    fn key(&mut self, key: Key, pressed: bool) -> Result<(), PlatformError> {
        let Some(vk) = vk_for(key) else {
            return Err(PlatformError::Other(format!("no virtual key for {key:?}")));
        };
        if pressed {
            self.held_keys.insert(vk);
        } else {
            self.held_keys.remove(&vk);
        }
        Self::send_key(vk, !pressed)
    }

    fn text(&mut self, text: &str) -> Result<(), PlatformError> {
        // KEYEVENTF_UNICODE injects characters directly, independent of the
        // active keyboard layout; works for Persian and other scripts.
        for unit in text.encode_utf16() {
            for up in [false, true] {
                let mut flags: KEYBD_EVENT_FLAGS = KEYEVENTF_UNICODE;
                if up {
                    flags |= KEYEVENTF_KEYUP;
                }
                let input = INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: 0,
                            wScan: unit,
                            dwFlags: flags,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                };
                let n = unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) };
                if n != 1 {
                    return Err(PlatformError::Other("SendInput(text) failed".into()));
                }
            }
        }
        Ok(())
    }

    fn release_all(&mut self) -> Result<(), PlatformError> {
        let keys: Vec<u16> = self.held_keys.drain().collect();
        for vk in keys {
            let _ = Self::send_key(vk, true);
        }
        let buttons: Vec<(MOUSE_EVENT_FLAGS, u32)> = self.held_buttons.drain().collect();
        for (flags, data) in buttons {
            let _ = Self::send_mouse(flags, 0, 0, data);
        }
        Ok(())
    }
}

fn vk_for(key: Key) -> Option<u16> {
    let v = match key {
        Key::A => 0x41,
        Key::B => 0x42,
        Key::C => 0x43,
        Key::D => 0x44,
        Key::E => 0x45,
        Key::F => 0x46,
        Key::G => 0x47,
        Key::H => 0x48,
        Key::I => 0x49,
        Key::J => 0x4a,
        Key::K => 0x4b,
        Key::L => 0x4c,
        Key::M => 0x4d,
        Key::N => 0x4e,
        Key::O => 0x4f,
        Key::P => 0x50,
        Key::Q => 0x51,
        Key::R => 0x52,
        Key::S => 0x53,
        Key::T => 0x54,
        Key::U => 0x55,
        Key::V => 0x56,
        Key::W => 0x57,
        Key::X => 0x58,
        Key::Y => 0x59,
        Key::Z => 0x5a,
        Key::Digit0 => 0x30,
        Key::Digit1 => 0x31,
        Key::Digit2 => 0x32,
        Key::Digit3 => 0x33,
        Key::Digit4 => 0x34,
        Key::Digit5 => 0x35,
        Key::Digit6 => 0x36,
        Key::Digit7 => 0x37,
        Key::Digit8 => 0x38,
        Key::Digit9 => 0x39,
        Key::F1 => 0x70,
        Key::F2 => 0x71,
        Key::F3 => 0x72,
        Key::F4 => 0x73,
        Key::F5 => 0x74,
        Key::F6 => 0x75,
        Key::F7 => 0x76,
        Key::F8 => 0x77,
        Key::F9 => 0x78,
        Key::F10 => 0x79,
        Key::F11 => 0x7a,
        Key::F12 => 0x7b,
        Key::Escape => 0x1b,
        Key::Tab => 0x09,
        Key::CapsLock => 0x14,
        Key::ShiftLeft => 0xa0,
        Key::ShiftRight => 0xa1,
        Key::ControlLeft => 0xa2,
        Key::ControlRight => 0xa3,
        Key::AltLeft => 0xa4,
        Key::AltRight => 0xa5,
        Key::MetaLeft => 0x5b,
        Key::MetaRight => 0x5c,
        Key::Space => 0x20,
        Key::Enter => 0x0d,
        Key::Backspace => 0x08,
        Key::Insert => 0x2d,
        Key::Delete => 0x2e,
        Key::Home => 0x24,
        Key::End => 0x23,
        Key::PageUp => 0x21,
        Key::PageDown => 0x22,
        Key::ArrowUp => 0x26,
        Key::ArrowDown => 0x28,
        Key::ArrowLeft => 0x25,
        Key::ArrowRight => 0x27,
        Key::Minus => 0xbd,
        Key::Equal => 0xbb,
        Key::BracketLeft => 0xdb,
        Key::BracketRight => 0xdd,
        Key::Backslash => 0xdc,
        Key::Semicolon => 0xba,
        Key::Quote => 0xde,
        Key::Backquote => 0xc0,
        Key::Comma => 0xbc,
        Key::Period => 0xbe,
        Key::Slash => 0xbf,
        Key::PrintScreen => 0x2c,
        Key::ScrollLock => 0x91,
        Key::Pause => 0x13,
        Key::NumLock => 0x90,
        Key::Numpad0 => 0x60,
        Key::Numpad1 => 0x61,
        Key::Numpad2 => 0x62,
        Key::Numpad3 => 0x63,
        Key::Numpad4 => 0x64,
        Key::Numpad5 => 0x65,
        Key::Numpad6 => 0x66,
        Key::Numpad7 => 0x67,
        Key::Numpad8 => 0x68,
        Key::Numpad9 => 0x69,
        Key::NumpadAdd => 0x6b,
        Key::NumpadSubtract => 0x6d,
        Key::NumpadMultiply => 0x6a,
        Key::NumpadDivide => 0x6f,
        Key::NumpadDecimal => 0x6e,
        Key::NumpadEnter => 0x0d,
    };
    Some(v)
}

// ---------------------------------------------------------------------------
// Clipboard
// ---------------------------------------------------------------------------

pub struct WindowsClipboard;

impl Default for WindowsClipboard {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowsClipboard {
    pub fn new() -> Self {
        WindowsClipboard
    }
}

/// RAII clipboard lock: closes the clipboard on every path.
struct ClipboardGuard;
impl ClipboardGuard {
    fn open() -> Result<Self, PlatformError> {
        if unsafe { OpenClipboard(std::ptr::null_mut() as HWND) } == 0 {
            Err(PlatformError::Permission("OpenClipboard failed".into()))
        } else {
            Ok(ClipboardGuard)
        }
    }
}
impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        unsafe { CloseClipboard() };
    }
}

/// RAII global memory block. Ownership is moved to the clipboard on success.
struct GlobalBlock {
    handle: HGLOBAL,
    owned: bool,
}
impl Drop for GlobalBlock {
    fn drop(&mut self) {
        if self.owned {
            unsafe { GlobalFree(self.handle) };
        }
    }
}

impl Clipboard for WindowsClipboard {
    fn get_text(&mut self) -> Result<Option<String>, PlatformError> {
        let _clip = ClipboardGuard::open()?;
        unsafe {
            let handle: HANDLE = GetClipboardData(CF_UNICODETEXT);
            if handle.is_null() {
                return Ok(None);
            }
            // Bound the read by the allocated block size, never by scanning
            // the pointer until an arbitrary limit.
            let size = GlobalSize(handle);
            if size == 0 {
                return Err(PlatformError::Other(
                    "clipboard block has an invalid size".into(),
                ));
            }
            if size > crate::clipboard_text::MAX_CLIPBOARD_BYTES {
                return Err(PlatformError::Other("clipboard text is too large".into()));
            }
            let ptr = GlobalLock(handle) as *const u8;
            if ptr.is_null() {
                return Err(PlatformError::Other("GlobalLock failed".into()));
            }
            let slice = std::slice::from_raw_parts(ptr, size);
            let parsed = crate::clipboard_text::parse_utf16_block(slice);
            GlobalUnlock(handle);
            parsed
        }
    }

    fn set_text(&mut self, text: &str) -> Result<(), PlatformError> {
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let bytes = wide.len() * 2;
        if bytes > crate::clipboard_text::MAX_CLIPBOARD_BYTES {
            return Err(PlatformError::Other("clipboard text is too large".into()));
        }
        let _clip = ClipboardGuard::open()?;
        unsafe {
            if EmptyClipboard() == 0 {
                return Err(PlatformError::Other("EmptyClipboard failed".into()));
            }
            let handle = GlobalAlloc(GMEM_MOVEABLE, bytes);
            if handle.is_null() {
                return Err(PlatformError::Other("GlobalAlloc failed".into()));
            }
            let mut block = GlobalBlock {
                handle,
                owned: true,
            };
            let ptr = GlobalLock(handle) as *mut u16;
            if ptr.is_null() {
                return Err(PlatformError::Other("GlobalLock failed".into()));
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
            // GlobalUnlock returns FALSE when the lock count reaches zero,
            // which is the normal successful case for a single lock.
            let _ = GlobalUnlock(handle);
            if SetClipboardData(CF_UNICODETEXT, handle).is_null() {
                // Ownership was not transferred; GlobalBlock frees the memory.
                return Err(PlatformError::Other("SetClipboardData failed".into()));
            }
            block.owned = false;
            Ok(())
        }
    }
}

// Keep CloseHandle imported for future handle-based resources without warnings.
#[allow(dead_code)]
fn _unused(_: HANDLE) {
    let _ = CloseHandle;
}

/// Encrypt a small secret (the device identity seed) for the current Windows
/// user with DPAPI. Other users and other machines cannot decrypt it.
pub fn protect_secret(plain: &[u8]) -> Result<Vec<u8>, PlatformError> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    let input = CRYPT_INTEGER_BLOB {
        cbData: plain.len() as u32,
        pbData: plain.as_ptr() as *mut u8,
    };
    let mut out = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    let ok = unsafe {
        CryptProtectData(
            &input,
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )
    };
    if ok == 0 || out.pbData.is_null() {
        return Err(PlatformError::Other(format!(
            "DPAPI CryptProtectData failed: {}",
            std::io::Error::last_os_error()
        )));
    }
    let data = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec() };
    unsafe {
        LocalFree(out.pbData as *mut _);
    }
    Ok(data)
}

/// Decrypt a secret produced by [`protect_secret`].
pub fn unprotect_secret(blob: &[u8]) -> Result<Vec<u8>, PlatformError> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    let input = CRYPT_INTEGER_BLOB {
        cbData: blob.len() as u32,
        pbData: blob.as_ptr() as *mut u8,
    };
    let mut out = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    let ok = unsafe {
        CryptUnprotectData(
            &input,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )
    };
    if ok == 0 || out.pbData.is_null() {
        return Err(PlatformError::Other(format!(
            "DPAPI CryptUnprotectData failed: {}",
            std::io::Error::last_os_error()
        )));
    }
    let data = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec() };
    unsafe {
        LocalFree(out.pbData as *mut _);
    }
    Ok(data)
}

pub fn lock_workstation() -> Result<(), PlatformError> {
    let ok = unsafe { LockWorkStation() };
    if ok == 0 {
        Err(PlatformError::Other("LockWorkStation failed".into()))
    } else {
        Ok(())
    }
}
