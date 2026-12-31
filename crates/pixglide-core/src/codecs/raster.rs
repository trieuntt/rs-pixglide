use std::io::Cursor;

use gif::{ColorOutput, DecodeOptions, DisposalMethod, MemoryLimit};
use image::ImageDecoder;
use image::codecs::bmp::{BmpDecoder, BmpEncoder};
use jpeg_encoder::{ColorType as JpegColorType, Encoder as JpegEncoder, SamplingFactor};
use tiff::ColorType as TiffColorType;
use tiff::decoder::{Decoder as TiffDecoder, DecodingResult, Limits as TiffLimits};
use tiff::encoder::{
    Compression as TiffCompression, DeflateLevel, TiffEncoder, colortype as tiff_colortype,
};
use tiff::tags::Tag as TiffTag;
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

use crate::codecs::DecodedImage;
use crate::color::apply_icc_to_srgb;
use crate::error::{PixGlideError, Result};
use crate::exif::{
    extract_jpeg_exif_raw, jpeg_app1_insert_offset, normalize_exif_orientation_to_1,
    parse_exif_tiff, patch_jpeg_exif_orientation,
};
use crate::ops::{
    apply_exif_orientation, flatten_alpha_white, premultiply_bgra_inplace, resize_buffer_lanczos3,
    unpremultiply_bgra_to_bgra, unpremultiply_bgra_to_rgba,
};
use crate::types::{
    AnimationFrame, ImageBuffer, MAX_IMAGE_BYTES, MAX_IMAGE_DIMENSION, validate_bgra_dimensions,
};

// ---------------------------------------------------------------------------
// PNG eXIf helper
// ---------------------------------------------------------------------------

/// Extracts raw TIFF EXIF payload from a PNG `eXIf` chunk if present.
pub fn extract_png_exif_raw(png_bytes: &[u8]) -> Vec<u8> {
    if png_bytes.len() < 8 || &png_bytes[..8] != b"\x89PNG\r\n\x1A\n" {
        return Vec::new();
    }
    let mut pos = 8usize;
    while pos + 12 <= png_bytes.len() {
        let len = u32::from_be_bytes([
            png_bytes[pos],
            png_bytes[pos + 1],
            png_bytes[pos + 2],
            png_bytes[pos + 3],
        ]) as usize;
        let ctype = &png_bytes[pos + 4..pos + 8];
        let Some(next) = pos.checked_add(12).and_then(|v| v.checked_add(len)) else {
            break;
        };
        if next > png_bytes.len() {
            break;
        }
        if ctype == b"eXIf" && len >= 8 {
            return png_bytes[pos + 8..pos + 8 + len].to_vec();
        }
        if ctype == b"IEND" {
            break;
        }
        pos = next;
    }
    Vec::new()
}

// ---------------------------------------------------------------------------
// JPEG
// ---------------------------------------------------------------------------

/// Extracts and reassembles an ICC profile from JPEG APP2 (`"ICC_PROFILE\0"`) markers.
pub fn extract_jpeg_icc_profile(jpeg_bytes: &[u8]) -> Vec<u8> {
    if jpeg_bytes.len() < 4 || jpeg_bytes[0] != 0xFF || jpeg_bytes[1] != 0xD8 {
        return Vec::new();
    }

    let mut chunks: [Option<&[u8]>; 256] = [None; 256];
    let mut total_chunks = 0usize;

    let mut pos = 2usize;
    while pos + 4 <= jpeg_bytes.len() {
        if jpeg_bytes[pos] != 0xFF {
            break;
        }
        while pos < jpeg_bytes.len() && jpeg_bytes[pos] == 0xFF {
            pos += 1;
        }
        if pos >= jpeg_bytes.len() {
            break;
        }
        let marker = jpeg_bytes[pos];
        pos += 1;
        if marker == 0xDA || marker == 0xD9 {
            break;
        }
        if marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            continue;
        }
        if pos + 2 > jpeg_bytes.len() {
            break;
        }
        let seg_len = u16::from_be_bytes([jpeg_bytes[pos], jpeg_bytes[pos + 1]]) as usize;
        if seg_len < 2 || pos + seg_len > jpeg_bytes.len() {
            break;
        }

        if marker == 0xE2 && seg_len > 16 && &jpeg_bytes[pos + 2..pos + 14] == b"ICC_PROFILE\0" {
            let seq = jpeg_bytes[pos + 14] as usize;
            let count = jpeg_bytes[pos + 15] as usize;
            if seq >= 1 && count >= 1 && seq <= count {
                total_chunks = count;
                chunks[seq] = Some(&jpeg_bytes[pos + 16..pos + seg_len]);
            }
        }
        pos += seg_len;
    }

    if total_chunks == 0 {
        return Vec::new();
    }
    let mut total_size = 0usize;
    for chunk in &chunks[1..=total_chunks] {
        let Some(data) = chunk else {
            return Vec::new();
        };
        total_size += data.len();
        if total_size > 16 * 1024 * 1024 {
            return Vec::new();
        }
    }

    let mut icc = Vec::with_capacity(total_size);
    for data in chunks[1..=total_chunks].iter().flatten() {
        icc.extend_from_slice(data);
    }
    icc
}

