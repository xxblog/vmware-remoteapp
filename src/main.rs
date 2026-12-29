#![windows_subsystem = "windows"]

mod app;
mod i18n;
mod idle_monitor;
mod model;
mod proc_util;
mod rdp_engine;
mod store;
mod tray;
mod tray_menu;
mod ui;
mod updater;
mod vmware_bridge;
mod win_api;

use app::VmraCompanionApp;
use eframe::egui;
use i18n::tr;
use model::{now_unix_secs, AppStore, PublishedApp, VmRecord};
use std::fs::OpenOptions;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use ui::theme::{
    apply_command_theme, attach_command_window_cloak, draw_app_placeholder_icon, draw_icon,
    draw_shimmer_bar, generate_window_icon, load_png_texture, primary_btn, secondary_btn, CmdIcon,
    CmdPalette,
};
use win_api::{
    activate_existing_window_by_title, set_current_process_aumid, SingleInstanceGuard,
    StartupWindowCloak,
};

const MAIN_WINDOW_TITLE: &str = "VMware RemoteApp Studio";
const MAIN_AUMID: &str = "VMwareRemoteApp.Studio.Main";
const MAIN_SINGLETON_MUTEX: &str = r"Local\VMwareRemoteAppStudio_MainSingleton";
const MAX_CRASH_LOG_BYTES: u64 = 512 * 1024;
/// 约定退出码：表示子进程已完成启动错误诊断/静默退场，外层镜像启动壳不应回退原地重跑
const EXIT_CODE_FATAL_HANDLED: i32 = 78;
static FATAL_DIALOG_SHOWN: AtomicBool = AtomicBool::new(false);
static IS_AUTOSTART_SILENT: AtomicBool = AtomicBool::new(false);

fn append_crash_log(tag: &str, details: &str) -> std::path::PathBuf {
    let log_path = store::crash_log_path();
    let truncate = std::fs::metadata(&log_path)
        .map(|m| m.len() >= MAX_CRASH_LOG_BYTES)
        .unwrap_or(false);
    let mut opts = OpenOptions::new();
    opts.create(true).write(true);
    if truncate {
        opts.truncate(true);
    } else {
        opts.append(true);
    }
    if let Ok(mut f) = opts.open(&log_path) {
        let exe_str = std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| "<unknown>".into());
        let _ = writeln!(
            f,
            "=== {} v{} ts={} exe={} ===",
            tag,
            env!("CARGO_PKG_VERSION"),
            now_unix_secs(),
            exe_str
        );
        let _ = writeln!(f, "{}", details);
    }
    log_path
}

fn is_opengl_startup_error(err_text: &str) -> bool {
    let low = err_text.to_ascii_lowercase();
    low.contains("opengl")
        || low.contains("glutin")
        || low.contains("noglutinconfigs")
        || low.contains("wgl")
        || low.contains("shader")
        || low.contains("egui_glow")
}

fn format_startup_error_dialog(err_text: &str, log_path: &Path) -> String {
    if is_opengl_startup_error(err_text) {
        if i18n::is_en() {
            format!(
                "Failed to initialize the graphics window (OpenGL 2.0+ is required).\n\n\
                 Common causes: missing/outdated GPU drivers, Windows Basic Display Adapter, remote desktop session, or stripped Windows graphics components.\n\n\
                 Suggested fixes:\n\
                 1. Install or update your graphics driver.\n\
                 2. Or install Microsoft's \"OpenCL, OpenGL, and Vulkan Compatibility Pack\" from Microsoft Store.\n\n\
                 Error details: {}\n\
                 Diagnostic log: {}",
                err_text,
                log_path.display()
            )
        } else {
            format!(
                "程序无法初始化图形界面（需要 OpenGL 2.0+ 支持）。\n\n\
                 常见原因：当前电脑未安装完整显卡驱动、使用的是系统基础显示适配器、处于远程桌面会话，或精简版 Windows 移除了 OpenGL 组件。\n\n\
                 建议解决方法：\n\
                 1. 安装或更新本机显卡官方驱动程序；\n\
                 2. 或在微软商店安装官方「OpenCL™、OpenGL® 和 Vulkan® 兼容包」后重试。\n\n\
                 详细错误：{}\n\
                 诊断日志：{}",
                err_text,
                log_path.display()
            )
        }
    } else if i18n::is_en() {
        format!(
            "VMware RemoteApp Studio failed to start.\n\n\
             Error details: {}\n\
             Diagnostic log: {}",
            err_text,
            log_path.display()
        )
    } else {
        format!(
            "VMware RemoteApp Studio 启动失败。\n\n\
             详细错误：{}\n\
             诊断日志：{}",
            err_text,
            log_path.display()
        )
    }
}

