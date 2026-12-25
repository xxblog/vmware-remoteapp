use super::ui_centered_status_placeholder;
use crate::app::VmraCompanionApp;
use crate::i18n::{self, tr};
use crate::model::{sanitize_alias, unique_alias, GuestCandidateApp, PublishedApp};
use crate::ui::theme::{
    batch_action_bar, cmd_checkbox, draw_app_icon_or_placeholder, hint_text, meta_badge,
    multi_select_toggle_btn, primary_btn, secondary_btn, status_pill, CmdIcon, CmdPalette,
};
use eframe::egui;
use std::collections::HashSet;
use std::path::Path;

const DISCOVER_ROW_HEIGHT: f32 = 50.0;
const DISCOVER_ROW_GAP: f32 = 5.0;

struct DiscoverToolbarState<'a> {
    vm_idx: usize,
    vm_id: &'a str,
    vm_busy: bool,
    total_scanned: usize,
    truncated: bool,
    published_keys: &'a HashSet<String>,
}

fn app_dedup_key(path: &str, cmdline: &str) -> String {
    format!("{}|{}", path.to_lowercase(), cmdline.trim().to_lowercase())
}

fn cand_dedup_key(c: &GuestCandidateApp) -> String {
    app_dedup_key(&c.path, &c.cmdline)
}

fn published_app_from_candidate(alias: String, c: &GuestCandidateApp) -> PublishedApp {
    PublishedApp {
        alias,
        name: i18n::builtin_tool_display_name(&c.name).to_string(),
        path: c.path.clone(),
        icon_png_b64: c.icon_png_b64.clone(),
        pinned: false,
        last_launched_ts: 0,
        cmdline: c.cmdline.clone(),
    }
}

fn build_manual_published_app(
    existing: &[PublishedApp],
    raw_name: &str,
    raw_path: &str,
    raw_cmdline: &str,
) -> Option<PublishedApp> {
    let p = raw_path.trim();
    if p.is_empty() {
        return None;
    }
    let n = if raw_name.trim().is_empty() {
        Path::new(p)
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("App")
            .to_string()
    } else {
        raw_name.trim().to_string()
    };
    let alias = unique_alias(existing, &n);
    Some(PublishedApp {
        alias,
        name: n,
        path: p.to_string(),
        icon_png_b64: None,
        pinned: false,
        last_launched_ts: 0,
        cmdline: raw_cmdline.trim().to_string(),
    })
}

fn filter_candidate_indices(items: &[GuestCandidateApp], filter_lower: &str) -> Vec<usize> {
    if filter_lower.is_empty() {
        return (0..items.len()).collect();
    }
    items
        .iter()
        .enumerate()
        .filter(|(_, c)| {
            c.name.to_lowercase().contains(filter_lower)
                || i18n::builtin_tool_alt_name(&c.name)
                    .map(|alt| alt.to_lowercase().contains(filter_lower))
                    .unwrap_or(false)
                || c.path.to_lowercase().contains(filter_lower)
                || c.cmdline.to_lowercase().contains(filter_lower)
        })
        .map(|(i, _)| i)
        .collect()
}

/// O(n) 批量构建待发布应用列表（使用 HashSet 维护已占用小写别名，彻底消除 O(n²) unique_alias）
fn build_batch_publish_apps(
    existing: &[PublishedApp],
    candidates: &[GuestCandidateApp],
    selected_keys: &HashSet<String>,
    published_keys: &HashSet<String>,
) -> Vec<PublishedApp> {
    let mut used_aliases: HashSet<String> = existing
        .iter()
        .map(|a| a.alias.to_ascii_lowercase())
        .collect();
    let mut batch = Vec::new();
    for c in candidates {
        let c_key = cand_dedup_key(c);
        if !selected_keys.contains(&c_key) || published_keys.contains(&c_key) {
            continue;
        }
        let disp_name = i18n::builtin_tool_display_name(&c.name);
        let base = sanitize_alias(disp_name);
        let alias = if !used_aliases.contains(&base.to_ascii_lowercase()) {
            base
        } else {
            let mut chosen = None;
            for n in 2..=9999 {
                let cand = format!("{}_{}", base, n);
                if !used_aliases.contains(&cand.to_ascii_lowercase()) {
                    chosen = Some(cand);
                    break;
                }
            }
            chosen.unwrap_or_else(|| {
                format!("{}_{}", base, &uuid::Uuid::new_v4().to_string()[..6])
            })
        };
        used_aliases.insert(alias.to_ascii_lowercase());
        batch.push(published_app_from_candidate(alias, c));
    }
    batch
}

