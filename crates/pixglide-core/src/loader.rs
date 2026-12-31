use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use crate::codecs::{avif, heif, jxl, raster, svg, webp};
use crate::color::is_srgb_icc_profile;
use crate::exif::extract_jpeg_exif_raw;
use crate::ops::rotate_buffer_90;
use crate::types::{
    ANIM_FRAME_CACHE_MAX_BYTES, ImageBuffer, ImageMetadata, LoadedImage, MAX_INPUT_FILE_BYTES,
    is_writable_overwrite_extension, normalize_ext_lower,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MagicFormat {
    Unknown,
    Avif,
    Heif,
    Webp,
    Jxl,
    Svg,
    Jpeg,
    Png,
    Gif,
    Bmp,
    Tiff,
    Ico,
}

fn sniff_magic(bytes: &[u8], lower_ext: &str) -> MagicFormat {
    if bytes.len() >= 12 {
        if &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
            return MagicFormat::Webp;
        }
        // JPEG XL ISOBMFF container signature
        const JXL_CONTAINER: [u8; 12] = [
            0x00, 0x00, 0x00, 0x0C, 0x4A, 0x58, 0x4C, 0x20, 0x0D, 0x0A, 0x87, 0x0A,
        ];
        if bytes[..12] == JXL_CONTAINER {
            return MagicFormat::Jxl;
        }
        if &bytes[4..8] == b"ftyp" {
            let brand = &bytes[8..12];
            if brand == b"avif" || brand == b"avis" {
                return MagicFormat::Avif;
            }
            if brand == b"heic"
                || brand == b"heix"
                || brand == b"hevc"
                || brand == b"hevx"
                || brand == b"mif1"
                || brand == b"msf1"
            {
                // Scan ISOBMFF compatible brands inside the ftyp box for AVIF/AVIS
                let ftyp_size =
                    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
                let ftyp_end = ftyp_size.min(bytes.len()).min(64);
                let mut off = 16usize;
                while off + 4 <= ftyp_end {
                    let cb = &bytes[off..off + 4];
                    if cb == b"avif" || cb == b"avis" {
                        return MagicFormat::Avif;
                    }
                    off += 4;
                }
                if lower_ext == ".avif" {
                    return MagicFormat::Avif;
                }
                return MagicFormat::Heif;
            }
        }
    }

    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0x0A {
        return MagicFormat::Jxl; // Bare JXL codestream
    }
    if bytes.len() >= 8 && &bytes[0..8] == b"\x89PNG\r\n\x1A\n" {
        return MagicFormat::Png;
    }
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return MagicFormat::Jpeg;
    }
    if bytes.len() >= 6 && (&bytes[0..6] == b"GIF87a" || &bytes[0..6] == b"GIF89a") {
        return MagicFormat::Gif;
    }
    if bytes.len() >= 2 && bytes[0] == b'B' && bytes[1] == b'M' {
        return MagicFormat::Bmp;
    }
    if bytes.len() >= 4
        && ((bytes[0] == b'I' && bytes[1] == b'I' && bytes[2] == 42 && bytes[3] == 0)
            || (bytes[0] == b'M' && bytes[1] == b'M' && bytes[2] == 0 && bytes[3] == 42))
    {
        return MagicFormat::Tiff;
    }
    if bytes.len() >= 4 && bytes[0] == 0 && bytes[1] == 0 && bytes[2] == 1 && bytes[3] == 0 {
        return MagicFormat::Ico;
    }

    match lower_ext {
        ".svg" => MagicFormat::Svg,
        ".jxl" => MagicFormat::Jxl,
        ".avif" => MagicFormat::Avif,
        ".heic" | ".heif" => MagicFormat::Heif,
        ".webp" => MagicFormat::Webp,
        _ => MagicFormat::Unknown,
    }
}