fn report_fatal_startup_error(tag: &str, err_text: &str) {
    let log_path = append_crash_log(tag, err_text);
    // 静默开机自启场景下严禁弹阻塞 MessageBoxW，避免非交互/锁屏会话进程永久挂死
    if IS_AUTOSTART_SILENT.load(Ordering::Acquire) {
        return;
    }
    if !FATAL_DIALOG_SHOWN.swap(true, Ordering::SeqCst) {
        let title = tr(
            "VMware RemoteApp Studio 启动失败",
            "VMware RemoteApp Studio - Startup Error",
        );
        let msg = format_startup_error_dialog(err_text, &log_path);
        win_api::show_error_message_box(title, &msg);
    }
}

fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let details = info.to_string();
        let log_path = append_crash_log("CRASH", &details);
        if IS_AUTOSTART_SILENT.load(Ordering::Acquire) {
            return;
        }
        if !FATAL_DIALOG_SHOWN.swap(true, Ordering::SeqCst) {
            let title = tr(
                "VMware RemoteApp Studio 发生异常",
                "VMware RemoteApp Studio - Unexpected Error",
            );
            let msg = if i18n::is_en() {
                format!(
                    "An unexpected error occurred and the application must close.\n\n\
                     Details: {}\n\
                     Diagnostic log: {}",
                    details,
                    log_path.display()
                )
            } else {
                format!(
                    "程序运行发生异常并已退出。\n\n\
                     错误摘要：{}\n\
                     诊断日志：{}",
                    details,
                    log_path.display()
                )
            };
            win_api::show_error_message_box(title, &msg);
        }
    }));
}

enum CliTarget {
    RemoteApp { vm_id: String, alias: String },
    FullDesktop { vm_id: String },
}

fn parse_delayed_tray_refresh_args() -> Option<(String, String)> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 4 && args[1].eq_ignore_ascii_case("--refresh-tray-delayed") {
        return Some((args[2].clone(), args[3].clone()));
    }
    None
}

/// 桌面快捷方式 / 托盘启动 RemoteApp 后，派生极轻无窗后台子进程在建连后 60 秒内自动静默补刷托盘
fn spawn_delayed_tray_refresh_helper(vm_id: &str, live_ip: &str) {
    if vm_id.trim().is_empty() || live_ip.trim().is_empty() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let mut cmd = std::process::Command::new(exe);
    cmd.args(["--refresh-tray-delayed", vm_id, live_ip])
        .creation_flags(win_api::CREATE_NO_WINDOW);
    let _ = cmd.spawn();
}

fn parse_cli_target() -> Option<CliTarget> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 4 && args[1].eq_ignore_ascii_case("--launch") {
        return Some(CliTarget::RemoteApp {
            vm_id: args[2].clone(),
            alias: args[3].clone(),
        });
    }
    if args.len() >= 3 && args[1].eq_ignore_ascii_case("--desktop") {
        return Some(CliTarget::FullDesktop {
            vm_id: args[2].clone(),
        });
    }
    None
}

enum CliWorkerEvent {
    Progress(vmware_bridge::WakeProgress),
    Done(Result<String, String>),
}

/// 桌面快捷方式动态唤醒极简进度浮窗（仅当虚拟机未开机或出错时才显示，已开机则零闪烁秒开）
struct CliLauncherApp {
    title: String,
    subtitle: String,
    store: AppStore,
    vm: Option<VmRecord>,
    app_item: Option<PublishedApp>,
    is_desktop: bool,
    app_icon: Option<egui::TextureHandle>,
    stage: vmware_bridge::WakeStage,
    status: String,
    error: Option<String>,
    cancel: Arc<AtomicBool>,
    rx: Option<Receiver<CliWorkerEvent>>,
    window_cloak: StartupWindowCloak,
    last_err_layout: bool,
}