fn inject_jpeg_metadata_segments(jpeg: &mut Vec<u8>, icc_profile: &[u8], exif_tiff: &[u8]) {
    if jpeg.len() < 4 || jpeg[0] != 0xFF || jpeg[1] != 0xD8 {
        return;
    }

    let mut segments = Vec::new();
    if !exif_tiff.is_empty() {
        let norm = normalize_exif_orientation_to_1(exif_tiff);
        if !norm.is_empty() && norm.len() + 8 <= 65535 {
            let seg_len = (norm.len() + 8) as u16;
            segments.push(0xFF);
            segments.push(0xE1);
            segments.extend_from_slice(&seg_len.to_be_bytes());
            segments.extend_from_slice(b"Exif\0\0");
            segments.extend_from_slice(&norm);
        }
    }

    if !icc_profile.is_empty() {
        const MAX_CHUNK: usize = 65533 - 14;
        let num_chunks = icc_profile.len().div_ceil(MAX_CHUNK);
        if (1..=255).contains(&num_chunks) {
            for i in 0..num_chunks {
                let offset = i * MAX_CHUNK;
                let chunk_len = MAX_CHUNK.min(icc_profile.len() - offset);
                let seg_len = (chunk_len + 16) as u16;
                segments.push(0xFF);
                segments.push(0xE2);
                segments.extend_from_slice(&seg_len.to_be_bytes());
                segments.extend_from_slice(b"ICC_PROFILE\0");
                segments.push((i + 1) as u8);
                segments.push(num_chunks as u8);
                segments.extend_from_slice(&icc_profile[offset..offset + chunk_len]);
            }
        }
    }

    if !segments.is_empty() {
        let insert_off = jpeg_app1_insert_offset(jpeg);
        jpeg.splice(insert_off..insert_off, segments);
    }
}

/// Decodes a JPEG byte buffer using pure-Rust `zune-jpeg` with ICC & EXIF handling.
pub fn decode_jpeg_memory(bytes: &[u8], raw_straight_no_icc: bool) -> Result<DecodedImage> {
    if bytes.len() < 3 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return Err(PixGlideError::Decode("Invalid JPEG header.".into()));
    }

    let options = DecoderOptions::default()
        .set_max_width(MAX_IMAGE_DIMENSION as usize)
        .set_max_height(MAX_IMAGE_DIMENSION as usize)
        .jpeg_set_out_colorspace(ColorSpace::BGRA);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    decoder
        .decode_headers()
        .map_err(|e| PixGlideError::Decode(format!("Invalid JPEG headers: {e}")))?;

    let info = decoder
        .info()
        .ok_or_else(|| PixGlideError::Decode("Unable to read JPEG dimensions.".into()))?;
    let width = u32::from(info.width);
    let height = u32::from(info.height);
    if width == 0 || height == 0 || width > MAX_IMAGE_DIMENSION || height > MAX_IMAGE_DIMENSION {
        return Err(PixGlideError::AllocationLimitExceeded);
    }

    let input_cs = decoder.input_colorspace();
    let is_cmyk = matches!(input_cs, Some(ColorSpace::CMYK | ColorSpace::YCCK));

    let mut buf = ImageBuffer::allocate(width, height, false)
        .ok_or(PixGlideError::AllocationLimitExceeded)?;

    if is_cmyk {
        // Re-decode in native CMYK and convert cleanly to BGRA
        let cmyk_opts = DecoderOptions::default()
            .set_max_width(MAX_IMAGE_DIMENSION as usize)
            .set_max_height(MAX_IMAGE_DIMENSION as usize)
            .jpeg_set_out_colorspace(ColorSpace::RGB);
        let mut cmyk_dec = JpegDecoder::new_with_options(ZCursor::new(bytes), cmyk_opts);
        let rgb = cmyk_dec
            .decode()
            .map_err(|e| PixGlideError::Decode(format!("Failed to decode CMYK JPEG: {e}")))?;
        for (dst, src) in buf
            .pixels
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(rgb.as_chunks::<3>().0.iter())
        {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
            dst[3] = 255;
        }
    } else {
        decoder
            .decode_into(&mut buf.pixels)
            .map_err(|e| PixGlideError::Decode(format!("Failed to decode JPEG pixels: {e}")))?;
    }

    let icc_profile = extract_jpeg_icc_profile(bytes);
    if !raw_straight_no_icc && !icc_profile.is_empty() {
        apply_icc_to_srgb(&mut buf, &icc_profile);
    }

    let raw_exif_tiff = extract_jpeg_exif_raw(bytes);
    let ex = parse_exif_tiff(&raw_exif_tiff);
    if (2..=8).contains(&ex.orientation)
        && let Some(oriented) = apply_exif_orientation(&buf, ex.orientation)
    {
        buf = oriented;
    }

    let color_mode = if matches!(input_cs, Some(ColorSpace::Luma)) {
        "Grayscale"
    } else {
        "RGB"
    };

    Ok(DecodedImage {
        image: buf,
        image_format: "JPEG".into(),
        color_mode: color_mode.into(),
        is_animated: false,
        exif_info: ex.summary,
        icc_profile,
        raw_exif_tiff,
    })
}

/// Encodes a `PBGRA8888` buffer to JPEG bytes (4:4:4 at quality >= 90, 4:2:0 otherwise)
/// with optional EXIF & ICC preservation and exact `0xFF 0xD9` EOF.
pub fn encode_jpeg_bytes(
    img: &ImageBuffer,
    quality: u8,
    icc_profile: &[u8],
    exif_tiff: &[u8],
) -> Result<Vec<u8>> {
    if img.is_empty() {
        return Err(PixGlideError::Encode("No image data to save.".into()));
    }
    if img.width > u32::from(u16::MAX) || img.height > u32::from(u16::MAX) {
        return Err(PixGlideError::Encode(
            "Image dimensions exceed JPEG 65535px limit.".into(),
        ));
    }

    let flat_owned = if img.has_alpha {
        Some(
            flatten_alpha_white(img)
                .ok_or_else(|| PixGlideError::Encode("Failed to flatten alpha for JPEG.".into()))?,
        )
    } else {
        None
    };
    let src = flat_owned.as_ref().unwrap_or(img);

    let q = quality.clamp(1, 100);
    let mut out = Vec::new();
    let mut encoder = JpegEncoder::new(&mut out, q);
    if q >= 90 {
        encoder.set_sampling_factor(SamplingFactor::F_1_1);
    } else {
        encoder.set_sampling_factor(SamplingFactor::F_2_2);
    }
    encoder
        .encode(
            &src.pixels,
            src.width as u16,
            src.height as u16,
            JpegColorType::Bgra,
        )
        .map_err(|e| PixGlideError::Encode(format!("JPEG encoding failed: {e}")))?;

    inject_jpeg_metadata_segments(&mut out, icc_profile, exif_tiff);
    Ok(out)
}

