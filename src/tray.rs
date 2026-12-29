use crate::i18n::{self, tr};
use crate::model::{cmp_str_ignore_case, AppStore, VmRunState};
use crate::store;
use crate::tray_menu::{
    decode_png_to_tray_icon, format_tray_menu_label, placeholder_icon_label, show_dark_popup_menu,
    TrayIconBitmap, TrayMenuIcon, TrayMenuItem,
};
use crate::vmware_bridge::{self, normalize_vmx_key, normalize_vmx_key_into, VmPowerAction};
use crate::win_api::{self, Guid};
use crate::win_api::ffi::{
    get_window_user_data, set_window_user_data, CreateWindowExW, DefWindowProcW, DestroyWindow,
    DispatchMessageW, GetMessageW, GetModuleHandleW, MsgW, PostQuitMessage, RegisterClassExW,
    TranslateMessage, WndClassExW, WM_APP, WM_CANCELMODE, WM_DESTROY, WM_LBUTTONUP, WM_RBUTTONUP,
    WM_TIMER, WM_TRAY_FORCE_EXIT, WM_TRAY_REFRESH_ICON, WM_TRAY_SETTLE_HIDDEN, WM_TRAY_SHOW_MAIN,
    WM_TRAY_SHUTDOWN, WS_EX_TOOLWINDOW, WS_POPUP,
};
use eframe::egui;
use std::collections::HashMap;
use std::ffi::{c_void, OsStr};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, Once};
use std::thread::{self, JoinHandle};
use std::time::Duration;

// 标准 Win32 系统托盘常量（全部采用公开文档化 API）
const NIM_ADD: u32 = 0x0000_0000;
const NIM_MODIFY: u32 = 0x0000_0001;
const NIM_DELETE: u32 = 0x0000_0002;
const NIF_MESSAGE: u32 = 0x0000_0001;
const NIF_ICON: u32 = 0x0000_0002;
const NIF_TIP: u32 = 0x0000_0004;

