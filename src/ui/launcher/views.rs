use super::query::{
    compute_grid_metrics, EntryAction, LauncherEntryRef, GRID_CARD_HEIGHT, GRID_GAP,
    LIST_ROW_HEIGHT,
};
use crate::app::VmraCompanionApp;
use crate::i18n::{self, tr};
use crate::model::{PublishedApp, VmRecord};
use crate::ui::theme::{
    apply_flat_menu_style, cmd_checkbox, cmd_menu_item, draw_app_icon_or_placeholder,
    draw_galley_left_centered, draw_icon, favorite_star_btn, ghost_icon_btn, meta_badge,
    short_exe_name, state_colors, CmdIcon, CmdPalette,
};
use eframe::egui;

#[derive(Clone, Copy)]
pub(super) struct LauncherRenderCtx<'a> {
    pub show_vm_badge: bool,
    pub single_vm_id: Option<&'a str>,
    pub multi_mode: bool,
    pub pointer_pos: Option<egui::Pos2>,
    pub scroll_to_selected: bool,
}

#[derive(Clone, Copy)]
pub(super) struct ListSectionInfo {
    pub show_sections: bool,
    pub pinned_cnt: usize,
    pub unpinned_cnt: usize,
}

#[derive(Clone, Copy)]
struct MorePopupState {
    popup_id: egui::Id,
    is_open: bool,
}

struct RowRenderSlot {
    rect: egui::Rect,
    resp: egui::Response,
    tex: Option<egui::TextureId>,
    popup: MorePopupState,
}

struct CardRenderSlot {
    rect: egui::Rect,
    tex: Option<egui::TextureId>,
    popup: MorePopupState,
}

fn is_entry_selected(
    app: &VmraCompanionApp,
    single_vm_id: Option<&str>,
    vm: &VmRecord,
    pa: &PublishedApp,
) -> bool {
    if let Some(vid) = single_vm_id {
        app.vm_ui
            .get(vid)
            .and_then(|s| s.selected_app_alias.as_deref())
            == Some(pa.alias.as_str())
    } else {
        matches!(&app.global_selected_app, Some((sv, sa)) if sv == &vm.id && sa == &pa.alias)
    }
}

fn is_entry_checked(
    app: &VmraCompanionApp,
    single_vm_id: Option<&str>,
    multi_mode: bool,
    vm: &VmRecord,
    pa: &PublishedApp,
) -> bool {
    if !multi_mode {
        return false;
    }
    if let Some(vid) = single_vm_id {
        app.vm_ui
            .get(vid)
            .map(|s| s.selected_app_aliases.contains(&pa.alias))
            .unwrap_or(false)
    } else {
        app.global_selected_apps
            .iter()
            .any(|(sv, sa)| sv == &vm.id && sa == &pa.alias)
    }
}

fn entry_card_colors(
    selected: bool,
    checked: bool,
    hovered: bool,
    more_open: bool,
    accent_border_on_checked: bool,
) -> (egui::Color32, egui::Stroke) {
    let bg = if selected {
        CmdPalette::SURFACE_FOCUS
    } else if checked {
        CmdPalette::ACCENT_SOFT
    } else if hovered || more_open {
        CmdPalette::SURFACE_HOVER
    } else {
        CmdPalette::SURFACE
    };
    let border_col = if selected || (accent_border_on_checked && checked) {
        CmdPalette::ACCENT
    } else if hovered || more_open {
        CmdPalette::BORDER_STRONG
    } else {
        CmdPalette::BORDER
    };
    (bg, egui::Stroke::new(1.0_f32, border_col))
}

