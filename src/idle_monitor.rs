use crate::model::{IdlePowerAction, VmRunState};
use crate::tray::SharedTraySnapshot;
use crate::vmware_bridge::{self, VmPowerAction};
use crate::win_api;
use eframe::egui;
use std::collections::{HashMap, HashSet};
use std::net::Ipv4Addr;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const IDLE_POLL_INTERVAL_SECS: u64 = 10;
/// 单次 1 秒步进休眠若实际耗时超过此阈值，判定宿主机刚从睡眠/休眠恢复并自动重置空闲计时
const HOST_RESUME_JUMP_SECS: u64 = 10;
/// 每隔 3 轮（约 30 秒）用单次 `vmrun list` 核实已开启回收的虚拟机实时运行态，
/// 即使主窗口隐身托盘、虚拟机由桌面快捷方式唤醒或被外部手动关机也能精准感知
const VMRUN_STATE_SYNC_EVERY_TICKS: u64 = 3;

/// 传入空闲监控线程的单台虚拟机轻量配置快照
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdleVmConfig {
    pub vm_id: String,
    pub vm_name: String,
    pub vmx_path: String,
    pub vmx_display_name: Option<String>,
    pub last_ip: String,
    pub rdp_port: u16,
    pub run_state: VmRunState,
    pub busy: bool,
    pub enabled: bool,
    pub timeout_mins: u32,
    pub action: IdlePowerAction,
}

/// 供检视栏实时展示的空闲倒计时状态
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IdleCountdownStatus {
    pub remaining_secs: u64,
    pub action: IdlePowerAction,
}

/// 空闲自动回收触发后的执行回报事件
#[derive(Debug)]
pub struct IdlePowerEvent {
    pub vm_name: String,
    pub vmx_path: String,
    pub action: VmPowerAction,
    pub idle_mins: u32,
    pub res: Result<String, String>,
}

/// 空闲监控线程向主线程回报的事件（自动回收结果或后台观测到的真实运行态变化）
#[derive(Debug)]
pub enum IdleMonitorEvent {
    PowerTriggered(IdlePowerEvent),
    ObservedState {
        vmx_path: String,
        state: VmRunState,
        live_ip: Option<String>,
    },
}

#[derive(Default)]
struct SharedMonitorInput {
    custom_vmrun_path: String,
    vms: Vec<IdleVmConfig>,
    pending_snoozes: Vec<(String, Duration)>,
}

/// 纯函数状态机：按当前网络表、VMware 控制台窗口与时间推进判定空闲倒计时与到期虚拟机（可完全离线单测）
#[derive(Default)]
struct IdleTracker {
    idle_since: HashMap<String, Instant>,
    snooze_until: HashMap<String, Instant>,
}

impl IdleTracker {
    fn snooze(&mut self, vm_id: &str, dur: Duration, now: Instant) {
        self.idle_since.remove(vm_id);
        self.snooze_until.insert(vm_id.to_string(), now + dur);
    }

