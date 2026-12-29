use crate::app::{
    ActiveTab, ConfirmAction, EditAppModal, EditVmBadgeModal, LogEntry, LogLevel, VmSubView,
    VmraCompanionApp,
};
use crate::i18n::{self, tr};
use crate::model::{
    effective_vm_badge_text_parts, parse_hex_rgb, PublishedApp, VM_BADGE_PALETTE,
};
use crate::ui::theme::{
    danger_btn, draw_icon, draw_vm_badge_square, ghost_icon_btn, hint_text, icon_badge_box,
    kbd_cap, meta_badge, primary_btn, secondary_btn, CmdIcon, CmdPalette,
    BOTTOM_STATUS_BAR_HEIGHT, LOG_DRAWER_DEFAULT_HEIGHT,
};
use crate::vmware_bridge::VmPowerAction;
use crate::{store, win_api};
use eframe::egui;
use std::collections::{HashSet, VecDeque};

const IMAGE_PICKER_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "bmp", "ico", "gif"];

/// 底部极简命令状态栏 + 可展开历史操作日志抽屉
pub fn ui_bottom_bar_and_logs(app: &mut VmraCompanionApp, ctx: &egui::Context) {
    let any_busy = app.is_any_busy();
    if app.show_log_drawer {
        ui_log_drawer(app, ctx);
    }
    ui_status_bar(app, ctx, any_busy);
}

fn format_logs_for_clipboard(logs: &VecDeque<LogEntry>) -> String {
    let mut out = String::with_capacity(logs.len().saturating_mul(64));
    for (idx, l) in logs.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let tag = match l.level {
            LogLevel::Info => "INFO",
            LogLevel::Success => "OK",
            LogLevel::Warn => "WARN",
            LogLevel::Error => "ERR",
        };
        use std::fmt::Write;
        let _ = write!(out, "[{}] [{}] {}", l.time_label, tag, l.message);
    }
    out
}

fn ui_log_drawer(app: &mut VmraCompanionApp, ctx: &egui::Context) {
    let panel_resp = egui::TopBottomPanel::bottom("cmd_log_drawer")
        .resizable(true)
        .default_height(LOG_DRAWER_DEFAULT_HEIGHT)
        .height_range(100.0..=320.0)
        .frame(
            egui::Frame::none()
                .fill(CmdPalette::RAIL)
                .inner_margin(egui::Margin::symmetric(14.0, 8.0)),
        )
        .show(ctx, |ui| {
            let r = ui.clip_rect();
            ui.painter().line_segment(
                [
                    egui::pos2(r.min.x, r.min.y + 0.5),
                    egui::pos2(r.max.x, r.min.y + 0.5),
                ],
                egui::Stroke::new(1.0_f32, CmdPalette::BORDER_STRONG),
            );
            ui.horizontal(|ui| {
                let (ir, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
                draw_icon(
                    ui.painter(),
                    ir.center(),
                    13.5,
                    CmdIcon::Terminal,
                    CmdPalette::ACCENT_HOVER,
                );
                ui.label(
                    egui::RichText::new(if app.logs.is_empty() {
                        tr("操作日志", "Activity Log").to_string()
                    } else {
                        format!("{} ({})", tr("操作日志", "Activity Log"), app.logs.len())
                    })
                    .size(12.0)
                    .strong()
                    .color(CmdPalette::TEXT_1),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ghost_icon_btn(
                        ui,
                        CmdIcon::Close,
                        tr("收起日志抽屉", "Hide Log Drawer"),
                        true,
                        false,
                    )
                    .clicked()
                    {
                        app.show_log_drawer = false;
                    }
                    if !app.logs.is_empty() {
                        if secondary_btn(
                            ui,
                            Some(CmdIcon::Trash),
                            tr("清空", "Clear"),
                            true,
                            false,
                        )
                        .clicked()
                        {
                            app.logs.clear();
                        }
                        if secondary_btn(
                            ui,
                            Some(CmdIcon::Copy),
                            tr("复制全部", "Copy All"),
                            true,
                            false,
                        )
                        .clicked()
                        {
                            let all = format_logs_for_clipboard(&app.logs);
                            app.copy_text_with_log(
                                ctx,
                                all,
                                tr("已复制全部操作日志到剪贴板", "Copied all logs to clipboard"),
                            );
                        }
                    }
                });
            });
            ui.add_space(6.0);
            if app.logs.is_empty() {
                ui.centered_and_justified(|ui| {
                    ui.label(
                        egui::RichText::new(tr("暂无操作日志", "No activity logs yet"))
                            .size(12.0)
                            .color(CmdPalette::TEXT_3),
                    );
                });
            } else {
                let log_scroll_w = ui.available_width();
                egui::ScrollArea::vertical()
                    .id_salt("cmd_log_scroll")
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        let inner_w = (log_scroll_w - 8.0).max(200.0);
                        ui.set_width(inner_w);
                        for entry in &app.logs {
                            let (tag, fg, bg) = match entry.level {
                                LogLevel::Info => (
                                    tr("信息", "INFO"),
                                    CmdPalette::TEXT_2,
                                    CmdPalette::SURFACE,
                                ),
                                LogLevel::Success => (
                                    tr("成功", "OK"),
                                    CmdPalette::GREEN,
                                    CmdPalette::GREEN_SOFT,
                                ),
                                LogLevel::Warn => (
                                    tr("警告", "WARN"),
                                    CmdPalette::AMBER,
                                    CmdPalette::AMBER_SOFT,
                                ),
                                LogLevel::Error => (
                                    tr("错误", "ERR"),
                                    CmdPalette::RED,
                                    CmdPalette::RED_SOFT,
                                ),
                            };
                            ui.horizontal_top(|ui| {
                                ui.set_width(inner_w);
                                ui.spacing_mut().item_spacing.x = 6.0;
                                ui.label(
                                    egui::RichText::new(&entry.time_label)
                                        .monospace()
                                        .size(10.5)
                                        .color(CmdPalette::TEXT_3),
                                );
                                meta_badge(ui, tag, fg, bg);
                                let msg_w = (ui.available_width() - 4.0).max(120.0);
                                ui.allocate_ui_with_layout(
                                    egui::vec2(msg_w, 0.0),
                                    egui::Layout::top_down(egui::Align::LEFT),
                                    |ui| {
                                        ui.set_max_width(msg_w);
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(&entry.message)
                                                    .size(11.5)
                                                    .color(if entry.level == LogLevel::Error {
                                                        CmdPalette::RED
                                                    } else {
                                                        CmdPalette::TEXT_1
                                                    }),
                                            )
                                            .wrap(),
                                        );
                                    },
                                );
                            });
                            ui.add_space(4.0);
                        }
                    });
            }
        });
    app.log_drawer_height = panel_resp.response.rect.height().max(100.0);
}

