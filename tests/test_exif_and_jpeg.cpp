#include <gtest/gtest.h>
#include "core/exif.hpp"
#include "core/natural_sort.hpp"
#include "core/types.hpp"

#include <cstring>
#include <filesystem>
#include <fstream>

namespace fs = std::filesystem;

namespace {

std::vector<uint8_t> make_synthetic_jpeg_no_exif() {
    // Minimal SOI + SOS + dummy entropy bytes + EOI
    return {0xFF, 0xD8, 0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00, 0xDE, 0xAD, 0xBE, 0xEF, 0xFF, 0xD9};
}

std::vector<uint8_t> make_tiff_exif_sample(bool little_endian) {
    // Build a valid TIFF with IFD0 (Make="Canon", Model="Canon EOS R5", Orientation=6, ExifIFD) + Exif Sub-IFD (Exposure=1/250, FNumber=28/10, ISO=400, Focal=50/1, DateTimeOriginal)
    std::vector<uint8_t> buf(256, 0);
    auto put16 = [&](size_t off, uint16_t v) {
        if (little_endian) { buf[off] = v & 0xFF; buf[off + 1] = (v >> 8) & 0xFF; }
        else { buf[off] = (v >> 8) & 0xFF; buf[off + 1] = v & 0xFF; }
    };
    auto put32 = [&](size_t off, uint32_t v) {
        if (little_endian) {
            buf[off] = v & 0xFF; buf[off + 1] = (v >> 8) & 0xFF;
            buf[off + 2] = (v >> 16) & 0xFF; buf[off + 3] = (v >> 24) & 0xFF;
        } else {
            buf[off] = (v >> 24) & 0xFF; buf[off + 1] = (v >> 16) & 0xFF;
            buf[off + 2] = (v >> 8) & 0xFF; buf[off + 3] = v & 0xFF;
        }
    };

    buf[0] = little_endian ? 'I' : 'M';
    buf[1] = little_endian ? 'I' : 'M';
    put16(2, 42);
    put32(4, 8); // IFD0 at 8

    // IFD0: 4 entries (8 + 2 + 48 + 4 = 62)
    put16(8, 4);
    // Entry 0: Make (0x010F), ASCII(2), len 6 -> offset 160
    put16(10, 0x010F); put16(12, 2); put32(14, 6); put32(18, 160);
    // Entry 1: Model (0x0110), ASCII(2), len 13 -> offset 168
    put16(22, 0x0110); put16(24, 2); put32(26, 13); put32(30, 168);
    // Entry 2: Orientation (0x0112), SHORT(3), count 1, val = 6
    put16(34, 0x0112); put16(36, 3); put32(38, 1); put16(42, 6);
    // Entry 3: ExifIFD (0x8769), LONG(4), count 1 -> offset 70
    put16(46, 0x8769); put16(48, 4); put32(50, 1); put32(54, 70);

    // Exif Sub-IFD at 70: 5 entries (70 + 2 + 60 + 4 = 136)
    put16(70, 5);
    // ExposureTime (0x829A), RATIONAL(5), count 1 -> offset 184
    put16(72, 0x829A); put16(74, 5); put32(76, 1); put32(80, 184);
    // FNumber (0x829D), RATIONAL(5), count 1 -> offset 192
    put16(84, 0x829D); put16(86, 5); put32(88, 1); put32(92, 192);
    // ISO (0x8827), SHORT(3), count 1, val 400
    put16(96, 0x8827); put16(98, 3); put32(100, 1); put16(104, 400);
    // DateTimeOriginal (0x9003), ASCII(2), len 20 -> offset 208
    put16(108, 0x9003); put16(110, 2); put32(112, 20); put32(116, 208);
    // FocalLength (0x920A), RATIONAL(5), count 1 -> offset 200
    put16(120, 0x920A); put16(122, 5); put32(124, 1); put32(128, 200);

    std::memcpy(&buf[160], "Canon\0", 6);
    std::memcpy(&buf[168], "Canon EOS R5\0", 13);
    put32(184, 1); put32(188, 250);
    put32(192, 28); put32(196, 10);
    put32(200, 50); put32(204, 1);
    std::memcpy(&buf[208], "2026:11:28 10:20:30\0", 20);
    return buf;
}

} // namespace

