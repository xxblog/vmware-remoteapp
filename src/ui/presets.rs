use crate::app::{
    PresetSettingsTab, PresetUiState, SettingsDraft, VmraCompanionApp, PRESET_CTX_MENU_ID_KEY,
};
use crate::i18n::{preset_display_name, preset_display_summary, tr};
use crate::model::{
    builtin_presets_ref, is_builtin_preset_id, AudioOutputMode, AuthLevelMode, ConnectionProfile,
    DriveRedirectMode, GuardrailLevel, KeyboardHookMode, RdpPreset,
};
use crate::ui::theme::{
    apply_flat_menu_style, card_frame, cmd_dropdown_ex, cmd_menu_item, cmd_switch,
    draw_galley_left_centered, draw_hairline_divider, ghost_icon_btn, hint_text, segmented_control,
    small_chip_toggle, text_link_btn, text_link_btn_strong, underline_tab, CmdIcon, CmdPalette,
    DropdownOption,
};
use eframe::egui;

const PRESET_CTX_RECT_ID_KEY: &str = "cmd_preset_ctx_menu_rect";
const PRESET_CTX_MENU_WIDTH: f32 = 148.0;
const QUICK_DRIVE_LETTERS: &[(char, &str)] = &[
    ('C', "C:"),
    ('D', "D:"),
    ('E', "E:"),
    ('F', "F:"),
    ('G', "G:"),
    ('H', "H:"),
];

type HintSlot = Option<(&'static str, Option<egui::Color32>)>;

/// 紧凑设置行元信息（收口行布局参数，消除多参数函数签名）
struct SettingRowMeta<'a> {
    label: &'a str,
    hover_hint: &'static str,
    risk_dot: Option<egui::Color32>,
    show_divider: bool,
}

struct PresetHeaderCtx {
    ctx_state_id: egui::Id,
    ctx_rect_id: egui::Id,
    cur_ctx_state: Option<(usize, egui::Pos2)>,
    prev_ctx_rect: Option<egui::Rect>,
}

fn clear_preset_ctx_menu(ctx: &egui::Context, state_id: egui::Id, rect_id: egui::Id) {
    ctx.data_mut(|d| {
        d.remove::<(usize, egui::Pos2)>(state_id);
        d.remove::<egui::Rect>(rect_id);
    });
}

fn commit_inline_rename(name: &mut String, backup: &mut Option<String>, cancel: bool) {
    if cancel {
        if let Some(bak) = backup.take() {
            *name = bak;
        }
    } else if name.trim().is_empty() {
        *name = backup
            .take()
            .unwrap_or_else(|| tr("未命名预设", "Untitled Preset").into());
    } else {
        *name = name.trim().to_string();
        *backup = None;
    }
}

fn delete_preset_at(
    presets: &mut Vec<RdpPreset>,
    selected_idx: &mut usize,
    target_idx: usize,
) -> bool {
    if presets.len() <= 1 || target_idx >= presets.len() {
        return false;
    }
    presets.remove(target_idx);
    if *selected_idx >= presets.len() {
        *selected_idx = presets.len().saturating_sub(1);
    } else if target_idx < *selected_idx {
        *selected_idx -= 1;
    }
    true
}

fn duplicate_preset_at(
    presets: &mut Vec<RdpPreset>,
    target_idx: usize,
    new_id: String,
) -> Option<(usize, String)> {
    let mut cloned = presets.get(target_idx)?.clone();
    let display = preset_display_name(&cloned).to_string();
    cloned.id = new_id;
    let new_name = format!("{} · {}", display, tr("副本", "Copy"));
    cloned.name = new_name.clone();
    presets.push(cloned);
    Some((presets.len() - 1, new_name))
}

fn restore_builtin_preset_at(presets: &mut [RdpPreset], target_idx: usize) -> bool {
    let Some(cur) = presets.get(target_idx) else {
        return false;
    };
    if let Some(factory) = builtin_presets_ref().iter().find(|b| b.id == cur.id) {
        presets[target_idx] = factory.clone();
        return true;
    }
    false
}

fn apply_quick_fix_only_d_drive(p: &mut RdpPreset) {
    p.drive_mode = DriveRedirectMode::Selected;
    if p.normalized_drive_letters().is_empty() {
        p.drive_letters = "D:".into();
    }
}

fn is_modified_builtin_preset(preset: &RdpPreset) -> bool {
    is_builtin_preset_id(&preset.id)
        && builtin_presets_ref()
            .iter()
            .find(|b| b.id == preset.id)
            .map(|f| f != preset)
            .unwrap_or(false)
}

/// 分页式 RDP 体验预设面板（下拉切换 + 右键管理 + 四分页零滚屏 + 零抖动提示/护栏底栏）
pub fn ui_rdp_presets_card(
    app: &mut VmraCompanionApp,
    ui: &mut egui::Ui,
    card_inner_w: f32,
    draft: &mut SettingsDraft,
) -> bool {
    let mut copied_preview = false;
    let ctx_state_id = egui::Id::new(PRESET_CTX_MENU_ID_KEY);
    let ctx_rect_id = egui::Id::new(PRESET_CTX_RECT_ID_KEY);
    let cur_ctx_state = ui
        .ctx()
        .data(|d| d.get_temp::<(usize, egui::Pos2)>(ctx_state_id));
    let prev_ctx_rect = cur_ctx_state
        .and_then(|_| ui.ctx().data(|d| d.get_temp::<egui::Rect>(ctx_rect_id)));
    let header_ctx = PresetHeaderCtx {
        ctx_state_id,
        ctx_rect_id,
        cur_ctx_state,
        prev_ctx_rect,
    };

    card_frame(
        ui,
        card_inner_w,
        egui::Margin::symmetric(16.0, 14.0),
        |ui| {
            let mut hovered_hint: HintSlot = None;

            // 1. 极简顶栏：标题 + 下拉框 + 按需显示自定义预设快捷重命名/删除图标
            ui_preset_card_header(
                ui,
                card_inner_w,
                &mut app.preset_ui,
                draft,
                &header_ctx,
                &mut hovered_hint,
            );

            // 2. 四分页标签栏：常用 | 设备 | 画面 | 高级
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for (tab, label) in [
                    (PresetSettingsTab::Basic, tr("常用", "General")),
                    (PresetSettingsTab::Devices, tr("设备", "Devices")),
                    (PresetSettingsTab::Display, tr("画面", "Display")),
                    (PresetSettingsTab::Advanced, tr("高级", "Advanced")),
                ] {
                    if underline_tab(ui, label, None, None, app.preset_ui.tab == tab, true)
                        .clicked()
                    {
                        app.preset_ui.tab = tab;
                    }
                }
            });
            draw_hairline_divider(ui, card_inner_w);
            ui.add_space(8.0);

            // 3. 当前分页内容区 + 固定高度静默提示/风险合二为一底栏（零抖动）
            if let Some(p) = draft.presets.get_mut(app.preset_ui.selected_idx) {
                let panel_w = (card_inner_w - 26.0).max(220.0);

                egui::Frame::none()
                    .fill(CmdPalette::CANVAS)
                    .stroke(egui::Stroke::new(1.0_f32, CmdPalette::BORDER))
                    .rounding(8.0_f32)
                    .inner_margin(egui::Margin::symmetric(12.0, 4.0))
                    .show(ui, |ui| {
                        ui.set_width(panel_w);
                        ui.spacing_mut().item_spacing.y = 0.0;

                        match app.preset_ui.tab {
                            PresetSettingsTab::Basic => {
                                render_tab_basic(ui, panel_w, p, &mut hovered_hint);
                            }
                            PresetSettingsTab::Devices => {
                                render_tab_devices(ui, panel_w, p, &mut hovered_hint);
                            }
                            PresetSettingsTab::Display => {
                                render_tab_display(ui, panel_w, p, &mut hovered_hint);
                            }
                            PresetSettingsTab::Advanced => {
                                if render_tab_advanced(
                                    ui,
                                    panel_w,
                                    p,
                                    &mut app.preset_ui,
                                    &mut hovered_hint,
                                ) {
                                    copied_preview = true;
                                }
                            }
                        }

                        render_bottom_status_bar(ui, panel_w, p, hovered_hint);
                    });
            }
        },
    );

    // 4. 统一扁平纯右键菜单（同时响应下拉框本体与下拉选项的右键）
    ui_preset_context_menu(ui, &mut app.preset_ui, draft, ctx_state_id, ctx_rect_id);

    copied_preview
}