fn ui_status_bar(app: &mut VmraCompanionApp, ctx: &egui::Context, any_busy: bool) {
    egui::TopBottomPanel::bottom("cmd_statusbar")
        .exact_height(BOTTOM_STATUS_BAR_HEIGHT)
        .frame(
            egui::Frame::none()
                .fill(CmdPalette::RAIL)
                .inner_margin(egui::Margin::symmetric(12.0, 3.0)),
        )
        .show(ctx, |ui| {
            let r = ui.clip_rect();
            ui.painter().line_segment(
                [
                    egui::pos2(r.min.x, r.min.y + 0.5),
                    egui::pos2(r.max.x, r.min.y + 0.5),
                ],
                egui::Stroke::new(1.0_f32, CmdPalette::BORDER),
            );
            ui.horizontal_centered(|ui| {
                if any_busy {
                    ui.add(
                        egui::Spinner::new()
                            .size(12.0)
                            .color(CmdPalette::ACCENT_HOVER),
                    );
                } else {
                    let dot_col = match app.last_status.level {
                        LogLevel::Info => CmdPalette::TEXT_3,
                        LogLevel::Success => CmdPalette::GREEN,
                        LogLevel::Warn => CmdPalette::AMBER,
                        LogLevel::Error => CmdPalette::RED,
                    };
                    let (dr, _) =
                        ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                    ui.painter().circle_filled(dr.center(), 3.2, dot_col);
                }

                let text_col = if any_busy {
                    CmdPalette::ACCENT_HOVER
                } else {
                    match app.last_status.level {
                        LogLevel::Info => CmdPalette::TEXT_2,
                        LogLevel::Success => CmdPalette::TEXT_1,
                        LogLevel::Warn => CmdPalette::AMBER,
                        LogLevel::Error => CmdPalette::RED,
                    }
                };

                let avail_for_msg = (ui.available_width() - 320.0).max(160.0);
                let mut toggle_logs = false;
                ui.allocate_ui_with_layout(
                    egui::vec2(avail_for_msg, 18.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        let msg_resp = ui
                            .add(
                                egui::Label::new(
                                    egui::RichText::new(&app.last_status.message)
                                        .size(11.5)
                                        .color(text_col),
                                )
                                .truncate()
                                .sense(egui::Sense::click()),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_ui(|ui| {
                                ui.label(format!(
                                    "[{}] {}\n{}",
                                    app.last_status.time_label,
                                    app.last_status.message,
                                    tr(
                                        "（点击展开/收起操作日志）",
                                        "(Click to toggle activity log)"
                                    )
                                ));
                            });
                        if msg_resp.clicked() {
                            toggle_logs = true;
                        }
                    },
                );
                if toggle_logs {
                    app.show_log_drawer = !app.show_log_drawer;
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let has_err = app.last_status.level == LogLevel::Error;
                    let log_lbl = if app.show_log_drawer {
                        let base = tr("收起日志", "Hide Logs");
                        if app.logs.is_empty() {
                            base.to_string()
                        } else {
                            format!("{} ({})", base, app.logs.len())
                        }
                    } else {
                        let base = tr("日志", "Logs");
                        if app.logs.is_empty() {
                            base.to_string()
                        } else {
                            format!("{} ({})", base, app.logs.len())
                        }
                    };
                    if ui
                        .add(
                            egui::Button::new(egui::RichText::new(log_lbl).size(11.0).color(
                                if has_err {
                                    CmdPalette::RED
                                } else if app.show_log_drawer {
                                    CmdPalette::ACCENT_HOVER
                                } else {
                                    CmdPalette::TEXT_2
                                },
                            ))
                            .fill(if has_err {
                                CmdPalette::RED_SOFT
                            } else {
                                egui::Color32::TRANSPARENT
                            })
                            .stroke(if has_err {
                                egui::Stroke::new(1.0_f32, CmdPalette::RED)
                            } else {
                                egui::Stroke::NONE
                            })
                            .rounding(5.0_f32),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        app.show_log_drawer = !app.show_log_drawer;
                    }

                    // 快捷键提示严格限定在「有应用的应用启动台」显示，绝不在设置/体检/空页误亮
                    let in_populated_launcher = match &app.active_tab {
                        ActiveTab::AllApps => app.total_published_apps_count() > 0,
                        ActiveTab::Vm(vid) => {
                            app.current_subview(vid) == VmSubView::Apps
                                && app
                                    .store
                                    .vms
                                    .iter()
                                    .find(|v| v.id == *vid)
                                    .map(|v| !v.published_apps.is_empty())
                                    .unwrap_or(false)
                        }
                        _ => false,
                    };
                    if in_populated_launcher && ui.available_width() > 235.0 {
                        ui.label(
                            egui::RichText::new(tr("启动", "Launch"))
                                .size(10.5)
                                .color(CmdPalette::TEXT_3),
                        );
                        kbd_cap(ui, "Enter");
                        ui.label(
                            egui::RichText::new(tr("选择", "Select"))
                                .size(10.5)
                                .color(CmdPalette::TEXT_3),
                        );
                        kbd_cap(ui, "↑↓");
                    }
                });
            });
        });
}

