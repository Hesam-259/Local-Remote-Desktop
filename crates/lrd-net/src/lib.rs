//! LAN discovery and QUIC transport for LRD.
//!
//! Transport: QUIC (RFC 9000) with TLS 1.3 mutual authentication via `quinn`
//! and `rustls`. QUIC provides encryption, reliability for streams, datagram
//! support for real-time media, congestion control and connection migration
//! without any custom transport protocol.

pub mod discovery;
pub mod transport;

pub use discovery::{
    verify_packet, Announcement, DiscoveredPeer, DiscoveryService, DISCOVERY_MULTICAST_V4,
};
pub use transport::{peer_device_id, Endpoint, LineReader, SessionChannel};
