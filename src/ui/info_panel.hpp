#pragma once

#include "core/types.hpp"
#include "ui/icons.hpp"
#include "ui/render_context.hpp"
#include "ui/theme.hpp"

#include <d2d1_3.h>
#include <dwrite_3.h>
#include <wrl/client.h>

#include <optional>
#include <string>
#include <vector>

namespace viewra::ui {

// Fixed 284px right-hand collapsible Image Properties & EXIF metadata panel.
// Supports lazy rebuild when hidden, smooth vertical scrolling, and mouse text selection for Ctrl+C.
class InfoPanel {
public:
    static constexpr float kWidth = 284.0f;

    void set_visible(bool visible);
    [[nodiscard]] bool is_visible() const noexcept { return visible_; }

    void set_bounds(D2D1_RECT_F rect);
    [[nodiscard]] D2D1_RECT_F bounds() const noexcept { return bounds_; }

    void set_metadata(const std::optional<ImageMetadata>& meta);

    void paint(ID2D1DeviceContext5* dc, const RenderContext& rc, IconRenderer& icons, const ThemePalette& p);

    // Interaction; close triggers on mouse-up inside close button
    bool on_mouse_move(float x, float y, bool& need_repaint);
    bool on_mouse_down(float x, float y, bool& need_repaint);
    void on_mouse_up(float x, float y, bool& close_clicked, bool& need_repaint);
    void cancel_drag(bool& need_repaint);
    bool on_mouse_wheel(int delta, bool& need_repaint);
    void on_mouse_leave(bool& need_repaint);

    [[nodiscard]] bool has_selected_text() const noexcept { return !selected_text().empty(); }
    [[nodiscard]] std::wstring selected_text() const;
    void clear_selection();

    [[nodiscard]] D2D1_RECT_F close_button_rect() const noexcept { return close_btn_rect_; }
    [[nodiscard]] bool is_close_hovered() const noexcept { return close_hovered_; }
    [[nodiscard]] LPCWSTR cursor_at(float x, float y) const noexcept;

private:
    struct LayoutRow {
        enum class Kind { Section, Divider, KeyValue, Empty } kind = Kind::KeyValue;
        std::wstring key;
        std::wstring value;
        float top = 0.0f;
        float height = 0.0f;
        float val_top = 0.0f;
        Microsoft::WRL::ComPtr<IDWriteTextLayout> val_layout;
    };

    void rebuild_layout(const RenderContext& rc);
    void clamp_scroll();

    bool visible_ = false;
    bool dirty_ = true;
    D2D1_RECT_F bounds_{};
    D2D1_RECT_F header_rect_{};
    D2D1_RECT_F close_btn_rect_{};
    D2D1_RECT_F scroll_rect_{};
    D2D1_RECT_F thumb_rect_{};

    std::optional<ImageMetadata> metadata_;
    std::vector<LayoutRow> rows_;
    float content_height_ = 0.0f;
    float scroll_y_ = 0.0f;

    bool close_hovered_ = false;
    bool close_pressed_ = false;
    bool scroll_hovered_ = false;
    bool dragging_thumb_ = false;
    float thumb_drag_offset_ = 0.0f;

    // Text selection state on a value row
    int sel_row_ = -1;
    uint32_t sel_anchor_ = 0;
    uint32_t sel_caret_ = 0;
    bool selecting_text_ = false;
};

} // namespace viewra::ui
