use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use pixglide_core::{ImageBuffer, WorkerPool, loader::load_preview};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_INTERPOLATION_MODE_LINEAR, ID2D1Bitmap1, ID2D1DeviceContext5,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::render_context::RenderContext;
use crate::theme::ThemePalette;
use crate::widgets::{
    draw_bitmap, draw_glass_pill, draw_tabular_text, fill_rounded, make_brush, rect_contains,
    rect_f, stroke_rounded, with_clip,
};

pub struct ThumbPayload {
    pub path: PathBuf,
    pub buffer: ImageBuffer,
    pub folder_gen: u64,
}

const SLOT_W: f32 = 68.0;
const SLOT_H: f32 = 50.0;
const SLOT_GAP: f32 = 8.0;
const SLOT_STEP: f32 = SLOT_W + SLOT_GAP;
const MAX_CACHED_THUMBS: usize = 96;

#[cfg(test)]
#[test]
fn recently_seen_thumbnail_survives_eviction() {
    let mut cache = HashMap::from([
        (PathBuf::from("old"), ((), 1)),
        (PathBuf::from("seen"), ((), 0)),
    ]);
    assert!(touch_thumbnail(&mut cache, Path::new("seen"), 2));
    assert!(!touch_thumbnail(&mut cache, Path::new("missing"), 2));
    evict_oldest(&mut cache);
    assert!(cache.contains_key(Path::new("seen")));
    assert_eq!(cache.len(), 1);
}

/// Lightweight async bottom Filmstrip thumbnail strip (`G` key).
/// Decodes tiny 128x96 thumbnails on a dedicated 1-thread `WorkerPool` with an LRU GPU bitmap cap
/// so thumbnail work never starves main image navigation.
pub struct FilmstripDrawer {
    visible: bool,
    bounds: D2D_RECT_F,
    scroll_x: f32,
    hovered_idx: i32,
    folder_gen: u64,
    thumbs: HashMap<PathBuf, (ID2D1Bitmap1, u64)>,
    access_epoch: u64,
    in_flight: HashSet<PathBuf>,
    failed: HashSet<PathBuf>,
    thumb_pool: Option<Arc<WorkerPool>>,
    alive: Arc<AtomicBool>,
}

impl Default for FilmstripDrawer {
    fn default() -> Self {
        Self {
            visible: false,
            bounds: D2D_RECT_F::default(),
            scroll_x: 0.0,
            hovered_idx: -1,
            folder_gen: 0,
            thumbs: HashMap::new(),
            access_epoch: 0,
            in_flight: HashSet::new(),
            failed: HashSet::new(),
            thumb_pool: None,
            alive: Arc::new(AtomicBool::new(true)),
        }
    }
}

impl Drop for FilmstripDrawer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl FilmstripDrawer {
    pub const HEIGHT: f32 = 72.0;

    pub fn new() -> Self {
        Self::default()
    }

    pub fn shutdown(&mut self) {
        self.alive.store(false, Ordering::Release);
        if let Some(pool) = self.thumb_pool.take() {
            pool.shutdown();
        }
        self.release_gpu_resources();
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
        if !visible {
            self.hovered_idx = -1;
        }
    }

    pub fn set_bounds(&mut self, rect: D2D_RECT_F) {
        self.bounds = rect;
    }

    pub fn bounds(&self) -> D2D_RECT_F {
        self.bounds
    }

    pub fn release_gpu_resources(&mut self) {
        self.thumbs.clear();
        self.in_flight.clear();
    }

    pub fn invalidate_path(&mut self, path: &Path) {
        self.thumbs.remove(path);
        self.in_flight.remove(path);
        self.failed.remove(path);
    }

    pub fn clear_folder(&mut self) {
        self.folder_gen = self.folder_gen.wrapping_add(1);
        self.thumbs.clear();
        self.in_flight.clear();
        self.failed.clear();
        self.scroll_x = 0.0;
        self.hovered_idx = -1;
    }

    pub fn clear_hover(&mut self) -> bool {
        if self.hovered_idx != -1 {
            self.hovered_idx = -1;
            true
        } else {
            false
        }
    }

    pub fn is_failed(&self, path: &Path) -> bool {
        self.failed.contains(path)
    }

    pub fn is_in_flight(&self, path: &Path) -> bool {
        self.in_flight.contains(path)
    }

