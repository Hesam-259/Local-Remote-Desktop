//! Wire protocol for Local Remote Desktop (LRD).
//!
//! Two planes exist:
//!  * Reliable control plane: newline-delimited JSON `ControlMessage`s on a QUIC
//!    bidirectional stream. Used for handshake, authentication, input events,
//!    clipboard, chat, file transfer negotiation and session control.
//!  * Unreliable media plane: QUIC datagrams carrying fragmented encoded video
//!    frames. Incomplete frames are dropped; the newest frame always wins.

use serde::{Deserialize, Serialize};

/// Application identifier used in packets and ALPN.
pub const PRODUCT: &str = "Local Remote Desktop";
/// Bumped to 2: file data streams start with a transfer-id preamble and the
/// control channel gained cancel, release-input and resolution messages.
pub const PROTOCOL_VERSION: u16 = 2;
pub const ALPN: &[u8] = b"lrd/1";
/// UDP port used for LAN discovery.
pub const DISCOVERY_PORT: u16 = 47820;
/// Default UDP port for QUIC sessions.
pub const DEFAULT_PORT: u16 = 47821;
/// Maximum size of a single JSON control line.
pub const MAX_CONTROL_LINE: usize = 256 * 1024;
/// Maximum payload carried by one media datagram chunk.
pub const MAX_CHUNK_PAYLOAD: usize = 1100;
/// Largest encoded video frame accepted by the reassembler (16 MiB).
/// Together with the 8-frame pending limit this bounds reassembly memory.
pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;
/// Largest width or height accepted in a video chunk header.
pub const MAX_FRAME_DIMENSION: u16 = 8192;
/// Maximum chat message length in bytes (UTF-8).
pub const MAX_CHAT_BYTES: usize = 4096;
/// Magic prefix of the unidirectional file-data stream (version 2).
pub const FILE_STREAM_MAGIC: &[u8; 8] = b"LRDFILE2";
/// Preamble length: 8-byte magic followed by the 8-byte transfer id (LE).
pub const FILE_PREAMBLE_LEN: usize = 16;
/// Smallest and largest accepted remote resolution request dimensions.
pub const MIN_RESOLUTION: u32 = 320;
pub const MAX_RESOLUTION: u32 = 7680;

/// Encode the file-stream preamble for a transfer id.
pub fn encode_file_preamble(transfer_id: u64) -> [u8; FILE_PREAMBLE_LEN] {
    let mut b = [0u8; FILE_PREAMBLE_LEN];
    b[..8].copy_from_slice(FILE_STREAM_MAGIC);
    b[8..].copy_from_slice(&transfer_id.to_le_bytes());
    b
}

/// Decode a file-stream preamble. Returns the transfer id, or `None` when the
/// magic does not match.
pub fn decode_file_preamble(b: &[u8]) -> Option<u64> {
    if b.len() != FILE_PREAMBLE_LEN || &b[..8] != FILE_STREAM_MAGIC {
        return None;
    }
    Some(u64::from_le_bytes([
        b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15],
    ]))
}

pub const DISCOVERY_MAGIC: &str = "LRD-DISCOVERY-1";
pub const DISCOVERY_GROUP_V4: &str = "239.255.42.89";

// ---------------------------------------------------------------------------
// Permissions
// ---------------------------------------------------------------------------

/// Permission bits. Permissions are negotiated at session start and enforced
/// on the controlled (server) side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(transparent)]
pub struct Permissions(pub u32);

impl Permissions {
    pub const VIEW: Permissions = Permissions(1 << 0);
    pub const MOUSE: Permissions = Permissions(1 << 1);
    pub const KEYBOARD: Permissions = Permissions(1 << 2);
    pub const CLIPBOARD: Permissions = Permissions(1 << 3);
    pub const FILE_TRANSFER: Permissions = Permissions(1 << 4);
    pub const AUDIO: Permissions = Permissions(1 << 5);
    pub const RECORDING: Permissions = Permissions(1 << 6);
    pub const DISPLAY: Permissions = Permissions(1 << 7);
    pub const SYSTEM: Permissions = Permissions(1 << 8);

    pub const NONE: Permissions = Permissions(0);
    /// View and remote input only.
    pub const REMOTE_CONTROL: Permissions =
        Permissions(Self::VIEW.0 | Self::MOUSE.0 | Self::KEYBOARD.0);
    pub const ALL: Permissions = Permissions(0x1ff);

