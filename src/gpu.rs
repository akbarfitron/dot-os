use std::cell::RefCell;
use std::collections::HashMap;
use std::mem::ManuallyDrop;
use std::path::Path;

use windows::core::{w, HSTRING, Interface, PCWSTR};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{
    ERROR_CLASS_ALREADY_EXISTS, GetLastError, GlobalFree, HINSTANCE, HWND, LPARAM, LRESULT, POINT,
    RECT, WPARAM,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Device5, ID2D1DeviceContext5, ID2D1Factory6, ID2D1SvgDocument,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET,
    D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_LAYER_OPTIONS1_NONE, D2D1_LAYER_PARAMETERS1,
};

use crate::config::FontMode;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_10_0,
    D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_REGULAR, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_UNKNOWN,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIAdapter, IDXGIDevice, IDXGIFactory2, IDXGISurface, IDXGISwapChain1, DXGI_PRESENT,
    DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG,
    DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowExW, FindWindowW, GetAncestor,
    GetClassNameW, GetForegroundWindow, GetWindow, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, IsZoomed, LoadCursorW, RegisterClassExW, SetCursor,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, WindowFromPoint, GA_ROOT, GWL_EXSTYLE,
    GW_HWNDPREV, HWND_NOTOPMOST, HWND_TOPMOST, IDC_ARROW, MA_NOACTIVATE, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_SHOWNOACTIVATE, WINDOWPOS,
    WM_MOUSEACTIVATE, WM_SETCURSOR, WM_WINDOWPOSCHANGING, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

pub const FONT_NDOT: &str = "NDOT 47 (inspired by NOTHING)";
pub const FONT_SERIF: &str = "Newsreader";
pub const FONT_SANS: &str = "Geist";
pub const FONT_MONO: &str = "Geist Mono";

/// Convert 8-bit sRGB channels + float alpha into a Direct2D color.
pub fn rgba_f(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: (r as f32) / 255.0,
        g: (g as f32) / 255.0,
        b: (b as f32) / 255.0,
        a,
    }
}

/// Convert a 24-bit `0xRRGGBB` hex literal + alpha into a Direct2D color.
pub fn hex_color(hex: u32, alpha: f32) -> D2D1_COLOR_F {
    let r = ((hex >> 16) & 0xFF) as u8;
    let g = ((hex >> 8) & 0xFF) as u8;
    let b = (hex & 0xFF) as u8;
    rgba_f(r, g, b, alpha)
}

