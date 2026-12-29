use crate::app::{
    ActiveTab, ConfirmAction, VmraCompanionApp, RAIL_WIDTH_COLLAPSED, RAIL_WIDTH_EXPANDED,
};
use crate::i18n::{self, tr};
use crate::model::{effective_vm_badge_rgb, effective_vm_badge_text, VmRecord, VmRunState};
use crate::ui::theme::{
    apply_flat_menu_style, cmd_menu_item, draw_hairline_divider, draw_icon, draw_vm_badge_square,
    render_full_desktop_menu_items, state_colors, CmdIcon, CmdPalette, FullDesktopChoice,
};
use crate::vmware_bridge::VmPowerAction;
use eframe::egui;

enum RailAction {
    SelectAllApps,
    SelectVm(String),
    OpenAddVm,
    OpenSettings,
    ToggleRail,
    Power(String, VmPowerAction),
    PowerOffHard(String),
    LaunchDesktopRdp(String),
    LaunchDesktopVmware(String),
    EditBadge(String),
    RemoveVm(String, String),
}

struct RailVmRow {
    id: String,
    name: String,
    os: String,
    ip: String,
    vmx_path: String,
    app_cnt: usize,
    no_pwd: bool,
    state: VmRunState,
    st_fg: egui::Color32,
    vm_busy: bool,
    badge_text: String,
    badge_rgb: (u8, u8, u8),
    badge_tex: Option<egui::TextureId>,
}

/// 左侧极窄 VM 图标导航轨（64px 极简图标轨 ⇄ 212px 展开列表轨，Ctrl+B 切换）
pub fn ui_vm_rail(app: &mut VmraCompanionApp, ctx: &egui::Context) {
    let expanded = app.rail_expanded;
    let rail_w = if expanded {
        RAIL_WIDTH_EXPANDED
    } else {
        RAIL_WIDTH_COLLAPSED
    };
    let unadded = app.unadded_windows_vm_count();
    let total_apps = app.total_published_apps_count();
    let mut action: Option<RailAction> = None;

    egui::SidePanel::left("cmd_vm_rail")
        .resizable(false)
        .exact_width(rail_w)
        .frame(
            egui::Frame::none()
                .fill(CmdPalette::RAIL)
                .inner_margin(egui::Margin::symmetric(if expanded { 10.0 } else { 0.0 }, 10.0)),
        )
        .show(ctx, |ui| {
            // 右侧 1px 微光分割线
            let panel_r = ui.clip_rect();
            ui.painter().line_segment(
                [
                    egui::pos2(panel_r.max.x - 0.5, panel_r.min.y),
                    egui::pos2(panel_r.max.x - 0.5, panel_r.max.y),
                ],
                egui::Stroke::new(1.0_f32, CmdPalette::BORDER),
            );

            ui_rail_header(ui, app, expanded, total_apps, &mut action);

            // 精致短分割线
            ui.add_space(8.0);
            let sep_w = if expanded { ui.available_width() } else { 28.0 };
            ui.vertical_centered(|ui| draw_hairline_divider(ui, sep_w));
            ui.add_space(8.0);

            if expanded {
                ui.horizontal(|ui| {
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(format!(
                            "{} ({})",
                            tr("虚拟机", "Virtual Machines"),
                            app.store.vms.len()
                        ))
                        .size(11.0)
                        .color(CmdPalette::TEXT_3),
                    );
                });
                ui.add_space(4.0);
            }

            // 预留底部 3 个固定工具图标的空间（添加 / 全局配置 / 左下角原位开合）
            let bottom_reserve = if expanded { 118.0 } else { 146.0 };
            let list_h = (ui.available_height() - bottom_reserve).max(80.0);

            ui_rail_vm_list(ui, app, ctx, expanded, list_h, &mut action);
            ui_rail_footer(ui, app, expanded, unadded, sep_w, &mut action);
        });

    if let Some(act) = action {
        apply_rail_action(app, ctx, act);
    }
}

