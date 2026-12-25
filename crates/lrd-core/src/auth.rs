//! Authentication and authorization policy.
//!
//! Authorization is always decided and enforced on the host side. The
//! controller only requests permissions.
//!
//! Approval flow: `plan_auth` makes a non-interactive decision from the
//! current configuration, then the host releases its configuration lock,
//! waits for the local user, and finally calls `commit_auth`, which validates
//! the decision against the (possibly changed) configuration before applying
//! trust changes. `evaluate` is the synchronous convenience wrapper.

use crate::config::{unix_now, Config};
use lrd_crypto::{pairing_code, verify_password};
use lrd_proto::{AuthRequest, Permissions};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const MAX_FAILURES: u32 = 5;
pub const LOCKOUT: Duration = Duration::from_secs(60);
/// Hard upper bound on tracked source addresses.
pub const MAX_TRACKED_ADDRESSES: usize = 1024;
/// Idle entries without an active lockout are forgotten after this long.
pub const ENTRY_IDLE_TTL: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, Copy)]
struct Entry {
    failures: u32,
    locked_until: Option<Instant>,
    last_seen: Instant,
}

impl Entry {
    fn is_locked(&self, now: Instant) -> bool {
        self.locked_until.map(|u| u > now).unwrap_or(false)
    }
}

/// Per-address login attempt limiter with a strict entry bound.
///
/// Eviction policy when the table is full and no entry is stale: the least
/// recently seen entry that is not actively locked is removed. If every
/// tracked address is locked, the entry whose lockout ends soonest is removed
/// so memory stays bounded; addresses that lost their entry simply start a
/// new failure count.
pub struct RateLimiter {
    attempts: Mutex<HashMap<IpAddr, Entry>>,
    pub max_failures: u32,
    pub lockout: Duration,
    pub max_entries: usize,
    pub idle_ttl: Duration,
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
            max_entries: MAX_TRACKED_ADDRESSES,
            idle_ttl: ENTRY_IDLE_TTL,
        }
    }

    /// Returns `Err(seconds_remaining)` while the address is locked out.
    pub fn check(&self, ip: IpAddr) -> Result<(), u64> {
        self.check_at(ip, Instant::now())
    }

    /// Deterministic-time variant of [`RateLimiter::check`].
    pub fn check_at(&self, ip: IpAddr, now: Instant) -> Result<(), u64> {
        let map = self.attempts.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(entry) = map.get(&ip) {
            if entry.is_locked(now) {
                let until = entry.locked_until.unwrap_or(now);
                return Err(until.saturating_duration_since(now).as_secs().max(1));
            }
        }
        Ok(())
    }

    pub fn record_failure(&self, ip: IpAddr) {
        self.record_failure_at(ip, Instant::now());
    }

    /// Deterministic-time variant of [`RateLimiter::record_failure`].
    pub fn record_failure_at(&self, ip: IpAddr, now: Instant) {
        let mut map = self.attempts.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(entry) = map.get_mut(&ip) {
            if entry.locked_until.is_some() && !entry.is_locked(now) {
                // Lockout expired: start a fresh failure window.
                entry.failures = 0;
                entry.locked_until = None;
            }
            entry.failures = entry.failures.saturating_add(1);
            entry.last_seen = now;
            if entry.failures >= self.max_failures {
                entry.locked_until = Some(now + self.lockout);
            }
        } else {
            let mut entry = Entry {
                failures: 1,
                locked_until: None,
                last_seen: now,
            };
            if entry.failures >= self.max_failures {
                entry.locked_until = Some(now + self.lockout);
            }
            map.insert(ip, entry);
        }
        self.enforce_bound(&mut map, now);
    }

    fn enforce_bound(&self, map: &mut HashMap<IpAddr, Entry>, now: Instant) {
        // 1. Drop stale entries.
        map.retain(|_, e| !e.is_stale_with(now, self.idle_ttl));
        // 2. If still over the cap, evict deterministically.
        while map.len() > self.max_entries {
            let victim = map
                .iter()
                .filter(|(_, e)| !e.is_locked(now))
                .min_by(|(ia, ea), (ib, eb)| {
                    ea.last_seen
                        .cmp(&eb.last_seen)
                        .then_with(|| ip_bytes(ia).cmp(&ip_bytes(ib)))
                })
                .map(|(ip, _)| *ip)
                .or_else(|| {
                    map.iter()
                        .min_by(|(ia, ea), (ib, eb)| {
                            ea.locked_until
                                .cmp(&eb.locked_until)
                                .then_with(|| ip_bytes(ia).cmp(&ip_bytes(ib)))
                        })
                        .map(|(ip, _)| *ip)
                });
            match victim {
                Some(ip) => {
                    map.remove(&ip);
                }
                None => break,
            }
        }
    }

    pub fn record_success(&self, ip: IpAddr) {
        let mut map = self.attempts.lock().unwrap_or_else(|p| p.into_inner());
        map.remove(&ip);
    }

    pub fn remaining_attempts(&self, ip: IpAddr) -> u32 {
        let map = self.attempts.lock().unwrap_or_else(|p| p.into_inner());
        let used = map.get(&ip).map(|e| e.failures).unwrap_or(0);
        self.max_failures.saturating_sub(used)
    }

    /// Number of tracked addresses (for tests and diagnostics).
    pub fn tracked_len(&self) -> usize {
        self.attempts
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .len()
    }
}

