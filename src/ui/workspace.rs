use crate::app::{ActiveTab, LogLevel, SettingsDraft, VmraCompanionApp};
use crate::i18n::{self, tr, AppLanguage};
use crate::model::{
    builtin_presets, builtin_presets_ref, effective_vm_badge_text_parts, RdpPreset, VmRecord,
};
use crate::ui::presets::ui_rdp_presets_card;
use crate::ui::theme::{
    card_frame, cmd_dropdown, cmd_switch, draw_galley_centered, draw_hairline_divider, draw_icon,
    draw_shimmer_bar, ghost_icon_btn, hint_text, meta_badge, primary_btn, secondary_btn,
    segmented_control, state_colors, status_pill, text_link_btn, workspace_header, CmdIcon,
    CmdPalette, DropdownOption,
};
use crate::updater::{UpdateUiState, GITHUB_RELEASES_URL};
use crate::{rdp_engine, vmware_bridge, win_api};
use eframe::egui;
use std::path::Path;

const MANUAL_VM_OS_CHOICES: &[&str] = &["Win11", "Win10", "Win7", "WinServer"];

/// 共享工作区顶部 54px 栏头（左侧图标+标题+自定义装饰，右侧操作区）
fn draw_workspace_header(
    ui: &mut egui::Ui,
    icon: CmdIcon,
    title: &str,
    left_extra: impl FnOnce(&mut egui::Ui),
    right_actions: impl FnOnce(&mut egui::Ui),
) {
    workspace_header(ui, |ui| {
        let (ir, _) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::hover());
        draw_icon(
            ui.painter(),
            ir.center(),
            15.5,
            icon,
            CmdPalette::ACCENT_HOVER,
        );
        ui.label(
            egui::RichText::new(title)
                .size(15.0)
                .strong()
                .color(CmdPalette::TEXT_1),
        );
        left_extra(ui);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), right_actions);
    });
}

/// 添加虚拟机工作区（手动指定 .vmx + 本机 VMware 自动发现列表）
pub fn ui_add_vm_workspace(app: &mut VmraCompanionApp, ctx: &egui::Context, ui: &mut egui::Ui) {
    let scanning = app.is_global_busy();

    draw_workspace_header(
        ui,
        CmdIcon::Plus,
        tr("添加虚拟机", "Add Virtual Machine"),
        |_| {},
        |ui| {
            if secondary_btn(ui, Some(CmdIcon::Close), tr("返回", "Back"), true, false).clicked() {
                app.active_tab = ActiveTab::AllApps;
                app.persist_ui_prefs();
            }
        },
    );

    egui::Frame::none()
        .inner_margin(egui::Margin::same(20.0))
        .show(ui, |ui| {
            let full_w = (ui.available_width() - 4.0).max(320.0);
            let card_inner_w = (full_w - 38.0).max(260.0);
            egui::ScrollArea::vertical()
                .id_salt("cmd_add_vm_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_width(full_w);
                    ui_manual_add_vm_card(app, ui, card_inner_w);
                    ui.add_space(16.0);
                    ui_discovered_vms_card(app, ctx, ui, card_inner_w, scanning);
                });
        });
}

fn ui_manual_add_vm_card(app: &mut VmraCompanionApp, ui: &mut egui::Ui, card_inner_w: f32) {
    card_frame(ui, card_inner_w, egui::Margin::same(18.0), |ui| {
        ui.label(
            egui::RichText::new(tr("手动添加 .vmx", "Add .vmx Manually"))
                .size(14.0)
                .strong()
                .color(CmdPalette::TEXT_1),
        );
        ui.add_space(12.0);

        egui::Grid::new("cmd_manual_add_vm_grid")
            .num_columns(2)
            .spacing([14.0, 10.0])
            .show(ui, |ui| {
                ui.label(
                    egui::RichText::new(tr("VMX 文件", "VMX File")).color(CmdPalette::TEXT_2),
                );
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut app.manual_vm.vmx_path)
                            .hint_text(hint_text(tr(
                                "例如：D:\\VMs\\Win10\\Win10.vmx",
                                "e.g. D:\\VMs\\Win10\\Win10.vmx",
                            )))
                            .desired_width(360.0),
                    );
                    if secondary_btn(ui, None, tr("浏览", "Browse"), true, false).clicked() {
                        if let Some(p) = win_api::pick_file_dialog(
                            tr("选择 VMware 虚拟机配置文件 (.vmx)", "Select VMware VM (.vmx)"),
                            tr("VMware 虚拟机", "VMware Virtual Machine"),
                            &["vmx"],
                        ) {
                            let s = p.to_string_lossy().to_string();
                            let (detected_name, detected_os, is_win) =
                                vmware_bridge::probe_vmx_metadata(&s);
                            if app.manual_vm.name.trim().is_empty() {
                                app.manual_vm.name = detected_name;
                            }
                            if is_win {
                                app.manual_vm.os_label = detected_os;
                            } else {
                                app.push_log(
                                    LogLevel::Warn,
                                    if i18n::is_en() {
                                        format!(
                                            "Detected guest OS '{}'; RemoteApp only supports Windows guests",
                                            detected_os
                                        )
                                    } else {
                                        format!(
                                            "该虚拟机识别为「{}」，RemoteApp 仅支持 Windows 系统",
                                            detected_os
                                        )
                                    },
                                );
                            }
                            app.manual_vm.vmx_path = s;
                        }
                    }
                });
                ui.end_row();

                ui.label(
                    egui::RichText::new(tr("显示名称", "Display Name")).color(CmdPalette::TEXT_2),
                );
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut app.manual_vm.name)
                            .hint_text(hint_text(tr("例如：Win10-办公机", "e.g. Win10-Work")))
                            .desired_width(210.0),
                    );
                    ui.add_space(4.0);
                    let cur_os_idx = MANUAL_VM_OS_CHOICES
                        .iter()
                        .position(|&s| s == app.manual_vm.os_label)
                        .unwrap_or(1);
                    let os_opts = [
                        DropdownOption {
                            label: MANUAL_VM_OS_CHOICES[0],
                            dot_color: None,
                        },
                        DropdownOption {
                            label: MANUAL_VM_OS_CHOICES[1],
                            dot_color: None,
                        },
                        DropdownOption {
                            label: MANUAL_VM_OS_CHOICES[2],
                            dot_color: None,
                        },
                        DropdownOption {
                            label: MANUAL_VM_OS_CHOICES[3],
                            dot_color: None,
                        },
                    ];
                    let os_dd = cmd_dropdown(
                        ui,
                        "manual_add_vm_os",
                        116.0,
                        &app.manual_vm.os_label,
                        None,
                        &os_opts,
                        cur_os_idx,
                        None,
                    );
                    if let Some(i) = os_dd.selected {
                        app.manual_vm.os_label = MANUAL_VM_OS_CHOICES[i].to_string();
                    }
                });
                ui.end_row();

                ui.label(
                    egui::RichText::new(tr("管理员凭据", "Admin Login")).color(CmdPalette::TEXT_2),
                );
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut app.manual_vm.username)
                            .hint_text(hint_text(tr(
                                "用户名（如 Administrator）",
                                "Username (e.g. Administrator)",
                            )))
                            .desired_width(180.0),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut app.manual_vm.password)
                            .password(true)
                            .hint_text(hint_text(tr(
                                "密码（本机加密保存）",
                                "Password (encrypted via DPAPI)",
                            )))
                            .desired_width(200.0),
                    );
                });
                ui.end_row();
            });

        ui.add_space(14.0);
        let can_add = !app.manual_vm.vmx_path.trim().is_empty();
        if primary_btn(
            ui,
            Some(CmdIcon::Plus),
            tr("添加到虚拟机库", "Add to Library"),
            can_add,
            false,
        )
        .clicked()
        {
            let vmx = app.manual_vm.vmx_path.trim().to_string();
            if vmx.is_empty() || !Path::new(&vmx).exists() {
                app.push_log(
                    LogLevel::Warn,
                    tr(
                        "请先选择一个存在的 .vmx 配置文件路径",
                        "Please select an existing .vmx configuration file",
                    ),
                );
            } else {
                let name = if app.manual_vm.name.trim().is_empty() {
                    vmware_bridge::probe_vmx_metadata(&vmx).0
                } else {
                    app.manual_vm.name.trim().to_string()
                };
                let mut rec = VmRecord::from_vmx(name, vmx, app.manual_vm.os_label.clone());
                rec.username = app.manual_vm.username.trim().to_string();
                rec.password = app.manual_vm.password.clone();
                app.add_vm_to_library(rec);
                app.manual_vm.reset_after_add();
            }
        }
    });
}

