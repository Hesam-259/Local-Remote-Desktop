//! Linux X11 backends.
//!
//! Uses the X11 wire protocol directly through `x11rb`'s pure-Rust
//! connection, so no C X11 libraries are required at build time.
//!  * Capture: XShm (MIT-SHM) when available, `GetImage` otherwise.
//!  * Input: XTest extension (`XTestFakeInput`).
//!  * Monitors: RandR 1.5 `GetMonitors`, falling back to the root window.
//!  * Clipboard: CLIPBOARD selection with UTF8_STRING (see `x11_clipboard`).

pub use crate::x11_clipboard::X11Clipboard;

use crate::pixel::{convert_to_rgba, ByteOrder, PixelFormat};
use crate::{Capture, Input, PlatformError};
use lrd_proto::{Key, MonitorInfo, MouseButton, RawFrame};
use std::collections::{HashMap, HashSet};
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::randr::{ConnectionExt as RandrExt, ModeInfo, Rotation};
use x11rb::protocol::shm::ConnectionExt as ShmExt;
use x11rb::protocol::xproto::{ConnectionExt as XprotoExt, ImageFormat, ImageOrder, Window};
use x11rb::protocol::xtest::{self, ConnectionExt as XtestExt};
use x11rb::rust_connection::RustConnection;

const XT_TEST_KEY_PRESS: u8 = 2;
const XT_TEST_KEY_RELEASE: u8 = 3;
const XT_TEST_BUTTON_PRESS: u8 = 4;
const XT_TEST_BUTTON_RELEASE: u8 = 5;
const XT_TEST_MOTION_NOTIFY: u8 = 6;

fn other<E: std::fmt::Display>(what: &str) -> impl FnOnce(E) -> PlatformError + '_ {
    move |e| PlatformError::Other(format!("X11 {what}: {e}"))
}

struct ShmSegment {
    id: i32,
    addr: *mut u8,
    size: usize,
}

// The segment is owned by one capture object and only accessed from its &mut
// methods.
unsafe impl Send for ShmSegment {}

impl ShmSegment {
    fn new(size: usize) -> Result<Self, PlatformError> {
        let size = (size + 4095) & !4095;
        // SAFETY: plain SysV shared memory calls with validated arguments.
        let id = unsafe { libc::shmget(libc::IPC_PRIVATE, size, libc::IPC_CREAT | 0o600) };
        if id < 0 {
            return Err(PlatformError::Other(format!(
                "shmget failed: {}",
                std::io::Error::last_os_error()
            )));
        }
        let addr = unsafe { libc::shmat(id, std::ptr::null(), 0) };
        if addr == (-1isize) as *mut libc::c_void {
            unsafe {
                libc::shmctl(id, libc::IPC_RMID, std::ptr::null_mut());
            }
            return Err(PlatformError::Other(format!(
                "shmat failed: {}",
                std::io::Error::last_os_error()
            )));
        }
        Ok(ShmSegment {
            id,
            addr: addr as *mut u8,
            size,
        })
    }
}

impl Drop for ShmSegment {
    fn drop(&mut self) {
        unsafe {
            libc::shmdt(self.addr as *const libc::c_void);
            libc::shmctl(self.id, libc::IPC_RMID, std::ptr::null_mut());
        }
    }
}

pub struct X11Capture {
    conn: RustConnection,
    root: Window,
    format: PixelFormat,
    shm_ok: bool,
    shm: Option<(ShmSegment, u32)>,
}