fn ui_rail_header(
    ui: &mut egui::Ui,
    app: &VmraCompanionApp,
    expanded: bool,
    total_apps: usize,
    action: &mut Option<RailAction>,
) {
    let active = app.active_tab == ActiveTab::AllApps;
    if expanded {
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new("VMRA")
                    .monospace()
                    .size(12.0)
                    .strong()
                    .color(CmdPalette::ACCENT_HOVER),
            );
            ui.label(
                egui::RichText::new("STUDIO")
                    .monospace()
                    .size(10.5)
                    .color(CmdPalette::TEXT_3),
            );
        });
        ui.add_space(10.0);

        if draw_wide_rail_entry(
            ui,
            CmdIcon::AllApps,
            tr("全部应用", "All Apps"),
            if total_apps > 0 {
                Some(total_apps.to_string())
            } else {
                None
            },
            active,
            CmdPalette::ACCENT_HOVER,
        )
        .clicked()
        {
            *action = Some(RailAction::SelectAllApps);
        }
    } else if draw_narrow_rail_icon(
        ui,
        CmdIcon::AllApps,
        active,
        if active {
            CmdPalette::ACCENT_HOVER
        } else {
            CmdPalette::TEXT_1
        },
        None,
    )
    .on_hover_ui(|ui| {
        ui.label(if i18n::is_en() {
            format!("All Apps ({} added)", total_apps)
        } else {
            format!("全部应用（共 {} 个）", total_apps)
        });
    })
    .clicked()
    {
        *action = Some(RailAction::SelectAllApps);
    }
}

fn collect_rail_vm_rows(app: &mut VmraCompanionApp, ctx: &egui::Context) -> Vec<RailVmRow> {
    let vm_snaps: Vec<(String, bool)> = app
        .store
        .vms
        .iter()
        .map(|v| (v.id.clone(), v.badge_has_image))
        .collect();
    let mut tex_by_vm = Vec::with_capacity(vm_snaps.len());
    for (vid, has_img) in &vm_snaps {
        tex_by_vm.push(app.icon_tex_vm_badge(ctx, vid, *has_img));
    }

    app.store
        .vms
        .iter()
        .zip(tex_by_vm)
        .map(|(v, badge_tex)| {
            let state = app.vm_run_state(v);
            let (st_fg, _) = state_colors(state);
            RailVmRow {
                id: v.id.clone(),
                name: v.name.clone(),
                os: v.os_label.clone(),
                ip: v.last_ip.clone(),
                vmx_path: v.vmx_path.clone(),
                app_cnt: v.published_apps.len(),
                no_pwd: v.username.trim().is_empty() || v.password.is_empty(),
                state,
                st_fg,
                vm_busy: app.is_vm_busy(&v.id),
                badge_text: effective_vm_badge_text(v),
                badge_rgb: effective_vm_badge_rgb(v),
                badge_tex,
            }
        })
        .collect()
}

fn format_vm_rail_tooltip(
    name: &str,
    os: &str,
    state: VmRunState,
    ip: &str,
    app_cnt: usize,
    no_pwd: bool,
    vmx_path: &str,
) -> String {
    if i18n::is_en() {
        format!(
            "{}\nOS: {} · State: {}\nIP: {} · Apps: {}{}\nPath: {}",
            name,
            os,
            state.label(),
            if ip.is_empty() { "N/A" } else { ip },
            app_cnt,
            if no_pwd { " · Login not set" } else { "" },
            vmx_path
        )
    } else {
        format!(
            "{}\n系统：{} · 状态：{}\nIP：{} · 已添加应用：{} 个{}\n路径：{}",
            name,
            os,
            state.label(),
            if ip.is_empty() { "未获取" } else { ip },
            app_cnt,
            if no_pwd { " · 尚未填写账号密码" } else { "" },
            vmx_path
        )
    }
}