    fn evaluate_tick(
        &mut self,
        vms: &[IdleVmConfig],
        active_tcp: &HashSet<(Ipv4Addr, u16)>,
        vmware_gui_names: &[String],
        now: Instant,
    ) -> (HashMap<String, IdleCountdownStatus>, Vec<IdleVmConfig>) {
        let mut countdowns = HashMap::new();
        let mut due = Vec::new();
        let live_ids: HashSet<&str> = vms.iter().map(|v| v.vm_id.as_str()).collect();
        self.idle_since.retain(|id, _| live_ids.contains(id.as_str()));
        self.snooze_until
            .retain(|id, until| live_ids.contains(id.as_str()) && *until > now);

        for vm in vms {
            if !vm.enabled || vm.run_state != VmRunState::Running {
                self.idle_since.remove(&vm.vm_id);
                continue;
            }
            if vm.busy {
                self.idle_since.remove(&vm.vm_id);
                continue;
            }
            if self
                .snooze_until
                .get(&vm.vm_id)
                .map(|&u| now < u)
                .unwrap_or(false)
            {
                self.idle_since.remove(&vm.vm_id);
                continue;
            }
            if has_active_rdp_tcp(vm, active_tcp) {
                self.idle_since.remove(&vm.vm_id);
                continue;
            }
            if is_vm_open_in_vmware_gui(vm, vmware_gui_names) {
                self.idle_since.remove(&vm.vm_id);
                continue;
            }
            // 尚未拿到有效 IP（刚开机过渡态）时不推进空闲计时
            if parse_vm_ipv4(&vm.last_ip).is_none() {
                continue;
            }

            let since = *self.idle_since.entry(vm.vm_id.clone()).or_insert(now);
            let timeout_secs = u64::from(vm.timeout_mins.clamp(1, 240)) * 60;
            let elapsed = now.saturating_duration_since(since).as_secs();
            if elapsed >= timeout_secs {
                self.idle_since.remove(&vm.vm_id);
                due.push(vm.clone());
            } else {
                countdowns.insert(
                    vm.vm_id.clone(),
                    IdleCountdownStatus {
                        remaining_secs: timeout_secs - elapsed,
                        action: vm.action,
                    },
                );
            }
        }
        (countdowns, due)
    }
}

fn parse_vm_ipv4(raw: &str) -> Option<Ipv4Addr> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    trimmed.parse::<Ipv4Addr>().ok()
}

fn has_active_rdp_tcp(vm: &IdleVmConfig, active_tcp: &HashSet<(Ipv4Addr, u16)>) -> bool {
    let Some(ip) = parse_vm_ipv4(&vm.last_ip) else {
        return false;
    };
    active_tcp.contains(&(ip, vm.rdp_port))
}

fn extract_vmware_gui_vm_names(window_titles: &[String]) -> Vec<String> {
    window_titles
        .iter()
        .filter_map(|t| win_api::strip_vmware_window_title_suffix(t))
        .map(|s| s.to_lowercase())
        .collect()
}

fn is_vm_open_in_vmware_gui(vm: &IdleVmConfig, vmware_gui_names_lower: &[String]) -> bool {
    if vmware_gui_names_lower.is_empty() {
        return false;
    }
    let mut candidates: Vec<String> = Vec::with_capacity(3);
    let n1 = vm.vm_name.trim().to_lowercase();
    if !n1.is_empty() {
        candidates.push(n1);
    }
    if let Some(ref d) = vm.vmx_display_name {
        let n2 = d.trim().to_lowercase();
        if !n2.is_empty() && !candidates.contains(&n2) {
            candidates.push(n2);
        }
    }
    if let Some(stem) = Path::new(&vm.vmx_path)
        .file_stem()
        .and_then(|s| s.to_str())
    {
        let n3 = stem.trim().to_lowercase();
        if !n3.is_empty() && !candidates.contains(&n3) {
            candidates.push(n3);
        }
    }
    vmware_gui_names_lower
        .iter()
        .any(|win_vm| candidates.iter().any(|c| win_vm == c))
}

/// 独立后台空闲回收控制器（与 eframe 渲染循环解耦，主窗口最小化到托盘时依然准时生效）
pub struct IdleMonitorHandle {
    input: Arc<Mutex<SharedMonitorInput>>,
    countdowns: Arc<Mutex<HashMap<String, IdleCountdownStatus>>>,
    tray_snapshot: Arc<Mutex<Option<SharedTraySnapshot>>>,
    stop_flag: Arc<AtomicBool>,
}