/// 统一模态弹窗壳（暗色半透明遮罩 + 居中圆角窗体），返回是否点击了遮罩要求关闭
fn show_modal_shell(
    ctx: &egui::Context,
    backdrop_id: &str,
    window_id: &str,
    size: egui::Vec2,
    dismiss_on_backdrop: bool,
    add_contents: impl FnOnce(&mut egui::Ui),
) -> bool {
    let screen = ctx.screen_rect();
    let mut backdrop_clicked = false;
    egui::Area::new(egui::Id::new(backdrop_id))
        .order(egui::Order::Middle)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (_, bg_resp) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
            ui.painter()
                .rect_filled(screen, 0.0_f32, egui::Color32::from_black_alpha(165));
            if dismiss_on_backdrop && bg_resp.clicked() {
                backdrop_clicked = true;
            }
        });
    if backdrop_clicked {
        return true;
    }

    egui::Window::new(window_id)
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .fixed_size(size)
        .order(egui::Order::Foreground)
        .frame(
            egui::Frame::window(&ctx.style())
                .fill(CmdPalette::SURFACE)
                .stroke(egui::Stroke::new(1.0_f32, CmdPalette::BORDER_STRONG))
                .rounding(12.0_f32)
                .inner_margin(egui::Margin::same(18.0)),
        )
        .show(ctx, add_contents);
    false
}

