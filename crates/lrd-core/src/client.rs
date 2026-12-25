//! Controller (client) side: connect, handshake, receive frames and messages.

use lrd_codec::{decode, CodecError};
use lrd_crypto::Identity;
use lrd_net::transport::{send_msg, LineBuffer};
use lrd_net::{Endpoint, SessionChannel};
use lrd_proto::{
    AuthRequest, Codec, ControlMessage, InputEvent, PeerInfo, Permissions, QualityUpdate, RawFrame,
    Reassembler, RemoteFileEntry, SessionRequest, VideoChunkHeader, ALPN, DEFAULT_PORT,
    FILE_PREAMBLE_LEN, MAX_CHAT_BYTES, MAX_RESOLUTION, MIN_RESOLUTION, PROTOCOL_VERSION,
};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use thiserror::Error;
use tokio::io::AsyncReadExt;

#[derive(Debug, Error)]
pub enum ClientError {
    #[error("connection failed: {0}")]
    Connect(String),
    #[error("authentication failed: {0}")]
    Auth(String),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("codec error: {0}")]
    Codec(String),
    #[error("connection closed: {0}")]
    Closed(String),
    #[error("file transfer failed: {0}")]
    FileTransfer(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

impl From<lrd_net::transport::NetError> for ClientError {
    fn from(e: lrd_net::transport::NetError) -> Self {
        ClientError::Connect(e.to_string())
    }
}

pub struct ConnectParams<'a> {
    pub identity: &'a Identity,
    pub name: &'a str,
    pub addr: SocketAddr,
    /// Expected peer device ID when known (from discovery or trust store).
    pub expected_device_id: Option<String>,
    pub auth: AuthRequest,
    pub permissions: Permissions,
    pub max_fps: u32,
    pub max_bitrate_kbps: u32,
    pub codecs: Vec<Codec>,
    pub monitor: Option<u32>,
}

/// A decoded video frame received from the host.
pub struct DecodedFrame {
    pub header: VideoChunkHeader,
    pub image: RawFrame,
    pub network_age_us: u64,
    pub decode_ms: f32,
    /// Size of the encoded JPEG payload in bytes.
    pub encoded_len: usize,
    /// Raw encoded payload. Only populated when `ClientSession::keep_encoded` is
    /// set (used for session recording).
    pub encoded: Option<Vec<u8>>,
}

/// Events produced by a connected controller session.
pub enum ClientEvent {
    Frame(DecodedFrame),
    Message(ControlMessage),
}

/// An established controller session.
pub struct ClientSession {
    pub connection: quinn::Connection,
    pub send: quinn::SendStream,
    recv: quinn::RecvStream,
    read_buf: LineBuffer,
    pub server: PeerInfo,
    pub server_hello_monitors: Vec<lrd_proto::MonitorInfo>,
    pub session_id: String,
    pub codec: Codec,
    pub monitor: lrd_proto::MonitorInfo,
    pub permissions: Permissions,
    pub paired: bool,
    pub frame_width: u32,
    pub frame_height: u32,
    reassembler: Reassembler,
    pub frames_received: u64,
    pub frames_dropped: u64,
    pub frame_errors: u64,
    pub last_frame: Option<Instant>,
    /// Keep the encoded payload of each frame in [`DecodedFrame::encoded`].
    pub keep_encoded: bool,
    // endpoint must stay alive as long as the connection is used
    _endpoint: Endpoint,
    pub endpoint_handle: quinn::Endpoint,
}

impl ClientSession {
    /// Send a control message to the host.
    pub async fn send(&mut self, msg: &ControlMessage) -> Result<(), ClientError> {
        send_msg(&mut self.send, msg)
            .await
            .map_err(|e| ClientError::Closed(e.to_string()))
    }

    pub async fn send_input(&mut self, event: InputEvent) -> Result<(), ClientError> {
        self.send(&ControlMessage::Input { event }).await
    }

    pub async fn set_quality(&mut self, q: QualityUpdate) -> Result<(), ClientError> {
        self.send(&ControlMessage::SetQuality { quality: q }).await
    }

    /// Round-trip time estimate from the QUIC connection, in milliseconds.
    pub fn rtt_ms(&self) -> f64 {
        self.connection.rtt().as_secs_f64() * 1000.0
    }