fn ui_discovered_vms_card(
    app: &mut VmraCompanionApp,
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    card_inner_w: f32,
    scanning: bool,
) {
    let mut req_scan_local = false;
    let mut add_idx: Option<usize> = None;

    card_frame(ui, card_inner_w, egui::Margin::same(18.0), |ui| {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(tr("本机 VMware 自动发现", "Local VMware Auto-Discovery"))
                    .size(14.0)
                    .strong()
                    .color(CmdPalette::TEXT_1),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if secondary_btn(
                    ui,
                    Some(CmdIcon::Sync),
                    tr("重新扫描", "Rescan"),
                    !scanning,
                    false,
                )
                .clicked()
                {
                    req_scan_local = true;
                }
            });
        });
        ui.add_space(10.0);

        if app.scanned_cache.is_empty() {
            if scanning {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(15.0).color(CmdPalette::ACCENT));
                    ui.label(
                        egui::RichText::new(tr(
                            "正在扫描本机 VMware 清单...",
                            "Scanning local VMware inventory...",
                        ))
                        .color(CmdPalette::TEXT_2),
                    );
                });
            } else {
                ui.label(
                    egui::RichText::new(tr(
                        "尚未扫描到本机虚拟机，请点击右上角「重新扫描」开始探测。",
                        "No local VMs discovered yet. Click \"Rescan\" at the top right to detect.",
                    ))
                    .color(CmdPalette::TEXT_3),
                );
            }
            return;
        }

        for (idx, s) in app.scanned_cache.iter().enumerate() {
            let in_lib = app.is_vmx_in_library(&s.vmx_path);
            let (st_fg, st_bg) = state_colors(s.run_state);
            let mono = effective_vm_badge_text_parts("", &s.name, &s.os_label);

            egui::Frame::none()
                .fill(CmdPalette::CANVAS)
                .stroke(egui::Stroke::new(1.0_f32, CmdPalette::BORDER))
                .rounding(8.0_f32)
                .inner_margin(egui::Margin::symmetric(12.0, 9.0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let (br, _) =
                            ui.allocate_exact_size(egui::vec2(34.0, 34.0), egui::Sense::hover());
                        ui.painter().rect(
                            br,
                            egui::Rounding::same(8.0),
                            CmdPalette::SURFACE,
                            egui::Stroke::new(1.0_f32, CmdPalette::BORDER),
                        );
                        let mono_galley = ui.painter().layout_no_wrap(
                            mono,
                            egui::FontId::monospace(10.5),
                            CmdPalette::TEXT_2,
                        );
                        draw_galley_centered(ui.painter(), br, mono_galley, CmdPalette::TEXT_2);

                        ui.add_space(6.0);
                        ui.vertical(|ui| {
                            ui.set_max_width((ui.available_width() - 140.0).max(150.0));
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.horizontal_wrapped(|ui| {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&s.name)
                                            .size(13.0)
                                            .strong()
                                            .color(CmdPalette::TEXT_1),
                                    )
                                    .truncate(),
                                );
                                meta_badge(
                                    ui,
                                    &s.os_label,
                                    if s.is_windows {
                                        CmdPalette::TEXT_2
                                    } else {
                                        CmdPalette::AMBER
                                    },
                                    if s.is_windows {
                                        CmdPalette::SURFACE
                                    } else {
                                        CmdPalette::AMBER_SOFT
                                    },
                                );
                                status_pill(ui, s.run_state.label(), st_fg, st_bg);
                            });
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(&s.vmx_path)
                                        .monospace()
                                        .size(10.5)
                                        .color(CmdPalette::TEXT_3),
                                )
                                .truncate(),
                            );
                        });

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if in_lib {
                                status_pill(
                                    ui,
                                    tr("已在库中", "In Library"),
                                    CmdPalette::GREEN,
                                    CmdPalette::GREEN_SOFT,
                                );
                            } else if !s.is_windows {
                                ui.label(
                                    egui::RichText::new(tr("非 Windows", "Non-Windows"))
                                        .size(11.5)
                                        .color(CmdPalette::TEXT_3),
                                );
                            } else if primary_btn(
                                ui,
                                Some(CmdIcon::Plus),
                                tr("添加到库", "Add"),
                                true,
                                false,
                            )
                            .clicked()
                            {
                                add_idx = Some(idx);
                            }
                        });
                    });
                });
            ui.add_space(6.0);
        }
    });

    if let Some(idx) = add_idx {
        if let Some(s) = app.scanned_cache.get(idx).cloned() {
            let mut rec = VmRecord::from_vmx(s.name, s.vmx_path, s.os_label);
            rec.last_ip = s.guest_ip;
            app.add_vm_to_library(rec);
        }
    }
    if req_scan_local {
        app.scan_local_vms(ctx.clone(), false);
    }
}

