use std::io::Cursor;

use image_webp::{ColorType as WebpColorType, EncoderParams, WebPDecoder, WebPEncoder};

use crate::codecs::DecodedImage;
use crate::color::{apply_icc_to_srgb, is_srgb_icc_profile};
use crate::error::{PixGlideError, Result};
use crate::exif::{normalize_exif_orientation_to_1, parse_exif_tiff};
use crate::ops::{apply_exif_orientation, premultiply_bgra_inplace, unpremultiply_bgra_to_rgba};
use crate::types::{AnimationFrame, ImageBuffer, MAX_IMAGE_BYTES, MAX_IMAGE_DIMENSION};

/// Probes the frame count of a WebP file (> 1 means animated).
pub fn probe_webp_frame_count(bytes: &[u8]) -> usize {
    if bytes.is_empty() {
        return 0;
    }
    let Ok(decoder) = WebPDecoder::new(Cursor::new(bytes)) else {
        return 0;
    };
    if decoder.is_animated() {
        decoder.num_frames() as usize
    } else {
        1
    }
}

/// Extracts ICC profile and EXIF TIFF payload from WebP without decoding pixels.
pub fn extract_webp_metadata_only(bytes: &[u8]) -> (Vec<u8>, Vec<u8>) {
    if bytes.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let Ok(mut decoder) = WebPDecoder::new(Cursor::new(bytes)) else {
        return (Vec::new(), Vec::new());
    };
    let icc = decoder.icc_profile().ok().flatten().unwrap_or_default();
    let exif = decoder.exif_metadata().ok().flatten().unwrap_or_default();
    (icc, exif)
}

fn rgba_or_rgb_to_bgra_buffer(
    raw: &[u8],
    width: u32,
    height: u32,
    has_alpha: bool,
    raw_straight_no_icc: bool,
) -> Result<ImageBuffer> {
    let mut buf = ImageBuffer::allocate(width, height, has_alpha)
        .ok_or(PixGlideError::AllocationLimitExceeded)?;
    if has_alpha {
        for (dst, src) in buf
            .pixels
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(raw.as_chunks::<4>().0.iter())
        {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
            dst[3] = src[3];
        }
        if raw_straight_no_icc {
            buf.has_alpha = buf.detect_any_translucent();
        } else {
            premultiply_bgra_inplace(&mut buf);
        }
    } else {
        for (dst, src) in buf
            .pixels
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(raw.as_chunks::<3>().0.iter())
        {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
            dst[3] = 255;
        }
        buf.has_alpha = false;
    }
    Ok(buf)
}

/// Decodes a static or first-frame WebP image from memory using pure-Rust `image-webp`.
pub fn decode_webp_memory(bytes: &[u8], raw_straight_no_icc: bool) -> Result<DecodedImage> {
    if bytes.is_empty() {
        return Err(PixGlideError::Decode(
            "Unable to open WebP image: file is empty.".into(),
        ));
    }

    let mut decoder = WebPDecoder::new(Cursor::new(bytes))
        .map_err(|e| PixGlideError::Decode(format!("Unable to open WebP image: {e}")))?;
    decoder.set_memory_limit(MAX_IMAGE_BYTES);

    let (w, h) = decoder.dimensions();
    if !crate::types::validate_bgra_dimensions(w, h) {
        return Err(PixGlideError::AllocationLimitExceeded);
    }

    let is_animated = decoder.is_animated() && decoder.num_frames() > 1;
    let has_alpha = decoder.has_alpha();
    let icc_profile = decoder.icc_profile().ok().flatten().unwrap_or_default();
    let raw_exif_tiff = decoder.exif_metadata().ok().flatten().unwrap_or_default();

    let (orientation, exif_info) = if !raw_exif_tiff.is_empty() {
        let parsed = parse_exif_tiff(&raw_exif_tiff);
        (parsed.orientation, parsed.summary)
    } else {
        (1, Vec::new())
    };

    let bpp = if has_alpha { 4usize } else { 3usize };
    let buf_len = (w as usize)
        .checked_mul(h as usize)
        .and_then(|v| v.checked_mul(bpp))
        .ok_or(PixGlideError::AllocationLimitExceeded)?;
    if buf_len > MAX_IMAGE_BYTES {
        return Err(PixGlideError::AllocationLimitExceeded);
    }

    let mut raw = Vec::new();
    raw.try_reserve_exact(buf_len)
        .map_err(|_| PixGlideError::AllocationLimitExceeded)?;
    raw.resize(buf_len, 0);
    if is_animated {
        decoder
            .read_frame(&mut raw)
            .map_err(|e| PixGlideError::Decode(format!("Unable to decode WebP frame: {e}")))?;
    } else {
        decoder
            .read_image(&mut raw)
            .map_err(|e| PixGlideError::Decode(format!("Unable to decode WebP image: {e}")))?;
    }

    let mut buf = rgba_or_rgb_to_bgra_buffer(&raw, w, h, has_alpha, raw_straight_no_icc)?;

    if !raw_straight_no_icc && !icc_profile.is_empty() {
        apply_icc_to_srgb(&mut buf, &icc_profile);
    }

    if !is_animated
        && (2..=8).contains(&orientation)
        && let Some(oriented) = apply_exif_orientation(&buf, orientation)
    {
        buf = oriented;
    }

    let color_mode = if buf.has_alpha { "RGBA" } else { "RGB" };
    Ok(DecodedImage {
        image: buf,
        image_format: "WEBP".into(),
        color_mode: color_mode.into(),
        is_animated,
        exif_info,
        icc_profile,
        raw_exif_tiff,
    })
}

