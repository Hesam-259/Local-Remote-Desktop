//! QUIC endpoint helpers and control-stream framing.

use lrd_crypto::{client_tls_config, server_tls_config, Identity};
use lrd_proto::{ControlMessage, MAX_CONTROL_LINE};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum NetError {
    #[error("bind error: {0}")]
    Bind(String),
    #[error("connect error: {0}")]
    Connect(String),
    #[error("TLS error: {0}")]
    Tls(String),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("connection closed: {0}")]
    Closed(String),
}

pub type Result<T> = std::result::Result<T, NetError>;

fn transport_config() -> Arc<quinn::TransportConfig> {
    let mut cfg = quinn::TransportConfig::default();
    cfg.max_idle_timeout(Some(
        quinn::IdleTimeout::try_from(Duration::from_secs(20)).expect("valid timeout"),
    ));
    cfg.keep_alive_interval(Some(Duration::from_secs(4)));
    // Bound datagram queues so congestion never causes unbounded memory use.
    cfg.datagram_receive_buffer_size(Some(8 * 1024 * 1024));
    cfg.datagram_send_buffer_size(8 * 1024 * 1024);
    // Modest stream limits: control plus bounded file-transfer streams.
    cfg.max_concurrent_bidi_streams(quinn::VarInt::from_u32(16));
    cfg.max_concurrent_uni_streams(quinn::VarInt::from_u32(8));
    Arc::new(cfg)
}

/// A QUIC endpoint bound to a local UDP socket.
pub struct Endpoint {
    pub endpoint: quinn::Endpoint,
    pub identity: Identity,
}

impl Endpoint {
    /// Create a server endpoint bound to `bind`.
    pub fn server(identity: &Identity, bind: SocketAddr) -> Result<Endpoint> {
        let tls = server_tls_config(identity).map_err(|e| NetError::Tls(e.to_string()))?;
        let quic = quinn::crypto::rustls::QuicServerConfig::try_from(tls)
            .map_err(|e| NetError::Tls(format!("QUIC server TLS config: {e}")))?;
        let mut server_config = quinn::ServerConfig::with_crypto(Arc::new(quic));
        server_config.transport_config(transport_config());
        let endpoint = quinn::Endpoint::server(server_config, bind)
            .map_err(|e| NetError::Bind(e.to_string()))?;
        Ok(Endpoint {
            endpoint,
            identity: identity.clone(),
        })
    }

    /// Create a client endpoint bound to `bind` (normally 0.0.0.0:0).
    pub fn client(identity: &Identity, bind: SocketAddr) -> Result<Endpoint> {
        let mut endpoint =
            quinn::Endpoint::client(bind).map_err(|e| NetError::Bind(e.to_string()))?;
        endpoint.set_default_client_config(client_config(identity, None)?.0);
        Ok(Endpoint {
            endpoint,
            identity: identity.clone(),
        })
    }

    pub fn local_addr(&self) -> Result<SocketAddr> {
        self.endpoint
            .local_addr()
            .map_err(|e| NetError::Bind(e.to_string()))
    }

    /// Connect to `addr`. When `expected_device_id` is set the peer
    /// certificate must match it; otherwise trust-on-first-use is used and
    /// the observed device ID is returned.
    pub async fn connect(
        &self,
        addr: SocketAddr,
        expected_device_id: Option<String>,
    ) -> Result<(quinn::Connection, String)> {
        let (cfg, observed) = client_config(&self.identity, expected_device_id)?;
        let connecting = self
            .endpoint
            .connect_with(cfg, addr, "lrd.local")
            .map_err(|e| NetError::Connect(e.to_string()))?;
        let conn = tokio::time::timeout(Duration::from_secs(10), connecting)
            .await
            .map_err(|_| NetError::Connect("connection timed out".into()))?
            .map_err(|e| NetError::Connect(e.to_string()))?;
        let peer_id = observed
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .ok_or_else(|| NetError::Tls("peer identity was not verified".into()))?;
        Ok((conn, peer_id))
    }
}

fn client_config(
    identity: &Identity,
    expected: Option<String>,
) -> Result<(quinn::ClientConfig, Arc<std::sync::Mutex<Option<String>>>)> {
    let (tls, observed) =
        client_tls_config(identity, expected).map_err(|e| NetError::Tls(e.to_string()))?;
    let quic = quinn::crypto::rustls::QuicClientConfig::try_from(tls)
        .map_err(|e| NetError::Tls(format!("QUIC client TLS config: {e}")))?;
    let mut cfg = quinn::ClientConfig::new(Arc::new(quic));
    cfg.transport_config(transport_config());
    Ok((cfg, observed))
}

