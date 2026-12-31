pub mod cache;
pub mod camera;
pub mod codecs;
pub mod color;
pub mod error;
pub mod exif;
pub mod loader;
pub mod natural_sort;
pub mod ops;
pub mod types;

pub use cache::{CacheCallbacks, ImageCacheManager, WorkerPool};
pub use camera::{Camera, Point2D, WheelNavAccumulator};
pub use codecs::DecodedImage;
pub use codecs::avif::{decode_avif_memory, extract_avif_metadata_only, is_avif_decoder_ready};
pub use codecs::heif::{
    decode_heif_memory, extract_heif_metadata_only, is_heif_decoder_ready, is_libheif_dll_ready,
};
pub use codecs::jxl::{
    decode_jxl_animation_frames, decode_jxl_memory, extract_jxl_metadata_only, is_jxl_decoder_ready,
};
pub use codecs::raster::{
    decode_bmp_memory, decode_gif_animation_frames, decode_gif_memory, decode_ico_memory,
    decode_jpeg_memory, decode_png_memory, decode_tiff_memory, encode_bmp_bytes, encode_gif_bytes,
    encode_ico_bytes, encode_jpeg_bytes, encode_png_bytes, encode_tiff_bytes,
    extract_jpeg_icc_profile, extract_png_exif_raw, extract_png_metadata_only,
    extract_tiff_metadata_only, probe_gif_frame_count, probe_tiff_frame_count,
    rotate_jpeg_lossless,
};
pub use codecs::svg::decode_svg_memory;
pub use codecs::webp::{
    decode_webp_animation_frames, decode_webp_memory, encode_webp_bytes,
    extract_webp_metadata_only, probe_webp_frame_count,
};
pub use color::{apply_icc_to_srgb, is_srgb_icc_profile};
pub use error::{PixGlideError, Result};
pub use exif::{
    ExifData, extract_jpeg_exif, extract_jpeg_exif_raw, jpeg_app1_insert_offset,
    normalize_exif_orientation_to_1, orientation_label, parse_exif_tiff,
    patch_jpeg_exif_orientation, rotate_orientation_tag,
};
pub use loader::{
    can_overwrite_in_place, load_image_sync, save_image_to_path, save_rotation_lossless,
};
pub use natural_sort::{natural_compare, scan_directory};
pub use ops::{
    apply_exif_orientation, crop_buffer, flatten_alpha_white, flip_buffer,
    premultiply_bgra_inplace, resize_buffer_lanczos3, rotate_buffer_90, rotated_bounding_size,
    transform_buffer, unpremultiply_bgra_to_bgra, unpremultiply_bgra_to_rgba,
};
pub use types::{
    ANIM_FRAME_CACHE_MAX_BYTES, AnimationFrame, ExifEntry, ImageBuffer, ImageMetadata, LoadedImage,
    MAX_IMAGE_BYTES, MAX_IMAGE_DIMENSION, MAX_INPUT_FILE_BYTES, SUPPORTED_EXTENSIONS,
    WRITABLE_OVERWRITE_EXTENSIONS, format_file_size, is_supported_extension,
    is_writable_overwrite_extension, normalize_ext_lower, validate_bgra_dimensions,
};
