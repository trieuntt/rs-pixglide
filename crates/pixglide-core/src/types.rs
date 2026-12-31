use std::path::PathBuf;

/// Maximum supported image dimension in pixels along either axis.
pub const MAX_IMAGE_DIMENSION: u32 = 32_768;

/// Hard cap on decoded RGBA/BGRA pixel buffer size (1 GiB).
pub const MAX_IMAGE_BYTES: usize = 1024 * 1024 * 1024;

/// RAM budget for pre-decoded animation frames (32 MiB).
pub const ANIM_FRAME_CACHE_MAX_BYTES: usize = 32 * 1024 * 1024;

/// Maximum raw file size read into memory (512 MiB).
pub const MAX_INPUT_FILE_BYTES: u64 = 512 * 1024 * 1024;

/// Validates that `(w, h)` fits within `MAX_IMAGE_DIMENSION`, `MAX_IMAGE_BYTES` (at 4 Bpp BGRA),
/// and Direct2D/WIC `i32::MAX` row stride limits.
#[inline]
pub fn validate_bgra_dimensions(w: u32, h: u32) -> bool {
    if w == 0 || h == 0 || w > MAX_IMAGE_DIMENSION || h > MAX_IMAGE_DIMENSION {
        return false;
    }
    let Some(stride64) = u64::from(w).checked_mul(4) else {
        return false;
    };
    let Some(total64) = stride64.checked_mul(u64::from(h)) else {
        return false;
    };
    total64 > 0 && total64 <= MAX_IMAGE_BYTES as u64 && stride64 <= i32::MAX as u64
}

/// Contiguous 32-bit BGRA pixel buffer (`PBGRA8888`: premultiplied alpha when `has_alpha == true`,
/// or `B, G, R, 0xFF` opaque when `has_alpha == false`).
/// Ready for zero-copy upload to Direct2D `ID2D1Bitmap1`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImageBuffer {
    pub width: u32,
    pub height: u32,
    pub stride: usize,
    pub has_alpha: bool,
    pub pixels: Vec<u8>,
}

impl ImageBuffer {
    /// Returns true if the buffer has zero dimensions or no pixel data.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0 || self.pixels.is_empty()
    }

    /// Returns the total pixel buffer size in bytes.
    #[inline]
    pub fn byte_size(&self) -> usize {
        self.pixels.len()
    }

    /// Allocates a zero-initialized `PBGRA8888` buffer enforcing safety caps
    /// (`MAX_IMAGE_DIMENSION`, `MAX_IMAGE_BYTES`, and `i32::MAX` stride for Direct2D/WIC).
    /// Returns `None` if dimensions are invalid, overflow, exceed safety caps, or fail to allocate.
    pub fn allocate(w: u32, h: u32, has_alpha: bool) -> Option<Self> {
        if !validate_bgra_dimensions(w, h) {
            return None;
        }
        let stride64 = u64::from(w).checked_mul(4)?;
        let total64 = stride64.checked_mul(u64::from(h))?;
        let total = usize::try_from(total64).ok()?;
        let stride = usize::try_from(stride64).ok()?;
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(total).ok()?;
        pixels.resize(total, 0);
        Some(Self {
            width: w,
            height: h,
            stride,
            has_alpha,
            pixels,
        })
    }

    /// Signed-dimension helper mirroring C++ `ImageBuffer::allocate(int w, int h, bool alpha)`
    /// for callers validating external signed integer inputs.
    pub fn allocate_signed(w: i32, h: i32, has_alpha: bool) -> Option<Self> {
        if w <= 0 || h <= 0 {
            return None;
        }
        Self::allocate(w as u32, h as u32, has_alpha)
    }

    /// Scans the alpha channel of every pixel and returns true if any pixel has `A < 255`.
    pub fn detect_any_translucent(&self) -> bool {
        self.pixels.as_chunks::<4>().0.iter().any(|px| px[3] < 255)
    }
}

/// Single key-value EXIF metadata row shown in the Info panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExifEntry {
    pub key: String,
    pub value: String,
}

impl ExifEntry {
    pub fn new(key: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            value: value.into(),
        }
    }
}

/// Display metadata associated with a loaded image.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImageMetadata {
    pub file_name: String,
    pub file_path: PathBuf,
    pub file_size: u64,
    pub width: u32,
    pub height: u32,
    pub image_format: String,
    pub color_mode: String,
    pub modified_timestamp: i64,
    pub is_animated: bool,
    pub exif_info: Vec<ExifEntry>,
}

/// Single decoded animation frame (`PBGRA8888`) and frame display duration in milliseconds.
#[derive(Debug, Clone)]
pub struct AnimationFrame {
    pub image: ImageBuffer,
    pub delay_ms: u32,
}

