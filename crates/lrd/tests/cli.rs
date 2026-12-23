//! Binary-level tests for the `lrd` CLI (no network, no display required).

use std::process::Command;

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "lrd-cli-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn status_reports_identity_and_persists_config() {
    let dir = temp_dir("status");
    let lrd = env!("CARGO_BIN_EXE_lrd");
    let out1 = Command::new(lrd)
        .args(["--config-dir", dir.to_str().unwrap(), "status"])
        .output()
        .expect("run lrd status");
    assert!(
        out1.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out1.stderr)
    );
    let text1 = String::from_utf8_lossy(&out1.stdout).to_string();
    assert!(text1.contains("Device ID:"), "{text1}");
    assert!(text1.contains("Codecs:"), "{text1}");
    let id_line1 = text1
        .lines()
        .find(|l| l.trim().starts_with("Device ID:"))
        .unwrap()
        .to_string();

    // Identity persists across invocations.
    let out2 = Command::new(lrd)
        .args(["--config-dir", dir.to_str().unwrap(), "status"])
        .output()
        .expect("run lrd status again");
    assert!(out2.status.success());
    let text2 = String::from_utf8_lossy(&out2.stdout).to_string();
    let id_line2 = text2
        .lines()
        .find(|l| l.trim().starts_with("Device ID:"))
        .unwrap()
        .to_string();
    assert_eq!(id_line1, id_line2);
    assert!(dir.join("identity.key").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn password_set_status_clear_and_unknown_device_error() {
    let dir = temp_dir("password");
    let lrd = env!("CARGO_BIN_EXE_lrd");
    let run = |args: &[&str]| {
        Command::new(lrd)
            .env("LRD_CONFIG_DIR", &dir)
            .args(args)
            .output()
            .expect("run lrd")
    };
    let out = run(&["password", "status"]);
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("not configured"));

    let out = run(&["password", "set"]);
    assert!(!out.status.success(), "missing password must fail");

    let out = Command::new(lrd)
        .env("LRD_CONFIG_DIR", &dir)
        .env("LRD_PASSWORD", "short")
        .args(["password", "set"])
        .output()
        .unwrap();
    assert!(!out.status.success(), "short password must be rejected");

    let out = Command::new(lrd)
        .env("LRD_CONFIG_DIR", &dir)
        .env("LRD_PASSWORD", "a-long-enough-password")
        .args(["password", "set"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let cfg = std::fs::read_to_string(dir.join("config.json")).unwrap();
    assert!(cfg.contains("$argon2id$"), "hash must be stored");
    assert!(
        !cfg.contains("a-long-enough-password"),
        "plaintext password must never be stored"
    );

    let out = run(&["password", "status"]);
    assert!(String::from_utf8_lossy(&out.stdout).contains("configured"));

    let out = run(&["password", "clear"]);
    assert!(out.status.success());
    let out = run(&["password", "status"]);
    assert!(String::from_utf8_lossy(&out.stdout).contains("not configured"));

    // Unknown subcommand arguments are rejected by clap.
    let out = run(&["not-a-command"]);
    assert!(!out.status.success());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn trust_add_list_remove_and_block() {
    let dir = temp_dir("trust");
    let lrd = env!("CARGO_BIN_EXE_lrd");
    let run = |args: &[&str]| {
        Command::new(lrd)
            .env("LRD_CONFIG_DIR", &dir)
            .args(args)
            .output()
            .expect("run lrd")
    };
    let id = "a".repeat(64);
    // Invalid device id is rejected.
    assert!(!run(&["trust", "add", "xyz"]).status.success());
    assert!(run(&[
        "trust",
        "add",
        &id,
        "--name",
        "Laptop",
        "--permissions",
        "control"
    ])
    .status
    .success());
    let out = run(&["trust", "list"]);
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(text.contains("Laptop"), "{text}");
    assert!(text.contains("trusted"), "{text}");
    // Blocking revokes trust and lists the device as blocked.
    assert!(run(&["block", &id, "--name", "Bad"]).status.success());
    let text = String::from_utf8_lossy(&run(&["trust", "list"]).stdout).to_string();
    assert!(text.contains("blocked"), "{text}");
    assert!(!text.contains("trusted  aaaa"), "{text}");
    assert!(run(&["unblock", &id]).status.success());
    assert!(
        !run(&["unblock", &id]).status.success(),
        "second unblock must report not blocked"
    );
    assert!(run(&["trust", "add", &id, "--permissions", "view"])
        .status
        .success());
    assert!(run(&["trust", "remove", &id]).status.success());
    assert!(!run(&["trust", "remove", &id]).status.success());
    let _ = std::fs::remove_dir_all(&dir);
}