/// 添加应用视图（支持手动指定 EXE 路径 + 扫描虚拟机已装软件批量添加，虚拟滚动零克隆）
pub fn ui_vm_discover(
    app: &mut VmraCompanionApp,
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    vm_id: &str,
) {
    let Some(vm_idx) = app.store.vms.iter().position(|v| v.id == vm_id) else {
        return;
    };
    let vm_busy = app.is_vm_busy(vm_id);

    // 1. 手动添加程序卡片
    if let Some(pa) = ui_manual_add_exe_card(app, ui, vm_idx, vm_id, vm_busy) {
        let vm = app.store.vms[vm_idx].clone();
        app.publish_apps_batch(vm, vec![pa], ctx.clone());
    }

    ui.add_space(12.0);

    // 2. 更新/复用按 (scan_epoch, filter_lower) 缓存的筛选索引（避免每帧克隆多达 500 个候选软件）
    let truncated = app
        .candidates_by_vm
        .get(vm_id)
        .map(|r| r.truncated)
        .unwrap_or(false);
    let total_scanned = app
        .candidates_by_vm
        .get(vm_id)
        .map(|r| r.items.len())
        .unwrap_or(0);
    let published_keys: HashSet<String> = app.store.vms[vm_idx]
        .published_apps
        .iter()
        .map(|a| app_dedup_key(&a.path, &a.cmdline))
        .collect();
    let filter_lower = app
        .vm_ui
        .get(vm_id)
        .map(|s| s.candidate_filter.trim().to_lowercase())
        .unwrap_or_default();

    let cache_valid = app
        .vm_ui
        .get(vm_id)
        .and_then(|s| s.discover_cache_key.as_ref())
        .map(|(ep, f)| *ep == app.scan_epoch && f == &filter_lower)
        .unwrap_or(false);
    if !cache_valid {
        let new_indices = app
            .candidates_by_vm
            .get(vm_id)
            .map(|r| filter_candidate_indices(&r.items, &filter_lower))
            .unwrap_or_default();
        let epoch = app.scan_epoch;
        let st = app.vm_ui_mut(vm_id);
        st.discover_cache_key = Some((epoch, filter_lower.clone()));
        st.discover_filtered_indices = new_indices;
    }

    let filtered_len = app
        .vm_ui
        .get(vm_id)
        .map(|s| s.discover_filtered_indices.len())
        .unwrap_or(0);

    // 3. 工具栏 + 多选操作栏
    let tb = DiscoverToolbarState {
        vm_idx,
        vm_id,
        vm_busy,
        total_scanned,
        truncated,
        published_keys: &published_keys,
    };
    ui_discover_toolbar_and_batch_bar(app, ctx, ui, &tb);

    ui.add_space(8.0);

    if filtered_len == 0 {
        if !filter_lower.is_empty() && !vm_busy {
            if ui_centered_status_placeholder(
                ui,
                42.0,
                false,
                "",
                tr("没有符合顶部搜索条件的候选软件", "No discovered apps match your search"),
                CmdIcon::Close,
                tr("清空筛选", "Clear Filter"),
                false,
            ) {
                app.vm_ui_mut(vm_id).candidate_filter.clear();
            }
        } else if ui_centered_status_placeholder(
            ui,
            42.0,
            vm_busy,
            tr(
                "正在通过 VMware Tools 扫描桌面、任务栏、开始菜单、系统工具与已安装程序...",
                "Scanning guest Desktop, Taskbar, Start Menu, System Tools & Registry via VMware Tools...",
            ),
            tr("尚未扫描虚拟机内的已安装软件", "Installed software in this VM hasn't been scanned yet"),
            CmdIcon::Sync,
            tr("扫描虚拟机软件", "Scan Guest Apps"),
            true,
        ) {
            app.scan_candidates(ctx.clone());
        }
        return;
    }

    // 4. 虚拟滚动候选软件列表（仅渲染屏幕可见行 + 屏外零 Base64 解码）
    ui_discover_candidate_list(app, ctx, ui, vm_idx, vm_id, vm_busy, &published_keys);
}