fn ip_bytes(ip: &IpAddr) -> Vec<u8> {
    match ip {
        IpAddr::V4(v4) => v4.octets().to_vec(),
        IpAddr::V6(v6) => v6.octets().to_vec(),
    }
}

impl Entry {
    fn is_stale_with(&self, now: Instant, idle_ttl: Duration) -> bool {
        if self.is_locked(now) {
            return false;
        }
        if self.locked_until.is_some() {
            return true;
        }
        now.saturating_duration_since(self.last_seen) >= idle_ttl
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

/// Policy values that were in effect when an approval prompt was created.
/// `commit_auth` compares them against the live configuration so a change
/// made while the user was deciding cannot grant stale permissions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthSnapshot {
    pub password_hash: Option<String>,
    pub allow_pairing: bool,
    pub trusted_permissions: Permissions,
    pub default_permissions: Permissions,
    pub unattended: bool,
    pub unattended_require_trusted: bool,
}

impl AuthSnapshot {
    pub fn of(cfg: &Config) -> Self {
        AuthSnapshot {
            password_hash: cfg.password_hash.clone(),
            allow_pairing: cfg.allow_pairing,
            trusted_permissions: cfg.trusted_permissions,
            default_permissions: cfg.default_permissions,
            unattended: cfg.unattended,
            unattended_require_trusted: cfg.unattended_require_trusted,
        }
    }
}

/// Non-interactive outcome of the first authentication step.
#[derive(Debug, Clone)]
pub enum AuthPlan {
    Deny {
        code: String,
        message: String,
    },
    Grant {
        permissions: Permissions,
        paired_now: bool,
        unattended: bool,
    },
    NeedsApproval {
        request: ApprovalRequest,
        pairing: bool,
        password: bool,
        unattended_prompt: bool,
    },
}

/// Decide what to do next without waiting for user interaction. Failure
/// counters are updated for rejected credentials. The caller must release
/// configuration locks before showing `NeedsApproval` to a user.
#[allow(clippy::too_many_arguments)]
pub fn plan_auth(
    cfg: &mut Config,
    limiter: &RateLimiter,
    own_device_id: &str,
    ip: IpAddr,
    peer_id: &str,
    peer_name: &str,
    addr: &str,
    auth: &AuthRequest,
) -> (AuthPlan, AuthSnapshot) {
    let snapshot = AuthSnapshot::of(cfg);
    if cfg.is_blocked(peer_id) {
        return (
            AuthPlan::Deny {
                code: "blocked".into(),
                message: "this device is blocked".into(),
            },
            snapshot,
        );
    }
    if let Err(remaining) = limiter.check(ip) {
        return (
            AuthPlan::Deny {
                code: "too_many_attempts".into(),
                message: format!("too many failed attempts; try again in {remaining}s"),
            },
            snapshot,
        );
    }
    let now = unix_now();
    let trusted = cfg.is_trusted(peer_id, now).cloned();

    let plan = match auth {
        AuthRequest::Pair { code } => {
            if !cfg.allow_pairing {
                AuthPlan::Deny {
                    code: "pairing_disabled".into(),
                    message: "pairing is disabled on this device".into(),
                }
            } else if code.is_none() {
                AuthPlan::Deny {
                    code: "pairing_code_required".into(),
                    message: "a pairing code is required".into(),
                }
            } else {
                let expected = pairing_code(peer_id, own_device_id);
                if !lrd_crypto::constant_time_eq(
                    code.as_deref().unwrap_or("").as_bytes(),
                    expected.as_bytes(),
                ) {
                    limiter.record_failure(ip);
                    AuthPlan::Deny {
                        code: "wrong_pairing_code".into(),
                        message: "the pairing code does not match".into(),
                    }
                } else {
                    let requested = cfg.trusted_permissions;
                    AuthPlan::NeedsApproval {
                        request: ApprovalRequest {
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
                        },
                        pairing: true,
                        password: false,
                        unattended_prompt: false,
                    }
                }
            }
        }
        AuthRequest::Password { password } => match &snapshot.password_hash {
            None => AuthPlan::Deny {
                code: "password_not_configured".into(),
                message: "password authentication is not configured on this device".into(),
            },
            Some(hash) => {
                if !verify_password(password, hash) {
                    limiter.record_failure(ip);
                    AuthPlan::Deny {
                        code: "invalid_password".into(),
                        message: "invalid password".into(),
                    }
                } else {
                    let (allowed, needs_prompt) = if let Some(t) = &trusted {
                        (t.permissions, !snapshot.unattended)
                    } else {
                        (
                            snapshot.default_permissions,
                            snapshot.unattended_require_trusted || !snapshot.unattended,
                        )
                    };
                    if needs_prompt {
                        AuthPlan::NeedsApproval {
                            request: ApprovalRequest {
                                device_id: peer_id.to_string(),
                                device_name: peer_name.to_string(),
                                addr: addr.to_string(),
                                permissions: allowed,
                                kind: if snapshot.unattended {
                                    "unattended"
                                } else {
                                    "password"
                                },
                                pairing_code: None,
                                message: format!(
                                    "{peer_name} authenticated with the access password and asks for {} access",
                                    allowed.names().join(", ")
                                ),
                            },
                            pairing: false,
                            password: true,
                            unattended_prompt: true,
                        }
                    } else {
                        AuthPlan::Grant {
                            permissions: allowed,
                            paired_now: false,
                            unattended: true,
                        }
                    }
                }
            }
        },
        AuthRequest::Approval => {
            if let Some(t) = &trusted {
                AuthPlan::Grant {
                    permissions: t.permissions,
                    paired_now: false,
                    unattended: true,
                }
            } else {
                let allowed = cfg.default_permissions;
                AuthPlan::NeedsApproval {
                    request: ApprovalRequest {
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
                    },
                    pairing: false,
                    password: false,
                    unattended_prompt: false,
                }
            }
        }
    };
    (plan, snapshot)
}

fn deny(code: &str, message: &str) -> AuthDecision {
    AuthDecision::Deny {
        code: code.into(),
        message: message.into(),
    }
}

/// Apply a planned decision after the (optional) user prompt. Validates that
/// the configuration did not invalidate the decision while the prompt was
/// open and caps the granted permissions with the current policy.
#[allow(clippy::too_many_arguments)]
pub fn commit_auth(
    cfg: &mut Config,
    limiter: &RateLimiter,
    ip: IpAddr,
    peer_id: &str,
    peer_name: &str,
    addr: &str,
    auth: &AuthRequest,
    plan: AuthPlan,
    snapshot: &AuthSnapshot,
    approved: Option<bool>,
    now: u64,
) -> AuthDecision {
    if cfg.is_blocked(peer_id) {
        return deny("blocked", "this device is blocked");
    }
    match plan {
        AuthPlan::Deny { code, message } => AuthDecision::Deny { code, message },
        AuthPlan::Grant {
            permissions,
            paired_now,
            unattended,
        } => {
            if paired_now {
                if !cfg.allow_pairing {
                    return deny("pairing_disabled", "pairing is disabled on this device");
                }
                let granted = permissions.intersect(cfg.trusted_permissions);
                cfg.trust(peer_id, peer_name, granted, now);
                cfg.remember_device(peer_id, peer_name, addr, now);
                limiter.record_success(ip);
                AuthDecision::Grant {
                    permissions: granted,
                    paired_now: true,
                    unattended: false,
                }
            } else if matches!(auth, AuthRequest::Password { .. }) {
                if snapshot.password_hash != cfg.password_hash {
                    return deny(
                        "configuration_changed",
                        "the host configuration changed during authentication",
                    );
                }
                let cap = if let Some(t) = cfg.is_trusted(peer_id, now) {
                    t.permissions
                } else {
                    cfg.default_permissions
                };
                let granted = permissions.intersect(cap);
                cfg.remember_device(peer_id, peer_name, addr, now);
                limiter.record_success(ip);
                AuthDecision::Grant {
                    permissions: granted,
                    paired_now: false,
                    unattended,
                }
            } else {
                // Trusted-device approval grant.
                let Some(t) = cfg.is_trusted(peer_id, now).cloned() else {
                    return deny(
                        "trust_changed",
                        "device trust changed during authentication",
                    );
                };
                let granted = permissions.intersect(t.permissions);
                cfg.remember_device(peer_id, peer_name, addr, now);
                limiter.record_success(ip);
                AuthDecision::Grant {
                    permissions: granted,
                    paired_now: false,
                    unattended: true,
                }
            }
        }
        AuthPlan::NeedsApproval {
            request,
            pairing,
            password,
            unattended_prompt,
        } => {
            if approved != Some(true) {
                return deny("rejected", "pairing was rejected by the remote user");
            }
            if pairing && !cfg.allow_pairing {
                return deny("pairing_disabled", "pairing is disabled on this device");
            }
            if password && snapshot.password_hash != cfg.password_hash {
                return deny(
                    "configuration_changed",
                    "the host configuration changed during authentication",
                );
            }
            let requested = request.permissions;
            let granted = if pairing {
                let p = requested.intersect(cfg.trusted_permissions);
                cfg.trust(peer_id, peer_name, p, now);
                p
            } else if password {
                let cap = if let Some(t) = cfg.is_trusted(peer_id, now) {
                    t.permissions
                } else {
                    cfg.default_permissions
                };
                requested.intersect(cap)
            } else {
                requested.intersect(cfg.default_permissions)
            };
            cfg.remember_device(peer_id, peer_name, addr, now);
            limiter.record_success(ip);
            let _ = unattended_prompt;
            AuthDecision::Grant {
                permissions: granted,
                paired_now: pairing,
                unattended: false,
            }
        }
    }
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
    let (plan, snapshot) = plan_auth(
        cfg,
        limiter,
        own_device_id,
        ip,
        peer_id,
        peer_name,
        addr,
        auth,
    );
    let approved = match &plan {
        AuthPlan::NeedsApproval { request, .. } => Some(approver.approve(request)),
        _ => None,
    };
    commit_auth(
        cfg,
        limiter,
        ip,
        peer_id,
        peer_name,
        addr,
        auth,
        plan,
        &snapshot,
        approved,
        unix_now(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use lrd_crypto::hash_password;
    use std::net::Ipv4Addr;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    fn ip() -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20))
    }

