use std::cell::RefCell;
use std::collections::HashMap;
use std::f32::consts::PI;
use std::rc::Rc;

use pixglide_core::{ImageBuffer, decode_png_memory};
use pixglide_win32::to_wide_null;
use windows::Win32::Foundation::{E_FAIL, HWND, POINT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_F, D2D_SIZE_U, D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED,
    D2D1_COLOR_F, D2D1_COMPOSITE_MODE_DESTINATION_OUT, D2D1_COMPOSITE_MODE_SOURCE_OVER,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    CLSID_D2D1Shadow, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_SMALL, D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
    D2D1_BITMAP_OPTIONS_CPU_READ, D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_OPTIONS_TARGET,
    D2D1_BITMAP_PROPERTIES1, D2D1_CAP_STYLE_ROUND, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
    D2D1_FACTORY_OPTIONS, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_INTERPOLATION_MODE_LINEAR,
    D2D1_MAP_OPTIONS_READ, D2D1_PROPERTY_TYPE_ENUM, D2D1_PROPERTY_TYPE_FLOAT,
    D2D1_PROPERTY_TYPE_VECTOR4, D2D1_ROUNDED_RECT, D2D1_SHADOW_OPTIMIZATION_QUALITY,
    D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION, D2D1_SHADOW_PROP_COLOR,
    D2D1_SHADOW_PROP_OPTIMIZATION, D2D1_STROKE_STYLE_PROPERTIES, D2D1_SWEEP_DIRECTION_CLOCKWISE,
    D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory,
    ID2D1Bitmap1, ID2D1Device5, ID2D1DeviceContext, ID2D1DeviceContext5, ID2D1Factory,
    ID2D1Factory6, ID2D1PathGeometry, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1,
    D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device,
    ID3D11DeviceContext,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_FEATURE, DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_PARAGRAPH_ALIGNMENT, DWRITE_PIXEL_GEOMETRY_FLAT, DWRITE_PIXEL_GEOMETRY_RGB,
    DWRITE_RENDERING_MODE_CLEARTYPE_GDI_NATURAL, DWRITE_RENDERING_MODE_CLEARTYPE_NATURAL_SYMMETRIC,
    DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC, DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_RANGE,
    DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWriteCreateFactory, IDWriteFactory, IDWriteFactory3, IDWriteFontCollection,
    IDWriteRenderingParams, IDWriteTextFormat, IDWriteTextLayout, IDWriteTypography,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_MWA_NO_ALT_ENTER, DXGI_PRESENT, DXGI_SCALING_NONE, DXGI_SCALING_STRETCH,
    DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_DISCARD, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
    DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIDevice, IDXGIFactory2, IDXGISurface, IDXGISwapChain1,
};
use windows::Win32::Graphics::Gdi::{
    MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint, MonitorFromWindow,
};
use windows::Win32::UI::WindowsAndMessaging::IsWindow;
use windows::core::{BOOL, HRESULT, Interface, PCWSTR};
use windows_numerics::Vector2;

#[derive(Default)]
pub struct WindowRenderTarget {
    pub hwnd: HWND,
    pub swap_chain: Option<IDXGISwapChain1>,
    pub dc: Option<ID2D1DeviceContext5>,
    pub target_bitmap: Option<ID2D1Bitmap1>,
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub dpi: f32,
    pub device_generation: u64,
}

impl WindowRenderTarget {
    pub fn new() -> Self {
        Self {
            dpi: 96.0,
            ..Self::default()
        }
    }

    pub fn valid(&self) -> bool {
        self.swap_chain.is_some() && self.dc.is_some() && self.target_bitmap.is_some()
    }

    pub fn reset(&mut self) {
        if let Some(dc) = &self.dc {
            // SAFETY: Clearing the target releases the DC's reference to the swap chain backbuffer.
            unsafe {
                dc.SetTarget(None);
            }
        }
        self.target_bitmap = None;
        self.swap_chain = None;
        self.dc = None;
        self.hwnd = HWND::default();
        self.pixel_width = 0;
        self.pixel_height = 0;
    }
}

const APP_ICON_PNG_BYTES: &[u8] = include_bytes!("../../../assets/pixglide.png");
const MAX_CACHED_SHADOWS: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ShadowCacheKey {
    w_q: u32,
    h_q: u32,
    radius_q: u32,
    blur_q: u32,
    offset_y_q: i32,
    dpi_q: u32,
}

#[derive(Clone)]
pub struct CachedShadowBitmap {
    pub bitmap: ID2D1Bitmap1,
    pub pad_dip: f32,
    pub bmp_w_dip: f32,
    pub bmp_h_dip: f32,
}

#[derive(Clone)]
pub struct DeviceLostCallbacks {
    pub on_release: Option<Rc<dyn Fn()>>,
    pub on_restore: Option<Rc<dyn Fn()>>,
}

struct RenderContextInner {
    d2d_factory: Option<ID2D1Factory6>,
    dwrite_factory: Option<IDWriteFactory3>,
    d3d_device: Option<ID3D11Device>,
    d3d_context: Option<ID3D11DeviceContext>,
    dxgi_device: Option<IDXGIDevice>,
    d2d_device: Option<ID2D1Device5>,
    spinner_arc: Option<ID2D1PathGeometry>,
    round_stroke: Option<ID2D1StrokeStyle>,
    font_family: Vec<u16>,

