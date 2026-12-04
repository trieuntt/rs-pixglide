/// Sub-pixel 2D coordinate in viewport or image space.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Point2D {
    pub x: f64,
    pub y: f64,
}

impl Point2D {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

/// Pure sub-pixel floating-point camera engine with log-space inertial zoom and pan clamping.
#[derive(Debug, Clone)]
pub struct Camera {
    vp_w: f64,
    vp_h: f64,
    img_w: u32,
    img_h: u32,

    fit_mode: bool,
    fill_viewport_on_fit: bool,
    zoom: f64,
    offset_x: f64,
    offset_y: f64,

    animating: bool,
    target_log: f64,
    target_fit: bool,
    tau_s: f64,
    has_anchor: bool,
    anchor_is_mouse: bool,
    anchor_vp: Point2D,
    anchor_img: Point2D,
}

impl Default for Camera {
    fn default() -> Self {
        Self::new()
    }
}

impl Camera {
    pub const MIN_ZOOM: f64 = 0.05;
    pub const MAX_ZOOM: f64 = 20.0;
    pub const ZOOM_STEP: f64 = 1.25;
    pub const WHEEL_ZOOM_FACTOR: f64 = 1.14;
    pub const ZOOM_TAU_WHEEL_S: f64 = 0.060;
    pub const ZOOM_TAU_STEP_S: f64 = 0.050;
    pub const ZOOM_INITIAL_DT_S: f64 = 0.008;
    pub const ZOOM_MAX_DT_S: f64 = 0.050;
    pub const ZOOM_SETTLE_LOG_EPS: f64 = 0.0012;
    pub const PIXEL_SHARP_THRESHOLD: f64 = 4.0;

    pub fn new() -> Self {
        Self {
            vp_w: 1.0,
            vp_h: 1.0,
            img_w: 0,
            img_h: 0,
            fit_mode: true,
            fill_viewport_on_fit: false,
            zoom: 1.0,
            offset_x: 0.0,
            offset_y: 0.0,
            animating: false,
            target_log: 0.0,
            target_fit: false,
            tau_s: Self::ZOOM_TAU_WHEEL_S,
            has_anchor: false,
            anchor_is_mouse: false,
            anchor_vp: Point2D::default(),
            anchor_img: Point2D::default(),
        }
    }

    #[inline]
    pub fn has_image(&self) -> bool {
        self.img_w > 0 && self.img_h > 0
    }

    #[inline]
    pub fn is_fit_mode(&self) -> bool {
        self.fit_mode
    }

    #[inline]
    pub fn is_animating(&self) -> bool {
        self.animating
    }

    #[inline]
    pub fn zoom_factor(&self) -> f64 {
        self.zoom
    }

    #[inline]
    pub fn target_zoom_factor(&self) -> f64 {
        if self.animating {
            self.target_log.exp()
        } else {
            self.zoom
        }
    }

    #[inline]
    pub fn offset_x(&self) -> f64 {
        self.offset_x
    }

    #[inline]
    pub fn offset_y(&self) -> f64 {
        self.offset_y
    }

    #[inline]
    pub fn is_pixel_sharp(&self) -> bool {
        self.zoom >= Self::PIXEL_SHARP_THRESHOLD - 1e-4
    }

    pub fn compute_fit_scale(&self) -> f64 {
        if !self.has_image() {
            return 1.0;
        }
        let vw = self.vp_w.max(1.0);
        let vh = self.vp_h.max(1.0);
        let scale = (vw / f64::from(self.img_w)).min(vh / f64::from(self.img_h));
        if self.fill_viewport_on_fit {
            scale.clamp(Self::MIN_ZOOM, Self::MAX_ZOOM)
        } else {
            scale.clamp(Self::MIN_ZOOM, 1.0)
        }
    }

    fn center_image(&mut self) {
        if !self.has_image() {
            self.offset_x = 0.0;
            self.offset_y = 0.0;
            return;
        }
        let sw = f64::from(self.img_w) * self.zoom;
        let sh = f64::from(self.img_h) * self.zoom;
        self.offset_x = (self.vp_w - sw) * 0.5;
        self.offset_y = (self.vp_h - sh) * 0.5;
    }

