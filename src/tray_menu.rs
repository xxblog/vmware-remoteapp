use crate::i18n;
use crate::model::VmRunState;
use crate::ui::theme::CmdPalette;
use crate::win_api;
use crate::win_api::ffi::{
    dwm_set_attr, get_window_user_data, set_window_user_data, CreateSolidBrush, CreateWindowExW,
    DefWindowProcW, DestroyWindow, DispatchMessageW, FillRect, GetClientRect, GetDC, GetMessageW,
    GetModuleHandleW, MsgW, PointW, PostQuitMessage, RectW, RegisterClassExW, ReleaseDC,
    ShowWindow, TranslateMessage, WndClassExW, DWMWA_BORDER_COLOR, SW_SHOW, WM_CANCELMODE,
    WM_DESTROY, WM_LBUTTONUP, WM_RBUTTONUP, WM_TRAY_FORCE_EXIT, WM_TRAY_SHUTDOWN,
    WS_EX_TOOLWINDOW, WS_POPUP,
};
use eframe::egui::Color32;
use image::imageops::{resize as resize_rgba, FilterType};
use image::ImageFormat;
use std::cell::RefCell;
use std::ffi::{c_void, OsStr};
use std::ptr;
use std::sync::{Arc, Once};

const WM_ACTIVATE: u32 = 0x0006;
const WM_PAINT: u32 = 0x000F;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_MOUSEACTIVATE: u32 = 0x0021;
const WM_KEYDOWN: u32 = 0x0100;
const WM_MOUSEMOVE: u32 = 0x0200;
const WM_MOUSEWHEEL: u32 = 0x020A;
const WM_MOUSELEAVE: u32 = 0x02A3;

const WA_INACTIVE: usize = 0;
const MA_NOACTIVATE: isize = 3;
const VK_RETURN: usize = 0x0D;
const VK_ESCAPE: usize = 0x1B;
const VK_LEFT: usize = 0x25;
const VK_UP: usize = 0x26;
const VK_RIGHT: usize = 0x27;
const VK_DOWN: usize = 0x28;

const CS_DROPSHADOW: u32 = 0x0002_0000;
const WS_EX_TOPMOST: u32 = 0x0000_0008;
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
const SW_SHOWNA: i32 = 8;
const IDC_ARROW_ID: usize = 32512;

const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
const DWMWCP_ROUNDSMALL: u32 = 3;
const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;
const NULL_BRUSH: i32 = 5;

const MONITOR_DEFAULTTONEAREST: u32 = 2;
const TME_LEAVE: u32 = 0x0000_0002;
const WHEEL_DELTA: i32 = 120;

const DT_LEFT: u32 = 0x0000;
const DT_CENTER: u32 = 0x0001;
const DT_RIGHT: u32 = 0x0002;
const DT_VCENTER: u32 = 0x0004;
const DT_SINGLELINE: u32 = 0x0020;
const DT_NOPREFIX: u32 = 0x0800;
const DT_END_ELLIPSIS: u32 = 0x8000;

const TRANSPARENT: i32 = 1;
const LOGPIXELSY: i32 = 90;
const FW_NORMAL: i32 = 400;
const FW_SEMIBOLD: i32 = 600;
const FW_BOLD: i32 = 700;
const DEFAULT_CHARSET: u32 = 1;
const OUT_DEFAULT_PRECIS: u32 = 0;
const CLIP_DEFAULT_PRECIS: u32 = 0;
const CLEARTYPE_QUALITY: u32 = 5;
const DEFAULT_PITCH: u32 = 0;
const PS_SOLID: i32 = 0;
const SRCCOPY: u32 = 0x00CC_0020;
const BI_RGB: u32 = 0;
const DIB_RGB_COLORS: u32 = 0;
const AC_SRC_OVER: u8 = 0x00;
const AC_SRC_ALPHA: u8 = 0x01;

const POPUP_CLASS_NAME: &str = "VmraDarkTrayPopupMenuClass";
const MIN_POPUP_LOGICAL_W: f32 = 174.0;
const MAX_POPUP_LOGICAL_W: f32 = 254.0;
const ITEM_LOGICAL_H: f32 = 29.0;
const SEP_LOGICAL_H: f32 = 9.0;
const PAD_Y_LOGICAL: f32 = 5.0;
const MENU_ICON_LOGICAL_SIZE: f32 = 16.0;

#[inline]
fn color32_ref(c: Color32) -> u32 {
    win_api::rgb_to_colorref(c.r(), c.g(), c.b())
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SizeW {
    cx: i32,
    cy: i32,
}

#[repr(C)]
struct PaintStructW {
    hdc: *mut c_void,
    f_erase: i32,
    rc_paint: RectW,
    f_restore: i32,
    f_inc_update: i32,
    rgb_reserved: [u8; 32],
}

#[repr(C)]
struct MonitorInfoW {
    cb_size: u32,
    rc_monitor: RectW,
    rc_work: RectW,
    dw_flags: u32,
}

#[repr(C)]
struct TrackMouseEventW {
    cb_size: u32,
    dw_flags: u32,
    hwnd_track: *mut c_void,
    dw_hover_time: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct BitmapInfoHeader {
    bi_size: u32,
    bi_width: i32,
    bi_height: i32,
    bi_planes: u16,
    bi_bit_count: u16,
    bi_compression: u32,
    bi_size_image: u32,
    bi_x_pels_per_meter: i32,
    bi_y_pels_per_meter: i32,
    bi_clr_used: u32,
    bi_clr_important: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct BitmapInfo {
    header: BitmapInfoHeader,
    colors: [u32; 1],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct BlendFunction {
    blend_op: u8,
    blend_flags: u8,
    source_constant_alpha: u8,
    alpha_format: u8,
}

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(lp_lib_file_name: *const u16) -> *mut c_void;
    fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const u8) -> *mut c_void;
}

#[link(name = "msimg32")]
extern "system" {
    fn AlphaBlend(
        hdc_dest: *mut c_void,
        xorigin_dest: i32,
        yorigin_dest: i32,
        w_dest: i32,
        h_dest: i32,
        hdc_src: *mut c_void,
        xorigin_src: i32,
        yorigin_src: i32,
        w_src: i32,
        h_src: i32,
        ftn: BlendFunction,
    ) -> i32;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreatePen(i_style: i32, c_width: i32, color: u32) -> *mut c_void;
    fn GetStockObject(i: i32) -> *mut c_void;
    fn CreateFontW(
        c_height: i32,
        c_width: i32,
        c_escapement: i32,
        c_orientation: i32,
        c_weight: i32,
        b_italic: u32,
        b_underline: u32,
        b_strike_out: u32,
        i_char_set: u32,
        i_out_precision: u32,
        i_clip_precision: u32,
        i_quality: u32,
        i_pitch_and_family: u32,
        psz_face_name: *const u16,
    ) -> *mut c_void;
    fn SelectObject(hdc: *mut c_void, h: *mut c_void) -> *mut c_void;
    fn DeleteObject(ho: *mut c_void) -> i32;
    fn SetBkMode(hdc: *mut c_void, mode: i32) -> i32;
    fn SetTextColor(hdc: *mut c_void, color: u32) -> u32;
    fn GetTextExtentPoint32W(
        hdc: *mut c_void,
        lp_string: *const u16,
        c: i32,
        psizl: *mut SizeW,
    ) -> i32;
    fn GetDeviceCaps(hdc: *mut c_void, index: i32) -> i32;
    fn RoundRect(
        hdc: *mut c_void,
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        width: i32,
        height: i32,
    ) -> i32;
    fn Ellipse(hdc: *mut c_void, left: i32, top: i32, right: i32, bottom: i32) -> i32;
    fn CreateCompatibleDC(hdc: *mut c_void) -> *mut c_void;
    fn DeleteDC(hdc: *mut c_void) -> i32;
    fn CreateCompatibleBitmap(hdc: *mut c_void, cx: i32, cy: i32) -> *mut c_void;
    fn CreateDIBSection(
        hdc: *mut c_void,
        pbmi: *const BitmapInfo,
        usage: u32,
        ppv_bits: *mut *mut c_void,
        h_section: *mut c_void,
        offset: u32,
    ) -> *mut c_void;
    fn BitBlt(
        hdc: *mut c_void,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        hdc_src: *mut c_void,
        x1: i32,
        y1: i32,
        rop: u32,
    ) -> i32;
    fn SaveDC(hdc: *mut c_void) -> i32;
    fn RestoreDC(hdc: *mut c_void, n_saved_dc: i32) -> i32;
    fn IntersectClipRect(hdc: *mut c_void, left: i32, top: i32, right: i32, bottom: i32) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn GetCursorPos(lp_point: *mut PointW) -> i32;
    fn GetWindowRect(hwnd: *mut c_void, lp_rect: *mut RectW) -> i32;
    fn BeginPaint(hwnd: *mut c_void, lp_paint: *mut PaintStructW) -> *mut c_void;
    fn EndPaint(hwnd: *mut c_void, lp_paint: *const PaintStructW) -> i32;
    fn InvalidateRect(hwnd: *mut c_void, lp_rect: *const RectW, b_erase: i32) -> i32;
    fn FrameRect(hdc: *mut c_void, lprc: *const RectW, hbr: *mut c_void) -> i32;
    fn DrawTextW(
        hdc: *mut c_void,
        lpch_text: *const u16,
        cch_text: i32,
        lprc: *mut RectW,
        format: u32,
    ) -> i32;
    fn LoadCursorW(h_instance: *mut c_void, lp_cursor_name: *const u16) -> *mut c_void;
    fn MonitorFromPoint(pt: PointW, dw_flags: u32) -> *mut c_void;
    fn GetMonitorInfoW(h_monitor: *mut c_void, lpmi: *mut MonitorInfoW) -> i32;
    fn TrackMouseEvent(lp_event_track: *mut TrackMouseEventW) -> i32;
}

/// 预乘 32bpp BGRA 托盘菜单应用图标像素缓冲（按需从缓存 PNG 解码并复用于后续右键弹出）
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TrayIconBitmap {
    pub width: u32,
    pub height: u32,
    pub premul_bgra: Vec<u8>,
}

/// 托盘菜单项左侧应用图标（真实应用图标或统一风格的圆角首字母占位徽标）
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TrayMenuIcon {
    Bitmap(Arc<TrayIconBitmap>),
    Placeholder(String),
}

/// 将本地缓存的应用 PNG 图标解码并缩放至 <=32px 预乘 BGRA，供 GDI `AlphaBlend` 抗锯齿渲染
pub(crate) fn decode_png_to_tray_icon(png_bytes: &[u8]) -> Option<Arc<TrayIconBitmap>> {
    let img = image::load_from_memory_with_format(png_bytes, ImageFormat::Png).ok()?;
    let rgba_src = img.to_rgba8();
    let rgba = if rgba_src.width() > 32 || rgba_src.height() > 32 {
        resize_rgba(&rgba_src, 32, 32, FilterType::Triangle)
    } else {
        rgba_src
    };
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let raw = rgba.as_raw();
    let mut premul_bgra = Vec::with_capacity(raw.len());
    for px in raw.chunks_exact(4) {
        let a = px[3] as u32;
        let b = ((px[2] as u32 * a) + 127) / 255;
        let g = ((px[1] as u32 * a) + 127) / 255;
        let r = ((px[0] as u32 * a) + 127) / 255;
        premul_bgra.push(b as u8);
        premul_bgra.push(g as u8);
        premul_bgra.push(r as u8);
        premul_bgra.push(px[3]);
    }
    Some(Arc::new(TrayIconBitmap {
        width: w,
        height: h,
        premul_bgra,
    }))
}

/// 为无本地图标的应用提取 1 位首字符作为极简圆角占位徽标
pub(crate) fn placeholder_icon_label(app_name: &str) -> String {
    app_name
        .trim()
        .chars()
        .find(|c| !c.is_whitespace())
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "A".into())
}

/// 平台无关的托盘菜单项模型（解耦业务树与深色自绘弹窗）
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TrayMenuItem {
    Action {
        id: u32,
        label: String,
        icon: Option<TrayMenuIcon>,
        starred: bool,
        enabled: bool,
        is_default: bool,
        danger: bool,
    },
    Separator,
    /// 可滚轮滚动的应用列表区块（超出 `max_visible` 行时自动限定高度并支持滚轮滚动）
    ScrollGroup {
        items: Vec<TrayMenuItem>,
        max_visible: usize,
    },
    SubMenu {
        label: String,
        status_label: String,
        status_state: VmRunState,
        items: Vec<TrayMenuItem>,
    },
}

/// 规范化托盘菜单文案（剔除控制字符并按视觉列宽截断，避免单个长标题撑宽整个菜单）
pub(crate) fn format_tray_menu_label(raw: &str, max_cols: usize) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|&c| c != '\0' && c != '\r' && c != '\n')
        .collect();
    let trimmed = cleaned.trim();
    let char_col = |c: char| -> usize {
        if c.is_ascii() {
            1
        } else {
            2
        }
    };
    let total_cols: usize = trimmed.chars().map(char_col).sum();
    if total_cols <= max_cols {
        return trimmed.to_string();
    }
    let limit = max_cols.saturating_sub(1);
    let mut out = String::new();
    let mut cols = 0usize;
    for c in trimmed.chars() {
        let w = char_col(c);
        if cols + w > limit {
            break;
        }
        out.push(c);
        cols += w;
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out.push('…');
    out
}