    pub fn contains(self, other: Permissions) -> bool {
        (self.0 & other.0) == other.0
    }
    pub fn intersects(self, other: Permissions) -> bool {
        (self.0 & other.0) != 0
    }
    pub fn union(self, other: Permissions) -> Permissions {
        Permissions(self.0 | other.0)
    }
    pub fn intersect(self, other: Permissions) -> Permissions {
        Permissions(self.0 & other.0)
    }
    pub fn names(self) -> Vec<&'static str> {
        let table = [
            (Permissions::VIEW, "view"),
            (Permissions::MOUSE, "mouse"),
            (Permissions::KEYBOARD, "keyboard"),
            (Permissions::CLIPBOARD, "clipboard"),
            (Permissions::FILE_TRANSFER, "file_transfer"),
            (Permissions::AUDIO, "audio"),
            (Permissions::RECORDING, "recording"),
            (Permissions::DISPLAY, "display"),
            (Permissions::SYSTEM, "system"),
        ];
        table
            .iter()
            .filter(|(p, _)| self.contains(*p))
            .map(|(_, n)| *n)
            .collect()
    }
    /// True when no unknown permission bits are set.
    pub fn is_valid(self) -> bool {
        (self.0 & !Permissions::ALL.0) == 0
    }
    /// Drop unknown permission bits.
    pub fn clean(self) -> Permissions {
        Permissions(self.0 & Permissions::ALL.0)
    }

    pub fn from_names(names: &[&str]) -> Permissions {
        let mut p = Permissions::NONE;
        for n in names {
            p = p.union(match *n {
                "view" => Permissions::VIEW,
                "mouse" => Permissions::MOUSE,
                "keyboard" => Permissions::KEYBOARD,
                "clipboard" => Permissions::CLIPBOARD,
                "file_transfer" => Permissions::FILE_TRANSFER,
                "audio" => Permissions::AUDIO,
                "recording" => Permissions::RECORDING,
                "display" => Permissions::DISPLAY,
                "system" => Permissions::SYSTEM,
                "all" => Permissions::ALL,
                "control" => Permissions::REMOTE_CONTROL,
                _ => Permissions::NONE,
            });
        }
        p
    }
}

// ---------------------------------------------------------------------------
// Video codecs
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum Codec {
    Mjpeg = 1,
    H264 = 2,
    Hevc = 3,
    Av1 = 4,
}

