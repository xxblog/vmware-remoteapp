use super::palette::{blend_color32, CmdPalette};
use super::widgets::draw_galley_centered;
use egui::{Color32, Pos2, Rect, Rounding, Stroke, Vec2};

#[derive(Clone, Copy)]
pub enum CmdIcon {
    AllApps,
    Search,
    Play,
    WindowPlay,
    Suspend,
    Stop,
    ForceOff,
    Restart,
    Sync,
    Plus,
    Health,
    Desktop,
    RdpRemote,
    VmwareConsole,
    Settings,
    RailToggle,
    Inspector,
    ViewList,
    ViewGrid,
    Terminal,
    Shortcut,
    Edit,
    Copy,
    Trash,
    SortAsc,
    SortDesc,
    More,
    Close,
    Check,
    Alert,
    MultiSelect,
    ChevronDown,
    Undo,
    Pin,
}

#[inline]
fn pt(c: Pos2, u: f32, dx: f32, dy: f32) -> Pos2 {
    Pos2::new(c.x + dx * u, c.y + dy * u)
}

fn draw_segments(
    p: &egui::Painter,
    c: Pos2,
    u: f32,
    stroke: Stroke,
    segs: &[(f32, f32, f32, f32)],
) {
    for &(x0, y0, x1, y1) in segs {
        p.line_segment([pt(c, u, x0, y0), pt(c, u, x1, y1)], stroke);
    }
}

