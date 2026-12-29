use crate::app::{ActiveTab, ConfirmAction, VmSubView, VmraCompanionApp};
use crate::i18n::{self, preset_display_name, tr};
use crate::model::{now_unix_secs, IdlePowerAction, PublishedApp, VmRecord, VmRunState};
use crate::ui::theme::{
    danger_btn_width, draw_app_icon_or_placeholder, draw_galley_left_centered,
    draw_hairline_divider, draw_icon, draw_shimmer_bar, favorite_star_btn, ghost_icon_btn,
    health_level_style, primary_btn, secondary_btn, secondary_btn_width, short_exe_name,
    show_full_desktop_mode_popup, state_colors, status_pill, text_link_btn, CmdIcon, CmdPalette,
    FullDesktopChoice, BOTTOM_STATUS_BAR_HEIGHT,
};
use crate::vmware_bridge::VmPowerAction;
use eframe::egui::{self, Color32};

const INSPECTOR_WIDTH: f32 = 286.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InspectorTarget {
    App { vm_idx: usize, app_idx: usize },
    Vm { vm_idx: usize },
    Overview,
}

enum InspectorAction {
    TogglePin { vm_idx: usize, app_idx: usize },
    LaunchApp { vm_idx: usize, app_idx: usize },
    CreateShortcut { vm_idx: usize, app_idx: usize },
    CopyPath { vm_idx: usize, app_idx: usize },
    CopyAlias { vm_idx: usize, app_idx: usize },
    EditApp { vm_idx: usize, app_idx: usize },
    CopyRdp { vm_idx: usize, app_idx: usize },
    ConfirmDeleteApp { vm_idx: usize, app_idx: usize },
    CopyVmIp { vm_idx: usize },
    LaunchDesktopRdp { vm_idx: usize },
    LaunchDesktopVmware { vm_idx: usize },
    Power { vm_idx: usize, action: VmPowerAction },
    ConfirmPowerOffHard { vm_idx: usize },
    DisconnectRdp { vm_idx: usize },
    SnoozeIdle { vm_idx: usize },
    OpenOrRunHealth { vm_idx: usize, has_existing: bool },
    RefreshLocalVms,
}

/// 宽屏常驻右侧上下文检视栏
pub fn ui_inspector_panel(app: &mut VmraCompanionApp, ctx: &egui::Context) {
    egui::SidePanel::right("cmd_inspector_panel")
        .resizable(false)
        .exact_width(INSPECTOR_WIDTH)
        .frame(
            egui::Frame::none()
                .fill(CmdPalette::SURFACE)
                .inner_margin(egui::Margin::same(14.0)),
        )
        .show(ctx, |ui| {
            let r = ui.clip_rect();
            ui.painter().line_segment(
                [
                    egui::pos2(r.min.x + 0.5, r.min.y),
                    egui::pos2(r.min.x + 0.5, r.max.y),
                ],
                egui::Stroke::new(1.0_f32, CmdPalette::BORDER),
            );
            let inner_w = (INSPECTOR_WIDTH - 28.0).max(200.0);
            ui_inspector_body(app, ctx, ui, inner_w, false);
        });
}

/// 窄屏（<1040px）右侧浮层检视抽屉（实时跟踪日志抽屉高度，拖拽缩放不重叠不断层）
pub fn ui_inspector_drawer(app: &mut VmraCompanionApp, ctx: &egui::Context) {
    let screen = ctx.screen_rect();
    let drawer_w = 294.0_f32.min((screen.width() - 72.0).max(240.0));
    let bottom_h = if app.show_log_drawer {
        BOTTOM_STATUS_BAR_HEIGHT + app.log_drawer_height
    } else {
        BOTTOM_STATUS_BAR_HEIGHT
    };
    let drawer_rect = egui::Rect::from_min_max(
        egui::pos2(screen.max.x - drawer_w, screen.min.y),
        egui::pos2(
            screen.max.x,
            (screen.max.y - bottom_h).max(screen.min.y + 120.0),
        ),
    );

    let backdrop_rect = egui::Rect::from_min_max(
        screen.min,
        egui::pos2(drawer_rect.min.x, screen.max.y - bottom_h),
    );
    egui::Area::new(egui::Id::new("cmd_inspector_backdrop"))
        .order(egui::Order::Middle)
        .fixed_pos(backdrop_rect.min)
        .show(ctx, |ui| {
            let (_, resp) = ui.allocate_exact_size(backdrop_rect.size(), egui::Sense::click());
            ui.painter()
                .rect_filled(backdrop_rect, 0.0_f32, Color32::from_black_alpha(115));
            if resp.clicked() {
                app.narrow_inspector_open = false;
            }
        });

    egui::Area::new(egui::Id::new("cmd_inspector_drawer"))
        .order(egui::Order::Foreground)
        .fixed_pos(drawer_rect.min)
        .show(ctx, |ui| {
            ui.set_clip_rect(drawer_rect);
            egui::Frame::none()
                .fill(CmdPalette::SURFACE)
                .stroke(egui::Stroke::new(1.0_f32, CmdPalette::BORDER_STRONG))
                .inner_margin(egui::Margin::same(14.0))
                .show(ui, |ui| {
                    let inner_w = (drawer_w - 30.0).max(200.0);
                    let inner_h = (drawer_rect.height() - 30.0).max(100.0);
                    ui.set_min_size(egui::vec2(inner_w, inner_h));
                    ui.set_max_size(egui::vec2(inner_w, inner_h));
                    ui_inspector_body(app, ctx, ui, inner_w, true);
                });
        });
}