fn ui_preset_card_header(
    ui: &mut egui::Ui,
    card_inner_w: f32,
    preset_ui: &mut PresetUiState,
    draft: &mut SettingsDraft,
    hctx: &PresetHeaderCtx,
    hovered_hint: &mut HintSlot,
) {
    let mut create_new_preset = false;
    let mut open_ctx_at: Option<(usize, egui::Pos2)> = None;
    let mut quick_rename_cur = false;
    let mut quick_delete_cur = false;

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.label(
            egui::RichText::new(tr("RDP 连接预设", "RDP Connection Presets"))
                .size(14.0)
                .strong()
                .color(CmdPalette::TEXT_1),
        );
        ui.add_space(4.0);

        let dd_w = (card_inner_w - 220.0).clamp(160.0, 224.0);
        let is_cur_builtin = draft
            .presets
            .get(preset_ui.selected_idx)
            .map(|p| is_builtin_preset_id(&p.id))
            .unwrap_or(true);

        if preset_ui.editing_meta && !is_cur_builtin {
            if let Some(p) = draft.presets.get_mut(preset_ui.selected_idx) {
                let edit_id = ui.make_persistent_id("cmd_preset_inline_rename");
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut p.name)
                        .id(edit_id)
                        .hint_text(hint_text(tr(
                            "输入预设名称，回车确认",
                            "Enter preset name, press Enter",
                        )))
                        .desired_width(dd_w),
                );
                if preset_ui.rename_focus_next {
                    resp.request_focus();
                    let char_len = p.name.chars().count();
                    if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), edit_id) {
                        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                            egui::text::CCursor::new(0),
                            egui::text::CCursor::new(char_len),
                        )));
                        state.store(ui.ctx(), edit_id);
                    }
                    preset_ui.rename_focus_next = false;
                }
                let (esc, enter) = ui.input(|i| {
                    (
                        i.key_pressed(egui::Key::Escape),
                        i.key_pressed(egui::Key::Enter),
                    )
                });
                if esc {
                    commit_inline_rename(&mut p.name, &mut preset_ui.rename_backup, true);
                    preset_ui.editing_meta = false;
                } else if enter || (resp.lost_focus() && !preset_ui.rename_focus_next) {
                    commit_inline_rename(&mut p.name, &mut preset_ui.rename_backup, false);
                    preset_ui.editing_meta = false;
                }
                *hovered_hint = Some((
                    tr("按 Enter 确认名称，按 Esc 取消", "Press Enter to confirm, Esc to cancel"),
                    None,
                ));
            }
        } else {
            let cur_name = draft
                .presets
                .get(preset_ui.selected_idx)
                .map(preset_display_name)
                .unwrap_or(tr("默认", "Standard"));
            let cur_dot = draft
                .presets
                .get(preset_ui.selected_idx)
                .and_then(|p| p.has_elevated_permissions().then_some(CmdPalette::AMBER));
            let opts: Vec<DropdownOption<'_>> = draft
                .presets
                .iter()
                .map(|p| DropdownOption {
                    label: preset_display_name(p),
                    dot_color: p.has_elevated_permissions().then_some(CmdPalette::AMBER),
                })
                .collect();

            let dd = cmd_dropdown_ex(
                ui,
                "global_rdp_preset",
                dd_w,
                cur_name,
                cur_dot,
                &opts,
                preset_ui.selected_idx,
                Some(tr("新建预设", "New Preset")),
                true,
                hctx.cur_ctx_state.map(|(idx, _)| idx),
                hctx.prev_ctx_rect,
            );
            if dd.trigger_resp.hovered() {
                *hovered_hint = Some((
                    tr(
                        "切换或新建预设；在下拉框或预设项上右键可重命名、复制、还原或删除",
                        "Switch or create presets; right-click to rename, duplicate, reset or delete",
                    ),
                    None,
                ));
            }
            if let Some(idx) = dd.selected {
                preset_ui.selected_idx = idx;
                preset_ui.reset_rename();
                clear_preset_ctx_menu(ui.ctx(), hctx.ctx_state_id, hctx.ctx_rect_id);
            }
            if dd.footer_clicked {
                create_new_preset = true;
                clear_preset_ctx_menu(ui.ctx(), hctx.ctx_state_id, hctx.ctx_rect_id);
            }
            if dd.trigger_resp.secondary_clicked() {
                let pos = dd
                    .trigger_resp
                    .interact_pointer_pos()
                    .unwrap_or(dd.trigger_resp.rect.left_bottom());
                open_ctx_at = Some((preset_ui.selected_idx, pos));
            }
            if let Some((idx, pos)) = dd.item_right_clicked {
                open_ctx_at = Some((idx, pos));
            }

            if !is_cur_builtin {
                let ren = ghost_icon_btn(
                    ui,
                    CmdIcon::Edit,
                    tr("重命名当前预设", "Rename preset"),
                    true,
                    false,
                );
                if ren.hovered() {
                    *hovered_hint = Some((
                        tr("重命名当前自定义预设", "Rename selected custom preset"),
                        None,
                    ));
                }
                if ren.clicked() {
                    quick_rename_cur = true;
                }
                if draft.presets.len() > 1 {
                    let del = ghost_icon_btn(
                        ui,
                        CmdIcon::Trash,
                        tr("删除当前预设", "Delete preset"),
                        true,
                        false,
                    );
                    if del.hovered() {
                        *hovered_hint = Some((
                            tr(
                                "删除当前自定义预设（保存设置后生效）",
                                "Delete selected custom preset (applies on Save)",
                            ),
                            Some(CmdPalette::RED),
                        ));
                    }
                    if del.clicked() {
                        quick_delete_cur = true;
                    }
                }
            }
        }
    });

    if let Some((idx, pos)) = open_ctx_at {
        ui.ctx()
            .data_mut(|d| d.insert_temp(hctx.ctx_state_id, (idx, pos)));
    }

    if quick_rename_cur {
        if let Some(cur) = draft.presets.get(preset_ui.selected_idx) {
            preset_ui.rename_backup = Some(cur.name.clone());
            preset_ui.editing_meta = true;
            preset_ui.rename_focus_next = true;
        }
    } else if quick_delete_cur {
        let cur_idx = preset_ui.selected_idx;
        if delete_preset_at(&mut draft.presets, &mut preset_ui.selected_idx, cur_idx) {
            preset_ui.reset_rename();
        }
    }

    if create_new_preset {
        let mut base = draft
            .presets
            .get(preset_ui.selected_idx)
            .cloned()
            .unwrap_or_else(|| builtin_presets_ref()[0].clone());
        base.id = format!("custom_{}", &uuid::Uuid::new_v4().to_string()[..6]);
        let new_name = format!(
            "{} {}",
            tr("自定义预设", "Custom Preset"),
            draft.presets.len() + 1
        );
        base.name = new_name.clone();
        base.summary = tr("自定义 RDP 连接预设", "Custom RDP connection preset").into();
        draft.presets.push(base);
        preset_ui.selected_idx = draft.presets.len() - 1;
        preset_ui.rename_backup = Some(new_name);
        preset_ui.editing_meta = true;
        preset_ui.rename_focus_next = true;
    }
}