fn ui_manual_add_exe_card(
    app: &mut VmraCompanionApp,
    ui: &mut egui::Ui,
    vm_idx: usize,
    vm_id: &str,
    vm_busy: bool,
) -> Option<PublishedApp> {
    let mut manual_pub: Option<PublishedApp> = None;

    egui::Frame::none()
        .fill(CmdPalette::SURFACE)
        .stroke(egui::Stroke::new(1.0_f32, CmdPalette::BORDER))
        .rounding(9.0_f32)
        .inner_margin(egui::Margin::symmetric(14.0, 11.0))
        .show(ui, |ui| {
            let row_w = ui.available_width();
            ui.set_width(row_w);
            ui.label(
                egui::RichText::new(tr("手动添加程序", "Add Program Manually"))
                    .size(12.5)
                    .strong()
                    .color(CmdPalette::TEXT_1),
            );
            ui.add_space(8.0);
            let gap = 8.0_f32;
            let btn_w = 104.0_f32;
            let text_pad_total = 30.0_f32;
            let inputs_avail = (row_w - btn_w - gap * 3.0 - text_pad_total).max(180.0);
            let name_w = (inputs_avail * 0.22).clamp(76.0, 136.0);
            let cmd_w = (inputs_avail * 0.22).clamp(76.0, 136.0);
            let path_w = (inputs_avail - name_w - cmd_w).max(100.0);

            let mut do_add = false;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                let st = app.vm_ui_mut(vm_id);
                ui.add(
                    egui::TextEdit::singleline(&mut st.manual_exe_name)
                        .hint_text(hint_text(tr("显示名称（可选）", "Name (optional)")))
                        .desired_width(name_w),
                );
                let path_resp = ui.add(
                    egui::TextEdit::singleline(&mut st.manual_exe_path)
                        .hint_text(hint_text(tr(
                            "虚拟机内完整路径，如 D:\\Tools\\Everything.exe",
                            "Guest executable path, e.g. D:\\Tools\\Everything.exe",
                        )))
                        .desired_width(path_w),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut st.manual_exe_cmdline)
                        .hint_text(hint_text(tr("启动参数（可选）", "Args (optional)")))
                        .desired_width(cmd_w),
                );
                let has_path = !st.manual_exe_path.trim().is_empty();
                let enter_submit = has_path
                    && path_resp.lost_focus()
                    && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (enter_submit && !vm_busy)
                    || (primary_btn(
                        ui,
                        Some(CmdIcon::Plus),
                        tr("直接添加", "Publish"),
                        !vm_busy && has_path,
                        false,
                    )
                    .clicked()
                        && !vm_busy
                        && has_path)
                {
                    do_add = true;
                }
            });

            if do_add {
                let (raw_name, raw_path, raw_cmd) = {
                    let st = app.vm_ui_mut(vm_id);
                    (
                        st.manual_exe_name.clone(),
                        st.manual_exe_path.clone(),
                        st.manual_exe_cmdline.clone(),
                    )
                };
                if let Some(pa) = build_manual_published_app(
                    &app.store.vms[vm_idx].published_apps,
                    &raw_name,
                    &raw_path,
                    &raw_cmd,
                ) {
                    let st = app.vm_ui_mut(vm_id);
                    st.manual_exe_name.clear();
                    st.manual_exe_path.clear();
                    st.manual_exe_cmdline.clear();
                    manual_pub = Some(pa);
                }
            }
        });

    manual_pub
}

