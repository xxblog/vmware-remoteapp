use super::icons::{draw_icon, draw_pin_badge, CmdIcon};
use super::palette::{blend_color32, CmdPalette};
use crate::i18n::{self, tr};
use egui::{Color32, Pos2, Rect, Rounding, Stroke, Vec2};
use std::time::Duration;

/// 计算文字 Galley 实际视觉宽度（统一使用 `mesh_bounds` 兜底 `rect`）
#[inline]
fn galley_text_width(galley: &egui::Galley) -> f32 {
    if galley.mesh_bounds.is_positive() {
        galley.mesh_bounds.width().max(galley.size().x)
    } else {
        galley.size().x
    }
}

/// 光学视觉居中绘制文字 Galley（基于 `mesh_bounds` 真实字形墨迹外接框，彻底消除中英/等宽混排字体行高偏上问题）
pub fn draw_galley_centered(
    p: &egui::Painter,
    rect: Rect,
    galley: std::sync::Arc<egui::Galley>,
    color: Color32,
) {
    let bounds = if galley.mesh_bounds.is_positive() {
        galley.mesh_bounds
    } else {
        galley.rect
    };
    let pos = rect.center() - bounds.center().to_vec2();
    p.galley(pos, galley, color);
}

/// 光学垂直居中、水平左对齐绘制文字 Galley（基于 `mesh_bounds` 真实墨迹垂直中线）
pub fn draw_galley_left_centered(
    p: &egui::Painter,
    left_x: f32,
    center_y: f32,
    galley: std::sync::Arc<egui::Galley>,
    color: Color32,
) {
    let bounds = if galley.mesh_bounds.is_positive() {
        galley.mesh_bounds
    } else {
        galley.rect
    };
    let pos = Pos2::new(left_x - bounds.min.x, center_y - bounds.center().y);
    p.galley(pos, galley, color);
}

/// 绘制 1px 水平微光分割线（跨模块统一）
pub fn draw_hairline_divider(ui: &mut egui::Ui, width: f32) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(width.max(1.0), 1.0), egui::Sense::hover());
    ui.painter().rect_filled(r, 0.0_f32, CmdPalette::BORDER);
}

/// 透明文字链接按钮（跨模块统一悬停光标与点击感知）
pub fn text_link_btn(
    ui: &mut egui::Ui,
    text: &str,
    color: Color32,
    font_size: f32,
) -> egui::Response {
    ui.add(
        egui::Label::new(egui::RichText::new(text).size(font_size).color(color))
            .sense(egui::Sense::click()),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// 加粗文字链接按钮（用于风险提醒快捷修复等高强调文字操作）
pub fn text_link_btn_strong(
    ui: &mut egui::Ui,
    text: &str,
    color: Color32,
    font_size: f32,
) -> egui::Response {
    ui.add(
        egui::Label::new(egui::RichText::new(text).size(font_size).strong().color(color))
            .sense(egui::Sense::click()),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// 公共圆角深色卡片容器（跨设置页/添加机页/检视栏复用，消除手写 Frame 样板）
pub fn card_frame(
    ui: &mut egui::Ui,
    inner_width: f32,
    margin: egui::Margin,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    egui::Frame::none()
        .fill(CmdPalette::SURFACE)
        .stroke(Stroke::new(1.0_f32, CmdPalette::BORDER))
        .rounding(10.0_f32)
        .inner_margin(margin)
        .show(ui, |ui| {
            ui.set_width(inner_width);
            add_contents(ui);
        });
}

/// 公共 54px 顶部工作区栏头（SURFACE 底 + 1px 底分隔边）
pub fn workspace_header(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    let total_w = ui.available_width();
    let (bar_r, _) = ui.allocate_exact_size(Vec2::new(total_w, 54.0), egui::Sense::hover());
    ui.painter().rect_filled(bar_r, 0.0_f32, CmdPalette::SURFACE);
    ui.painter().line_segment(
        [
            Pos2::new(bar_r.min.x, bar_r.max.y - 0.5),
            Pos2::new(bar_r.max.x, bar_r.max.y - 0.5),
        ],
        Stroke::new(1.0_f32, CmdPalette::BORDER),
    );
    let inner = bar_r.shrink2(Vec2::new(18.0, 0.0));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    add_contents(&mut child);
}

/// 公共圆角图标徽标盒（供弹窗头部、空状态、体检卡片复用）
#[allow(clippy::too_many_arguments)]
pub fn icon_badge_box(
    ui: &mut egui::Ui,
    box_size: f32,
    rounding: f32,
    bg: Color32,
    border: Color32,
    icon: CmdIcon,
    icon_size: f32,
    icon_color: Color32,
) {
    let (ir, _) = ui.allocate_exact_size(Vec2::splat(box_size), egui::Sense::hover());
    ui.painter()
        .rect(ir, Rounding::same(rounding), bg, Stroke::new(1.0_f32, border));
    draw_icon(ui.painter(), ir.center(), icon_size, icon, icon_color);
}

/// 公共右键 / 浮层菜单项（统一侧栏、应用列表、预设列表三处菜单视觉风格与光学对齐）
pub fn cmd_menu_item(
    ui: &mut egui::Ui,
    width: f32,
    icon: Option<CmdIcon>,
    label: &str,
    danger: bool,
    enabled: bool,
) -> egui::Response {
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width.max(108.0), 27.0), sense);
    let resp = if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    };
    let hovered = enabled && resp.hovered();
    if hovered {
        let fill = if danger {
            CmdPalette::RED_SOFT
        } else {
            CmdPalette::SURFACE_HOVER
        };
        ui.painter().rect_filled(rect, Rounding::same(5.0), fill);
    }
    let (ic_col, text_col) = if !enabled {
        (CmdPalette::TEXT_3, CmdPalette::TEXT_3)
    } else if danger {
        (CmdPalette::RED, CmdPalette::RED)
    } else if hovered {
        (Color32::WHITE, Color32::WHITE)
    } else {
        (CmdPalette::TEXT_2, CmdPalette::TEXT_1)
    };
    let text_x = if let Some(ic) = icon {
        draw_icon(
            ui.painter(),
            Pos2::new(rect.min.x + 15.0, rect.center().y),
            12.5,
            ic,
            ic_col,
        );
        rect.min.x + 28.0
    } else {
        rect.min.x + 10.0
    };
    let g = ui.painter().layout_no_wrap(
        label.to_string(),
        egui::FontId::proportional(12.0),
        text_col,
    );
    draw_galley_left_centered(ui.painter(), text_x, rect.center().y, g, text_col);
    resp
}

/// 完整桌面打开方式选择（VMware 窗口 / RDP 远程桌面）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FullDesktopChoice {
    Rdp,
    VmwareWindow,
}

