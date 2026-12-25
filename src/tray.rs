use crate::i18n::{self, tr};
use crate::model::{cmp_str_ignore_case, AppStore, VmRunState};
use crate::tray_menu::{format_tray_menu_label, show_dark_popup_menu, TrayMenuItem};
use crate::vmware_bridge::{self, normalize_vmx_key, normalize_vmx_key_into, VmPowerAction};
use crate::win_api::{self, Guid};
use crate::win_api::ffi::{
    get_window_user_data, set_window_user_data, CreateWindowExW, DefWindowProcW, DestroyWindow,
    DispatchMessageW, GetMessageW, GetModuleHandleW, MsgW, PostQuitMessage, RegisterClassExW,
    TranslateMessage, WndClassExW, WM_APP, WM_CANCELMODE, WM_DESTROY, WM_LBUTTONUP, WM_RBUTTONUP,
    WM_TRAY_FORCE_EXIT, WM_TRAY_SHUTDOWN, WS_EX_TOOLWINDOW, WS_POPUP,
};
use eframe::egui;
use std::collections::HashMap;
use std::ffi::{c_void, OsStr};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, Once};
use std::thread::{self, JoinHandle};

// 标准 Win32 系统托盘常量（全部采用公开文档化 API）
const NIM_ADD: u32 = 0x0000_0000;
const NIM_DELETE: u32 = 0x0000_0002;
const NIF_MESSAGE: u32 = 0x0000_0001;
const NIF_ICON: u32 = 0x0000_0002;
const NIF_TIP: u32 = 0x0000_0004;

const WM_CONTEXTMENU: u32 = 0x007B;
const WM_LBUTTONDBLCLK: u32 = 0x0203;
const WM_TRAY_CALLBACK: u32 = WM_APP + 1;

const IMAGE_ICON: u32 = 1;
const LR_DEFAULTCOLOR: u32 = 0x0000_0000;
const LR_SHARED: u32 = 0x0000_8000;
const SM_CXSMICON: i32 = 49;
const SM_CYSMICON: i32 = 50;
const IDI_APPLICATION_ID: usize = 32512;

const TRAY_ICON_UID: u32 = 1;
pub(crate) const TRAY_CLASS_NAME: &str = "VmraCommandTrayHostClass";
const TRAY_TOOLTIP: &str = "VMware RemoteApp Studio";
const MENU_CMD_ID_BASE: u32 = 100;
const TRAY_QUICK_LIMIT: usize = 24;
const TRAY_QUICK_VISIBLE_MAX: usize = 5;
const TRAY_VM_APP_LIMIT: usize = 60;
const TRAY_VM_APP_VISIBLE_MAX: usize = 8;

#[repr(C)]
struct NotifyIconDataW {
    cb_size: u32,
    hwnd: *mut c_void,
    u_id: u32,
    u_flags: u32,
    u_callback_message: u32,
    h_icon: *mut c_void,
    sz_tip: [u16; 128],
    dw_state: u32,
    dw_state_mask: u32,
    sz_info: [u16; 256],
    u_timeout_or_version: u32,
    sz_info_title: [u16; 64],
    dw_info_flags: u32,
    guid_item: Guid,
    h_balloon_icon: *mut c_void,
}

#[link(name = "shell32")]
extern "system" {
    fn Shell_NotifyIconW(dw_message: u32, lp_data: *const NotifyIconDataW) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn RegisterWindowMessageW(lp_string: *const u16) -> u32;
    fn GetSystemMetrics(n_index: i32) -> i32;
    fn LoadImageW(
        h_inst: *mut c_void,
        name: *const u16,
        r#type: u32,
        cx: i32,
        cy: i32,
        fu_load: u32,
    ) -> *mut c_void;
    fn LoadIconW(h_instance: *mut c_void, lp_icon_name: *const u16) -> *mut c_void;
}

/// 托盘速启菜单中的应用快照项
#[derive(Clone, Debug)]
struct TrayAppEntry {
    vm_id: String,
    vm_name: String,
    alias: String,
    name: String,
    pinned: bool,
    last_launched_ts: u64,
}

/// 托盘速启菜单中的虚拟机快照项
#[derive(Clone, Debug)]
struct TrayVmEntry {
    vm_id: String,
    name: String,
    vmx_path: String,
    state: VmRunState,
    apps: Vec<TrayAppEntry>,
}

/// 供托盘线程按需实时构建右键菜单的轻量只读快照
#[derive(Clone, Debug, Default)]
pub struct TraySnapshot {
    custom_vmrun_path: String,
    vms: Vec<TrayVmEntry>,
}

impl TraySnapshot {
    pub fn from_store(store: &AppStore, state_map: &HashMap<String, VmRunState>) -> Self {
        let mut norm_buf = String::new();
        let vms = store
            .vms
            .iter()
            .map(|vm| {
                normalize_vmx_key_into(&vm.vmx_path, &mut norm_buf);
                let state = state_map
                    .get(&norm_buf)
                    .copied()
                    .unwrap_or(VmRunState::Stopped);
                let mut apps: Vec<TrayAppEntry> = vm
                    .published_apps
                    .iter()
                    .map(|a| TrayAppEntry {
                        vm_id: vm.id.clone(),
                        vm_name: vm.name.clone(),
                        alias: a.alias.clone(),
                        name: a.name.clone(),
                        pinned: a.pinned,
                        last_launched_ts: a.last_launched_ts,
                    })
                    .collect();
                apps.sort_by(|a, b| {
                    b.pinned
                        .cmp(&a.pinned)
                        .then_with(|| b.last_launched_ts.cmp(&a.last_launched_ts))
                        .then_with(|| cmp_str_ignore_case(&a.name, &b.name))
                });
                TrayVmEntry {
                    vm_id: vm.id.clone(),
                    name: vm.name.clone(),
                    vmx_path: vm.vmx_path.clone(),
                    state,
                    apps,
                }
            })
            .collect();
        Self {
            custom_vmrun_path: store.custom_vmrun_path.clone(),
            vms,
        }
    }

