use std::ffi::{CStr, c_char, c_int, c_uint, c_void};
use std::path::PathBuf;
use std::sync::OnceLock;

use libloading::Library;

use crate::codecs::DecodedImage;
use crate::color::apply_icc_to_srgb;
use crate::error::{PixGlideError, Result};
use crate::exif::parse_exif_tiff;
use crate::ops::premultiply_bgra_inplace;
use crate::types::{ImageBuffer, MAX_IMAGE_DIMENSION, normalize_ext_lower};

fn detect_heif_brand_name(bytes: &[u8], ext_hint: &str) -> String {
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        let brand = &bytes[8..12];
        if brand == b"avif" || brand == b"avis" {
            return "AVIF".into();
        }
        if brand == b"heic" || brand == b"heix" {
            return "HEIC".into();
        }
    }
    let lower = normalize_ext_lower(ext_hint);
    if lower == ".avif" {
        "AVIF".into()
    } else if lower == ".heic" {
        "HEIC".into()
    } else {
        "HEIF".into()
    }
}

// ---------------------------------------------------------------------------
// Encapsulated dynamic `heif.dll` C ABI loader (ADR-003, zero hard import)
// ---------------------------------------------------------------------------

#[repr(C)]
#[derive(Clone, Copy)]
struct HeifError {
    code: c_int,
    subcode: c_int,
    message: *const c_char,
}

const HEIF_ERROR_OK: c_int = 0;
const HEIF_COMPRESSION_HEVC: c_int = 1;
const HEIF_COLORSPACE_RGB: c_int = 1;
const HEIF_CHROMA_INTERLEAVED_RGB: c_int = 10;
const HEIF_CHROMA_INTERLEAVED_RGBA: c_int = 11;
const HEIF_CHANNEL_INTERLEAVED: c_int = 10;

struct LibHeifApi {
    _lib: Library,
    get_version_number: unsafe extern "C" fn() -> c_uint,
    have_decoder_for_format: unsafe extern "C" fn(c_int) -> c_int,
    context_alloc: unsafe extern "C" fn() -> *mut c_void,
    context_free: unsafe extern "C" fn(*mut c_void),
    context_read_from_memory_without_copy:
        unsafe extern "C" fn(*mut c_void, *const c_void, usize, *const c_void) -> HeifError,
    context_get_primary_image_handle:
        unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> HeifError,
    image_handle_release: unsafe extern "C" fn(*const c_void),
    image_handle_get_width: unsafe extern "C" fn(*const c_void) -> c_int,
    image_handle_get_height: unsafe extern "C" fn(*const c_void) -> c_int,
    image_handle_has_alpha_channel: unsafe extern "C" fn(*const c_void) -> c_int,
    image_handle_get_raw_color_profile_size: unsafe extern "C" fn(*const c_void) -> usize,
    image_handle_get_raw_color_profile:
        unsafe extern "C" fn(*const c_void, *mut c_void) -> HeifError,
    image_handle_get_list_of_metadata_block_ids:
        unsafe extern "C" fn(*const c_void, *const c_char, *mut u32, c_int) -> c_int,
    image_handle_get_metadata_size: unsafe extern "C" fn(*const c_void, u32) -> usize,
    image_handle_get_metadata: unsafe extern "C" fn(*const c_void, u32, *mut c_void) -> HeifError,
    decode_image: unsafe extern "C" fn(
        *const c_void,
        *mut *mut c_void,
        c_int,
        c_int,
        *const c_void,
    ) -> HeifError,
    image_release: unsafe extern "C" fn(*const c_void),
    image_get_plane_readonly: unsafe extern "C" fn(*const c_void, c_int, *mut c_int) -> *const u8,
    image_get_width: unsafe extern "C" fn(*const c_void, c_int) -> c_int,
    image_get_height: unsafe extern "C" fn(*const c_void, c_int) -> c_int,
    image_is_premultiplied_alpha: unsafe extern "C" fn(*const c_void) -> c_int,
}

