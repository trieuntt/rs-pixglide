#pragma once

#include "core/camera.hpp"
#include "core/image_cache.hpp"
#include "core/types.hpp"
#include "ui/icons.hpp"
#include "ui/image_canvas.hpp"
#include "ui/info_panel.hpp"
#include "ui/layered_popup.hpp"
#include "ui/render_context.hpp"
#include "ui/theme.hpp"
#include "win32/file_assoc.hpp"
#include "win32/settings.hpp"

#include <windows.h>

#include <array>
#include <filesystem>
#include <functional>
#include <memory>
#include <optional>
#include <string>
#include <vector>

namespace viewra::ui {

class MainWindow {
public:
    MainWindow(
        RenderContext& rc,
        win32::SettingsManager& settings,
        ThemeManager& theme_mgr,
        win32::FileAssociationManager& file_assoc,
        WorkerPool* shared_pool,
        std::function<void(MainWindow*)> on_closed
    );
    ~MainWindow();

    MainWindow(const MainWindow&) = delete;
    MainWindow& operator=(const MainWindow&) = delete;

    bool create_and_show(bool show = true);
    void open_image(const std::filesystem::path& path);
    void bring_to_front();
    void close_window();

    [[nodiscard]] HWND hwnd() const noexcept { return hwnd_; }
    [[nodiscard]] bool is_empty_window() const noexcept { return !current_path_.has_value() && !canvas_.has_image(); }

private:
    friend struct MainWindowTestPeer;
    enum ToolbarBtnId : int {
        BtnPrev = 0,
        BtnNext,
        BtnZoomOut,
        BtnZoomPill,
        BtnZoomIn,
        BtnRotateLeft,
        BtnRotateRight,
        BtnEdit,
        BtnExplorer,
        BtnDelete,
        BtnInfo,
        BtnFullscreen,
        BtnSettings,
        BtnCount
    };

    struct ModalGuard {
        MainWindow& self;
        explicit ModalGuard(MainWindow& s) noexcept : self(s) { ++self.modal_depth_; }
        ~ModalGuard() {
            --self.modal_depth_;
            if (self.modal_depth_ == 0 && self.close_pending_ && self.hwnd_ && ::IsWindow(self.hwnd_)) {
                self.close_pending_ = false;
                ::PostMessageW(self.hwnd_, WM_CLOSE, 0, 0);
            }
        }
    };

    static LRESULT CALLBACK wnd_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp);
    LRESULT handle_message(UINT msg, WPARAM wp, LPARAM lp);

    void invalidate() noexcept;
    void update_layout();
    void paint();
    void paint_toolbar(float w, float h, const ThemePalette& p);
    void paint_empty_overlay(const ThemePalette& p);
    void handle_device_lost_recovery();

    void load_current_index();
    void on_image_loaded_ui(std::filesystem::path path, LoadedImage loaded);
    void on_image_load_failed_ui(std::filesystem::path path, std::string error);
    void on_rotation_saved_ui(std::filesystem::path path, bool ok, std::string message);

    void navigate_step(int step);
    void navigate_first();
    void navigate_last();
    void rotate_current(int delta_cw);

    void open_file_dialog();
    void save_image_as();
    bool prompt_save_as_buffer(const ImageBuffer& buf, const std::wstring& toast_prefix = L"Saved as");
    bool commit_edited_buffer(const ImageBuffer& edited, bool save_as, const std::wstring& action_label);
    void apply_saved_buffer_to_current(const ImageBuffer& buf, const std::filesystem::path& path);

    void open_edit_menu();
    void open_resize_dialog();
    void open_crop_dialog();
    void open_transform_dialog();
    void open_settings_dialog();

    void copy_action();
    void paste_from_clipboard();
    void delete_current_image();
    void show_in_explorer();
    void toggle_info_panel();
    void toggle_fullscreen();
    void handle_escape();

    void show_toast(const std::wstring& text, UINT duration_ms = 2200);
    void set_loading(bool loading);
    void start_zoom_timer();
    void stop_zoom_timer();
    void sync_anim_timer();
    void handle_keydown(WPARAM vk);
    void handle_toolbar_click(int btn_id);
    bool is_toolbar_btn_enabled(int btn_id) const;
    std::wstring toolbar_tooltip(int btn_id) const;
    std::wstring build_toolbar_meta_text() const;

    RenderContext& rc_;
    win32::SettingsManager& settings_;
    ThemeManager& theme_mgr_;
    win32::FileAssociationManager& file_assoc_;
    ImageCacheManager cache_manager_;
    std::function<void(MainWindow*)> on_closed_;

    HWND hwnd_ = nullptr;
    WindowRenderTarget rt_;
    IconRenderer icons_;
    FluentToolTip tooltip_;
    ImageCanvas canvas_;
    InfoPanel info_panel_;
    WheelNavAccumulator wheel_nav_;
    uint64_t device_lost_listener_id_ = 0;

    std::vector<std::filesystem::path> image_list_;
    int current_index_ = -1;
    std::optional<std::filesystem::path> current_path_;
    std::optional<ImageMetadata> current_meta_;
    bool is_loading_ = false;
    float spinner_angle_ = 0.0f;

    // Modal reentrancy guard (prevents UAF if WM_CLOSE arrives while a modal dialog is open)
    int modal_depth_ = 0;
    bool close_pending_ = false;

    // Fullscreen state
    bool is_fullscreen_ = false;
    DWORD saved_style_ = 0;
    DWORD saved_ex_style_ = 0;
    WINDOWPLACEMENT saved_placement_{};

    // Layout rects (DIP)
    D2D1_RECT_F canvas_rect_{};
    D2D1_RECT_F toolbar_rect_{};
    D2D1_RECT_F empty_open_btn_{};
    std::array<D2D1_RECT_F, BtnCount> tb_rects_{};

    // Interaction states
    int hovered_tb_ = -1;
    int pressed_tb_ = -1;
    bool hovered_empty_btn_ = false;
    bool tracking_mouse_leave_ = false;
    int tooltip_pending_tb_ = -1;
    bool tooltip_pending_info_close_ = false;
    LPCWSTR current_cursor_ = IDC_ARROW;

    // Toast
    std::wstring toast_text_;
    bool toast_visible_ = false;

    // High-res clock for zoom animation
    LARGE_INTEGER qpc_freq_{};
    LARGE_INTEGER zoom_last_qpc_{};
    bool zoom_timer_active_ = false;
};

} // namespace viewra::ui
