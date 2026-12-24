//! Authentication and authorization policy.
//!
//! Authorization is always decided and enforced on the host side. The
//! controller only requests permissions.

use crate::config::{unix_now, Config};
use lrd_crypto::{pairing_code, verify_password};
use lrd_proto::{AuthRequest, Permissions};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const MAX_FAILURES: u32 = 5;
pub const LOCKOUT: Duration = Duration::from_secs(60);

/// Per-address login attempt limiter.
pub struct RateLimiter {
    attempts: Mutex<HashMap<IpAddr, (u32, Option<Instant>)>>,
    pub max_failures: u32,
    pub lockout: Duration,
}

impl Default for RateLimiter {
    fn default() -> Self {
        Self::new()
    }
}

impl RateLimiter {
    pub fn new() -> Self {
        RateLimiter {
            attempts: Mutex::new(HashMap::new()),
            max_failures: MAX_FAILURES,
            lockout: LOCKOUT,
        }
    }

    /// Returns `Err(seconds_remaining)` while the address is locked out.
    pub fn check(&self, ip: IpAddr) -> Result<(), u64> {
        let map = self.attempts.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((count, until)) = map.get(&ip) {
            if *count >= self.max_failures {
                if let Some(until) = until {
                    let now = Instant::now();
                    if *until > now {
                        return Err((*until - now).as_secs().max(1));
                    }
                }
            }
        }
        Ok(())
    }

    pub fn record_failure(&self, ip: IpAddr) {
        let mut map = self.attempts.lock().unwrap_or_else(|p| p.into_inner());
        let entry = map.entry(ip).or_insert((0, None));
        entry.0 += 1;
        if entry.0 >= self.max_failures {
            entry.1 = Some(Instant::now() + self.lockout);
        }
        // Bound memory: keep at most 1024 tracked addresses.
        if map.len() > 1024 {
            map.retain(|_, (_, until)| until.map(|u| u > Instant::now()).unwrap_or(true));
        }
    }

    pub fn record_success(&self, ip: IpAddr) {
        let mut map = self.attempts.lock().unwrap_or_else(|p| p.into_inner());
        map.remove(&ip);
    }

    pub fn remaining_attempts(&self, ip: IpAddr) -> u32 {
        let map = self.attempts.lock().unwrap_or_else(|p| p.into_inner());
        let used = map.get(&ip).map(|(c, _)| *c).unwrap_or(0);
        self.max_failures.saturating_sub(used)
    }
}

/// Details shown to the local user before an incoming session is approved.
#[derive(Debug, Clone)]
pub struct ApprovalRequest {
    pub device_id: String,
    pub device_name: String,
    pub addr: String,
    pub permissions: Permissions,
    /// "approval", "password", "pairing" or "unattended"
    pub kind: &'static str,
    pub pairing_code: Option<String>,
    pub message: String,
}

/// Decides whether a local user approves an incoming request.
pub trait Approver: Send + Sync {
    fn approve(&self, req: &ApprovalRequest) -> bool;
}

/// Rejects every prompt (default for non-interactive operation).
pub struct DenyAll;
impl Approver for DenyAll {
    fn approve(&self, _req: &ApprovalRequest) -> bool {
        false
    }
}

/// Approves everything. Only for tests and explicitly requested unattended
/// test setups.
pub struct AllowAll;
impl Approver for AllowAll {
    fn approve(&self, _req: &ApprovalRequest) -> bool {
        true
    }
}

