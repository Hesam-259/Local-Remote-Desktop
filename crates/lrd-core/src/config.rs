//! Persistent configuration, trusted devices, blocked devices and TOFU pins.
//!
//! The configuration is a single JSON file. Writes are atomic (write to a
//! temporary file in the same directory, then rename). A corrupt file is
//! moved aside with a `.corrupt` suffix and defaults are used, so a bad file
//! never prevents the application from starting.

use lrd_proto::{Permissions, DEFAULT_PORT};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrustedDevice {
    pub device_id: String,
    pub name: String,
    pub permissions: Permissions,
    #[serde(default)]
    pub paired_at: u64,
    /// Optional trust expiry (Unix seconds). `None` means no expiry.
    #[serde(default)]
    pub expires_at: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BlockedDevice {
    pub device_id: String,
    pub name: String,
    #[serde(default)]
    pub blocked_at: u64,
}

/// Trust-on-first-use record: binds a device ID seen at an address.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct KnownDevice {
    pub device_id: String,
    pub name: String,
    #[serde(default)]
    pub last_addr: String,
    #[serde(default)]
    pub last_seen: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Config {
    pub device_name: String,
    pub port: u16,
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default = "default_language")]
    pub language: String,
    /// Argon2id PHC string. `None` disables password authentication.
    #[serde(default)]
    pub password_hash: Option<String>,
    /// Unattended access: password-authenticated connections from trusted
    /// devices are accepted without a local approval prompt.
    #[serde(default)]
    pub unattended: bool,
    /// Require the connecting device to be paired/trusted for unattended use.
    #[serde(default = "default_true")]
    pub unattended_require_trusted: bool,
    /// Permissions a trusted device gets when it connects.
    #[serde(default = "default_permissions")]
    pub trusted_permissions: Permissions,
    /// Maximum permissions ever granted to approved/password sessions.
    #[serde(default = "default_permissions")]
    pub default_permissions: Permissions,
    #[serde(default = "default_true")]
    pub allow_pairing: bool,
    #[serde(default = "default_true")]
    pub clipboard_sync: bool,
    #[serde(default = "default_true")]
    pub file_transfer_enabled: bool,
    #[serde(default = "default_true")]
    pub audio_enabled: bool,
    #[serde(default)]
    pub recording_enabled: bool,
    #[serde(default)]
    pub recording_dir: Option<String>,
    /// Where received files are stored. `None` means `<data_dir>/received`.
    #[serde(default)]
    pub receive_dir: Option<String>,
    /// Folder whose files are offered read-only for download by controllers.
    /// `None` means `<data_dir>/shared`.
    #[serde(default)]
    pub share_dir: Option<String>,
    /// Device IDs marked as favorites by the local user (UI only).
    #[serde(default)]
    pub favorites: Vec<String>,
    #[serde(default)]
    pub startup_enabled: bool,
    /// Privacy mode: while enabled, remote sessions receive a black frame
    /// instead of the real screen. The local user always sees active
    /// sessions; this does not black out the physical monitor.
    #[serde(default)]
    pub privacy_mode: bool,
    #[serde(default = "default_fps")]
    pub max_fps: u32,
    #[serde(default = "default_bitrate")]
    pub max_bitrate_kbps: u32,
    #[serde(default = "default_quality")]
    pub jpeg_quality: u8,
    #[serde(default = "default_preset")]
    pub quality_preset: String,
    #[serde(default)]
    pub trusted_devices: Vec<TrustedDevice>,
    #[serde(default)]
    pub blocked_devices: Vec<BlockedDevice>,
    #[serde(default)]
    pub known_devices: BTreeMap<String, KnownDevice>,
    #[serde(default = "default_history_limit")]
    pub history_limit: usize,
}

fn default_theme() -> String {
    "system".into()
}
fn default_language() -> String {
    "en".into()
}
fn default_true() -> bool {
    true
}
fn default_permissions() -> Permissions {
    Permissions::REMOTE_CONTROL
        .union(Permissions::CLIPBOARD)
        .union(Permissions::FILE_TRANSFER)
        .union(Permissions::DISPLAY)
        .union(Permissions::SYSTEM)
}
fn default_fps() -> u32 {
    60
}
fn default_bitrate() -> u32 {
    20_000
}
fn default_quality() -> u8 {
    75
}
fn default_preset() -> String {
    "balanced".into()
}
fn default_history_limit() -> usize {
    200
}