impl IdleMonitorHandle {
    pub fn start(
        ctx: egui::Context,
        main_window_visible: Arc<AtomicBool>,
        main_hwnd: Option<isize>,
        power_state_epoch: Arc<AtomicU64>,
        on_event: impl Fn(IdleMonitorEvent) + Send + 'static,
    ) -> Self {
        let input = Arc::new(Mutex::new(SharedMonitorInput::default()));
        let countdowns = Arc::new(Mutex::new(HashMap::new()));
        let tray_snapshot: Arc<Mutex<Option<SharedTraySnapshot>>> = Arc::new(Mutex::new(None));
        let stop_flag = Arc::new(AtomicBool::new(false));

        let input_t = Arc::clone(&input);
        let countdowns_t = Arc::clone(&countdowns);
        let tray_t = Arc::clone(&tray_snapshot);
        let stop_t = Arc::clone(&stop_flag);

        let _ = thread::Builder::new()
            .name("vmra-idle-monitor".into())
            .spawn(move || {
                run_idle_monitor_loop(
                    ctx,
                    main_window_visible,
                    main_hwnd,
                    input_t,
                    countdowns_t,
                    tray_t,
                    power_state_epoch,
                    stop_t,
                    on_event,
                );
            });

        Self {
            input,
            countdowns,
            tray_snapshot,
            stop_flag,
        }
    }

    /// 请求监控线程尽快停止（非阻塞，防止退出主程序时因在途 `vmrun` 锁死单实例互斥锁）
    pub fn request_stop(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
    }

    pub fn update_snapshot(&self, custom_vmrun_path: String, vms: Vec<IdleVmConfig>) {
        if let Ok(mut g) = self.input.lock() {
            g.custom_vmrun_path = custom_vmrun_path;
            g.vms = vms;
        }
    }

    /// 延后指定虚拟机的空闲回收（重置倒计时并顺延指定分钟数）
    pub fn snooze_vm(&self, vm_id: &str, mins: u32) {
        let dur = Duration::from_secs(u64::from(mins.clamp(1, 240)) * 60);
        if let Ok(mut g) = self.input.lock() {
            g.pending_snoozes.push((vm_id.to_string(), dur));
        }
        if let Ok(mut c) = self.countdowns.lock() {
            c.remove(vm_id);
        }
    }

    pub fn countdown_for(&self, vm_id: &str) -> Option<IdleCountdownStatus> {
        self.countdowns
            .lock()
            .ok()
            .and_then(|g| g.get(vm_id).copied())
    }

    pub fn set_tray_snapshot(&self, snap: Option<SharedTraySnapshot>) {
        if let Ok(mut g) = self.tray_snapshot.lock() {
            *g = snap;
        }
    }
}

impl Drop for IdleMonitorHandle {
    fn drop(&mut self) {
        self.request_stop();
    }
}

