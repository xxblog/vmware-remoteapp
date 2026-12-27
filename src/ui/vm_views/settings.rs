use crate::app::{ConfirmAction, LogLevel, VmSettingsDraft, VmSubView, VmraCompanionApp};
use crate::i18n::{preset_display_name, tr};
use crate::model::{
    IdlePowerAction, RdpPreset, VmRecord, MAX_IDLE_TIMEOUT_MINS, MIN_IDLE_TIMEOUT_MINS,
};
use crate::ui::theme::{
    card_frame, cmd_checkbox_with_label, cmd_dropdown, danger_btn, draw_galley_left_centered,
    draw_hairline_divider, draw_icon, ghost_icon_btn, hint_text, primary_btn, secondary_btn,
    segmented_control, text_link_btn, CmdIcon, CmdPalette, DropdownOption,
};
use crate::win_api;
use eframe::egui;
use std::path::Path;

fn apply_vm_settings_draft(vm: &mut VmRecord, draft: &VmSettingsDraft) -> Result<(), &'static str> {
    let trimmed_name = draft.name.trim();
    if trimmed_name.is_empty() {
        return Err(tr("显示名称不能为空", "Display name cannot be empty"));
    }
    vm.name = trimmed_name.to_string();
    vm.username = draft.username.trim().to_string();
    vm.password = draft.password.clone();
    vm.rdp_port = draft.rdp_port.max(1);
    vm.wake_timeout_secs = draft.wake_timeout_secs.clamp(15, 300);
    vm.preset_id = draft.preset_id.clone();
    vm.auto_inject_rdp_cred = draft.auto_inject_rdp_cred;
    vm.headless_wake = draft.headless_wake;
    vm.idle_auto_power = draft.idle_auto_power;
    vm.idle_timeout_mins = draft
        .idle_timeout_mins
        .clamp(MIN_IDLE_TIMEOUT_MINS, MAX_IDLE_TIMEOUT_MINS);
    vm.idle_power_action = draft.idle_power_action;
    Ok(())
}

enum VmSettingsAction {
    Save,
    SaveAndSync,
    Discard,
    ClearCredentials,
    RemoveVm,
    EditPreset(String),
    RevealVmxPath(String),
}

