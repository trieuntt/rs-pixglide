use pixglide_core::{
    ImageBuffer, decode_svg_memory, decode_webp_memory, encode_webp_bytes, is_avif_decoder_ready,
    is_heif_decoder_ready, is_jxl_decoder_ready,
};

#[test]
fn codecs_link_and_initialize() {
    assert!(is_avif_decoder_ready(), "AVIF decoder must be ready");
    assert!(is_heif_decoder_ready(), "HEIF decoder must be ready");
    assert!(is_jxl_decoder_ready(), "JXL decoder must be ready");

    // Verify SVG vector decoder parity (small 16x16 SVG scales cleanly to 1024x1024)
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"></svg>"#;
    let doc = decode_svg_memory(svg).expect("SVG document must decode");
    assert_eq!(doc.image.width, 1024);
    assert_eq!(doc.image.height, 1024);

    // Verify WebP round-trip codec readiness (matches C++ WebPGetDecoderVersion check)
    let mut img = ImageBuffer::allocate(8, 8, false).expect("ImageBuffer::allocate");
    for px in img.pixels.as_chunks_mut::<4>().0 {
        px[0] = 64;
        px[1] = 128;
        px[2] = 200;
        px[3] = 255;
    }
    let encoded =
        encode_webp_bytes(&img, true, 92, &[], &[], false).expect("WebP encode must succeed");
    let decoded = decode_webp_memory(&encoded, false).expect("WebP decode must succeed");
    assert_eq!(decoded.image.width, 8);
    assert_eq!(decoded.image.height, 8);
}
