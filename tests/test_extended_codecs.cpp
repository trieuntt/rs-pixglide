#include <gtest/gtest.h>

#include "core/codec_jpeg.hpp"
#include "core/codec_jxl.hpp"
#include "core/codec_raw.hpp"
#include "core/codec_wic.hpp"
#include "core/image_loader.hpp"

#include <jxl/encode.h>
#include <jxl/encode_cxx.h>
#include <lcms2.h>
#include <mimalloc.h>

#include <filesystem>
#include <fstream>
#include <vector>

namespace {

std::vector<uint8_t> build_display_p3_icc_profile() {
    cmsCIExyY d65 = {0.3127, 0.3290, 1.0};
    // Display P3 primaries (SMPTE RP 431-2 / Apple Display P3)
    cmsCIExyYTRIPLE p3_primaries = {
        {0.6800, 0.3200, 1.0}, // Red
        {0.2650, 0.6900, 1.0}, // Green
        {0.1500, 0.0600, 1.0}, // Blue
    };
    cmsToneCurve* gamma = cmsBuildGamma(nullptr, 2.2);
    cmsToneCurve* curves[3] = {gamma, gamma, gamma};
    cmsHPROFILE prof = cmsCreateRGBProfile(&d65, &p3_primaries, curves);
    cmsFreeToneCurve(gamma);
    if (!prof) return {};

    cmsUInt32Number bytes_needed = 0;
    cmsSaveProfileToMem(prof, nullptr, &bytes_needed);
    std::vector<uint8_t> out(bytes_needed);
    if (bytes_needed > 0) {
        cmsSaveProfileToMem(prof, out.data(), &bytes_needed);
    }
    cmsCloseProfile(prof);
    return out;
}

std::vector<uint8_t> encode_minimal_jxl_rgba(int w, int h, const std::vector<uint8_t>& rgba) {
    auto enc = JxlEncoderMake(nullptr);
    if (!enc) return {};
    JxlBasicInfo basic{};
    JxlEncoderInitBasicInfo(&basic);
    basic.xsize = static_cast<uint32_t>(w);
    basic.ysize = static_cast<uint32_t>(h);
    basic.bits_per_sample = 8;
    basic.alpha_bits = 8;
    basic.num_color_channels = 3;
    basic.num_extra_channels = 1;
    basic.uses_original_profile = JXL_FALSE;
    if (JxlEncoderSetBasicInfo(enc.get(), &basic) != JXL_ENC_SUCCESS) return {};

    JxlColorEncoding color{};
    JxlColorEncodingSetToSRGB(&color, JXL_FALSE);
    if (JxlEncoderSetColorEncoding(enc.get(), &color) != JXL_ENC_SUCCESS) return {};

    JxlEncoderFrameSettings* fs = JxlEncoderFrameSettingsCreate(enc.get(), nullptr);
    JxlEncoderSetFrameLossless(fs, JXL_TRUE);

    JxlPixelFormat fmt{4, JXL_TYPE_UINT8, JXL_NATIVE_ENDIAN, 0};
    if (JxlEncoderAddImageFrame(fs, &fmt, rgba.data(), rgba.size()) != JXL_ENC_SUCCESS) return {};
    JxlEncoderCloseInput(enc.get());

    std::vector<uint8_t> compressed(4096);
    uint8_t* next_out = compressed.data();
    size_t avail_out = compressed.size();
    JxlEncoderStatus st = JXL_ENC_NEED_MORE_OUTPUT;
    while (st == JXL_ENC_NEED_MORE_OUTPUT) {
        st = JxlEncoderProcessOutput(enc.get(), &next_out, &avail_out);
        if (st == JXL_ENC_NEED_MORE_OUTPUT) {
            const size_t offset = static_cast<size_t>(next_out - compressed.data());
            compressed.resize(compressed.size() * 2);
            next_out = compressed.data() + offset;
            avail_out = compressed.size() - offset;
        }
    }
    if (st != JXL_ENC_SUCCESS) return {};
    compressed.resize(static_cast<size_t>(next_out - compressed.data()));
    return compressed;
}

TEST(ExtendedCodecs, Lcms2ConvertsDisplayP3ToSrgbAccurately) {
    auto p3_icc = build_display_p3_icc_profile();
    ASSERT_FALSE(p3_icc.empty());
    EXPECT_FALSE(viewra::is_srgb_icc_profile(p3_icc));

    // A pure Display P3 green (R=0, G=255, B=0) lies outside sRGB; converting to sRGB shifts R/B/G measurably.
    auto buf = viewra::ImageBuffer::allocate(16, 16, false);
    ASSERT_FALSE(buf.empty());
    for (size_t i = 0; i < buf.pixels.size(); i += 4) {
        buf.pixels[i + 0] = 60;  // B
        buf.pixels[i + 1] = 220; // G
        buf.pixels[i + 2] = 180; // R
        buf.pixels[i + 3] = 255; // A
    }
    const uint8_t orig_r = buf.pixels[2];
    const uint8_t orig_g = buf.pixels[1];
    const uint8_t orig_b = buf.pixels[0];

    viewra::apply_icc_to_srgb(buf, p3_icc);

    // Wide-gamut Display P3 pixel converted to sRGB must visibly shift channels while keeping alpha opaque
    const bool shifted = (buf.pixels[2] != orig_r) || (buf.pixels[1] != orig_g) || (buf.pixels[0] != orig_b);
    EXPECT_TRUE(shifted);
    EXPECT_EQ(buf.pixels[3], 255);
}

TEST(ExtendedCodecs, TurboJpegSimdEncodeDecodeAndLosslessDctRotation) {
    // 64x32 is MCU-aligned (multiple of 16) -> TJXOPT_PERFECT lossless DCT rotation succeeds
    auto img = viewra::ImageBuffer::allocate(64, 32, false);
    ASSERT_FALSE(img.empty());
    for (int y = 0; y < 32; ++y) {
        for (int x = 0; x < 64; ++x) {
            uint8_t* px = img.pixels.data() + static_cast<size_t>(y) * img.stride + static_cast<size_t>(x) * 4;
            px[0] = (x < 32) ? 200 : 30;  // B
            px[1] = 100;                  // G
            px[2] = (x < 32) ? 40 : 220;  // R
            px[3] = 255;
        }
    }

    std::vector<uint8_t> jpeg;
    std::string err;
    ASSERT_TRUE(viewra::encode_jpeg_bytes(img, 95, {}, {}, jpeg, err)) << err;
    ASSERT_GT(jpeg.size(), 100u);

    auto dec = viewra::decode_jpeg_memory(jpeg);
    EXPECT_TRUE(dec.error.empty()) << dec.error;
    EXPECT_FALSE(dec.fallback_to_wic);
    EXPECT_EQ(dec.image.width, 64);
    EXPECT_EQ(dec.image.height, 32);

    // Lossless 90° CW DCT block rotation swaps physical dimensions to 32x64 with zero re-encoding
    std::vector<uint8_t> rotated;
    bool used_dct = false;
    ASSERT_TRUE(viewra::rotate_jpeg_lossless_dct(jpeg, 1, rotated, err, &used_dct)) << err;
    EXPECT_TRUE(used_dct);

    auto dec_rot = viewra::decode_jpeg_memory(rotated);
    EXPECT_TRUE(dec_rot.error.empty()) << dec_rot.error;
    EXPECT_EQ(dec_rot.image.width, 32);
    EXPECT_EQ(dec_rot.image.height, 64);
}

TEST(ExtendedCodecs, LibJxlRoundTripThroughImageLoader) {
    ASSERT_TRUE(viewra::is_jxl_decoder_ready());

    constexpr int w = 24, h = 16;
    std::vector<uint8_t> rgba(static_cast<size_t>(w) * h * 4);
    for (size_t i = 0; i < rgba.size(); i += 4) {
        rgba[i + 0] = 210; // R
        rgba[i + 1] = 120; // G
        rgba[i + 2] = 45;  // B
        rgba[i + 3] = 255; // A
    }
    auto jxl_bytes = encode_minimal_jxl_rgba(w, h, rgba);
    ASSERT_FALSE(jxl_bytes.empty());

    const auto tmp_dir = std::filesystem::temp_directory_path() / L"viewra_jxl_test";
    std::error_code ec;
    std::filesystem::create_directories(tmp_dir, ec);
    const auto jxl_path = tmp_dir / L"sample.jxl";
    {
        std::ofstream out(jxl_path, std::ios::binary | std::ios::trunc);
        out.write(reinterpret_cast<const char*>(jxl_bytes.data()), static_cast<std::streamsize>(jxl_bytes.size()));
    }

    auto loaded = viewra::load_image_sync(jxl_path);
    EXPECT_TRUE(loaded.error.empty()) << loaded.error;
    ASSERT_FALSE(loaded.image.empty());
    EXPECT_EQ(loaded.image.width, w);
    EXPECT_EQ(loaded.image.height, h);
    ASSERT_TRUE(loaded.metadata.has_value());
    EXPECT_EQ(loaded.metadata->image_format, "JXL");
    // Verify lossless BGRA round-trip
    EXPECT_EQ(loaded.image.pixels[0], 45);  // B
    EXPECT_EQ(loaded.image.pixels[1], 120); // G
    EXPECT_EQ(loaded.image.pixels[2], 210); // R
    EXPECT_EQ(loaded.image.pixels[3], 255); // A

    std::filesystem::remove_all(tmp_dir, ec);
}

TEST(ExtendedCodecs, LibRawAndMimallocRuntimeReadyAndSafeOnInvalidRaw) {
    EXPECT_TRUE(viewra::is_raw_decoder_ready());
    EXPECT_TRUE(viewra::is_raw_extension(L".dng"));
    EXPECT_TRUE(viewra::is_raw_extension(L".cr3"));
    EXPECT_TRUE(viewra::is_raw_extension(L".arw"));
    EXPECT_TRUE(viewra::is_raw_extension(L".nef"));
    EXPECT_FALSE(viewra::is_raw_extension(L".jpg"));
    EXPECT_GT(mi_version(), 0);

    const std::vector<uint8_t> garbage = {0x49, 0x49, 0x2A, 0x00, 0xDE, 0xAD, 0xBE, 0xEF};
    auto res = viewra::decode_raw_memory(garbage, L".dng");
    EXPECT_FALSE(res.error.empty());
    EXPECT_TRUE(res.image.empty());
}

} // namespace