fn format_wide_vm_subtitle(os: &str, ip: &str, state: VmRunState, no_pwd: bool) -> String {
    if no_pwd {
        format!("{} · {}", os, tr("待填账号密码", "Login needed"))
    } else if !ip.is_empty() && state.is_running() {
        ip.to_string()
    } else {
        format!("{} · {}", os, state.label())
    }
}

fn ui_rail_vm_list(
    ui: &mut egui::Ui,
    app: &mut VmraCompanionApp,
    ctx: &egui::Context,
    expanded: bool,
    list_h: f32,
    action: &mut Option<RailAction>,
) {
    let vm_rows = collect_rail_vm_rows(app, ctx);

    egui::ScrollArea::vertical()
        .id_salt("cmd_rail_vm_scroll")
        .max_height(list_h)
        .show(ui, |ui| {
            if vm_rows.is_empty() && expanded {
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(tr("尚未添加虚拟机", "No VMs added yet"))
                        .size(11.5)
                        .color(CmdPalette::TEXT_3),
                );
            }

            for row in &vm_rows {
                let is_active = matches!(&app.active_tab, ActiveTab::Vm(cur) if cur == &row.id);

                let resp = if expanded {
                    draw_wide_vm_row(ui, row, is_active)
                } else {
                    draw_narrow_vm_badge(ui, row, is_active)
                }
                .on_hover_ui(|ui| {
                    ui.label(format_vm_rail_tooltip(
                        &row.name,
                        &row.os,
                        row.state,
                        &row.ip,
                        row.app_cnt,
                        row.no_pwd,
                        &row.vmx_path,
                    ));
                });

                if resp.clicked() {
                    *action = Some(RailAction::SelectVm(row.id.clone()));
                }

                ui_rail_vm_context_menu(&resp, row, action);
                ui.add_space(if expanded { 4.0 } else { 6.0 });
            }
        });
}

fn rail_ctx_menu_width() -> f32 {
    if i18n::is_en() {
        204.0
    } else {
        172.0
    }
}

fn ui_rail_vm_context_menu(
    resp: &egui::Response,
    row: &RailVmRow,
    action: &mut Option<RailAction>,
) {
    let running = row.state.is_running();
    let suspended = row.state == VmRunState::Suspended;
    let missing = row.state == VmRunState::Missing;
    resp.context_menu(|ui| {
        let menu_w = rail_ctx_menu_width();
        apply_flat_menu_style(ui);
        ui.set_width(menu_w);
        ui.set_min_width(menu_w);
        ui.set_max_width(menu_w);
        ui.spacing_mut().item_spacing.y = 2.0;
        if !running {
            let can_start = !row.vm_busy && !missing;
            let headless_lbl = if suspended {
                tr("静默唤醒", "Resume Headless")
            } else {
                tr("静默开机", "Start Headless")
            };
            let gui_lbl = if suspended {
                tr("窗口唤醒", "Resume in Window")
            } else {
                tr("窗口开机", "Start in Window")
            };
            for (icon, label, act) in [
                (CmdIcon::Play, headless_lbl, VmPowerAction::StartHeadless),
                (CmdIcon::WindowPlay, gui_lbl, VmPowerAction::StartGui),
            ] {
                if cmd_menu_item(ui, menu_w, Some(icon), label, false, can_start).clicked() {
                    *action = Some(RailAction::Power(row.id.clone(), act));
                    ui.close_menu();
                }
            }
        } else {
            for (icon, label, act) in [
                (CmdIcon::Suspend, tr("挂起", "Suspend"), VmPowerAction::Suspend),
                (CmdIcon::Stop, tr("关机", "Shut Down"), VmPowerAction::ShutdownSoft),
                (CmdIcon::Restart, tr("重启", "Restart"), VmPowerAction::Restart),
            ] {
                if cmd_menu_item(ui, menu_w, Some(icon), label, false, !row.vm_busy).clicked() {
                    *action = Some(RailAction::Power(row.id.clone(), act));
                    ui.close_menu();
                }
            }
            if cmd_menu_item(
                ui,
                menu_w,
                Some(CmdIcon::ForceOff),
                tr("强制断电", "Force Off"),
                true,
                !row.vm_busy,
            )
            .clicked()
            {
                *action = Some(RailAction::PowerOffHard(row.id.clone()));
                ui.close_menu();
            }
        }
        ui.separator();
        let can_open_desktop = !row.vm_busy && !missing;
        if let Some(choice) = render_full_desktop_menu_items(ui, menu_w, can_open_desktop) {
            *action = Some(match choice {
                FullDesktopChoice::Rdp => RailAction::LaunchDesktopRdp(row.id.clone()),
                FullDesktopChoice::VmwareWindow => RailAction::LaunchDesktopVmware(row.id.clone()),
            });
            ui.close_menu();
        }
        ui.separator();
        if cmd_menu_item(
            ui,
            menu_w,
            Some(CmdIcon::Edit),
            tr("编辑名称与图标", "Edit Name & Icon"),
            false,
            true,
        )
        .clicked()
        {
            *action = Some(RailAction::EditBadge(row.id.clone()));
            ui.close_menu();
        }
        ui.separator();
        if cmd_menu_item(
            ui,
            menu_w,
            Some(CmdIcon::Trash),
            tr("从库中移除", "Remove from Library"),
            true,
            !row.vm_busy,
        )
        .clicked()
        {
            *action = Some(RailAction::RemoveVm(row.id.clone(), row.name.clone()));
            ui.close_menu();
        }
    });
}

