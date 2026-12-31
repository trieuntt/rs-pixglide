use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use pixglide_core::{
    CacheCallbacks, ImageBuffer, ImageCacheManager, WorkerPool, can_overwrite_in_place,
    decode_jpeg_memory, decode_svg_memory, encode_jpeg_bytes, encode_png_bytes,
    extract_png_metadata_only, is_avif_decoder_ready, is_heif_decoder_ready, is_jxl_decoder_ready,
    load_image_sync, rotate_jpeg_lossless, save_image_to_path, save_rotation_lossless,
};

struct TempDir {
    dir: PathBuf,
}

impl TempDir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self { dir }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        if let Ok(rd) = fs::read_dir(&self.dir) {
            for entry in rd.flatten() {
                if let Ok(meta) = entry.metadata() {
                    let mut perms = meta.permissions();
                    #[allow(clippy::permissions_set_readonly_false)]
                    perms.set_readonly(false);
                    let _ = fs::set_permissions(entry.path(), perms);
                }
            }
        }
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn make_test_image(w: u32, h: u32, b: u8, g: u8, r: u8, a: u8) -> ImageBuffer {
    let mut img = ImageBuffer::allocate(w, h, a < 255).expect("allocate test image");
    for px in img.pixels.as_chunks_mut::<4>().0 {
        px[0] = b;
        px[1] = g;
        px[2] = r;
        px[3] = a;
    }
    img
}

// ---------------------------------------------------------------------------
// Smoke parity (test_smoke.cpp)
// ---------------------------------------------------------------------------

#[test]
fn smoke_codecs_link_and_initialize() {
    assert!(is_jxl_decoder_ready());
    assert!(is_avif_decoder_ready());
    assert!(is_heif_decoder_ready());

    let svg = decode_svg_memory(
        br#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"></svg>"#,
    )
    .expect("decode simple svg");
    assert_eq!(svg.image.width, 1024);
    assert_eq!(svg.image.height, 1024);
}

// ---------------------------------------------------------------------------
// Codecs & Loader parity (test_codecs_and_loader.cpp)
// ---------------------------------------------------------------------------

#[test]
fn round_trip_all_seven_save_formats_and_unicode_path() {
    let td = TempDir::new("pixglide_rs_codec_rt_ảnh");
    let src = make_test_image(64, 48, 30, 140, 220, 255);

    for ext in [".png", ".jpg", ".webp", ".bmp", ".tif", ".gif", ".ico"] {
        let dest = td.dir.join(format!("mẫu_test{ext}"));
        let (ok, msg) = save_image_to_path(&src, &dest, 92, None);
        assert!(ok, "save failed for {ext}: {msg}");

        let loaded = load_image_sync(&dest);
        assert!(
            loaded.error.is_empty(),
            "load failed for {ext}: {}",
            loaded.error
        );
        assert!(!loaded.image.is_empty());
        assert!(loaded.metadata.is_some());
        assert_eq!(loaded.image.width, 64, "width mismatch for {ext}");
        assert_eq!(loaded.image.height, 48, "height mismatch for {ext}");
    }

    // HEIC/AVIF save must fail cleanly (decode-only)
    let (heic_ok, heic_msg) = save_image_to_path(&src, &td.dir.join("out.heic"), 92, None);
    assert!(!heic_ok);
    assert!(heic_msg.contains("Unsupported"), "got: {heic_msg}");
}

