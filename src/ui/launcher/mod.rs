mod query;
mod views;

use self::query::{
    build_delete_confirm_groups, build_delete_confirm_single, count_pinned_and_unpinned,
    group_pairs_by_vm, matches_launcher_entry, sort_launcher_entries, step_selection_index,
    EntryAction, LauncherEntryRef,
};
use self::views::{ui_render_grid_view, ui_render_list_view, LauncherRenderCtx, ListSectionInfo};
use crate::app::{ActiveTab, AppFilterMode, AppLayoutMode, VmSubView, VmraCompanionApp};
use crate::i18n::{self, tr};
use crate::model::{PublishedApp, VmRunState};
use crate::ui::theme::{
    batch_action_bar, danger_btn, draw_hairline_divider, draw_icon, filter_pill, ghost_icon_btn,
    icon_badge_box, meta_badge, multi_select_toggle_btn, primary_btn, secondary_btn,
    show_full_desktop_mode_popup, state_colors, status_pill, underline_tab, view_mode_toggle,
    workspace_header, CmdIcon, CmdPalette, FullDesktopChoice,
};
use eframe::egui;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BatchBarAction {
    ToggleAll,
    CreateShortcuts,
    DeleteSelected,
    Exit,
}

#[derive(Clone, Copy)]
struct SearchBarSpec<'a> {
    hint: &'a str,
    request_focus: bool,
    layout: Option<AppLayoutMode>,
    inspector_active: bool,
}

#[derive(Clone, Copy)]
struct SearchBarEvents {
    down_from_search: bool,
    enter_from_search: bool,
    new_layout: Option<AppLayoutMode>,
    toggle_inspector: bool,
}

#[derive(Clone, Copy)]
struct SingleVmCtx<'a> {
    vm_idx: usize,
    vm_id: &'a str,
    subview: VmSubView,
    state: VmRunState,
    vm_busy: bool,
    wide_inspector: bool,
}

/// 跨全部虚拟机统一命令启动中心（打开程序即直达最高频场景）
pub fn ui_all_apps_stage(
    app: &mut VmraCompanionApp,
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    wide_inspector: bool,
) {
    let total_published = app.total_published_apps_count();
    let inspector_active = if wide_inspector {
        app.show_inspector
    } else {
        app.narrow_inspector_open
    };
    let search_events = ui_command_search_bar(
        ui,
        &mut app.global_app_search,
        SearchBarSpec {
            hint: tr(
                "搜索跨虚拟机应用名称、EXE 或启动参数...",
                "Search apps, EXE names, or arguments across all VMs...",
            ),
            request_focus: app.focus_search_next,
            layout: (total_published > 0).then_some(app.app_layout),
            inspector_active,
        },
    );
    app.focus_search_next = false;
    apply_search_bar_events(app, search_events, wide_inspector);

    // 收集并筛选全部已发布应用（仅保存索引，零 PublishedApp 克隆）
    let q_lower = app.global_app_search.trim().to_lowercase();
    let mut entries: Vec<LauncherEntryRef> = Vec::with_capacity(total_published);
    for (vm_idx, vm) in app.store.vms.iter().enumerate() {
        let vm_state = app.vm_run_state(vm);
        let vm_busy = app.is_vm_busy(&vm.id);
        for (app_idx, pa) in vm.published_apps.iter().enumerate() {
            if matches_launcher_entry(pa, Some(&vm.name), app.app_filter, &q_lower) {
                entries.push(LauncherEntryRef {
                    vm_idx,
                    app_idx,
                    vm_state,
                    vm_busy,
                });
            }
        }
    }
    sort_launcher_entries(&mut entries, &app.store.vms, app.app_filter, app.sort_asc);

    egui::Frame::none()
        .inner_margin(egui::Margin::symmetric(20.0, 14.0))
        .show(ui, |ui| {
            ui_all_apps_toolbar(app, ui, total_published, entries.len());
            ui.add_space(12.0);

            if app.global_multi_select {
                ui_all_apps_batch_bar(app, ctx, ui, &entries);
                ui.add_space(10.0);
            }

            let kb = handle_launcher_keyboard(
                app,
                ctx,
                &entries,
                None,
                search_events.down_from_search,
                search_events.enter_from_search,
            );
            if matches!(kb, KeyboardOutcome::Launched) {
                return;
            }

            if entries.is_empty() {
                ui_all_apps_empty_state(app, ctx, ui, !q_lower.is_empty());
                return;
            }

            ui_render_entries(
                app,
                ctx,
                ui,
                &entries,
                true,
                None,
                matches!(kb, KeyboardOutcome::SelectionChanged),
            );
        });
}

fn ui_all_apps_toolbar(
    app: &mut VmraCompanionApp,
    ui: &mut egui::Ui,
    total_published: usize,
    shown_count: usize,
) {
    ui.horizontal_wrapped(|ui| {
        ui.label(
            egui::RichText::new(tr("全部应用", "All Apps"))
                .size(17.5)
                .strong()
                .color(CmdPalette::TEXT_1),
        );
        if total_published == 0 {
            return;
        }
        ui.add_space(4.0);
        let summary_badge = if i18n::is_en() {
            format!("{} apps · {} VMs", shown_count, app.store.vms.len())
        } else {
            format!("{} 个应用 · {} 台虚拟机", shown_count, app.store.vms.len())
        };
        meta_badge(ui, &summary_badge, CmdPalette::TEXT_2, CmdPalette::SURFACE);
        ui.add_space(8.0);
        for (label, mode) in [
            (tr("全部", "All"), AppFilterMode::All),
            (tr("置顶收藏", "Pinned"), AppFilterMode::Pinned),
            (tr("最近启动", "Recent"), AppFilterMode::Recent),
        ] {
            if filter_pill(ui, label, app.app_filter == mode).clicked() {
                app.app_filter = mode;
            }
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if shown_count > 1 && app.app_filter != AppFilterMode::Recent {
                ui_sort_toggle_btn(app, ui);
            }
            if (shown_count > 0 || app.global_multi_select)
                && multi_select_toggle_btn(ui, app.global_multi_select, true).clicked()
            {
                app.global_multi_select = !app.global_multi_select;
                if !app.global_multi_select {
                    app.global_selected_apps.clear();
                }
            }
        });
    });
}