    pub fn ensure_index_visible(&mut self, index: i32, count: usize) {
        if index < 0 || count == 0 {
            return;
        }
        let vp_w = ((self.bounds.right - self.bounds.left) - 24.0).max(SLOT_W);
        let item_l = (index as f32) * SLOT_STEP;
        let item_r = item_l + SLOT_W;
        let max_scroll = ((count as f32) * SLOT_STEP - SLOT_GAP - vp_w).max(0.0);
        if item_l < self.scroll_x {
            self.scroll_x = (item_l - SLOT_GAP).clamp(0.0, max_scroll);
        } else if item_r > self.scroll_x + vp_w {
            self.scroll_x = (item_r - vp_w + SLOT_GAP).clamp(0.0, max_scroll);
        } else {
            self.scroll_x = self.scroll_x.clamp(0.0, max_scroll);
        }
    }

    pub fn on_thumb_payload(
        &mut self,
        dc: &ID2D1DeviceContext5,
        rc: &RenderContext,
        payload: ThumbPayload,
    ) {
        if payload.folder_gen != self.folder_gen {
            return;
        }
        self.on_thumb_decoded(dc, rc, payload.path, &payload.buffer);
    }

    pub fn on_thumb_decoded(
        &mut self,
        dc: &ID2D1DeviceContext5,
        rc: &RenderContext,
        path: PathBuf,
        buf: &ImageBuffer,
    ) {
        self.in_flight.remove(&path);
        if buf.is_empty() {
            self.failed.insert(path);
            return;
        }
        if let Some(bmp) = rc.upload_bitmap(dc, buf) {
            if self.thumbs.len() >= MAX_CACHED_THUMBS && !self.thumbs.contains_key(&path) {
                evict_oldest(&mut self.thumbs);
            }
            self.thumbs.insert(path, (bmp, self.access_epoch));
        } else {
            // Mark GPU upload failure so `request_visible_thumbs` does not re-queue endlessly.
            self.failed.insert(path);
        }
    }

    pub fn request_visible_thumbs(&mut self, image_list: &[PathBuf], hwnd: HWND, msg_id: u32) {
        if !self.visible
            || image_list.is_empty()
            || hwnd.0.is_null()
            || !self.alive.load(Ordering::Acquire)
        {
            return;
        }
        let pool = Arc::clone(self.thumb_pool.get_or_insert_with(|| WorkerPool::new(1)));
        let vp_w = ((self.bounds.right - self.bounds.left) - 24.0).max(SLOT_W);
        let max_scroll = ((image_list.len() as f32) * SLOT_STEP - SLOT_GAP - vp_w).max(0.0);
        self.scroll_x = self.scroll_x.clamp(0.0, max_scroll);
        let last = (((self.scroll_x + vp_w) / SLOT_STEP).ceil() as usize + 2).min(image_list.len());
        let first = (((self.scroll_x / SLOT_STEP).floor() as isize - 2).max(0) as usize).min(last);

        // Refresh the entire viewport even when the decode queue is already full.
        self.access_epoch += 1;
        for path in &image_list[first..last] {
            touch_thumbnail(&mut self.thumbs, path, self.access_epoch);
        }
        let mut queued = 0usize;
        let hwnd_raw = hwnd.0 as isize;
        let folder_gen = self.folder_gen;
        for path in &image_list[first..last] {
            if self.thumbs.contains_key(path)
                || self.in_flight.contains(path)
                || self.failed.contains(path)
            {
                continue;
            }
            if self.in_flight.len() >= 6 || queued >= 3 {
                break;
            }
            self.in_flight.insert(path.clone());
            queued += 1;
            let p = path.clone();
            let alive = Arc::clone(&self.alive);
            let submitted = pool.submit(move || {
                if !alive.load(Ordering::Acquire) {
                    return;
                }
                let thumb = build_thumbnail(&p);
                if !alive.load(Ordering::Acquire) {
                    return;
                }
                let payload = Box::into_raw(Box::new(ThumbPayload {
                    path: p,
                    buffer: thumb,
                    folder_gen,
                }));
                let target = HWND(hwnd_raw as *mut core::ffi::c_void);
                // SAFETY: Posting heap-allocated thumbnail payload to live UI thread HWND; reclaimed on receipt or failure.
                let ok = unsafe {
                    PostMessageW(Some(target), msg_id, WPARAM(0), LPARAM(payload as isize)).is_ok()
                };
                if !ok {
                    // SAFETY: `PostMessageW` failed so we own `payload`.
                    unsafe {
                        drop(Box::from_raw(payload));
                    }
                }
            });
            if !submitted {
                self.in_flight.remove(path);
                break;
            }
        }
    }