/// 绘制右键菜单内的双选项桌面项（带专属前缀图标，与上下菜单项垂直对齐）
pub fn render_full_desktop_menu_items(
    ui: &mut egui::Ui,
    width: f32,
    enabled: bool,
) -> Option<FullDesktopChoice> {
    let mut choice = None;
    if cmd_menu_item(
        ui,
        width,
        Some(CmdIcon::VmwareConsole),
        tr("打开桌面（VMware）", "Open Desktop (VMware)"),
        false,
        enabled,
    )
    .clicked()
    {
        choice = Some(FullDesktopChoice::VmwareWindow);
    }
    if cmd_menu_item(
        ui,
        width,
        Some(CmdIcon::RdpRemote),
        tr("打开桌面（RDP）", "Open Desktop (RDP)"),
        false,
        enabled,
    )
    .clicked()
    {
        choice = Some(FullDesktopChoice::Rdp);
    }
    choice
}

/// 在「打开桌面」按钮下方弹出极简双项浮层（居中显示 VMware / RDP，外框宽度与按钮自然齐平）
pub fn show_full_desktop_mode_popup(
    ui: &egui::Ui,
    popup_id: egui::Id,
    anchor_resp: &egui::Response,
    enabled: bool,
) -> Option<FullDesktopChoice> {
    let menu_w = (anchor_resp.rect.width() - 14.0).max(76.0);
    let mut chosen = None;
    egui::popup_below_widget(
        ui,
        popup_id,
        anchor_resp,
        egui::PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            apply_flat_menu_style(ui);
            ui.set_width(menu_w);
            ui.set_min_width(menu_w);
            for (label, choice) in [
                ("VMware", FullDesktopChoice::VmwareWindow),
                ("RDP", FullDesktopChoice::Rdp),
            ] {
                let sense = if enabled {
                    egui::Sense::click()
                } else {
                    egui::Sense::hover()
                };
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(menu_w, 26.0), sense);
                let resp = if enabled {
                    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
                } else {
                    resp
                };
                let hovered = enabled && resp.hovered();
                if hovered {
                    ui.painter()
                        .rect_filled(rect, Rounding::same(5.0), CmdPalette::SURFACE_HOVER);
                }
                let text_col = if !enabled {
                    CmdPalette::TEXT_3
                } else if hovered {
                    Color32::WHITE
                } else {
                    CmdPalette::TEXT_1
                };
                let g = ui.painter().layout_no_wrap(
                    label.to_string(),
                    egui::FontId::proportional(12.0),
                    text_col,
                );
                draw_galley_left_centered(
                    ui.painter(),
                    rect.min.x + 10.0,
                    rect.center().y,
                    g,
                    text_col,
                );
                if resp.clicked() {
                    chosen = Some(choice);
                    ui.memory_mut(|m| m.close_popup());
                }
            }
        },
    );
    chosen
}

/// 批量多选操作栏回调结果
#[derive(Default)]
pub struct BatchBarResult {
    pub toggle_select_all: bool,
    pub exit: bool,
}

/// 公共批量多选蓝色操作条（供应用启动台与软件扫描页共用，消除 1:1 复制粘贴）
pub fn batch_action_bar(
    ui: &mut egui::Ui,
    selected_cnt: usize,
    total_cnt: usize,
    all_selected: bool,
    right_actions: impl FnOnce(&mut egui::Ui),
) -> BatchBarResult {
    let mut out = BatchBarResult::default();
    egui::Frame::none()
        .fill(CmdPalette::ACCENT_SOFT)
        .stroke(Stroke::new(1.0_f32, CmdPalette::ACCENT))
        .rounding(8.0_f32)
        .inner_margin(egui::Margin::symmetric(12.0, 7.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let count_label = if i18n::is_en() {
                    format!("Selected {} / {}", selected_cnt, total_cnt)
                } else {
                    format!("已选 {} / {} 项", selected_cnt, total_cnt)
                };
                ui.label(
                    egui::RichText::new(count_label)
                        .size(12.0)
                        .strong()
                        .color(CmdPalette::TEXT_1),
                );
                let toggle_lbl = if all_selected {
                    tr("取消全选", "Deselect All")
                } else {
                    tr("全选当前", "Select All")
                };
                if secondary_btn(ui, None, toggle_lbl, total_cnt > 0, false).clicked() {
                    out.toggle_select_all = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if ghost_icon_btn(
                        ui,
                        CmdIcon::Close,
                        tr("退出多选模式 (Esc)", "Exit Multi-Select (Esc)"),
                        true,
                        false,
                    )
                    .clicked()
                    {
                        out.exit = true;
                    }
                    right_actions(ui);
                });
            });
        });
    out
}

/// 绘制圆润状态胶囊（带发光小圆点，光学居中对齐）
pub fn status_pill(ui: &mut egui::Ui, label: &str, fg: Color32, bg: Color32) {
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        egui::FontId::proportional(11.0),
        fg,
    );
    let w = 8.0 + 7.0 + 5.0 + galley.size().x + 9.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 21.0), egui::Sense::hover());
    let p = ui.painter();
    p.rect(
        rect,
        Rounding::same(10.5),
        bg,
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(fg.r(), fg.g(), fg.b(), 65)),
    );
    p.circle_filled(Pos2::new(rect.min.x + 10.5, rect.center().y), 3.0, fg);
    draw_galley_left_centered(p, rect.min.x + 18.0, rect.center().y, galley, fg);
}

/// 绘制 Raycast/Linear 风格快捷键键帽（如 Ctrl+F、↑↓、Tab 切页，光学居中对齐）
pub fn kbd_cap(ui: &mut egui::Ui, text: &str) {
    let galley = ui.painter().layout_no_wrap(
        text.to_string(),
        egui::FontId::monospace(10.0),
        CmdPalette::TEXT_3,
    );
    let w = galley_text_width(&galley) + 12.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 20.0), egui::Sense::hover());
    ui.painter().rect(
        rect,
        Rounding::same(4.5),
        CmdPalette::KBD_BG,
        Stroke::new(1.0_f32, CmdPalette::BORDER),
    );
    draw_galley_centered(ui.painter(), rect, galley, CmdPalette::TEXT_3);
}

