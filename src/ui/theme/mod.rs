mod helpers;
mod icons;
mod palette;
mod widgets;

pub use helpers::{hint_text, short_exe_name};
pub use icons::{
    draw_app_icon_or_placeholder, draw_app_placeholder_icon, draw_icon, draw_vm_badge_square,
    generate_window_icon, CmdIcon,
};
pub use palette::{
    health_level_style, state_colors, CmdPalette, BOTTOM_STATUS_BAR_HEIGHT,
    LOG_DRAWER_DEFAULT_HEIGHT,
};
pub use widgets::{
    apply_flat_menu_style, batch_action_bar, card_frame, cmd_checkbox, cmd_checkbox_with_label,
    cmd_dropdown, cmd_dropdown_ex, cmd_menu_item, cmd_switch, danger_btn, danger_btn_width,
    draw_galley_centered, draw_galley_left_centered, draw_hairline_divider, draw_shimmer_bar,
    favorite_star_btn, filter_pill, ghost_icon_btn, icon_badge_box, kbd_cap, meta_badge,
    multi_select_toggle_btn, primary_btn, render_full_desktop_menu_items, secondary_btn,
    secondary_btn_width, segmented_control, show_full_desktop_mode_popup, small_chip_toggle,
    status_pill, text_link_btn, text_link_btn_strong, underline_tab, view_mode_toggle,
    workspace_header, DropdownOption, FullDesktopChoice,
};

use crate::win_api::{map_readonly_static, StartupWindowCloak};
use egui::{Color32, FontData, FontDefinitions, FontFamily, Rounding, Shadow, Stroke, Vec2, Visuals};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::path::{Path, PathBuf};

/// 公共 PNG 字节解码为 `egui::TextureHandle`（供主程序图标缓存与独立启动器共用）
pub fn load_png_texture(
    ctx: &egui::Context,
    key: &str,
    bytes: &[u8],
) -> Option<egui::TextureHandle> {
    let rgba = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .ok()?
        .to_rgba8();
    let (w, h) = rgba.dimensions();
    let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], rgba.as_raw());
    Some(ctx.load_texture(key.to_string(), img, egui::TextureOptions::LINEAR))
}

/// 提取当前窗口的原生 Win32 HWND（供防闪白护盾与系统托盘显隐控制复用）
pub fn extract_win32_hwnd(cc: &eframe::CreationContext<'_>) -> Option<isize> {
    cc.window_handle().ok().and_then(|wh| match wh.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    })
}

/// 为 Command 窗口挂接 Windows 零闪白启动护盾（DWMWA_CLOAK + 曜石标题栏 + 深色背景画刷）
pub fn attach_command_window_cloak(cc: &eframe::CreationContext<'_>) -> StartupWindowCloak {
    let hwnd = extract_win32_hwnd(cc);
    StartupWindowCloak::attach(
        hwnd,
        (CmdPalette::CANVAS.r(), CmdPalette::CANVAS.g(), CmdPalette::CANVAS.b()),
        (CmdPalette::RAIL.r(), CmdPalette::RAIL.g(), CmdPalette::RAIL.b()),
        (CmdPalette::BORDER.r(), CmdPalette::BORDER.g(), CmdPalette::BORDER.b()),
        (CmdPalette::TEXT_1.r(), CmdPalette::TEXT_1.g(), CmdPalette::TEXT_1.b()),
    )
}

fn read_be_u16(buf: &[u8], off: usize) -> Option<u16> {
    let slice = buf.get(off..off + 2)?;
    Some(u16::from_be_bytes([slice[0], slice[1]]))
}