fn ui_preset_context_menu(
    ui: &mut egui::Ui,
    preset_ui: &mut PresetUiState,
    draft: &mut SettingsDraft,
    ctx_state_id: egui::Id,
    ctx_rect_id: egui::Id,
) {
    let Some((target_idx, menu_pos)) = ui
        .ctx()
        .data(|d| d.get_temp::<(usize, egui::Pos2)>(ctx_state_id))
    else {
        return;
    };

    if target_idx >= draft.presets.len() {
        clear_preset_ctx_menu(ui.ctx(), ctx_state_id, ctx_rect_id);
        return;
    }

    let mut close_ctx = ui.input(|i| i.key_pressed(egui::Key::Escape));
    enum CtxAction {
        Rename,
        Duplicate,
        Restore,
        Delete,
    }
    let mut act: Option<CtxAction> = None;

    let is_builtin = is_builtin_preset_id(&draft.presets[target_idx].id);
    let is_modified_builtin = is_modified_builtin_preset(&draft.presets[target_idx]);
    let can_delete = !is_builtin && draft.presets.len() > 1;

    let area_resp = egui::Area::new(egui::Id::new("cmd_preset_ctx_menu_area"))
        .order(egui::Order::Tooltip)
        .fixed_pos(menu_pos)
        .constrain(true)
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style())
                .fill(CmdPalette::SURFACE)
                .stroke(egui::Stroke::new(1.0_f32, CmdPalette::BORDER_STRONG))
                .rounding(8.0_f32)
                .inner_margin(egui::Margin::same(5.0))
                .show(ui, |ui| {
                    apply_flat_menu_style(ui);
                    ui.set_width(PRESET_CTX_MENU_WIDTH);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    if !is_builtin
                        && cmd_menu_item(
                            ui,
                            PRESET_CTX_MENU_WIDTH,
                            Some(CmdIcon::Edit),
                            tr("重命名", "Rename"),
                            false,
                            true,
                        )
                        .clicked()
                    {
                        act = Some(CtxAction::Rename);
                        close_ctx = true;
                    }
                    if cmd_menu_item(
                        ui,
                        PRESET_CTX_MENU_WIDTH,
                        Some(CmdIcon::Copy),
                        if is_builtin {
                            tr("复制为自定义", "Duplicate as Custom")
                        } else {
                            tr("复制一份", "Duplicate")
                        },
                        false,
                        true,
                    )
                    .clicked()
                    {
                        act = Some(CtxAction::Duplicate);
                        close_ctx = true;
                    }
                    if is_modified_builtin
                        && cmd_menu_item(
                            ui,
                            PRESET_CTX_MENU_WIDTH,
                            Some(CmdIcon::Restart),
                            tr("还原出厂设置", "Reset to Default"),
                            false,
                            true,
                        )
                        .clicked()
                    {
                        act = Some(CtxAction::Restore);
                        close_ctx = true;
                    }
                    if can_delete {
                        ui.separator();
                        if cmd_menu_item(
                            ui,
                            PRESET_CTX_MENU_WIDTH,
                            Some(CmdIcon::Trash),
                            tr("删除此预设", "Delete Preset"),
                            true,
                            true,
                        )
                        .clicked()
                        {
                            act = Some(CtxAction::Delete);
                            close_ctx = true;
                        }
                    }
                });
        });

    ui.ctx()
        .data_mut(|d| d.insert_temp(ctx_rect_id, area_resp.response.rect));

    if !close_ctx && ui.input(|i| i.pointer.any_pressed()) {
        let inside = ui
            .input(|i| i.pointer.interact_pos())
            .map(|pt| area_resp.response.rect.contains(pt))
            .unwrap_or(false);
        if !inside {
            close_ctx = true;
        }
    }

    if let Some(chosen) = act {
        match chosen {
            CtxAction::Rename => {
                preset_ui.selected_idx = target_idx;
                preset_ui.rename_backup = Some(draft.presets[target_idx].name.clone());
                preset_ui.editing_meta = true;
                preset_ui.rename_focus_next = true;
            }
            CtxAction::Duplicate => {
                let new_id = format!("custom_{}", &uuid::Uuid::new_v4().to_string()[..6]);
                if let Some((new_idx, new_name)) =
                    duplicate_preset_at(&mut draft.presets, target_idx, new_id)
                {
                    preset_ui.selected_idx = new_idx;
                    preset_ui.rename_backup = Some(new_name);
                    preset_ui.editing_meta = true;
                    preset_ui.rename_focus_next = true;
                }
            }
            CtxAction::Restore => {
                restore_builtin_preset_at(&mut draft.presets, target_idx);
            }
            CtxAction::Delete => {
                if delete_preset_at(&mut draft.presets, &mut preset_ui.selected_idx, target_idx) {
                    preset_ui.reset_rename();
                }
            }
        }
        ui.memory_mut(|m| m.close_popup());
    }

    if close_ctx {
        clear_preset_ctx_menu(ui.ctx(), ctx_state_id, ctx_rect_id);
    }
}

