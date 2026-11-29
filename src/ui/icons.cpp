#include "ui/icons.hpp"

#include <shlwapi.h>

#include <algorithm>
#include <cmath>
#include <cstdio>
#include <string>
#include <string_view>

using Microsoft::WRL::ComPtr;

namespace viewra::ui {
namespace {

std::string color_to_hex(D2D1_COLOR_F c) {
    auto ch = [](float v) -> unsigned int {
        return static_cast<unsigned int>(std::clamp(static_cast<int>(v * 255.0f + 0.5f), 0, 255));
    };
    char buf[16]{};
    std::snprintf(buf, sizeof(buf), "#%02X%02X%02X", ch(c.r), ch(c.g), ch(c.b));
    return buf;
}

uint32_t pack_rgba(D2D1_COLOR_F c) {
    auto ch = [](float v) -> uint32_t {
        return static_cast<uint32_t>(std::clamp(static_cast<int>(v * 255.0f + 0.5f), 0, 255));
    };
    return (ch(c.r) << 24) | (ch(c.g) << 16) | (ch(c.b) << 8) | ch(c.a);
}

std::string wrap_svg(int dim, const char* stroke_w, const std::string& hex, const std::string& body) {
    std::string out;
    out.reserve(body.size() + 180);
    out += "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 ";
    out += std::to_string(dim);
    out += ' ';
    out += std::to_string(dim);
    out += "\" fill=\"none\" stroke=\"";
    out += hex;
    out += "\" stroke-width=\"";
    out += stroke_w;
    out += "\" stroke-linecap=\"round\" stroke-linejoin=\"round\">";
    out += body;
    out += "</svg>";
    return out;
}

// ============================================================================
// 16x16 Optical Grid — exact 1px solid strokes on .5 pixel centers
// ============================================================================
std::string build_svg_16(IconId id, const std::string& hex) {
    switch (id) {
        case IconId::Prev:
            return wrap_svg(16, "1.25", hex, R"(<polyline points="10.5 3 5.5 8 10.5 13"/>)");
        case IconId::Next:
            return wrap_svg(16, "1.25", hex, R"(<polyline points="5.5 3 10.5 8 5.5 13"/>)");
        case IconId::ZoomIn:
            // Circle center (6.5, 6.5) r=5 -> spans exact pixels 1..11; + arms on exact row/col 6.5
            return wrap_svg(16, "1", hex,
                R"(<circle cx="6.5" cy="6.5" r="5"/>)"
                R"(<line x1="10.2" y1="10.2" x2="14.5" y2="14.5"/>)"
                R"(<line x1="4.5" y1="6.5" x2="8.5" y2="6.5"/>)"
                R"(<line x1="6.5" y1="4.5" x2="6.5" y2="8.5"/>)");
        case IconId::ZoomOut:
            return wrap_svg(16, "1", hex,
                R"(<circle cx="6.5" cy="6.5" r="5"/>)"
                R"(<line x1="10.2" y1="10.2" x2="14.5" y2="14.5"/>)"
                R"(<line x1="4.5" y1="6.5" x2="8.5" y2="6.5"/>)");
        case IconId::RotateLeft:
            // Center (8.5, 8.5) r=5; exact 3-4-5 Pythagorean arc end at (4.5, 5.5)
            return wrap_svg(16, "1", hex,
                R"(<path d="M3.5 8.5a5 5 0 1 0 1-3"/>)"
                R"(<polyline points="4.5 2.5 4.5 5.5 7.5 5.5"/>)");
        case IconId::RotateRight:
            // Exact horizontal mirror of RotateLeft around x=8.0
            return wrap_svg(16, "1", hex,
                R"(<path d="M12.5 8.5a5 5 0 1 1-1-3"/>)"
                R"(<polyline points="11.5 2.5 11.5 5.5 8.5 5.5"/>)");
        case IconId::Explorer:
            return wrap_svg(16, "1", hex,
                R"(<path d="M1.5 4.5a1 1 0 0 1 1-1h3.5l1.5 2h6a1 1 0 0 1 1 1v6a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1z"/>)");
        case IconId::Edit:
            return wrap_svg(16, "1", hex,
                R"(<path d="M8.5 2.5h-5a1 1 0 0 0-1 1v9a1 1 0 0 0 1 1h9a1 1 0 0 0 1-1v-5"/>)"
                R"(<path d="M12.5 1.5l2 2-6.5 6.5-2.5.5.5-2.5z"/>)");
        case IconId::SaveAs:
            return wrap_svg(16, "1", hex,
                R"(<path d="M2.5 3.5a1 1 0 0 1 1-1h8l2 2v8a1 1 0 0 1-1 1h-9a1 1 0 0 1-1-1z"/>)"
                R"(<path d="M5.5 2.5v3h5v-3"/>)"
                R"(<path d="M4.5 13.5v-4h7v4"/>)");
        case IconId::Resize:
            return wrap_svg(16, "1", hex,
                R"(<rect x="2.5" y="2.5" width="11" height="11" rx="1.5"/>)"
                R"(<path d="M2.5 8.5h4a1 1 0 0 1 1 1v4"/>)"
                R"(<polyline points="9.5 4.5 11.5 4.5 11.5 6.5"/>)"
                R"(<line x1="11.5" y1="4.5" x2="8.5" y2="7.5"/>)");
        case IconId::Crop:
            return wrap_svg(16, "1", hex,
                R"(<path d="M4.5 1.5v9a1 1 0 0 0 1 1h9"/>)"
                R"(<path d="M1.5 4.5h9a1 1 0 0 1 1 1v9"/>)");
        case IconId::Transform:
            return wrap_svg(16, "1", hex,
                R"(<line x1="7.5" y1="2" x2="7.5" y2="14" stroke-dasharray="1.5 2"/>)"
                R"(<path d="M5.5 4.5L1.5 12.5h4z"/>)"
                R"(<path d="M9.5 4.5L13.5 12.5h-4z"/>)");
        case IconId::Delete:
            return wrap_svg(16, "1", hex,
                R"(<line x1="2.5" y1="4.5" x2="13.5" y2="4.5"/>)"
                R"(<path d="M6.5 4.5v-1a1 1 0 0 1 1-1h1a1 1 0 0 1 1 1v1"/>)"
                R"(<path d="M3.5 4.5l.8 8a1 1 0 0 0 1 1h5.4a1 1 0 0 0 1-1l.8-8"/>)"
                R"(<line x1="6.5" y1="7.5" x2="6.5" y2="11.5"/>)"
                R"(<line x1="9.5" y1="7.5" x2="9.5" y2="11.5"/>)");
        case IconId::Info:
            return wrap_svg(16, "1", hex,
                "<circle cx=\"7.5\" cy=\"7.5\" r=\"6\"/>"
                "<line x1=\"7.5\" y1=\"7.5\" x2=\"7.5\" y2=\"10.5\"/>"
                "<circle cx=\"7.5\" cy=\"4.7\" r=\"0.75\" fill=\"" + hex + "\" stroke=\"none\"/>");
        case IconId::Settings:
            // Sculpted 6-tooth Windows 11 Fluent gear (top/bottom tips on exact y=1.5 / y=14.5)
            return wrap_svg(16, "1", hex,
                R"(<path d="M6.76 3.52 L6.85 1.5 L9.15 1.5 L9.24 3.52 A4.65 4.65 0 0 1 11.26 4.68 L13.06 3.76 L14.2 5.74 L12.5 6.84 A4.65 4.65 0 0 1 12.5 9.16 L14.2 10.26 L13.06 12.24 L11.26 11.32 A4.65 4.65 0 0 1 9.24 12.48 L9.15 14.5 L6.85 14.5 L6.76 12.48 A4.65 4.65 0 0 1 4.74 11.32 L2.94 12.24 L1.8 10.26 L3.5 9.16 A4.65 4.65 0 0 1 3.5 6.84 L1.8 5.74 L2.94 3.76 L4.74 4.68 A4.65 4.65 0 0 1 6.76 3.52Z"/>)"
                R"(<circle cx="8" cy="8" r="2.05"/>)");
        case IconId::Fullscreen:
            return wrap_svg(16, "1", hex,
                R"(<polyline points="9.5 2.5 13.5 2.5 13.5 6.5"/>)"
                R"(<line x1="13.5" y1="2.5" x2="9.5" y2="6.5"/>)"
                R"(<polyline points="6.5 13.5 2.5 13.5 2.5 9.5"/>)"
                R"(<line x1="2.5" y1="13.5" x2="6.5" y2="9.5"/>)");
        case IconId::ExitFullscreen:
            return wrap_svg(16, "1", hex,
                R"(<polyline points="2.5 9.5 6.5 9.5 6.5 13.5"/>)"
                R"(<line x1="6.5" y1="9.5" x2="2.5" y2="13.5"/>)"
                R"(<polyline points="13.5 6.5 9.5 6.5 9.5 2.5"/>)"
                R"(<line x1="9.5" y1="6.5" x2="13.5" y2="2.5"/>)");
        case IconId::Close:
            return wrap_svg(16, "1.25", hex,
                R"(<line x1="3.5" y1="3.5" x2="12.5" y2="12.5"/>)"
                R"(<line x1="12.5" y1="3.5" x2="3.5" y2="12.5"/>)");
        case IconId::ImagePlaceholder:
            return wrap_svg(16, "1", hex,
                R"(<rect x="2.5" y="2.5" width="11" height="11" rx="1.5"/>)"
                R"(<circle cx="10.5" cy="5.5" r="1"/>)"
                R"(<path d="M2.5 11.5l3-3 2 2 2-2 4 3"/>)");
        case IconId::Check:
            return wrap_svg(16, "1.6", hex, R"(<polyline points="3.5 8.5 6.5 11.5 12.5 4.5"/>)");
        case IconId::ChevronDown:
            return wrap_svg(16, "1.25", hex, R"(<polyline points="4 6.5 8 10.5 12 6.5"/>)");
        default:
            return wrap_svg(16, "1", hex, "");
    }
}

// ============================================================================
// 20x20 Optical Grid — exact 1px solid strokes on .5 pixel centers (125% DPI)
// ============================================================================
std::string build_svg_20(IconId id, const std::string& hex) {
    switch (id) {
        case IconId::Prev:
            return wrap_svg(20, "1.25", hex, R"(<polyline points="12.5 4 6.5 10 12.5 16"/>)");
        case IconId::Next:
            return wrap_svg(20, "1.25", hex, R"(<polyline points="7.5 4 13.5 10 7.5 16"/>)");
        case IconId::ZoomIn:
            return wrap_svg(20, "1", hex,
                R"(<circle cx="8.5" cy="8.5" r="6"/>)"
                R"(<line x1="12.8" y1="12.8" x2="17.5" y2="17.5"/>)"
                R"(<line x1="5.5" y1="8.5" x2="11.5" y2="8.5"/>)"
                R"(<line x1="8.5" y1="5.5" x2="8.5" y2="11.5"/>)");
        case IconId::ZoomOut:
            return wrap_svg(20, "1", hex,
                R"(<circle cx="8.5" cy="8.5" r="6"/>)"
                R"(<line x1="12.8" y1="12.8" x2="17.5" y2="17.5"/>)"
                R"(<line x1="5.5" y1="8.5" x2="11.5" y2="8.5"/>)");
        case IconId::RotateLeft:
            // Center (10.5, 10.5) r=6; joins seamlessly into arrowhead corner (5.5, 6.5)
            return wrap_svg(20, "1", hex,
                R"(<path d="M4.5 10.5a6 6 0 1 0 1.2-3.6L5.5 6.5"/>)"
                R"(<polyline points="5.5 3.5 5.5 6.5 8.5 6.5"/>)");
        case IconId::RotateRight:
            return wrap_svg(20, "1", hex,
                R"(<path d="M15.5 10.5a6 6 0 1 1-1.2-3.6L14.5 6.5"/>)"
                R"(<polyline points="14.5 3.5 14.5 6.5 11.5 6.5"/>)");
        case IconId::Explorer:
            return wrap_svg(20, "1", hex,
                R"(<path d="M2.5 5.5a1 1 0 0 1 1-1h4l2 2h7a1 1 0 0 1 1 1v8a1 1 0 0 1-1 1h-13a1 1 0 0 1-1-1z"/>)");
        case IconId::Edit:
            return wrap_svg(20, "1", hex,
                R"(<path d="M10.5 3.5h-6a1 1 0 0 0-1 1v11a1 1 0 0 0 1 1h11a1 1 0 0 0 1-1v-6"/>)"
                R"(<path d="M15 2.5l2.5 2.5-8 8-3 .5.5-3z"/>)");
        case IconId::SaveAs:
            return wrap_svg(20, "1", hex,
                R"(<path d="M3.5 4.5a1 1 0 0 1 1-1h9.5l2.5 2.5v9.5a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1z"/>)"
                R"(<path d="M6.5 3.5v4h7v-4"/>)"
                R"(<path d="M5.5 16.5v-5h9v5"/>)");
        case IconId::Resize:
            return wrap_svg(20, "1", hex,
                R"(<rect x="2.5" y="2.5" width="15" height="15" rx="2"/>)"
                R"(<path d="M2.5 10.5h6a1 1 0 0 1 1 1v6"/>)"
                R"(<polyline points="11.5 5.5 14.5 5.5 14.5 8.5"/>)"
                R"(<line x1="14.5" y1="5.5" x2="10.5" y2="9.5"/>)");
        case IconId::Crop:
            return wrap_svg(20, "1", hex,
                R"(<path d="M5.5 2.5v11a1 1 0 0 0 1 1h11"/>)"
                R"(<path d="M2.5 5.5h11a1 1 0 0 1 1 1v11"/>)");
        case IconId::Transform:
            return wrap_svg(20, "1", hex,
                R"(<line x1="9.5" y1="2.5" x2="9.5" y2="17.5" stroke-dasharray="2 2"/>)"
                R"(<path d="M7.5 5.5L2.5 15.5h5z"/>)"
                R"(<path d="M11.5 5.5L16.5 15.5h-5z"/>)");
        case IconId::Delete:
            return wrap_svg(20, "1", hex,
                R"(<line x1="3.5" y1="5.5" x2="16.5" y2="5.5"/>)"
                R"(<path d="M7.5 5.5v-1a1 1 0 0 1 1-1h3a1 1 0 0 1 1 1v1"/>)"
                R"(<path d="M4.5 5.5l1 10a1 1 0 0 0 1 1h7a1 1 0 0 0 1-1l1-10"/>)"
                R"(<line x1="8.5" y1="8.5" x2="8.5" y2="13.5"/>)"
                R"(<line x1="11.5" y1="8.5" x2="11.5" y2="13.5"/>)");
        case IconId::Info:
            return wrap_svg(20, "1", hex,
                "<circle cx=\"9.5\" cy=\"9.5\" r=\"7\"/>"
                "<line x1=\"9.5\" y1=\"9.5\" x2=\"9.5\" y2=\"13.5\"/>"
                "<circle cx=\"9.5\" cy=\"6.2\" r=\"0.85\" fill=\"" + hex + "\" stroke=\"none\"/>");
        case IconId::Settings:
            return wrap_svg(20, "1.15", hex,
                R"(<path d="M8.5 4.76 L8.61 2.5 L11.39 2.5 L11.5 4.76 A5.45 5.45 0 0 1 13.79 6.08 L15.8 5.05 L17.19 7.45 L15.29 8.68 A5.45 5.45 0 0 1 15.29 11.32 L17.19 12.55 L15.8 14.95 L13.79 13.92 A5.45 5.45 0 0 1 11.5 15.24 L11.39 17.5 L8.61 17.5 L8.5 15.24 A5.45 5.45 0 0 1 6.21 13.92 L4.2 14.95 L2.81 12.55 L4.71 11.32 A5.45 5.45 0 0 1 4.71 8.68 L2.81 7.45 L4.2 5.05 L6.21 6.08 A5.45 5.45 0 0 1 8.5 4.76Z"/>)"
                R"(<circle cx="10" cy="10" r="2.45"/>)");
        case IconId::Fullscreen:
            return wrap_svg(20, "1", hex,
                R"(<polyline points="12.5 3.5 16.5 3.5 16.5 7.5"/>)"
                R"(<line x1="16.5" y1="3.5" x2="11.5" y2="8.5"/>)"
                R"(<polyline points="7.5 16.5 3.5 16.5 3.5 12.5"/>)"
                R"(<line x1="3.5" y1="16.5" x2="8.5" y2="11.5"/>)");
        case IconId::ExitFullscreen:
            return wrap_svg(20, "1", hex,
                R"(<polyline points="3.5 11.5 8.5 11.5 8.5 16.5"/>)"
                R"(<line x1="8.5" y1="11.5" x2="3.5" y2="16.5"/>)"
                R"(<polyline points="16.5 8.5 11.5 8.5 11.5 3.5"/>)"
                R"(<line x1="11.5" y1="8.5" x2="16.5" y2="3.5"/>)");
        case IconId::Close:
            return wrap_svg(20, "1.25", hex,
                R"(<line x1="4.5" y1="4.5" x2="15.5" y2="15.5"/>)"
                R"(<line x1="15.5" y1="4.5" x2="4.5" y2="15.5"/>)");
        case IconId::ImagePlaceholder:
            return wrap_svg(20, "1", hex,
                R"(<rect x="2.5" y="2.5" width="15" height="15" rx="2"/>)"
                R"(<circle cx="13.5" cy="6.5" r="1.5"/>)"
                R"(<path d="M2.5 14.5l4-4 3 3 2-2 6 3"/>)");
        case IconId::Check:
            return wrap_svg(20, "2", hex, R"(<polyline points="4 10 8 14 16 6"/>)");
        case IconId::ChevronDown:
            return wrap_svg(20, "1.25", hex, R"(<polyline points="5 8 10 13 15 8"/>)");
        default:
            return wrap_svg(20, "1", hex, "");
    }
}

// ============================================================================
// 24x24 Optical Grid — exact 2px solid strokes on integer pixel coordinates
// ============================================================================
std::string build_svg_24(IconId id, const std::string& hex) {
    switch (id) {
        case IconId::Prev:
            return wrap_svg(24, "2", hex, R"(<polyline points="15 5 8 12 15 19"/>)");
        case IconId::Next:
            return wrap_svg(24, "2", hex, R"(<polyline points="9 5 16 12 9 19"/>)");
        case IconId::ZoomIn:
            // Circle center (10, 10) r=7; + arms locked strictly to integer x=10, y=10
            return wrap_svg(24, "2", hex,
                R"(<circle cx="10" cy="10" r="7"/>)"
                R"(<line x1="15" y1="15" x2="21" y2="21"/>)"
                R"(<line x1="7" y1="10" x2="13" y2="10"/>)"
                R"(<line x1="10" y1="7" x2="10" y2="13"/>)");
        case IconId::ZoomOut:
            return wrap_svg(24, "2", hex,
                R"(<circle cx="10" cy="10" r="7"/>)"
                R"(<line x1="15" y1="15" x2="21" y2="21"/>)"
                R"(<line x1="7" y1="10" x2="13" y2="10"/>)");
        case IconId::RotateLeft:
            // Center (12, 12) r=8; connects seamlessly into integer arrowhead (5, 8)
            return wrap_svg(24, "2", hex,
                R"(<path d="M4 12a8 8 0 1 0 1.6-4.8L5 8"/>)"
                R"(<polyline points="5 4 5 8 9 8"/>)");
        case IconId::RotateRight:
            return wrap_svg(24, "2", hex,
                R"(<path d="M20 12a8 8 0 1 1-1.6-4.8L19 8"/>)"
                R"(<polyline points="19 4 19 8 15 8"/>)");
        case IconId::Explorer:
            return wrap_svg(24, "2", hex,
                R"(<path d="M3 6a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>)");
        case IconId::Edit:
            return wrap_svg(24, "2", hex,
                R"(<path d="M12 4H5a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2h13a2 2 0 0 0 2-2v-7"/>)"
                R"(<path d="M18 3l3 3-9 9-4 1 1-4z"/>)");
        case IconId::SaveAs:
            return wrap_svg(24, "2", hex,
                R"(<path d="M4 5a2 2 0 0 1 2-2h11l3 3v13a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2z"/>)"
                R"(<path d="M8 3v5h8V3"/>)"
                R"(<path d="M7 21v-6h10v6"/>)");
        case IconId::Resize:
            return wrap_svg(24, "2", hex,
                R"(<rect x="3" y="3" width="18" height="18" rx="2"/>)"
                R"(<path d="M3 13h7a1 1 0 0 1 1 1v7"/>)"
                R"(<polyline points="14 7 17 7 17 10"/>)"
                R"(<line x1="17" y1="7" x2="13" y2="11"/>)");
        case IconId::Crop:
            return wrap_svg(24, "2", hex,
                R"(<path d="M7 3v12a2 2 0 0 0 2 2h12"/>)"
                R"(<path d="M3 7h12a2 2 0 0 1 2 2v12"/>)");
        case IconId::Transform:
            return wrap_svg(24, "2", hex,
                R"(<line x1="12" y1="3" x2="12" y2="21" stroke-dasharray="2 3"/>)"
                R"(<path d="M9 6L3 18h6z"/>)"
                R"(<path d="M15 6L21 18h-6z"/>)");
        case IconId::Delete:
            return wrap_svg(24, "2", hex,
                R"(<line x1="4" y1="7" x2="20" y2="7"/>)"
                R"(<path d="M9 7V5a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v2"/>)"
                R"(<path d="M6 7l1 12a2 2 0 0 0 2 2h6a2 2 0 0 0 2-2l1-12"/>)"
                R"(<line x1="10" y1="11" x2="10" y2="17"/>)"
                R"(<line x1="14" y1="11" x2="14" y2="17"/>)");
        case IconId::Info:
            return wrap_svg(24, "2", hex,
                "<circle cx=\"12\" cy=\"12\" r=\"9\"/>"
                "<line x1=\"12\" y1=\"12\" x2=\"12\" y2=\"16\"/>"
                "<circle cx=\"12\" cy=\"8\" r=\"1.1\" fill=\"" + hex + "\" stroke=\"none\"/>");
        case IconId::Settings:
            return wrap_svg(24, "1.8", hex,
                R"(<path d="M10.19 5.7 L10.33 3 L13.67 3 L13.81 5.7 A6.55 6.55 0 0 1 16.55 7.29 L18.96 6.06 L20.63 8.94 L18.36 10.42 A6.55 6.55 0 0 1 18.36 13.58 L20.63 15.06 L18.96 17.94 L16.55 16.71 A6.55 6.55 0 0 1 13.81 18.3 L13.67 21 L10.33 21 L10.19 18.3 A6.55 6.55 0 0 1 7.45 16.71 L5.04 17.94 L3.37 15.06 L5.64 13.58 A6.55 6.55 0 0 1 5.64 10.42 L3.37 8.94 L5.04 6.06 L7.45 7.29 A6.55 6.55 0 0 1 10.19 5.7Z"/>)"
                R"(<circle cx="12" cy="12" r="3"/>)");
        case IconId::Fullscreen:
            return wrap_svg(24, "2", hex,
                R"(<polyline points="15 4 20 4 20 9"/>)"
                R"(<line x1="20" y1="4" x2="14" y2="10"/>)"
                R"(<polyline points="9 20 4 20 4 15"/>)"
                R"(<line x1="4" y1="20" x2="10" y2="14"/>)");
        case IconId::ExitFullscreen:
            return wrap_svg(24, "2", hex,
                R"(<polyline points="4 14 10 14 10 20"/>)"
                R"(<line x1="10" y1="14" x2="4" y2="20"/>)"
                R"(<polyline points="20 10 14 10 14 4"/>)"
                R"(<line x1="14" y1="10" x2="20" y2="4"/>)");
        case IconId::Close:
            return wrap_svg(24, "2", hex,
                R"(<line x1="6" y1="6" x2="18" y2="18"/>)"
                R"(<line x1="18" y1="6" x2="6" y2="18"/>)");
        case IconId::ImagePlaceholder:
            return wrap_svg(24, "2", hex,
                R"(<rect x="3" y="3" width="18" height="18" rx="3"/>)"
                R"(<circle cx="16" cy="8" r="2"/>)"
                R"(<path d="M3 16l5-5 4 4 2-2 7 4"/>)");
        case IconId::Check:
            return wrap_svg(24, "2.5", hex, R"(<polyline points="5 12 10 17 19 7"/>)");
        case IconId::ChevronDown:
            return wrap_svg(24, "2", hex, R"(<polyline points="6 9 12 15 18 9"/>)");
        default:
            return wrap_svg(24, "2", hex, "");
    }
}

// ============================================================================
// 32x32 Optical Grid — exact 2px solid strokes on integer pixel coordinates (200% DPI)
// ============================================================================
std::string build_svg_32(IconId id, const std::string& hex) {
    switch (id) {
        case IconId::Prev:
            return wrap_svg(32, "2", hex, R"(<polyline points="20 6 10 16 20 26"/>)");
        case IconId::Next:
            return wrap_svg(32, "2", hex, R"(<polyline points="12 6 22 16 12 26"/>)");
        case IconId::ZoomIn:
            return wrap_svg(32, "2", hex,
                R"(<circle cx="13" cy="13" r="9"/>)"
                R"(<line x1="19.5" y1="19.5" x2="28" y2="28"/>)"
                R"(<line x1="9" y1="13" x2="17" y2="13"/>)"
                R"(<line x1="13" y1="9" x2="13" y2="17"/>)");
        case IconId::ZoomOut:
            return wrap_svg(32, "2", hex,
                R"(<circle cx="13" cy="13" r="9"/>)"
                R"(<line x1="19.5" y1="19.5" x2="28" y2="28"/>)"
                R"(<line x1="9" y1="13" x2="17" y2="13"/>)");
        case IconId::RotateLeft:
            // Center (17, 17) r=10; exact 6-8-10 Pythagorean arc endpoint at (9, 11)
            return wrap_svg(32, "2", hex,
                R"(<path d="M7 17a10 10 0 1 0 2-6"/>)"
                R"(<polyline points="9 5 9 11 15 11"/>)");
        case IconId::RotateRight:
            // Exact horizontal mirror around x=16
            return wrap_svg(32, "2", hex,
                R"(<path d="M25 17a10 10 0 1 1-2-6"/>)"
                R"(<polyline points="23 5 23 11 17 11"/>)");
        case IconId::Explorer:
            return wrap_svg(32, "2", hex,
                R"(<path d="M4 9a2 2 0 0 1 2-2h6l3 3h11a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2z"/>)");
        case IconId::Edit:
            return wrap_svg(32, "2", hex,
                R"(<path d="M16 5H7a2 2 0 0 0-2 2v18a2 2 0 0 0 2 2h18a2 2 0 0 0 2-2v-9"/>)"
                R"(<path d="M24 4l4 4-13 13-5 1 1-5z"/>)");
        case IconId::SaveAs:
            return wrap_svg(32, "2", hex,
                R"(<path d="M5 7a2 2 0 0 1 2-2h15l5 5v15a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2z"/>)"
                R"(<path d="M11 5v6h10V5"/>)"
                R"(<path d="M9 27v-8h14v8"/>)");
        case IconId::Resize:
            return wrap_svg(32, "2", hex,
                R"(<rect x="5" y="5" width="22" height="22" rx="3"/>)"
                R"(<path d="M5 17h8a2 2 0 0 1 2 2v8"/>)"
                R"(<polyline points="19 9 23 9 23 13"/>)"
                R"(<line x1="23" y1="9" x2="17" y2="15"/>)");
        case IconId::Crop:
            return wrap_svg(32, "2", hex,
                R"(<path d="M9 3v18a2 2 0 0 0 2 2h18"/>)"
                R"(<path d="M3 9h18a2 2 0 0 1 2 2v18"/>)");
        case IconId::Transform:
            return wrap_svg(32, "2", hex,
                R"(<line x1="16" y1="4" x2="16" y2="28" stroke-dasharray="3 4"/>)"
                R"(<path d="M12 8L4 24h8z"/>)"
                R"(<path d="M20 8L28 24h-8z"/>)");
        case IconId::Delete:
            return wrap_svg(32, "2", hex,
                R"(<line x1="5" y1="9" x2="27" y2="9"/>)"
                R"(<path d="M12 9V7a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"/>)"
                R"(<path d="M7 9l1.6 16a2 2 0 0 0 2 2h10.8a2 2 0 0 0 2-2L25 9"/>)"
                R"(<line x1="13" y1="14" x2="13" y2="22"/>)"
                R"(<line x1="19" y1="14" x2="19" y2="22"/>)");
        case IconId::Info:
            return wrap_svg(32, "2", hex,
                "<circle cx=\"16\" cy=\"16\" r=\"11\"/>"
                "<line x1=\"16\" y1=\"15\" x2=\"16\" y2=\"22\"/>"
                "<circle cx=\"16\" cy=\"10.5\" r=\"1.3\" fill=\"" + hex + "\" stroke=\"none\"/>");
        case IconId::Settings:
            return wrap_svg(32, "2", hex,
                R"(<path d="M13.59 7.59 L13.78 4 L18.22 4 L18.41 7.59 A8.75 8.75 0 0 1 22.08 9.71 L25.28 8.07 L27.5 11.93 L24.49 13.88 A8.75 8.75 0 0 1 24.49 18.12 L27.5 20.07 L25.28 23.93 L22.08 22.29 A8.75 8.75 0 0 1 18.41 24.41 L18.22 28 L13.78 28 L13.59 24.41 A8.75 8.75 0 0 1 9.92 22.29 L6.72 23.93 L4.5 20.07 L7.51 18.12 A8.75 8.75 0 0 1 7.51 13.88 L4.5 11.93 L6.72 8.07 L9.92 9.71 A8.75 8.75 0 0 1 13.59 7.59Z"/>)"
                R"(<circle cx="16" cy="16" r="4"/>)");
        case IconId::Fullscreen:
            return wrap_svg(32, "2", hex,
                R"(<polyline points="19 5 27 5 27 13"/>)"
                R"(<line x1="27" y1="5" x2="19" y2="13"/>)"
                R"(<polyline points="13 27 5 27 5 19"/>)"
                R"(<line x1="5" y1="27" x2="13" y2="19"/>)");
        case IconId::ExitFullscreen:
            return wrap_svg(32, "2", hex,
                R"(<polyline points="5 19 13 19 13 27"/>)"
                R"(<line x1="13" y1="19" x2="5" y2="27"/>)"
                R"(<polyline points="27 13 19 13 19 5"/>)"
                R"(<line x1="19" y1="13" x2="27" y2="5"/>)");
        case IconId::Close:
            return wrap_svg(32, "2", hex,
                R"(<line x1="7" y1="7" x2="25" y2="25"/>)"
                R"(<line x1="25" y1="7" x2="7" y2="25"/>)");
        case IconId::ImagePlaceholder:
            return wrap_svg(32, "2", hex,
                R"(<rect x="4" y="4" width="24" height="24" rx="4"/>)"
                R"(<circle cx="21" cy="11" r="2.5"/>)"
                R"(<path d="M4 22l7-7 5 5 3-3 9 5"/>)");
        case IconId::Check:
            return wrap_svg(32, "3", hex, R"(<polyline points="7 16.5 13 22.5 25 9.5"/>)");
        case IconId::ChevronDown:
            return wrap_svg(32, "2", hex, R"(<polyline points="9 13 16 20 23 13"/>)");
        default:
            return wrap_svg(32, "2", hex, "");
    }
}

// ============================================================================
// 48x48 Optical Grid — exact 3px solid strokes on .5 pixel centers (Empty state / Hero)
// ============================================================================
std::string build_svg_48(IconId id, const std::string& hex) {
    switch (id) {
        case IconId::Prev:
            return wrap_svg(48, "3", hex, R"(<polyline points="30.5 9.5 16.5 23.5 30.5 37.5"/>)");
        case IconId::Next:
            return wrap_svg(48, "3", hex, R"(<polyline points="17.5 9.5 31.5 23.5 17.5 37.5"/>)");
        case IconId::ZoomIn:
            return wrap_svg(48, "3", hex,
                R"(<circle cx="19.5" cy="19.5" r="14"/>)"
                R"(<line x1="29.5" y1="29.5" x2="42.5" y2="42.5"/>)"
                R"(<line x1="13.5" y1="19.5" x2="25.5" y2="19.5"/>)"
                R"(<line x1="19.5" y1="13.5" x2="19.5" y2="25.5"/>)");
        case IconId::ZoomOut:
            return wrap_svg(48, "3", hex,
                R"(<circle cx="19.5" cy="19.5" r="14"/>)"
                R"(<line x1="29.5" y1="29.5" x2="42.5" y2="42.5"/>)"
                R"(<line x1="13.5" y1="19.5" x2="25.5" y2="19.5"/>)");
        case IconId::RotateLeft:
            // Center (25.5, 25.5) r=15; exact 9-12-15 Pythagorean arc endpoint at (13.5, 16.5)
            return wrap_svg(48, "3", hex,
                R"(<path d="M10.5 25.5a15 15 0 1 0 3-9"/>)"
                R"(<polyline points="13.5 7.5 13.5 16.5 22.5 16.5"/>)");
        case IconId::RotateRight:
            return wrap_svg(48, "3", hex,
                R"(<path d="M37.5 25.5a15 15 0 1 1-3-9"/>)"
                R"(<polyline points="34.5 7.5 34.5 16.5 25.5 16.5"/>)");
        case IconId::Explorer:
            return wrap_svg(48, "3", hex,
                R"(<path d="M5.5 13.5a3 3 0 0 1 3-3h9l4 4h18a3 3 0 0 1 3 3v18a3 3 0 0 1-3 3h-31a3 3 0 0 1-3-3z"/>)");
        case IconId::Edit:
            return wrap_svg(48, "3", hex,
                R"(<path d="M24.5 7.5h-14a3 3 0 0 0-3 3v27a3 3 0 0 0 3 3h27a3 3 0 0 0 3-3v-14"/>)"
                R"(<path d="M35.5 6.5l6 6-19 19-7 1 1-7z"/>)");
        case IconId::SaveAs:
            return wrap_svg(48, "3", hex,
                R"(<path d="M7.5 10.5a3 3 0 0 1 3-3h23l7 7v23a3 3 0 0 1-3 3h-27a3 3 0 0 1-3-3z"/>)"
                R"(<path d="M16.5 7.5v9h15v-9"/>)"
                R"(<path d="M13.5 40.5v-12h21v12"/>)");
        case IconId::Resize:
            return wrap_svg(48, "3", hex,
                R"(<rect x="7.5" y="7.5" width="33" height="33" rx="4"/>)"
                R"(<path d="M7.5 25.5h12a3 3 0 0 1 3 3v12"/>)"
                R"(<polyline points="28.5 13.5 34.5 13.5 34.5 19.5"/>)"
                R"(<line x1="34.5" y1="13.5" x2="25.5" y2="22.5"/>)");
        case IconId::Crop:
            return wrap_svg(48, "3", hex,
                R"(<path d="M13.5 4.5v27a3 3 0 0 0 3 3h27"/>)"
                R"(<path d="M4.5 13.5h27a3 3 0 0 1 3 3v27"/>)");
        case IconId::Transform:
            return wrap_svg(48, "3", hex,
                R"(<line x1="23.5" y1="6" x2="23.5" y2="42" stroke-dasharray="4 6"/>)"
                R"(<path d="M17.5 12.5L5.5 36.5h12z"/>)"
                R"(<path d="M29.5 12.5L41.5 36.5h-12z"/>)");
        case IconId::Delete:
            return wrap_svg(48, "3", hex,
                R"(<line x1="7.5" y1="13.5" x2="40.5" y2="13.5"/>)"
                R"(<path d="M18.5 13.5v-3a3 3 0 0 1 3-3h5a3 3 0 0 1 3 3v3"/>)"
                R"(<path d="M10.5 13.5l2.5 24a3 3 0 0 0 3 3h16a3 3 0 0 0 3-3l2.5-24"/>)"
                R"(<line x1="19.5" y1="21.5" x2="19.5" y2="33.5"/>)"
                R"(<line x1="28.5" y1="21.5" x2="28.5" y2="33.5"/>)");
        case IconId::Info:
            return wrap_svg(48, "3", hex,
                "<circle cx=\"23.5\" cy=\"23.5\" r=\"17\"/>"
                "<line x1=\"23.5\" y1=\"22.5\" x2=\"23.5\" y2=\"32.5\"/>"
                "<circle cx=\"23.5\" cy=\"15.5\" r=\"2\" fill=\"" + hex + "\" stroke=\"none\"/>");
        case IconId::Settings:
            return wrap_svg(48, "3", hex,
                R"(<path d="M20.29 11.07 L20.57 5.5 L27.43 5.5 L27.71 11.07 A13.45 13.45 0 0 1 33.34 14.32 L38.31 11.78 L41.74 17.72 L37.05 20.75 A13.45 13.45 0 0 1 37.05 27.25 L41.74 30.28 L38.31 36.22 L33.34 33.68 A13.45 13.45 0 0 1 27.71 36.93 L27.43 42.5 L20.57 42.5 L20.29 36.93 A13.45 13.45 0 0 1 14.66 33.68 L9.69 36.22 L6.26 30.28 L10.95 27.25 A13.45 13.45 0 0 1 10.95 20.75 L6.26 17.72 L9.69 11.78 L14.66 14.32 A13.45 13.45 0 0 1 20.29 11.07Z"/>)"
                R"(<circle cx="24" cy="24" r="6.1"/>)");
        case IconId::Fullscreen:
            return wrap_svg(48, "3", hex,
                R"(<polyline points="28.5 7.5 40.5 7.5 40.5 19.5"/>)"
                R"(<line x1="40.5" y1="7.5" x2="28.5" y2="19.5"/>)"
                R"(<polyline points="19.5 40.5 7.5 40.5 7.5 28.5"/>)"
                R"(<line x1="7.5" y1="40.5" x2="19.5" y2="28.5"/>)");
        case IconId::ExitFullscreen:
            return wrap_svg(48, "3", hex,
                R"(<polyline points="7.5 28.5 19.5 28.5 19.5 40.5"/>)"
                R"(<line x1="19.5" y1="28.5" x2="7.5" y2="40.5"/>)"
                R"(<polyline points="40.5 19.5 28.5 19.5 28.5 7.5"/>)"
                R"(<line x1="28.5" y1="19.5" x2="40.5" y2="7.5"/>)");
        case IconId::Close:
            return wrap_svg(48, "3", hex,
                R"(<line x1="10.5" y1="10.5" x2="37.5" y2="37.5"/>)"
                R"(<line x1="37.5" y1="10.5" x2="10.5" y2="37.5"/>)");
        case IconId::ImagePlaceholder:
            return wrap_svg(48, "2.5", hex,
                R"(<rect x="5.5" y="5.5" width="37" height="37" rx="6"/>)"
                R"(<circle cx="31.5" cy="16.5" r="3.5"/>)"
                R"(<path d="M5.5 33.5l10-10a2.5 2.5 0 0 1 3.5 0l7.5 7.5a2.5 2.5 0 0 0 3.5 0l4.5-4.5a2.5 2.5 0 0 1 3.5 0l4.5 4.5"/>)");
        case IconId::Check:
            return wrap_svg(48, "4", hex, R"(<polyline points="10 25 19 34 38 14"/>)");
        case IconId::ChevronDown:
            return wrap_svg(48, "3", hex, R"(<polyline points="13.5 19.5 24 30 34.5 19.5"/>)");
        default:
            return wrap_svg(48, "3", hex, "");
    }
}

std::string build_svg_for_size(IconId id, IconOpticalSize opt, const std::string& hex) {
    switch (opt) {
        case IconOpticalSize::Px16: return build_svg_16(id, hex);
        case IconOpticalSize::Px20: return build_svg_20(id, hex);
        case IconOpticalSize::Px24: return build_svg_24(id, hex);
        case IconOpticalSize::Px32: return build_svg_32(id, hex);
        case IconOpticalSize::Px48: return build_svg_48(id, hex);
        default:                    return build_svg_24(id, hex);
    }
}

} // namespace

IconOpticalSize IconRenderer::select_optical_size(int physical_px) noexcept {
    if (physical_px <= 18) return IconOpticalSize::Px16;
    if (physical_px <= 22) return IconOpticalSize::Px20;
    if (physical_px <= 28) return IconOpticalSize::Px24;
    if (physical_px <= 40) return IconOpticalSize::Px32;
    return IconOpticalSize::Px48;
}

void IconRenderer::draw_icon(
    ID2D1DeviceContext5* dc,
    IconId id,
    D2D1_RECT_F dst_rect,
    D2D1_COLOR_F color
) {
    if (!dc) return;
    const float raw_w = dst_rect.right - dst_rect.left;
    const float raw_h = dst_rect.bottom - dst_rect.top;
    if (raw_w <= 0.0f || raw_h <= 0.0f) return;

    // Snap target origin and pixel dimensions to exact physical device pixels,
    // then select the matching hand-crafted optical SVG grid (16 / 20 / 24 / 32 / 48 px).
    FLOAT dpi_x = 96.0f, dpi_y = 96.0f;
    dc->GetDpi(&dpi_x, &dpi_y);
    const float sx = std::max(1.0f, dpi_x / 96.0f);
    const float sy = std::max(1.0f, dpi_y / 96.0f);

    const int phys_w = std::max(1, static_cast<int>(std::lround(raw_w * sx)));
    const int phys_h = std::max(1, static_cast<int>(std::lround(raw_h * sy)));
    const IconOpticalSize opt = select_optical_size(std::min(phys_w, phys_h));
    const float view_dim = static_cast<float>(static_cast<uint8_t>(opt));

    CacheKey key{static_cast<uint8_t>(id), static_cast<uint8_t>(opt), pack_rgba(color)};
    auto it = cache_.find(key);
    ComPtr<ID2D1SvgDocument> svg;
    if (it != cache_.end()) {
        svg = it->second;
    } else {
        std::string xml = build_svg_for_size(id, opt, color_to_hex(color));
        ComPtr<IStream> stream;
        stream.Attach(::SHCreateMemStream(
            reinterpret_cast<const BYTE*>(xml.data()), static_cast<UINT>(xml.size())));
        if (!stream) return;
        HRESULT hr = dc->CreateSvgDocument(stream.Get(), D2D1::SizeF(view_dim, view_dim), &svg);
        if (FAILED(hr) || !svg) return;
        cache_.emplace(key, svg);
    }

    const float snap_left = std::round(dst_rect.left * sx) / sx;
    const float snap_top = std::round(dst_rect.top * sy) / sy;
    const float snap_w = static_cast<float>(phys_w) / sx;
    const float snap_h = static_cast<float>(phys_h) / sy;

    D2D1_MATRIX_3X2_F prev_xf{};
    dc->GetTransform(&prev_xf);
    const D2D1_MATRIX_3X2_F scale_xf = D2D1::Matrix3x2F::Scale(snap_w / view_dim, snap_h / view_dim);
    const D2D1_MATRIX_3X2_F trans_xf = D2D1::Matrix3x2F::Translation(snap_left, snap_top);
    dc->SetTransform(scale_xf * trans_xf * prev_xf);
    dc->DrawSvgDocument(svg.Get());
    dc->SetTransform(prev_xf);
}

} // namespace viewra::ui