fn has_any_builtin_preset_modified(presets: &[RdpPreset]) -> bool {
    builtin_presets_ref().iter().any(|factory| {
        presets
            .iter()
            .find(|p| p.id == factory.id)
            .map(|cur| cur != factory)
            .unwrap_or(true)
    })
}

fn restore_builtin_presets_in_draft(presets: &mut Vec<RdpPreset>) {
    for def in builtin_presets() {
        if let Some(ex) = presets.iter_mut().find(|p| p.id == def.id) {
            *ex = def;
        } else {
            presets.insert(0, def);
        }
    }
}

fn clean_presets_before_save(presets: Vec<RdpPreset>) -> Vec<RdpPreset> {
    presets
        .into_iter()
        .map(|mut p| {
            if p.name.trim().is_empty() {
                p.name = tr("未命名预设", "Untitled Preset").into();
            }
            p
        })
        .collect()
}

fn format_short_fingerprint(sha1: &str) -> String {
    let trimmed = sha1.trim();
    let prefix = tr("证书指纹", "Cert Thumbprint");
    if trimmed.is_ascii() && trimmed.len() >= 16 {
        format!(
            "{} {}…{}",
            prefix,
            &trimmed[..10],
            &trimmed[trimmed.len() - 6..]
        )
    } else {
        format!("{} {}", prefix, trimmed)
    }
}

/// 全局设置中心：RDP 预设管理 + 语言/托盘与开机自启 + 自动签名免弹窗 + vmrun.exe 工具路径
pub fn ui_global_settings_workspace(
    app: &mut VmraCompanionApp,
    ctx: &egui::Context,
    ui: &mut egui::Ui,
) {
    let mut draft = app
        .settings_draft
        .take()
        .unwrap_or_else(|| SettingsDraft::from_store(&app.store));
    if draft.presets.is_empty() {
        draft.presets = builtin_presets();
    }
    if app.preset_ui.selected_idx >= draft.presets.len() {
        app.preset_ui.selected_idx = 0;
    }

    let is_dirty = draft.is_dirty(&app.store);
    let any_builtin_modified = has_any_builtin_preset_modified(&draft.presets);
    let mut save_req = false;
    let mut discard_req = false;
    let mut redetect_req = false;
    let mut restore_defaults = false;

    draw_workspace_header(
        ui,
        CmdIcon::Settings,
        tr("设置", "Settings"),
        |ui| {
            if is_dirty {
                ui.label(
                    egui::RichText::new("*")
                        .size(16.0)
                        .strong()
                        .color(CmdPalette::AMBER),
                )
                .on_hover_text(tr("有未保存的更改", "Unsaved changes"));
            }
        },
        |ui| {
            if secondary_btn(ui, Some(CmdIcon::Close), tr("返回", "Back"), true, false).clicked() {
                app.active_tab = ActiveTab::AllApps;
                app.persist_ui_prefs();
            }
            if is_dirty {
                if primary_btn(
                    ui,
                    Some(CmdIcon::Check),
                    tr("保存设置", "Save Settings"),
                    true,
                    false,
                )
                .clicked()
                {
                    save_req = true;
                }
                if ghost_icon_btn(
                    ui,
                    CmdIcon::Undo,
                    tr("放弃未保存更改", "Discard unsaved changes"),
                    true,
                    false,
                )
                .clicked()
                {
                    discard_req = true;
                }
            }
            if any_builtin_modified
                && secondary_btn(
                    ui,
                    Some(CmdIcon::Restart),
                    tr("恢复默认", "Restore Defaults"),
                    true,
                    false,
                )
                .on_hover_text(tr(
                    "将已修改的内置预设恢复为出厂推荐值（保留自定义预设）",
                    "Reset modified built-in presets to factory defaults (keeps custom presets)",
                ))
                .clicked()
            {
                restore_defaults = true;
            }
        },
    );

    if restore_defaults {
        restore_builtin_presets_in_draft(&mut draft.presets);
    }

    egui::Frame::none()
        .inner_margin(egui::Margin::same(20.0))
        .show(ui, |ui| {
            let full_w = (ui.available_width() - 4.0).max(320.0);
            let card_inner_w = (full_w - 38.0).max(260.0);
            egui::ScrollArea::vertical()
                .id_salt("cmd_global_settings_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_width(full_w);

                    // 1. 常规偏好置顶（语言、托盘、开机自启，最常调节无需滚屏）
                    ui_tray_autostart_card(app, ctx, ui, card_inner_w);

                    // 2. RDP 连接体验预设（默认紧凑摘要，点「展开配置」按需展开四分页细调）
                    ui.add_space(12.0);
                    if ui_rdp_presets_card(app, ui, card_inner_w, &mut draft) {
                        app.push_log(
                            LogLevel::Info,
                            tr(
                                "已复制当前预设的 RDP 参数预览片段到剪贴板",
                                "Copied RDP parameter preview snippet to clipboard",
                            ),
                        );
                    }

                    // 3. 自动签名免弹窗
                    ui.add_space(12.0);
                    ui_rdp_signing_card(app, ctx, ui, card_inner_w);

                    // 4. VMware 工具路径
                    ui.add_space(12.0);
                    if ui_vmrun_path_card(app, ui, card_inner_w, &mut draft) {
                        redetect_req = true;
                    }

                    // 5. 极简关于 & GitHub 底栏（唯一更新入口）
                    ui.add_space(12.0);
                    ui_about_card(app, ctx, ui, card_inner_w);
                    if app.scroll_settings_to_about_frames > 0 {
                        let bottom_anchor = egui::Rect::from_min_size(
                            ui.cursor().min,
                            egui::vec2(1.0, 4.0),
                        );
                        ui.scroll_to_rect(bottom_anchor, Some(egui::Align::BOTTOM));
                        app.scroll_settings_to_about_frames -= 1;
                        if app.scroll_settings_to_about_frames > 0 {
                            ctx.request_repaint();
                        }
                    }
                });
        });

    if discard_req {
        app.settings_draft = Some(SettingsDraft::from_store(&app.store));
        app.refresh_vmrun_detect_cache_async(app.store.custom_vmrun_path.clone(), ctx.clone());
        app.push_log(
            LogLevel::Info,
            tr("已放弃未保存的全局配置更改", "Discarded unsaved global settings"),
        );
    } else if save_req {
        app.store.presets = clean_presets_before_save(draft.presets);
        app.store.custom_vmrun_path = draft.custom_vmrun_path.trim().to_string();
        app.refresh_vmrun_detect_cache_async(app.store.custom_vmrun_path.clone(), ctx.clone());
        if app.save_store_checked() {
            app.settings_draft = Some(SettingsDraft::from_store(&app.store));
            app.push_log(
                LogLevel::Success,
                tr("全局预设与工具路径已保存", "Global presets and tool path saved"),
            );
        }
    } else {
        if redetect_req {
            app.refresh_vmrun_detect_cache_async(draft.custom_vmrun_path.clone(), ctx.clone());
        }
        app.settings_draft = Some(draft);
    }
}