/// 分页 1：常用（5 行紧凑单行，零滚动）
fn render_tab_basic(
    ui: &mut egui::Ui,
    row_w: f32,
    p: &mut RdpPreset,
    hint: &mut HintSlot,
) {
    compact_switch_row(
        ui,
        row_w,
        SettingRowMeta {
            label: tr("共享剪贴板", "Shared Clipboard"),
            hover_hint: tr(
                "允许在宿主机与虚拟机之间双向复制粘贴文本和文件",
                "Allow bidirectional copy/paste of text and files between host and VM",
            ),
            risk_dot: None,
            show_divider: true,
        },
        &mut p.clipboard,
        hint,
    );

    let drive_idx = match p.drive_mode {
        DriveRedirectMode::Off => 0,
        DriveRedirectMode::Selected => 1,
        DriveRedirectMode::All => 2,
    };
    let drive_dot = if p.drive_mode == DriveRedirectMode::All {
        Some(CmdPalette::RED)
    } else {
        Some(CmdPalette::AMBER)
    };
    let drive_opts = [
        (tr("关闭", "Off"), CmdPalette::GREEN),
        (tr("指定盘符", "Selected"), CmdPalette::AMBER),
        (tr("全部", "All"), CmdPalette::RED),
    ];
    if let Some(new_idx) = compact_segmented_row(
        ui,
        "drive_mode",
        row_w,
        SettingRowMeta {
            label: tr("本地磁盘", "Local Drives"),
            hover_hint: tr(
                "控制虚拟机能否访问本机硬盘；默认关闭最安全，按需可仅开放单个数据盘",
                "Controls guest access to host drives; off by default for safety",
            ),
            risk_dot: drive_dot,
            show_divider: p.drive_mode != DriveRedirectMode::Selected,
        },
        &drive_opts,
        drive_idx,
        hint,
    ) {
        p.drive_mode = match new_idx {
            0 => DriveRedirectMode::Off,
            1 => DriveRedirectMode::Selected,
            _ => DriveRedirectMode::All,
        };
    }

    if p.drive_mode == DriveRedirectMode::Selected {
        ui.add_space(4.0);
        let sub_resp = ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(5.0, 4.0);
            ui.add_space(12.0);
            for &(letter, label) in QUICK_DRIVE_LETTERS {
                let active = p.has_drive_letter(letter);
                let col = if letter == 'C' {
                    CmdPalette::RED
                } else {
                    CmdPalette::AMBER
                };
                let r = small_chip_toggle(ui, label, active, col);
                if r.hovered() {
                    *hint = Some(if letter == 'C' {
                        (
                            tr(
                                "C: 通常是本机系统盘，建议优先共享其他数据盘",
                                "C: is usually the host OS drive; prefer sharing a data drive instead",
                            ),
                            Some(CmdPalette::RED),
                        )
                    } else {
                        (
                            tr(
                                "点击勾选或取消共享对应宿主机盘符",
                                "Toggle sharing for this host drive letter",
                            ),
                            Some(CmdPalette::AMBER),
                        )
                    });
                }
                if r.clicked() {
                    p.toggle_drive_letter(letter);
                }
            }
            let ed = ui.add(
                egui::TextEdit::singleline(&mut p.drive_letters)
                    .hint_text(hint_text(tr("其他如 G;H", "e.g. G;H")))
                    .font(egui::FontId::monospace(11.0))
                    .desired_width(86.0),
            );
            if ed.hovered() {
                *hint = Some((
                    tr(
                        "可手动输入盘符字母（如 D;E），自动规范化去重",
                        "Type custom drive letters (e.g. D;E); auto-normalized",
                    ),
                    Some(CmdPalette::AMBER),
                ));
            }
        });
        if ui.rect_contains_pointer(sub_resp.response.rect) && hint.is_none() {
            *hint = Some((
                tr(
                    "勾选要放行给虚拟机访问的宿主机盘符",
                    "Select which host drive letters to share with the guest",
                ),
                Some(CmdPalette::AMBER),
            ));
        }
        ui.add_space(6.0);
        draw_hairline_divider(ui, row_w);
    }

    let audio_idx = match p.audio_mode {
        AudioOutputMode::Local => 0,
        AudioOutputMode::Remote => 1,
        AudioOutputMode::Mute => 2,
    };
    let audio_opts = [
        (tr("本机", "Local"), CmdPalette::GREEN),
        (tr("虚拟机内", "Remote"), CmdPalette::ACCENT_HOVER),
        (tr("静音", "Mute"), CmdPalette::TEXT_2),
    ];
    if let Some(new_idx) = compact_segmented_row(
        ui,
        "audio_mode",
        row_w,
        SettingRowMeta {
            label: tr("声音播放", "Audio Output"),
            hover_hint: tr(
                "设置虚拟机声音在本机扬声器播放、留在虚拟机内或彻底静音",
                "Play guest audio on this PC, leave in VM, or mute completely",
            ),
            risk_dot: None,
            show_divider: true,
        },
        &audio_opts,
        audio_idx,
        hint,
    ) {
        p.audio_mode = match new_idx {
            0 => AudioOutputMode::Local,
            1 => AudioOutputMode::Remote,
            _ => AudioOutputMode::Mute,
        };
    }

    compact_switch_row(
        ui,
        row_w,
        SettingRowMeta {
            label: tr("多屏拖动", "Multi-Monitor"),
            hover_hint: tr(
                "允许应用窗口与完整远程桌面在多块显示器之间自由跨屏拖动",
                "Allow RemoteApp windows and full desktops to span across multiple monitors",
            ),
            risk_dot: None,
            show_divider: true,
        },
        &mut p.multimon,
        hint,
    );

    compact_switch_row(
        ui,
        row_w,
        SettingRowMeta {
            label: tr("高分屏适配", "Dynamic HiDPI"),
            hover_hint: tr(
                "2K / 4K 屏幕下自动跟随宿主机缩放比例，防止界面发虚或过小",
                "Automatically match host DPI scaling on 2K/4K displays",
            ),
            risk_dot: None,
            show_divider: false,
        },
        &mut p.hidpi_dynamic,
        hint,
    );
}