fn ui_rail_footer(
    ui: &mut egui::Ui,
    app: &VmraCompanionApp,
    expanded: bool,
    unadded: usize,
    sep_w: f32,
    action: &mut Option<RailAction>,
) {
    let update_ver = app.has_unskipped_update().map(|u| u.version.clone());
    ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
        if expanded {
            ui.spacing_mut().item_spacing.y = 4.0;
            if draw_wide_rail_entry(
                ui,
                CmdIcon::RailToggle,
                tr("收起侧栏", "Collapse Rail"),
                None,
                false,
                CmdPalette::TEXT_3,
            )
            .on_hover_text(tr("收起为极简图标轨 (Ctrl+B)", "Collapse sidebar (Ctrl+B)"))
            .clicked()
            {
                *action = Some(RailAction::ToggleRail);
            }
            let settings_resp = draw_wide_rail_entry(
                ui,
                CmdIcon::Settings,
                tr("设置", "Settings"),
                None,
                app.active_tab == ActiveTab::Settings,
                CmdPalette::TEXT_2,
            );
            if let Some(ref ver) = update_ver {
                let dot_c = egui::pos2(settings_resp.rect.max.x - 13.0, settings_resp.rect.center().y);
                ui.painter()
                    .circle_filled(dot_c, 3.5, CmdPalette::ACCENT_HOVER);
                let tip = if i18n::is_en() {
                    format!("Settings · Update v{} available", ver)
                } else {
                    format!("设置 · 发现新版本 v{}", ver)
                };
                if settings_resp.on_hover_text(tip).clicked() {
                    *action = Some(RailAction::OpenSettings);
                }
            } else if settings_resp.clicked() {
                *action = Some(RailAction::OpenSettings);
            }
            if draw_wide_rail_entry(
                ui,
                CmdIcon::Plus,
                tr("添加虚拟机", "Add VM"),
                if unadded > 0 {
                    Some(format!("+{}", unadded))
                } else {
                    None
                },
                app.active_tab == ActiveTab::AddVm,
                if unadded > 0 {
                    CmdPalette::ACCENT_HOVER
                } else {
                    CmdPalette::TEXT_1
                },
            )
            .clicked()
            {
                *action = Some(RailAction::OpenAddVm);
            }
        } else {
            ui.spacing_mut().item_spacing.y = 6.0;
            if draw_narrow_rail_icon(ui, CmdIcon::RailToggle, false, CmdPalette::TEXT_3, None)
                .on_hover_text(tr("展开左侧导航轨 (Ctrl+B)", "Expand sidebar (Ctrl+B)"))
                .clicked()
            {
                *action = Some(RailAction::ToggleRail);
            }
            let settings_active = app.active_tab == ActiveTab::Settings;
            let settings_resp = draw_narrow_rail_icon(
                ui,
                CmdIcon::Settings,
                settings_active,
                if settings_active {
                    CmdPalette::ACCENT_HOVER
                } else {
                    CmdPalette::TEXT_2
                },
                None,
            );
            let settings_tip = match &update_ver {
                Some(ver) => {
                    let box_r = egui::Rect::from_center_size(
                        settings_resp.rect.center(),
                        egui::vec2(40.0, 40.0),
                    );
                    let dot_c = egui::pos2(box_r.max.x - 5.0, box_r.min.y + 5.0);
                    ui.painter().circle_filled(dot_c, 4.4, CmdPalette::RAIL);
                    ui.painter()
                        .circle_filled(dot_c, 3.1, CmdPalette::ACCENT_HOVER);
                    if i18n::is_en() {
                        format!("Settings · Update v{} available", ver)
                    } else {
                        format!("设置 · 发现新版本 v{}", ver)
                    }
                }
                None => tr("设置", "Settings").to_string(),
            };
            if settings_resp.on_hover_text(settings_tip).clicked() {
                *action = Some(RailAction::OpenSettings);
            }
            let badge = if unadded > 0 {
                Some(format!("+{}", unadded))
            } else {
                None
            };
            let add_active = app.active_tab == ActiveTab::AddVm;
            if draw_narrow_rail_icon(
                ui,
                CmdIcon::Plus,
                add_active,
                if add_active || unadded > 0 {
                    CmdPalette::ACCENT_HOVER
                } else {
                    CmdPalette::TEXT_1
                },
                badge.as_deref(),
            )
            .on_hover_ui(|ui| {
                if unadded > 0 {
                    ui.label(if i18n::is_en() {
                        format!("Add VM ({} new Windows VM(s) discovered)", unadded)
                    } else {
                        format!("添加虚拟机（本机新发现 {} 台 Windows 虚拟机）", unadded)
                    });
                } else {
                    ui.label(tr(
                        "添加虚拟机（手动选择 .vmx 或扫描本机）",
                        "Add VM (select .vmx or scan local VMware)",
                    ));
                }
            })
            .clicked()
            {
                *action = Some(RailAction::OpenAddVm);
            }
        }

        // 底部区上方细分隔线
        ui.add_space(4.0);
        draw_hairline_divider(ui, sep_w);
        ui.add_space(4.0);
    });
}

