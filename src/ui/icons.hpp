#pragma once

#include <d2d1_3.h>
#include <d2d1svg.h>
#include <wrl/client.h>

#include <cstdint>
#include <unordered_map>

namespace viewra::ui {

enum class IconId : uint8_t {
    Prev,
    Next,
    ZoomIn,
    ZoomOut,
    RotateLeft,
    RotateRight,
    Explorer,
    Edit,
    SaveAs,
    Resize,
    Crop,
    Transform,
    Delete,
    Info,
    Settings,
    Fullscreen,
    ExitFullscreen,
    Close,
    ImagePlaceholder,
    // Control glyphs (16x16 viewBox)
    Check,
    ChevronDown,
};

// GPU vector SVG icon renderer using Direct2D 1.3 ID2D1DeviceContext5::CreateSvgDocument.
// One IconCache instance belongs to one ID2D1DeviceContext5 (cleared automatically on device reset).
class IconRenderer {
public:
    void clear() { cache_.clear(); }

    void draw_icon(
        ID2D1DeviceContext5* dc,
        IconId id,
        D2D1_RECT_F dst_rect,
        D2D1_COLOR_F color
    );

private:
    struct CacheKey {
        uint8_t id = 0;
        uint32_t rgba = 0;
        bool operator==(const CacheKey&) const = default;
    };
    struct CacheHash {
        size_t operator()(const CacheKey& k) const noexcept {
            return (static_cast<size_t>(k.id) << 32) ^ static_cast<size_t>(k.rgba);
        }
    };

    std::unordered_map<CacheKey, Microsoft::WRL::ComPtr<ID2D1SvgDocument>, CacheHash> cache_;
};

} // namespace viewra::ui
