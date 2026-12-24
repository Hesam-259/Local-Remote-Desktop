//! Bounded reconnection policy for controller sessions.
//!
//! Retries are only made for transport failures (connection refused, network
//! interruption, host restart, closed stream). Authentication failures and
//! user-requested disconnects are never retried.

use crate::client::ClientError;
use std::time::Duration;

/// Default policy: up to 5 attempts, 1 s, 2 s, 4 s, 8 s, 16 s.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReconnectPolicy {
    pub max_attempts: u32,
    pub initial_delay: Duration,
    pub max_delay: Duration,
}

impl Default for ReconnectPolicy {
    fn default() -> Self {
        ReconnectPolicy {
            max_attempts: 5,
            initial_delay: Duration::from_secs(1),
            max_delay: Duration::from_secs(16),
        }
    }
}

impl ReconnectPolicy {
    pub fn new(max_attempts: u32) -> Self {
        ReconnectPolicy {
            max_attempts,
            ..ReconnectPolicy::default()
        }
    }

    /// Delay before attempt `attempt` (1-based). Returns `None` when no
    /// further attempts are allowed.
    pub fn delay_for(&self, attempt: u32) -> Option<Duration> {
        if attempt == 0 || attempt > self.max_attempts {
            return None;
        }
        let shift = (attempt - 1).min(16);
        let raw = self
            .initial_delay
            .checked_mul(1u32 << shift)
            .unwrap_or(self.max_delay);
        Some(raw.min(self.max_delay))
    }

    /// True when the error is a transport failure that is worth retrying.
    /// Authentication and file-transfer errors are not retried.
    pub fn should_retry_error(&self, err: &ClientError) -> bool {
        matches!(
            err,
            ClientError::Connect(_)
                | ClientError::Closed(_)
                | ClientError::Io(_)
                | ClientError::Protocol(_)
        ) && self.max_attempts > 0
    }

    /// True when a session that ended without `SessionEnded` should be
    /// reconnected (network loss, host restart, idle timeout).
    pub fn should_retry_disconnect(&self, deliberate: bool) -> bool {
        !deliberate && self.max_attempts > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_is_bounded_and_exponential() {
        let p = ReconnectPolicy::default();
        assert_eq!(p.delay_for(0), None);
        assert_eq!(p.delay_for(1), Some(Duration::from_secs(1)));
        assert_eq!(p.delay_for(2), Some(Duration::from_secs(2)));
        assert_eq!(p.delay_for(3), Some(Duration::from_secs(4)));
        assert_eq!(p.delay_for(4), Some(Duration::from_secs(8)));
        assert_eq!(p.delay_for(5), Some(Duration::from_secs(16)));
        assert_eq!(p.delay_for(6), None);
        assert_eq!(p.delay_for(u32::MAX), None);
        let capped = ReconnectPolicy {
            max_attempts: 10,
            initial_delay: Duration::from_secs(3),
            max_delay: Duration::from_secs(10),
        };
        assert_eq!(capped.delay_for(3), Some(Duration::from_secs(10)));
        assert_eq!(capped.delay_for(10), Some(Duration::from_secs(10)));
        let none = ReconnectPolicy::new(0);
        assert!(!none.should_retry_disconnect(false));
        assert_eq!(none.delay_for(1), None);
    }

    #[test]
    fn auth_errors_are_not_retried() {
        let p = ReconnectPolicy::default();
        assert!(!p.should_retry_error(&ClientError::Auth("rejected".into())));
        assert!(!p.should_retry_error(&ClientError::FileTransfer("x".into())));
        assert!(!p.should_retry_error(&ClientError::Codec("x".into())));
        assert!(p.should_retry_error(&ClientError::Connect("refused".into())));
        assert!(p.should_retry_error(&ClientError::Closed("lost".into())));
        assert!(p.should_retry_disconnect(false));
        assert!(!p.should_retry_disconnect(true));
    }
}