#[allow(clippy::too_many_arguments)]
fn run_idle_monitor_loop(
    ctx: egui::Context,
    main_window_visible: Arc<AtomicBool>,
    main_hwnd: Option<isize>,
    input: Arc<Mutex<SharedMonitorInput>>,
    countdowns_out: Arc<Mutex<HashMap<String, IdleCountdownStatus>>>,
    tray_snapshot: Arc<Mutex<Option<SharedTraySnapshot>>>,
    power_state_epoch: Arc<AtomicU64>,
    stop_flag: Arc<AtomicBool>,
    on_event: impl Fn(IdleMonitorEvent) + Send + 'static,
) {
    let notify_ui_visual = || {
        win_api::request_repaint_if_visible(&ctx, &main_window_visible, main_hwnd);
    };
    let notify_ui_event = || {
        win_api::wake_ui_for_state_event(&ctx, &main_window_visible, main_hwnd);
    };
    let mut tracker = IdleTracker::default();
    let mut tick_count: u64 = 0;

    while !stop_flag.load(Ordering::Acquire) {
        // 1 秒步进休眠，同时检测宿主机睡眠/休眠唤醒后的时钟跳变，防止合盖唤醒后瞬间误触发回收
        let mut host_resumed = false;
        for _ in 0..IDLE_POLL_INTERVAL_SECS {
            if stop_flag.load(Ordering::Acquire) {
                return;
            }
            let step_start = Instant::now();
            thread::sleep(Duration::from_secs(1));
            if step_start.elapsed() >= Duration::from_secs(HOST_RESUME_JUMP_SECS) {
                host_resumed = true;
            }
        }
        if host_resumed {
            tracker.idle_since.clear();
            if let Ok(mut out) = countdowns_out.lock() {
                if !out.is_empty() {
                    out.clear();
                    notify_ui_visual();
                }
            }
            continue;
        }
        tick_count = tick_count.wrapping_add(1);

        let (custom_vmrun, mut vms, snoozes) = {
            let Ok(mut g) = input.lock() else {
                continue;
            };
            let snoozes = std::mem::take(&mut g.pending_snoozes);
            (g.custom_vmrun_path.clone(), g.vms.clone(), snoozes)
        };

        let now = Instant::now();
        for (vm_id, dur) in snoozes {
            tracker.snooze(&vm_id, dur, now);
        }

        // 未开启任何虚拟机的空闲自动回收时，零 Win32 / 零子进程开销直接休眠
        let has_enabled = vms.iter().any(|v| v.enabled);
        if !has_enabled {
            tracker.idle_since.clear();
            if let Ok(mut out) = countdowns_out.lock() {
                if !out.is_empty() {
                    out.clear();
                    notify_ui_visual();
                }
            }
            continue;
        }

        // 每隔约 30 秒同步一次真实运行态，确保主窗口隐身托盘期间也能感知桌面快捷方式唤醒或外部手动关机；
        // 若宿主机无任何 vmware-vmx*.exe 进程且所有受管启用 VM 均已知为非运行态，直接跳过 vmrun list 零子进程。
        let has_any_running_tracked = vms.iter().any(|v| v.enabled && v.run_state == VmRunState::Running);
        let should_poll_vmrun = (tick_count == 1 || tick_count % VMRUN_STATE_SYNC_EVERY_TICKS == 0)
            && (has_any_running_tracked || !win_api::list_vmware_vmx_pids().is_empty());
        if should_poll_vmrun {
            if let Some(running_keys) = vmware_bridge::list_running_vmx_keys(&custom_vmrun) {
                let mut input_updates: Vec<(String, VmRunState, Option<String>)> = Vec::new();
                for vm in &mut vms {
                    if !vm.enabled || vm.busy {
                        continue;
                    }
                    let key = vmware_bridge::normalize_vmx_key(&vm.vmx_path);
                    let is_running_now = running_keys.contains(&key);
                    if is_running_now && vm.run_state != VmRunState::Running {
                        vm.run_state = VmRunState::Running;
                        let live_ip =
                            vmware_bridge::query_live_guest_ip(&custom_vmrun, &vm.vmx_path);
                        if let Some(ref ip) = live_ip {
                            vm.last_ip = ip.clone();
                        }
                        input_updates.push((
                            vm.vm_id.clone(),
                            VmRunState::Running,
                            live_ip.clone(),
                        ));
                        if let Ok(guard) = tray_snapshot.lock() {
                            if let Some(ref snap_handle) = *guard {
                                if let Ok(mut sg) = snap_handle.lock() {
                                    Arc::make_mut(&mut *sg)
                                        .set_vm_state_by_id(&vm.vm_id, VmRunState::Running);
                                }
                            }
                        }
                        on_event(IdleMonitorEvent::ObservedState {
                            vmx_path: vm.vmx_path.clone(),
                            state: VmRunState::Running,
                            live_ip,
                        });
                        notify_ui_event();
                    } else if !is_running_now && vm.run_state == VmRunState::Running {
                        let offline_st = vmware_bridge::detect_offline_vm_state(&vm.vmx_path);
                        vm.run_state = offline_st;
                        input_updates.push((vm.vm_id.clone(), offline_st, None));
                        if let Ok(guard) = tray_snapshot.lock() {
                            if let Some(ref snap_handle) = *guard {
                                if let Ok(mut sg) = snap_handle.lock() {
                                    Arc::make_mut(&mut *sg)
                                        .set_vm_state_by_id(&vm.vm_id, offline_st);
                                }
                            }
                        }
                        on_event(IdleMonitorEvent::ObservedState {
                            vmx_path: vm.vmx_path.clone(),
                            state: offline_st,
                            live_ip: None,
                        });
                        notify_ui_event();
                    } else if is_running_now
                        && (parse_vm_ipv4(&vm.last_ip).is_none()
                            || tracker.idle_since.contains_key(&vm.vm_id))
                    {
                        // IP 缺失或处于空闲计时中时顺手核实实时 IP，自愈桌面快捷方式唤醒或 DHCP 换 IP 场景
                        if let Some(live_ip) =
                            vmware_bridge::query_live_guest_ip(&custom_vmrun, &vm.vmx_path)
                        {
                            if live_ip != vm.last_ip {
                                vm.last_ip = live_ip.clone();
                                input_updates.push((
                                    vm.vm_id.clone(),
                                    VmRunState::Running,
                                    Some(live_ip.clone()),
                                ));
                                if let Ok(guard) = tray_snapshot.lock() {
                                    if let Some(ref snap_handle) = *guard {
                                        if let Ok(mut sg) = snap_handle.lock() {
                                            Arc::make_mut(&mut *sg)
                                                .set_vm_ip_by_id(&vm.vm_id, &live_ip);
                                        }
                                    }
                                }
                                on_event(IdleMonitorEvent::ObservedState {
                                    vmx_path: vm.vmx_path.clone(),
                                    state: VmRunState::Running,
                                    live_ip: Some(live_ip),
                                });
                                notify_ui_event();
                            }
                        }
                    }
                }
                if !input_updates.is_empty() {
                    if let Ok(mut g) = input.lock() {
                        for (vid, st, ip_opt) in input_updates {
                            if let Some(slot) = g.vms.iter_mut().find(|v| v.vm_id == vid) {
                                slot.run_state = st;
                                if let Some(ip) = ip_opt {
                                    slot.last_ip = ip;
                                }
                            }
                        }
                    }
                }
            }
        }

        let has_candidate = vms
            .iter()
            .any(|v| v.enabled && v.run_state == VmRunState::Running);
        if !has_candidate {
            tracker.idle_since.clear();
            if let Ok(mut out) = countdowns_out.lock() {
                if !out.is_empty() {
                    out.clear();
                    notify_ui_visual();
                }
            }
            continue;
        }

        let Some(active_tcp) = win_api::list_established_ipv4_remotes() else {
            // Win32 TCP 表查询偶发失败时 fail-safe 跳过本轮，绝不误判为无连接
            continue;
        };
        let vmware_titles = win_api::list_visible_vmware_window_titles();
        let vmware_gui_names = extract_vmware_gui_vm_names(&vmware_titles);

        let (new_countdowns, due_vms) =
            tracker.evaluate_tick(&vms, &active_tcp, &vmware_gui_names, now);

        let changed = if let Ok(mut out) = countdowns_out.lock() {
            let diff = *out != new_countdowns;
            *out = new_countdowns;
            diff
        } else {
            false
        };
        if changed {
            notify_ui_visual();
        }

        for mut vm in due_vms {
            if stop_flag.load(Ordering::Acquire) {
                return;
            }
            // 执行前最终复核：先核实确实仍在运行（None 表示 vmrun 临时超时，保守跳过绝不误改状态）
            match vmware_bridge::is_vm_currently_running(&custom_vmrun, &vm.vmx_path) {
                Some(true) => {}
                Some(false) => {
                    let offline_st = vmware_bridge::detect_offline_vm_state(&vm.vmx_path);
                    if let Ok(mut g) = input.lock() {
                        if let Some(slot) = g.vms.iter_mut().find(|v| v.vm_id == vm.vm_id) {
                            slot.run_state = offline_st;
                        }
                    }
                    if let Ok(guard) = tray_snapshot.lock() {
                        if let Some(ref snap_handle) = *guard {
                            if let Ok(mut sg) = snap_handle.lock() {
                                Arc::make_mut(&mut *sg).set_vm_state_by_id(&vm.vm_id, offline_st);
                            }
                        }
                    }
                    on_event(IdleMonitorEvent::ObservedState {
                        vmx_path: vm.vmx_path.clone(),
                        state: offline_st,
                        live_ip: None,
                    });
                    notify_ui_event();
                    continue;
                }
                None => continue,
            }
            if let Some(live_ip) = vmware_bridge::query_live_guest_ip(&custom_vmrun, &vm.vmx_path) {
                if live_ip != vm.last_ip {
                    vm.last_ip = live_ip.clone();
                    if let Ok(mut g) = input.lock() {
                        if let Some(slot) = g.vms.iter_mut().find(|v| v.vm_id == vm.vm_id) {
                            slot.last_ip = live_ip.clone();
                        }
                    }
                    if let Ok(guard) = tray_snapshot.lock() {
                        if let Some(ref snap_handle) = *guard {
                            if let Ok(mut sg) = snap_handle.lock() {
                                Arc::make_mut(&mut *sg).set_vm_ip_by_id(&vm.vm_id, &live_ip);
                            }
                        }
                    }
                    on_event(IdleMonitorEvent::ObservedState {
                        vmx_path: vm.vmx_path.clone(),
                        state: VmRunState::Running,
                        live_ip: Some(live_ip),
                    });
                }
            }
            let Some(recheck_tcp) = win_api::list_established_ipv4_remotes() else {
                continue;
            };
            if has_active_rdp_tcp(&vm, &recheck_tcp) {
                continue;
            }
            let recheck_titles = win_api::list_visible_vmware_window_titles();
            let recheck_gui = extract_vmware_gui_vm_names(&recheck_titles);
            if is_vm_open_in_vmware_gui(&vm, &recheck_gui) {
                continue;
            }

            let power_action = match vm.action {
                IdlePowerAction::Suspend => VmPowerAction::Suspend,
                IdlePowerAction::Shutdown => VmPowerAction::ShutdownSoft,
            };
            // 立刻清除界面倒计时并递增电源状态代际号，阻断并发在途扫描回写旧状态
            if let Ok(mut out) = countdowns_out.lock() {
                out.remove(&vm.vm_id);
            }
            power_state_epoch.fetch_add(1, Ordering::SeqCst);
            let peer_running_eps: Vec<(String, u16)> = vms
                .iter()
                .filter(|other| {
                    other.vm_id != vm.vm_id
                        && other.run_state == VmRunState::Running
                        && !other.last_ip.trim().is_empty()
                })
                .map(|other| (other.last_ip.clone(), other.rdp_port))
                .collect();
            vmware_bridge::disconnect_rdp_before_power(
                &custom_vmrun,
                &vm.vmx_path,
                &vm.last_ip,
                vm.rdp_port,
                &peer_running_eps,
                power_action,
            );
            let res = vmware_bridge::vm_power_control(&custom_vmrun, &vm.vmx_path, power_action);
            power_state_epoch.fetch_add(1, Ordering::SeqCst);

            if res.is_ok() {
                // 同步回写托盘快照，保证主窗口隐身在托盘期间右键托盘立刻反映最新运行态
                let next_st = power_action.next_run_state();
                if let Ok(guard) = tray_snapshot.lock() {
                    if let Some(ref snap_handle) = *guard {
                        if let Ok(mut sg) = snap_handle.lock() {
                            Arc::make_mut(&mut *sg).set_vm_state_by_id(&vm.vm_id, next_st);
                        }
                    }
                }
                // 顺手把本地输入快照里的 run_state 同步掉，避免主窗隐藏期间下一轮重复触发
                if let Ok(mut g) = input.lock() {
                    if let Some(slot) = g.vms.iter_mut().find(|v| v.vm_id == vm.vm_id) {
                        slot.run_state = next_st;
                    }
                }
            }

            on_event(IdleMonitorEvent::PowerTriggered(IdlePowerEvent {
                vm_name: vm.vm_name,
                vmx_path: vm.vmx_path,
                action: power_action,
                idle_mins: vm.timeout_mins,
                res,
            }));
            notify_ui_event();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_vm(id: &str, name: &str, ip: &str, timeout_mins: u32, action: IdlePowerAction) -> IdleVmConfig {
        IdleVmConfig {
            vm_id: id.into(),
            vm_name: name.into(),
            vmx_path: format!(r"D:\VMs\{}.vmx", name),
            vmx_display_name: Some("Win10 Pro Original".into()),
            last_ip: ip.into(),
            rdp_port: 3389,
            run_state: VmRunState::Running,
            busy: false,
            enabled: true,
            timeout_mins,
            action,
        }
    }

    #[test]
    fn test_idle_tracker_countdown_tcp_reset_vmware_guard_and_snooze() {
        let mut tracker = IdleTracker::default();
        let vm = mk_vm("vm1", "2222", "192.168.184.129", 10, IdlePowerAction::Suspend);
        let t0 = Instant::now();
        let empty_tcp = HashSet::new();

        // 1. 活跃 RDP 连接存在时绝不开始倒计时
        let mut active_tcp = HashSet::new();
        active_tcp.insert((Ipv4Addr::new(192, 168, 184, 129), 3389));
        let (cd, due) = tracker.evaluate_tick(&[vm.clone()], &active_tcp, &[], t0);
        assert!(cd.is_empty() && due.is_empty());

        // 2. VMware 控制台窗口打开着原 displayName 时同样保护不倒计时
        let gui_names = extract_vmware_gui_vm_names(&["Win10 Pro Original - VMware Workstation".into()]);
        let (cd, due) = tracker.evaluate_tick(&[vm.clone()], &empty_tcp, &gui_names, t0);
        assert!(cd.is_empty() && due.is_empty());

        // 3. 连接断开且无控制台 -> 开始 10 分钟倒计时
        let (cd, due) = tracker.evaluate_tick(&[vm.clone()], &empty_tcp, &[], t0);
        assert!(due.is_empty());
        assert_eq!(cd.get("vm1").unwrap().remaining_secs, 600);

        // 4. 经过 4 分钟 -> 剩余 360 秒
        let t4 = t0 + Duration::from_secs(240);
        let (cd, due) = tracker.evaluate_tick(&[vm.clone()], &empty_tcp, &[], t4);
        assert!(due.is_empty());
        assert_eq!(cd.get("vm1").unwrap().remaining_secs, 360);

        // 5. 中途点「延后 10 分钟」-> 清空倒计时且 9 分钟内不触发
        tracker.snooze("vm1", Duration::from_secs(600), t4);
        let (cd, due) = tracker.evaluate_tick(&[vm.clone()], &empty_tcp, &[], t4 + Duration::from_secs(540));
        assert!(cd.is_empty() && due.is_empty());

        // 6. 延后到期后重新进入空闲并撑满 10 分钟 -> 准时触发到期回收
        let t_after_snooze = t4 + Duration::from_secs(601);
        let (cd, due) = tracker.evaluate_tick(&[vm.clone()], &empty_tcp, &[], t_after_snooze);
        assert!(due.is_empty());
        assert_eq!(cd.get("vm1").unwrap().remaining_secs, 600);

        let t_due = t_after_snooze + Duration::from_secs(600);
        let (cd, due) = tracker.evaluate_tick(&[vm], &empty_tcp, &[], t_due);
        assert!(cd.is_empty());
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].vm_id, "vm1");
    }
}