    /// Wait for the next event (frame or control message). Returns `None` on
    /// clean close.
    pub async fn next_event(&mut self) -> Result<Option<ClientEvent>, ClientError> {
        loop {
            match self.read_buf.next_line() {
                Ok(Some(line)) => {
                    let msg = ControlMessage::decode(&line)
                        .map_err(|e| ClientError::Protocol(format!("decode: {e}")))?;
                    return Ok(Some(ClientEvent::Message(msg)));
                }
                Ok(None) => {}
                Err(e) => return Err(ClientError::Protocol(e.into())),
            }
            let mut buf = [0u8; 65536];
            tokio::select! {
                dgram = self.connection.read_datagram() => {
                    match dgram {
                        Ok(bytes) => {
                            if let Some(assembled) = self.reassembler.push(&bytes) {
                                let age = lrd_proto::now_us().saturating_sub(assembled.header.timestamp_us);
                                let encoded_len = assembled.payload.len();
                                let decode_start = Instant::now();
                                match decode(assembled.header.codec, &assembled.payload) {
                                    Ok(image) => {
                                        let decode_ms = decode_start.elapsed().as_secs_f32() * 1000.0;
                                        self.frames_received += 1;
                                        self.last_frame = Some(Instant::now());
                                        if image.width > 0 && image.height > 0 {
                                            self.frame_width = image.width;
                                            self.frame_height = image.height;
                                        }
                                        let header = assembled.header;
                                        return Ok(Some(ClientEvent::Frame(DecodedFrame {
                                            header,
                                            image,
                                            network_age_us: age,
                                            decode_ms,
                                            encoded_len,
                                            encoded: if self.keep_encoded { Some(assembled.payload) } else { None },
                                        })));
                                    }
                                    Err(e) => {
                                        self.frame_errors += 1;
                                        if std::env::var("LRD_VERBOSE").is_ok() {
                                            eprintln!("client: decode error: {e}");
                                        }
                                        let _ = CodecError::Decode(e.to_string());
                                        continue;
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            return Err(ClientError::Closed(format!("datagram stream closed: {e}")));
                        }
                    }
                }
                r = self.recv.read(&mut buf) => {
                    match r {
                        Ok(Some(n)) => {
                            self.read_buf.push(&buf[..n]);
                        }
                        Ok(None) => {
                            if !self.read_buf.only_whitespace() {
                                return Err(ClientError::Protocol("truncated control message".into()));
                            }
                            return Ok(None);
                        }
                        Err(e) => return Err(ClientError::Closed(e.to_string())),
                    }
                }
            }
        }
    }

    /// Number of frames dropped because they were incomplete when newer
    /// frames arrived.
    pub fn dropped_frames(&self) -> u64 {
        self.reassembler.frames_dropped + self.frame_errors
    }

    /// Ask the host for its current clipboard text and wait for the answer.
    pub async fn get_clipboard(&mut self) -> Result<Option<String>, ClientError> {
        self.send(&ControlMessage::ClipboardGet).await?;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let ev = tokio::time::timeout_at(deadline, self.next_event())
                .await
                .map_err(|_| ClientError::Protocol("clipboard request timed out".into()))??;
            match ev {
                Some(ClientEvent::Message(ControlMessage::ClipboardData { text })) => {
                    return Ok(text)
                }
                Some(ClientEvent::Message(ControlMessage::Error { code, message })) => {
                    return Err(ClientError::Protocol(format!("{code}: {message}")));
                }
                Some(_) => continue,
                None => return Err(ClientError::Closed("connection closed".into())),
            }
        }
    }

    /// Set the host clipboard.
    pub async fn set_clipboard(&mut self, text: &str) -> Result<(), ClientError> {
        self.send(&ControlMessage::ClipboardSet {
            text: text.to_string(),
        })
        .await
    }

    /// Send a chat message.
    pub async fn send_chat(&mut self, text: &str) -> Result<(), ClientError> {
        if text.is_empty() || text.len() > MAX_CHAT_BYTES {
            return Err(ClientError::Protocol(format!(
                "chat message must be 1..={MAX_CHAT_BYTES} bytes"
            )));
        }
        self.send(&ControlMessage::Chat {
            text: text.to_string(),
        })
        .await
    }

    /// Request a remote workstation lock.
    pub async fn lock_remote(&mut self) -> Result<(), ClientError> {
        self.send(&ControlMessage::LockRemote).await
    }

    pub async fn select_monitor(&mut self, id: u32) -> Result<(), ClientError> {
        self.send(&ControlMessage::SelectMonitor { id }).await
    }

    /// Release every remotely held key and mouse button.
    pub async fn send_release_input(&mut self) -> Result<(), ClientError> {
        self.send(&ControlMessage::ReleaseInput).await
    }

    /// Request a remote display resolution change.
    pub async fn send_set_resolution(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<(), ClientError> {
        if !(MIN_RESOLUTION..=MAX_RESOLUTION).contains(&width)
            || !(MIN_RESOLUTION..=MAX_RESOLUTION).contains(&height)
        {
            return Err(ClientError::Protocol(format!(
                "resolution must be between {MIN_RESOLUTION} and {MAX_RESOLUTION}"
            )));
        }
        self.send(&ControlMessage::SetResolution { width, height })
            .await
    }

    /// Cancel an in-progress file transfer.
    pub async fn cancel_file_transfer(&mut self, transfer_id: u64) -> Result<(), ClientError> {
        self.send(&ControlMessage::FileCancel { transfer_id }).await
    }

    /// End the session gracefully.
    pub async fn end_session(&mut self, reason: Option<String>) -> Result<(), ClientError> {
        let _ = self.send(&ControlMessage::EndSession { reason }).await;
        tokio::time::sleep(Duration::from_millis(80)).await;
        self.connection.close(0u32.into(), b"end");
        Ok(())
    }
}

/// Connect, authenticate and start a session. Runs the full handshake.
pub async fn connect(params: ConnectParams<'_>) -> Result<ClientSession, ClientError> {
    let bind: SocketAddr = if params.addr.is_ipv6() {
        "[::]:0".parse().expect("valid v6 bind")
    } else {
        "0.0.0.0:0".parse().expect("valid v4 bind")
    };
    let endpoint = Endpoint::client(params.identity, bind)?;
    let (conn, peer_id) = tokio::time::timeout(
        Duration::from_secs(10),
        endpoint.connect(params.addr, params.expected_device_id.clone()),
    )
    .await
    .map_err(|_| ClientError::Connect("connection timed out".into()))?
    .map_err(|e| ClientError::Connect(e.to_string()))?;

    if let Some(expected) = &params.expected_device_id {
        if expected != &peer_id {
            conn.close(1u32.into(), b"identity");
            return Err(ClientError::Connect(format!(
                "peer identity {peer_id} does not match expected {expected}"
            )));
        }
    }

    let channel = SessionChannel::open(conn.clone()).await?;
    let SessionChannel { send, mut recv, .. } = channel;
    let mut read_buf = LineBuffer::new();

    // We need to send Hello before reading responses; split send and recv.
    let mut send = send;
    send_msg(
        &mut send,
        &ControlMessage::Hello {
            peer: PeerInfo {
                device_id: params.identity.device_id(),
                name: params.name.to_string(),
                app_version: env!("CARGO_PKG_VERSION").to_string(),
                protocol_version: PROTOCOL_VERSION,
            },
            request: SessionRequest {
                permissions: params.permissions,
                monitor: params.monitor,
                codecs: params.codecs,
                max_fps: params.max_fps,
                max_bitrate_kbps: params.max_bitrate_kbps,
                monitor_resolution: None,
            },
            auth: params.auth,
        },
    )
    .await?;

    async fn read_msg(
        recv: &mut quinn::RecvStream,
        buf: &mut LineBuffer,
    ) -> Result<Option<ControlMessage>, ClientError> {
        loop {
            match buf.next_line() {
                Ok(Some(line)) => {
                    return ControlMessage::decode(&line)
                        .map(Some)
                        .map_err(|e| ClientError::Protocol(format!("decode: {e}")));
                }
                Ok(None) => {}
                Err(e) => return Err(ClientError::Protocol(e.into())),
            }
            let mut chunk = [0u8; 4096];
            match recv.read(&mut chunk).await {
                Ok(Some(n)) => buf.push(&chunk[..n]),
                Ok(None) => {
                    if !buf.only_whitespace() {
                        return Err(ClientError::Protocol("truncated control message".into()));
                    }
                    return Ok(None);
                }
                Err(e) => return Err(ClientError::Closed(e.to_string())),
            }
        }
    }

    // ServerHello
    let server_hello =
        tokio::time::timeout(Duration::from_secs(10), read_msg(&mut recv, &mut read_buf))
            .await
            .map_err(|_| ClientError::Protocol("server hello timed out".into()))??
            .ok_or_else(|| ClientError::Closed("server closed the connection".into()))?;
    let (server, monitors) = match server_hello {
        ControlMessage::ServerHello { peer, monitors, .. } => (peer, monitors),
        ControlMessage::Error { code, message } => {
            return Err(ClientError::Connect(format!("{code}: {message}")));
        }
        other => {
            return Err(ClientError::Protocol(format!(
                "unexpected message: {other:?}"
            )))
        }
    };
    if server.device_id != peer_id {
        return Err(ClientError::Protocol("server identity mismatch".into()));
    }

    // AuthResult (the host may prompt its user, so allow a longer timeout).
    let auth_msg =
        tokio::time::timeout(Duration::from_secs(120), read_msg(&mut recv, &mut read_buf))
            .await
            .map_err(|_| {
                ClientError::Auth(
                    "the remote device did not answer the authentication request in time".into(),
                )
            })??
            .ok_or_else(|| ClientError::Auth("the remote device closed the connection".into()))?;
    let (permissions, paired) = match auth_msg {
        ControlMessage::AuthResult {
            ok: true,
            permissions,
            paired,
            ..
        } => (permissions, paired),
        ControlMessage::AuthResult {
            ok: false, reason, ..
        } => {
            return Err(ClientError::Auth(
                reason.unwrap_or_else(|| "rejected".into()),
            ));
        }
        ControlMessage::Error { code, message } => {
            return Err(ClientError::Auth(format!("{code}: {message}")));
        }
        other => {
            return Err(ClientError::Protocol(format!(
                "unexpected message: {other:?}"
            )))
        }
    };

    // SessionStarted
    let started = read_msg(&mut recv, &mut read_buf)
        .await?
        .ok_or_else(|| ClientError::Closed("connection closed before session start".into()))?;
    let (session_id, codec, monitor, frame_width, frame_height) = match started {
        ControlMessage::SessionStarted {
            session_id,
            codec,
            monitor,
            width,
            height,
        } => (session_id, codec, monitor, width, height),
        ControlMessage::Error { code, message } => {
            return Err(ClientError::Connect(format!("{code}: {message}")));
        }
        other => {
            return Err(ClientError::Protocol(format!(
                "unexpected message: {other:?}"
            )))
        }
    };

    let endpoint_handle = endpoint.endpoint.clone();
    Ok(ClientSession {
        connection: conn,
        send,
        recv,
        read_buf,
        server,
        server_hello_monitors: monitors,
        session_id,
        codec,
        monitor,
        permissions,
        paired,
        frame_width,
        frame_height,
        reassembler: Reassembler::new(),
        frames_received: 0,
        frames_dropped: 0,
        frame_errors: 0,
        last_frame: None,
        keep_encoded: false,
        _endpoint: endpoint,
        endpoint_handle,
    })
}

/// Upload one local file on a unidirectional stream after the host accepted
/// the offer. Writes the 16-byte transfer preamble, then the content with
/// cancellation checks and progress reporting, and waits for the stream to be
/// acknowledged by the peer.
pub async fn upload_file_stream(
    connection: quinn::Connection,
    path: PathBuf,
    transfer_id: u64,
    size: u64,
    cancel: Arc<AtomicBool>,
    mut progress: impl FnMut(u64, u64) + Send,
) -> Result<(), ClientError> {
    let mut uni = tokio::time::timeout(Duration::from_secs(15), connection.open_uni())
        .await
        .map_err(|_| ClientError::FileTransfer("timed out opening the file stream".into()))?
        .map_err(|e| ClientError::FileTransfer(e.to_string()))?;
    let preamble = lrd_proto::encode_file_preamble(transfer_id);
    uni.write_all(&preamble)
        .await
        .map_err(|e| ClientError::FileTransfer(e.to_string()))?;
    let mut file = tokio::fs::File::open(&path).await?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut written = 0u64;
    progress(0, size);
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = uni.reset(2u32.into());
            return Err(ClientError::FileTransfer("transfer cancelled".into()));
        }
        let n = file.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        written = written.saturating_add(n as u64);
        if written > size {
            let _ = uni.reset(1u32.into());
            return Err(ClientError::FileTransfer(
                "the file changed size during upload".into(),
            ));
        }
        uni.write_all(&buf[..n])
            .await
            .map_err(|e| ClientError::FileTransfer(e.to_string()))?;
        progress(written, size);
    }
    if written != size {
        let _ = uni.reset(1u32.into());
        return Err(ClientError::FileTransfer(
            "the file changed size during upload".into(),
        ));
    }
    uni.finish()
        .map_err(|e| ClientError::FileTransfer(e.to_string()))?;
    // Wait until the peer has received all stream data.
    let stopped = tokio::time::timeout(Duration::from_secs(30), uni.stopped())
        .await
        .map_err(|_| ClientError::FileTransfer("upload stream was not acknowledged".into()))?;
    match stopped {
        Ok(None) => Ok(()),
        Ok(Some(code)) => Err(ClientError::FileTransfer(format!(
            "host reset the transfer stream (code {code})"
        ))),
        Err(e) => Err(ClientError::FileTransfer(e.to_string())),
    }
}

/// Download one file stream from the host after FileGetOffer. Reads the
/// preamble, verifies the transfer ID, receives into `dest_dir` with a safe
/// temporary file and verifies the SHA-256 before finalizing.
#[allow(clippy::too_many_arguments)]
pub async fn download_file_stream(
    connection: quinn::Connection,
    dest_dir: PathBuf,
    transfer_id: u64,
    name: String,
    size: u64,
    sha256: String,
    cancel: Arc<AtomicBool>,
    mut progress: impl FnMut(u64, u64) + Send,
) -> Result<PathBuf, ClientError> {
    let mut uni = tokio::time::timeout(Duration::from_secs(15), connection.accept_uni())
        .await
        .map_err(|_| ClientError::FileTransfer("timed out waiting for the file stream".into()))?
        .map_err(|e| ClientError::FileTransfer(e.to_string()))?;
    let mut preamble = [0u8; FILE_PREAMBLE_LEN];
    tokio::time::timeout(Duration::from_secs(15), uni.read_exact(&mut preamble))
        .await
        .map_err(|_| ClientError::FileTransfer("timed out reading the transfer preamble".into()))?
        .map_err(|e| ClientError::FileTransfer(format!("missing transfer preamble: {e}")))?;
    if lrd_proto::decode_file_preamble(&preamble) != Some(transfer_id) {
        let _ = uni.stop(3u32.into());
        return Err(ClientError::FileTransfer(
            "file stream does not match the requested transfer".into(),
        ));
    }
    let mut receiver = crate::files::FileReceiver::new(&dest_dir, &name, size)
        .map_err(|e| ClientError::FileTransfer(e.to_string()))?;
    progress(0, size);
    let mut buf = vec![0u8; 64 * 1024];
    let mut idle = tokio::time::Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = uni.stop(2u32.into());
            return Err(ClientError::FileTransfer("transfer cancelled".into()));
        }
        if receiver.written >= receiver.size {
            break;
        }
        if idle.elapsed() > Duration::from_secs(30) {
            let _ = uni.stop(1u32.into());
            return Err(ClientError::FileTransfer("download timed out".into()));
        }
        let remaining = receiver.size - receiver.written;
        let want = buf.len().min(remaining as usize);
        let read = tokio::time::timeout(Duration::from_secs(30), uni.read(&mut buf[..want])).await;
        match read {
            Ok(Ok(Some(n))) if n > 0 => {
                idle = tokio::time::Instant::now();
                receiver
                    .write_chunk(&buf[..n])
                    .map_err(|e| ClientError::FileTransfer(e.to_string()))?;
                progress(receiver.written, receiver.size);
            }
            Ok(Ok(_)) => break,
            Ok(Err(e)) => return Err(ClientError::FileTransfer(e.to_string())),
            Err(_) => {
                let _ = uni.stop(1u32.into());
                return Err(ClientError::FileTransfer("download timed out".into()));
            }
        }
    }
    // Ensure the sender finished and did not append extra bytes.
    let mut extra = [0u8; 1];
    let trailing = tokio::time::timeout(Duration::from_secs(10), uni.read(&mut extra)).await;
    match trailing {
        Ok(Ok(Some(_))) => {
            let _ = uni.stop(4u32.into());
            return Err(ClientError::FileTransfer(
                "host sent more data than offered".into(),
            ));
        }
        Ok(Ok(None)) => {}
        Ok(Err(e)) => return Err(ClientError::FileTransfer(e.to_string())),
        Err(_) => {
            let _ = uni.stop(1u32.into());
            return Err(ClientError::FileTransfer("download timed out".into()));
        }
    }
    receiver
        .finish(&sha256)
        .map_err(|e| ClientError::FileTransfer(e.to_string()))
}

