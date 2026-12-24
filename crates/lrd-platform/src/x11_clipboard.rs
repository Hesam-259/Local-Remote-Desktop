//! X11 CLIPBOARD selection synchronization (pure Rust via `x11rb`).
//!
//! A single background thread owns the X11 selection and serves
//! `SelectionRequest` events for other applications. `get_text` asks the
//! current owner for `UTF8_STRING` and waits for `SelectionNotify`.
//! All calls are bounded by short timeouts so a frozen X client cannot block
//! the host or the UI.

use crate::{Clipboard, PlatformError};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ConnectionExt, CreateWindowAux, EventMask, PropMode, SelectionNotifyEvent,
    SelectionRequestEvent, Window, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as WrapperExt;

const REPLY_PROPERTY: &str = "LRD_CLIPBOARD_REPLY";
const GET_TIMEOUT: Duration = Duration::from_secs(2);

enum Cmd {
    Set(String),
    Get(mpsc::Sender<Result<Option<String>, PlatformError>>),
}

pub struct X11Clipboard {
    tx: mpsc::Sender<Cmd>,
}

impl X11Clipboard {
    pub fn new() -> Result<Self, PlatformError> {
        let (tx, rx) = mpsc::channel::<Cmd>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
        std::thread::Builder::new()
            .name("lrd-x11-clipboard".into())
            .spawn(move || match ClipboardThread::new() {
                Ok(mut t) => {
                    let _ = ready_tx.send(Ok(()));
                    t.run(rx);
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e.to_string()));
                }
            })
            .map_err(|e| PlatformError::Other(format!("cannot start clipboard thread: {e}")))?;
        match ready_rx.recv_timeout(Duration::from_secs(3)) {
            Ok(Ok(())) => Ok(X11Clipboard { tx }),
            Ok(Err(e)) => Err(PlatformError::Other(e)),
            Err(_) => Err(PlatformError::Other(
                "clipboard thread did not start in time".into(),
            )),
        }
    }
}

impl Clipboard for X11Clipboard {
    fn get_text(&mut self) -> Result<Option<String>, PlatformError> {
        let (rtx, rrx) = mpsc::channel();
        self.tx
            .send(Cmd::Get(rtx))
            .map_err(|_| PlatformError::Other("clipboard thread stopped".into()))?;
        match rrx.recv_timeout(GET_TIMEOUT + Duration::from_secs(1)) {
            Ok(r) => r,
            Err(_) => Err(PlatformError::Other("clipboard read timed out".into())),
        }
    }

    fn set_text(&mut self, text: &str) -> Result<(), PlatformError> {
        self.tx
            .send(Cmd::Set(text.to_string()))
            .map_err(|_| PlatformError::Other("clipboard thread stopped".into()))
    }
}

struct Atoms {
    clipboard: Atom,
    utf8: Atom,
    targets: Atom,
    text: Atom,
    text_plain: Atom,
    reply: Atom,
}

struct PendingGet {
    reply: mpsc::Sender<Result<Option<String>, PlatformError>>,
    since: Instant,
}

struct ClipboardThread {
    conn: RustConnection,
    win: Window,
    atoms: Atoms,
    owned: Option<String>,
    pending: Option<PendingGet>,
}

impl ClipboardThread {
    fn new() -> Result<Self, PlatformError> {
        let (conn, screen_num) = RustConnection::connect(None)
            .map_err(|e| PlatformError::Unsupported(format!("cannot open X11 display: {e}")))?;
        let screen = &conn.setup().roots[screen_num];
        let win = conn
            .generate_id()
            .map_err(|e| PlatformError::Other(format!("X11 id: {e}")))?;
        let aux = CreateWindowAux::new().event_mask(EventMask::NO_EVENT);
        conn.create_window(
            0,
            win,
            screen.root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            0,
            &aux,
        )
        .map_err(|e| PlatformError::Other(format!("X11 clipboard window: {e}")))?;
        let intern = |name: &str| -> Result<Atom, PlatformError> {
            conn.intern_atom(false, name.as_bytes())
                .map_err(|e| PlatformError::Other(format!("X11 intern atom: {e}")))?
                .reply()
                .map(|r| r.atom)
                .map_err(|e| PlatformError::Other(format!("X11 intern atom reply: {e}")))
        };
        let atoms = Atoms {
            clipboard: intern("CLIPBOARD")?,
            utf8: intern("UTF8_STRING")?,
            targets: intern("TARGETS")?,
            text: intern("TEXT")?,
            text_plain: intern("text/plain;charset=utf-8")?,
            reply: intern(REPLY_PROPERTY)?,
        };
        Ok(ClipboardThread {
            conn,
            win,
            atoms,
            owned: None,
            pending: None,
        })
    }

