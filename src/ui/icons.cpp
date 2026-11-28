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

std::string build_svg_xml(IconId id, const std::string& hex) {
    if (id == IconId::Check) {
        return "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 16 16\" fill=\"none\" "
               "stroke=\"" + hex + "\" stroke-width=\"2.1\" stroke-linecap=\"round\" stroke-linejoin=\"round\">"
               "<polyline points=\"3.4 8.3 6.6 11.5 12.6 4.7\"/></svg>";
    }
    if (id == IconId::ChevronDown) {
        return "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 16 16\" fill=\"none\" "
               "stroke=\"" + hex + "\" stroke-width=\"1.65\" stroke-linecap=\"round\" stroke-linejoin=\"round\">"
               "<polyline points=\"3.8 6.0 8 10.2 12.2 6.0\"/></svg>";
    }

    std::string body;
    switch (id) {
        case IconId::Prev:
            body = R"(<polyline points="15.2 4.5 8.2 12 15.2 19.5"/>)";
            break;
        case IconId::Next:
            body = R"(<polyline points="8.8 4.5 15.8 12 8.8 19.5"/>)";
            break;
        case IconId::ZoomIn:
            body = R"(<circle cx="10.5" cy="10.5" r="7"/><line x1="20.5" y1="20.5" x2="15.5" y2="15.5"/><line x1="10.5" y1="7.5" x2="10.5" y2="13.5"/><line x1="7.5" y1="10.5" x2="13.5" y2="10.5"/>)";
            break;
        case IconId::ZoomOut:
            body = R"(<circle cx="10.5" cy="10.5" r="7"/><line x1="20.5" y1="20.5" x2="15.5" y2="15.5"/><line x1="7.5" y1="10.5" x2="13.5" y2="10.5"/>)";
            break;
        case IconId::RotateLeft:
            body = R"(<path d="M4.2 12.2a7.8 7.8 0 1 0 2.3-5.6L3.8 9.2"/><polyline points="3.8 4.4 3.8 9.2 8.6 9.2"/>)";
            break;
        case IconId::RotateRight:
            body = R"(<path d="M19.8 12.2a7.8 7.8 0 1 1-2.3-5.6l2.7 2.6"/><polyline points="20.2 4.4 20.2 9.2 15.4 9.2"/>)";
            break;
        case IconId::Explorer:
            body = R"(<path d="M3.2 6.8A2.2 2.2 0 0 1 5.4 4.6h4.1l2 2h7.1a2.2 2.2 0 0 1 2.2 2.2v8.4a2.2 2.2 0 0 1-2.2 2.2H5.4a2.2 2.2 0 0 1-2.2-2.2z"/>)";
            break;
        case IconId::Edit:
            body = R"(<path d="M11 4.2H5.4A2 2 0 0 0 3.4 6.2v12.4a2 2 0 0 0 2 2h12.4a2 2 0 0 0 2-2V13"/><path d="M18.2 3.8a2 2 0 0 1 2.8 2.8L12 15.6l-3.6.9.9-3.6z"/>)";
            break;
        case IconId::SaveAs:
            body = R"(<path d="M18.6 20.5H5.4a2 2 0 0 1-2-2V5.5a2 2 0 0 1 2-2h10.8l4.4 4.4v10.6a2 2 0 0 1-2 2z"/><path d="M8 3.5v4.2a1 1 0 0 0 1 1h5.5a1 1 0 0 0 1-1V3.5"/><path d="M7.5 20.5v-5.8a1 1 0 0 1 1-1h7a1 1 0 0 1 1 1v5.8"/>)";
            break;
        case IconId::Resize:
            body = R"(<rect x="3.5" y="3.5" width="17" height="17" rx="2.2"/><path d="M3.5 12.5h6.5a1.5 1.5 0 0 1 1.5 1.5v6.5"/><polyline points="13.5 7 17 7 17 10.5"/><line x1="17" y1="7" x2="12.5" y2="11.5"/>)";
            break;
        case IconId::Crop:
            body = R"(<path d="M7 3v12.2A1.8 1.8 0 0 0 8.8 17H21"/><path d="M3 7h12.2A1.8 1.8 0 0 1 17 8.8V21"/>)";
            break;
        case IconId::Transform:
            body = R"(<line x1="12" y1="3.5" x2="12" y2="20.5" stroke-dasharray="2 2.6"/><path d="M8.8 6.5L4 17.5h4.8z"/><path d="M15.2 6.5L20 17.5h-4.8z"/>)";
            break;
        case IconId::Delete:
            body = R"(<line x1="4" y1="6.8" x2="20" y2="6.8"/><path d="M9 6.8V4.8a1.4 1.4 0 0 1 1.4-1.4h3.2A1.4 1.4 0 0 1 15 4.8v2"/><path d="M6 6.8l1 12a2 2 0 0 0 2 1.8h6a2 2 0 0 0 2-1.8l1-12"/><line x1="10.2" y1="11" x2="10.2" y2="16.5"/><line x1="13.8" y1="11" x2="13.8" y2="16.5"/>)";
            break;
        case IconId::Info:
            body = "<circle cx=\"12\" cy=\"12\" r=\"8.5\"/><line x1=\"12\" y1=\"16\" x2=\"12\" y2=\"11.2\"/>"
                   "<circle cx=\"12\" cy=\"8.1\" r=\"0.95\" fill=\"" + hex + "\" stroke=\"none\"/>";
            break;
        case IconId::Settings:
            body = R"(<circle cx="12" cy="12" r="3.2"/><path d="M18.6 14.6a1.45 1.45 0 0 0 .28 1.6l.05.05a1.75 1.75 0 1 1-2.48 2.48l-.05-.05a1.45 1.45 0 0 0-1.6-.28 1.45 1.45 0 0 0-.88 1.32v.12a1.75 1.75 0 1 1-3.5 0v-.12a1.45 1.45 0 0 0-.92-1.32 1.45 1.45 0 0 0-1.6.28l-.05.05a1.75 1.75 0 1 1-2.48-2.48l.05-.05a1.45 1.45 0 0 0 .28-1.6 1.45 1.45 0 0 0-1.32-.88h-.12a1.75 1.75 0 1 1 0-3.5h.12a1.45 1.45 0 0 0 1.32-.92 1.45 1.45 0 0 0-.28-1.6l-.05-.05a1.75 1.75 0 1 1 2.48-2.48l.05.05a1.45 1.45 0 0 0 1.6.28h.05a1.45 1.45 0 0 0 .88-1.32v-.12a1.75 1.75 0 1 1 3.5 0v.12a1.45 1.45 0 0 0 .88 1.32 1.45 1.45 0 0 0 1.6-.28l.05-.05a1.75 1.75 0 1 1 2.48 2.48l-.05.05a1.45 1.45 0 0 0-.28 1.6v.05a1.45 1.45 0 0 0 1.32.88h.12a1.75 1.75 0 1 1 0 3.5h-.12a1.45 1.45 0 0 0-1.32.88z"/>)";
            break;
        case IconId::Fullscreen:
            body = R"(<polyline points="14.5 3.5 20.5 3.5 20.5 9.5"/><polyline points="9.5 20.5 3.5 20.5 3.5 14.5"/><line x1="20.5" y1="3.5" x2="14" y2="10"/><line x1="3.5" y1="20.5" x2="10" y2="14"/>)";
            break;
        case IconId::ExitFullscreen:
            body = R"(<polyline points="4 14 10 14 10 20"/><polyline points="20 10 14 10 14 4"/><line x1="14" y1="10" x2="20.5" y2="3.5"/><line x1="3.5" y1="20.5" x2="10" y2="14"/>)";
            break;
        case IconId::Close:
            body = R"(<line x1="5.5" y1="5.5" x2="18.5" y2="18.5"/><line x1="18.5" y1="5.5" x2="5.5" y2="18.5"/>)";
            break;
        case IconId::ImagePlaceholder:
            body = R"(<rect x="3.2" y="3.2" width="17.6" height="17.6" rx="3.2"/><circle cx="15.4" cy="8.6" r="1.9"/><path d="M3.2 15.8l4.4-4.2a1.8 1.8 0 0 1 2.5 0l3.2 3.1a1.8 1.8 0 0 0 2.5 0l1.8-1.7a1.8 1.8 0 0 1 2.5 0l.7.7"/>)";
            break;
        default:
            break;
    }

    return "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\" fill=\"none\" "
           "stroke=\"" + hex + "\" stroke-width=\"1.75\" stroke-linecap=\"round\" stroke-linejoin=\"round\">" +
           body + "</svg>";
}

} // namespace