#[test]
fn decodes_svg_with_css_style_and_clamps_1024() {
    let td = TempDir::new("pixglide_rs_svg_test");
    let svg_path = td.dir.join("sample.svg");
    fs::write(
        &svg_path,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
            <style>.r { fill: #FF0000; }</style>
            <rect class="r" x="0" y="0" width="100" height="50"/>
        </svg>"#,
    )
    .expect("write svg");

    let loaded = load_image_sync(&svg_path);
    assert!(loaded.error.is_empty(), "svg error: {}", loaded.error);
    assert_eq!(loaded.image.width, 1024);
    assert_eq!(loaded.image.height, 512);

    // Verify red pixel (BGRA: B=0, G=0, R=255, A=255)
    let p = &loaded.image.pixels[(256 * 1024 + 512) * 4..];
    assert_eq!(p[0], 0);
    assert_eq!(p[1], 0);
    assert_eq!(p[2], 255);
    assert_eq!(p[3], 255);

    let meta = loaded.metadata.expect("svg metadata");
    assert_eq!(meta.image_format, "SVG");
    assert!(
        meta.exif_info
            .iter()
            .any(|e| e.key == "Vector ViewBox" && e.value == "100 × 50")
    );

    let (can_ow, reason) = can_overwrite_in_place(&svg_path);
    assert!(!can_ow);
    assert!(reason.contains("SVG"), "got: {reason}");
}

#[test]
fn magic_byte_sniffing_handles_misnamed_files() {
    let td = TempDir::new("pixglide_rs_magic_test");
    let src = make_test_image(32, 24, 10, 200, 50, 255);
    let real_png = td.dir.join("real.png");
    assert!(save_image_to_path(&src, &real_png, 92, None).0);
    let fake_jpg = td.dir.join("disguised.jpg");
    fs::copy(&real_png, &fake_jpg).expect("copy");

    let loaded = load_image_sync(&fake_jpg);
    assert!(loaded.error.is_empty(), "err: {}", loaded.error);
    assert_eq!(loaded.image.width, 32);
    assert_eq!(loaded.image.height, 24);
    assert_eq!(loaded.metadata.expect("meta").image_format, "PNG");
}

#[test]
fn lossless_rotation_for_jpeg_png_webp_and_read_only_guard() {
    let td = TempDir::new("pixglide_rs_rot_test");
    let src = make_test_image(80, 40, 20, 80, 180, 255);

    // JPEG lossless EXIF rotation swaps displayed dimensions without re-encoding
    let jpg = td.dir.join("photo.jpg");
    assert!(save_image_to_path(&src, &jpg, 92, None).0);
    let (jok, jmsg) = save_rotation_lossless(&jpg, 1);
    assert!(jok, "jpeg rot failed: {jmsg}");
    let jloaded = load_image_sync(&jpg);
    assert!(jloaded.error.is_empty(), "jpeg reload: {}", jloaded.error);
    assert_eq!(jloaded.image.width, 40);
    assert_eq!(jloaded.image.height, 80);

    // PNG lossless pixel rotation
    let png = td.dir.join("pic.png");
    assert!(save_image_to_path(&src, &png, 92, None).0);
    let (pok, pmsg) = save_rotation_lossless(&png, 1);
    assert!(pok, "png rot failed: {pmsg}");
    let ploaded = load_image_sync(&png);
    assert_eq!(ploaded.image.width, 40);
    assert_eq!(ploaded.image.height, 80);

    // Static WebP lossless rotation
    let webp = td.dir.join("pic.webp");
    assert!(save_image_to_path(&src, &webp, 92, None).0);
    let (wok, wmsg) = save_rotation_lossless(&webp, 1);
    assert!(wok, "webp rot failed: {wmsg}");
    let wloaded = load_image_sync(&webp);
    assert_eq!(wloaded.image.width, 40);
    assert_eq!(wloaded.image.height, 80);

    // Read-only guard
    let mut perms = fs::metadata(&png).expect("meta").permissions();
    perms.set_readonly(true);
    fs::set_permissions(&png, perms).expect("set readonly");
    let (rok, rmsg) = save_rotation_lossless(&png, 1);
    assert!(!rok);
    assert!(rmsg.contains("read-only"), "got: {rmsg}");
}

#[test]
fn corrupted_and_empty_files_return_clean_errors() {
    let td = TempDir::new("pixglide_rs_corrupt_test");
    for name in [
        "empty.jpg",
        "bad.heic",
        "bad.webp",
        "bad.svg",
        "bad.avif",
        "bad.jxl",
    ] {
        let p = td.dir.join(name);
        if name == "empty.jpg" {
            fs::write(&p, b"").expect("write empty");
        } else {
            fs::write(&p, b"not a valid image payload").expect("write bad");
        }
        let loaded = load_image_sync(&p);
        assert!(!loaded.error.is_empty(), "expected error for {name}");
        assert!(loaded.image.is_empty(), "expected empty image for {name}");
    }
    assert!(is_heif_decoder_ready());
}

#[test]
fn encoded_files_have_exact_eof_without_trailing_garbage() {
    let td = TempDir::new("pixglide_rs_eof_test");
    let src = make_test_image(48, 36, 40, 120, 210, 255);

    // PNG must end with exact 12-byte IEND chunk
    let png = td.dir.join("exact.png");
    assert!(save_image_to_path(&src, &png, 92, None).0);
    let png_bytes = fs::read(&png).expect("read png");
    assert!(png_bytes.len() >= 12);
    const IEND: [u8; 12] = [0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82];
    assert_eq!(&png_bytes[png_bytes.len() - 12..], &IEND);

    // JPEG must end with exact EOI marker (FF D9)
    let jpg = td.dir.join("exact.jpg");
    assert!(save_image_to_path(&src, &jpg, 92, None).0);
    let jpg_bytes = fs::read(&jpg).expect("read jpg");
    assert!(jpg_bytes.len() >= 4);
    assert_eq!(jpg_bytes[jpg_bytes.len() - 2], 0xFF);
    assert_eq!(jpg_bytes[jpg_bytes.len() - 1], 0xD9);
}

#[test]
fn misnamed_png_alpha_rotation_is_lossless() {
    let td = TempDir::new("pixglide_rs_alpha_rot");
    let src = make_test_image(24, 16, 40, 80, 120, 128);
    let real_png = td.dir.join("real.png");
    assert!(save_image_to_path(&src, &real_png, 92, None).0);
    let misnamed = td.dir.join("actually_png.jpg");
    fs::copy(&real_png, &misnamed).expect("copy");

    let (ok, msg) = save_rotation_lossless(&misnamed, 1);
    assert!(ok, "misnamed alpha rot failed: {msg}");

    let reloaded = load_image_sync(&misnamed);
    assert!(reloaded.error.is_empty(), "reload err: {}", reloaded.error);
    assert_eq!(reloaded.metadata.expect("meta").image_format, "PNG");
    assert_eq!(reloaded.image.width, 16);
    assert_eq!(reloaded.image.height, 24);
    assert!(reloaded.image.has_alpha);
    assert_eq!(reloaded.image.pixels[3], 128);
}

// ---------------------------------------------------------------------------
// Extended codecs parity (test_extended_codecs.cpp)
// ---------------------------------------------------------------------------

#[test]
fn jpeg_encode_decode_and_lossless_rotation() {
    let mut img = ImageBuffer::allocate(64, 32, false).expect("alloc");
    for y in 0..32usize {
        for x in 0..64usize {
            let off = y * img.stride + x * 4;
            img.pixels[off] = if x < 32 { 200 } else { 30 };
            img.pixels[off + 1] = 100;
            img.pixels[off + 2] = if x < 32 { 40 } else { 220 };
            img.pixels[off + 3] = 255;
        }
    }

    let jpeg = encode_jpeg_bytes(&img, 95, &[], &[]).expect("encode jpeg");
    assert!(jpeg.len() > 100);

    let dec = decode_jpeg_memory(&jpeg, false).expect("decode jpeg");
    assert_eq!(dec.image.width, 64);
    assert_eq!(dec.image.height, 32);

    let rotated = rotate_jpeg_lossless(&jpeg, 1).expect("lossless rotate");
    let dec_rot = decode_jpeg_memory(&rotated, false).expect("decode rotated jpeg");
    assert_eq!(dec_rot.image.width, 32);
    assert_eq!(dec_rot.image.height, 64);
}

#[test]
fn jxl_decode_through_image_loader() {
    assert!(is_jxl_decoder_ready());

    // Valid minimal bare JPEG XL codestream (from jxl-oxide test fixture)
    const SAMPLE_JXL: &[u8] = &[
        0xff, 0x0a, 0x30, 0x54, 0x10, 0x09, 0x08, 0x06, 0x01, 0x00, 0x78, 0x00, 0x4b, 0x38, 0x41,
        0x3c, 0xb6, 0x3a, 0x51, 0xfe, 0x00, 0x47, 0x1e, 0xa0, 0x85, 0xb8, 0x27, 0x1a, 0x48, 0x45,
        0x84, 0x1b, 0x71, 0x4f, 0xa8, 0x3e, 0x8e, 0x30, 0x03, 0x92, 0x84, 0x01,
    ];

    let td = TempDir::new("pixglide_rs_jxl_test");
    let jxl_path = td.dir.join("sample.jxl");
    fs::write(&jxl_path, SAMPLE_JXL).expect("write jxl");

    let loaded = load_image_sync(&jxl_path);
    assert!(loaded.error.is_empty(), "jxl error: {}", loaded.error);
    assert!(!loaded.image.is_empty());
    assert!(loaded.image.width > 0 && loaded.image.height > 0);
    let meta = loaded.metadata.expect("jxl meta");
    assert_eq!(meta.image_format, "JXL");
}

#[test]
fn animated_gif_multi_frame_decode_and_overwrite_guard() {
    let td = TempDir::new("pixglide_rs_anim_gif");
    let gif_path = td.dir.join("anim.gif");

    // Encode a valid 2-frame animated GIF
    {
        let mut out = Vec::new();
        {
            let mut enc = gif::Encoder::new(&mut out, 16, 16, &[]).expect("gif enc");
            let mut rgba1 = vec![255u8; 16 * 16 * 4];
            let mut f1 = gif::Frame::from_rgba(16, 16, &mut rgba1);
            f1.delay = 5; // 50ms
            enc.write_frame(&f1).expect("write f1");

            let mut rgba2 = vec![0u8; 16 * 16 * 4];
            for px in rgba2.as_chunks_mut::<4>().0 {
                px[2] = 255;
                px[3] = 255;
            }
            let mut f2 = gif::Frame::from_rgba(16, 16, &mut rgba2);
            f2.delay = 8; // 80ms
            enc.write_frame(&f2).expect("write f2");
        }
        fs::write(&gif_path, &out).expect("write anim gif");
    }

    let loaded = load_image_sync(&gif_path);
    assert!(loaded.error.is_empty(), "anim gif err: {}", loaded.error);
    let meta = loaded.metadata.expect("meta");
    assert_eq!(meta.image_format, "GIF");
    assert!(meta.is_animated);
    assert_eq!(loaded.anim_frames.len(), 2);
    assert!(loaded.anim_frames_complete);
    assert_eq!(loaded.anim_frames[0].delay_ms, 50);
    assert_eq!(loaded.anim_frames[1].delay_ms, 80);

    let preview = pixglide_core::loader::load_preview(&gif_path);
    assert_eq!(preview.image, loaded.image);
    assert!(preview.anim_frames.is_empty());
    assert!(!preview.anim_frames_complete);

    let (can_ow, reason) = can_overwrite_in_place(&gif_path);
    assert!(!can_ow);
    assert!(reason.contains("Animated"), "got: {reason}");
}

#[test]
fn png_icc_and_exif_metadata_round_trip() {
    let src = make_test_image(16, 16, 10, 20, 30, 255);
    let srgb_icc = moxcms::ColorProfile::new_srgb()
        .encode()
        .expect("encode srgb icc");
    // Minimal TIFF EXIF (II, 42, IFD0 at 8, 1 entry Orientation=6)
    let mut exif = vec![0u8; 26];
    exif[0] = b'I';
    exif[1] = b'I';
    exif[2] = 42;
    exif[4] = 8;
    exif[8] = 1;
    exif[10] = 0x12;
    exif[11] = 0x01;
    exif[12] = 3;
    exif[14] = 1;
    exif[18] = 6;

    let png_bytes = encode_png_bytes(&src, &srgb_icc, &exif, false).expect("encode png");
    let (got_icc, got_exif) = extract_png_metadata_only(&png_bytes);
    assert_eq!(got_icc, srgb_icc);
    assert!(!got_exif.is_empty());
    // Orientation must have been normalized to 1 on encode
    assert_eq!(pixglide_core::parse_exif_tiff(&got_exif).orientation, 1);
}

// ---------------------------------------------------------------------------
// ImageCacheManager parity (test_image_cache.cpp)
// ---------------------------------------------------------------------------

#[test]
fn async_load_and_debounce_coalesce_four_rotations_to_no_write() {
    let td = TempDir::new("pixglide_rs_cache_test");
    let png = td.dir.join("sample.png");
    let src = make_test_image(40, 20, 200, 200, 200, 255);
    assert!(save_image_to_path(&src, &png, 92, None).0);
    let mtime_before = fs::metadata(&png).expect("meta").modified().expect("mtime");

    let cache = ImageCacheManager::new(None, 60);
    let loaded_state = Arc::new((Mutex::new((false, 0u32)), Condvar::new()));
    let rot_callbacks = Arc::new(AtomicUsize::new(0));

    let ls_ok = Arc::clone(&loaded_state);
    let ls_err = Arc::clone(&loaded_state);
    let rc = Arc::clone(&rot_callbacks);
    cache.set_callbacks(CacheCallbacks {
        on_loaded: Some(Arc::new(move |_p: &Path, img| {
            let (mtx, cv) = &*ls_ok;
            let mut g = mtx.lock().unwrap();
            *g = (!img.image.is_empty(), img.image.width);
            cv.notify_all();
        })),
        on_failed: Some(Arc::new(move |_p: &Path, _err: &str| {
            let (_mtx, cv) = &*ls_err;
            cv.notify_all();
        })),
        on_rotated: Some(Arc::new(move |_p: &Path, _ok: bool, _msg: &str| {
            rc.fetch_add(1, Ordering::SeqCst);
        })),
    });

    cache.load_image(&png);
    {
        let (mtx, cv) = &*loaded_state;
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut g = mtx.lock().unwrap();
        while !g.0 {
            let rem = deadline.saturating_duration_since(Instant::now());
            assert!(!rem.is_zero(), "timed out waiting for async load");
            let (ng, _) = cv.wait_timeout(g, rem).unwrap();
            g = ng;
        }
        assert_eq!(g.1, 40);
    }

    // 4 x 90 deg CW = 360 deg -> coalesces to 0 steps, zero disk writes
    for _ in 0..4 {
        cache.request_rotation(&png, 1);
    }
    std::thread::sleep(Duration::from_millis(140));
    assert_eq!(rot_callbacks.load(Ordering::SeqCst), 0);
    assert_eq!(
        fs::metadata(&png).expect("meta").modified().expect("mtime"),
        mtime_before
    );

    // Single 90 deg rotation flushes cleanly on shutdown
    cache.request_rotation(&png, 1);
    cache.shutdown();
    let reloaded = load_image_sync(&png);
    assert!(reloaded.error.is_empty(), "reload err: {}", reloaded.error);
    assert_eq!(reloaded.image.width, 20);
    assert_eq!(reloaded.image.height, 40);
}

#[test]
fn shared_pool_survives_immediate_manager_destruction_without_uaf() {
    let td = TempDir::new("pixglide_rs_cache_shared_uaf_test");
    let png = td.dir.join("big.png");
    let src = make_test_image(512, 512, 200, 200, 200, 255);
    assert!(save_image_to_path(&src, &png, 92, None).0);

    let shared_pool = WorkerPool::new(4);
    let callbacks_after_destroy = Arc::new(AtomicUsize::new(0));

    for _ in 0..8 {
        let destroyed = Arc::new(AtomicBool::new(false));
        {
            let mgr = ImageCacheManager::new(Some(Arc::clone(&shared_pool)), 50);
            let d1 = Arc::clone(&destroyed);
            let c1 = Arc::clone(&callbacks_after_destroy);
            let d2 = Arc::clone(&destroyed);
            let c2 = Arc::clone(&callbacks_after_destroy);
            let d3 = Arc::clone(&destroyed);
            let c3 = Arc::clone(&callbacks_after_destroy);
            mgr.set_callbacks(CacheCallbacks {
                on_loaded: Some(Arc::new(move |_, _| {
                    if d1.load(Ordering::SeqCst) {
                        c1.fetch_add(1, Ordering::SeqCst);
                    }
                })),
                on_failed: Some(Arc::new(move |_, _| {
                    if d2.load(Ordering::SeqCst) {
                        c2.fetch_add(1, Ordering::SeqCst);
                    }
                })),
                on_rotated: Some(Arc::new(move |_, _, _| {
                    if d3.load(Ordering::SeqCst) {
                        c3.fetch_add(1, Ordering::SeqCst);
                    }
                })),
            });
            mgr.load_image(&png);
            mgr.shutdown();
            destroyed.store(true, Ordering::SeqCst);
        }
    }

    shared_pool.shutdown();
    assert_eq!(callbacks_after_destroy.load(Ordering::SeqCst), 0);
}

#[test]
fn net_zero_four_rotations_never_stalls_deferred_reload() {
    let td = TempDir::new("pixglide_rs_cache_netzero_deferred");
    let png = td.dir.join("netzero.png");
    let src = make_test_image(64, 48, 80, 140, 210, 255);
    assert!(save_image_to_path(&src, &png, 92, None).0);

    let loaded_count = Arc::new(AtomicUsize::new(0));
    let lc = Arc::clone(&loaded_count);

    let cache = ImageCacheManager::new(None, 30);
    cache.set_callbacks(CacheCallbacks {
        on_loaded: Some(Arc::new(move |_, img| {
            if img.error.is_empty() && !img.image.is_empty() {
                lc.fetch_add(1, Ordering::SeqCst);
            }
        })),
        on_failed: None,
        on_rotated: None,
    });

    // Queue 1 rotation, start an async save, then immediately request 4x net-0° rotations + reload.
    cache.request_rotation(&png, 1);
    cache.flush_pending_saves(false);
    for _ in 0..4 {
        cache.request_rotation(&png, 1);
    }
    cache.load_image(&png);

    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while loaded_count.load(Ordering::SeqCst) == 0 && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(
        loaded_count.load(Ordering::SeqCst) >= 1,
        "deferred load stalled after net-zero rotation cycle"
    );
    cache.shutdown();
}

#[test]
fn review_regressions_1bit_tiff_hostile_ico_and_camera_toggle() {
    use pixglide_core::{
        Camera, Point2D, decode_ico_memory, decode_tiff_memory, validate_bgra_dimensions,
    };

    // 1. Sub-8-bit bit-packed 1-bit Grayscale TIFF (10x4 pixels, 2 bytes/row MSB-first)
    // Build a minimal valid little-endian 1-bit uncompressed Gray TIFF:
    // Row pattern: alternating 1,0,1,0,1,0,1,0,1,0 => 0xAA, 0x80
    let mut tiff = Vec::new();
    tiff.extend_from_slice(b"II"); // little-endian
    tiff.extend_from_slice(&42u16.to_le_bytes());
    tiff.extend_from_slice(&8u32.to_le_bytes()); // IFD offset = 8
    let num_entries: u16 = 8;
    tiff.extend_from_slice(&num_entries.to_le_bytes());
    let strip_offset: u32 = 8 + 2 + u32::from(num_entries) * 12 + 4;
    let mut push_entry = |tag: u16, ty: u16, count: u32, val: u32| {
        tiff.extend_from_slice(&tag.to_le_bytes());
        tiff.extend_from_slice(&ty.to_le_bytes());
        tiff.extend_from_slice(&count.to_le_bytes());
        tiff.extend_from_slice(&val.to_le_bytes());
    };
    push_entry(256, 4, 1, 10); // ImageWidth = 10
    push_entry(257, 4, 1, 4); // ImageLength = 4
    push_entry(258, 3, 1, 1); // BitsPerSample = 1
    push_entry(259, 3, 1, 1); // Compression = None
    push_entry(262, 3, 1, 1); // PhotometricInterpretation = BlackIsZero
    push_entry(273, 4, 1, strip_offset); // StripOffsets
    push_entry(278, 4, 1, 4); // RowsPerStrip = 4
    push_entry(279, 4, 1, 8); // StripByteCounts = 4 rows * 2 bytes
    tiff.extend_from_slice(&0u32.to_le_bytes()); // next IFD = 0
    for _row in 0..4 {
        tiff.push(0b1010_1010);
        tiff.push(0b1000_0000);
    }
    let dec = decode_tiff_memory(&tiff, false).expect("1-bit grayscale TIFF must decode");
    assert_eq!(dec.image.width, 10);
    assert_eq!(dec.image.height, 4);
    for y in 0..4usize {
        for x in 0..10usize {
            let off = y * dec.image.stride + x * 4;
            let expected = if x % 2 == 0 { 255u8 } else { 0u8 };
            assert_eq!(
                dec.image.pixels[off], expected,
                "pixel ({x},{y}) B mismatch"
            );
            assert_eq!(dec.image.pixels[off + 3], 255);
        }
    }

    // 2. Hostile PNG-in-ICO claiming 16x16 in ICO directory while embedding 32768x32768 PNG IHDR
    assert!(!validate_bgra_dimensions(32_768, 32_768));
    assert!(validate_bgra_dimensions(16_384, 16_384));
    let mut fake_png = Vec::new();
    fake_png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    fake_png.extend_from_slice(&13u32.to_be_bytes());
    fake_png.extend_from_slice(b"IHDR");
    fake_png.extend_from_slice(&32_768u32.to_be_bytes());
    fake_png.extend_from_slice(&32_768u32.to_be_bytes());
    fake_png.extend_from_slice(&[8, 6, 0, 0, 0]);
    fake_png.extend_from_slice(&0u32.to_be_bytes()); // dummy CRC

    let mut hostile_ico = vec![0u8; 22 + fake_png.len()];
    hostile_ico[2] = 1; // ICO
    hostile_ico[4] = 1; // 1 entry
    hostile_ico[6] = 16;
    hostile_ico[7] = 16;
    hostile_ico[10] = 1;
    hostile_ico[12] = 32;
    hostile_ico[14..18].copy_from_slice(&(fake_png.len() as u32).to_le_bytes());
    hostile_ico[18..22].copy_from_slice(&22u32.to_le_bytes());
    hostile_ico[22..].copy_from_slice(&fake_png);
    let ico_err = decode_ico_memory(&hostile_ico, false);
    assert!(
        matches!(
            ico_err,
            Err(pixglide_core::PixGlideError::AllocationLimitExceeded)
        ),
        "hostile PNG-in-ICO must be rejected before decode, got {ico_err:?}"
    );

    // 3. Camera::smart_toggle_at(..., false) stops any in-flight zoom animation
    let mut cam = Camera::new();
    cam.set_viewport(1000.0, 800.0);
    cam.set_image_size(2000, 1600, true);
    cam.zoom_in(true);
    assert!(cam.is_animating());
    cam.smart_toggle_at(Point2D::new(500.0, 400.0), false);
    assert!(!cam.is_animating());
}