/// 分页 2：设备（6 行紧凑单行，零滚动）
fn render_tab_devices(
    ui: &mut egui::Ui,
    row_w: f32,
    p: &mut RdpPreset,
    hint: &mut HintSlot,
) {
    let device_switches: [(Option<egui::Color32>, &str, &'static str, &mut bool); 5] = [
        (
            Some(CmdPalette::AMBER),
            tr("麦克风", "Microphone"),
            tr(
                "允许虚拟机内的会议、语音软件使用本机麦克风",
                "Redirect host microphone to guest voice/meeting apps",
            ),
            &mut p.microphone,
        ),
        (
            Some(CmdPalette::AMBER),
            tr("打印机", "Printers"),
            tr(
                "将本机已安装的打印机映射到虚拟机内直接打印",
                "Map local printers into the virtual machine",
            ),
            &mut p.printers,
        ),
        (
            Some(CmdPalette::AMBER),
            tr("智能卡 / U 盾", "Smart Cards"),
            tr(
                "透传本机网银盾、安全密钥或智能卡读卡器到虚拟机",
                "Pass through smart card readers and security keys",
            ),
            &mut p.smartcards,
        ),
        (
            Some(CmdPalette::RED),
            tr("USB 设备", "USB / PnP Devices"),
            tr(
                "高权限：允许虚拟机访问支持 RDP 重定向的即插即用 USB 外设",
                "Elevated: allow RDP redirection of Plug & Play USB devices",
            ),
            &mut p.usb_pnp,
        ),
        (
            Some(CmdPalette::RED),
            tr("摄像头", "Camera"),
            tr(
                "高隐私：将本机摄像头画面共享给虚拟机内的视频应用",
                "Privacy: share host webcam stream with guest video apps",
            ),
            &mut p.camera,
        ),
    ];
    for (dot, label, desc, val) in device_switches {
        compact_switch_row(
            ui,
            row_w,
            SettingRowMeta {
                label,
                hover_hint: desc,
                risk_dot: dot,
                show_divider: true,
            },
            val,
            hint,
        );
    }

    let kb_idx = match p.keyboard_hook {
        KeyboardHookMode::Local => 0,
        KeyboardHookMode::Remote => 1,
        KeyboardHookMode::FullScreenOnly => 2,
    };
    let kb_opts = [
        (tr("本机优先", "Local"), CmdPalette::GREEN),
        (tr("远程", "Remote"), CmdPalette::ACCENT_HOVER),
        (tr("全屏时远程", "Full Screen"), CmdPalette::GREEN),
    ];
    if let Some(new_idx) = compact_segmented_row(
        ui,
        "keyboard_hook",
        row_w,
        SettingRowMeta {
            label: tr("系统快捷键", "System Hotkeys"),
            hover_hint: tr(
                "控制 Win 键、Alt+Tab 等系统组合键由本机还是虚拟机响应",
                "Choose whether Win key and Alt+Tab apply locally or inside the VM",
            ),
            risk_dot: None,
            show_divider: false,
        },
        &kb_opts,
        kb_idx,
        hint,
    ) {
        p.keyboard_hook = match new_idx {
            0 => KeyboardHookMode::Local,
            1 => KeyboardHookMode::Remote,
            _ => KeyboardHookMode::FullScreenOnly,
        };
    }
}

/// 响应式开关组：宽屏 (>=460px) 两列并排，窄屏自动单列展开
fn render_responsive_switch_grid(
    ui: &mut egui::Ui,
    row_w: f32,
    items: &mut [(&'static str, &'static str, &mut bool)],
    divider_after_wide: bool,
    divider_after_last_narrow: bool,
    hint: &mut HintSlot,
) {
    if row_w >= 460.0 {
        let gap = 18.0_f32;
        let col_w = (row_w - gap) * 0.5;
        for pair in items.chunks_mut(2) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (lbl, desc, val) in pair.iter_mut() {
                    compact_mini_switch(ui, col_w, lbl, desc, val, hint);
                }
            });
        }
        if divider_after_wide {
            draw_hairline_divider(ui, row_w);
        }
    } else {
        let last_idx = items.len().saturating_sub(1);
        for (idx, (lbl, desc, val)) in items.iter_mut().enumerate() {
            let show_div = idx < last_idx || divider_after_last_narrow;
            compact_switch_row(
                ui,
                row_w,
                SettingRowMeta {
                    label: lbl,
                    hover_hint: desc,
                    risk_dot: None,
                    show_divider: show_div,
                },
                val,
                hint,
            );
        }
    }
}

/// 分页 3：画面（窗口/画质/流畅/网络，一屏全收）
fn render_tab_display(
    ui: &mut egui::Ui,
    row_w: f32,
    p: &mut RdpPreset,
    hint: &mut HintSlot,
) {
    let desk_full = p.desktop_fullscreen;
    let desk_opts = [
        (tr("窗口", "Windowed"), CmdPalette::ACCENT_HOVER),
        (tr("全屏", "Full Screen"), CmdPalette::ACCENT_HOVER),
    ];
    if let Some(new_idx) = compact_segmented_row(
        ui,
        "desktop_mode",
        row_w,
        SettingRowMeta {
            label: tr("完整桌面模式", "Desktop Mode"),
            hover_hint: tr(
                "仅影响「完整远程桌面」打开方式，不影响单应用 RemoteApp 窗口",
                "Applies to Full Remote Desktop sessions only (not single RemoteApp windows)",
            ),
            risk_dot: None,
            show_divider: desk_full,
        },
        &desk_opts,
        usize::from(desk_full),
        hint,
    ) {
        p.desktop_fullscreen = new_idx == 1;
    }

    if !p.desktop_fullscreen {
        render_desktop_resolution_bar(ui, row_w, p, hint);
    }

    let bpp_idx = match p.normalized_color_bpp() {
        16 => 2,
        24 => 1,
        _ => 0,
    };
    let bpp_opts = [
        (tr("32 位", "32-bit"), CmdPalette::ACCENT_HOVER),
        (tr("24 位", "24-bit"), CmdPalette::ACCENT_HOVER),
        (tr("16 位", "16-bit"), CmdPalette::AMBER),
    ];
    if let Some(new_idx) = compact_segmented_row(
        ui,
        "color_bpp",
        row_w,
        SettingRowMeta {
            label: tr("色彩深度", "Color Depth"),
            hover_hint: tr(
                "32 位色彩最细腻；老旧虚拟机或弱网环境可降为 16 位省流",
                "32-bit gives best quality; lower to 16-bit for legacy guests or low bandwidth",
            ),
            risk_dot: None,
            show_divider: true,
        },
        &bpp_opts,
        bpp_idx,
        hint,
    ) {
        p.color_bpp = match new_idx {
            0 => 32,
            1 => 24,
            _ => 16,
        };
    }

    let mut visual_switches = [
        (
            tr("字体平滑", "Font Smoothing"),
            tr(
                "开启 ClearType 抗锯齿，让文字边缘更锐利清晰",
                "Enable ClearType anti-aliasing for sharper text",
            ),
            &mut p.font_smoothing,
        ),
        (
            tr("窗口透明与阴影", "Window Effects"),
            tr(
                "启用 Windows DWM 桌面合成与窗口阴影效果",
                "Enable Windows DWM desktop composition and shadows",
            ),
            &mut p.desktop_composition,
        ),
        (
            tr("拖动时显示内容", "Show Window Drag"),
            tr(
                "拖动窗口时实时显示内容；关闭可减轻低配虚拟机负担",
                "Show window contents while dragging",
            ),
            &mut p.full_window_drag,
        ),
        (
            tr("界面动画", "Animations"),
            tr(
                "菜单淡入与窗口动效；关闭后点击响应更干脆跟手",
                "Menu fade and window animations; disable for snappier clicks",
            ),
            &mut p.menu_anims,
        ),
        (
            tr("画面缓存", "Bitmap Cache"),
            tr(
                "在本机缓存静态界面位图，减少重复绘制卡顿",
                "Cache static UI bitmaps locally to reduce redraw lag",
            ),
            &mut p.bitmap_cache,
        ),
        (
            tr("视频加速", "Video Accel"),
            tr(
                "启用 RDP 视频优化通道，提升动态画面与视频帧率",
                "Enable RDP video playback optimization for smoother motion",
            ),
            &mut p.video_playback,
        ),
    ];
    render_responsive_switch_grid(ui, row_w, &mut visual_switches, true, true, hint);

    let net_idx = match p.connection_profile {
        ConnectionProfile::Auto => 0,
        ConnectionProfile::Lan => 1,
        ConnectionProfile::LowBandwidth => 2,
    };
    let net_opts = [
        (tr("自动", "Auto"), CmdPalette::GREEN),
        (tr("局域网", "LAN"), CmdPalette::ACCENT_HOVER),
        (tr("低带宽", "Low BW"), CmdPalette::AMBER),
    ];
    if let Some(new_idx) = compact_segmented_row(
        ui,
        "conn_profile",
        row_w,
        SettingRowMeta {
            label: tr("网络模式", "Network Profile"),
            hover_hint: tr(
                "本机虚拟机直连推荐「局域网」；远程跨网或弱网可切换「低带宽」",
                "LAN is recommended for local VMware VMs; use Low BW over slow links",
            ),
            risk_dot: None,
            show_divider: true,
        },
        &net_opts,
        net_idx,
        hint,
    ) {
        p.connection_profile = match new_idx {
            0 => ConnectionProfile::Auto,
            1 => ConnectionProfile::Lan,
            _ => ConnectionProfile::LowBandwidth,
        };
    }

    let mut net_switches = [
        (
            tr("数据压缩", "Compression"),
            tr(
                "压缩传输数据降低带宽；本机 4K 直连关闭可略降 CPU 占用",
                "Compress RDP traffic; disable on local 4K for slightly lower CPU usage",
            ),
            &mut p.compression,
        ),
        (
            tr("断线重连", "Auto Reconnect"),
            tr(
                "网络短暂抖动或宿主机休眠唤醒后自动尝试恢复连接",
                "Automatically reconnect after brief network drops or host sleep",
            ),
            &mut p.auto_reconnect,
        ),
    ];
    render_responsive_switch_grid(ui, row_w, &mut net_switches, false, false, hint);
}