/// 危险操作安全确认弹窗（严禁绑定全局 Enter 键防误触强制断电或删应用）
pub fn ui_confirm_modal(app: &mut VmraCompanionApp, ctx: &egui::Context) {
    let Some(action) = app.confirm_dialog.take() else {
        return;
    };

    let (title, body, ok_text) = match &action {
        ConfirmAction::PowerOffHard { vm } => (
            tr("确认强制关闭电源", "Confirm Force Power Off"),
            if i18n::is_en() {
                format!(
                    "Force power off '{}'? Any unsaved data inside the virtual machine may be lost.",
                    vm.name
                )
            } else {
                format!(
                    "确定要对「{}」执行强制断电吗？虚拟机内未保存的数据可能会丢失。",
                    vm.name
                )
            },
            tr("确认强制断电", "Force Power Off"),
        ),
        ConfirmAction::RemoveVm { vm_name, .. } => (
            tr("确认从库中移除虚拟机", "Remove VM from Library"),
            if i18n::is_en() {
                format!(
                    "Remove '{}' from the library? Local .rdp/icon caches and saved RDP credentials will be cleared. Your VM disk files will NOT be deleted.",
                    vm_name
                )
            } else {
                format!(
                    "确定要从库中移除「{}」吗？将同时清理宿主机中的 .rdp / 图标缓存与已存 RDP 凭据，不会删除虚拟机磁盘文件。",
                    vm_name
                )
            },
            tr("确认移除", "Remove"),
        ),
        ConfirmAction::DeleteApps { summary, .. } => (
            tr("确认移除应用", "Remove App"),
            if i18n::is_en() {
                format!(
                    "Remove RemoteApp ({}) from the guest registry and local cache?",
                    summary
                )
            } else {
                format!(
                    "确定要从虚拟机注册表及本地缓存中移除 {} 吗？",
                    summary
                )
            },
            tr("确认移除", "Remove"),
        ),
    };

    let mut confirmed = false;
    let mut cancelled = false;

    let dismissed = show_modal_shell(
        ctx,
        "cmd_confirm_backdrop",
        "cmd_confirm_modal",
        egui::vec2(430.0, 162.0),
        true,
        |ui| {
            ui.horizontal(|ui| {
                icon_badge_box(
                    ui,
                    30.0,
                    8.0,
                    CmdPalette::RED_SOFT,
                    CmdPalette::RED,
                    CmdIcon::Alert,
                    15.0,
                    CmdPalette::RED,
                );
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(title)
                        .size(15.0)
                        .strong()
                        .color(CmdPalette::TEXT_1),
                );
            });
            ui.add_space(10.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(body)
                        .size(12.5)
                        .color(CmdPalette::TEXT_2),
                )
                .wrap(),
            );
            ui.add_space(18.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if danger_btn(ui, None, ok_text, true, true).clicked() {
                    confirmed = true;
                }
                if secondary_btn(ui, None, tr("取消", "Cancel"), true, false).clicked() {
                    cancelled = true;
                }
            });
        },
    );

    if dismissed || cancelled {
        // 已 take，直接丢弃即关闭
    } else if confirmed {
        match action {
            ConfirmAction::PowerOffHard { vm } => {
                app.trigger_power_for_vm(vm, VmPowerAction::PowerOffHard, ctx.clone());
            }
            ConfirmAction::RemoveVm { vm_id, .. } => {
                app.remove_vm_from_library(&vm_id);
            }
            ConfirmAction::DeleteApps { groups, .. } => {
                for (vm_id, aliases) in groups {
                    app.delete_published_batch(vm_id, aliases, ctx.clone());
                }
            }
        }
    } else {
        app.confirm_dialog = Some(action);
    }
}

fn is_edit_app_valid_and_changed(
    modal: &EditAppModal,
    orig: Option<&PublishedApp>,
) -> (bool, bool) {
    let name_t = modal.name.trim();
    let path_t = modal.path.trim();
    let cmd_t = modal.cmdline.trim();
    let is_valid = !name_t.is_empty() && !path_t.is_empty();
    let is_changed = orig
        .map(|o| o.name != name_t || o.path != path_t || o.cmdline != cmd_t)
        .unwrap_or(true);
    (is_valid, is_changed)
}