/// 精致小标签胶囊（如 含参数、5 个应用 · 2 台主机、OS 标签）
pub fn meta_badge(ui: &mut egui::Ui, text: &str, fg: Color32, bg: Color32) -> egui::Response {
    let font = if text.is_ascii() {
        egui::FontId::monospace(10.0)
    } else {
        egui::FontId::proportional(10.5)
    };
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, fg);
    let w = (galley_text_width(&galley) + 13.0).max(26.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 19.0), egui::Sense::hover());
    ui.painter().rect(
        rect.shrink(0.5),
        Rounding::same(4.5),
        bg,
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(fg.r(), fg.g(), fg.b(), 48)),
    );
    draw_galley_centered(ui.painter(), rect, galley, fg);
    resp
}

#[derive(Clone, Copy)]
enum BtnWidth {
    Auto { pad_x: f32, fill: bool },
    Fixed(f32),
}

#[derive(Clone, Copy)]
enum BtnTone {
    Primary,
    Secondary,
    Danger { solid: bool },
}

struct CmdButtonSpec<'a> {
    icon: Option<CmdIcon>,
    label: &'a str,
    enabled: bool,
    tone: BtnTone,
    width: BtnWidth,
    height: f32,
    rounding: f32,
    font_size: f32,
    icon_slot_w: f32,
    icon_center_x: f32,
    icon_size: f32,
}

fn render_cmd_button(ui: &mut egui::Ui, spec: CmdButtonSpec<'_>) -> egui::Response {
    let text_col = if !spec.enabled {
        CmdPalette::TEXT_3
    } else {
        match spec.tone {
            BtnTone::Primary | BtnTone::Danger { solid: true } => Color32::WHITE,
            BtnTone::Secondary => CmdPalette::TEXT_1,
            BtnTone::Danger { solid: false } => CmdPalette::RED,
        }
    };
    let galley = ui.painter().layout_no_wrap(
        spec.label.to_string(),
        egui::FontId::proportional(spec.font_size),
        text_col,
    );
    let icon_w = if spec.icon.is_some() { spec.icon_slot_w } else { 0.0 };
    let w = match spec.width {
        BtnWidth::Auto { pad_x, fill } => {
            let natural = pad_x + icon_w + galley.size().x + pad_x;
            if fill {
                ui.available_width().max(natural)
            } else {
                natural
            }
        }
        BtnWidth::Fixed(fw) => fw.max(40.0),
    };
    let sense = if spec.enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, spec.height), sense);
    let resp = if spec.enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    };

    let (bg, stroke, top_highlight, icon_col) = match spec.tone {
        BtnTone::Primary => {
            let bg = if !spec.enabled {
                CmdPalette::PRIMARY_DISABLED
            } else if resp.is_pointer_button_down_on() {
                CmdPalette::ACCENT_PRESSED
            } else if resp.hovered() {
                CmdPalette::ACCENT
            } else {
                CmdPalette::ACCENT_FILL
            };
            let stroke = Stroke::new(
                1.0_f32,
                if spec.enabled {
                    CmdPalette::ACCENT_HOVER
                } else {
                    CmdPalette::BORDER
                },
            );
            (bg, stroke, spec.enabled, text_col)
        }
        BtnTone::Secondary => {
            let bg = if !spec.enabled {
                CmdPalette::DISABLED_SURFACE
            } else if resp.is_pointer_button_down_on() {
                CmdPalette::SURFACE_FOCUS
            } else if resp.hovered() {
                CmdPalette::SURFACE_HOVER
            } else {
                CmdPalette::SURFACE_BTN
            };
            let stroke = Stroke::new(
                1.0_f32,
                if spec.enabled && resp.hovered() {
                    CmdPalette::BORDER_STRONG
                } else {
                    CmdPalette::BORDER
                },
            );
            let ic_col = if spec.enabled {
                CmdPalette::TEXT_2
            } else {
                CmdPalette::TEXT_3
            };
            (bg, stroke, false, ic_col)
        }
        BtnTone::Danger { solid } => {
            let bg = if !spec.enabled {
                CmdPalette::RED_DISABLED
            } else if solid {
                if resp.hovered() {
                    CmdPalette::RED_FILL_HOVER
                } else {
                    CmdPalette::RED_FILL
                }
            } else if resp.hovered() {
                CmdPalette::RED_SOFT_HOVER
            } else {
                CmdPalette::RED_SOFT
            };
            let stroke = Stroke::new(
                1.0_f32,
                if spec.enabled {
                    Color32::from_rgba_unmultiplied(248, 113, 113, if solid { 210 } else { 110 })
                } else {
                    CmdPalette::BORDER
                },
            );
            (bg, stroke, false, text_col)
        }
    };

    let p = ui.painter();
    p.rect(rect, Rounding::same(spec.rounding), bg, stroke);
    if top_highlight {
        p.line_segment(
            [
                Pos2::new(rect.min.x + 6.0, rect.min.y + 1.0),
                Pos2::new(rect.max.x - 6.0, rect.min.y + 1.0),
            ],
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 45)),
        );
    }

    let content_w = icon_w + galley.size().x;
    let start_x = rect.center().x - content_w * 0.5;
    if let Some(ic) = spec.icon {
        draw_icon(
            p,
            Pos2::new(start_x + spec.icon_center_x, rect.center().y),
            spec.icon_size,
            ic,
            icon_col,
        );
    }
    draw_galley_left_centered(p, start_x + icon_w, rect.center().y, galley, text_col);
    resp
}

/// 电光靛紫主按钮（支持可选矢量图标 + 全宽选项）
pub fn primary_btn(
    ui: &mut egui::Ui,
    icon: Option<CmdIcon>,
    label: &str,
    enabled: bool,
    fill_width: bool,
) -> egui::Response {
    render_cmd_button(
        ui,
        CmdButtonSpec {
            icon,
            label,
            enabled,
            tone: BtnTone::Primary,
            width: BtnWidth::Auto {
                pad_x: 14.0,
                fill: fill_width,
            },
            height: 30.0,
            rounding: 6.5,
            font_size: 12.5,
            icon_slot_w: 18.0,
            icon_center_x: 6.5,
            icon_size: 13.5,
        },
    )
}

