use std::cell::RefCell;

use pixglide_core::{
    ANIM_FRAME_CACHE_MAX_BYTES, AnimationFrame, Camera, ImageBuffer, Point2D, rotate_buffer_90,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F,
    D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_BITMAP_BRUSH_PROPERTIES1, D2D1_BITMAP_OPTIONS_NONE,
    D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
    D2D1_EXTEND_MODE_WRAP, D2D1_INTERPOLATION_MODE, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
    D2D1_INTERPOLATION_MODE_LINEAR, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, ID2D1Bitmap,
    ID2D1Bitmap1, ID2D1BitmapBrush1, ID2D1DeviceContext, ID2D1DeviceContext5,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::WindowsAndMessaging::{IDC_ARROW, IDC_HAND, IDC_SIZEALL};
use windows::core::PCWSTR;
use windows_numerics::Matrix3x2;

use crate::render_context::RenderContext;
use crate::theme::{CanvasBackdrop, ThemePalette, rgb_f};
use crate::widgets::{
    make_brush, mat_identity, mat_mul, mat_rotation_around, mat_translation, rect_f,
};

/// GPU-accelerated Direct2D 1.3 image viewport with inertial log-space zoom, sub-pixel pan,
/// O(1) GPU matrix visual rotation, high-quality cubic resampling at all zoom levels,
/// automatic transparency checkerboard, rubber-band edge bounce, and pre-decoded animations.
#[derive(Default)]
pub struct ImageCanvas {
    bounds: D2D_RECT_F,
    camera: Camera,
    bitmap: Option<ID2D1Bitmap1>,
    has_alpha: bool,
    backdrop: CanvasBackdrop,
    /// 0..3 clockwise 90-degree visual rotation applied via GPU transform.
    visual_rot_steps: i32,
    /// Kept for pasted clipboard images (no disk path).
    backup_for_reset: ImageBuffer,

    /// Spring-decayed horizontal rubber-band displacement (DIP) at folder start/end.
    rubber_offset_x: f32,

    panning: bool,
    pan_last_x: f32,
    pan_last_y: f32,

    anim_active: bool,
    anim_paused: bool,
    anim_frame_idx: usize,
    anim_next_ms: u64,
    anim_frames: Vec<AnimationFrame>,
    anim_bitmaps: Vec<Option<ID2D1Bitmap1>>,
    /// Cached GPU tiled 20×20 checkerboard brush (`(is_dark, brush)`) for single-draw alpha backdrop.
    checker_brush: RefCell<Option<(bool, ID2D1BitmapBrush1)>>,
}

#[cfg(test)]
#[test]
fn animation_uploads_only_requested_frames() {
    let mut slots = vec![None; 3];
    assert_eq!(cached_frame(&mut slots, 1, || Some(12)), Some(12));
    assert_eq!(slots, [None, Some(12), None]);
    assert_eq!(cached_frame(&mut slots, 1, || None), Some(12));
    slots.fill(None);
    assert_eq!(cached_frame(&mut slots, 1, || None), None);
    assert_eq!(cached_frame(&mut slots, 1, || Some(14)), Some(14));
    assert_eq!(cached_frame(&mut [], 1, || Some(20)), Some(20));
}

// Empty slots disable caching for animations above the GPU budget.
fn cached_frame<T: Clone>(
    slots: &mut [Option<T>],
    index: usize,
    upload: impl FnOnce() -> Option<T>,
) -> Option<T> {
    let Some(slot) = slots.get_mut(index) else {
        return upload();
    };
    if slot.is_none() {
        *slot = upload();
    }
    slot.clone()
}

impl ImageCanvas {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn select_interpolation_mode(_zoom: f32, interacting: bool) -> D2D1_INTERPOLATION_MODE {
        // Keep fast GPU linear filtering during active inertial zoom/pan for 120-144Hz zero-jitter motion,
        // then settle into High-Quality Cubic across ALL zoom levels (both downscaling and 400%-2000%
        // magnification) so pixglide stay smooth and detailed instead of blocky nearest-neighbor.
        if interacting {
            D2D1_INTERPOLATION_MODE_LINEAR
        } else {
            D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC
        }
    }

    pub fn set_bounds(&mut self, rect: D2D_RECT_F) {
        self.bounds = rect;
        self.camera.set_viewport(
            ((rect.right - rect.left) as f64).max(1.0),
            ((rect.bottom - rect.top) as f64).max(1.0),
        );
    }

    fn stop_animation(&mut self) {
        self.anim_active = false;
        self.anim_paused = false;
        self.anim_frame_idx = 0;
        self.anim_next_ms = 0;
        self.anim_frames.clear();
        self.anim_bitmaps.clear();
    }

    pub fn clear(&mut self) {
        self.stop_animation();
        self.bitmap = None;
        self.has_alpha = false;
        self.visual_rot_steps = 0;
        self.backup_for_reset = ImageBuffer::default();
        self.panning = false;
        self.camera.set_image_size(0, 0, true);
    }

    pub fn set_image(
        &mut self,
        dc: &ID2D1DeviceContext5,
        rc: &RenderContext,
        buf: &ImageBuffer,
        reset_view: bool,
        keep_cpu_backup: bool,
    ) {
        self.stop_animation();
        self.panning = false;
        self.visual_rot_steps = 0;
        self.backup_for_reset = ImageBuffer::default();
        if buf.is_empty() {
            self.bitmap = None;
            self.has_alpha = false;
            self.camera.set_image_size(0, 0, true);
            return;
        }
        self.bitmap = rc.upload_bitmap(dc, buf);
        self.has_alpha = buf.has_alpha;
        if keep_cpu_backup {
            self.backup_for_reset = buf.clone();
        }
        self.camera
            .set_image_size(buf.width, buf.height, reset_view);
    }

    pub fn set_clipboard_image(
        &mut self,
        dc: &ID2D1DeviceContext5,
        rc: &RenderContext,
        image: ImageBuffer,
    ) {
        self.set_image(dc, rc, &image, true, false);
        self.backup_for_reset = image;
    }

    pub fn set_animated_image(
        &mut self,
        dc: &ID2D1DeviceContext5,
        rc: &RenderContext,
        first_frame: &ImageBuffer,
        predecoded_frames: Vec<AnimationFrame>,
        reset_view: bool,
    ) {
        self.stop_animation();
        self.panning = false;
        self.visual_rot_steps = 0;
        self.backup_for_reset = ImageBuffer::default();

        if predecoded_frames.len() <= 1 {
            self.set_image(dc, rc, first_frame, reset_view, false);
            return;
        }

        self.anim_frames = predecoded_frames;
        let total_decoded = self.anim_frames.iter().fold(0usize, |sum, frame| {
            sum.saturating_add(frame.image.byte_size())
        });
        if total_decoded <= ANIM_FRAME_CACHE_MAX_BYTES {
            self.anim_bitmaps.resize(self.anim_frames.len(), None);
        }
        self.anim_frame_idx = 0;
        self.show_animation_frame(dc, rc);

        if self.bitmap.is_none() {
            self.stop_animation();
            self.has_alpha = false;
            self.camera.set_image_size(0, 0, reset_view);
            return;
        }
        self.has_alpha = self.anim_frames[0].image.has_alpha;
        self.anim_active = true;
        self.anim_paused = false;
        // SAFETY: `GetTickCount64` is a thread-safe monotonic Win32 timer.
        let now_ms = unsafe { GetTickCount64() };
        self.anim_next_ms = now_ms + self.anim_frames[0].delay_ms.max(16) as u64;
        self.camera.set_image_size(
            self.anim_frames[0].image.width,
            self.anim_frames[0].image.height,
            reset_view,
        );
    }

    /// Instant O(1) GPU matrix rotation (zero GPU->CPU readback or texture re-upload).
    pub fn rotate_visual_90(&mut self, delta_cw: i32) {
        if !self.has_image() {
            return;
        }
        let steps = delta_cw.rem_euclid(4);
        if steps == 0 {
            return;
        }
        self.visual_rot_steps = (self.visual_rot_steps + steps) % 4;
        let Some(bmp) = &self.bitmap else {
            return;
        };
        // SAFETY: Querying pixel dimensions of a valid `ID2D1Bitmap1`.
        let sz = unsafe { bmp.GetPixelSize() };
        let (eff_w, eff_h) = if self.visual_rot_steps % 2 == 1 {
            (sz.height, sz.width)
        } else {
            (sz.width, sz.height)
        };
        self.camera.on_image_rotated_90(eff_w, eff_h);
    }

    pub fn release_gpu_resources(&mut self) {
        self.bitmap = None;
        for b in &mut self.anim_bitmaps {
            *b = None;
        }
        self.checker_brush.borrow_mut().take();
    }

    pub fn reupload_after_device_reset(&mut self, dc: &ID2D1DeviceContext5, rc: &RenderContext) {
        if self.anim_active && !self.anim_frames.is_empty() {
            self.anim_bitmaps.fill(None);
            self.show_animation_frame(dc, rc);
        } else if !self.backup_for_reset.is_empty() {
            self.bitmap = rc.upload_bitmap(dc, &self.backup_for_reset);
        }
    }

    fn show_animation_frame(&mut self, dc: &ID2D1DeviceContext5, rc: &RenderContext) {
        let index = self.anim_frame_idx;
        let frame = &self.anim_frames[index];
        self.bitmap = cached_frame(&mut self.anim_bitmaps, index, || {
            rc.upload_bitmap(dc, &frame.image)
        });
    }

    pub fn tick_animation(
        &mut self,
        dc: &ID2D1DeviceContext5,
        rc: &RenderContext,
        now_ms: u64,
    ) -> bool {
        if !self.anim_active || self.anim_paused || self.anim_frames.len() <= 1 {
            return false;
        }
        if now_ms.saturating_add(2) < self.anim_next_ms {
            return false;
        }

        self.anim_frame_idx = (self.anim_frame_idx + 1) % self.anim_frames.len();
        self.anim_next_ms = now_ms + self.anim_frames[self.anim_frame_idx].delay_ms.max(16) as u64;

        self.show_animation_frame(dc, rc);
        true
    }

    pub fn is_playing_animation(&self) -> bool {
        self.anim_active && !self.anim_paused
    }

    pub fn set_animation_paused(&mut self, paused: bool) {
        self.anim_paused = paused;
    }

    pub fn next_animation_delay_ms(&self, now_ms: u64) -> u32 {
        if !self.anim_active || self.anim_frames.is_empty() {
            return 100;
        }
        if now_ms > 0 && self.anim_next_ms > now_ms {
            return ((self.anim_next_ms - now_ms) as u32).max(16);
        }
        self.anim_frames[self.anim_frame_idx].delay_ms.max(16)
    }

    pub fn capture_current_buffer(
        &self,
        dc: &ID2D1DeviceContext5,
        rc: &RenderContext,
    ) -> ImageBuffer {
        if self.anim_active && !self.anim_frames.is_empty() {
            let src = &self.anim_frames[self.anim_frame_idx].image;
            return if self.visual_rot_steps != 0 {
                rotate_buffer_90(src, self.visual_rot_steps).unwrap_or_default()
            } else {
                src.clone()
            };
        }
        let Some(bmp) = &self.bitmap else {
            return ImageBuffer::default();
        };
        let raw = rc.readback_bitmap(dc, bmp, self.has_alpha);
        if raw.is_empty() {
            return ImageBuffer::default();
        }
        if self.visual_rot_steps != 0 {
            rotate_buffer_90(&raw, self.visual_rot_steps).unwrap_or_default()
        } else {
            raw
        }
    }

    pub fn effective_width(&self) -> u32 {
        let Some(bmp) = &self.bitmap else {
            return 0;
        };
        // SAFETY: Querying pixel dimensions of a valid `ID2D1Bitmap1`.
        let sz = unsafe { bmp.GetPixelSize() };
        if self.visual_rot_steps % 2 == 1 {
            sz.height
        } else {
            sz.width
        }
    }

    pub fn effective_height(&self) -> u32 {
        let Some(bmp) = &self.bitmap else {
            return 0;
        };
        // SAFETY: Querying pixel dimensions of a valid `ID2D1Bitmap1`.
        let sz = unsafe { bmp.GetPixelSize() };
        if self.visual_rot_steps % 2 == 1 {
            sz.width
        } else {
            sz.height
        }
    }

    /// Fast GPU-to-GPU preview bitmap (<= `max_side`, applies pending `visual_rot_steps`) with zero CPU readback.
    pub fn create_gpu_preview_bitmap(
        &self,
        rc: &RenderContext,
        max_side: i32,
    ) -> Option<ID2D1Bitmap1> {
        let bmp = self.bitmap.as_ref()?;
        let dev = rc.d2d_device()?;
        // SAFETY: Querying pixel dimensions of a valid `ID2D1Bitmap1`.
        let sz = unsafe { bmp.GetPixelSize() };
        if sz.width == 0 || sz.height == 0 {
            return None;
        }

        let (eff_w, eff_h) = if self.visual_rot_steps % 2 == 1 {
            (sz.height as i32, sz.width as i32)
        } else {
            (sz.width as i32, sz.height as i32)
        };

        // Zero-copy fast path: already fits preview cap and has no pending visual rotation.
        if self.visual_rot_steps == 0 && eff_w <= max_side && eff_h <= max_side {
            return Some(bmp.clone());
        }

        let longest = eff_w.max(eff_h);
        let scale = if longest > max_side {
            max_side as f64 / longest as f64
        } else {
            1.0
        };
        let pw = ((eff_w as f64 * scale).round() as i32).max(1) as u32;
        let ph = ((eff_h as f64 * scale).round() as i32).max(1) as u32;

        // SAFETY: Creating an offscreen Direct2D device context on the shared device.
        let Ok(offscreen_dc) =
            (unsafe { dev.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE) })
        else {
            return if self.visual_rot_steps == 0 {
                Some(bmp.clone())
            } else {
                None
            };
        };

        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
            colorContext: std::mem::ManuallyDrop::new(None),
        };
        // SAFETY: Creating GPU render-target preview bitmap.
        let Ok(preview) = (unsafe {
            offscreen_dc.CreateBitmap(
                D2D_SIZE_U {
                    width: pw,
                    height: ph,
                },
                None,
                0,
                &props,
            )
        }) else {
            return if self.visual_rot_steps == 0 {
                Some(bmp.clone())
            } else {
                None
            };
        };

        // SAFETY: GPU-to-GPU downscale and rotation render pass.
        unsafe {
            offscreen_dc.SetTarget(&preview);
            offscreen_dc.SetDpi(96.0, 96.0);
            offscreen_dc.BeginDraw();
            offscreen_dc.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));

            if self.visual_rot_steps == 0 {
                let dst = rect_f(0.0, 0.0, pw as f32, ph as f32);
                ID2D1DeviceContext::DrawBitmap(
                    &offscreen_dc,
                    bmp,
                    Some(&dst),
                    1.0,
                    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                    None,
                    None,
                );
            } else {
                let cx = pw as f32 * 0.5;
                let cy = ph as f32 * 0.5;
                let unrot_w = sz.width as f32 * scale as f32;
                let unrot_h = sz.height as f32 * scale as f32;
                let dst = rect_f(
                    cx - unrot_w * 0.5,
                    cy - unrot_h * 0.5,
                    cx + unrot_w * 0.5,
                    cy + unrot_h * 0.5,
                );
                let rot = mat_rotation_around((self.visual_rot_steps * 90) as f32, cx, cy);
                offscreen_dc.SetTransform(&rot);
                ID2D1DeviceContext::DrawBitmap(
                    &offscreen_dc,
                    bmp,
                    Some(&dst),
                    1.0,
                    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                    None,
                    None,
                );
                let id = mat_identity();
                offscreen_dc.SetTransform(&id);
            }

            if offscreen_dc.EndDraw(None, None).is_err() {
                return if self.visual_rot_steps == 0 {
                    Some(bmp.clone())
                } else {
                    None
                };
            }
        }
        Some(preview)
    }

    pub fn set_backdrop(&mut self, backdrop: CanvasBackdrop) {
        self.backdrop = backdrop;
    }

    pub fn backdrop(&self) -> CanvasBackdrop {
        self.backdrop
    }

    pub fn trigger_edge_bounce(&mut self, dir: f32) {
        if pixglide_win32::is_reduced_motion_enabled() {
            return;
        }
        // Gentle 16 DIP displacement in the opposite direction of blocked navigation.
        self.rubber_offset_x = dir.signum() * -16.0;
    }

    pub fn tick_rubber_band(&mut self, dt_sec: f32) -> bool {
        if self.rubber_offset_x.abs() < 0.2 {
            self.rubber_offset_x = 0.0;
            return false;
        }
        let decay = (-14.0 * dt_sec.clamp(0.001, 0.05)).exp();
        self.rubber_offset_x *= decay;
        if self.rubber_offset_x.abs() < 0.2 {
            self.rubber_offset_x = 0.0;
            return false;
        }
        true
    }

    pub fn is_rubber_banding(&self) -> bool {
        self.rubber_offset_x.abs() >= 0.2
    }

    /// Smart double-click toggle: Fit <-> 100% (or 200% if already near/above 100%), anchored at cursor.
    pub fn smart_toggle_double_click(&mut self, cursor_x: f32, cursor_y: f32) {
        let local = Point2D::new(
            (cursor_x - self.bounds.left) as f64,
            (cursor_y - self.bounds.top) as f64,
        );
        self.camera
            .smart_toggle_at(local, !pixglide_win32::is_reduced_motion_enabled());
    }

    pub fn paint(&self, dc: &ID2D1DeviceContext5, palette: &ThemePalette) {
        let bg_color = match self.backdrop {
            CanvasBackdrop::Black => rgb_f(0x00, 0x00, 0x00),
            CanvasBackdrop::Gray18 => rgb_f(0x2E, 0x2E, 0x2E),
            CanvasBackdrop::White => rgb_f(0xFF, 0xFF, 0xFF),
            CanvasBackdrop::Auto | CanvasBackdrop::Checkerboard => palette.canvas_bg,
        };
        if let Some(bg) = make_brush(dc, bg_color) {
            // SAFETY: Filling canvas background rectangle on valid device context.
            unsafe {
                dc.FillRectangle(&self.bounds, &bg);
            }
        }

        let Some(bmp) = &self.bitmap else {
            return;
        };
        if !self.camera.has_image() {
            return;
        }

        // SAFETY: Clipping and drawing image bitmap with selected interpolation mode.
        unsafe {
            dc.PushAxisAlignedClip(&self.bounds, D2D1_ANTIALIAS_MODE_ALIASED);

            let sz = bmp.GetPixelSize();
            let raw_w = sz.width as f32;
            let raw_h = sz.height as f32;
            let z = self.camera.zoom_factor() as f32;
            let (eff_w, eff_h) = if self.visual_rot_steps % 2 == 1 {
                (raw_h, raw_w)
            } else {
                (raw_w, raw_h)
            };
            let x = self.bounds.left + self.camera.offset_x() as f32 + self.rubber_offset_x;
            let y = self.bounds.top + self.camera.offset_y() as f32;
            let dw = eff_w * z;
            let dh = eff_h * z;
            let dst = rect_f(x, y, x + dw, y + dh);

            // Auto transparency checkerboard behind alpha images (or always when Checkerboard selected).
            if matches!(self.backdrop, CanvasBackdrop::Checkerboard)
                || (matches!(self.backdrop, CanvasBackdrop::Auto) && self.has_alpha)
            {
                self.draw_cached_checkerboard(dc, dst, palette.is_dark);
            }

            let mode = Self::select_interpolation_mode(
                z,
                self.camera.is_animating() || self.panning || self.is_rubber_banding(),
            );

            if self.visual_rot_steps == 0 {
                ID2D1DeviceContext::DrawBitmap(dc, bmp, Some(&dst), 1.0, mode, None, None);
            } else {
                let cx = x + dw * 0.5;
                let cy = y + dh * 0.5;
                let unrot_w = raw_w * z;
                let unrot_h = raw_h * z;
                let unrot_dst = rect_f(
                    cx - unrot_w * 0.5,
                    cy - unrot_h * 0.5,
                    cx + unrot_w * 0.5,
                    cy + unrot_h * 0.5,
                );
                let mut prev = Matrix3x2::default();
                dc.GetTransform(&mut prev);
                let rot = mat_mul(
                    mat_rotation_around((self.visual_rot_steps * 90) as f32, cx, cy),
                    prev,
                );
                dc.SetTransform(&rot);
                ID2D1DeviceContext::DrawBitmap(dc, bmp, Some(&unrot_dst), 1.0, mode, None, None);
                dc.SetTransform(&prev);
            }

            dc.PopAxisAlignedClip();
        }
    }

    fn draw_cached_checkerboard(&self, dc: &ID2D1DeviceContext5, dst: D2D_RECT_F, is_dark: bool) {
        let mut cache = self.checker_brush.borrow_mut();
        let needs_build = match cache.as_ref() {
            Some((cached_dark, _)) => *cached_dark != is_dark,
            None => true,
        };
        if needs_build {
            const CELL: usize = 10;
            const TILE: usize = CELL * 2;
            let (c0, c1): ([u8; 4], [u8; 4]) = if is_dark {
                ([0x24, 0x24, 0x24, 0xFF], [0x30, 0x30, 0x30, 0xFF])
            } else {
                ([0xE6, 0xE6, 0xE8, 0xFF], [0xD6, 0xD6, 0xDA, 0xFF])
            };
            let mut pixels = [0u8; TILE * TILE * 4];
            for y in 0..TILE {
                for x in 0..TILE {
                    let px = if ((x / CELL) + (y / CELL)).is_multiple_of(2) {
                        c0
                    } else {
                        c1
                    };
                    let off = (y * TILE + x) * 4;
                    pixels[off..off + 4].copy_from_slice(&px);
                }
            }
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_IGNORE,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
                colorContext: std::mem::ManuallyDrop::new(None),
            };
            let brush_props = D2D1_BITMAP_BRUSH_PROPERTIES1 {
                extendModeX: D2D1_EXTEND_MODE_WRAP,
                extendModeY: D2D1_EXTEND_MODE_WRAP,
                interpolationMode: D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
            };
            // SAFETY: Creating a 20×20 tiled checkerboard GPU bitmap brush on the valid device context.
            let built = unsafe {
                dc.CreateBitmap(
                    D2D_SIZE_U {
                        width: TILE as u32,
                        height: TILE as u32,
                    },
                    Some(pixels.as_ptr().cast()),
                    (TILE * 4) as u32,
                    &props,
                )
                .ok()
                .and_then(|bmp| {
                    let base: ID2D1Bitmap = bmp.into();
                    ID2D1DeviceContext::CreateBitmapBrush(dc, Some(&base), Some(&brush_props), None)
                        .ok()
                })
            };
            *cache = built.map(|b| (is_dark, b));
        }
        if let Some((_, brush)) = cache.as_ref() {
            // SAFETY: Aligning wrap origin to `dst.left, dst.top` and filling checkerboard in 1 GPU draw.
            unsafe {
                let xf = mat_translation(dst.left, dst.top);
                brush.SetTransform(&xf);
                dc.FillRectangle(&dst, brush);
            }
        }
    }

    pub fn has_image(&self) -> bool {
        self.bitmap.is_some() && self.camera.has_image()
    }

    pub fn camera(&self) -> &Camera {
        &self.camera
    }

    pub fn camera_mut(&mut self) -> &mut Camera {
        &mut self.camera
    }

    pub fn begin_pan(&mut self, x: f32, y: f32) {
        if self.camera.is_animating() {
            self.camera.stop_animation();
        }
        if !self.camera.can_pan() {
            return;
        }
        self.panning = true;
        self.pan_last_x = x;
        self.pan_last_y = y;
    }

    pub fn update_pan(&mut self, x: f32, y: f32) -> bool {
        if !self.panning {
            return false;
        }
        let dx = x - self.pan_last_x;
        let dy = y - self.pan_last_y;
        self.pan_last_x = x;
        self.pan_last_y = y;
        self.camera.pan_by(dx as f64, dy as f64);
        true
    }

    pub fn end_pan(&mut self) {
        self.panning = false;
    }

    pub fn is_panning(&self) -> bool {
        self.panning
    }

    pub fn cursor_id(&self) -> PCWSTR {
        if self.panning {
            IDC_SIZEALL
        } else if self.camera.can_pan() {
            IDC_HAND
        } else {
            IDC_ARROW
        }
    }
}