    device_generation: u64,
    recovering: bool,
    next_listener_id: u64,
    listeners: Vec<(u64, DeviceLostCallbacks)>,
    text_format_cache: HashMap<u64, IDWriteTextFormat>,
    tabular_typography: Option<IDWriteTypography>,
    app_icon_bitmap: Option<ID2D1Bitmap1>,
    shadow_dc: Option<ID2D1DeviceContext5>,
    shadow_cache: HashMap<ShadowCacheKey, CachedShadowBitmap>,
}

/// Shared process-wide Direct3D11 + Direct2D 1.3 + DirectWrite 3 device shared by all windows.
/// Coordinates multi-window device-lost recovery via a monotonic `device_generation` counter.
pub struct RenderContext {
    inner: RefCell<RenderContextInner>,
}

impl Default for RenderContext {
    fn default() -> Self {
        Self::new()
    }
}

impl RenderContext {
    pub fn new() -> Self {
        Self {
            inner: RefCell::new(RenderContextInner {
                d2d_factory: None,
                dwrite_factory: None,
                d3d_device: None,
                d3d_context: None,
                dxgi_device: None,
                d2d_device: None,
                spinner_arc: None,
                round_stroke: None,
                font_family: to_wide_null("Segoe UI Variable Text"),
                device_generation: 0,
                recovering: false,
                next_listener_id: 1,
                listeners: Vec::new(),
                text_format_cache: HashMap::new(),
                tabular_typography: None,
                app_icon_bitmap: None,
                shadow_dc: None,
                shadow_cache: HashMap::new(),
            }),
        }
    }