TEST(ExifAndJpeg, OrientationCycles) {
    EXPECT_EQ(viewra::rotate_orientation_tag(1, 1), 6);
    EXPECT_EQ(viewra::rotate_orientation_tag(6, 1), 3);
    EXPECT_EQ(viewra::rotate_orientation_tag(3, 1), 8);
    EXPECT_EQ(viewra::rotate_orientation_tag(8, 1), 1);
    EXPECT_EQ(viewra::rotate_orientation_tag(1, -1), 8);
    EXPECT_EQ(viewra::rotate_orientation_tag(2, 1), 7);
    EXPECT_EQ(viewra::rotate_orientation_tag(7, 1), 4);
    EXPECT_EQ(viewra::rotate_orientation_tag(4, 1), 5);
    EXPECT_EQ(viewra::rotate_orientation_tag(5, 1), 2);
}

TEST(ExifAndJpeg, ParsesLittleAndBigEndianTiffExif) {
    for (bool le : {true, false}) {
        auto tiff = make_tiff_exif_sample(le);
        auto parsed = viewra::parse_exif_tiff(tiff);
        EXPECT_EQ(parsed.orientation, 6);
        auto find_val = [&](std::string_view k) -> std::string {
            for (const auto& e : parsed.summary) {
                if (e.key == k) return e.value;
            }
            return {};
        };
        EXPECT_EQ(find_val("Camera"), "Canon EOS R5");
        EXPECT_EQ(find_val("Date Taken"), "2026:11:28 10:20:30");
        EXPECT_EQ(find_val("Exposure"), "1/250 s");
        EXPECT_EQ(find_val("Aperture"), "f/2.8");
        EXPECT_EQ(find_val("ISO"), "ISO 400");
        EXPECT_EQ(find_val("Focal Length"), "50.0 mm");
        EXPECT_EQ(find_val("Orientation"), "Rotated 90° CW");
    }
}

TEST(ExifAndJpeg, LosslessJpegPatchPreservesEntropyBytes) {
    auto orig = make_synthetic_jpeg_no_exif();
    std::vector<uint8_t> rotated1, rotated2;
    std::string err;

    ASSERT_TRUE(viewra::patch_jpeg_exif_orientation(orig, 1, rotated1, err)) << err;
    EXPECT_EQ(viewra::extract_jpeg_exif(rotated1).orientation, 6);
    // Verify SOS + dummy entropy bytes + EOI are byte-for-byte identical
    ASSERT_GT(rotated1.size(), orig.size());
    EXPECT_TRUE(std::equal(orig.begin() + 2, orig.end(), rotated1.end() - (orig.size() - 2)));

    // Rotate again in-place on existing APP1 (must not grow size!)
    ASSERT_TRUE(viewra::patch_jpeg_exif_orientation(rotated1, 1, rotated2, err)) << err;
    EXPECT_EQ(rotated2.size(), rotated1.size());
    EXPECT_EQ(viewra::extract_jpeg_exif(rotated2).orientation, 3);
}

TEST(ExifAndJpeg, HandlesCorruptedAndEmptyInputsSafely) {
    std::vector<uint8_t> empty;
    EXPECT_EQ(viewra::parse_exif_tiff(empty).orientation, 1);
    std::vector<uint8_t> garbage = {0x01, 0x02, 0x03, 0xFF, 0xD8, 0xFF};
    std::vector<uint8_t> out;
    std::string err;
    EXPECT_FALSE(viewra::patch_jpeg_exif_orientation(garbage, 1, out, err));
}

TEST(ExifAndJpeg, NaturalSortMatchesWindowsExplorer) {
    const fs::path tmp = fs::temp_directory_path() / L"viewra_nat_sort_test_ảnh";
    std::error_code ec;
    fs::remove_all(tmp, ec);
    fs::create_directories(tmp);

    for (const wchar_t* name : {L"img10.jpg", L"img2.jpg", L"img1.PNG", L"notes.txt", L"ảnh2.heic", L"ảnh10.heic"}) {
        std::ofstream(tmp / name) << "x";
    }

    auto files = viewra::scan_directory(tmp);
    ASSERT_EQ(files.size(), 5u);
    // StrCmpLogicalW collates base letter 'ả' ('a') before 'i', and 2 before 10.
    EXPECT_EQ(files[0].filename().wstring(), L"ảnh2.heic");
    EXPECT_EQ(files[1].filename().wstring(), L"ảnh10.heic");
    EXPECT_EQ(files[2].filename().wstring(), L"img1.PNG");
    EXPECT_EQ(files[3].filename().wstring(), L"img2.jpg");
    EXPECT_EQ(files[4].filename().wstring(), L"img10.jpg");

    fs::remove_all(tmp, ec);
}

