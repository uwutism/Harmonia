//! Pure-Rust image container validation, aspect-preserving square crop math,
//! bilinear RGBA resizing, and stored-DEFLATE PNG encoding shared across
//! Harmonia server, Desktop, and Android clients.

use std::fmt;

pub const MAX_PLAYLIST_ARTWORK_UPLOAD_BYTES: usize = 10 * 1024 * 1024;
pub const DEFAULT_PLAYLIST_ARTWORK_SIZE: u32 = 512;
pub const MAX_PLAYLIST_ARTWORK_DIM: u32 = 8192;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtworkFormat {
    Png,
    Jpeg,
    Webp,
}

impl ArtworkFormat {
    pub fn mime_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArtworkImageInfo {
    pub format: ArtworkFormat,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SquareCropRegion {
    pub x: u32,
    pub y: u32,
    pub size: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArtworkValidationError {
    Empty,
    FileTooLarge { size_bytes: usize, max_bytes: usize },
    UnsupportedFormat,
    CorruptImage(&'static str),
    DimensionsOutOfRange { width: u32, height: u32 },
    InvalidBuffer,
}

impl fmt::Display for ArtworkValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "Image payload is empty"),
            Self::FileTooLarge {
                size_bytes,
                max_bytes,
            } => write!(
                f,
                "Image exceeds maximum upload size ({} bytes > {} bytes)",
                size_bytes, max_bytes
            ),
            Self::UnsupportedFormat => write!(f, "Only PNG, JPEG, and WebP images are supported"),
            Self::CorruptImage(reason) => write!(f, "Corrupted image data: {}", reason),
            Self::DimensionsOutOfRange { width, height } => write!(
                f,
                "Image dimensions {}x{} are invalid or exceed {}px limit",
                width, height, MAX_PLAYLIST_ARTWORK_DIM
            ),
            Self::InvalidBuffer => write!(f, "Invalid RGBA pixel buffer"),
        }
    }
}

impl std::error::Error for ArtworkValidationError {}

/// Validates size, signature, container framing, and dimensions for PNG/JPEG/WebP uploads.
pub fn inspect_image_bytes(bytes: &[u8]) -> Result<ArtworkImageInfo, ArtworkValidationError> {
    if bytes.is_empty() {
        return Err(ArtworkValidationError::Empty);
    }
    if bytes.len() > MAX_PLAYLIST_ARTWORK_UPLOAD_BYTES {
        return Err(ArtworkValidationError::FileTooLarge {
            size_bytes: bytes.len(),
            max_bytes: MAX_PLAYLIST_ARTWORK_UPLOAD_BYTES,
        });
    }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        inspect_png(bytes)
    } else if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        inspect_jpeg(bytes)
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        inspect_webp(bytes)
    } else {
        Err(ArtworkValidationError::UnsupportedFormat)
    }
}

fn validate_dims(width: u32, height: u32) -> Result<(), ArtworkValidationError> {
    if width == 0
        || height == 0
        || width > MAX_PLAYLIST_ARTWORK_DIM
        || height > MAX_PLAYLIST_ARTWORK_DIM
    {
        return Err(ArtworkValidationError::DimensionsOutOfRange { width, height });
    }
    Ok(())
}