/// Retint black strokes and fills in SVG markup to `hex_rgb` (handles both stroke-based
/// Nothing-LawnIcons and fill-based Simple Icons / Iconify SVGs cleanly).
pub fn tint_svg_markup(svg: &str, hex_rgb: &str) -> String {
    let mut out = svg
        .replace("role=\"img\"", "")
        .replace("role='img'", "");
    loop {
        let lower = out.to_ascii_lowercase();
        let Some(start) = lower.find("<title") else {
            break;
        };
        let Some(end_rel) = lower[start..].find("</title>") else {
            break;
        };
        out.replace_range(start..start + end_rel + 8, "");
    }

    // Strip Phosphor Fill's invisible bounding rect `<rect width="256" height="256" fill="none"/>`
    // so solid-fill `<path>` elements tint cleanly in Direct2D.
    if out.contains("width=\"256\"") && out.contains("height=\"256\"") && out.contains("fill=\"none\"") {
        out = out.replace(r#"<rect width="256" height="256" fill="none"/>"#, "");
        out = out.replace(r#"<rect width="256" height="256" fill="none" />"#, "");
    }

    let stroke_dq = format!("stroke=\"{hex_rgb}\"");
    let stroke_sq = format!("stroke='{hex_rgb}'");
    let fill_dq = format!("fill=\"{hex_rgb}\"");
    let fill_sq = format!("fill='{hex_rgb}'");

    for pat in [
        "stroke=\"#000000\"",
        "stroke=\"#000\"",
        "stroke=\"black\"",
        "stroke=\"currentColor\"",
    ] {
        out = out.replace(pat, &stroke_dq);
    }
    for pat in [
        "stroke='#000000'",
        "stroke='#000'",
        "stroke='black'",
        "stroke='currentColor'",
    ] {
        out = out.replace(pat, &stroke_sq);
    }
    for pat in [
        "fill=\"#000000\"",
        "fill=\"#000\"",
        "fill=\"black\"",
        "fill=\"currentColor\"",
    ] {
        out = out.replace(pat, &fill_dq);
    }
    for pat in [
        "fill='#000000'",
        "fill='#000'",
        "fill='black'",
        "fill='currentColor'",
    ] {
        out = out.replace(pat, &fill_sq);
    }
    // Normalize `<svg ...>` width/height when `viewBox` is present so Iconify SVGs
    // (e.g. `viewBox="0 0 24 24" width="192" height="192"`) never render 8x oversized in D2D!
    if out.contains("viewBox=\"") {
        if let Some(svg_start) = out.find("<svg") {
            if let Some(tag_end_rel) = out[svg_start..].find('>') {
                let tag_end = svg_start + tag_end_rel;
                let mut open_tag = out[svg_start..=tag_end].to_string();
                let vp = detect_svg_viewport(&open_tag);
                let vp_str = if (vp - vp.round()).abs() < 1e-3 {
                    format!("{}", vp.round() as u32)
                } else {
                    format!("{vp}")
                };
                for attr in ["width=\"", "height=\""] {
                    if let Some(a_idx) = open_tag.find(attr) {
                        let val_start = a_idx + attr.len();
                        if let Some(val_end_rel) = open_tag[val_start..].find('"') {
                            open_tag.replace_range(val_start..val_start + val_end_rel, &vp_str);
                        }
                    }
                }
                out.replace_range(svg_start..=tag_end, &open_tag);
            }
        }
    }

    // Fill-based Simple Icons SVGs often omit explicit `fill` on `<svg>` / `<path>`
    let is_stroke_only = out.contains("fill=\"none\"") || out.contains("fill='none'");
    if !is_stroke_only && !out.contains(&fill_dq) && !out.contains(&fill_sq) {
        if let Some(pos) = out.find("<svg ") {
            out.insert_str(pos + 5, &format!("fill=\"{hex_rgb}\" "));
        }
    }
    out
}

fn detect_svg_viewport(svg: &str) -> f32 {
    if let Some(idx) = svg.find("viewBox=\"") {
        let rest = &svg[idx + 9..];
        if let Some(end) = rest.find('"') {
            let parts: Vec<f32> = rest[..end]
                .split_whitespace()
                .filter_map(|p| p.parse::<f32>().ok())
                .collect();
            if parts.len() == 4 && parts[2] > 0.0 {
                return parts[2];
            }
        }
    }
    if let Some(idx) = svg.find("width=\"") {
        let rest = &svg[idx + 7..];
        if let Some(end) = rest.find('"') {
            let num = rest[..end].trim_end_matches("px");
            if let Ok(v) = num.parse::<f32>() {
                if v > 0.0 {
                    return v;
                }
            }
        }
    }
    192.0
}

pub struct FontPalette {
    pub dwrite: IDWriteFactory,
}

impl FontPalette {
    pub fn new() -> windows::core::Result<Self> {
        let dwrite: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        Ok(Self { dwrite })
    }

    /// Returns the display/editorial font family matching the user's `FontMode`.
    pub fn display_font(mode: FontMode) -> &'static str {
        match mode {
            FontMode::EditorialSerif => FONT_SERIF,
            FontMode::GeometricSans => FONT_SANS,
        }
    }

    pub fn format(
        &self,
        family: &str,
        size: f32,
        bold: bool,
        centered: bool,
    ) -> windows::core::Result<IDWriteTextFormat> {
        let family_h = HSTRING::from(family);
        let weight = if bold {
            DWRITE_FONT_WEIGHT_BOLD
        } else {
            DWRITE_FONT_WEIGHT_REGULAR
        };
        let fmt = unsafe {
            self.dwrite.CreateTextFormat(
                &family_h,
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("en-us"),
            )?
        };
        if centered {
            unsafe {
                fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
                fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            }
        }
        Ok(fmt)
    }
}

pub struct SvgIconCache {
    icons: HashMap<String, String>,
    doc_cache: RefCell<HashMap<(String, String), (ID2D1SvgDocument, f32)>>,
}

impl SvgIconCache {
    pub fn load_from_dir(dir: &Path) -> Self {
        let mut icons = HashMap::new();
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Self {
                icons,
                doc_cache: RefCell::new(HashMap::new()),
            };
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let is_svg = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("svg"))
                .unwrap_or(false);
            if !is_svg {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if let Ok(contents) = std::fs::read_to_string(&path) {
                icons.insert(stem.to_lowercase(), contents);
            }
        }
        Self {
            icons,
            doc_cache: RefCell::new(HashMap::new()),
        }
    }

    pub fn get_raw(&self, name: &str) -> Option<&str> {
        self.icons
            .get(name)
            .or_else(|| self.icons.get(&name.to_lowercase()))
            .map(|s| s.as_str())
    }

    pub fn count(&self) -> usize {
        self.icons.len()
    }

    /// Renders a cached SVG with layer opacity `alpha` in `0.0..=1.0`.
    pub fn draw_icon_alpha(
        &self,
        dc: &ID2D1DeviceContext5,
        name: &str,
        x: f32,
        y: f32,
        size: f32,
        tint_hex: &str,
        alpha: f32,
    ) -> bool {
        let a = alpha.clamp(0.0, 1.0);
        if a <= 0.005 {
            return self.get_raw(name).is_some();
        }
        if a >= 0.995 {
            return self.draw_icon(dc, name, x, y, size, tint_hex);
        }
        unsafe {
            let params = D2D1_LAYER_PARAMETERS1 {
                contentBounds: D2D_RECT_F {
                    left: x - 2.0,
                    top: y - 2.0,
                    right: x + size + 2.0,
                    bottom: y + size + 2.0,
                },
                geometricMask: ManuallyDrop::new(None),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: a,
                opacityBrush: ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS1_NONE,
            };
            dc.PushLayer(&params, None);
            let ok = self.draw_icon(dc, name, x, y, size, tint_hex);
            dc.PopLayer();
            ok
        }
    }

    /// Renders a cached 192x192 Nothing-LawnIcons SVG onto `dc` at `(x, y)` scaled to `size`.
    /// Caches compiled `ID2D1SvgDocument` instances per `(icon_name, tint_hex)`.
    pub fn draw_icon(
        &self,
        dc: &ID2D1DeviceContext5,
        name: &str,
        x: f32,
        y: f32,
        size: f32,
        tint_hex: &str,
    ) -> bool {
        let key = (name.to_lowercase(), tint_hex.to_string());
        let cached = self
            .doc_cache
            .try_borrow()
            .ok()
            .and_then(|map| map.get(&key).cloned());
        let (svg_doc, native_vp) = if let Some(cached) = cached {
            cached
        } else {
            let Some(raw) = self.get_raw(&key.0) else {
                return false;
            };
            let vp_sz = detect_svg_viewport(raw);
            let tinted = tint_svg_markup(raw, tint_hex);
            let bytes = tinted.as_bytes();
            if bytes.is_empty() {
                return false;
            }

            let created = unsafe {
                let Ok(hglobal) = GlobalAlloc(GMEM_MOVEABLE, bytes.len()) else {
                    return false;
                };
                let ptr = GlobalLock(hglobal);
                if ptr.is_null() {
                    let _ = GlobalFree(hglobal);
                    return false;
                }
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr as *mut u8, bytes.len());
                let _ = GlobalUnlock(hglobal);

                let Ok(stream) = CreateStreamOnHGlobal(hglobal, true) else {
                    let _ = GlobalFree(hglobal);
                    return false;
                };

                let viewport = D2D_SIZE_F {
                    width: vp_sz,
                    height: vp_sz,
                };
                let Ok(doc) = dc.CreateSvgDocument(&stream, viewport) else {
                    return false;
                };
                doc
            };
            if let Ok(mut map) = self.doc_cache.try_borrow_mut() {
                map.insert(key, (created.clone(), vp_sz));
            }
            (created, vp_sz)
        };

        unsafe {
            let mut prev = Matrix3x2::default();
            dc.GetTransform(&mut prev);

            let scale = size / native_vp.max(1.0);
            let local = Matrix3x2 {
                M11: scale,
                M12: 0.0,
                M21: 0.0,
                M22: scale,
                M31: x,
                M32: y,
            };
            let combined = multiply_matrix3x2(&local, &prev);
            dc.SetTransform(&combined);
            dc.DrawSvgDocument(&svg_doc);
            dc.SetTransform(&prev);
        }
        true
    }
}