// SAFETY: `LibHeifApi` holds immutable function pointers loaded from `heif.dll` for the lifetime of the process.
unsafe impl Send for LibHeifApi {}
// SAFETY: `LibHeifApi` functions are thread-safe when operating on distinct `heif_context` handles.
unsafe impl Sync for LibHeifApi {}

impl LibHeifApi {
    fn try_load() -> Option<Self> {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Ok(explicit) = std::env::var("PIXGLIDE_HEIF_DLL")
            && !explicit.is_empty()
        {
            candidates.push(PathBuf::from(explicit));
        }
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            candidates.push(dir.join("heif.dll"));
        }
        // Only search explicit env path and exe directory (never CWD) to prevent DLL planting.

        let lib = candidates.into_iter().find_map(|path| {
            // SAFETY: Loading optional `heif.dll` shared library via OS loader.
            unsafe { Library::new(path).ok() }
        })?;

        // SAFETY: Each symbol name and C ABI signature matches `libheif/heif.h` (>= 1.0).
        // All function pointers remain valid because `_lib` is owned by `Self` and stored in a `'static OnceLock`.
        unsafe {
            let get_version_number = *lib.get(b"heif_get_version_number\0").ok()?;
            let have_decoder_for_format = *lib.get(b"heif_have_decoder_for_format\0").ok()?;
            let context_alloc = *lib.get(b"heif_context_alloc\0").ok()?;
            let context_free = *lib.get(b"heif_context_free\0").ok()?;
            let context_read_from_memory_without_copy = *lib
                .get(b"heif_context_read_from_memory_without_copy\0")
                .ok()?;
            let context_get_primary_image_handle =
                *lib.get(b"heif_context_get_primary_image_handle\0").ok()?;
            let image_handle_release = *lib.get(b"heif_image_handle_release\0").ok()?;
            let image_handle_get_width = *lib.get(b"heif_image_handle_get_width\0").ok()?;
            let image_handle_get_height = *lib.get(b"heif_image_handle_get_height\0").ok()?;
            let image_handle_has_alpha_channel =
                *lib.get(b"heif_image_handle_has_alpha_channel\0").ok()?;
            let image_handle_get_raw_color_profile_size = *lib
                .get(b"heif_image_handle_get_raw_color_profile_size\0")
                .ok()?;
            let image_handle_get_raw_color_profile =
                *lib.get(b"heif_image_handle_get_raw_color_profile\0").ok()?;
            let image_handle_get_list_of_metadata_block_ids = *lib
                .get(b"heif_image_handle_get_list_of_metadata_block_IDs\0")
                .ok()?;
            let image_handle_get_metadata_size =
                *lib.get(b"heif_image_handle_get_metadata_size\0").ok()?;
            let image_handle_get_metadata = *lib.get(b"heif_image_handle_get_metadata\0").ok()?;
            let decode_image = *lib.get(b"heif_decode_image\0").ok()?;
            let image_release = *lib.get(b"heif_image_release\0").ok()?;
            let image_get_plane_readonly = *lib.get(b"heif_image_get_plane_readonly\0").ok()?;
            let image_get_width = *lib.get(b"heif_image_get_width\0").ok()?;
            let image_get_height = *lib.get(b"heif_image_get_height\0").ok()?;
            let image_is_premultiplied_alpha =
                *lib.get(b"heif_image_is_premultiplied_alpha\0").ok()?;

            Some(Self {
                _lib: lib,
                get_version_number,
                have_decoder_for_format,
                context_alloc,
                context_free,
                context_read_from_memory_without_copy,
                context_get_primary_image_handle,
                image_handle_release,
                image_handle_get_width,
                image_handle_get_height,
                image_handle_has_alpha_channel,
                image_handle_get_raw_color_profile_size,
                image_handle_get_raw_color_profile,
                image_handle_get_list_of_metadata_block_ids,
                image_handle_get_metadata_size,
                image_handle_get_metadata,
                decode_image,
                image_release,
                image_get_plane_readonly,
                image_get_width,
                image_get_height,
                image_is_premultiplied_alpha,
            })
        }
    }
}

fn libheif() -> Option<&'static LibHeifApi> {
    static API: OnceLock<Option<LibHeifApi>> = OnceLock::new();
    API.get_or_init(LibHeifApi::try_load).as_ref()
}