/// 绘制精准抗锯齿矢量图标（完全自绘，不依赖 emoji 字体兼容性）
pub fn draw_icon(p: &egui::Painter, c: Pos2, size: f32, icon: CmdIcon, color: Color32) {
    let u = size / 16.0;
    let sw = (1.35 * u).clamp(1.1, 2.0);
    let s = Stroke::new(sw, color);

    match icon {
        CmdIcon::AllApps => {
            let r_out = 6.2 * u;
            let r_in = 2.1 * u;
            let mut pts = [Pos2::ZERO; 8];
            for (i, slot) in pts.iter_mut().enumerate() {
                let ang = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::FRAC_PI_4;
                let r = if i % 2 == 0 { r_out } else { r_in };
                *slot = Pos2::new(c.x + r * ang.cos(), c.y + r * ang.sin());
            }
            for i in 0..4 {
                let a = pts[i * 2];
                let b = pts[(i * 2 + 1) % 8];
                let d = pts[(i * 2 + 7) % 8];
                p.add(egui::Shape::convex_polygon(
                    vec![c, d, a, b],
                    color,
                    Stroke::NONE,
                ));
            }
        }
        CmdIcon::Search => {
            let cc = pt(c, u, -1.2, -1.2);
            p.circle_stroke(cc, 4.4 * u, s);
            p.line_segment(
                [pt(cc, u, 3.2, 3.2), pt(c, u, 5.8, 5.8)],
                Stroke::new(sw + 0.25, color),
            );
        }
        CmdIcon::Play => {
            p.add(egui::Shape::convex_polygon(
                vec![pt(c, u, -3.6, -5.2), pt(c, u, -3.6, 5.2), pt(c, u, 5.4, 0.0)],
                color,
                Stroke::NONE,
            ));
        }
        CmdIcon::WindowPlay => {
            let r = Rect::from_center_size(c, Vec2::new(12.0 * u, 9.6 * u));
            p.rect_stroke(r, 1.8 * u, s);
            p.line_segment(
                [
                    Pos2::new(r.min.x, r.min.y + 2.8 * u),
                    Pos2::new(r.max.x, r.min.y + 2.8 * u),
                ],
                Stroke::new(1.0_f32, color),
            );
            p.add(egui::Shape::convex_polygon(
                vec![pt(c, u, -1.5, -0.6), pt(c, u, -1.5, 3.2), pt(c, u, 2.4, 1.3)],
                color,
                Stroke::NONE,
            ));
        }
        CmdIcon::Suspend => {
            for dx in [-4.2_f32, 1.4] {
                p.rect_filled(
                    Rect::from_min_size(pt(c, u, dx, -4.8), Vec2::new(2.8 * u, 9.6 * u)),
                    1.0 * u,
                    color,
                );
            }
        }
        CmdIcon::Stop => {
            p.rect_filled(
                Rect::from_center_size(c, Vec2::new(8.6 * u, 8.6 * u)),
                1.6 * u,
                color,
            );
        }
        CmdIcon::ForceOff => {
            let pts = [
                pt(c, u, 0.8, -6.0),
                pt(c, u, -4.2, 0.6),
                pt(c, u, -0.2, 0.6),
                pt(c, u, -1.4, 6.0),
                pt(c, u, 4.2, -0.8),
                pt(c, u, 0.2, -0.8),
            ];
            for i in 0..pts.len() {
                p.line_segment([pts[i], pts[(i + 1) % pts.len()]], s);
            }
        }
        CmdIcon::Restart => {
            let rad = 4.9 * u;
            let segs = 14usize;
            let start_ang = -0.35_f32;
            let end_ang = std::f32::consts::TAU - 1.25;
            let mut pts = Vec::with_capacity(segs + 1);
            for i in 0..=segs {
                let t = i as f32 / segs as f32;
                let a = start_ang + (end_ang - start_ang) * t;
                pts.push(Pos2::new(c.x + rad * a.cos(), c.y + rad * a.sin()));
            }
            p.add(egui::Shape::line(pts, s));
            let tip = Pos2::new(c.x + rad * end_ang.cos(), c.y + rad * end_ang.sin());
            p.line_segment([tip, pt(tip, u, -3.2, -0.6)], s);
            p.line_segment([tip, pt(tip, u, 0.4, -3.4)], s);
        }
        CmdIcon::Sync => {
            draw_segments(
                p,
                c,
                u,
                s,
                &[
                    (-5.2, -2.4, 5.2, -2.4),
                    (2.4, -5.0, 5.2, -2.4),
                    (-5.2, 2.4, 5.2, 2.4),
                    (-2.4, 5.0, -5.2, 2.4),
                ],
            );
        }
        CmdIcon::Plus => {
            draw_segments(p, c, u, s, &[(-4.8, 0.0, 4.8, 0.0), (0.0, -4.8, 0.0, 4.8)]);
        }
        CmdIcon::Health => {
            let shield = vec![
                pt(c, u, 0.0, -6.0),
                pt(c, u, 5.0, -3.8),
                pt(c, u, 4.5, 1.8),
                pt(c, u, 0.0, 6.0),
                pt(c, u, -4.5, 1.8),
                pt(c, u, -5.0, -3.8),
            ];
            p.add(egui::Shape::closed_line(shield, s));
            draw_segments(p, c, u, s, &[(-2.2, 0.0, -0.5, 1.8), (-0.5, 1.8, 2.5, -1.6)]);
        }
        CmdIcon::Desktop => {
            let mon = Rect::from_center_size(pt(c, u, 0.0, -1.4), Vec2::new(11.6 * u, 8.2 * u));
            p.rect_stroke(mon, 1.8 * u, s);
            p.line_segment([Pos2::new(c.x, mon.max.y), pt(c, u, 0.0, 5.2)], s);
            draw_segments(p, c, u, s, &[(-3.4, 5.2, 3.4, 5.2)]);
        }
        CmdIcon::RdpRemote => {
            // 远程投屏 / RDP 连接（屏幕框 + 左下信号波，与纯显示器图标区分）
            let frame = vec![
                pt(c, u, -5.6, -1.6),
                pt(c, u, -5.6, -4.6),
                pt(c, u, 5.6, -4.6),
                pt(c, u, 5.6, 4.6),
                pt(c, u, 1.0, 4.6),
            ];
            p.add(egui::Shape::line(frame, s));
            let origin = pt(c, u, -5.4, 4.6);
            p.circle_filled(origin, 1.15 * u, color);
            for rad in [3.1_f32, 5.5] {
                let segs = 7usize;
                let mut arc = Vec::with_capacity(segs + 1);
                for i in 0..=segs {
                    let a = -std::f32::consts::FRAC_PI_2 * (i as f32 / segs as f32);
                    arc.push(Pos2::new(
                        origin.x + rad * u * a.cos(),
                        origin.y + rad * u * a.sin(),
                    ));
                }
                p.add(egui::Shape::line(arc, Stroke::new((sw * 0.92).max(1.05), color)));
            }
        }
        CmdIcon::VmwareConsole => {
            // VMware 互锁双圆角方框（与「窗口开机」完全区分）
            let b1 = Rect::from_center_size(pt(c, u, -1.9, -1.9), Vec2::splat(7.4 * u));
            let b2 = Rect::from_center_size(pt(c, u, 1.9, 1.9), Vec2::splat(7.4 * u));
            p.rect_stroke(b1, 1.7 * u, s);
            p.rect_stroke(b2, 1.7 * u, s);
        }
        CmdIcon::Settings => {
            p.circle_stroke(c, 4.2 * u, s);
            p.circle_stroke(c, 1.85 * u, Stroke::new(sw * 0.9, color));
            let tooth_s = Stroke::new((1.75 * u).clamp(1.3, 2.2), color);
            for i in 0..8 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_4;
                let (ca, sa) = (ang.cos(), ang.sin());
                p.line_segment(
                    [
                        Pos2::new(c.x + 4.0 * u * ca, c.y + 4.0 * u * sa),
                        Pos2::new(c.x + 5.9 * u * ca, c.y + 5.9 * u * sa),
                    ],
                    tooth_s,
                );
            }
        }
        CmdIcon::RailToggle | CmdIcon::Inspector => {
            let r = Rect::from_center_size(c, Vec2::new(12.4 * u, 10.6 * u));
            p.rect_stroke(r, 2.0 * u, s);
            let x = if matches!(icon, CmdIcon::RailToggle) {
                r.min.x + 4.2 * u
            } else {
                r.max.x - 4.2 * u
            };
            p.line_segment([Pos2::new(x, r.min.y), Pos2::new(x, r.max.y)], s);
        }
        CmdIcon::ViewList => {
            for dy in [-3.4_f32, 0.0, 3.4] {
                p.circle_filled(pt(c, u, -4.6, dy), 1.1 * u, color);
                draw_segments(p, c, u, s, &[(-1.8, dy, 5.4, dy)]);
            }
        }
        CmdIcon::ViewGrid => {
            let gs = Stroke::new(sw * 0.9, color);
            for dx in [-3.0_f32, 3.0] {
                for dy in [-3.0_f32, 3.0] {
                    p.rect_stroke(
                        Rect::from_center_size(pt(c, u, dx, dy), Vec2::new(4.2 * u, 4.2 * u)),
                        1.1 * u,
                        gs,
                    );
                }
            }
        }
        CmdIcon::Terminal => {
            let r = Rect::from_center_size(c, Vec2::new(12.4 * u, 10.4 * u));
            p.rect_stroke(r, 2.0 * u, s);
            draw_segments(
                p,
                c,
                u,
                s,
                &[(-3.4, -2.0, -1.0, 0.0), (-1.0, 0.0, -3.4, 2.0), (0.6, 2.0, 3.6, 2.0)],
            );
        }
        CmdIcon::Shortcut => {
            let r = Rect::from_center_size(pt(c, u, -1.0, 1.0), Vec2::new(9.2 * u, 9.2 * u));
            p.rect_stroke(r, 1.8 * u, s);
            draw_segments(
                p,
                c,
                u,
                s,
                &[(-0.6, 0.6, 5.4, -5.4), (1.4, -5.4, 5.4, -5.4), (5.4, -5.4, 5.4, -1.4)],
            );
        }
        CmdIcon::Edit => {
            draw_segments(p, c, u, Stroke::new(sw + 0.4, color), &[(-4.4, 4.4, 4.0, -4.0)]);
            draw_segments(p, c, u, Stroke::new(1.1 * u, color), &[(-5.2, 5.2, 5.2, 5.2)]);
        }
        CmdIcon::Copy => {
            let back = Rect::from_center_size(pt(c, u, -1.8, -1.8), Vec2::new(7.4 * u, 8.6 * u));
            let front = Rect::from_center_size(pt(c, u, 1.8, 1.8), Vec2::new(7.4 * u, 8.6 * u));
            p.rect_stroke(back, 1.4 * u, Stroke::new(sw * 0.85, color));
            p.rect_filled(front, 1.4 * u, CmdPalette::SURFACE);
            p.rect_stroke(front, 1.4 * u, s);
        }
        CmdIcon::Trash => {
            draw_segments(p, c, u, s, &[(-5.0, -3.6, 5.0, -3.6), (-2.0, -5.4, 2.0, -5.4)]);
            let body = Rect::from_min_max(pt(c, u, -3.8, -3.4), pt(c, u, 3.8, 5.4));
            p.rect_stroke(body, 1.4 * u, s);
        }
        CmdIcon::SortAsc | CmdIcon::SortDesc => {
            let dir = if matches!(icon, CmdIcon::SortAsc) { -1.0 } else { 1.0 };
            let ty = dir * 4.6;
            draw_segments(
                p,
                c,
                u,
                s,
                &[
                    (-3.2, -4.6, -3.2, 4.6),
                    (-3.2, ty, -5.6, ty - dir * 2.6),
                    (-3.2, ty, -0.8, ty - dir * 2.6),
                    (0.8, -3.4, 3.8, -3.4),
                    (0.8, 0.0, 5.4, 0.0),
                    (0.8, 3.4, 6.8, 3.4),
                ],
            );
        }
        CmdIcon::More => {
            for dx in [-4.0_f32, 0.0, 4.0] {
                p.circle_filled(pt(c, u, dx, 0.0), 1.3 * u, color);
            }
        }
        CmdIcon::Close => {
            draw_segments(p, c, u, s, &[(-4.0, -4.0, 4.0, 4.0), (4.0, -4.0, -4.0, 4.0)]);
        }
        CmdIcon::Check => {
            draw_segments(
                p,
                c,
                u,
                Stroke::new(sw + 0.3, color),
                &[(-4.5, 0.2, -1.2, 3.6), (-1.2, 3.6, 5.0, -3.6)],
            );
        }
        CmdIcon::Alert => {
            p.circle_stroke(c, 5.6 * u, s);
            draw_segments(p, c, u, Stroke::new(sw + 0.2, color), &[(0.0, -3.0, 0.0, 0.8)]);
            p.circle_filled(pt(c, u, 0.0, 3.0), 1.0 * u, color);
        }
        CmdIcon::MultiSelect => {
            let b1 = Rect::from_center_size(pt(c, u, -3.6, -3.0), Vec2::new(4.2 * u, 4.2 * u));
            p.rect_stroke(b1, 1.0 * u, Stroke::new(sw * 0.9, color));
            let b2 = Rect::from_center_size(pt(c, u, -3.6, 3.2), Vec2::new(4.2 * u, 4.2 * u));
            p.rect_filled(b2, 1.0 * u, color);
            draw_segments(p, c, u, s, &[(0.6, -3.0, 5.8, -3.0), (0.6, 3.2, 5.8, 3.2)]);
        }
        CmdIcon::ChevronDown => {
            draw_segments(p, c, u, s, &[(-4.2, -1.8, 0.0, 2.4), (0.0, 2.4, 4.2, -1.8)]);
        }
        CmdIcon::Undo => {
            draw_segments(p, c, u, s, &[(-5.0, -1.4, -2.0, -4.4), (-5.0, -1.4, -2.0, 1.6)]);
            let pts = vec![
                pt(c, u, -4.4, -1.4),
                pt(c, u, 1.8, -1.4),
                pt(c, u, 4.4, 0.2),
                pt(c, u, 4.8, 2.6),
                pt(c, u, 3.0, 4.6),
                pt(c, u, -1.2, 4.6),
            ];
            p.add(egui::Shape::line(pts, s));
        }
        CmdIcon::Pin => {
            let r_out = 6.2 * u;
            let r_in = 2.75 * u;
            let mut pts = Vec::with_capacity(10);
            for i in 0..10 {
                let angle = -std::f32::consts::FRAC_PI_2 + (i as f32) * std::f32::consts::PI / 5.0;
                let r = if i % 2 == 0 { r_out } else { r_in };
                pts.push(Pos2::new(c.x + r * angle.cos(), c.y + r * angle.sin()));
            }
            p.add(egui::Shape::closed_line(pts, s));
        }
    }
}