/// 曜石微光次按钮（支持固定宽度，用于检视栏等分操作排）
pub fn secondary_btn_width(
    ui: &mut egui::Ui,
    icon: Option<CmdIcon>,
    label: &str,
    enabled: bool,
    width: f32,
) -> egui::Response {
    render_cmd_button(
        ui,
        CmdButtonSpec {
            icon,
            label,
            enabled,
            tone: BtnTone::Secondary,
            width: BtnWidth::Fixed(width),
            height: 28.0,
            rounding: 6.0,
            font_size: 11.5,
            icon_slot_w: 16.0,
            icon_center_x: 5.5,
            icon_size: 12.0,
        },
    )
}

/// 危险操作按钮（支持固定宽度）
pub fn danger_btn_width(
    ui: &mut egui::Ui,
    icon: Option<CmdIcon>,
    label: &str,
    enabled: bool,
    width: f32,
) -> egui::Response {
    render_cmd_button(
        ui,
        CmdButtonSpec {
            icon,
            label,
            enabled,
            tone: BtnTone::Danger { solid: false },
            width: BtnWidth::Fixed(width),
            height: 28.0,
            rounding: 6.0,
            font_size: 11.5,
            icon_slot_w: 15.0,
            icon_center_x: 5.5,
            icon_size: 12.0,
        },
    )
}

/// 曜石微光次按钮
pub fn secondary_btn(
    ui: &mut egui::Ui,
    icon: Option<CmdIcon>,
    label: &str,
    enabled: bool,
    fill_width: bool,
) -> egui::Response {
    render_cmd_button(
        ui,
        CmdButtonSpec {
            icon,
            label,
            enabled,
            tone: BtnTone::Secondary,
            width: BtnWidth::Auto {
                pad_x: 12.0,
                fill: fill_width,
            },
            height: 28.0,
            rounding: 6.0,
            font_size: 12.0,
            icon_slot_w: 18.0,
            icon_center_x: 6.0,
            icon_size: 13.0,
        },
    )
}

/// 危险操作按钮（绯红微光）
pub fn danger_btn(
    ui: &mut egui::Ui,
    icon: Option<CmdIcon>,
    label: &str,
    enabled: bool,
    solid: bool,
) -> egui::Response {
    render_cmd_button(
        ui,
        CmdButtonSpec {
            icon,
            label,
            enabled,
            tone: BtnTone::Danger { solid },
            width: BtnWidth::Auto {
                pad_x: 12.0,
                fill: false,
            },
            height: 28.0,
            rounding: 6.0,
            font_size: 12.0,
            icon_slot_w: 17.0,
            icon_center_x: 6.0,
            icon_size: 12.5,
        },
    )
}

/// 高质感自绘曜石多选方框（15×15px，4px 微圆角）
pub fn cmd_checkbox(ui: &mut egui::Ui, checked: &mut bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(16.0, 16.0), egui::Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.clicked() {
        *checked = !*checked;
    }
    let box_r = Rect::from_center_size(rect.center(), Vec2::new(15.0, 15.0));
    let bg = if *checked {
        if resp.hovered() {
            CmdPalette::ACCENT
        } else {
            CmdPalette::ACCENT_FILL
        }
    } else if resp.hovered() {
        CmdPalette::SURFACE_HOVER
    } else {
        CmdPalette::INPUT
    };
    let stroke = if *checked {
        Stroke::new(1.0_f32, CmdPalette::ACCENT_HOVER)
    } else if resp.hovered() {
        Stroke::new(1.0_f32, CmdPalette::ACCENT)
    } else {
        Stroke::new(1.0_f32, CmdPalette::BORDER_STRONG)
    };
    ui.painter().rect(box_r, Rounding::same(4.0), bg, stroke);
    if *checked {
        draw_icon(ui.painter(), box_r.center(), 10.5, CmdIcon::Check, Color32::WHITE);
    }
    resp
}

/// 带文字标签的自绘曜石复选框（整行可点击）
pub fn cmd_checkbox_with_label(
    ui: &mut egui::Ui,
    checked: &mut bool,
    label: &str,
) -> egui::Response {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let box_resp = cmd_checkbox(ui, checked);
        let lbl_resp = text_link_btn(ui, label, CmdPalette::TEXT_1, 12.5);
        if lbl_resp.clicked() {
            *checked = !*checked;
        }
        box_resp.union(lbl_resp)
    })
    .inner
}

/// 无框幽灵图标按钮（悬停曜石浮起，激活态靛紫光环）
pub fn ghost_icon_btn(
    ui: &mut egui::Ui,
    icon: CmdIcon,
    tooltip: &str,
    enabled: bool,
    active: bool,
) -> egui::Response {
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(28.0, 28.0), sense);
    let resp = if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    };
    let bg = if active {
        CmdPalette::ACCENT_SOFT
    } else if enabled && resp.hovered() {
        CmdPalette::SURFACE_HOVER
    } else {
        Color32::TRANSPARENT
    };
    let stroke = if active {
        Stroke::new(1.0_f32, CmdPalette::ACCENT)
    } else if enabled && resp.hovered() {
        Stroke::new(1.0_f32, CmdPalette::BORDER_STRONG)
    } else {
        Stroke::NONE
    };
    let col = if !enabled {
        CmdPalette::TEXT_3
    } else if active {
        CmdPalette::ACCENT_HOVER
    } else if resp.hovered() {
        CmdPalette::TEXT_1
    } else {
        CmdPalette::TEXT_2
    };
    ui.painter().rect(rect, Rounding::same(6.0), bg, stroke);
    draw_icon(ui.painter(), rect.center(), 14.0, icon, col);
    resp.on_hover_text(tooltip)
}

