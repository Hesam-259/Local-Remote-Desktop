//! Real X11 backend tests against whatever X server `DISPLAY` points at
//! (for example Xvfb). They are skipped when no display is available.
//! Passing these tests verifies the wire-level X11 code paths (XShm/GetImage
//! capture, XTest input, RandR monitors); it does not replace testing on a
//! physical desktop.

#![cfg(target_os = "linux")]

use lrd_platform::{open, DisplayServer};
use lrd_proto::{Key, MouseButton};

fn have_display() -> bool {
    std::env::var("DISPLAY")
        .map(|d| !d.is_empty())
        .unwrap_or(false)
}

#[test]
fn x11_capture_monitors_and_input() {
    if !have_display() {
        eprintln!("skipping X11 backend test: DISPLAY is not set");
        return;
    }
    let Ok(mut platform) = open() else {
        eprintln!("skipping X11 backend test: cannot open X11 display");
        return;
    };
    assert_eq!(platform.display_server, DisplayServer::X11);
    let backend = platform.capture.backend_name();
    assert!(
        backend == "x11-shm" || backend == "x11-getimage",
        "unexpected capture backend {backend}"
    );
    let monitors = platform.capture.monitors().expect("monitors");
    assert!(!monitors.is_empty(), "at least one monitor expected");
    let m = monitors
        .iter()
        .find(|m| m.primary)
        .cloned()
        .unwrap_or_else(|| monitors[0].clone());
    assert!(m.width > 0 && m.height > 0);
    let frame = platform.capture.capture(m.id).expect("capture");
    assert_eq!((frame.width, frame.height), (m.width, m.height));
    assert_eq!(frame.data.len(), (m.width * m.height * 4) as usize);
    assert!(frame.data.as_chunks::<4>().0.iter().all(|px| px[3] == 255));

    // Input injection must work (XTest extension is present in Xvfb).
    let target_x = (m.width / 3).max(1) as i32;
    let target_y = (m.height / 3).max(1) as i32;
    platform
        .input
        .mouse_move(&m, target_x, target_y)
        .expect("mouse move");
    platform
        .input
        .mouse_button(MouseButton::Left, true)
        .expect("mouse down");
    platform
        .input
        .mouse_button(MouseButton::Left, false)
        .expect("mouse up");
    platform.input.scroll(0, 1).expect("scroll");
    platform.input.key(Key::A, true).expect("key down");
    platform.input.key(Key::A, false).expect("key up");
    platform
        .input
        .text("سلام LRD")
        .expect("unicode text injection");
    platform.input.release_all().expect("release all");

    // Verify the pointer moved by querying the X server directly.
    {
        use x11rb::connection::Connection;
        use x11rb::protocol::xproto::ConnectionExt;
        use x11rb::rust_connection::RustConnection;
        let (conn, screen) = RustConnection::connect(None).expect("second connection");
        let root = conn.setup().roots[screen].root;
        // Round trip to make sure the server applied the injected input.
        conn.get_input_focus().unwrap().reply().unwrap();
        let ptr = conn.query_pointer(root).unwrap().reply().unwrap();
        // The window may have no focus/frame offsets; position must match the
        // requested monitor-relative point (XTest uses absolute root coords).
        assert_eq!(
            (ptr.root_x as i32, ptr.root_y as i32),
            (m.x + target_x, m.y + target_y),
            "pointer was not moved to the requested position"
        );
    }
}

#[test]
fn x11_clipboard_is_available() {
    if !have_display() {
        eprintln!("skipping X11 clipboard availability test: DISPLAY is not set");
        return;
    }
    let Ok(mut platform) = open() else {
        eprintln!("skipping X11 clipboard availability test: cannot open display");
        return;
    };
    let Some(clip) = platform.clipboard.as_mut() else {
        panic!("X11 platform must provide a clipboard backend");
    };
    clip.set_text("check لینوکس").expect("set clipboard");
    std::thread::sleep(std::time::Duration::from_millis(60));
    // The same backend returns its own clipboard quickly; another clipboard
    // instance is covered by the unit test in x11_clipboard.rs.
    assert_eq!(clip.get_text().unwrap().as_deref(), Some("check لینوکس"));
}
