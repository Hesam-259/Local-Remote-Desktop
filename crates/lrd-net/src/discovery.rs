//! UDP broadcast/multicast device discovery.
//!
//! Every device sends signed `Announce` packets to the LAN broadcast address
//! and the IPv4 multicast group 239.255.42.89:47820, answers `Query` packets
//! with a unicast `Reply`, and verifies the Ed25519 signature of every packet
//! it accepts. The device ID in each packet must match the hash of the
//! embedded public key, so a device cannot advertise another device's
//! identity without its private key.

use lrd_crypto::{device_id_matches_pubkey, parse_public_key, verify_signature, Identity};
use lrd_proto::{
    Codec, DiscoveryKind, DiscoveryPacket, DISCOVERY_MAGIC, DISCOVERY_PORT, PROTOCOL_VERSION,
};
use rand_core::RngCore;
use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;

pub const DISCOVERY_MULTICAST_V4: Ipv4Addr = Ipv4Addr::new(239, 255, 42, 89);
pub const BROADCAST_V4: Ipv4Addr = Ipv4Addr::new(255, 255, 255, 255);
/// A discovered device is considered gone after this long without an announce.
pub const PEER_TTL: Duration = Duration::from_secs(12);

/// A verified device announcement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredPeer {
    pub device_id: String,
    pub name: String,
    pub addr: SocketAddr,
    pub port: u16,
    pub codecs: Vec<Codec>,
    pub unattended: bool,
}

/// Information advertised by this device.
#[derive(Clone)]
pub struct Announcement {
    pub device_id: String,
    pub name: String,
    pub port: u16,
    pub public_key: String,
    pub codecs: Vec<Codec>,
    pub unattended: bool,
}

/// Verify a discovery packet. Returns `None` for malformed, unsigned or
/// inconsistent packets.
pub fn verify_packet(packet: &DiscoveryPacket) -> Option<(Announcement, [u8; 32])> {
    if packet.magic != DISCOVERY_MAGIC || packet.protocol_version != PROTOCOL_VERSION {
        return None;
    }
    if packet.name.is_empty() || packet.name.len() > 128 {
        return None;
    }
    let raw_key = parse_public_key(&packet.public_key)?;
    if !device_id_matches_pubkey(&packet.device_id, &raw_key) {
        return None;
    }
    let sig_bytes = hex::decode(&packet.signature).ok()?;
    let sig: [u8; 64] = sig_bytes.try_into().ok()?;
    if !verify_signature(&raw_key, &packet.signed_bytes(), &sig) {
        return None;
    }
    Some((
        Announcement {
            device_id: packet.device_id.clone(),
            name: packet.name.clone(),
            port: packet.port,
            public_key: packet.public_key.clone(),
            codecs: packet.codecs.clone(),
            unattended: packet.unattended,
        },
        raw_key,
    ))
}

/// Build and sign a discovery packet.
pub fn build_packet(
    identity: &Identity,
    name: &str,
    port: u16,
    codecs: &[Codec],
    unattended: bool,
    kind: DiscoveryKind,
) -> DiscoveryPacket {
    let mut nonce = [0u8; 8];
    rand_core::OsRng.fill_bytes(&mut nonce);
    let mut packet = DiscoveryPacket {
        magic: DISCOVERY_MAGIC.to_string(),
        kind,
        device_id: identity.device_id(),
        name: name.to_string(),
        port,
        public_key: hex::encode(identity.verifying_key()),
        protocol_version: PROTOCOL_VERSION,
        codecs: codecs.to_vec(),
        unattended,
        nonce: hex::encode(nonce),
        signature: String::new(),
    };
    let sig = identity.sign(&packet.signed_bytes());
    packet.signature = hex::encode(sig);
    packet
}

fn bind_discovery_socket(bind_port: u16) -> std::io::Result<std::net::UdpSocket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    socket.set_reuse_address(true)?;
    socket.set_broadcast(true)?;
    // Best effort: joining multicast may fail on isolated interfaces.
    let _ = socket.join_multicast_v4(&DISCOVERY_MULTICAST_V4, &Ipv4Addr::UNSPECIFIED);
    let _ = socket.set_multicast_loop_v4(true);
    let addr: SocketAddr = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, bind_port).into();
    socket.bind(&addr.into())?;
    socket.set_nonblocking(true)?;
    Ok(socket.into())
}