/// Send a local file to the host. Returns the destination file name chosen by
/// the host, reported in the final message.
pub async fn send_file(session: &mut ClientSession, path: &Path) -> Result<String, ClientError> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| ClientError::FileTransfer("invalid local file name".into()))?
        .to_string();
    let (size, sha256) =
        crate::files::sha256_file(path).map_err(|e| ClientError::FileTransfer(e.to_string()))?;
    let transfer_id = lrd_proto::now_us();
    session
        .send(&ControlMessage::FileOffer {
            transfer_id,
            name: name.clone(),
            size,
            offset: 0,
            sha256,
        })
        .await?;

    // Wait for accept/reject.
    let accepted = loop {
        let ev = tokio::time::timeout(Duration::from_secs(30), session.next_event())
            .await
            .map_err(|_| {
                ClientError::FileTransfer("host did not answer the file offer".into())
            })??;
        match ev {
            Some(ClientEvent::Message(ControlMessage::FileAccept {
                transfer_id: id,
                offset,
            })) if id == transfer_id => {
                break offset;
            }
            Some(ClientEvent::Message(ControlMessage::FileReject {
                transfer_id: id,
                reason,
            })) if id == transfer_id => {
                return Err(ClientError::FileTransfer(reason));
            }
            Some(ClientEvent::Message(ControlMessage::Error { code, message })) => {
                return Err(ClientError::FileTransfer(format!("{code}: {message}")));
            }
            Some(_) => continue,
            None => return Err(ClientError::Closed("connection closed".into())),
        }
    };
    if accepted != 0 {
        session.cancel_file_transfer(transfer_id).await.ok();
        return Err(ClientError::FileTransfer("unexpected resume offset".into()));
    }

    upload_file_stream(
        session.connection.clone(),
        path.to_path_buf(),
        transfer_id,
        size,
        Arc::new(AtomicBool::new(false)),
        |_, _| {},
    )
    .await?;

    // Wait for FileDone.
    loop {
        let ev = tokio::time::timeout(Duration::from_secs(60), session.next_event())
            .await
            .map_err(|_| {
                ClientError::FileTransfer("timed out waiting for transfer confirmation".into())
            })??;
        match ev {
            Some(ClientEvent::Message(ControlMessage::FileDone {
                transfer_id: id,
                ok,
                reason,
            })) if id == transfer_id => {
                if ok {
                    return Ok(name);
                } else {
                    return Err(ClientError::FileTransfer(
                        reason.unwrap_or_else(|| "transfer failed".into()),
                    ));
                }
            }
            Some(_) => continue,
            None => {
                return Err(ClientError::Closed(
                    "connection closed during transfer".into(),
                ))
            }
        }
    }
}