fn ui_inspector_body(
    app: &mut VmraCompanionApp,
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    inner_w: f32,
    is_drawer: bool,
) {
    ui.set_max_width(inner_w);
    let (header_title, target) = resolve_inspector_target(app);

    ui.allocate_ui_with_layout(
        egui::vec2(inner_w, 28.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.label(
                egui::RichText::new(header_title)
                    .size(12.0)
                    .strong()
                    .color(CmdPalette::TEXT_3),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ghost_icon_btn(
                    ui,
                    CmdIcon::Close,
                    if is_drawer {
                        tr("关闭右侧栏 (Esc)", "Close Sidebar (Esc)")
                    } else {
                        tr("隐藏右侧栏 (Ctrl+I)", "Hide Sidebar (Ctrl+I)")
                    },
                    true,
                    false,
                )
                .clicked()
                {
                    app.toggle_inspector(!is_drawer);
                }
            });
        },
    );

    ui.add_space(6.0);
    draw_hairline_divider(ui, inner_w);
    ui.add_space(10.0);

    // 预留右侧 10px 滚动条专属通道，防止浮层滚动条遮挡星标、按钮、状态胶囊和 IP 末位数字
    let content_w = (inner_w - 10.0).max(190.0);
    let app_tex = match target {
        InspectorTarget::App { vm_idx, app_idx } => {
            app.icon_tex_published_by_idx(ctx, vm_idx, app_idx)
        }
        _ => None,
    };

    let mut action: Option<InspectorAction> = None;

    egui::ScrollArea::vertical()
        .id_salt("cmd_inspector_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(inner_w);
            ui.set_max_width(inner_w);
            match target {
                InspectorTarget::App { vm_idx, app_idx } => {
                    ui_app_detail_card(app, ui, vm_idx, app_idx, app_tex, content_w, &mut action);
                    ui.add_space(14.0);
                    ui_vm_control_card(app, ui, vm_idx, content_w, true, &mut action);
                }
                InspectorTarget::Vm { vm_idx } => {
                    ui_vm_control_card(app, ui, vm_idx, content_w, false, &mut action);
                }
                InspectorTarget::Overview => {
                    ui_global_overview_card(app, ui, content_w, &mut action);
                }
            }
            ui.add_space(8.0);
        });

    if let Some(act) = action {
        apply_inspector_action(app, ctx, act);
    }
}

fn resolve_inspector_target_indices(
    active_tab: &ActiveTab,
    vms: &[VmRecord],
    global_selected_app: Option<(&str, &str)>,
    vm_subview_and_sel: Option<(VmSubView, Option<&str>)>,
) -> (&'static str, InspectorTarget) {
    match active_tab {
        ActiveTab::AllApps => {
            if let Some((vid, alias)) = global_selected_app {
                if let Some(vm_idx) = vms.iter().position(|v| v.id == vid) {
                    if let Some(app_idx) = vms[vm_idx]
                        .published_apps
                        .iter()
                        .position(|a| a.alias == alias)
                    {
                        return (
                            tr("应用详情", "App Details"),
                            InspectorTarget::App { vm_idx, app_idx },
                        );
                    }
                }
            }
            (tr("状态概览", "Overview"), InspectorTarget::Overview)
        }
        ActiveTab::Vm(vm_id) => {
            let Some(vm_idx) = vms.iter().position(|v| v.id == *vm_id) else {
                return (tr("状态概览", "Overview"), InspectorTarget::Overview);
            };
            if let Some((VmSubView::Apps, Some(alias))) = vm_subview_and_sel {
                if let Some(app_idx) = vms[vm_idx]
                    .published_apps
                    .iter()
                    .position(|a| a.alias == alias)
                {
                    return (
                        tr("应用详情", "App Details"),
                        InspectorTarget::App { vm_idx, app_idx },
                    );
                }
            }
            (tr("虚拟机控制", "VM Control"), InspectorTarget::Vm { vm_idx })
        }
        _ => (tr("状态概览", "Overview"), InspectorTarget::Overview),
    }
}

fn resolve_inspector_target(app: &VmraCompanionApp) -> (&'static str, InspectorTarget) {
    let global_sel = app
        .global_selected_app
        .as_ref()
        .map(|(v, a)| (v.as_str(), a.as_str()));
    let vm_info = match &app.active_tab {
        ActiveTab::Vm(vm_id) => Some((
            app.current_subview(vm_id),
            app.vm_ui
                .get(vm_id)
                .and_then(|s| s.selected_app_alias.as_deref()),
        )),
        _ => None,
    };
    resolve_inspector_target_indices(&app.active_tab, &app.store.vms, global_sel, vm_info)
}