impl Default for Config {
    fn default() -> Self {
        Config {
            device_name: default_device_name(),
            port: DEFAULT_PORT,
            theme: default_theme(),
            language: default_language(),
            password_hash: None,
            unattended: false,
            unattended_require_trusted: true,
            trusted_permissions: default_permissions(),
            default_permissions: default_permissions(),
            allow_pairing: true,
            clipboard_sync: true,
            file_transfer_enabled: true,
            audio_enabled: true,
            recording_enabled: false,
            recording_dir: None,
            receive_dir: None,
            share_dir: None,
            favorites: Vec::new(),
            startup_enabled: false,
            privacy_mode: false,
            max_fps: default_fps(),
            max_bitrate_kbps: default_bitrate(),
            jpeg_quality: default_quality(),
            quality_preset: default_preset(),
            trusted_devices: Vec::new(),
            blocked_devices: Vec::new(),
            known_devices: BTreeMap::new(),
            history_limit: default_history_limit(),
        }
    }
}

pub fn default_device_name() -> String {
    let host = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            std::fs::read_to_string("/etc/hostname")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| "LRD Device".to_string());
    host.chars().take(64).collect()
}

/// Result of a TOFU check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TofuResult {
    /// No prior record for this address.
    New,
    /// Known device with the same ID.
    Known,
    /// The address was previously bound to a different device ID.
    Mismatch { previous: String },
}