struct HeifCtxGuard<'a> {
    api: &'a LibHeifApi,
    ptr: *mut c_void,
}
impl Drop for HeifCtxGuard<'_> {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: `self.ptr` was allocated by `heif_context_alloc`.
            unsafe { (self.api.context_free)(self.ptr) };
        }
    }
}

struct HeifHandleGuard<'a> {
    api: &'a LibHeifApi,
    ptr: *mut c_void,
}
impl Drop for HeifHandleGuard<'_> {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: `self.ptr` was obtained from `heif_context_get_primary_image_handle`.
            unsafe { (self.api.image_handle_release)(self.ptr) };
        }
    }
}

struct HeifImageGuard<'a> {
    api: &'a LibHeifApi,
    ptr: *mut c_void,
}
impl Drop for HeifImageGuard<'_> {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: `self.ptr` was obtained from `heif_decode_image`.
            unsafe { (self.api.image_release)(self.ptr) };
        }
    }
}

fn heif_err_msg(err: HeifError) -> String {
    if err.message.is_null() {
        return "codec error".into();
    }
    // SAFETY: `libheif` returns static null-terminated ASCII error strings.
    unsafe { CStr::from_ptr(err.message).to_string_lossy().into_owned() }
}

fn extract_handle_icc_and_exif(api: &LibHeifApi, handle: *const c_void) -> (Vec<u8>, Vec<u8>) {
    let mut icc = Vec::new();
    let mut exif = Vec::new();

    // SAFETY: `handle` is a valid non-null `heif_image_handle`.
    unsafe {
        let icc_size = (api.image_handle_get_raw_color_profile_size)(handle);
        if icc_size > 0 && icc_size < 16 * 1024 * 1024 {
            let mut buf = vec![0u8; icc_size];
            let err =
                (api.image_handle_get_raw_color_profile)(handle, buf.as_mut_ptr().cast::<c_void>());
            if err.code == HEIF_ERROR_OK {
                icc = buf;
            }
        }

        let mut exif_id = 0u32;
        let count = (api.image_handle_get_list_of_metadata_block_ids)(
            handle,
            c"Exif".as_ptr(),
            &mut exif_id,
            1,
        );
        if count == 1 {
            let meta_size = (api.image_handle_get_metadata_size)(handle, exif_id);
            if meta_size > 4 && meta_size < 16 * 1024 * 1024 {
                let mut meta = vec![0u8; meta_size];
                let err = (api.image_handle_get_metadata)(
                    handle,
                    exif_id,
                    meta.as_mut_ptr().cast::<c_void>(),
                );
                if err.code == HEIF_ERROR_OK {
                    let tiff_skip =
                        u32::from_be_bytes([meta[0], meta[1], meta[2], meta[3]]) as usize;
                    let tiff_off = 4usize.saturating_add(tiff_skip);
                    if tiff_off < meta.len() {
                        exif = meta[tiff_off..].to_vec();
                    }
                }
            }
        }
    }

    (icc, exif)
}

