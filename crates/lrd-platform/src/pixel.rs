//! Pixel-format conversion for X11 root-window images.
//!
//! The conversion is platform independent so it can be tested on any host.
//! Only true-color formats supported by the protocol are accepted; anything
//! else returns `PlatformError::Unsupported` instead of producing wrong
//! colors.

use crate::PlatformError;

/// Byte order of multi-byte pixel values as reported by the X server
/// (`image_byte_order` in the connection setup).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByteOrder {
    LsbFirst,
    MsbFirst,
}

/// Description of the X11 root visual and pixmap format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelFormat {
    pub bits_per_pixel: u8,
    pub scanline_pad: u8,
    pub byte_order: ByteOrder,
    pub red_mask: u32,
    pub green_mask: u32,
    pub blue_mask: u32,
}

impl PixelFormat {
    /// Validate the format before using it.
    pub fn validate(&self) -> Result<(), PlatformError> {
        if !matches!(self.bits_per_pixel, 16 | 24 | 32) {
            return Err(PlatformError::Unsupported(format!(
                "unsupported X11 bits-per-pixel: {}",
                self.bits_per_pixel
            )));
        }
        if self.scanline_pad == 0 || !self.scanline_pad.is_multiple_of(8) {
            return Err(PlatformError::Unsupported(format!(
                "unsupported X11 scanline padding: {}",
                self.scanline_pad
            )));
        }
        let bits = self.bits_per_pixel as u32;
        let all = if bits == 32 {
            u32::MAX
        } else {
            (1u32 << bits) - 1
        };
        for (name, mask) in [
            ("red", self.red_mask),
            ("green", self.green_mask),
            ("blue", self.blue_mask),
        ] {
            if mask == 0 || (mask & !all) != 0 {
                return Err(PlatformError::Unsupported(format!(
                    "unsupported X11 {name} mask 0x{mask:x} for {bits} bpp"
                )));
            }
        }
        if (self.red_mask & self.green_mask) != 0
            || (self.red_mask & self.blue_mask) != 0
            || (self.green_mask & self.blue_mask) != 0
        {
            return Err(PlatformError::Unsupported(
                "overlapping X11 color masks".into(),
            ));
        }
        Ok(())
    }

    /// Size in bytes of the buffer for one image of `width` x `height`.
    pub fn buffer_size(&self, width: u32, height: u32) -> Option<usize> {
        let row_bits = (width as usize).checked_mul(self.bits_per_pixel as usize)?;
        let pad = self.scanline_pad as usize;
        let stride_bits = row_bits.div_ceil(pad).checked_mul(pad)?;
        let stride = stride_bits / 8;
        stride.checked_mul(height as usize)
    }
}

fn extract(value: u32, mask: u32) -> u8 {
    let shift = mask.trailing_zeros();
    let bits = mask.count_ones();
    let raw = (value & mask) >> shift;
    if bits >= 8 {
        (raw >> (bits - 8)) as u8
    } else {
        let max = (1u32 << bits) - 1;
        ((raw * 255 + max / 2) / max) as u8
    }
}

fn read_pixel(bytes: &[u8], order: ByteOrder) -> u32 {
    match order {
        ByteOrder::LsbFirst => u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
        ByteOrder::MsbFirst => u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
    }
}