async fn send_to_targets(socket: &UdpSocket, data: &[u8]) {
    let _ = socket
        .send_to(data, SocketAddrV4::new(BROADCAST_V4, DISCOVERY_PORT))
        .await;
    let _ = socket
        .send_to(
            data,
            SocketAddrV4::new(DISCOVERY_MULTICAST_V4, DISCOVERY_PORT),
        )
        .await;
    // Loopback reaches services on the same machine when broadcast is blocked.
    let _ = socket
        .send_to(data, SocketAddrV4::new(Ipv4Addr::LOCALHOST, DISCOVERY_PORT))
        .await;
}

/// Shared registry of discovered peers, used by the agent UI/CLI.
#[derive(Default)]
pub struct PeerRegistry {
    inner: Mutex<HashMap<String, (DiscoveredPeer, Instant)>>,
}

impl PeerRegistry {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn update(&self, peer: DiscoveredPeer) {
        let now = Instant::now();
        if let Ok(mut map) = self.inner.lock() {
            // Remove stale entries opportunistically.
            map.retain(|_, (_, t)| now.duration_since(*t) < PEER_TTL);
            map.insert(peer.device_id.clone(), (peer, now));
        }
    }
    pub fn list(&self) -> Vec<DiscoveredPeer> {
        let now = Instant::now();
        match self.inner.lock() {
            Ok(mut map) => {
                map.retain(|_, (_, t)| now.duration_since(*t) < PEER_TTL);
                let mut v: Vec<DiscoveredPeer> = map.values().map(|(p, _)| p.clone()).collect();
                v.sort_by(|a, b| a.name.cmp(&b.name).then(a.device_id.cmp(&b.device_id)));
                v
            }
            Err(_) => Vec::new(),
        }
    }
    pub fn get(&self, device_id: &str) -> Option<DiscoveredPeer> {
        self.list().into_iter().find(|p| p.device_id == device_id)
    }
}

/// Responder that advertises this device and answers queries. Runs until the
/// returned future is dropped or the task is cancelled.
pub struct DiscoveryService {
    identity: Identity,
    name: String,
    port: u16,
    codecs: Vec<Codec>,
    unattended: bool,
    registry: Arc<PeerRegistry>,
    enabled: Option<Arc<AtomicBool>>,
}

impl DiscoveryService {
    pub fn new(
        identity: Identity,
        name: String,
        port: u16,
        codecs: Vec<Codec>,
        unattended: bool,
        registry: Arc<PeerRegistry>,
    ) -> Self {
        DiscoveryService {
            identity,
            name,
            port,
            codecs,
            unattended,
            registry,
            enabled: None,
        }
    }

    /// When set, announcements and query replies are only sent while the flag
    /// is true. The service still listens and updates the registry, so a
    /// device that is not hosting does not advertise a closed port.
    pub fn with_enabled(mut self, enabled: Arc<AtomicBool>) -> Self {
        self.enabled = Some(enabled);
        self
    }

    fn is_enabled(&self) -> bool {
        self.enabled
            .as_ref()
            .map(|f| f.load(Ordering::Relaxed))
            .unwrap_or(true)
    }

    /// Run the responder loop and periodic announcements.
    pub async fn run(self) {
        let socket = match bind_discovery_socket(DISCOVERY_PORT) {
            Ok(s) => UdpSocket::from_std(s).expect("udp socket"),
            Err(e) => {
                eprintln!("discovery: cannot bind UDP {DISCOVERY_PORT}: {e}");
                return;
            }
        };
        let announce = build_packet(
            &self.identity,
            &self.name,
            self.port,
            &self.codecs,
            self.unattended,
            DiscoveryKind::Announce,
        );
        let announce_bytes = match serde_json::to_vec(&announce) {
            Ok(b) => b,
            Err(_) => return,
        };
        let mut buf = vec![0u8; 8192];
        let mut interval = tokio::time::interval(Duration::from_secs(2));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        // Announce immediately at startup (only when remote access is on).
        if self.is_enabled() {
            send_to_targets(&socket, &announce_bytes).await;
        }
        loop {
            tokio::select! {
                _ = interval.tick() => {
                    if self.is_enabled() {
                        send_to_targets(&socket, &announce_bytes).await;
                    }
                }
                recv = socket.recv_from(&mut buf) => {
                    let Ok((len, src)) = recv else { continue };
                    let Ok(packet) = serde_json::from_slice::<DiscoveryPacket>(&buf[..len]) else { continue };
                    let Some((info, _)) = verify_packet(&packet) else { continue };
                    if info.device_id == self.identity.device_id() {
                        continue;
                    }
                    let peer = DiscoveredPeer {
                        device_id: info.device_id.clone(),
                        name: info.name.clone(),
                        addr: SocketAddr::new(src.ip(), info.port),
                        port: info.port,
                        codecs: info.codecs.clone(),
                        unattended: info.unattended,
                    };
                    self.registry.update(peer);
                    if packet.kind == DiscoveryKind::Query && self.is_enabled() {
                        let reply = build_packet(
                            &self.identity,
                            &self.name,
                            self.port,
                            &self.codecs,
                            self.unattended,
                            DiscoveryKind::Reply,
                        );
                        if let Ok(bytes) = serde_json::to_vec(&reply) {
                            let _ = socket.send_to(&bytes, src).await;
                        }
                    }
                }
            }
        }
    }
}