fn render_desktop_resolution_bar(
    ui: &mut egui::Ui,
    row_w: f32,
    p: &mut RdpPreset,
    hint: &mut HintSlot,
) {
    ui.add_space(4.0);
    let res_resp = ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(5.0, 4.0);
        ui.add_space(12.0);
        for (w, h, lbl) in [
            (1280u16, 720u16, "720p"),
            (1600, 900, "900p"),
            (1920, 1080, "1080p"),
            (2560, 1440, "2K"),
        ] {
            let act = p.desktop_width == w && p.desktop_height == h;
            if small_chip_toggle(ui, lbl, act, CmdPalette::ACCENT_HOVER).clicked() {
                p.desktop_width = w;
                p.desktop_height = h;
            }
        }
        ui.add(
            egui::DragValue::new(&mut p.desktop_width)
                .range(800..=3840)
                .speed(8)
                .prefix(tr("宽 ", "W ")),
        );
        ui.add(
            egui::DragValue::new(&mut p.desktop_height)
                .range(600..=2160)
                .speed(8)
                .prefix(tr("高 ", "H ")),
        );
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(tr("自适应缩放", "Smart Sizing"))
                .size(11.5)
                .color(CmdPalette::TEXT_2),
        );
        cmd_switch(ui, &mut p.smart_sizing, CmdPalette::ACCENT_HOVER);
    });
    if ui.rect_contains_pointer(res_resp.response.rect) {
        *hint = Some((
            tr(
                "设置完整桌面窗口默认尺寸；开启「自适应缩放」拖动窗口大小时画面自动贴合",
                "Default full desktop window size; Smart Sizing scales display dynamically on resize",
            ),
            None,
        ));
    }
    ui.add_space(6.0);
    draw_hairline_divider(ui, row_w);
}

/// 分页 4：高级（认证、兼容与自定义原生 RDP 指令）
fn render_tab_advanced(
    ui: &mut egui::Ui,
    row_w: f32,
    p: &mut RdpPreset,
    preset_ui: &mut PresetUiState,
    hint: &mut HintSlot,
) -> bool {
    let mut copied = false;

    compact_switch_row(
        ui,
        row_w,
        SettingRowMeta {
            label: tr("每次问密码", "Prompt Credentials"),
            hover_hint: tr(
                "每次连接强制弹出密码框，会覆盖单台虚拟机设置里的免密自动登录",
                "Always prompt for password on connect (overrides per-VM auto-login)",
            ),
            risk_dot: Some(CmdPalette::RED),
            show_divider: true,
        },
        &mut p.prompt_cred,
        hint,
    );

    let auth_idx = match p.auth_level {
        AuthLevelMode::NoWarn => 0,
        AuthLevelMode::Warn => 1,
        AuthLevelMode::Strict => 2,
    };
    let auth_opts = [
        (tr("免提示", "No Warn"), CmdPalette::GREEN),
        (tr("提醒", "Warn"), CmdPalette::AMBER),
        (tr("严格阻止", "Strict"), CmdPalette::RED),
    ];
    if let Some(new_idx) = compact_segmented_row(
        ui,
        "auth_level",
        row_w,
        SettingRowMeta {
            label: tr("证书校验", "Server Auth"),
            hover_hint: tr(
                "本地虚拟机默认用自签证书，推荐「免提示」；选「严格阻止」可能拒绝连接",
                "Local VMs use self-signed certs; 'No Warn' is recommended",
            ),
            risk_dot: Some(CmdPalette::RED),
            show_divider: true,
        },
        &auth_opts,
        auth_idx,
        hint,
    ) {
        p.auth_level = match new_idx {
            0 => AuthLevelMode::NoWarn,
            1 => AuthLevelMode::Warn,
            _ => AuthLevelMode::Strict,
        };
    }

    compact_switch_row(
        ui,
        row_w,
        SettingRowMeta {
            label: tr("NLA 加密登录", "NLA (CredSSP)"),
            hover_hint: tr(
                "启用网络级别身份验证 (CredSSP) 加密握手，强烈建议保持开启",
                "Enable Network Level Authentication (CredSSP); strongly recommended",
            ),
            risk_dot: Some(CmdPalette::RED),
            show_divider: true,
        },
        &mut p.enable_credssp,
        hint,
    );

    compact_switch_row(
        ui,
        row_w,
        SettingRowMeta {
            label: tr("Win7 兼容", "Win7 Compat Bypass"),
            hover_hint: tr(
                "跳过 RemoteApp 能力校验，Windows 7 虚拟机必开（对 Win10/11 无副作用）",
                "Bypass RemoteApp capability check (required for Windows 7 guests, safe on Win10/11)",
            ),
            risk_dot: None,
            show_divider: true,
        },
        &mut p.win7_caps_bypass,
        hint,
    );

    ui.add_space(7.0);
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(tr("自定义 RDP 参数", "Custom .rdp Lines"))
                .size(12.5)
                .color(CmdPalette::TEXT_1),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            let cp = text_link_btn(ui, tr("复制片段", "Copy"), CmdPalette::TEXT_2, 11.5);
            if cp.hovered() {
                *hint = Some((
                    tr(
                        "复制当前预设生成的全部 .rdp 参数到剪贴板",
                        "Copy generated .rdp directives for this preset to clipboard",
                    ),
                    None,
                ));
            }
            if cp.clicked() {
                let preview = preset_ui.cached_rdp_preview(p);
                ui.ctx().copy_text(preview.to_string());
                copied = true;
            }

            let pv = text_link_btn(
                ui,
                if preset_ui.show_rdp_preview {
                    tr("收起预览", "Hide Preview")
                } else {
                    tr("预览配置", "Preview")
                },
                CmdPalette::ACCENT_HOVER,
                11.5,
            );
            if pv.hovered() {
                *hint = Some((
                    tr(
                        "查看当前预设最终写入 .rdp 文件的完整参数",
                        "Inspect final .rdp directives generated by this preset",
                    ),
                    None,
                ));
            }
            if pv.clicked() {
                preset_ui.show_rdp_preview = !preset_ui.show_rdp_preview;
            }
        });
    });
    ui.add_space(5.0);
    let ed = ui.add(
        egui::TextEdit::multiline(&mut p.custom_rdp_lines)
            .font(egui::FontId::monospace(11.0))
            .desired_rows(2)
            .desired_width(row_w)
            .hint_text(hint_text(tr(
                "可选，每行一条标准 RDP 指令（如 selectedmonitors:s:0,1），支持 # 注释",
                "Optional standard RDP lines (e.g. selectedmonitors:s:0,1), # comments allowed",
            ))),
    );
    if ed.hovered() {
        *hint = Some((
            tr(
                "追加原生 Microsoft RDP 参数；核心地址与数字签名字段会自动保护",
                "Append native Microsoft RDP properties; reserved address & signature keys are protected",
            ),
            None,
        ));
    }

    if preset_ui.show_rdp_preview {
        ui.add_space(6.0);
        let preview = preset_ui.cached_rdp_preview(p);
        egui::Frame::none()
            .fill(CmdPalette::INPUT)
            .stroke(egui::Stroke::new(1.0_f32, CmdPalette::BORDER))
            .rounding(6.0_f32)
            .inner_margin(egui::Margin::same(8.0))
            .show(ui, |ui| {
                ui.set_width((row_w - 18.0).max(180.0));
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(preview)
                            .monospace()
                            .size(10.5)
                            .color(CmdPalette::TEXT_2),
                    )
                    .selectable(true)
                    .wrap(),
                );
            });
    }
    ui.add_space(6.0);

    copied
}