    fn run(&mut self, rx: mpsc::Receiver<Cmd>) {
        loop {
            let wait = if self.pending.is_some() {
                Duration::from_millis(5)
            } else {
                Duration::from_millis(25)
            };
            match rx.recv_timeout(wait) {
                Ok(Cmd::Set(text)) => self.own(text),
                Ok(Cmd::Get(reply)) => self.start_get(reply),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
            self.poll_events();
            if let Some(p) = &self.pending {
                if p.since.elapsed() > GET_TIMEOUT {
                    if let Some(p) = self.pending.take() {
                        let _ = p.reply.send(Ok(None));
                    }
                }
            }
        }
    }

    fn own(&mut self, text: String) {
        self.owned = Some(text);
        let _ = self
            .conn
            .set_selection_owner(self.win, self.atoms.clipboard, x11rb::CURRENT_TIME);
        let _ = self.conn.flush();
    }

    fn start_get(&mut self, reply: mpsc::Sender<Result<Option<String>, PlatformError>>) {
        // If we own the clipboard, answer directly.
        if let Some(text) = &self.owned {
            let _ = reply.send(Ok(Some(text.clone())));
            return;
        }
        if self.pending.is_some() {
            let _ = reply.send(Err(PlatformError::Other(
                "another clipboard read is already in progress".into(),
            )));
            return;
        }
        if let Err(e) = self.conn.convert_selection(
            self.win,
            self.atoms.clipboard,
            self.atoms.utf8,
            self.atoms.reply,
            x11rb::CURRENT_TIME,
        ) {
            let _ = reply.send(Err(PlatformError::Other(format!(
                "X11 convert selection: {e}"
            ))));
            return;
        }
        let _ = self.conn.flush();
        self.pending = Some(PendingGet {
            reply,
            since: Instant::now(),
        });
    }

    fn poll_events(&mut self) {
        loop {
            let ev = match self.conn.poll_for_event() {
                Ok(Some(ev)) => ev,
                Ok(None) => break,
                Err(_) => break,
            };
            match ev {
                x11rb::protocol::Event::SelectionRequest(req) => self.handle_request(req),
                x11rb::protocol::Event::SelectionNotify(note) => self.handle_notify(note),
                x11rb::protocol::Event::SelectionClear(clear)
                    if clear.selection == self.atoms.clipboard =>
                {
                    self.owned = None;
                }
                _ => {}
            }
        }
        let _ = self.conn.flush();
    }

    fn handle_request(&mut self, ev: SelectionRequestEvent) {
        let none: Atom = AtomEnum::NONE.into();
        let string_atom: Atom = AtomEnum::STRING.into();
        let mut property = ev.property;
        if property == none {
            property = ev.target;
        }
        let mut reply_property = property;
        let mut type_atom: Atom = none;
        if ev.selection == self.atoms.clipboard {
            if let Some(text) = &self.owned {
                if ev.target == self.atoms.targets {
                    let targets: [Atom; 5] = [
                        self.atoms.targets,
                        self.atoms.utf8,
                        self.atoms.text,
                        self.atoms.text_plain,
                        string_atom,
                    ];
                    if self
                        .conn
                        .change_property32(
                            PropMode::REPLACE,
                            ev.requestor,
                            property,
                            AtomEnum::ATOM,
                            &targets,
                        )
                        .is_ok()
                    {
                        type_atom = self.atoms.targets;
                    } else {
                        reply_property = none;
                    }
                } else if ev.target == self.atoms.utf8
                    || ev.target == self.atoms.text
                    || ev.target == self.atoms.text_plain
                    || ev.target == string_atom
                {
                    if self
                        .conn
                        .change_property8(
                            PropMode::REPLACE,
                            ev.requestor,
                            property,
                            ev.target,
                            text.as_bytes(),
                        )
                        .is_ok()
                    {
                        type_atom = ev.target;
                    } else {
                        reply_property = none;
                    }
                } else {
                    reply_property = none;
                }
            } else {
                reply_property = none;
            }
        } else {
            reply_property = none;
        }
        let _ = type_atom;
        let notify = SelectionNotifyEvent {
            response_type: x11rb::protocol::xproto::SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: ev.time,
            requestor: ev.requestor,
            selection: ev.selection,
            target: ev.target,
            property: reply_property,
        };
        let _ = self
            .conn
            .send_event(false, ev.requestor, EventMask::NO_EVENT, notify);
        let _ = self.conn.flush();
    }

    fn handle_notify(&mut self, ev: SelectionNotifyEvent) {
        let Some(pending) = &self.pending else {
            return;
        };
        if ev.requestor != self.win
            || ev.selection != self.atoms.clipboard
            || ev.target != self.atoms.utf8
        {
            return;
        }
        let _ = pending;
        let pending = self.pending.take().expect("checked above");
        let none: Atom = AtomEnum::NONE.into();
        let result = if ev.property == none {
            Ok(None)
        } else {
            match self.conn.get_property(
                true,
                self.win,
                ev.property,
                AtomEnum::ANY,
                0,
                16 * 1024 * 1024,
            ) {
                Ok(cookie) => match cookie.reply() {
                    Ok(reply) if reply.value.is_empty() => Ok(Some(String::new())),
                    Ok(reply) => Ok(Some(String::from_utf8_lossy(&reply.value).into_owned())),
                    Err(e) => Err(PlatformError::Other(format!("X11 clipboard property: {e}"))),
                },
                Err(e) => Err(PlatformError::Other(format!("X11 clipboard read: {e}"))),
            }
        };
        let _ = pending.reply.send(result);
    }
}

impl Drop for ClipboardThread {
    fn drop(&mut self) {
        let _ = self.conn.destroy_window(self.win);
        let _ = self.conn.flush();
    }
}

// Keep the imported constant checked: property is always requested as a
// 32-bit type for TARGETS via change_property32 above.
#[allow(dead_code)]
const _MODE: PropMode = PropMode::REPLACE;

#[cfg(test)]
mod tests {
    use super::*;