TEST(ExifAndJpeg, InsertsApp1AfterJfifApp0AndHandlesCase2AndNormalize) {
    // JPEG with JFIF APP0 right after SOI: new APP1 must be inserted AFTER APP0 (JFIF 1.02)
    std::vector<uint8_t> jfif = {
        0xFF, 0xD8,
        0xFF, 0xE0, 0x00, 0x10, 'J', 'F', 'I', 'F', 0x00, 0x01, 0x02, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00,
        0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00, 0xAA, 0xBB, 0xFF, 0xD9
    };
    std::vector<uint8_t> out;
    std::string err;
    ASSERT_TRUE(viewra::patch_jpeg_exif_orientation(jfif, 1, out, err)) << err;
    // Byte 2..3 must still be APP0 (FF E0), followed at offset 20 by APP1 (FF E1)
    EXPECT_EQ(out[2], 0xFF);
    EXPECT_EQ(out[3], 0xE0);
    EXPECT_EQ(out[20], 0xFF);
    EXPECT_EQ(out[21], 0xE1);
    EXPECT_EQ(viewra::extract_jpeg_exif(out).orientation, 6);

    // Big-Endian TIFF normalization resets Orientation tag to 1
    auto be_tiff = make_tiff_exif_sample(false);
    EXPECT_EQ(viewra::parse_exif_tiff(be_tiff).orientation, 6);
    auto norm = viewra::normalize_exif_orientation_to_1(be_tiff);
    EXPECT_EQ(viewra::parse_exif_tiff(norm).orientation, 1);

    // Case 2: APP1 Exif exists WITHOUT Orientation tag + odd TIFF size -> appends word-aligned IFD0
    std::vector<uint8_t> odd_tiff(31, 0); // odd size 31
    odd_tiff[0] = 'I'; odd_tiff[1] = 'I';
    odd_tiff[2] = 42; odd_tiff[3] = 0;
    odd_tiff[4] = 8; // IFD0 at 8
    odd_tiff[8] = 1; // 1 entry: Make="Hi\0" inline (count 3 <= 4)
    odd_tiff[10] = 0x0F; odd_tiff[11] = 0x01; // tag 0x010F
    odd_tiff[12] = 2; // ASCII
    odd_tiff[14] = 3; // count 3
    odd_tiff[18] = 'H'; odd_tiff[19] = 'i'; odd_tiff[20] = 0;

    std::vector<uint8_t> jpeg_case2 = {0xFF, 0xD8, 0xFF, 0xE1};
    const uint16_t seg_len = static_cast<uint16_t>(2 + 6 + odd_tiff.size());
    jpeg_case2.push_back(static_cast<uint8_t>((seg_len >> 8) & 0xFF));
    jpeg_case2.push_back(static_cast<uint8_t>(seg_len & 0xFF));
    const char hdr[6] = {'E', 'x', 'i', 'f', 0, 0};
    jpeg_case2.insert(jpeg_case2.end(), hdr, hdr + 6);
    jpeg_case2.insert(jpeg_case2.end(), odd_tiff.begin(), odd_tiff.end());
    jpeg_case2.insert(jpeg_case2.end(), {0xFF, 0xDA, 0x00, 0x04, 0x01, 0x02, 0xFF, 0xD9});

    std::vector<uint8_t> patched2;
    ASSERT_TRUE(viewra::patch_jpeg_exif_orientation(jpeg_case2, 3, patched2, err)) << err;
    auto ex2 = viewra::extract_jpeg_exif(patched2);
    EXPECT_EQ(ex2.orientation, 8);
    bool found_cam = false;
    for (const auto& e : ex2.summary) {
        if (e.key == "Camera" && e.value == "Hi") found_cam = true;
    }
    EXPECT_TRUE(found_cam);
}