impl Config {
    pub fn load(path: &Path) -> (Config, Option<String>) {
        match std::fs::read_to_string(path) {
            Ok(text) => match serde_json::from_str::<Config>(&text) {
                Ok(cfg) => (cfg.normalize(), None),
                Err(e) => {
                    let backup = path.with_extension("json.corrupt");
                    let _ = std::fs::rename(path, &backup);
                    (
                        Config::default(),
                        Some(format!(
                            "configuration file was corrupt ({e}); moved to {} and defaults loaded",
                            backup.display()
                        )),
                    )
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Config::default(), None),
            Err(e) => (
                Config::default(),
                Some(format!("cannot read configuration ({e}); defaults loaded")),
            ),
        }
    }

    /// Clamp values to valid ranges.
    pub fn normalize(mut self) -> Self {
        self.max_fps = self.max_fps.clamp(1, 120);
        self.max_bitrate_kbps = self.max_bitrate_kbps.clamp(256, 200_000);
        self.jpeg_quality = self.jpeg_quality.clamp(10, 100);
        self.port = if self.port == 0 {
            DEFAULT_PORT
        } else {
            self.port
        };
        if self.device_name.trim().is_empty() {
            self.device_name = default_device_name();
        }
        if !matches!(self.language.as_str(), "en" | "fa") {
            self.language = "en".into();
        }
        if !matches!(self.theme.as_str(), "dark" | "light" | "system") {
            self.theme = "system".into();
        }
        if !matches!(
            self.quality_preset.as_str(),
            "low_bandwidth" | "balanced" | "high_quality" | "max_performance" | "custom"
        ) {
            self.quality_preset = "balanced".into();
        }
        self
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(&tmp, text)?;
        restrict_permissions(&tmp);
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn is_trusted(&self, device_id: &str, now: u64) -> Option<&TrustedDevice> {
        self.trusted_devices
            .iter()
            .find(|d| d.device_id == device_id && d.expires_at.map(|e| e > now).unwrap_or(true))
    }

    pub fn is_blocked(&self, device_id: &str) -> bool {
        self.blocked_devices
            .iter()
            .any(|d| d.device_id == device_id)
    }

    pub fn trust(&mut self, device_id: &str, name: &str, permissions: Permissions, now: u64) {
        if let Some(existing) = self
            .trusted_devices
            .iter_mut()
            .find(|d| d.device_id == device_id)
        {
            existing.name = name.to_string();
            existing.permissions = permissions;
            existing.paired_at = now;
            return;
        }
        self.trusted_devices.push(TrustedDevice {
            device_id: device_id.to_string(),
            name: name.to_string(),
            permissions,
            paired_at: now,
            expires_at: None,
        });
    }

    pub fn revoke(&mut self, device_id: &str) -> bool {
        let before = self.trusted_devices.len();
        self.trusted_devices.retain(|d| d.device_id != device_id);
        self.trusted_devices.len() != before
    }

    pub fn block(&mut self, device_id: &str, name: &str, now: u64) {
        if !self.is_blocked(device_id) {
            self.blocked_devices.push(BlockedDevice {
                device_id: device_id.to_string(),
                name: name.to_string(),
                blocked_at: now,
            });
        }
        // Blocking also revokes trust.
        self.revoke(device_id);
    }

    pub fn unblock(&mut self, device_id: &str) -> bool {
        let before = self.blocked_devices.len();
        self.blocked_devices.retain(|d| d.device_id != device_id);
        self.blocked_devices.len() != before
    }

    pub fn is_favorite(&self, device_id: &str) -> bool {
        self.favorites.iter().any(|f| f == device_id)
    }

    /// Toggle the favorite flag and return the new state.
    pub fn toggle_favorite(&mut self, device_id: &str) -> bool {
        if self.is_favorite(device_id) {
            self.favorites.retain(|f| f != device_id);
            false
        } else {
            self.favorites.push(device_id.to_string());
            if self.favorites.len() > 256 {
                self.favorites.remove(0);
            }
            true
        }
    }

    /// Rename a known device and any matching trusted/blocked entry.
    pub fn rename_device(&mut self, device_id: &str, new_name: &str) -> bool {
        let name = new_name.trim();
        if name.is_empty() {
            return false;
        }
        let name: String = name.chars().take(64).collect();
        let mut changed = false;
        if let Some(k) = self.known_devices.get_mut(device_id) {
            k.name = name.clone();
            changed = true;
        }
        for d in self
            .trusted_devices
            .iter_mut()
            .filter(|d| d.device_id == device_id)
        {
            d.name = name.clone();
            changed = true;
        }
        for d in self
            .blocked_devices
            .iter_mut()
            .filter(|d| d.device_id == device_id)
        {
            d.name = name.clone();
            changed = true;
        }
        changed
    }

    /// Update the permission set of a trusted device.
    pub fn set_trusted_permissions(&mut self, device_id: &str, permissions: Permissions) -> bool {
        if let Some(d) = self
            .trusted_devices
            .iter_mut()
            .find(|d| d.device_id == device_id)
        {
            d.permissions = permissions;
            true
        } else {
            false
        }
    }

    /// Record a seen peer address and check for identity changes at the same
    /// address.
    pub fn check_tofu(&self, addr_key: &str, device_id: &str) -> TofuResult {
        for k in self.known_devices.values() {
            if k.last_addr == addr_key && k.device_id != device_id {
                // Only a mismatch if this device id exists at all; ignore
                // unbound addresses.
                return TofuResult::Mismatch {
                    previous: k.device_id.clone(),
                };
            }
        }
        if self.known_devices.contains_key(device_id) {
            TofuResult::Known
        } else {
            TofuResult::New
        }
    }

    pub fn remember_device(&mut self, device_id: &str, name: &str, addr_key: &str, now: u64) {
        let entry = self
            .known_devices
            .entry(device_id.to_string())
            .or_insert_with(|| KnownDevice {
                device_id: device_id.to_string(),
                name: name.to_string(),
                last_addr: String::new(),
                last_seen: now,
            });
        entry.name = name.to_string();
        entry.last_addr = addr_key.to_string();
        entry.last_seen = now;
    }
}

pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Restrict a file to the current user on Unix.
pub fn restrict_permissions(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

/// Directory layout for configuration and data.
#[derive(Debug, Clone)]
pub struct Paths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
}

impl Paths {
    pub fn resolve() -> Paths {
        if let Ok(dir) = std::env::var("LRD_CONFIG_DIR") {
            if !dir.trim().is_empty() {
                let base = PathBuf::from(dir);
                return Paths {
                    config_dir: base.clone(),
                    data_dir: base.join("data"),
                };
            }
        }
        #[cfg(windows)]
        {
            let appdata = std::env::var("APPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(|_| PathBuf::from("."));
            let local = std::env::var("LOCALAPPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(|_| appdata.clone());
            Paths {
                config_dir: appdata.join("LRD"),
                data_dir: local.join("LRD"),
            }
        }
        #[cfg(not(windows))]
        {
            let home = std::env::var("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|_| PathBuf::from("."));
            let xdg_config = std::env::var("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .ok()
                .filter(|p| p.is_absolute())
                .unwrap_or_else(|| home.join(".config"));
            let xdg_data = std::env::var("XDG_DATA_HOME")
                .map(PathBuf::from)
                .ok()
                .filter(|p| p.is_absolute())
                .unwrap_or_else(|| home.join(".local/share"));
            Paths {
                config_dir: xdg_config.join("lrd"),
                data_dir: xdg_data.join("lrd"),
            }
        }
    }

    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join("config.json")
    }
    pub fn identity_file(&self) -> PathBuf {
        self.config_dir.join("identity.key")
    }
    pub fn security_log(&self) -> PathBuf {
        self.data_dir.join("security.log")
    }
    pub fn history_file(&self) -> PathBuf {
        self.data_dir.join("history.jsonl")
    }
    pub fn session_log(&self) -> PathBuf {
        self.data_dir.join("lrd.log")
    }
    pub fn receive_dir(&self) -> PathBuf {
        self.data_dir.join("received")
    }
    pub fn share_dir(&self) -> PathBuf {
        self.data_dir.join("shared")
    }
    pub fn recordings_dir(&self) -> PathBuf {
        self.data_dir.join("recordings")
    }
}

/// Simple append-only logger for diagnostics. Never pass secrets to it.
pub struct FileLogger {
    path: PathBuf,
}

impl FileLogger {
    pub fn new(path: PathBuf) -> Self {
        FileLogger { path }
    }
    pub fn log(&self, level: &str, message: &str) {
        use std::io::Write;
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        // Cap the file at about 5 MiB: rotate .1 -> .2 and current -> .1.
        if let Ok(meta) = std::fs::metadata(&self.path) {
            if meta.len() > 5 * 1024 * 1024 {
                let rot1 = self.path.with_extension("log.1");
                let rot2 = self.path.with_extension("log.2");
                let _ = std::fs::rename(&rot1, &rot2);
                let _ = std::fs::rename(&self.path, &rot1);
            }
        }
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
        {
            let _ = writeln!(f, "{} [{level}] {message}", unix_now());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tempdir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "lrd-test-{tag}-{}-{}",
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
    fn config_roundtrip_and_defaults() {
        let dir = tempdir("cfg");
        let path = dir.join("config.json");
        let (mut cfg, warn) = Config::load(&path);
        assert!(warn.is_none());
        cfg.device_name = "My PC".into();
        cfg.password_hash = Some("$argon2id$...".into());
        cfg.unattended = true;
        cfg.max_fps = 999;
        let cfg = cfg.normalize();
        assert_eq!(cfg.max_fps, 120);
        cfg.save(&path).unwrap();
        let (loaded, warn) = Config::load(&path);
        assert!(warn.is_none());
        assert_eq!(loaded, cfg);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "config must not be world-readable");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn corrupt_config_is_backed_up() {
        let dir = tempdir("corrupt");
        let path = dir.join("config.json");
        std::fs::write(&path, "{ not json").unwrap();
        let (cfg, warn) = Config::load(&path);
        assert!(warn.is_some());
        assert_eq!(cfg.device_name, Config::default().device_name);
        assert!(dir.join("config.json.corrupt").exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn trust_block_revoke() {
        let mut cfg = Config::default();
        let id = "a".repeat(64);
        cfg.trust(&id, "Laptop", Permissions::REMOTE_CONTROL, 100);
        assert!(cfg.is_trusted(&id, 101).is_some());
        cfg.block(&id, "Laptop", 200);
        assert!(cfg.is_blocked(&id));
        assert!(cfg.is_trusted(&id, 201).is_none(), "blocking revokes trust");
        assert!(cfg.unblock(&id));
        assert!(!cfg.is_blocked(&id));
        cfg.trust(&id, "Laptop", Permissions::REMOTE_CONTROL, 300);
        assert!(cfg.revoke(&id));
        assert!(!cfg.revoke(&id));
    }

    #[test]
    fn favorites_rename_and_trusted_permissions() {
        let mut cfg = Config::default();
        let id = "f".repeat(64);
        assert!(!cfg.is_favorite(&id));
        assert!(cfg.toggle_favorite(&id));
        assert!(cfg.is_favorite(&id));
        assert!(!cfg.toggle_favorite(&id));
        cfg.remember_device(&id, "Old", "10.0.0.2:47821", 1);
        cfg.trust(&id, "Old", Permissions::REMOTE_CONTROL, 2);
        assert!(cfg.rename_device(&id, "  New Name  "));
        assert_eq!(cfg.known_devices[&id].name, "New Name");
        assert_eq!(cfg.trusted_devices[0].name, "New Name");
        assert!(!cfg.rename_device(&id, "   "));
        assert!(cfg.set_trusted_permissions(&id, Permissions::VIEW));
        assert_eq!(cfg.trusted_devices[0].permissions, Permissions::VIEW);
        assert!(!cfg.set_trusted_permissions(&"0".repeat(64), Permissions::VIEW));
    }

    #[test]
    fn ttl_and_tofu() {
        let mut cfg = Config::default();
        let id1 = "1".repeat(64);
        let id2 = "2".repeat(64);
        assert_eq!(cfg.check_tofu("192.168.1.5:47821", &id1), TofuResult::New);
        cfg.remember_device(&id1, "A", "192.168.1.5:47821", 10);
        assert_eq!(cfg.check_tofu("192.168.1.5:47821", &id1), TofuResult::Known);
        assert_eq!(
            cfg.check_tofu("192.168.1.5:47821", &id2),
            TofuResult::Mismatch {
                previous: id1.clone()
            }
        );
        cfg.trusted_devices.push(TrustedDevice {
            device_id: id1.clone(),
            name: "A".into(),
            permissions: Permissions::VIEW,
            paired_at: 1,
            expires_at: Some(50),
        });
        assert!(cfg.is_trusted(&id1, 49).is_some());
        assert!(cfg.is_trusted(&id1, 51).is_none());
    }
}