impl CliLauncherApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        store: AppStore,
        vm: Option<VmRecord>,
        app_item: Option<PublishedApp>,
        is_desktop: bool,
        init_error: Option<String>,
    ) -> Self {
        let window_cloak = attach_command_window_cloak(cc);
        apply_command_theme(&cc.egui_ctx);
        let (title, subtitle) = match (&vm, &app_item, is_desktop) {
            (Some(v), Some(a), false) => (a.name.clone(), format!("{} · RemoteApp", v.name)),
            (Some(v), _, true) => (
                if i18n::is_en() {
                    format!("{} Full Desktop", v.name)
                } else {
                    format!("{} 完整桌面", v.name)
                },
                tr("VMware 远程桌面直连", "VMware Remote Desktop Direct").into(),
            ),
            _ => (
                tr("VMware RemoteApp 启动器", "VMware RemoteApp Launcher").into(),
                tr("快速唤醒通道", "Fast Wake Channel").into(),
            ),
        };
        let app_icon = match (&vm, &app_item) {
            (Some(v), Some(a)) => store::load_icon_png_bytes(&v.id, &a.alias)
                .and_then(|bytes| load_png_texture(&cc.egui_ctx, "cli_launch_icon", &bytes)),
            _ => None,
        };
        let has_init_err = init_error.is_some();
        let mut launcher = Self {
            title,
            subtitle,
            store,
            vm,
            app_item,
            is_desktop,
            app_icon,
            stage: vmware_bridge::WakeStage::Waking,
            status: tr(
                "正在唤醒虚拟机并等待网络就绪...",
                "Waking VM and waiting for network...",
            )
            .into(),
            error: init_error,
            cancel: Arc::new(AtomicBool::new(false)),
            rx: None,
            window_cloak,
            last_err_layout: has_init_err,
        };
        if launcher.error.is_none() {
            launcher.start_worker(cc.egui_ctx.clone());
        }
        launcher
    }

    fn start_worker(&mut self, ctx: egui::Context) {
        let Some(vm) = self.vm.clone() else {
            self.error = Some(
                tr(
                    "未找到对应的虚拟机配置，请打开主程序检查。",
                    "VM configuration not found. Please open the main window to check.",
                )
                .into(),
            );
            return;
        };
        let app_item = self.app_item.clone();
        let is_desktop = self.is_desktop;
        let store_snap = self.store.clone();
        self.error = None;
        self.stage = vmware_bridge::WakeStage::Waking;
        self.status = if i18n::is_en() {
            format!("Preparing to wake '{}'...", vm.name)
        } else {
            format!("正在准备唤醒「{}」...", vm.name)
        };
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel_c = self.cancel.clone();
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);

        thread::spawn(move || {
            let tx_p = tx.clone();
            let ctx_p = ctx.clone();
            let wake_res = vmware_bridge::ensure_vm_awake_and_get_ip(
                &store_snap.custom_vmrun_path,
                &vm,
                Some(cancel_c),
                move |prog| {
                    let _ = tx_p.send(CliWorkerEvent::Progress(prog));
                    ctx_p.request_repaint();
                },
            );
            let final_res = match wake_res {
                Ok(ip) => {
                    let launch_r = if is_desktop {
                        rdp_engine::launch_full_desktop(&store_snap, &vm, &ip).map(|_| ip.clone())
                    } else if let Some(ref pa) = app_item {
                        rdp_engine::launch_app(&store_snap, &vm, &ip, pa).map(|_| ip.clone())
                    } else {
                        Err(tr(
                            "未找到对应的 RemoteApp 配置",
                            "Matching RemoteApp configuration not found",
                        )
                        .into())
                    };
                    if let Ok(ref ok_ip) = launch_r {
                        persist_cli_launch_meta(
                            &vm.id,
                            app_item.as_ref().map(|a| a.alias.as_str()),
                            ok_ip,
                        );
                        if !is_desktop && store_snap.auto_refresh_guest_tray {
                            spawn_delayed_tray_refresh_helper(&vm.id, ok_ip);
                        }
                    }
                    launch_r
                }
                Err(e) => Err(e),
            };
            let _ = tx.send(CliWorkerEvent::Done(final_res));
            ctx.request_repaint();
        });
    }
}