    fn clamp_offset(&mut self) {
        if !self.has_image() {
            self.offset_x = 0.0;
            self.offset_y = 0.0;
            return;
        }
        let sw = f64::from(self.img_w) * self.zoom;
        let sh = f64::from(self.img_h) * self.zoom;
        if sw <= self.vp_w {
            self.offset_x = (self.vp_w - sw) * 0.5;
        } else {
            self.offset_x = self.offset_x.clamp(self.vp_w - sw, 0.0);
        }
        if sh <= self.vp_h {
            self.offset_y = (self.vp_h - sh) * 0.5;
        } else {
            self.offset_y = self.offset_y.clamp(self.vp_h - sh, 0.0);
        }
    }

    fn apply_fit_transform(&mut self) {
        self.zoom = self.compute_fit_scale();
        self.center_image();
    }

    pub fn set_viewport(&mut self, width: f64, height: f64) {
        let old_w = self.vp_w;
        let old_h = self.vp_h;
        self.vp_w = width.max(1.0);
        self.vp_h = height.max(1.0);
        if !self.has_image() {
            return;
        }

        if self.fit_mode || self.target_fit || self.zoom <= self.compute_fit_scale() + 1e-4 {
            self.stop_animation();
            self.fit_mode = true;
            self.apply_fit_transform();
        } else {
            if old_w > 1.0 && old_h > 1.0 {
                self.offset_x += (self.vp_w - old_w) * 0.5;
                self.offset_y += (self.vp_h - old_h) * 0.5;
            }
            self.clamp_offset();
        }
    }

    pub fn set_image_size(&mut self, img_w: u32, img_h: u32, reset_view: bool) {
        self.stop_animation();
        self.img_w = img_w;
        self.img_h = img_h;
        if !self.has_image() {
            self.zoom = 1.0;
            self.offset_x = 0.0;
            self.offset_y = 0.0;
            self.fit_mode = true;
            return;
        }
        if reset_view || self.fit_mode {
            self.fit_mode = true;
            self.apply_fit_transform();
        } else {
            self.clamp_offset();
        }
    }

    pub fn set_fill_viewport_on_fit(&mut self, enabled: bool) {
        self.fill_viewport_on_fit = enabled;
    }

    pub fn on_image_rotated_90(&mut self, new_img_w: u32, new_img_h: u32) {
        let was_fit = self.fit_mode || self.target_fit;
        self.stop_animation();
        self.img_w = new_img_w;
        self.img_h = new_img_h;
        if !self.has_image() {
            return;
        }
        if was_fit {
            self.fit_mode = true;
            self.apply_fit_transform();
        } else {
            let fit = self.compute_fit_scale();
            if self.zoom <= fit + 1e-4 {
                self.fit_mode = true;
                self.apply_fit_transform();
            } else {
                self.center_image();
            }
        }
    }

    pub fn can_zoom_out(&self) -> bool {
        if !self.has_image() {
            return false;
        }
        let fit_scale = self.compute_fit_scale();
        if self.animating {
            if self.target_fit {
                return false;
            }
            return self.target_zoom_factor() > fit_scale + 1e-4;
        }
        if self.fit_mode {
            return false;
        }
        self.zoom > fit_scale + 1e-4
    }

    pub fn can_zoom_in(&self) -> bool {
        if !self.has_image() {
            return false;
        }
        let reference = if self.animating {
            self.target_zoom_factor()
        } else {
            self.zoom
        };
        reference < Self::MAX_ZOOM - 1e-4
    }

    pub fn can_pan(&self) -> bool {
        if !self.has_image() {
            return false;
        }
        let sw = f64::from(self.img_w) * self.zoom;
        let sh = f64::from(self.img_h) * self.zoom;
        sw > self.vp_w + 1.0 || sh > self.vp_h + 1.0
    }

    pub fn image_to_viewport(&self, img_pt: Point2D) -> Point2D {
        Point2D::new(
            self.offset_x + img_pt.x * self.zoom,
            self.offset_y + img_pt.y * self.zoom,
        )
    }

    pub fn viewport_to_image(&self, vp_pt: Point2D) -> Point2D {
        let inv_z = 1.0 / self.zoom.max(1e-6);
        Point2D::new(
            (vp_pt.x - self.offset_x) * inv_z,
            (vp_pt.y - self.offset_y) * inv_z,
        )
    }

    pub fn stop_animation(&mut self) {
        self.animating = false;
        self.target_fit = false;
        self.has_anchor = false;
        self.anchor_is_mouse = false;
    }