fn ui_all_apps_batch_bar(
    app: &mut VmraCompanionApp,
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    entries: &[LauncherEntryRef],
) {
    let checked_cnt = app.global_selected_apps.len();
    let all_selected = !entries.is_empty() && {
        let checked_view: HashSet<(&str, &str)> = app
            .global_selected_apps
            .iter()
            .map(|(v, a)| (v.as_str(), a.as_str()))
            .collect();
        entries.iter().all(|e| {
            let vm = &app.store.vms[e.vm_idx];
            let pa = &vm.published_apps[e.app_idx];
            checked_view.contains(&(vm.id.as_str(), pa.alias.as_str()))
        })
    };

    let Some(act) = draw_launcher_batch_bar(ui, checked_cnt, entries.len(), all_selected, true)
    else {
        return;
    };

    match act {
        BatchBarAction::ToggleAll => {
            if all_selected {
                app.global_selected_apps.clear();
            } else {
                for e in entries {
                    let vm = &app.store.vms[e.vm_idx];
                    let pa = &vm.published_apps[e.app_idx];
                    app.global_selected_apps
                        .insert((vm.id.clone(), pa.alias.clone()));
                }
            }
        }
        BatchBarAction::CreateShortcuts if checked_cnt > 0 => {
            let groups = group_pairs_by_vm(app.global_selected_apps.iter().cloned());
            for (vid, aliases) in groups {
                let alias_set: HashSet<&str> = aliases.iter().map(String::as_str).collect();
                let picked = app
                    .store
                    .vms
                    .iter()
                    .find(|v| v.id == vid)
                    .map(|vm| {
                        let apps: Vec<PublishedApp> = vm
                            .published_apps
                            .iter()
                            .filter(|a| alias_set.contains(a.alias.as_str()))
                            .cloned()
                            .collect();
                        (vm.clone(), apps)
                    });
                if let Some((vm, apps_vec)) = picked {
                    if !apps_vec.is_empty() {
                        app.spawn_create_shortcuts(vm, apps_vec, ctx.clone());
                    }
                }
            }
        }
        BatchBarAction::DeleteSelected if checked_cnt > 0 => {
            let groups = group_pairs_by_vm(app.global_selected_apps.iter().cloned());
            app.confirm_dialog = Some(build_delete_confirm_groups(groups, checked_cnt));
        }
        BatchBarAction::Exit => {
            app.global_multi_select = false;
            app.global_selected_apps.clear();
        }
        _ => {}
    }
}

/// 单台虚拟机工作台（统一顶部命令栏 + Linear 下划线子导航 + 四大功能视图）
pub fn ui_single_vm_stage(
    app: &mut VmraCompanionApp,
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    vm_id: &str,
    wide_inspector: bool,
) {
    let Some(vm_idx) = app.store.vms.iter().position(|v| v.id == vm_id) else {
        app.active_tab = ActiveTab::AllApps;
        return;
    };
    let vm_ctx = SingleVmCtx {
        vm_idx,
        vm_id,
        subview: app.current_subview(vm_id),
        state: app.vm_run_state(&app.store.vms[vm_idx]),
        vm_busy: app.is_vm_busy(vm_id),
        wide_inspector,
    };

    let (show_top_search, down_from_search, enter_from_search) =
        ui_single_vm_top_search(app, ui, vm_ctx);

    ui_single_vm_header_bar(app, ctx, ui, vm_ctx, show_top_search);

    draw_hairline_divider(ui, ui.available_width());

    // 根据子视图分发内容
    egui::Frame::none()
        .inner_margin(egui::Margin::symmetric(20.0, 14.0))
        .show(ui, |ui| match vm_ctx.subview {
            VmSubView::Apps => {
                ui_single_vm_apps_content(
                    app,
                    ctx,
                    ui,
                    vm_ctx,
                    down_from_search,
                    enter_from_search,
                );
            }
            VmSubView::Discover => crate::ui::vm_views::ui_vm_discover(app, ctx, ui, vm_id),
            VmSubView::Health => crate::ui::vm_views::ui_vm_health(app, ctx, ui, vm_id),
            VmSubView::Settings => crate::ui::vm_views::ui_vm_settings(app, ctx, ui, vm_id),
        });
}

fn ui_single_vm_top_search(
    app: &mut VmraCompanionApp,
    ui: &mut egui::Ui,
    vm_ctx: SingleVmCtx<'_>,
) -> (bool, bool, bool) {
    let discover_has_search_target = app
        .candidates_by_vm
        .get(vm_ctx.vm_id)
        .map(|r| !r.items.is_empty())
        .unwrap_or(false)
        || app
            .vm_ui
            .get(vm_ctx.vm_id)
            .map(|s| !s.candidate_filter.trim().is_empty())
            .unwrap_or(false);
    let show_top_search = matches!(vm_ctx.subview, VmSubView::Apps)
        || (vm_ctx.subview == VmSubView::Discover && discover_has_search_target);
    if !show_top_search {
        return (false, false, false);
    }

    let vm_name = app.store.vms[vm_ctx.vm_idx].name.clone();
    let has_apps = !app.store.vms[vm_ctx.vm_idx].published_apps.is_empty();
    let request_focus = app.focus_search_next;
    app.focus_search_next = false;
    let inspector_active = if vm_ctx.wide_inspector {
        app.show_inspector
    } else {
        app.narrow_inspector_open
    };

    match vm_ctx.subview {
        VmSubView::Apps => {
            let layout = has_apps.then_some(app.app_layout);
            let hint = if i18n::is_en() {
                format!("Search apps, EXE names, or arguments in \"{}\"...", vm_name)
            } else {
                format!("在「{}」中搜索应用名称、EXE 或参数...", vm_name)
            };
            let ev = {
                let search = &mut app.vm_ui_mut(vm_ctx.vm_id).app_search;
                ui_command_search_bar(
                    ui,
                    search,
                    SearchBarSpec {
                        hint: &hint,
                        request_focus,
                        layout,
                        inspector_active,
                    },
                )
            };
            apply_search_bar_events(app, ev, vm_ctx.wide_inspector);
            (true, ev.down_from_search, ev.enter_from_search)
        }
        VmSubView::Discover => {
            let hint = if i18n::is_en() {
                format!("Filter scanned software in \"{}\" by name or path...", vm_name)
            } else {
                format!("在「{}」扫描结果中按名称或路径筛选软件...", vm_name)
            };
            let ev = {
                let filter = &mut app.vm_ui_mut(vm_ctx.vm_id).candidate_filter;
                ui_command_search_bar(
                    ui,
                    filter,
                    SearchBarSpec {
                        hint: &hint,
                        request_focus,
                        layout: None,
                        inspector_active,
                    },
                )
            };
            apply_search_bar_events(app, ev, vm_ctx.wide_inspector);
            (true, false, false)
        }
        _ => (false, false, false),
    }
}