fn apply_inspector_action(
    app: &mut VmraCompanionApp,
    ctx: &egui::Context,
    act: InspectorAction,
) {
    match act {
        InspectorAction::TogglePin { vm_idx, app_idx } => {
            let vid = app.store.vms[vm_idx].id.clone();
            let alias = app.store.vms[vm_idx].published_apps[app_idx].alias.clone();
            app.toggle_pin_app(&vid, &alias);
        }
        InspectorAction::LaunchApp { vm_idx, app_idx } => {
            let vm = app.store.vms[vm_idx].clone();
            let pa = vm.published_apps[app_idx].clone();
            app.launch_app_for_vm(vm, pa, ctx.clone());
        }
        InspectorAction::CreateShortcut { vm_idx, app_idx } => {
            let vm = app.store.vms[vm_idx].clone();
            let pa = vm.published_apps[app_idx].clone();
            app.spawn_create_shortcuts(vm, vec![pa], ctx.clone());
        }
        InspectorAction::CopyPath { vm_idx, app_idx } => {
            let path = app.store.vms[vm_idx].published_apps[app_idx].path.clone();
            let msg = format!("{}: {}", tr("已复制路径", "Copied path"), path);
            app.copy_text_with_log(ctx, path, msg);
        }
        InspectorAction::CopyAlias { vm_idx, app_idx } => {
            let alias = app.store.vms[vm_idx].published_apps[app_idx].alias.clone();
            let msg = format!("{}: {}", tr("已复制注册别名", "Copied alias"), alias);
            app.copy_text_with_log(ctx, alias, msg);
        }
        InspectorAction::EditApp { vm_idx, app_idx } => {
            let vid = app.store.vms[vm_idx].id.clone();
            let pa = app.store.vms[vm_idx].published_apps[app_idx].clone();
            app.open_edit_app(&vid, &pa);
        }
        InspectorAction::CopyRdp { vm_idx, app_idx } => {
            let vm = app.store.vms[vm_idx].clone();
            let pa = vm.published_apps[app_idx].clone();
            app.copy_rdp_for_app(ctx, &vm, &pa);
        }
        InspectorAction::ConfirmDeleteApp { vm_idx, app_idx } => {
            let vm = &app.store.vms[vm_idx];
            let pa = &vm.published_apps[app_idx];
            app.confirm_dialog = Some(ConfirmAction::DeleteApps {
                summary: if i18n::is_en() {
                    format!("'{}'", pa.name)
                } else {
                    format!("「{}」", pa.name)
                },
                groups: vec![(vm.id.clone(), vec![pa.alias.clone()])],
            });
        }
        InspectorAction::CopyVmIp { vm_idx } => {
            let ip = app.store.vms[vm_idx].last_ip.clone();
            let msg = format!("{}: {}", tr("已复制虚拟机 IP", "Copied VM IP"), ip);
            app.copy_text_with_log(ctx, ip, msg);
        }
        InspectorAction::LaunchDesktopRdp { vm_idx } => {
            let vm = app.store.vms[vm_idx].clone();
            app.launch_full_desktop_for_vm(vm, ctx.clone());
        }
        InspectorAction::LaunchDesktopVmware { vm_idx } => {
            let vm = app.store.vms[vm_idx].clone();
            app.open_vm_in_vmware_window(vm, ctx.clone());
        }
        InspectorAction::Power { vm_idx, action } => {
            let vm = app.store.vms[vm_idx].clone();
            app.trigger_power_for_vm(vm, action, ctx.clone());
        }
        InspectorAction::ConfirmPowerOffHard { vm_idx } => {
            let vm = app.store.vms[vm_idx].clone();
            app.confirm_dialog = Some(ConfirmAction::PowerOffHard { vm });
        }
        InspectorAction::DisconnectRdp { vm_idx } => {
            let vm = app.store.vms[vm_idx].clone();
            app.disconnect_rdp_for_vm(vm, ctx.clone());
        }
        InspectorAction::SnoozeIdle { vm_idx } => {
            let vid = app.store.vms[vm_idx].id.clone();
            app.snooze_idle_for_vm(&vid);
        }
        InspectorAction::OpenOrRunHealth {
            vm_idx,
            has_existing,
        } => {
            if has_existing {
                let vid = app.store.vms[vm_idx].id.clone();
                app.set_subview(&vid, VmSubView::Health);
            } else {
                let vm = app.store.vms[vm_idx].clone();
                app.run_health_for_vm(vm, false, ctx.clone());
            }
        }
        InspectorAction::RefreshLocalVms => app.scan_local_vms(ctx.clone(), false),
    }
}

/// 应用详情与一键操作卡（严格锁定 inner_w，绝不横向溢出）
fn ui_app_detail_card(
    app: &VmraCompanionApp,
    ui: &mut egui::Ui,
    vm_idx: usize,
    app_idx: usize,
    tex: Option<egui::TextureId>,
    inner_w: f32,
    action: &mut Option<InspectorAction>,
) {
    let vm = &app.store.vms[vm_idx];
    let pa = &vm.published_apps[app_idx];
    let vm_busy = app.is_vm_busy(&vm.id);

    ui_app_detail_header(ui, pa, tex, inner_w, vm_idx, app_idx, action);
    ui.add_space(10.0);

    ui.scope(|ui| {
        ui.set_max_width(inner_w);
        if primary_btn(
            ui,
            Some(CmdIcon::Play),
            tr("启动应用", "Launch App"),
            !vm_busy,
            true,
        )
        .clicked()
        {
            *action = Some(InspectorAction::LaunchApp { vm_idx, app_idx });
        }
        ui.add_space(6.0);
        if secondary_btn(
            ui,
            Some(CmdIcon::Shortcut),
            tr("发送到桌面", "Send to Desktop"),
            !vm_busy,
            true,
        )
        .on_hover_text(tr(
            "在宿主机桌面创建快捷方式，支持自动唤醒虚拟机",
            "Create a desktop shortcut that auto-wakes the VM on launch",
        ))
        .clicked()
        {
            *action = Some(InspectorAction::CreateShortcut { vm_idx, app_idx });
        }
    });

    ui.add_space(10.0);
    ui_app_metadata_box(ui, pa, inner_w, vm_idx, app_idx, action);
    ui.add_space(8.0);
    ui_app_detail_footer_actions(ui, inner_w, vm_busy, vm_idx, app_idx, action);
}

