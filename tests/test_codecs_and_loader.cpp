#include <gtest/gtest.h>
#include "core/codec_heif.hpp"
#include "core/codec_wic.hpp"
#include "core/image_loader.hpp"

#include <windows.h>
#include <cstring>
#include <filesystem>
#include <fstream>

namespace fs = std::filesystem;

namespace {

viewra::ImageBuffer make_test_image(int w, int h, uint8_t b, uint8_t g, uint8_t r, uint8_t a = 255) {
    auto img = viewra::ImageBuffer::allocate(w, h, a < 255);
    for (int y = 0; y < h; ++y) {
        for (int x = 0; x < w; ++x) {
            uint8_t* p = &img.pixels[static_cast<size_t>(y) * img.stride + static_cast<size_t>(x) * 4];
            p[0] = b; p[1] = g; p[2] = r; p[3] = a;
        }
    }
    return img;
}

struct TempDir {
    fs::path dir;
    explicit TempDir(const wchar_t* name) : dir(fs::temp_directory_path() / name) {
        std::error_code ec;
        fs::remove_all(dir, ec);
        fs::create_directories(dir);
    }
    ~TempDir() {
        std::error_code ec;
        for (auto& e : fs::recursive_directory_iterator(dir, ec)) {
            ::SetFileAttributesW(e.path().c_str(), FILE_ATTRIBUTE_NORMAL);
        }
        fs::remove_all(dir, ec);
    }
};

} // namespace

TEST(CodecsAndLoader, RoundTripAllSevenSaveFormatsAndUnicodePath) {
    TempDir td(L"viewra_codec_rt_ảnh");
    auto src = make_test_image(64, 48, 30, 140, 220, 255);

    for (const wchar_t* ext : {L".png", L".jpg", L".webp", L".bmp", L".tif", L".gif", L".ico"}) {
        fs::path dest = td.dir / (std::wstring(L"mẫu_test") + ext);
        auto [ok, msg] = viewra::save_image_to_path(src, dest, 92);
        ASSERT_TRUE(ok) << msg;

        auto loaded = viewra::load_image_sync(dest);
        ASSERT_TRUE(loaded.error.empty()) << loaded.error;
        ASSERT_FALSE(loaded.image.empty());
        ASSERT_TRUE(loaded.metadata.has_value());
        EXPECT_EQ(loaded.image.width, 64);
        EXPECT_EQ(loaded.image.height, 48);
    }

    // HEIC/AVIF save must fail cleanly (decode-only)
    auto [heic_ok, heic_msg] = viewra::save_image_to_path(src, td.dir / L"out.heic", 92);
    EXPECT_FALSE(heic_ok);
    EXPECT_NE(heic_msg.find("Unsupported"), std::string::npos);
}

TEST(CodecsAndLoader, DecodesSvgWithCssStyleAndClamps1024) {
    TempDir td(L"viewra_svg_test");
    fs::path svg_path = td.dir / L"sample.svg";
    {
        std::ofstream f(svg_path, std::ios::binary);
        f << R"(<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
            <style>.r { fill: #FF0000; }</style>
            <rect class="r" x="0" y="0" width="100" height="50"/>
        </svg>)";
    }
    auto loaded = viewra::load_image_sync(svg_path);
    ASSERT_TRUE(loaded.error.empty()) << loaded.error;
    // Small SVG scaled up so max dim == 1024 -> 1024 x 512
    EXPECT_EQ(loaded.image.width, 1024);
    EXPECT_EQ(loaded.image.height, 512);
    // Verify red pixel (BGRA: B=0, G=0, R=255, A=255)
    const uint8_t* p = &loaded.image.pixels[(256 * 1024 + 512) * 4];
    EXPECT_EQ(p[0], 0);
    EXPECT_EQ(p[1], 0);
    EXPECT_EQ(p[2], 255);
    EXPECT_EQ(p[3], 255);

    auto [can_ow, reason] = viewra::can_overwrite_in_place(svg_path);
    EXPECT_FALSE(can_ow);
    EXPECT_NE(reason.find(".SVG"), std::string::npos);
}

TEST(CodecsAndLoader, MagicByteSniffingHandlesMisnamedFiles) {
    TempDir td(L"viewra_magic_test");
    auto src = make_test_image(32, 24, 10, 200, 50, 255);
    fs::path real_png = td.dir / L"real.png";
    ASSERT_TRUE(viewra::save_image_to_path(src, real_png).first);
    fs::path fake_jpg = td.dir / L"disguised.jpg";
    fs::copy_file(real_png, fake_jpg);

    auto loaded = viewra::load_image_sync(fake_jpg);
    ASSERT_TRUE(loaded.error.empty()) << loaded.error;
    EXPECT_EQ(loaded.image.width, 32);
    EXPECT_EQ(loaded.image.height, 24);
    EXPECT_EQ(loaded.metadata->image_format, "PNG");
}

