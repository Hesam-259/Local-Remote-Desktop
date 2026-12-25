//! Security log and connection history (JSON Lines, append-only).
//!
//! These logs never contain passwords, private keys, clipboard contents or
//! file data.

use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SecurityEvent {
    pub ts: u64,
    pub event: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub addr: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HistoryEntry {
    pub ts: u64,
    /// "outgoing" or "incoming"
    pub direction: String,
    pub device_id: String,
    pub name: String,
    pub addr: String,
    /// "connected", "rejected", "failed", "ended"
    pub outcome: String,
    #[serde(default)]
    pub duration_secs: u64,
}

pub struct AuditLog {
    security_path: PathBuf,
    history_path: PathBuf,
    history_limit: usize,
    lock: Mutex<()>,
}

impl AuditLog {
    pub fn new(security_path: PathBuf, history_path: PathBuf, history_limit: usize) -> Self {
        AuditLog {
            security_path,
            history_path,
            history_limit: history_limit.max(1),
            lock: Mutex::new(()),
        }
    }

    fn append(&self, path: &PathBuf, line: &str) {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(meta) = std::fs::metadata(path) {
            if meta.len() > 5 * 1024 * 1024 {
                let _ = std::fs::rename(path, path.with_extension("jsonl.1"));
            }
        }
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(f, "{line}");
        }
    }

    pub fn security(
        &self,
        event: &str,
        device_id: Option<&str>,
        name: Option<&str>,
        addr: Option<&str>,
        detail: Option<&str>,
    ) {
        let _g = self.lock.lock().unwrap_or_else(|p| p.into_inner());
        let ev = SecurityEvent {
            ts: crate::config::unix_now(),
            event: event.to_string(),
            device_id: device_id.map(|s| s.to_string()),
            name: name.map(|s| s.to_string()),
            addr: addr.map(|s| s.to_string()),
            detail: detail.map(|s| s.to_string()),
        };
        if let Ok(line) = serde_json::to_string(&ev) {
            self.append(&self.security_path, &line);
        }
    }

    pub fn history(&self, entry: &HistoryEntry) {
        let _g = self.lock.lock().unwrap_or_else(|p| p.into_inner());
        if let Ok(line) = serde_json::to_string(entry) {
            self.append(&self.history_path, &line);
        }
        self.trim_history_locked();
    }

    fn trim_history_locked(&self) {
        let Ok(text) = std::fs::read_to_string(&self.history_path) else {
            return;
        };
        let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        if lines.len() > self.history_limit {
            let keep = &lines[lines.len() - self.history_limit..];
            let mut out = keep.join("\n");
            out.push('\n');
            let _ = std::fs::write(&self.history_path, out);
        }
    }

    pub fn read_history(&self) -> Vec<HistoryEntry> {
        let Ok(text) = std::fs::read_to_string(&self.history_path) else {
            return Vec::new();
        };
        text.lines()
            .filter_map(|l| serde_json::from_str::<HistoryEntry>(l).ok())
            .collect()
    }

    pub fn clear_history(&self) {
        let _g = self.lock.lock().unwrap_or_else(|p| p.into_inner());
        let _ = std::fs::write(&self.history_path, "");
    }

    pub fn read_security(&self) -> Vec<SecurityEvent> {
        let Ok(text) = std::fs::read_to_string(&self.security_path) else {
            return Vec::new();
        };
        text.lines()
            .filter_map(|l| serde_json::from_str::<SecurityEvent>(l).ok())
            .collect()
    }

    /// Delete all recorded security events (log management: clear).
    pub fn clear_security(&self) -> std::io::Result<()> {
        let _g = self.lock.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(parent) = self.security_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&self.security_path, "")?;
        Ok(())
    }

    /// Rotate the security log immediately (next event starts a fresh file).
    pub fn rotate_security(&self) -> std::io::Result<()> {
        let _g = self.lock.lock().unwrap_or_else(|p| p.into_inner());
        if self.security_path.exists() {
            std::fs::rename(
                &self.security_path,
                self.security_path.with_extension("log.1"),
            )?;
        }
        Ok(())
    }

    /// Export both logs (JSON Lines) into one text block with a header. No
    /// secrets are present in these logs by construction.
    pub fn export_text(&self) -> String {
        let mut out = String::new();
        out.push_str("# LRD security events\n");
        for ev in self.read_security() {
            if let Ok(line) = serde_json::to_string(&ev) {
                out.push_str(&line);
                out.push('\n');
            }
        }
        out.push_str("# LRD connection history\n");
        for h in self.read_history() {
            if let Ok(line) = serde_json::to_string(&h) {
                out.push_str(&line);
                out.push('\n');
            }
        }
        out
    }

    /// Secrets-safe filter: return events matching a case-insensitive query
    /// across event, name, address and detail.
    pub fn search_security(&self, query: &str) -> Vec<SecurityEvent> {
        let q = query.to_lowercase();
        self.read_security()
            .into_iter()
            .filter(|e| {
                q.is_empty()
                    || e.event.to_lowercase().contains(&q)
                    || e.name
                        .as_deref()
                        .map(|s| s.to_lowercase().contains(&q))
                        .unwrap_or(false)
                    || e.addr
                        .as_deref()
                        .map(|s| s.to_lowercase().contains(&q))
                        .unwrap_or(false)
                    || e.detail
                        .as_deref()
                        .map(|s| s.to_lowercase().contains(&q))
                        .unwrap_or(false)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn security_log_appends_without_secrets() {
        let dir = std::env::temp_dir().join(format!(
            "lrd-log-test-{}-{}",
            std::process::id(),
            crate::config::unix_now()
        ));
        let log = AuditLog::new(dir.join("sec.log"), dir.join("hist.jsonl"), 3);
        log.security(
            "auth_failure",
            Some("abc"),
            Some("Laptop"),
            Some("1.2.3.4:55"),
            Some("invalid_password"),
        );
        let events = log.read_security();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event, "auth_failure");
        assert_eq!(events[0].detail.as_deref(), Some("invalid_password"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn history_trim_and_clear() {
        let dir = std::env::temp_dir().join(format!(
            "lrd-hist-test-{}-{}",
            std::process::id(),
            crate::config::unix_now()
        ));
        let log = AuditLog::new(dir.join("sec.log"), dir.join("hist.jsonl"), 3);
        for i in 0..5 {
            log.history(&HistoryEntry {
                ts: i,
                direction: "outgoing".into(),
                device_id: "id".into(),
                name: "PC".into(),
                addr: "1.2.3.4:1".into(),
                outcome: "connected".into(),
                duration_secs: 10,
            });
        }
        let h = log.read_history();
        assert_eq!(h.len(), 3);
        assert_eq!(h[0].ts, 2);
        log.clear_history();
        assert!(log.read_history().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