fn ui_single_vm_header_bar(
    app: &mut VmraCompanionApp,
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    vm_ctx: SingleVmCtx<'_>,
    show_top_search: bool,
) {
    let health_badge = app.health_by_vm.get(vm_ctx.vm_id).map(|items| {
        let fails = items.iter().filter(|x| x.level != "ok").count();
        if fails == 0 {
            (format!("{}/{}", items.len(), items.len()), CmdPalette::GREEN)
        } else {
            (format!("!{}", fails), CmdPalette::AMBER)
        }
    });
    let settings_dirty = app
        .vm_ui
        .get(vm_ctx.vm_id)
        .and_then(|s| s.settings_draft.as_ref())
        .map(|d| d.is_dirty(&app.store.vms[vm_ctx.vm_idx]))
        .unwrap_or(false);

    enum HeaderAction {
        CopyIp,
        GoSettings,
        ToggleInspector,
        LaunchDesktopRdp,
        LaunchDesktopVmware,
        SyncPublished,
        GoApps,
        GoDiscover,
        GoHealth,
        ToggleSort,
        ToggleMultiSelect,
    }
    let mut header_action: Option<HeaderAction> = None;

    egui::Frame::none()
        .fill(CmdPalette::CANVAS)
        .inner_margin(egui::Margin {
            left: 20.0,
            right: 20.0,
            top: 12.0,
            bottom: 0.0,
        })
        .show(ui, |ui| {
            let vm = &app.store.vms[vm_ctx.vm_idx];
            let header_w = ui.available_width();

            let draw_vm_identity = |ui: &mut egui::Ui, act: &mut Option<HeaderAction>| {
                ui.label(
                    egui::RichText::new(&vm.name)
                        .size(17.5)
                        .strong()
                        .color(CmdPalette::TEXT_1),
                );
                let (st_fg, st_bg) = state_colors(vm_ctx.state);
                status_pill(ui, vm_ctx.state.label(), st_fg, st_bg);

                if vm.last_ip.is_empty() {
                    ui.label(
                        egui::RichText::new(tr("等待获取 IP", "Waiting for IP"))
                            .monospace()
                            .size(11.5)
                            .color(CmdPalette::TEXT_3),
                    );
                } else {
                    let ip_txt = format!("{}:{}", vm.last_ip, vm.rdp_port);
                    let ip_resp = ui
                        .add(
                            egui::Label::new(
                                egui::RichText::new(ip_txt)
                                    .monospace()
                                    .size(11.5)
                                    .color(CmdPalette::TEXT_2),
                            )
                            .sense(egui::Sense::click()),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(tr("点击复制 IP 地址", "Click to copy IP address"));
                    if ip_resp.clicked() {
                        *act = Some(HeaderAction::CopyIp);
                    }
                }

                meta_badge(ui, &vm.os_label, CmdPalette::TEXT_2, CmdPalette::SURFACE);

                if (vm.username.trim().is_empty() || vm.password.is_empty())
                    && vm_ctx.subview != VmSubView::Settings
                {
                    let warn_resp = ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new(tr("待填写账号密码", "Login Needed"))
                                    .size(11.0)
                                    .color(CmdPalette::AMBER),
                            )
                            .fill(CmdPalette::AMBER_SOFT)
                            .stroke(egui::Stroke::new(1.0_f32, CmdPalette::AMBER))
                            .rounding(10.0_f32),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(tr(
                            "点击前往设置填写 Windows 管理员用户名和密码",
                            "Open Settings to enter the Windows administrator username and password",
                        ));
                    if warn_resp.clicked() {
                        *act = Some(HeaderAction::GoSettings);
                    }
                }
            };

            let draw_vm_quick_actions = |ui: &mut egui::Ui, act: &mut Option<HeaderAction>| {
                if !show_top_search {
                    let insp_active = if vm_ctx.wide_inspector {
                        app.show_inspector
                    } else {
                        app.narrow_inspector_open
                    };
                    if ghost_icon_btn(
                        ui,
                        CmdIcon::Inspector,
                        tr("显示/隐藏右侧栏 (Ctrl+I)", "Toggle Sidebar (Ctrl+I)"),
                        true,
                        insp_active,
                    )
                    .clicked()
                    {
                        *act = Some(HeaderAction::ToggleInspector);
                    }
                }
                let can_open_desktop = !vm_ctx.vm_busy && vm_ctx.state != VmRunState::Missing;
                let desktop_popup_id = ui.id().with(("vm_header_desktop_mode", vm_ctx.vm_id));
                let desktop_resp = secondary_btn(
                    ui,
                    Some(CmdIcon::Desktop),
                    tr("打开桌面", "Open Desktop"),
                    can_open_desktop,
                    false,
                )
                .on_hover_text(tr(
                    "选择打开方式：远程桌面 (RDP) 或 VMware 控制台",
                    "Choose how to open: Remote Desktop (RDP) or VMware Console",
                ));
                if desktop_resp.clicked() && can_open_desktop {
                    ui.memory_mut(|m| m.toggle_popup(desktop_popup_id));
                }
                if let Some(choice) = show_full_desktop_mode_popup(
                    ui,
                    desktop_popup_id,
                    &desktop_resp,
                    can_open_desktop,
                ) {
                    *act = Some(match choice {
                        FullDesktopChoice::Rdp => HeaderAction::LaunchDesktopRdp,
                        FullDesktopChoice::VmwareWindow => HeaderAction::LaunchDesktopVmware,
                    });
                }
                if ghost_icon_btn(
                    ui,
                    CmdIcon::Sync,
                    tr(
                        "同步虚拟机内已添加应用与图标 (F5)",
                        "Sync added apps and icons from VM (F5)",
                    ),
                    !vm_ctx.vm_busy,
                    false,
                )
                .clicked()
                {
                    *act = Some(HeaderAction::SyncPublished);
                }
            };

            if header_w >= 540.0 {
                ui.allocate_ui_with_layout(
                    egui::vec2(header_w, 30.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        draw_vm_identity(ui, &mut header_action);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            draw_vm_quick_actions(ui, &mut header_action);
                        });
                    },
                );
            } else {
                ui.horizontal_wrapped(|ui| draw_vm_identity(ui, &mut header_action));
                ui.add_space(4.0);
                ui.horizontal(|ui| draw_vm_quick_actions(ui, &mut header_action));
            }

            ui.add_space(6.0);

            // 第二行：Linear 下划线分段导航
            let nav_w = ui.available_width();
            let app_cnt = vm.published_apps.len();
            let no_pwd = vm.username.trim().is_empty() || vm.password.is_empty();
            let multi_on = app
                .vm_ui
                .get(vm_ctx.vm_id)
                .map(|s| s.multi_select_mode)
                .unwrap_or(false);
            let sort_asc = app.sort_asc;

            let draw_subnav = |ui: &mut egui::Ui, act: &mut Option<HeaderAction>| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let cnt_badge = (app_cnt > 0).then(|| app_cnt.to_string());
                if underline_tab(
                    ui,
                    tr("应用列表", "Apps"),
                    cnt_badge.as_deref(),
                    Some(if vm_ctx.subview == VmSubView::Apps {
                        CmdPalette::ACCENT_HOVER
                    } else {
                        CmdPalette::TEXT_3
                    }),
                    vm_ctx.subview == VmSubView::Apps,
                    true,
                )
                .clicked()
                {
                    *act = Some(HeaderAction::GoApps);
                }

                if underline_tab(
                    ui,
                    tr("添加应用", "Discover"),
                    None,
                    None,
                    vm_ctx.subview == VmSubView::Discover,
                    !vm_ctx.vm_busy,
                )
                .clicked()
                {
                    *act = Some(HeaderAction::GoDiscover);
                }

                let (h_txt, h_col) = match &health_badge {
                    Some((t, c)) => (Some(t.as_str()), Some(*c)),
                    None => (None, None),
                };
                if underline_tab(
                    ui,
                    tr("环境检测", "Health"),
                    h_txt,
                    h_col,
                    vm_ctx.subview == VmSubView::Health,
                    !vm_ctx.vm_busy,
                )
                .clicked()
                {
                    *act = Some(HeaderAction::GoHealth);
                }

                let settings_badge = if settings_dirty {
                    Some("*")
                } else if no_pwd {
                    Some("●")
                } else {
                    None
                };
                if underline_tab(
                    ui,
                    tr("设置", "Settings"),
                    settings_badge,
                    Some(CmdPalette::AMBER),
                    vm_ctx.subview == VmSubView::Settings,
                    true,
                )
                .clicked()
                {
                    *act = Some(HeaderAction::GoSettings);
                }

                if vm_ctx.subview == VmSubView::Apps {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if app_cnt > 1 && draw_sort_icon_btn(ui, sort_asc).clicked() {
                            *act = Some(HeaderAction::ToggleSort);
                        }
                        if (app_cnt > 0 || multi_on)
                            && multi_select_toggle_btn(ui, multi_on, true).clicked()
                        {
                            *act = Some(HeaderAction::ToggleMultiSelect);
                        }
                    });
                }
            };

            if nav_w >= 460.0 {
                ui.allocate_ui_with_layout(
                    egui::vec2(nav_w, 32.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| draw_subnav(ui, &mut header_action),
                );
            } else {
                ui.horizontal_wrapped(|ui| draw_subnav(ui, &mut header_action));
            }
        });

    if let Some(act) = header_action {
        match act {
            HeaderAction::CopyIp => {
                let ip = app.store.vms[vm_ctx.vm_idx].last_ip.clone();
                let log_msg = if i18n::is_en() {
                    format!("Copied VM IP: {}", ip)
                } else {
                    format!("已复制虚拟机 IP：{}", ip)
                };
                app.copy_text_with_log(ctx, ip, log_msg);
            }
            HeaderAction::GoSettings => app.set_subview(vm_ctx.vm_id, VmSubView::Settings),
            HeaderAction::ToggleInspector => app.toggle_inspector(vm_ctx.wide_inspector),
            HeaderAction::LaunchDesktopRdp => {
                let vm = app.store.vms[vm_ctx.vm_idx].clone();
                app.launch_full_desktop_for_vm(vm, ctx.clone());
            }
            HeaderAction::LaunchDesktopVmware => {
                let vm = app.store.vms[vm_ctx.vm_idx].clone();
                app.open_vm_in_vmware_window(vm, ctx.clone());
            }
            HeaderAction::SyncPublished => app.sync_published(ctx.clone()),
            HeaderAction::GoApps => app.set_subview(vm_ctx.vm_id, VmSubView::Apps),
            HeaderAction::GoDiscover => {
                if app
                    .candidates_by_vm
                    .get(vm_ctx.vm_id)
                    .map(|r| r.items.is_empty())
                    .unwrap_or(true)
                {
                    app.scan_candidates(ctx.clone());
                } else {
                    app.set_subview(vm_ctx.vm_id, VmSubView::Discover);
                }
            }
            HeaderAction::GoHealth => {
                if app
                    .health_by_vm
                    .get(vm_ctx.vm_id)
                    .map(|v| v.is_empty())
                    .unwrap_or(true)
                {
                    app.run_health(false, ctx.clone());
                } else {
                    app.set_subview(vm_ctx.vm_id, VmSubView::Health);
                }
            }
            HeaderAction::ToggleSort => {
                app.sort_asc = !app.sort_asc;
                app.persist_ui_prefs();
            }
            HeaderAction::ToggleMultiSelect => {
                let st = app.vm_ui_mut(vm_ctx.vm_id);
                st.multi_select_mode = !st.multi_select_mode;
                if !st.multi_select_mode {
                    st.selected_app_aliases.clear();
                }
            }
        }
    }
}

