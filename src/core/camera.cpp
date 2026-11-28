#include "core/camera.hpp"

#include <algorithm>
#include <cmath>

namespace viewra {

double Camera::compute_fit_scale() const noexcept {
    if (!has_image()) return 1.0;
    const double vw = std::max(1.0, vp_w_);
    const double vh = std::max(1.0, vp_h_);
    const double scale = std::min(vw / static_cast<double>(img_w_), vh / static_cast<double>(img_h_));
    if (fill_viewport_on_fit_) {
        return std::clamp(scale, kMinZoom, kMaxZoom);
    }
    return std::min(1.0, std::max(kMinZoom, scale));
}

void Camera::center_image() {
    if (!has_image()) {
        offset_x_ = 0.0;
        offset_y_ = 0.0;
        return;
    }
    const double sw = static_cast<double>(img_w_) * zoom_;
    const double sh = static_cast<double>(img_h_) * zoom_;
    offset_x_ = (vp_w_ - sw) * 0.5;
    offset_y_ = (vp_h_ - sh) * 0.5;
}

void Camera::clamp_offset() {
    if (!has_image()) {
        offset_x_ = 0.0;
        offset_y_ = 0.0;
        return;
    }
    const double sw = static_cast<double>(img_w_) * zoom_;
    const double sh = static_cast<double>(img_h_) * zoom_;
    if (sw <= vp_w_) {
        offset_x_ = (vp_w_ - sw) * 0.5;
    } else {
        offset_x_ = std::clamp(offset_x_, vp_w_ - sw, 0.0);
    }
    if (sh <= vp_h_) {
        offset_y_ = (vp_h_ - sh) * 0.5;
    } else {
        offset_y_ = std::clamp(offset_y_, vp_h_ - sh, 0.0);
    }
}

void Camera::apply_fit_transform() {
    zoom_ = compute_fit_scale();
    center_image();
}

void Camera::set_viewport(double width, double height) {
    const double old_w = vp_w_;
    const double old_h = vp_h_;
    vp_w_ = std::max(1.0, width);
    vp_h_ = std::max(1.0, height);
    if (!has_image()) return;

    if (fit_mode_ || target_fit_ || zoom_ <= compute_fit_scale() + 1e-4) {
        stop_animation();
        fit_mode_ = true;
        apply_fit_transform();
    } else {
        if (old_w > 1.0 && old_h > 1.0) {
            offset_x_ += (vp_w_ - old_w) * 0.5;
            offset_y_ += (vp_h_ - old_h) * 0.5;
        }
        clamp_offset();
    }
}

void Camera::set_image_size(int img_w, int img_h, bool reset_view) {
    stop_animation();
    img_w_ = std::max(0, img_w);
    img_h_ = std::max(0, img_h);
    if (!has_image()) {
        zoom_ = 1.0;
        offset_x_ = 0.0;
        offset_y_ = 0.0;
        fit_mode_ = true;
        return;
    }
    if (reset_view || fit_mode_) {
        fit_mode_ = true;
        apply_fit_transform();
    } else {
        clamp_offset();
    }
}

void Camera::set_fill_viewport_on_fit(bool enabled) {
    fill_viewport_on_fit_ = enabled;
}

void Camera::on_image_rotated_90(int new_img_w, int new_img_h) {
    const bool was_fit = fit_mode_ || target_fit_;
    stop_animation();
    img_w_ = std::max(0, new_img_w);
    img_h_ = std::max(0, new_img_h);
    if (!has_image()) return;
    if (was_fit) {
        fit_mode_ = true;
        apply_fit_transform();
    } else {
        const double fit = compute_fit_scale();
        if (zoom_ <= fit + 1e-4) {
            fit_mode_ = true;
            apply_fit_transform();
        } else {
            center_image();
        }
    }
}

double Camera::target_zoom_factor() const noexcept {
    if (animating_) return std::exp(target_log_);
    return zoom_;
}

bool Camera::can_zoom_out() const noexcept {
    if (!has_image()) return false;
    const double fit_scale = compute_fit_scale();
    if (animating_) {
        if (target_fit_) return false;
        return target_zoom_factor() > fit_scale + 1e-4;
    }
    if (fit_mode_) return false;
    return zoom_ > fit_scale + 1e-4;
}

bool Camera::can_zoom_in() const noexcept {
    if (!has_image()) return false;
    const double ref = animating_ ? target_zoom_factor() : zoom_;
    return ref < kMaxZoom - 1e-4;
}

bool Camera::can_pan() const noexcept {
    if (!has_image()) return false;
    const double sw = static_cast<double>(img_w_) * zoom_;
    const double sh = static_cast<double>(img_h_) * zoom_;
    return sw > vp_w_ + 1.0 || sh > vp_h_ + 1.0;
}

Point2D Camera::image_to_viewport(Point2D img_pt) const noexcept {
    return {offset_x_ + img_pt.x * zoom_, offset_y_ + img_pt.y * zoom_};
}

Point2D Camera::viewport_to_image(Point2D vp_pt) const noexcept {
    const double inv_z = 1.0 / std::max(1e-6, zoom_);
    return {(vp_pt.x - offset_x_) * inv_z, (vp_pt.y - offset_y_) * inv_z};
}

void Camera::stop_animation() {
    animating_ = false;
    target_fit_ = false;
    has_anchor_ = false;
    anchor_is_mouse_ = false;
}

void Camera::apply_zoom_exact(double new_factor, bool has_anchor, Point2D anchor_vp, Point2D anchor_img) {
    const double fit_scale = compute_fit_scale();
    const double clamped = std::clamp(new_factor, fit_scale, kMaxZoom);
    if (std::abs(clamped - zoom_) < 1e-7) return;

    zoom_ = clamped;
    if (has_anchor) {
        offset_x_ = anchor_vp.x - anchor_img.x * zoom_;
        offset_y_ = anchor_vp.y - anchor_img.y * zoom_;
        clamp_offset();
    } else {
        center_image();
    }
}

void Camera::finish_animation() {
    if (!animating_) return;
    const bool tfit = target_fit_;
    const double tscale = std::exp(target_log_);
    const bool ha = has_anchor_;
    const Point2D avp = anchor_vp_;
    const Point2D aimg = anchor_img_;
    stop_animation();
    if (!has_image()) return;
    const double fit_scale = compute_fit_scale();
    if (tfit || tscale <= fit_scale + 1e-4) {
        fit_mode_ = true;
        apply_fit_transform();
    } else {
        fit_mode_ = false;
        apply_zoom_exact(tscale, ha, avp, aimg);
    }
}

void Camera::start_zoom_animation(
    double target_factor,
    bool has_mouse_anchor,
    Point2D mouse_vp,
    bool target_fit,
    double tau_s
) {
    const double fit_scale = compute_fit_scale();
    const double clamped = std::clamp(target_factor, fit_scale, kMaxZoom);
    const bool will_be_fit = target_fit || (clamped <= fit_scale + 1e-4);
    if (will_be_fit && fit_mode_ && !animating_) return;
    if (!animating_ && std::abs(clamped - zoom_) < 1e-5) {
        if (will_be_fit) {
            fit_mode_ = true;
            apply_fit_transform();
        }
        return;
    }

    if (has_mouse_anchor) {
        // If cursor is outside the rendered image rectangle (e.g., over letterbox margins
        // or the bottom toolbar), anchor to the viewport center instead of an out-of-bounds
        // image coordinate that would pull the image off-center.
        const double sw = static_cast<double>(img_w_) * zoom_;
        const double sh = static_cast<double>(img_h_) * zoom_;
        const bool over_image =
            mouse_vp.x >= offset_x_ && mouse_vp.x <= offset_x_ + sw &&
            mouse_vp.y >= offset_y_ && mouse_vp.y <= offset_y_ + sh;
        if (!over_image) {
            if (!animating_ || anchor_is_mouse_ || !has_anchor_) {
                Point2D center{vp_w_ * 0.5, vp_h_ * 0.5};
                anchor_vp_ = center;
                anchor_img_ = viewport_to_image(center);
                has_anchor_ = true;
                anchor_is_mouse_ = false;
            }
        } else {
            const bool moved =
                !animating_ || !anchor_is_mouse_ || !has_anchor_ ||
                std::abs(mouse_vp.x - anchor_vp_.x) > 1.5 ||
                std::abs(mouse_vp.y - anchor_vp_.y) > 1.5;
            if (moved) {
                anchor_vp_ = mouse_vp;
                anchor_img_ = viewport_to_image(mouse_vp);
                has_anchor_ = true;
                anchor_is_mouse_ = true;
            }
        }
    } else {
        if (!animating_ || anchor_is_mouse_ || !has_anchor_) {
            Point2D center{vp_w_ * 0.5, vp_h_ * 0.5};
            anchor_vp_ = center;
            anchor_img_ = viewport_to_image(center);
            has_anchor_ = true;
            anchor_is_mouse_ = false;
        }
    }

    target_log_ = std::log(std::max(kMinZoom, clamped));
    target_fit_ = will_be_fit;
    tau_s_ = tau_s;
    fit_mode_ = false;

    if (!animating_) {
        animating_ = true;
        step_animation(kZoomInitialDtS);
    }
}

bool Camera::step_animation(double dt_seconds) {
    if (!animating_ || !has_image()) {
        stop_animation();
        return false;
    }

    const double dt = std::clamp(dt_seconds, 0.001, kZoomMaxDtS);
    const double fit_scale = compute_fit_scale();
    const double fit_log = std::log(std::max(kMinZoom, fit_scale));
    const double max_log = std::log(kMaxZoom);
    const double target_log = std::clamp(target_log_, fit_log, max_log);
    const double current_log = std::log(std::max(kMinZoom, zoom_));

    const double diff = target_log - current_log;
    if (std::abs(diff) <= kZoomSettleLogEps) {
        const bool tfit = target_fit_ || (target_log <= fit_log + 1e-4);
        const bool ha = has_anchor_;
        const Point2D avp = anchor_vp_;
        const Point2D aimg = anchor_img_;
        stop_animation();
        if (tfit) {
            fit_mode_ = true;
            apply_fit_transform();
        } else {
            apply_zoom_exact(std::exp(target_log), ha, avp, aimg);
        }
        return false;
    }

    const double decay = std::exp(-dt / std::max(1e-3, tau_s_));
    const double next_log = target_log - diff * decay;
    const double next_scale = std::exp(next_log);
    if (next_scale <= fit_scale + 1e-4 && target_fit_) {
        stop_animation();
        fit_mode_ = true;
        apply_fit_transform();
        return false;
    }

    apply_zoom_exact(next_scale, has_anchor_, anchor_vp_, anchor_img_);
    return animating_;
}

void Camera::fit_to_window(bool animate) {
    if (!has_image()) {
        stop_animation();
        fit_mode_ = true;
        zoom_ = 1.0;
        offset_x_ = 0.0;
        offset_y_ = 0.0;
        return;
    }
    if (animate && !fit_mode_) {
        start_zoom_animation(compute_fit_scale(), false, {}, true, kZoomTauStepS);
        return;
    }
    stop_animation();
    fit_mode_ = true;
    apply_fit_transform();
}

void Camera::set_zoom_factor(double new_factor) {
    if (!has_image()) return;
    stop_animation();
    const double fit_scale = compute_fit_scale();
    const double clamped = std::clamp(new_factor, fit_scale, kMaxZoom);
    if (clamped <= fit_scale + 1e-4) {
        fit_to_window(false);
        return;
    }
    Point2D center{vp_w_ * 0.5, vp_h_ * 0.5};
    Point2D img_c = viewport_to_image(center);
    fit_mode_ = false;
    apply_zoom_exact(clamped, true, center, img_c);
}

void Camera::zoom_actual_size(bool animate) {
    if (!has_image()) return;
    const double fit_scale = compute_fit_scale();
    if (1.0 <= fit_scale + 1e-4) {
        fit_to_window(animate);
        return;
    }
    if (animate) {
        start_zoom_animation(1.0, false, {}, false, kZoomTauStepS);
    } else {
        set_zoom_factor(1.0);
    }
}

void Camera::zoom_in(bool animate) {
    if (!has_image()) return;
    const double base = animating_ ? target_zoom_factor() : zoom_;
    const double target = std::min(kMaxZoom, base * kZoomStep);
    if (animate) {
        start_zoom_animation(target, false, {}, false, kZoomTauStepS);
    } else {
        set_zoom_factor(target);
    }
}

void Camera::zoom_out(bool animate) {
    if (!can_zoom_out()) return;
    const double fit_scale = compute_fit_scale();
    const double base = animating_ ? target_zoom_factor() : zoom_;
    const double target = base / kZoomStep;
    const bool will_be_fit = target <= fit_scale + 1e-4;
    if (animate) {
        start_zoom_animation(will_be_fit ? fit_scale : target, false, {}, will_be_fit, kZoomTauStepS);
    } else if (will_be_fit) {
        fit_to_window(false);
    } else {
        set_zoom_factor(target);
    }
}

void Camera::toggle_fit_actual(bool animate) {
    if (!has_image()) return;
    const bool at_fit = fit_mode_ || (animating_ && target_fit_);
    if (at_fit) {
        zoom_actual_size(animate);
    } else {
        fit_to_window(animate);
    }
}

bool Camera::wheel_zoom(int wheel_delta, Point2D cursor_vp) {
    if (!has_image() || wheel_delta == 0) return false;
    if (wheel_delta < 0 && !can_zoom_out()) return false;

    const double fit_scale = compute_fit_scale();
    const double fit_log = std::log(std::max(kMinZoom, fit_scale));
    const double max_log = std::log(kMaxZoom);
    const double current_log = std::log(std::max(kMinZoom, zoom_));

    double base_log = current_log;
    if (animating_) {
        const bool same_dir = (wheel_delta > 0 && target_log_ >= current_log) ||
                              (wheel_delta < 0 && target_log_ <= current_log);
        base_log = same_dir ? target_log_ : current_log;
    }

    const double steps = static_cast<double>(wheel_delta) / 120.0;
    const double new_target_log = std::clamp(base_log + steps * std::log(kWheelZoomFactor), fit_log, max_log);
    const double target_scale = std::exp(new_target_log);
    const bool will_be_fit = wheel_delta < 0 && target_scale <= fit_scale + 1e-4;

    start_zoom_animation(will_be_fit ? fit_scale : target_scale, true, cursor_vp, will_be_fit, kZoomTauWheelS);
    return true;
}

void Camera::pan_by(double dx, double dy) {
    if (!has_image() || !can_pan()) return;
    offset_x_ += dx;
    offset_y_ += dy;
    clamp_offset();
}

int WheelNavAccumulator::add_delta(int delta, int64_t now_ms) noexcept {
    if (delta == 0) return 0;
    if (last_ms_ < 0 || (now_ms - last_ms_) > kResetMs ||
        (accum_ > 0 && delta < 0) || (accum_ < 0 && delta > 0)) {
        accum_ = 0;
    }
    last_ms_ = now_ms;
    accum_ += delta;
    if (std::abs(accum_) >= kDetent) {
        const int step = (accum_ > 0) ? -1 : 1;
        accum_ = 0;
        return step;
    }
    return 0;
}

} // namespace viewra