/// 单台虚拟机连接与凭据设置页（独立草稿 take 原地编辑 + DPAPI + 异步凭据清理）
pub fn ui_vm_settings(
    app: &mut VmraCompanionApp,
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    vm_id: &str,
) {
    let Some(vm_idx) = app.store.vms.iter().position(|v| v.id == vm_id) else {
        return;
    };

    let mut draft = app
        .vm_ui_mut(vm_id)
        .settings_draft
        .take()
        .unwrap_or_else(|| VmSettingsDraft::from_vm(&app.store.vms[vm_idx]));
    let mut show_plain = app.vm_ui_mut(vm_id).show_password_plain;
    let is_dirty = draft.is_dirty(&app.store.vms[vm_idx]);

    let mut action: Option<VmSettingsAction> = None;

    let scroll_w = ui.available_width();
    let stage_h = ui.available_height();
    egui::ScrollArea::vertical()
        .id_salt(("cmd_vm_settings_scroll", vm_id))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let full_w = (scroll_w - 4.0).max(320.0);
            ui.set_width(full_w);
            let top_y = ui.cursor().min.y;
            let card_w = (full_w - 38.0).max(260.0);

            card_frame(ui, card_w, egui::Margin::same(18.0), |ui| {
                ui_vm_settings_header(ui, card_w, is_dirty, &mut action);
                ui.add_space(10.0);

                let vm = &app.store.vms[vm_idx];
                let presets = &app.store.presets;
                ui_vm_settings_form_grid(
                    ui,
                    card_w,
                    vm,
                    presets,
                    &mut draft,
                    &mut show_plain,
                    &mut action,
                );

                ui.add_space(12.0);
                draw_hairline_divider(ui, ui.available_width());
                ui.add_space(12.0);

                let preset_prompts_cred = presets
                    .iter()
                    .find(|p| p.id == draft.preset_id)
                    .map(|p| p.prompt_cred)
                    .unwrap_or(false);
                ui.horizontal_wrapped(|ui| {
                    cmd_checkbox_with_label(
                        ui,
                        &mut draft.auto_inject_rdp_cred,
                        tr("启动应用时自动免密登录", "Auto-login when launching apps"),
                    );
                    if draft.auto_inject_rdp_cred && preset_prompts_cred {
                        ui.label(
                            egui::RichText::new(tr(
                                "当前预设已开启「每次问密码」，将覆盖免密",
                                "Current preset enables 'Prompt Credentials', overriding auto-login",
                            ))
                            .size(11.0)
                            .color(CmdPalette::AMBER),
                        );
                    }
                });

                ui.add_space(6.0);
                cmd_checkbox_with_label(
                    ui,
                    &mut draft.headless_wake,
                    tr(
                        "关机时后台静默启动虚拟机",
                        "Start powered-off VM silently in background",
                    ),
                );

                ui.add_space(6.0);
                cmd_checkbox_with_label(
                    ui,
                    &mut draft.idle_auto_power,
                    tr(
                        "空闲自动挂起 / 关机",
                        "Auto-suspend or shut down when idle",
                    ),
                );
                if draft.idle_auto_power {
                    ui.add_space(6.0);
                    ui.indent(("vm_idle_auto_power_indent", vm_id), |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            ui.label(
                                egui::RichText::new(tr("空闲超过", "After"))
                                    .size(12.0)
                                    .color(CmdPalette::TEXT_2),
                            );
                            ui.add(
                                egui::DragValue::new(&mut draft.idle_timeout_mins)
                                    .range(MIN_IDLE_TIMEOUT_MINS..=MAX_IDLE_TIMEOUT_MINS)
                                    .suffix(tr(" 分钟", " min"))
                                    .speed(1),
                            );
                            ui.add_space(10.0);
                            ui.label(
                                egui::RichText::new(tr("自动执行", "Action"))
                                    .size(12.0)
                                    .color(CmdPalette::TEXT_2),
                            );
                            let cur_idx = match draft.idle_power_action {
                                IdlePowerAction::Suspend => 0,
                                IdlePowerAction::Shutdown => 1,
                            };
                            if let Some(new_idx) = segmented_control(
                                ui,
                                "vm_idle_power_action_seg",
                                &[
                                    (tr("挂起", "Suspend"), CmdPalette::ACCENT_HOVER),
                                    (tr("关机", "Shut Down"), CmdPalette::AMBER),
                                ],
                                cur_idx,
                            ) {
                                draft.idle_power_action = if new_idx == 0 {
                                    IdlePowerAction::Suspend
                                } else {
                                    IdlePowerAction::Shutdown
                                };
                            }
                        });
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new(tr(
                                "关闭所有远程应用且未打开 VMware 窗口时开始计时（需保持软件在托盘运行）",
                                "Starts counting after all remote apps close and no VMware window is open (requires app running in tray)",
                            ))
                            .size(11.0)
                            .color(CmdPalette::TEXT_3),
                        );
                    });
                }

                if !vm.last_ip.trim().is_empty() {
                    ui.add_space(14.0);
                    if secondary_btn(
                        ui,
                        None,
                        tr("清理本机 RDP 凭据", "Clear Saved RDP Credentials"),
                        true,
                        false,
                    )
                    .on_hover_text(tr(
                        "删除宿主机 Windows 凭据管理器中保存的该机密码",
                        "Delete stored TERMSRV credentials for this VM from Windows Credential Manager",
                    ))
                    .clicked()
                    {
                        action = Some(VmSettingsAction::ClearCredentials);
                    }
                }
            });

            // 将「移除此虚拟机」危险操作锚定到设置页最底部，与常规配置区隔离防误触
            let used_h = (ui.cursor().min.y - top_y).max(0.0);
            let footer_h = 44.0_f32;
            let spacer_h = (stage_h - used_h - footer_h - 4.0).max(18.0);
            ui.add_space(spacer_h);

            draw_hairline_divider(ui, full_w);
            ui.add_space(10.0);
            ui.allocate_ui_with_layout(
                egui::vec2(full_w, 28.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.label(
                        egui::RichText::new(tr(
                            "移除仅从库中删除记录，不会删除虚拟机磁盘文件",
                            "Removing only deletes the library entry; VM disk files remain untouched",
                        ))
                        .size(11.5)
                        .color(CmdPalette::TEXT_3),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if danger_btn(
                            ui,
                            Some(CmdIcon::Trash),
                            tr("移除此虚拟机", "Remove VM"),
                            true,
                            false,
                        )
                        .clicked()
                        {
                            action = Some(VmSettingsAction::RemoveVm);
                        }
                    });
                },
            );
        });

    {
        let st = app.vm_ui_mut(vm_id);
        st.show_password_plain = show_plain;
        st.settings_draft = Some(draft);
    }

    let Some(act) = action else {
        return;
    };

    match act {
        VmSettingsAction::EditPreset(pid) => app.open_settings_for_preset(&pid),
        VmSettingsAction::RevealVmxPath(vmx_path) => {
            if let Err(err) = win_api::reveal_file_in_explorer(Path::new(&vmx_path)) {
                app.push_log(
                    LogLevel::Warn,
                    format!("{}: {}", tr("定位 VMX 文件失败", "Failed to reveal VMX"), err),
                );
            }
        }
        VmSettingsAction::Discard => {
            let fresh = VmSettingsDraft::from_vm(&app.store.vms[vm_idx]);
            app.vm_ui_mut(vm_id).settings_draft = Some(fresh);
            app.push_log(
                LogLevel::Info,
                tr("已放弃未保存的虚拟机设置更改", "Discarded unsaved VM settings"),
            );
        }
        VmSettingsAction::ClearCredentials => {
            let vm = app.store.vms[vm_idx].clone();
            app.clear_vm_rdp_credentials_async(vm, ctx.clone());
        }
        VmSettingsAction::RemoveVm => {
            let vm = &app.store.vms[vm_idx];
            app.confirm_dialog = Some(ConfirmAction::RemoveVm {
                vm_id: vm.id.clone(),
                vm_name: vm.name.clone(),
            });
        }
        VmSettingsAction::Save | VmSettingsAction::SaveAndSync => {
            let save_and_sync = matches!(act, VmSettingsAction::SaveAndSync);
            let res = if let Some(draft_ref) = app
                .vm_ui
                .get(vm_id)
                .and_then(|s| s.settings_draft.as_ref())
            {
                apply_vm_settings_draft(&mut app.store.vms[vm_idx], draft_ref)
            } else {
                Ok(())
            };
            if let Err(msg) = res {
                app.push_log(LogLevel::Warn, msg);
                return;
            }
            if app.save_store_checked() {
                let synced_draft = VmSettingsDraft::from_vm(&app.store.vms[vm_idx]);
                app.vm_ui_mut(vm_id).settings_draft = Some(synced_draft);
                app.set_subview(vm_id, VmSubView::Apps);
                if save_and_sync {
                    app.sync_published(ctx.clone());
                } else {
                    app.push_log(
                        LogLevel::Success,
                        tr("虚拟机配置已加密保存", "VM configuration encrypted and saved"),
                    );
                }
            }
        }
    }
}