fn ui_single_vm_apps_content(
    app: &mut VmraCompanionApp,
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    vm_ctx: SingleVmCtx<'_>,
    down_from_search: bool,
    enter_from_search: bool,
) {
    let q_lower = app
        .vm_ui
        .get(vm_ctx.vm_id)
        .map(|s| s.app_search.trim().to_lowercase())
        .unwrap_or_default();

    let mut entries: Vec<LauncherEntryRef> = app.store.vms[vm_ctx.vm_idx]
        .published_apps
        .iter()
        .enumerate()
        .filter(|(_, pa)| matches_launcher_entry(pa, None, AppFilterMode::All, &q_lower))
        .map(|(app_idx, _)| LauncherEntryRef {
            vm_idx: vm_ctx.vm_idx,
            app_idx,
            vm_state: vm_ctx.state,
            vm_busy: vm_ctx.vm_busy,
        })
        .collect();
    sort_launcher_entries(&mut entries, &app.store.vms, AppFilterMode::All, app.sort_asc);

    let multi_mode = app
        .vm_ui
        .get(vm_ctx.vm_id)
        .map(|s| s.multi_select_mode)
        .unwrap_or(false);
    if multi_mode {
        ui_single_vm_batch_bar(
            app,
            ctx,
            ui,
            vm_ctx.vm_idx,
            vm_ctx.vm_id,
            vm_ctx.vm_busy,
            &entries,
        );
        ui.add_space(10.0);
    }

    let kb = handle_launcher_keyboard(
        app,
        ctx,
        &entries,
        Some(vm_ctx.vm_id),
        down_from_search,
        enter_from_search,
    );
    if matches!(kb, KeyboardOutcome::Launched) {
        return;
    }

    if entries.is_empty() {
        ui_single_vm_empty_state(
            app,
            ctx,
            ui,
            vm_ctx.vm_id,
            !q_lower.is_empty(),
            vm_ctx.vm_busy,
        );
        return;
    }

    ui_render_entries(
        app,
        ctx,
        ui,
        &entries,
        false,
        Some(vm_ctx.vm_id),
        matches!(kb, KeyboardOutcome::SelectionChanged),
    );
}