    fn have_display() -> bool {
        std::env::var("DISPLAY")
            .map(|d| !d.is_empty())
            .unwrap_or(false)
    }

    /// Real X11 selection round trip between two independent connections.
    /// Runs only when DISPLAY points to an X server (for example Xvfb).
    #[test]
    fn x11_clipboard_roundtrip_between_connections() {
        if !have_display() {
            eprintln!("skipping X11 clipboard test: DISPLAY is not set");
            return;
        }
        let Ok(mut a) = X11Clipboard::new() else {
            eprintln!("skipping X11 clipboard test: cannot open display");
            return;
        };
        let Ok(mut b) = X11Clipboard::new() else {
            eprintln!("skipping X11 clipboard test: cannot open second display");
            return;
        };
        let payload = "سلام دنیا — LRD clipboard 123";
        a.set_text(payload).expect("set clipboard");
        std::thread::sleep(Duration::from_millis(60));
        let got = b.get_text().expect("get clipboard");
        assert_eq!(got.as_deref(), Some(payload));
        // Reading again after another app owns the selection.
        let payload2 = "second owner text";
        b.set_text(payload2).expect("set clipboard 2");
        std::thread::sleep(Duration::from_millis(60));
        let got2 = a.get_text().expect("get clipboard 2");
        assert_eq!(got2.as_deref(), Some(payload2));
    }
}