impl X11Capture {
    pub fn new() -> Result<Self, PlatformError> {
        let (conn, screen_num) = RustConnection::connect(None)
            .map_err(|e| PlatformError::Unsupported(format!("cannot open X11 display: {e}")))?;
        let setup = conn.setup();
        let screen = &setup.roots[screen_num];
        let root = screen.root;
        // Find the visual used by the root window to learn its color masks.
        let mut masks = None;
        'outer: for depth in &screen.allowed_depths {
            for visual in &depth.visuals {
                if visual.visual_id == screen.root_visual {
                    masks = Some((visual.red_mask, visual.green_mask, visual.blue_mask));
                    break 'outer;
                }
            }
        }
        let (red_mask, green_mask, blue_mask) = masks.ok_or_else(|| {
            PlatformError::Unsupported("X11 root visual was not found in the screen setup".into())
        })?;
        // The wire format of ZPixmap images is described by the pixmap
        // format matching the root depth (bits per pixel, scanline padding).
        let pf = setup
            .pixmap_formats
            .iter()
            .find(|f| f.depth == screen.root_depth)
            .ok_or_else(|| {
                PlatformError::Unsupported(format!(
                    "no X11 pixmap format for root depth {}",
                    screen.root_depth
                ))
            })?;
        let byte_order = if setup.image_byte_order == ImageOrder::LSB_FIRST {
            ByteOrder::LsbFirst
        } else {
            ByteOrder::MsbFirst
        };
        let format = PixelFormat {
            bits_per_pixel: pf.bits_per_pixel,
            scanline_pad: pf.scanline_pad,
            byte_order,
            red_mask,
            green_mask,
            blue_mask,
        };
        format.validate()?;
        let shm_ok = conn
            .extension_information(x11rb::protocol::shm::X11_EXTENSION_NAME)
            .ok()
            .flatten()
            .is_some()
            && conn
                .shm_query_version()
                .ok()
                .and_then(|c| c.reply().ok())
                .is_some();
        Ok(X11Capture {
            conn,
            root,
            format,
            shm_ok,
            shm: None,
        })
    }

    /// Pixel format used for capture (exposed for diagnostics/tests).
    pub fn pixel_format(&self) -> PixelFormat {
        self.format
    }
}