fn ui_single_vm_batch_bar(
    app: &mut VmraCompanionApp,
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    vm_idx: usize,
    vm_id: &str,
    vm_busy: bool,
    entries: &[LauncherEntryRef],
) {
    let checked_cnt = app
        .vm_ui
        .get(vm_id)
        .map(|s| s.selected_app_aliases.len())
        .unwrap_or(0);
    let all_selected = !entries.is_empty()
        && app
            .vm_ui
            .get(vm_id)
            .map(|s| {
                let apps = &app.store.vms[vm_idx].published_apps;
                entries
                    .iter()
                    .all(|e| s.selected_app_aliases.contains(&apps[e.app_idx].alias))
            })
            .unwrap_or(false);

    let Some(act) =
        draw_launcher_batch_bar(ui, checked_cnt, entries.len(), all_selected, !vm_busy)
    else {
        return;
    };

    match act {
        BatchBarAction::ToggleAll => {
            if all_selected {
                app.vm_ui_mut(vm_id).selected_app_aliases.clear();
            } else {
                let aliases: Vec<String> = entries
                    .iter()
                    .map(|e| app.store.vms[vm_idx].published_apps[e.app_idx].alias.clone())
                    .collect();
                let st = app.vm_ui_mut(vm_id);
                for al in aliases {
                    st.selected_app_aliases.insert(al);
                }
            }
        }
        BatchBarAction::CreateShortcuts if checked_cnt > 0 => {
            let picked: Vec<PublishedApp> = app
                .vm_ui
                .get(vm_id)
                .map(|st| {
                    app.store.vms[vm_idx]
                        .published_apps
                        .iter()
                        .filter(|a| st.selected_app_aliases.contains(&a.alias))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            if !picked.is_empty() {
                let vm = app.store.vms[vm_idx].clone();
                app.spawn_create_shortcuts(vm, picked, ctx.clone());
            }
        }
        BatchBarAction::DeleteSelected if checked_cnt > 0 => {
            let aliases: Vec<String> = app
                .vm_ui
                .get(vm_id)
                .map(|st| st.selected_app_aliases.iter().cloned().collect())
                .unwrap_or_default();
            let cnt = aliases.len();
            app.confirm_dialog =
                Some(build_delete_confirm_groups(vec![(vm_id.to_string(), aliases)], cnt));
        }
        BatchBarAction::Exit => {
            let st = app.vm_ui_mut(vm_id);
            st.multi_select_mode = false;
            st.selected_app_aliases.clear();
        }
        _ => {}
    }
}

fn ui_single_vm_empty_state(
    app: &mut VmraCompanionApp,
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    vm_id: &str,
    has_query: bool,
    vm_busy: bool,
) {
    ui.add_space(52.0);
    ui.vertical_centered(|ui| {
        if has_query {
            ui.label(
                egui::RichText::new(tr("未找到匹配的应用", "No matching apps found"))
                    .size(15.0)
                    .strong()
                    .color(CmdPalette::TEXT_1),
            );
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(tr(
                    "试试换一个关键词，或按 Esc 清空搜索。",
                    "Try a different keyword or press Esc to clear search.",
                ))
                .size(12.0)
                .color(CmdPalette::TEXT_2),
            );
            ui.add_space(12.0);
            if secondary_btn(
                ui,
                Some(CmdIcon::Close),
                tr("清空搜索条件", "Clear Search"),
                true,
                false,
            )
            .clicked()
            {
                app.vm_ui_mut(vm_id).app_search.clear();
            }
        } else if vm_busy {
            ui.add(egui::Spinner::new().size(22.0).color(CmdPalette::ACCENT));
            ui.add_space(10.0);
            ui.label(
                egui::RichText::new(&app.last_status.message)
                    .size(12.5)
                    .color(CmdPalette::TEXT_2),
            );
        } else {
            ui.label(
                egui::RichText::new(tr("还没有添加任何应用", "No apps added yet"))
                    .size(15.5)
                    .strong()
                    .color(CmdPalette::TEXT_1),
            );
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(tr(
                    "同步虚拟机内已有应用，或扫描桌面与开始菜单一键添加。",
                    "Sync existing apps from this VM, or scan its Desktop and Start Menu to add apps.",
                ))
                .size(12.0)
                .color(CmdPalette::TEXT_2),
            );
            ui.add_space(16.0);

            let scan_lbl = tr("扫描并添加应用", "Scan & Add Apps");
            let sync_lbl = tr("同步已有应用", "Sync Existing Apps");
            // 精确测量双按钮总宽，确保中英文都能真正水平居中
            let w1 = 28.0
                + 18.0
                + ui.painter()
                    .layout_no_wrap(
                        scan_lbl.to_string(),
                        egui::FontId::proportional(12.5),
                        egui::Color32::WHITE,
                    )
                    .size()
                    .x;
            let w2 = 24.0
                + 18.0
                + ui.painter()
                    .layout_no_wrap(
                        sync_lbl.to_string(),
                        egui::FontId::proportional(12.0),
                        CmdPalette::TEXT_1,
                    )
                    .size()
                    .x;
            let row_w = w1 + 8.0 + w2;
            ui.horizontal(|ui| {
                ui.add_space(((ui.available_width() - row_w) * 0.5).max(0.0));
                if primary_btn(ui, Some(CmdIcon::Plus), scan_lbl, true, false).clicked() {
                    app.scan_candidates(ctx.clone());
                }
                if secondary_btn(ui, Some(CmdIcon::Sync), sync_lbl, true, false).clicked() {
                    app.sync_published(ctx.clone());
                }
            });
        }
    });
}

fn draw_sort_icon_btn(ui: &mut egui::Ui, sort_asc: bool) -> egui::Response {
    let sort_ic = if sort_asc {
        CmdIcon::SortAsc
    } else {
        CmdIcon::SortDesc
    };
    let sort_tip = if sort_asc {
        tr(
            "按名称 A-Z 排序（点击切换 Z-A）",
            "Sorted A–Z (click for Z–A)",
        )
    } else {
        tr(
            "按名称 Z-A 排序（点击切换 A-Z）",
            "Sorted Z–A (click for A–Z)",
        )
    };
    ghost_icon_btn(ui, sort_ic, sort_tip, true, false)
}