/// 精致分段视图切换器（列表 | 网格）
pub fn view_mode_toggle(ui: &mut egui::Ui, is_list: bool) -> Option<bool> {
    let (outer, _) = ui.allocate_exact_size(Vec2::new(60.0, 28.0), egui::Sense::hover());
    ui.painter().rect(
        outer,
        Rounding::same(6.5),
        CmdPalette::INPUT,
        Stroke::new(1.0_f32, CmdPalette::BORDER),
    );
    let mut changed = None;
    let items = [
        (
            outer.min.x + 2.0,
            "cmd_view_list",
            tr("命令列表视图", "List View"),
            CmdIcon::ViewList,
            true,
        ),
        (
            outer.min.x + 31.0,
            "cmd_view_grid",
            tr("卡片网格视图", "Grid View"),
            CmdIcon::ViewGrid,
            false,
        ),
    ];
    for (x, id_key, tip, icon, target_list) in items {
        let r = Rect::from_min_size(Pos2::new(x, outer.min.y + 2.0), Vec2::new(27.0, 24.0));
        let resp = ui
            .interact(r, ui.id().with(id_key), egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(tip);
        let active = is_list == target_list;
        if active {
            ui.painter().rect(
                r,
                Rounding::same(5.0),
                CmdPalette::SURFACE_FOCUS,
                Stroke::new(1.0_f32, CmdPalette::ACCENT),
            );
        } else if resp.hovered() {
            ui.painter()
                .rect_filled(r, Rounding::same(5.0), CmdPalette::SURFACE_HOVER);
        }
        draw_icon(
            ui.painter(),
            r.center(),
            13.5,
            icon,
            if active { CmdPalette::ACCENT_HOVER } else { CmdPalette::TEXT_2 },
        );
        if resp.clicked() && !active {
            changed = Some(target_list);
        }
    }
    changed
}

/// Linear 风格下划线分段导航 Tab
pub fn underline_tab(
    ui: &mut egui::Ui,
    label: &str,
    badge: Option<&str>,
    badge_color: Option<Color32>,
    active: bool,
    enabled: bool,
) -> egui::Response {
    let text_col = if !enabled {
        CmdPalette::TEXT_3
    } else if active {
        CmdPalette::TEXT_1
    } else {
        CmdPalette::TEXT_2
    };
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        egui::FontId::proportional(12.5),
        text_col,
    );
    let badge_galley = badge.map(|b| {
        ui.painter().layout_no_wrap(
            b.to_string(),
            egui::FontId::monospace(10.0),
            badge_color.unwrap_or(CmdPalette::TEXT_2),
        )
    });
    let badge_w = badge_galley
        .as_ref()
        .map(|g| galley_text_width(g).max(10.0) + 16.0)
        .unwrap_or(0.0);
    let w = 10.0 + galley.size().x + badge_w + 10.0;
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 32.0), sense);
    let resp = if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    };

    let p = ui.painter();
    if enabled && resp.hovered() && !active {
        p.rect_filled(
            Rect::from_min_max(
                Pos2::new(rect.min.x + 2.0, rect.min.y + 3.0),
                Pos2::new(rect.max.x - 2.0, rect.max.y - 4.0),
            ),
            Rounding::same(5.0),
            CmdPalette::SURFACE_HOVER,
        );
    }
    let tx = rect.min.x + 10.0;
    let text_w = galley.size().x;
    let content_cy = rect.center().y - 1.0;
    draw_galley_left_centered(
        p,
        tx,
        content_cy,
        galley,
        if enabled && resp.hovered() {
            Color32::WHITE
        } else {
            text_col
        },
    );
    if let Some(bg_galley) = badge_galley {
        let bx = tx + text_w + 6.0;
        let bw = (galley_text_width(&bg_galley) + 10.0).max(18.0);
        let br = Rect::from_center_size(Pos2::new(bx + bw * 0.5, content_cy), Vec2::new(bw, 17.0));
        let bc = badge_color.unwrap_or(CmdPalette::TEXT_3);
        p.rect_filled(
            br,
            Rounding::same(8.5),
            Color32::from_rgba_unmultiplied(bc.r(), bc.g(), bc.b(), 36),
        );
        draw_galley_centered(p, br, bg_galley, bc);
    }
    if active {
        p.rect_filled(
            Rect::from_min_max(
                Pos2::new(tx, rect.max.y - 2.0),
                Pos2::new(tx + text_w, rect.max.y),
            ),
            Rounding::same(1.0),
            CmdPalette::ACCENT,
        );
    }
    resp
}

/// 快捷过滤药丸（全部 / 置顶 / 最近）
pub fn filter_pill(ui: &mut egui::Ui, label: &str, active: bool) -> egui::Response {
    let col = if active {
        CmdPalette::ACCENT_HOVER
    } else {
        CmdPalette::TEXT_2
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), egui::FontId::proportional(11.5), col);
    let w = galley.size().x + 18.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 24.0), egui::Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let bg = if active {
        CmdPalette::ACCENT_SOFT
    } else if resp.hovered() {
        CmdPalette::SURFACE_HOVER
    } else {
        Color32::TRANSPARENT
    };
    let stroke = if active {
        Stroke::new(1.0_f32, CmdPalette::ACCENT)
    } else if resp.hovered() {
        Stroke::new(1.0_f32, CmdPalette::BORDER_STRONG)
    } else {
        Stroke::new(1.0_f32, CmdPalette::BORDER)
    };
    ui.painter().rect(rect, Rounding::same(12.0), bg, stroke);
    draw_galley_centered(
        ui.painter(),
        rect,
        galley,
        if resp.hovered() && !active {
            CmdPalette::TEXT_1
        } else {
            col
        },
    );
    resp
}

/// 全站统一的暗色扁平无框右键 / 弹出菜单样式（单行不折行 + 整行柔和悬停高亮）
pub fn apply_flat_menu_style(ui: &mut egui::Ui) {
    let style = ui.style_mut();
    style.wrap_mode = Some(egui::TextWrapMode::Extend);
    style.spacing.button_padding = Vec2::new(10.0, 5.0);
    style.spacing.item_spacing.y = 2.0;
    style.visuals.widgets.active.bg_stroke = Stroke::NONE;
    style.visuals.widgets.hovered.bg_stroke = Stroke::NONE;
    style.visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    style.visuals.widgets.inactive.bg_stroke = Stroke::NONE;
}

/// 下拉框单条选项元数据
pub struct DropdownOption<'a> {
    pub label: &'a str,
    pub dot_color: Option<Color32>,
}