fn ui_discover_toolbar_and_batch_bar(
    app: &mut VmraCompanionApp,
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    tb: &DiscoverToolbarState<'_>,
) {
    let vm_id = tb.vm_id;
    let (unadded_cnt, all_selected) = if let Some(scan) = app.candidates_by_vm.get(vm_id) {
        let st = app.vm_ui.get(vm_id);
        let indices = st
            .map(|s| s.discover_filtered_indices.as_slice())
            .unwrap_or(&[]);
        let mut cnt = 0usize;
        let mut all_sel = true;
        for &idx in indices {
            if let Some(c) = scan.items.get(idx) {
                let k = cand_dedup_key(c);
                if !tb.published_keys.contains(&k) {
                    cnt += 1;
                    if !st.map(|s| s.selected_candidates.contains(&k)).unwrap_or(false) {
                        all_sel = false;
                    }
                }
            }
        }
        (cnt, cnt > 0 && all_sel)
    } else {
        (0, false)
    };

    let discover_multi = app
        .vm_ui
        .get(vm_id)
        .map(|s| s.discover_multi_select)
        .unwrap_or(false);
    let sel_count = app
        .vm_ui
        .get(vm_id)
        .map(|s| {
            s.selected_candidates
                .iter()
                .filter(|k| !tb.published_keys.contains(*k))
                .count()
        })
        .unwrap_or(0);

    let mut batch_publish_now = false;
    if tb.total_scanned > 0 {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new(if i18n::is_en() {
                    format!("Discovered Software ({})", tb.total_scanned)
                } else {
                    format!("虚拟机内可添加的软件 ({})", tb.total_scanned)
                })
                .size(13.5)
                .strong()
                .color(CmdPalette::TEXT_1),
            );
            if tb.truncated {
                meta_badge(
                    ui,
                    tr("已达 500 条上限截断", "Truncated at 500"),
                    CmdPalette::AMBER,
                    CmdPalette::AMBER_SOFT,
                );
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if secondary_btn(
                    ui,
                    Some(CmdIcon::Sync),
                    tr("重新扫描", "Rescan"),
                    !tb.vm_busy,
                    false,
                )
                .clicked()
                {
                    app.scan_candidates(ctx.clone());
                }
                if (unadded_cnt > 0 || discover_multi)
                    && multi_select_toggle_btn(ui, discover_multi, !tb.vm_busy).clicked()
                {
                    let st = app.vm_ui_mut(vm_id);
                    st.discover_multi_select = !st.discover_multi_select;
                    if !st.discover_multi_select {
                        st.selected_candidates.clear();
                    }
                }
            });
        });
    }

    let multi_now = app
        .vm_ui
        .get(vm_id)
        .map(|s| s.discover_multi_select)
        .unwrap_or(false);
    if multi_now {
        ui.add_space(8.0);
        let add_lbl = format!("{} ({})", tr("添加", "Publish"), sel_count);
        let bar_res = batch_action_bar(ui, sel_count, unadded_cnt, all_selected, |ui| {
            if primary_btn(
                ui,
                Some(CmdIcon::Plus),
                &add_lbl,
                !tb.vm_busy && sel_count > 0,
                false,
            )
            .clicked()
            {
                batch_publish_now = true;
            }
        });

        if bar_res.toggle_select_all {
            if all_selected {
                app.vm_ui_mut(vm_id).selected_candidates.clear();
            } else {
                let to_insert: Vec<String> = app
                    .candidates_by_vm
                    .get(vm_id)
                    .zip(app.vm_ui.get(vm_id))
                    .map(|(scan, st)| {
                        st.discover_filtered_indices
                            .iter()
                            .filter_map(|&idx| scan.items.get(idx))
                            .map(cand_dedup_key)
                            .filter(|k| !tb.published_keys.contains(k))
                            .collect()
                    })
                    .unwrap_or_default();
                let st = app.vm_ui_mut(vm_id);
                for k in to_insert {
                    st.selected_candidates.insert(k);
                }
            }
        }
        if bar_res.exit {
            let st = app.vm_ui_mut(vm_id);
            st.discover_multi_select = false;
            st.selected_candidates.clear();
        }
    }

    if batch_publish_now {
        let batch = {
            let sel_keys = app
                .vm_ui
                .get(vm_id)
                .map(|s| &s.selected_candidates)
                .cloned()
                .unwrap_or_default();
            app.candidates_by_vm
                .get(vm_id)
                .map(|scan| {
                    build_batch_publish_apps(
                        &app.store.vms[tb.vm_idx].published_apps,
                        &scan.items,
                        &sel_keys,
                        tb.published_keys,
                    )
                })
                .unwrap_or_default()
        };
        let st = app.vm_ui_mut(vm_id);
        st.selected_candidates.clear();
        st.discover_multi_select = false;
        if !batch.is_empty() {
            let vm = app.store.vms[tb.vm_idx].clone();
            app.publish_apps_batch(vm, batch, ctx.clone());
        }
    }
}

