//! Integration tests for the graphical application (`lrd-desktop`).
//!
//! The CLI checks run without a display. The smoke scenario opens a real
//! Slint window, so it only runs when an X11 or Wayland display is available
//! (on Linux CI: `xvfb-run cargo test --workspace`). The window itself is
//! real; the smoke scenario drives the same handlers as the UI controls and
//! checks widget state, theme persistence, the connect dialog and the
//! Persian/RTL switch.

use std::process::Command;

fn gui_bin() -> &'static str {
    env!("CARGO_BIN_EXE_lrd-desktop")
}

fn display_available() -> bool {
    std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some()
}

#[test]
fn version_and_help_work_without_a_display() {
    let out = Command::new(gui_bin())
        .arg("--version")
        .output()
        .expect("run lrd-desktop --version");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("lrd-desktop"), "version output: {stdout}");

    let help = Command::new(gui_bin())
        .arg("--help")
        .output()
        .expect("run lrd-desktop --help");
    assert!(help.status.success());
    let help_text = String::from_utf8_lossy(&help.stdout);
    assert!(
        help_text.contains("--scenario") || help_text.contains("Usage"),
        "help: {help_text}"
    );
}

#[test]
fn smoke_scenario_passes_on_a_display() {
    if !display_available() {
        eprintln!("skipping GUI smoke test: no DISPLAY or WAYLAND_DISPLAY");
        return;
    }
    let dir = std::env::temp_dir().join(format!(
        "lrd-gui-smoke-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let out = Command::new(gui_bin())
        .args(["--no-tray", "--scenario", "smoke", "--config-dir"])
        .arg(&dir)
        .output()
        .expect("run smoke scenario");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        out.status.success(),
        "smoke failed\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(stdout.contains("SMOKE_OK"), "stdout:\n{stdout}");
    assert!(stdout.contains("CHECK diag_rows=pass"), "stdout:\n{stdout}");
    assert!(
        stdout.contains("CHECK connect_dialog=pass"),
        "stdout:\n{stdout}"
    );
    assert!(
        stdout.contains("CHECK persian_rtl=pass"),
        "stdout:\n{stdout}"
    );
    assert!(
        stdout.contains("CHECK light_theme=pass"),
        "stdout:\n{stdout}"
    );
    assert!(
        stdout.contains("CHECK dark_theme=pass"),
        "stdout:\n{stdout}"
    );
    assert!(
        stdout.contains("CHECK theme_persisted=pass"),
        "stdout:\n{stdout}"
    );
}
