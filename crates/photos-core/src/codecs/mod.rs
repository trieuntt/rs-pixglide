pub mod avif;
pub mod heif;
pub mod jxl;
pub mod raster;
pub mod svg;
pub mod webp;

use crate::types::{ExifEntry, ImageBuffer};

/// Unified result returned by individual format decoders.
#[derive(Debug, Clone, Default)]
pub struct DecodedImage {
    pub image: ImageBuffer,
    pub image_format: String,
    pub color_mode: String,
    pub is_animated: bool,
    pub exif_info: Vec<ExifEntry>,
    pub icc_profile: Vec<u8>,
    pub raw_exif_tiff: Vec<u8>,
}