impl eframe::App for CliLauncherApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        CmdPalette::CANVAS.to_normalized_gamma_f32()
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.window_cloak.tick_needs_repaint() {
            ctx.request_repaint();
        }
        if let Some(ref rx) = self.rx {
            while let Ok(ev) = rx.try_recv() {
                match ev {
                    CliWorkerEvent::Progress(p) => {
                        self.stage = p.stage;
                        self.status = p.message;
                    }
                    CliWorkerEvent::Done(Ok(_)) => {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        return;
                    }
                    CliWorkerEvent::Done(Err(e)) => {
                        self.error = Some(e);
                    }
                }
            }
        }

        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.cancel.store(true, Ordering::Relaxed);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        let has_err = self.error.is_some();
        if has_err != self.last_err_layout {
            self.last_err_layout = has_err;
            let target_sz = if has_err {
                egui::vec2(476.0, 228.0)
            } else {
                egui::vec2(460.0, 170.0)
            };
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(target_sz));
        }
        let stage = self.stage.step_index();

        // 底部操作栏永久锚定在窗口底边，无论错误文案多长都绝不被挤出或裁切！
        egui::TopBottomPanel::bottom("cli_launcher_footer")
            .exact_height(46.0)
            .frame(
                egui::Frame::none()
                    .fill(CmdPalette::CANVAS)
                    .inner_margin(egui::Margin {
                        left: 18.0,
                        right: 18.0,
                        top: 4.0,
                        bottom: 12.0,
                    }),
            )
            .show(ctx, |ui| {
                if has_err {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if secondary_btn(ui, None, tr("关闭", "Close"), true, false).clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        if self.vm.is_some()
                            && primary_btn(
                                ui,
                                Some(CmdIcon::Restart),
                                tr("重试", "Retry"),
                                true,
                                false,
                            )
                            .clicked()
                        {
                            self.start_worker(ctx.clone());
                        }
                    });
                } else {
                    ui.horizontal_centered(|ui| {
                        ui.add(
                            egui::Spinner::new()
                                .size(13.0)
                                .color(CmdPalette::ACCENT_HOVER),
                        );
                        let msg_w = (ui.available_width() - 68.0).max(120.0);
                        ui.allocate_ui_with_layout(
                            egui::vec2(msg_w, 22.0),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&self.status)
                                            .size(11.5)
                                            .color(CmdPalette::TEXT_2),
                                    )
                                    .truncate(),
                                );
                            },
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if secondary_btn(ui, None, tr("取消", "Cancel"), true, false).clicked()
                            {
                                self.cancel.store(true, Ordering::Relaxed);
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                        });
                    });
                }
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(CmdPalette::CANVAS))
            .show(ctx, |ui| {
                // 顶部电光扫光进度线
                let (bar_r, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 3.0),
                    egui::Sense::hover(),
                );
                if has_err {
                    ui.painter().rect_filled(bar_r, 0.0_f32, CmdPalette::RED);
                } else {
                    draw_shimmer_bar(ui, bar_r, true);
                }

                egui::Frame::none()
                    .inner_margin(egui::Margin {
                        left: 18.0,
                        right: 18.0,
                        top: 14.0,
                        bottom: 6.0,
                    })
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            // 左侧应用原生图标 / 桌面徽标
                            if let Some(ref tex) = self.app_icon {
                                ui.image(egui::load::SizedTexture::new(tex.id(), [42.0, 42.0]));
                            } else {
                                let (ir, _) = ui.allocate_exact_size(
                                    egui::vec2(42.0, 42.0),
                                    egui::Sense::hover(),
                                );
                                if self.is_desktop {
                                    ui.painter().rect(
                                        ir,
                                        egui::Rounding::same(10.0),
                                        CmdPalette::ACCENT_SOFT,
                                        egui::Stroke::new(1.0_f32, CmdPalette::ACCENT),
                                    );
                                    draw_icon(
                                        ui.painter(),
                                        ir.center(),
                                        20.0,
                                        CmdIcon::Desktop,
                                        CmdPalette::ACCENT_HOVER,
                                    );
                                } else {
                                    draw_app_placeholder_icon(ui.painter(), ir, &self.title);
                                }
                            }

                            ui.add_space(6.0);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                ui.label(
                                    egui::RichText::new(&self.title)
                                        .size(15.0)
                                        .strong()
                                        .color(egui::Color32::WHITE),
                                );
                                ui.label(
                                    egui::RichText::new(&self.subtitle)
                                        .size(11.5)
                                        .color(CmdPalette::TEXT_3),
                                );
                            });
                        });

                        ui.add_space(12.0);

                        if let Some(err) = self.error.clone() {
                            let err_box_h = ui.available_height().max(54.0);
                            egui::Frame::none()
                                .fill(CmdPalette::RED_SOFT)
                                .stroke(egui::Stroke::new(1.0_f32, CmdPalette::RED))
                                .rounding(7.0_f32)
                                .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                                .show(ui, |ui| {
                                    let inner_w = ui.available_width();
                                    ui.set_width(inner_w);
                                    egui::ScrollArea::vertical()
                                        .id_salt("cli_err_scroll")
                                        .max_height((err_box_h - 18.0).max(38.0))
                                        .auto_shrink([false, true])
                                        .show(ui, |ui| {
                                            ui.set_width((inner_w - 4.0).max(160.0));
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(err)
                                                        .size(11.5)
                                                        .color(CmdPalette::RED),
                                                )
                                                .wrap(),
                                            );
                                        });
                                });
                        } else {
                            // 三阶段步骤条
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                let stages = [
                                    tr("01 唤醒主机", "01 Wake VM"),
                                    tr("02 网络就绪", "02 Network"),
                                    tr("03 拉起应用", "03 Launch"),
                                ];
                                for (idx, name) in stages.iter().enumerate() {
                                    let done = idx < stage;
                                    let active = idx == stage;
                                    let fg = if done {
                                        CmdPalette::GREEN
                                    } else if active {
                                        CmdPalette::ACCENT_HOVER
                                    } else {
                                        CmdPalette::TEXT_3
                                    };
                                    let bg = if done {
                                        CmdPalette::GREEN_SOFT
                                    } else if active {
                                        CmdPalette::ACCENT_SOFT
                                    } else {
                                        CmdPalette::SURFACE
                                    };
                                    let (sr, _) = ui.allocate_exact_size(
                                        egui::vec2(84.0, 22.0),
                                        egui::Sense::hover(),
                                    );
                                    ui.painter().rect(
                                        sr,
                                        egui::Rounding::same(5.0),
                                        bg,
                                        egui::Stroke::new(
                                            1.0_f32,
                                            if active || done {
                                                fg
                                            } else {
                                                CmdPalette::BORDER
                                            },
                                        ),
                                    );
                                    let g = ui.painter().layout_no_wrap(
                                        (*name).to_string(),
                                        egui::FontId::proportional(10.5),
                                        fg,
                                    );
                                    ui::theme::draw_galley_centered(ui.painter(), sr, g, fg);
                                }
                            });
                        }
                    });
            });
    }
}