    /// 零堆分配快速指纹（循环外复用单个归一化缓冲）：用于主循环检测托盘快照是否发生变化
    pub fn compute_signature(store: &AppStore, state_map: &HashMap<String, VmRunState>) -> u64 {
        const FNV_OFFSET: u64 = 14695981039346656037;
        const FNV_PRIME: u64 = 1099511628211;
        let mut h = FNV_OFFSET;
        let mut norm_buf = String::with_capacity(64);
        let mix_bytes = |h: &mut u64, bytes: &[u8]| {
            for &b in bytes {
                *h ^= b as u64;
                *h = h.wrapping_mul(FNV_PRIME);
            }
            *h ^= 0xFF;
            *h = h.wrapping_mul(FNV_PRIME);
        };

        mix_bytes(&mut h, &[u8::from(i18n::is_en())]);
        mix_bytes(&mut h, store.custom_vmrun_path.as_bytes());
        for vm in &store.vms {
            mix_bytes(&mut h, vm.id.as_bytes());
            mix_bytes(&mut h, vm.name.as_bytes());
            mix_bytes(&mut h, vm.vmx_path.as_bytes());
            normalize_vmx_key_into(&vm.vmx_path, &mut norm_buf);
            let st = state_map
                .get(&norm_buf)
                .copied()
                .unwrap_or(VmRunState::Stopped);
            let st_tag = match st {
                VmRunState::Running => 1u8,
                VmRunState::Suspended => 2u8,
                VmRunState::Stopped => 3u8,
                VmRunState::Missing => 4u8,
            };
            mix_bytes(&mut h, &[st_tag]);
            for a in &vm.published_apps {
                mix_bytes(&mut h, a.alias.as_bytes());
                mix_bytes(&mut h, a.name.as_bytes());
                mix_bytes(&mut h, &[u8::from(a.pinned)]);
                mix_bytes(&mut h, &a.last_launched_ts.to_le_bytes());
            }
        }
        h
    }

    /// 挑选顶层托盘速启应用：仅展示用户收藏置顶的应用（无收藏时不显示速启区）
    fn quick_launch_apps(&self, limit: usize) -> Vec<&TrayAppEntry> {
        let mut refs: Vec<&TrayAppEntry> = self
            .vms
            .iter()
            .flat_map(|v| v.apps.iter())
            .filter(|a| a.pinned)
            .collect();
        refs.sort_by(|a, b| {
            b.last_launched_ts
                .cmp(&a.last_launched_ts)
                .then_with(|| cmp_str_ignore_case(&a.name, &b.name))
        });
        refs.truncate(limit);
        refs
    }

    /// 由后台扫描线程直接同步虚拟机运行态（即使主窗口静默隐身在托盘也能实时更新）
    pub fn update_vm_states_from_known(
        &mut self,
        known_states: &HashMap<String, (VmRunState, Option<String>)>,
    ) {
        for vm in &mut self.vms {
            let key = normalize_vmx_key(&vm.vmx_path);
            if let Some((st, _)) = known_states.get(&key) {
                vm.state = *st;
            }
        }
    }

    /// 由托盘电源操作线程即时更新单台虚拟机运行态
    fn set_vm_state_by_id(&mut self, vm_id: &str, state: VmRunState) {
        if let Some(vm) = self.vms.iter_mut().find(|v| v.vm_id == vm_id) {
            vm.state = state;
        }
    }
}

/// 托盘线程回传给主程序的事件
pub enum TrayEvent {
    ShowMain,
    PowerDone {
        vmx_path: String,
        action: VmPowerAction,
        res: Result<String, String>,
    },
    BootIpReady {
        vm_id: String,
        ip: Option<String>,
    },
    BatchPowerDone(Result<String, String>),
    RequestExit,
}

#[derive(Debug, PartialEq, Eq)]
enum TrayMenuAction {
    ShowMain,
    LaunchApp {
        vm_id: String,
        alias: String,
    },
    LaunchDesktop {
        vm_id: String,
    },
    VmPower {
        vm_id: String,
        vmx_path: String,
        action: VmPowerAction,
    },
    SuspendAllRunning(Vec<(String, String)>),
    ShutdownAllRunning(Vec<(String, String)>),
    Exit,
}