impl Capture for X11Capture {
    fn backend_name(&self) -> &'static str {
        if self.shm_ok {
            "x11-shm"
        } else {
            "x11-getimage"
        }
    }

    fn monitors(&self) -> Result<Vec<MonitorInfo>, PlatformError> {
        let root_geom = self
            .conn
            .get_geometry(self.root)
            .map_err(other("get_geometry"))?
            .reply()
            .map_err(other("get_geometry reply"))?;
        let mut monitors: Vec<MonitorInfo> = Vec::new();
        if self
            .conn
            .extension_information(x11rb::protocol::randr::X11_EXTENSION_NAME)
            .ok()
            .flatten()
            .is_some()
        {
            if let Ok(reply) = self
                .conn
                .randr_get_monitors(self.root, true)
                .map_err(other("randr"))?
                .reply()
            {
                let mut idx = 0u32;
                for m in reply.monitors {
                    if m.width == 0 || m.height == 0 {
                        continue;
                    }
                    let name = self
                        .conn
                        .get_atom_name(m.name)
                        .ok()
                        .and_then(|c| c.reply().ok())
                        .map(|r| String::from_utf8_lossy(&r.name).to_string())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| format!("Monitor {idx}"));
                    monitors.push(MonitorInfo {
                        id: idx,
                        name,
                        x: m.x as i32,
                        y: m.y as i32,
                        width: m.width as u32,
                        height: m.height as u32,
                        primary: m.primary,
                        scale: 1.0,
                    });
                    idx += 1;
                }
            }
        }
        if monitors.is_empty() {
            monitors.push(MonitorInfo {
                id: 0,
                name: "Screen".into(),
                x: 0,
                y: 0,
                width: root_geom.width as u32,
                height: root_geom.height as u32,
                primary: true,
                scale: 1.0,
            });
        } else if !monitors.iter().any(|m| m.primary) {
            monitors[0].primary = true;
        }
        Ok(monitors)
    }

    fn capture(&mut self, monitor_id: u32) -> Result<RawFrame, PlatformError> {
        let monitor = self
            .monitors()?
            .into_iter()
            .find(|m| m.id == monitor_id)
            .ok_or(PlatformError::NoSuchMonitor(monitor_id))?;
        let (w, h) = (monitor.width, monitor.height);
        if w == 0 || h == 0 || w > u16::MAX as u32 || h > u16::MAX as u32 {
            return Err(PlatformError::Other(format!(
                "unsupported monitor size {w}x{h}"
            )));
        }
        self.format.validate()?;
        let needed = self
            .format
            .buffer_size(w, h)
            .ok_or_else(|| PlatformError::Other("monitor image is too large".into()))?;

        if self.shm_ok {
            let recreate = match &self.shm {
                Some((seg, _)) => seg.size < needed,
                None => true,
            };
            if recreate {
                if let Some((old, old_xid)) = self.shm.take() {
                    let _ = self.conn.shm_detach(old_xid);
                    let _ = self.conn.flush();
                    drop(old);
                }
                let xid = self
                    .conn
                    .generate_id()
                    .map_err(other("generate_id for shm"))?;
                let seg = ShmSegment::new(needed)?;
                // The first argument is the X resource ID (shmseg), the second
                // is the SysV shared memory segment id. Both must be distinct.
                self.conn
                    .shm_attach(xid, seg.id as u32, false)
                    .map_err(other("shm_attach"))?
                    .check()
                    .map_err(other("shm_attach check"))?;
                self.shm = Some((seg, xid));
            }
            let (seg, xid) = self.shm.as_ref().unwrap();
            let img = self.conn.shm_get_image(
                self.root,
                monitor.x as i16,
                monitor.y as i16,
                w as u16,
                h as u16,
                u32::MAX,
                u8::from(ImageFormat::Z_PIXMAP),
                *xid,
                0,
            );
            match img {
                Ok(cookie) => {
                    cookie.reply().map_err(other("shm_get_image"))?;
                    // SAFETY: the server filled `needed` bytes in the attached
                    // segment. The buffer stays alive until we finish copying.
                    let slice = unsafe { std::slice::from_raw_parts(seg.addr, needed) };
                    let rgba = convert_to_rgba(slice, w, h, &self.format)?;
                    return Ok(RawFrame::new(w, h, rgba));
                }
                Err(_) => {
                    // Fall through to GetImage on protocol errors.
                }
            }
        }

        let reply = self
            .conn
            .get_image(
                ImageFormat::Z_PIXMAP,
                self.root,
                monitor.x as i16,
                monitor.y as i16,
                w as u16,
                h as u16,
                u32::MAX,
            )
            .map_err(other("get_image"))?
            .reply()
            .map_err(other("get_image reply"))?;
        let rgba = convert_to_rgba(&reply.data, w, h, &self.format)?;
        Ok(RawFrame::new(w, h, rgba))
    }
}