/// Losslessly rotates a JPEG by patching its EXIF Orientation tag without re-encoding DCT coefficients.
pub fn rotate_jpeg_lossless(bytes: &[u8], steps_cw: i32) -> Result<Vec<u8>> {
    patch_jpeg_exif_orientation(bytes, steps_cw)
}

// ---------------------------------------------------------------------------
// PNG
// ---------------------------------------------------------------------------

/// Extracts raw ICC & EXIF metadata from PNG bytes without decoding pixels.
pub fn extract_png_metadata_only(bytes: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let exif = extract_png_exif_raw(bytes);
    let mut icc = Vec::new();
    let decoder = png::Decoder::new_with_limits(
        Cursor::new(bytes),
        png::Limits {
            bytes: MAX_IMAGE_BYTES,
        },
    );
    if let Ok(reader) = decoder.read_info()
        && let Some(profile) = &reader.info().icc_profile
    {
        icc = profile.to_vec();
    }
    (icc, exif)
}

/// Decodes a PNG byte buffer into `PBGRA8888` (or straight BGRA when `raw_straight_no_icc == true`).
pub fn decode_png_memory(bytes: &[u8], raw_straight_no_icc: bool) -> Result<DecodedImage> {
    if bytes.is_empty() {
        return Err(PixGlideError::Decode(
            "Unable to open image: file is empty.".into(),
        ));
    }

    let mut decoder = png::Decoder::new_with_limits(
        Cursor::new(bytes),
        png::Limits {
            bytes: MAX_IMAGE_BYTES,
        },
    );
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|e| PixGlideError::Decode(format!("Invalid PNG image: {e}")))?;

    let info = reader.info();
    let width = info.width;
    let height = info.height;
    if !validate_bgra_dimensions(width, height) {
        return Err(PixGlideError::AllocationLimitExceeded);
    }

    let icc_profile = info
        .icc_profile
        .as_ref()
        .map(|p| p.to_vec())
        .unwrap_or_default();

    let out_buf_size = reader
        .output_buffer_size()
        .ok_or(PixGlideError::AllocationLimitExceeded)?;
    if out_buf_size > MAX_IMAGE_BYTES {
        return Err(PixGlideError::AllocationLimitExceeded);
    }

    let mut raw = Vec::new();
    raw.try_reserve_exact(out_buf_size)
        .map_err(|_| PixGlideError::AllocationLimitExceeded)?;
    raw.resize(out_buf_size, 0);
    let frame_info = reader
        .next_frame(&mut raw)
        .map_err(|e| PixGlideError::Decode(format!("Unable to decode PNG frame: {e}")))?;
    let data = &raw[..frame_info.buffer_size()];

    let mut buf =
        ImageBuffer::allocate(width, height, true).ok_or(PixGlideError::AllocationLimitExceeded)?;

    match frame_info.color_type {
        png::ColorType::Rgba => {
            for (dst, src) in buf
                .pixels
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(data.as_chunks::<4>().0.iter())
            {
                dst[0] = src[2]; // B
                dst[1] = src[1]; // G
                dst[2] = src[0]; // R
                dst[3] = src[3]; // A
            }
        }
        png::ColorType::Rgb => {
            for (dst, src) in buf
                .pixels
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(data.as_chunks::<3>().0.iter())
            {
                dst[0] = src[2];
                dst[1] = src[1];
                dst[2] = src[0];
                dst[3] = 255;
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for (dst, src) in buf
                .pixels
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(data.as_chunks::<2>().0.iter())
            {
                dst[0] = src[0];
                dst[1] = src[0];
                dst[2] = src[0];
                dst[3] = src[1];
            }
        }
        png::ColorType::Grayscale => {
            for (dst, &v) in buf
                .pixels
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(data.iter())
            {
                dst[0] = v;
                dst[1] = v;
                dst[2] = v;
                dst[3] = 255;
            }
        }
        png::ColorType::Indexed => {
            return Err(PixGlideError::Decode(
                "Unexpected unexpanded indexed PNG.".into(),
            ));
        }
    }

    if raw_straight_no_icc {
        buf.has_alpha = buf.detect_any_translucent();
    } else {
        premultiply_bgra_inplace(&mut buf);
        if !icc_profile.is_empty() {
            apply_icc_to_srgb(&mut buf, &icc_profile);
        }
    }

    let raw_exif_tiff = extract_png_exif_raw(bytes);
    let mut exif_info = Vec::new();
    if !raw_exif_tiff.is_empty() {
        let ex = parse_exif_tiff(&raw_exif_tiff);
        exif_info = ex.summary;
        if (2..=8).contains(&ex.orientation)
            && let Some(oriented) = apply_exif_orientation(&buf, ex.orientation)
        {
            buf = oriented;
        }
    }

    let color_mode = if buf.has_alpha { "RGBA" } else { "RGB" };
    Ok(DecodedImage {
        image: buf,
        image_format: "PNG".into(),
        color_mode: color_mode.into(),
        is_animated: false,
        exif_info,
        icc_profile,
        raw_exif_tiff,
    })
}