/// 纯函数：计算滚轮滚动后的垂直像素偏移（正 `wheel_delta` 向上滚、负值向下滚）
fn apply_wheel_scroll(
    current_offset: i32,
    wheel_delta: i32,
    row_h: i32,
    max_scroll: i32,
) -> i32 {
    if max_scroll <= 0 || row_h <= 0 || wheel_delta == 0 {
        return 0;
    }
    let notches = (wheel_delta as f32 / WHEEL_DELTA as f32).clamp(-6.0, 6.0);
    let step = (notches * (row_h as f32) * 1.5).round() as i32;
    (current_offset - step).clamp(0, max_scroll)
}

/// 纯函数：将主托盘菜单锚定在鼠标附近并完整收敛在当前显示器工作区内
fn compute_root_popup_pos(cursor: PointW, w: i32, h: i32, work: RectW) -> PointW {
    let x = if cursor.x + w <= work.right {
        cursor.x.max(work.left)
    } else {
        (cursor.x - w).max(work.left).min((work.right - w).max(work.left))
    };
    let y = if cursor.y - h >= work.top {
        (cursor.y - h).min((work.bottom - h).max(work.top))
    } else if cursor.y + h <= work.bottom {
        cursor.y.max(work.top)
    } else {
        (work.bottom - h).max(work.top)
    };
    PointW { x, y }
}

/// 纯函数：计算子菜单位置（优先向有空间的一侧展开，紧贴父级对应行，绝不超出屏幕工作区）
fn compute_submenu_pos(
    parent_win: RectW,
    anchor_row_top_screen: i32,
    sub_w: i32,
    sub_h: i32,
    work: RectW,
    gap: i32,
) -> PointW {
    let right_x = parent_win.right + gap;
    let left_x = parent_win.left - sub_w - gap;
    let x = if right_x + sub_w <= work.right {
        right_x
    } else if left_x >= work.left {
        left_x
    } else {
        (work.right - sub_w).max(work.left)
    };
    let max_y = (work.bottom - sub_h).max(work.top);
    let y = anchor_row_top_screen.clamp(work.top, max_y);
    PointW { x, y }
}

struct DarkThemeGdi {
    scale: f32,
    font_regular: *mut c_void,
    font_bold: *mut c_void,
    font_badge: *mut c_void,
    bg_brush: *mut c_void,
    border_brush: *mut c_void,
    border_pen: *mut c_void,
    hover_brush: *mut c_void,
    hover_pen: *mut c_void,
    danger_hover_brush: *mut c_void,
    danger_hover_pen: *mut c_void,
    placeholder_brush: *mut c_void,
    placeholder_pen: *mut c_void,
    sep_brush: *mut c_void,
    scroll_thumb_brush: *mut c_void,
    scroll_thumb_pen: *mut c_void,
    dot_green_brush: *mut c_void,
    dot_green_pen: *mut c_void,
    dot_amber_brush: *mut c_void,
    dot_amber_pen: *mut c_void,
    dot_red_brush: *mut c_void,
    dot_red_pen: *mut c_void,
    dot_gray_brush: *mut c_void,
    dot_gray_pen: *mut c_void,
}

/// 优先查询鼠标所在显示器的真实有效 DPI（适配混合缩放多屏，Win7 无 shcore.dll 时平滑回退主屏 DPI）
unsafe fn query_dpi_for_point(ref_hwnd: *mut c_void, pt: PointW) -> i32 {
    type GetDpiForMonitorFn =
        unsafe extern "system" fn(*mut c_void, u32, *mut u32, *mut u32) -> i32;
    static GET_DPI_FOR_MONITOR: std::sync::OnceLock<Option<GetDpiForMonitorFn>> =
        std::sync::OnceLock::new();
    let func = *GET_DPI_FOR_MONITOR.get_or_init(|| {
        let dll_w = win_api::to_wide_null(OsStr::new("shcore.dll"));
        let hmod = LoadLibraryW(dll_w.as_ptr());
        if hmod.is_null() {
            return None;
        }
        let proc = GetProcAddress(hmod, b"GetDpiForMonitor\0".as_ptr());
        if proc.is_null() {
            None
        } else {
            Some(std::mem::transmute::<*mut c_void, GetDpiForMonitorFn>(proc))
        }
    });

    if let Some(get_dpi) = func {
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        if !hmon.is_null() {
            let mut dpi_x: u32 = 0;
            let mut dpi_y: u32 = 0;
            if get_dpi(hmon, 0 /* MDT_EFFECTIVE_DPI */, &mut dpi_x, &mut dpi_y) == 0 && dpi_y > 0 {
                return dpi_y as i32;
            }
        }
    }

    let hdc = GetDC(ref_hwnd);
    if !hdc.is_null() {
        let d = GetDeviceCaps(hdc, LOGPIXELSY);
        let _ = ReleaseDC(ref_hwnd, hdc);
        if d > 0 {
            return d;
        }
    }
    96
}

fn select_tray_font_face() -> &'static str {
    if i18n::is_en() {
        return "Segoe UI";
    }
    // Win8+ 系统有 msyh.ttc（含 Microsoft YaHei UI）；繁体系统优先 Microsoft JhengHei；Win7 回退 Microsoft YaHei 避免点阵字
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    let fonts = std::path::Path::new(&windir).join("Fonts");
    if fonts.join("msyh.ttc").is_file() {
        "Microsoft YaHei UI"
    } else if fonts.join("msjh.ttc").is_file() || fonts.join("msjh.ttf").is_file() {
        "Microsoft JhengHei"
    } else {
        "Microsoft YaHei"
    }
}