fn persist_cli_launch_meta(vm_id: &str, alias: Option<&str>, ip: &str) {
    let _ = store::update_store_locked(|store| {
        if let Some(vm) = store.vms.iter_mut().find(|v| v.id == vm_id) {
            vm.last_ip = ip.to_string();
            if let Some(al) = alias {
                if let Some(a) = vm.published_apps.iter_mut().find(|x| x.alias == al) {
                    a.last_launched_ts = now_unix_secs();
                }
            }
            return true;
        }
        false
    });
}

fn run_cli_mode(target: CliTarget) -> eframe::Result<()> {
    let store = store::load_store().store;
    i18n::set_language(store.language);
    let (vm, app_item, is_desktop, init_err) = match target {
        CliTarget::RemoteApp { vm_id, alias } => {
            if let Some(vm) = store.vms.iter().find(|v| v.id == vm_id).cloned() {
                if let Some(pa) = vm.published_apps.iter().find(|a| a.alias == alias).cloned() {
                    (Some(vm), Some(pa), false, None)
                } else {
                    (
                        Some(vm),
                        None,
                        false,
                        Some(if i18n::is_en() {
                            format!("App alias '{}' was not found in VM config; it may have been removed.", alias)
                        } else {
                            format!("未在虚拟机配置中找到应用别名「{}」，可能已被移除。", alias)
                        }),
                    )
                }
            } else {
                (
                    None,
                    None,
                    false,
                    Some(
                        tr(
                            "未找到对应的虚拟机配置，可能已从库中移除。",
                            "VM configuration not found; it may have been removed from the library.",
                        )
                        .into(),
                    ),
                )
            }
        }
        CliTarget::FullDesktop { vm_id } => {
            if let Some(vm) = store.vms.iter().find(|v| v.id == vm_id).cloned() {
                (Some(vm), None, true, None)
            } else {
                (
                    None,
                    None,
                    true,
                    Some(
                        tr(
                            "未找到对应的虚拟机配置，可能已从库中移除。",
                            "VM configuration not found; it may have been removed from the library.",
                        )
                        .into(),
                    ),
                )
            }
        }
    };

    // 极速零闪烁通道：若目标 VM 已在线且端口直通，直接拉起 mstsc 后静默退出，不弹窗！
    if init_err.is_none() {
        if let Some(ref v) = vm {
            if let Some(live_ip) = vmware_bridge::quick_check_vm_ready_ip(&store.custom_vmrun_path, v)
            {
                let res = if is_desktop {
                    rdp_engine::launch_full_desktop(&store, v, &live_ip)
                } else if let Some(ref pa) = app_item {
                    rdp_engine::launch_app(&store, v, &live_ip, pa)
                } else {
                    Err("缺少目标应用".into())
                };
                if res.is_ok() {
                    persist_cli_launch_meta(
                        &v.id,
                        app_item.as_ref().map(|a| a.alias.as_str()),
                        &live_ip,
                    );
                    if !is_desktop && store.auto_refresh_guest_tray {
                        spawn_delayed_tray_refresh_helper(&v.id, &live_ip);
                    }
                    return Ok(());
                }
            }
        }
    }

    let init_size = if init_err.is_some() {
        [476.0, 228.0]
    } else {
        [460.0, 170.0]
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(init_size)
            .with_resizable(false)
            .with_always_on_top()
            .with_icon(generate_window_icon()),
        dithering: false,
        run_and_return: true,
        ..Default::default()
    };
    run_native_with_gl_fallback(
        tr("VMware RemoteApp 启动器", "VMware RemoteApp Launcher"),
        options,
        move |cc| {
            Ok(Box::new(CliLauncherApp::new(
                cc, store, vm, app_item, is_desktop, init_err,
            )))
        },
    )
}