fn ui_tray_autostart_card(
    app: &mut VmraCompanionApp,
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    card_inner_w: f32,
) {
    let mut req_lang_change: Option<AppLanguage> = None;
    let mut req_tray_toggle: Option<bool> = None;
    let mut req_autostart_toggle: Option<bool> = None;
    let mut req_autostart_silent_toggle: Option<bool> = None;
    let mut req_auto_update_toggle: Option<bool> = None;
    let mut req_auto_tray_refresh_toggle: Option<bool> = None;
    let cur_lang = app.store.language;
    let tray_on = app.store.minimize_to_tray;
    let autostart_on = app.store.autostart_enabled;
    let autostart_silent = app.store.autostart_silent;
    let auto_check_updates = app.store.auto_check_updates;
    let auto_refresh_guest_tray = app.store.auto_refresh_guest_tray;

    card_frame(
        ui,
        card_inner_w,
        egui::Margin::symmetric(16.0, 14.0),
        |ui| {
            // 0) 界面显示语言（支持跟随系统 / 简体中文 / English，即时生效）
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(tr("界面语言 / Language", "Language / 界面语言"))
                        .size(14.0)
                        .strong()
                        .color(CmdPalette::TEXT_1),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let lang_idx = match cur_lang {
                        AppLanguage::Auto => 0,
                        AppLanguage::ZhCn => 1,
                        AppLanguage::EnUs => 2,
                    };
                    if let Some(new_idx) = segmented_control(
                        ui,
                        "app_language_seg",
                        &[
                            (tr("跟随系统", "System"), CmdPalette::ACCENT_HOVER),
                            ("简体中文", CmdPalette::ACCENT_HOVER),
                            ("English", CmdPalette::ACCENT_HOVER),
                        ],
                        lang_idx,
                    ) {
                        req_lang_change = Some(match new_idx {
                            0 => AppLanguage::Auto,
                            1 => AppLanguage::ZhCn,
                            _ => AppLanguage::EnUs,
                        });
                    }
                });
            });
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(tr(
                    "实时切换主界面、托盘菜单与桌面快捷方式启动界面语言，无需重启",
                    "Instantly switches UI, tray menu, and desktop shortcut launcher language without restarting",
                ))
                .size(11.5)
                .color(CmdPalette::TEXT_3),
            );

            ui.add_space(10.0);
            draw_hairline_divider(ui, card_inner_w);
            ui.add_space(10.0);

            // 1) 最小化到系统托盘
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(tr(
                        "最小化到系统托盘",
                        "Minimize to System Tray",
                    ))
                    .size(14.0)
                    .strong()
                    .color(CmdPalette::TEXT_1),
                )
                .on_hover_text(tr(
                    "开启后在 Windows 任务栏右下角常驻托盘图标：左键快速唤出主窗口，右键直接启动收藏应用、打开完整桌面或控制虚拟机电源；点击主窗口关闭（×）时收进托盘后台运行。",
                    "Keep a tray icon in the Windows notification area: left-click to restore, right-click to launch pinned apps or control VM power; closing the window hides it to tray.",
                ));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut sw = tray_on;
                    if cmd_switch(ui, &mut sw, CmdPalette::GREEN).clicked() {
                        req_tray_toggle = Some(sw);
                    }
                });
            });
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(tr(
                    "常驻系统托盘，右键可快速启动收藏应用与控制虚拟机，关闭窗口时收进托盘后台运行",
                    "Right-click the tray icon to launch pinned apps and manage VMs; closing hides to tray",
                ))
                .size(11.5)
                .color(CmdPalette::TEXT_3),
            );

            ui.add_space(10.0);
            draw_hairline_divider(ui, card_inner_w);
            ui.add_space(10.0);

            // 2) 开机自动启动持久化
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(tr("开机自动启动", "Launch at Windows Startup"))
                        .size(14.0)
                        .strong()
                        .color(CmdPalette::TEXT_1),
                )
                .on_hover_text(tr(
                    "持久化写入当前用户 Windows 启动项（HKCU\\...\\Run），无需管理员权限；移动程序目录后下次运行会自动校准启动路径。",
                    "Writes to HKCU\\...\\Run without admin privileges; automatically updates the path if you move the executable.",
                ));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut sw = autostart_on;
                    if cmd_switch(ui, &mut sw, CmdPalette::GREEN).clicked() {
                        req_autostart_toggle = Some(sw);
                    }
                });
            });
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(tr(
                    "随 Windows 登录自动启动（写入当前用户启动项，无需管理员权限）",
                    "Start automatically on Windows sign-in (current user startup entry, no UAC required)",
                ))
                .size(11.5)
                .color(CmdPalette::TEXT_3),
            );

            // 3) 仅在同时开启系统托盘与开机自启时展示：静默进入托盘子项
            if tray_on && autostart_on {
                ui.add_space(10.0);
                draw_hairline_divider(ui, card_inner_w);
                ui.add_space(10.0);

                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(tr(
                            "开机自启时静默进入托盘",
                            "Start Silently in System Tray",
                        ))
                        .size(13.0)
                        .color(CmdPalette::TEXT_1),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let mut sw = autostart_silent;
                        if cmd_switch(ui, &mut sw, CmdPalette::ACCENT).clicked() {
                            req_autostart_silent_toggle = Some(sw);
                        }
                    });
                });
                ui.add_space(3.0);
                ui.label(
                    egui::RichText::new(tr(
                        "开机登录时直接隐身驻留系统托盘，不弹出主窗口",
                        "Stay hidden in the system tray on startup without popping up the main window",
                    ))
                    .size(11.5)
                    .color(CmdPalette::TEXT_3),
                );
            }

            ui.add_space(10.0);
            draw_hairline_divider(ui, card_inner_w);
            ui.add_space(10.0);

            // 4) 启动时自动检查更新（24h 节流，仅提示不静默下载）
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(tr(
                        "启动时自动检查更新",
                        "Check for Updates at Startup",
                    ))
                    .size(14.0)
                    .strong()
                    .color(CmdPalette::TEXT_1),
                )
                .on_hover_text(tr(
                    "正常打开主窗口时每天最多向 GitHub Releases 检查一次新版本；发现后仅在设置入口温和提示，绝不静默下载或强制更新。",
                    "Checks GitHub Releases at most once every 24 hours when opening the main window. Notifies gently in Settings without silently downloading.",
                ));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut sw = auto_check_updates;
                    if cmd_switch(ui, &mut sw, CmdPalette::GREEN).clicked() {
                        req_auto_update_toggle = Some(sw);
                    }
                });
            });
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(tr(
                    "每天最多向 GitHub 检查一次新版本，发现后仅提示，不自动下载",
                    "Checks GitHub Releases up to once a day; notifies only, never auto-downloads",
                ))
                .size(11.5)
                .color(CmdPalette::TEXT_3),
            );

            ui.add_space(10.0);
            draw_hairline_divider(ui, card_inner_w);
            ui.add_space(10.0);

            // 5) 同步虚拟机托盘图标（默认关闭）
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(tr(
                        "同步虚拟机托盘图标",
                        "Sync Guest Tray Icons",
                    ))
                    .size(14.0)
                    .strong()
                    .color(CmdPalette::TEXT_1),
                )
                .on_hover_text(tr(
                    "RemoteApp 模式下虚拟机不会启动桌面进程，部分常驻托盘的应用首次打开可能不会出现在宿主机右下角；开启后会在建立连接后 60 秒内自动刷新托盘区，断开连接后自动停止。",
                    "In RemoteApp mode the guest desktop does not start, so some tray apps may not show host tray icons on first launch. When enabled, automatically refreshes the guest tray within 60s after connecting and stops automatically when disconnected.",
                ));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut sw = auto_refresh_guest_tray;
                    if cmd_switch(ui, &mut sw, CmdPalette::GREEN).clicked() {
                        req_auto_tray_refresh_toggle = Some(sw);
                    }
                });
            });
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(tr(
                    "因 RemoteApp 不启动虚拟机桌面，部分驻留托盘的应用可能不显示图标；开启后启动应用时会自动刷新托盘区使其正常同步（虚拟机内杀软可能误报）",
                    "RemoteApp skips the guest desktop, so some tray apps may miss their icons; when enabled, refreshes the guest tray on launch to sync them (guest antivirus may flag it)",
                ))
                .size(11.5)
                .color(CmdPalette::TEXT_3),
            );
        },
    );

    if let Some(lang) = req_lang_change {
        app.set_app_language(lang);
    }
    if let Some(en) = req_tray_toggle {
        app.set_minimize_to_tray(ctx, en);
    }
    if let Some(en) = req_autostart_toggle {
        app.set_autostart_enabled(en);
    }
    if let Some(en) = req_autostart_silent_toggle {
        app.set_autostart_silent(en);
    }
    if let Some(en) = req_auto_update_toggle {
        app.set_auto_check_updates(en);
    }
    if let Some(en) = req_auto_tray_refresh_toggle {
        app.set_auto_refresh_guest_tray(en);
    }
}