/// 下拉框交互结果
pub struct DropdownOutput {
    pub trigger_resp: egui::Response,
    pub selected: Option<usize>,
    pub footer_clicked: bool,
    pub item_right_clicked: Option<(usize, Pos2)>,
}

/// 曜石风格自定义扁平下拉框（标准模式：点击外部自动收起）
#[allow(clippy::too_many_arguments)]
pub fn cmd_dropdown(
    ui: &mut egui::Ui,
    id_salt: &str,
    width: f32,
    current_label: &str,
    current_dot: Option<Color32>,
    options: &[DropdownOption<'_>],
    selected_idx: usize,
    footer_action: Option<&str>,
) -> DropdownOutput {
    cmd_dropdown_ex(
        ui,
        id_salt,
        width,
        current_label,
        current_dot,
        options,
        selected_idx,
        footer_action,
        false,
        None,
        None,
    )
}

fn draw_dropdown_trigger(
    ui: &mut egui::Ui,
    popup_id: egui::Id,
    width: f32,
    current_label: &str,
    current_dot: Option<Color32>,
    is_open: bool,
) -> (Rect, egui::Response) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width.max(88.0), 28.0), egui::Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }
    let bg = if is_open || resp.hovered() {
        CmdPalette::SURFACE_HOVER
    } else {
        CmdPalette::INPUT
    };
    let stroke = if is_open {
        Stroke::new(1.0_f32, CmdPalette::ACCENT)
    } else if resp.hovered() {
        Stroke::new(1.0_f32, CmdPalette::BORDER_STRONG)
    } else {
        Stroke::new(1.0_f32, CmdPalette::BORDER)
    };
    let p = ui.painter();
    p.rect(rect, Rounding::same(6.5), bg, stroke);

    let cy = rect.center().y;
    let mut text_x = rect.min.x + 10.0;
    if let Some(col) = current_dot {
        p.circle_filled(Pos2::new(rect.min.x + 12.0, cy), 2.8, col);
        text_x += 10.0;
    }
    draw_icon(
        p,
        Pos2::new(rect.max.x - 12.0, cy),
        11.0,
        CmdIcon::ChevronDown,
        if is_open { CmdPalette::ACCENT_HOVER } else { CmdPalette::TEXT_2 },
    );
    let text_clip = Rect::from_min_max(
        Pos2::new(text_x, rect.min.y),
        Pos2::new((rect.max.x - 24.0).max(text_x + 10.0), rect.max.y),
    );
    let galley = p.layout_no_wrap(
        current_label.to_string(),
        egui::FontId::proportional(12.0),
        CmdPalette::TEXT_1,
    );
    draw_galley_left_centered(&p.with_clip_rect(text_clip), text_x, cy, galley, CmdPalette::TEXT_1);
    (rect, resp)
}