fn draw_entry_inline_actions(
    ui: &mut egui::Ui,
    entry: LauncherEntryRef,
    pinned: bool,
    selected: bool,
    popup: MorePopupState,
    sub_clicked: &mut bool,
    action: &mut Option<EntryAction>,
) {
    let more_resp = ghost_icon_btn(
        ui,
        CmdIcon::More,
        tr("更多操作", "More actions"),
        true,
        popup.is_open,
    );
    if more_resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup.popup_id));
        *sub_clicked = true;
    }
    show_app_more_popup(ui, popup.popup_id, &more_resp, entry, pinned, action);

    if ghost_icon_btn(
        ui,
        CmdIcon::Shortcut,
        tr("发送到桌面", "Create desktop shortcut"),
        !entry.vm_busy,
        false,
    )
    .clicked()
    {
        *action = Some(EntryAction::Shortcut {
            vm_idx: entry.vm_idx,
            app_idx: entry.app_idx,
        });
        *sub_clicked = true;
    }
    if draw_inline_launch_pill(ui, !entry.vm_busy, selected).clicked() {
        *action = Some(EntryAction::Launch {
            vm_idx: entry.vm_idx,
            app_idx: entry.app_idx,
        });
        *sub_clicked = true;
    }
}

fn handle_card_click(
    resp: &egui::Response,
    sub_clicked: bool,
    multi_mode: bool,
    checked: bool,
    entry: LauncherEntryRef,
    action: &mut Option<EntryAction>,
) {
    if sub_clicked {
        return;
    }
    if multi_mode && resp.clicked() {
        *action = Some(EntryAction::ToggleCheckAndSelect {
            vm_idx: entry.vm_idx,
            app_idx: entry.app_idx,
            checked: !checked,
        });
    } else if resp.double_clicked() && !entry.vm_busy {
        *action = Some(EntryAction::Launch {
            vm_idx: entry.vm_idx,
            app_idx: entry.app_idx,
        });
    } else if resp.clicked() {
        *action = Some(EntryAction::Select {
            vm_idx: entry.vm_idx,
            app_idx: entry.app_idx,
        });
    }
}

pub(super) fn ui_render_list_view(
    app: &mut VmraCompanionApp,
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    entries: &[LauncherEntryRef],
    render_ctx: LauncherRenderCtx<'_>,
    sections: ListSectionInfo,
    action: &mut Option<EntryAction>,
) {
    egui::ScrollArea::vertical()
        .id_salt(("cmd_apps_list", render_ctx.single_vm_id.unwrap_or("all")))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let total_w = (ui.available_width() - 4.0).max(260.0);
            ui.spacing_mut().item_spacing.y = 6.0;
            let mut in_unpinned_section = false;
            if sections.show_sections {
                let header = if i18n::is_en() {
                    format!("Pinned · {}", sections.pinned_cnt)
                } else {
                    format!("已收藏 · {}", sections.pinned_cnt)
                };
                draw_section_header(ui, &header, true);
            }

            for &e in entries {
                let is_pinned = app.store.vms[e.vm_idx].published_apps[e.app_idx].pinned;
                if sections.show_sections && !is_pinned && !in_unpinned_section {
                    in_unpinned_section = true;
                    ui.add_space(6.0);
                    let header = if i18n::is_en() {
                        format!("All Apps · {}", sections.unpinned_cnt)
                    } else {
                        format!("全部应用 · {}", sections.unpinned_cnt)
                    };
                    draw_section_header(ui, &header, false);
                }

                // 固定 54px 行高；先分配槽位再做视口裁剪，屏外项跳过冷读盘与子控件构建
                let (rect, resp) = ui.allocate_exact_size(
                    egui::vec2(total_w, LIST_ROW_HEIGHT),
                    egui::Sense::click(),
                );
                if render_ctx.scroll_to_selected {
                    let vm = &app.store.vms[e.vm_idx];
                    let pa = &vm.published_apps[e.app_idx];
                    if is_entry_selected(app, render_ctx.single_vm_id, vm, pa) {
                        ui.scroll_to_rect(rect, None);
                    }
                }
                let popup_id = {
                    let vm = &app.store.vms[e.vm_idx];
                    let pa = &vm.published_apps[e.app_idx];
                    egui::Id::new(("app_list_more", &vm.id, &pa.alias))
                };
                let is_open = ui.memory(|m| m.is_popup_open(popup_id));
                if !ui.is_rect_visible(rect) && !is_open {
                    continue;
                }

                let tex = app.icon_tex_published_by_idx(ctx, e.vm_idx, e.app_idx);
                ui_render_list_row(
                    app,
                    ui,
                    e,
                    RowRenderSlot {
                        rect,
                        resp,
                        tex,
                        popup: MorePopupState { popup_id, is_open },
                    },
                    render_ctx,
                    action,
                );
            }
        });
}