fn ui_rdp_signing_card(
    app: &mut VmraCompanionApp,
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    card_inner_w: f32,
) {
    let sign_busy = app.is_global_busy();
    let sign_on = app.store.rdp_sign_enabled;
    let has_cert = rdp_engine::is_valid_sha1_hex(&app.store.rdp_sign_sha1);
    let mut req_enable_fresh = false;
    let mut req_resume = false;
    let mut req_disable = false;
    let mut req_uninstall = false;

    card_frame(
        ui,
        card_inner_w,
        egui::Margin::symmetric(16.0, 14.0),
        |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(tr(
                        "隐藏连接安全警告（自动签名）",
                        "Hide RDP Security Warning (Auto-Sign)",
                    ))
                        .size(14.0)
                        .strong()
                        .color(CmdPalette::TEXT_1),
                )
                .on_hover_text(tr(
                    "开启后会在本机生成不可导出的专属自签证书并请求一次管理员授权加入受信任发布者，随后启动应用自动签名消除系统警告；外部未知 .rdp 仍受系统拦截。",
                    "Generates a non-exportable local self-signed certificate and trusts it via one-time UAC prompt, automatically signing generated .rdp files to eliminate the 'Unknown Publisher' dialog.",
                ));
                if sign_busy {
                    ui.add(
                        egui::Spinner::new()
                            .size(13.0)
                            .color(CmdPalette::ACCENT_HOVER),
                    );
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut sw = sign_on;
                    let resp = ui
                        .add_enabled_ui(!sign_busy, |ui| {
                            cmd_switch(ui, &mut sw, CmdPalette::GREEN)
                        })
                        .inner;
                    if resp.clicked() && !sign_busy {
                        if sw {
                            if has_cert {
                                req_resume = true;
                            } else {
                                req_enable_fresh = true;
                            }
                        } else {
                            req_disable = true;
                        }
                    }
                });
            });
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(tr(
                    "使用本机自签证书自动签名 .rdp 启动文件，消除系统「未知发布者」安全弹窗",
                    "Signs generated .rdp files with a local self-signed certificate to suppress Windows security warnings",
                ))
                .size(11.5)
                .color(CmdPalette::TEXT_3),
            );

            if has_cert {
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    let short_fp = format_short_fingerprint(&app.store.rdp_sign_sha1);
                    ui.label(
                        egui::RichText::new(short_fp)
                            .monospace()
                            .size(11.0)
                            .color(if sign_on {
                                CmdPalette::GREEN
                            } else {
                                CmdPalette::TEXT_3
                            }),
                    )
                    .on_hover_ui(|ui| {
                        ui.label(format!(
                            "{}: {}",
                            tr("完整 SHA-1 指纹", "Full SHA-1 Thumbprint"),
                            app.store.rdp_sign_sha1
                        ));
                    });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 12.0;
                        let uninstall_resp = ui
                            .add_enabled_ui(!sign_busy, |ui| {
                                text_link_btn(
                                    ui,
                                    tr("卸载证书", "Uninstall Cert"),
                                    CmdPalette::RED,
                                    11.5,
                                )
                            })
                            .inner
                            .on_hover_text(tr(
                                "彻底删除本机自签证书与系统受信任记录",
                                "Remove local self-signed certificate and system trust registry entries",
                            ));
                        if uninstall_resp.clicked() && !sign_busy {
                            req_uninstall = true;
                        }
                        let retrusted_resp = ui
                            .add_enabled_ui(!sign_busy, |ui| {
                                text_link_btn(
                                    ui,
                                    tr("重新信任", "Re-trust"),
                                    CmdPalette::TEXT_2,
                                    11.5,
                                )
                            })
                            .inner
                            .on_hover_text(tr(
                                "重新验证证书并写入系统受信任发布者",
                                "Re-verify certificate and update system trusted publisher store",
                            ));
                        if retrusted_resp.clicked() && !sign_busy {
                            req_enable_fresh = true;
                        }
                    });
                });
            }
        },
    );

    if req_enable_fresh {
        app.enable_rdp_signing(ctx.clone());
    } else if req_resume {
        app.resume_rdp_signing();
    } else if req_disable {
        app.disable_rdp_signing();
    } else if req_uninstall {
        app.uninstall_rdp_signing(ctx.clone());
    }
}