/// Ask the host for the list of files in its share folder. The host only
/// answers when this session has the `file_transfer` permission and file
/// transfer is enabled in its settings.
pub async fn list_remote_files(
    session: &mut ClientSession,
) -> Result<Vec<RemoteFileEntry>, ClientError> {
    let transfer_id = lrd_proto::now_us();
    session
        .send(&ControlMessage::FileListRequest { transfer_id })
        .await?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let ev = tokio::time::timeout_at(deadline, session.next_event())
            .await
            .map_err(|_| ClientError::FileTransfer("file listing timed out".into()))??;
        match ev {
            Some(ClientEvent::Message(ControlMessage::FileList {
                transfer_id: id,
                entries,
            })) if id == transfer_id => return Ok(entries),
            Some(ClientEvent::Message(ControlMessage::FileReject {
                transfer_id: id,
                reason,
            })) if id == transfer_id => return Err(ClientError::FileTransfer(reason)),
            Some(ClientEvent::Message(ControlMessage::Error { code, message })) => {
                return Err(ClientError::FileTransfer(format!("{code}: {message}")))
            }
            Some(_) => continue,
            None => return Err(ClientError::Closed("connection closed".into())),
        }
    }
}

/// Download one file from the host share folder into `dest_dir`.
///
/// The destination name is sanitized and never overwrites an existing file.
/// The SHA-256 sent by the host is verified before the `.part` file is moved
/// into place. `progress(written, total)` is called after every chunk.
pub async fn download_file(
    session: &mut ClientSession,
    name: &str,
    dest_dir: &Path,
    progress: &mut (dyn FnMut(u64, u64) + Send),
) -> Result<std::path::PathBuf, ClientError> {
    let transfer_id = lrd_proto::now_us();
    session
        .send(&ControlMessage::FileGet {
            transfer_id,
            name: name.to_string(),
        })
        .await?;
    let offer = {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        loop {
            let ev = tokio::time::timeout_at(deadline, session.next_event())
                .await
                .map_err(|_| {
                    ClientError::FileTransfer("host did not answer the download request".into())
                })??;
            match ev {
                Some(ClientEvent::Message(ControlMessage::FileGetOffer {
                    transfer_id: id,
                    name,
                    size,
                    sha256,
                })) if id == transfer_id => break (name, size, sha256),
                Some(ClientEvent::Message(ControlMessage::FileReject {
                    transfer_id: id,
                    reason,
                })) if id == transfer_id => return Err(ClientError::FileTransfer(reason)),
                Some(ClientEvent::Message(ControlMessage::Error { code, message })) => {
                    return Err(ClientError::FileTransfer(format!("{code}: {message}")))
                }
                Some(_) => continue,
                None => return Err(ClientError::Closed("connection closed".into())),
            }
        }
    };
    let (offer_name, size, sha256) = offer;
    download_file_stream(
        session.connection.clone(),
        dest_dir.to_path_buf(),
        transfer_id,
        offer_name,
        size,
        sha256,
        Arc::new(AtomicBool::new(false)),
        progress,
    )
    .await
}