fn ui_sort_toggle_btn(app: &mut VmraCompanionApp, ui: &mut egui::Ui) {
    if draw_sort_icon_btn(ui, app.sort_asc).clicked() {
        app.sort_asc = !app.sort_asc;
        app.persist_ui_prefs();
    }
}

fn ui_command_search_bar(
    ui: &mut egui::Ui,
    text: &mut String,
    spec: SearchBarSpec<'_>,
) -> SearchBarEvents {
    let mut ev = SearchBarEvents {
        down_from_search: false,
        enter_from_search: false,
        new_layout: None,
        toggle_inspector: false,
    };

    workspace_header(ui, |ui| {
        let right_reserve = if spec.layout.is_some() { 164.0 } else { 102.0 };
        let input_w = (ui.available_width() - right_reserve - 28.0).max(120.0);

        let (ic_r, _) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::hover());
        let edit_resp = ui.add_sized(
            egui::vec2(input_w, 26.0),
            egui::TextEdit::singleline(text)
                .frame(false)
                .vertical_align(egui::Align::Center)
                .font(egui::FontId::proportional(14.0))
                .hint_text(
                    egui::RichText::new(spec.hint)
                        .size(13.5)
                        .color(CmdPalette::TEXT_HINT),
                ),
        );
        if spec.request_focus {
            edit_resp.request_focus();
        }

        draw_icon(
            ui.painter(),
            ic_r.center(),
            15.5,
            CmdIcon::Search,
            if edit_resp.has_focus() {
                CmdPalette::ACCENT_HOVER
            } else {
                CmdPalette::TEXT_2
            },
        );

        // Raycast 极速流：在搜索框内按 ↓ 跳进列表，按 Enter 直接启动焦点/首项
        if edit_resp.has_focus() {
            let (down, enter) = ui.input(|i| {
                (
                    i.key_pressed(egui::Key::ArrowDown),
                    i.key_pressed(egui::Key::Enter),
                )
            });
            if down {
                edit_resp.surrender_focus();
                ev.down_from_search = true;
            } else if enter {
                edit_resp.surrender_focus();
                ev.enter_from_search = true;
            }
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if ghost_icon_btn(
                ui,
                CmdIcon::Inspector,
                tr("显示/隐藏右侧栏 (Ctrl+I)", "Toggle Sidebar (Ctrl+I)"),
                true,
                spec.inspector_active,
            )
            .clicked()
            {
                ev.toggle_inspector = true;
            }
            if let Some(mode) = spec.layout {
                if let Some(is_list) = view_mode_toggle(ui, mode == AppLayoutMode::List) {
                    ev.new_layout = Some(if is_list {
                        AppLayoutMode::List
                    } else {
                        AppLayoutMode::Grid
                    });
                }
            }
            if !text.is_empty()
                && ghost_icon_btn(
                    ui,
                    CmdIcon::Close,
                    tr("清空搜索", "Clear search"),
                    true,
                    false,
                )
                .clicked()
            {
                text.clear();
            }
        });
    });

    ev
}

fn apply_search_bar_events(
    app: &mut VmraCompanionApp,
    ev: SearchBarEvents,
    wide_inspector: bool,
) {
    if let Some(new_layout) = ev.new_layout {
        app.app_layout = new_layout;
        app.persist_ui_prefs();
    }
    if ev.toggle_inspector {
        app.toggle_inspector(wide_inspector);
    }
}