/// Change the resolution of one RandR monitor by switching its CRTC to a
/// matching mode (creating the mode when the server offers none).
pub fn set_resolution(monitor_id: u32, width: u32, height: u32) -> Result<(), PlatformError> {
    let (conn, screen_num) = RustConnection::connect(None)
        .map_err(|e| PlatformError::Unsupported(format!("cannot open X11 display: {e}")))?;
    let root = conn.setup().roots[screen_num].root;
    if conn
        .extension_information(x11rb::protocol::randr::X11_EXTENSION_NAME)
        .ok()
        .flatten()
        .is_none()
    {
        return Err(PlatformError::Unsupported(
            "the X server has no RandR extension".into(),
        ));
    }
    let mon_reply = conn
        .randr_get_monitors(root, true)
        .map_err(other("randr get_monitors"))?
        .reply()
        .map_err(other("randr get_monitors reply"))?;
    let monitor = mon_reply
        .monitors
        .iter()
        .enumerate()
        .find(|(idx, m)| *idx == monitor_id as usize && m.width > 0 && m.height > 0)
        .map(|(_, m)| m)
        .ok_or(PlatformError::NoSuchMonitor(monitor_id))?;
    let output = *monitor.outputs.first().ok_or_else(|| {
        PlatformError::Unsupported("the selected monitor has no RandR output".into())
    })?;
    let resources = conn
        .randr_get_screen_resources(root)
        .map_err(other("randr get_screen_resources"))?
        .reply()
        .map_err(other("randr get_screen_resources reply"))?;
    let output_info = conn
        .randr_get_output_info(output, resources.config_timestamp)
        .map_err(other("randr get_output_info"))?
        .reply()
        .map_err(other("randr get_output_info reply"))?;
    if output_info.crtc == 0 {
        return Err(PlatformError::Unsupported(
            "the RandR output is not connected to a CRTC".into(),
        ));
    }
    let crtc = output_info.crtc;
    let crtc_info = conn
        .randr_get_crtc_info(crtc, resources.config_timestamp)
        .map_err(other("randr get_crtc_info"))?
        .reply()
        .map_err(other("randr get_crtc_info reply"))?;
    let rot = u16::from(crtc_info.rotation);
    let rotate90 = u16::from(Rotation::ROTATE90);
    let rotate270 = u16::from(Rotation::ROTATE270);
    if rot & rotate90 != 0 || rot & rotate270 != 0 {
        return Err(PlatformError::Unsupported(
            "changing the resolution of a rotated display is not supported".into(),
        ));
    }
    let wanted_w = width as u16;
    let wanted_h = height as u16;
    let mode = if let Some(m) = resources
        .modes
        .iter()
        .find(|m| m.width == wanted_w && m.height == wanted_h)
    {
        m.id
    } else {
        let mode_info = ModeInfo {
            id: 0,
            width: wanted_w,
            height: wanted_h,
            dot_clock: 0,
            hsync_start: 0,
            hsync_end: 0,
            htotal: 0,
            hskew: 0,
            vsync_start: 0,
            vsync_end: 0,
            vtotal: 0,
            name_len: 0,
            mode_flags: Default::default(),
        };
        let name = format!("{width}x{height}");
        let reply = conn
            .randr_create_mode(root, mode_info, name.as_bytes())
            .map_err(other("randr create_mode"))?
            .reply()
            .map_err(other("randr create_mode reply"))?;
        reply.mode
    };
    let cookie = conn
        .randr_set_crtc_config(
            crtc,
            x11rb::CURRENT_TIME,
            resources.config_timestamp,
            crtc_info.x,
            crtc_info.y,
            mode,
            crtc_info.rotation,
            &[output],
        )
        .map_err(other("randr set_crtc_config"))?
        .reply()
        .map_err(other("randr set_crtc_config reply"))?;
    if cookie.status != x11rb::protocol::randr::SetConfig::SUCCESS {
        return Err(PlatformError::Other(format!(
            "X server refused the resolution change (status {:?})",
            cookie.status
        )));
    }
    let _ = conn.flush();
    Ok(())
}

pub struct X11Input {
    conn: RustConnection,
    root: Window,
    /// keysym -> (keycode, column parity: true when shift is required)
    keymap: HashMap<u32, (u8, bool)>,
    held_keys: HashSet<u8>,
    held_buttons: HashSet<u8>,
    shift_injected: bool,
}

impl X11Input {
    pub fn new() -> Result<Self, PlatformError> {
        let (conn, screen_num) = RustConnection::connect(None)
            .map_err(|e| PlatformError::Unsupported(format!("cannot open X11 display: {e}")))?;
        let root = conn.setup().roots[screen_num].root;
        let xtest = conn
            .extension_information(xtest::X11_EXTENSION_NAME)
            .ok()
            .flatten()
            .is_some();
        if !xtest {
            return Err(PlatformError::Unsupported(
                "the X server has no XTEST extension; input injection is unavailable".into(),
            ));
        }
        let setup = conn.setup();
        let min = setup.min_keycode;
        let max = setup.max_keycode;
        let count = (max - min) + 1;
        let reply = conn
            .get_keyboard_mapping(min, count)
            .map_err(other("get_keyboard_mapping"))?
            .reply()
            .map_err(other("get_keyboard_mapping reply"))?;
        let per = reply.keysyms_per_keycode as usize;
        let mut keymap = HashMap::new();
        for (i, chunk) in reply.keysyms.chunks(per).enumerate() {
            let kc = min + i as u8;
            for (col, &ks) in chunk.iter().enumerate() {
                if ks != 0 {
                    keymap.entry(ks).or_insert((kc, col % 2 == 1));
                }
            }
        }
        Ok(X11Input {
            conn,
            root,
            keymap,
            held_keys: HashSet::new(),
            held_buttons: HashSet::new(),
            shift_injected: false,
        })
    }