impl<F: Fn(&ApprovalRequest) -> bool + Send + Sync> Approver for F {
    fn approve(&self, req: &ApprovalRequest) -> bool {
        self(req)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthDecision {
    Grant {
        permissions: Permissions,
        /// The peer has just been paired and must be added to the trust store.
        paired_now: bool,
        /// True when no local prompt was needed.
        unattended: bool,
    },
    Deny {
        code: String,
        message: String,
    },
}

/// Evaluate an authentication request for `peer_id` from `ip`.
///
/// Side effects: failure counters and trust changes are applied to `cfg`.
#[allow(clippy::too_many_arguments)]
pub fn evaluate(
    cfg: &mut Config,
    limiter: &RateLimiter,
    own_device_id: &str,
    ip: IpAddr,
    peer_id: &str,
    peer_name: &str,
    addr: &str,
    auth: &AuthRequest,
    approver: &dyn Approver,
) -> AuthDecision {
    if cfg.is_blocked(peer_id) {
        return AuthDecision::Deny {
            code: "blocked".into(),
            message: "this device is blocked".into(),
        };
    }
    if let Err(remaining) = limiter.check(ip) {
        return AuthDecision::Deny {
            code: "too_many_attempts".into(),
            message: format!("too many failed attempts; try again in {remaining}s"),
        };
    }
    let now = unix_now();
    let trusted = cfg.is_trusted(peer_id, now).cloned();

    match auth {
        AuthRequest::Pair { code } => {
            if !cfg.allow_pairing {
                return AuthDecision::Deny {
                    code: "pairing_disabled".into(),
                    message: "pairing is disabled on this device".into(),
                };
            }
            let Some(code) = code else {
                return AuthDecision::Deny {
                    code: "pairing_code_required".into(),
                    message: "a pairing code is required".into(),
                };
            };
            let expected = pairing_code(peer_id, own_device_id);
            if !lrd_crypto::constant_time_eq(code.as_bytes(), expected.as_bytes()) {
                limiter.record_failure(ip);
                return AuthDecision::Deny {
                    code: "wrong_pairing_code".into(),
                    message: "the pairing code does not match".into(),
                };
            }
            let requested = cfg.trusted_permissions;
            let req = ApprovalRequest {
                device_id: peer_id.to_string(),
                device_name: peer_name.to_string(),
                addr: addr.to_string(),
                permissions: requested,
                kind: "pairing",
                pairing_code: Some(expected),
                message: format!(
                    "Pair with {} ({peer_name})?",
                    &peer_id[..8.min(peer_id.len())]
                ),
            };
            if approver.approve(&req) {
                limiter.record_success(ip);
                cfg.trust(peer_id, peer_name, requested, now);
                cfg.remember_device(peer_id, peer_name, addr, now);
                AuthDecision::Grant {
                    permissions: requested,
                    paired_now: true,
                    unattended: false,
                }
            } else {
                AuthDecision::Deny {
                    code: "rejected".into(),
                    message: "pairing was rejected by the remote user".into(),
                }
            }
        }
        AuthRequest::Password { password } => {
            let Some(hash) = cfg.password_hash.clone() else {
                return AuthDecision::Deny {
                    code: "password_not_configured".into(),
                    message: "password authentication is not configured on this device".into(),
                };
            };
            if !verify_password(password, &hash) {
                limiter.record_failure(ip);
                return AuthDecision::Deny {
                    code: "invalid_password".into(),
                    message: "invalid password".into(),
                };
            }
            // Valid password: permissions come from the trust profile when the
            // device is paired, otherwise from the default permission cap.
            let (allowed, needs_prompt) = if let Some(t) = &trusted {
                let can_unattended = cfg.unattended;
                (t.permissions, !can_unattended)
            } else {
                (
                    cfg.default_permissions,
                    cfg.unattended_require_trusted || !cfg.unattended,
                )
            };
            if needs_prompt {
                let req = ApprovalRequest {
                    device_id: peer_id.to_string(),
                    device_name: peer_name.to_string(),
                    addr: addr.to_string(),
                    permissions: allowed,
                    kind: if cfg.unattended {
                        "unattended"
                    } else {
                        "password"
                    },
                    pairing_code: None,
                    message: format!(
                        "{peer_name} authenticated with the access password and asks for {} access",
                        allowed.names().join(", ")
                    ),
                };
                if !approver.approve(&req) {
                    return AuthDecision::Deny {
                        code: "rejected".into(),
                        message: "connection was rejected by the remote user".into(),
                    };
                }
            }
            limiter.record_success(ip);
            cfg.remember_device(peer_id, peer_name, addr, now);
            AuthDecision::Grant {
                permissions: allowed,
                paired_now: false,
                unattended: cfg.unattended,
            }
        }
        AuthRequest::Approval => {
            if let Some(t) = &trusted {
                cfg.remember_device(peer_id, peer_name, addr, now);
                limiter.record_success(ip);
                return AuthDecision::Grant {
                    permissions: t.permissions,
                    paired_now: false,
                    unattended: true,
                };
            }
            let allowed = cfg.default_permissions;
            let req = ApprovalRequest {
                device_id: peer_id.to_string(),
                device_name: peer_name.to_string(),
                addr: addr.to_string(),
                permissions: allowed,
                kind: "approval",
                pairing_code: None,
                message: format!(
                    "{peer_name} wants to connect and asks for {} access",
                    allowed.names().join(", ")
                ),
            };
            if approver.approve(&req) {
                limiter.record_success(ip);
                cfg.remember_device(peer_id, peer_name, addr, now);
                AuthDecision::Grant {
                    permissions: allowed,
                    paired_now: false,
                    unattended: false,
                }
            } else {
                AuthDecision::Deny {
                    code: "rejected".into(),
                    message: "connection was rejected by the remote user".into(),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lrd_crypto::hash_password;
    use std::net::Ipv4Addr;

    fn ip() -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20))
    }

    #[test]
    fn rate_limiter_locks_after_failures() {
        let rl = RateLimiter::new();
        for _ in 0..MAX_FAILURES {
            assert!(rl.check(ip()).is_ok());
            rl.record_failure(ip());
        }
        assert!(rl.check(ip()).is_err());
        rl.record_success(ip());
        assert!(rl.check(ip()).is_ok());
    }

    #[test]
    fn blocked_device_denied() {
        let mut cfg = Config::default();
        let peer = "b".repeat(64);
        cfg.block(&peer, "Bad", 0);
        let rl = RateLimiter::new();
        let d = evaluate(
            &mut cfg,
            &rl,
            "own",
            ip(),
            &peer,
            "Bad",
            "1.2.3.4:1",
            &AuthRequest::Approval,
            &AllowAll,
        );
        assert!(matches!(d, AuthDecision::Deny { ref code, .. } if code == "blocked"));
    }

    #[test]
    fn approval_can_be_rejected() {
        let mut cfg = Config::default();
        let rl = RateLimiter::new();
        let peer = "c".repeat(64);
        let d = evaluate(
            &mut cfg,
            &rl,
            "own",
            ip(),
            &peer,
            "Guest",
            "1.2.3.4:1",
            &AuthRequest::Approval,
            &DenyAll,
        );
        assert!(matches!(d, AuthDecision::Deny { ref code, .. } if code == "rejected"));
        assert!(!cfg.is_trusted(&peer, unix_now()).is_some());
    }

    #[test]
    fn unknown_device_requires_approval_and_gets_capped_permissions() {
        let mut cfg = Config {
            default_permissions: Permissions::VIEW,
            ..Config::default()
        };
        let rl = RateLimiter::new();
        let peer = "d".repeat(64);
        let d = evaluate(
            &mut cfg,
            &rl,
            "own",
            ip(),
            &peer,
            "Guest",
            "1.2.3.4:1",
            &AuthRequest::Approval,
            &AllowAll,
        );
        match d {
            AuthDecision::Grant {
                permissions,
                unattended,
                ..
            } => {
                assert_eq!(permissions, Permissions::VIEW);
                assert!(!unattended);
            }
            other => panic!("expected grant, got {other:?}"),
        }
    }

    #[test]
    fn password_auth_success_and_failure() {
        let mut cfg = Config {
            password_hash: Some(hash_password("s3cret-pass").unwrap()),
            default_permissions: Permissions::VIEW,
            ..Config::default()
        };
        let rl = RateLimiter::new();
        let peer = "e".repeat(64);
        let bad = evaluate(
            &mut cfg,
            &rl,
            "own",
            ip(),
            &peer,
            "Laptop",
            "1.2.3.4:1",
            &AuthRequest::Password {
                password: "wrong".into(),
            },
            &DenyAll,
        );
        assert!(matches!(bad, AuthDecision::Deny { ref code, .. } if code == "invalid_password"));
        assert_eq!(rl.remaining_attempts(ip()), MAX_FAILURES - 1);

        let good = evaluate(
            &mut cfg,
            &rl,
            "own",
            ip(),
            &peer,
            "Laptop",
            "1.2.3.4:1",
            &AuthRequest::Password {
                password: "s3cret-pass".into(),
            },
            &AllowAll,
        );
        assert!(
            matches!(good, AuthDecision::Grant { permissions, .. } if permissions == Permissions::VIEW)
        );

        // no password configured
        let mut cfg2 = Config::default();
        let d = evaluate(
            &mut cfg2,
            &rl,
            "own",
            ip(),
            &peer,
            "Laptop",
            "1.2.3.4:1",
            &AuthRequest::Password {
                password: "x".into(),
            },
            &AllowAll,
        );
        assert!(
            matches!(d, AuthDecision::Deny { ref code, .. } if code == "password_not_configured")
        );
    }

    #[test]
    fn pairing_code_flow() {
        let own = "1".repeat(64);
        let peer = "2".repeat(64);
        let code = pairing_code(&peer, &own);
        let mut cfg = Config {
            trusted_permissions: Permissions::REMOTE_CONTROL,
            ..Config::default()
        };
        let rl = RateLimiter::new();

        let wrong = evaluate(
            &mut cfg,
            &rl,
            &own,
            ip(),
            &peer,
            "Laptop",
            "1.2.3.4:1",
            &AuthRequest::Pair {
                code: Some("000000".into()),
            },
            &AllowAll,
        );
        assert!(
            matches!(wrong, AuthDecision::Deny { ref code, .. } if code == "wrong_pairing_code")
        );

        let ok = evaluate(
            &mut cfg,
            &rl,
            &own,
            ip(),
            &peer,
            "Laptop",
            "1.2.3.4:1",
            &AuthRequest::Pair { code: Some(code) },
            &AllowAll,
        );
        match ok {
            AuthDecision::Grant {
                permissions,
                paired_now,
                ..
            } => {
                assert!(paired_now);
                assert_eq!(permissions, Permissions::REMOTE_CONTROL);
            }
            other => panic!("expected grant, got {other:?}"),
        }
        // Now trusted: approval auth is granted without a prompt.
        let again = evaluate(
            &mut cfg,
            &rl,
            &own,
            ip(),
            &peer,
            "Laptop",
            "1.2.3.4:1",
            &AuthRequest::Approval,
            &DenyAll,
        );
        assert!(matches!(
            again,
            AuthDecision::Grant {
                unattended: true,
                ..
            }
        ));
    }

    #[test]
    fn unattended_password_respects_trust_requirement() {
        let mut cfg = Config {
            password_hash: Some(hash_password("pw-unattended").unwrap()),
            unattended: true,
            unattended_require_trusted: true,
            default_permissions: Permissions::REMOTE_CONTROL,
            ..Config::default()
        };
        let rl = RateLimiter::new();
        let peer = "f".repeat(64);
        // Untrusted → needs local approval, DenyAll rejects it.
        let d = evaluate(
            &mut cfg,
            &rl,
            "own",
            ip(),
            &peer,
            "Laptop",
            "1.2.3.4:1",
            &AuthRequest::Password {
                password: "pw-unattended".into(),
            },
            &DenyAll,
        );
        assert!(matches!(d, AuthDecision::Deny { ref code, .. } if code == "rejected"));
        // Trust the device: now unattended works without a prompt.
        cfg.trust(&peer, "Laptop", Permissions::REMOTE_CONTROL, unix_now());
        let d = evaluate(
            &mut cfg,
            &rl,
            "own",
            ip(),
            &peer,
            "Laptop",
            "1.2.3.4:1",
            &AuthRequest::Password {
                password: "pw-unattended".into(),
            },
            &DenyAll,
        );
        assert!(matches!(
            d,
            AuthDecision::Grant {
                unattended: true,
                ..
            }
        ));
    }
}