fn draw_launcher_batch_bar(
    ui: &mut egui::Ui,
    checked_cnt: usize,
    total_cnt: usize,
    all_selected: bool,
    enabled: bool,
) -> Option<BatchBarAction> {
    let mut act = None;
    let has_sel = checked_cnt > 0;
    let res = batch_action_bar(ui, checked_cnt, total_cnt, all_selected, |ui| {
        if danger_btn(
            ui,
            Some(CmdIcon::Trash),
            tr("移除", "Remove"),
            enabled && has_sel,
            true,
        )
        .clicked()
        {
            act = Some(BatchBarAction::DeleteSelected);
        }
        if secondary_btn(
            ui,
            Some(CmdIcon::Shortcut),
            tr("发送到桌面", "Desktop Shortcuts"),
            enabled && has_sel,
            false,
        )
        .clicked()
        {
            act = Some(BatchBarAction::CreateShortcuts);
        }
    });
    if res.exit {
        return Some(BatchBarAction::Exit);
    }
    if res.toggle_select_all {
        return Some(BatchBarAction::ToggleAll);
    }
    act
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum KeyboardOutcome {
    None,
    SelectionChanged,
    Launched,
}

/// 键盘高效操作流（↑↓ 移动选中并跟随滚动，Enter 秒开，Delete 安全删，Ctrl+D 快捷方式，Ctrl+E 编辑）
fn handle_launcher_keyboard(
    app: &mut VmraCompanionApp,
    ctx: &egui::Context,
    entries: &[LauncherEntryRef],
    single_vm_id: Option<&str>,
    down_from_search: bool,
    enter_from_search: bool,
) -> KeyboardOutcome {
    if entries.is_empty() || app.confirm_dialog.is_some() || app.edit_app_modal.is_some() {
        return KeyboardOutcome::None;
    }

    let get_cur_idx = |app: &VmraCompanionApp| -> Option<usize> {
        if let Some(vid) = single_vm_id {
            let sel = app
                .vm_ui
                .get(vid)
                .and_then(|s| s.selected_app_alias.as_deref())?;
            entries
                .iter()
                .position(|e| app.store.vms[e.vm_idx].published_apps[e.app_idx].alias == sel)
        } else {
            let (sv, sa) = app.global_selected_app.as_ref()?;
            entries.iter().position(|e| {
                let vm = &app.store.vms[e.vm_idx];
                vm.id == *sv && vm.published_apps[e.app_idx].alias == *sa
            })
        }
    };

    let set_sel = |app: &mut VmraCompanionApp, entry: LauncherEntryRef| {
        let vm = &app.store.vms[entry.vm_idx];
        let alias = vm.published_apps[entry.app_idx].alias.clone();
        if let Some(vid) = single_vm_id {
            app.vm_ui_mut(vid).selected_app_alias = Some(alias);
        } else {
            app.global_selected_app = Some((vm.id.clone(), alias));
        }
    };

    if down_from_search {
        if let Some(next) = step_selection_index(get_cur_idx(app), entries.len(), true) {
            set_sel(app, entries[next]);
            return KeyboardOutcome::SelectionChanged;
        }
        return KeyboardOutcome::None;
    }

    if enter_from_search {
        let target = get_cur_idx(app)
            .and_then(|i| entries.get(i).copied())
            .unwrap_or(entries[0]);
        set_sel(app, target);
        if !target.vm_busy {
            let vm = app.store.vms[target.vm_idx].clone();
            let pa = vm.published_apps[target.app_idx].clone();
            app.launch_app_for_vm(vm, pa, ctx.clone());
            return KeyboardOutcome::Launched;
        }
        return KeyboardOutcome::SelectionChanged;
    }

    if ctx.wants_keyboard_input() {
        return KeyboardOutcome::None;
    }

    let (up, down, enter, del, ctrl_d, ctrl_e) = ctx.input(|i| {
        (
            i.key_pressed(egui::Key::ArrowUp),
            i.key_pressed(egui::Key::ArrowDown),
            i.key_pressed(egui::Key::Enter),
            i.key_pressed(egui::Key::Delete),
            i.modifiers.ctrl && i.key_pressed(egui::Key::D),
            i.modifiers.ctrl && i.key_pressed(egui::Key::E),
        )
    });

    if up || down {
        if let Some(next_idx) = step_selection_index(get_cur_idx(app), entries.len(), down) {
            set_sel(app, entries[next_idx]);
            return KeyboardOutcome::SelectionChanged;
        }
        return KeyboardOutcome::None;
    }

    if let Some(cur_idx) = get_cur_idx(app) {
        let target = entries[cur_idx];
        if enter && !target.vm_busy {
            let vm = app.store.vms[target.vm_idx].clone();
            let pa = vm.published_apps[target.app_idx].clone();
            app.launch_app_for_vm(vm, pa, ctx.clone());
            return KeyboardOutcome::Launched;
        } else if ctrl_d && !target.vm_busy {
            let vm = app.store.vms[target.vm_idx].clone();
            let pa = vm.published_apps[target.app_idx].clone();
            app.spawn_create_shortcuts(vm, vec![pa], ctx.clone());
        } else if ctrl_e && !target.vm_busy {
            let vm_id = app.store.vms[target.vm_idx].id.clone();
            let pa = app.store.vms[target.vm_idx].published_apps[target.app_idx].clone();
            app.open_edit_app(&vm_id, &pa);
        }
    }

    if del {
        handle_launcher_delete_key(app, entries, single_vm_id, get_cur_idx(app));
    }

    KeyboardOutcome::None
}

fn handle_launcher_delete_key(
    app: &mut VmraCompanionApp,
    entries: &[LauncherEntryRef],
    single_vm_id: Option<&str>,
    cur_idx: Option<usize>,
) {
    if let Some(vid) = single_vm_id {
        let aliases: Vec<String> = app
            .vm_ui
            .get(vid)
            .map(|s| s.selected_app_aliases.iter().cloned().collect())
            .unwrap_or_default();
        if !aliases.is_empty() && !app.is_vm_busy(vid) {
            let cnt = aliases.len();
            app.confirm_dialog =
                Some(build_delete_confirm_groups(vec![(vid.to_string(), aliases)], cnt));
            return;
        }
    } else if !app.global_selected_apps.is_empty() {
        let cnt = app.global_selected_apps.len();
        let groups = group_pairs_by_vm(app.global_selected_apps.iter().cloned());
        app.confirm_dialog = Some(build_delete_confirm_groups(groups, cnt));
        return;
    }

    if let Some(idx) = cur_idx {
        let t = entries[idx];
        if !t.vm_busy {
            let vm = &app.store.vms[t.vm_idx];
            let pa = &vm.published_apps[t.app_idx];
            app.confirm_dialog = Some(build_delete_confirm_single(
                vm.id.clone(),
                pa.alias.clone(),
                &pa.name,
            ));
        }
    }
}

fn ui_render_entries(
    app: &mut VmraCompanionApp,
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    entries: &[LauncherEntryRef],
    show_vm_badge: bool,
    single_vm_id: Option<&str>,
    scroll_to_selected: bool,
) {
    let pointer_pos = ui.input(|i| i.pointer.hover_pos());
    let multi_mode = if let Some(vid) = single_vm_id {
        app.vm_ui
            .get(vid)
            .map(|s| s.multi_select_mode)
            .unwrap_or(false)
    } else {
        app.global_multi_select
    };

    let (pinned_cnt, unpinned_cnt) = count_pinned_and_unpinned(entries, &app.store.vms);
    let search_empty = if show_vm_badge {
        app.global_app_search.trim().is_empty()
    } else {
        single_vm_id
            .and_then(|id| app.vm_ui.get(id))
            .map(|s| s.app_search.trim().is_empty())
            .unwrap_or(false)
    };
    let show_sections =
        app.app_filter == AppFilterMode::All && search_empty && pinned_cnt > 0 && unpinned_cnt > 0;

    let render_ctx = LauncherRenderCtx {
        show_vm_badge,
        single_vm_id,
        multi_mode,
        pointer_pos,
        scroll_to_selected,
    };
    let mut action: Option<EntryAction> = None;

    match app.app_layout {
        AppLayoutMode::List => {
            ui_render_list_view(
                app,
                ctx,
                ui,
                entries,
                render_ctx,
                ListSectionInfo {
                    show_sections,
                    pinned_cnt,
                    unpinned_cnt,
                },
                &mut action,
            );
        }
        AppLayoutMode::Grid => {
            ui_render_grid_view(app, ctx, ui, entries, render_ctx, &mut action);
        }
    }

    if let Some(act) = action {
        apply_entry_action(app, ctx, single_vm_id, act);
    }
}

fn apply_entry_action(
    app: &mut VmraCompanionApp,
    ctx: &egui::Context,
    single_vm_id: Option<&str>,
    act: EntryAction,
) {
    let toggle_check = |app: &mut VmraCompanionApp, vm_idx: usize, app_idx: usize, checked: bool| {
        let vid = app.store.vms[vm_idx].id.clone();
        let alias = app.store.vms[vm_idx].published_apps[app_idx].alias.clone();
        if let Some(sv) = single_vm_id {
            let st = app.vm_ui_mut(sv);
            if checked {
                st.selected_app_aliases.insert(alias);
            } else {
                st.selected_app_aliases.remove(&alias);
            }
        } else if checked {
            app.global_selected_apps.insert((vid, alias));
        } else {
            app.global_selected_apps.remove(&(vid, alias));
        }
    };
    let select_entry = |app: &mut VmraCompanionApp, vm_idx: usize, app_idx: usize| {
        let vid = app.store.vms[vm_idx].id.clone();
        let alias = app.store.vms[vm_idx].published_apps[app_idx].alias.clone();
        if let Some(sv) = single_vm_id {
            app.vm_ui_mut(sv).selected_app_alias = Some(alias);
        } else {
            app.global_selected_app = Some((vid, alias));
        }
    };

    match act {
        EntryAction::Select { vm_idx, app_idx } => select_entry(app, vm_idx, app_idx),
        EntryAction::ToggleCheck {
            vm_idx,
            app_idx,
            checked,
        } => toggle_check(app, vm_idx, app_idx, checked),
        EntryAction::ToggleCheckAndSelect {
            vm_idx,
            app_idx,
            checked,
        } => {
            select_entry(app, vm_idx, app_idx);
            toggle_check(app, vm_idx, app_idx, checked);
        }
        EntryAction::Launch { vm_idx, app_idx } => {
            let vm = app.store.vms[vm_idx].clone();
            let pa = vm.published_apps[app_idx].clone();
            app.launch_app_for_vm(vm, pa, ctx.clone());
        }
        EntryAction::Shortcut { vm_idx, app_idx } => {
            let vm = app.store.vms[vm_idx].clone();
            let pa = vm.published_apps[app_idx].clone();
            app.spawn_create_shortcuts(vm, vec![pa], ctx.clone());
        }
        EntryAction::Delete { vm_idx, app_idx } => {
            let vm = &app.store.vms[vm_idx];
            let pa = &vm.published_apps[app_idx];
            app.confirm_dialog = Some(build_delete_confirm_single(
                vm.id.clone(),
                pa.alias.clone(),
                &pa.name,
            ));
        }
        EntryAction::TogglePin { vm_idx, app_idx } => {
            let vid = app.store.vms[vm_idx].id.clone();
            let alias = app.store.vms[vm_idx].published_apps[app_idx].alias.clone();
            app.toggle_pin_app(&vid, &alias);
        }
        EntryAction::CopyPath { vm_idx, app_idx } => {
            let path = app.store.vms[vm_idx].published_apps[app_idx].path.clone();
            let log_msg = if i18n::is_en() {
                format!("Copied executable path: {}", path)
            } else {
                format!("已复制路径：{}", path)
            };
            app.copy_text_with_log(ctx, path, log_msg);
        }
        EntryAction::CopyRdp { vm_idx, app_idx } => {
            let vm = app.store.vms[vm_idx].clone();
            let pa = vm.published_apps[app_idx].clone();
            app.copy_rdp_for_app(ctx, &vm, &pa);
        }
        EntryAction::Edit { vm_idx, app_idx } => {
            let vid = app.store.vms[vm_idx].id.clone();
            let pa = app.store.vms[vm_idx].published_apps[app_idx].clone();
            app.open_edit_app(&vid, &pa);
        }
    }
}

fn ui_all_apps_empty_state(
    app: &mut VmraCompanionApp,
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    has_query: bool,
) {
    ui.add_space(48.0);
    ui.vertical_centered(|ui| {
        if has_query {
            ui.label(
                egui::RichText::new(tr("未匹配到相关应用", "No matching apps found"))
                    .size(15.5)
                    .strong()
                    .color(CmdPalette::TEXT_1),
            );
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(tr(
                    "支持按应用名、EXE 文件名、启动参数或所属虚拟机名搜索。",
                    "Search by app name, executable name, arguments, or VM name.",
                ))
                .size(12.0)
                .color(CmdPalette::TEXT_2),
            );
            ui.add_space(12.0);
            if secondary_btn(
                ui,
                Some(CmdIcon::Close),
                tr("清空搜索条件", "Clear Search"),
                true,
                false,
            )
            .clicked()
            {
                app.global_app_search.clear();
            }
        } else if app.app_filter != AppFilterMode::All {
            ui.label(
                egui::RichText::new(if app.app_filter == AppFilterMode::Pinned {
                    tr("暂无置顶收藏的应用", "No pinned apps yet")
                } else {
                    tr("暂无最近启动记录", "No recent launches yet")
                })
                .size(15.0)
                .strong()
                .color(CmdPalette::TEXT_1),
            );
            ui.add_space(8.0);
            if secondary_btn(ui, None, tr("查看全部应用", "View All Apps"), true, false).clicked() {
                app.app_filter = AppFilterMode::All;
            }
        } else if app.store.vms.is_empty() {
            icon_badge_box(
                ui,
                44.0,
                12.0,
                CmdPalette::ACCENT_SOFT,
                CmdPalette::ACCENT,
                CmdIcon::AllApps,
                22.0,
                CmdPalette::ACCENT_HOVER,
            );
            ui.add_space(14.0);
            ui.label(
                egui::RichText::new(tr("尚未添加虚拟机", "No VMs added yet"))
                    .size(17.5)
                    .strong()
                    .color(CmdPalette::TEXT_1),
            );
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(tr(
                    "添加 Windows 虚拟机后即可统一检索并一键启动 RemoteApp",
                    "Add a Windows VM to search and launch RemoteApps seamlessly.",
                ))
                .size(12.5)
                .color(CmdPalette::TEXT_2),
            );
            ui.add_space(16.0);
            if primary_btn(
                ui,
                Some(CmdIcon::Plus),
                tr("添加虚拟机", "Add Virtual Machine"),
                true,
                false,
            )
            .clicked()
            {
                app.active_tab = ActiveTab::AddVm;
                if app.scanned_cache.is_empty() && !app.is_global_busy() {
                    app.scan_local_vms(ctx.clone(), false);
                }
            }
        } else {
            ui.label(
                egui::RichText::new(tr(
                    "已添加虚拟机，但还没有添加任何应用",
                    "VMs added, but no apps added yet",
                ))
                .size(15.5)
                .strong()
                .color(CmdPalette::TEXT_1),
            );
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(tr(
                    "在左侧列表任选一台虚拟机，填写管理员用户名和密码后即可扫描并一键添加虚拟机内的软件。",
                    "Select a VM from the left sidebar, enter its administrator username and password, then scan and add its apps.",
                ))
                .size(12.0)
                .color(CmdPalette::TEXT_2),
            );
            ui.add_space(14.0);
            let go_first_id = app.store.vms.first().and_then(|first_vm| {
                let btn_lbl = if i18n::is_en() {
                    format!("Add Apps in \"{}\"", first_vm.name)
                } else {
                    format!("前往「{}」添加应用", first_vm.name)
                };
                primary_btn(ui, Some(CmdIcon::Plus), &btn_lbl, true, false)
                    .clicked()
                    .then(|| first_vm.id.clone())
            });
            if let Some(first_id) = go_first_id {
                app.select_vm(first_id.clone());
                app.set_subview(&first_id, VmSubView::Discover);
            }
        }
    });
}