    fn apply_zoom_exact(
        &mut self,
        new_factor: f64,
        has_anchor: bool,
        anchor_vp: Point2D,
        anchor_img: Point2D,
    ) {
        let fit_scale = self.compute_fit_scale();
        let clamped = new_factor.clamp(fit_scale, Self::MAX_ZOOM);
        if (clamped - self.zoom).abs() < 1e-7 {
            return;
        }
        self.zoom = clamped;
        if has_anchor {
            self.offset_x = anchor_vp.x - anchor_img.x * self.zoom;
            self.offset_y = anchor_vp.y - anchor_img.y * self.zoom;
            self.clamp_offset();
        } else {
            self.center_image();
        }
    }

    fn start_zoom_animation(
        &mut self,
        target_factor: f64,
        has_mouse_anchor: bool,
        mouse_vp: Point2D,
        target_fit: bool,
        tau_s: f64,
    ) {
        let fit_scale = self.compute_fit_scale();
        let clamped = target_factor.clamp(fit_scale, Self::MAX_ZOOM);
        let will_be_fit = target_fit || (clamped <= fit_scale + 1e-4);
        if will_be_fit && self.fit_mode && !self.animating {
            return;
        }
        if !self.animating && (clamped - self.zoom).abs() < 1e-5 {
            if will_be_fit {
                self.fit_mode = true;
                self.apply_fit_transform();
            }
            return;
        }

        if has_mouse_anchor {
            let sw = f64::from(self.img_w) * self.zoom;
            let sh = f64::from(self.img_h) * self.zoom;
            let over_image = mouse_vp.x >= self.offset_x
                && mouse_vp.x <= self.offset_x + sw
                && mouse_vp.y >= self.offset_y
                && mouse_vp.y <= self.offset_y + sh;
            if !over_image {
                if !self.animating || self.anchor_is_mouse || !self.has_anchor {
                    let center = Point2D::new(self.vp_w * 0.5, self.vp_h * 0.5);
                    self.anchor_vp = center;
                    self.anchor_img = self.viewport_to_image(center);
                    self.has_anchor = true;
                    self.anchor_is_mouse = false;
                }
            } else {
                let moved = !self.animating
                    || !self.anchor_is_mouse
                    || !self.has_anchor
                    || (mouse_vp.x - self.anchor_vp.x).abs() > 1.5
                    || (mouse_vp.y - self.anchor_vp.y).abs() > 1.5;
                if moved {
                    self.anchor_vp = mouse_vp;
                    self.anchor_img = self.viewport_to_image(mouse_vp);
                    self.has_anchor = true;
                    self.anchor_is_mouse = true;
                }
            }
        } else if !self.animating || self.anchor_is_mouse || !self.has_anchor {
            let center = Point2D::new(self.vp_w * 0.5, self.vp_h * 0.5);
            self.anchor_vp = center;
            self.anchor_img = self.viewport_to_image(center);
            self.has_anchor = true;
            self.anchor_is_mouse = false;
        }

        self.target_log = clamped.max(Self::MIN_ZOOM).ln();
        self.target_fit = will_be_fit;
        self.tau_s = tau_s;
        self.fit_mode = false;

        if !self.animating {
            self.animating = true;
            self.step_animation(Self::ZOOM_INITIAL_DT_S);
        }
    }

    pub fn step_animation(&mut self, dt_seconds: f64) -> bool {
        if !self.animating || !self.has_image() {
            self.stop_animation();
            return false;
        }

        let dt = dt_seconds.clamp(0.001, Self::ZOOM_MAX_DT_S);
        let fit_scale = self.compute_fit_scale();
        let fit_log = fit_scale.max(Self::MIN_ZOOM).ln();
        let max_log = Self::MAX_ZOOM.ln();
        let target_log = self.target_log.clamp(fit_log, max_log);
        let current_log = self.zoom.max(Self::MIN_ZOOM).ln();

        let diff = target_log - current_log;
        if diff.abs() <= Self::ZOOM_SETTLE_LOG_EPS {
            let tfit = self.target_fit || (target_log <= fit_log + 1e-4);
            let ha = self.has_anchor;
            let avp = self.anchor_vp;
            let aimg = self.anchor_img;
            self.stop_animation();
            if tfit {
                self.fit_mode = true;
                self.apply_fit_transform();
            } else {
                self.apply_zoom_exact(target_log.exp(), ha, avp, aimg);
            }
            return false;
        }

        let decay = (-dt / self.tau_s.max(1e-3)).exp();
        let next_log = target_log - diff * decay;
        let next_scale = next_log.exp();
        if next_scale <= fit_scale + 1e-4 && self.target_fit {
            self.stop_animation();
            self.fit_mode = true;
            self.apply_fit_transform();
            return false;
        }

        self.apply_zoom_exact(next_scale, self.has_anchor, self.anchor_vp, self.anchor_img);
        self.animating
    }