/// 纯函数：计算应用首字占位图标的展示字形与语义色（可单测）
pub(super) fn app_placeholder_spec(app_name: &str) -> (String, Color32, Color32) {
    let ch = app_name
        .chars()
        .find(|c| !c.is_whitespace())
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "A".into());
    let hash: usize = app_name
        .bytes()
        .fold(0usize, |acc, b| acc.wrapping_add(b as usize));
    const PALETTE: [(Color32, Color32); 5] = [
        (Color32::from_rgb(38, 48, 86), Color32::from_rgb(129, 140, 248)),
        (Color32::from_rgb(24, 60, 56), Color32::from_rgb(52, 211, 153)),
        (Color32::from_rgb(56, 38, 82), Color32::from_rgb(192, 132, 252)),
        (Color32::from_rgb(68, 48, 28), Color32::from_rgb(251, 191, 36)),
        (Color32::from_rgb(28, 56, 78), Color32::from_rgb(56, 189, 248)),
    ];
    let (bg, fg) = PALETTE[hash % PALETTE.len()];
    (ch, bg, fg)
}

/// 高质感圆角应用首字占位徽标
pub fn draw_app_placeholder_icon(p: &egui::Painter, rect: Rect, app_name: &str) {
    let (ch, bg, fg) = app_placeholder_spec(app_name);
    let rounding = (rect.height() * 0.24).clamp(5.0, 10.0);
    p.rect(
        rect,
        Rounding::same(rounding),
        bg,
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(fg.r(), fg.g(), fg.b(), 85)),
    );
    p.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        ch,
        egui::FontId::proportional((rect.height() * 0.46).clamp(11.0, 20.0)),
        fg,
    );
}