fn apply_rail_action(app: &mut VmraCompanionApp, ctx: &egui::Context, action: RailAction) {
    match action {
        RailAction::SelectAllApps => {
            app.active_tab = ActiveTab::AllApps;
            app.persist_ui_prefs();
        }
        RailAction::SelectVm(id) => app.select_vm(id),
        RailAction::OpenAddVm => {
            app.active_tab = ActiveTab::AddVm;
            if app.scanned_cache.is_empty() && !app.is_global_busy() {
                app.scan_local_vms(ctx.clone(), false);
            }
        }
        RailAction::OpenSettings => {
            app.active_tab = ActiveTab::Settings;
            if app.has_unskipped_update().is_some() {
                app.scroll_settings_to_about_frames = 2;
            }
        }
        RailAction::ToggleRail => {
            app.rail_expanded = !app.rail_expanded;
            app.persist_ui_prefs();
        }
        RailAction::Power(id, act) => {
            if let Some(vm) = find_vm(app, &id) {
                app.trigger_power_for_vm(vm, act, ctx.clone());
            }
        }
        RailAction::PowerOffHard(id) => {
            if let Some(vm) = find_vm(app, &id) {
                app.confirm_dialog = Some(ConfirmAction::PowerOffHard { vm });
            }
        }
        RailAction::LaunchDesktopRdp(id) => {
            if let Some(vm) = find_vm(app, &id) {
                app.launch_full_desktop_for_vm(vm, ctx.clone());
            }
        }
        RailAction::LaunchDesktopVmware(id) => {
            if let Some(vm) = find_vm(app, &id) {
                app.open_vm_in_vmware_window(vm, ctx.clone());
            }
        }
        RailAction::EditBadge(id) => app.open_edit_vm_badge(&id),
        RailAction::RemoveVm(id, name) => {
            app.confirm_dialog = Some(ConfirmAction::RemoveVm {
                vm_id: id,
                vm_name: name,
            });
        }
    }
}