/// Control stream: newline-delimited JSON messages over a bidirectional QUIC
/// stream with bounded line length.
pub struct SessionChannel {
    pub connection: quinn::Connection,
    pub send: quinn::SendStream,
    pub recv: quinn::RecvStream,
    read_buf: LineBuffer,
}

impl SessionChannel {
    /// Accept or open the control stream.
    pub async fn open(connection: quinn::Connection) -> Result<SessionChannel> {
        let (send, recv) = connection
            .open_bi()
            .await
            .map_err(|e| NetError::Closed(e.to_string()))?;
        Ok(SessionChannel {
            connection,
            send,
            recv,
            read_buf: LineBuffer::new(),
        })
    }

    pub async fn accept(connection: quinn::Connection) -> Result<SessionChannel> {
        let (send, recv) = connection
            .accept_bi()
            .await
            .map_err(|e| NetError::Closed(e.to_string()))?;
        Ok(SessionChannel {
            connection,
            send,
            recv,
            read_buf: LineBuffer::new(),
        })
    }

    pub async fn send(&mut self, msg: &ControlMessage) -> Result<()> {
        let bytes = msg
            .encode()
            .map_err(|e| NetError::Protocol(format!("encode: {e}")))?;
        self.send
            .write_all(&bytes)
            .await
            .map_err(|e| NetError::Closed(e.to_string()))
    }

    /// Read the next control message. Returns `Ok(None)` on clean end of
    /// stream.
    pub async fn recv(&mut self) -> Result<Option<ControlMessage>> {
        loop {
            match self.read_buf.next_line() {
                Ok(Some(line)) => {
                    let msg = ControlMessage::decode(&line)
                        .map_err(|e| NetError::Protocol(format!("decode: {e}")))?;
                    return Ok(Some(msg));
                }
                Ok(None) => {}
                Err(e) => return Err(NetError::Protocol(e.into())),
            }
            let mut chunk = [0u8; 4096];
            match self.recv.read(&mut chunk).await {
                Ok(Some(n)) => self.read_buf.push(&chunk[..n]),
                Ok(None) => {
                    if !self.read_buf.only_whitespace() {
                        return Err(NetError::Protocol("truncated control message".into()));
                    }
                    return Ok(None);
                }
                Err(e) => return Err(NetError::Closed(e.to_string())),
            }
        }
    }

    /// Send a datagram. Returns false when the datagram was dropped (for
    /// example because the send buffer is full or the peer is unreachable).
    pub async fn send_datagram(&self, data: &[u8]) -> bool {
        self.connection
            .send_datagram_wait(data.to_vec().into())
            .await
            .is_ok()
    }

    pub async fn recv_datagram(&self) -> Result<Vec<u8>> {
        let bytes = self
            .connection
            .read_datagram()
            .await
            .map_err(|e| NetError::Closed(e.to_string()))?;
        Ok(bytes.to_vec())
    }
}

/// Bounded newline-delimited frame buffer.
///
/// The size limit is enforced BEFORE a decoded line is accepted, including
/// when the newline arrives in the same read that crosses the limit.
pub struct LineBuffer {
    buf: Vec<u8>,
    max_line: usize,
}

impl Default for LineBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl LineBuffer {
    pub fn new() -> Self {
        LineBuffer {
            buf: Vec::new(),
            max_line: MAX_CONTROL_LINE,
        }
    }

    pub fn with_limit(max_line: usize) -> Self {
        LineBuffer {
            buf: Vec::new(),
            max_line,
        }
    }

    pub fn push(&mut self, data: &[u8]) {
        self.buf.extend_from_slice(data);
    }

    /// Length of not-yet-returned buffered bytes.
    pub fn pending(&self) -> usize {
        self.buf.len()
    }

    /// True when the buffered data has no non-whitespace bytes (used to tell
    /// a clean end of stream from a truncated message).
    pub fn only_whitespace(&self) -> bool {
        self.buf.iter().all(|b| b.is_ascii_whitespace())
    }

    /// True when an unterminated line has already exceeded the limit.
    pub fn overflowed(&self) -> bool {
        match self.buf.iter().position(|&b| b == b'\n') {
            Some(pos) => pos > self.max_line,
            None => self.buf.len() > self.max_line,
        }
    }