TEST(CodecsAndLoader, LosslessRotationForJpegPngWebpAndReadOnlyGuard) {
    TempDir td(L"viewra_rot_test");
    auto src = make_test_image(80, 40, 20, 80, 180, 255);

    // JPEG lossless EXIF rotation swaps displayed dimensions without re-encoding
    fs::path jpg = td.dir / L"photo.jpg";
    ASSERT_TRUE(viewra::save_image_to_path(src, jpg, 92).first);
    auto [jok, jmsg] = viewra::save_rotation_lossless(jpg, 1);
    ASSERT_TRUE(jok) << jmsg;
    auto jloaded = viewra::load_image_sync(jpg);
    ASSERT_TRUE(jloaded.error.empty());
    EXPECT_EQ(jloaded.image.width, 40);
    EXPECT_EQ(jloaded.image.height, 80);

    // PNG lossless pixel rotation
    fs::path png = td.dir / L"pic.png";
    ASSERT_TRUE(viewra::save_image_to_path(src, png).first);
    ASSERT_TRUE(viewra::save_rotation_lossless(png, 1).first);
    auto ploaded = viewra::load_image_sync(png);
    EXPECT_EQ(ploaded.image.width, 40);
    EXPECT_EQ(ploaded.image.height, 80);

    // Static WebP lossless rotation
    fs::path webp = td.dir / L"pic.webp";
    ASSERT_TRUE(viewra::save_image_to_path(src, webp).first);
    ASSERT_TRUE(viewra::save_rotation_lossless(webp, 1).first);
    auto wloaded = viewra::load_image_sync(webp);
    EXPECT_EQ(wloaded.image.width, 40);
    EXPECT_EQ(wloaded.image.height, 80);

    // Read-only guard
    ::SetFileAttributesW(png.c_str(), FILE_ATTRIBUTE_READONLY);
    auto [rok, rmsg] = viewra::save_rotation_lossless(png, 1);
    EXPECT_FALSE(rok);
    EXPECT_NE(rmsg.find("read-only"), std::string::npos);
}

TEST(CodecsAndLoader, CorruptedAndEmptyFilesReturnCleanErrors) {
    TempDir td(L"viewra_corrupt_test");
    for (const wchar_t* name : {L"empty.jpg", L"bad.heic", L"bad.webp", L"bad.svg"}) {
        fs::path p = td.dir / name;
        std::ofstream f(p, std::ios::binary);
        if (std::wstring(name) != L"empty.jpg") f << "not a valid image payload";
        f.close();
        auto loaded = viewra::load_image_sync(p);
        EXPECT_FALSE(loaded.error.empty());
        EXPECT_TRUE(loaded.image.empty());
    }
    EXPECT_TRUE(viewra::is_heif_decoder_ready());
}

TEST(CodecsAndLoader, WicEncodedFilesHaveExactEofWithoutTrailingGarbage) {
    TempDir td(L"viewra_eof_test");
    auto src = make_test_image(48, 36, 40, 120, 210, 255);

    auto read_bytes = [](const fs::path& p) {
        std::ifstream f(p, std::ios::binary);
        return std::vector<uint8_t>((std::istreambuf_iterator<char>(f)), std::istreambuf_iterator<char>());
    };

    // PNG must end with exact 12-byte IEND chunk (00 00 00 00 'I' 'E' 'N' 'D' AE 42 60 82)
    fs::path png = td.dir / L"exact.png";
    ASSERT_TRUE(viewra::save_image_to_path(src, png).first);
    auto png_bytes = read_bytes(png);
    ASSERT_GE(png_bytes.size(), 12u);
    const uint8_t iend[12] = {0, 0, 0, 0, 'I', 'E', 'N', 'D', 0xAE, 0x42, 0x60, 0x82};
    EXPECT_EQ(std::memcmp(png_bytes.data() + png_bytes.size() - 12, iend, 12), 0);

    // JPEG must end with exact EOI marker (FF D9)
    fs::path jpg = td.dir / L"exact.jpg";
    ASSERT_TRUE(viewra::save_image_to_path(src, jpg, 92).first);
    auto jpg_bytes = read_bytes(jpg);
    ASSERT_GE(jpg_bytes.size(), 4u);
    EXPECT_EQ(jpg_bytes[jpg_bytes.size() - 2], 0xFF);
    EXPECT_EQ(jpg_bytes[jpg_bytes.size() - 1], 0xD9);
}

TEST(CodecsAndLoader, AllocationCapsRejectOverflowAndHostileDimensions) {
    EXPECT_TRUE(viewra::ImageBuffer::allocate(600000000, 1, false).empty());
    EXPECT_TRUE(viewra::ImageBuffer::allocate(40000, 40000, false).empty());
    EXPECT_TRUE(viewra::ImageBuffer::allocate(32768, 32768, false).empty()); // 4 GiB > 1 GiB cap
    EXPECT_TRUE(viewra::ImageBuffer::allocate(-5, 10, false).empty());
}