/// 统一接管 `eframe::run_native` 启动异常：
/// 1. 强制 `run_and_return = true`，彻底防止 `eframe` 0.29 在 OpenGL 初始化失败时静默 `exit(0)` 吞错；
/// 2. 不强切 `HardwareAcceleration::Off`（Windows WGL 下多数驱动无软件像素格式会导致 eframe 内部 `expect` panic）；
/// 3. 启动失败时保留原始真实报错写入 `crash.log`，并在交互模式下弹出清晰原生诊断框后以 `EXIT_CODE_FATAL_HANDLED` 退出。
fn run_native_with_gl_fallback<F>(
    app_name: &str,
    mut base_options: eframe::NativeOptions,
    app_creator: F,
) -> eframe::Result<()>
where
    F: FnOnce(&eframe::CreationContext<'_>) -> Result<Box<dyn eframe::App>, Box<dyn std::error::Error + Send + Sync>>
        + 'static,
{
    base_options.run_and_return = true;
    base_options.hardware_acceleration = eframe::HardwareAcceleration::Preferred;
    match eframe::run_native(app_name, base_options, Box::new(app_creator)) {
        Ok(()) => Ok(()),
        Err(err) => {
            report_fatal_startup_error("EFRAME_STARTUP_FAILED", &err.to_string());
            std::process::exit(EXIT_CODE_FATAL_HANDLED);
        }
    }
}

fn build_cli_aumid(target: &CliTarget) -> String {
    let raw = match target {
        CliTarget::RemoteApp { alias, .. } => alias.as_str(),
        CliTarget::FullDesktop { vm_id } => vm_id.as_str(),
    };
    let safe: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(40)
        .collect();
    if safe.is_empty() {
        "VMwareRemoteApp.Studio.Launch".into()
    } else {
        format!("VMwareRemoteApp.Studio.Launch.{}", safe)
    }
}

fn relaunch_from_stable_mirror(
    mirror_exe: &std::path::Path,
    autostart_launch: bool,
    replace_running: bool,
    allow_fallback_on_early_exit: bool,
) -> bool {
    let mut cmd = std::process::Command::new(mirror_exe);
    cmd.arg("--no-reexec");
    if autostart_launch {
        cmd.arg("--autostart");
    }
    if replace_running {
        cmd.arg("--replace-running");
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = append_crash_log(
                "MIRROR_SPAWN_FAILED",
                &format!("path={} err={}", mirror_exe.display(), e),
            );
            return false;
        }
    };
    // 极短存活探测（<= 180ms）：
    // - 退出码 0 或 EXIT_CODE_FATAL_HANDLED (78) 说明子进程已正常交接/完成诊断，父进程直接退场；
    // - 若非降级委派场景下子进程因系统策略/安全软件被瞬间强杀（其他非零退出码），自动回退原地运行。
    for _ in 0..6 {
        thread::sleep(Duration::from_millis(30));
        match child.try_wait() {
            Ok(Some(status))
                if status.success() || status.code() == Some(EXIT_CODE_FATAL_HANDLED) =>
            {
                return true;
            }
            Ok(Some(status)) => {
                let _ = append_crash_log(
                    "MIRROR_EXITED_EARLY",
                    &format!(
                        "path={} exit_code={:?} fallback={}",
                        mirror_exe.display(),
                        status.code(),
                        allow_fallback_on_early_exit
                    ),
                );
                return !allow_fallback_on_early_exit;
            }
            Ok(None) => {}
            Err(_) => return true,
        }
    }
    true
}