fn decode_heif_via_libheif(bytes: &[u8], ext_hint: &str) -> Result<DecodedImage> {
    let api = libheif().ok_or_else(|| {
        PixGlideError::Decode(
            "Unable to open HEIF image: heif.dll codec library is missing.".into(),
        )
    })?;

    // SAFETY: All pointers are validated for null and managed via RAII Drop guards;
    // `bytes` outlives `ctx` for `read_from_memory_without_copy`.
    unsafe {
        let ctx_ptr = (api.context_alloc)();
        if ctx_ptr.is_null() {
            return Err(PixGlideError::Decode(
                "Unable to allocate HEIF decoder context.".into(),
            ));
        }
        let ctx = HeifCtxGuard { api, ptr: ctx_ptr };

        let err = (api.context_read_from_memory_without_copy)(
            ctx.ptr,
            bytes.as_ptr().cast::<c_void>(),
            bytes.len(),
            std::ptr::null(),
        );
        if err.code != HEIF_ERROR_OK {
            return Err(PixGlideError::Decode(format!(
                "Unable to open HEIF image: {}",
                heif_err_msg(err)
            )));
        }

        let mut raw_handle: *mut c_void = std::ptr::null_mut();
        let err = (api.context_get_primary_image_handle)(ctx.ptr, &mut raw_handle);
        if err.code != HEIF_ERROR_OK || raw_handle.is_null() {
            return Err(PixGlideError::Decode(format!(
                "Unable to read primary HEIF image: {}",
                heif_err_msg(err)
            )));
        }
        let handle = HeifHandleGuard {
            api,
            ptr: raw_handle,
        };

        let handle_w = (api.image_handle_get_width)(handle.ptr);
        let handle_h = (api.image_handle_get_height)(handle.ptr);
        if handle_w <= 0
            || handle_h <= 0
            || !crate::types::validate_bgra_dimensions(handle_w as u32, handle_h as u32)
        {
            return Err(PixGlideError::AllocationLimitExceeded);
        }

        let (icc_profile, raw_exif_tiff) = extract_handle_icc_and_exif(api, handle.ptr);
        let exif_info = if !raw_exif_tiff.is_empty() {
            parse_exif_tiff(&raw_exif_tiff).summary
        } else {
            Vec::new()
        };

        let has_alpha = (api.image_handle_has_alpha_channel)(handle.ptr) != 0;
        let mut raw_img: *mut c_void = std::ptr::null_mut();
        let err = (api.decode_image)(
            handle.ptr,
            &mut raw_img,
            HEIF_COLORSPACE_RGB,
            if has_alpha {
                HEIF_CHROMA_INTERLEAVED_RGBA
            } else {
                HEIF_CHROMA_INTERLEAVED_RGB
            },
            std::ptr::null(),
        );
        if err.code != HEIF_ERROR_OK || raw_img.is_null() {
            return Err(PixGlideError::Decode(format!(
                "Unable to decode HEIF pixels: {}",
                heif_err_msg(err)
            )));
        }
        let himg = HeifImageGuard { api, ptr: raw_img };

        let mut src_stride: c_int = 0;
        let src_data =
            (api.image_get_plane_readonly)(himg.ptr, HEIF_CHANNEL_INTERLEAVED, &mut src_stride);
        let w = (api.image_get_width)(himg.ptr, HEIF_CHANNEL_INTERLEAVED);
        let h = (api.image_get_height)(himg.ptr, HEIF_CHANNEL_INTERLEAVED);
        let bpp: usize = if has_alpha { 4 } else { 3 };
        if src_data.is_null() || w <= 0 || h <= 0 || src_stride <= 0 {
            return Err(PixGlideError::Decode(
                "Decoded HEIF image has invalid dimensions.".into(),
            ));
        }

        let wu = w as u32;
        let hu = h as u32;
        let stride_u = src_stride as usize;
        let min_row_bytes = (wu as usize)
            .checked_mul(bpp)
            .ok_or(PixGlideError::AllocationLimitExceeded)?;
        if wu > crate::types::MAX_IMAGE_DIMENSION
            || hu > crate::types::MAX_IMAGE_DIMENSION
            || stride_u < min_row_bytes
        {
            return Err(PixGlideError::AllocationLimitExceeded);
        }
        let total_src_bytes = stride_u
            .checked_mul(hu as usize)
            .ok_or(PixGlideError::AllocationLimitExceeded)?;
        if total_src_bytes > isize::MAX as usize {
            return Err(PixGlideError::AllocationLimitExceeded);
        }

        let mut buf = ImageBuffer::allocate(wu, hu, has_alpha)
            .ok_or(PixGlideError::AllocationLimitExceeded)?;
        let src_slice = std::slice::from_raw_parts(src_data, total_src_bytes);

        if has_alpha {
            let mut any_translucent = false;
            for y in 0..hu as usize {
                let srow = &src_slice[y * stride_u..y * stride_u + (wu as usize) * 4];
                let drow = &mut buf.pixels[y * buf.stride..(y + 1) * buf.stride];
                for (dst, src) in drow
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(srow.as_chunks::<4>().0.iter())
                {
                    dst[0] = src[2]; // B
                    dst[1] = src[1]; // G
                    dst[2] = src[0]; // R
                    dst[3] = src[3]; // A
                    if src[3] < 255 {
                        any_translucent = true;
                    }
                }
            }
            if (api.image_is_premultiplied_alpha)(himg.ptr) != 0 {
                buf.has_alpha = any_translucent;
            } else {
                premultiply_bgra_inplace(&mut buf);
            }
        } else {
            for y in 0..hu as usize {
                let srow = &src_slice[y * stride_u..y * stride_u + (wu as usize) * 3];
                let drow = &mut buf.pixels[y * buf.stride..(y + 1) * buf.stride];
                for (dst, src) in drow
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(srow.as_chunks::<3>().0.iter())
                {
                    dst[0] = src[2]; // B
                    dst[1] = src[1]; // G
                    dst[2] = src[0]; // R
                    dst[3] = 255;
                }
            }
        }

        if !icc_profile.is_empty() {
            apply_icc_to_srgb(&mut buf, &icc_profile);
        }

        let color_mode = if buf.has_alpha { "RGBA" } else { "RGB" };
        Ok(DecodedImage {
            image: buf,
            image_format: detect_heif_brand_name(bytes, ext_hint),
            color_mode: color_mode.into(),
            is_animated: false,
            exif_info,
            icc_profile,
            raw_exif_tiff,
        })
    }
}

