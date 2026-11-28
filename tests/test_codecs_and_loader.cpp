#include <gtest/gtest.h>
#include "core/codec_heif.hpp"
#include "core/image_loader.hpp"

#include <windows.h>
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