fn read_file_all_bytes(path: &Path) -> Option<(Vec<u8>, u64, i64)> {
    let file = File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    let file_size = meta.len();
    if file_size > MAX_INPUT_FILE_BYTES {
        return None;
    }
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    // Zero disk lock: read all bytes from this single handle with a strict cap, then close immediately.
    let mut bytes = Vec::with_capacity(file_size as usize);
    file.take(MAX_INPUT_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_INPUT_FILE_BYTES {
        return None;
    }
    let actual_size = bytes.len() as u64;
    Some((bytes, actual_size, mtime))
}

fn read_file_header(path: &Path, max_len: usize) -> Option<Vec<u8>> {
    let file = File::open(path).ok()?;
    let mut buf = Vec::with_capacity(max_len);
    file.take(max_len as u64).read_to_end(&mut buf).ok()?;
    Some(buf)
}

fn is_file_writable(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if meta.is_dir() || meta.permissions().readonly() {
        return false;
    }
    OpenOptions::new().write(true).open(path).is_ok()
}

fn path_ext_lower(path: &Path) -> String {
    path.extension()
        .map(|e| normalize_ext_lower(&e.to_string_lossy()))
        .unwrap_or_default()
}

fn path_ext_upper(path: &Path) -> String {
    path.extension()
        .map(|e| format!(".{}", e.to_string_lossy().to_ascii_uppercase()))
        .unwrap_or_default()
}

fn write_file_atomic(dest: &Path, data: &[u8]) -> std::result::Result<(), String> {
    if let Some(parent) = dest.parent()
        && !parent.as_os_str().is_empty()
    {
        let _ = fs::create_dir_all(parent);
    }

    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let pid = std::process::id();

    let mut tmp_path = None;
    let mut tmp_file = None;
    for _ in 0..16 {
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let fname = format!(".pixglide_{pid:x}_{seq:x}.tmp");
        let candidate = match dest.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent.join(&fname),
            _ => Path::new(&fname).to_path_buf(),
        };
        if let Ok(file) = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            tmp_path = Some(candidate);
            tmp_file = Some(file);
            break;
        }
    }

    let (tmp_path, mut file) = match (tmp_path, tmp_file) {
        (Some(p), Some(f)) => (p, f),
        _ => return Err("Failed to create temporary save file".into()),
    };

    let write_res = file.write_all(data).and_then(|_| file.sync_all());
    drop(file);

    if write_res.is_err() {
        let _ = fs::remove_file(&tmp_path);
        return Err("Failed to write image to disk".into());
    }

    replace_file_atomic(&tmp_path, dest)
}