const WM_CONTEXTMENU: u32 = 0x007B;
const WM_LBUTTONDBLCLK: u32 = 0x0203;
const WM_TRAY_CALLBACK: u32 = WM_APP + 1;
const TRAY_WATCH_TIMER_ID: usize = 1;
const TRAY_WATCH_INTERVAL_MS: u32 = 2000;
const TRAY_SETTLE_TIMER_ID: usize = 2;
const TRAY_SETTLE_DELAY_MS: u32 = 80;
const TRAY_SETTLE_PASSES: u8 = 2;
const HIDDEN_MAIN_CPU_SPIN_THRESHOLD_MS: u64 = 150;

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
    fn SetTimer(
        hwnd: *mut c_void,
        n_id_event: usize,
        u_elapse: u32,
        lp_timer_func: *const c_void,
    ) -> usize;
    fn KillTimer(hwnd: *mut c_void, u_id_event: usize) -> i32;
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
    last_ip: String,
    rdp_port: u16,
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
                    last_ip: vm.last_ip.clone(),
                    rdp_port: vm.rdp_port,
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

    /// 零堆分配快速指纹（循环外复用单个归一化缓冲）
    #[cfg(test)]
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
            if let Some((st, ip_opt)) = known_states.get(&key) {
                vm.state = *st;
                if let Some(ip) = ip_opt {
                    if !ip.is_empty() {
                        vm.last_ip = ip.clone();
                    }
                }
            }
        }
    }

    /// 统计本软件库中当前处于运行中的虚拟机数量（决定托盘右下角绿三角角标与悬停提示）
    fn running_vm_count(&self) -> usize {
        self.vms
            .iter()
            .filter(|v| v.state == VmRunState::Running)
            .count()
    }

    /// 由托盘右键即时快查同步虚拟机运行态，返回是否有任意状态发生变化
    pub fn apply_vm_states_only(&mut self, states: &HashMap<String, VmRunState>) -> bool {
        let mut changed = false;
        for vm in &mut self.vms {
            let key = normalize_vmx_key(&vm.vmx_path);
            if let Some(&st) = states.get(&key) {
                if vm.state != st {
                    vm.state = st;
                    changed = true;
                }
            }
        }
        changed
    }

    /// 由托盘电源操作线程或空闲自动回收线程即时更新单台虚拟机运行态
    pub fn set_vm_state_by_id(&mut self, vm_id: &str, state: VmRunState) {
        if let Some(vm) = self.vms.iter_mut().find(|v| v.vm_id == vm_id) {
            vm.state = state;
        }
    }

    /// 同步单台虚拟机的实时 Guest IP（供空闲监控检测到 DHCP 换 IP 时刷新托盘快照）
    pub fn set_vm_ip_by_id(&mut self, vm_id: &str, ip: &str) {
        let trimmed = ip.trim();
        if trimmed.is_empty() {
            return;
        }
        if let Some(vm) = self.vms.iter_mut().find(|v| v.vm_id == vm_id) {
            vm.last_ip = trimmed.to_string();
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
    RdpDisconnected {
        vm_id: String,
        vm_name: String,
        count: usize,
    },
    BatchPowerDone(Result<String, String>),
    StatesRefreshed {
        states: HashMap<String, VmRunState>,
        scan_start_epoch: u64,
    },
    RequestExit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TrayPowerTarget {
    vm_id: String,
    vmx_path: String,
    last_ip: String,
    rdp_port: u16,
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
    DisconnectRdp {
        target: TrayPowerTarget,
        vm_name: String,
    },
    VmPower {
        target: TrayPowerTarget,
        action: VmPowerAction,
    },
    SuspendAllRunning(Vec<TrayPowerTarget>),
    ShutdownAllRunning(Vec<TrayPowerTarget>),
    Exit,
}

type TrayAppIconCache = HashMap<(String, String), Option<Arc<TrayIconBitmap>>>;

fn resolve_app_menu_icon(
    cache: Option<&mut TrayAppIconCache>,
    vm_id: &str,
    alias: &str,
    app_name: &str,
) -> TrayMenuIcon {
    if let Some(cache) = cache {
        let key = (vm_id.to_string(), alias.to_string());
        let entry = cache.entry(key).or_insert_with(|| {
            store::load_icon_png_bytes(vm_id, alias)
                .and_then(|bytes| decode_png_to_tray_icon(&bytes))
        });
        if let Some(bmp) = entry.as_ref() {
            return TrayMenuIcon::Bitmap(Arc::clone(bmp));
        }
    }
    TrayMenuIcon::Placeholder(placeholder_icon_label(app_name))
}

fn format_tray_tooltip(running_count: usize) -> String {
    if running_count == 0 {
        TRAY_TOOLTIP.to_string()
    } else if i18n::is_en() {
        format!("{} ({} running)", TRAY_TOOLTIP, running_count)
    } else {
        format!("{}（运行中：{} 台）", TRAY_TOOLTIP, running_count)
    }
}

fn build_tray_menu_spec(
    snap: &TraySnapshot,
    main_visible: bool,
    active_mstsc: &std::collections::HashSet<(std::net::Ipv4Addr, u16)>,
    mut icon_cache: Option<&mut TrayAppIconCache>,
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

    // 1. 顶部窗口显隐项（默认加粗项，统一叫「显示主窗口」）
    let _ = main_visible;
    let show_id = alloc(TrayMenuAction::ShowMain);
    root_items.push(TrayMenuItem::Action {
        id: show_id,
        label: tr("显示主窗口", "Show Main Window").into(),
        icon: None,
        starred: false,
        enabled: true,
        is_default: true,
        danger: false,
    });

    // 2. 托盘速启（优先置顶收藏应用；带 16×16 软件专属图标，超出上限支持滚轮滚动）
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
            let icon = resolve_app_menu_icon(
                icon_cache.as_deref_mut(),
                &app.vm_id,
                &app.alias,
                &app.name,
            );
            quick_items.push(TrayMenuItem::Action {
                id,
                label,
                icon: Some(icon),
                starred: false,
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

    // 3. 虚拟机子菜单（超过 6 台自动启用滚轮滚动组，避免低分屏下把底部「退出」挤出屏幕）
    if !snap.vms.is_empty() {
        root_items.push(TrayMenuItem::Separator);
        let mut vm_menu_items = Vec::with_capacity(snap.vms.len());
        for vm in &snap.vms {
            let mut sub_items = Vec::new();
            let desktop_id = alloc(TrayMenuAction::LaunchDesktop {
                vm_id: vm.vm_id.clone(),
            });
            sub_items.push(TrayMenuItem::Action {
                id: desktop_id,
                label: tr("打开完整桌面", "Open Full Desktop").into(),
                icon: None,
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
                    let icon = resolve_app_menu_icon(
                        icon_cache.as_deref_mut(),
                        &vm.vm_id,
                        &app.alias,
                        &app.name,
                    );
                    vm_app_items.push(TrayMenuItem::Action {
                        id: app_id,
                        label: app.name.clone(),
                        icon: Some(icon),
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
            if vm.state == VmRunState::Running {
                let connected = vm
                    .last_ip
                    .trim()
                    .parse::<std::net::Ipv4Addr>()
                    .map(|ip| active_mstsc.contains(&(ip, vm.rdp_port)))
                    .unwrap_or(false);
                if connected {
                    let disc_id = alloc(TrayMenuAction::DisconnectRdp {
                        target: TrayPowerTarget {
                            vm_id: vm.vm_id.clone(),
                            vmx_path: vm.vmx_path.clone(),
                            last_ip: vm.last_ip.clone(),
                            rdp_port: vm.rdp_port,
                        },
                        vm_name: vm.name.clone(),
                    });
                    sub_items.push(TrayMenuItem::Action {
                        id: disc_id,
                        label: tr("断开连接", "Disconnect").into(),
                        icon: None,
                        starred: false,
                        enabled: true,
                        is_default: false,
                        danger: false,
                    });
                    sub_items.push(TrayMenuItem::Separator);
                }
            }
            let power_entries: &[(&str, VmPowerAction)] = match vm.state {
                VmRunState::Running => &[
                    (tr("挂起", "Suspend"), VmPowerAction::Suspend),
                    (tr("关机", "Shut Down"), VmPowerAction::ShutdownSoft),
                    (tr("重启", "Restart"), VmPowerAction::Restart),
                ],
                VmRunState::Suspended => &[
                    (tr("静默唤醒", "Resume Headless"), VmPowerAction::StartHeadless),
                    (tr("窗口唤醒", "Resume in Window"), VmPowerAction::StartGui),
                ],
                VmRunState::Stopped => &[
                    (tr("静默开机", "Start Headless"), VmPowerAction::StartHeadless),
                    (tr("窗口开机", "Start in Window"), VmPowerAction::StartGui),
                ],
                VmRunState::Missing => &[],
            };
            if power_entries.is_empty() {
                sub_items.push(TrayMenuItem::Action {
                    id: 0,
                    label: tr("VMX 文件缺失", "VMX Missing").into(),
                    icon: None,
                    starred: false,
                    enabled: false,
                    is_default: false,
                    danger: false,
                });
            } else {
                for &(label, action) in power_entries {
                    let pid = alloc(TrayMenuAction::VmPower {
                        target: TrayPowerTarget {
                            vm_id: vm.vm_id.clone(),
                            vmx_path: vm.vmx_path.clone(),
                            last_ip: vm.last_ip.clone(),
                            rdp_port: vm.rdp_port,
                        },
                        action,
                    });
                    sub_items.push(TrayMenuItem::Action {
                        id: pid,
                        label: label.into(),
                        icon: None,
                        starred: false,
                        enabled: true,
                        is_default: false,
                        danger: false,
                    });
                }
            }

            vm_menu_items.push(TrayMenuItem::SubMenu {
                label: vm.name.clone(),
                status_label: vm.state.label().into(),
                status_state: vm.state,
                items: sub_items,
            });
        }
        if vm_menu_items.len() > 6 {
            root_items.push(TrayMenuItem::ScrollGroup {
                items: vm_menu_items,
                max_visible: 6,
            });
        } else {
            root_items.extend(vm_menu_items);
        }

        // 若当前有运行中虚拟机，提供一键全部挂起与全部关机快捷项
        let running_targets: Vec<TrayPowerTarget> = snap
            .vms
            .iter()
            .filter(|v| v.state == VmRunState::Running)
            .map(|v| TrayPowerTarget {
                vm_id: v.vm_id.clone(),
                vmx_path: v.vmx_path.clone(),
                last_ip: v.last_ip.clone(),
                rdp_port: v.rdp_port,
            })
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
                icon: None,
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
                icon: None,
                starred: false,
                enabled: true,
                is_default: false,
                danger: false,
            });
        }
    }

    // 4. 彻底退出软件
    root_items.push(TrayMenuItem::Separator);
    let exit_id = alloc(TrayMenuAction::Exit);
    root_items.push(TrayMenuItem::Action {
        id: exit_id,
        label: tr("退出", "Quit").into(),
        icon: None,
        starred: false,
        enabled: true,
        is_default: false,
        danger: true,
    });

    (root_items, actions)
}

pub type SharedTraySnapshot = Arc<Mutex<Arc<TraySnapshot>>>;

struct TrayThreadState {
    main_hwnd: isize,
    main_thread_handle: isize,
    main_window_visible: Arc<AtomicBool>,
    settle_pending: Arc<AtomicBool>,
    tray_hwnd_slot: Arc<AtomicIsize>,
    ctx: egui::Context,
    snapshot: SharedTraySnapshot,
    allow_real_exit: Arc<AtomicBool>,
    power_state_epoch: Arc<AtomicU64>,
    icon_cache_epoch: Arc<AtomicU64>,
    seen_icon_cache_epoch: u64,
    event_tx: Sender<TrayEvent>,
    h_icon_idle: *mut c_void,
    h_icon_running: *mut c_void,
    msg_taskbar_created: u32,
    icon_added: bool,
    last_icon_running: bool,
    last_running_count: usize,
    last_tip_en: bool,
    last_vmx_pids: Vec<u32>,
    recheck_countdown: u8,
    sync_in_flight: Arc<AtomicBool>,
    app_icon_cache: TrayAppIconCache,
    menu_open: bool,
    settle_steps_remaining: u8,
    last_hidden_main_cpu_100ns: Option<u64>,
}

impl Drop for TrayThreadState {
    fn drop(&mut self) {
        if self.main_thread_handle != 0 {
            win_api::close_handle_raw(self.main_thread_handle);
            self.main_thread_handle = 0;
        }
    }
}

/// 零依赖原生 Win32 系统托盘控制器（独立轻量消息线程，异步无阻塞启动，支持左键还原、右键速启与 Explorer 重启自愈）
pub struct TrayController {
    tray_hwnd: Arc<AtomicIsize>,
    shutdown_requested: Arc<AtomicBool>,
    settle_pending: Arc<AtomicBool>,
    icon_cache_epoch: Arc<AtomicU64>,
    snapshot: SharedTraySnapshot,
    rx: Receiver<TrayEvent>,
    join_handle: Option<JoinHandle<()>>,
}

impl TrayController {
    pub fn start(
        main_hwnd: isize,
        ctx: egui::Context,
        initial_snapshot: TraySnapshot,
        main_window_visible: Arc<AtomicBool>,
        allow_real_exit: Arc<AtomicBool>,
        power_state_epoch: Arc<AtomicU64>,
    ) -> Self {
        let snapshot: SharedTraySnapshot = Arc::new(Mutex::new(Arc::new(initial_snapshot)));
        let snapshot_for_thread = snapshot.clone();
        let tray_hwnd = Arc::new(AtomicIsize::new(0));
        let tray_hwnd_for_thread = tray_hwnd.clone();
        let shutdown_requested = Arc::new(AtomicBool::new(false));
        let shutdown_for_thread = shutdown_requested.clone();
        let settle_pending = Arc::new(AtomicBool::new(false));
        let settle_for_thread = settle_pending.clone();
        let icon_cache_epoch = Arc::new(AtomicU64::new(0));
        let icon_epoch_for_thread = icon_cache_epoch.clone();
        // 在主 UI 线程上下文复制自身只读查询句柄，供托盘安全阀 0 成本检测隐藏态异常空转
        let main_thread_handle = win_api::duplicate_current_thread_query_handle();
        let (event_tx, event_rx) = mpsc::channel();

        let handle = thread::Builder::new()
            .name("vmra-tray".into())
            .spawn(move || {
                run_tray_thread(
                    main_hwnd,
                    main_thread_handle,
                    main_window_visible,
                    settle_for_thread,
                    ctx,
                    snapshot_for_thread,
                    allow_real_exit,
                    power_state_epoch,
                    icon_epoch_for_thread,
                    event_tx,
                    tray_hwnd_for_thread,
                    shutdown_for_thread,
                );
            })
            .ok();
        if handle.is_none() && main_thread_handle != 0 {
            win_api::close_handle_raw(main_thread_handle);
        }

        Self {
            tray_hwnd,
            shutdown_requested,
            settle_pending,
            icon_cache_epoch,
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
        self.notify_icon_refresh();
    }

    /// 通知托盘线程下次弹出菜单前清空应用图标缓存（应用同步/发布/删除后立即生效）
    pub fn invalidate_icon_cache(&self) {
        self.icon_cache_epoch.fetch_add(1, Ordering::Release);
    }

    pub fn notify_icon_refresh(&self) {
        post_tray_icon_refresh(&self.tray_hwnd);
    }

    /// 主窗口刚隐藏到托盘后请求一次 80ms×2 延迟排空 WM_PAINT，彻底消除 eframe ControlFlow::Poll 残留空转
    pub fn notify_hidden_settle(&self) {
        // 先置 settle_pending 再读 tray_hwnd（SeqCst 配合托盘线程先写 tray_hwnd 再 swap settle_pending），杜绝启动竞态丢失
        self.settle_pending.store(true, Ordering::SeqCst);
        let hwnd = self.tray_hwnd.load(Ordering::SeqCst);
        if hwnd != 0 {
            win_api::post_message_raw(hwnd as *mut c_void, WM_TRAY_SETTLE_HIDDEN, 0, 0);
        }
    }

    pub fn try_recv(&self) -> Option<TrayEvent> {
        self.rx.try_recv().ok()
    }

    pub fn shutdown(&mut self) {
        self.shutdown_requested.store(true, Ordering::SeqCst);
        let hwnd = self.tray_hwnd.swap(0, Ordering::SeqCst);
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

fn load_tray_icon_res(h_instance: *mut c_void, res_id: usize) -> *mut c_void {
    unsafe {
        let cx = GetSystemMetrics(SM_CXSMICON).max(16);
        let cy = GetSystemMetrics(SM_CYSMICON).max(16);
        // 复用 build.rs 嵌入的多分辨率 Command 曜石双窗 PE 图标资源（1 = 待机，2 = 运行中带右下角绿三角 ▶）
        let icon = LoadImageW(
            h_instance,
            res_id as *const u16,
            IMAGE_ICON,
            cx,
            cy,
            LR_DEFAULTCOLOR | LR_SHARED,
        );
        if !icon.is_null() {
            return icon;
        }
        if res_id != 1 {
            let fallback = LoadImageW(
                h_instance,
                1usize as *const u16,
                IMAGE_ICON,
                cx,
                cy,
                LR_DEFAULTCOLOR | LR_SHARED,
            );
            if !fallback.is_null() {
                return fallback;
            }
        }
        LoadIconW(ptr::null_mut(), IDI_APPLICATION_ID as *const u16)
    }
}

fn build_notify_icon_data(
    hwnd: *mut c_void,
    h_icon: *mut c_void,
    tooltip: &str,
) -> NotifyIconDataW {
    let mut tip = [0u16; 128];
    for (i, u) in tooltip.encode_utf16().take(127).enumerate() {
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

fn current_tray_running_count(snapshot: &SharedTraySnapshot) -> usize {
    snapshot
        .lock()
        .map(|g| g.running_vm_count())
        .unwrap_or(0)
}

unsafe fn ensure_tray_icon_state(hwnd: *mut c_void, state: &mut TrayThreadState, visible: bool) {
    if visible && !state.icon_added {
        let running_cnt = current_tray_running_count(&state.snapshot);
        let running = running_cnt > 0;
        let tip = format_tray_tooltip(running_cnt);
        let h_icon = if running {
            state.h_icon_running
        } else {
            state.h_icon_idle
        };
        let nid = build_notify_icon_data(hwnd, h_icon, &tip);
        if Shell_NotifyIconW(NIM_ADD, &nid) != 0 {
            state.icon_added = true;
            state.last_icon_running = running;
            state.last_running_count = running_cnt;
            state.last_tip_en = i18n::is_en();
        }
    } else if !visible && state.icon_added {
        let nid = build_notify_icon_data(hwnd, ptr::null_mut(), TRAY_TOOLTIP);
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        state.icon_added = false;
    }
}

/// 按当前库中运行虚拟机数量热切托盘右下角绿色播放三角 ▶ 角标与悬停提示（无变化零 syscall）
unsafe fn sync_tray_icon_appearance(hwnd: *mut c_void, state: &mut TrayThreadState) {
    if !state.icon_added {
        return;
    }
    let running_cnt = current_tray_running_count(&state.snapshot);
    let running = running_cnt > 0;
    let is_en = i18n::is_en();
    if running == state.last_icon_running
        && running_cnt == state.last_running_count
        && is_en == state.last_tip_en
    {
        return;
    }
    let tip = format_tray_tooltip(running_cnt);
    let h_icon = if running {
        state.h_icon_running
    } else {
        state.h_icon_idle
    };
    let nid = build_notify_icon_data(hwnd, h_icon, &tip);
    if Shell_NotifyIconW(NIM_MODIFY, &nid) != 0 {
        state.last_icon_running = running;
        state.last_running_count = running_cnt;
        state.last_tip_en = is_en;
    }
}

/// 安全投递托盘图标刷新消息：通过原子槽校验托盘窗口是否仍存活，避免销毁后向无效 HWND 发消息
fn post_tray_icon_refresh(tray_hwnd_slot: &AtomicIsize) {
    let hwnd = tray_hwnd_slot.load(Ordering::Acquire);
    if hwnd != 0 {
        win_api::post_message_raw(hwnd as *mut c_void, WM_TRAY_REFRESH_ICON, 0, 0);
    }
}

/// 异步触发一次轻量 `vmrun list` 状态同步（绝不阻塞托盘消息线程；返回 false 表示上轮尚在途，调用方应延后补检）
fn spawn_async_tray_state_refresh(state: &TrayThreadState) -> bool {
    if state
        .sync_in_flight
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return false;
    }
    let snap_arc = state.snapshot.clone();
    let epoch_arc = state.power_state_epoch.clone();
    let event_tx = state.event_tx.clone();
    let ctx = state.ctx.clone();
    let main_window_visible = state.main_window_visible.clone();
    let main_hwnd = state.main_hwnd;
    let in_flight = state.sync_in_flight.clone();
    let tray_hwnd_slot = state.tray_hwnd_slot.clone();

    thread::spawn(move || {
        let (custom_vmrun, vmx_paths) = match snap_arc.lock() {
            Ok(g) => (
                g.custom_vmrun_path.clone(),
                g.vms.iter().map(|v| v.vmx_path.clone()).collect::<Vec<_>>(),
            ),
            Err(_) => {
                in_flight.store(false, Ordering::Release);
                return;
            }
        };
        if !vmx_paths.is_empty() {
            let pre_epoch = epoch_arc.load(Ordering::SeqCst);
            if let Some(fresh_states) = vmware_bridge::refresh_vm_states_fast(
                &custom_vmrun,
                &vmx_paths,
                Duration::from_millis(1500),
            ) {
                if epoch_arc.load(Ordering::SeqCst) == pre_epoch {
                    let mut changed = false;
                    if let Ok(mut g) = snap_arc.lock() {
                        changed = Arc::make_mut(&mut *g).apply_vm_states_only(&fresh_states);
                    }
                    if changed {
                        post_tray_icon_refresh(&tray_hwnd_slot);
                        let _ = event_tx.send(TrayEvent::StatesRefreshed {
                            states: fresh_states,
                            scan_start_epoch: pre_epoch,
                        });
                        win_api::wake_ui_for_state_event(
                            &ctx,
                            &main_window_visible,
                            Some(main_hwnd),
                        );
                    }
                }
            }
        }
        in_flight.store(false, Ordering::Release);
    });
    true
}

fn spawn_self_cli(args: &[&str]) {
    let exe_opt = store::effective_stable_exe_path()
        .ok()
        .or_else(|| std::env::current_exe().ok());
    if let Some(exe) = exe_opt {
        let mut cmd = std::process::Command::new(exe);
        cmd.args(args);
        let _ = cmd.spawn();
    }
}

fn notify_show_main(hwnd: *mut c_void, state: &mut TrayThreadState) {
    unsafe {
        let _ = KillTimer(hwnd, TRAY_SETTLE_TIMER_ID);
    }
    state.settle_pending.store(false, Ordering::Release);
    state.settle_steps_remaining = 0;
    state.last_hidden_main_cpu_100ns = None;
    state.main_window_visible.store(true, Ordering::Release);
    win_api::show_and_focus_hwnd(state.main_hwnd);
    let _ = state.event_tx.send(TrayEvent::ShowMain);
    state.ctx.request_repaint();
}

fn collect_peer_running_endpoints(
    snap: &SharedTraySnapshot,
    exclude_vm_id: &str,
) -> Vec<(String, u16)> {
    snap.lock()
        .map(|g| {
            g.vms
                .iter()
                .filter(|v| {
                    v.vm_id != exclude_vm_id
                        && v.state == VmRunState::Running
                        && !v.last_ip.trim().is_empty()
                })
                .map(|v| (v.last_ip.clone(), v.rdp_port))
                .collect()
        })
        .unwrap_or_default()
}

fn dispatch_tray_disconnect_rdp(
    state: &TrayThreadState,
    custom_vmrun: String,
    target: TrayPowerTarget,
    vm_name: String,
) {
    let snap = state.snapshot.clone();
    let tx = state.event_tx.clone();
    let ctx = state.ctx.clone();
    let main_window_visible = state.main_window_visible.clone();
    let main_hwnd = state.main_hwnd;
    thread::spawn(move || {
        let peers = collect_peer_running_endpoints(&snap, &target.vm_id);
        let count = vmware_bridge::disconnect_vm_rdp_sessions(
            &custom_vmrun,
            &target.vmx_path,
            &target.last_ip,
            target.rdp_port,
            &peers,
        );
        let _ = tx.send(TrayEvent::RdpDisconnected {
            vm_id: target.vm_id,
            vm_name,
            count,
        });
        win_api::wake_ui_for_state_event(&ctx, &main_window_visible, Some(main_hwnd));
    });
}

fn dispatch_tray_power(
    state: &TrayThreadState,
    custom_vmrun: String,
    target: TrayPowerTarget,
    action: VmPowerAction,
) {
    let snap = state.snapshot.clone();
    let tx = state.event_tx.clone();
    let ctx = state.ctx.clone();
    let main_window_visible = state.main_window_visible.clone();
    let main_hwnd = state.main_hwnd;
    let epoch = state.power_state_epoch.clone();
    let tray_hwnd_slot = state.tray_hwnd_slot.clone();
    epoch.fetch_add(1, Ordering::SeqCst);
    thread::spawn(move || {
        let peers = collect_peer_running_endpoints(&snap, &target.vm_id);
        vmware_bridge::disconnect_rdp_before_power(
            &custom_vmrun,
            &target.vmx_path,
            &target.last_ip,
            target.rdp_port,
            &peers,
            action,
        );
        let res = vmware_bridge::vm_power_control(&custom_vmrun, &target.vmx_path, action);
        epoch.fetch_add(1, Ordering::SeqCst);
        if res.is_ok() {
            let next_state = action.next_run_state();
            if let Ok(mut g) = snap.lock() {
                Arc::make_mut(&mut *g).set_vm_state_by_id(&target.vm_id, next_state);
            }
            post_tray_icon_refresh(&tray_hwnd_slot);
        }
        let need_ip = res.is_ok() && action.next_run_state() == VmRunState::Running;
        let _ = tx.send(TrayEvent::PowerDone {
            vmx_path: target.vmx_path.clone(),
            action,
            res,
        });
        win_api::wake_ui_for_state_event(&ctx, &main_window_visible, Some(main_hwnd));

        if need_ip {
            let ip = vmware_bridge::wait_for_guest_ip_after_boot(&custom_vmrun, &target.vmx_path);
            if let Some(ref fresh_ip) = ip {
                if let Ok(mut g) = snap.lock() {
                    Arc::make_mut(&mut *g).set_vm_ip_by_id(&target.vm_id, fresh_ip);
                }
            }
            let _ = tx.send(TrayEvent::BootIpReady {
                vm_id: target.vm_id,
                ip,
            });
            win_api::wake_ui_for_state_event(&ctx, &main_window_visible, Some(main_hwnd));
        }
    });
}

fn dispatch_tray_batch_power(
    state: &TrayThreadState,
    custom_vmrun: String,
    targets: Vec<TrayPowerTarget>,
    action: VmPowerAction,
) {
    let snap = state.snapshot.clone();
    let tx = state.event_tx.clone();
    let ctx = state.ctx.clone();
    let main_window_visible = state.main_window_visible.clone();
    let main_hwnd = state.main_hwnd;
    let epoch = state.power_state_epoch.clone();
    let tray_hwnd_slot = state.tray_hwnd_slot.clone();
    let next_state = action.next_run_state();
    let (verb_zh, verb_en) = match action {
        VmPowerAction::Suspend => ("挂起", "suspended"),
        VmPowerAction::ShutdownSoft => ("关机", "shut down"),
        _ => ("操作", "processed"),
    };
    epoch.fetch_add(1, Ordering::SeqCst);
    thread::spawn(move || {
        let mut ok_cnt = 0usize;
        let mut err_msgs: Vec<String> = Vec::new();
        for target in targets {
            let peers = collect_peer_running_endpoints(&snap, &target.vm_id);
            vmware_bridge::disconnect_rdp_before_power(
                &custom_vmrun,
                &target.vmx_path,
                &target.last_ip,
                target.rdp_port,
                &peers,
                action,
            );
            let res = vmware_bridge::vm_power_control(&custom_vmrun, &target.vmx_path, action);
            epoch.fetch_add(1, Ordering::SeqCst);
            match &res {
                Ok(_) => {
                    ok_cnt += 1;
                    if let Ok(mut g) = snap.lock() {
                        Arc::make_mut(&mut *g).set_vm_state_by_id(&target.vm_id, next_state);
                    }
                    post_tray_icon_refresh(&tray_hwnd_slot);
                }
                Err(e) => err_msgs.push(e.clone()),
            }
            let _ = tx.send(TrayEvent::PowerDone {
                vmx_path: target.vmx_path,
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
        win_api::wake_ui_for_state_event(&ctx, &main_window_visible, Some(main_hwnd));
    });
}

/// 纯函数：判断隐藏/最小化态主线程在 2 秒窗口内是否出现异常忙等空转，需要补发 1 次合成 WM_PAINT 归位
fn should_send_hidden_paint_settle(delta_ms: u64) -> bool {
    delta_ms >= HIDDEN_MAIN_CPU_SPIN_THRESHOLD_MS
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
        // 先等待可能进行中的写盘安全落盘，再清理定时器并销毁托盘宿主窗口后退出进程，由内核立刻释放单实例互斥锁。
        crate::store::flush_pending_store_io();
        let _ = KillTimer(hwnd, TRAY_WATCH_TIMER_ID);
        let _ = KillTimer(hwnd, TRAY_SETTLE_TIMER_ID);
        state.tray_hwnd_slot.store(0, Ordering::Release);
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
        TrayMenuAction::ShowMain => notify_show_main(hwnd, state),
        TrayMenuAction::LaunchApp { vm_id, alias } => {
            spawn_self_cli(&["--launch", &vm_id, &alias]);
        }
        TrayMenuAction::LaunchDesktop { vm_id } => {
            spawn_self_cli(&["--desktop", &vm_id]);
        }
        TrayMenuAction::DisconnectRdp { target, vm_name } => {
            dispatch_tray_disconnect_rdp(state, custom_vmrun_path.to_string(), target, vm_name);
        }
        TrayMenuAction::VmPower { target, action } => {
            dispatch_tray_power(state, custom_vmrun_path.to_string(), target, action);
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

/// 弹出深色托盘右键菜单：严格在进入模态消息循环前释放 `&mut TrayThreadState`。
/// 99.9% 情况下后台 2 秒进程监听已实时同步好状态，右键 0 延迟秒弹；
/// 仅在刚刚开关机未满 2 秒的极罕见瞬间，0.3ms 进程快照检测到变化后才补查一次确保状态 100% 准确。
unsafe fn show_tray_context_menu(hwnd: *mut c_void, state_ptr: *mut TrayThreadState) {
    let cur_pids = win_api::list_vmware_vmx_pids();
    let (
        mut snap,
        main_hwnd,
        main_window_visible,
        pids_just_changed,
        snapshot_arc,
        epoch_arc,
        event_tx,
        ctx,
    ) = {
        let state = &mut *state_ptr;
        if state.menu_open {
            return;
        }
        state.menu_open = true;
        let changed = cur_pids != state.last_vmx_pids;
        if changed {
            if cur_pids.len() > state.last_vmx_pids.len() {
                state.recheck_countdown = 1;
            }
            state.last_vmx_pids = cur_pids;
        }
        let snap = state
            .snapshot
            .lock()
            .map(|g| Arc::clone(&*g))
            .unwrap_or_else(|_| Arc::new(TraySnapshot::default()));
        (
            snap,
            state.main_hwnd,
            state.main_window_visible.clone(),
            changed,
            state.snapshot.clone(),
            state.power_state_epoch.clone(),
            state.event_tx.clone(),
            state.ctx.clone(),
        )
    };

    let mut fast_refresh_missed = false;
    if pids_just_changed && !snap.vms.is_empty() {
        let pre_epoch = epoch_arc.load(Ordering::SeqCst);
        let vmx_paths: Vec<String> = snap.vms.iter().map(|v| v.vmx_path.clone()).collect();
        if let Some(fresh_states) = vmware_bridge::refresh_vm_states_fast(
            &snap.custom_vmrun_path,
            &vmx_paths,
            Duration::from_millis(700),
        ) {
            if epoch_arc.load(Ordering::SeqCst) == pre_epoch {
                let mut changed = false;
                if let Ok(mut g) = snapshot_arc.lock() {
                    changed = Arc::make_mut(&mut *g).apply_vm_states_only(&fresh_states);
                    snap = Arc::clone(&*g);
                }
                if changed {
                    let _ = event_tx.send(TrayEvent::StatesRefreshed {
                        states: fresh_states,
                        scan_start_epoch: pre_epoch,
                    });
                    win_api::wake_ui_for_state_event(
                        &ctx,
                        &main_window_visible,
                        Some(main_hwnd),
                    );
                }
            }
        } else {
            fast_refresh_missed = true;
        }
    }

    let main_visible = win_api::is_window_visible_hwnd(main_hwnd);
    let (items, actions) = {
        let live_ptr = get_window_user_data(hwnd) as *mut TrayThreadState;
        if live_ptr.is_null() {
            return;
        }
        let state = &mut *live_ptr;
        if fast_refresh_missed {
            state.recheck_countdown = state.recheck_countdown.max(1);
        }
        let cur_icon_epoch = state.icon_cache_epoch.load(Ordering::Acquire);
        if cur_icon_epoch != state.seen_icon_cache_epoch {
            state.app_icon_cache.clear();
            state.seen_icon_cache_epoch = cur_icon_epoch;
        }
        sync_tray_icon_appearance(hwnd, state);
        let active_mstsc = if snap.running_vm_count() > 0 {
            // 轻量只读同步外部桌面快捷方式刚写入的新 last_ip，确保主窗口隐藏在托盘时仍能准确匹配 mstsc
            let disk_ips = crate::store::read_vm_last_ips_readonly();
            if !disk_ips.is_empty() {
                let mut updated = false;
                if let Ok(mut g) = snapshot_arc.lock() {
                    let s = Arc::make_mut(&mut *g);
                    for vm in &mut s.vms {
                        if vm.state == VmRunState::Running {
                            if let Some(ip) = disk_ips.get(&vm.vm_id) {
                                if !ip.is_empty() && vm.last_ip != *ip {
                                    vm.last_ip = ip.clone();
                                    updated = true;
                                }
                            }
                        }
                    }
                    if updated {
                        snap = Arc::clone(&*g);
                    }
                }
            }
            let targets: std::collections::HashSet<(std::net::Ipv4Addr, u16)> = snap
                .vms
                .iter()
                .filter(|v| v.state == VmRunState::Running)
                .filter_map(|v| {
                    v.last_ip
                        .trim()
                        .parse::<std::net::Ipv4Addr>()
                        .ok()
                        .map(|ip| (ip, v.rdp_port))
                })
                .collect();
            win_api::list_active_mstsc_for_endpoints(&targets)
        } else {
            std::collections::HashSet::new()
        };
        build_tray_menu_spec(
            &snap,
            main_visible,
            &active_mstsc,
            Some(&mut state.app_icon_cache),
        )
    };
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
                    WM_LBUTTONUP | WM_LBUTTONDBLCLK => notify_show_main(hwnd, &mut *state_ptr),
                    WM_RBUTTONUP | WM_CONTEXTMENU => show_tray_context_menu(hwnd, state_ptr),
                    _ => {}
                }
                return 0;
            }
            WM_TRAY_SHOW_MAIN => {
                notify_show_main(hwnd, &mut *state_ptr);
                return 0;
            }
            WM_TRAY_REFRESH_ICON => {
                sync_tray_icon_appearance(hwnd, &mut *state_ptr);
                return 0;
            }
            WM_TRAY_SETTLE_HIDDEN => {
                let state = &mut *state_ptr;
                state.settle_pending.store(false, Ordering::SeqCst);
                // eframe 响应 CloseRequested 会执行双帧重绘（double-repaint），连续两次 80ms 排空可秒归 0% CPU
                state.settle_steps_remaining = TRAY_SETTLE_PASSES;
                let _ = SetTimer(hwnd, TRAY_SETTLE_TIMER_ID, TRAY_SETTLE_DELAY_MS, ptr::null());
                return 0;
            }
            WM_TIMER if wparam == TRAY_SETTLE_TIMER_ID => {
                let state = &mut *state_ptr;
                let still_hidden = state.main_hwnd != 0
                    && (!win_api::is_window_visible_hwnd(state.main_hwnd)
                        || win_api::is_window_iconic_hwnd(state.main_hwnd));
                if still_hidden && state.settle_steps_remaining > 0 {
                    state.settle_steps_remaining -= 1;
                    win_api::post_paint_hwnd(state.main_hwnd);
                    state.last_hidden_main_cpu_100ns =
                        win_api::query_thread_cpu_time_100ns(state.main_thread_handle);
                    if state.settle_steps_remaining == 0 {
                        let _ = KillTimer(hwnd, TRAY_SETTLE_TIMER_ID);
                    }
                } else {
                    state.settle_steps_remaining = 0;
                    let _ = KillTimer(hwnd, TRAY_SETTLE_TIMER_ID);
                }
                return 0;
            }
            WM_TIMER if wparam == TRAY_WATCH_TIMER_ID => {
                let state = &mut *state_ptr;
                // 若开机早期或 Explorer 重启瞬间 NIM_ADD 失败，自动每 2 秒重试注册，绝不让托盘永久消失
                if !state.icon_added {
                    ensure_tray_icon_state(hwnd, state, true);
                }
                sync_tray_icon_appearance(hwnd, state);
                // 隐藏/最小化防空转安全阀：检测主线程是否因 OS 系统广播等意外陷入 eframe ControlFlow::Poll 忙等，
                // 若 2 秒内主线程异常消耗 > 150ms CPU，立刻补发 1 次合成 WM_PAINT 让其归位回 0% 休眠态。
                let main_non_drawing = state.main_hwnd != 0
                    && (!win_api::is_window_visible_hwnd(state.main_hwnd)
                        || win_api::is_window_iconic_hwnd(state.main_hwnd));
                if main_non_drawing {
                    if let Some(cpu_100ns) =
                        win_api::query_thread_cpu_time_100ns(state.main_thread_handle)
                    {
                        if let Some(prev) = state.last_hidden_main_cpu_100ns {
                            let delta_ms = cpu_100ns.saturating_sub(prev) / 10_000;
                            if should_send_hidden_paint_settle(delta_ms) {
                                win_api::post_paint_hwnd(state.main_hwnd);
                            }
                        }
                        state.last_hidden_main_cpu_100ns = Some(cpu_100ns);
                    }
                } else {
                    state.last_hidden_main_cpu_100ns = None;
                }
                if !state.menu_open {
                    let cur_pids = win_api::list_vmware_vmx_pids();
                    if cur_pids != state.last_vmx_pids {
                        if cur_pids.len() > state.last_vmx_pids.len() {
                            // 刚开机瞬间极小概率 vmrun list 尚未注册，2 秒后补检一次保证绿三角准时亮起
                            state.recheck_countdown = 1;
                        }
                        state.last_vmx_pids = cur_pids;
                        if !spawn_async_tray_state_refresh(state) {
                            // 上一轮刷新尚在途，记一次补检避免丢失本次关机/挂起同步
                            state.recheck_countdown = state.recheck_countdown.max(1);
                        }
                    } else if state.recheck_countdown > 0 {
                        if spawn_async_tray_state_refresh(state) {
                            state.recheck_countdown -= 1;
                        }
                    }
                }
                return 0;
            }
            WM_TRAY_FORCE_EXIT => {
                perform_graceful_app_exit(hwnd, &mut *state_ptr);
                return 0;
            }
            WM_TRAY_SHUTDOWN => {
                let _ = KillTimer(hwnd, TRAY_WATCH_TIMER_ID);
                let _ = KillTimer(hwnd, TRAY_SETTLE_TIMER_ID);
                ensure_tray_icon_state(hwnd, &mut *state_ptr, false);
                // 先清空 user_data 再 DestroyWindow，防止同步 WM_DESTROY 重入时重复借用 state_ptr
                set_window_user_data(hwnd, 0);
                let _ = DestroyWindow(hwnd);
                return 0;
            }
            WM_DESTROY => {
                let _ = KillTimer(hwnd, TRAY_WATCH_TIMER_ID);
                let _ = KillTimer(hwnd, TRAY_SETTLE_TIMER_ID);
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

#[allow(clippy::too_many_arguments)]
fn run_tray_thread(
    main_hwnd: isize,
    main_thread_handle: isize,
    main_window_visible: Arc<AtomicBool>,
    settle_pending: Arc<AtomicBool>,
    ctx: egui::Context,
    snapshot: SharedTraySnapshot,
    allow_real_exit: Arc<AtomicBool>,
    power_state_epoch: Arc<AtomicU64>,
    icon_cache_epoch: Arc<AtomicU64>,
    event_tx: Sender<TrayEvent>,
    tray_hwnd_slot: Arc<AtomicIsize>,
    shutdown_requested: Arc<AtomicBool>,
) {
    if shutdown_requested.load(Ordering::Acquire) {
        if main_thread_handle != 0 {
            win_api::close_handle_raw(main_thread_handle);
        }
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
            if main_thread_handle != 0 {
                win_api::close_handle_raw(main_thread_handle);
            }
            return;
        }

        let taskbar_msg_w = win_api::to_wide_null(OsStr::new("TaskbarCreated"));
        let msg_taskbar_created = RegisterWindowMessageW(taskbar_msg_w.as_ptr());
        // 管理员提权运行时，放行来自普通权限 Explorer 与二次启动进程的托盘重建/唤醒/退场消息（防 UIPI 拦截）
        win_api::allow_window_message_uipi(hwnd, msg_taskbar_created);
        win_api::allow_window_message_uipi(hwnd, WM_TRAY_SHOW_MAIN);
        win_api::allow_window_message_uipi(hwnd, WM_TRAY_FORCE_EXIT);
        let h_icon_idle = load_tray_icon_res(h_instance, 1);
        let h_icon_running = load_tray_icon_res(h_instance, 2);
        let initial_pids = win_api::list_vmware_vmx_pids();

        let state_box = Box::new(TrayThreadState {
            main_hwnd,
            main_thread_handle,
            main_window_visible,
            settle_pending: settle_pending.clone(),
            tray_hwnd_slot: tray_hwnd_slot.clone(),
            ctx,
            snapshot,
            allow_real_exit,
            power_state_epoch,
            icon_cache_epoch,
            seen_icon_cache_epoch: 0,
            event_tx,
            h_icon_idle,
            h_icon_running,
            msg_taskbar_created,
            icon_added: false,
            last_icon_running: false,
            last_running_count: 0,
            last_tip_en: i18n::is_en(),
            last_vmx_pids: initial_pids,
            recheck_countdown: 0,
            sync_in_flight: Arc::new(AtomicBool::new(false)),
            app_icon_cache: HashMap::new(),
            menu_open: false,
            settle_steps_remaining: 0,
            last_hidden_main_cpu_100ns: None,
        });
        let state_ptr = Box::into_raw(state_box);
        set_window_user_data(hwnd, state_ptr as isize);

        tray_hwnd_slot.store(hwnd as isize, Ordering::SeqCst);
        if shutdown_requested.load(Ordering::SeqCst) {
            tray_hwnd_slot.store(0, Ordering::SeqCst);
            set_window_user_data(hwnd, 0);
            let _ = DestroyWindow(hwnd);
            let _ = Box::from_raw(state_ptr);
            return;
        }

        ensure_tray_icon_state(hwnd, &mut *state_ptr, true);
        let _ = SetTimer(hwnd, TRAY_WATCH_TIMER_ID, TRAY_WATCH_INTERVAL_MS, ptr::null());
        if settle_pending.swap(false, Ordering::SeqCst) {
            (*state_ptr).settle_steps_remaining = TRAY_SETTLE_PASSES;
            let _ = SetTimer(hwnd, TRAY_SETTLE_TIMER_ID, TRAY_SETTLE_DELAY_MS, ptr::null());
        }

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
        let empty_mstsc = std::collections::HashSet::new();
        let (items_unpinned, _) = build_tray_menu_spec(&snap2, true, &empty_mstsc, None);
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
        vm1.last_ip = "10.0.0.1".into();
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
        assert_eq!(snap.running_vm_count(), 1);
        assert!(format_tray_tooltip(1).contains('1'));
        assert_eq!(format_tray_tooltip(0), TRAY_TOOLTIP);
        let mut active_mstsc = std::collections::HashSet::new();
        active_mstsc.insert((std::net::Ipv4Addr::new(10, 0, 0, 1), 3389));
        let (items, actions) = build_tray_menu_spec(&snap, true, &active_mstsc, None);

        // 顶部显隐项：显示主窗口（默认加粗项）
        assert!(matches!(
            &items[0],
            TrayMenuItem::Action { label, is_default: true, icon: None, .. }
                if label == tr("显示主窗口", "Show Main Window")
        ));
        // 多机场景下速启项封装在 ScrollGroup 中，应带 (Win11) 后缀且具备专属应用图标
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
            TrayMenuItem::Action { label, icon: Some(_), .. } if label == "App 00 (Win11)"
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

        // 应包含运行中且已连接 VM 的「断开连接」动作、全部挂起 (1)、全部关机 (1) 与红色退出
        assert!(actions
            .iter()
            .any(|(_, a)| matches!(a, TrayMenuAction::DisconnectRdp { .. })));
        // 未检测到活跃远程连接时应隐藏「断开连接」，保持菜单极简
        let no_mstsc = std::collections::HashSet::new();
        let (_, actions_no_rdp) = build_tray_menu_spec(&snap, true, &no_mstsc, None);
        assert!(!actions_no_rdp
            .iter()
            .any(|(_, a)| matches!(a, TrayMenuAction::DisconnectRdp { .. })));
        assert!(actions
            .iter()
            .any(|(_, a)| matches!(a, TrayMenuAction::SuspendAllRunning(t) if t.len() == 1)));
        assert!(actions
            .iter()
            .any(|(_, a)| matches!(a, TrayMenuAction::ShutdownAllRunning(t) if t.len() == 1)));
        assert!(items.iter().any(|it| matches!(
            it,
            TrayMenuItem::Action { label, danger: true, .. }
                if label == tr("退出", "Quit")
        )));
        assert!(actions.iter().any(|(_, a)| matches!(a, TrayMenuAction::Exit)));

        // 状态更新与隐藏态验证
        snap.set_vm_state_by_id(&vm1_id, VmRunState::Suspended);
        assert_eq!(snap.running_vm_count(), 0);
        let empty_mstsc = std::collections::HashSet::new();
        let (items_hidden, actions_hidden) = build_tray_menu_spec(&snap, false, &empty_mstsc, None);
        assert!(matches!(
            &items_hidden[0],
            TrayMenuItem::Action { label, .. } if label == tr("显示主窗口", "Show Main Window")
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

        let mut fast = HashMap::new();
        fast.insert(normalize_vmx_key(r"D:\w11.vmx"), VmRunState::Stopped);
        assert!(snap.apply_vm_states_only(&fast));
        assert_eq!(snap.vms[0].state, VmRunState::Stopped);
        assert!(!snap.apply_vm_states_only(&fast));

        // 隐藏在托盘或最小化态时必须走托盘直接退出路径，避免 WM_PAINT 缺失导致僵尸进程
        assert!(should_fast_exit_from_tray(false, false));
        assert!(should_fast_exit_from_tray(true, true));
        assert!(should_fast_exit_from_tray(false, true));
        assert!(!should_fast_exit_from_tray(true, false));

        // 隐藏/最小化防空转安全阀阈值判定
        assert!(!should_send_hidden_paint_settle(0));
        assert!(!should_send_hidden_paint_settle(149));
        assert!(should_send_hidden_paint_settle(150));
        assert!(should_send_hidden_paint_settle(2000));

        // 托盘尚未建完窗口（tray_hwnd == 0）时，notify_hidden_settle 必须挂起 settle_pending 防止首启竞态丢失
        let pending = Arc::new(AtomicBool::new(false));
        let dummy_ctrl = TrayController {
            tray_hwnd: Arc::new(AtomicIsize::new(0)),
            shutdown_requested: Arc::new(AtomicBool::new(false)),
            settle_pending: pending.clone(),
            icon_cache_epoch: Arc::new(AtomicU64::new(0)),
            snapshot: Arc::new(Mutex::new(Arc::new(TraySnapshot::default()))),
            rx: mpsc::channel().1,
            join_handle: None,
        };
        dummy_ctrl.notify_hidden_settle();
        assert!(pending.load(Ordering::SeqCst));
    }
}
