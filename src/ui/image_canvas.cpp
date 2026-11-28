#include "ui/image_canvas.hpp"
#include "core/image_ops.hpp"

#include <algorithm>
#include <cmath>

using Microsoft::WRL::ComPtr;

namespace viewra::ui {

void ImageCanvas::set_bounds(D2D1_RECT_F rect) {
    bounds_ = rect;
    camera_.set_viewport(
        std::max(1.0, static_cast<double>(rect.right - rect.left)),
        std::max(1.0, static_cast<double>(rect.bottom - rect.top)));
}

void ImageCanvas::stop_animation() {
    anim_active_ = false;
    anim_paused_ = false;
    anim_frame_idx_ = 0;
    anim_next_ms_ = 0;
    anim_frames_.clear();
    anim_bitmaps_.clear();
}

void ImageCanvas::clear() {
    stop_animation();
    bitmap_.Reset();
    has_alpha_ = false;
    visual_rot_steps_ = 0;
    backup_for_reset_ = {};
    panning_ = false;
    camera_.set_image_size(0, 0, true);
}

void ImageCanvas::set_image(
    ID2D1DeviceContext5* dc,
    const RenderContext& rc,
    const ImageBuffer& buf,
    bool reset_view,
    bool keep_cpu_backup
) {
    stop_animation();
    panning_ = false;
    visual_rot_steps_ = 0;
    backup_for_reset_ = {};
    if (buf.empty() || !dc) {
        bitmap_.Reset();
        has_alpha_ = false;
        camera_.set_image_size(0, 0, true);
        return;
    }
    bitmap_ = rc.upload_bitmap(dc, buf);
    has_alpha_ = buf.has_alpha;
    if (keep_cpu_backup) {
        backup_for_reset_ = buf;
    }
    camera_.set_image_size(buf.width, buf.height, reset_view);
}

void ImageCanvas::set_animated_image(
    ID2D1DeviceContext5* dc,
    const RenderContext& rc,
    const ImageBuffer& first_frame,
    std::vector<AnimationFrame> predecoded_frames,
    bool reset_view
) {
    stop_animation();
    panning_ = false;
    visual_rot_steps_ = 0;
    backup_for_reset_ = {};
    if (!dc) return;

    if (predecoded_frames.size() <= 1) {
        set_image(dc, rc, first_frame, reset_view, false);
        return;
    }

    anim_frames_ = std::move(predecoded_frames);
    const size_t total_decoded = anim_frames_.size() * anim_frames_[0].image.byte_size();
    const bool cache_all_gpu = (total_decoded <= kAnimFrameCacheMaxBytes);
    anim_bitmaps_.resize(anim_frames_.size());
    if (cache_all_gpu) {
        for (size_t i = 0; i < anim_frames_.size(); ++i) {
            anim_bitmaps_[i] = rc.upload_bitmap(dc, anim_frames_[i].image);
        }
        bitmap_ = anim_bitmaps_[0];
    } else {
        bitmap_ = rc.upload_bitmap(dc, anim_frames_[0].image);
    }

    has_alpha_ = anim_frames_[0].image.has_alpha;
    anim_active_ = true;
    anim_paused_ = false;
    anim_frame_idx_ = 0;
    anim_next_ms_ = ::GetTickCount64() + std::max<uint32_t>(16u, anim_frames_[0].delay_ms);
    camera_.set_image_size(anim_frames_[0].image.width, anim_frames_[0].image.height, reset_view);
}

void ImageCanvas::rotate_visual_90(int delta_cw) {
    if (!has_image()) return;
    const int steps = ((delta_cw % 4) + 4) % 4;
    if (steps == 0) return;

    visual_rot_steps_ = (visual_rot_steps_ + steps) % 4;
    const auto sz = bitmap_->GetPixelSize();
    const int eff_w = (visual_rot_steps_ % 2 == 1) ? static_cast<int>(sz.height) : static_cast<int>(sz.width);
    const int eff_h = (visual_rot_steps_ % 2 == 1) ? static_cast<int>(sz.width) : static_cast<int>(sz.height);
    camera_.on_image_rotated_90(eff_w, eff_h);
}

void ImageCanvas::release_gpu_resources() {
    bitmap_.Reset();
    for (auto& b : anim_bitmaps_) b.Reset();
}

void ImageCanvas::reupload_after_device_reset(ID2D1DeviceContext5* dc, const RenderContext& rc) {
    if (!dc) return;
    if (anim_active_ && !anim_frames_.empty()) {
        const size_t total_decoded = anim_frames_.size() * anim_frames_[0].image.byte_size();
        if (total_decoded <= kAnimFrameCacheMaxBytes) {
            anim_bitmaps_.resize(anim_frames_.size());
            for (size_t i = 0; i < anim_frames_.size(); ++i) {
                anim_bitmaps_[i] = rc.upload_bitmap(dc, anim_frames_[i].image);
            }
            bitmap_ = anim_bitmaps_[anim_frame_idx_];
        } else {
            bitmap_ = rc.upload_bitmap(dc, anim_frames_[anim_frame_idx_].image);
        }
    } else if (!backup_for_reset_.empty()) {
        bitmap_ = rc.upload_bitmap(dc, backup_for_reset_);
    }
}

bool ImageCanvas::tick_animation(ID2D1DeviceContext5* dc, const RenderContext& rc, uint64_t now_ms) {
    if (!anim_active_ || anim_paused_ || anim_frames_.size() <= 1 || !dc) return false;
    if (now_ms + 2 < anim_next_ms_) return false;

    anim_frame_idx_ = (anim_frame_idx_ + 1) % anim_frames_.size();
    anim_next_ms_ = now_ms + std::max<uint32_t>(16u, anim_frames_[anim_frame_idx_].delay_ms);

    if (anim_frame_idx_ < anim_bitmaps_.size() && anim_bitmaps_[anim_frame_idx_]) {
        bitmap_ = anim_bitmaps_[anim_frame_idx_];
    } else {
        bitmap_ = rc.upload_bitmap(dc, anim_frames_[anim_frame_idx_].image);
    }
    return true;
}

uint32_t ImageCanvas::next_animation_delay_ms(uint64_t now_ms) const noexcept {
    if (!anim_active_ || anim_frames_.empty()) return 100;
    if (now_ms > 0 && anim_next_ms_ > now_ms) {
        return std::max<uint32_t>(16u, static_cast<uint32_t>(anim_next_ms_ - now_ms));
    }
    return std::max<uint32_t>(16u, anim_frames_[anim_frame_idx_].delay_ms);
}

ImageBuffer ImageCanvas::capture_current_buffer(ID2D1DeviceContext5* dc, const RenderContext& rc) const {
    if (anim_active_ && !anim_frames_.empty()) {
        const auto& src = anim_frames_[anim_frame_idx_].image;
        return (visual_rot_steps_ != 0) ? rotate_buffer_90(src, visual_rot_steps_) : src;
    }
    if (!bitmap_ || !dc) return {};
    ImageBuffer raw = rc.readback_bitmap(dc, bitmap_.Get(), has_alpha_);
    if (raw.empty()) return {};
    return (visual_rot_steps_ != 0) ? rotate_buffer_90(raw, visual_rot_steps_) : raw;
}

void ImageCanvas::paint(ID2D1DeviceContext5* dc, const ThemePalette& palette) {
    if (!dc) return;
    ComPtr<ID2D1SolidColorBrush> bg;
    dc->CreateSolidColorBrush(palette.canvas_bg, &bg);
    if (bg) dc->FillRectangle(bounds_, bg.Get());

    if (!bitmap_ || !camera_.has_image()) return;

    dc->PushAxisAlignedClip(bounds_, D2D1_ANTIALIAS_MODE_ALIASED);

    const auto sz = bitmap_->GetPixelSize();
    const float raw_w = static_cast<float>(sz.width);
    const float raw_h = static_cast<float>(sz.height);
    const float z = static_cast<float>(camera_.zoom_factor());
    const float eff_w = (visual_rot_steps_ % 2 == 1) ? raw_h : raw_w;
    const float eff_h = (visual_rot_steps_ % 2 == 1) ? raw_w : raw_h;
    const float x = bounds_.left + static_cast<float>(camera_.offset_x());
    const float y = bounds_.top + static_cast<float>(camera_.offset_y());
    const float dw = eff_w * z;
    const float dh = eff_h * z;

    const D2D1_INTERPOLATION_MODE mode =
        camera_.is_pixel_sharp()
            ? D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR
            : D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC;

    if (visual_rot_steps_ == 0) {
        D2D1_RECT_F dst{x, y, x + dw, y + dh};
        D2D1_RECT_F src{0.0f, 0.0f, raw_w, raw_h};

        // Viewport-clip at high zoom so off-screen pixels are not rasterized
        const float vw = bounds_.right - bounds_.left;
        const float vh = bounds_.bottom - bounds_.top;
        if (dw > vw * 1.5f || dh > vh * 1.5f) {
            D2D1_RECT_F vis{
                std::max(dst.left, bounds_.left - 2.0f),
                std::max(dst.top, bounds_.top - 2.0f),
                std::min(dst.right, bounds_.right + 2.0f),
                std::min(dst.bottom, bounds_.bottom + 2.0f),
            };
            if (vis.right > vis.left && vis.bottom > vis.top) {
                const float sx = src.right / std::max(1e-5f, dw);
                const float sy = src.bottom / std::max(1e-5f, dh);
                src = {
                    (vis.left - dst.left) * sx,
                    (vis.top - dst.top) * sy,
                    (vis.right - dst.left) * sx,
                    (vis.bottom - dst.top) * sy,
                };
                dst = vis;
            }
        }
        dc->DrawBitmap(bitmap_.Get(), &dst, 1.0f, mode, &src, nullptr);
    } else {
        // Instant GPU matrix rotation centered on the destination display box
        const float cx = x + dw * 0.5f;
        const float cy = y + dh * 0.5f;
        const float unrot_w = raw_w * z;
        const float unrot_h = raw_h * z;
        D2D1_RECT_F unrot_dst{cx - unrot_w * 0.5f, cy - unrot_h * 0.5f, cx + unrot_w * 0.5f, cy + unrot_h * 0.5f};
        D2D1_RECT_F src{0.0f, 0.0f, raw_w, raw_h};

        D2D1_MATRIX_3X2_F prev{};
        dc->GetTransform(&prev);
        dc->SetTransform(D2D1::Matrix3x2F::Rotation(static_cast<float>(visual_rot_steps_ * 90), D2D1::Point2F(cx, cy)) * prev);
        dc->DrawBitmap(bitmap_.Get(), &unrot_dst, 1.0f, mode, &src, nullptr);
        dc->SetTransform(prev);
    }

    dc->PopAxisAlignedClip();
}

void ImageCanvas::begin_pan(float x, float y) {
    if (camera_.is_animating()) camera_.stop_animation();
    if (!camera_.can_pan()) return;
    panning_ = true;
    pan_last_x_ = x;
    pan_last_y_ = y;
}

bool ImageCanvas::update_pan(float x, float y) {
    if (!panning_) return false;
    const float dx = x - pan_last_x_;
    const float dy = y - pan_last_y_;
    pan_last_x_ = x;
    pan_last_y_ = y;
    camera_.pan_by(dx, dy);
    return true;
}

void ImageCanvas::end_pan() {
    panning_ = false;
}

LPCWSTR ImageCanvas::cursor_id() const noexcept {
    if (panning_) return IDC_SIZEALL;
    if (camera_.can_pan()) return IDC_HAND;
    return IDC_ARROW;
}

} // namespace viewra::ui