    pub fn fit_to_window(&mut self, animate: bool) {
        if !self.has_image() {
            self.stop_animation();
            self.fit_mode = true;
            self.zoom = 1.0;
            self.offset_x = 0.0;
            self.offset_y = 0.0;
            return;
        }
        if animate && !self.fit_mode {
            let fit = self.compute_fit_scale();
            self.start_zoom_animation(fit, false, Point2D::default(), true, Self::ZOOM_TAU_STEP_S);
            return;
        }
        self.stop_animation();
        self.fit_mode = true;
        self.apply_fit_transform();
    }

    /// Smart double-click toggle: animates smoothly between Fit and 100% (or 200% for small images),
    /// anchored precisely at the cursor viewport position.
    pub fn smart_toggle_at(&mut self, mouse_vp: Point2D, animate: bool) {
        if !self.has_image() {
            return;
        }
        let fit = self.compute_fit_scale();
        if self.fit_mode || (self.zoom - fit).abs() / fit.max(0.001) < 0.03 {
            let target = if fit >= 0.95 { 2.0 } else { 1.0 };
            if animate {
                self.start_zoom_animation(target, true, mouse_vp, false, Self::ZOOM_TAU_STEP_S);
            } else {
                self.stop_animation();
                let sw = f64::from(self.img_w) * self.zoom;
                let sh = f64::from(self.img_h) * self.zoom;
                let over_image = mouse_vp.x >= self.offset_x
                    && mouse_vp.x <= self.offset_x + sw
                    && mouse_vp.y >= self.offset_y
                    && mouse_vp.y <= self.offset_y + sh;
                let anchor_vp = if over_image {
                    mouse_vp
                } else {
                    Point2D::new(self.vp_w * 0.5, self.vp_h * 0.5)
                };
                let anchor_img = self.viewport_to_image(anchor_vp);
                self.fit_mode = false;
                self.apply_zoom_exact(target, true, anchor_vp, anchor_img);
            }
        } else {
            self.fit_to_window(animate);
        }
    }

    pub fn set_zoom_factor(&mut self, new_factor: f64) {
        if !self.has_image() || !new_factor.is_finite() {
            return;
        }
        self.stop_animation();
        let fit_scale = self.compute_fit_scale();
        let clamped = new_factor.clamp(fit_scale, Self::MAX_ZOOM);
        if clamped <= fit_scale + 1e-4 {
            self.fit_to_window(false);
            return;
        }
        let center = Point2D::new(self.vp_w * 0.5, self.vp_h * 0.5);
        let img_c = self.viewport_to_image(center);
        self.fit_mode = false;
        self.apply_zoom_exact(clamped, true, center, img_c);
    }

    pub fn zoom_actual_size(&mut self, animate: bool) {
        if !self.has_image() {
            return;
        }
        let fit_scale = self.compute_fit_scale();
        if 1.0 <= fit_scale + 1e-4 {
            self.fit_to_window(animate);
            return;
        }
        if animate {
            self.start_zoom_animation(1.0, false, Point2D::default(), false, Self::ZOOM_TAU_STEP_S);
        } else {
            self.set_zoom_factor(1.0);
        }
    }

    pub fn zoom_in(&mut self, animate: bool) {
        if !self.has_image() {
            return;
        }
        let base = if self.animating {
            self.target_zoom_factor()
        } else {
            self.zoom
        };
        let target = (base * Self::ZOOM_STEP).min(Self::MAX_ZOOM);
        if animate {
            self.start_zoom_animation(
                target,
                false,
                Point2D::default(),
                false,
                Self::ZOOM_TAU_STEP_S,
            );
        } else {
            self.set_zoom_factor(target);
        }
    }

    pub fn zoom_out(&mut self, animate: bool) {
        if !self.can_zoom_out() {
            return;
        }
        let fit_scale = self.compute_fit_scale();
        let base = if self.animating {
            self.target_zoom_factor()
        } else {
            self.zoom
        };
        let target = base / Self::ZOOM_STEP;
        let will_be_fit = target <= fit_scale + 1e-4;
        if animate {
            self.start_zoom_animation(
                if will_be_fit { fit_scale } else { target },
                false,
                Point2D::default(),
                will_be_fit,
                Self::ZOOM_TAU_STEP_S,
            );
        } else if will_be_fit {
            self.fit_to_window(false);
        } else {
            self.set_zoom_factor(target);
        }
    }