/// Encodes a `PBGRA8888` (or straight BGRA when `input_is_straight == true`) buffer to PNG bytes
/// ending with exact 12-byte IEND chunk, preserving optional ICC (`iCCP`) and EXIF (`eXIf`) chunks.
pub fn encode_png_bytes(
    img: &ImageBuffer,
    icc_profile: &[u8],
    exif_tiff: &[u8],
    input_is_straight: bool,
) -> Result<Vec<u8>> {
    if img.is_empty() {
        return Err(PixGlideError::Encode("No image data to save.".into()));
    }

    let mut info = png::Info::with_size(img.width, img.height);
    info.bit_depth = png::BitDepth::Eight;
    if !icc_profile.is_empty() {
        info.icc_profile = Some(std::borrow::Cow::Borrowed(icc_profile));
    }
    let norm_exif = if !exif_tiff.is_empty() {
        let n = normalize_exif_orientation_to_1(exif_tiff);
        if !n.is_empty() { Some(n) } else { None }
    } else {
        None
    };
    if let Some(ref ex) = norm_exif {
        info.exif_metadata = Some(std::borrow::Cow::Borrowed(ex.as_slice()));
    }

    let pixel_bytes: Vec<u8> = if img.has_alpha {
        info.color_type = png::ColorType::Rgba;
        if input_is_straight {
            let mut rgba = vec![0u8; img.pixels.len()];
            for (dst, src) in rgba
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
            rgba
        } else {
            unpremultiply_bgra_to_rgba(img)
        }
    } else {
        info.color_type = png::ColorType::Rgb;
        let mut rgb = Vec::with_capacity((img.width as usize) * (img.height as usize) * 3);
        for px in img.pixels.as_chunks::<4>().0 {
            rgb.push(px[2]);
            rgb.push(px[1]);
            rgb.push(px[0]);
        }
        rgb
    };

    let mut out = Vec::new();
    {
        let encoder = png::Encoder::with_info(&mut out, info)
            .map_err(|e| PixGlideError::Encode(format!("PNG encoder init error: {e}")))?;
        let mut writer = encoder
            .write_header()
            .map_err(|e| PixGlideError::Encode(format!("PNG header error: {e}")))?;
        writer
            .write_image_data(&pixel_bytes)
            .map_err(|e| PixGlideError::Encode(format!("PNG encode error: {e}")))?;
        writer
            .finish()
            .map_err(|e| PixGlideError::Encode(format!("PNG finalize error: {e}")))?;
    }

    Ok(out)
}

// ---------------------------------------------------------------------------
// BMP
// ---------------------------------------------------------------------------

pub fn decode_bmp_memory(bytes: &[u8], raw_straight_no_icc: bool) -> Result<DecodedImage> {
    let decoder = BmpDecoder::new(Cursor::new(bytes))
        .map_err(|e| PixGlideError::Decode(format!("Invalid BMP image: {e}")))?;
    let (w, h) = decoder.dimensions();
    if !validate_bgra_dimensions(w, h) {
        return Err(PixGlideError::AllocationLimitExceeded);
    }
    let ct = decoder.color_type();
    let total_bytes = decoder.total_bytes();
    if total_bytes > MAX_IMAGE_BYTES as u64 {
        return Err(PixGlideError::AllocationLimitExceeded);
    }
    let total_usize =
        usize::try_from(total_bytes).map_err(|_| PixGlideError::AllocationLimitExceeded)?;
    let mut raw = Vec::new();
    raw.try_reserve_exact(total_usize)
        .map_err(|_| PixGlideError::AllocationLimitExceeded)?;
    raw.resize(total_usize, 0);
    decoder
        .read_image(&mut raw)
        .map_err(|e| PixGlideError::Decode(format!("Unable to decode BMP pixels: {e}")))?;

    let mut buf =
        ImageBuffer::allocate(w, h, false).ok_or(PixGlideError::AllocationLimitExceeded)?;
    match ct {
        image::ColorType::Rgba8 => {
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
        }
        image::ColorType::Rgb8 => {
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
        }
        image::ColorType::L8 => {
            for (dst, &v) in buf.pixels.as_chunks_mut::<4>().0.iter_mut().zip(raw.iter()) {
                dst[0] = v;
                dst[1] = v;
                dst[2] = v;
                dst[3] = 255;
            }
        }
        image::ColorType::La8 => {
            for (dst, src) in buf
                .pixels
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(raw.as_chunks::<2>().0.iter())
            {
                dst[0] = src[0];
                dst[1] = src[0];
                dst[2] = src[0];
                dst[3] = src[1];
            }
            if raw_straight_no_icc {
                buf.has_alpha = buf.detect_any_translucent();
            } else {
                premultiply_bgra_inplace(&mut buf);
            }
        }
        _ => {
            return Err(PixGlideError::Decode(format!(
                "Unsupported BMP color type: {ct:?}"
            )));
        }
    }

    let color_mode = if buf.has_alpha { "RGBA" } else { "RGB" };
    Ok(DecodedImage {
        image: buf,
        image_format: "BMP".into(),
        color_mode: color_mode.into(),
        is_animated: false,
        exif_info: Vec::new(),
        icc_profile: Vec::new(),
        raw_exif_tiff: Vec::new(),
    })
}

pub fn encode_bmp_bytes(img: &ImageBuffer) -> Result<Vec<u8>> {
    if img.is_empty() {
        return Err(PixGlideError::Encode("No image data to save.".into()));
    }
    let flat_owned = if img.has_alpha {
        Some(
            flatten_alpha_white(img)
                .ok_or_else(|| PixGlideError::Encode("Failed to flatten alpha for BMP.".into()))?,
        )
    } else {
        None
    };
    let src = flat_owned.as_ref().unwrap_or(img);

    let mut rgb = Vec::with_capacity((src.width as usize) * (src.height as usize) * 3);
    for px in src.pixels.as_chunks::<4>().0 {
        rgb.push(px[2]);
        rgb.push(px[1]);
        rgb.push(px[0]);
    }

    let mut out = Vec::new();
    let mut encoder = BmpEncoder::new(&mut out);
    encoder
        .encode(&rgb, src.width, src.height, image::ExtendedColorType::Rgb8)
        .map_err(|e| PixGlideError::Encode(format!("BMP encode error: {e}")))?;
    Ok(out)
}

// ---------------------------------------------------------------------------
// TIFF
// ---------------------------------------------------------------------------

pub fn probe_tiff_frame_count(bytes: &[u8]) -> usize {
    let Ok(mut decoder) = TiffDecoder::new(Cursor::new(bytes)) else {
        return 0;
    };
    let mut count = 1usize;
    while decoder.more_images() {
        if decoder.next_image().is_err() {
            break;
        }
        count += 1;
        if count >= 2 {
            // Caller only cares whether > 1 for multi-page guard, but counting up to a sane cap is fine
            if count >= 64 {
                break;
            }
        }
    }
    count
}

