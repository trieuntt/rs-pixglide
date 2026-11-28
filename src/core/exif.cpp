#include "core/exif.hpp"

#include <algorithm>
#include <cmath>
#include <cstdio>
#include <cstring>
#include <optional>

namespace viewra {
namespace {

constexpr uint16_t kTagMake = 0x010F;
constexpr uint16_t kTagModel = 0x0110;
constexpr uint16_t kTagOrientation = 0x0112;
constexpr uint16_t kTagDateTime = 0x0132;
constexpr uint16_t kTagExifIfdPointer = 0x8769;
constexpr uint16_t kTagExposureTime = 0x829A;
constexpr uint16_t kTagFNumber = 0x829D;
constexpr uint16_t kTagIsoSpeed = 0x8827;
constexpr uint16_t kTagPhotographicSensitivity = 0x8832;
constexpr uint16_t kTagDateTimeOriginal = 0x9003;
constexpr uint16_t kTagFocalLength = 0x920A;

constexpr uint16_t kTypeAscii = 2;
constexpr uint16_t kTypeShort = 3;
constexpr uint16_t kTypeLong = 4;
constexpr uint16_t kTypeRational = 5;
constexpr uint16_t kTypeSRational = 10;

uint16_t read_u16(std::span<const uint8_t> data, size_t off, bool le) {
    if (off + 2 > data.size()) return 0;
    if (le) {
        return static_cast<uint16_t>(data[off] | (static_cast<uint16_t>(data[off + 1]) << 8));
    }
    return static_cast<uint16_t>((static_cast<uint16_t>(data[off]) << 8) | data[off + 1]);
}

uint32_t read_u32(std::span<const uint8_t> data, size_t off, bool le) {
    if (off + 4 > data.size()) return 0;
    if (le) {
        return static_cast<uint32_t>(data[off]) |
               (static_cast<uint32_t>(data[off + 1]) << 8) |
               (static_cast<uint32_t>(data[off + 2]) << 16) |
               (static_cast<uint32_t>(data[off + 3]) << 24);
    }
    return (static_cast<uint32_t>(data[off]) << 24) |
           (static_cast<uint32_t>(data[off + 1]) << 16) |
           (static_cast<uint32_t>(data[off + 2]) << 8) |
           static_cast<uint32_t>(data[off + 3]);
}

void write_u16(uint8_t* dst, uint16_t val, bool le) {
    if (le) {
        dst[0] = static_cast<uint8_t>(val & 0xFF);
        dst[1] = static_cast<uint8_t>((val >> 8) & 0xFF);
    } else {
        dst[0] = static_cast<uint8_t>((val >> 8) & 0xFF);
        dst[1] = static_cast<uint8_t>(val & 0xFF);
    }
}

void write_u32(uint8_t* dst, uint32_t val, bool le) {
    if (le) {
        dst[0] = static_cast<uint8_t>(val & 0xFF);
        dst[1] = static_cast<uint8_t>((val >> 8) & 0xFF);
        dst[2] = static_cast<uint8_t>((val >> 16) & 0xFF);
        dst[3] = static_cast<uint8_t>((val >> 24) & 0xFF);
    } else {
        dst[0] = static_cast<uint8_t>((val >> 24) & 0xFF);
        dst[1] = static_cast<uint8_t>((val >> 16) & 0xFF);
        dst[2] = static_cast<uint8_t>((val >> 8) & 0xFF);
        dst[3] = static_cast<uint8_t>(val & 0xFF);
    }
}

std::string trim_exif_str(std::string s) {
    while (!s.empty() && (s.back() == '\0' || s.back() == ' ' || s.back() == '\t' || s.back() == '\r' || s.back() == '\n')) {
        s.pop_back();
    }
    size_t start = 0;
    while (start < s.size() && (s[start] == '\0' || s[start] == ' ' || s[start] == '\t')) {
        ++start;
    }
    return s.substr(start);
}

bool starts_with_icase(std::string_view text, std::string_view prefix) {
    if (prefix.size() > text.size()) return false;
    for (size_t i = 0; i < prefix.size(); ++i) {
        char a = text[i];
        char b = prefix[i];
        if (a >= 'A' && a <= 'Z') a = static_cast<char>(a - 'A' + 'a');
        if (b >= 'A' && b <= 'Z') b = static_cast<char>(b - 'A' + 'a');
        if (a != b) return false;
    }
    return true;
}

std::span<const uint8_t> strip_exif_header(std::span<const uint8_t> bytes) {
    if (bytes.size() >= 6 && std::memcmp(bytes.data(), "Exif\0\0", 6) == 0) {
        return bytes.subspan(6);
    }
    return bytes;
}

std::string read_ascii_tag(std::span<const uint8_t> tiff, size_t entry_off, uint32_t count, bool le) {
    if (count == 0) return {};
    size_t data_off = (count <= 4) ? (entry_off + 8) : static_cast<size_t>(read_u32(tiff, entry_off + 8, le));
    if (data_off >= tiff.size()) return {};
    size_t avail = std::min<size_t>(count, tiff.size() - data_off);
    std::string s(reinterpret_cast<const char*>(tiff.data() + data_off), avail);
    const size_t nul = s.find('\0');
    if (nul != std::string::npos) s.resize(nul);
    return trim_exif_str(std::move(s));
}

std::optional<double> read_rational_tag(std::span<const uint8_t> tiff, size_t entry_off, uint16_t type, uint32_t count, bool le) {
    if (count == 0) return std::nullopt;
    size_t data_off = static_cast<size_t>(read_u32(tiff, entry_off + 8, le));
    if (data_off + 8 > tiff.size()) return std::nullopt;
    if (type == kTypeRational) {
        uint32_t num = read_u32(tiff, data_off, le);
        uint32_t den = read_u32(tiff, data_off + 4, le);
        if (den == 0) return std::nullopt;
        return static_cast<double>(num) / static_cast<double>(den);
    }
    if (type == kTypeSRational) {
        int32_t num = static_cast<int32_t>(read_u32(tiff, data_off, le));
        int32_t den = static_cast<int32_t>(read_u32(tiff, data_off + 4, le));
        if (den == 0) return std::nullopt;
        return static_cast<double>(num) / static_cast<double>(den);
    }
    return std::nullopt;
}

std::optional<uint32_t> read_int_tag(std::span<const uint8_t> tiff, size_t entry_off, uint16_t type, uint32_t count, bool le) {
    if (count == 0) return std::nullopt;
    if (type == kTypeShort) {
        if (count <= 2) {
            return read_u16(tiff, entry_off + 8, le);
        }
        size_t off = static_cast<size_t>(read_u32(tiff, entry_off + 8, le));
        if (off + 2 > tiff.size()) return std::nullopt;
        return read_u16(tiff, off, le);
    }
    if (type == kTypeLong) {
        if (count == 1) {
            return read_u32(tiff, entry_off + 8, le);
        }
        size_t off = static_cast<size_t>(read_u32(tiff, entry_off + 8, le));
        if (off + 4 > tiff.size()) return std::nullopt;
        return read_u32(tiff, off, le);
    }
    return std::nullopt;
}

struct ParsedRawFields {
    std::string make;
    std::string model;
    std::string date_time;
    std::string date_time_original;
    std::optional<double> exposure;
    std::optional<double> f_number;
    std::optional<uint32_t> iso;
    std::optional<double> focal_length;
    std::optional<int> orientation;
    uint32_t exif_ifd_offset = 0;
};

void parse_ifd(std::span<const uint8_t> tiff, size_t ifd_off, bool le, ParsedRawFields& out) {
    if (ifd_off + 2 > tiff.size()) return;
    uint16_t num_entries = read_u16(tiff, ifd_off, le);
    size_t pos = ifd_off + 2;
    for (uint16_t i = 0; i < num_entries; ++i) {
        if (pos + 12 > tiff.size()) break;
        uint16_t tag = read_u16(tiff, pos, le);
        uint16_t type = read_u16(tiff, pos + 2, le);
        uint32_t count = read_u32(tiff, pos + 4, le);

        switch (tag) {
            case kTagMake:
                if (type == kTypeAscii) out.make = read_ascii_tag(tiff, pos, count, le);
                break;
            case kTagModel:
                if (type == kTypeAscii) out.model = read_ascii_tag(tiff, pos, count, le);
                break;
            case kTagDateTime:
                if (type == kTypeAscii) out.date_time = read_ascii_tag(tiff, pos, count, le);
                break;
            case kTagDateTimeOriginal:
                if (type == kTypeAscii) out.date_time_original = read_ascii_tag(tiff, pos, count, le);
                break;
            case kTagOrientation:
                if (auto v = read_int_tag(tiff, pos, type, count, le)) {
                    if (*v >= 1 && *v <= 8) out.orientation = static_cast<int>(*v);
                }
                break;
            case kTagExifIfdPointer:
                if (auto v = read_int_tag(tiff, pos, type, count, le)) {
                    out.exif_ifd_offset = *v;
                }
                break;
            case kTagExposureTime:
                out.exposure = read_rational_tag(tiff, pos, type, count, le);
                break;
            case kTagFNumber:
                out.f_number = read_rational_tag(tiff, pos, type, count, le);
                break;
            case kTagIsoSpeed:
            case kTagPhotographicSensitivity:
                if (!out.iso.has_value()) {
                    out.iso = read_int_tag(tiff, pos, type, count, le);
                }
                break;
            case kTagFocalLength:
                out.focal_length = read_rational_tag(tiff, pos, type, count, le);
                break;
            default:
                break;
        }
        pos += 12;
    }
}

struct JpegApp1Location {
    size_t marker_offset = 0;  // offset of 0xFF 0xE1
    size_t payload_offset = 0; // offset right after 2-byte length
    size_t payload_size = 0;   // length - 2
};

std::optional<JpegApp1Location> find_jpeg_exif_app1(std::span<const uint8_t> jpeg) {
    if (jpeg.size() < 4 || jpeg[0] != 0xFF || jpeg[1] != 0xD8) {
        return std::nullopt;
    }
    size_t pos = 2;
    while (pos + 2 <= jpeg.size()) {
        if (jpeg[pos] != 0xFF) break;
        while (pos < jpeg.size() && jpeg[pos] == 0xFF) ++pos;
        if (pos >= jpeg.size()) break;
        uint8_t marker = jpeg[pos++];
        // Standalone markers without length
        if (marker == 0xD9 || marker == 0xDA) break; // EOI or SOS
        if (marker == 0x00 || (marker >= 0xD0 && marker <= 0xD7) || marker == 0x01) continue;

        if (pos + 2 > jpeg.size()) break;
        uint16_t seg_len = static_cast<uint16_t>((static_cast<uint16_t>(jpeg[pos]) << 8) | jpeg[pos + 1]);
        if (seg_len < 2 || pos + seg_len > jpeg.size()) break;

        size_t payload_off = pos + 2;
        size_t payload_sz = static_cast<size_t>(seg_len - 2);
        if (marker == 0xE1 && payload_sz >= 14 && std::memcmp(jpeg.data() + payload_off, "Exif\0\0", 6) == 0) {
            return JpegApp1Location{pos - 2, payload_off, payload_sz};
        }
        pos += seg_len;
    }
    return std::nullopt;
}

std::vector<uint8_t> build_minimal_exif_app1(int orientation) {
    // 0xFF 0xE1 [len_hi len_lo] "Exif\0\0" + TIFF LE header (8) + IFD0 count(2) + 1 entry(12) + next_ifd(4) = 32 bytes payload
    std::vector<uint8_t> seg(2 + 2 + 6 + 8 + 2 + 12 + 4, 0);
    seg[0] = 0xFF;
    seg[1] = 0xE1;
    uint16_t seg_len = static_cast<uint16_t>(seg.size() - 2); // 34
    seg[2] = static_cast<uint8_t>((seg_len >> 8) & 0xFF);
    seg[3] = static_cast<uint8_t>(seg_len & 0xFF);
    std::memcpy(&seg[4], "Exif\0\0", 6);
    // TIFF Little-Endian header at offset 10
    seg[10] = 'I';
    seg[11] = 'I';
    write_u16(&seg[12], 42, true);
    write_u32(&seg[14], 8, true); // IFD0 offset = 8
    // IFD0 at offset 18
    write_u16(&seg[18], 1, true); // 1 entry
    // Entry 0: Orientation (0x0112), SHORT (3), count 1, value = orientation
    write_u16(&seg[20], kTagOrientation, true);
    write_u16(&seg[22], kTypeShort, true);
    write_u32(&seg[24], 1, true);
    write_u16(&seg[28], static_cast<uint16_t>(orientation), true);
    // Next IFD = 0 at offset 32..35 (already 0)
    return seg;
}

} // namespace

int rotate_orientation_tag(int current, int steps_cw) noexcept {
    static constexpr int kCwMap[9] = {1, 6, 7, 8, 5, 2, 3, 4, 1};
    int orient = (current >= 1 && current <= 8) ? current : 1;
    int steps = ((steps_cw % 4) + 4) % 4;
    for (int i = 0; i < steps; ++i) {
        orient = kCwMap[orient];
    }
    return orient;
}

std::string_view orientation_label(int orientation) noexcept {
    switch (orientation) {
        case 1: return "Normal (0°)";
        case 2: return "Flipped Horizontal";
        case 3: return "Rotated 180°";
        case 4: return "Flipped Vertical";
        case 5: return "Transposed";
        case 6: return "Rotated 90° CW";
        case 7: return "Transverse";
        case 8: return "Rotated 90° CCW";
        default: return "";
    }
}

ExifData parse_exif_tiff(std::span<const uint8_t> bytes) {
    ExifData result;
    auto tiff = strip_exif_header(bytes);
    if (tiff.size() < 8) return result;

    bool le = false;
    if (tiff[0] == 'I' && tiff[1] == 'I') {
        le = true;
    } else if (tiff[0] == 'M' && tiff[1] == 'M') {
        le = false;
    } else {
        return result;
    }

    if (read_u16(tiff, 2, le) != 42) return result;
    uint32_t ifd0_off = read_u32(tiff, 4, le);
    if (ifd0_off < 8 || ifd0_off >= tiff.size()) return result;

    ParsedRawFields raw;
    parse_ifd(tiff, ifd0_off, le, raw);
    if (raw.exif_ifd_offset >= 8 && raw.exif_ifd_offset < tiff.size()) {
        parse_ifd(tiff, raw.exif_ifd_offset, le, raw);
    }

    if (raw.orientation.has_value()) {
        result.orientation = *raw.orientation;
    }

    if (!raw.make.empty() && !raw.model.empty()) {
        std::string cam = starts_with_icase(raw.model, raw.make)
                              ? raw.model
                              : (raw.make + " " + raw.model);
        result.summary.push_back({"Camera", std::move(cam)});
    } else if (!raw.model.empty() || !raw.make.empty()) {
        result.summary.push_back({"Camera", !raw.model.empty() ? raw.model : raw.make});
    }

    const std::string& dt = !raw.date_time_original.empty() ? raw.date_time_original : raw.date_time;
    if (!dt.empty()) {
        result.summary.push_back({"Date Taken", dt});
    }

    char buf[64]{};
    if (raw.exposure.has_value() && std::isfinite(*raw.exposure) && *raw.exposure > 0.0) {
        if (*raw.exposure >= 1e-6 && *raw.exposure < 1.0) {
            long long denom = std::llround(1.0 / *raw.exposure);
            if (denom > 0) {
                std::snprintf(buf, sizeof(buf), "1/%lld s", denom);
                result.summary.push_back({"Exposure", buf});
            }
        } else if (*raw.exposure >= 1.0) {
            std::snprintf(buf, sizeof(buf), "%.2f s", *raw.exposure);
            result.summary.push_back({"Exposure", buf});
        }
    }

    if (raw.f_number.has_value() && *raw.f_number > 0.0) {
        std::snprintf(buf, sizeof(buf), "f/%.1f", *raw.f_number);
        result.summary.push_back({"Aperture", buf});
    }

    if (raw.iso.has_value() && *raw.iso > 0) {
        std::snprintf(buf, sizeof(buf), "ISO %u", *raw.iso);
        result.summary.push_back({"ISO", buf});
    }

    if (raw.focal_length.has_value() && *raw.focal_length > 0.0) {
        std::snprintf(buf, sizeof(buf), "%.1f mm", *raw.focal_length);
        result.summary.push_back({"Focal Length", buf});
    }

    if (raw.orientation.has_value()) {
        auto lbl = orientation_label(*raw.orientation);
        if (!lbl.empty()) {
            result.summary.push_back({"Orientation", std::string(lbl)});
        }
    }

    return result;
}

ExifData extract_jpeg_exif(std::span<const uint8_t> jpeg_bytes) {
    auto loc = find_jpeg_exif_app1(jpeg_bytes);
    if (!loc.has_value()) return {};
    return parse_exif_tiff(jpeg_bytes.subspan(loc->payload_offset, loc->payload_size));
}

std::vector<uint8_t> extract_jpeg_exif_raw(std::span<const uint8_t> jpeg_bytes) {
    auto loc = find_jpeg_exif_app1(jpeg_bytes);
    if (!loc.has_value() || loc->payload_size <= 6) return {};
    auto tiff = jpeg_bytes.subspan(loc->payload_offset + 6, loc->payload_size - 6);
    return std::vector<uint8_t>(tiff.begin(), tiff.end());
}

bool patch_jpeg_exif_orientation(
    std::span<const uint8_t> jpeg_bytes,
    int steps_cw,
    std::vector<uint8_t>& out_jpeg,
    std::string& error
) {
    if (jpeg_bytes.size() < 4 || jpeg_bytes[0] != 0xFF || jpeg_bytes[1] != 0xD8) {
        error = "Not a valid JPEG file.";
        return false;
    }

    const int steps = ((steps_cw % 4) + 4) % 4;
    if (steps == 0) {
        out_jpeg.assign(jpeg_bytes.begin(), jpeg_bytes.end());
        return true;
    }

    auto app1 = find_jpeg_exif_app1(jpeg_bytes);
    if (app1.has_value()) {
        const size_t tiff_start = app1->payload_offset + 6;
        const size_t tiff_size = app1->payload_size - 6;
        if (tiff_size >= 8) {
            auto tiff = jpeg_bytes.subspan(tiff_start, tiff_size);
            const bool is_le = (tiff[0] == 'I' && tiff[1] == 'I');
            const bool is_be = (tiff[0] == 'M' && tiff[1] == 'M');
            if ((is_le || is_be) && read_u16(tiff, 2, is_le) == 42) {
                const uint32_t ifd0_off = read_u32(tiff, 4, is_le);
                if (ifd0_off >= 8 && ifd0_off + 2 <= tiff_size) {
                    const uint16_t num_entries = read_u16(tiff, ifd0_off, is_le);
                    // Case 1: Orientation tag already exists -> patch 2 bytes in place!
                    for (uint16_t i = 0; i < num_entries; ++i) {
                        const size_t entry_off = static_cast<size_t>(ifd0_off) + 2 + static_cast<size_t>(i) * 12;
                        if (entry_off + 12 > tiff_size) break;
                        const uint16_t tag = read_u16(tiff, entry_off, is_le);
                        const uint16_t type = read_u16(tiff, entry_off + 2, is_le);
                        const uint32_t count = read_u32(tiff, entry_off + 4, is_le);
                        if (tag == kTagOrientation && type == kTypeShort && count == 1) {
                            const int cur = static_cast<int>(read_u16(tiff, entry_off + 8, is_le));
                            const int next = rotate_orientation_tag(cur, steps);
                            out_jpeg.assign(jpeg_bytes.begin(), jpeg_bytes.end());
                            write_u16(&out_jpeg[tiff_start + entry_off + 8], static_cast<uint16_t>(next), is_le);
                            return true;
                        }
                    }

                    // Case 2: Valid APP1 exists without Orientation tag -> append a new word-aligned IFD0 block at end of TIFF
                    // (keeps all existing offset references inside the TIFF 100% valid!).
                    const size_t align_pad = (tiff_size & 1u);
                    const size_t new_ifd0_off = tiff_size + align_pad;
                    const size_t new_ifd0_size = 2 + static_cast<size_t>(num_entries + 1) * 12 + 4;
                    const size_t new_payload_size = app1->payload_size + align_pad + new_ifd0_size;
                    if (static_cast<size_t>(ifd0_off) + 2 + static_cast<size_t>(num_entries) * 12 + 4 <= tiff_size) {
                        if (new_payload_size + 2 > 65535) {
                            error = "EXIF APP1 segment is too large to add Orientation tag without losing metadata.";
                            return false;
                        }
                        std::vector<uint8_t> new_tiff(tiff.begin(), tiff.end());
                        // Copy original entries and insert Orientation in ascending tag order
                        struct RawEntry { uint16_t tag; uint8_t bytes[12]; };
                        std::vector<RawEntry> entries;
                        entries.reserve(num_entries + 1);
                        for (uint16_t i = 0; i < num_entries; ++i) {
                            size_t eoff = static_cast<size_t>(ifd0_off) + 2 + static_cast<size_t>(i) * 12;
                            RawEntry re{};
                            re.tag = read_u16(tiff, eoff, is_le);
                            std::memcpy(re.bytes, tiff.data() + eoff, 12);
                            entries.push_back(re);
                        }
                        RawEntry orient_entry{};
                        orient_entry.tag = kTagOrientation;
                        write_u16(&orient_entry.bytes[0], kTagOrientation, is_le);
                        write_u16(&orient_entry.bytes[2], kTypeShort, is_le);
                        write_u32(&orient_entry.bytes[4], 1, is_le);
                        write_u16(&orient_entry.bytes[8], static_cast<uint16_t>(rotate_orientation_tag(1, steps)), is_le);
                        entries.push_back(orient_entry);
                        std::stable_sort(entries.begin(), entries.end(), [](const RawEntry& a, const RawEntry& b) {
                            return a.tag < b.tag;
                        });

                        uint32_t next_ifd_ptr = read_u32(
                            tiff, static_cast<size_t>(ifd0_off) + 2 + static_cast<size_t>(num_entries) * 12, is_le);

                        new_tiff.resize(new_ifd0_off + new_ifd0_size, 0);
                        write_u32(&new_tiff[4], static_cast<uint32_t>(new_ifd0_off), is_le);
                        write_u16(&new_tiff[new_ifd0_off], static_cast<uint16_t>(entries.size()), is_le);
                        for (size_t i = 0; i < entries.size(); ++i) {
                            std::memcpy(&new_tiff[new_ifd0_off + 2 + i * 12], entries[i].bytes, 12);
                        }
                        write_u32(&new_tiff[new_ifd0_off + 2 + entries.size() * 12], next_ifd_ptr, is_le);

                        out_jpeg.clear();
                        out_jpeg.reserve(jpeg_bytes.size() + align_pad + new_ifd0_size);
                        out_jpeg.insert(out_jpeg.end(), jpeg_bytes.begin(), jpeg_bytes.begin() + app1->marker_offset);
                        out_jpeg.push_back(0xFF);
                        out_jpeg.push_back(0xE1);
                        uint16_t new_seg_len = static_cast<uint16_t>(new_payload_size + 2);
                        out_jpeg.push_back(static_cast<uint8_t>((new_seg_len >> 8) & 0xFF));
                        out_jpeg.push_back(static_cast<uint8_t>(new_seg_len & 0xFF));
                        const char hdr[6] = {'E', 'x', 'i', 'f', '\0', '\0'};
                        out_jpeg.insert(out_jpeg.end(), hdr, hdr + 6);
                        out_jpeg.insert(out_jpeg.end(), new_tiff.begin(), new_tiff.end());
                        const size_t after_app1 = app1->payload_offset + app1->payload_size;
                        out_jpeg.insert(out_jpeg.end(), jpeg_bytes.begin() + after_app1, jpeg_bytes.end());
                        return true;
                    }
                }
            }
        }
    }

    // Case 3: No valid EXIF APP1 present -> insert clean minimal APP1 after SOI (and any JFIF APP0)
    const int new_orient = rotate_orientation_tag(1, steps);
    auto min_app1 = build_minimal_exif_app1(new_orient);
    const size_t ins_off = jpeg_app1_insert_offset(jpeg_bytes);
    out_jpeg.clear();
    out_jpeg.reserve(jpeg_bytes.size() + min_app1.size());
    out_jpeg.insert(out_jpeg.end(), jpeg_bytes.begin(), jpeg_bytes.begin() + ins_off);
    out_jpeg.insert(out_jpeg.end(), min_app1.begin(), min_app1.end());
    out_jpeg.insert(out_jpeg.end(), jpeg_bytes.begin() + ins_off, jpeg_bytes.end());
    return true;
}

size_t jpeg_app1_insert_offset(std::span<const uint8_t> jpeg_bytes) noexcept {
    if (jpeg_bytes.size() < 2 || jpeg_bytes[0] != 0xFF || jpeg_bytes[1] != 0xD8) {
        return 0;
    }
    size_t pos = 2;
    // Preserve JFIF 1.02 ordering: keep APP0 (FF E0) immediately after SOI
    if (pos + 4 <= jpeg_bytes.size() && jpeg_bytes[pos] == 0xFF && jpeg_bytes[pos + 1] == 0xE0) {
        uint16_t seg_len = static_cast<uint16_t>((static_cast<uint16_t>(jpeg_bytes[pos + 2]) << 8) | jpeg_bytes[pos + 3]);
        if (seg_len >= 2 && pos + 2 + seg_len <= jpeg_bytes.size()) {
            pos += 2 + static_cast<size_t>(seg_len);
        }
    }
    return pos;
}

std::vector<uint8_t> normalize_exif_orientation_to_1(std::span<const uint8_t> tiff_bytes) {
    auto stripped = strip_exif_header(tiff_bytes);
    std::vector<uint8_t> out(stripped.begin(), stripped.end());
    if (out.size() < 8) return out;
    const bool is_le = (out[0] == 'I' && out[1] == 'I');
    const bool is_be = (out[0] == 'M' && out[1] == 'M');
    if ((!is_le && !is_be) || read_u16(out, 2, is_le) != 42) return out;
    const uint32_t ifd0_off = read_u32(out, 4, is_le);
    if (ifd0_off < 8 || ifd0_off + 2 > out.size()) return out;
    const uint16_t num_entries = read_u16(out, ifd0_off, is_le);
    for (uint16_t i = 0; i < num_entries; ++i) {
        size_t eoff = static_cast<size_t>(ifd0_off) + 2 + static_cast<size_t>(i) * 12;
        if (eoff + 12 > out.size()) break;
        if (read_u16(out, eoff, is_le) == kTagOrientation &&
            read_u16(out, eoff + 2, is_le) == kTypeShort &&
            read_u32(out, eoff + 4, is_le) == 1) {
            write_u16(&out[eoff + 8], 1, is_le);
            break;
        }
    }
    return out;
}

} // namespace viewra