TEST(CodecsAndLoader, IccV4MlucDisplayP3DetectedAndAlphaRotationIsLossless) {
    // Build a minimal ICC v4 header + mluc UTF-16BE "Display P3" desc tag
    std::vector<uint8_t> p3(256, 0);
    auto put32 = [&](size_t off, uint32_t v) {
        p3[off] = static_cast<uint8_t>((v >> 24) & 0xFF);
        p3[off + 1] = static_cast<uint8_t>((v >> 16) & 0xFF);
        p3[off + 2] = static_cast<uint8_t>((v >> 8) & 0xFF);
        p3[off + 3] = static_cast<uint8_t>(v & 0xFF);
    };
    put32(0, static_cast<uint32_t>(p3.size()));
    std::memcpy(&p3[16], "RGB ", 4);
    std::memcpy(&p3[36], "acsp", 4);
    put32(128, 1); // 1 tag
    std::memcpy(&p3[132], "desc", 4);
    put32(136, 148); // offset
    put32(140, 48);  // size
    // mluc tag at 148
    std::memcpy(&p3[148], "mluc", 4);
    put32(156, 1);  // 1 record
    put32(160, 12); // record size
    put32(168, 20); // string byte len ("Display P3" in UTF-16BE = 10 chars * 2)
    put32(172, 28); // string offset relative to tag start (148 + 28 = 176)
    const char* name = "Display P3";
    for (int i = 0; i < 10; ++i) {
        p3[176 + i * 2] = 0;
        p3[176 + i * 2 + 1] = static_cast<uint8_t>(name[i]);
    }
    EXPECT_FALSE(viewra::is_srgb_icc_profile(p3));

    // Build minimal ICC profile with exact sRGB D50 XYZ primaries (no ASCII "sRGB" string!)
    std::vector<uint8_t> srgb(256, 0);
    auto put32s = [&](size_t off, uint32_t v) {
        srgb[off] = static_cast<uint8_t>((v >> 24) & 0xFF);
        srgb[off + 1] = static_cast<uint8_t>((v >> 16) & 0xFF);
        srgb[off + 2] = static_cast<uint8_t>((v >> 8) & 0xFF);
        srgb[off + 3] = static_cast<uint8_t>(v & 0xFF);
    };
    auto write_xyz = [&](size_t off, double x, double y, double z) {
        std::memcpy(&srgb[off], "XYZ ", 4);
        put32s(off + 8, static_cast<uint32_t>(static_cast<int32_t>(x * 65536.0)));
        put32s(off + 12, static_cast<uint32_t>(static_cast<int32_t>(y * 65536.0)));
        put32s(off + 16, static_cast<uint32_t>(static_cast<int32_t>(z * 65536.0)));
    };
    put32s(0, static_cast<uint32_t>(srgb.size()));
    std::memcpy(&srgb[16], "RGB ", 4);
    std::memcpy(&srgb[36], "acsp", 4);
    put32s(128, 3);
    std::memcpy(&srgb[132], "rXYZ", 4); put32s(136, 172); put32s(140, 20);
    std::memcpy(&srgb[144], "gXYZ", 4); put32s(148, 192); put32s(152, 20);
    std::memcpy(&srgb[156], "bXYZ", 4); put32s(160, 212); put32s(164, 20);
    write_xyz(172, 0.4361, 0.2225, 0.0139);
    write_xyz(192, 0.3851, 0.7169, 0.0971);
    write_xyz(212, 0.1431, 0.0606, 0.7141);
    EXPECT_TRUE(viewra::is_srgb_icc_profile(srgb));

    // Misnamed PNG (saved as .jpg) rotates losslessly by magic-byte dispatch & preserves alpha
    TempDir td(L"viewra_alpha_rot");
    auto src = make_test_image(24, 16, 40, 80, 120, 128); // premultiplied (40,80,120,128)
    fs::path real_png = td.dir / L"real.png";
    ASSERT_TRUE(viewra::save_image_to_path(src, real_png).first);
    fs::path misnamed = td.dir / L"actually_png.jpg";
    fs::copy_file(real_png, misnamed);

    auto [ok, msg] = viewra::save_rotation_lossless(misnamed, 1);
    ASSERT_TRUE(ok) << msg;
    auto reloaded = viewra::load_image_sync(misnamed);
    ASSERT_TRUE(reloaded.error.empty()) << reloaded.error;
    EXPECT_EQ(reloaded.metadata->image_format, "PNG");
    EXPECT_EQ(reloaded.image.width, 16);
    EXPECT_EQ(reloaded.image.height, 24);
    EXPECT_TRUE(reloaded.image.has_alpha);
    EXPECT_EQ(reloaded.image.pixels[3], 128);
}