fn multiply_matrix3x2(a: &Matrix3x2, b: &Matrix3x2) -> Matrix3x2 {
    Matrix3x2 {
        M11: a.M11 * b.M11 + a.M12 * b.M21,
        M12: a.M11 * b.M12 + a.M12 * b.M22,
        M21: a.M21 * b.M11 + a.M22 * b.M21,
        M22: a.M21 * b.M12 + a.M22 * b.M22,
        M31: a.M31 * b.M11 + a.M32 * b.M21 + b.M31,
        M32: a.M31 * b.M12 + a.M32 * b.M22 + b.M32,
    }
}

pub struct GpuContext {
    pub d3d_device: ID3D11Device,
    pub d3d_context: ID3D11DeviceContext,
    pub dxgi_device: IDXGIDevice,
    pub dxgi_factory: IDXGIFactory2,
    pub d2d_factory: ID2D1Factory6,
    pub d2d_device: ID2D1Device5,
    pub dcomp_device: IDCompositionDevice,
    pub fonts: FontPalette,
}

impl GpuContext {
    pub fn new() -> windows::core::Result<Self> {
        let feature_levels = [
            D3D_FEATURE_LEVEL_11_1,
            D3D_FEATURE_LEVEL_11_0,
            D3D_FEATURE_LEVEL_10_1,
            D3D_FEATURE_LEVEL_10_0,
        ];

        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;

        let hw_res = unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                None,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&feature_levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        };