/// 编辑已发布应用属性弹窗（带非空校验、忙碌态保护与路径变更自动重抓图标）
pub fn ui_edit_app_modal(app: &mut VmraCompanionApp, ctx: &egui::Context) {
    let Some(mut modal) = app.edit_app_modal.take() else {
        return;
    };
    let vm_busy = app.is_vm_busy(&modal.vm_id);

    let mut save = false;
    let mut cancel = false;

    show_modal_shell(
        ctx,
        "cmd_edit_app_backdrop",
        "cmd_edit_app_modal",
        egui::vec2(470.0, 224.0),
        false,
        |ui| {
            ui.horizontal(|ui| {
                icon_badge_box(
                    ui,
                    28.0,
                    7.0,
                    CmdPalette::ACCENT_SOFT,
                    CmdPalette::ACCENT,
                    CmdIcon::Edit,
                    13.5,
                    CmdPalette::ACCENT_HOVER,
                );
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(tr("编辑 RemoteApp 属性", "Edit RemoteApp"))
                        .size(15.0)
                        .strong()
                        .color(CmdPalette::TEXT_1),
                );
            });
            ui.add_space(14.0);

            egui::Grid::new("cmd_edit_app_grid")
                .num_columns(2)
                .spacing([14.0, 10.0])
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(tr("显示名称", "Display Name"))
                            .color(CmdPalette::TEXT_2),
                    );
                    ui.add(egui::TextEdit::singleline(&mut modal.name).desired_width(336.0));
                    ui.end_row();

                    ui.label(
                        egui::RichText::new(tr("程序路径", "Executable"))
                            .color(CmdPalette::TEXT_2),
                    );
                    ui.add(egui::TextEdit::singleline(&mut modal.path).desired_width(336.0));
                    ui.end_row();

                    ui.label(
                        egui::RichText::new(tr("启动参数", "Arguments"))
                            .color(CmdPalette::TEXT_2),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut modal.cmdline)
                            .hint_text(hint_text(tr(
                                "可选，如 --incognito",
                                "Optional, e.g. --incognito",
                            )))
                            .desired_width(336.0),
                    );
                    ui.end_row();
                });

            let orig = app
                .store
                .vms
                .iter()
                .find(|v| v.id == modal.vm_id)
                .and_then(|vm| vm.published_apps.iter().find(|a| a.alias == modal.alias));
            let (is_valid, is_changed) = is_edit_app_valid_and_changed(&modal, orig);

            ui.add_space(16.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if primary_btn(
                    ui,
                    Some(CmdIcon::Check),
                    tr("保存并同步", "Save & Sync"),
                    !vm_busy && is_valid && is_changed,
                    false,
                )
                .clicked()
                {
                    save = true;
                }
                if secondary_btn(ui, None, tr("取消", "Cancel"), true, false).clicked() {
                    cancel = true;
                }
            });
        },
    );

    if cancel {
        // 已 take，直接丢弃
    } else if save {
        let trimmed_name = modal.name.trim().to_string();
        let trimmed_path = modal.path.trim().to_string();
        if trimmed_name.is_empty() || trimmed_path.is_empty() {
            app.edit_app_modal = Some(modal);
            return;
        }
        if let Some(vm) = app.store.vms.iter().find(|v| v.id == modal.vm_id).cloned() {
            let existing = vm.published_apps.iter().find(|a| a.alias == modal.alias);
            let path_changed = existing
                .map(|e| !e.path.eq_ignore_ascii_case(&trimmed_path))
                .unwrap_or(true);
            let mut skip_icons = HashSet::new();
            if !path_changed && store::load_icon_png_bytes(&vm.id, &modal.alias).is_some() {
                skip_icons.insert(modal.alias.clone());
            }
            let updated = PublishedApp {
                alias: modal.alias,
                name: trimmed_name,
                path: trimmed_path,
                icon_png_b64: None,
                pinned: existing.map(|e| e.pinned).unwrap_or(false),
                last_launched_ts: existing.map(|e| e.last_launched_ts).unwrap_or(0),
                cmdline: modal.cmdline.trim().to_string(),
            };
            app.publish_apps_batch_with_opts(vm, vec![updated], skip_icons, ctx.clone());
        }
    } else {
        app.edit_app_modal = Some(modal);
    }
}

fn is_vm_badge_modal_dirty(modal: &EditVmBadgeModal) -> bool {
    let name_changed = modal.vm_name.trim() != modal.orig_name.trim();
    let text_changed = modal.badge_text.trim() != modal.orig_text.trim();
    let color_changed = !modal
        .badge_color
        .trim()
        .eq_ignore_ascii_case(modal.orig_color.trim());
    let image_changed = modal.pending_image_rgba.is_some()
        || (modal.pending_remove_image && modal.orig_has_image);
    name_changed || text_changed || color_changed || image_changed
}

fn is_vm_badge_modal_valid(modal: &EditVmBadgeModal) -> bool {
    !modal.vm_name.trim().is_empty() && parse_hex_rgb(&modal.badge_color).is_some()
}

fn normalize_vm_badge_submission(modal: &EditVmBadgeModal) -> (String, String, String, bool) {
    let norm_name = modal.vm_name.trim().to_string();
    let norm_text: String = modal.badge_text.trim().chars().take(4).collect();
    let norm_color = modal.badge_color.trim().to_ascii_uppercase();
    let final_has_image = if modal.pending_image_rgba.is_some() {
        true
    } else if modal.pending_remove_image {
        false
    } else {
        modal.orig_has_image
    };
    (norm_name, norm_text, norm_color, final_has_image)
}