fn ui_app_detail_header(
    ui: &mut egui::Ui,
    pa: &PublishedApp,
    tex: Option<egui::TextureId>,
    inner_w: f32,
    vm_idx: usize,
    app_idx: usize,
    action: &mut Option<InspectorAction>,
) {
    let exe = short_exe_name(&pa.path);
    let text_w = (inner_w - 44.0 - 10.0 - 34.0 - 6.0).max(80.0);
    ui.allocate_ui_with_layout(
        egui::vec2(inner_w, 50.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            draw_app_icon_or_placeholder(ui, 44.0, tex, &pa.name);

            ui.allocate_ui_with_layout(
                egui::vec2(text_w, 48.0),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    ui.set_max_width(text_w);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(&pa.name)
                                .size(14.0)
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .truncate(),
                    );
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(exe)
                                .monospace()
                                .size(11.0)
                                .color(CmdPalette::TEXT_2),
                        )
                        .truncate(),
                    );
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(format_last_launched(pa.last_launched_ts))
                                .size(10.5)
                                .color(CmdPalette::TEXT_3),
                        )
                        .truncate(),
                    );
                },
            );

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if favorite_star_btn(ui, pa.pinned).clicked() {
                    *action = Some(InspectorAction::TogglePin { vm_idx, app_idx });
                }
            });
        },
    );
}

fn ui_app_metadata_box(
    ui: &mut egui::Ui,
    pa: &PublishedApp,
    inner_w: f32,
    vm_idx: usize,
    app_idx: usize,
    action: &mut Option<InspectorAction>,
) {
    let card_inner_w = (inner_w - 22.0).max(160.0);
    egui::Frame::none()
        .fill(CmdPalette::CANVAS)
        .stroke(egui::Stroke::new(1.0_f32, CmdPalette::BORDER))
        .rounding(8.0_f32)
        .inner_margin(egui::Margin::same(10.0))
        .show(ui, |ui| {
            ui.set_width(card_inner_w);
            ui.set_max_width(card_inner_w);
            ui.spacing_mut().item_spacing.y = 4.0;

            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(tr("虚拟机内路径", "Guest Path"))
                        .size(10.5)
                        .color(CmdPalette::TEXT_3),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if text_link_btn(ui, tr("复制", "Copy"), CmdPalette::ACCENT_HOVER, 10.5)
                        .clicked()
                    {
                        *action = Some(InspectorAction::CopyPath { vm_idx, app_idx });
                    }
                });
            });
            ui.add(
                egui::Label::new(
                    egui::RichText::new(&pa.path)
                        .monospace()
                        .size(10.5)
                        .color(CmdPalette::TEXT_2),
                )
                .wrap(),
            );

            if !pa.cmdline.trim().is_empty() {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(tr("启动参数", "Arguments"))
                        .size(10.5)
                        .color(CmdPalette::TEXT_3),
                );
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&pa.cmdline)
                            .monospace()
                            .size(10.5)
                            .color(CmdPalette::ACCENT_HOVER),
                    )
                    .wrap(),
                );
            }

            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(tr("注册别名", "Registry Alias"))
                    .size(10.5)
                    .color(CmdPalette::TEXT_3),
            );
            let alias_resp = ui
                .add(
                    egui::Label::new(
                        egui::RichText::new(&pa.alias)
                            .monospace()
                            .size(10.5)
                            .color(CmdPalette::TEXT_2),
                    )
                    .truncate()
                    .sense(egui::Sense::click()),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_ui(|ui| {
                    ui.label(format!(
                        "{}\n{}",
                        pa.alias,
                        tr("（点击复制别名）", "(Click to copy alias)")
                    ));
                });
            if alias_resp.clicked() {
                *action = Some(InspectorAction::CopyAlias { vm_idx, app_idx });
            }
        });
}

fn ui_app_detail_footer_actions(
    ui: &mut egui::Ui,
    inner_w: f32,
    vm_busy: bool,
    vm_idx: usize,
    app_idx: usize,
    action: &mut Option<InspectorAction>,
) {
    let gap = 6.0_f32;
    let bw = ((inner_w - gap * 2.0) / 3.0).floor();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        if secondary_btn_width(ui, Some(CmdIcon::Edit), tr("编辑", "Edit"), !vm_busy, bw)
            .on_hover_text(tr(
                "修改显示名称、程序路径与启动参数 (Ctrl+E)",
                "Edit display name, path and arguments (Ctrl+E)",
            ))
            .clicked()
        {
            *action = Some(InspectorAction::EditApp { vm_idx, app_idx });
        }
        if secondary_btn_width(ui, Some(CmdIcon::Copy), "RDP", true, bw)
            .on_hover_text(tr(
                "复制此应用的完整 .rdp 文本配置到剪贴板",
                "Copy full .rdp configuration to clipboard",
            ))
            .clicked()
        {
            *action = Some(InspectorAction::CopyRdp { vm_idx, app_idx });
        }
        if danger_btn_width(ui, Some(CmdIcon::Trash), tr("移除", "Remove"), !vm_busy, bw).clicked()
        {
            *action = Some(InspectorAction::ConfirmDeleteApp { vm_idx, app_idx });
        }
    });
}