fn inspect_png(bytes: &[u8]) -> Result<ArtworkImageInfo, ArtworkValidationError> {
    let mut offset = 8usize;
    let mut width = 0u32;
    let mut height = 0u32;
    let mut saw_ihdr = false;
    let mut saw_idat = false;
    let mut saw_iend = false;
    let mut first_idat_checked = false;

    while offset < bytes.len() {
        if offset + 12 > bytes.len() {
            return Err(ArtworkValidationError::CorruptImage(
                "truncated PNG chunk header",
            ));
        }
        let len = u32::from_be_bytes([
            bytes[offset],
            bytes[offset + 1],
            bytes[offset + 2],
            bytes[offset + 3],
        ]) as usize;
        let kind = &bytes[offset + 4..offset + 8];
        let data_start = offset + 8;
        let Some(data_end) = data_start.checked_add(len) else {
            return Err(ArtworkValidationError::CorruptImage(
                "PNG chunk length overflow",
            ));
        };
        let Some(next_offset) = data_end.checked_add(4) else {
            return Err(ArtworkValidationError::CorruptImage(
                "PNG chunk CRC overflow",
            ));
        };
        if next_offset > bytes.len() {
            return Err(ArtworkValidationError::CorruptImage(
                "truncated PNG chunk body",
            ));
        }
        let data = &bytes[data_start..data_end];
        if !saw_ihdr {
            if kind != b"IHDR" || len != 13 {
                return Err(ArtworkValidationError::CorruptImage(
                    "missing valid PNG IHDR",
                ));
            }
            width = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
            height = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
            validate_dims(width, height)?;
            let bit_depth = data[8];
            let color_type = data[9];
            if !matches!(bit_depth, 1 | 2 | 4 | 8 | 16) || !matches!(color_type, 0 | 2 | 3 | 4 | 6)
            {
                return Err(ArtworkValidationError::CorruptImage(
                    "unsupported PNG header flags",
                ));
            }
            saw_ihdr = true;
        } else if kind == b"IDAT" {
            if len == 0 {
                return Err(ArtworkValidationError::CorruptImage("empty PNG IDAT chunk"));
            }
            if !first_idat_checked {
                first_idat_checked = true;
                if len >= 2 {
                    let cmf = data[0];
                    let flg = data[1];
                    if (cmf & 0x0F) != 8 || (((cmf as u16) << 8) | (flg as u16)) % 31 != 0 {
                        return Err(ArtworkValidationError::CorruptImage(
                            "invalid zlib stream in PNG",
                        ));
                    }
                }
            }
            saw_idat = true;
        } else if kind == b"IEND" {
            if len != 0 {
                return Err(ArtworkValidationError::CorruptImage(
                    "non-empty PNG IEND chunk",
                ));
            }
            saw_iend = true;
            break;
        }
        offset = next_offset;
    }

    if !saw_ihdr || !saw_idat || !saw_iend {
        return Err(ArtworkValidationError::CorruptImage(
            "incomplete PNG chunks",
        ));
    }

    Ok(ArtworkImageInfo {
        format: ArtworkFormat::Png,
        width,
        height,
    })
}

fn inspect_jpeg(bytes: &[u8]) -> Result<ArtworkImageInfo, ArtworkValidationError> {
    let mut pos = 2usize;
    let mut dims: Option<(u32, u32)> = None;
    let mut saw_sos = false;

    while pos < bytes.len() {
        while pos < bytes.len() && bytes[pos] != 0xFF {
            pos += 1;
        }
        while pos < bytes.len() && bytes[pos] == 0xFF {
            pos += 1;
        }
        if pos >= bytes.len() {
            break;
        }
        let marker = bytes[pos];
        pos += 1;

        if marker == 0x00 || (0xD0..=0xD8).contains(&marker) {
            continue;
        }
        if marker == 0xD9 {
            break;
        }
        if pos + 2 > bytes.len() {
            return Err(ArtworkValidationError::CorruptImage(
                "truncated JPEG marker segment",
            ));
        }
        let seg_len = u16::from_be_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        if seg_len < 2 || pos + seg_len > bytes.len() {
            return Err(ArtworkValidationError::CorruptImage(
                "invalid JPEG segment length",
            ));
        }

        let is_sof = matches!(
            marker,
            0xC0 | 0xC1
                | 0xC2
                | 0xC3
                | 0xC5
                | 0xC6
                | 0xC7
                | 0xC9
                | 0xCA
                | 0xCB
                | 0xCD
                | 0xCE
                | 0xCF
        );
        if is_sof {
            if seg_len < 7 {
                return Err(ArtworkValidationError::CorruptImage(
                    "truncated JPEG SOF frame",
                ));
            }
            let h = u16::from_be_bytes([bytes[pos + 3], bytes[pos + 4]]) as u32;
            let w = u16::from_be_bytes([bytes[pos + 5], bytes[pos + 6]]) as u32;
            validate_dims(w, h)?;
            dims = Some((w, h));
        } else if marker == 0xDA {
            saw_sos = true;
            pos += seg_len;
            break;
        }
        pos += seg_len;
    }

    let (width, height) = dims.ok_or(ArtworkValidationError::CorruptImage(
        "missing JPEG frame dimensions",
    ))?;
    if !saw_sos || pos >= bytes.len() {
        return Err(ArtworkValidationError::CorruptImage(
            "missing JPEG scan data",
        ));
    }
    Ok(ArtworkImageInfo {
        format: ArtworkFormat::Jpeg,
        width,
        height,
    })
}

