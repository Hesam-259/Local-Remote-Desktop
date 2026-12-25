//! Synthetic test-pattern backends.
//!
//! These implement the platform traits deterministically and are used only
//! by automated tests and `--backend synthetic` diagnostics. They are clearly
//! labelled `synthetic` in all outputs and never claim to capture a real
//! desktop.

use crate::{Capture, Clipboard, Input, PlatformError};
use lrd_proto::{Key, MonitorInfo, MouseButton, RawFrame};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

pub struct SyntheticCapture {
    width: u32,
    height: u32,
    tick: u32,
}

impl SyntheticCapture {
    pub fn new(width: u32, height: u32) -> Self {
        SyntheticCapture {
            width,
            height,
            tick: 0,
        }
    }
}

impl Capture for SyntheticCapture {
    fn backend_name(&self) -> &'static str {
        "synthetic"
    }

    fn monitors(&self) -> Result<Vec<MonitorInfo>, PlatformError> {
        Ok(vec![MonitorInfo {
            id: 0,
            name: "Synthetic Display".into(),
            x: 0,
            y: 0,
            width: self.width,
            height: self.height,
            primary: true,
            scale: 1.0,
        }])
    }

    fn capture(&mut self, monitor_id: u32) -> Result<RawFrame, PlatformError> {
        if monitor_id != 0 {
            return Err(PlatformError::NoSuchMonitor(monitor_id));
        }
        self.tick = self.tick.wrapping_add(1);
        let (w, h) = (self.width, self.height);
        let mut data = vec![0u8; (w * h * 4) as usize];
        // Background gradient with a moving bar, so every frame differs.
        let bar = (self.tick * 7) % w.max(1);
        for y in 0..h {
            for x in 0..w {
                let o = ((y * w + x) * 4) as usize;
                let moving = x >= bar && x < bar + 16;
                let (r, g, b) = if moving {
                    (255, 255, 255)
                } else {
                    ((x * 255 / w.max(1)) as u8, (y * 255 / h.max(1)) as u8, 40)
                };
                data[o] = r;
                data[o + 1] = g;
                data[o + 2] = b;
                data[o + 3] = 255;
            }
        }
        Ok(RawFrame::new(w, h, data))
    }
}

/// Records injected input so tests can assert what the host received.
#[derive(Default)]
pub struct InputRecorder {
    pub events: Arc<Mutex<Vec<String>>>,
    held_keys: HashSet<String>,
    held_buttons: HashSet<String>,
}

impl InputRecorder {
    pub fn new() -> Self {
        InputRecorder::default()
    }
    pub fn events(&self) -> Vec<String> {
        self.events.lock().unwrap().clone()
    }
    fn push(&self, s: String) {
        self.events.lock().unwrap().push(s);
    }
}

impl Input for InputRecorder {
    fn mouse_move(&mut self, monitor: &MonitorInfo, x: i32, y: i32) -> Result<(), PlatformError> {
        if x < 0 || y < 0 || x >= monitor.width as i32 || y >= monitor.height as i32 {
            return Err(PlatformError::Other(format!("mouse out of bounds {x},{y}")));
        }
        self.push(format!("move {x} {y}"));
        Ok(())
    }
    fn mouse_button(&mut self, button: MouseButton, pressed: bool) -> Result<(), PlatformError> {
        let k = format!("{button:?}");
        if pressed {
            self.held_buttons.insert(k.clone());
        } else {
            self.held_buttons.remove(&k);
        }
        self.push(format!("button {k} {pressed}"));
        Ok(())
    }
    fn scroll(&mut self, dx: i32, dy: i32) -> Result<(), PlatformError> {
        self.push(format!("scroll {dx} {dy}"));
        Ok(())
    }
    fn key(&mut self, key: Key, pressed: bool) -> Result<(), PlatformError> {
        let k = format!("{key:?}");
        if pressed {
            self.held_keys.insert(k.clone());
        } else {
            self.held_keys.remove(&k);
        }
        self.push(format!("key {k} {pressed}"));
        Ok(())
    }
    fn text(&mut self, text: &str) -> Result<(), PlatformError> {
        self.push(format!("text {text}"));
        Ok(())
    }
    fn release_all(&mut self) -> Result<(), PlatformError> {
        let keys: Vec<String> = self.held_keys.drain().collect();
        let buttons: Vec<String> = self.held_buttons.drain().collect();
        for k in keys {
            self.push(format!("key {k} false"));
        }
        for b in buttons {
            self.push(format!("button {b} false"));
        }
        Ok(())
    }
}

/// In-memory clipboard.
#[derive(Default)]
pub struct MemoryClipboard {
    text: Option<String>,
}

impl Clipboard for MemoryClipboard {
    fn get_text(&mut self) -> Result<Option<String>, PlatformError> {
        Ok(self.text.clone())
    }
    fn set_text(&mut self, text: &str) -> Result<(), PlatformError> {
        self.text = Some(text.to_string());
        Ok(())
    }
}

/// Build a full synthetic platform for tests.
pub fn platform(width: u32, height: u32) -> crate::Platform {
    crate::Platform {
        display_server: crate::DisplayServer::None,
        capture: Box::new(SyntheticCapture::new(width, height)),
        input: Box::new(InputRecorder::new()),
        clipboard: Some(Box::new(MemoryClipboard::default())),
        set_resolution: None,
    }
}
