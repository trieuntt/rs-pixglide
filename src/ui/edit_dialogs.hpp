#pragma once

#include "core/types.hpp"
#include "ui/render_context.hpp"
#include "ui/theme.hpp"

#include <windows.h>

#include <string_view>

namespace viewra::ui {

enum class EditSaveMode {
    Cancelled,
    Overwrite,
    SaveAs,
};

struct ResizeDialogResult {
    EditSaveMode mode = EditSaveMode::Cancelled;
    int width = 0;
    int height = 0;
};

struct CropDialogResult {
    EditSaveMode mode = EditSaveMode::Cancelled;
    int x = 0;
    int y = 0;
    int width = 0;
    int height = 0;
};

struct TransformDialogResult {
    EditSaveMode mode = EditSaveMode::Cancelled;
    int rot90_steps = 0;
    bool flip_h = false;
    bool flip_v = false;
    double angle_deg = 0.0;
};

ResizeDialogResult show_resize_dialog(
    HWND owner,
    RenderContext& rc,
    ThemeManager& theme_mgr,
    int orig_width,
    int orig_height,
    bool allow_overwrite,
    std::wstring_view overwrite_disabled_reason
);

CropDialogResult show_crop_dialog(
    HWND owner,
    RenderContext& rc,
    ThemeManager& theme_mgr,
    const ImageBuffer& source,
    bool allow_overwrite,
    std::wstring_view overwrite_disabled_reason
);

TransformDialogResult show_transform_dialog(
    HWND owner,
    RenderContext& rc,
    ThemeManager& theme_mgr,
    const ImageBuffer& source,
    bool allow_overwrite,
    std::wstring_view overwrite_disabled_reason
);

} // namespace viewra::ui