    pub fn toggle_fit_actual(&mut self, animate: bool) {
        if !self.has_image() {
            return;
        }
        let at_fit = self.fit_mode || (self.animating && self.target_fit);
        if at_fit {
            self.zoom_actual_size(animate);
        } else {
            self.fit_to_window(animate);
        }
    }

    pub fn wheel_zoom(&mut self, wheel_delta: i32, cursor_vp: Point2D) -> bool {
        if !self.has_image() || wheel_delta == 0 {
            return false;
        }
        if wheel_delta < 0 && !self.can_zoom_out() {
            return false;
        }

        let fit_scale = self.compute_fit_scale();
        let fit_log = fit_scale.max(Self::MIN_ZOOM).ln();
        let max_log = Self::MAX_ZOOM.ln();
        let current_log = self.zoom.max(Self::MIN_ZOOM).ln();

        let mut base_log = current_log;
        if self.animating {
            let same_dir = (wheel_delta > 0 && self.target_log >= current_log)
                || (wheel_delta < 0 && self.target_log <= current_log);
            base_log = if same_dir {
                self.target_log
            } else {
                current_log
            };
        }

        let steps = f64::from(wheel_delta) / 120.0;
        let new_target_log =
            (base_log + steps * Self::WHEEL_ZOOM_FACTOR.ln()).clamp(fit_log, max_log);
        let target_scale = new_target_log.exp();
        let will_be_fit = wheel_delta < 0 && target_scale <= fit_scale + 1e-4;

        self.start_zoom_animation(
            if will_be_fit { fit_scale } else { target_scale },
            true,
            cursor_vp,
            will_be_fit,
            Self::ZOOM_TAU_WHEEL_S,
        );
        true
    }

    pub fn pan_by(&mut self, dx: f64, dy: f64) {
        if !self.has_image() || !self.can_pan() || !dx.is_finite() || !dy.is_finite() {
            return;
        }
        self.offset_x += dx;
        self.offset_y += dy;
        self.clamp_offset();
    }
}

/// Accumulates mouse wheel deltas into discrete navigation steps (`-1` prev, `+1` next) with `250 ms` decay.
#[derive(Debug, Clone)]
pub struct WheelNavAccumulator {
    accum: i32,
    last_ms: i64,
}

impl Default for WheelNavAccumulator {
    fn default() -> Self {
        Self::new()
    }
}

impl WheelNavAccumulator {
    pub const DETENT: i32 = 120;
    pub const RESET_MS: i64 = 250;

    pub const fn new() -> Self {
        Self {
            accum: 0,
            last_ms: -1,
        }
    }

    pub fn reset(&mut self) {
        self.accum = 0;
        self.last_ms = -1;
    }