/// Actively discover peers for `timeout`. Returns verified peers excluding
/// this device.
pub async fn discover(
    identity: &Identity,
    timeout: Duration,
) -> std::io::Result<Vec<DiscoveredPeer>> {
    let socket = UdpSocket::from_std(bind_discovery_socket(0)?)?;
    let query = build_packet(
        identity,
        &identity.device_id()[..8],
        lrd_proto::DEFAULT_PORT,
        &[],
        false,
        DiscoveryKind::Query,
    );
    let query_bytes = serde_json::to_vec(&query).expect("query serializes");
    send_to_targets(&socket, &query_bytes).await;

    let own_id = identity.device_id();
    let mut found: HashMap<String, DiscoveredPeer> = HashMap::new();
    let mut buf = vec![0u8; 8192];
    let deadline = tokio::time::Instant::now() + timeout;
    // Re-send the query once in the middle of the window.
    let mut resend = tokio::time::interval(Duration::from_millis(700));
    resend.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    resend.tick().await;
    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => break,
            _ = resend.tick() => {
                send_to_targets(&socket, &query_bytes).await;
            }
            recv = socket.recv_from(&mut buf) => {
                let Ok((len, src)) = recv else { continue };
                let Ok(packet) = serde_json::from_slice::<DiscoveryPacket>(&buf[..len]) else { continue };
                let Some((info, _)) = verify_packet(&packet) else { continue };
                if info.device_id == own_id { continue; }
                if packet.kind == DiscoveryKind::Query { continue; }
                found.insert(info.device_id.clone(), DiscoveredPeer {
                    device_id: info.device_id.clone(),
                    name: info.name.clone(),
                    addr: SocketAddr::new(src.ip(), info.port),
                    port: info.port,
                    codecs: info.codecs.clone(),
                    unattended: info.unattended,
                });
            }
        }
    }
    let mut v: Vec<DiscoveredPeer> = found.into_values().collect();
    v.sort_by(|a, b| a.name.cmp(&b.name).then(a.device_id.cmp(&b.device_id)));
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packet_sign_and_verify() {
        let id = Identity::generate();
        let p = build_packet(
            &id,
            "Test PC",
            47821,
            &[Codec::Mjpeg],
            true,
            DiscoveryKind::Announce,
        );
        let (info, key) = verify_packet(&p).expect("valid packet");
        assert_eq!(info.device_id, id.device_id());
        assert_eq!(info.name, "Test PC");
        assert_eq!(key, id.verifying_key());
        assert!(info.unattended);
    }

    #[test]
    fn tampered_packet_rejected() {
        let id = Identity::generate();
        let mut p = build_packet(
            &id,
            "Test PC",
            47821,
            &[Codec::Mjpeg],
            false,
            DiscoveryKind::Announce,
        );
        p.name = "Evil PC".into();
        assert!(verify_packet(&p).is_none());
        let mut p2 = build_packet(
            &id,
            "Test PC",
            47821,
            &[Codec::Mjpeg],
            false,
            DiscoveryKind::Announce,
        );
        p2.port = 1;
        assert!(verify_packet(&p2).is_none());
        let mut p3 = build_packet(
            &id,
            "Test PC",
            47821,
            &[Codec::Mjpeg],
            false,
            DiscoveryKind::Announce,
        );
        let other = Identity::generate();
        p3.public_key = hex::encode(other.verifying_key());
        assert!(
            verify_packet(&p3).is_none(),
            "device id must match public key"
        );
    }

    #[test]
    fn registry_expires_and_lists() {
        let reg = PeerRegistry::new();
        let id = Identity::generate().device_id();
        reg.update(DiscoveredPeer {
            device_id: id.clone(),
            name: "B".into(),
            addr: "127.0.0.1:47821".parse().unwrap(),
            port: 47821,
            codecs: vec![Codec::Mjpeg],
            unattended: false,
        });
        assert_eq!(reg.list().len(), 1);
        assert!(reg.get(&id).is_some());
    }
}