/// Convert an X11 ZPixmap image into tightly packed RGBA8.
pub fn convert_to_rgba(
    data: &[u8],
    width: u32,
    height: u32,
    fmt: &PixelFormat,
) -> Result<Vec<u8>, PlatformError> {
    fmt.validate()?;
    if width == 0 || height == 0 {
        return Err(PlatformError::Other("empty display image".into()));
    }
    let needed = fmt
        .buffer_size(width, height)
        .ok_or_else(|| PlatformError::Other("display image is too large".into()))?;
    if data.len() < needed {
        return Err(PlatformError::Other(format!(
            "X11 image returned {} bytes, expected {needed}",
            data.len()
        )));
    }
    let bpp = fmt.bits_per_pixel as usize;
    let bytes_per_pixel = bpp / 8;
    let stride = fmt
        .buffer_size(width, 1)
        .ok_or_else(|| PlatformError::Other("invalid row size".into()))?;
    let mut out = Vec::with_capacity((width as usize) * (height as usize) * 4);
    for y in 0..height as usize {
        let row = &data[y * stride..y * stride + stride];
        for x in 0..width as usize {
            let start = x * bytes_per_pixel;
            let px = &row[start..start + bytes_per_pixel];
            let value = match bpp {
                16 => match fmt.byte_order {
                    ByteOrder::LsbFirst => u16::from_le_bytes([px[0], px[1]]) as u32,
                    ByteOrder::MsbFirst => u16::from_be_bytes([px[0], px[1]]) as u32,
                },
                24 => match fmt.byte_order {
                    ByteOrder::LsbFirst => {
                        (px[0] as u32) | ((px[1] as u32) << 8) | ((px[2] as u32) << 16)
                    }
                    ByteOrder::MsbFirst => {
                        ((px[0] as u32) << 16) | ((px[1] as u32) << 8) | (px[2] as u32)
                    }
                },
                _ => {
                    let mut b = [0u8; 4];
                    b[..bytes_per_pixel].copy_from_slice(px);
                    read_pixel(&b, fmt.byte_order)
                }
            };
            out.push(extract(value, fmt.red_mask));
            out.push(extract(value, fmt.green_mask));
            out.push(extract(value, fmt.blue_mask));
            out.push(255);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt(bpp: u8, pad: u8, order: ByteOrder, r: u32, g: u32, b: u32) -> PixelFormat {
        PixelFormat {
            bits_per_pixel: bpp,
            scanline_pad: pad,
            byte_order: order,
            red_mask: r,
            green_mask: g,
            blue_mask: b,
        }
    }

    #[test]
    fn rgb565_little_endian() {
        let f = fmt(16, 16, ByteOrder::LsbFirst, 0xf800, 0x07e0, 0x001f);
        // pure red (0xf800), pure green (0x07e0), pure blue (0x001f), white
        let data: Vec<u8> = [0xf800u16, 0x07e0, 0x001f, 0xffff]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let out = convert_to_rgba(&data, 4, 1, &f).unwrap();
        assert_eq!(&out[0..4], &[255, 0, 0, 255]);
        assert_eq!(&out[4..8], &[0, 255, 0, 255]);
        assert_eq!(&out[8..12], &[0, 0, 255, 255]);
        assert_eq!(&out[12..16], &[255, 255, 255, 255]);
    }

    #[test]
    fn truecolor_32_bgrx_and_rgbx() {
        let bgrx = fmt(32, 32, ByteOrder::LsbFirst, 0xff0000, 0xff00, 0xff);
        let pixel = [10u8, 20, 30, 0]; // little endian => 0x001e140a: R=0x1e? masks: red=0x1e, green=0x14, blue=0x0a
        let out = convert_to_rgba(&pixel, 1, 1, &bgrx).unwrap();
        assert_eq!(out, vec![30, 20, 10, 255]);
        let rgbx = fmt(32, 32, ByteOrder::LsbFirst, 0xff, 0xff00, 0xff0000);
        let out = convert_to_rgba(&pixel, 1, 1, &rgbx).unwrap();
        assert_eq!(out, vec![10, 20, 30, 255]);
    }

    #[test]
    fn depth24_in_32_and_row_padding() {
        let f = fmt(32, 32, ByteOrder::LsbFirst, 0xff0000, 0xff00, 0xff);
        // 2x2 image; row stride is 8 bytes (2 px * 4), padding beyond that ignored
        let data = vec![
            0, 0, 255, 0, 0, 255, 0, 0, // row 0: red-ish, green (B=255? handled below)
            255, 0, 0, 0, 255, 255, 255, 0, // row 1
        ];
        let out = convert_to_rgba(&data, 2, 2, &f).unwrap();
        assert_eq!(out.len(), 16);
        assert_eq!(&out[0..4], &[255, 0, 0, 255]);
    }

    #[test]
    fn rows_are_padded_to_scanline_pad() {
        // 1 pixel wide, 16 bpp, 32-bit pad => 4 bytes per row (2 bytes used)
        let f = fmt(16, 32, ByteOrder::LsbFirst, 0xf800, 0x07e0, 0x001f);
        assert_eq!(f.buffer_size(1, 2), Some(8));
        let data = vec![0x00, 0xf8, 0xaa, 0xbb, 0xe0, 0x07, 0xcc, 0xdd];
        let out = convert_to_rgba(&data, 1, 2, &f).unwrap();
        assert_eq!(&out[0..4], &[255, 0, 0, 255]);
        assert_eq!(&out[4..8], &[0, 255, 0, 255]);
    }

    #[test]
    fn big_endian_32bit() {
        let f = fmt(32, 32, ByteOrder::MsbFirst, 0xff0000, 0xff00, 0xff);
        let data = [0x00, 255, 0, 0]; // BE 0x00ff0000 => red
        let out = convert_to_rgba(&data, 1, 1, &f).unwrap();
        assert_eq!(out, vec![255, 0, 0, 255]);
    }

    #[test]
    fn unsupported_and_invalid_rejected() {
        let bad_bpp = fmt(8, 8, ByteOrder::LsbFirst, 0x7, 0x38, 0xc0);
        assert!(convert_to_rgba(&[0; 4], 1, 1, &bad_bpp).is_err());
        let zero_mask = fmt(32, 32, ByteOrder::LsbFirst, 0, 0xff00, 0xff);
        assert!(convert_to_rgba(&[0; 4], 1, 1, &zero_mask).is_err());
        let overlap = fmt(32, 32, ByteOrder::LsbFirst, 0xff00ff, 0xff00, 0xff);
        assert!(convert_to_rgba(&[0; 4], 1, 1, &overlap).is_err());
        let ok = fmt(32, 32, ByteOrder::LsbFirst, 0xff0000, 0xff00, 0xff);
        // Too small buffer for a 2x2 image.
        assert!(convert_to_rgba(&[0; 8], 2, 2, &ok).is_err());
        assert!(convert_to_rgba(&[], 0, 0, &ok).is_err());
    }
}