fn ui_render_list_row(
    app: &VmraCompanionApp,
    ui: &mut egui::Ui,
    e: LauncherEntryRef,
    slot: RowRenderSlot,
    render_ctx: LauncherRenderCtx<'_>,
    action: &mut Option<EntryAction>,
) {
    let vm = &app.store.vms[e.vm_idx];
    let pa = &vm.published_apps[e.app_idx];
    let selected = is_entry_selected(app, render_ctx.single_vm_id, vm, pa);
    let checked = is_entry_checked(app, render_ctx.single_vm_id, render_ctx.multi_mode, vm, pa);
    let resp = slot.resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hovered = render_ctx
        .pointer_pos
        .map(|p| slot.rect.contains(p))
        .unwrap_or(false);
    let show_actions = hovered || selected || slot.popup.is_open;

    let (bg, stroke) = entry_card_colors(selected, checked, hovered, slot.popup.is_open, false);
    ui.painter()
        .rect(slot.rect, egui::Rounding::same(8.0), bg, stroke);
    if selected {
        ui.painter().rect_filled(
            egui::Rect::from_min_size(
                egui::pos2(slot.rect.min.x + 1.0, slot.rect.min.y + 9.0),
                egui::vec2(3.0, slot.rect.height() - 18.0),
            ),
            egui::Rounding::same(1.5),
            CmdPalette::ACCENT,
        );
    }

    let mut sub_clicked = false;
    let inner = slot.rect.shrink2(egui::vec2(12.0, 5.0));
    let action_w = if show_actions {
        if i18n::is_en() {
            166.0
        } else {
            150.0
        }
    } else {
        78.0
    };

    // 左侧内容区
    let left_rect = egui::Rect::from_min_max(
        inner.min,
        egui::pos2(
            (inner.max.x - action_w - 8.0).max(inner.min.x + 120.0),
            inner.max.y,
        ),
    );
    {
        let mut left_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(left_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        left_ui.set_clip_rect(left_rect.expand(1.5).intersect(ui.clip_rect()));
        left_ui.spacing_mut().item_spacing.x = 6.0;

        if render_ctx.multi_mode {
            let mut chk = checked;
            if cmd_checkbox(&mut left_ui, &mut chk).clicked() {
                *action = Some(EntryAction::ToggleCheck {
                    vm_idx: e.vm_idx,
                    app_idx: e.app_idx,
                    checked: chk,
                });
                sub_clicked = true;
            }
        }

        if favorite_star_btn(&mut left_ui, pa.pinned).clicked() {
            *action = Some(EntryAction::TogglePin {
                vm_idx: e.vm_idx,
                app_idx: e.app_idx,
            });
            sub_clicked = true;
        }

        draw_app_icon_or_placeholder(&mut left_ui, 30.0, slot.tex, &pa.name);

        let text_w = left_ui.available_width().max(40.0);
        let exe = short_exe_name(&pa.path);
        left_ui.allocate_ui_with_layout(
            egui::vec2(text_w, 36.0),
            egui::Layout::top_down(egui::Align::LEFT),
            |ui| {
                ui.set_max_width(text_w);
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.spacing_mut().interact_size.y = 14.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(&pa.name)
                                .size(13.5)
                                .strong()
                                .color(if selected || hovered {
                                    egui::Color32::WHITE
                                } else {
                                    CmdPalette::TEXT_1
                                }),
                        )
                        .truncate(),
                    );
                    if !pa.cmdline.trim().is_empty() {
                        meta_badge(
                            ui,
                            tr("含参数", "Args"),
                            CmdPalette::ACCENT_HOVER,
                            CmdPalette::ACCENT_SOFT,
                        )
                        .on_hover_ui(|ui| {
                            ui.label(format!("{}{}", tr("启动参数：", "Args: "), pa.cmdline));
                        });
                    }
                });
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    if render_ctx.show_vm_badge {
                        let (sfg, _) = state_colors(e.vm_state);
                        let (dr, _) =
                            ui.allocate_exact_size(egui::vec2(7.0, 7.0), egui::Sense::hover());
                        ui.painter().circle_filled(dr.center(), 3.0, sfg);
                        ui.label(
                            egui::RichText::new(&vm.name)
                                .size(11.0)
                                .color(CmdPalette::TEXT_2),
                        );
                        ui.label(
                            egui::RichText::new("·")
                                .size(11.0)
                                .color(CmdPalette::TEXT_3),
                        );
                    }
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(exe)
                                .monospace()
                                .size(11.0)
                                .color(CmdPalette::TEXT_3),
                        )
                        .truncate(),
                    );
                });
            },
        );
    }

    // 右侧动作区
    let right_rect = egui::Rect::from_min_max(
        egui::pos2(inner.max.x - action_w, inner.min.y),
        inner.max,
    );
    {
        let mut right_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(right_rect)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        right_ui.spacing_mut().item_spacing.x = 4.0;
        if show_actions {
            draw_entry_inline_actions(
                &mut right_ui,
                e,
                pa.pinned,
                selected,
                slot.popup,
                &mut sub_clicked,
                action,
            );
        } else if e.vm_busy {
            right_ui.add(egui::Spinner::new().size(13.0).color(CmdPalette::AMBER));
        }
    }

    app_context_menu(&resp, e, pa.pinned, action);
    handle_card_click(&resp, sub_clicked, render_ctx.multi_mode, checked, e, action);
}