/// 曜石风格自定义扁平下拉框（支持右键下拉项时保持展开 + 右键目标项高亮，不意外消失）
#[allow(clippy::too_many_arguments)]
pub fn cmd_dropdown_ex(
    ui: &mut egui::Ui,
    id_salt: &str,
    width: f32,
    current_label: &str,
    current_dot: Option<Color32>,
    options: &[DropdownOption<'_>],
    selected_idx: usize,
    footer_action: Option<&str>,
    keep_open_on_ctx: bool,
    ctx_highlight_idx: Option<usize>,
    ctx_menu_rect: Option<Rect>,
) -> DropdownOutput {
    let popup_id = ui.make_persistent_id(("cmd_dd_popup", id_salt));
    let is_open = ui.memory(|m| m.is_popup_open(popup_id));
    let (rect, resp) =
        draw_dropdown_trigger(ui, popup_id, width, current_label, current_dot, is_open);

    let mut chosen = None;
    let mut footer_clicked = false;
    let mut item_right_clicked = None;
    let mut popup_rect_now: Option<Rect> = None;

    let close_behavior = if keep_open_on_ctx {
        egui::PopupCloseBehavior::IgnoreClicks
    } else {
        egui::PopupCloseBehavior::CloseOnClickOutside
    };

    egui::popup_below_widget(ui, popup_id, &resp, close_behavior, |ui| {
        apply_flat_menu_style(ui);
        let menu_w = (width - 12.0).max(136.0);
        ui.set_min_width(menu_w);
        ui.spacing_mut().item_spacing.y = 2.0;

        for (i, opt) in options.iter().enumerate() {
            let is_sel = i == selected_idx;
            let is_ctx_target = ctx_highlight_idx == Some(i);
            let (ir, iresp) =
                ui.allocate_exact_size(Vec2::new(menu_w, 26.0), egui::Sense::click());
            let iresp = iresp.on_hover_cursor(egui::CursorIcon::PointingHand);
            if is_ctx_target {
                ui.painter().rect(
                    ir,
                    Rounding::same(5.0),
                    CmdPalette::ACCENT_SOFT,
                    Stroke::new(1.0_f32, CmdPalette::ACCENT),
                );
            } else if iresp.hovered() {
                ui.painter()
                    .rect_filled(ir, Rounding::same(5.0), CmdPalette::SURFACE_HOVER);
            } else if is_sel {
                ui.painter()
                    .rect_filled(ir, Rounding::same(5.0), CmdPalette::ACCENT_SOFT);
            }

            let icy = ir.center().y;
            if is_sel {
                draw_icon(
                    ui.painter(),
                    Pos2::new(ir.min.x + 11.0, icy),
                    10.5,
                    CmdIcon::Check,
                    CmdPalette::ACCENT_HOVER,
                );
            }
            let mut ix = ir.min.x + 24.0;
            if let Some(col) = opt.dot_color {
                ui.painter()
                    .circle_filled(Pos2::new(ix + 2.5, icy), 2.7, col);
                ix += 10.0;
            }
            let txt_col = if is_sel || is_ctx_target {
                Color32::WHITE
            } else if iresp.hovered() {
                CmdPalette::TEXT_1
            } else {
                CmdPalette::TEXT_2
            };
            let ig = ui.painter().layout_no_wrap(
                opt.label.to_string(),
                egui::FontId::proportional(12.0),
                txt_col,
            );
            let iclip = Rect::from_min_max(
                Pos2::new(ix, ir.min.y),
                Pos2::new(ir.max.x - 6.0, ir.max.y),
            );
            draw_galley_left_centered(&ui.painter().with_clip_rect(iclip), ix, icy, ig, txt_col);

            if iresp.clicked() {
                chosen = Some(i);
                ui.memory_mut(|m| m.close_popup());
            } else if iresp.secondary_clicked() {
                let pos = iresp
                    .interact_pointer_pos()
                    .unwrap_or_else(|| Pos2::new(ir.center().x, ir.max.y));
                item_right_clicked = Some((i, pos));
                if !keep_open_on_ctx {
                    ui.memory_mut(|m| m.close_popup());
                }
            }
        }

        if let Some(flbl) = footer_action {
            ui.add_space(2.0);
            draw_hairline_divider(ui, menu_w);
            ui.add_space(2.0);

            let (fr, fresp) =
                ui.allocate_exact_size(Vec2::new(menu_w, 26.0), egui::Sense::click());
            let fresp = fresp.on_hover_cursor(egui::CursorIcon::PointingHand);
            if fresp.hovered() {
                ui.painter()
                    .rect_filled(fr, Rounding::same(5.0), CmdPalette::ACCENT_SOFT);
            }
            let fcy = fr.center().y;
            draw_icon(
                ui.painter(),
                Pos2::new(fr.min.x + 12.0, fcy),
                10.5,
                CmdIcon::Plus,
                CmdPalette::ACCENT_HOVER,
            );
            let fg = ui.painter().layout_no_wrap(
                flbl.to_string(),
                egui::FontId::proportional(12.0),
                CmdPalette::ACCENT_HOVER,
            );
            draw_galley_left_centered(
                ui.painter(),
                fr.min.x + 24.0,
                fcy,
                fg,
                CmdPalette::ACCENT_HOVER,
            );
            if fresp.clicked() {
                footer_clicked = true;
                ui.memory_mut(|m| m.close_popup());
            }
        }
        popup_rect_now = Some(ui.min_rect().expand(8.0));
    });

    if keep_open_on_ctx && is_open && chosen.is_none() && !footer_clicked {
        let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
        if esc && ctx_menu_rect.is_none() {
            ui.memory_mut(|m| m.close_popup());
        } else if ui.input(|i| i.pointer.any_pressed()) {
            let ptr = ui.input(|i| i.pointer.interact_pos());
            let in_trigger = ptr.map(|pt| rect.contains(pt)).unwrap_or(false);
            let in_popup = ptr
                .zip(popup_rect_now)
                .map(|(pt, r)| r.contains(pt))
                .unwrap_or(false);
            let in_ctx = ptr
                .zip(ctx_menu_rect)
                .map(|(pt, r)| r.contains(pt))
                .unwrap_or(false);
            if !in_trigger && !in_popup && !in_ctx {
                ui.memory_mut(|m| m.close_popup());
            }
        }
    }

    DropdownOutput {
        trigger_resp: resp,
        selected: chosen,
        footer_clicked,
        item_right_clicked,
    }
}

/// 公共多选模式切换按钮（应用启动台与添加应用页样式完全统一）
pub fn multi_select_toggle_btn(ui: &mut egui::Ui, active: bool, enabled: bool) -> egui::Response {
    let text_col = if !enabled {
        CmdPalette::TEXT_3
    } else if active {
        CmdPalette::ACCENT_HOVER
    } else {
        CmdPalette::TEXT_2
    };
    let label = if active {
        tr("退出多选", "Done")
    } else {
        tr("多选", "Select")
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), egui::FontId::proportional(11.5), text_col);
    let w = 10.0 + 15.0 + 5.0 + galley.size().x + 10.0;
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 28.0), sense);
    let resp = if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(if active {
                tr("退出多选模式 (Esc)", "Exit Multi-Select (Esc)")
            } else {
                tr("切换批量多选模式", "Toggle Multi-Select")
            })
    } else {
        resp
    };
    let bg = if active {
        CmdPalette::ACCENT_SOFT
    } else if enabled && resp.hovered() {
        CmdPalette::SURFACE_HOVER
    } else {
        Color32::TRANSPARENT
    };
    let stroke = if active {
        Stroke::new(1.0_f32, CmdPalette::ACCENT)
    } else if enabled && resp.hovered() {
        Stroke::new(1.0_f32, CmdPalette::BORDER_STRONG)
    } else {
        Stroke::new(1.0_f32, CmdPalette::BORDER)
    };
    let fg = if !enabled {
        CmdPalette::TEXT_3
    } else if active {
        CmdPalette::ACCENT_HOVER
    } else if resp.hovered() {
        CmdPalette::TEXT_1
    } else {
        CmdPalette::TEXT_2
    };
    ui.painter().rect(rect, Rounding::same(6.0), bg, stroke);
    draw_icon(
        ui.painter(),
        Pos2::new(rect.min.x + 16.0, rect.center().y),
        13.0,
        CmdIcon::MultiSelect,
        fg,
    );
    draw_galley_left_centered(ui.painter(), rect.min.x + 28.0, rect.center().y, galley, fg);
    resp
}

/// 精致胶囊拨动开关（macOS / Linear 风格，支持四色语义色）
pub fn cmd_switch(ui: &mut egui::Ui, checked: &mut bool, accent: Color32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(34.0, 19.0), egui::Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.clicked() {
        *checked = !*checked;
    }
    let p = ui.painter();
    let (track_bg, track_stroke, knob_col, knob_cx, knob_r) = if *checked {
        let ratio = if resp.hovered() { 0.86 } else { 0.72 };
        (
            blend_color32(accent, CmdPalette::CANVAS, ratio),
            Stroke::new(
                1.0_f32,
                Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 210),
            ),
            Color32::WHITE,
            rect.max.x - 9.5,
            6.2_f32,
        )
    } else {
        (
            if resp.hovered() {
                CmdPalette::SURFACE_HOVER
            } else {
                CmdPalette::INPUT
            },
            Stroke::new(
                1.0_f32,
                if resp.hovered() {
                    CmdPalette::TEXT_3
                } else {
                    CmdPalette::BORDER_STRONG
                },
            ),
            if resp.hovered() {
                CmdPalette::TEXT_2
            } else {
                CmdPalette::TEXT_3
            },
            rect.min.x + 9.5,
            5.8_f32,
        )
    };
    p.rect(rect, Rounding::same(9.5), track_bg, track_stroke);
    p.circle_filled(Pos2::new(knob_cx, rect.center().y), knob_r, knob_col);
    resp
}