impl DarkThemeGdi {
    unsafe fn new(ref_hwnd: *mut c_void, pt: PointW) -> Self {
        let dpi_y = query_dpi_for_point(ref_hwnd, pt);
        let scale = (dpi_y as f32 / 96.0).clamp(1.0, 2.5);
        let font_px = -(13.5 * scale).round() as i32;
        let badge_font_px = -(9.5 * scale).round() as i32;
        let face_name = select_tray_font_face();
        let face_w = win_api::to_wide_null(OsStr::new(face_name));
        let mk_font = |h: i32, weight: i32| {
            CreateFontW(
                h,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                DEFAULT_PITCH,
                face_w.as_ptr(),
            )
        };
        let hover_col = color32_ref(CmdPalette::SURFACE_HOVER);
        let danger_hover_col = color32_ref(CmdPalette::RED_SOFT);
        let border_col = color32_ref(CmdPalette::BORDER_STRONG);
        let placeholder_bg = win_api::rgb_to_colorref(42, 49, 78);
        let placeholder_bd = color32_ref(CmdPalette::ACCENT);
        let thumb_col = color32_ref(CmdPalette::TEXT_3);
        let green_col = color32_ref(CmdPalette::GREEN);
        let amber_col = color32_ref(CmdPalette::AMBER);
        let red_col = color32_ref(CmdPalette::RED);
        let gray_col = color32_ref(CmdPalette::TEXT_3);

        Self {
            scale,
            font_regular: mk_font(font_px, FW_NORMAL),
            font_bold: mk_font(font_px, FW_SEMIBOLD),
            font_badge: mk_font(badge_font_px, FW_BOLD),
            bg_brush: CreateSolidBrush(color32_ref(CmdPalette::SURFACE)),
            border_brush: CreateSolidBrush(border_col),
            border_pen: CreatePen(PS_SOLID, 1, border_col),
            hover_brush: CreateSolidBrush(hover_col),
            hover_pen: CreatePen(PS_SOLID, 1, hover_col),
            danger_hover_brush: CreateSolidBrush(danger_hover_col),
            danger_hover_pen: CreatePen(PS_SOLID, 1, danger_hover_col),
            placeholder_brush: CreateSolidBrush(placeholder_bg),
            placeholder_pen: CreatePen(PS_SOLID, 1, placeholder_bd),
            sep_brush: CreateSolidBrush(color32_ref(CmdPalette::BORDER)),
            scroll_thumb_brush: CreateSolidBrush(thumb_col),
            scroll_thumb_pen: CreatePen(PS_SOLID, 1, thumb_col),
            dot_green_brush: CreateSolidBrush(green_col),
            dot_green_pen: CreatePen(PS_SOLID, 1, green_col),
            dot_amber_brush: CreateSolidBrush(amber_col),
            dot_amber_pen: CreatePen(PS_SOLID, 1, amber_col),
            dot_red_brush: CreateSolidBrush(red_col),
            dot_red_pen: CreatePen(PS_SOLID, 1, red_col),
            dot_gray_brush: CreateSolidBrush(gray_col),
            dot_gray_pen: CreatePen(PS_SOLID, 1, gray_col),
        }
    }

    fn px(&self, logical: f32) -> i32 {
        (logical * self.scale).round() as i32
    }
}

impl Drop for DarkThemeGdi {
    fn drop(&mut self) {
        let handles = [
            self.font_regular,
            self.font_bold,
            self.font_badge,
            self.bg_brush,
            self.border_brush,
            self.border_pen,
            self.hover_brush,
            self.hover_pen,
            self.danger_hover_brush,
            self.danger_hover_pen,
            self.placeholder_brush,
            self.placeholder_pen,
            self.sep_brush,
            self.scroll_thumb_brush,
            self.scroll_thumb_pen,
            self.dot_green_brush,
            self.dot_green_pen,
            self.dot_amber_brush,
            self.dot_amber_pen,
            self.dot_red_brush,
            self.dot_red_pen,
            self.dot_gray_brush,
            self.dot_gray_pen,
        ];
        unsafe {
            for h in handles {
                if !h.is_null() {
                    let _ = DeleteObject(h);
                }
            }
        }
    }
}

#[derive(Clone)]
enum FlatEntryKind {
    Separator,
    Action {
        id: u32,
        label: String,
        icon: Option<TrayMenuIcon>,
        starred: bool,
        enabled: bool,
        is_default: bool,
        danger: bool,
    },
    SubMenu {
        label: String,
        status_label: String,
        status_state: VmRunState,
        items: Vec<TrayMenuItem>,
    },
}

struct LayoutEntry {
    kind: FlatEntryKind,
    /// 若属于滚动区块，则为相对滚动区块内容顶部的 Y；否则为相对窗口顶部的 Y
    y_in_container: i32,
    height: i32,
    scroll_group_idx: Option<usize>,
}

struct ScrollGroupLayout {
    viewport: RectW,
    content_height: i32,
    scroll_offset: i32,
}

impl ScrollGroupLayout {
    fn max_scroll(&self) -> i32 {
        (self.content_height - self.viewport.height()).max(0)
    }

    fn is_scrollable(&self) -> bool {
        self.content_height > self.viewport.height()
    }
}

struct PopupPanelState {
    hwnd: *mut c_void,
    width: i32,
    height: i32,
    /// Windows 11 启用 DWMWCP_ROUNDSMALL 圆角裁切时自绘 1px 极细圆角边；低版本绘 1px 直角细边
    rounded_corners: bool,
    entries: Vec<LayoutEntry>,
    scroll_groups: Vec<ScrollGroupLayout>,
    hovered_idx: Option<usize>,
    tracking_mouse: bool,
}

impl PopupPanelState {
    fn entry_client_rect(&self, idx: usize) -> Option<RectW> {
        let entry = self.entries.get(idx)?;
        match entry.scroll_group_idx {
            None => Some(RectW {
                left: 0,
                top: entry.y_in_container,
                right: self.width,
                bottom: entry.y_in_container + entry.height,
            }),
            Some(gi) => {
                let sg = self.scroll_groups.get(gi)?;
                let top = sg.viewport.top + entry.y_in_container - sg.scroll_offset;
                let bottom = top + entry.height;
                if bottom <= sg.viewport.top || top >= sg.viewport.bottom {
                    None
                } else {
                    Some(RectW {
                        left: sg.viewport.left,
                        top,
                        right: sg.viewport.right,
                        bottom,
                    })
                }
            }
        }
    }

    fn hit_test(&self, x: i32, y: i32) -> Option<usize> {
        if x < 0 || x >= self.width || y < 0 || y >= self.height {
            return None;
        }
        for (i, entry) in self.entries.iter().enumerate() {
            if matches!(entry.kind, FlatEntryKind::Separator) {
                continue;
            }
            if let Some(gi) = entry.scroll_group_idx {
                let sg = &self.scroll_groups[gi];
                if !sg.viewport.contains(x, y) {
                    continue;
                }
                let top = sg.viewport.top + entry.y_in_container - sg.scroll_offset;
                if y >= top && y < top + entry.height {
                    return Some(i);
                }
            } else if y >= entry.y_in_container && y < entry.y_in_container + entry.height {
                return Some(i);
            }
        }
        None
    }

    fn scroll_at(&mut self, x: i32, y: i32, wheel_delta: i32, row_h: i32) -> bool {
        // 优先滚动鼠标正下方的滚动区块；若窗口仅有一个可滚区块，则悬停窗口任意处也可顺手滚轮
        let target_idx = self
            .scroll_groups
            .iter()
            .position(|g| g.is_scrollable() && g.viewport.contains(x, y))
            .or_else(|| {
                let mut it = self.scroll_groups.iter().enumerate().filter(|(_, g)| g.is_scrollable());
                let first = it.next().map(|(i, _)| i);
                if it.next().is_none() {
                    first
                } else {
                    None
                }
            });
        let Some(gi) = target_idx else {
            return false;
        };
        let sg = &mut self.scroll_groups[gi];
        let next = apply_wheel_scroll(sg.scroll_offset, wheel_delta, row_h, sg.max_scroll());
        if next != sg.scroll_offset {
            sg.scroll_offset = next;
            self.hovered_idx = self.hit_test(x, y);
            true
        } else {
            false
        }
    }

    fn is_selectable(&self, idx: usize) -> bool {
        match self.entries.get(idx).map(|e| &e.kind) {
            Some(FlatEntryKind::Action { enabled, .. }) => *enabled,
            Some(FlatEntryKind::SubMenu { .. }) => true,
            _ => false,
        }
    }

    fn move_selection(&mut self, delta: i32) {
        if self.entries.is_empty() {
            return;
        }
        let len = self.entries.len() as i32;
        let start = match self.hovered_idx {
            Some(i) => i as i32,
            None => if delta > 0 { -1 } else { len },
        };
        for step in 1..=len {
            let cand = ((start + delta * step).rem_euclid(len)) as usize;
            if self.is_selectable(cand) {
                self.hovered_idx = Some(cand);
                if let Some(gi) = self.entries[cand].scroll_group_idx {
                    let entry_top = self.entries[cand].y_in_container;
                    let entry_bot = entry_top + self.entries[cand].height;
                    let sg = &mut self.scroll_groups[gi];
                    if entry_top < sg.scroll_offset {
                        sg.scroll_offset = entry_top;
                    } else if entry_bot > sg.scroll_offset + sg.viewport.height() {
                        sg.scroll_offset =
                            (entry_bot - sg.viewport.height()).clamp(0, sg.max_scroll());
                    }
                }
                return;
            }
        }
    }
}