    fn ip_n(n: u32) -> IpAddr {
        IpAddr::V4(Ipv4Addr::from(n))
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
    fn rate_limiter_is_strictly_bounded() {
        let rl = RateLimiter::new();
        let now = Instant::now();
        for n in 0..5000u32 {
            rl.record_failure_at(ip_n(n), now);
            assert!(
                rl.tracked_len() <= MAX_TRACKED_ADDRESSES,
                "map grew to {}",
                rl.tracked_len()
            );
        }
        assert_eq!(rl.tracked_len(), MAX_TRACKED_ADDRESSES);
        // A source with a single recent failure is still tracked and counted.
        let recent = ip_n(9999);
        rl.record_failure_at(recent, now);
        assert_eq!(rl.remaining_attempts(recent), MAX_FAILURES - 1);
        // Unknown addresses pass.
        assert!(rl.check_at(ip_n(123_456), now).is_ok());
    }

    #[test]
    fn rate_limiter_lockout_expires_and_window_resets() {
        let rl = RateLimiter::new();
        let now = Instant::now();
        let addr = ip();
        for i in 0..MAX_FAILURES {
            rl.record_failure_at(addr, now + Duration::from_secs(i as u64));
        }
        assert!(rl.check_at(addr, now + Duration::from_secs(4)).is_err());
        let after = now + Duration::from_secs(4) + LOCKOUT + Duration::from_secs(1);
        assert!(rl.check_at(addr, after).is_ok());
        // One failure after expiry must not immediately lock again.
        rl.record_failure_at(addr, after);
        assert_eq!(rl.remaining_attempts(addr), MAX_FAILURES - 1);
        assert!(rl.check_at(addr, after).is_ok());
    }

    #[test]
    fn rate_limiter_evicts_idle_entries_but_keeps_active_lockouts() {
        let rl = RateLimiter::new();
        let now = Instant::now();
        // Fill the table with one-failure entries.
        for n in 0..MAX_TRACKED_ADDRESSES as u32 {
            rl.record_failure_at(ip_n(n + 1), now);
        }
        // Lock one early address.
        let locked = ip_n(1);
        for _ in 0..MAX_FAILURES {
            rl.record_failure_at(locked, now);
        }
        assert!(rl.check_at(locked, now).is_err());
        // Add many more one-failure sources at a later time.
        let later = now + Duration::from_secs(1);
        for n in 0..2000u32 {
            rl.record_failure_at(ip_n(100_000 + n), later);
        }
        assert!(rl.tracked_len() <= MAX_TRACKED_ADDRESSES);
        // The active lockout is still enforced.
        assert!(rl.check_at(locked, later + Duration::from_secs(1)).is_err());
    }

    #[test]
    fn rate_limiter_idle_entries_expire() {
        let rl = RateLimiter::new();
        let now = Instant::now();
        rl.record_failure_at(ip(), now);
        assert_eq!(rl.tracked_len(), 1);
        let later = now + ENTRY_IDLE_TTL + Duration::from_secs(1);
        // Recording a new failure triggers stale-entry cleanup.
        rl.record_failure_at(ip_n(2), later);
        assert_eq!(rl.tracked_len(), 1);
        assert_eq!(rl.remaining_attempts(ip()), MAX_FAILURES);
    }

    #[test]
    fn rate_limiter_concurrent_access() {
        let rl = Arc::new(RateLimiter::new());
        let mut handles = Vec::new();
        for t in 0..8u32 {
            let rl = rl.clone();
            handles.push(std::thread::spawn(move || {
                for n in 0..500u32 {
                    let a = ip_n(t * 1000 + n);
                    rl.record_failure(a);
                    let _ = rl.check(a);
                    if n % 7 == 0 {
                        rl.record_success(a);
                    }
                }
                assert!(rl.tracked_len() <= MAX_TRACKED_ADDRESSES);
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
    }

    #[test]
    fn concurrent_evaluate_respects_lockout() {
        let mut cfg = Config {
            password_hash: Some(hash_password("pw").unwrap()),
            ..Config::default()
        };
        let rl = Arc::new(RateLimiter::new());
        let addr = ip();
        let mut handles = Vec::new();
        for _ in 0..5 {
            let rl = rl.clone();
            let cfg2 = cfg.clone();
            handles.push(std::thread::spawn(move || {
                let mut cfg = cfg2;
                let _ = evaluate(
                    &mut cfg,
                    &rl,
                    "own",
                    addr,
                    &"e".repeat(64),
                    "Laptop",
                    "1.2.3.4:1",
                    &AuthRequest::Password {
                        password: "bad".into(),
                    },
                    &DenyAll,
                );
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        assert!(rl.check(addr).is_err());
        let _ = &mut cfg;
    }

    struct SlowApprover {
        calls: AtomicUsize,
        allow: bool,
    }
    impl Approver for SlowApprover {
        fn approve(&self, _req: &ApprovalRequest) -> bool {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.allow
        }
    }

    #[test]
    fn plan_does_not_prompt_and_commit_requires_approval() {
        let mut cfg = Config::default();
        let rl = RateLimiter::new();
        let peer = "d".repeat(64);
        let auth = AuthRequest::Approval;
        let (plan, snap) = plan_auth(&mut cfg, &rl, "own", ip(), &peer, "Guest", "a:1", &auth);
        assert!(matches!(plan, AuthPlan::NeedsApproval { .. }));
        // Denied before commit.
        let d = commit_auth(
            &mut cfg,
            &rl,
            ip(),
            &peer,
            "Guest",
            "a:1",
            &auth,
            plan.clone(),
            &snap,
            Some(false),
            unix_now(),
        );
        assert!(matches!(d, AuthDecision::Deny { ref code, .. } if code == "rejected"));
        assert!(cfg.is_trusted(&peer, unix_now()).is_none());
        // Approved.
        let d = commit_auth(
            &mut cfg,
            &rl,
            ip(),
            &peer,
            "Guest",
            "a:1",
            &auth,
            plan,
            &snap,
            Some(true),
            unix_now(),
        );
        assert!(matches!(d, AuthDecision::Grant { .. }));
    }

    #[test]
    fn config_change_during_pairing_prevents_stale_grant() {
        let mut cfg = Config::default();
        let rl = RateLimiter::new();
        let own = "1".repeat(64);
        let peer = "2".repeat(64);
        let code = pairing_code(&peer, &own);
        let auth = AuthRequest::Pair { code: Some(code) };
        let (plan, snap) = plan_auth(&mut cfg, &rl, &own, ip(), &peer, "P", "a:1", &auth);
        // Pairing is disabled while the user is deciding.
        cfg.allow_pairing = false;
        let d = commit_auth(
            &mut cfg,
            &rl,
            ip(),
            &peer,
            "P",
            "a:1",
            &auth,
            plan,
            &snap,
            Some(true),
            unix_now(),
        );
        assert!(matches!(d, AuthDecision::Deny { ref code, .. } if code == "pairing_disabled"));
        assert!(cfg.is_trusted(&peer, unix_now()).is_none());
    }

    #[test]
    fn password_change_during_prompt_prevents_grant() {
        let mut cfg = Config {
            password_hash: Some(hash_password("old-pass").unwrap()),
            unattended: false,
            ..Config::default()
        };
        let rl = RateLimiter::new();
        let peer = "f".repeat(64);
        let auth = AuthRequest::Password {
            password: "old-pass".into(),
        };
        let (plan, snap) = plan_auth(&mut cfg, &rl, "own", ip(), &peer, "P", "a:1", &auth);
        assert!(matches!(plan, AuthPlan::NeedsApproval { .. }));
        cfg.password_hash = Some(hash_password("new-pass").unwrap());
        let d = commit_auth(
            &mut cfg,
            &rl,
            ip(),
            &peer,
            "P",
            "a:1",
            &auth,
            plan,
            &snap,
            Some(true),
            unix_now(),
        );
        assert!(
            matches!(d, AuthDecision::Deny { ref code, .. } if code == "configuration_changed")
        );
    }

    #[test]
    fn block_during_prompt_rejects_grant_even_if_approved() {
        let mut cfg = Config::default();
        let rl = RateLimiter::new();
        let peer = "c".repeat(64);
        let auth = AuthRequest::Approval;
        let (plan, snap) = plan_auth(&mut cfg, &rl, "own", ip(), &peer, "P", "a:1", &auth);
        cfg.block(&peer, "P", unix_now());
        let d = commit_auth(
            &mut cfg,
            &rl,
            ip(),
            &peer,
            "P",
            "a:1",
            &auth,
            plan,
            &snap,
            Some(true),
            unix_now(),
        );
        assert!(matches!(d, AuthDecision::Deny { ref code, .. } if code == "blocked"));
        assert!(cfg.is_trusted(&peer, unix_now()).is_none());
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
        assert!(cfg.is_trusted(&peer, unix_now()).is_none());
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
        // Untrusted -> needs local approval, DenyAll rejects it.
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
        let _ = SlowApprover {
            calls: AtomicUsize::new(0),
            allow: true,
        };
    }
}