/// 公共绘制：优先绘制应用已缓存原生图标纹理，未就绪时回退首字圆角占位徽标
pub fn draw_app_icon_or_placeholder(
    ui: &mut egui::Ui,
    size: f32,
    tex: Option<egui::TextureId>,
    app_name: &str,
) {
    if let Some(tid) = tex {
        ui.image(egui::load::SizedTexture::new(tid, [size, size]));
    } else {
        let (ir, _) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
        draw_app_placeholder_icon(ui.painter(), ir, app_name);
    }
}

/// 精致五角星收藏图标（栈数组零堆分配预计算顶点）
pub(super) fn draw_pin_badge(p: &egui::Painter, center: Pos2, pinned: bool, hovered: bool) {
    let col = if pinned {
        CmdPalette::AMBER
    } else if hovered {
        CmdPalette::TEXT_1
    } else {
        CmdPalette::TEXT_3
    };
    let r_out = 8.4_f32;
    let r_in = 3.7_f32;
    let mut pts = [Pos2::ZERO; 10];
    for (i, slot) in pts.iter_mut().enumerate() {
        let angle = -std::f32::consts::FRAC_PI_2 + (i as f32) * std::f32::consts::PI / 5.0;
        let r = if i % 2 == 0 { r_out } else { r_in };
        *slot = Pos2::new(center.x + r * angle.cos(), center.y + r * angle.sin());
    }
    if pinned {
        for i in 0..5 {
            let a = pts[i * 2];
            let b = pts[(i * 2 + 1) % 10];
            let c = pts[(i * 2 + 9) % 10];
            p.add(egui::Shape::convex_polygon(
                vec![center, c, a, b],
                col,
                Stroke::NONE,
            ));
        }
    } else {
        p.add(egui::Shape::closed_line(pts.to_vec(), Stroke::new(1.45_f32, col)));
    }
}