#[cfg(windows)]
fn replace_file_atomic(tmp_path: &Path, dest: &Path) -> std::result::Result<(), String> {
    use windows::Win32::Foundation::{
        ERROR_ACCESS_DENIED, ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION, GetLastError,
    };
    use windows::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
        REPLACEFILE_IGNORE_MERGE_ERRORS, ReplaceFileW,
    };
    use windows::core::PCWSTR;

    let to_wide = |p: &Path| -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        p.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    };

    let w_tmp = to_wide(tmp_path);
    let w_dest = to_wide(dest);
    let dest_exists = dest.exists();

    let mut replaced = false;
    for attempt in 0..5u64 {
        // SAFETY: `w_tmp` and `w_dest` are valid null-terminated UTF-16 paths outliving each Win32 call.
        unsafe {
            if dest_exists {
                if ReplaceFileW(
                    PCWSTR(w_dest.as_ptr()),
                    PCWSTR(w_tmp.as_ptr()),
                    PCWSTR::null(),
                    REPLACEFILE_IGNORE_MERGE_ERRORS,
                    None,
                    None,
                )
                .is_ok()
                {
                    replaced = true;
                    break;
                }
                let err = GetLastError();
                if err != ERROR_SHARING_VIOLATION
                    && err != ERROR_ACCESS_DENIED
                    && err != ERROR_LOCK_VIOLATION
                    && MoveFileExW(
                        PCWSTR(w_tmp.as_ptr()),
                        PCWSTR(w_dest.as_ptr()),
                        MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
                    )
                    .is_ok()
                {
                    replaced = true;
                    break;
                }
            } else if MoveFileExW(
                PCWSTR(w_tmp.as_ptr()),
                PCWSTR(w_dest.as_ptr()),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
            .is_ok()
            {
                replaced = true;
                break;
            }

            let err = GetLastError();
            if err != ERROR_SHARING_VIOLATION
                && err != ERROR_ACCESS_DENIED
                && err != ERROR_LOCK_VIOLATION
            {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(30 * (attempt + 1)));
    }

    if !replaced {
        let _ = fs::remove_file(tmp_path);
        return Err("Failed to replace destination file".into());
    }
    Ok(())
}

#[cfg(not(windows))]
fn replace_file_atomic(tmp_path: &Path, dest: &Path) -> std::result::Result<(), String> {
    if fs::rename(tmp_path, dest).is_err() {
        let _ = fs::remove_file(tmp_path);
        return Err("Failed to replace destination file".into());
    }
    Ok(())
}

/// Loads and decodes any of the 15 supported image formats synchronously
/// (magic-byte first, zero disk file lock, animation frame pre-decode within 32 MiB budget).
pub fn load_image_sync(path: &Path) -> LoadedImage {
    load_image(path, true)
}

/// Decode just the display image for a static filmstrip preview.
pub fn load_preview(path: &Path) -> LoadedImage {
    load_image(path, false)
}

fn load_image(path: &Path, preload_animation: bool) -> LoadedImage {
    let mut out = LoadedImage {
        path: path.to_path_buf(),
        ..LoadedImage::default()
    };

    if !path.exists() {
        out.error = "File not found".into();
        return out;
    }

    let Some((bytes, file_size, mtime)) = read_file_all_bytes(path) else {
        out.error = "Unable to read image file".into();
        return out;
    };

    let lower_ext = path_ext_lower(path);
    let magic = sniff_magic(&bytes, &lower_ext);

    let mut meta = ImageMetadata {
        file_name: path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        file_path: path.to_path_buf(),
        file_size,
        modified_timestamp: mtime,
        ..ImageMetadata::default()
    };

    let decoded_res = match magic {
        MagicFormat::Svg => svg::decode_svg_memory(&bytes),
        MagicFormat::Avif => avif::decode_avif_memory(&bytes),
        MagicFormat::Heif => heif::decode_heif_memory(&bytes, &lower_ext),
        MagicFormat::Webp => webp::decode_webp_memory(&bytes, false),
        MagicFormat::Jxl => jxl::decode_jxl_memory(&bytes),
        MagicFormat::Jpeg => raster::decode_jpeg_memory(&bytes, false),
        MagicFormat::Png => raster::decode_png_memory(&bytes, false),
        MagicFormat::Gif => raster::decode_gif_memory(&bytes),
        MagicFormat::Bmp => raster::decode_bmp_memory(&bytes, false),
        MagicFormat::Tiff => raster::decode_tiff_memory(&bytes, false),
        MagicFormat::Ico => raster::decode_ico_memory(&bytes, false),
        MagicFormat::Unknown => Err(crate::error::PixGlideError::Decode(
            "Unable to open image: unsupported or corrupted file.".into(),
        )),
    };

    let decoded = match decoded_res {
        Ok(d) if !d.image.is_empty() => d,
        Ok(_) => {
            out.error = "Unable to open image.".into();
            return out;
        }
        Err(e) => {
            out.error = e.to_string();
            return out;
        }
    };

    meta.width = decoded.image.width;
    meta.height = decoded.image.height;
    meta.image_format = decoded.image_format;
    meta.color_mode = decoded.color_mode;
    meta.is_animated = decoded.is_animated;
    meta.exif_info = decoded.exif_info;

    if preload_animation && meta.is_animated {
        let (frames, complete) = match magic {
            MagicFormat::Webp => {
                webp::decode_webp_animation_frames(&bytes, ANIM_FRAME_CACHE_MAX_BYTES)
            }
            MagicFormat::Jxl => {
                jxl::decode_jxl_animation_frames(&bytes, ANIM_FRAME_CACHE_MAX_BYTES)
            }
            _ => raster::decode_gif_animation_frames(&bytes, ANIM_FRAME_CACHE_MAX_BYTES),
        };
        out.anim_frames = frames;
        out.anim_frames_complete = complete;
    }

    out.image = decoded.image;
    out.metadata = Some(meta);
    out
}

/// Returns `(true, "")` if `path` can be safely overwritten in place after pixel edits.
pub fn can_overwrite_in_place(path: &Path) -> (bool, String) {
    if !path.exists() {
        return (false, "File not found".into());
    }
    if !is_file_writable(path) {
        return (false, "Read-only file — use Save As".into());
    }
    let lower_ext = path_ext_lower(path);
    if lower_ext == ".svg" {
        return (false, "SVG is a vector format — use Save As".into());
    }
    if !is_writable_overwrite_extension(&lower_ext) {
        let fmt = path_ext_upper(path);
        let trimmed = fmt.trim_start_matches('.');
        return (
            false,
            format!(
                "Cannot overwrite {} — use Save As",
                if trimmed.is_empty() {
                    "this format"
                } else {
                    trimmed
                }
            ),
        );
    }

    let Some(header) = read_file_header(path, 64) else {
        return (false, "Unable to read target file".into());
    };
    let magic = sniff_magic(&header, &lower_ext);
    if matches!(
        magic,
        MagicFormat::Webp | MagicFormat::Gif | MagicFormat::Tiff
    ) {
        let Some((bytes, _, _)) = read_file_all_bytes(path) else {
            return (false, "Unable to read target file".into());
        };
        if magic == MagicFormat::Webp && webp::probe_webp_frame_count(&bytes) > 1 {
            return (false, "Animated image — use Save As".into());
        }
        if magic == MagicFormat::Gif && raster::probe_gif_frame_count(&bytes) > 1 {
            return (false, "Animated image — use Save As".into());
        }
        if magic == MagicFormat::Tiff && raster::probe_tiff_frame_count(&bytes) > 1 {
            return (false, "Multi-page TIFF — use Save As".into());
        }
    }
    (true, String::new())
}

/// Saves a `PBGRA8888` `ImageBuffer` atomically to `dest`
/// (supports PNG, JPG/JPEG/JFIF, WEBP, BMP, TIF/TIFF, GIF, ICO).
/// Preserves sRGB ICC and EXIF metadata from `source_path` when provided.
pub fn save_image_to_path(
    img: &ImageBuffer,
    dest: &Path,
    quality: u8,
    source_path: Option<&Path>,
) -> (bool, String) {
    if img.is_empty() {
        return (false, "No image data to save".into());
    }

    let lower_ext = path_ext_lower(dest);
    if !is_writable_overwrite_extension(&lower_ext) {
        let ext_s = path_ext_upper(dest);
        return (
            false,
            format!(
                "Unsupported output format: {}",
                if ext_s.is_empty() { "(none)" } else { &ext_s }
            ),
        );
    }

    // Preserve sRGB-only ICC and EXIF from source file using metadata-only extractors
    let mut icc_srgb = Vec::new();
    let mut exif_tiff = Vec::new();
    if let Some(src_p) = source_path
        && !src_p.as_os_str().is_empty()
    {
        let src_ext = path_ext_lower(src_p);
        if src_ext != ".svg"
            && let Some((src_bytes, _, _)) = read_file_all_bytes(src_p)
            && !src_bytes.is_empty()
        {
            let smagic = sniff_magic(&src_bytes, &src_ext);
            let (raw_icc, raw_exif) = match smagic {
                MagicFormat::Webp => webp::extract_webp_metadata_only(&src_bytes),
                MagicFormat::Avif => avif::extract_avif_metadata_only(&src_bytes),
                MagicFormat::Heif => heif::extract_heif_metadata_only(&src_bytes),
                MagicFormat::Jxl => jxl::extract_jxl_metadata_only(&src_bytes),
                MagicFormat::Jpeg => (
                    raster::extract_jpeg_icc_profile(&src_bytes),
                    extract_jpeg_exif_raw(&src_bytes),
                ),
                MagicFormat::Png => raster::extract_png_metadata_only(&src_bytes),
                MagicFormat::Tiff => raster::extract_tiff_metadata_only(&src_bytes),
                _ => (Vec::new(), Vec::new()),
            };
            exif_tiff = raw_exif;
            if is_srgb_icc_profile(&raw_icc) {
                icc_srgb = raw_icc;
            }
        }
    }

    let encoded_res = match lower_ext.as_str() {
        ".webp" => webp::encode_webp_bytes(img, false, quality, &icc_srgb, &exif_tiff, false),
        ".jpg" | ".jpeg" | ".jfif" => {
            raster::encode_jpeg_bytes(img, quality, &icc_srgb, &exif_tiff)
        }
        ".png" => raster::encode_png_bytes(img, &icc_srgb, &exif_tiff, false),
        ".bmp" => raster::encode_bmp_bytes(img),
        ".tif" | ".tiff" => raster::encode_tiff_bytes(img, &icc_srgb, false),
        ".gif" => raster::encode_gif_bytes(img, false),
        ".ico" => raster::encode_ico_bytes(img, false),
        _ => Err(crate::error::PixGlideError::Encode(
            "Unsupported output format".into(),
        )),
    };

    let encoded = match encoded_res {
        Ok(b) => b,
        Err(e) => return (false, format!("Failed to save image: {e}")),
    };

    if let Err(err) = write_file_atomic(dest, &encoded) {
        return (false, format!("Failed to save image: {err}"));
    }

    let fname = dest
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    (true, format!("Saved \"{fname}\""))
}

/// Persists a 90° increment rotation to disk losslessly and atomically.
/// Dispatches by actual file magic bytes so misnamed files are rotated safely without format corruption.
pub fn save_rotation_lossless(path: &Path, steps_cw: i32) -> (bool, String) {
    let steps = steps_cw.rem_euclid(4);
    if steps == 0 {
        return (true, "No rotation changes to save".into());
    }

    if !path.exists() {
        return (false, "File not found".into());
    }
    if !is_file_writable(path) {
        return (false, "File is read-only — rotated in view only".into());
    }

    let lower_ext = path_ext_lower(path);
    if lower_ext == ".svg" {
        return (false, "SVG — rotated in view only".into());
    }

    let Some((bytes, _, _)) = read_file_all_bytes(path) else {
        return (false, "Unable to read image for rotation".into());
    };

    let magic = sniff_magic(&bytes, &lower_ext);

    // 1. JPEG: lossless EXIF Orientation patch (zero re-encoding, preserves entropy bytes byte-for-byte)
    if magic == MagicFormat::Jpeg {
        let rotated = match raster::rotate_jpeg_lossless(&bytes, steps) {
            Ok(b) => b,
            Err(e) => return (false, format!("Failed to save JPEG rotation: {e}")),
        };
        if let Err(err) = write_file_atomic(path, &rotated) {
            return (false, format!("Failed to save JPEG rotation: {err}"));
        }
        return (true, "Rotation saved (EXIF orientation)".into());
    }

    // 2. Static WebP: lossless VP8L re-encode in straight BGRA without ICC conversion
    if magic == MagicFormat::Webp {
        let dec = match webp::decode_webp_memory(&bytes, true) {
            Ok(d) => d,
            Err(e) => return (false, format!("Failed to save rotation: {e}")),
        };
        if dec.is_animated {
            return (false, "Animated image — rotated in view only".into());
        }
        let Some(rotated) = rotate_buffer_90(&dec.image, steps) else {
            return (false, "Failed to rotate image buffer".into());
        };
        let encoded = match webp::encode_webp_bytes(
            &rotated,
            true,
            100,
            &dec.icc_profile,
            &dec.raw_exif_tiff,
            true,
        ) {
            Ok(b) => b,
            Err(e) => return (false, format!("Failed to save rotation: {e}")),
        };
        if let Err(err) = write_file_atomic(path, &encoded) {
            return (false, format!("Failed to save rotation: {err}"));
        }
        return (true, "Rotation saved (WebP)".into());
    }

    // 3. PNG / BMP / single-page TIFF: straight BGRA without ICC conversion
    if matches!(
        magic,
        MagicFormat::Png | MagicFormat::Bmp | MagicFormat::Tiff
    ) {
        if magic == MagicFormat::Tiff && raster::probe_tiff_frame_count(&bytes) > 1 {
            return (false, "Multi-page TIFF — rotated in view only".into());
        }
        let dec_res = match magic {
            MagicFormat::Png => raster::decode_png_memory(&bytes, true),
            MagicFormat::Bmp => raster::decode_bmp_memory(&bytes, true),
            MagicFormat::Tiff => raster::decode_tiff_memory(&bytes, true),
            _ => unreachable!(),
        };
        let dec = match dec_res {
            Ok(d) => d,
            Err(e) => return (false, format!("Failed to save rotation: {e}")),
        };
        let Some(rotated) = rotate_buffer_90(&dec.image, steps) else {
            return (false, "Failed to rotate image buffer".into());
        };
        let enc_res = match magic {
            MagicFormat::Png => {
                raster::encode_png_bytes(&rotated, &dec.icc_profile, &dec.raw_exif_tiff, true)
            }
            MagicFormat::Bmp => raster::encode_bmp_bytes(&rotated),
            MagicFormat::Tiff => raster::encode_tiff_bytes(&rotated, &dec.icc_profile, true),
            _ => unreachable!(),
        };
        let encoded = match enc_res {
            Ok(b) => b,
            Err(e) => return (false, format!("Failed to save rotation: {e}")),
        };
        if let Err(err) = write_file_atomic(path, &encoded) {
            return (false, format!("Failed to save rotation: {err}"));
        }
        return (true, format!("Rotation saved ({})", dec.image_format));
    }

    // 4. GIF check for animation message
    if magic == MagicFormat::Gif && raster::probe_gif_frame_count(&bytes) > 1 {
        return (false, "Animated image — rotated in view only".into());
    }

    let fmt = path_ext_upper(path);
    let trimmed = fmt.trim_start_matches('.');
    (
        false,
        format!(
            "{} — rotated in view only",
            if trimmed.is_empty() {
                "Format"
            } else {
                trimmed
            }
        ),
    )
}
