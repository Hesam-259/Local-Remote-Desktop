//! Video codecs for LRD.
//!
//! MJPEG (Motion JPEG over the fragmentation protocol) is the implemented
//! baseline: every frame is an independent JPEG image. This gives very low
//! latency, no inter-frame dependency, no codec licensing requirements and a
//! pure-Rust implementation. H.264/HEVC/AV1 are represented in the protocol
//! for capability negotiation but are not implemented in this version.

use lrd_codec_internal::*;
use lrd_proto::{Codec, RawFrame};
use thiserror::Error;

mod lrd_codec_internal {
    pub use jpeg_encoder::{ColorType, Encoder};
    pub use zune_jpeg::JpegDecoder;
}

#[derive(Debug, Error)]
pub enum CodecError {
    #[error("encode error: {0}")]
    Encode(String),
    #[error("decode error: {0}")]
    Decode(String),
    #[error("codec not supported: {0:?}")]
    Unsupported(Codec),
}

/// Codecs this build can encode and decode.
pub fn supported_codecs() -> Vec<Codec> {
    vec![Codec::Mjpeg]
}

pub fn is_supported(codec: Codec) -> bool {
    supported_codecs().contains(&codec)
}

/// Choose the first codec both sides support, preferring controller order.
pub fn negotiate(local: &[Codec], remote: &[Codec]) -> Option<Codec> {
    remote
        .iter()
        .find(|c| is_supported(**c) && local.contains(c))
        .copied()
}

pub fn encode(codec: Codec, frame: &RawFrame, quality: u8) -> Result<Vec<u8>, CodecError> {
    match codec {
        Codec::Mjpeg => encode_mjpeg(frame, quality),
        other => Err(CodecError::Unsupported(other)),
    }
}

pub fn decode(codec: Codec, data: &[u8]) -> Result<RawFrame, CodecError> {
    match codec {
        Codec::Mjpeg => decode_mjpeg(data),
        other => Err(CodecError::Unsupported(other)),
    }
}

/// Encode an RGBA frame as JPEG.
pub fn encode_mjpeg(frame: &RawFrame, quality: u8) -> Result<Vec<u8>, CodecError> {
    let (w, h) = (frame.width, frame.height);
    if w == 0 || h == 0 || w > u16::MAX as u32 || h > u16::MAX as u32 {
        return Err(CodecError::Encode(format!("invalid frame size {w}x{h}")));
    }
    if frame.data.len() < frame.stride * h as usize {
        return Err(CodecError::Encode("frame buffer too small".into()));
    }
    let mut out = Vec::with_capacity((w as usize * h as usize) / 8 + 1024);
    let encoder = Encoder::new(&mut out, quality.clamp(1, 100));
    if frame.stride == (w as usize) * 4 {
        encoder
            .encode(&frame.data, w as u16, h as u16, ColorType::Rgba)
            .map_err(|e| CodecError::Encode(e.to_string()))?;
    } else {
        // Tighten the stride before encoding.
        let mut packed = Vec::with_capacity(w as usize * h as usize * 4);
        for row in frame.data.chunks(frame.stride).take(h as usize) {
            packed.extend_from_slice(&row[..w as usize * 4]);
        }
        encoder
            .encode(&packed, w as u16, h as u16, ColorType::Rgba)
            .map_err(|e| CodecError::Encode(e.to_string()))?;
    }
    Ok(out)
}

/// Decode a JPEG image into an RGBA frame.
pub fn decode_mjpeg(data: &[u8]) -> Result<RawFrame, CodecError> {
    let mut decoder = JpegDecoder::new(data);
    let pixels = decoder
        .decode()
        .map_err(|e| CodecError::Decode(format!("{e:?}")))?;
    let info = decoder
        .info()
        .ok_or_else(|| CodecError::Decode("missing JPEG info".into()))?;
    let (w, h) = (info.width as u32, info.height as u32);
    // zune-jpeg outputs RGB (3 bytes per pixel) by default.
    let n = (w * h) as usize;
    let rgba = if pixels.len() == n * 3 {
        let mut v = Vec::with_capacity(n * 4);
        for px in pixels.as_chunks::<3>().0 {
            v.extend_from_slice(&[px[0], px[1], px[2], 255]);
        }
        v
    } else if pixels.len() == n * 4 {
        pixels
    } else {
        return Err(CodecError::Decode(format!(
            "unexpected decoded size {} for {w}x{h}",
            pixels.len()
        )));
    };
    Ok(RawFrame::new(w, h, rgba))
}