// ---------------------------------------------------------------------------
// Windows WIC fallback for HEIC/HEIF when `heif.dll` is not shipped
// ---------------------------------------------------------------------------

#[cfg(windows)]
fn decode_heif_via_wic(bytes: &[u8], ext_hint: &str) -> Result<DecodedImage> {
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, CLSID_WICImagingFactory2, GUID_WICPixelFormat32bppPBGRA,
        IWICImagingFactory, WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom,
        WICDecodeMetadataCacheOnDemand,
    };
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    };

    struct ComGuard(bool);
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: Matches successful `CoInitializeEx` on this thread.
                unsafe { CoUninitialize() };
            }
        }
    }

    // SAFETY: Standard Windows COM & WIC memory stream decoding; all COM interfaces are RAII-managed by `windows` crate.
    unsafe {
        let com_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let _guard = ComGuard(com_ok);

        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory2, None, CLSCTX_INPROC_SERVER)
                .or_else(|_| CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER))
                .map_err(|_| {
                    PixGlideError::Decode("Unable to initialize Windows Imaging Component.".into())
                })?;

        let stream = factory
            .CreateStream()
            .map_err(|_| PixGlideError::Decode("Unable to create WIC memory stream.".into()))?;
        stream
            .InitializeFromMemory(bytes)
            .map_err(|_| PixGlideError::Decode("Unable to bind WIC memory stream.".into()))?;

        let decoder = factory
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
            .map_err(|_| {
                PixGlideError::Decode(
                    "Unable to open HEIF image: install HEVC/HEIF extension or place heif.dll next to PixGlide.exe."
                        .into(),
                )
            })?;

        let frame = decoder
            .GetFrame(0)
            .map_err(|_| PixGlideError::Decode("Unable to decode HEIF frame via WIC.".into()))?;

        let mut w = 0u32;
        let mut h = 0u32;
        frame
            .GetSize(&mut w, &mut h)
            .map_err(|_| PixGlideError::Decode("Unable to read HEIF dimensions via WIC.".into()))?;
        if w == 0 || h == 0 || w > MAX_IMAGE_DIMENSION || h > MAX_IMAGE_DIMENSION {
            return Err(PixGlideError::AllocationLimitExceeded);
        }

        let converter = factory
            .CreateFormatConverter()
            .map_err(|_| PixGlideError::Decode("Unable to create WIC format converter.".into()))?;
        converter
            .Initialize(
                &frame,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .map_err(|_| PixGlideError::Decode("Unable to convert HEIF pixels via WIC.".into()))?;

        let mut buf =
            ImageBuffer::allocate(w, h, true).ok_or(PixGlideError::AllocationLimitExceeded)?;
        converter
            .CopyPixels(std::ptr::null(), buf.stride as u32, &mut buf.pixels)
            .map_err(|_| PixGlideError::Decode("Unable to copy HEIF pixels via WIC.".into()))?;
        buf.has_alpha = buf.detect_any_translucent();

        let color_mode = if buf.has_alpha { "RGBA" } else { "RGB" };
        Ok(DecodedImage {
            image: buf,
            image_format: detect_heif_brand_name(bytes, ext_hint),
            color_mode: color_mode.into(),
            is_animated: false,
            exif_info: Vec::new(),
            icc_profile: Vec::new(),
            raw_exif_tiff: Vec::new(),
        })
    }
}