/// 编辑虚拟机名称与自定义图标弹窗（支持显示名称、文字、10色色板 + 十六进制色 + 随机配色 + 自定义圆角图片）
pub fn ui_edit_vm_badge_modal(app: &mut VmraCompanionApp, ctx: &egui::Context) {
    let Some(mut modal) = app.edit_vm_badge_modal.take() else {
        return;
    };

    // 构造实时预览文字与预览纹理（零 VmRecord 克隆 + GPU 纹理复用）
    let preview_text = if modal.badge_text.trim().is_empty() {
        let live_name = if modal.vm_name.trim().is_empty() {
            modal.orig_name.as_str()
        } else {
            modal.vm_name.trim()
        };
        app.store
            .vms
            .iter()
            .find(|v| v.id == modal.vm_id)
            .map(|v| effective_vm_badge_text_parts("", live_name, &v.os_label))
            .unwrap_or_else(|| "VM".into())
    } else {
        modal.badge_text.trim().chars().take(4).collect()
    };
    let preview_rgb = parse_hex_rgb(&modal.badge_color).unwrap_or((79, 91, 213));
    let preview_tex = if let Some((w, h, ref rgba)) = modal.pending_image_rgba {
        Some(app.icon_tex_vm_badge_preview(ctx, w, h, rgba))
    } else if modal.has_image && !modal.pending_remove_image {
        app.icon_tex_vm_badge(ctx, &modal.vm_id, true)
    } else {
        None
    };
    let has_active_image = preview_tex.is_some();

    let mut save = false;
    let mut cancel = false;
    let mut picked_image_path: Option<std::path::PathBuf> = None;
    let mut clear_preview_tex = false;

    let dismissed = show_modal_shell(
        ctx,
        "cmd_edit_vm_badge_backdrop",
        "cmd_edit_vm_badge_modal",
        egui::vec2(420.0, 326.0),
        true,
        |ui| {
            // 顶部实时效果预览
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let (pr, _) = ui.allocate_exact_size(egui::vec2(46.0, 46.0), egui::Sense::hover());
                draw_vm_badge_square(
                    ui,
                    pr,
                    &preview_text,
                    preview_rgb,
                    preview_tex,
                    true,
                    false,
                );
                let dot_c = egui::pos2(pr.max.x - 3.5, pr.max.y - 3.5);
                ui.painter().circle_filled(dot_c, 5.2, CmdPalette::SURFACE);
                ui.painter().circle_filled(dot_c, 3.5, CmdPalette::GREEN);

                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.label(
                        egui::RichText::new(tr("编辑虚拟机名称与图标", "Edit VM Name & Icon"))
                            .size(15.0)
                            .strong()
                            .color(CmdPalette::TEXT_1),
                    );
                    let header_name = if modal.vm_name.trim().is_empty() {
                        modal.orig_name.as_str()
                    } else {
                        modal.vm_name.trim()
                    };
                    ui.label(
                        egui::RichText::new(header_name)
                            .size(12.0)
                            .color(CmdPalette::TEXT_3),
                    );
                });
            });

            ui.add_space(16.0);

            egui::Grid::new("cmd_edit_vm_badge_grid")
                .num_columns(2)
                .spacing([14.0, 12.0])
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(tr("显示名称", "Display Name"))
                            .color(CmdPalette::TEXT_2),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut modal.vm_name)
                            .hint_text(hint_text(tr(
                                "输入虚拟机显示名称（不能为空）",
                                "Enter VM display name (required)",
                            )))
                            .desired_width(276.0),
                    );
                    ui.end_row();

                    ui.label(
                        egui::RichText::new(tr("图标文字", "Badge Text"))
                            .color(CmdPalette::TEXT_2),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut modal.badge_text)
                            .hint_text(hint_text(tr(
                                "留空按名称自动生成（最多 4 字）",
                                "Auto-derived from name if empty (max 4 chars)",
                            )))
                            .desired_width(276.0),
                    );
                    ui.end_row();

                    ui.label(
                        egui::RichText::new(tr("背景颜色", "Background"))
                            .color(CmdPalette::TEXT_2),
                    );
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 7.0;
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                            for &hex in VM_BADGE_PALETTE {
                                let Some((r, g, b)) = parse_hex_rgb(hex) else {
                                    continue;
                                };
                                let col = egui::Color32::from_rgb(r, g, b);
                                let selected = modal.badge_color.trim().eq_ignore_ascii_case(hex);
                                let (sr, sresp) = ui.allocate_exact_size(
                                    egui::vec2(21.0, 21.0),
                                    egui::Sense::click(),
                                );
                                let sresp = sresp.on_hover_cursor(egui::CursorIcon::PointingHand);
                                ui.painter().circle_filled(sr.center(), 9.0, col);
                                if selected {
                                    ui.painter().circle_stroke(
                                        sr.center(),
                                        10.0,
                                        egui::Stroke::new(1.8_f32, egui::Color32::WHITE),
                                    );
                                } else if sresp.hovered() {
                                    ui.painter().circle_stroke(
                                        sr.center(),
                                        10.0,
                                        egui::Stroke::new(1.2_f32, CmdPalette::TEXT_2),
                                    );
                                }
                                if sresp.clicked() {
                                    modal.badge_color = hex.to_string();
                                }
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.add(
                                egui::TextEdit::singleline(&mut modal.badge_color)
                                    .font(egui::FontId::monospace(11.5))
                                    .hint_text(hint_text("#4F5BD5"))
                                    .desired_width(84.0),
                            );
                            if ghost_icon_btn(
                                ui,
                                CmdIcon::Restart,
                                tr("随机切换配色", "Random Color"),
                                true,
                                false,
                            )
                            .clicked()
                            {
                                let cur_idx = VM_BADGE_PALETTE
                                    .iter()
                                    .position(|&h| {
                                        h.eq_ignore_ascii_case(modal.badge_color.trim())
                                    })
                                    .unwrap_or(0);
                                let step = (crate::model::now_unix_secs() as usize
                                    % (VM_BADGE_PALETTE.len() - 1))
                                    + 1;
                                modal.badge_color = VM_BADGE_PALETTE
                                    [(cur_idx + step) % VM_BADGE_PALETTE.len()]
                                .to_string();
                            }
                            if parse_hex_rgb(&modal.badge_color).is_none() {
                                ui.label(
                                    egui::RichText::new(tr("格式如 #4F5BD5", "Format: #4F5BD5"))
                                        .size(11.0)
                                        .color(CmdPalette::AMBER),
                                );
                            }
                        });
                    });
                    ui.end_row();

                    ui.label(
                        egui::RichText::new(tr("自定义图片", "Custom Image"))
                            .color(CmdPalette::TEXT_2),
                    );
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if secondary_btn(
                            ui,
                            Some(CmdIcon::Plus),
                            tr("选择图片", "Choose Image"),
                            !modal.decoding_image,
                            false,
                        )
                        .clicked()
                        {
                            picked_image_path = win_api::pick_file_dialog(
                                tr("选择虚拟机图标图片", "Choose VM Icon Image"),
                                tr("图片文件", "Image Files"),
                                IMAGE_PICKER_EXTENSIONS,
                            );
                        }
                        if modal.decoding_image {
                            ui.add(
                                egui::Spinner::new()
                                    .size(13.0)
                                    .color(CmdPalette::ACCENT_HOVER),
                            );
                            ui.label(
                                egui::RichText::new(tr("解析图片中...", "Decoding image..."))
                                    .size(11.0)
                                    .color(CmdPalette::TEXT_3),
                            );
                        } else if has_active_image
                            && danger_btn(
                                ui,
                                Some(CmdIcon::Trash),
                                tr("清除图片", "Clear Image"),
                                true,
                                false,
                            )
                            .clicked()
                        {
                            modal.pending_image_rgba = None;
                            modal.pending_remove_image = true;
                            clear_preview_tex = true;
                        }
                    });
                    ui.end_row();
                });

            let form_ok = is_vm_badge_modal_valid(&modal);
            let is_changed = is_vm_badge_modal_dirty(&modal);
            let has_custom_text_or_img = !modal.badge_text.trim().is_empty() || has_active_image;

            ui.add_space(18.0);
            ui.horizontal(|ui| {
                if has_custom_text_or_img
                    && secondary_btn(
                        ui,
                        None,
                        tr("恢复默认文字", "Reset to Text"),
                        !modal.decoding_image,
                        false,
                    )
                    .clicked()
                {
                    modal.badge_text.clear();
                    modal.pending_image_rgba = None;
                    modal.pending_remove_image = true;
                    clear_preview_tex = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if primary_btn(
                        ui,
                        Some(CmdIcon::Check),
                        tr("保存", "Save"),
                        !modal.decoding_image && form_ok && is_changed,
                        false,
                    )
                    .clicked()
                    {
                        save = true;
                    }
                    if secondary_btn(ui, None, tr("取消", "Cancel"), true, false).clicked() {
                        cancel = true;
                    }
                });
            });
        },
    );

    if clear_preview_tex {
        app.clear_vm_badge_preview_tex();
    }

    if dismissed || cancel {
        app.clear_vm_badge_preview_tex();
    } else if save {
        let vm_id = modal.vm_id.clone();
        let orig_name = modal.orig_name.clone();
        let (norm_name, norm_text, norm_color, final_has_image) =
            normalize_vm_badge_submission(&modal);
        if norm_name.is_empty() {
            app.edit_vm_badge_modal = Some(modal);
            return;
        }
        let name_changed = norm_name != orig_name.trim();
        let badge_changed = norm_text != modal.orig_text.trim()
            || !norm_color.eq_ignore_ascii_case(modal.orig_color.trim())
            || modal.pending_image_rgba.is_some()
            || (modal.pending_remove_image && modal.orig_has_image);
        let need_async_img_op = modal.pending_image_rgba.is_some() || modal.pending_remove_image;

        if let Some(vm) = app.store.vms.iter_mut().find(|v| v.id == vm_id) {
            vm.name = norm_name.clone();
            vm.badge_text = norm_text;
            vm.badge_color = norm_color;
            vm.badge_has_image = final_has_image;
        }
        if name_changed {
            if let Some(draft) = app
                .vm_ui
                .get_mut(&vm_id)
                .and_then(|st| st.settings_draft.as_mut())
            {
                if draft.name == orig_name {
                    draft.name = norm_name.clone();
                }
            }
        }
        app.clear_vm_badge_preview_tex();
        if need_async_img_op {
            // 延后到 WorkerMsg::VmBadgeSaved 回调后再清纹理缓存，避免异步写盘途中读盘闪烁
            app.save_vm_badge_image_async(
                vm_id.clone(),
                modal.pending_image_rgba,
                modal.pending_remove_image,
                ctx.clone(),
            );
        } else {
            app.invalidate_vm_badge_tex(&vm_id);
        }
        if app.save_store_checked() {
            let log_msg = match (name_changed, badge_changed) {
                (true, true) => {
                    if i18n::is_en() {
                        format!("Updated name and badge for '{}'", norm_name)
                    } else {
                        format!("已更新「{}」的名称与自定义图标", norm_name)
                    }
                }
                (true, false) => {
                    if i18n::is_en() {
                        format!("Renamed VM '{}' to '{}'", orig_name, norm_name)
                    } else {
                        format!("已将虚拟机「{}」重命名为「{}」", orig_name, norm_name)
                    }
                }
                (false, _) => {
                    if i18n::is_en() {
                        format!("Updated custom badge for '{}'", norm_name)
                    } else {
                        format!("已更新「{}」的自定义图标", norm_name)
                    }
                }
            };
            app.push_log(LogLevel::Success, log_msg);
        }
    } else {
        if let Some(path) = picked_image_path {
            modal.decoding_image = true;
            let vm_id = modal.vm_id.clone();
            app.edit_vm_badge_modal = Some(modal);
            app.decode_vm_badge_image_async(vm_id, path, ctx.clone());
        } else {
            app.edit_vm_badge_modal = Some(modal);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_logs_for_clipboard() {
        let mut logs = VecDeque::new();
        assert_eq!(format_logs_for_clipboard(&logs), "");
        logs.push_back(LogEntry {
            time_label: "09:00:01".into(),
            level: LogLevel::Info,
            message: "启动".into(),
        });
        logs.push_back(LogEntry {
            time_label: "09:00:02".into(),
            level: LogLevel::Success,
            message: "就绪".into(),
        });
        logs.push_back(LogEntry {
            time_label: "09:00:03".into(),
            level: LogLevel::Warn,
            message: "提示".into(),
        });
        logs.push_back(LogEntry {
            time_label: "09:00:04".into(),
            level: LogLevel::Error,
            message: "失败".into(),
        });
        assert_eq!(
            format_logs_for_clipboard(&logs),
            "[09:00:01] [INFO] 启动\n[09:00:02] [OK] 就绪\n[09:00:03] [WARN] 提示\n[09:00:04] [ERR] 失败"
        );
    }

    #[test]
    fn test_edit_app_valid_and_changed() {
        let orig = PublishedApp {
            alias: "Note".into(),
            name: "记事本".into(),
            path: r"C:\Windows\notepad.exe".into(),
            icon_png_b64: None,
            pinned: false,
            last_launched_ts: 0,
            cmdline: String::new(),
        };
        let mut modal = EditAppModal {
            vm_id: "vm1".into(),
            alias: "Note".into(),
            name: " 记事本 ".into(),
            path: r"C:\Windows\notepad.exe".into(),
            cmdline: "   ".into(),
        };
        assert_eq!(is_edit_app_valid_and_changed(&modal, Some(&orig)), (true, false));

        modal.cmdline = "--new".into();
        assert_eq!(is_edit_app_valid_and_changed(&modal, Some(&orig)), (true, true));

        modal.name = "  ".into();
        assert_eq!(is_edit_app_valid_and_changed(&modal, Some(&orig)), (false, true));
    }

    #[test]
    fn test_vm_badge_modal_dirty_and_normalize() {
        let mut modal = EditVmBadgeModal {
            vm_id: "vm1".into(),
            vm_name: "  Win10  ".into(),
            badge_text: "  DEV  ".into(),
            badge_color: "#4f5bd5".into(),
            has_image: true,
            pending_image_rgba: None,
            pending_remove_image: false,
            decoding_image: false,
            orig_name: "Win10".into(),
            orig_text: "DEV".into(),
            orig_color: "#4F5BD5".into(),
            orig_has_image: true,
        };
        assert!(is_vm_badge_modal_valid(&modal));
        assert!(!is_vm_badge_modal_dirty(&modal));
        assert_eq!(
            normalize_vm_badge_submission(&modal),
            ("Win10".into(), "DEV".into(), "#4F5BD5".into(), true)
        );

        modal.vm_name = "   ".into();
        assert!(!is_vm_badge_modal_valid(&modal));
        assert!(is_vm_badge_modal_dirty(&modal));

        modal.vm_name = "办公机".into();
        assert!(is_vm_badge_modal_valid(&modal));
        assert!(is_vm_badge_modal_dirty(&modal));

        modal.badge_text = "ABCDEF".into();
        modal.pending_remove_image = true;
        assert!(is_vm_badge_modal_dirty(&modal));
        assert_eq!(
            normalize_vm_badge_submission(&modal),
            ("办公机".into(), "ABCD".into(), "#4F5BD5".into(), false)
        );

        modal.pending_image_rgba = Some((2, 2, vec![0; 16]));
        assert_eq!(
            normalize_vm_badge_submission(&modal),
            ("办公机".into(), "ABCD".into(), "#4F5BD5".into(), true)
        );
    }
}