impl Default for AnimationFrame {
    fn default() -> Self {
        Self {
            image: ImageBuffer::default(),
            delay_ms: 100,
        }
    }
}

/// Complete image load result produced by `load_image_sync`.
#[derive(Debug, Clone, Default)]
pub struct LoadedImage {
    pub path: PathBuf,
    pub image: ImageBuffer,
    pub metadata: Option<ImageMetadata>,
    pub error: String,
    pub anim_frames: Vec<AnimationFrame>,
    pub anim_frames_complete: bool,
}

/// All 15 supported image file extensions (lowercase, with leading dot).
pub const SUPPORTED_EXTENSIONS: [&str; 15] = [
    ".jpg", ".jpeg", ".jfif", ".png", ".webp", ".avif", ".jxl", ".svg", ".bmp", ".tif", ".tiff",
    ".gif", ".ico", ".heic", ".heif",
];

/// The 10 writable/overwritable output file extensions (lowercase, with leading dot).
pub const WRITABLE_OVERWRITE_EXTENSIONS: [&str; 10] = [
    ".png", ".jpg", ".jpeg", ".jfif", ".webp", ".bmp", ".tif", ".tiff", ".gif", ".ico",
];

/// Converts an extension (with or without leading dot) to lowercase ASCII with a leading dot.
pub fn normalize_ext_lower(ext: &str) -> String {
    let trimmed = ext.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with('.') {
        lower
    } else {
        format!(".{lower}")
    }
}

/// Returns true if `ext` (case-insensitive, with or without leading `.`) is one of the 15 supported extensions.
pub fn is_supported_extension(ext: &str) -> bool {
    let lower = normalize_ext_lower(ext);
    SUPPORTED_EXTENSIONS.contains(&lower.as_str())
}

/// Returns true if `ext` (case-insensitive, with or without leading `.`) is one of the 10 writable extensions.
pub fn is_writable_overwrite_extension(ext: &str) -> bool {
    let lower = normalize_ext_lower(ext);
    WRITABLE_OVERWRITE_EXTENSIONS.contains(&lower.as_str())
}

/// Formats a byte count into human-readable units matching PixGlide C++ (`B`, `KB`, `MB`, `GB`).
pub fn format_file_size(num_bytes: u64) -> String {
    if num_bytes < 1024 {
        return format!("{num_bytes} B");
    }
    let kb = num_bytes as f64 / 1024.0;
    if kb < 1024.0 {
        return format!("{kb:.1} KB");
    }
    let mb = kb / 1024.0;
    if mb < 1024.0 {
        return format!("{mb:.2} MB");
    }
    let gb = mb / 1024.0;
    format!("{gb:.2} GB")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allocation_caps_reject_overflow_and_hostile_dimensions() {
        assert!(ImageBuffer::allocate(600_000_000, 1, false).is_none());
        assert!(ImageBuffer::allocate(40_000, 40_000, false).is_none());
        assert!(ImageBuffer::allocate(32_768, 32_768, false).is_none()); // 4 GiB > 1 GiB cap
        assert!(ImageBuffer::allocate_signed(-5, 10, false).is_none());
        assert!(ImageBuffer::allocate(0, 10, false).is_none());

        let ok = ImageBuffer::allocate(64, 32, true).expect("valid allocation");
        assert!(!ok.is_empty());
        assert_eq!(ok.stride, 256);
        assert_eq!(ok.byte_size(), 64 * 32 * 4);
    }

    #[test]
    fn extension_tables_match_15_supported_and_10_writable() {
        assert_eq!(SUPPORTED_EXTENSIONS.len(), 15);
        assert_eq!(WRITABLE_OVERWRITE_EXTENSIONS.len(), 10);
        assert!(is_supported_extension(".JPG"));
        assert!(is_supported_extension("heic"));
        assert!(!is_supported_extension(".CR3"));
        assert!(!is_supported_extension(".dng"));
        assert!(!is_supported_extension(".txt"));
        assert!(is_writable_overwrite_extension(".PNG"));
        assert!(is_writable_overwrite_extension(".webp"));
        assert!(!is_writable_overwrite_extension(".heic"));
        assert!(!is_writable_overwrite_extension(".svg"));
    }

    #[test]
    fn format_file_size_matches_cpp() {
        assert_eq!(format_file_size(0), "0 B");
        assert_eq!(format_file_size(512), "512 B");
        assert_eq!(format_file_size(1536), "1.5 KB");
        assert_eq!(format_file_size(1024 * 1024 * 2), "2.00 MB");
        assert_eq!(format_file_size(1024 * 1024 * 1024 * 3), "3.00 GB");
    }
}