    fn fake(
        &self,
        event_type: u8,
        detail: u8,
        root_x: i16,
        root_y: i16,
    ) -> Result<(), PlatformError> {
        self.conn
            .xtest_fake_input(event_type, detail, 0, self.root, root_x, root_y, 0)
            .map_err(other("xtest_fake_input"))?;
        self.conn.flush().map_err(other("flush"))?;
        Ok(())
    }

    fn keycode_for(&self, key: Key) -> Option<(u8, bool)> {
        let ks = keysym(key)?;
        if let Some(v) = self.keymap.get(&ks) {
            return Some(*v);
        }
        // Fallback: case-insensitive keysym for letters (latin-1 range).
        let lower = ks | 0x20;
        if (0x61..=0x7a).contains(&lower) {
            if let Some(v) = self.keymap.get(&lower) {
                return Some(*v);
            }
        }
        None
    }

    fn button_code(button: MouseButton) -> u8 {
        match button {
            MouseButton::Left => 1,
            MouseButton::Middle => 2,
            MouseButton::Right => 3,
            MouseButton::Back => 8,
            MouseButton::Forward => 9,
        }
    }
}

impl Input for X11Input {
    fn mouse_move(&mut self, monitor: &MonitorInfo, x: i32, y: i32) -> Result<(), PlatformError> {
        let rx = monitor.x + x.clamp(0, monitor.width.saturating_sub(1) as i32);
        let ry = monitor.y + y.clamp(0, monitor.height.saturating_sub(1) as i32);
        self.fake(XT_TEST_MOTION_NOTIFY, 0, rx as i16, ry as i16)
    }

    fn mouse_button(&mut self, button: MouseButton, pressed: bool) -> Result<(), PlatformError> {
        let code = Self::button_code(button);
        let ev = if pressed {
            XT_TEST_BUTTON_PRESS
        } else {
            XT_TEST_BUTTON_RELEASE
        };
        if pressed {
            self.held_buttons.insert(code);
        } else {
            self.held_buttons.remove(&code);
        }
        self.fake(ev, code, 0, 0)
    }

    fn scroll(&mut self, dx: i32, dy: i32) -> Result<(), PlatformError> {
        let emit = |this: &mut Self, btn: u8, n: i32| -> Result<(), PlatformError> {
            for _ in 0..n.min(50) {
                this.fake(XT_TEST_BUTTON_PRESS, btn, 0, 0)?;
                this.fake(XT_TEST_BUTTON_RELEASE, btn, 0, 0)?;
            }
            Ok(())
        };
        let n = dy.unsigned_abs().min(50) as i32;
        if dy > 0 {
            emit(self, 4, n)?;
        } else if dy < 0 {
            emit(self, 5, n)?;
        }
        let nx = dx.unsigned_abs().min(50) as i32;
        if dx > 0 {
            emit(self, 7, nx)?;
        } else if dx < 0 {
            emit(self, 6, nx)?;
        }
        Ok(())
    }