pub(super) fn ui_render_grid_view(
    app: &mut VmraCompanionApp,
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    entries: &[LauncherEntryRef],
    render_ctx: LauncherRenderCtx<'_>,
    action: &mut Option<EntryAction>,
) {
    egui::ScrollArea::vertical()
        .id_salt(("cmd_apps_grid", render_ctx.single_vm_id.unwrap_or("all")))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = GRID_GAP;
            let avail_w = (ui.available_width() - 4.0).max(220.0);
            let (cols, card_w) = compute_grid_metrics(avail_w);

            for row in entries.chunks(cols) {
                let (row_rect, _) = ui.allocate_exact_size(
                    egui::vec2(avail_w, GRID_CARD_HEIGHT),
                    egui::Sense::hover(),
                );
                if render_ctx.scroll_to_selected
                    && row.iter().any(|&e| {
                        let vm = &app.store.vms[e.vm_idx];
                        let pa = &vm.published_apps[e.app_idx];
                        is_entry_selected(app, render_ctx.single_vm_id, vm, pa)
                    })
                {
                    ui.scroll_to_rect(row_rect, None);
                }
                let row_visible = ui.is_rect_visible(row_rect);

                for (c_idx, &e) in row.iter().enumerate() {
                    let popup_id = {
                        let vm = &app.store.vms[e.vm_idx];
                        let pa = &vm.published_apps[e.app_idx];
                        egui::Id::new(("app_grid_more", &vm.id, &pa.alias))
                    };
                    let is_open = ui.memory(|m| m.is_popup_open(popup_id));
                    if !row_visible && !is_open {
                        continue;
                    }

                    let x = row_rect.min.x + c_idx as f32 * (card_w + GRID_GAP);
                    let rect = egui::Rect::from_min_size(
                        egui::pos2(x, row_rect.min.y),
                        egui::vec2(card_w, GRID_CARD_HEIGHT),
                    );
                    let tex = app.icon_tex_published_by_idx(ctx, e.vm_idx, e.app_idx);
                    ui_render_grid_card(
                        app,
                        ui,
                        e,
                        CardRenderSlot {
                            rect,
                            tex,
                            popup: MorePopupState { popup_id, is_open },
                        },
                        render_ctx,
                        action,
                    );
                }
            }
        });
}