/// 绘制高辨识度虚拟机自定义图标（支持自定义圆角图片、背景色与文字，适配窄轨/宽轨/设置/弹窗预览）
#[allow(clippy::too_many_arguments)]
pub fn draw_vm_badge_square(
    ui: &egui::Ui,
    rect: Rect,
    text: &str,
    rgb: (u8, u8, u8),
    image_tex: Option<egui::TextureId>,
    active: bool,
    hovered: bool,
) {
    let rounding = (rect.height() * 0.24).clamp(6.0, 11.0);
    let p = ui.painter();
    let base = Color32::from_rgb(rgb.0, rgb.1, rgb.2);

    if let Some(tid) = image_tex {
        egui::Image::new(egui::load::SizedTexture::new(tid, rect.size()))
            .rounding(Rounding::same(rounding))
            .paint_at(ui, rect);
        let stroke = if active {
            Stroke::new(1.5_f32, Color32::WHITE)
        } else if hovered {
            Stroke::new(1.2_f32, CmdPalette::ACCENT_HOVER)
        } else {
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 35))
        };
        p.rect_stroke(rect, Rounding::same(rounding), stroke);
        return;
    }

    let (fill_ratio, stroke_w, stroke_alpha, txt_target, txt_ratio) = if active {
        (0.30, 1.25_f32, 215u8, Color32::from_rgb(255, 255, 255), 0.22)
    } else if hovered {
        (0.22, 1.0_f32, 150u8, Color32::from_rgb(245, 245, 245), 0.38)
    } else {
        (0.15, 1.0_f32, 88u8, Color32::from_rgb(225, 225, 225), 0.48)
    };
    let bg = blend_color32(base, CmdPalette::SURFACE, fill_ratio);
    let stroke = Stroke::new(
        stroke_w,
        Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), stroke_alpha),
    );
    p.rect(rect, Rounding::same(rounding), bg, stroke);

    let char_cnt = text.chars().count();
    let is_ascii = text.is_ascii();
    let font_sz = if is_ascii {
        let ratio = match char_cnt {
            0..=2 => 0.34,
            3 => 0.30,
            _ => 0.25,
        };
        (rect.height() * ratio).clamp(9.5, 16.0)
    } else {
        let ratio = if char_cnt <= 1 { 0.42 } else { 0.31 };
        (rect.height() * ratio).clamp(10.0, 17.0)
    };
    let font = if is_ascii {
        egui::FontId::monospace(font_sz)
    } else {
        egui::FontId::proportional(font_sz)
    };
    let txt_col = blend_color32(base, txt_target, txt_ratio);
    let g = p.layout_no_wrap(text.to_string(), font, txt_col);
    draw_galley_centered(p, rect, g, txt_col);
}

/// 直接复用编译期 `build.rs` 渲染的 32×32 4×4 超采样矢量品牌图标，保证 PE / 托盘 / 窗口标题栏 100% 视觉一致
pub fn generate_window_icon() -> egui::IconData {
    const ICON_32_RGBA: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/vmra_window_icon_32.rgba"));
    egui::IconData {
        rgba: ICON_32_RGBA.to_vec(),
        width: 32,
        height: 32,
    }
}