fn ui_vm_settings_header(
    ui: &mut egui::Ui,
    card_w: f32,
    is_dirty: bool,
    action: &mut Option<VmSettingsAction>,
) {
    ui.allocate_ui_with_layout(
        egui::vec2(card_w, 30.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.label(
                egui::RichText::new(tr("连接与凭据", "Connection & Credentials"))
                    .size(14.0)
                    .strong()
                    .color(CmdPalette::TEXT_1),
            );
            if is_dirty {
                ui.label(
                    egui::RichText::new("*")
                        .size(15.5)
                        .strong()
                        .color(CmdPalette::AMBER),
                )
                .on_hover_text(tr("有未保存的修改", "Unsaved changes"));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if is_dirty {
                    if primary_btn(
                        ui,
                        Some(CmdIcon::Check),
                        tr("保存并同步", "Save & Sync"),
                        true,
                        false,
                    )
                    .clicked()
                    {
                        *action = Some(VmSettingsAction::SaveAndSync);
                    }
                    if secondary_btn(ui, None, tr("保存", "Save"), true, false).clicked() {
                        *action = Some(VmSettingsAction::Save);
                    }
                    if ghost_icon_btn(
                        ui,
                        CmdIcon::Undo,
                        tr("放弃未保存更改", "Discard changes"),
                        true,
                        false,
                    )
                    .clicked()
                    {
                        *action = Some(VmSettingsAction::Discard);
                    }
                }
            });
        },
    );
}

