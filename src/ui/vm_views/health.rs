use super::ui_centered_status_placeholder;
use crate::app::VmraCompanionApp;
use crate::i18n::{self, tr};
use crate::ui::theme::{
    draw_galley_left_centered, draw_icon, health_level_style, primary_btn, secondary_btn,
    status_pill, CmdIcon, CmdPalette,
};
use eframe::egui;

/// 7 项 RemoteApp 环境深度检测与一键修复视图
pub fn ui_vm_health(
    app: &mut VmraCompanionApp,
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    vm_id: &str,
) {
    let vm_busy = app.is_vm_busy(vm_id);
    let mut action: Option<bool> = None; // Some(true) = auto_fix, Some(false) = check

    let has_items = app
        .health_by_vm
        .get(vm_id)
        .map(|v| !v.is_empty())
        .unwrap_or(false);

    if !has_items {
        if ui_centered_status_placeholder(
            ui,
            48.0,
            vm_busy,
            tr(
                "正在检测虚拟机环境与 RemoteApp 配置...",
                "Running RemoteApp environment diagnostics...",
            ),
            tr(
                "尚未执行环境检测（支持 Win7 ~ Win11 / WinServer）",
                "Health check not run yet (supports Windows 7 ~ 11 / Server)",
            ),
            CmdIcon::Health,
            tr("开始检测", "Run Check"),
            true,
        ) {
            app.run_health(false, ctx.clone());
        }
        return;
    }

    let rdp_port = app
        .store
        .vms
        .iter()
        .find(|v| v.id == vm_id)
        .map(|v| v.rdp_port)
        .unwrap_or(crate::model::DEFAULT_RDP_PORT);

    if let Some(items) = app.health_by_vm.get(vm_id) {
        let ok_cnt = items.iter().filter(|x| x.level == "ok").count();
        let issue_cnt = items.len().saturating_sub(ok_cnt);

        ui.horizontal(|ui| {
            if issue_cnt == 0 {
                status_pill(
                    ui,
                    &if i18n::is_en() {
                        format!("{}/{} Passed", ok_cnt, items.len())
                    } else {
                        format!("{}/{} 全部通过", ok_cnt, items.len())
                    },
                    CmdPalette::GREEN,
                    CmdPalette::GREEN_SOFT,
                );
            } else {
                status_pill(
                    ui,
                    &if i18n::is_en() {
                        format!("{} Issue(s) Found", issue_cnt)
                    } else {
                        format!("发现 {} 项需处理", issue_cnt)
                    },
                    CmdPalette::AMBER,
                    CmdPalette::AMBER_SOFT,
                );
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if issue_cnt > 0
                    && primary_btn(
                        ui,
                        Some(CmdIcon::Health),
                        tr("一键修复全部问题", "Auto-Fix All Issues"),
                        !vm_busy,
                        false,
                    )
                    .clicked()
                {
                    action = Some(true);
                }
                if secondary_btn(
                    ui,
                    Some(CmdIcon::Sync),
                    tr("重新检测", "Re-check"),
                    !vm_busy,
                    false,
                )
                .clicked()
                {
                    action = Some(false);
                }
            });
        });
        ui.add_space(10.0);

        let scroll_w = ui.available_width();
        egui::ScrollArea::vertical()
            .id_salt(("cmd_health_list", vm_id))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let full_w = (scroll_w - 4.0).max(320.0);
                ui.set_width(full_w);
                for (idx, item) in items.iter().enumerate() {
                    let (badge_txt, fg, bg) = health_level_style(&item.level);
                    let ic = if item.level == "ok" {
                        CmdIcon::Check
                    } else {
                        CmdIcon::Alert
                    };

                    egui::Frame::none()
                        .fill(CmdPalette::SURFACE)
                        .stroke(egui::Stroke::new(1.0_f32, CmdPalette::BORDER))
                        .rounding(8.0_f32)
                        .inner_margin(egui::Margin::symmetric(14.0, 11.0))
                        .show(ui, |ui| {
                            let card_w = (full_w - 30.0).max(260.0);
                            ui.set_width(card_w);

                            let icon_col_w = 28.0_f32;
                            let icon_gap = 12.0_f32;
                            let pill_col_w = 66.0_f32;
                            let pill_gap = 10.0_f32;
                            let body_w = (card_w - icon_col_w - icon_gap - pill_col_w - pill_gap)
                                .max(140.0);

                            let (item_title, item_detail) =
                                i18n::localize_health_item(item, rdp_port);
                            let num_galley = ui.painter().layout_no_wrap(
                                format!("{:02}", idx + 1),
                                egui::FontId::monospace(11.0),
                                CmdPalette::TEXT_3,
                            );
                            let title_galley = ui.painter().layout_no_wrap(
                                item_title.into_owned(),
                                egui::FontId::proportional(13.0),
                                CmdPalette::TEXT_1,
                            );
                            let detail_galley = ui.painter().layout(
                                item_detail.into_owned(),
                                egui::FontId::proportional(11.5),
                                CmdPalette::TEXT_2,
                                body_w,
                            );
                            let title_line_h = title_galley.size().y.max(17.0);
                            let detail_h = detail_galley.size().y;
                            let text_block_h = title_line_h + 3.0 + detail_h;
                            let row_h = text_block_h.max(32.0);

                            let (row_r, _) = ui.allocate_exact_size(
                                egui::vec2(card_w, row_h),
                                egui::Sense::hover(),
                            );

                            let ir = egui::Rect::from_center_size(
                                egui::pos2(row_r.min.x + icon_col_w * 0.5, row_r.center().y),
                                egui::vec2(28.0, 28.0),
                            );
                            ui.painter().rect(
                                ir,
                                egui::Rounding::same(7.0),
                                bg,
                                egui::Stroke::new(
                                    1.0_f32,
                                    egui::Color32::from_rgba_unmultiplied(
                                        fg.r(),
                                        fg.g(),
                                        fg.b(),
                                        80,
                                    ),
                                ),
                            );
                            draw_icon(ui.painter(), ir.center(), 13.5, ic, fg);

                            let body_x = row_r.min.x + icon_col_w + icon_gap;
                            let body_top = row_r.center().y - text_block_h * 0.5;
                            let title_cy = body_top + title_line_h * 0.5;
                            let num_w = num_galley.size().x;
                            let body_clip = egui::Rect::from_min_size(
                                egui::pos2(body_x, row_r.min.y),
                                egui::vec2(body_w, row_r.height()),
                            );
                            let body_painter = ui.painter().with_clip_rect(body_clip);
                            draw_galley_left_centered(
                                &body_painter,
                                body_x,
                                title_cy,
                                num_galley,
                                CmdPalette::TEXT_3,
                            );
                            draw_galley_left_centered(
                                &body_painter,
                                body_x + num_w + 6.0,
                                title_cy,
                                title_galley,
                                CmdPalette::TEXT_1,
                            );
                            body_painter.galley(
                                egui::pos2(body_x, body_top + title_line_h + 3.0),
                                detail_galley,
                                CmdPalette::TEXT_2,
                            );

                            let right_r = egui::Rect::from_min_max(
                                egui::pos2(row_r.max.x - pill_col_w, row_r.min.y),
                                row_r.max,
                            );
                            let mut right_ui = ui.new_child(
                                egui::UiBuilder::new()
                                    .max_rect(right_r)
                                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
                            );
                            status_pill(&mut right_ui, badge_txt, fg, bg);
                        });
                    ui.add_space(6.0);
                }
            });
    }

    if let Some(auto_fix) = action {
        app.run_health(auto_fix, ctx.clone());
    }
}