    pub fn initialize(&self) -> bool {
        {
            let mut st = self.inner.borrow_mut();
            if st.d2d_factory.is_none() {
                let opts = D2D1_FACTORY_OPTIONS::default();
                // SAFETY: Standard Direct2D 1.3 single-threaded factory creation.
                let factory: windows::core::Result<ID2D1Factory6> =
                    unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, Some(&opts)) };
                match factory {
                    Ok(f) => {
                        st.d2d_factory = Some(f);
                        init_shared_factory_resources(&mut st);
                    }
                    Err(_) => return false,
                }
            }
            if st.dwrite_factory.is_none() {
                // SAFETY: Standard DirectWrite 3 shared factory creation.
                let dw: windows::core::Result<IDWriteFactory3> =
                    unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) };
                match dw {
                    Ok(f) => {
                        // Prefer classic TrueType-hinted "Segoe UI" over unhinted variable fonts so small UI text
                        // (11-14 DIP) snaps cleanly to the pixel grid on 100%-125% DPI monitors.
                        let segoe = to_wide_null("Segoe UI");
                        let segoe_var = to_wide_null("Segoe UI Variable Text");
                        let mut chosen = segoe.clone();
                        let mut coll: Option<IDWriteFontCollection> = None;
                        // SAFETY: `GetSystemFontCollection` writes a COM pointer into `coll`.
                        let coll_ok = unsafe {
                            IDWriteFactory::GetSystemFontCollection(&f, &mut coll, false)
                        }
                        .is_ok();
                        if coll_ok && let Some(c) = coll {
                            let mut idx = 0u32;
                            let mut exists = BOOL(0);
                            // SAFETY: `segoe` is NUL-terminated UTF-16.
                            let found_segoe = unsafe {
                                c.FindFamilyName(PCWSTR(segoe.as_ptr()), &mut idx, &mut exists)
                            }
                            .is_ok()
                                && exists.as_bool();
                            if !found_segoe {
                                let mut var_exists = BOOL(0);
                                // SAFETY: `segoe_var` is NUL-terminated UTF-16.
                                let found_var = unsafe {
                                    c.FindFamilyName(
                                        PCWSTR(segoe_var.as_ptr()),
                                        &mut idx,
                                        &mut var_exists,
                                    )
                                }
                                .is_ok()
                                    && var_exists.as_bool();
                                if found_var {
                                    chosen = segoe_var;
                                }
                            }
                        }
                        st.font_family = chosen;
                        st.dwrite_factory = Some(f);
                    }
                    Err(_) => return false,
                }
            }
        }
        self.recreate_device()
    }

    pub fn recreate_device(&self) -> bool {
        let mut st = self.inner.borrow_mut();
        st.app_icon_bitmap = None;
        st.shadow_cache.clear();
        if let Some(sdc) = &st.shadow_dc {
            // SAFETY: Detaching target on helper DC before dropping device resources.
            unsafe {
                sdc.SetTarget(None);
            }
        }
        st.shadow_dc = None;
        st.d2d_device = None;
        st.dxgi_device = None;
        st.d3d_context = None;
        st.d3d_device = None;

        let Some(d2d_factory) = st.d2d_factory.clone() else {
            return false;
        };

        let levels = [
            D3D_FEATURE_LEVEL_11_1,
            D3D_FEATURE_LEVEL_11_0,
            D3D_FEATURE_LEVEL_10_1,
            D3D_FEATURE_LEVEL_10_0,
        ];

        let mut d3d_device: Option<ID3D11Device> = None;
        let mut d3d_context: Option<ID3D11DeviceContext> = None;

        // SAFETY: Standard D3D11 hardware device creation with BGRA support for Direct2D interop.
        let mut hr = unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                windows::Win32::Foundation::HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut d3d_device),
                None,
                Some(&mut d3d_context),
            )
        };
        if hr.is_err() {
            d3d_device = None;
            d3d_context = None;
            // SAFETY: WARP software fallback when hardware D3D11 is unavailable (e.g. headless/RDP).
            hr = unsafe {
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_WARP,
                    windows::Win32::Foundation::HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    Some(&levels),
                    D3D11_SDK_VERSION,
                    Some(&mut d3d_device),
                    None,
                    Some(&mut d3d_context),
                )
            };
            if hr.is_err() {
                return false;
            }
        }

        let Some(dev) = d3d_device else {
            return false;
        };
        let Ok(dxgi_dev) = dev.cast::<IDXGIDevice>() else {
            return false;
        };
        // SAFETY: `dxgi_dev` was obtained from the newly created D3D11 BGRA-capable device.
        let Ok(d2d_dev) = (unsafe { d2d_factory.CreateDevice(&dxgi_dev) }) else {
            return false;
        };

        st.d3d_device = Some(dev);
        st.d3d_context = d3d_context;
        st.dxgi_device = Some(dxgi_dev);
        st.d2d_device = Some(d2d_dev);
        st.device_generation += 1;
        true
    }

    pub fn add_device_lost_listener(&self, cb: DeviceLostCallbacks) -> u64 {
        let mut st = self.inner.borrow_mut();
        let id = st.next_listener_id;
        st.next_listener_id += 1;
        st.listeners.push((id, cb));
        id
    }

    pub fn remove_device_lost_listener(&self, id: u64) {
        self.inner
            .borrow_mut()
            .listeners
            .retain(|(item_id, _)| *item_id != id);
    }

    pub fn recover_device_lost(&self, seen_generation: u64) -> bool {
        let release_snapshot = {
            let mut st = self.inner.borrow_mut();
            let is_valid =
                st.d3d_device.is_some() && st.d2d_device.is_some() && st.dwrite_factory.is_some();
            if st.recovering {
                return is_valid;
            }
            if seen_generation < st.device_generation && is_valid {
                // Another window already recreated the shared device; caller only rebuilds its own target.
                return true;
            }
            st.recovering = true;
            st.listeners.clone()
        };

        struct RecoveringGuard<'a>(&'a RefCell<RenderContextInner>);
        impl Drop for RecoveringGuard<'_> {
            fn drop(&mut self) {
                if let Ok(mut st) = self.0.try_borrow_mut() {
                    st.recovering = false;
                }
            }
        }
        let _recovering_guard = RecoveringGuard(&self.inner);

        for (_, cb) in release_snapshot {
            if let Some(f) = cb.on_release {
                f();
            }
        }

        let ok = self.recreate_device();

        if ok {
            let restore_snapshot = self.inner.borrow().listeners.clone();
            for (_, cb) in restore_snapshot {
                if let Some(f) = cb.on_restore {
                    f();
                }
            }
        }
        ok
    }

    pub fn device_generation(&self) -> u64 {
        self.inner.borrow().device_generation
    }

    pub fn valid(&self) -> bool {
        let st = self.inner.borrow();
        st.d3d_device.is_some() && st.d2d_device.is_some() && st.dwrite_factory.is_some()
    }

    pub fn d2d_device(&self) -> Option<ID2D1Device5> {
        self.inner.borrow().d2d_device.clone()
    }

    pub fn dwrite(&self) -> Option<IDWriteFactory3> {
        self.inner.borrow().dwrite_factory.clone()
    }

    pub fn spinner_arc_geometry(&self) -> Option<ID2D1PathGeometry> {
        self.inner.borrow().spinner_arc.clone()
    }

    pub fn round_stroke_style(&self) -> Option<ID2D1StrokeStyle> {
        self.inner.borrow().round_stroke.clone()
    }

    pub fn apply_crisp_text_params(
        &self,
        dc: &ID2D1DeviceContext5,
        hwnd: HWND,
        dpi: f32,
        opaque_target: bool,
    ) {
        let Some(dwrite) = self.dwrite() else {
            return;
        };
        // SAFETY: `IsWindow`, `MonitorFromWindow`, and `MonitorFromPoint` are safe read-only Win32 calls.
        let mon = unsafe {
            if !hwnd.0.is_null() && IsWindow(Some(hwnd)).as_bool() {
                MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)
            } else {
                MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
            }
        };

        let mut base_params: Option<IDWriteRenderingParams> = None;
        if !mon.0.is_null() {
            // SAFETY: Valid HMONITOR passed to DirectWrite factory.
            if let Ok(p) = unsafe { dwrite.CreateMonitorRenderingParams(mon) } {
                base_params = Some(p);
            }
        }
        if base_params.is_none() {
            // SAFETY: Standard DirectWrite default rendering params creation.
            if let Ok(p) = unsafe { dwrite.CreateRenderingParams() } {
                base_params = Some(p);
            }
        }

        // SAFETY: DirectWrite getters on valid `IDWriteRenderingParams`.
        let (gamma, contrast, ct_level, geom) = unsafe {
            let gamma = base_params.as_ref().map(|p| p.GetGamma()).unwrap_or(1.8);
            let contrast = base_params
                .as_ref()
                .map(|p| p.GetEnhancedContrast())
                .unwrap_or(0.5)
                .max(0.50);
            let ct_level = if opaque_target {
                base_params
                    .as_ref()
                    .map(|p| p.GetClearTypeLevel())
                    .unwrap_or(1.0)
                    .max(0.85)
            } else {
                0.0
            };
            let geom = if opaque_target {
                match base_params.as_ref().map(|p| p.GetPixelGeometry()) {
                    Some(g) if g != DWRITE_PIXEL_GEOMETRY_FLAT => g,
                    _ => DWRITE_PIXEL_GEOMETRY_RGB,
                }
            } else {
                DWRITE_PIXEL_GEOMETRY_FLAT
            };
            (gamma, contrast, ct_level, geom)
        };

        // At 100%-125% DPI (<=120 DPI), GDI_NATURAL aligns glyph stems strictly to the pixel grid
        // for razor-sharp text matching native Win32/Explorer. At 150%+ HiDPI, NATURAL_SYMMETRIC
        // yields crisp proportional rendering without distortion.
        let mode = if opaque_target {
            if dpi <= 120.5 {
                DWRITE_RENDERING_MODE_CLEARTYPE_GDI_NATURAL
            } else {
                DWRITE_RENDERING_MODE_CLEARTYPE_NATURAL_SYMMETRIC
            }
        } else {
            DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC
        };

        // SAFETY: Valid custom rendering parameters applied to `ID2D1DeviceContext5`.
        unsafe {
            if let Ok(custom) = IDWriteFactory::CreateCustomRenderingParams(
                &dwrite, gamma, contrast, ct_level, geom, mode,
            ) {
                dc.SetTextRenderingParams(&custom);
            }
            dc.SetTextAntialiasMode(if opaque_target {
                D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE
            } else {
                D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE
            });
        }
    }

    fn bind_backbuffer(&self, target: &mut WindowRenderTarget) -> bool {
        let (Some(swap_chain), Some(dc)) = (target.swap_chain.as_ref(), target.dc.as_ref()) else {
            return false;
        };
        // SAFETY: Retrieving swap chain buffer 0 as `IDXGISurface`.
        let Ok(surface) = (unsafe { swap_chain.GetBuffer::<IDXGISurface>(0) }) else {
            return false;
        };

        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: target.dpi,
            dpiY: target.dpi,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            colorContext: std::mem::ManuallyDrop::new(None),
        };

        // SAFETY: Creating a Direct2D render target bitmap bound to the swap chain surface.
        let Ok(bmp) = (unsafe { dc.CreateBitmapFromDxgiSurface(&surface, Some(&props)) }) else {
            return false;
        };
        // SAFETY: Binding the newly created bitmap target and configuring DPI.
        unsafe {
            dc.SetTarget(&bmp);
            dc.SetDpi(target.dpi, target.dpi);
        }
        target.target_bitmap = Some(bmp);
        self.apply_crisp_text_params(dc, target.hwnd, target.dpi, true);
        true
    }

    pub fn create_window_target(
        &self,
        hwnd: HWND,
        px_w: u32,
        px_h: u32,
        dpi: f32,
        out: &mut WindowRenderTarget,
    ) -> bool {
        out.reset();
        if hwnd.0.is_null() {
            return false;
        }
        let (d3d_device, dxgi_device, d2d_device, generation) = {
            let st = self.inner.borrow();
            let (Some(d3d), Some(dxgi), Some(d2d)) = (
                st.d3d_device.clone(),
                st.dxgi_device.clone(),
                st.d2d_device.clone(),
            ) else {
                return false;
            };
            (d3d, dxgi, d2d, st.device_generation)
        };

        // SAFETY: Querying DXGI adapter and parent `IDXGIFactory2` from the active DXGI device.
        let Ok(adapter) = (unsafe { dxgi_device.GetAdapter() }) else {
            return false;
        };
        // SAFETY: Standard DXGI factory retrieval from adapter.
        let Ok(factory) = (unsafe { adapter.GetParent::<IDXGIFactory2>() }) else {
            return false;
        };

        let safe_w = px_w.max(1);
        let safe_h = px_h.max(1);

        let mut desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: safe_w,
            Height: safe_h,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: BOOL(0),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_NONE,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            Flags: 0,
        };

        // SAFETY: Creating a flip-model HWND swap chain for the given valid window handle.
        let swap_chain =
            match unsafe { factory.CreateSwapChainForHwnd(&d3d_device, hwnd, &desc, None, None) } {
                Ok(sc) => sc,
                Err(_) => {
                    desc.Scaling = DXGI_SCALING_STRETCH;
                    desc.SwapEffect = DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL;
                    // SAFETY: Fallback swap chain configuration for older drivers/RDP.
                    match unsafe {
                        factory.CreateSwapChainForHwnd(&d3d_device, hwnd, &desc, None, None)
                    } {
                        Ok(sc) => sc,
                        Err(_) => return false,
                    }
                }
            };

        // SAFETY: Disabling DXGI automatic Alt+Enter exclusive fullscreen toggle.
        let _ = unsafe { factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER) };

        // SAFETY: Creating a Direct2D 1.3 device context from the shared `ID2D1Device5`.
        let Ok(dc) = (unsafe { d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE) })
        else {
            out.reset();
            return false;
        };

        out.swap_chain = Some(swap_chain);
        out.dc = Some(dc);
        out.hwnd = hwnd;
        out.pixel_width = safe_w;
        out.pixel_height = safe_h;
        out.dpi = dpi.max(96.0);
        out.device_generation = generation;

        if !self.bind_backbuffer(out) {
            out.reset();
            return false;
        }
        true
    }

    pub fn resize_window_target(
        &self,
        target: &mut WindowRenderTarget,
        px_w: u32,
        px_h: u32,
        dpi: f32,
    ) -> bool {
        if target.swap_chain.is_none() || target.dc.is_none() {
            return false;
        }
        let safe_w = px_w.max(1);
        let safe_h = px_h.max(1);
        let safe_dpi = dpi.max(96.0);

        if safe_w == target.pixel_width
            && safe_h == target.pixel_height
            && (safe_dpi - target.dpi).abs() < 0.01
        {
            return true;
        }

        if let Some(dc) = &target.dc {
            // SAFETY: Must release all backbuffer references before `ResizeBuffers`.
            unsafe {
                dc.SetTarget(None);
            }
        }
        target.target_bitmap = None;

        if safe_w != target.pixel_width || safe_h != target.pixel_height {
            let Some(sc) = &target.swap_chain else {
                return false;
            };
            // SAFETY: Backbuffer references have been cleared above.
            if unsafe {
                sc.ResizeBuffers(0, safe_w, safe_h, DXGI_FORMAT_UNKNOWN, Default::default())
            }
            .is_err()
            {
                return false;
            }
            target.pixel_width = safe_w;
            target.pixel_height = safe_h;
        }
        target.dpi = safe_dpi;
        self.bind_backbuffer(target)
    }

    pub fn present(&self, target: &WindowRenderTarget, vsync: bool) -> HRESULT {
        let Some(sc) = &target.swap_chain else {
            return E_FAIL;
        };
        // SAFETY: Presenting the swap chain backbuffer.
        unsafe { sc.Present(if vsync { 1 } else { 0 }, DXGI_PRESENT(0)) }
    }

    pub fn create_text_format(
        &self,
        size_dip: f32,
        weight: DWRITE_FONT_WEIGHT,
        text_align: DWRITE_TEXT_ALIGNMENT,
        para_align: DWRITE_PARAGRAPH_ALIGNMENT,
    ) -> Option<IDWriteTextFormat> {
        let key = make_format_key(size_dip, weight, text_align, para_align, 0);
        let mut st = self.inner.borrow_mut();
        if let Some(fmt) = st.text_format_cache.get(&key) {
            return Some(fmt.clone());
        }
        let dwrite = st.dwrite_factory.as_ref()?;
        let locale = [0u16];
        // SAFETY: `font_family` and `locale` are valid NUL-terminated UTF-16 slices.
        let fmt = unsafe {
            dwrite.CreateTextFormat(
                PCWSTR(st.font_family.as_ptr()),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size_dip,
                PCWSTR(locale.as_ptr()),
            )
        }
        .ok()?;
        // SAFETY: Configuring alignments on newly created `IDWriteTextFormat`.
        unsafe {
            let _ = fmt.SetTextAlignment(text_align);
            let _ = fmt.SetParagraphAlignment(para_align);
        }
        st.text_format_cache.insert(key, fmt.clone());
        Some(fmt)
    }

    /// Creates or fetches an immutable cached `IDWriteTextFormat` with an explicit
    /// `DWRITE_WORD_WRAPPING` mode so callers never mutate shared cached formats.
    pub fn create_wrapping_text_format(
        &self,
        size_dip: f32,
        weight: DWRITE_FONT_WEIGHT,
        text_align: DWRITE_TEXT_ALIGNMENT,
        para_align: DWRITE_PARAGRAPH_ALIGNMENT,
        wrapping: windows::Win32::Graphics::DirectWrite::DWRITE_WORD_WRAPPING,
    ) -> Option<IDWriteTextFormat> {
        let mode = 2u64 + (wrapping.0 as u64 & 0x3F);
        let key = make_format_key(size_dip, weight, text_align, para_align, mode);
        let mut st = self.inner.borrow_mut();
        if let Some(fmt) = st.text_format_cache.get(&key) {
            return Some(fmt.clone());
        }
        let dwrite = st.dwrite_factory.as_ref()?;
        let locale = [0u16];
        // SAFETY: `font_family` and `locale` are valid NUL-terminated UTF-16 slices.
        let fmt = unsafe {
            dwrite.CreateTextFormat(
                PCWSTR(st.font_family.as_ptr()),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size_dip,
                PCWSTR(locale.as_ptr()),
            )
        }
        .ok()?;
        // SAFETY: Configuring alignments and word wrapping on newly created `IDWriteTextFormat`.
        unsafe {
            let _ = fmt.SetTextAlignment(text_align);
            let _ = fmt.SetParagraphAlignment(para_align);
            let _ = fmt.SetWordWrapping(wrapping);
        }
        st.text_format_cache.insert(key, fmt.clone());
        Some(fmt)
    }

    pub fn create_ellipsis_text_format(
        &self,
        size_dip: f32,
        weight: DWRITE_FONT_WEIGHT,
        text_align: DWRITE_TEXT_ALIGNMENT,
        para_align: DWRITE_PARAGRAPH_ALIGNMENT,
    ) -> Option<IDWriteTextFormat> {
        let key = make_format_key(size_dip, weight, text_align, para_align, 1);
        let mut st = self.inner.borrow_mut();
        if let Some(fmt) = st.text_format_cache.get(&key) {
            return Some(fmt.clone());
        }
        let dwrite = st.dwrite_factory.as_ref()?;
        let locale = [0u16];
        // SAFETY: `font_family` and `locale` are valid NUL-terminated UTF-16 slices.
        let fmt = unsafe {
            dwrite.CreateTextFormat(
                PCWSTR(st.font_family.as_ptr()),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size_dip,
                PCWSTR(locale.as_ptr()),
            )
        }
        .ok()?;
        // SAFETY: Configuring alignments, wrapping, and ellipsis trimming on `IDWriteTextFormat`.
        unsafe {
            let _ = fmt.SetTextAlignment(text_align);
            let _ = fmt.SetParagraphAlignment(para_align);
            let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            if let Ok(ellipsis) = dwrite.CreateEllipsisTrimmingSign(&fmt) {
                let trim = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    delimiter: 0,
                    delimiterCount: 0,
                };
                let _ = fmt.SetTrimming(&trim, &ellipsis);
            }
        }
        st.text_format_cache.insert(key, fmt.clone());
        Some(fmt)
    }

    pub fn create_text_layout(
        &self,
        text_u16: &[u16],
        fmt: &IDWriteTextFormat,
        max_w: f32,
        max_h: f32,
    ) -> Option<IDWriteTextLayout> {
        let dwrite = self.dwrite()?;
        // SAFETY: `text_u16` is a valid UTF-16 slice and `fmt` is a valid `IDWriteTextFormat`.
        unsafe { dwrite.CreateTextLayout(text_u16, fmt, max_w.max(1.0), max_h.max(1.0)) }.ok()
    }

    pub fn create_text_layout_str(
        &self,
        text: &str,
        fmt: &IDWriteTextFormat,
        max_w: f32,
        max_h: f32,
    ) -> Option<IDWriteTextLayout> {
        let wide: Vec<u16> = text.encode_utf16().collect();
        self.create_text_layout(&wide, fmt, max_w, max_h)
    }

    /// Creates a DirectWrite text layout with OpenType `tnum` (Tabular Figures) enabled
    /// so dynamic counters, percentages, coordinates, and angles never jitter horizontally.
    pub fn create_tabular_text_layout_str(
        &self,
        text: &str,
        fmt: &IDWriteTextFormat,
        max_w: f32,
        max_h: f32,
    ) -> Option<IDWriteTextLayout> {
        let wide: Vec<u16> = text.encode_utf16().collect();
        let layout = self.create_text_layout(&wide, fmt, max_w, max_h)?;
        if let Some(typo) = self.create_tabular_typography() {
            let range = DWRITE_TEXT_RANGE {
                startPosition: 0,
                length: wide.len() as u32,
            };
            // SAFETY: Applying cached `tnum` typography to the valid text layout range.
            unsafe {
                let _ = layout.SetTypography(&typo, range);
            }
        }
        Some(layout)
    }

    pub fn create_tabular_typography(&self) -> Option<IDWriteTypography> {
        if let Some(cached) = self.inner.borrow().tabular_typography.clone() {
            return Some(cached);
        }
        let dwrite = self.dwrite()?;
        // SAFETY: Creating a reusable `IDWriteTypography` with `tnum` enabled.
        let typo = unsafe { IDWriteFactory::CreateTypography(&dwrite) }.ok()?;
        let feat = DWRITE_FONT_FEATURE {
            nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
            parameter: 1,
        };
        // SAFETY: Adding `tnum` feature to newly created typography.
        unsafe { typo.AddFontFeature(feat) }.ok()?;
        self.inner.borrow_mut().tabular_typography = Some(typo.clone());
        Some(typo)
    }

    pub fn upload_bitmap(
        &self,
        dc: &ID2D1DeviceContext5,
        buf: &ImageBuffer,
    ) -> Option<ID2D1Bitmap1> {
        if buf.is_empty() {
            return None;
        }
        let min_stride = (buf.width as usize).checked_mul(4)?;
        let required_bytes = buf.stride.checked_mul(buf.height as usize)?;
        let pitch = u32::try_from(buf.stride).ok()?;
        if buf.stride < min_stride || buf.pixels.len() < required_bytes {
            return None;
        }
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: if buf.has_alpha {
                    D2D1_ALPHA_MODE_PREMULTIPLIED
                } else {
                    D2D1_ALPHA_MODE_IGNORE
                },
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            colorContext: std::mem::ManuallyDrop::new(None),
        };
        let size = D2D_SIZE_U {
            width: buf.width,
            height: buf.height,
        };
        // SAFETY: Validated above that `buf.pixels` holds at least `height * stride` bytes and `stride >= width * 4`.
        unsafe { dc.CreateBitmap(size, Some(buf.pixels.as_ptr().cast()), pitch, &props) }.ok()
    }

    /// Returns the shared GPU bitmap of the embedded PixGlide app icon (`assets/pixglide.png`),
    /// decoding and uploading it lazily once per D2D device generation.
    pub fn app_icon_bitmap(&self, dc: &ID2D1DeviceContext5) -> Option<ID2D1Bitmap1> {
        if let Some(bmp) = self.inner.borrow().app_icon_bitmap.clone() {
            return Some(bmp);
        }
        let decoded = decode_png_memory(APP_ICON_PNG_BYTES, false).ok()?;
        let bmp = self.upload_bitmap(dc, &decoded.image)?;
        self.inner.borrow_mut().app_icon_bitmap = Some(bmp.clone());
        Some(bmp)
    }

    /// Returns a cached GPU-blurred outer drop shadow bitmap for a rounded rectangle.
    /// The shadow is rendered offscreen on a dedicated helper `ID2D1DeviceContext5` using
    /// `CLSID_D2D1Shadow` (true Gaussian blur) with the pill interior punched out via
    /// `D2D1_COMPOSITE_MODE_DESTINATION_OUT` so translucent glass surfaces never show shadow bleed-through.
    pub fn get_or_create_rounded_shadow(
        &self,
        width_dip: f32,
        height_dip: f32,
        radius_dip: f32,
        blur_std_dev: f32,
        offset_y: f32,
        dpi: f32,
    ) -> Option<CachedShadowBitmap> {
        if width_dip <= 0.5 || height_dip <= 0.5 || blur_std_dev <= 0.01 {
            return None;
        }
        let safe_dpi = dpi.max(96.0);
        let scale = safe_dpi / 96.0;
        let clamped_radius = radius_dip.clamp(0.0, (width_dip * 0.5).min(height_dip * 0.5));
        let key = ShadowCacheKey {
            w_q: (width_dip * 10.0).round().max(1.0) as u32,
            h_q: (height_dip * 10.0).round().max(1.0) as u32,
            radius_q: (clamped_radius * 10.0).round().max(0.0) as u32,
            blur_q: (blur_std_dev * 10.0).round().max(1.0) as u32,
            offset_y_q: (offset_y * 10.0).round() as i32,
            dpi_q: safe_dpi.round() as u32,
        };

        let sdc = {
            let mut st = self.inner.borrow_mut();
            if let Some(cached) = st.shadow_cache.get(&key) {
                return Some(cached.clone());
            }
            if st.shadow_dc.is_none() {
                let dev = st.d2d_device.as_ref()?;
                // SAFETY: Creating a dedicated offscreen helper DC on the shared `ID2D1Device5`.
                let dc =
                    unsafe { dev.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE) }.ok()?;
                st.shadow_dc = Some(dc);
            }
            st.shadow_dc.clone()?
        };

        let pad_dip = (blur_std_dev * 3.0 + offset_y.abs() + 2.0).ceil();
        let total_w_dip = width_dip + pad_dip * 2.0;
        let total_h_dip = height_dip + pad_dip * 2.0;
        let px_w = (total_w_dip * scale).ceil().max(1.0) as u32;
        let px_h = (total_h_dip * scale).ceil().max(1.0) as u32;
        if px_w > 4096 || px_h > 4096 {
            return None;
        }

        // SAFETY: Recording the rounded-rect shape into an `ID2D1CommandList`, running GPU
        // `CLSID_D2D1Shadow`, and punching out the interior via `DESTINATION_OUT` into a cached bitmap.
        let cached = unsafe {
            let white = sdc
                .CreateSolidColorBrush(
                    &D2D1_COLOR_F {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                        a: 1.0,
                    },
                    None,
                )
                .ok()?;
            let shape_cmd = sdc.CreateCommandList().ok()?;
            sdc.SetTarget(&shape_cmd);
            sdc.SetDpi(safe_dpi, safe_dpi);
            sdc.BeginDraw();
            let shape_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: pad_dip,
                    top: pad_dip,
                    right: pad_dip + width_dip,
                    bottom: pad_dip + height_dip,
                },
                radiusX: clamped_radius,
                radiusY: clamped_radius,
            };
            sdc.FillRoundedRectangle(&shape_rr, &white);
            if sdc.EndDraw(None, None).is_err() {
                sdc.SetTarget(None);
                return None;
            }
            sdc.SetTarget(None);
            shape_cmd.Close().ok()?;

            let shadow_fx = sdc.CreateEffect(&CLSID_D2D1Shadow).ok()?;
            shadow_fx.SetInput(0, &shape_cmd, true);
            let _ = shadow_fx.SetValue(
                D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION.0 as u32,
                D2D1_PROPERTY_TYPE_FLOAT,
                &blur_std_dev.to_ne_bytes(),
            );
            let mut color_bytes = [0u8; 16];
            color_bytes[0..4].copy_from_slice(&0.0_f32.to_ne_bytes());
            color_bytes[4..8].copy_from_slice(&0.0_f32.to_ne_bytes());
            color_bytes[8..12].copy_from_slice(&0.0_f32.to_ne_bytes());
            color_bytes[12..16].copy_from_slice(&1.0_f32.to_ne_bytes());
            let _ = shadow_fx.SetValue(
                D2D1_SHADOW_PROP_COLOR.0 as u32,
                D2D1_PROPERTY_TYPE_VECTOR4,
                &color_bytes,
            );
            let opt_val = D2D1_SHADOW_OPTIMIZATION_QUALITY.0 as u32;
            let _ = shadow_fx.SetValue(
                D2D1_SHADOW_PROP_OPTIMIZATION.0 as u32,
                D2D1_PROPERTY_TYPE_ENUM,
                &opt_val.to_ne_bytes(),
            );
            let shadow_img = shadow_fx.GetOutput().ok()?;

            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: safe_dpi,
                dpiY: safe_dpi,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
                colorContext: std::mem::ManuallyDrop::new(None),
            };
            let out_bmp = sdc
                .CreateBitmap(
                    D2D_SIZE_U {
                        width: px_w,
                        height: px_h,
                    },
                    None,
                    0,
                    &props,
                )
                .ok()?;

            sdc.SetTarget(&out_bmp);
            sdc.SetDpi(safe_dpi, safe_dpi);
            sdc.BeginDraw();
            sdc.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
            let shadow_offset = Vector2 {
                X: 0.0,
                Y: offset_y,
            };
            ID2D1DeviceContext::DrawImage(
                &sdc,
                &shadow_img,
                Some(&shadow_offset),
                None,
                D2D1_INTERPOLATION_MODE_LINEAR,
                D2D1_COMPOSITE_MODE_SOURCE_OVER,
            );
            // Cut out the exact interior of the rounded rect so translucent glass pills never
            // darken unevenly or show shadow edges bleeding through from underneath.
            let zero_offset = Vector2 { X: 0.0, Y: 0.0 };
            ID2D1DeviceContext::DrawImage(
                &sdc,
                &shape_cmd,
                Some(&zero_offset),
                None,
                D2D1_INTERPOLATION_MODE_LINEAR,
                D2D1_COMPOSITE_MODE_DESTINATION_OUT,
            );
            let end_ok = sdc.EndDraw(None, None).is_ok();
            sdc.SetTarget(None);
            if !end_ok {
                return None;
            }

            CachedShadowBitmap {
                bitmap: out_bmp,
                pad_dip,
                bmp_w_dip: px_w as f32 / scale,
                bmp_h_dip: px_h as f32 / scale,
            }
        };

        let mut st = self.inner.borrow_mut();
        if st.shadow_cache.len() >= MAX_CACHED_SHADOWS {
            st.shadow_cache.clear();
        }
        st.shadow_cache.insert(key, cached.clone());
        Some(cached)
    }

    /// On-demand GPU->CPU readback via temporary staging bitmap (zero idle duplicate RAM).
    pub fn readback_bitmap(
        &self,
        dc: &ID2D1DeviceContext5,
        bmp: &ID2D1Bitmap1,
        has_alpha: bool,
    ) -> ImageBuffer {
        // SAFETY: Querying immutable bitmap dimensions and pixel format.
        let sz = unsafe { bmp.GetPixelSize() };
        if sz.width == 0 || sz.height == 0 {
            return ImageBuffer::default();
        }
        // SAFETY: Querying immutable pixel format of the source bitmap.
        let pf = unsafe { bmp.GetPixelFormat() };
        let stage_props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: pf,
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            colorContext: std::mem::ManuallyDrop::new(None),
        };
        // SAFETY: Creating a CPU-readable staging bitmap matching `bmp`.
        let Ok(stage) = (unsafe { dc.CreateBitmap(sz, None, 0, &stage_props) }) else {
            return ImageBuffer::default();
        };
        // SAFETY: Copying full contents from GPU bitmap into the matching staging bitmap.
        if unsafe { stage.CopyFromBitmap(None, bmp, None) }.is_err() {
            return ImageBuffer::default();
        }
        // SAFETY: Mapping staging bitmap for CPU read access.
        let Ok(mapped) = (unsafe { stage.Map(D2D1_MAP_OPTIONS_READ) }) else {
            return ImageBuffer::default();
        };

        let mut out = ImageBuffer::allocate(sz.width, sz.height, has_alpha).unwrap_or_default();
        if !out.is_empty() && !mapped.bits.is_null() {
            let row_bytes = out.stride;
            let pitch = mapped.pitch as usize;
            if pitch >= row_bytes {
                for y in 0..sz.height as usize {
                    // SAFETY: `mapped.bits` is valid for `sz.height * pitch` bytes while mapped.
                    let src = unsafe {
                        std::slice::from_raw_parts(mapped.bits.add(y * pitch), row_bytes)
                    };
                    let dst_off = y * row_bytes;
                    out.pixels[dst_off..dst_off + row_bytes].copy_from_slice(src);
                }
            }
        }
        // SAFETY: Always unmap the staging bitmap after reading.
        let _ = unsafe { stage.Unmap() };
        out
    }
}