fn ui_vm_settings_form_grid(
    ui: &mut egui::Ui,
    card_w: f32,
    vm: &VmRecord,
    presets: &[RdpPreset],
    draft: &mut VmSettingsDraft,
    show_plain: &mut bool,
    action: &mut Option<VmSettingsAction>,
) {
    egui::Grid::new("cmd_vm_settings_grid")
        .num_columns(2)
        .spacing([18.0, 12.0])
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new(tr("显示名称", "Display Name")).color(CmdPalette::TEXT_2),
            );
            ui.add(egui::TextEdit::singleline(&mut draft.name).desired_width(260.0));
            ui.end_row();

            ui.label(
                egui::RichText::new(tr("管理员用户", "Admin User")).color(CmdPalette::TEXT_2),
            );
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut draft.username)
                        .hint_text(hint_text(tr(
                            "例如：Administrator",
                            "e.g. Administrator",
                        )))
                        .desired_width(220.0),
                );
                if draft.username.trim().is_empty() {
                    ui.label(
                        egui::RichText::new(tr("必填", "Required"))
                            .size(11.5)
                            .color(CmdPalette::AMBER),
                    );
                }
            });
            ui.end_row();

            ui.label(
                egui::RichText::new(tr("管理员密码", "Admin Password")).color(CmdPalette::TEXT_2),
            );
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut draft.password)
                        .password(!*show_plain)
                        .hint_text(hint_text(tr("本机加密保存", "Encrypted via DPAPI")))
                        .desired_width(220.0),
                );
                if !draft.password.is_empty() {
                    if secondary_btn(
                        ui,
                        None,
                        if *show_plain {
                            tr("隐藏", "Hide")
                        } else {
                            tr("显示", "Show")
                        },
                        true,
                        false,
                    )
                    .clicked()
                    {
                        *show_plain = !*show_plain;
                    }
                } else {
                    ui.label(
                        egui::RichText::new(tr(
                            "必填，用于扫描软件与自动登录",
                            "Required to scan apps & auto-login",
                        ))
                        .size(11.5)
                        .color(CmdPalette::AMBER),
                    )
                    .on_hover_text(tr(
                        "密码使用本机 Windows DPAPI 绑定当前系统账户加密存储，不会明文落盘",
                        "Encrypted per Windows user via DPAPI; never stored in plaintext",
                    ));
                }
            });
            ui.end_row();

            ui.label(
                egui::RichText::new(tr("RDP 端口 / 开机等待超时", "RDP Port / Boot Timeout"))
                    .color(CmdPalette::TEXT_2),
            );
            ui.horizontal(|ui| {
                ui.add(
                    egui::DragValue::new(&mut draft.rdp_port)
                        .range(1..=65535)
                        .speed(1),
                );
                ui.add_space(16.0);
                ui.label(
                    egui::RichText::new(tr("超时", "Timeout")).color(CmdPalette::TEXT_2),
                );
                ui.add(
                    egui::DragValue::new(&mut draft.wake_timeout_secs)
                        .range(15..=300)
                        .suffix(tr(" 秒", " s"))
                        .speed(1),
                );
            });
            ui.end_row();

            ui.label(
                egui::RichText::new(tr("连接预设", "RDP Preset")).color(CmdPalette::TEXT_2),
            );
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let cur_idx = presets
                    .iter()
                    .position(|p| p.id == draft.preset_id)
                    .unwrap_or(0);
                let cur_name = presets
                    .get(cur_idx)
                    .map(preset_display_name)
                    .unwrap_or(tr("默认", "Standard"));
                let cur_dot = presets
                    .get(cur_idx)
                    .and_then(|p| p.has_elevated_permissions().then_some(CmdPalette::AMBER));
                let dd_opts: Vec<DropdownOption<'_>> = presets
                    .iter()
                    .map(|p| DropdownOption {
                        label: preset_display_name(p),
                        dot_color: p.has_elevated_permissions().then_some(CmdPalette::AMBER),
                    })
                    .collect();
                let dd = cmd_dropdown(
                    ui,
                    "vm_settings_preset",
                    190.0,
                    cur_name,
                    cur_dot,
                    &dd_opts,
                    cur_idx,
                    None,
                );
                if let Some(idx) = dd.selected {
                    if let Some(p) = presets.get(idx) {
                        draft.preset_id = p.id.clone();
                    }
                }
                if text_link_btn(
                    ui,
                    tr("编辑预设", "Edit Preset"),
                    CmdPalette::ACCENT_HOVER,
                    12.0,
                )
                .clicked()
                {
                    *action = Some(VmSettingsAction::EditPreset(draft.preset_id.clone()));
                }
            });
            ui.end_row();

            ui.label(egui::RichText::new(tr("VMX 路径", "VMX Path")).color(CmdPalette::TEXT_2));
            {
                let max_box_w = (card_w - 150.0).max(240.0);
                let font_id = egui::FontId::monospace(11.5);
                let raw_text_w = ui
                    .painter()
                    .layout_no_wrap(vm.vmx_path.clone(), font_id.clone(), CmdPalette::TEXT_2)
                    .size()
                    .x;
                let left_pad = 8.0_f32;
                let right_icon_slot = 24.0_f32;
                let box_w = (raw_text_w + left_pad + right_icon_slot).min(max_box_w);
                let (rect, resp) =
                    ui.allocate_exact_size(egui::vec2(box_w, 26.0), egui::Sense::click());
                let resp = resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(format!(
                        "{}\n{}",
                        tr("点击打开文件所在位置", "Click to reveal in File Explorer"),
                        vm.vmx_path
                    ));
                let hovered = resp.hovered();
                if hovered {
                    ui.painter().rect_filled(
                        rect,
                        egui::Rounding::same(6.0),
                        CmdPalette::SURFACE_HOVER,
                    );
                }
                let text_col = if hovered {
                    CmdPalette::ACCENT_HOVER
                } else {
                    CmdPalette::TEXT_2
                };
                let text_w = (rect.width() - left_pad - right_icon_slot).max(40.0);
                let mut job = egui::text::LayoutJob::single_section(
                    vm.vmx_path.clone(),
                    egui::TextFormat::simple(font_id, text_col),
                );
                job.wrap = egui::text::TextWrapping::truncate_at_width(text_w);
                let galley = ui.fonts(|f| f.layout_job(job));
                let actual_text_w = galley.size().x;
                let text_x = rect.min.x + left_pad;
                let text_cy = rect.center().y;
                draw_galley_left_centered(ui.painter(), text_x, text_cy, galley, text_col);
                if hovered {
                    let ul_y = (text_cy + 7.5).min(rect.max.y - 2.0);
                    ui.painter().line_segment(
                        [
                            egui::pos2(text_x, ul_y),
                            egui::pos2(text_x + actual_text_w, ul_y),
                        ],
                        egui::Stroke::new(1.0_f32, CmdPalette::ACCENT_HOVER),
                    );
                    draw_icon(
                        ui.painter(),
                        egui::pos2(text_x + actual_text_w + 11.0, text_cy),
                        11.5,
                        CmdIcon::Shortcut,
                        CmdPalette::ACCENT_HOVER,
                    );
                }
                if resp.clicked() {
                    *action = Some(VmSettingsAction::RevealVmxPath(vm.vmx_path.clone()));
                }
            }
            ui.end_row();
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_apply_vm_settings_draft_validation_and_clamping() {
        let mut vm = VmRecord::from_vmx("Win10".into(), r"D:\w10.vmx".into(), "Win10".into());
        let mut draft = VmSettingsDraft::from_vm(&vm);
        draft.name = "   ".into();
        assert!(apply_vm_settings_draft(&mut vm, &draft).is_err());

        draft.name = "  Win10-办公  ".into();
        draft.username = "  Admin  ".into();
        draft.rdp_port = 0;
        draft.wake_timeout_secs = 999;
        draft.idle_auto_power = true;
        draft.idle_timeout_mins = 0;
        draft.idle_power_action = IdlePowerAction::Shutdown;
        assert!(apply_vm_settings_draft(&mut vm, &draft).is_ok());
        assert_eq!(vm.name, "Win10-办公");
        assert_eq!(vm.username, "Admin");
        assert_eq!(vm.rdp_port, 1);
        assert_eq!(vm.wake_timeout_secs, 300);
        assert!(vm.idle_auto_power);
        assert_eq!(vm.idle_timeout_mins, MIN_IDLE_TIMEOUT_MINS);
        assert_eq!(vm.idle_power_action, IdlePowerAction::Shutdown);

        draft.idle_timeout_mins = 999;
        assert!(apply_vm_settings_draft(&mut vm, &draft).is_ok());
        assert_eq!(vm.idle_timeout_mins, MAX_IDLE_TIMEOUT_MINS);
    }
}