impl Codec {
    pub fn from_u8(v: u8) -> Option<Codec> {
        match v {
            1 => Some(Codec::Mjpeg),
            2 => Some(Codec::H264),
            3 => Some(Codec::Hevc),
            4 => Some(Codec::Av1),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Monitors
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MonitorInfo {
    pub id: u32,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub primary: bool,
    pub scale: f32,
}

/// A captured desktop frame in RGBA8 byte order (`R,G,B,A`, one byte each).
#[derive(Debug, Clone)]
pub struct RawFrame {
    pub width: u32,
    pub height: u32,
    pub stride: usize,
    pub data: Vec<u8>,
}

impl RawFrame {
    pub fn new(width: u32, height: u32, data: Vec<u8>) -> Self {
        RawFrame {
            width,
            height,
            stride: (width as usize) * 4,
            data,
        }
    }
}

// ---------------------------------------------------------------------------
// Input events
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

/// Logical key identifiers. These are layout-neutral names; each platform
/// backend maps them to native key codes. Letters and digits map to the
/// unshifted physical key on the US layout. This keeps the protocol
/// independent from X11 keysyms and Windows virtual-key codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Key {
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
    I,
    J,
    K,
    L,
    M,
    N,
    O,
    P,
    Q,
    R,
    S,
    T,
    U,
    V,
    W,
    X,
    Y,
    Z,
    Digit0,
    Digit1,
    Digit2,
    Digit3,
    Digit4,
    Digit5,
    Digit6,
    Digit7,
    Digit8,
    Digit9,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    Escape,
    Tab,
    CapsLock,
    ShiftLeft,
    ShiftRight,
    ControlLeft,
    ControlRight,
    AltLeft,
    AltRight,
    MetaLeft,
    MetaRight,
    Space,
    Enter,
    Backspace,
    Insert,
    Delete,
    Home,
    End,
    PageUp,
    PageDown,
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    Minus,
    Equal,
    BracketLeft,
    BracketRight,
    Backslash,
    Semicolon,
    Quote,
    Backquote,
    Comma,
    Period,
    Slash,
    PrintScreen,
    ScrollLock,
    Pause,
    NumLock,
    Numpad0,
    Numpad1,
    Numpad2,
    Numpad3,
    Numpad4,
    Numpad5,
    Numpad6,
    Numpad7,
    Numpad8,
    Numpad9,
    NumpadAdd,
    NumpadSubtract,
    NumpadMultiply,
    NumpadDivide,
    NumpadDecimal,
    NumpadEnter,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum InputEvent {
    /// Absolute pointer position in captured-frame pixel coordinates of the
    /// selected monitor.
    MouseMove {
        x: i32,
        y: i32,
    },
    MouseButton {
        button: MouseButton,
        pressed: bool,
    },
    /// Wheel or horizontal scroll in notches. Positive `dy` scrolls up.
    MouseScroll {
        dx: i32,
        dy: i32,
    },
    Key {
        key: Key,
        pressed: bool,
    },
    /// Synthetic text insertion (Unicode). Used for layouts that cannot be
    /// produced with physical key codes.
    Text {
        text: String,
    },
}

// ---------------------------------------------------------------------------
// Control plane messages
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeerInfo {
    pub device_id: String,
    pub name: String,
    pub app_version: String,
    pub protocol_version: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "auth", rename_all = "snake_case")]
pub enum AuthRequest {
    /// Ask the remote user for approval.
    Approval,
    /// Password authentication.
    Password { password: String },
    /// Ask to pair using a short pairing code. The remote side decides
    /// whether the requesting device is already trusted.
    Pair { code: Option<String> },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionRequest {
    pub permissions: Permissions,
    pub monitor: Option<u32>,
    /// Codecs supported by the controller, most preferred first.
    pub codecs: Vec<Codec>,
    pub max_fps: u32,
    pub max_bitrate_kbps: u32,
    /// Request a specific quality level (0 = auto/adaptive is controlled by
    /// the sender; kept for future manual overrides).
    pub monitor_resolution: Option<(u32, u32)>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct QualityUpdate {
    pub max_fps: Option<u32>,
    pub max_bitrate_kbps: Option<u32>,
    pub jpeg_quality: Option<u8>,
    pub scale: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrustedDeviceEntry {
    pub device_id: String,
    pub name: String,
    pub permissions: Permissions,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ControlMessage {
    /// Controller -> host: first message on the control stream.
    Hello {
        peer: PeerInfo,
        request: SessionRequest,
        auth: AuthRequest,
    },
    /// Host -> controller: sent before authentication is finalised.
    ServerHello {
        peer: PeerInfo,
        codecs: Vec<Codec>,
        monitors: Vec<MonitorInfo>,
        /// True when the host requires explicit user approval for this peer.
        needs_approval: bool,
        /// True when the host is configured for unattended access.
        unattended: bool,
    },
    /// Host -> controller: authentication finished.
    AuthResult {
        ok: bool,
        reason: Option<String>,
        /// Permissions actually granted (subset of the request).
        permissions: Permissions,
        /// True when the pair succeeded and the device is now trusted.
        paired: bool,
    },
    /// Host -> controller: the streaming session is active.
    SessionStarted {
        session_id: String,
        codec: Codec,
        monitor: MonitorInfo,
        width: u32,
        height: u32,
    },
    Input {
        event: InputEvent,
    },
    ClipboardGet,
    ClipboardData {
        text: Option<String>,
    },
    ClipboardSet {
        text: String,
    },
    Chat {
        text: String,
    },
    SelectMonitor {
        id: u32,
    },
    SetQuality {
        quality: QualityUpdate,
    },
    /// Host -> controller: push a monitor scan interval or stats sample.
    Stats {
        fps: f32,
        bitrate_kbps: u32,
        encode_ms: f32,
        dropped_frames: u64,
    },
    /// Controller -> host or host -> controller: request remote workstation lock.
    LockRemote,
    /// Controller -> host: abort an active file transfer (upload or download).
    FileCancel {
        transfer_id: u64,
    },
    /// Controller -> host: release every key and mouse button the host is
    /// currently holding on the controller's behalf.
    ReleaseInput,
    /// Controller -> host: request a remote display resolution change.
    SetResolution {
        width: u32,
        height: u32,
    },
    /// Controller -> host: request graceful session end.
    EndSession {
        reason: Option<String>,
    },
    /// Host -> controller: session ended.
    SessionEnded {
        reason: String,
    },
    Error {
        code: String,
        message: String,
    },
    /// File transfer: controller asks to send a file.
    FileOffer {
        transfer_id: u64,
        name: String,
        size: u64,
        /// Resume offset. 0 for a new transfer.
        offset: u64,
        /// SHA-256 of the complete file, lowercase hex.
        sha256: String,
    },
    FileAccept {
        transfer_id: u64,
        /// Offset the host will accept from.
        offset: u64,
    },
    FileReject {
        transfer_id: u64,
        reason: String,
    },
    FileDone {
        transfer_id: u64,
        ok: bool,
        reason: Option<String>,
    },
    // -- pairing flow messages (controller -> host) --
    /// Controller requests pairing; host -> controller displays code.
    PairRequest {
        code: String,
    },
    PairResult {
        ok: bool,
        reason: Option<String>,
    },
    // -- remote file listing and download from the host share folder --
    /// Controller -> host: list the files offered by the host share folder.
    FileListRequest {
        transfer_id: u64,
    },
    /// Host -> controller: answer to `FileListRequest`.
    FileList {
        transfer_id: u64,
        entries: Vec<RemoteFileEntry>,
    },
    /// Controller -> host: download one file from the share folder.
    FileGet {
        transfer_id: u64,
        name: String,
    },
    /// Host -> controller: the download is accepted; bytes follow on a
    /// unidirectional QUIC stream.
    FileGetOffer {
        transfer_id: u64,
        name: String,
        size: u64,
        sha256: String,
    },
}

/// One file in the host share folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteFileEntry {
    pub name: String,
    pub size: u64,
    #[serde(default)]
    pub modified: u64,
}

impl ControlMessage {
    pub fn encode(&self) -> Result<Vec<u8>, serde_json::Error> {
        let mut v = serde_json::to_vec(self)?;
        v.push(b'\n');
        Ok(v)
    }
    pub fn decode(line: &[u8]) -> Result<Self, serde_json::Error> {
        serde_json::from_slice(line)
    }
}

// ---------------------------------------------------------------------------
// Discovery packets
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveryKind {
    Announce,
    Query,
    Reply,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveryPacket {
    pub magic: String,
    pub kind: DiscoveryKind,
    pub device_id: String,
    pub name: String,
    pub port: u16,
    /// Raw 32-byte Ed25519 public key, lowercase hex.
    pub public_key: String,
    pub protocol_version: u16,
    pub codecs: Vec<Codec>,
    /// True when the device has unattended access enabled (informational).
    pub unattended: bool,
    /// Random per-packet nonce, hex.
    pub nonce: String,
    /// Ed25519 signature over the canonical bytes of all fields above.
    pub signature: String,
}

/// Fields covered by the discovery signature.
#[derive(Serialize)]
struct SignedFields<'a> {
    magic: &'a str,
    kind: DiscoveryKind,
    device_id: &'a str,
    name: &'a str,
    port: u16,
    public_key: &'a str,
    protocol_version: u16,
    codecs: &'a [Codec],
    unattended: bool,
    nonce: &'a str,
}

impl DiscoveryPacket {
    pub fn signed_bytes(&self) -> Vec<u8> {
        let f = SignedFields {
            magic: &self.magic,
            kind: self.kind,
            device_id: &self.device_id,
            name: &self.name,
            port: self.port,
            public_key: &self.public_key,
            protocol_version: self.protocol_version,
            codecs: &self.codecs,
            unattended: self.unattended,
            nonce: &self.nonce,
        };
        serde_json::to_vec(&f).expect("signed fields serialize")
    }
}

// ---------------------------------------------------------------------------
// Media datagram encoding
// ---------------------------------------------------------------------------

pub const MEDIA_VIDEO: u8 = 1;
pub const MEDIA_AUDIO: u8 = 2;

/// Header of a video datagram chunk. Layout (little endian), 28 bytes:
/// kind u8 | codec u8 | monitor_id u16 | width u16 | height u16 |
/// frame_id u32 | chunk_index u16 | chunk_count u16 | timestamp_us u64 |
/// flags u16 (bit0 = keyframe)
pub const VIDEO_HEADER_LEN: usize = 28;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoChunkHeader {
    pub codec: Codec,
    pub monitor_id: u16,
    pub width: u16,
    pub height: u16,
    pub frame_id: u32,
    pub chunk_index: u16,
    pub chunk_count: u16,
    pub timestamp_us: u64,
    pub keyframe: bool,
}

impl VideoChunkHeader {
    pub fn encode(&self) -> [u8; VIDEO_HEADER_LEN] {
        let mut b = [0u8; VIDEO_HEADER_LEN];
        b[0] = MEDIA_VIDEO;
        b[1] = self.codec as u8;
        b[2..4].copy_from_slice(&self.monitor_id.to_le_bytes());
        b[4..6].copy_from_slice(&self.width.to_le_bytes());
        b[6..8].copy_from_slice(&self.height.to_le_bytes());
        b[8..12].copy_from_slice(&self.frame_id.to_le_bytes());
        b[12..14].copy_from_slice(&self.chunk_index.to_le_bytes());
        b[14..16].copy_from_slice(&self.chunk_count.to_le_bytes());
        b[16..24].copy_from_slice(&self.timestamp_us.to_le_bytes());
        b[24..26].copy_from_slice(&(if self.keyframe { 1u16 } else { 0u16 }).to_le_bytes());
        b
    }

    pub fn decode(b: &[u8]) -> Option<VideoChunkHeader> {
        if b.len() < VIDEO_HEADER_LEN || b[0] != MEDIA_VIDEO {
            return None;
        }
        let flags = u16::from_le_bytes([b[24], b[25]]);
        Some(VideoChunkHeader {
            codec: Codec::from_u8(b[1])?,
            monitor_id: u16::from_le_bytes([b[2], b[3]]),
            width: u16::from_le_bytes([b[4], b[5]]),
            height: u16::from_le_bytes([b[6], b[7]]),
            frame_id: u32::from_le_bytes([b[8], b[9], b[10], b[11]]),
            chunk_index: u16::from_le_bytes([b[12], b[13]]),
            chunk_count: u16::from_le_bytes([b[14], b[15]]),
            timestamp_us: u64::from_le_bytes([
                b[16], b[17], b[18], b[19], b[20], b[21], b[22], b[23],
            ]),
            keyframe: flags & 1 != 0,
        })
    }
}

/// Split an encoded frame into datagram payloads. Returns an empty vector when
/// the frame cannot fit into `u16::MAX` chunks (frames are far below that).
pub fn fragment_frame(header: VideoChunkHeader, payload: &[u8]) -> Vec<Vec<u8>> {
    let max = MAX_CHUNK_PAYLOAD;
    let count = payload.len().div_ceil(max).max(1);
    if count > u16::MAX as usize {
        return Vec::new();
    }
    let hdr = header.encode();
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let start = i * max;
        let end = (start + max).min(payload.len());
        let mut chunk = Vec::with_capacity(VIDEO_HEADER_LEN + (end - start));
        chunk.extend_from_slice(&hdr);
        let mut h = header;
        h.chunk_index = i as u16;
        h.chunk_count = count as u16;
        chunk[..VIDEO_HEADER_LEN].copy_from_slice(&h.encode());
        chunk.extend_from_slice(&payload[start..end]);
        out.push(chunk);
    }
    out
}

/// Reassembles fragmented video frames. Bounded memory: at most `max_pending`
/// frames are kept, and a newer frame discards older incomplete ones.
pub struct Reassembler {
    pending: std::collections::BTreeMap<u32, PendingFrame>,
    max_pending: usize,
    pub frames_dropped: u64,
    pub chunks_dropped: u64,
}

struct PendingFrame {
    received: usize,
    /// Chunks stored by their index so out-of-order datagrams reassemble in
    /// the correct order.
    parts: Vec<Option<Vec<u8>>>,
    nparts: usize,
}

#[derive(Debug)]
pub struct AssembledFrame {
    pub header: VideoChunkHeader,
    pub payload: Vec<u8>,
}

impl Default for Reassembler {
    fn default() -> Self {
        Self::new()
    }
}

impl Reassembler {
    pub fn new() -> Self {
        Reassembler {
            pending: std::collections::BTreeMap::new(),
            max_pending: 8,
            frames_dropped: 0,
            chunks_dropped: 0,
        }
    }

    /// Feed one datagram. Returns a complete frame when the last missing chunk
    /// arrives.
    pub fn push(&mut self, datagram: &[u8]) -> Option<AssembledFrame> {
        let hdr = VideoChunkHeader::decode(datagram)?;
        let payload = &datagram[VIDEO_HEADER_LEN..];
        if hdr.chunk_count == 0
            || hdr.chunk_index >= hdr.chunk_count
            || payload.len() > MAX_CHUNK_PAYLOAD
            || hdr.chunk_count as usize * MAX_CHUNK_PAYLOAD > MAX_FRAME_BYTES
            || hdr.width > MAX_FRAME_DIMENSION
            || hdr.height > MAX_FRAME_DIMENSION
        {
            self.chunks_dropped += 1;
            return None;
        }
        // Drop frames older than the newest complete/in-progress frame window.
        while self.pending.len() >= self.max_pending {
            if let Some((&oldest, _)) = self.pending.iter().next() {
                if oldest == hdr.frame_id {
                    break;
                }
                self.pending.remove(&oldest);
                self.frames_dropped += 1;
            } else {
                break;
            }
        }
        let entry = self
            .pending
            .entry(hdr.frame_id)
            .or_insert_with(|| PendingFrame {
                received: 0,
                parts: vec![None; hdr.chunk_count as usize],
                nparts: hdr.chunk_count as usize,
            });
        if entry.parts.len() != hdr.chunk_count as usize {
            self.chunks_dropped += 1;
            return None;
        }
        if entry.parts[hdr.chunk_index as usize].is_some() {
            self.chunks_dropped += 1;
            return None;
        }
        entry.parts[hdr.chunk_index as usize] = Some(payload.to_vec());
        entry.received += 1;
        if entry.received == entry.nparts {
            let done = self.pending.remove(&hdr.frame_id)?;
            let mut payload = Vec::new();
            for part in done.parts.into_iter() {
                payload.extend_from_slice(&part?);
            }
            Some(AssembledFrame {
                header: hdr,
                payload,
            })
        } else {
            None
        }
    }
}

/// Encode a frame timestamp from a monotonic clock in microseconds.
pub fn now_us() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_micros() as u64)
        .unwrap_or(0)
}

/// Format an IPv4 address string with a port, handling IPv6 brackets.
pub fn format_addr(ip: &str, port: u16) -> String {
    if ip.contains(':') && !ip.starts_with('[') {
        format!("[{ip}]:{port}")
    } else {
        format!("{ip}:{port}")
    }
}

/// Parse `host:port` or `[v6]:port`. Returns `(host, port)`. A missing port
/// defaults to [`DEFAULT_PORT`].
pub fn parse_addr(s: &str) -> Option<(String, u16)> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(rest) = s.strip_prefix('[') {
        let (host, tail) = rest.split_once(']')?;
        if host.is_empty() || host.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return None;
        }
        let port = match tail.strip_prefix(':') {
            Some(p) if !p.is_empty() => p.parse().ok()?,
            Some(_) => return None,
            None if tail.is_empty() => DEFAULT_PORT,
            None => return None,
        };
        return Some((host.to_string(), port));
    }
    match s.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') => {
            if host.is_empty() || port.is_empty() {
                return None;
            }
            Some((host.to_string(), port.parse().ok()?))
        }
        _ => {
            if s.chars().any(|c| c.is_whitespace() || c.is_control()) {
                return None;
            }
            Some((s.to_string(), DEFAULT_PORT))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permissions_roundtrip() {
        let p = Permissions::REMOTE_CONTROL.union(Permissions::FILE_TRANSFER);
        assert!(p.contains(Permissions::VIEW));
        assert!(p.contains(Permissions::KEYBOARD));
        assert!(!p.contains(Permissions::CLIPBOARD));
        assert!(p
            .union(Permissions::CLIPBOARD)
            .contains(Permissions::CLIPBOARD));
        let names = p.names();
        assert_eq!(Permissions::from_names(&names), p);
    }

    #[test]
    fn control_message_json_roundtrip() {
        let msg = ControlMessage::Hello {
            peer: PeerInfo {
                device_id: "abc".into(),
                name: "PC".into(),
                app_version: "0.1.0".into(),
                protocol_version: PROTOCOL_VERSION,
            },
            request: SessionRequest {
                permissions: Permissions::REMOTE_CONTROL,
                monitor: None,
                codecs: vec![Codec::Mjpeg],
                max_fps: 60,
                max_bitrate_kbps: 20_000,
                monitor_resolution: None,
            },
            auth: AuthRequest::Password {
                password: "secret".into(),
            },
        };
        let enc = msg.encode().unwrap();
        assert_eq!(enc.last(), Some(&b'\n'));
        let dec = ControlMessage::decode(&enc[..enc.len() - 1]).unwrap();
        match dec {
            ControlMessage::Hello {
                auth: AuthRequest::Password { password },
                request,
                ..
            } => {
                assert_eq!(password, "secret");
                assert_eq!(request.max_fps, 60);
            }
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn input_event_serde() {
        let ev = InputEvent::Key {
            key: Key::A,
            pressed: true,
        };
        let s = serde_json::to_string(&ev).unwrap();
        assert!(s.contains("\"type\":\"key\""));
        let back: InputEvent = serde_json::from_str(&s).unwrap();
        assert_eq!(ev, back);
        let ev = InputEvent::MouseMove { x: -5, y: 100 };
        let s = serde_json::to_string(&ev).unwrap();
        assert_eq!(serde_json::from_str::<InputEvent>(&s).unwrap(), ev);
    }

    #[test]
    fn fragment_and_reassemble_out_of_order() {
        let payload: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
        let hdr = VideoChunkHeader {
            codec: Codec::Mjpeg,
            monitor_id: 1,
            width: 1920,
            height: 1080,
            frame_id: 7,
            chunk_index: 0,
            chunk_count: 0,
            timestamp_us: 1234,
            keyframe: true,
        };
        let mut chunks = fragment_frame(hdr, &payload);
        assert!(chunks.len() > 1);
        assert!(chunks
            .iter()
            .all(|c| c.len() <= MAX_CHUNK_PAYLOAD + VIDEO_HEADER_LEN));
        // shuffle deterministically
        chunks.reverse();
        let mut r = Reassembler::new();
        let mut got = None;
        for c in &chunks {
            if let Some(f) = r.push(c) {
                got = Some(f);
            }
        }
        let f = got.expect("frame assembled");
        assert_eq!(f.header.frame_id, 7);
        assert_eq!(f.header.width, 1920);
        assert!(f.header.keyframe);
        assert_eq!(f.payload, payload);
    }

    #[test]
    fn reassembler_rejects_oversized_frame_headers() {
        let hdr = VideoChunkHeader {
            codec: Codec::Mjpeg,
            monitor_id: 0,
            width: 100,
            height: 100,
            frame_id: 1,
            chunk_index: 0,
            chunk_count: 65_000,
            timestamp_us: 0,
            keyframe: true,
        };
        let mut d = hdr.encode().to_vec();
        d.extend_from_slice(&[1, 2, 3]);
        let mut r = Reassembler::new();
        assert!(r.push(&d).is_none());
        assert_eq!(r.chunks_dropped, 1);
        let mut hdr2 = hdr;
        hdr2.chunk_count = 1;
        hdr2.width = MAX_FRAME_DIMENSION + 1;
        let mut d2 = hdr2.encode().to_vec();
        d2.extend_from_slice(&[1]);
        assert!(r.push(&d2).is_none());
    }

    #[test]
    fn reassembler_rejects_oversized_chunk_payload() {
        let hdr = VideoChunkHeader {
            codec: Codec::Mjpeg,
            monitor_id: 0,
            width: 10,
            height: 10,
            frame_id: 1,
            chunk_index: 0,
            chunk_count: 1,
            timestamp_us: 0,
            keyframe: true,
        };
        let mut d = hdr.encode().to_vec();
        d.extend(std::iter::repeat_n(0xABu8, MAX_CHUNK_PAYLOAD + 1));
        let mut r = Reassembler::new();
        assert!(r.push(&d).is_none());
        assert_eq!(r.chunks_dropped, 1);
    }

    #[test]
    fn parsers_reject_malformed_input_without_panicking() {
        // Deterministic pseudo-random corpus: malformed control messages and
        // datagrams must return errors/None, never panic or allocate wildly.
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut reassembler = Reassembler::new();
        for len in 0..512usize {
            let mut bytes = vec![0u8; len];
            for b in &mut bytes {
                *b = next() as u8;
            }
            let _ = ControlMessage::decode(&bytes);
            let _ = VideoChunkHeader::decode(&bytes);
            let _ = reassembler.push(&bytes);
            let _ = parse_addr(&String::from_utf8_lossy(&bytes));
        }
        // Oversized control line is not a valid JSON message.
        let huge = vec![b' '; MAX_CONTROL_LINE + 1];
        assert!(ControlMessage::decode(&huge).is_err());
        // Truncated header is rejected.
        assert!(VideoChunkHeader::decode(&[MEDIA_VIDEO]).is_none());
        // File stream preamble roundtrips and rejects wrong magic/length.
        let id = 0x1122_3344_5566_7788u64;
        let pre = encode_file_preamble(id);
        assert_eq!(decode_file_preamble(&pre), Some(id));
        assert_eq!(decode_file_preamble(&pre[..15]), None);
        let mut bad = pre;
        bad[0] = b'X';
        assert_eq!(decode_file_preamble(&bad), None);
        // Permission validation rejects unknown bits.
        assert!(Permissions::ALL.is_valid());
        assert!(!Permissions(1 << 20).is_valid());
        assert_eq!(Permissions(1 << 20).clean(), Permissions::NONE);
        // Non-media kind byte is rejected.
        let mut hdr = VideoChunkHeader {
            codec: Codec::Mjpeg,
            monitor_id: 0,
            width: 1,
            height: 1,
            frame_id: 0,
            chunk_index: 0,
            chunk_count: 1,
            timestamp_us: 0,
            keyframe: false,
        }
        .encode();
        hdr[0] = MEDIA_AUDIO;
        assert!(VideoChunkHeader::decode(&hdr).is_none());
    }

    #[test]
    fn reassembler_drops_incomplete_old_frames() {
        let mk = |frame_id: u32, idx: u16, count: u16| {
            let hdr = VideoChunkHeader {
                codec: Codec::Mjpeg,
                monitor_id: 0,
                width: 10,
                height: 10,
                frame_id,
                chunk_index: idx,
                chunk_count: count,
                timestamp_us: 0,
                keyframe: true,
            };
            let mut d = hdr.encode().to_vec();
            d.extend_from_slice(&[1, 2, 3]);
            d
        };
        let mut r = Reassembler::new();
        for id in 0..100u32 {
            assert!(r.push(&mk(id, 0, 2)).is_none());
        }
        assert!(r.frames_dropped > 0);
        // incomplete frames never produce output
        assert!(r.push(&mk(100, 1, 2)).is_none());
    }

    #[test]
    fn addr_parse_variants() {
        assert_eq!(
            parse_addr("192.168.1.5").unwrap(),
            ("192.168.1.5".into(), DEFAULT_PORT)
        );
        assert_eq!(
            parse_addr("192.168.1.5:9000").unwrap(),
            ("192.168.1.5".into(), 9000)
        );
        assert_eq!(parse_addr("[::1]:9001").unwrap(), ("::1".into(), 9001));
        assert_eq!(parse_addr("::1").unwrap(), ("::1".into(), DEFAULT_PORT));
        assert_eq!(format_addr("::1", 5), "[::1]:5");
        assert_eq!(format_addr("1.2.3.4", 5), "1.2.3.4:5");
        // Empty and whitespace-containing hosts must be rejected before any
        // DNS lookup: on Windows an empty host resolves to a local address.
        assert!(parse_addr("").is_none());
        assert!(parse_addr("   ").is_none());
        assert!(parse_addr("not a host name !!!").is_none());
        assert!(parse_addr("[]:5").is_none());
        assert!(parse_addr("[::1").is_none());
        assert!(parse_addr("host:").is_none());
        assert!(parse_addr(":9000").is_none());
        assert_eq!(parse_addr("[::1]").unwrap(), ("::1".into(), DEFAULT_PORT));
        assert_eq!(parse_addr("  host:9000  ").unwrap(), ("host".into(), 9000));
    }
}