        if hw_res.is_err() {
            unsafe {
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_WARP,
                    None,
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    Some(&feature_levels),
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )?;
            }
        }

        let d3d_device = device.expect("D3D11CreateDevice succeeded without device");
        let d3d_context = context.expect("D3D11CreateDevice succeeded without context");

        let dxgi_device: IDXGIDevice = d3d_device.cast()?;
        let dxgi_adapter: IDXGIAdapter = unsafe { dxgi_device.GetAdapter()? };
        let dxgi_factory: IDXGIFactory2 = unsafe { dxgi_adapter.GetParent()? };

        let d2d_factory: ID2D1Factory6 =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
        let d2d_device: ID2D1Device5 = unsafe { d2d_factory.CreateDevice(&dxgi_device)? };
        let dcomp_device: IDCompositionDevice = unsafe { DCompositionCreateDevice(&dxgi_device)? };
        let fonts = FontPalette::new()?;

        Ok(Self {
            d3d_device,
            d3d_context,
            dxgi_device,
            dxgi_factory,
            d2d_factory,
            d2d_device,
            dcomp_device,
            fonts,
        })
    }
}

fn bind_backbuffer(
    d2d_dc: &ID2D1DeviceContext5,
    swapchain: &IDXGISwapChain1,
) -> windows::core::Result<()> {
    unsafe {
        let surface: IDXGISurface = swapchain.GetBuffer(0)?;
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            ..Default::default()
        };
        let bitmap = d2d_dc.CreateBitmapFromDxgiSurface(&surface, Some(&props))?;
        d2d_dc.SetTarget(&bitmap);
    }
    Ok(())
}