fn build_tray_menu_spec(
    snap: &TraySnapshot,
    main_visible: bool,
) -> (Vec<TrayMenuItem>, Vec<(u32, TrayMenuAction)>) {
    let mut root_items = Vec::new();
    let mut actions = Vec::new();
    let mut next_id = MENU_CMD_ID_BASE;
    let mut alloc = |act: TrayMenuAction| -> u32 {
        let id = next_id;
        next_id += 1;
        actions.push((id, act));
        id
    };

    // 1. 顶部窗口显隐项（默认加粗项为打开/前置主窗口）
    let show_id = alloc(TrayMenuAction::ShowMain);
    root_items.push(TrayMenuItem::Action {
        id: show_id,
        label: if main_visible {
            tr("显示主窗口", "Show Main Window")
        } else {
            tr("打开主窗口", "Open Main Window")
        }
        .into(),
        starred: false,
        enabled: true,
        is_default: true,
        danger: false,
    });

    // 2. 托盘速启（优先置顶收藏应用；超过上限时自动启用鼠标滚轮滚动）
    let quick_apps = snap.quick_launch_apps(TRAY_QUICK_LIMIT);
    let multi_vm = snap.vms.len() > 1;
    if !quick_apps.is_empty() {
        root_items.push(TrayMenuItem::Separator);
        let mut quick_items = Vec::with_capacity(quick_apps.len());
        for app in quick_apps {
            let id = alloc(TrayMenuAction::LaunchApp {
                vm_id: app.vm_id.clone(),
                alias: app.alias.clone(),
            });
            let label = if multi_vm {
                let short_vm = format_tray_menu_label(&app.vm_name, 10);
                format!("{} ({})", app.name, short_vm)
            } else {
                app.name.clone()
            };
            quick_items.push(TrayMenuItem::Action {
                id,
                label,
                starred: app.pinned,
                enabled: true,
                is_default: false,
                danger: false,
            });
        }
        root_items.push(TrayMenuItem::ScrollGroup {
            items: quick_items,
            max_visible: TRAY_QUICK_VISIBLE_MAX,
        });
    }

    // 3. 虚拟机子菜单（直连桌面、可滚轮滚动的应用列表与电源控制）
    if !snap.vms.is_empty() {
        root_items.push(TrayMenuItem::Separator);
        for vm in &snap.vms {
            let mut sub_items = Vec::new();
            let desktop_id = alloc(TrayMenuAction::LaunchDesktop {
                vm_id: vm.vm_id.clone(),
            });
            sub_items.push(TrayMenuItem::Action {
                id: desktop_id,
                label: tr("打开完整桌面", "Open Full Desktop").into(),
                starred: false,
                enabled: vm.state != VmRunState::Missing,
                is_default: false,
                danger: false,
            });

            if !vm.apps.is_empty() && vm.state != VmRunState::Missing {
                sub_items.push(TrayMenuItem::Separator);
                let mut vm_app_items = Vec::new();
                for app in vm.apps.iter().take(TRAY_VM_APP_LIMIT) {
                    let app_id = alloc(TrayMenuAction::LaunchApp {
                        vm_id: vm.vm_id.clone(),
                        alias: app.alias.clone(),
                    });
                    vm_app_items.push(TrayMenuItem::Action {
                        id: app_id,
                        label: app.name.clone(),
                        starred: app.pinned,
                        enabled: true,
                        is_default: false,
                        danger: false,
                    });
                }
                sub_items.push(TrayMenuItem::ScrollGroup {
                    items: vm_app_items,
                    max_visible: TRAY_VM_APP_VISIBLE_MAX,
                });
            }

            sub_items.push(TrayMenuItem::Separator);
            let power_entries: &[(&str, VmPowerAction)] = match vm.state {
                VmRunState::Running => &[
                    (tr("挂起", "Suspend"), VmPowerAction::Suspend),
                    (tr("关机", "Shut Down"), VmPowerAction::ShutdownSoft),
                    (tr("重启", "Restart"), VmPowerAction::Restart),
                ],
                VmRunState::Suspended => &[
                    (tr("后台恢复", "Resume Headless"), VmPowerAction::StartHeadless),
                    (tr("窗口恢复", "Resume in Window"), VmPowerAction::StartGui),
                ],
                VmRunState::Stopped => &[
                    (tr("后台开机", "Start Headless"), VmPowerAction::StartHeadless),
                    (tr("窗口开机", "Start in Window"), VmPowerAction::StartGui),
                ],
                VmRunState::Missing => &[],
            };
            if power_entries.is_empty() {
                sub_items.push(TrayMenuItem::Action {
                    id: 0,
                    label: tr("VMX 文件缺失", "VMX Missing").into(),
                    starred: false,
                    enabled: false,
                    is_default: false,
                    danger: false,
                });
            } else {
                for &(label, action) in power_entries {
                    let pid = alloc(TrayMenuAction::VmPower {
                        vm_id: vm.vm_id.clone(),
                        vmx_path: vm.vmx_path.clone(),
                        action,
                    });
                    sub_items.push(TrayMenuItem::Action {
                        id: pid,
                        label: label.into(),
                        starred: false,
                        enabled: true,
                        is_default: false,
                        danger: false,
                    });
                }
            }

            root_items.push(TrayMenuItem::SubMenu {
                label: vm.name.clone(),
                status_label: vm.state.label().into(),
                status_state: vm.state,
                items: sub_items,
            });
        }

        // 若当前有运行中虚拟机，提供一键全部挂起与全部关机快捷项
        let running_targets: Vec<(String, String)> = snap
            .vms
            .iter()
            .filter(|v| v.state == VmRunState::Running)
            .map(|v| (v.vm_id.clone(), v.vmx_path.clone()))
            .collect();
        if !running_targets.is_empty() {
            let cnt = running_targets.len();
            let sus_all_id = alloc(TrayMenuAction::SuspendAllRunning(running_targets.clone()));
            let shut_all_id = alloc(TrayMenuAction::ShutdownAllRunning(running_targets));
            root_items.push(TrayMenuItem::Separator);
            root_items.push(TrayMenuItem::Action {
                id: sus_all_id,
                label: if i18n::is_en() {
                    format!("Suspend All ({})", cnt)
                } else {
                    format!("全部挂起 ({})", cnt)
                },
                starred: false,
                enabled: true,
                is_default: false,
                danger: false,
            });
            root_items.push(TrayMenuItem::Action {
                id: shut_all_id,
                label: if i18n::is_en() {
                    format!("Shut Down All ({})", cnt)
                } else {
                    format!("全部关机 ({})", cnt)
                },
                starred: false,
                enabled: true,
                is_default: false,
                danger: false,
            });
        }
    }

    // 4. 彻底退出程序
    root_items.push(TrayMenuItem::Separator);
    let exit_id = alloc(TrayMenuAction::Exit);
    root_items.push(TrayMenuItem::Action {
        id: exit_id,
        label: tr("退出程序", "Quit").into(),
        starred: false,
        enabled: true,
        is_default: false,
        danger: true,
    });

    (root_items, actions)
}