/// 虚拟机状态、体检摘要与电源控制矩阵卡
fn ui_vm_control_card(
    app: &VmraCompanionApp,
    ui: &mut egui::Ui,
    vm_idx: usize,
    inner_w: f32,
    compact_header: bool,
    action: &mut Option<InspectorAction>,
) {
    let vm = &app.store.vms[vm_idx];
    let state = app.vm_run_state(vm);
    let vm_busy = app.is_vm_busy(&vm.id);
    let missing = state == VmRunState::Missing;
    let (st_fg, st_bg) = state_colors(state);

    let preset_name = app
        .store
        .presets
        .iter()
        .find(|p| p.id == vm.preset_id)
        .map(preset_display_name)
        .unwrap_or(tr("默认", "Standard"));

    if compact_header {
        ui.label(
            egui::RichText::new(tr("所属虚拟机控制", "VM Control"))
                .size(11.0)
                .strong()
                .color(CmdPalette::TEXT_3),
        );
        ui.add_space(6.0);
    }

    let card_inner_w = (inner_w - 26.0).max(160.0);
    egui::Frame::none()
        .fill(CmdPalette::CANVAS)
        .stroke(egui::Stroke::new(1.0_f32, CmdPalette::BORDER))
        .rounding(9.0_f32)
        .inner_margin(egui::Margin::same(12.0))
        .show(ui, |ui| {
            ui.set_width(card_inner_w);
            ui.set_max_width(card_inner_w);

            // 头部：主机名限宽截断 + 右侧状态胶囊
            ui.allocate_ui_with_layout(
                egui::vec2(card_inner_w, 22.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2((card_inner_w - 86.0).max(70.0), 20.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(&vm.name)
                                        .size(13.5)
                                        .strong()
                                        .color(CmdPalette::TEXT_1),
                                )
                                .truncate(),
                            );
                        },
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        status_pill(ui, state.label(), st_fg, st_bg);
                    });
                },
            );

            if vm_busy {
                ui.add_space(8.0);
                let (bar_r, _) =
                    ui.allocate_exact_size(egui::vec2(card_inner_w, 3.0), egui::Sense::hover());
                draw_shimmer_bar(ui, bar_r, true);
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(tr("该虚拟机正在执行后台任务...", "Background task running..."))
                        .size(11.0)
                        .color(CmdPalette::AMBER),
                );
            }

            ui.add_space(8.0);
            draw_kv_row(
                ui,
                card_inner_w,
                tr("系统 / 预设", "OS / Preset"),
                &format!("{} · {}", vm.os_label, preset_name),
            );
            ui.add_space(3.0);
            ui.allocate_ui_with_layout(
                egui::vec2(card_inner_w, 18.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.label(
                        egui::RichText::new(tr("IP 地址", "IP Address"))
                            .size(11.0)
                            .color(CmdPalette::TEXT_3),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if vm.last_ip.is_empty() {
                            ui.label(
                                egui::RichText::new(tr("尚未获取", "N/A"))
                                    .monospace()
                                    .size(11.0)
                                    .color(CmdPalette::TEXT_3),
                            );
                        } else {
                            let ip_val = format!("{}:{}", vm.last_ip, vm.rdp_port);
                            let resp = ui
                                .add(
                                    egui::Label::new(
                                        egui::RichText::new(ip_val)
                                            .monospace()
                                            .size(11.0)
                                            .color(CmdPalette::TEXT_1),
                                    )
                                    .truncate()
                                    .sense(egui::Sense::click()),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(tr("点击复制 IP 地址", "Click to copy IP"));
                            if resp.clicked() {
                                *action = Some(InspectorAction::CopyVmIp { vm_idx });
                            }
                        }
                    });
                },
            );

            if compact_header {
                ui.add_space(10.0);
                let can_open = !vm_busy && !missing;
                let popup_id = ui.id().with(("inspector_desktop_mode", &vm.id));
                let btn_resp = secondary_btn_width(
                    ui,
                    Some(CmdIcon::Desktop),
                    tr("打开桌面", "Open Desktop"),
                    can_open,
                    card_inner_w,
                )
                .on_hover_text(tr(
                    "选择打开方式：远程桌面 (RDP) 或 VMware 控制台",
                    "Choose how to open: Remote Desktop (RDP) or VMware Console",
                ));
                if btn_resp.clicked() && can_open {
                    ui.memory_mut(|m| m.toggle_popup(popup_id));
                }
                if let Some(choice) =
                    show_full_desktop_mode_popup(ui, popup_id, &btn_resp, can_open)
                {
                    *action = Some(match choice {
                        FullDesktopChoice::Rdp => InspectorAction::LaunchDesktopRdp { vm_idx },
                        FullDesktopChoice::VmwareWindow => {
                            InspectorAction::LaunchDesktopVmware { vm_idx }
                        }
                    });
                }
            }

            ui.add_space(10.0);
            ui_vm_power_matrix(ui, card_inner_w, vm_idx, state, vm_busy, action);

            if state.is_running() && app.has_active_rdp(&vm.id) {
                ui.add_space(9.0);
                ui_vm_remote_session_row(ui, card_inner_w, vm_idx, vm_busy, action);
            }

            if state.is_running() {
                if let Some(cd) = app.idle_countdown_for(&vm.id) {
                    let mins_left = (cd.remaining_secs.saturating_add(59) / 60).max(1);
                    let cd_text = match cd.action {
                        IdlePowerAction::Suspend => {
                            if i18n::is_en() {
                                format!("Idle · suspend in ~{} min", mins_left)
                            } else {
                                format!("空闲 · 约 {} 分钟后自动挂起", mins_left)
                            }
                        }
                        IdlePowerAction::Shutdown => {
                            if i18n::is_en() {
                                format!("Idle · shut down in ~{} min", mins_left)
                            } else {
                                format!("空闲 · 约 {} 分钟后自动关机", mins_left)
                            }
                        }
                    };
                    ui.add_space(8.0);
                    // 先从右向左固定排布「延后 / Snooze」，再把全部剩余宽度分配给左侧截断文案，杜绝英文长文挤出按钮
                    ui.allocate_ui_with_layout(
                        egui::vec2(card_inner_w, 18.0),
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            if text_link_btn(
                                ui,
                                tr("延后", "Snooze"),
                                CmdPalette::ACCENT_HOVER,
                                11.0,
                            )
                            .on_hover_text(tr(
                                "顺延一个空闲周期再检测",
                                "Postpone idle auto-power by one cycle",
                            ))
                            .clicked()
                            {
                                *action = Some(InspectorAction::SnoozeIdle { vm_idx });
                            }
                            ui.add_space(6.0);
                            let left_w = ui.available_width().max(40.0);
                            ui.allocate_ui_with_layout(
                                egui::vec2(left_w, 18.0),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(cd_text)
                                                .size(11.0)
                                                .color(CmdPalette::AMBER),
                                        )
                                        .truncate(),
                                    );
                                },
                            );
                        },
                    );
                }
            }

            let in_health_view =
                matches!(&app.active_tab, ActiveTab::Vm(cur) if cur == &vm.id)
                    && app.current_subview(&vm.id) == VmSubView::Health;
            if !compact_header && !in_health_view {
                ui.add_space(12.0);
                ui_vm_health_summary(app, ui, card_inner_w, vm_idx, &vm.id, action);
            }
        });
}