fn ui_render_grid_card(
    app: &VmraCompanionApp,
    ui: &mut egui::Ui,
    e: LauncherEntryRef,
    slot: CardRenderSlot,
    render_ctx: LauncherRenderCtx<'_>,
    action: &mut Option<EntryAction>,
) {
    let vm = &app.store.vms[e.vm_idx];
    let pa = &vm.published_apps[e.app_idx];
    let card_resp = ui
        .interact(
            slot.rect,
            ui.id().with(("cmd_grid", &vm.id, &pa.alias)),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let hovered = render_ctx
        .pointer_pos
        .map(|p| slot.rect.contains(p))
        .unwrap_or(false);
    let selected = is_entry_selected(app, render_ctx.single_vm_id, vm, pa);
    let checked = is_entry_checked(app, render_ctx.single_vm_id, render_ctx.multi_mode, vm, pa);
    let show_actions = hovered || selected || slot.popup.is_open;
    let exe = short_exe_name(&pa.path);

    let (bg, stroke) = entry_card_colors(selected, checked, hovered, slot.popup.is_open, true);
    ui.painter()
        .rect(slot.rect, egui::Rounding::same(10.0), bg, stroke);
    if show_actions {
        ui.painter().line_segment(
            [
                egui::pos2(slot.rect.min.x + 10.0, slot.rect.min.y + 1.0),
                egui::pos2(slot.rect.max.x - 10.0, slot.rect.min.y + 1.0),
            ],
            egui::Stroke::new(1.0_f32, CmdPalette::HAIRLINE_TOP),
        );
    }

    let inner = slot.rect.shrink2(egui::vec2(12.0, 10.0));
    let top_rect = egui::Rect::from_min_size(inner.min, egui::vec2(inner.width(), 48.0));
    let bot_rect = egui::Rect::from_min_max(
        egui::pos2(inner.min.x, inner.max.y - 30.0),
        inner.max,
    );
    let mut sub_clicked = false;

    // 卡片上半部
    {
        let mut top_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(top_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        top_ui.set_clip_rect(top_rect.expand(1.5).intersect(ui.clip_rect()));
        top_ui.spacing_mut().item_spacing.x = 8.0;

        draw_app_icon_or_placeholder(&mut top_ui, 36.0, slot.tex, &pa.name);

        let right_icons_w = if render_ctx.multi_mode { 54.0 } else { 32.0 };
        let title_w = (top_rect.width() - 36.0 - 16.0 - right_icons_w).max(52.0);
        top_ui.allocate_ui_with_layout(
            egui::vec2(title_w, 38.0),
            egui::Layout::top_down(egui::Align::LEFT),
            |ui| {
                ui.set_max_width(title_w);
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.spacing_mut().interact_size.y = 14.0;
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&pa.name)
                            .size(13.0)
                            .strong()
                            .color(if selected || hovered {
                                egui::Color32::WHITE
                            } else {
                                CmdPalette::TEXT_1
                            }),
                    )
                    .truncate(),
                );
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if render_ctx.show_vm_badge {
                        let (sfg, _) = state_colors(e.vm_state);
                        let (dr, _) =
                            ui.allocate_exact_size(egui::vec2(6.0, 6.0), egui::Sense::hover());
                        ui.painter().circle_filled(dr.center(), 2.8, sfg);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&vm.name)
                                    .size(10.5)
                                    .color(CmdPalette::TEXT_2),
                            )
                            .truncate(),
                        );
                    } else {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(exe)
                                    .monospace()
                                    .size(10.5)
                                    .color(CmdPalette::TEXT_3),
                            )
                            .truncate(),
                        );
                    }
                });
            },
        );

        top_ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if favorite_star_btn(ui, pa.pinned).clicked() {
                *action = Some(EntryAction::TogglePin {
                    vm_idx: e.vm_idx,
                    app_idx: e.app_idx,
                });
                sub_clicked = true;
            }
            if render_ctx.multi_mode {
                let mut chk = checked;
                if cmd_checkbox(ui, &mut chk).clicked() {
                    *action = Some(EntryAction::ToggleCheck {
                        vm_idx: e.vm_idx,
                        app_idx: e.app_idx,
                        checked: chk,
                    });
                    sub_clicked = true;
                }
            }
        });
    }

    // 卡片下半部
    {
        let mut bot_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(bot_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        bot_ui.set_clip_rect(bot_rect.expand(1.5).intersect(ui.clip_rect()));
        if !pa.cmdline.trim().is_empty() {
            meta_badge(
                &mut bot_ui,
                tr("含参数", "Args"),
                CmdPalette::ACCENT_HOVER,
                CmdPalette::ACCENT_SOFT,
            )
            .on_hover_ui(|ui| {
                ui.label(format!("{}{}", tr("启动参数：", "Args: "), pa.cmdline));
            });
        }
        bot_ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if show_actions {
                draw_entry_inline_actions(
                    ui,
                    e,
                    pa.pinned,
                    selected,
                    slot.popup,
                    &mut sub_clicked,
                    action,
                );
            }
        });
    }

    app_context_menu(&card_resp, e, pa.pinned, action);
    handle_card_click(
        &card_resp,
        sub_clicked,
        render_ctx.multi_mode,
        checked,
        e,
        action,
    );
}