/// 语义分段选择器（用于 2~3 档互斥选项，支持每档独立语义高亮色）
pub fn segmented_control(
    ui: &mut egui::Ui,
    id_salt: &str,
    options: &[(&str, Color32)],
    selected: usize,
) -> Option<usize> {
    let mut clicked: Option<usize> = None;
    let font = egui::FontId::proportional(11.5);
    let mut galleys = Vec::with_capacity(options.len());
    let mut seg_ws = Vec::with_capacity(options.len());
    let mut total_w = 4.0_f32;
    for (idx, (lbl, col)) in options.iter().enumerate() {
        let fg = if idx == selected {
            *col
        } else {
            CmdPalette::TEXT_2
        };
        let g = ui.painter().layout_no_wrap((*lbl).to_string(), font.clone(), fg);
        let sw = (g.size().x + 14.0).max(46.0);
        total_w += sw;
        seg_ws.push(sw);
        galleys.push(g);
    }

    let (track_r, _) = ui.allocate_exact_size(Vec2::new(total_w, 24.0), egui::Sense::hover());
    ui.painter().rect(
        track_r,
        Rounding::same(7.0),
        CmdPalette::INPUT,
        Stroke::new(1.0_f32, CmdPalette::BORDER),
    );

    let mut cur_x = track_r.min.x + 2.0;
    for (idx, ((_, col), (sw, galley))) in options
        .iter()
        .zip(seg_ws.into_iter().zip(galleys.into_iter()))
        .enumerate()
    {
        let seg_r = Rect::from_min_size(
            Pos2::new(cur_x, track_r.min.y + 2.0),
            Vec2::new(sw, track_r.height() - 4.0),
        );
        let seg_id = ui.id().with(("seg_opt", id_salt, idx));
        let resp = ui
            .interact(seg_r, seg_id, egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.clicked() {
            clicked = Some(idx);
        }
        let is_sel = idx == selected;
        if is_sel {
            ui.painter().rect(
                seg_r,
                Rounding::same(5.5),
                Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 36),
                Stroke::new(
                    1.0_f32,
                    Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 145),
                ),
            );
        } else if resp.hovered() {
            ui.painter()
                .rect_filled(seg_r, Rounding::same(5.5), CmdPalette::SURFACE_HOVER);
        }
        let text_col = if is_sel {
            *col
        } else if resp.hovered() {
            CmdPalette::TEXT_1
        } else {
            CmdPalette::TEXT_2
        };
        draw_galley_centered(ui.painter(), seg_r, galley, text_col);
        cur_x += sw;
    }
    clicked
}

/// 精巧快捷选项芯片（用于盘符快捷勾选 D:/E: 与分辨率快捷档位）
pub fn small_chip_toggle(
    ui: &mut egui::Ui,
    label: &str,
    active: bool,
    accent: Color32,
) -> egui::Response {
    let fg = if active { accent } else { CmdPalette::TEXT_2 };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), egui::FontId::monospace(11.0), fg);
    let w = (galley.size().x + 12.0).max(32.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 22.0), egui::Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let bg = if active {
        Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 34)
    } else if resp.hovered() {
        CmdPalette::SURFACE_HOVER
    } else {
        CmdPalette::INPUT
    };
    let stroke = if active {
        Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 150),
        )
    } else if resp.hovered() {
        Stroke::new(1.0_f32, CmdPalette::BORDER_STRONG)
    } else {
        Stroke::new(1.0_f32, CmdPalette::BORDER)
    };
    ui.painter().rect(rect, Rounding::same(5.5), bg, stroke);
    draw_galley_centered(
        ui.painter(),
        rect,
        galley,
        if resp.hovered() && !active {
            CmdPalette::TEXT_1
        } else {
            fg
        },
    );
    resp
}

/// 大热区高辨识度收藏星标按钮（30×30 可点击区域 + 柔和悬停反馈）
pub fn favorite_star_btn(ui: &mut egui::Ui, pinned: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(30.0, 30.0), egui::Sense::click());
    let resp = resp
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(if pinned {
            tr("取消收藏", "Unpin")
        } else {
            tr("收藏置顶", "Pin to Favorites")
        });
    if resp.hovered() {
        let (bg, border) = if pinned {
            (
                CmdPalette::AMBER_SOFT,
                Color32::from_rgba_unmultiplied(251, 191, 36, 120),
            )
        } else {
            (CmdPalette::SURFACE_HOVER, CmdPalette::BORDER_STRONG)
        };
        ui.painter().rect(
            rect.shrink(1.0),
            Rounding::same(6.5),
            bg,
            Stroke::new(1.0_f32, border),
        );
    }
    draw_pin_badge(ui.painter(), rect.center(), pinned, resp.hovered());
    resp
}

pub(super) fn shimmer_segment_rect(rect: Rect, time_secs: f32) -> Rect {
    let phase = (time_secs * 0.85).rem_euclid(1.0);
    let seg_w = (rect.width() * 0.34).max(36.0);
    let x0 = rect.min.x - seg_w + (rect.width() + seg_w) * phase;
    Rect::from_min_max(
        Pos2::new(x0.max(rect.min.x), rect.min.y),
        Pos2::new((x0 + seg_w).min(rect.max.x), rect.max.y),
    )
}

/// 电光靛紫扫光进度线（纯 Painter 动态绘制，带 60fps 节流避免无垂直同步空转）
pub fn draw_shimmer_bar(ui: &mut egui::Ui, rect: Rect, active: bool) {
    let p = ui.painter();
    p.rect_filled(rect, Rounding::same(rect.height() * 0.5), CmdPalette::BORDER);
    if !active {
        return;
    }
    let t = ui.input(|i| i.time) as f32;
    let seg = shimmer_segment_rect(rect, t);
    if seg.width() > 1.0 {
        p.rect_filled(seg, Rounding::same(rect.height() * 0.5), CmdPalette::ACCENT);
        let core = seg.shrink2(Vec2::new(seg.width() * 0.28, 0.0));
        if core.width() > 1.0 {
            p.rect_filled(
                core,
                Rounding::same(rect.height() * 0.5),
                CmdPalette::ACCENT_HOVER,
            );
        }
    }
    ui.ctx().request_repaint_after(Duration::from_millis(16));
}