fn draw_narrow_rail_icon(
    ui: &mut egui::Ui,
    icon: CmdIcon,
    active: bool,
    icon_col: egui::Color32,
    badge: Option<&str>,
) -> egui::Response {
    let (row_r, resp) = ui.allocate_exact_size(egui::vec2(64.0, 42.0), egui::Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let box_r = egui::Rect::from_center_size(row_r.center(), egui::vec2(40.0, 40.0));
    let p = ui.painter();

    if active {
        p.rect_filled(
            egui::Rect::from_min_size(
                egui::pos2(row_r.min.x, row_r.center().y - 11.0),
                egui::vec2(3.0, 22.0),
            ),
            egui::Rounding {
                nw: 0.0,
                sw: 0.0,
                ne: 2.0,
                se: 2.0,
            },
            CmdPalette::ACCENT,
        );
    }

    let bg = if active {
        CmdPalette::SURFACE_FOCUS
    } else if resp.hovered() {
        CmdPalette::SURFACE_HOVER
    } else {
        egui::Color32::TRANSPARENT
    };
    let stroke = if active {
        egui::Stroke::new(1.0_f32, CmdPalette::ACCENT)
    } else if resp.hovered() {
        egui::Stroke::new(1.0_f32, CmdPalette::BORDER_STRONG)
    } else {
        egui::Stroke::NONE
    };
    p.rect(box_r, egui::Rounding::same(10.0), bg, stroke);
    draw_icon(
        p,
        box_r.center(),
        16.5,
        icon,
        if resp.hovered() && !active {
            egui::Color32::WHITE
        } else {
            icon_col
        },
    );

    if let Some(b) = badge {
        let br = egui::Rect::from_center_size(
            egui::pos2(box_r.max.x - 4.0, box_r.min.y + 4.0),
            egui::vec2(20.0, 14.0),
        );
        p.rect_filled(br, egui::Rounding::same(7.0), CmdPalette::ACCENT_FILL);
        p.text(
            br.center(),
            egui::Align2::CENTER_CENTER,
            b,
            egui::FontId::monospace(9.0),
            egui::Color32::WHITE,
        );
    }
    resp
}

/// 公共渲染：绘制窄轨/宽轨 VM 徽标或在忙碌态显示 Spinner 覆盖（消除两处重复）
fn draw_rail_vm_badge_or_spinner(
    ui: &mut egui::Ui,
    box_r: egui::Rect,
    row: &RailVmRow,
    active: bool,
    hovered: bool,
    spinner_size: f32,
    rounding: f32,
    busy_stroke: egui::Color32,
) {
    if row.vm_busy {
        ui.painter().rect(
            box_r,
            egui::Rounding::same(rounding),
            CmdPalette::SURFACE,
            egui::Stroke::new(1.0_f32, busy_stroke),
        );
        let mut sp_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(box_r)
                .layout(egui::Layout::centered_and_justified(
                    egui::Direction::LeftToRight,
                )),
        );
        sp_ui.add(egui::Spinner::new().size(spinner_size).color(CmdPalette::AMBER));
    } else {
        let eff_rgb = if row.state == VmRunState::Missing {
            (CmdPalette::RED.r(), CmdPalette::RED.g(), CmdPalette::RED.b())
        } else {
            row.badge_rgb
        };
        draw_vm_badge_square(
            ui,
            box_r,
            &row.badge_text,
            eff_rgb,
            row.badge_tex,
            active,
            hovered,
        );
    }
}