fn ui_discover_candidate_list(
    app: &mut VmraCompanionApp,
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    vm_idx: usize,
    vm_id: &str,
    vm_busy: bool,
    published_keys: &HashSet<String>,
) {
    let multi_mode_now = app
        .vm_ui
        .get(vm_id)
        .map(|s| s.discover_multi_select)
        .unwrap_or(false);
    let total_rows = app
        .vm_ui
        .get(vm_id)
        .map(|s| s.discover_filtered_indices.len())
        .unwrap_or(0);

    let mut single_pub_idx: Option<usize> = None;
    let mut toggle_key: Option<(String, bool)> = None;
    let discover_scroll_w = ui.available_width();

    egui::ScrollArea::vertical()
        .id_salt(("cmd_discover_list", vm_id))
        .auto_shrink([false, false])
        .show_rows(ui, DISCOVER_ROW_HEIGHT, total_rows, |ui, row_range| {
            let full_w = (discover_scroll_w - 4.0).max(320.0);
            ui.set_width(full_w);
            ui.spacing_mut().item_spacing.y = DISCOVER_ROW_GAP;

            let visible_indices: Vec<usize> = app
                .vm_ui
                .get(vm_id)
                .map(|s| {
                    let end = row_range.end.min(s.discover_filtered_indices.len());
                    let start = row_range.start.min(end);
                    s.discover_filtered_indices[start..end].to_vec()
                })
                .unwrap_or_default();

            for cand_idx in visible_indices {
                let (c_key, tex_key) = {
                    let Some(c) = app
                        .candidates_by_vm
                        .get(vm_id)
                        .and_then(|r| r.items.get(cand_idx))
                    else {
                        continue;
                    };
                    let k = cand_dedup_key(c);
                    let tk = format!("cand::{}::{}", vm_id, k);
                    (k, tk)
                };
                let already = published_keys.contains(&c_key);
                let tex = app.icon_tex_candidate_by_idx(ctx, vm_id, cand_idx, &tex_key);
                let checked_now = multi_mode_now
                    && !already
                    && app
                        .vm_ui
                        .get(vm_id)
                        .map(|s| s.selected_candidates.contains(&c_key))
                        .unwrap_or(false);

                let Some(cand) = app
                    .candidates_by_vm
                    .get(vm_id)
                    .and_then(|r| r.items.get(cand_idx))
                else {
                    continue;
                };

                let (row_rect, _) = ui.allocate_exact_size(
                    egui::vec2(full_w, DISCOVER_ROW_HEIGHT),
                    egui::Sense::hover(),
                );
                ui.painter().rect(
                    row_rect,
                    egui::Rounding::same(8.0),
                    if checked_now {
                        CmdPalette::ACCENT_SOFT
                    } else {
                        CmdPalette::SURFACE
                    },
                    egui::Stroke::new(
                        1.0_f32,
                        if checked_now {
                            CmdPalette::ACCENT
                        } else {
                            CmdPalette::BORDER
                        },
                    ),
                );

                let inner = row_rect.shrink2(egui::vec2(12.0, 6.0));
                let clipped_inner = inner.intersect(ui.clip_rect());
                if clipped_inner.is_positive() {
                    let mut row_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(inner)
                            .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    );
                    row_ui.set_clip_rect(clipped_inner);

                    if multi_mode_now {
                        if !already {
                            let mut chk = checked_now;
                            if cmd_checkbox(&mut row_ui, &mut chk).clicked() {
                                toggle_key = Some((c_key.clone(), chk));
                            }
                        } else {
                            row_ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
                        }
                    }

                    let cand_display_name = i18n::builtin_tool_display_name(&cand.name);
                    draw_app_icon_or_placeholder(&mut row_ui, 26.0, tex, cand_display_name);
                    row_ui.add_space(4.0);

                    let right_reserve = if already {
                        82.0
                    } else if !multi_mode_now {
                        82.0
                    } else {
                        8.0
                    };
                    let text_w = (row_ui.available_width() - right_reserve).max(120.0);
                    row_ui.allocate_ui_with_layout(
                        egui::vec2(text_w, 34.0),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            ui.set_max_width(text_w);
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(cand_display_name)
                                            .size(13.0)
                                            .strong()
                                            .color(CmdPalette::TEXT_1),
                                    )
                                    .truncate(),
                                );
                                if !cand.cmdline.trim().is_empty() {
                                    meta_badge(
                                        ui,
                                        tr("含参数", "Args"),
                                        CmdPalette::ACCENT_HOVER,
                                        CmdPalette::ACCENT_SOFT,
                                    )
                                    .on_hover_text(&cand.cmdline);
                                }
                            });
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(&cand.path)
                                        .monospace()
                                        .size(10.5)
                                        .color(CmdPalette::TEXT_3),
                                )
                                .truncate(),
                            );
                        },
                    );

                    row_ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if already {
                            status_pill(
                                ui,
                                tr("已添加", "Added"),
                                CmdPalette::GREEN,
                                CmdPalette::GREEN_SOFT,
                            );
                        } else if !multi_mode_now
                            && secondary_btn(
                                ui,
                                Some(CmdIcon::Plus),
                                tr("添加", "Add"),
                                !vm_busy,
                                false,
                            )
                            .clicked()
                        {
                            single_pub_idx = Some(cand_idx);
                        }
                    });
                }

                if multi_mode_now && !already {
                    let body_r = egui::Rect::from_min_max(
                        egui::pos2((row_rect.min.x + 34.0).min(row_rect.max.x), row_rect.min.y),
                        row_rect.max,
                    )
                    .intersect(ui.clip_rect());
                    if body_r.is_positive() {
                        let row_click = ui
                            .interact(
                                body_r,
                                ui.id().with(("cand_row_click", &c_key)),
                                egui::Sense::click(),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        if row_click.clicked() {
                            toggle_key = Some((c_key, !checked_now));
                        }
                    }
                }
            }
        });

    if let Some((k, checked)) = toggle_key {
        let st = app.vm_ui_mut(vm_id);
        if checked {
            st.selected_candidates.insert(k);
        } else {
            st.selected_candidates.remove(&k);
        }
    }

    if let Some(c_idx) = single_pub_idx {
        if let Some(c) = app
            .candidates_by_vm
            .get(vm_id)
            .and_then(|r| r.items.get(c_idx))
            .cloned()
        {
            let disp_name = i18n::builtin_tool_display_name(&c.name);
            let alias = unique_alias(&app.store.vms[vm_idx].published_apps, disp_name);
            let pa = published_app_from_candidate(alias, &c);
            let vm = app.store.vms[vm_idx].clone();
            app.publish_apps_batch(vm, vec![pa], ctx.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_manual_published_app_and_dedup_key() {
        assert!(build_manual_published_app(&[], "Name", "   ", "").is_none());

        let app1 =
            build_manual_published_app(&[], "", r"D:\Tools\Everything.exe", " -minimized ").unwrap();
        assert_eq!(app1.name, "Everything");
        assert_eq!(app1.alias, "Everything");
        assert_eq!(app1.cmdline, "-minimized");

        let app2 = build_manual_published_app(&[app1], "My Tool", r"C:\a.exe", "").unwrap();
        assert_eq!(app2.name, "My Tool");
        assert_eq!(app2.alias, "My_Tool");

        assert_eq!(
            app_dedup_key(r"C:\Tools\App.EXE", " --Flag "),
            r"c:\tools\app.exe|--flag"
        );
    }

    #[test]
    fn test_filter_and_batch_publish_unique_aliases() {
        let existing = vec![PublishedApp {
            alias: "Tool".into(),
            name: "Tool".into(),
            path: r"C:\old.exe".into(),
            icon_png_b64: None,
            pinned: false,
            last_launched_ts: 0,
            cmdline: String::new(),
        }];
        let cands = vec![
            GuestCandidateApp {
                name: "Tool".into(),
                path: r"C:\new1.exe".into(),
                cmdline: String::new(),
                icon_png_b64: None,
            },
            GuestCandidateApp {
                name: "Tool!".into(),
                path: r"C:\new2.exe".into(),
                cmdline: "--dev".into(),
                icon_png_b64: None,
            },
            GuestCandidateApp {
                name: "Already".into(),
                path: r"C:\old.exe".into(),
                cmdline: String::new(),
                icon_png_b64: None,
            },
        ];

        assert_eq!(filter_candidate_indices(&cands, ""), vec![0, 1, 2]);
        assert_eq!(filter_candidate_indices(&cands, "dev"), vec![1]);

        let pub_keys: HashSet<String> = existing
            .iter()
            .map(|a| app_dedup_key(&a.path, &a.cmdline))
            .collect();
        let sel_keys: HashSet<String> = cands.iter().map(cand_dedup_key).collect();
        let batch = build_batch_publish_apps(&existing, &cands, &sel_keys, &pub_keys);
        assert_eq!(batch.len(), 2);
        assert_eq!(batch[0].alias, "Tool_2");
        assert_eq!(batch[1].alias, "Tool_3");
    }
}