#[cfg(not(windows))]
fn decode_heif_via_wic(_bytes: &[u8], _ext_hint: &str) -> Result<DecodedImage> {
    Err(PixGlideError::Decode(
        "Unable to open HEIF image: heif.dll codec library is missing.".into(),
    ))
}

/// Returns `true` if dynamic `heif.dll` is loaded and reports HEVC decoder support.
pub fn is_libheif_dll_ready() -> bool {
    let Some(api) = libheif() else {
        return false;
    };
    // SAFETY: Querying version & decoder capability on loaded `heif.dll`.
    unsafe {
        (api.get_version_number)() >= 0x0100_0000
            && (api.have_decoder_for_format)(HEIF_COMPRESSION_HEVC) != 0
    }
}

/// Returns `true` if HEIF decoding is available (via dynamic `heif.dll` or Windows WIC).
pub fn is_heif_decoder_ready() -> bool {
    if is_libheif_dll_ready() {
        return true;
    }
    #[cfg(windows)]
    {
        // WIC is always present on Windows 10/11 as the runtime fallback
        true
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Extracts ICC profile and EXIF TIFF payload from HEIF bytes via dynamic `heif.dll` if loaded.
pub fn extract_heif_metadata_only(bytes: &[u8]) -> (Vec<u8>, Vec<u8>) {
    if bytes.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let Some(api) = libheif() else {
        return (Vec::new(), Vec::new());
    };
    // SAFETY: Mirrors `decode_heif_via_libheif` with RAII guards.
    unsafe {
        let ctx_ptr = (api.context_alloc)();
        if ctx_ptr.is_null() {
            return (Vec::new(), Vec::new());
        }
        let ctx = HeifCtxGuard { api, ptr: ctx_ptr };
        let err = (api.context_read_from_memory_without_copy)(
            ctx.ptr,
            bytes.as_ptr().cast::<c_void>(),
            bytes.len(),
            std::ptr::null(),
        );
        if err.code != HEIF_ERROR_OK {
            return (Vec::new(), Vec::new());
        }
        let mut raw_handle: *mut c_void = std::ptr::null_mut();
        let err = (api.context_get_primary_image_handle)(ctx.ptr, &mut raw_handle);
        if err.code != HEIF_ERROR_OK || raw_handle.is_null() {
            return (Vec::new(), Vec::new());
        }
        let handle = HeifHandleGuard {
            api,
            ptr: raw_handle,
        };
        extract_handle_icc_and_exif(api, handle.ptr)
    }
}

/// Decodes a HEIC/HEIF image from memory: prefers dynamic `heif.dll` (out-of-the-box HEVC),
/// falling back cleanly to Windows WIC if `heif.dll` is not present.
pub fn decode_heif_memory(bytes: &[u8], ext_hint: &str) -> Result<DecodedImage> {
    if bytes.is_empty() {
        return Err(PixGlideError::Decode(
            "Unable to open HEIF/AVIF image: file is empty.".into(),
        ));
    }

    if libheif().is_some() {
        match decode_heif_via_libheif(bytes, ext_hint) {
            Ok(decoded) => return Ok(decoded),
            Err(libheif_err) => {
                // Only fall back to WIC if WIC can decode it; otherwise preserve clear error
                if let Ok(wic_decoded) = decode_heif_via_wic(bytes, ext_hint) {
                    return Ok(wic_decoded);
                }
                return Err(libheif_err);
            }
        }
    }

    decode_heif_via_wic(bytes, ext_hint)
}