void IconRenderer::draw_icon(
    ID2D1DeviceContext5* dc,
    IconId id,
    D2D1_RECT_F dst_rect,
    D2D1_COLOR_F color
) {
    if (!dc) return;
    const float view_dim = (id == IconId::Check || id == IconId::ChevronDown) ? 16.0f : 24.0f;
    CacheKey key{static_cast<uint8_t>(id), pack_rgba(color)};

    auto it = cache_.find(key);
    ComPtr<ID2D1SvgDocument> svg;
    if (it != cache_.end()) {
        svg = it->second;
    } else {
        std::string xml = build_svg_xml(id, color_to_hex(color));
        ComPtr<IStream> stream;
        stream.Attach(::SHCreateMemStream(
            reinterpret_cast<const BYTE*>(xml.data()), static_cast<UINT>(xml.size())));
        if (!stream) return;
        HRESULT hr = dc->CreateSvgDocument(stream.Get(), D2D1::SizeF(view_dim, view_dim), &svg);
        if (FAILED(hr) || !svg) return;
        cache_.emplace(key, svg);
    }

    const float raw_w = dst_rect.right - dst_rect.left;
    const float raw_h = dst_rect.bottom - dst_rect.top;
    if (raw_w <= 0.0f || raw_h <= 0.0f) return;

    // Snap icon origin and pixel dimensions to exact physical device pixels so thin SVG strokes
    // do not straddle half-pixel boundaries and look fuzzy on 100%-125% DPI displays.
    FLOAT dpi_x = 96.0f, dpi_y = 96.0f;
    dc->GetDpi(&dpi_x, &dpi_y);
    const float sx = std::max(1.0f, dpi_x / 96.0f);
    const float sy = std::max(1.0f, dpi_y / 96.0f);
    const float snap_left = std::round(dst_rect.left * sx) / sx;
    const float snap_top = std::round(dst_rect.top * sy) / sy;
    const float snap_w = std::max(1.0f, std::round(raw_w * sx)) / sx;
    const float snap_h = std::max(1.0f, std::round(raw_h * sy)) / sy;

    D2D1_MATRIX_3X2_F prev_xf{};
    dc->GetTransform(&prev_xf);
    const D2D1_MATRIX_3X2_F scale_xf = D2D1::Matrix3x2F::Scale(snap_w / view_dim, snap_h / view_dim);
    const D2D1_MATRIX_3X2_F trans_xf = D2D1::Matrix3x2F::Translation(snap_left, snap_top);
    dc->SetTransform(scale_xf * trans_xf * prev_xf);
    dc->DrawSvgDocument(svg.Get());
    dc->SetTransform(prev_xf);
}

} // namespace viewra::ui