fn draw_bottom_dot_message(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    dot_col: egui::Color32,
    text: &str,
    text_col: egui::Color32,
) {
    ui.painter()
        .circle_filled(egui::pos2(rect.min.x + 4.0, rect.center().y), 2.5, dot_col);
    let tx = rect.min.x + 13.0;
    let clip = egui::Rect::from_min_max(egui::pos2(tx, rect.min.y), rect.max);
    let g = ui
        .painter()
        .layout_no_wrap(text.to_string(), egui::FontId::proportional(11.0), text_col);
    draw_galley_left_centered(
        &ui.painter().with_clip_rect(clip),
        tx,
        rect.center().y,
        g,
        text_col,
    );
}

/// 零抖动固定高度底栏（悬停显示选项说明；非悬停有风险时原地高亮并附一键收紧链接；常态显简介）
fn render_bottom_status_bar(
    ui: &mut egui::Ui,
    panel_w: f32,
    p: &mut RdpPreset,
    hovered_hint: HintSlot,
) {
    ui.add_space(4.0);
    draw_hairline_divider(ui, panel_w);

    let (rect, _) = ui.allocate_exact_size(egui::vec2(panel_w, 30.0), egui::Sense::hover());

    if let Some((msg, accent)) = hovered_hint {
        draw_bottom_dot_message(
            ui,
            rect,
            accent.unwrap_or(CmdPalette::ACCENT_HOVER),
            msg,
            CmdPalette::TEXT_2,
        );
        return;
    }

    let top_risk = p
        .collect_guardrails()
        .into_iter()
        .find(|g| matches!(g.level, GuardrailLevel::Danger | GuardrailLevel::Warn));

    if let Some(risk) = top_risk {
        let (accent, bg) = match risk.level {
            GuardrailLevel::Danger => (CmdPalette::RED, CmdPalette::RED_SOFT),
            _ => (CmdPalette::AMBER, CmdPalette::AMBER_SOFT),
        };
        let bar_rect = rect.shrink2(egui::vec2(0.0, 2.0));
        ui.painter().rect_filled(bar_rect, 5.0_f32, bg);
        ui.painter().rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(bar_rect.min.x, bar_rect.min.y + 3.0),
                egui::pos2(bar_rect.min.x + 2.5, bar_rect.max.y - 3.0),
            ),
            1.0_f32,
            accent,
        );

        let actions_w = if risk.quick_fix_disable_all_drives {
            138.0_f32
        } else {
            0.0_f32
        };
        let tx = bar_rect.min.x + 10.0;
        let clip = egui::Rect::from_min_max(
            egui::pos2(tx, bar_rect.min.y),
            egui::pos2(
                (bar_rect.max.x - actions_w - 6.0).max(tx + 40.0),
                bar_rect.max.y,
            ),
        );
        let g = ui.painter().layout_no_wrap(
            risk.message.into_owned(),
            egui::FontId::proportional(11.0),
            accent,
        );
        draw_galley_left_centered(
            &ui.painter().with_clip_rect(clip),
            tx,
            bar_rect.center().y,
            g,
            accent,
        );

        if risk.quick_fix_disable_all_drives {
            let act_r = egui::Rect::from_min_max(
                egui::pos2(bar_rect.max.x - actions_w, bar_rect.min.y),
                egui::pos2(bar_rect.max.x - 6.0, bar_rect.max.y),
            );
            let mut aui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(act_r)
                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
            );
            aui.spacing_mut().item_spacing.x = 10.0;
            if text_link_btn_strong(&mut aui, tr("仅共享 D:", "Only D:"), CmdPalette::TEXT_1, 11.0)
                .clicked()
            {
                apply_quick_fix_only_d_drive(p);
            }
            if text_link_btn_strong(&mut aui, tr("关闭共享", "Disable"), CmdPalette::GREEN, 11.0)
                .clicked()
            {
                p.drive_mode = DriveRedirectMode::Off;
            }
        }
        return;
    }

    let summary_text = preset_display_summary(p);
    let summary = if summary_text.trim().is_empty() {
        tr(
            "将鼠标移到任意选项上可查看说明；右键下拉框可管理预设",
            "Hover any option for details; right-click the preset menu to manage profiles",
        )
    } else {
        summary_text
    };
    draw_bottom_dot_message(ui, rect, CmdPalette::TEXT_3, summary, CmdPalette::TEXT_3);
}