struct PopupSession {
    theme: DarkThemeGdi,
    work_area: RectW,
    root: Option<PopupPanelState>,
    sub: Option<PopupPanelState>,
    sub_owner_row: Option<usize>,
    chosen_id: u32,
    running: bool,
}

impl PopupSession {
    fn panel_for_hwnd_mut(&mut self, hwnd: *mut c_void) -> Option<(&mut PopupPanelState, bool)> {
        if let Some(ref mut r) = self.root {
            if r.hwnd == hwnd {
                return Some((r, false));
            }
        }
        if let Some(ref mut s) = self.sub {
            if s.hwnd == hwnd {
                return Some((s, true));
            }
        }
        None
    }

    fn is_own_window(&self, hwnd: *mut c_void) -> bool {
        if hwnd.is_null() {
            return false;
        }
        self.root.as_ref().map(|r| r.hwnd == hwnd).unwrap_or(false)
            || self.sub.as_ref().map(|s| s.hwnd == hwnd).unwrap_or(false)
    }

    fn take_submenu_hwnd(&mut self) -> Option<*mut c_void> {
        self.sub_owner_row = None;
        self.sub.take().map(|s| s.hwnd)
    }
}

/// 在不持有 `RefCell<PopupSession>` 借用的前提下销毁子菜单窗口，避免 Win32 同步消息重入引发借用冲突/UB
unsafe fn close_submenu_cell(cell: &RefCell<PopupSession>) {
    let old_hwnd = match cell.try_borrow_mut() {
        Ok(mut session) => session.take_submenu_hwnd(),
        Err(_) => None,
    };
    if let Some(hwnd) = old_hwnd {
        set_window_user_data(hwnd, 0);
        let _ = DestroyWindow(hwnd);
    }
}

/// 在释放 `PopupSession` 可变借用后创建并显示子菜单窗口，杜绝 `CreateWindowExW`/`ShowWindow` 同步重入触发 Rust 别名 UB
unsafe fn open_submenu_for_row_cell(
    cell: &RefCell<PopupSession>,
    session_ptr: isize,
    row_idx: usize,
) {
    let already_open = cell
        .try_borrow()
        .map(|s| s.sub_owner_row == Some(row_idx) && s.sub.is_some())
        .unwrap_or(true);
    if already_open {
        return;
    }
    close_submenu_cell(cell);

    let prepared = match cell.try_borrow() {
        Ok(session) => {
            let Some(r) = session.root.as_ref() else {
                return;
            };
            let Some(FlatEntryKind::SubMenu { items, .. }) =
                r.entries.get(row_idx).map(|e| &e.kind)
            else {
                return;
            };
            let Some(local_rc) = r.entry_client_rect(row_idx) else {
                return;
            };
            let mut wr = RectW::default();
            let _ = GetWindowRect(r.hwnd, &mut wr);
            let anchor_y_screen = wr.top + local_rc.top;
            let Some(sub_state) =
                build_popup_panel(&session.theme, r.hwnd, items, session.work_area.height())
            else {
                return;
            };
            let gap = session.theme.px(2.0);
            let pos = compute_submenu_pos(
                wr,
                anchor_y_screen - session.theme.px(PAD_Y_LOGICAL),
                sub_state.width,
                sub_state.height,
                session.work_area,
                gap,
            );
            Some((r.hwnd, pos, sub_state))
        }
        Err(_) => return,
    };
    let Some((root_hwnd, pos, mut sub_state)) = prepared else {
        return;
    };

    let h_inst = GetModuleHandleW(ptr::null());
    let cls_w = win_api::to_wide_null(OsStr::new(POPUP_CLASS_NAME));
    let hwnd = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        cls_w.as_ptr(),
        ptr::null(),
        WS_POPUP,
        pos.x,
        pos.y,
        sub_state.width,
        sub_state.height,
        root_hwnd,
        ptr::null_mut(),
        h_inst,
        ptr::null_mut(),
    );
    if hwnd.is_null() {
        return;
    }
    sub_state.rounded_corners = apply_dwm_popup_frame(hwnd);
    sub_state.hwnd = hwnd;
    // 先 ShowWindow（此时 user_data 尚为 0，且当前无任何 PopupSession 活跃借用）
    let _ = ShowWindow(hwnd, SW_SHOWNA);
    if let Ok(mut session) = cell.try_borrow_mut() {
        session.sub = Some(sub_state);
        session.sub_owner_row = Some(row_idx);
    } else {
        let _ = DestroyWindow(hwnd);
        return;
    }
    set_window_user_data(hwnd, session_ptr);
    let _ = InvalidateRect(hwnd, ptr::null(), 0);
}

/// 为弹出窗口启用 Win11 原生柔和圆角并关闭系统粗描边，统一改由自绘 1px 极细暗色边区分背景
unsafe fn apply_dwm_popup_frame(hwnd: *mut c_void) -> bool {
    let corner = DWMWCP_ROUNDSMALL;
    let hr = dwm_set_attr(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corner);
    let no_border = DWMWA_COLOR_NONE;
    let _ = dwm_set_attr(hwnd, DWMWA_BORDER_COLOR, &no_border);
    hr == 0
}

unsafe fn measure_wide_text_width(hdc: *mut c_void, font: *mut c_void, text: &str) -> i32 {
    if text.is_empty() || hdc.is_null() {
        return 0;
    }
    let old = if !font.is_null() {
        SelectObject(hdc, font)
    } else {
        ptr::null_mut()
    };
    let wide: Vec<u16> = text.encode_utf16().collect();
    let mut sz = SizeW::default();
    let _ = GetTextExtentPoint32W(hdc, wide.as_ptr(), wide.len() as i32, &mut sz);
    if !old.is_null() {
        SelectObject(hdc, old);
    }
    sz.cx.max(0)
}

unsafe fn draw_wide_text(hdc: *mut c_void, text: &str, rect: &mut RectW, flags: u32) {
    if text.is_empty() || rect.right <= rect.left {
        return;
    }
    let wide: Vec<u16> = text.encode_utf16().collect();
    let _ = DrawTextW(hdc, wide.as_ptr(), wide.len() as i32, rect, flags);
}

fn convert_flat_kind(item: &TrayMenuItem) -> Option<FlatEntryKind> {
    match item {
        TrayMenuItem::Separator => Some(FlatEntryKind::Separator),
        TrayMenuItem::Action {
            id,
            label,
            icon,
            starred,
            enabled,
            is_default,
            danger,
        } => Some(FlatEntryKind::Action {
            id: *id,
            label: format_tray_menu_label(
                label,
                if icon.is_some() {
                    if *starred { 24 } else { 26 }
                } else {
                    28
                },
            ),
            icon: icon.clone(),
            starred: *starred,
            enabled: *enabled,
            is_default: *is_default,
            danger: *danger,
        }),
        TrayMenuItem::SubMenu {
            label,
            status_label,
            status_state,
            items,
        } => Some(FlatEntryKind::SubMenu {
            label: format_tray_menu_label(label, 18),
            status_label: status_label.clone(),
            status_state: *status_state,
            items: items.clone(),
        }),
        TrayMenuItem::ScrollGroup { .. } => None,
    }
}

unsafe fn measure_entry_width(
    hdc: *mut c_void,
    theme: &DarkThemeGdi,
    kind: &FlatEntryKind,
    has_scrollbar: bool,
) -> i32 {
    let sb_pad = if has_scrollbar { theme.px(10.0) } else { 0 };
    match kind {
        FlatEntryKind::Separator => 0,
        FlatEntryKind::Action {
            label,
            icon,
            starred,
            is_default,
            ..
        } => {
            let font = if *is_default {
                theme.font_bold
            } else {
                theme.font_regular
            };
            let tw = measure_wide_text_width(hdc, font, label);
            let icon_extra = if icon.is_some() { theme.px(24.0) } else { 0 };
            let star_extra = if *starred { theme.px(16.0) } else { 0 };
            tw + theme.px(28.0) + icon_extra + star_extra + sb_pad
        }
        FlatEntryKind::SubMenu {
            label,
            status_label,
            ..
        } => {
            let tw = measure_wide_text_width(hdc, theme.font_regular, label);
            let sw = measure_wide_text_width(hdc, theme.font_regular, status_label);
            tw + sw + theme.px(66.0) + sb_pad
        }
    }
}