    pub fn paint(
        &self,
        dc: &ID2D1DeviceContext5,
        rc: &RenderContext,
        image_list: &[PathBuf],
        current_index: i32,
        p: &ThemePalette,
    ) {
        if !self.visible || image_list.is_empty() {
            return;
        }
        draw_glass_pill(dc, rc, self.bounds, 14.0, p, 0.96);

        let inner = rect_f(
            self.bounds.left + 12.0,
            self.bounds.top + 8.0,
            self.bounds.right - 12.0,
            self.bounds.bottom - 8.0,
        );
        let vp_w = (inner.right - inner.left).max(1.0);
        let total_w = (image_list.len() as f32) * SLOT_STEP - SLOT_GAP;
        let start_x = if total_w < vp_w {
            inner.left + (vp_w - total_w) * 0.5
        } else {
            inner.left - self.scroll_x
        };
        let slot_y = inner.top + ((inner.bottom - inner.top) - SLOT_H) * 0.5;

        let num_fmt = rc.create_text_format(
            11.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        );
        let sec_b = make_brush(dc, p.text_secondary);

        let clip = rect_f(inner.left, self.bounds.top, inner.right, self.bounds.bottom);
        with_clip(dc, clip, || {
            let first = if total_w < vp_w {
                0
            } else {
                (((self.scroll_x - 4.0) / SLOT_STEP).floor() as isize)
                    .max(0)
                    .min(image_list.len() as isize) as usize
            };
            let last = if total_w < vp_w {
                image_list.len()
            } else {
                (((self.scroll_x + vp_w + 4.0) / SLOT_STEP).ceil() as usize + 1)
                    .min(image_list.len())
            };

            for (idx, path) in image_list[first..last]
                .iter()
                .enumerate()
                .map(|(off, p)| (first + off, p))
            {
                let x = start_x + (idx as f32) * SLOT_STEP;
                if x + SLOT_W < inner.left - 4.0 || x > inner.right + 4.0 {
                    continue;
                }
                let r = rect_f(x, slot_y, x + SLOT_W, slot_y + SLOT_H);
                let is_active = idx as i32 == current_index;
                let is_hover = idx as i32 == self.hovered_idx;

                fill_rounded(dc, r, 6.0, p.surface_card);
                if let Some((bmp, _)) = self.thumbs.get(path) {
                    // SAFETY: Reading immutable pixel dimensions of GPU thumbnail bitmap.
                    let sz = unsafe { bmp.GetPixelSize() };
                    let pad = 2.5;
                    let aw = (SLOT_W - pad * 2.0).max(1.0);
                    let ah = (SLOT_H - pad * 2.0).max(1.0);
                    let sc =
                        (aw / (sz.width as f32).max(1.0)).min(ah / (sz.height as f32).max(1.0));
                    let dw = (sz.width as f32) * sc;
                    let dh = (sz.height as f32) * sc;
                    let dx = r.left + (SLOT_W - dw) * 0.5;
                    let dy = r.top + (SLOT_H - dh) * 0.5;
                    let dst = rect_f(dx, dy, dx + dw, dy + dh);
                    draw_bitmap(
                        dc,
                        bmp,
                        dst,
                        if is_active || is_hover { 1.0 } else { 0.82 },
                        D2D1_INTERPOLATION_MODE_LINEAR,
                    );
                } else if let (Some(fmt), Some(b)) = (num_fmt.as_ref(), sec_b.as_ref()) {
                    draw_tabular_text(
                        dc,
                        rc,
                        &(idx + 1).to_string(),
                        fmt,
                        r,
                        b,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }

                if is_active {
                    stroke_rounded(dc, r, 6.0, p.accent, 2.0);
                    let center = (r.left + r.right) * 0.5;
                    let marker = rect_f(center - 9.0, r.bottom + 2.0, center + 9.0, r.bottom + 5.0);
                    fill_rounded(dc, marker, 1.5, p.accent);
                } else if is_hover {
                    stroke_rounded(dc, r, 6.0, p.accent_hover, 1.5);
                } else {
                    stroke_rounded(dc, r, 6.0, p.border_subtle, 1.0);
                }
            }
        });
    }

    pub fn hit_test(&self, x: f32, y: f32, count: usize) -> Option<usize> {
        if !self.visible || count == 0 {
            return None;
        }
        let inner = rect_f(
            self.bounds.left + 12.0,
            self.bounds.top + 8.0,
            self.bounds.right - 12.0,
            self.bounds.bottom - 8.0,
        );
        if !rect_contains(inner, x, y) {
            return None;
        }
        let vp_w = (inner.right - inner.left).max(1.0);
        let total_w = (count as f32) * SLOT_STEP - SLOT_GAP;
        let start_x = if total_w < vp_w {
            inner.left + (vp_w - total_w) * 0.5
        } else {
            inner.left - self.scroll_x
        };
        let rel_x = x - start_x;
        if rel_x < 0.0 {
            return None;
        }
        let idx = (rel_x / SLOT_STEP) as usize;
        let within_slot = rel_x - (idx as f32) * SLOT_STEP;
        if idx < count && within_slot <= SLOT_W {
            Some(idx)
        } else {
            None
        }
    }

    pub fn on_mouse_move(&mut self, x: f32, y: f32, count: usize) -> (bool, bool) {
        if !self.visible {
            return (false, false);
        }
        let in_strip = rect_contains(self.bounds, x, y);
        let next_hover = self.hit_test(x, y, count).map(|i| i as i32).unwrap_or(-1);
        let changed = next_hover != self.hovered_idx;
        self.hovered_idx = next_hover;
        (in_strip, changed)
    }

    pub fn on_wheel(&mut self, x: f32, y: f32, delta: i32, count: usize) -> bool {
        if !self.visible || count == 0 || !rect_contains(self.bounds, x, y) {
            return false;
        }
        let vp_w = ((self.bounds.right - self.bounds.left) - 24.0).max(SLOT_W);
        let max_scroll = ((count as f32) * SLOT_STEP - SLOT_GAP - vp_w).max(0.0);
        let prev = self.scroll_x;
        let step = (-(delta as f32) / 120.0) * (SLOT_STEP * 2.0);
        self.scroll_x = (self.scroll_x + step).clamp(0.0, max_scroll);
        (self.scroll_x - prev).abs() > 0.01
    }
}

fn touch_thumbnail<T>(cache: &mut HashMap<PathBuf, (T, u64)>, path: &Path, epoch: u64) -> bool {
    let Some((_, last_seen)) = cache.get_mut(path) else {
        return false;
    };
    *last_seen = epoch;
    true
}

fn evict_oldest<T>(cache: &mut HashMap<PathBuf, (T, u64)>) {
    if let Some(path) = cache
        .iter()
        .min_by_key(|(_, (_, seen))| *seen)
        .map(|(path, _)| path.clone())
    {
        cache.remove(&path);
    }
}

fn build_thumbnail(path: &Path) -> ImageBuffer {
    let loaded = load_preview(path);
    if !loaded.error.is_empty() || loaded.image.is_empty() {
        return ImageBuffer::default();
    }
    let src = loaded.image;
    let max_w = 128u32;
    let max_h = 96u32;
    if src.width <= max_w && src.height <= max_h {
        return src;
    }
    let scale = (max_w as f64 / src.width as f64).min(max_h as f64 / src.height as f64);
    let tw = ((src.width as f64 * scale).round() as u32).max(1);
    let th = ((src.height as f64 * scale).round() as u32).max(1);
    downscale_box_thumbnail(&src, tw, th).unwrap_or(src)
}

/// Fast strided box/area thumbnail downscaler (~10× faster than Lanczos3 on 24MP+ images).
fn downscale_box_thumbnail(src: &ImageBuffer, tw: u32, th: u32) -> Option<ImageBuffer> {
    let mut dst = ImageBuffer::allocate(tw, th, src.has_alpha)?;
    let sw = src.width as usize;
    let sh = src.height as usize;
    let dw = tw as usize;
    let dh = th as usize;
    for dy in 0..dh {
        let sy0 = (dy * sh) / dh;
        let sy1 = (((dy + 1) * sh) / dh).max(sy0 + 1).min(sh);
        let y_step = ((sy1 - sy0) / 4).max(1);
        for dx in 0..dw {
            let sx0 = (dx * sw) / dw;
            let sx1 = (((dx + 1) * sw) / dw).max(sx0 + 1).min(sw);
            let x_step = ((sx1 - sx0) / 4).max(1);
            let (mut sb, mut sg, mut sr, mut sa, mut cnt) = (0u32, 0u32, 0u32, 0u32, 0u32);
            let mut sy = sy0;
            while sy < sy1 {
                let row = sy * src.stride;
                let mut sx = sx0;
                while sx < sx1 {
                    let off = row + sx * 4;
                    sb += u32::from(src.pixels[off]);
                    sg += u32::from(src.pixels[off + 1]);
                    sr += u32::from(src.pixels[off + 2]);
                    sa += u32::from(src.pixels[off + 3]);
                    cnt += 1;
                    sx += x_step;
                }
                sy += y_step;
            }
            let cnt = cnt.max(1);
            let doff = dy * dst.stride + dx * 4;
            dst.pixels[doff] = ((sb + cnt / 2) / cnt) as u8;
            dst.pixels[doff + 1] = ((sg + cnt / 2) / cnt) as u8;
            dst.pixels[doff + 2] = ((sr + cnt / 2) / cnt) as u8;
            dst.pixels[doff + 3] = if src.has_alpha {
                ((sa + cnt / 2) / cnt) as u8
            } else {
                255
            };
        }
    }
    Some(dst)
}