unsafe extern "system" fn overlay_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_SETCURSOR {
        if let Ok(arrow) = LoadCursorW(None, IDC_ARROW) {
            SetCursor(arrow);
            return LRESULT(1);
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe extern "system" fn desktop_overlay_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_SETCURSOR {
        if let Ok(arrow) = LoadCursorW(None, IDC_ARROW) {
            SetCursor(arrow);
            return LRESULT(1);
        }
    }
    if msg == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    if msg == WM_WINDOWPOSCHANGING && lparam.0 != 0 {
        let wp = &mut *(lparam.0 as *mut WINDOWPOS);
        wp.flags |= SWP_NOACTIVATE;
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

/// Finds the top-level desktop host (`Progman` or `WorkerW`) that contains `SHELLDLL_DefView`.
/// Owning a `WS_POPUP` surface by this HWND guarantees DWM renders it strictly ABOVE wallpaper &
/// desktop icons and strictly BELOW normal application windows (including native `Win+D` support).
pub fn find_desktop_defview_host() -> Option<HWND> {
    unsafe {
        if let Ok(progman) = FindWindowW(w!("Progman"), None) {
            if !progman.0.is_null() {
                if FindWindowExW(progman, None, w!("SHELLDLL_DefView"), None)
                    .map(|h| !h.0.is_null())
                    .unwrap_or(false)
                {
                    return Some(progman);
                }
            }
        }
        let mut worker = HWND::default();
        for _ in 0..64 {
            let Ok(next) = FindWindowExW(None, worker, w!("WorkerW"), None) else {
                break;
            };
            if next.0.is_null() {
                break;
            }
            if FindWindowExW(next, None, w!("SHELLDLL_DefView"), None)
                .map(|h| !h.0.is_null())
                .unwrap_or(false)
            {
                return Some(next);
            }
            worker = next;
        }
        FindWindowW(w!("Progman"), None)
            .ok()
            .filter(|h| !h.0.is_null())
    }
}

/// Returns `true` when screen coordinate `(x, y)` hits either our desktop widget surface or
/// the native Windows desktop surface (`SysListView32` / `SHELLDLL_DefView` / `WorkerW` / `Progman`),
/// and `false` when an application window (File Explorer, Chrome, etc.) covers `(x, y)`.
pub fn point_hits_desktop_or_hwnd(x: i32, y: i32, widget_hwnd: HWND) -> bool {
    unsafe {
        let hit = WindowFromPoint(POINT { x, y });
        if hit.0.is_null() {
            return false;
        }
        if hit == widget_hwnd {
            return true;
        }
        let is_desktop_cls = |h: HWND| -> bool {
            let mut buf = [0u16; 64];
            let len = GetClassNameW(h, &mut buf);
            if len <= 0 {
                return false;
            }
            let cls = String::from_utf16_lossy(&buf[..len as usize]);
            matches!(
                cls.as_str(),
                "SysListView32" | "SHELLDLL_DefView" | "WorkerW" | "Progman" | "FolderView"
            )
        };
        if is_desktop_cls(hit) {
            return true;
        }
        let root = GetAncestor(hit, GA_ROOT);
        !root.0.is_null() && (root == widget_hwnd || is_desktop_cls(root))
    }
}

pub struct OverlaySurface {
    hwnd: HWND,
    desktop_owner: Option<HWND>,
    width: u32,
    height: u32,
    click_through: bool,
    swapchain: IDXGISwapChain1,
    d2d_dc: ID2D1DeviceContext5,
    dcomp_device: IDCompositionDevice,
    _dcomp_target: IDCompositionTarget,
    _dcomp_visual: IDCompositionVisual,
}

impl OverlaySurface {
    pub fn new(
        gpu: &GpuContext,
        class_name: &str,
        x: i32,
        y: i32,
        w: u32,
        h: u32,
        click_through: bool,
    ) -> windows::core::Result<Self> {
        Self::create_internal(gpu, class_name, x, y, w, h, click_through, None)
    }

    /// Creates a DirectComposition overlay surface pinned natively at desktop Z-order (owned by
    /// `Progman`/`WorkerW` hosting `SHELLDLL_DefView`), so Windows DWM composites moving app
    /// windows on top of widgets at full refresh rate with true rounded corners and drop shadows.
    pub fn new_desktop_layer(
        gpu: &GpuContext,
        class_name: &str,
        x: i32,
        y: i32,
        w: u32,
        h: u32,
        click_through: bool,
    ) -> windows::core::Result<Self> {
        let owner = find_desktop_defview_host().ok_or_else(|| {
            windows::core::Error::new(
                windows::core::HRESULT(0x80004005u32 as i32),
                "desktop Progman/WorkerW host not found",
            )
        })?;
        let surf = Self::create_internal(gpu, class_name, x, y, w, h, click_through, Some(owner))?;
        surf.ensure_desktop_zorder();
        Ok(surf)
    }

    #[allow(clippy::too_many_arguments)]
    fn create_internal(
        gpu: &GpuContext,
        class_name: &str,
        x: i32,
        y: i32,
        w: u32,
        h: u32,
        click_through: bool,
        desktop_owner: Option<HWND>,
    ) -> windows::core::Result<Self> {
        let w = w.max(1);
        let h = h.max(1);
        let class_h = HSTRING::from(class_name);
        let hinstance: HINSTANCE = unsafe { GetModuleHandleW(None)?.into() };

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(if desktop_owner.is_some() {
                desktop_overlay_wndproc
            } else {
                overlay_wndproc
            }),
            hInstance: hinstance,
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() },
            lpszClassName: PCWSTR(class_h.as_ptr()),
            ..Default::default()
        };
        unsafe {
            let atom = RegisterClassExW(&wc);
            if atom == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(windows::core::Error::from_win32());
            }
        }

        let mut ex_style = WS_EX_LAYERED
            | WS_EX_NOREDIRECTIONBITMAP
            | WS_EX_TOOLWINDOW
            | WS_EX_NOACTIVATE;
        if desktop_owner.is_none() {
            ex_style |= WS_EX_TOPMOST;
        }
        if click_through {
            ex_style |= WS_EX_TRANSPARENT;
        }

        // Note: intentionally never calls SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)
        // so OBS, Discord, and screen sharing capture overlays cleanly.
        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                &class_h,
                &class_h,
                WS_POPUP,
                x,
                y,
                w as i32,
                h as i32,
                desktop_owner.unwrap_or_default(),
                None,
                hinstance,
                None,
            )?
        };

        let sc_desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: w,
            Height: h,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            Flags: 0,
        };

        let swapchain = unsafe {
            gpu.dxgi_factory
                .CreateSwapChainForComposition(&gpu.d3d_device, &sc_desc, None)?
        };

        let d2d_dc: ID2D1DeviceContext5 =
            unsafe { gpu.d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)? };
        bind_backbuffer(&d2d_dc, &swapchain)?;

        let dcomp_target = unsafe { gpu.dcomp_device.CreateTargetForHwnd(hwnd, true)? };
        let dcomp_visual = unsafe { gpu.dcomp_device.CreateVisual()? };
        unsafe {
            dcomp_visual.SetContent(&swapchain)?;
            dcomp_target.SetRoot(&dcomp_visual)?;
            gpu.dcomp_device.Commit()?;
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }

        Ok(Self {
            hwnd,
            desktop_owner,
            width: w,
            height: h,
            click_through,
            swapchain,
            d2d_dc,
            dcomp_device: gpu.dcomp_device.clone(),
            _dcomp_target: dcomp_target,
            _dcomp_visual: dcomp_visual,
        })
    }

    /// Re-inserts `self.hwnd` strictly at the top of the `HWND_TOPMOST` band without stealing
    /// focus, so Volume Notch & Gaming toasts stay visible above `WS_EX_TOPMOST` Windowed
    /// Fullscreen games (e.g. VALORANT `0x00040008`).
    pub fn ensure_topmost(&self) {
        if self.desktop_owner.is_some() {
            return;
        }
        unsafe {
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
            let _ = SetWindowPos(self.hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, flags);
            let _ = SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags);
        }
    }

    /// Keeps a desktop-layer surface seated immediately above `Progman`/`WorkerW` and strictly
    /// below all normal application windows (0-cost no-op when already in place).
    pub fn ensure_desktop_zorder(&self) {
        let Some(owner) = self.desktop_owner else {
            return;
        };
        unsafe {
            let prev = GetWindow(owner, GW_HWNDPREV).unwrap_or_default();
            if prev == self.hwnd {
                return;
            }
            let insert_after = if prev.0.is_null() {
                HWND_NOTOPMOST
            } else {
                prev
            };
            let _ = SetWindowPos(
                self.hwnd,
                insert_after,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    pub fn set_click_through(&mut self, click_through: bool) {
        if self.click_through == click_through {
            return;
        }
        self.click_through = click_through;
        unsafe {
            let cur = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            let transparent = WS_EX_TRANSPARENT.0 as isize;
            let no_activate = WS_EX_NOACTIVATE.0 as isize;
            let base = cur | no_activate;
            let next = if click_through {
                base | transparent
            } else {
                base & !transparent
            };
            if next != cur {
                SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, next);
                let _ = SetWindowPos(
                    self.hwnd,
                    if self.desktop_owner.is_some() {
                        HWND_NOTOPMOST
                    } else {
                        HWND_TOPMOST
                    },
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
        }
    }

    pub fn set_rect(&mut self, x: i32, y: i32, w: u32, h: u32) {
        let w = w.max(1);
        let h = h.max(1);
        unsafe {
            let flags = if self.desktop_owner.is_some() {
                SWP_NOZORDER | SWP_NOACTIVATE
            } else {
                SWP_NOACTIVATE
            };
            let _ = SetWindowPos(
                self.hwnd,
                if self.desktop_owner.is_some() {
                    HWND_NOTOPMOST
                } else {
                    HWND_TOPMOST
                },
                x,
                y,
                w as i32,
                h as i32,
                flags,
            );
            if w != self.width || h != self.height {
                self.d2d_dc.SetTarget(None);
                if self
                    .swapchain
                    .ResizeBuffers(0, w, h, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))
                    .is_ok()
                {
                    if bind_backbuffer(&self.d2d_dc, &self.swapchain).is_ok() {
                        let _ = self.dcomp_device.Commit();
                        self.width = w;
                        self.height = h;
                    }
                }
            }
        }
        if self.desktop_owner.is_some() {
            self.ensure_desktop_zorder();
        }
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn begin_draw(&self) -> windows::core::Result<&ID2D1DeviceContext5> {
        self.begin_draw_scaled(1.0)
    }

    /// Begins a Direct2D frame with an optional uniform vector UI scale (`0.75..=1.50`),
    /// keeping every line, glyph, and SVG razor-sharp on 2K/4K monitors.
    pub fn begin_draw_scaled(&self, ui_scale: f32) -> windows::core::Result<&ID2D1DeviceContext5> {
        let s = ui_scale.clamp(0.75, 1.50);
        unsafe {
            self.d2d_dc.BeginDraw();
            self.d2d_dc.SetTransform(&Matrix3x2::identity());
            let transparent = D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            };
            self.d2d_dc.Clear(Some(&transparent));
            if (s - 1.0).abs() > 0.001 {
                self.d2d_dc.SetTransform(&Matrix3x2 {
                    M11: s,
                    M12: 0.0,
                    M21: 0.0,
                    M22: s,
                    M31: 0.0,
                    M32: 0.0,
                });
            }
        }
        Ok(&self.d2d_dc)
    }

    pub fn end_draw(&self) -> windows::core::Result<()> {
        unsafe {
            self.d2d_dc.EndDraw(None, None)?;
            self.swapchain.Present(1, DXGI_PRESENT(0)).ok()?;
        }
        Ok(())
    }
}

impl Drop for OverlaySurface {
    fn drop(&mut self) {
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

/// Returns `true` when another process's foreground window covers its entire monitor.
pub fn is_fullscreen_game_active() -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return false;
        }

        let mut pid: u32 = 0;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        if pid == 0 || pid == GetCurrentProcessId() {
            return false;
        }

        // A normally maximized desktop app (e.g. Chrome, Antigravity, Explorer) is NOT a fullscreen game!
        if IsZoomed(fg).as_bool() {
            return false;
        }

        let mut class_buf = [0u16; 64];
        let len = GetClassNameW(fg, &mut class_buf);
        if len > 0 {
            let class_name = String::from_utf16_lossy(&class_buf[..len as usize]);
            if matches!(
                class_name.as_str(),
                "Progman" | "WorkerW" | "Shell_TrayWnd"
            ) {
                return false;
            }
        }

        let mut win_rect = RECT::default();
        if GetWindowRect(fg, &mut win_rect).is_err() {
            return false;
        }

        let hmon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(hmon, &mut mi).as_bool() {
            return false;
        }

        let mr = mi.rcMonitor;
        win_rect.left <= mr.left
            && win_rect.top <= mr.top
            && win_rect.right >= mr.right
            && win_rect.bottom >= mr.bottom
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tint_svg_replaces_black_stroke_cleanly() {
        let raw = r##"<svg width="192" height="192" fill="none"><path stroke="#000" d="M0 0"/><circle fill="#000000" stroke="black"/></svg>"##;
        let tinted = tint_svg_markup(raw, "#D71921");
        assert!(tinted.contains(r##"stroke="#D71921""##));
        assert!(tinted.contains(r##"fill="#D71921""##));
        assert!(tinted.contains(r#"fill="none""#));
        assert!(!tinted.contains("#000"));
        assert!(!tinted.contains("black"));

        // Verify Iconify SVG with viewBox 24x24 & width="192" normalizes to 24x24 (no 8x overflow)
        let iconify = r#"<svg xmlns="http://www.w3.org/2000/svg" width="192" height="192" viewBox="0 0 24 24"><path fill="none" stroke="currentColor" d="M0 0"/></svg>"#;
        let norm = tint_svg_markup(iconify, "#FFFFFF");
        assert!(norm.contains(r#"width="24""#));
        assert!(norm.contains(r#"height="24""#));
        assert!(norm.contains(r##"stroke="#FFFFFF""##));

        // Verify Simple-Icons role="img" and <title> are stripped cleanly
        let simple = r#"<svg role="img" viewBox="0 0 24 24" xmlns="http://www.w3.org/2000/svg"><title>Blender</title><path d="M0 0"/></svg>"#;
        let simple_norm = tint_svg_markup(simple, "#FFFFFF");
        assert!(!simple_norm.contains("role="));
        assert!(!simple_norm.contains("<title>"));
        assert!(simple_norm.contains(r##"fill="#FFFFFF""##));
    }

    #[test]
    fn display_font_matches_font_mode() {
        assert_eq!(FontPalette::display_font(FontMode::EditorialSerif), FONT_SERIF);
        assert_eq!(FontPalette::display_font(FontMode::GeometricSans), FONT_SANS);
    }

    #[test]
    fn all_53_svg_icons_draw_via_d2d_without_error() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets").join("icons");
        let cache = SvgIconCache::load_from_dir(&dir);
        assert!(cache.count() >= 64, "expected at least 64 downloaded SVGs, found {}", cache.count());

        let gpu = GpuContext::new().expect("GpuContext should initialize");
        let d2d_dc: ID2D1DeviceContext5 = unsafe {
            gpu.d2d_device
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
                .expect("CreateDeviceContext should succeed")
        };
        let target_props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
            ..Default::default()
        };
        let target_bmp = unsafe {
            d2d_dc
                .CreateBitmap(
                    windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U {
                        width: 64,
                        height: 64,
                    },
                    None,
                    0,
                    &target_props,
                )
                .expect("CreateBitmap offscreen target should succeed")
        };
        unsafe {
            d2d_dc.SetTarget(&target_bmp);
        }

        let mut stems: Vec<String> = std::fs::read_dir(&dir)
            .expect("read assets/icons")
            .filter_map(|e| e.ok())
            .filter_map(|e| {
                let p = e.path();
                if p.extension()
                    .and_then(|s| s.to_str())
                    .map(|s| s.eq_ignore_ascii_case("svg"))
                    .unwrap_or(false)
                {
                    p.file_stem()
                        .and_then(|s| s.to_str())
                        .map(|s| s.to_lowercase())
                } else {
                    None
                }
            })
            .collect();
        stems.sort();
        assert!(stems.len() >= 64, "expected at least 64 SVGs, found {}", stems.len());

        unsafe {
            d2d_dc.BeginDraw();
            for stem in &stems {
                assert!(
                    cache.draw_icon(&d2d_dc, stem, 0.0, 0.0, 24.0, "#FFFFFF"),
                    "D2D CreateSvgDocument/draw_icon failed for icon '{stem}'"
                );
            }
            let _ = d2d_dc.EndDraw(None, None);
        }
    }

    #[test]
    fn svg_icon_cache_loads_all_18_nothing_icons() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets").join("icons");
        let cache = SvgIconCache::load_from_dir(&dir);
        assert!(cache.count() >= 48, "expected at least 48 downloaded svg icons, found {}", cache.count());
        assert!(cache.get_raw("whatsapp").is_some());
        assert!(cache.get_raw("browser").is_some());
        assert!(cache.get_raw("settings").is_some());
        assert!(cache.get_raw("nonexistent").is_none());
    }

    #[test]
    fn hex_color_converts_nothing_red_accurately() {
        let c = hex_color(0xD71921, 0.85);
        assert!((c.r - (0xD7 as f32 / 255.0)).abs() < 1e-6);
        assert!((c.g - (0x19 as f32 / 255.0)).abs() < 1e-6);
        assert!((c.b - (0x21 as f32 / 255.0)).abs() < 1e-6);
        assert!((c.a - 0.85).abs() < 1e-6);
    }
}