fn draw_section_header(ui: &mut egui::Ui, label: &str, highlight: bool) {
    ui.horizontal(|ui| {
        ui.add_space(2.0);
        ui.label(
            egui::RichText::new(label)
                .size(11.0)
                .strong()
                .color(if highlight {
                    CmdPalette::AMBER
                } else {
                    CmdPalette::TEXT_3
                }),
        );
    });
    ui.add_space(4.0);
}

fn draw_inline_launch_pill(ui: &mut egui::Ui, enabled: bool, emphasized: bool) -> egui::Response {
    let label = tr("启动", "Launch");
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        egui::FontId::proportional(11.5),
        egui::Color32::WHITE,
    );
    let pill_w = (24.0 + galley.size().x + 12.0).max(64.0);
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(pill_w, 26.0), sense);
    let resp = if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(tr("启动应用", "Launch app"))
    } else {
        resp
    };
    let bg = if !enabled {
        CmdPalette::SURFACE
    } else if resp.hovered() {
        CmdPalette::ACCENT
    } else if emphasized {
        CmdPalette::ACCENT_FILL
    } else {
        CmdPalette::ACCENT_SOFT
    };
    let stroke = egui::Stroke::new(
        1.0_f32,
        if enabled {
            CmdPalette::ACCENT
        } else {
            CmdPalette::BORDER
        },
    );
    let fg = if !enabled {
        CmdPalette::TEXT_3
    } else if emphasized || resp.hovered() {
        egui::Color32::WHITE
    } else {
        CmdPalette::ACCENT_HOVER
    };
    ui.painter()
        .rect(rect, egui::Rounding::same(6.0), bg, stroke);
    draw_icon(
        ui.painter(),
        egui::pos2(rect.min.x + 14.0, rect.center().y),
        10.5,
        CmdIcon::Play,
        fg,
    );
    draw_galley_left_centered(ui.painter(), rect.min.x + 24.0, rect.center().y, galley, fg);
    resp
}