    pub fn add_delta(&mut self, delta: i32, now_ms: i64) -> i32 {
        if delta == 0 {
            return 0;
        }
        if self.last_ms < 0
            || (now_ms - self.last_ms) > Self::RESET_MS
            || (self.accum > 0 && delta < 0)
            || (self.accum < 0 && delta > 0)
        {
            self.accum = 0;
        }
        self.last_ms = now_ms;
        self.accum = self.accum.saturating_add(delta);
        if self.accum.unsigned_abs() >= Self::DETENT as u32 {
            let step = if self.accum > 0 { -1 } else { 1 };
            self.accum = 0;
            return step;
        }
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_scale_windowed_vs_fullscreen() {
        let mut cam = Camera::new();
        cam.set_viewport(1000.0, 800.0);
        cam.set_image_size(200, 100, true);
        assert_eq!(cam.zoom_factor(), 1.0);
        assert!(!cam.can_zoom_out());
        assert!(cam.can_zoom_in());

        cam.set_fill_viewport_on_fit(true);
        cam.fit_to_window(false);
        assert_eq!(cam.zoom_factor(), 5.0);

        cam.set_fill_viewport_on_fit(false);
        cam.set_image_size(4000, 2000, true);
        assert_eq!(cam.zoom_factor(), 0.25);
        assert!(!cam.can_zoom_out());
    }

    #[test]
    fn inertial_zoom_preserves_cursor_anchor_and_converges() {
        let mut cam = Camera::new();
        cam.set_viewport(1000.0, 800.0);
        cam.set_image_size(2000, 1600, true);

        let cursor = Point2D::new(650.0, 300.0);
        let img_before = cam.viewport_to_image(cursor);

        assert!(cam.wheel_zoom(120 * 4, cursor));
        assert!(cam.is_animating());
        for _ in 0..60 {
            if !cam.is_animating() {
                break;
            }
            cam.step_animation(0.016);
        }
        assert!(!cam.is_animating());
        assert!(cam.zoom_factor() > 0.7);

        let vp_after = cam.image_to_viewport(img_before);
        assert!((vp_after.x - cursor.x).abs() < 1.0);
        assert!((vp_after.y - cursor.y).abs() < 1.0);
    }

    #[test]
    fn pixel_sharp_threshold_and_pan_clamping() {
        let mut cam = Camera::new();
        cam.set_viewport(800.0, 600.0);
        cam.set_image_size(400, 300, true);
        assert!(!cam.is_pixel_sharp());
        assert!(!cam.can_pan());

        cam.set_zoom_factor(4.0);
        assert!(cam.is_pixel_sharp());
        assert!(cam.can_pan());

        cam.pan_by(99999.0, 99999.0);
        assert_eq!(cam.offset_x(), 0.0);
        assert_eq!(cam.offset_y(), 0.0);
    }

    #[test]
    fn wheel_nav_accumulator_detent_and_reset() {
        let mut acc = WheelNavAccumulator::new();
        assert_eq!(acc.add_delta(60, 1000), 0);
        assert_eq!(acc.add_delta(60, 1100), -1);
        assert_eq!(acc.add_delta(-60, 1200), 0);
        assert_eq!(acc.add_delta(-60, 1600), 0);
        assert_eq!(acc.add_delta(-60, 1700), 1);
    }

    #[test]
    fn rotate_non_fit_enforces_fit_scale_floor() {
        let mut cam = Camera::new();
        cam.set_viewport(1200.0, 800.0);
        cam.set_image_size(800, 4000, true);
        cam.set_zoom_factor(0.25);
        assert!(!cam.is_fit_mode());

        cam.on_image_rotated_90(4000, 800);
        assert!(cam.is_fit_mode());
        assert!(cam.zoom_factor() >= cam.compute_fit_scale() - 1e-6);
    }

    #[test]
    fn wheel_zoom_outside_image_rect_centers_without_drift() {
        let mut cam = Camera::new();
        cam.set_viewport(1600.0, 900.0);
        cam.set_image_size(1000, 2000, true);

        let outside_cursor = Point2D::new(1400.0, 450.0);
        assert!(cam.wheel_zoom(120 * 10, outside_cursor));
        for _ in 0..80 {
            if !cam.is_animating() {
                break;
            }
            cam.step_animation(0.016);
            let cx = cam.offset_x() + 1000.0 * cam.zoom_factor() * 0.5;
            let cy = cam.offset_y() + 2000.0 * cam.zoom_factor() * 0.5;
            assert!((cx - 800.0).abs() < 1e-4);
            assert!((cy - 450.0).abs() < 1e-4);
        }
        assert!(!cam.is_animating());
        assert!(cam.zoom_factor() > 1.5);
        assert!((cam.offset_x() + 1000.0 * cam.zoom_factor() * 0.5 - 800.0).abs() < 1e-4);
        assert!((cam.offset_y() + 2000.0 * cam.zoom_factor() * 0.5 - 450.0).abs() < 1e-4);
    }

    #[test]
    fn step_zoom_in_and_out_preserves_exact_center() {
        let mut cam = Camera::new();
        cam.set_viewport(1200.0, 800.0);
        cam.set_image_size(3000, 2000, true);

        for _ in 0..6 {
            cam.zoom_in(true);
            for _ in 0..60 {
                if !cam.is_animating() {
                    break;
                }
                cam.step_animation(0.016);
                assert!((cam.offset_x() + 3000.0 * cam.zoom_factor() * 0.5 - 600.0).abs() < 1e-4);
                assert!((cam.offset_y() + 2000.0 * cam.zoom_factor() * 0.5 - 400.0).abs() < 1e-4);
            }
        }
        for _ in 0..6 {
            cam.zoom_out(true);
            for _ in 0..60 {
                if !cam.is_animating() {
                    break;
                }
                cam.step_animation(0.016);
                assert!((cam.offset_x() + 3000.0 * cam.zoom_factor() * 0.5 - 600.0).abs() < 1e-4);
                assert!((cam.offset_y() + 2000.0 * cam.zoom_factor() * 0.5 - 400.0).abs() < 1e-4);
            }
        }
        assert!(cam.is_fit_mode());
    }
}
