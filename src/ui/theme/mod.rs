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
    let rgba = image::load_from_memory(bytes).ok()?.to_rgba8();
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

fn load_sys_font_zero_copy(fonts_dir: &Path, candidates: &[&str]) -> Option<FontData> {
    for fname in candidates {
        let p = fonts_dir.join(fname);
        if p.is_file() {
            if let Some(mapped) = map_readonly_static(&p) {
                return Some(FontData::from_static(mapped));
            }
            if let Ok(bytes) = std::fs::read(&p) {
                return Some(FontData::from_owned(bytes));
            }
        }
    }
    None
}

/// 应用 Command 曜石主题与系统中文字体（零私有堆内存文件映射，兼容非 C 盘与多字体回退）
pub fn apply_command_theme(ctx: &egui::Context) {
    ctx.set_theme(egui::ThemePreference::Dark);
    let mut fonts = FontDefinitions::empty();
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    let fonts_dir = PathBuf::from(windir).join("Fonts");

    // 1. 系统原生中文字体（共享只读文件映射，不消耗 19MB 私有内存）
    if let Some(zh_font) = load_sys_font_zero_copy(
        &fonts_dir,
        &[
            "msyh.ttc",
            "msyh.ttf",
            "Deng.ttf",
            "simhei.ttf",
            "simsun.ttc",
            "segoeui.ttf",
            "arial.ttf",
        ],
    ) {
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