fn read_be_u32(buf: &[u8], off: usize) -> Option<u32> {
    let slice = buf.get(off..off + 4)?;
    Some(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

/// 严格校验 TrueType/OpenType/TTC 字体结构（含 `cmap`/`hhea`/`maxp`/`head` 必需表与 `unitsPerEm ∈ [16, 16384]`），
/// 防止精简/魔改系统中的损坏字体在 `epaint` 首帧解析时触发 `panic = "abort"`。
fn is_valid_sfnt_font_file(path: &Path) -> bool {
    use std::io::Read;
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    let Ok(file_len) = f.metadata().map(|m| m.len()) else {
        return false;
    };
    if file_len < 64 {
        return false;
    }
    let head_read_len = (file_len.min(64 * 1024)) as usize;
    let mut buf = vec![0u8; head_read_len];
    if f.read_exact(&mut buf).is_err() {
        return false;
    }
    let face_off = if &buf[..4] == b"ttcf" {
        let Some(num_fonts) = read_be_u32(&buf, 8) else {
            return false;
        };
        if num_fonts == 0 {
            return false;
        }
        let Some(off) = read_be_u32(&buf, 12) else {
            return false;
        };
        off as usize
    } else {
        0usize
    };
    validate_sfnt_face_with_file(&buf, face_off, file_len, &mut f)
}

fn validate_sfnt_face_with_file<R: std::io::Read + std::io::Seek>(
    head_buf: &[u8],
    face_off: usize,
    file_len: u64,
    reader: &mut R,
) -> bool {
    let Some(magic) = head_buf.get(face_off..face_off + 4) else {
        return false;
    };
    if !matches!(magic, [0x00, 0x01, 0x00, 0x00] | b"OTTO" | b"true") {
        return false;
    }
    let Some(num_tables) = read_be_u16(head_buf, face_off + 4) else {
        return false;
    };
    if num_tables == 0 || num_tables > 256 {
        return false;
    }
    let dir_start = face_off + 12;
    let dir_end = dir_start + (num_tables as usize) * 16;
    if dir_end > head_buf.len() {
        return false;
    }
    let mut has_cmap = false;
    let mut has_hhea = false;
    let mut has_maxp = false;
    let mut head_table: Option<(u64, u64)> = None;
    for i in 0..num_tables as usize {
        let rec = dir_start + i * 16;
        let tag = &head_buf[rec..rec + 4];
        let off = read_be_u32(head_buf, rec + 8).unwrap_or(0) as u64;
        let len = read_be_u32(head_buf, rec + 12).unwrap_or(0) as u64;
        if len == 0 || off.saturating_add(len) > file_len {
            continue;
        }
        match tag {
            b"cmap" => has_cmap = true,
            b"hhea" => has_hhea = true,
            b"maxp" => has_maxp = true,
            b"head" if len >= 54 => head_table = Some((off, len)),
            _ => {}
        }
    }
    if !(has_cmap && has_hhea && has_maxp) {
        return false;
    }
    let Some((head_off, _)) = head_table else {
        return false;
    };
    let units_per_em = if (head_off + 20) as usize <= head_buf.len() {
        read_be_u16(head_buf, head_off as usize + 18)
    } else {
        let mut raw = [0u8; 2];
        if reader.seek(std::io::SeekFrom::Start(head_off + 18)).is_ok()
            && reader.read_exact(&mut raw).is_ok()
        {
            Some(u16::from_be_bytes(raw))
        } else {
            None
        }
    };
    matches!(units_per_em, Some(16..=16384))
}

fn is_symbol_only_font_filename(file_name_lower: &str) -> bool {
    const SYMBOL_PREFIXES: &[&str] = &[
        "marlett",
        "wingding",
        "webdings",
        "symbol",
        "segmdl2",
        "holomdl2",
        "segoeicons",
        "seguiemj",
        "seguisym",
        "mtsorts",
        "bookshelf",
        "refspcl",
    ];
    SYMBOL_PREFIXES.iter().any(|p| file_name_lower.starts_with(p))
}

fn try_load_single_sys_font(path: &Path) -> Option<FontData> {
    if !is_valid_sfnt_font_file(path) {
        return None;
    }
    if let Some(mapped) = map_readonly_static(path) {
        return Some(FontData::from_static(mapped));
    }
    std::fs::read(path).ok().map(FontData::from_owned)
}

fn load_sys_font_zero_copy(fonts_dir: &Path, candidates: &[&str]) -> Option<FontData> {
    for fname in candidates {
        if let Some(fd) = try_load_single_sys_font(&fonts_dir.join(fname)) {
            return Some(fd);
        }
    }
    None
}

/// 精简版 Windows 若移除了全部常规首选字体，则扫描系统 Fonts 目录兜底任意有效文本字体（排除符号/图标字体）
fn load_any_fallback_sys_font(fonts_dir: &Path) -> Option<FontData> {
    let entries = std::fs::read_dir(fonts_dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        let lower_name = p
            .file_name()
            .and_then(|n| n.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if is_symbol_only_font_filename(&lower_name) {
            continue;
        }
        let ext_ok = lower_name.ends_with(".ttf")
            || lower_name.ends_with(".ttc")
            || lower_name.ends_with(".otf");
        if ext_ok {
            if let Some(fd) = try_load_single_sys_font(&p) {
                return Some(fd);
            }
        }
    }
    None
}

/// 应用 Command 曜石主题与系统中文字体（零私有堆内存文件映射，完整兼容简/繁中文、非 C 盘与精简系统回退）
pub fn apply_command_theme(ctx: &egui::Context) {
    ctx.set_theme(egui::ThemePreference::Dark);
    let mut fonts = FontDefinitions::empty();
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    let fonts_dir = PathBuf::from(windir).join("Fonts");

    // 1. 优先系统原生简/繁体中文字体（含繁体 Windows 默认的 msjh.ttc / mingliu.ttc，防止繁体系统豆腐块）
    let primary_font = load_sys_font_zero_copy(
        &fonts_dir,
        &[
            "msyh.ttc",
            "msyh.ttf",
            "msjh.ttc",
            "msjh.ttf",
            "Deng.ttf",
            "simhei.ttf",
            "simsun.ttc",
            "simsun.ttf",
            "mingliu.ttc",
            "simfang.ttf",
            "simkai.ttf",
            "yugothm.ttc",
            "segoeui.ttf",
            "tahoma.ttf",
            "arial.ttf",
            "micross.ttf",
            "calibri.ttf",
        ],
    )
    .or_else(|| load_any_fallback_sys_font(&fonts_dir));
    if let Some(zh_font) = primary_font {
        fonts.font_data.insert("sys_zh".into(), zh_font);
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .push("sys_zh".into());
    }

    // 2. 系统原生等宽字体（Consolas / Lucida Console，用于 IP、路径、指纹与时间）
    if let Some(mono_font) =
        load_sys_font_zero_copy(&fonts_dir, &["consola.ttf", "lucon.ttf", "cour.ttf"])
    {
        fonts.font_data.insert("sys_mono".into(), mono_font);
        fonts
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .push("sys_mono".into());
    }

    // 等宽字体兜底中文
    if fonts.font_data.contains_key("sys_zh") {
        fonts
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .push("sys_zh".into());
    }

    // 3. 系统符号字体尾部兜底（保证 ⇄ / ⏎ 等特殊符号零豆腐块，同样零私有内存映射）
    if let Some(sym_font) = load_sys_font_zero_copy(&fonts_dir, &["seguisym.ttf", "seguiemj.ttf"]) {
        fonts.font_data.insert("sys_sym".into(), sym_font);
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .push("sys_sym".into());
        fonts
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .push("sys_sym".into());
    }

    ctx.set_fonts(fonts);

    let mut v = Visuals::dark();
    v.window_fill = CmdPalette::SURFACE;
    v.window_stroke = Stroke::new(1.0_f32, CmdPalette::BORDER_STRONG);
    v.window_rounding = Rounding::same(10.0);
    v.window_shadow = Shadow {
        offset: Vec2::new(0.0, 12.0),
        blur: 28.0,
        spread: 0.0,
        color: Color32::from_black_alpha(140),
    };
    v.popup_shadow = Shadow {
        offset: Vec2::new(0.0, 8.0),
        blur: 20.0,
        spread: 0.0,
        color: Color32::from_black_alpha(130),
    };
    v.panel_fill = CmdPalette::CANVAS;
    v.faint_bg_color = CmdPalette::SURFACE;
    v.extreme_bg_color = CmdPalette::INPUT;
    v.override_text_color = None;
    v.menu_rounding = Rounding::same(8.0);

    let r = Rounding::same(6.0);
    let inactive_bg = CmdPalette::SURFACE_BTN;
    let apply_widget_visuals = |wv: &mut egui::style::WidgetVisuals,
                                    bg: Color32,
                                    border: Color32,
                                    fg: Color32| {
        wv.bg_fill = bg;
        wv.weak_bg_fill = bg;
        wv.bg_stroke = Stroke::new(1.0_f32, border);
        wv.fg_stroke = Stroke::new(1.0_f32, fg);
        wv.rounding = r;
    };
    apply_widget_visuals(&mut v.widgets.noninteractive, CmdPalette::SURFACE, CmdPalette::BORDER, CmdPalette::TEXT_1);
    apply_widget_visuals(&mut v.widgets.inactive, inactive_bg, CmdPalette::BORDER, CmdPalette::TEXT_1);
    apply_widget_visuals(&mut v.widgets.hovered, CmdPalette::SURFACE_HOVER, CmdPalette::BORDER_STRONG, Color32::WHITE);
    apply_widget_visuals(&mut v.widgets.active, CmdPalette::SURFACE_FOCUS, CmdPalette::ACCENT, Color32::WHITE);
    apply_widget_visuals(&mut v.widgets.open, CmdPalette::SURFACE_HOVER, CmdPalette::ACCENT, Color32::WHITE);

    v.selection.bg_fill = Color32::from_rgba_unmultiplied(110, 123, 242, 72);
    v.selection.stroke = Stroke::new(1.0_f32, CmdPalette::ACCENT);

    let mut style = (*ctx.style()).clone();
    style.visuals = v;
    style.interaction.selectable_labels = false;
    style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    style.spacing.button_padding = Vec2::new(11.0, 5.5);
    style.spacing.scroll.bar_width = 5.0;
    style.spacing.scroll.floating = true;
    style.spacing.scroll.floating_width = 3.0;
    // 压低滚动条滑块与底槽不透明度，使其在所有深色面板上呈现柔和暗钢灰，消除默认刺眼白条
    style.spacing.scroll.dormant_background_opacity = 0.0;
    style.spacing.scroll.dormant_handle_opacity = 0.0;
    style.spacing.scroll.active_background_opacity = 0.15;
    style.spacing.scroll.interact_background_opacity = 0.35;
    style.spacing.scroll.active_handle_opacity = 0.18;
    style.spacing.scroll.interact_handle_opacity = 0.36;
    ctx.set_style(style);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sfnt_font_header_validation() {
        // 构造最小合法 SFNT（包含 cmap/hhea/maxp/head，unitsPerEm=1000）
        let mut ttf = vec![0u8; 256];
        ttf[..4].copy_from_slice(&[0x00, 0x01, 0x00, 0x00]);
        ttf[4..6].copy_from_slice(&4u16.to_be_bytes());
        let tables: [(&[u8; 4], u32, u32); 4] = [
            (b"cmap", 100, 16),
            (b"head", 120, 54),
            (b"hhea", 180, 16),
            (b"maxp", 200, 16),
        ];
        for (idx, (tag, off, len)) in tables.iter().enumerate() {
            let r = 12 + idx * 16;
            ttf[r..r + 4].copy_from_slice(*tag);
            ttf[r + 8..r + 12].copy_from_slice(&off.to_be_bytes());
            ttf[r + 12..r + 16].copy_from_slice(&len.to_be_bytes());
        }
        // head.unitsPerEm = 1000
        ttf[120 + 18..120 + 20].copy_from_slice(&1000u16.to_be_bytes());
        let mut cursor = std::io::Cursor::new(&ttf);
        assert!(validate_sfnt_face_with_file(&ttf, 0, ttf.len() as u64, &mut cursor));

        // 越界 unitsPerEm = 4 必须被拦截，防止 epaint panic
        let mut bad_upem = ttf.clone();
        bad_upem[120 + 18..120 + 20].copy_from_slice(&4u16.to_be_bytes());
        let mut cur_bad = std::io::Cursor::new(&bad_upem);
        assert!(!validate_sfnt_face_with_file(&bad_upem, 0, bad_upem.len() as u64, &mut cur_bad));

        // 符号字体黑名单
        assert!(is_symbol_only_font_filename("marlett.ttf"));
        assert!(is_symbol_only_font_filename("wingding.ttf"));
        assert!(!is_symbol_only_font_filename("msjh.ttc"));
    }
}