fn draw_narrow_vm_badge(ui: &mut egui::Ui, row: &RailVmRow, active: bool) -> egui::Response {
    let (row_r, resp) = ui.allocate_exact_size(egui::vec2(64.0, 44.0), egui::Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let box_r = egui::Rect::from_center_size(row_r.center(), egui::vec2(40.0, 40.0));

    if active {
        ui.painter().rect_filled(
            egui::Rect::from_min_size(
                egui::pos2(row_r.min.x, row_r.center().y - 12.0),
                egui::vec2(3.0, 24.0),
            ),
            egui::Rounding {
                nw: 0.0,
                sw: 0.0,
                ne: 2.0,
                se: 2.0,
            },
            CmdPalette::ACCENT,
        );
    }

    draw_rail_vm_badge_or_spinner(
        ui,
        box_r,
        row,
        active,
        resp.hovered(),
        15.0,
        10.0,
        CmdPalette::ACCENT,
    );

    // 右下角实时微光状态灯（带暗色描边切口）
    let dot_c = egui::pos2(box_r.max.x - 3.5, box_r.max.y - 3.5);
    ui.painter().circle_filled(dot_c, 5.2, CmdPalette::RAIL);
    ui.painter().circle_filled(dot_c, 3.5, row.st_fg);

    // 未设密码时右上角提示微小暖金点
    if row.no_pwd && !row.vm_busy {
        let warn_c = egui::pos2(box_r.max.x - 4.0, box_r.min.y + 4.0);
        ui.painter().circle_filled(warn_c, 3.0, CmdPalette::AMBER);
    }
    resp
}

fn draw_wide_vm_row(ui: &mut egui::Ui, row: &RailVmRow, active: bool) -> egui::Response {
    let w = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(egui::vec2(w, 46.0), egui::Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);

    let bg = if active {
        CmdPalette::SURFACE_FOCUS
    } else if resp.hovered() {
        CmdPalette::SURFACE_HOVER
    } else {
        egui::Color32::TRANSPARENT
    };
    let stroke = if active {
        egui::Stroke::new(1.0_f32, CmdPalette::ACCENT)
    } else if resp.hovered() {
        egui::Stroke::new(1.0_f32, CmdPalette::BORDER)
    } else {
        egui::Stroke::NONE
    };
    ui.painter().rect(r, egui::Rounding::same(8.0), bg, stroke);

    let badge_r = egui::Rect::from_min_size(
        egui::pos2(r.min.x + 8.0, r.center().y - 16.0),
        egui::vec2(32.0, 32.0),
    );
    draw_rail_vm_badge_or_spinner(
        ui,
        badge_r,
        row,
        active,
        resp.hovered(),
        12.0,
        7.5,
        CmdPalette::BORDER,
    );
    let dot_c = egui::pos2(badge_r.max.x - 2.0, badge_r.max.y - 2.0);
    ui.painter().circle_filled(dot_c, 4.2, CmdPalette::RAIL);
    ui.painter().circle_filled(dot_c, 2.8, row.st_fg);

    let text_rect = egui::Rect::from_min_max(
        egui::pos2(badge_r.max.x + 8.0, r.min.y + 6.0),
        egui::pos2(r.max.x - 28.0, r.max.y - 6.0),
    );
    {
        let mut txt_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(text_rect)
                .layout(egui::Layout::top_down(egui::Align::LEFT)),
        );
        txt_ui.set_clip_rect(text_rect.intersect(ui.clip_rect()));
        txt_ui.spacing_mut().item_spacing.y = 2.0;
        txt_ui.add(
            egui::Label::new(
                egui::RichText::new(&row.name).size(12.5).strong().color(
                    if row.state == VmRunState::Missing {
                        CmdPalette::RED
                    } else if active {
                        egui::Color32::WHITE
                    } else {
                        CmdPalette::TEXT_1
                    },
                ),
            )
            .truncate(),
        );
        let sub = format_wide_vm_subtitle(&row.os, &row.ip, row.state, row.no_pwd);
        txt_ui.add(
            egui::Label::new(
                egui::RichText::new(sub)
                    .monospace()
                    .size(10.0)
                    .color(if row.no_pwd {
                        CmdPalette::AMBER
                    } else {
                        CmdPalette::TEXT_3
                    }),
            )
            .truncate(),
        );
    }

    if row.app_cnt > 0 {
        ui.painter().text(
            egui::pos2(r.max.x - 10.0, r.center().y),
            egui::Align2::RIGHT_CENTER,
            format!("{}", row.app_cnt),
            egui::FontId::monospace(10.5),
            if active {
                CmdPalette::ACCENT_HOVER
            } else {
                CmdPalette::TEXT_3
            },
        );
    }

    resp
}