    fn key(&mut self, key: Key, pressed: bool) -> Result<(), PlatformError> {
        let Some((kc, needs_shift)) = self.keycode_for(key) else {
            return Err(PlatformError::Other(format!("no keycode for {key:?}")));
        };
        if pressed {
            if needs_shift && !self.shift_injected {
                if let Some((shift_kc, _)) = self.keycode_for(Key::ShiftLeft) {
                    self.fake(XT_TEST_KEY_PRESS, shift_kc, 0, 0)?;
                    self.shift_injected = true;
                }
            }
            self.held_keys.insert(kc);
            self.fake(XT_TEST_KEY_PRESS, kc, 0, 0)
        } else {
            self.held_keys.remove(&kc);
            self.fake(XT_TEST_KEY_RELEASE, kc, 0, 0)?;
            if self.shift_injected && self.held_keys.is_empty() {
                if let Some((shift_kc, _)) = self.keycode_for(Key::ShiftLeft) {
                    self.fake(XT_TEST_KEY_RELEASE, shift_kc, 0, 0)?;
                }
                self.shift_injected = false;
            }
            Ok(())
        }
    }

    fn text(&mut self, text: &str) -> Result<(), PlatformError> {
        // Remap a spare keycode to the Unicode keysym (0x0100_0000 + code
        // point) for each character, press and release it, then clear the
        // mapping. This is the standard X11 method for typing arbitrary
        // Unicode characters (used by xdotool and others).
        let count = text.chars().count();
        if count == 0 || count > 1024 {
            return Ok(());
        }
        let map = self
            .conn
            .get_keyboard_mapping(8u8, 248)
            .map_err(other("get keyboard mapping"))?
            .reply()
            .map_err(other("get keyboard mapping reply"))?;
        let per = map.keysyms_per_keycode as usize;
        if per == 0 {
            return Err(PlatformError::Other("empty X11 keyboard mapping".into()));
        }
        let mut spare: Option<u8> = None;
        for kc in 8u16..256 {
            let start = (kc as usize - 8) * per;
            if start + per <= map.keysyms.len()
                && map.keysyms[start..start + per].iter().all(|&k| k == 0)
            {
                spare = Some(kc as u8);
                break;
            }
        }
        let kc = spare
            .ok_or_else(|| PlatformError::Other("no spare X11 keycode for text input".into()))?;
        let mut syms = vec![0u32; per];
        for ch in text.chars() {
            if ch.is_control() {
                continue;
            }
            let cp = ch as u32;
            let keysym = if cp < 0x100 { cp } else { 0x0100_0000 + cp };
            syms[0] = keysym;
            syms[1] = keysym;
            self.conn
                .change_keyboard_mapping(1, kc, per as u8, &syms)
                .map_err(other("change keyboard mapping"))?;
            // Round trip so the server applies the mapping before the press.
            self.conn
                .get_input_focus()
                .map_err(other("sync"))?
                .reply()
                .map_err(other("sync reply"))?;
            self.fake(XT_TEST_KEY_PRESS, kc, 0, 0)?;
            self.fake(XT_TEST_KEY_RELEASE, kc, 0, 0)?;
            self.conn.flush().map_err(other("flush"))?;
        }
        // Clear the temporary mapping.
        for s in syms.iter_mut() {
            *s = 0;
        }
        let _ = self.conn.change_keyboard_mapping(1, kc, per as u8, &syms);
        let _ = self.conn.flush();
        let _ = self
            .conn
            .get_input_focus()
            .ok()
            .and_then(|c| c.reply().ok());
        Ok(())
    }

    fn release_all(&mut self) -> Result<(), PlatformError> {
        let keys: Vec<u8> = self.held_keys.drain().collect();
        for kc in keys {
            let _ = self.fake(XT_TEST_KEY_RELEASE, kc, 0, 0);
        }
        let buttons: Vec<u8> = self.held_buttons.drain().collect();
        for b in buttons {
            let _ = self.fake(XT_TEST_BUTTON_RELEASE, b, 0, 0);
        }
        if self.shift_injected {
            if let Some((shift_kc, _)) = self.keycode_for(Key::ShiftLeft) {
                let _ = self.fake(XT_TEST_KEY_RELEASE, shift_kc, 0, 0);
            }
            self.shift_injected = false;
        }
        Ok(())
    }
}