fn inspect_webp(bytes: &[u8]) -> Result<ArtworkImageInfo, ArtworkValidationError> {
    if bytes.len() < 30 {
        return Err(ArtworkValidationError::CorruptImage(
            "truncated WebP header",
        ));
    }
    let riff_size = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
    if riff_size < 12 || riff_size + 8 > bytes.len() {
        return Err(ArtworkValidationError::CorruptImage(
            "truncated WebP RIFF container",
        ));
    }

    let chunk_id = &bytes[12..16];
    let chunk_size = u32::from_le_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]) as usize;
    if 20 + chunk_size > bytes.len() {
        return Err(ArtworkValidationError::CorruptImage("truncated WebP chunk"));
    }
    let payload = &bytes[20..20 + chunk_size];

    let (width, height) = if chunk_id == b"VP8 " {
        if payload.len() < 10 || payload[3] != 0x9D || payload[4] != 0x01 || payload[5] != 0x2A {
            return Err(ArtworkValidationError::CorruptImage("invalid VP8 keyframe"));
        }
        let w = (u16::from_le_bytes([payload[6], payload[7]]) & 0x3FFF) as u32;
        let h = (u16::from_le_bytes([payload[8], payload[9]]) & 0x3FFF) as u32;
        (w, h)
    } else if chunk_id == b"VP8L" {
        if payload.len() < 5 || payload[0] != 0x2F {
            return Err(ArtworkValidationError::CorruptImage("invalid VP8L header"));
        }
        let b1 = payload[1] as u32;
        let b2 = payload[2] as u32;
        let b3 = payload[3] as u32;
        let b4 = payload[4] as u32;
        let w = 1 + (b1 | ((b2 & 0x3F) << 8));
        let h = 1 + ((b2 >> 6) | (b3 << 2) | ((b4 & 0x0F) << 10));
        (w, h)
    } else if chunk_id == b"VP8X" {
        if payload.len() < 10 {
            return Err(ArtworkValidationError::CorruptImage("invalid VP8X header"));
        }
        let w = 1 + (payload[4] as u32 | ((payload[5] as u32) << 8) | ((payload[6] as u32) << 16));
        let h = 1 + (payload[7] as u32 | ((payload[8] as u32) << 8) | ((payload[9] as u32) << 16));
        (w, h)
    } else {
        return Err(ArtworkValidationError::UnsupportedFormat);
    };

    validate_dims(width, height)?;
    Ok(ArtworkImageInfo {
        format: ArtworkFormat::Webp,
        width,
        height,
    })
}

/// Computes a centered square crop region inside an image of `width` x `height`.
pub fn center_square_crop(
    width: u32,
    height: u32,
) -> Result<SquareCropRegion, ArtworkValidationError> {
    validate_dims(width, height)?;
    let size = width.min(height);
    let x = (width - size) / 2;
    let y = (height - size) / 2;
    Ok(SquareCropRegion { x, y, size })
}

/// Maps normalized crop coordinates `[0..1]` into clamped integer pixels inside `width` x `height`.
/// `norm_center_x` and `norm_center_y` specify the normalized crop box top-left or zoom factor safely.
pub fn normalized_square_crop(
    width: u32,
    height: u32,
    norm_x: f32,
    norm_y: f32,
    norm_scale: f32,
) -> Result<SquareCropRegion, ArtworkValidationError> {
    validate_dims(width, height)?;
    let min_dim = width.min(height);
    let scale = if norm_scale.is_finite() {
        norm_scale.clamp(0.15, 1.0)
    } else {
        1.0
    };
    let size = ((min_dim as f32) * scale)
        .round()
        .clamp(1.0, min_dim as f32) as u32;
    let max_x = width.saturating_sub(size);
    let max_y = height.saturating_sub(size);
    let x = ((max_x as f32) * norm_x.clamp(0.0, 1.0))
        .round()
        .clamp(0.0, max_x as f32) as u32;
    let y = ((max_y as f32) * norm_y.clamp(0.0, 1.0))
        .round()
        .clamp(0.0, max_y as f32) as u32;
    Ok(SquareCropRegion { x, y, size })
}