fn draw_wide_rail_entry(
    ui: &mut egui::Ui,
    icon: CmdIcon,
    label: &str,
    badge: Option<String>,
    active: bool,
    accent: egui::Color32,
) -> egui::Response {
    let w = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(egui::vec2(w, 32.0), egui::Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let p = ui.painter();
    let bg = if active {
        CmdPalette::SURFACE_FOCUS
    } else if resp.hovered() {
        CmdPalette::SURFACE_HOVER
    } else {
        egui::Color32::TRANSPARENT
    };
    let stroke = if active {
        egui::Stroke::new(1.0_f32, CmdPalette::ACCENT)
    } else {
        egui::Stroke::NONE
    };
    p.rect(r, egui::Rounding::same(6.5), bg, stroke);
    draw_icon(
        p,
        egui::pos2(r.min.x + 17.0, r.center().y),
        14.0,
        icon,
        if active {
            CmdPalette::ACCENT_HOVER
        } else {
            accent
        },
    );
    p.text(
        egui::pos2(r.min.x + 34.0, r.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(12.5),
        if active || resp.hovered() {
            egui::Color32::WHITE
        } else {
            CmdPalette::TEXT_1
        },
    );
    if let Some(b) = badge {
        p.text(
            egui::pos2(r.max.x - 10.0, r.center().y),
            egui::Align2::RIGHT_CENTER,
            b,
            egui::FontId::monospace(10.5),
            if active {
                CmdPalette::ACCENT_HOVER
            } else {
                accent
            },
        );
    }
    resp
}

fn find_vm(app: &VmraCompanionApp, id: &str) -> Option<VmRecord> {
    app.store.vms.iter().find(|v| v.id == id).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_vm_rail_tooltip_and_subtitle() {
        let tip = format_vm_rail_tooltip(
            "Win10-Dev",
            "Win10",
            VmRunState::Running,
            "192.168.10.8",
            3,
            false,
            r"D:\VMs\Win10.vmx",
        );
        assert!(tip.contains("Win10-Dev"));
        assert!(tip.contains("192.168.10.8"));
        assert!(tip.contains('3'));

        let tip_no_ip = format_vm_rail_tooltip(
            "Win7",
            "Win7",
            VmRunState::Stopped,
            "",
            0,
            true,
            r"D:\VMs\Win7.vmx",
        );
        assert!(tip_no_ip.contains(tr("未获取", "N/A")));
        assert!(tip_no_ip.contains(tr("尚未填写账号密码", "Login not set")));

        assert_eq!(
            format_wide_vm_subtitle("Win10", "10.0.0.2", VmRunState::Running, false),
            "10.0.0.2"
        );
        assert_eq!(
            format_wide_vm_subtitle("Win10", "10.0.0.2", VmRunState::Running, true),
            format!("Win10 · {}", tr("待填账号密码", "Login needed"))
        );
        assert_eq!(
            format_wide_vm_subtitle("Win10", "10.0.0.2", VmRunState::Suspended, false),
            format!("Win10 · {}", VmRunState::Suspended.label())
        );
    }
}