/// Map a logical key to an X11 keysym.
pub fn keysym(key: Key) -> Option<u32> {
    let v = match key {
        Key::A => 0x61,
        Key::B => 0x62,
        Key::C => 0x63,
        Key::D => 0x64,
        Key::E => 0x65,
        Key::F => 0x66,
        Key::G => 0x67,
        Key::H => 0x68,
        Key::I => 0x69,
        Key::J => 0x6a,
        Key::K => 0x6b,
        Key::L => 0x6c,
        Key::M => 0x6d,
        Key::N => 0x6e,
        Key::O => 0x6f,
        Key::P => 0x70,
        Key::Q => 0x71,
        Key::R => 0x72,
        Key::S => 0x73,
        Key::T => 0x74,
        Key::U => 0x75,
        Key::V => 0x76,
        Key::W => 0x77,
        Key::X => 0x78,
        Key::Y => 0x79,
        Key::Z => 0x7a,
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
        Key::F1 => 0xffbe,
        Key::F2 => 0xffbf,
        Key::F3 => 0xffc0,
        Key::F4 => 0xffc1,
        Key::F5 => 0xffc2,
        Key::F6 => 0xffc3,
        Key::F7 => 0xffc4,
        Key::F8 => 0xffc5,
        Key::F9 => 0xffc6,
        Key::F10 => 0xffc7,
        Key::F11 => 0xffc8,
        Key::F12 => 0xffc9,
        Key::Escape => 0xff1b,
        Key::Tab => 0xff09,
        Key::CapsLock => 0xffe5,
        Key::ShiftLeft => 0xffe1,
        Key::ShiftRight => 0xffe2,
        Key::ControlLeft => 0xffe3,
        Key::ControlRight => 0xffe4,
        Key::AltLeft => 0xffe9,
        Key::AltRight => 0xffea,
        Key::MetaLeft => 0xffeb,
        Key::MetaRight => 0xffec,
        Key::Space => 0x20,
        Key::Enter => 0xff0d,
        Key::Backspace => 0xff08,
        Key::Insert => 0xff63,
        Key::Delete => 0xffff,
        Key::Home => 0xff50,
        Key::End => 0xff57,
        Key::PageUp => 0xff55,
        Key::PageDown => 0xff56,
        Key::ArrowUp => 0xff52,
        Key::ArrowDown => 0xff54,
        Key::ArrowLeft => 0xff51,
        Key::ArrowRight => 0xff53,
        Key::Minus => 0x2d,
        Key::Equal => 0x3d,
        Key::BracketLeft => 0x5b,
        Key::BracketRight => 0x5d,
        Key::Backslash => 0x5c,
        Key::Semicolon => 0x3b,
        Key::Quote => 0x27,
        Key::Backquote => 0x60,
        Key::Comma => 0x2c,
        Key::Period => 0x2e,
        Key::Slash => 0x2f,
        Key::PrintScreen => 0xff61,
        Key::ScrollLock => 0xff14,
        Key::Pause => 0xff13,
        Key::NumLock => 0xff7f,
        Key::Numpad0 => 0xffb0,
        Key::Numpad1 => 0xffb1,
        Key::Numpad2 => 0xffb2,
        Key::Numpad3 => 0xffb3,
        Key::Numpad4 => 0xffb4,
        Key::Numpad5 => 0xffb5,
        Key::Numpad6 => 0xffb6,
        Key::Numpad7 => 0xffb7,
        Key::Numpad8 => 0xffb8,
        Key::Numpad9 => 0xffb9,
        Key::NumpadAdd => 0xffab,
        Key::NumpadSubtract => 0xffad,
        Key::NumpadMultiply => 0xffaa,
        Key::NumpadDivide => 0xffaf,
        Key::NumpadDecimal => 0xffae,
        Key::NumpadEnter => 0xff8d,
    };
    Some(v)
}