fn init_shared_factory_resources(st: &mut RenderContextInner) {
    let Some(factory) = st.d2d_factory.as_ref() else {
        return;
    };
    if st.round_stroke.is_none() {
        let sp = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            ..Default::default()
        };
        // SAFETY: Creating an immutable round-cap stroke style from the D2D factory.
        if let Ok(style) = unsafe { ID2D1Factory::CreateStrokeStyle(factory, &sp, None) } {
            st.round_stroke = Some(style);
        }
    }
    if st.spinner_arc.is_none()
        // SAFETY: Creating a reusable 105-degree spinner arc path geometry.
        && let Ok(path) = unsafe { factory.CreatePathGeometry() }
        && let Ok(sink) = unsafe { path.Open() }
    {
        let r = 12.0_f32;
        let a1 = 105.0_f32 * (PI / 180.0);
        let p0 = Vector2 { X: r, Y: 0.0 };
        let p1 = Vector2 {
            X: r * a1.cos(),
            Y: r * a1.sin(),
        };
        // SAFETY: Populating and closing open `ID2D1GeometrySink`.
        unsafe {
            sink.BeginFigure(p0, D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: p1,
                size: D2D_SIZE_F {
                    width: r,
                    height: r,
                },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: D2D1_ARC_SIZE_SMALL,
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            let _ = sink.Close();
        }
        st.spinner_arc = Some(path.into());
    }
}

fn make_format_key(
    size_dip: f32,
    weight: DWRITE_FONT_WEIGHT,
    text_align: DWRITE_TEXT_ALIGNMENT,
    para_align: DWRITE_PARAGRAPH_ALIGNMENT,
    mode: u64,
) -> u64 {
    let sz = ((size_dip * 10.0).round() as i32).max(1) as u64;
    let wt = (weight.0 as u64) & 0xFFFF;
    let ta = (text_align.0 as u64) & 0xFF;
    let pa = (para_align.0 as u64) & 0xFF;
    let md = mode & 0xFF;
    (sz << 40) | (wt << 24) | (ta << 16) | (pa << 8) | md
}