pub fn extract_tiff_metadata_only(bytes: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let mut icc = Vec::new();
    if let Ok(mut decoder) = TiffDecoder::new(Cursor::new(bytes))
        && let Ok(bytes_icc) = decoder.get_tag_u8_vec(TiffTag::Unknown(34675))
    {
        icc = bytes_icc;
    }
    (icc, Vec::new())
}

pub fn decode_tiff_memory(bytes: &[u8], raw_straight_no_icc: bool) -> Result<DecodedImage> {
    let mut limits = TiffLimits::default();
    limits.decoding_buffer_size = MAX_IMAGE_BYTES;
    let mut decoder = TiffDecoder::new(Cursor::new(bytes))
        .map_err(|e| PixGlideError::Decode(format!("Invalid TIFF image: {e}")))?
        .with_limits(limits);

    let (w, h) = decoder
        .dimensions()
        .map_err(|e| PixGlideError::Decode(format!("Unable to read TIFF dimensions: {e}")))?;
    if !validate_bgra_dimensions(w, h) {
        return Err(PixGlideError::AllocationLimitExceeded);
    }

    let ct = decoder
        .colortype()
        .map_err(|e| PixGlideError::Decode(format!("Unsupported TIFF color type: {e}")))?;
    let icc_profile = decoder
        .get_tag_u8_vec(TiffTag::Unknown(34675))
        .unwrap_or_default();

    let decoded = decoder
        .read_image()
        .map_err(|e| PixGlideError::Decode(format!("Unable to decode TIFF pixels: {e}")))?;

    let u8_samples: Vec<u8> = match decoded {
        DecodingResult::U8(v) => v,
        DecodingResult::U16(v) => v.into_iter().map(|x| (x >> 8) as u8).collect(),
        DecodingResult::F32(v) => v
            .into_iter()
            .map(|x| (x.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)
            .collect(),
        DecodingResult::F64(v) => v
            .into_iter()
            .map(|x| (x.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)
            .collect(),
        DecodingResult::I8(v) => v.into_iter().map(|x| (i16::from(x) + 128) as u8).collect(),
        DecodingResult::I16(v) => v
            .into_iter()
            .map(|x| ((i32::from(x) + 32768) >> 8) as u8)
            .collect(),
        _ => {
            return Err(PixGlideError::Decode(
                "Unsupported TIFF sample bit depth.".into(),
            ));
        }
    };

    let mut buf =
        ImageBuffer::allocate(w, h, true).ok_or(PixGlideError::AllocationLimitExceeded)?;
    match ct {
        TiffColorType::RGBA(_) => {
            for (dst, src) in buf
                .pixels
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(u8_samples.as_chunks::<4>().0.iter())
            {
                dst[0] = src[2];
                dst[1] = src[1];
                dst[2] = src[0];
                dst[3] = src[3];
            }
        }
        TiffColorType::RGB(_) => {
            for (dst, src) in buf
                .pixels
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(u8_samples.as_chunks::<3>().0.iter())
            {
                dst[0] = src[2];
                dst[1] = src[1];
                dst[2] = src[0];
                dst[3] = 255;
            }
        }
        TiffColorType::Gray(bd) => {
            if bd > 0 && bd < 8 {
                let bd_u = usize::from(bd);
                let mask = (1u8 << bd) - 1;
                let max_val = u32::from(mask);
                let row_bytes = (w as usize * bd_u).div_ceil(8);
                for y in 0..h as usize {
                    let row_start = y * row_bytes;
                    let drow = &mut buf.pixels[y * buf.stride..(y + 1) * buf.stride];
                    for x in 0..w as usize {
                        let bit_pos = x * bd_u;
                        let byte_idx = row_start + (bit_pos >> 3);
                        let bit_shift = 8 - bd_u - (bit_pos & 7);
                        let raw_val = u8_samples
                            .get(byte_idx)
                            .map(|&b| (b >> bit_shift) & mask)
                            .unwrap_or(0);
                        let scaled = ((u32::from(raw_val) * 255 + max_val / 2) / max_val) as u8;
                        let di = x * 4;
                        drow[di] = scaled;
                        drow[di + 1] = scaled;
                        drow[di + 2] = scaled;
                        drow[di + 3] = 255;
                    }
                }
            } else {
                for (dst, &v) in buf
                    .pixels
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(u8_samples.iter())
                {
                    dst[0] = v;
                    dst[1] = v;
                    dst[2] = v;
                    dst[3] = 255;
                }
            }
        }
        TiffColorType::GrayA(_) => {
            for (dst, src) in buf
                .pixels
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(u8_samples.as_chunks::<2>().0.iter())
            {
                dst[0] = src[0];
                dst[1] = src[0];
                dst[2] = src[0];
                dst[3] = src[1];
            }
        }
        TiffColorType::CMYK(_) => {
            for (dst, src) in buf
                .pixels
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(u8_samples.as_chunks::<4>().0.iter())
            {
                let c = f32::from(src[0]) / 255.0;
                let m = f32::from(src[1]) / 255.0;
                let y = f32::from(src[2]) / 255.0;
                let k = f32::from(src[3]) / 255.0;
                dst[2] = ((1.0 - c) * (1.0 - k) * 255.0 + 0.5) as u8;
                dst[1] = ((1.0 - m) * (1.0 - k) * 255.0 + 0.5) as u8;
                dst[0] = ((1.0 - y) * (1.0 - k) * 255.0 + 0.5) as u8;
                dst[3] = 255;
            }
        }
        _ => {
            return Err(PixGlideError::Decode(format!(
                "Unsupported TIFF color type: {ct:?}"
            )));
        }
    }

    if raw_straight_no_icc {
        buf.has_alpha = buf.detect_any_translucent();
    } else {
        premultiply_bgra_inplace(&mut buf);
        if !icc_profile.is_empty() {
            apply_icc_to_srgb(&mut buf, &icc_profile);
        }
    }

    let ex = parse_exif_tiff(bytes);
    if (2..=8).contains(&ex.orientation)
        && let Some(oriented) = apply_exif_orientation(&buf, ex.orientation)
    {
        buf = oriented;
    }

    let color_mode = if buf.has_alpha { "RGBA" } else { "RGB" };
    Ok(DecodedImage {
        image: buf,
        image_format: "TIFF".into(),
        color_mode: color_mode.into(),
        is_animated: false,
        exif_info: ex.summary,
        icc_profile,
        raw_exif_tiff: Vec::new(),
    })
}

pub fn encode_tiff_bytes(
    img: &ImageBuffer,
    icc_profile: &[u8],
    input_is_straight: bool,
) -> Result<Vec<u8>> {
    if img.is_empty() {
        return Err(PixGlideError::Encode("No image data to save.".into()));
    }

    let mut out = Cursor::new(Vec::new());
    let mut encoder = TiffEncoder::new(&mut out)
        .map_err(|e| PixGlideError::Encode(format!("TIFF encoder init error: {e}")))?
        .with_compression(TiffCompression::Deflate(DeflateLevel::default()));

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
        let mut image_enc = encoder
            .new_image::<tiff_colortype::RGBA8>(img.width, img.height)
            .map_err(|e| PixGlideError::Encode(format!("TIFF image error: {e}")))?;
        if !icc_profile.is_empty() {
            let _ = image_enc
                .encoder()
                .write_tag(TiffTag::Unknown(34675), icc_profile);
        }
        image_enc
            .write_data(&rgba)
            .map_err(|e| PixGlideError::Encode(format!("TIFF write error: {e}")))?;
    } else {
        let mut rgb = Vec::with_capacity((img.width as usize) * (img.height as usize) * 3);
        for px in img.pixels.as_chunks::<4>().0 {
            rgb.push(px[2]);
            rgb.push(px[1]);
            rgb.push(px[0]);
        }
        let mut image_enc = encoder
            .new_image::<tiff_colortype::RGB8>(img.width, img.height)
            .map_err(|e| PixGlideError::Encode(format!("TIFF image error: {e}")))?;
        if !icc_profile.is_empty() {
            let _ = image_enc
                .encoder()
                .write_tag(TiffTag::Unknown(34675), icc_profile);
        }
        image_enc
            .write_data(&rgb)
            .map_err(|e| PixGlideError::Encode(format!("TIFF write error: {e}")))?;
    }

    Ok(out.into_inner())
}

// ---------------------------------------------------------------------------
// GIF (static & animated compositor)
// ---------------------------------------------------------------------------

const GIF_MEMORY_LIMIT: MemoryLimit =
    MemoryLimit::Bytes(std::num::NonZeroU64::MIN.saturating_add(MAX_IMAGE_BYTES as u64 - 1));

pub fn probe_gif_frame_count(bytes: &[u8]) -> usize {
    let mut opts = DecodeOptions::new();
    opts.set_color_output(ColorOutput::Indexed);
    opts.skip_frame_decoding(true);
    opts.set_memory_limit(GIF_MEMORY_LIMIT);
    let Ok(mut decoder) = opts.read_info(Cursor::new(bytes)) else {
        return 0;
    };
    let mut count = 0usize;
    while let Ok(Some(_)) = decoder.read_next_frame() {
        count += 1;
        if count >= 2 {
            return count;
        }
    }
    count
}

fn composite_gif_frame_onto_canvas(canvas: &mut ImageBuffer, frame: &gif::Frame<'_>) {
    let cw = canvas.width as usize;
    let ch = canvas.height as usize;
    let fx = usize::from(frame.left);
    let fy = usize::from(frame.top);
    let fw = usize::from(frame.width);
    let fh = usize::from(frame.height);
    let src = &frame.buffer;

    for y in 0..fh {
        let cy = fy + y;
        if cy >= ch {
            break;
        }
        let drow_off = cy * canvas.stride;
        for x in 0..fw {
            let cx = fx + x;
            if cx >= cw {
                break;
            }
            let si = (y * fw + x) * 4;
            if si + 4 > src.len() {
                break;
            }
            let r = src[si];
            let g = src[si + 1];
            let b = src[si + 2];
            let sa = src[si + 3];
            let di = drow_off + cx * 4;
            if sa == 255 {
                canvas.pixels[di] = b;
                canvas.pixels[di + 1] = g;
                canvas.pixels[di + 2] = r;
                canvas.pixels[di + 3] = 255;
            } else if sa > 0 {
                let sa32 = u32::from(sa);
                let inv_a = 255 - sa32;
                let pb = (u32::from(b) * sa32 + 127) / 255;
                let pg = (u32::from(g) * sa32 + 127) / 255;
                let pr = (u32::from(r) * sa32 + 127) / 255;
                canvas.pixels[di] =
                    (pb + (u32::from(canvas.pixels[di]) * inv_a + 127) / 255).min(255) as u8;
                canvas.pixels[di + 1] =
                    (pg + (u32::from(canvas.pixels[di + 1]) * inv_a + 127) / 255).min(255) as u8;
                canvas.pixels[di + 2] =
                    (pr + (u32::from(canvas.pixels[di + 2]) * inv_a + 127) / 255).min(255) as u8;
                canvas.pixels[di + 3] =
                    (sa32 + (u32::from(canvas.pixels[di + 3]) * inv_a + 127) / 255).min(255) as u8;
            }
        }
    }
}

/// Decodes static or first frame of a GIF image (composited onto logical screen canvas).
pub fn decode_gif_memory(bytes: &[u8]) -> Result<DecodedImage> {
    if bytes.is_empty() {
        return Err(PixGlideError::Decode(
            "Unable to open GIF image: file is empty.".into(),
        ));
    }
    let mut opts = DecodeOptions::new();
    opts.set_color_output(ColorOutput::RGBA);
    opts.set_memory_limit(GIF_MEMORY_LIMIT);
    let mut decoder = opts
        .read_info(Cursor::new(bytes))
        .map_err(|e| PixGlideError::Decode(format!("Invalid GIF image: {e}")))?;

    let mut canvas_w = u32::from(decoder.width());
    let mut canvas_h = u32::from(decoder.height());

    let first = decoder
        .read_next_frame()
        .map_err(|e| PixGlideError::Decode(format!("Unable to decode GIF frame: {e}")))?
        .ok_or_else(|| PixGlideError::Decode("GIF contains no frames.".into()))?
        .clone();

    if canvas_w == 0 {
        canvas_w = u32::from(first.width);
    }
    if canvas_h == 0 {
        canvas_h = u32::from(first.height);
    }

    let mut canvas = ImageBuffer::allocate(canvas_w, canvas_h, true)
        .ok_or(PixGlideError::AllocationLimitExceeded)?;
    composite_gif_frame_onto_canvas(&mut canvas, &first);
    canvas.has_alpha = canvas.detect_any_translucent();

    let is_animated = matches!(decoder.read_next_frame(), Ok(Some(_)));
    let color_mode = if canvas.has_alpha { "RGBA" } else { "RGB" };

    Ok(DecodedImage {
        image: canvas,
        image_format: "GIF".into(),
        color_mode: color_mode.into(),
        is_animated,
        exif_info: Vec::new(),
        icc_profile: Vec::new(),
        raw_exif_tiff: Vec::new(),
    })
}

/// Decodes composited frames of an animated GIF up to `max_total_bytes` (default 32 MiB).
/// Returns `(frames, complete)`.
pub fn decode_gif_animation_frames(
    bytes: &[u8],
    max_total_bytes: usize,
) -> (Vec<AnimationFrame>, bool) {
    let mut frames = Vec::new();
    if bytes.is_empty() {
        return (frames, false);
    }

    let mut opts = DecodeOptions::new();
    opts.set_color_output(ColorOutput::RGBA);
    opts.set_memory_limit(GIF_MEMORY_LIMIT);
    let Ok(mut decoder) = opts.read_info(Cursor::new(bytes)) else {
        return (frames, false);
    };

    let mut canvas_w = u32::from(decoder.width());
    let mut canvas_h = u32::from(decoder.height());
    let mut first_frame = None;
    if canvas_w == 0 || canvas_h == 0 {
        let Ok(Some(f)) = decoder.read_next_frame() else {
            return (frames, false);
        };
        let owned = f.clone();
        if canvas_w == 0 {
            canvas_w = u32::from(owned.width);
        }
        if canvas_h == 0 {
            canvas_h = u32::from(owned.height);
        }
        first_frame = Some(owned);
    }
    if canvas_w == 0 || canvas_h == 0 {
        return (frames, false);
    }

    let Some(mut canvas) = ImageBuffer::allocate(canvas_w, canvas_h, true) else {
        return (frames, false);
    };
    let mut saved_prev = canvas.clone();
    let frame_bytes = canvas.byte_size();
    let mut total_bytes = 0usize;
    let mut hit_budget = false;

    loop {
        let next_owned = if let Some(first) = first_frame.take() {
            Some(first)
        } else {
            match decoder.read_next_frame() {
                Ok(Some(f)) => Some(f.clone()),
                _ => None,
            }
        };
        let Some(frame) = next_owned else {
            break;
        };
        if !frames.is_empty() && max_total_bytes > 0 && total_bytes + frame_bytes > max_total_bytes
        {
            hit_budget = true;
            break;
        }

        let disposal = frame.dispose;
        if disposal == DisposalMethod::Previous {
            saved_prev = canvas.clone();
        }

        let raw_delay = u32::from(frame.delay) * 10;
        let delay_ms = if raw_delay <= 10 { 100 } else { raw_delay };

        composite_gif_frame_onto_canvas(&mut canvas, &frame);

        let mut af_img = canvas.clone();
        af_img.has_alpha = af_img.detect_any_translucent();
        total_bytes += af_img.byte_size();
        frames.push(AnimationFrame {
            image: af_img,
            delay_ms,
        });

        match disposal {
            DisposalMethod::Background => {
                let fx = usize::from(frame.left);
                let fy = usize::from(frame.top);
                let fw = usize::from(frame.width);
                let fh = usize::from(frame.height);
                let cw = canvas.width as usize;
                let ch = canvas.height as usize;
                for y in 0..fh {
                    let cy = fy + y;
                    if cy >= ch {
                        break;
                    }
                    let max_x = cw.min(fx + fw);
                    if fx < max_x {
                        let start = cy * canvas.stride + fx * 4;
                        let end = cy * canvas.stride + max_x * 4;
                        canvas.pixels[start..end].fill(0);
                    }
                }
            }
            DisposalMethod::Previous => {
                canvas = saved_prev.clone();
            }
            _ => {}
        }
    }

    (frames, !hit_budget)
}

pub fn encode_gif_bytes(img: &ImageBuffer, input_is_straight: bool) -> Result<Vec<u8>> {
    if img.is_empty() {
        return Err(PixGlideError::Encode("No image data to save.".into()));
    }
    if img.width > u32::from(u16::MAX) || img.height > u32::from(u16::MAX) {
        return Err(PixGlideError::Encode(
            "Image dimensions exceed GIF 65535px limit.".into(),
        ));
    }

    let mut rgba = if input_is_straight || !img.has_alpha {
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
            dst[3] = if img.has_alpha { src[3] } else { 255 };
        }
        v
    } else {
        unpremultiply_bgra_to_rgba(img)
    };

    let w = img.width as u16;
    let h = img.height as u16;
    let frame = gif::Frame::from_rgba_speed(w, h, &mut rgba, 10);

    let mut out = Vec::new();
    {
        let mut encoder = gif::Encoder::new(&mut out, w, h, &[])
            .map_err(|e| PixGlideError::Encode(format!("GIF encoder error: {e}")))?;
        encoder
            .write_frame(&frame)
            .map_err(|e| PixGlideError::Encode(format!("GIF write error: {e}")))?;
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// ICO
// ---------------------------------------------------------------------------

pub fn decode_ico_memory(bytes: &[u8], raw_straight_no_icc: bool) -> Result<DecodedImage> {
    let icon_dir = ico::IconDir::read(Cursor::new(bytes))
        .map_err(|e| PixGlideError::Decode(format!("Invalid ICO file: {e}")))?;

    let best_entry = icon_dir
        .entries()
        .iter()
        .max_by_key(|e| {
            (
                u64::from(e.width()) * u64::from(e.height()),
                e.bits_per_pixel(),
            )
        })
        .ok_or_else(|| PixGlideError::Decode("ICO file contains no entries.".into()))?;

    if !validate_bgra_dimensions(best_entry.width(), best_entry.height()) {
        return Err(PixGlideError::AllocationLimitExceeded);
    }
    // Validate embedded PNG IHDR dimensions before delegating to `ico::decode()` so crafted
    // PNG-in-ICO entries cannot bypass MAX_IMAGE_DIMENSION / MAX_IMAGE_BYTES.
    let entry_data = best_entry.data();
    if entry_data.len() >= 24
        && &entry_data[0..8] == b"\x89PNG\r\n\x1a\n"
        && &entry_data[12..16] == b"IHDR"
    {
        let pw = u32::from_be_bytes([
            entry_data[16],
            entry_data[17],
            entry_data[18],
            entry_data[19],
        ]);
        let ph = u32::from_be_bytes([
            entry_data[20],
            entry_data[21],
            entry_data[22],
            entry_data[23],
        ]);
        if !validate_bgra_dimensions(pw, ph) {
            return Err(PixGlideError::AllocationLimitExceeded);
        }
    }

    let decoded = best_entry
        .decode()
        .map_err(|e| PixGlideError::Decode(format!("Unable to decode ICO entry: {e}")))?;

    let w = decoded.width();
    let h = decoded.height();
    let rgba = decoded.rgba_data();
    let mut buf =
        ImageBuffer::allocate(w, h, true).ok_or(PixGlideError::AllocationLimitExceeded)?;
    for (dst, src) in buf
        .pixels
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(rgba.as_chunks::<4>().0.iter())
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

    let color_mode = if buf.has_alpha { "RGBA" } else { "RGB" };
    Ok(DecodedImage {
        image: buf,
        image_format: "ICO".into(),
        color_mode: color_mode.into(),
        is_animated: false,
        exif_info: Vec::new(),
        icc_profile: Vec::new(),
        raw_exif_tiff: Vec::new(),
    })
}

/// Encodes an `ImageBuffer` to a standard ICO file (resizing to <=256px via Lanczos3 if larger).
/// Uses PNG-in-ICO for 256px frames and 32-bit bottom-up BGRA DIB + 1-bit AND mask for <256px frames.
pub fn encode_ico_bytes(img: &ImageBuffer, input_is_straight: bool) -> Result<Vec<u8>> {
    if img.is_empty() {
        return Err(PixGlideError::Encode("No image data to save.".into()));
    }

    let max_dim = img.width.max(img.height);
    let scaled_owned = if max_dim > 256 {
        let ratio = 256.0 / f64::from(max_dim);
        let nw = ((f64::from(img.width) * ratio).round() as i32).max(1);
        let nh = ((f64::from(img.height) * ratio).round() as i32).max(1);
        Some(
            resize_buffer_lanczos3(img, nw, nh)
                .ok_or_else(|| PixGlideError::Encode("Unable to resize image for ICO.".into()))?,
        )
    } else {
        None
    };
    let scaled = scaled_owned.as_ref().unwrap_or(img);

    let payload = if scaled.width >= 256 || scaled.height >= 256 {
        encode_png_bytes(scaled, &[], &[], input_is_straight)?
    } else {
        let straight_owned = if !input_is_straight && scaled.has_alpha {
            Some(unpremultiply_bgra_to_bgra(scaled))
        } else {
            None
        };
        let bgra = straight_owned.as_deref().unwrap_or(&scaled.pixels);

        let w = scaled.width as usize;
        let h = scaled.height as usize;
        let xor_size = w * h * 4;
        let and_stride = w.div_ceil(32) * 4;
        let and_size = and_stride * h;

        let mut dib = vec![0u8; 40 + xor_size + and_size];
        // BITMAPINFOHEADER (40 bytes, little-endian)
        dib[0..4].copy_from_slice(&40u32.to_le_bytes()); // biSize
        dib[4..8].copy_from_slice(&(w as i32).to_le_bytes()); // biWidth
        dib[8..12].copy_from_slice(&((h * 2) as i32).to_le_bytes()); // biHeight (XOR + AND)
        dib[12..14].copy_from_slice(&1u16.to_le_bytes()); // biPlanes
        dib[14..16].copy_from_slice(&32u16.to_le_bytes()); // biBitCount
        dib[16..20].copy_from_slice(&0u32.to_le_bytes()); // biCompression = BI_RGB
        dib[20..24].copy_from_slice(&((xor_size + and_size) as u32).to_le_bytes()); // biSizeImage

        for y in 0..h {
            let src_y = h - 1 - y;
            let srow = &bgra[src_y * w * 4..(src_y + 1) * w * 4];
            let xor_off = 40 + y * w * 4;
            dib[xor_off..xor_off + w * 4].copy_from_slice(srow);
            for x in 0..w {
                if srow[x * 4 + 3] == 0 {
                    let and_off = 40 + xor_size + y * and_stride + (x >> 3);
                    dib[and_off] |= 0x80u8 >> (x & 7);
                }
            }
        }
        dib
    };

    let mut out = vec![0u8; 22 + payload.len()];
    out[2] = 1; // type = ICO
    out[4] = 1; // count = 1
    out[6] = if scaled.width >= 256 {
        0
    } else {
        scaled.width as u8
    };
    out[7] = if scaled.height >= 256 {
        0
    } else {
        scaled.height as u8
    };
    out[10] = 1; // color planes
    out[12] = 32; // bpp
    out[14..18].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    out[18..22].copy_from_slice(&22u32.to_le_bytes());
    out[22..].copy_from_slice(&payload);
    Ok(out)
}