/// Aspect-preserving crop & bilinear RGBA resize producing a `target_size x target_size` RGBA buffer.
pub fn crop_and_resize_rgba(
    src_rgba: &[u8],
    src_w: u32,
    src_h: u32,
    crop: SquareCropRegion,
    target_size: u32,
) -> Result<Vec<u8>, ArtworkValidationError> {
    validate_dims(src_w, src_h)?;
    if target_size == 0 || target_size > 2048 {
        return Err(ArtworkValidationError::DimensionsOutOfRange {
            width: target_size,
            height: target_size,
        });
    }
    let expected_len = (src_w as usize)
        .checked_mul(src_h as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or(ArtworkValidationError::InvalidBuffer)?;
    if src_rgba.len() != expected_len
        || crop.size == 0
        || crop.x + crop.size > src_w
        || crop.y + crop.size > src_h
    {
        return Err(ArtworkValidationError::InvalidBuffer);
    }

    let mut out = vec![0u8; (target_size as usize) * (target_size as usize) * 4];
    let ratio = crop.size as f32 / target_size as f32;

    for dy in 0..target_size {
        let sy = (crop.y as f32 + (dy as f32 + 0.5) * ratio - 0.5)
            .clamp(crop.y as f32, (crop.y + crop.size - 1) as f32);
        let y0 = sy.floor() as u32;
        let y1 = (y0 + 1).min(crop.y + crop.size - 1);
        let wy = sy - y0 as f32;

        for dx in 0..target_size {
            let sx = (crop.x as f32 + (dx as f32 + 0.5) * ratio - 0.5)
                .clamp(crop.x as f32, (crop.x + crop.size - 1) as f32);
            let x0 = sx.floor() as u32;
            let x1 = (x0 + 1).min(crop.x + crop.size - 1);
            let wx = sx - x0 as f32;

            let i00 = ((y0 * src_w + x0) as usize) * 4;
            let i10 = ((y0 * src_w + x1) as usize) * 4;
            let i01 = ((y1 * src_w + x0) as usize) * 4;
            let i11 = ((y1 * src_w + x1) as usize) * 4;
            let dst = ((dy * target_size + dx) as usize) * 4;

            for c in 0..4 {
                let p00 = src_rgba[i00 + c] as f32;
                let p10 = src_rgba[i10 + c] as f32;
                let p01 = src_rgba[i01 + c] as f32;
                let p11 = src_rgba[i11 + c] as f32;
                let top = p00 + (p10 - p00) * wx;
                let bot = p01 + (p11 - p01) * wx;
                out[dst + c] = (top + (bot - top) * wy).round().clamp(0.0, 255.0) as u8;
            }
        }
    }

    Ok(out)
}

/// Encodes an RGBA8 buffer (`width * height * 4` bytes) into a standard PNG using
/// stored (uncompressed) zlib DEFLATE blocks, zero external dependencies.
pub fn encode_rgba_png(
    rgba: &[u8],
    width: u32,
    height: u32,
) -> Result<Vec<u8>, ArtworkValidationError> {
    validate_dims(width, height)?;
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or(ArtworkValidationError::InvalidBuffer)?;
    if rgba.len() != expected {
        return Err(ArtworkValidationError::InvalidBuffer);
    }

    let row_bytes = (width as usize) * 4;
    let raw_scanlines_len = (row_bytes + 1) * (height as usize);
    let mut raw_scanlines = Vec::with_capacity(raw_scanlines_len);
    for row in rgba.chunks_exact(row_bytes) {
        raw_scanlines.push(0u8); // PNG filter type 0 (None)
        raw_scanlines.extend_from_slice(row);
    }

    let adler = adler32(&raw_scanlines);
    let mut zlib = Vec::with_capacity(raw_scanlines.len() + 64);
    zlib.push(0x78); // CMF: DEFLATE, 32K window
    zlib.push(0x01); // FLG: no dict, check bits ((0x7801 % 31) == 0)

    let chunks: Vec<&[u8]> = if raw_scanlines.is_empty() {
        vec![&[]]
    } else {
        raw_scanlines.chunks(65_535).collect()
    };
    for (idx, block) in chunks.iter().enumerate() {
        let is_last = idx + 1 == chunks.len();
        zlib.push(if is_last { 0x01 } else { 0x00 });
        let len = block.len() as u16;
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(block);
    }
    zlib.extend_from_slice(&adler.to_be_bytes());

    let mut png = Vec::with_capacity(64 + zlib.len());
    png.extend_from_slice(b"\x89PNG\r\n\x1a\n");

    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8; // bit depth
    ihdr[9] = 6; // RGBA
    ihdr[10] = 0; // compression
    ihdr[11] = 0; // filter
    ihdr[12] = 0; // non-interlaced
    write_png_chunk(&mut png, b"IHDR", &ihdr);
    write_png_chunk(&mut png, b"IDAT", &zlib);
    write_png_chunk(&mut png, b"IEND", &[]);
    Ok(png)
}

/// Crops `src_rgba` to a square `crop` region, resizes cleanly to `target_size`, and encodes PNG.
pub fn crop_resize_encode_png(
    src_rgba: &[u8],
    src_w: u32,
    src_h: u32,
    crop: SquareCropRegion,
    target_size: u32,
) -> Result<Vec<u8>, ArtworkValidationError> {
    let resized = crop_and_resize_rgba(src_rgba, src_w, src_h, crop, target_size)?;
    encode_rgba_png(&resized, target_size, target_size)
}

fn write_png_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32_png(kind, data);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn adler32(data: &[u8]) -> u32 {
    const MOD_ADLER: u32 = 65_521;
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for &byte in data {
        a = (a + byte as u32) % MOD_ADLER;
        b = (b + a) % MOD_ADLER;
    }
    (b << 16) | a
}

fn crc32_png(kind: &[u8; 4], data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in kind.iter().chain(data.iter()) {
        crc ^= byte as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_crop_resize_and_validate_png_roundtrip() {
        // 8x4 gradient RGBA buffer -> center 4x4 crop -> scale to 16x16 PNG
        let mut rgba = vec![0u8; 8 * 4 * 4];
        for y in 0..4u32 {
            for x in 0..8u32 {
                let idx = ((y * 8 + x) * 4) as usize;
                rgba[idx] = (x * 32) as u8;
                rgba[idx + 1] = (y * 64) as u8;
                rgba[idx + 2] = 200;
                rgba[idx + 3] = 255;
            }
        }
        let crop = normalized_square_crop(8, 4, 0.5, 0.0, 1.0).unwrap();
        assert_eq!(
            crop,
            SquareCropRegion {
                x: 2,
                y: 0,
                size: 4
            }
        );
        let png = crop_resize_encode_png(&rgba, 8, 4, crop, 16).unwrap();
        let info = inspect_image_bytes(&png).unwrap();
        assert_eq!(info.format, ArtworkFormat::Png);
        assert_eq!(info.width, 16);
        assert_eq!(info.height, 16);
    }

    #[test]
    fn validator_rejects_corrupt_empty_and_unsupported_inputs() {
        assert_eq!(inspect_image_bytes(&[]), Err(ArtworkValidationError::Empty));
        assert_eq!(
            inspect_image_bytes(b"<svg><rect/></svg>"),
            Err(ArtworkValidationError::UnsupportedFormat)
        );
        assert!(matches!(
            inspect_image_bytes(b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0DIHDRcorrupt"),
            Err(ArtworkValidationError::CorruptImage(_))
        ));

        let mut jpeg = vec![
            0xFF, 0xD8, // SOI
            0xFF, 0xC0, 0x00, 0x09, 0x08, 0x00, 0x40, 0x00, 0x60, 0x01, 0x01, // SOF0 96x64
            0xFF, 0xDA, 0x00, 0x04, 0x00, 0x00, // SOS header
            0x12, 0x34, 0xFF, 0xD9, // scan + EOI
        ];
        let j_info = inspect_image_bytes(&jpeg).unwrap();
        assert_eq!(j_info.format, ArtworkFormat::Jpeg);
        assert_eq!((j_info.width, j_info.height), (96, 64));

        jpeg.truncate(8);
        assert!(matches!(
            inspect_image_bytes(&jpeg),
            Err(ArtworkValidationError::CorruptImage(_))
        ));
    }
}