/// 已建立远程连接时的极简控制行（未连接时隐藏，保持右侧栏清爽）：
/// 左侧显示绿点 + 「远程已连接」，右侧为紧凑「断开连接」实体按钮。
fn ui_vm_remote_session_row(
    ui: &mut egui::Ui,
    card_inner_w: f32,
    vm_idx: usize,
    vm_busy: bool,
    action: &mut Option<InspectorAction>,
) {
    let disc_w = if i18n::is_en() { 78.0_f32 } else { 68.0_f32 };

    ui.allocate_ui_with_layout(
        egui::vec2(card_inner_w, 26.0),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;

            let can_disc = !vm_busy;
            let (br, bresp) = ui.allocate_exact_size(
                egui::vec2(disc_w, 24.0),
                if can_disc {
                    egui::Sense::click()
                } else {
                    egui::Sense::hover()
                },
            );
            let bresp = if can_disc {
                bresp.on_hover_cursor(egui::CursorIcon::PointingHand)
            } else {
                bresp
            }
            .on_hover_text(tr(
                "断开宿主机远程连接（不挂起也不关机虚拟机）",
                "Disconnect host remote session without suspending or shutting down the VM",
            ));
            let (bg, border, fg) = if !can_disc {
                (CmdPalette::DISABLED_SURFACE, CmdPalette::BORDER, CmdPalette::TEXT_3)
            } else if bresp.hovered() {
                (
                    CmdPalette::SURFACE_HOVER,
                    CmdPalette::BORDER_STRONG,
                    CmdPalette::TEXT_1,
                )
            } else {
                (CmdPalette::SURFACE_BTN, CmdPalette::BORDER, CmdPalette::TEXT_2)
            };
            ui.painter()
                .rect(br, egui::Rounding::same(6.0), bg, egui::Stroke::new(1.0_f32, border));
            ui.painter().text(
                br.center(),
                egui::Align2::CENTER_CENTER,
                tr("断开连接", "Disconnect"),
                egui::FontId::proportional(11.0),
                fg,
            );
            if can_disc && bresp.clicked() {
                *action = Some(InspectorAction::DisconnectRdp { vm_idx });
            }

            let left_w = ui.available_width().max(54.0);
            ui.allocate_ui_with_layout(
                egui::vec2(left_w, 24.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    let (dr, _) =
                        ui.allocate_exact_size(egui::vec2(7.0, 14.0), egui::Sense::hover());
                    ui.painter().circle_filled(dr.center(), 2.8, CmdPalette::GREEN);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(tr("远程已连接", "Connected"))
                                .size(11.0)
                                .color(CmdPalette::TEXT_2),
                        )
                        .truncate(),
                    );
                },
            );
        },
    );
}

fn ui_vm_power_matrix(
    ui: &mut egui::Ui,
    card_inner_w: f32,
    vm_idx: usize,
    state: VmRunState,
    vm_busy: bool,
    action: &mut Option<InspectorAction>,
) {
    let running = state.is_running();
    let suspended = state == VmRunState::Suspended;
    let missing = state == VmRunState::Missing;

    ui.label(
        egui::RichText::new(tr("电源控制", "Power Controls"))
            .size(10.5)
            .color(CmdPalette::TEXT_3),
    );
    ui.add_space(5.0);

    let gap = 6.0_f32;
    let tile_w = ((card_inner_w - gap) * 0.5).floor();
    if !running {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            if draw_power_tile(
                ui,
                tile_w,
                CmdIcon::Play,
                if suspended {
                    tr("静默唤醒", "Resume")
                } else {
                    tr("静默开机", "Headless")
                },
                CmdPalette::GREEN,
                !vm_busy && !missing,
            )
            .on_hover_text(if suspended {
                tr("后台无窗口唤醒挂起中的虚拟机", "Resume suspended VM in background")
            } else {
                tr("后台无窗口启动虚拟机", "Start VM headless in background")
            })
            .clicked()
            {
                *action = Some(InspectorAction::Power {
                    vm_idx,
                    action: VmPowerAction::StartHeadless,
                });
            }
            if draw_power_tile(
                ui,
                tile_w,
                CmdIcon::WindowPlay,
                if suspended {
                    tr("窗口唤醒", "GUI Resume")
                } else {
                    tr("窗口开机", "Start GUI")
                },
                CmdPalette::TEXT_1,
                !vm_busy && !missing,
            )
            .on_hover_text(if suspended {
                tr("显示 VMware 窗口并唤醒虚拟机", "Resume VM with VMware GUI window")
            } else {
                tr("以 VMware 桌面窗口模式启动", "Start VM with VMware GUI window")
            })
            .clicked()
            {
                *action = Some(InspectorAction::Power {
                    vm_idx,
                    action: VmPowerAction::StartGui,
                });
            }
        });
    } else {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            if draw_power_tile(
                ui,
                tile_w,
                CmdIcon::Suspend,
                tr("挂起", "Suspend"),
                CmdPalette::AMBER,
                !vm_busy,
            )
            .clicked()
            {
                *action = Some(InspectorAction::Power {
                    vm_idx,
                    action: VmPowerAction::Suspend,
                });
            }
            if draw_power_tile(
                ui,
                tile_w,
                CmdIcon::Stop,
                tr("关机", "Shut Down"),
                CmdPalette::TEXT_1,
                !vm_busy,
            )
            .clicked()
            {
                *action = Some(InspectorAction::Power {
                    vm_idx,
                    action: VmPowerAction::ShutdownSoft,
                });
            }
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            if draw_power_tile(
                ui,
                tile_w,
                CmdIcon::Restart,
                tr("重启", "Restart"),
                CmdPalette::TEXT_1,
                !vm_busy,
            )
            .clicked()
            {
                *action = Some(InspectorAction::Power {
                    vm_idx,
                    action: VmPowerAction::Restart,
                });
            }
            if draw_power_tile(
                ui,
                tile_w,
                CmdIcon::ForceOff,
                tr("断电", "Force Off"),
                CmdPalette::RED,
                !vm_busy,
            )
            .on_hover_text(tr("立即硬断电（需二次确认）", "Hard power off (requires confirmation)"))
            .clicked()
            {
                *action = Some(InspectorAction::ConfirmPowerOffHard { vm_idx });
            }
        });
    }
}