fn show_app_more_popup(
    ui: &egui::Ui,
    popup_id: egui::Id,
    anchor_resp: &egui::Response,
    entry: LauncherEntryRef,
    pinned: bool,
    action: &mut Option<EntryAction>,
) {
    let menu_w = if i18n::is_en() { 174.0 } else { 144.0 };
    egui::popup_below_widget(
        ui,
        popup_id,
        anchor_resp,
        egui::PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            apply_flat_menu_style(ui);
            ui.set_min_width(menu_w);
            render_app_menu_items(ui, menu_w, entry, pinned, action);
        },
    );
}

fn app_context_menu(
    resp: &egui::Response,
    entry: LauncherEntryRef,
    pinned: bool,
    action: &mut Option<EntryAction>,
) {
    let menu_w = if i18n::is_en() { 174.0 } else { 144.0 };
    resp.context_menu(|ui| {
        apply_flat_menu_style(ui);
        ui.set_min_width(menu_w);
        render_app_menu_items(ui, menu_w, entry, pinned, action);
    });
}

fn close_any_menu(ui: &mut egui::Ui) {
    ui.close_menu();
    ui.memory_mut(|m| m.close_popup());
}

fn render_app_menu_items(
    ui: &mut egui::Ui,
    menu_w: f32,
    e: LauncherEntryRef,
    pinned: bool,
    action: &mut Option<EntryAction>,
) {
    let vm_idx = e.vm_idx;
    let app_idx = e.app_idx;
    if cmd_menu_item(
        ui,
        menu_w,
        Some(CmdIcon::Play),
        tr("启动应用", "Launch App"),
        false,
        !e.vm_busy,
    )
    .clicked()
    {
        *action = Some(EntryAction::Launch { vm_idx, app_idx });
        close_any_menu(ui);
    }
    if cmd_menu_item(
        ui,
        menu_w,
        Some(CmdIcon::Pin),
        if pinned {
            tr("取消收藏", "Unpin")
        } else {
            tr("收藏置顶", "Pin to Top")
        },
        false,
        true,
    )
    .clicked()
    {
        *action = Some(EntryAction::TogglePin { vm_idx, app_idx });
        close_any_menu(ui);
    }
    if cmd_menu_item(
        ui,
        menu_w,
        Some(CmdIcon::Shortcut),
        tr("发送到桌面", "Desktop Shortcut"),
        false,
        !e.vm_busy,
    )
    .clicked()
    {
        *action = Some(EntryAction::Shortcut { vm_idx, app_idx });
        close_any_menu(ui);
    }
    ui.separator();
    if cmd_menu_item(
        ui,
        menu_w,
        Some(CmdIcon::Edit),
        tr("编辑应用", "Edit App"),
        false,
        !e.vm_busy,
    )
    .clicked()
    {
        *action = Some(EntryAction::Edit { vm_idx, app_idx });
        close_any_menu(ui);
    }
    if cmd_menu_item(
        ui,
        menu_w,
        Some(CmdIcon::Copy),
        tr("复制程序路径", "Copy Executable Path"),
        false,
        true,
    )
    .clicked()
    {
        *action = Some(EntryAction::CopyPath { vm_idx, app_idx });
        close_any_menu(ui);
    }
    if cmd_menu_item(
        ui,
        menu_w,
        Some(CmdIcon::Copy),
        tr("复制 RDP 配置", "Copy RDP Config"),
        false,
        true,
    )
    .clicked()
    {
        *action = Some(EntryAction::CopyRdp { vm_idx, app_idx });
        close_any_menu(ui);
    }
    ui.separator();
    if cmd_menu_item(
        ui,
        menu_w,
        Some(CmdIcon::Trash),
        tr("移除应用", "Remove App"),
        true,
        !e.vm_busy,
    )
    .clicked()
    {
        *action = Some(EntryAction::Delete { vm_idx, app_idx });
        close_any_menu(ui);
    }
}