/// 共享设置行外壳（悬停淡亮、风险圆点与左对齐文字标签）
fn compact_setting_row_shell(
    ui: &mut egui::Ui,
    row_w: f32,
    row_h: f32,
    font_size: f32,
    meta: &SettingRowMeta<'_>,
    hint_out: &mut HintSlot,
) -> egui::Rect {
    let (row_r, _) = ui.allocate_exact_size(egui::vec2(row_w, row_h), egui::Sense::hover());
    if ui.rect_contains_pointer(row_r) {
        ui.painter().rect_filled(
            row_r.shrink2(egui::vec2(0.0, 1.0)),
            5.0_f32,
            CmdPalette::ROW_HOVER_TINT,
        );
        *hint_out = Some((meta.hover_hint, meta.risk_dot));
    }

    let cy = row_r.center().y;
    let tx = if let Some(col) = meta.risk_dot {
        ui.painter()
            .circle_filled(egui::pos2(row_r.min.x + 4.0, cy), 2.8, col);
        row_r.min.x + 13.0
    } else {
        row_r.min.x + 2.0
    };
    let g = ui.painter().layout_no_wrap(
        meta.label.to_string(),
        egui::FontId::proportional(font_size),
        CmdPalette::TEXT_1,
    );
    draw_galley_left_centered(ui.painter(), tx, cy, g, CmdPalette::TEXT_1);
    row_r
}

/// 极简 34px 单行开关项
fn compact_switch_row(
    ui: &mut egui::Ui,
    row_w: f32,
    meta: SettingRowMeta<'_>,
    checked: &mut bool,
    hint_out: &mut HintSlot,
) {
    let row_r = compact_setting_row_shell(ui, row_w, 34.0, 12.5, &meta, hint_out);
    let right_r = egui::Rect::from_min_max(
        egui::pos2(row_r.max.x - 42.0, row_r.min.y),
        row_r.max,
    );
    let mut rui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(right_r)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    cmd_switch(&mut rui, checked, meta.risk_dot.unwrap_or(CmdPalette::ACCENT));

    if meta.show_divider {
        draw_hairline_divider(ui, row_w);
    }
}

/// 画面分页两列并排 30px 紧凑开关项
fn compact_mini_switch(
    ui: &mut egui::Ui,
    col_w: f32,
    label: &str,
    hover_hint: &'static str,
    checked: &mut bool,
    hint_out: &mut HintSlot,
) {
    let meta = SettingRowMeta {
        label,
        hover_hint,
        risk_dot: None,
        show_divider: false,
    };
    let row_r = compact_setting_row_shell(ui, col_w, 30.0, 12.0, &meta, hint_out);
    let right_r = egui::Rect::from_min_max(
        egui::pos2(row_r.max.x - 40.0, row_r.min.y),
        row_r.max,
    );
    let mut rui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(right_r)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    cmd_switch(&mut rui, checked, CmdPalette::ACCENT);
}

/// 极简 34px 单行分段选择项（窄屏自动温和折行）
fn compact_segmented_row(
    ui: &mut egui::Ui,
    id_salt: &str,
    row_w: f32,
    meta: SettingRowMeta<'_>,
    options: &[(&str, egui::Color32)],
    selected: usize,
    hint_out: &mut HintSlot,
) -> Option<usize> {
    let ctrl_w: f32 = 4.0
        + options
            .iter()
            .map(|(lbl, _)| {
                let char_w: f32 = lbl
                    .chars()
                    .map(|c| if c.is_ascii() { 7.0 } else { 12.0 })
                    .sum();
                (char_w + 16.0).max(46.0)
            })
            .sum::<f32>();

    let out = if row_w >= ctrl_w + 130.0 {
        let row_r = compact_setting_row_shell(ui, row_w, 34.0, 12.5, &meta, hint_out);
        let right_r = egui::Rect::from_min_max(
            egui::pos2(
                (row_r.max.x - ctrl_w - 8.0).max(row_r.min.x + 110.0),
                row_r.min.y,
            ),
            row_r.max,
        );
        let mut rui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(right_r)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        segmented_control(&mut rui, id_salt, options, selected)
    } else {
        let mut clicked = None;
        ui.add_space(5.0);
        let blk = ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.horizontal(|ui| {
                if let Some(col) = meta.risk_dot {
                    let (dr, _) =
                        ui.allocate_exact_size(egui::vec2(8.0, 16.0), egui::Sense::hover());
                    ui.painter().circle_filled(dr.center(), 2.8, col);
                }
                ui.label(
                    egui::RichText::new(meta.label)
                        .size(12.5)
                        .color(CmdPalette::TEXT_1),
                );
            });
            clicked = segmented_control(ui, id_salt, options, selected);
        });
        if ui.rect_contains_pointer(blk.response.rect) {
            *hint_out = Some((meta.hover_hint, meta.risk_dot));
        }
        ui.add_space(5.0);
        clicked
    };

    if meta.show_divider {
        draw_hairline_divider(ui, row_w);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::builtin_presets;

    #[test]
    fn test_inline_rename_commit_and_cancel() {
        let mut name = "修改后".to_string();
        let mut backup = Some("原始名".to_string());
        commit_inline_rename(&mut name, &mut backup, true);
        assert_eq!(name, "原始名");
        assert!(backup.is_none());

        let mut empty = "   ".to_string();
        let mut bak2 = Some("备份名".to_string());
        commit_inline_rename(&mut empty, &mut bak2, false);
        assert_eq!(empty, "备份名");

        let mut empty2 = "  ".to_string();
        let mut no_bak = None;
        commit_inline_rename(&mut empty2, &mut no_bak, false);
        assert_eq!(empty2, tr("未命名预设", "Untitled Preset"));

        let mut spaced = "  我的预设  ".to_string();
        let mut bak3 = Some("旧".to_string());
        commit_inline_rename(&mut spaced, &mut bak3, false);
        assert_eq!(spaced, "我的预设");
        assert!(bak3.is_none());
    }

    #[test]
    fn test_preset_delete_duplicate_restore_and_quick_fix() {
        let mut presets = builtin_presets();
        let mut sel = 2;

        // 复制内置预设为自定义
        let (dup_idx, dup_name) =
            duplicate_preset_at(&mut presets, 0, "custom_111".into()).unwrap();
        assert_eq!(dup_idx, 4);
        assert!(dup_name.ends_with(tr(" · 副本", " · Copy")));

        // 删除索引在 sel 之前的项，sel 应左移 1 位
        assert!(delete_preset_at(&mut presets, &mut sel, 1));
        assert_eq!(sel, 1);

        // 删除末项且 sel 越界时，sel 钳位至新末项
        let last_idx = presets.len() - 1;
        sel = last_idx;
        assert!(delete_preset_at(&mut presets, &mut sel, last_idx));
        assert_eq!(sel, presets.len() - 1);

        // 修改并还原内置预设
        presets[0].clipboard = false;
        assert!(is_modified_builtin_preset(&presets[0]));
        assert!(restore_builtin_preset_at(&mut presets, 0));
        assert!(!is_modified_builtin_preset(&presets[0]));

        // 仅保留 1 项时禁止删除
        presets.truncate(1);
        sel = 0;
        assert!(!delete_preset_at(&mut presets, &mut sel, 0));
        assert_eq!(presets.len(), 1);

        // 一键收紧：仅共享 D:
        let mut p = RdpPreset::default();
        p.drive_mode = DriveRedirectMode::All;
        apply_quick_fix_only_d_drive(&mut p);
        assert_eq!(p.drive_mode, DriveRedirectMode::Selected);
        assert_eq!(p.drive_letters, "D:");
    }
}