fn ui_vmrun_path_card(
    app: &mut VmraCompanionApp,
    ui: &mut egui::Ui,
    card_inner_w: f32,
    draft: &mut SettingsDraft,
) -> bool {
    let mut redetect_req = false;
    let show_vmrun_edit =
        app.vmrun_editing_path || (app.vmrun_detect_ready && app.cached_vmrun_detect.is_none());

    card_frame(
        ui,
        card_inner_w,
        egui::Margin::symmetric(16.0, 14.0),
        |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(tr(
                        "VMware 安装路径 (vmrun.exe)",
                        "VMware Install Path (vmrun.exe)",
                    ))
                    .size(14.0)
                    .strong()
                    .color(CmdPalette::TEXT_1),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    if app.cached_vmrun_detect.is_some()
                        && text_link_btn(
                            ui,
                            if show_vmrun_edit {
                                tr("收起", "Collapse")
                            } else {
                                tr("更改路径", "Change Path")
                            },
                            CmdPalette::ACCENT_HOVER,
                            11.5,
                        )
                        .clicked()
                    {
                        app.vmrun_editing_path = !app.vmrun_editing_path;
                    }
                    if text_link_btn(ui, tr("重新检测", "Detect"), CmdPalette::TEXT_2, 11.5)
                        .clicked()
                    {
                        redetect_req = true;
                    }
                });
            });
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(tr(
                    "用于控制虚拟机开关机、挂起及扫描内部软件；通常会自动识别，仅在 VMware 装在非默认位置时需手动指定",
                    "Used to start/suspend VMs and scan guest apps; auto-detected by default—only change if VMware is in a custom location",
                ))
                .size(11.5)
                .color(CmdPalette::TEXT_3),
            );
            ui.add_space(6.0);
            let has_vix_warn = app.cached_vmrun_warning.is_some();
            let detecting = !app.vmrun_detect_ready && app.cached_vmrun_detect.is_none();
            let (dot_color, text_color) = if detecting {
                (CmdPalette::TEXT_3, CmdPalette::TEXT_3)
            } else if app.cached_vmrun_detect.is_some() && !has_vix_warn {
                (CmdPalette::GREEN, CmdPalette::TEXT_2)
            } else {
                (CmdPalette::AMBER, CmdPalette::AMBER)
            };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let (dr, _) =
                    ui.allocate_exact_size(egui::vec2(7.0, 15.0), egui::Sense::hover());
                ui.painter().circle_filled(dr.center(), 2.8, dot_color);
                let status = if detecting {
                    tr("正在检测 VMware 安装路径...", "Detecting VMware installation...").into()
                } else {
                    match app.cached_vmrun_detect {
                        Some((ref p, drv)) => {
                            let drv_label = match drv {
                                "ws" => "VMware Workstation",
                                "player" => "VMware Player",
                                other => other,
                            };
                            format!("{} · {}", drv_label, p)
                        }
                        None => tr(
                            "未自动检测到 vmrun.exe，请手动指定路径",
                            "vmrun.exe not found automatically; please specify its path",
                        )
                        .into(),
                    }
                };
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(status)
                            .monospace()
                            .size(11.0)
                            .color(text_color),
                    )
                    .truncate(),
                );
            });
            if let Some(ref warn) = app.cached_vmrun_warning {
                ui.add_space(5.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(warn)
                            .size(11.5)
                            .color(CmdPalette::AMBER),
                    )
                    .wrap(),
                );
            }

            if show_vmrun_edit {
                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    let edit_resp = ui.add(
                        egui::TextEdit::singleline(&mut draft.custom_vmrun_path)
                            .hint_text(hint_text(tr(
                                "留空则自动从注册表和默认目录检测",
                                "Leave empty to auto-detect from registry and default install paths",
                            )))
                            .desired_width(360.0),
                    );
                    if edit_resp.lost_focus() {
                        redetect_req = true;
                    }
                    if secondary_btn(ui, None, tr("浏览", "Browse"), true, false).clicked() {
                        if let Some(p) = win_api::pick_file_dialog(
                            tr("选择 VMware vmrun.exe", "Select VMware vmrun.exe"),
                            tr("可执行程序", "Executable"),
                            &["exe"],
                        ) {
                            draft.custom_vmrun_path = p.to_string_lossy().to_string();
                            redetect_req = true;
                        }
                    }
                });
            }
        },
    );

    redetect_req
}

const GITHUB_REPO_URL: &str = "https://github.com/xxblog/vmware-remoteapp";

fn format_update_bytes(bytes: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    const KB: f64 = 1024.0;
    if bytes == 0 {
        "0 KB".to_string()
    } else if bytes as f64 >= MB {
        format!("{:.1} MB", bytes as f64 / MB)
    } else {
        format!("{:.0} KB", (bytes as f64 / KB).max(1.0))
    }
}

/// 轻量格式化 GitHub Release Markdown 更新说明（去除生硬 `###` 符号，直接平铺展示避免嵌套滚动条）
fn render_compact_release_notes(ui: &mut egui::Ui, notes: &str) {
    const MAX_VISIBLE_LINES: usize = 16;
    ui.spacing_mut().item_spacing.y = 4.0;
    let mut shown = 0usize;
    let mut truncated = false;
    for raw_line in notes.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            if shown > 0 {
                ui.add_space(4.0);
            }
            continue;
        }
        if shown >= MAX_VISIBLE_LINES {
            truncated = true;
            break;
        }
        let heading = line
            .strip_prefix("### ")
            .or_else(|| line.strip_prefix("## "))
            .or_else(|| line.strip_prefix("# "));
        if let Some(h) = heading {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(h.trim())
                        .size(12.0)
                        .strong()
                        .color(CmdPalette::TEXT_1),
                )
                .wrap(),
            );
        } else if let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(format!("• {}", item.trim()))
                        .size(12.0)
                        .color(CmdPalette::TEXT_2),
                )
                .wrap(),
            );
        } else {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(line)
                        .size(12.0)
                        .color(CmdPalette::TEXT_2),
                )
                .wrap(),
            );
        }
        shown += 1;
    }
    if truncated {
        ui.add_space(2.0);
        ui.label(
            egui::RichText::new(tr(
                "… 更多改动请点击右上角「网页查看 ↗」",
                "… See full notes via \"Release Notes ↗\"",
            ))
            .size(11.5)
            .color(CmdPalette::TEXT_3),
        );
    }
}