/// Decodes composited frames of an animated WebP up to `max_total_bytes` (default 32 MiB).
/// Returns `(frames, complete)`.
pub fn decode_webp_animation_frames(
    bytes: &[u8],
    max_total_bytes: usize,
) -> (Vec<AnimationFrame>, bool) {
    let mut frames = Vec::new();
    if bytes.is_empty() {
        return (frames, false);
    }

    let Ok(mut decoder) = WebPDecoder::new(Cursor::new(bytes)) else {
        return (frames, false);
    };
    decoder.set_memory_limit(MAX_IMAGE_BYTES);

    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || w > MAX_IMAGE_DIMENSION || h > MAX_IMAGE_DIMENSION {
        return (frames, false);
    }

    let has_alpha = decoder.has_alpha();
    let icc_profile = decoder.icc_profile().ok().flatten().unwrap_or_default();
    let apply_icc = !icc_profile.is_empty() && !is_srgb_icc_profile(&icc_profile);

    let frame_bytes = match (w as usize)
        .checked_mul(h as usize)
        .and_then(|v| v.checked_mul(4))
    {
        Some(n) if n > 0 && n <= MAX_IMAGE_BYTES => n,
        _ => return (frames, false),
    };

    let bpp = if has_alpha { 4usize } else { 3usize };
    let mut raw = vec![0u8; (w as usize) * (h as usize) * bpp];
    let num_frames = decoder.num_frames().max(1);
    let mut total_bytes = 0usize;
    let mut hit_budget = false;

    for _ in 0..num_frames {
        if !frames.is_empty() && max_total_bytes > 0 && total_bytes + frame_bytes > max_total_bytes
        {
            hit_budget = true;
            break;
        }
        let Ok(duration_ms) = decoder.read_frame(&mut raw) else {
            break;
        };
        let delay_ms = if duration_ms <= 10 { 100 } else { duration_ms };
        let Ok(mut img) = rgba_or_rgb_to_bgra_buffer(&raw, w, h, has_alpha, false) else {
            hit_budget = true;
            break;
        };
        if apply_icc {
            apply_icc_to_srgb(&mut img, &icc_profile);
        }
        total_bytes += img.byte_size();
        frames.push(AnimationFrame {
            image: img,
            delay_ms,
        });
    }

    (frames, !hit_budget)
}

/// Encodes a `PBGRA8888` (or straight BGRA when `input_is_straight == true`) buffer to WebP bytes
/// with optional ICC and normalized EXIF preservation.
pub fn encode_webp_bytes(
    img: &ImageBuffer,
    lossless: bool,
    quality: u8,
    icc_profile: &[u8],
    exif_tiff: &[u8],
    input_is_straight: bool,
) -> Result<Vec<u8>> {
    if img.is_empty() {
        return Err(PixGlideError::Encode("No image data to save.".into()));
    }

    let mut out = Vec::new();
    let mut encoder = WebPEncoder::new(&mut out);

    let mut params = EncoderParams::default();
    params.use_lossy = !lossless;
    params.lossy_quality = quality.clamp(1, 100);
    encoder.set_params(params);

    if !icc_profile.is_empty() {
        encoder.set_icc_profile(icc_profile.to_vec());
    }
    if !exif_tiff.is_empty() {
        encoder.set_exif_metadata(normalize_exif_orientation_to_1(exif_tiff));
    }

    if img.has_alpha {
        let rgba = if input_is_straight {
            let mut v = vec![0u8; img.pixels.len()];
            for (dst, src) in v
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(img.pixels.as_chunks::<4>().0.iter())
            {
                dst[0] = src[2];
                dst[1] = src[1];
                dst[2] = src[0];
                dst[3] = src[3];
            }
            v
        } else {
            unpremultiply_bgra_to_rgba(img)
        };
        encoder
            .encode(&rgba, img.width, img.height, WebpColorType::Rgba8)
            .map_err(|e| PixGlideError::Encode(format!("WebP encoding failed: {e}")))?;
    } else {
        let mut rgb = Vec::with_capacity((img.width as usize) * (img.height as usize) * 3);
        for px in img.pixels.as_chunks::<4>().0 {
            rgb.push(px[2]);
            rgb.push(px[1]);
            rgb.push(px[0]);
        }
        encoder
            .encode(&rgb, img.width, img.height, WebpColorType::Rgb8)
            .map_err(|e| PixGlideError::Encode(format!("WebP encoding failed: {e}")))?;
    }

    Ok(out)
}