unsafe fn build_popup_panel(
    theme: &DarkThemeGdi,
    ref_hwnd: *mut c_void,
    items: &[TrayMenuItem],
    max_panel_height: i32,
) -> Option<PopupPanelState> {
    let hdc = GetDC(ref_hwnd);
    let pad_y = theme.px(PAD_Y_LOGICAL);
    let row_h = theme.px(ITEM_LOGICAL_H);
    let sep_h = theme.px(SEP_LOGICAL_H);
    let min_w = theme.px(MIN_POPUP_LOGICAL_W);
    let max_w = theme.px(MAX_POPUP_LOGICAL_W);

    let mut entries = Vec::new();
    let mut scroll_groups = Vec::new();
    let mut y = pad_y;
    let mut needed_w = min_w;

    for item in items {
        match item {
            TrayMenuItem::ScrollGroup {
                items: group_items,
                max_visible,
            } => {
                if group_items.is_empty() {
                    continue;
                }
                let gi = scroll_groups.len();
                let scrollable = group_items.len() > *max_visible;
                let mut local_y = 0i32;
                for sub_it in group_items {
                    if let Some(kind) = convert_flat_kind(sub_it) {
                        let h = if matches!(kind, FlatEntryKind::Separator) {
                            sep_h
                        } else {
                            row_h
                        };
                        needed_w = needed_w.max(measure_entry_width(hdc, theme, &kind, scrollable));
                        entries.push(LayoutEntry {
                            kind,
                            y_in_container: local_y,
                            height: h,
                            scroll_group_idx: Some(gi),
                        });
                        local_y += h;
                    }
                }
                let visible_h = if scrollable {
                    (*max_visible as i32) * row_h
                } else {
                    local_y
                };
                scroll_groups.push(ScrollGroupLayout {
                    viewport: RectW {
                        left: 0,
                        top: y,
                        right: 0, // 确定最终窗口宽度后回填
                        bottom: y + visible_h,
                    },
                    content_height: local_y,
                    scroll_offset: 0,
                });
                y += visible_h;
            }
            other => {
                if let Some(kind) = convert_flat_kind(other) {
                    let h = if matches!(kind, FlatEntryKind::Separator) {
                        sep_h
                    } else {
                        row_h
                    };
                    needed_w = needed_w.max(measure_entry_width(hdc, theme, &kind, false));
                    entries.push(LayoutEntry {
                        kind,
                        y_in_container: y,
                        height: h,
                        scroll_group_idx: None,
                    });
                    y += h;
                }
            }
        }
    }

    if !hdc.is_null() {
        let _ = ReleaseDC(ref_hwnd, hdc);
    }

    let width = needed_w.clamp(min_w, max_w);
    let mut height = y + pad_y;
    let max_allowed_h = (max_panel_height - 16).max(row_h * 4);
    if height > max_allowed_h && !scroll_groups.is_empty() {
        let mut excess = height - max_allowed_h;
        let min_group_h = (row_h * 2).max(1);
        let mut shrunk_by: Vec<i32> = vec![0; scroll_groups.len()];
        for (gi, sg) in scroll_groups.iter_mut().enumerate() {
            if excess <= 0 {
                break;
            }
            let cur_h = sg.viewport.height();
            let can_shrink = (cur_h - min_group_h).max(0);
            let cut = excess.min(can_shrink);
            if cut > 0 {
                sg.viewport.bottom -= cut;
                shrunk_by[gi] = cut;
                excess -= cut;
            }
        }
        // 将每个被压低的滚动组之后的所有固定项与后续滚动组同步上移
        let mut cumulative_shift = 0i32;
        let mut group_old_bottoms: Vec<i32> = Vec::with_capacity(scroll_groups.len());
        for (gi, sg) in scroll_groups.iter_mut().enumerate() {
            let old_bottom = sg.viewport.bottom + shrunk_by[gi];
            group_old_bottoms.push(old_bottom);
            if cumulative_shift > 0 {
                sg.viewport.top -= cumulative_shift;
                sg.viewport.bottom -= cumulative_shift;
            }
            cumulative_shift += shrunk_by[gi];
        }
        if cumulative_shift > 0 {
            for e in &mut entries {
                if e.scroll_group_idx.is_none() {
                    let mut shift = 0i32;
                    for (gi, &old_b) in group_old_bottoms.iter().enumerate() {
                        if e.y_in_container >= old_b {
                            shift += shrunk_by[gi];
                        }
                    }
                    e.y_in_container -= shift;
                }
            }
            height -= cumulative_shift;
        }
    }
    for sg in &mut scroll_groups {
        sg.viewport.right = width;
    }

    Some(PopupPanelState {
        hwnd: ptr::null_mut(),
        width,
        height,
        rounded_corners: false,
        entries,
        scroll_groups,
        hovered_idx: None,
        tracking_mouse: false,
    })
}