/// Downscale an RGBA frame with box filtering. `factor` must be >= 1; the
/// output size is `(w / factor, h / factor)`.
pub fn downscale(frame: &RawFrame, factor: u32) -> RawFrame {
    let factor = factor.max(1);
    if factor == 1 {
        return frame.clone();
    }
    let ow = (frame.width / factor).max(1);
    let oh = (frame.height / factor).max(1);
    let mut out = vec![0u8; (ow * oh * 4) as usize];
    let f = factor as usize;
    let sw = frame.width as usize;
    for y in 0..oh as usize {
        for x in 0..ow as usize {
            let mut acc = [0u32; 4];
            for dy in 0..f {
                let sy = (y * f + dy).min(frame.height as usize - 1);
                let row = &frame.data[sy * frame.stride..];
                for dx in 0..f {
                    let sx = (x * f + dx).min(sw - 1);
                    let p = &row[sx * 4..sx * 4 + 4];
                    acc[0] += p[0] as u32;
                    acc[1] += p[1] as u32;
                    acc[2] += p[2] as u32;
                    acc[3] += p[3] as u32;
                }
            }
            let n = (f * f) as u32;
            let o = (y * ow as usize + x) * 4;
            for c in 0..4 {
                out[o + c] = (acc[c] / n) as u8;
            }
        }
    }
    RawFrame::new(ow, oh, out)
}

/// Detects unchanged frames to avoid encoding and sending identical images.
/// Uses a 64-bit FNV-1a hash over the pixel buffer; the result is only used
/// as a hint to skip work.
pub struct FrameDiffer {
    last_hash: Option<u64>,
    last_dims: (u32, u32),
}

impl Default for FrameDiffer {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameDiffer {
    pub fn new() -> Self {
        FrameDiffer {
            last_hash: None,
            last_dims: (0, 0),
        }
    }

    pub fn reset(&mut self) {
        self.last_hash = None;
    }

    pub fn hash_frame(frame: &RawFrame) -> u64 {
        let mut h: u64 = 0xcbf29ce484222325;
        let rows = frame.height as usize;
        for y in 0..rows {
            let start = y * frame.stride;
            let row = &frame.data[start..start + (frame.width as usize) * 4];
            // Sample every 2nd pixel for speed; desktop changes hit multiple pixels.
            for px in row.as_chunks::<8>().0 {
                for &b in px {
                    h ^= b as u64;
                    h = h.wrapping_mul(0x100000001b3);
                }
            }
        }
        h
    }

    /// Returns true when the frame differs from the previous one.
    pub fn is_changed(&mut self, frame: &RawFrame) -> bool {
        let h = Self::hash_frame(frame);
        let dims = (frame.width, frame.height);
        if self.last_hash == Some(h) && self.last_dims == dims {
            false
        } else {
            self.last_hash = Some(h);
            self.last_dims = dims;
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_frame(w: u32, h: u32) -> RawFrame {
        let mut data = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                data.extend_from_slice(&[(x * 7 % 256) as u8, (y * 5 % 256) as u8, 128, 255]);
            }
        }
        RawFrame::new(w, h, data)
    }

    #[test]
    fn mjpeg_roundtrip() {
        let frame = test_frame(64, 48);
        let enc = encode_mjpeg(&frame, 80).unwrap();
        assert_eq!(&enc[..2], &[0xff, 0xd8], "JPEG SOI marker");
        assert_eq!(&enc[enc.len() - 2..], &[0xff, 0xd9], "JPEG EOI marker");
        let dec = decode_mjpeg(&enc).unwrap();
        assert_eq!((dec.width, dec.height), (64, 48));
        assert_eq!(dec.data.len(), 64 * 48 * 4);
        // Lossy codec: check average error is small.
        let mut total = 0u64;
        for (a, b) in frame
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .zip(dec.data.as_chunks::<4>().0)
        {
            for c in 0..3 {
                total += (a[c] as i32 - b[c] as i32).unsigned_abs() as u64;
            }
        }
        let avg = total / (64 * 48 * 3);
        assert!(avg < 20, "average channel error {avg} too large");
    }

    #[test]
    fn mjpeg_rejects_garbage() {
        assert!(decode_mjpeg(b"not a jpeg").is_err());
    }

    #[test]
    fn codec_negotiation() {
        assert_eq!(
            negotiate(&[Codec::Mjpeg], &[Codec::H264, Codec::Mjpeg]),
            Some(Codec::Mjpeg)
        );
        assert_eq!(negotiate(&[Codec::Mjpeg], &[Codec::H264]), None);
        assert_eq!(
            negotiate(&[Codec::Mjpeg], &[Codec::Mjpeg, Codec::H264]),
            Some(Codec::Mjpeg)
        );
        assert!(!is_supported(Codec::H264));
        assert!(is_supported(Codec::Mjpeg));
    }

    #[test]
    fn downscale_box_filter() {
        let frame = test_frame(8, 8);
        let small = downscale(&frame, 2);
        assert_eq!((small.width, small.height), (4, 4));
        assert_eq!(small.data.len(), 4 * 4 * 4);
        let same = downscale(&frame, 1);
        assert_eq!(same.data, frame.data);
    }

    #[test]
    fn frame_differ_detects_changes() {
        let mut f = test_frame(16, 16);
        let mut d = FrameDiffer::new();
        assert!(d.is_changed(&f));
        assert!(!d.is_changed(&f));
        f.data[100] ^= 0xff;
        assert!(d.is_changed(&f));
        assert!(!d.is_changed(&f));
    }
}