type SharedTraySnapshot = Arc<Mutex<Arc<TraySnapshot>>>;

struct TrayThreadState {
    main_hwnd: isize,
    ctx: egui::Context,
    snapshot: SharedTraySnapshot,
    allow_real_exit: Arc<AtomicBool>,
    event_tx: Sender<TrayEvent>,
    h_icon: *mut c_void,
    msg_taskbar_created: u32,
    icon_added: bool,
    menu_open: bool,
}

/// 零依赖原生 Win32 系统托盘控制器（独立轻量消息线程，异步无阻塞启动，支持左键还原、右键速启与 Explorer 重启自愈）
pub struct TrayController {
    tray_hwnd: Arc<AtomicIsize>,
    shutdown_requested: Arc<AtomicBool>,
    snapshot: SharedTraySnapshot,
    rx: Receiver<TrayEvent>,
    join_handle: Option<JoinHandle<()>>,
}

impl TrayController {
    pub fn start(
        main_hwnd: isize,
        ctx: egui::Context,
        initial_snapshot: TraySnapshot,
        allow_real_exit: Arc<AtomicBool>,
    ) -> Self {
        let snapshot: SharedTraySnapshot = Arc::new(Mutex::new(Arc::new(initial_snapshot)));
        let snapshot_for_thread = snapshot.clone();
        let tray_hwnd = Arc::new(AtomicIsize::new(0));
        let tray_hwnd_for_thread = tray_hwnd.clone();
        let shutdown_requested = Arc::new(AtomicBool::new(false));
        let shutdown_for_thread = shutdown_requested.clone();
        let (event_tx, event_rx) = mpsc::channel();

        let handle = thread::Builder::new()
            .name("vmra-tray".into())
            .spawn(move || {
                run_tray_thread(
                    main_hwnd,
                    ctx,
                    snapshot_for_thread,
                    allow_real_exit,
                    event_tx,
                    tray_hwnd_for_thread,
                    shutdown_for_thread,
                );
            })
            .ok();

        Self {
            tray_hwnd,
            shutdown_requested,
            snapshot,
            rx: event_rx,
            join_handle: handle,
        }
    }

    pub fn snapshot_handle(&self) -> SharedTraySnapshot {
        self.snapshot.clone()
    }

    pub fn update_snapshot(&self, snap: TraySnapshot) {
        if let Ok(mut guard) = self.snapshot.lock() {
            *guard = Arc::new(snap);
        }
    }

    pub fn try_recv(&self) -> Option<TrayEvent> {
        self.rx.try_recv().ok()
    }