unsafe fn paint_menu_icon(
    hdc: *mut c_void,
    theme: &DarkThemeGdi,
    icon: &TrayMenuIcon,
    left: i32,
    top: i32,
    size: i32,
) {
    match icon {
        TrayMenuIcon::Bitmap(bmp) => {
            let Some(expected_bytes) = (bmp.width as usize)
                .checked_mul(bmp.height as usize)
                .and_then(|px| px.checked_mul(4))
            else {
                return;
            };
            if expected_bytes == 0 || bmp.premul_bgra.len() < expected_bytes {
                return;
            }
            let bmi = BitmapInfo {
                header: BitmapInfoHeader {
                    bi_size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                    bi_width: bmp.width as i32,
                    bi_height: -(bmp.height as i32), // top-down DIB
                    bi_planes: 1,
                    bi_bit_count: 32,
                    bi_compression: BI_RGB,
                    bi_size_image: 0,
                    bi_x_pels_per_meter: 0,
                    bi_y_pels_per_meter: 0,
                    bi_clr_used: 0,
                    bi_clr_important: 0,
                },
                colors: [0],
            };
            let mut bits_ptr: *mut c_void = ptr::null_mut();
            let dib = CreateDIBSection(
                hdc,
                &bmi,
                DIB_RGB_COLORS,
                &mut bits_ptr,
                ptr::null_mut(),
                0,
            );
            if dib.is_null() || bits_ptr.is_null() {
                if !dib.is_null() {
                    let _ = DeleteObject(dib);
                }
                return;
            }
            ptr::copy_nonoverlapping(
                bmp.premul_bgra.as_ptr(),
                bits_ptr as *mut u8,
                expected_bytes,
            );
            let src_dc = CreateCompatibleDC(hdc);
            if !src_dc.is_null() {
                let old_bmp = SelectObject(src_dc, dib);
                let bf = BlendFunction {
                    blend_op: AC_SRC_OVER,
                    blend_flags: 0,
                    source_constant_alpha: 255,
                    alpha_format: AC_SRC_ALPHA,
                };
                let _ = AlphaBlend(
                    hdc,
                    left,
                    top,
                    size,
                    size,
                    src_dc,
                    0,
                    0,
                    bmp.width as i32,
                    bmp.height as i32,
                    bf,
                );
                SelectObject(src_dc, old_bmp);
                let _ = DeleteDC(src_dc);
            }
            let _ = DeleteObject(dib);
        }
        TrayMenuIcon::Placeholder(ch) => {
            let old_br = SelectObject(hdc, theme.placeholder_brush);
            let old_pen = SelectObject(hdc, theme.placeholder_pen);
            let rad = theme.px(4.0).max(3);
            let _ = RoundRect(hdc, left, top, left + size, top + size, rad, rad);
            SelectObject(hdc, old_br);
            SelectObject(hdc, old_pen);

            let old_f = SelectObject(hdc, theme.font_badge);
            let _ = SetTextColor(hdc, color32_ref(CmdPalette::TEXT_1));
            let mut badge_rc = RectW {
                left,
                top,
                right: left + size,
                bottom: top + size,
            };
            draw_wide_text(
                hdc,
                ch,
                &mut badge_rc,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            SelectObject(hdc, old_f);
        }
    }
}

unsafe fn paint_entry(
    hdc: *mut c_void,
    theme: &DarkThemeGdi,
    kind: &FlatEntryKind,
    rc: RectW,
    selected: bool,
    reserve_scrollbar_px: i32,
) {
    let right_edge = rc.right - reserve_scrollbar_px;
    match kind {
        FlatEntryKind::Separator => {
            let cy = (rc.top + rc.bottom) / 2;
            let sep_rc = RectW {
                left: rc.left + theme.px(10.0),
                top: cy,
                right: right_edge - theme.px(10.0),
                bottom: cy + theme.px(1.0).max(1),
            };
            let _ = FillRect(hdc, &sep_rc, theme.sep_brush);
        }
        FlatEntryKind::Action {
            label,
            icon,
            starred,
            enabled,
            is_default,
            danger,
            ..
        } => {
            let active_hover = selected && *enabled;
            if active_hover {
                let (h_br, h_pen) = if *danger {
                    (theme.danger_hover_brush, theme.danger_hover_pen)
                } else {
                    (theme.hover_brush, theme.hover_pen)
                };
                let old_br = SelectObject(hdc, h_br);
                let old_pen = SelectObject(hdc, h_pen);
                let rad = theme.px(6.0);
                let _ = RoundRect(
                    hdc,
                    rc.left + theme.px(5.0),
                    rc.top + theme.px(2.0),
                    right_edge - theme.px(5.0),
                    rc.bottom - theme.px(2.0),
                    rad,
                    rad,
                );
                SelectObject(hdc, old_br);
                SelectObject(hdc, old_pen);
            }

            let _ = SetBkMode(hdc, TRANSPARENT);
            let font = if *is_default {
                theme.font_bold
            } else {
                theme.font_regular
            };

            let mut text_left = rc.left + theme.px(12.0);
            let mut text_right = right_edge - theme.px(12.0);
            if let Some(ic) = icon {
                let icon_sz = theme.px(MENU_ICON_LOGICAL_SIZE).max(16);
                let icon_left = rc.left + theme.px(11.0);
                let icon_top = rc.top + (rc.height() - icon_sz) / 2;
                paint_menu_icon(hdc, theme, ic, icon_left, icon_top, icon_sz);
                text_left = icon_left + icon_sz + theme.px(8.0);
            }

            let old_font = SelectObject(hdc, font);

            if *starred {
                let star_w = theme.px(14.0);
                let _ = SetTextColor(
                    hdc,
                    color32_ref(if *enabled {
                        CmdPalette::AMBER
                    } else {
                        CmdPalette::TEXT_3
                    }),
                );
                let mut star_rc = RectW {
                    left: text_right - star_w,
                    top: rc.top,
                    right: text_right,
                    bottom: rc.bottom,
                };
                draw_wide_text(
                    hdc,
                    "★",
                    &mut star_rc,
                    DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
                text_right -= star_w + theme.px(4.0);
            }

            let fg = if !*enabled {
                color32_ref(CmdPalette::TEXT_3)
            } else if *danger {
                color32_ref(CmdPalette::RED)
            } else if active_hover {
                color32_ref(Color32::WHITE)
            } else {
                color32_ref(CmdPalette::TEXT_1)
            };
            let _ = SetTextColor(hdc, fg);
            let mut text_rc = RectW {
                left: text_left,
                top: rc.top,
                right: text_right.max(text_left),
                bottom: rc.bottom,
            };
            draw_wide_text(
                hdc,
                label,
                &mut text_rc,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            SelectObject(hdc, old_font);
        }
        FlatEntryKind::SubMenu {
            label,
            status_label,
            status_state,
            ..
        } => {
            if selected {
                let old_br = SelectObject(hdc, theme.hover_brush);
                let old_pen = SelectObject(hdc, theme.hover_pen);
                let rad = theme.px(6.0);
                let _ = RoundRect(
                    hdc,
                    rc.left + theme.px(5.0),
                    rc.top + theme.px(2.0),
                    right_edge - theme.px(5.0),
                    rc.bottom - theme.px(2.0),
                    rad,
                    rad,
                );
                SelectObject(hdc, old_br);
                SelectObject(hdc, old_pen);
            }

            let (dot_br, dot_pen, dot_col) = match status_state {
                VmRunState::Running => (
                    theme.dot_green_brush,
                    theme.dot_green_pen,
                    color32_ref(CmdPalette::GREEN),
                ),
                VmRunState::Suspended => (
                    theme.dot_amber_brush,
                    theme.dot_amber_pen,
                    color32_ref(CmdPalette::AMBER),
                ),
                VmRunState::Missing => (
                    theme.dot_red_brush,
                    theme.dot_red_pen,
                    color32_ref(CmdPalette::RED),
                ),
                VmRunState::Stopped => (
                    theme.dot_gray_brush,
                    theme.dot_gray_pen,
                    color32_ref(CmdPalette::TEXT_3),
                ),
            };
            let old_br = SelectObject(hdc, dot_br);
            let old_pen = SelectObject(hdc, dot_pen);
            let dot_r = theme.px(3.5).max(3);
            let dot_cx = rc.left + theme.px(15.0);
            let dot_cy = (rc.top + rc.bottom) / 2;
            let _ = Ellipse(
                hdc,
                dot_cx - dot_r,
                dot_cy - dot_r,
                dot_cx + dot_r,
                dot_cy + dot_r,
            );
            SelectObject(hdc, old_br);
            SelectObject(hdc, old_pen);

            let _ = SetBkMode(hdc, TRANSPARENT);
            let old_font = SelectObject(hdc, theme.font_regular);

            let chevron_w = theme.px(12.0);
            let right_pad = theme.px(9.0);
            let _ = SetTextColor(
                hdc,
                color32_ref(if selected {
                    CmdPalette::TEXT_1
                } else {
                    CmdPalette::TEXT_2
                }),
            );
            let mut chev_rc = RectW {
                left: right_edge - right_pad - chevron_w,
                top: rc.top,
                right: right_edge - right_pad,
                bottom: rc.bottom,
            };
            draw_wide_text(
                hdc,
                "›",
                &mut chev_rc,
                DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );

            let status_w =
                measure_wide_text_width(hdc, theme.font_regular, status_label) + theme.px(4.0);
            let status_right = chev_rc.left - theme.px(3.0);
            let status_left = (status_right - status_w).max(rc.left + theme.px(68.0));
            let _ = SetTextColor(hdc, dot_col);
            let mut st_rc = RectW {
                left: status_left,
                top: rc.top,
                right: status_right,
                bottom: rc.bottom,
            };
            draw_wide_text(
                hdc,
                status_label,
                &mut st_rc,
                DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );

            let _ = SetTextColor(
                hdc,
                color32_ref(if selected {
                    Color32::WHITE
                } else {
                    CmdPalette::TEXT_1
                }),
            );
            let mut name_rc = RectW {
                left: rc.left + theme.px(26.0),
                top: rc.top,
                right: (status_left - theme.px(8.0)).max(rc.left + theme.px(40.0)),
                bottom: rc.bottom,
            };
            draw_wide_text(
                hdc,
                label,
                &mut name_rc,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );

            SelectObject(hdc, old_font);
        }
    }
}

unsafe fn paint_popup_panel(
    hwnd: *mut c_void,
    theme: &DarkThemeGdi,
    panel: &PopupPanelState,
    active_sub_row: Option<usize>,
) {
    let mut ps: PaintStructW = std::mem::zeroed();
    let screen_dc = BeginPaint(hwnd, &mut ps);
    if screen_dc.is_null() {
        return;
    }

    let mut client = RectW::default();
    let _ = GetClientRect(hwnd, &mut client);
    let w = client.width().max(1);
    let h = client.height().max(1);

    // 双缓冲离屏绘制，悬停与滚轮滚动零闪烁（单边创建失败时严格清理已分配句柄，零 GDI 泄漏）
    let mut mem_dc = CreateCompatibleDC(screen_dc);
    let mut mem_bmp = ptr::null_mut();
    let mut old_bmp = ptr::null_mut();
    if !mem_dc.is_null() {
        mem_bmp = CreateCompatibleBitmap(screen_dc, w, h);
        if !mem_bmp.is_null() {
            old_bmp = SelectObject(mem_dc, mem_bmp);
        } else {
            let _ = DeleteDC(mem_dc);
            mem_dc = ptr::null_mut();
        }
    }
    let dc = if !mem_dc.is_null() { mem_dc } else { screen_dc };

    let _ = FillRect(dc, &client, theme.bg_brush);

    // 1. 绘制固定项
    for (i, entry) in panel.entries.iter().enumerate() {
        if entry.scroll_group_idx.is_some() {
            continue;
        }
        let rc = RectW {
            left: 0,
            top: entry.y_in_container,
            right: panel.width,
            bottom: entry.y_in_container + entry.height,
        };
        let selected = panel.hovered_idx == Some(i) || active_sub_row == Some(i);
        paint_entry(dc, theme, &entry.kind, rc, selected, 0);
    }

    // 2. 绘制可滚动应用列表区块（严格裁剪到视口并在超长时渲染 3px 极细滚动条）
    for (gi, sg) in panel.scroll_groups.iter().enumerate() {
        let saved = SaveDC(dc);
        let _ = IntersectClipRect(
            dc,
            sg.viewport.left,
            sg.viewport.top,
            sg.viewport.right,
            sg.viewport.bottom,
        );
        let scrollable = sg.is_scrollable();
        let sb_reserve = if scrollable { theme.px(7.0) } else { 0 };
        for (i, entry) in panel.entries.iter().enumerate() {
            if entry.scroll_group_idx != Some(gi) {
                continue;
            }
            let top = sg.viewport.top + entry.y_in_container - sg.scroll_offset;
            let bottom = top + entry.height;
            if bottom <= sg.viewport.top || top >= sg.viewport.bottom {
                continue;
            }
            let rc = RectW {
                left: sg.viewport.left,
                top,
                right: sg.viewport.right,
                bottom,
            };
            let selected = panel.hovered_idx == Some(i);
            paint_entry(dc, theme, &entry.kind, rc, selected, sb_reserve);
        }
        let _ = RestoreDC(dc, saved);

        if scrollable {
            let vp_h = sg.viewport.height().max(1);
            let pad = theme.px(3.0);
            let track_h = (vp_h - pad * 2).max(12);
            let thumb_h = ((vp_h as f32 / sg.content_height.max(1) as f32) * track_h as f32)
                .round()
                .clamp(theme.px(20.0) as f32, track_h as f32) as i32;
            let ratio = sg.scroll_offset as f32 / sg.max_scroll().max(1) as f32;
            let thumb_top =
                sg.viewport.top + pad + ((track_h - thumb_h) as f32 * ratio).round() as i32;
            let thumb_w = theme.px(3.0).max(2);
            let thumb_right = sg.viewport.right - theme.px(3.0);
            let old_br = SelectObject(dc, theme.scroll_thumb_brush);
            let old_pen = SelectObject(dc, theme.scroll_thumb_pen);
            let _ = RoundRect(
                dc,
                thumb_right - thumb_w,
                thumb_top,
                thumb_right,
                thumb_top + thumb_h,
                thumb_w,
                thumb_w,
            );
            SelectObject(dc, old_br);
            SelectObject(dc, old_pen);
        }
    }

    // 3. 统一绘制 1 物理像素极细深色边（柔和区分深色背景，绝不刺眼）
    if panel.rounded_corners {
        let null_br = GetStockObject(NULL_BRUSH);
        let old_br = SelectObject(dc, null_br);
        let old_pen = SelectObject(dc, theme.border_pen);
        let rad = theme.px(8.0);
        let _ = RoundRect(dc, 0, 0, w, h, rad, rad);
        SelectObject(dc, old_br);
        SelectObject(dc, old_pen);
    } else {
        let _ = FrameRect(dc, &client, theme.border_brush);
    }

    if dc == mem_dc {
        let _ = BitBlt(screen_dc, 0, 0, w, h, mem_dc, 0, 0, SRCCOPY);
        SelectObject(mem_dc, old_bmp);
        let _ = DeleteObject(mem_bmp);
        let _ = DeleteDC(mem_dc);
    }
    let _ = EndPaint(hwnd, &ps);
}

unsafe extern "system" fn popup_wnd_proc(
    hwnd: *mut c_void,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    let ptr_val = get_window_user_data(hwnd);
    if ptr_val == 0 {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let cell = &*(ptr_val as *const RefCell<PopupSession>);

    match msg {
        WM_ERASEBKGND => return 1,
        WM_MOUSEACTIVATE => {
            // 点击或悬停子菜单时不抢占父菜单焦点，防止触发误关
            if cell
                .try_borrow()
                .map(|s| s.sub.as_ref().map(|sub| sub.hwnd == hwnd).unwrap_or(false))
                .unwrap_or(false)
            {
                return MA_NOACTIVATE;
            }
        }
        WM_PAINT => {
            if let Ok(session) = cell.try_borrow() {
                let is_sub = session.sub.as_ref().map(|s| s.hwnd == hwnd).unwrap_or(false);
                if is_sub {
                    if let Some(ref panel) = session.sub {
                        paint_popup_panel(hwnd, &session.theme, panel, None);
                    }
                } else if let Some(ref panel) = session.root {
                    paint_popup_panel(hwnd, &session.theme, panel, session.sub_owner_row);
                }
            }
            return 0;
        }
        WM_MOUSEMOVE => {
            let x = (lparam as u32 & 0xFFFF) as i16 as i32;
            let y = ((lparam as u32 >> 16) & 0xFFFF) as i16 as i32;
            let mut need_track_mouse = false;
            let mut need_repaint_self = false;
            let mut open_sub_row: Option<usize> = None;
            let mut should_close_sub = false;
            let mut root_hwnd_to_repaint: Option<*mut c_void> = None;
            if let Ok(mut session) = cell.try_borrow_mut() {
                if let Some((panel, is_sub)) = session.panel_for_hwnd_mut(hwnd) {
                    if !panel.tracking_mouse {
                        panel.tracking_mouse = true;
                        need_track_mouse = true;
                    }
                    let hit = panel.hit_test(x, y);
                    if panel.hovered_idx != hit {
                        panel.hovered_idx = hit;
                        need_repaint_self = true;
                    }
                    if !is_sub {
                        match hit.and_then(|idx| panel.entries.get(idx).map(|e| (idx, &e.kind))) {
                            Some((idx, FlatEntryKind::SubMenu { .. })) => open_sub_row = Some(idx),
                            Some(_) => should_close_sub = true,
                            None => {}
                        }
                    }
                }
                if should_close_sub && session.sub.is_none() {
                    should_close_sub = false;
                }
                if open_sub_row.is_some() || should_close_sub {
                    root_hwnd_to_repaint = session.root.as_ref().map(|r| r.hwnd);
                }
            }
            if need_track_mouse {
                let mut tme = TrackMouseEventW {
                    cb_size: std::mem::size_of::<TrackMouseEventW>() as u32,
                    dw_flags: TME_LEAVE,
                    hwnd_track: hwnd,
                    dw_hover_time: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
            }
            if need_repaint_self {
                let _ = InvalidateRect(hwnd, ptr::null(), 0);
            }
            if let Some(row_idx) = open_sub_row {
                open_submenu_for_row_cell(cell, ptr_val, row_idx);
                if let Some(r_hwnd) = root_hwnd_to_repaint {
                    let _ = InvalidateRect(r_hwnd, ptr::null(), 0);
                }
            } else if should_close_sub {
                close_submenu_cell(cell);
                if let Some(r_hwnd) = root_hwnd_to_repaint {
                    let _ = InvalidateRect(r_hwnd, ptr::null(), 0);
                }
            }
            return 0;
        }
        WM_MOUSELEAVE => {
            let mut need_repaint = false;
            if let Ok(mut session) = cell.try_borrow_mut() {
                if let Some((panel, _)) = session.panel_for_hwnd_mut(hwnd) {
                    panel.tracking_mouse = false;
                    if panel.hovered_idx.is_some() {
                        panel.hovered_idx = None;
                        need_repaint = true;
                    }
                }
            }
            if need_repaint {
                let _ = InvalidateRect(hwnd, ptr::null(), 0);
            }
            return 0;
        }
        WM_LBUTTONUP | WM_RBUTTONUP => {
            let x = (lparam as u32 & 0xFFFF) as i16 as i32;
            let y = ((lparam as u32 >> 16) & 0xFFFF) as i16 as i32;
            if let Ok(mut session) = cell.try_borrow_mut() {
                let picked = session.panel_for_hwnd_mut(hwnd).and_then(|(panel, _)| {
                    let idx = panel.hit_test(x, y)?;
                    match panel.entries.get(idx).map(|e| &e.kind) {
                        Some(FlatEntryKind::Action { id, enabled: true, .. }) => Some(*id),
                        _ => None,
                    }
                });
                if let Some(id) = picked {
                    session.chosen_id = id;
                    session.running = false;
                }
            }
            return 0;
        }
        WM_ACTIVATE => {
            if (wparam & 0xFFFF) == WA_INACTIVE {
                let other = lparam as *mut c_void;
                if let Ok(mut session) = cell.try_borrow_mut() {
                    if !session.is_own_window(other) {
                        session.running = false;
                    }
                }
            }
            return 0;
        }
        WM_CANCELMODE => {
            if let Ok(mut session) = cell.try_borrow_mut() {
                session.running = false;
            }
            return 0;
        }
        WM_KEYDOWN => {
            enum KeyAction {
                None,
                CloseSub(Option<*mut c_void>),
                OpenSub(usize, Option<*mut c_void>),
                Repaint(*mut c_void),
            }
            let mut act = KeyAction::None;
            if let Ok(mut session) = cell.try_borrow_mut() {
                match wparam {
                    VK_ESCAPE => {
                        if session.sub.is_some() {
                            act = KeyAction::CloseSub(session.root.as_ref().map(|r| r.hwnd));
                        } else {
                            session.running = false;
                        }
                    }
                    VK_UP | VK_DOWN => {
                        let delta = if wparam == VK_UP { -1 } else { 1 };
                        if let Some(ref mut s) = session.sub {
                            s.move_selection(delta);
                            act = KeyAction::Repaint(s.hwnd);
                        } else if let Some(ref mut r) = session.root {
                            r.move_selection(delta);
                            act = KeyAction::Repaint(r.hwnd);
                        }
                    }
                    VK_RIGHT => {
                        if session.sub.is_none() {
                            if let Some(idx) = session.root.as_ref().and_then(|r| r.hovered_idx) {
                                act = KeyAction::OpenSub(idx, session.root.as_ref().map(|r| r.hwnd));
                            }
                        }
                    }
                    VK_LEFT => {
                        if session.sub.is_some() {
                            act = KeyAction::CloseSub(session.root.as_ref().map(|r| r.hwnd));
                        }
                    }
                    VK_RETURN => {
                        if let Some(ref s) = session.sub {
                            let picked = s.hovered_idx.and_then(|i| match s.entries.get(i).map(|e| &e.kind) {
                                Some(FlatEntryKind::Action { id, enabled: true, .. }) => Some(*id),
                                _ => None,
                            });
                            if let Some(id) = picked {
                                session.chosen_id = id;
                                session.running = false;
                            }
                        } else if let Some(ref r) = session.root {
                            if let Some(i) = r.hovered_idx {
                                match r.entries.get(i).map(|e| &e.kind) {
                                    Some(FlatEntryKind::Action { id, enabled: true, .. }) => {
                                        session.chosen_id = *id;
                                        session.running = false;
                                    }
                                    Some(FlatEntryKind::SubMenu { .. }) => {
                                        act = KeyAction::OpenSub(i, Some(r.hwnd));
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            match act {
                KeyAction::None => {}
                KeyAction::Repaint(target) => {
                    let _ = InvalidateRect(target, ptr::null(), 0);
                }
                KeyAction::CloseSub(root_hwnd) => {
                    close_submenu_cell(cell);
                    if let Some(r_hwnd) = root_hwnd {
                        let _ = InvalidateRect(r_hwnd, ptr::null(), 0);
                    }
                }
                KeyAction::OpenSub(idx, root_hwnd) => {
                    open_submenu_for_row_cell(cell, ptr_val, idx);
                    let sub_hwnd = cell.try_borrow_mut().ok().and_then(|mut s| {
                        let sub = s.sub.as_mut()?;
                        sub.move_selection(1);
                        Some(sub.hwnd)
                    });
                    if let Some(sh) = sub_hwnd {
                        let _ = InvalidateRect(sh, ptr::null(), 0);
                    }
                    if let Some(r_hwnd) = root_hwnd {
                        let _ = InvalidateRect(r_hwnd, ptr::null(), 0);
                    }
                }
            }
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe fn query_monitor_work_area(pt: PointW) -> RectW {
    let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    if !hmon.is_null() {
        let mut mi = MonitorInfoW {
            cb_size: std::mem::size_of::<MonitorInfoW>() as u32,
            rc_monitor: RectW::default(),
            rc_work: RectW::default(),
            dw_flags: 0,
        };
        if GetMonitorInfoW(hmon, &mut mi) != 0 {
            return mi.rc_work;
        }
    }
    RectW {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1040,
    }
}

/// 显示与主界面完全一致的深色曜石托盘菜单（极细深色描边 + 超长应用列表支持鼠标滚轮滚动），返回所选命令 ID（未选择返回 0）
pub(crate) unsafe fn show_dark_popup_menu(
    owner_hwnd: *mut c_void,
    items: &[TrayMenuItem],
) -> u32 {
    let h_inst = GetModuleHandleW(ptr::null());
    let cls_w = win_api::to_wide_null(OsStr::new(POPUP_CLASS_NAME));
    static REGISTER_POPUP_CLASS: Once = Once::new();
    REGISTER_POPUP_CLASS.call_once(|| {
        let arrow_cursor = LoadCursorW(ptr::null_mut(), IDC_ARROW_ID as *const u16);
        let wc = WndClassExW {
            cb_size: std::mem::size_of::<WndClassExW>() as u32,
            style: CS_DROPSHADOW,
            lpfn_wnd_proc: Some(popup_wnd_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: h_inst,
            h_icon: ptr::null_mut(),
            h_cursor: arrow_cursor,
            h_br_background: ptr::null_mut(),
            lpsz_menu_name: ptr::null(),
            lpsz_class_name: cls_w.as_ptr(),
            h_icon_sm: ptr::null_mut(),
        };
        let _ = RegisterClassExW(&wc);
    });

    let mut pt = PointW::default();
    let _ = GetCursorPos(&mut pt);
    let work_area = query_monitor_work_area(pt);
    let theme = DarkThemeGdi::new(owner_hwnd, pt);

    let Some(mut root_state) = build_popup_panel(&theme, owner_hwnd, items, work_area.height()) else {
        return 0;
    };
    let pos = compute_root_popup_pos(pt, root_state.width, root_state.height, work_area);
    let root_hwnd = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
        cls_w.as_ptr(),
        ptr::null(),
        WS_POPUP,
        pos.x,
        pos.y,
        root_state.width,
        root_state.height,
        owner_hwnd,
        ptr::null_mut(),
        h_inst,
        ptr::null_mut(),
    );
    if root_hwnd.is_null() {
        return 0;
    }
    root_state.rounded_corners = apply_dwm_popup_frame(root_hwnd);
    root_state.hwnd = root_hwnd;

    let session_cell = Box::new(RefCell::new(PopupSession {
        theme,
        work_area,
        root: Some(root_state),
        sub: None,
        sub_owner_row: None,
        chosen_id: 0,
        running: true,
    }));
    let session_ptr = (&*session_cell as *const RefCell<PopupSession>) as isize;
    set_window_user_data(root_hwnd, session_ptr);

    win_api::set_foreground_window_raw(root_hwnd);
    let _ = ShowWindow(root_hwnd, SW_SHOW);
    win_api::set_foreground_window_raw(root_hwnd);

    let mut msg: MsgW = std::mem::zeroed();
    while session_cell.borrow().running {
        let ret = GetMessageW(&mut msg, ptr::null_mut(), 0, 0);
        if ret <= 0 {
            if ret == 0 {
                PostQuitMessage(msg.wparam as i32);
            }
            break;
        }
        // 托盘收到退出、热替换接管或销毁指令时立即中止模态菜单循环，防止阻塞主程序关闭
        if msg.hwnd == owner_hwnd
            && matches!(
                msg.message,
                WM_TRAY_SHUTDOWN | WM_TRAY_FORCE_EXIT | WM_DESTROY
            )
        {
            session_cell.borrow_mut().running = false;
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
            break;
        }
        // 在消息循环层按鼠标真实所在窗口路由滚轮，无论系统是否开启“悬停非活动窗口滚动”都能顺畅滚轮翻页
        if msg.message == WM_MOUSEWHEEL {
            let wheel_delta = ((msg.wparam >> 16) & 0xFFFF) as i16 as i32;
            let mut cur = PointW::default();
            let _ = GetCursorPos(&mut cur);
            let repaint_hwnd = {
                let mut session = session_cell.borrow_mut();
                let row_h = session.theme.px(ITEM_LOGICAL_H);
                let mut target: Option<*mut c_void> = None;
                let mut handled = false;
                if let Some(ref mut s) = session.sub {
                    let mut wr = RectW::default();
                    let _ = GetWindowRect(s.hwnd, &mut wr);
                    if wr.contains(cur.x, cur.y) {
                        if s.scroll_at(cur.x - wr.left, cur.y - wr.top, wheel_delta, row_h) {
                            target = Some(s.hwnd);
                        }
                        handled = true;
                    }
                }
                if !handled {
                    if let Some(ref mut r) = session.root {
                        let mut wr = RectW::default();
                        let _ = GetWindowRect(r.hwnd, &mut wr);
                        if wr.contains(cur.x, cur.y)
                            && r.scroll_at(cur.x - wr.left, cur.y - wr.top, wheel_delta, row_h)
                        {
                            target = Some(r.hwnd);
                        }
                    }
                }
                target
            };
            if let Some(th) = repaint_hwnd {
                let _ = InvalidateRect(th, ptr::null(), 0);
            }
            continue;
        }
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }

    close_submenu_cell(&session_cell);
    let root_to_destroy = session_cell.borrow_mut().root.take().map(|r| r.hwnd);
    if let Some(r_hwnd) = root_to_destroy {
        set_window_user_data(r_hwnd, 0);
        let _ = DestroyWindow(r_hwnd);
    }
    let chosen = session_cell.borrow().chosen_id;
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_win32_dark_popup_struct_abi_sizes() {
        #[cfg(target_pointer_width = "64")]
        {
            assert_eq!(std::mem::size_of::<RectW>(), 16);
            assert_eq!(std::mem::size_of::<MonitorInfoW>(), 40);
            assert_eq!(std::mem::size_of::<TrackMouseEventW>(), 24);
            assert_eq!(std::mem::size_of::<PaintStructW>(), 72);
            assert_eq!(std::mem::size_of::<BitmapInfoHeader>(), 40);
            assert_eq!(std::mem::size_of::<BitmapInfo>(), 44);
            assert_eq!(std::mem::size_of::<BlendFunction>(), 4);
        }
        assert_eq!(placeholder_icon_label("  qq "), "Q");
        assert_eq!(placeholder_icon_label("记事本"), "记");
        assert_eq!(placeholder_icon_label(""), "A");

        // 校验 PNG 解码为 32bpp 预乘 BGRA 与大尺寸自动缩放至 32×32
        let mut rgba = image::RgbaImage::new(48, 48);
        for p in rgba.pixels_mut() {
            *p = image::Rgba([200, 100, 50, 128]);
        }
        let mut png_buf = Vec::new();
        image::DynamicImage::ImageRgba8(rgba)
            .write_to(&mut std::io::Cursor::new(&mut png_buf), image::ImageFormat::Png)
            .expect("编码测试 PNG 失败");
        let bmp = decode_png_to_tray_icon(&png_buf).expect("解码托盘菜单图标应成功");
        assert_eq!((bmp.width, bmp.height), (32, 32));
        assert_eq!(bmp.premul_bgra.len(), 32 * 32 * 4);
        // 预乘 Alpha 检查：alpha = 128，B 通道约 50*128/255 ≈ 25，R 通道约 200*128/255 ≈ 100
        assert!((bmp.premul_bgra[0] as i32 - 25).abs() <= 2);
        assert!((bmp.premul_bgra[2] as i32 - 100).abs() <= 2);
        assert_eq!(bmp.premul_bgra[3], 128);
    }

    #[test]
    fn test_format_tray_menu_label_and_wheel_scroll() {
        assert_eq!(format_tray_menu_label("R&D Tool", 28), "R&D Tool");
        assert_eq!(format_tray_menu_label("  A\r\nB  ", 28), "AB");
        let long_zh = "超长应用名称".repeat(6);
        let short_zh = format_tray_menu_label(&long_zh, 16);
        assert!(short_zh.ends_with('…'));
        assert!(short_zh.chars().count() <= 9);

        let long_en = "Microsoft .NET 10.0.16 - Windows Server Hosting";
        let short_en = format_tray_menu_label(long_en, 28);
        assert!(short_en.ends_with('…'));
        assert!(short_en.chars().count() <= 28);

        // 向下滚动增加偏移并封顶在 max_scroll；向上滚动减至 0
        assert_eq!(apply_wheel_scroll(0, -120, 30, 120), 45);
        assert_eq!(apply_wheel_scroll(100, -120, 30, 120), 120);
        assert_eq!(apply_wheel_scroll(45, 120, 30, 120), 0);
        assert_eq!(apply_wheel_scroll(0, -120, 30, 0), 0);
    }

    #[test]
    fn test_popup_positioning_and_submenu_auto_flip() {
        let work = RectW {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        // 右下角任务栏点击：主菜单自动向上向左收进工作区
        let root_pos = compute_root_popup_pos(PointW { x: 1880, y: 1035 }, 220, 260, work);
        assert!(root_pos.x >= work.left && root_pos.x + 220 <= work.right);
        assert!(root_pos.y >= work.top && root_pos.y + 260 <= work.bottom);

        // 主菜单靠右侧时，子菜单自动向左展开
        let parent_rc = RectW {
            left: 1700,
            top: 780,
            right: 1920,
            bottom: 1040,
        };
        let sub_pos = compute_submenu_pos(parent_rc, 850, 220, 300, work, 4);
        assert_eq!(sub_pos.x, 1700 - 220 - 4);
        assert!(sub_pos.y + 300 <= work.bottom);
    }
}