/// Records received JPEG frames to an `.mjpeg` file (concatenated JPEG
/// images, playable by ffmpeg and most media players).
pub struct Recording {
    file: std::io::BufWriter<std::fs::File>,
    pub frames: u64,
    pub bytes: u64,
    path: std::path::PathBuf,
}

impl Recording {
    /// Create a new recording file. Refuses to overwrite an existing file.
    pub fn create(path: &Path) -> std::io::Result<Recording> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        let file = std::io::BufWriter::with_capacity(64 * 1024, opts.open(path)?);
        Ok(Recording {
            file,
            frames: 0,
            bytes: 0,
            path: path.to_path_buf(),
        })
    }
    /// Append one JPEG frame. Write errors are returned to the caller; the
    /// caller must stop recording and finish the file on error.
    pub fn write_jpeg(&mut self, data: &[u8]) -> std::io::Result<()> {
        use std::io::Write;
        if data.is_empty() {
            return Ok(());
        }
        self.file.write_all(data)?;
        self.frames += 1;
        self.bytes += data.len() as u64;
        Ok(())
    }
    /// Flush and sync the recording to disk.
    pub fn finish(mut self) -> std::io::Result<std::path::PathBuf> {
        use std::io::Write;
        self.file.flush()?;
        let file = self
            .file
            .into_inner()
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        file.sync_all()?;
        Ok(self.path)
    }
}

/// Default address for a discovered host on the LAN.
pub fn default_port() -> u16 {
    DEFAULT_PORT
}

/// Suppress unused import warnings for items exposed for API completeness.
#[allow(dead_code)]
fn _keep_types(_c: Codec, _a: AuthRequest) {
    let _ = (ALPN, Codec::Mjpeg);
}
