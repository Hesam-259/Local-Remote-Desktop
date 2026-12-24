//! Core of Local Remote Desktop: configuration, authentication policy,
//! host and controller session engines, file transfer helpers and
//! localization.

pub mod auth;
pub mod client;
pub mod config;
pub mod files;
pub mod host;
pub mod i18n;
pub mod log;
pub mod reconnect;
pub mod secrets;
pub mod textmap;

pub use auth::{evaluate, ApprovalRequest, Approver, AuthDecision, RateLimiter};
pub use client::{connect, ClientError, ClientEvent, ClientSession, ConnectParams};
pub use config::{Config, Paths};
pub use host::{run_host, BackendChoice, HostOptions};