    /// Take the next complete non-empty line. The returned line does not
    /// include the newline. Returns `Err` when the line (including its
    /// newline) exceeds the limit.
    pub fn next_line(&mut self) -> std::result::Result<Option<Vec<u8>>, &'static str> {
        loop {
            let Some(pos) = self.buf.iter().position(|&b| b == b'\n') else {
                if self.buf.len() > self.max_line {
                    return Err("control message too large");
                }
                return Ok(None);
            };
            if pos > self.max_line {
                return Err("control message too large");
            }
            let line: Vec<u8> = self.buf.drain(..=pos).collect();
            let line = &line[..line.len() - 1];
            if line.is_empty() {
                continue;
            }
            return Ok(Some(line.to_vec()));
        }
    }
}

/// Reads newline-delimited control messages from a receive stream.
pub struct LineReader {
    pub recv: quinn::RecvStream,
    lines: LineBuffer,
}

impl LineReader {
    pub fn new(recv: quinn::RecvStream) -> Self {
        LineReader {
            recv,
            lines: LineBuffer::new(),
        }
    }

    /// Read the next control message; `Ok(None)` on clean end of stream.
    pub async fn next_msg(&mut self) -> Result<Option<ControlMessage>> {
        loop {
            match self.lines.next_line() {
                Ok(Some(line)) => {
                    let msg = ControlMessage::decode(&line)
                        .map_err(|e| NetError::Protocol(format!("decode: {e}")))?;
                    return Ok(Some(msg));
                }
                Ok(None) => {}
                Err(e) => return Err(NetError::Protocol(e.into())),
            }
            let mut chunk = [0u8; 4096];
            match self.recv.read(&mut chunk).await {
                Ok(Some(n)) => self.lines.push(&chunk[..n]),
                Ok(None) => {
                    if !self.lines.only_whitespace() {
                        return Err(NetError::Protocol("truncated control message".into()));
                    }
                    return Ok(None);
                }
                Err(e) => return Err(NetError::Closed(e.to_string())),
            }
        }
    }
}

/// Send one control message on a send stream.
pub async fn send_msg(send: &mut quinn::SendStream, msg: &ControlMessage) -> Result<()> {
    let bytes = msg
        .encode()
        .map_err(|e| NetError::Protocol(format!("encode: {e}")))?;
    send.write_all(&bytes)
        .await
        .map_err(|e| NetError::Closed(e.to_string()))
}

/// Extract the TLS-authenticated device ID from a QUIC connection.
pub fn peer_device_id(conn: &quinn::Connection) -> Option<String> {
    let identity = conn.peer_identity()?;
    let certs = identity
        .downcast::<Vec<rustls::pki_types::CertificateDer<'static>>>()
        .ok()?;
    let first = certs.first()?;
    lrd_crypto::device_id_from_cert(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_buffer_enforces_limit_before_returning_a_line() {
        let mut b = LineBuffer::with_limit(8);
        // Multiple messages in one read.
        b.push(b"a\nb\n");
        assert_eq!(b.next_line().unwrap().as_deref(), Some(&b"a"[..]));
        assert_eq!(b.next_line().unwrap().as_deref(), Some(&b"b"[..]));
        assert_eq!(b.next_line().unwrap(), None);
        // Partial message across reads.
        b.push(b"abc");
        assert_eq!(b.next_line().unwrap(), None);
        b.push(b"def\n");
        assert_eq!(b.next_line().unwrap().as_deref(), Some(&b"abcdef"[..]));
        // A newline arriving in the same read that crosses the limit must not
        // bypass the limit.
        b.push(b"123456789\n");
        assert!(b.next_line().is_err());
        // No newline at all beyond the limit.
        let mut c = LineBuffer::with_limit(4);
        c.push(b"12345");
        assert!(c.next_line().is_err());
        assert!(c.overflowed());
        // Limit is inclusive for the line content, exclusive of newline.
        let mut d = LineBuffer::with_limit(4);
        d.push(b"1234\n");
        assert_eq!(d.next_line().unwrap().as_deref(), Some(&b"1234"[..]));
        // Empty lines are skipped; whitespace-only tail is detectable.
        let mut e = LineBuffer::new();
        e.push(b"\n\n  ");
        assert_eq!(e.next_line().unwrap(), None);
        assert!(e.only_whitespace());
    }

    #[test]
    fn line_buffer_rejects_invalid_json_and_utf8_via_decode() {
        let mut b = LineBuffer::new();
        b.push(b"\xff\xfe\n");
        let line = b.next_line().unwrap().unwrap();
        assert!(ControlMessage::decode(&line).is_err());
        let mut b = LineBuffer::new();
        b.push(b"{\"type\":\"hello\"}\n");
        let line = b.next_line().unwrap().unwrap();
        assert!(ControlMessage::decode(&line).is_err());
    }
}