fn ui_vm_health_summary(
    app: &VmraCompanionApp,
    ui: &mut egui::Ui,
    card_inner_w: f32,
    vm_idx: usize,
    vm_id: &str,
    action: &mut Option<InspectorAction>,
) {
    let health_items = app.health_by_vm.get(vm_id);
    let has_existing = health_items.is_some();

    ui.allocate_ui_with_layout(
        egui::vec2(card_inner_w, 18.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.label(
                egui::RichText::new(tr("环境检测", "Health Check"))
                    .size(10.5)
                    .color(CmdPalette::TEXT_3),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let txt = if has_existing {
                    tr("查看详情", "Details")
                } else {
                    tr("立即检测", "Run Check")
                };
                if text_link_btn(ui, txt, CmdPalette::ACCENT_HOVER, 10.5).clicked() {
                    *action = Some(InspectorAction::OpenOrRunHealth {
                        vm_idx,
                        has_existing,
                    });
                }
            });
        },
    );
    ui.add_space(4.0);

    if let Some(items) = health_items {
        let vm_rdp_port = app
            .store
            .vms
            .get(vm_idx)
            .map(|v| v.rdp_port)
            .unwrap_or(crate::model::DEFAULT_RDP_PORT);
        let ok_cnt = items.iter().filter(|x| x.level == "ok").count();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for it in items {
                let (_, col, _) = health_level_style(&it.level);
                let (dr, dresp) =
                    ui.allocate_exact_size(egui::vec2(13.0, 13.0), egui::Sense::hover());
                ui.painter().rect_filled(
                    egui::Rect::from_center_size(dr.center(), egui::vec2(10.0, 10.0)),
                    egui::Rounding::same(3.0),
                    col,
                );
                let (item_title, item_detail) = i18n::localize_health_item(it, vm_rdp_port);
                dresp.on_hover_ui(|ui| {
                    ui.label(format!("{}\n{}", item_title, item_detail));
                });
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(format!("{}/{}", ok_cnt, items.len()))
                        .monospace()
                        .size(11.0)
                        .color(if ok_cnt == items.len() {
                            CmdPalette::GREEN
                        } else {
                            CmdPalette::AMBER
                        }),
                );
            });
        });
    } else {
        ui.label(
            egui::RichText::new(tr("尚未执行环境检测", "Not checked yet"))
                .size(11.0)
                .color(CmdPalette::TEXT_3),
        );
    }
}

/// 命令舱全局总览
fn ui_global_overview_card(
    app: &VmraCompanionApp,
    ui: &mut egui::Ui,
    inner_w: f32,
    action: &mut Option<InspectorAction>,
) {
    let total_vms = app.store.vms.len();
    let running_vms = app
        .store
        .vms
        .iter()
        .filter(|v| app.vm_run_state(v) == VmRunState::Running)
        .count();
    let total_apps = app.total_published_apps_count();
    let pinned_apps: usize = app
        .store
        .vms
        .iter()
        .flat_map(|v| v.published_apps.iter())
        .filter(|a| a.pinned)
        .count();

    let gap = 8.0_f32;
    let stat_w = ((inner_w - gap) * 0.5).floor();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        draw_stat_tile(
            ui,
            stat_w,
            tr("运行中虚拟机", "Running VMs"),
            &format!("{}/{}", running_vms, total_vms),
            CmdPalette::GREEN,
        );
        draw_stat_tile(
            ui,
            stat_w,
            tr("已添加应用", "Added Apps"),
            &format!("{}", total_apps),
            CmdPalette::ACCENT_HOVER,
        );
    });
    if pinned_apps > 0 {
        ui.add_space(6.0);
        draw_stat_tile(
            ui,
            inner_w,
            tr("置顶收藏", "Favorites"),
            &format!("{}", pinned_apps),
            CmdPalette::AMBER,
        );
    }

    ui.add_space(12.0);
    if secondary_btn_width(
        ui,
        Some(CmdIcon::Sync),
        tr("刷新本机虚拟机状态", "Refresh VM Status"),
        !app.is_global_busy(),
        inner_w,
    )
    .clicked()
    {
        *action = Some(InspectorAction::RefreshLocalVms);
    }
}

fn draw_stat_tile(
    ui: &mut egui::Ui,
    tile_w: f32,
    label: &str,
    value: &str,
    val_col: Color32,
) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(tile_w, 54.0), egui::Sense::hover());
    ui.painter().rect(
        rect,
        egui::Rounding::same(8.0),
        CmdPalette::CANVAS,
        egui::Stroke::new(1.0_f32, CmdPalette::BORDER),
    );
    ui.painter().text(
        egui::pos2(rect.min.x + 11.0, rect.min.y + 15.0),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(10.5),
        CmdPalette::TEXT_3,
    );
    ui.painter().text(
        egui::pos2(rect.min.x + 11.0, rect.min.y + 36.0),
        egui::Align2::LEFT_CENTER,
        value,
        egui::FontId::monospace(17.0),
        val_col,
    );
}