fn ui_about_card(
    app: &mut VmraCompanionApp,
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    card_inner_w: f32,
) {
    let brand_tex = app.brand_icon_texture_id(ctx);
    let update_state = app.update_state.clone();
    let update_busy = matches!(
        update_state,
        UpdateUiState::Checking
            | UpdateUiState::Downloading { .. }
            | UpdateUiState::Verifying { .. }
    );
    let mut open_url: Option<String> = None;
    let mut open_data_dir = false;
    let mut req_check_update = false;
    let mut req_start_download = false;
    let mut req_cancel_download = false;
    let mut req_skip_update = false;

    card_frame(
        ui,
        card_inner_w,
        egui::Margin::symmetric(16.0, 13.0),
        |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                ui.image(egui::load::SizedTexture::new(brand_tex, [32.0, 32.0]));

                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 7.0;
                        ui.label(
                            egui::RichText::new("VMware RemoteApp Studio")
                                .size(13.5)
                                .strong()
                                .color(CmdPalette::TEXT_1),
                        );
                        meta_badge(
                            ui,
                            concat!("v", env!("CARGO_PKG_VERSION")),
                            CmdPalette::TEXT_2,
                            CmdPalette::CANVAS,
                        );
                    });
                    ui.label(
                        egui::RichText::new(tr(
                            "MIT 开源协议 · 轻量级 VMware 融合模式工具",
                            "MIT License · Lightweight VMware Unity alternative",
                        ))
                        .size(11.5)
                        .color(CmdPalette::TEXT_3),
                    );
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 14.0;
                    if text_link_btn(
                        ui,
                        tr("GitHub ↗", "GitHub ↗"),
                        CmdPalette::ACCENT_HOVER,
                        12.0,
                    )
                    .on_hover_text(GITHUB_REPO_URL)
                    .clicked()
                    {
                        open_url = Some(GITHUB_REPO_URL.to_string());
                    }
                    let check_col = if update_busy {
                        CmdPalette::TEXT_3
                    } else {
                        CmdPalette::TEXT_2
                    };
                    let check_resp = ui
                        .add_enabled_ui(!update_busy, |ui| {
                            text_link_btn(
                                ui,
                                tr("检查更新", "Check Updates"),
                                check_col,
                                12.0,
                            )
                        })
                        .inner
                        .on_hover_text(tr(
                            "从 GitHub Releases 检查最新版本并支持应用内安全校验更新",
                            "Check GitHub Releases for a newer version with SHA-256 verified update",
                        ));
                    if check_resp.clicked() && !update_busy {
                        req_check_update = true;
                    }
                    if text_link_btn(
                        ui,
                        tr("数据目录", "Data Folder"),
                        CmdPalette::TEXT_2,
                        12.0,
                    )
                    .on_hover_text(tr(
                        "在资源管理器中打开配置与图标存储目录",
                        "Open local configuration and icon storage folder",
                    ))
                    .clicked()
                    {
                        open_data_dir = true;
                    }
                });
            });

            if !matches!(update_state, UpdateUiState::Idle) {
                ui.add_space(10.0);
                draw_hairline_divider(ui, card_inner_w);
                ui.add_space(10.0);

                egui::Frame::none()
                    .fill(CmdPalette::CANVAS)
                    .stroke(egui::Stroke::new(1.0_f32, CmdPalette::BORDER))
                    .rounding(8.0_f32)
                    .inner_margin(egui::Margin::symmetric(12.0, 9.0))
                    .show(ui, |ui| {
                        ui.set_width((card_inner_w - 26.0).max(200.0));
                        match &update_state {
                            UpdateUiState::Idle => {}
                            UpdateUiState::Checking => {
                                ui.horizontal(|ui| {
                                    ui.add(
                                        egui::Spinner::new()
                                            .size(13.0)
                                            .color(CmdPalette::ACCENT_HOVER),
                                    );
                                    ui.label(
                                        egui::RichText::new(tr(
                                            "正在向 GitHub Releases 检查最新版本...",
                                            "Checking GitHub Releases for updates...",
                                        ))
                                        .size(12.0)
                                        .color(CmdPalette::TEXT_2),
                                    );
                                });
                            }
                            UpdateUiState::UpToDate => {
                                ui.horizontal(|ui| {
                                    let (dr, _) = ui.allocate_exact_size(
                                        egui::vec2(7.0, 14.0),
                                        egui::Sense::hover(),
                                    );
                                    ui.painter().circle_filled(
                                        dr.center(),
                                        2.8,
                                        CmdPalette::GREEN,
                                    );
                                    ui.label(
                                        egui::RichText::new(if i18n::is_en() {
                                            format!(
                                                "You're up to date (v{})",
                                                env!("CARGO_PKG_VERSION")
                                            )
                                        } else {
                                            format!(
                                                "当前已是最新版本（v{}）",
                                                env!("CARGO_PKG_VERSION")
                                            )
                                        })
                                        .size(12.0)
                                        .color(CmdPalette::TEXT_2),
                                    );
                                });
                            }
                            UpdateUiState::Available(info) => {
                                ui.horizontal(|ui| {
                                    meta_badge(
                                        ui,
                                        &if i18n::is_en() {
                                            format!("New v{}", info.version)
                                        } else {
                                            format!("新版本 v{}", info.version)
                                        },
                                        CmdPalette::ACCENT_HOVER,
                                        CmdPalette::SURFACE_FOCUS,
                                    );
                                    if info.exe_size > 0 {
                                        ui.label(
                                            egui::RichText::new(format_update_bytes(info.exe_size))
                                                .monospace()
                                                .size(11.0)
                                                .color(CmdPalette::TEXT_3),
                                        );
                                    }
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 10.0;
                                            if primary_btn(
                                                ui,
                                                None,
                                                tr("立即更新", "Update Now"),
                                                true,
                                                false,
                                            )
                                            .clicked()
                                            {
                                                req_start_download = true;
                                            }
                                            if text_link_btn(
                                                ui,
                                                tr("忽略此版本", "Skip"),
                                                CmdPalette::TEXT_3,
                                                11.5,
                                            )
                                            .clicked()
                                            {
                                                req_skip_update = true;
                                            }
                                            if text_link_btn(
                                                ui,
                                                tr("网页查看 ↗", "Release Notes ↗"),
                                                CmdPalette::TEXT_2,
                                                11.5,
                                            )
                                            .on_hover_text(&info.html_url)
                                            .clicked()
                                            {
                                                open_url = Some(info.html_url.clone());
                                            }
                                        },
                                    );
                                });
                                if !info.release_notes.is_empty() {
                                    ui.add_space(8.0);
                                    render_compact_release_notes(ui, &info.release_notes);
                                }
                            }
                            UpdateUiState::Downloading {
                                info,
                                downloaded,
                                total,
                            } => {
                                ui.horizontal(|ui| {
                                    ui.add(
                                        egui::Spinner::new()
                                            .size(13.0)
                                            .color(CmdPalette::ACCENT_HOVER),
                                    );
                                    let prog_txt = if *total > 0 {
                                        let pct = ((*downloaded as f64 / *total as f64) * 100.0)
                                            .clamp(0.0, 100.0);
                                        if i18n::is_en() {
                                            format!(
                                                "Downloading v{} · {} / {} ({:.0}%)",
                                                info.version,
                                                format_update_bytes(*downloaded),
                                                format_update_bytes(*total),
                                                pct
                                            )
                                        } else {
                                            format!(
                                                "正在下载 v{} · {} / {} ({:.0}%)",
                                                info.version,
                                                format_update_bytes(*downloaded),
                                                format_update_bytes(*total),
                                                pct
                                            )
                                        }
                                    } else if i18n::is_en() {
                                        format!(
                                            "Downloading v{} · {}",
                                            info.version,
                                            format_update_bytes(*downloaded)
                                        )
                                    } else {
                                        format!(
                                            "正在下载 v{} · {}",
                                            info.version,
                                            format_update_bytes(*downloaded)
                                        )
                                    };
                                    ui.label(
                                        egui::RichText::new(prog_txt)
                                            .size(12.0)
                                            .color(CmdPalette::TEXT_1),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if text_link_btn(
                                                ui,
                                                tr("取消", "Cancel"),
                                                CmdPalette::TEXT_2,
                                                11.5,
                                            )
                                            .clicked()
                                            {
                                                req_cancel_download = true;
                                            }
                                        },
                                    );
                                });
                                ui.add_space(7.0);
                                let bar_w = ui.available_width();
                                let (bar_r, _) = ui.allocate_exact_size(
                                    egui::vec2(bar_w, 4.0),
                                    egui::Sense::hover(),
                                );
                                if *total > 0 {
                                    let frac = (*downloaded as f32 / *total as f32).clamp(0.0, 1.0);
                                    ui.painter().rect_filled(
                                        bar_r,
                                        egui::Rounding::same(2.0),
                                        CmdPalette::BORDER,
                                    );
                                    if frac > 0.0 {
                                        let fill_r = egui::Rect::from_min_size(
                                            bar_r.min,
                                            egui::vec2((bar_r.width() * frac).max(4.0), bar_r.height()),
                                        );
                                        ui.painter().rect_filled(
                                            fill_r,
                                            egui::Rounding::same(2.0),
                                            CmdPalette::ACCENT,
                                        );
                                    }
                                } else {
                                    draw_shimmer_bar(ui, bar_r, true);
                                }
                            }
                            UpdateUiState::Verifying { info } => {
                                ui.horizontal(|ui| {
                                    ui.add(
                                        egui::Spinner::new()
                                            .size(13.0)
                                            .color(CmdPalette::ACCENT_HOVER),
                                    );
                                    ui.label(
                                        egui::RichText::new(if i18n::is_en() {
                                            format!(
                                                "Verifying SHA-256 and restarting into v{}...",
                                                info.version
                                            )
                                        } else {
                                            format!(
                                                "正在校验 SHA-256 并热更新重启至 v{}...",
                                                info.version
                                            )
                                        })
                                        .size(12.0)
                                        .color(CmdPalette::TEXT_1),
                                    );
                                });
                            }
                            UpdateUiState::Error(msg) => {
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::TOP),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 12.0;
                                        if text_link_btn(
                                            ui,
                                            tr("手动下载 ↗", "Manual Download ↗"),
                                            CmdPalette::TEXT_2,
                                            11.5,
                                        )
                                        .on_hover_text(GITHUB_RELEASES_URL)
                                        .clicked()
                                        {
                                            open_url = Some(GITHUB_RELEASES_URL.to_string());
                                        }
                                        if text_link_btn(
                                            ui,
                                            tr("重试", "Retry"),
                                            CmdPalette::ACCENT_HOVER,
                                            11.5,
                                        )
                                        .clicked()
                                        {
                                            req_check_update = true;
                                        }
                                        ui.with_layout(
                                            egui::Layout::top_down(egui::Align::LEFT),
                                            |ui| {
                                                ui.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(msg)
                                                            .size(11.5)
                                                            .color(CmdPalette::AMBER),
                                                    )
                                                    .wrap(),
                                                );
                                            },
                                        );
                                    },
                                );
                            }
                        }
                    });
            }
        },
    );

    if req_check_update {
        app.check_for_updates(ctx.clone(), true);
    } else if req_start_download {
        app.start_update_download(ctx.clone());
    } else if req_cancel_download {
        app.cancel_update_download();
    } else if req_skip_update {
        app.skip_available_update();
    }

    if let Some(url) = open_url {
        let safe_url = if crate::updater::is_safe_github_web_url(&url) {
            url.as_str()
        } else {
            GITHUB_RELEASES_URL
        };
        if let Err(e) = win_api::open_external_url(safe_url) {
            app.push_log(
                LogLevel::Error,
                if i18n::is_en() {
                    format!("Failed to open browser: {}", e)
                } else {
                    format!("无法打开浏览器链接：{}", e)
                },
            );
        }
    }
    if open_data_dir {
        let dir = crate::store::data_root_dir();
        if let Err(e) = win_api::open_folder_in_explorer(&dir) {
            app.push_log(
                LogLevel::Error,
                if i18n::is_en() {
                    format!("Failed to open data folder: {}", e)
                } else {
                    format!("无法打开数据目录：{}", e)
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_builtin_preset_modification_and_restore() {
        let mut list = builtin_presets();
        assert!(!has_any_builtin_preset_modified(&list));

        // 添加自定义预设不应被误判为内置预设被改
        let mut custom = RdpPreset::default();
        custom.id = "custom_1".into();
        custom.name = "自定义".into();
        list.push(custom);
        assert!(!has_any_builtin_preset_modified(&list));

        // 修改内置预设
        list[0].clipboard = false;
        assert!(has_any_builtin_preset_modified(&list));

        // 恢复默认：内置还原且自定义保留
        restore_builtin_presets_in_draft(&mut list);
        assert!(!has_any_builtin_preset_modified(&list));
        assert!(list.iter().any(|p| p.id == "custom_1"));

        // 缺失一个内置预设时，也会被检测到并补回
        list.retain(|p| p.id != "win7_fast");
        assert!(has_any_builtin_preset_modified(&list));
        restore_builtin_presets_in_draft(&mut list);
        assert!(!has_any_builtin_preset_modified(&list));
    }

    #[test]
    fn test_clean_presets_before_save_and_short_fingerprint() {
        let mut p1 = RdpPreset::default();
        p1.id = "a".into();
        p1.name = "   ".into();
        let mut p2 = RdpPreset::default();
        p2.id = "b".into();
        p2.name = "办公".into();
        let cleaned = clean_presets_before_save(vec![p1, p2]);
        assert_eq!(cleaned[0].name, tr("未命名预设", "Untitled Preset"));
        assert_eq!(cleaned[1].name, "办公");

        let sha1 = "0123456789ABCDEF0123456789ABCDEF01234567";
        let fp = format_short_fingerprint(sha1);
        assert!(fp.ends_with("0123456789…234567"));
        assert!(format_short_fingerprint("SHORT").ends_with("SHORT"));
    }
}