    pub fn shutdown(&mut self) {
        self.shutdown_requested.store(true, Ordering::Release);
        let hwnd = self.tray_hwnd.swap(0, Ordering::AcqRel);
        if hwnd != 0 {
            let h = hwnd as *mut c_void;
            win_api::post_message_raw(h, WM_CANCELMODE, 0, 0);
            win_api::post_message_raw(h, WM_TRAY_SHUTDOWN, 0, 0);
        }
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for TrayController {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn load_tray_icon(h_instance: *mut c_void) -> *mut c_void {
    unsafe {
        let cx = GetSystemMetrics(SM_CXSMICON).max(16);
        let cy = GetSystemMetrics(SM_CYSMICON).max(16);
        // 直接复用 build.rs 嵌入的多分辨率 Command 曜石双窗 PE 图标资源 (ID = 1)
        let icon = LoadImageW(
            h_instance,
            1usize as *const u16,
            IMAGE_ICON,
            cx,
            cy,
            LR_DEFAULTCOLOR | LR_SHARED,
        );
        if !icon.is_null() {
            return icon;
        }
        LoadIconW(ptr::null_mut(), IDI_APPLICATION_ID as *const u16)
    }
}

fn build_notify_icon_data(hwnd: *mut c_void, h_icon: *mut c_void) -> NotifyIconDataW {
    let mut tip = [0u16; 128];
    for (i, u) in TRAY_TOOLTIP.encode_utf16().take(127).enumerate() {
        tip[i] = u;
    }
    NotifyIconDataW {
        cb_size: std::mem::size_of::<NotifyIconDataW>() as u32,
        hwnd,
        u_id: TRAY_ICON_UID,
        u_flags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        u_callback_message: WM_TRAY_CALLBACK,
        h_icon,
        sz_tip: tip,
        dw_state: 0,
        dw_state_mask: 0,
        sz_info: [0u16; 256],
        u_timeout_or_version: 0,
        sz_info_title: [0u16; 64],
        dw_info_flags: 0,
        guid_item: Guid::default(),
        h_balloon_icon: ptr::null_mut(),
    }
}

unsafe fn ensure_tray_icon_state(hwnd: *mut c_void, state: &mut TrayThreadState, visible: bool) {
    if visible && !state.icon_added {
        let nid = build_notify_icon_data(hwnd, state.h_icon);
        if Shell_NotifyIconW(NIM_ADD, &nid) != 0 {
            state.icon_added = true;
        }
    } else if !visible && state.icon_added {
        let nid = build_notify_icon_data(hwnd, ptr::null_mut());
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        state.icon_added = false;
    }
}

fn spawn_self_cli(args: &[&str]) {
    if let Ok(exe) = std::env::current_exe() {
        let mut cmd = std::process::Command::new(exe);
        cmd.args(args);
        let _ = cmd.spawn();
    }
}

fn notify_show_main(state: &TrayThreadState) {
    win_api::show_and_focus_hwnd(state.main_hwnd);
    let _ = state.event_tx.send(TrayEvent::ShowMain);
    state.ctx.request_repaint();
}

fn dispatch_tray_power(
    state: &TrayThreadState,
    custom_vmrun: String,
    vm_id: String,
    vmx_path: String,
    action: VmPowerAction,
) {
    let snap = state.snapshot.clone();
    let tx = state.event_tx.clone();
    let ctx = state.ctx.clone();
    thread::spawn(move || {
        let res = vmware_bridge::vm_power_control(&custom_vmrun, &vmx_path, action);
        if res.is_ok() {
            let next_state = action.next_run_state();
            if let Ok(mut g) = snap.lock() {
                Arc::make_mut(&mut *g).set_vm_state_by_id(&vm_id, next_state);
            }
        }
        let need_ip = res.is_ok() && action.next_run_state() == VmRunState::Running;
        let _ = tx.send(TrayEvent::PowerDone {
            vmx_path: vmx_path.clone(),
            action,
            res,
        });
        ctx.request_repaint();

        if need_ip {
            let ip = vmware_bridge::wait_for_guest_ip_after_boot(&custom_vmrun, &vmx_path);
            let _ = tx.send(TrayEvent::BootIpReady { vm_id, ip });
            ctx.request_repaint();
        }
    });
}

fn dispatch_tray_batch_power(
    state: &TrayThreadState,
    custom_vmrun: String,
    targets: Vec<(String, String)>,
    action: VmPowerAction,
) {
    let snap = state.snapshot.clone();
    let tx = state.event_tx.clone();
    let ctx = state.ctx.clone();
    let next_state = action.next_run_state();
    let (verb_zh, verb_en) = match action {
        VmPowerAction::Suspend => ("挂起", "suspended"),
        VmPowerAction::ShutdownSoft => ("关机", "shut down"),
        _ => ("操作", "processed"),
    };
    thread::spawn(move || {
        let mut ok_cnt = 0usize;
        let mut err_msgs: Vec<String> = Vec::new();
        for (vm_id, vmx_path) in targets {
            let res = vmware_bridge::vm_power_control(&custom_vmrun, &vmx_path, action);
            match &res {
                Ok(_) => {
                    ok_cnt += 1;
                    if let Ok(mut g) = snap.lock() {
                        Arc::make_mut(&mut *g).set_vm_state_by_id(&vm_id, next_state);
                    }
                }
                Err(e) => err_msgs.push(e.clone()),
            }
            let _ = tx.send(TrayEvent::PowerDone {
                vmx_path,
                action,
                res,
            });
        }
        let summary = if err_msgs.is_empty() {
            Ok(if i18n::is_en() {
                format!("Tray {} {} running VM(s)", verb_en, ok_cnt)
            } else {
                format!("已通过托盘{}全部 {} 台运行中虚拟机", verb_zh, ok_cnt)
            })
        } else {
            Err(if i18n::is_en() {
                format!(
                    "{} {}, {} failed: {}",
                    verb_en,
                    ok_cnt,
                    err_msgs.len(),
                    err_msgs.join("; ")
                )
            } else {
                format!(
                    "已{} {} 台，{} 台失败：{}",
                    verb_zh,
                    ok_cnt,
                    err_msgs.len(),
                    err_msgs.join("；")
                )
            })
        };
        let _ = tx.send(TrayEvent::BatchPowerDone(summary));
        ctx.request_repaint();
    });
}

/// 纯函数：判断托盘“退出程序”时主窗口是否处于 Windows 不派发 WM_PAINT 的隐藏/最小化态，
/// 若是则必须在托盘线程摘除图标并销毁托盘窗口后直接退出进程，避免残留无图标僵尸进程占用单实例锁。
fn should_fast_exit_from_tray(main_visible: bool, main_iconic: bool) -> bool {
    !main_visible || main_iconic
}

unsafe fn perform_graceful_app_exit(hwnd: *mut c_void, state: &mut TrayThreadState) {
    ensure_tray_icon_state(hwnd, state, false);
    state.allow_real_exit.store(true, Ordering::SeqCst);
    let main_visible = win_api::is_window_visible_hwnd(state.main_hwnd);
    let main_iconic = win_api::is_window_iconic_hwnd(state.main_hwnd);
    if should_fast_exit_from_tray(main_visible, main_iconic) {
        // 主窗口隐藏在托盘或最小化时，Windows 不会向其投递 WM_PAINT，eframe 无法唤醒 update() 响应关闭；
        // 先等待可能进行中的写盘安全落盘，再销毁托盘宿主窗口并退出进程，由内核立刻释放单实例互斥锁。
        crate::store::flush_pending_store_io();
        set_window_user_data(hwnd, 0);
        let _ = DestroyWindow(hwnd);
        std::process::exit(0);
    }
    let _ = state.event_tx.send(TrayEvent::RequestExit);
    state
        .ctx
        .send_viewport_cmd(egui::ViewportCommand::Close);
    state.ctx.request_repaint();
    win_api::post_close_hwnd(state.main_hwnd);
    // 兜底安全阀：即使主窗口在退出途中被遮挡/最小化导致 WM_PAINT 延迟，也确保 600ms 内彻底退出不留僵尸
    thread::spawn(|| {
        thread::sleep(std::time::Duration::from_millis(600));
        crate::store::flush_pending_store_io();
        std::process::exit(0);
    });
}

unsafe fn execute_tray_menu_action(
    hwnd: *mut c_void,
    state: &mut TrayThreadState,
    custom_vmrun_path: &str,
    action: TrayMenuAction,
) {
    match action {
        TrayMenuAction::ShowMain => notify_show_main(state),
        TrayMenuAction::LaunchApp { vm_id, alias } => {
            spawn_self_cli(&["--launch", &vm_id, &alias]);
        }
        TrayMenuAction::LaunchDesktop { vm_id } => {
            spawn_self_cli(&["--desktop", &vm_id]);
        }
        TrayMenuAction::VmPower {
            vm_id,
            vmx_path,
            action,
        } => {
            dispatch_tray_power(
                state,
                custom_vmrun_path.to_string(),
                vm_id,
                vmx_path,
                action,
            );
        }
        TrayMenuAction::SuspendAllRunning(targets) => {
            dispatch_tray_batch_power(
                state,
                custom_vmrun_path.to_string(),
                targets,
                VmPowerAction::Suspend,
            );
        }
        TrayMenuAction::ShutdownAllRunning(targets) => {
            dispatch_tray_batch_power(
                state,
                custom_vmrun_path.to_string(),
                targets,
                VmPowerAction::ShutdownSoft,
            );
        }
        TrayMenuAction::Exit => {
            perform_graceful_app_exit(hwnd, state);
        }
    }
}

/// 弹出深色托盘右键菜单：严格在进入模态消息循环前释放 `&mut TrayThreadState`，
/// 杜绝嵌套消息重入 `tray_wnd_proc` 时产生 Rust aliasing `&mut` 未定义行为。
unsafe fn show_tray_context_menu(hwnd: *mut c_void, state_ptr: *mut TrayThreadState) {
    let (snap, main_hwnd) = {
        let state = &mut *state_ptr;
        if state.menu_open {
            return;
        }
        state.menu_open = true;
        let snap = state
            .snapshot
            .lock()
            .map(|g| Arc::clone(&*g))
            .unwrap_or_else(|_| Arc::new(TraySnapshot::default()));
        (snap, state.main_hwnd)
    };

    let main_visible = win_api::is_window_visible_hwnd(main_hwnd);
    let (items, actions) = build_tray_menu_spec(&snap, main_visible);
    let chosen = show_dark_popup_menu(hwnd, &items);

    // 模态菜单返回后重新校验窗口状态指针，避免退出消息期间已摘除指针导致悬垂引用
    let live_ptr = get_window_user_data(hwnd) as *mut TrayThreadState;
    if live_ptr.is_null() {
        return;
    }
    let state = &mut *live_ptr;
    state.menu_open = false;

    if chosen != 0 {
        if let Some((_, act)) = actions.into_iter().find(|(id, _)| *id == chosen) {
            execute_tray_menu_action(hwnd, state, &snap.custom_vmrun_path, act);
        }
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: *mut c_void,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    let ptr_val = get_window_user_data(hwnd);
    if ptr_val != 0 {
        let state_ptr = ptr_val as *mut TrayThreadState;
        let msg_taskbar_created = (*state_ptr).msg_taskbar_created;
        if msg_taskbar_created != 0 && msg == msg_taskbar_created {
            // Explorer 重启后自动重新注册托盘图标，避免图标丢失
            let state = &mut *state_ptr;
            state.icon_added = false;
            ensure_tray_icon_state(hwnd, state, true);
            return 0;
        }
        match msg {
            WM_TRAY_CALLBACK => {
                let mouse_msg = (lparam as u32) & 0xFFFF;
                match mouse_msg {
                    WM_LBUTTONUP | WM_LBUTTONDBLCLK => notify_show_main(&*state_ptr),
                    WM_RBUTTONUP | WM_CONTEXTMENU => show_tray_context_menu(hwnd, state_ptr),
                    _ => {}
                }
                return 0;
            }
            WM_TRAY_FORCE_EXIT => {
                perform_graceful_app_exit(hwnd, &mut *state_ptr);
                return 0;
            }
            WM_TRAY_SHUTDOWN => {
                ensure_tray_icon_state(hwnd, &mut *state_ptr, false);
                // 先清空 user_data 再 DestroyWindow，防止同步 WM_DESTROY 重入时重复借用 state_ptr
                set_window_user_data(hwnd, 0);
                let _ = DestroyWindow(hwnd);
                return 0;
            }
            WM_DESTROY => {
                ensure_tray_icon_state(hwnd, &mut *state_ptr, false);
                PostQuitMessage(0);
                return 0;
            }
            _ => {}
        }
    } else if msg == WM_DESTROY {
        PostQuitMessage(0);
        return 0;
    }

    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn run_tray_thread(
    main_hwnd: isize,
    ctx: egui::Context,
    snapshot: SharedTraySnapshot,
    allow_real_exit: Arc<AtomicBool>,
    event_tx: Sender<TrayEvent>,
    tray_hwnd_slot: Arc<AtomicIsize>,
    shutdown_requested: Arc<AtomicBool>,
) {
    if shutdown_requested.load(Ordering::Acquire) {
        return;
    }
    unsafe {
        let h_instance = GetModuleHandleW(ptr::null());
        let class_w = win_api::to_wide_null(OsStr::new(TRAY_CLASS_NAME));
        let title_w = win_api::to_wide_null(OsStr::new("VMwareRemoteAppTrayHost"));

        static REGISTER_TRAY_CLASS: Once = Once::new();
        REGISTER_TRAY_CLASS.call_once(|| {
            let wc = WndClassExW {
                cb_size: std::mem::size_of::<WndClassExW>() as u32,
                style: 0,
                lpfn_wnd_proc: Some(tray_wnd_proc),
                cb_cls_extra: 0,
                cb_wnd_extra: 0,
                h_instance,
                h_icon: ptr::null_mut(),
                h_cursor: ptr::null_mut(),
                h_br_background: ptr::null_mut(),
                lpsz_menu_name: ptr::null(),
                lpsz_class_name: class_w.as_ptr(),
                h_icon_sm: ptr::null_mut(),
            };
            let _ = RegisterClassExW(&wc);
        });

        // 使用不可见的零尺寸顶层 ToolWindow（而非 HWND_MESSAGE），才能正常接收 TaskbarCreated 广播
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class_w.as_ptr(),
            title_w.as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            h_instance,
            ptr::null_mut(),
        );
        if hwnd.is_null() {
            return;
        }

        let taskbar_msg_w = win_api::to_wide_null(OsStr::new("TaskbarCreated"));
        let msg_taskbar_created = RegisterWindowMessageW(taskbar_msg_w.as_ptr());
        let h_icon = load_tray_icon(h_instance);

        let state_box = Box::new(TrayThreadState {
            main_hwnd,
            ctx,
            snapshot,
            allow_real_exit,
            event_tx,
            h_icon,
            msg_taskbar_created,
            icon_added: false,
            menu_open: false,
        });
        let state_ptr = Box::into_raw(state_box);
        set_window_user_data(hwnd, state_ptr as isize);

        tray_hwnd_slot.store(hwnd as isize, Ordering::Release);
        if shutdown_requested.load(Ordering::Acquire) {
            tray_hwnd_slot.store(0, Ordering::Release);
            set_window_user_data(hwnd, 0);
            let _ = DestroyWindow(hwnd);
            let _ = Box::from_raw(state_ptr);
            return;
        }

        ensure_tray_icon_state(hwnd, &mut *state_ptr, true);

        let mut msg: MsgW = std::mem::zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        tray_hwnd_slot.store(0, Ordering::Release);
        set_window_user_data(hwnd, 0);
        let _ = Box::from_raw(state_ptr);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{PublishedApp, VmRecord};

    #[test]
    fn test_win32_tray_struct_abi_sizes() {
        #[cfg(target_pointer_width = "64")]
        {
            assert_eq!(std::mem::size_of::<NotifyIconDataW>(), 976);
            assert_eq!(std::mem::size_of::<WndClassExW>(), 80);
            assert_eq!(std::mem::size_of::<MsgW>(), 48);
        }
    }

    #[test]
    fn test_tray_snapshot_quick_launch_priority_and_signature() {
        let mut store = AppStore::default();
        let mut vm = VmRecord::from_vmx("pc01".into(), r"D:\pc01.vmx".into(), "Win10".into());
        vm.published_apps.push(PublishedApp {
            alias: "edge".into(),
            name: "Microsoft Edge".into(),
            path: r"C:\msedge.exe".into(),
            icon_png_b64: None,
            pinned: false,
            last_launched_ts: 200,
            cmdline: String::new(),
        });
        vm.published_apps.push(PublishedApp {
            alias: "qq".into(),
            name: "QQ".into(),
            path: r"C:\QQ.exe".into(),
            icon_png_b64: None,
            pinned: true,
            last_launched_ts: 100,
            cmdline: String::new(),
        });
        store.vms.push(vm);

        let mut state_map = HashMap::new();
        state_map.insert(normalize_vmx_key(r"D:\pc01.vmx"), VmRunState::Running);

        let snap = TraySnapshot::from_store(&store, &state_map);
        let quick = snap.quick_launch_apps(8);
        assert_eq!(quick.len(), 1);
        assert_eq!(quick[0].alias, "qq");

        store.vms[0].published_apps[1].pinned = false;
        let snap2 = TraySnapshot::from_store(&store, &state_map);
        let quick2 = snap2.quick_launch_apps(8);
        assert!(quick2.is_empty());
        let (items_unpinned, _) = build_tray_menu_spec(&snap2, true);
        assert!(!items_unpinned
            .iter()
            .any(|it| matches!(it, TrayMenuItem::ScrollGroup { .. })));

        let sig1 = TraySnapshot::compute_signature(&store, &state_map);
        let sig2 = TraySnapshot::compute_signature(&store, &state_map);
        assert_eq!(sig1, sig2);
        state_map.insert(normalize_vmx_key(r"D:\pc01.vmx"), VmRunState::Suspended);
        let sig3 = TraySnapshot::compute_signature(&store, &state_map);
        assert_ne!(sig1, sig3);
    }

    #[test]
    fn test_build_tray_menu_spec_multi_vm_truncation_missing_and_suspend_all() {
        let mut store = AppStore::default();
        let mut vm1 = VmRecord::from_vmx("Win11".into(), r"D:\w11.vmx".into(), "Win11".into());
        for i in 0..20 {
            vm1.published_apps.push(PublishedApp {
                alias: format!("app_{:02}", i),
                name: format!("App {:02}", i),
                path: format!(r"C:\app_{}.exe", i),
                icon_png_b64: None,
                pinned: i == 0,
                last_launched_ts: i as u64,
                cmdline: String::new(),
            });
        }
        let vm2 = VmRecord::from_vmx("MissingVM".into(), r"D:\gone.vmx".into(), "Win10".into());
        let vm1_id = vm1.id.clone();
        store.vms.push(vm1);
        store.vms.push(vm2);

        let mut state_map = HashMap::new();
        state_map.insert(normalize_vmx_key(r"D:\w11.vmx"), VmRunState::Running);
        state_map.insert(normalize_vmx_key(r"D:\gone.vmx"), VmRunState::Missing);

        let mut snap = TraySnapshot::from_store(&store, &state_map);
        let (items, actions) = build_tray_menu_spec(&snap, true);

        // 顶部显隐项：显示主窗口（默认加粗项）
        assert!(matches!(
            &items[0],
            TrayMenuItem::Action { label, is_default: true, .. }
                if label == tr("显示主窗口", "Show Main Window")
        ));
        // 多机场景下速启项封装在 ScrollGroup 中，应带 (Win11) 后缀、starred = true 且仅显示置顶项
        let quick_group = items
            .iter()
            .find_map(|it| match it {
                TrayMenuItem::ScrollGroup { items, max_visible } => Some((items, *max_visible)),
                _ => None,
            })
            .expect("应包含速启应用 ScrollGroup");
        assert_eq!(quick_group.1, TRAY_QUICK_VISIBLE_MAX);
        assert!(quick_group.0.iter().any(|it| matches!(
            it,
            TrayMenuItem::Action { label, starred: true, .. } if label == "App 00 (Win11)"
        )));

        // Win11 子菜单中应用列表封装在 ScrollGroup 中（20 个应用全部保留并支持滚轮滚动，视口上限 8 行）
        let vm1_sub = items
            .iter()
            .find_map(|it| match it {
                TrayMenuItem::SubMenu { label, status_label, items, .. }
                    if label == "Win11" && status_label == VmRunState::Running.label() => Some(items),
                _ => None,
            })
            .expect("应包含 Win11 子菜单");
        let (vm1_apps, vm1_max_vis) = vm1_sub
            .iter()
            .find_map(|it| match it {
                TrayMenuItem::ScrollGroup { items, max_visible } => Some((items, *max_visible)),
                _ => None,
            })
            .expect("Win11 子菜单应包含应用 ScrollGroup");
        assert_eq!(vm1_max_vis, TRAY_VM_APP_VISIBLE_MAX);
        assert_eq!(vm1_apps.len(), 20);

        // Missing VM 子菜单禁用桌面和提示 VMX 文件缺失
        let vm2_sub = items
            .iter()
            .find_map(|it| match it {
                TrayMenuItem::SubMenu { label, items, .. } if label == "MissingVM" => Some(items),
                _ => None,
            })
            .expect("应包含 MissingVM 子菜单");
        assert!(matches!(
            &vm2_sub[0],
            TrayMenuItem::Action { label, enabled: false, .. }
                if label == tr("打开完整桌面", "Open Full Desktop")
        ));
        assert!(vm2_sub.iter().any(|it| matches!(
            it,
            TrayMenuItem::Action { label, enabled: false, .. }
                if label == tr("VMX 文件缺失", "VMX Missing")
        )));

        // 应包含全部挂起 (1)、全部关机 (1) 与红色退出程序
        assert!(actions
            .iter()
            .any(|(_, a)| matches!(a, TrayMenuAction::SuspendAllRunning(t) if t.len() == 1)));
        assert!(actions
            .iter()
            .any(|(_, a)| matches!(a, TrayMenuAction::ShutdownAllRunning(t) if t.len() == 1)));
        assert!(items.iter().any(|it| matches!(
            it,
            TrayMenuItem::Action { label, danger: true, .. }
                if label == tr("退出程序", "Quit")
        )));
        assert!(actions.iter().any(|(_, a)| matches!(a, TrayMenuAction::Exit)));

        // 状态更新与隐藏态验证
        snap.set_vm_state_by_id(&vm1_id, VmRunState::Suspended);
        let (items_hidden, actions_hidden) = build_tray_menu_spec(&snap, false);
        assert!(matches!(
            &items_hidden[0],
            TrayMenuItem::Action { label, .. } if label == tr("打开主窗口", "Open Main Window")
        ));
        assert!(!actions_hidden.iter().any(|(_, a)| matches!(
            a,
            TrayMenuAction::SuspendAllRunning(_) | TrayMenuAction::ShutdownAllRunning(_)
        )));

        let mut known = HashMap::new();
        known.insert(
            normalize_vmx_key(r"D:\w11.vmx"),
            (VmRunState::Running, Some("10.0.0.2".into())),
        );
        snap.update_vm_states_from_known(&known);
        assert_eq!(snap.vms[0].state, VmRunState::Running);

        // 隐藏在托盘或最小化态时必须走托盘直接退出路径，避免 WM_PAINT 缺失导致僵尸进程
        assert!(should_fast_exit_from_tray(false, false));
        assert!(should_fast_exit_from_tray(true, true));
        assert!(should_fast_exit_from_tray(false, true));
        assert!(!should_fast_exit_from_tray(true, false));
    }
}