fn draw_power_tile(
    ui: &mut egui::Ui,
    w: f32,
    icon: CmdIcon,
    label: &str,
    accent: Color32,
    enabled: bool,
) -> egui::Response {
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 32.0), sense);
    let resp = if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    };
    let is_red = accent == CmdPalette::RED;
    let bg = if !enabled {
        CmdPalette::DISABLED_SURFACE
    } else if resp.hovered() {
        if is_red {
            CmdPalette::RED_SOFT
        } else {
            CmdPalette::SURFACE_HOVER
        }
    } else {
        CmdPalette::SURFACE
    };
    let stroke = if enabled && resp.hovered() {
        egui::Stroke::new(
            1.0_f32,
            if is_red {
                CmdPalette::RED
            } else {
                CmdPalette::BORDER_STRONG
            },
        )
    } else {
        egui::Stroke::new(1.0_f32, CmdPalette::BORDER)
    };
    let p = ui.painter();
    p.rect(rect, egui::Rounding::same(6.0), bg, stroke);
    let fg = if enabled { accent } else { CmdPalette::TEXT_3 };
    let text_col = if !enabled {
        CmdPalette::TEXT_3
    } else if is_red {
        CmdPalette::RED
    } else {
        CmdPalette::TEXT_1
    };
    let galley = p.layout_no_wrap(label.to_string(), egui::FontId::proportional(11.5), text_col);
    let total_w = 16.0 + galley.size().x;
    let start_x = rect.center().x - total_w * 0.5;
    draw_icon(
        p,
        egui::pos2(start_x + 5.5, rect.center().y),
        12.0,
        icon,
        fg,
    );
    draw_galley_left_centered(p, start_x + 16.0, rect.center().y, galley, text_col);
    resp
}

fn draw_kv_row(ui: &mut egui::Ui, row_w: f32, k: &str, v: &str) {
    ui.allocate_ui_with_layout(
        egui::vec2(row_w, 18.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.label(egui::RichText::new(k).size(11.0).color(CmdPalette::TEXT_3));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add(
                    egui::Label::new(egui::RichText::new(v).size(11.0).color(CmdPalette::TEXT_2))
                        .truncate(),
                );
            });
        },
    );
}

fn format_last_launched_at(ts: u64, now: u64) -> String {
    if ts == 0 {
        return tr("尚未启动过", "Never launched").into();
    }
    let diff = now.saturating_sub(ts);
    if diff < 60 {
        tr("刚刚启动", "Just launched").into()
    } else if diff < 3600 {
        let mins = diff / 60;
        if i18n::is_en() {
            format!("{}m ago", mins)
        } else {
            format!("{} 分钟前启动", mins)
        }
    } else if diff < 86_400 {
        let hrs = diff / 3600;
        if i18n::is_en() {
            format!("{}h ago", hrs)
        } else {
            format!("{} 小时前启动", hrs)
        }
    } else {
        let days = diff / 86_400;
        if i18n::is_en() {
            format!("{}d ago", days)
        } else {
            format!("{} 天前启动", days)
        }
    }
}

fn format_last_launched(ts: u64) -> String {
    format_last_launched_at(ts, now_unix_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_last_launched_at_boundaries() {
        assert_eq!(format_last_launched_at(0, 10_000), tr("尚未启动过", "Never launched"));
        assert_eq!(format_last_launched_at(10_000, 10_059), tr("刚刚启动", "Just launched"));
        assert!(format_last_launched_at(10_000, 10_060).contains('1'));
        assert!(format_last_launched_at(10_000, 13_599).contains("59"));
        assert!(format_last_launched_at(10_000, 13_600).contains('1'));
        assert!(format_last_launched_at(10_000, 96_400).contains('1'));
        // 时钟回拨保护
        assert_eq!(format_last_launched_at(20_000, 10_000), tr("刚刚启动", "Just launched"));
    }

    #[test]
    fn test_resolve_inspector_target_indices() {
        let mut vm = VmRecord::from_vmx("Win10".into(), r"D:\w10.vmx".into(), "Win10".into());
        vm.id = "vm-1".into();
        vm.published_apps.push(PublishedApp {
            alias: "Code".into(),
            name: "VS Code".into(),
            path: r"C:\code.exe".into(),
            icon_png_b64: None,
            pinned: false,
            last_launched_ts: 0,
            cmdline: String::new(),
        });
        let vms = vec![vm];

        assert_eq!(
            resolve_inspector_target_indices(&ActiveTab::AllApps, &vms, None, None).1,
            InspectorTarget::Overview
        );
        assert_eq!(
            resolve_inspector_target_indices(
                &ActiveTab::AllApps,
                &vms,
                Some(("vm-1", "Code")),
                None
            )
            .1,
            InspectorTarget::App { vm_idx: 0, app_idx: 0 }
        );
        assert_eq!(
            resolve_inspector_target_indices(
                &ActiveTab::Vm("vm-1".into()),
                &vms,
                None,
                Some((VmSubView::Apps, Some("Code")))
            )
            .1,
            InspectorTarget::App { vm_idx: 0, app_idx: 0 }
        );
        assert_eq!(
            resolve_inspector_target_indices(
                &ActiveTab::Vm("vm-1".into()),
                &vms,
                None,
                Some((VmSubView::Health, Some("Code")))
            )
            .1,
            InspectorTarget::Vm { vm_idx: 0 }
        );
        assert_eq!(
            resolve_inspector_target_indices(&ActiveTab::Settings, &vms, None, None).1,
            InspectorTarget::Overview
        );
    }
}