fn try_activate_existing_main_with_retry() -> bool {
    if activate_existing_window_by_title(MAIN_WINDOW_TITLE, tray::TRAY_CLASS_NAME) {
        return true;
    }
    for _ in 0..6 {
        thread::sleep(Duration::from_millis(50));
        if activate_existing_window_by_title(MAIN_WINDOW_TITLE, tray::TRAY_CLASS_NAME) {
            return true;
        }
    }
    false
}

fn main() -> eframe::Result<()> {
    install_panic_hook();
    // 抑制子进程（尤其是精简版 VMware 的 vmrun.exe 缺失 vix.dll）弹出 Windows 模态报错框
    win_api::suppress_critical_error_dialogs();
    // 启动早期即按系统语言初始化文案，保证早期启动异常弹窗直接匹配用户系统语言
    i18n::set_language(i18n::AppLanguage::Auto);

    if let Some((vm_id, live_ip)) = parse_delayed_tray_refresh_args() {
        // 纯后台极轻任务：静默免弹窗、不建窗口、不初始化 OpenGL、不占主单实例锁；按 vm_id 去重防并发叠发
        IS_AUTOSTART_SILENT.store(true, Ordering::Release);
        let ip_ok = live_ip
            .trim()
            .parse::<std::net::Ipv4Addr>()
            .map(|a| !a.is_unspecified() && !a.is_loopback() && !a.is_link_local())
            .unwrap_or(false);
        if ip_ok {
            let safe_id: String = vm_id
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .take(48)
                .collect();
            let lock_name = format!(r"Local\VMRA_TrayRefresh_{}", safe_id);
            if let Some(_vm_guard) = SingleInstanceGuard::try_acquire(&lock_name) {
                let outcome = store::load_store();
                if outcome.store.auto_refresh_guest_tray {
                    if let Some(vm) = outcome.store.vms.iter().find(|v| v.id == vm_id) {
                        vmware_bridge::run_delayed_tray_refresh_schedule(
                            &outcome.store.custom_vmrun_path,
                            vm,
                            &live_ip,
                            || true,
                        );
                    }
                }
            }
        }
        return Ok(());
    }

    if let Some(target) = parse_cli_target() {
        // 快捷方式启动器使用独立 AUMID（且不加单实例锁，支持并行秒开多个 RemoteApp）
        set_current_process_aumid(&build_cli_aumid(&target));
        return run_cli_mode(target);
    }

    let args: Vec<String> = std::env::args().collect();
    let autostart_launch = args.iter().any(|a| a.eq_ignore_ascii_case("--autostart"));
    let no_reexec = args.iter().any(|a| a.eq_ignore_ascii_case("--no-reexec"));
    let replace_running = args
        .iter()
        .any(|a| a.eq_ignore_ascii_case("--replace-running"));
    if autostart_launch {
        IS_AUTOSTART_SILENT.store(true, Ordering::Release);
    }

    // 固定启动器副本同步 + 防版本混用：
    // - 外部下载/移动位置启动时，自动将新版热替换至 `%APPDATA%\VMware-RemoteApp-Studio\bin\vmware-remoteapp.exe`，
    //   并转交固定副本运行，彻底解除对原下载文件的占用，且桌面快捷方式与开机自启永不失效；
    // - 误点更低旧版时严格拒绝降级，直接转交固定副本中的新版运行。
    if !no_reexec {
        match store::sync_stable_runtime_mirror() {
            store::MirrorSyncOutcome::RunningFromMirror(_)
            | store::MirrorSyncOutcome::FallbackCurrent(_) => {}
            store::MirrorSyncOutcome::RelaunchFromMirror {
                mirror_exe,
                upgraded,
            } => {
                // 若未发生升级且已有主窗口在运行，直接唤醒已有实例即可，免去额外拉起一次进程
                if !upgraded {
                    if let Some(_g) = SingleInstanceGuard::try_acquire(MAIN_SINGLETON_MUTEX) {
                        drop(_g);
                    } else {
                        if !autostart_launch {
                            let _ = try_activate_existing_main_with_retry();
                        }
                        return Ok(());
                    }
                }
                if relaunch_from_stable_mirror(&mirror_exe, autostart_launch, upgraded, true) {
                    return Ok(());
                }
            }
            store::MirrorSyncOutcome::DelegateToNewerMirror(mirror_exe) => {
                if relaunch_from_stable_mirror(&mirror_exe, autostart_launch, false, false) {
                    return Ok(());
                }
            }
        }
    }

    // 主界面防双开：
    // - 若为新版热替换接管（--replace-running），先优雅通知旧实例退出并等待释放互斥锁，彻底杜绝版本混用；
    // - 否则按常规单实例逻辑：唤醒已有窗口（含托盘隐藏态）并前置。
    let _singleton_guard = match SingleInstanceGuard::try_acquire(MAIN_SINGLETON_MUTEX) {
        Some(g) => g,
        None => {
            if replace_running {
                let _ = win_api::request_existing_instance_exit(
                    MAIN_WINDOW_TITLE,
                    tray::TRAY_CLASS_NAME,
                );
                let mut acquired = None;
                for _ in 0..38 {
                    thread::sleep(std::time::Duration::from_millis(80));
                    if let Some(g) = SingleInstanceGuard::try_acquire(MAIN_SINGLETON_MUTEX) {
                        acquired = Some(g);
                        break;
                    }
                }
                match acquired {
                    Some(g) => g,
                    None => {
                        if !autostart_launch {
                            let _ = try_activate_existing_main_with_retry();
                        }
                        return Ok(());
                    }
                }
            } else {
                if autostart_launch
                    || activate_existing_window_by_title(MAIN_WINDOW_TITLE, tray::TRAY_CLASS_NAME)
                {
                    return Ok(());
                }
                let mut acquired = None;
                for _ in 0..8 {
                    thread::sleep(std::time::Duration::from_millis(50));
                    if let Some(g) = SingleInstanceGuard::try_acquire(MAIN_SINGLETON_MUTEX) {
                        acquired = Some(g);
                        break;
                    }
                    if activate_existing_window_by_title(MAIN_WINDOW_TITLE, tray::TRAY_CLASS_NAME) {
                        return Ok(());
                    }
                }
                match acquired {
                    Some(g) => g,
                    None => return Ok(()),
                }
            }
        }
    };

    // 已获取主界面单实例锁，安全清理历史 .old/.tmp 残留（含刚完成热替换接管的旧版 .old）
    store::cleanup_stale_mirror_files();

    // 在创建任何窗口前声明主程序专属 AUMID，避免任务栏误借用第三方应用快捷方式的图标
    set_current_process_aumid(MAIN_AUMID);

    let outcome = store::load_store();
    i18n::set_language(outcome.store.language);
    let start_hidden =
        autostart_launch && outcome.store.minimize_to_tray && outcome.store.autostart_silent;
    IS_AUTOSTART_SILENT.store(start_hidden, Ordering::Release);

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1160.0, 720.0])
            .with_min_inner_size([860.0, 540.0])
            .with_visible(!start_hidden)
            .with_icon(generate_window_icon()),
        dithering: false,
        run_and_return: true,
        ..Default::default()
    };
    let res = run_native_with_gl_fallback(MAIN_WINDOW_TITLE, options, move |cc| {
        Ok(Box::new(VmraCompanionApp::new(cc, outcome, start_hidden)))
    });
    store::flush_pending_store_io();
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_startup_error_diagnosis_formatting() {
        assert!(is_opengl_startup_error("OpenGL: egui_glow requires opengl 2.0+."));
        assert!(is_opengl_startup_error("NoGlutinConfigs(...)"));
        assert!(!is_opengl_startup_error("Access is denied"));

        let gl_msg = format_startup_error_dialog(
            "OpenGL: egui_glow requires opengl 2.0+.",
            Path::new(r"C:\Users\test\AppData\Roaming\VMware-RemoteApp-Studio\crash.log"),
        );
        assert!(gl_msg.contains("OpenGL 2.0+"));
        assert!(gl_msg.contains("crash.log"));
    }
}
