use crate::i18n::{self, tr, AppLanguage};
use crate::idle_monitor::{
    IdleCountdownStatus, IdleMonitorEvent, IdleMonitorHandle, IdleVmConfig,
};
use crate::model::{
    now_unix_secs, AppStore, CandidateScanResult, HealthItem, IdlePowerAction, PublishedApp,
    RdpPreset, VmRecord, VmRunState,
};
use crate::tray::{TrayController, TrayEvent, TraySnapshot};
use crate::ui::theme::{
    apply_command_theme, attach_command_window_cloak, extract_win32_hwnd, load_png_texture,
    CmdPalette, LOG_DRAWER_DEFAULT_HEIGHT,
};
use crate::updater::{self, ReleaseUpdateInfo, UpdateCheckOutcome, UpdateUiState};
use crate::vmware_bridge::{
    normalize_vmx_key, PublishBatchOutcome, ScannedVm, VmPowerAction,
};
use crate::win_api::{self, trim_process_working_set, StartupWindowCloak};
use crate::{rdp_engine, store, vmware_bridge};
use base64::Engine;
use eframe::egui;
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

pub(crate) const RAIL_WIDTH_EXPANDED: f32 = 212.0;
pub(crate) const RAIL_WIDTH_COLLAPSED: f32 = 64.0;
const WIDE_INSPECTOR_THRESHOLD: f32 = 1040.0;
pub(crate) const PRESET_CTX_MENU_ID_KEY: &str = "cmd_preset_ctx_menu_state";

const MAX_LOG_ENTRIES: usize = 100;
const TEX_KEY_VM_BADGE_PREVIEW: &str = "vmbadge::preview";

#[derive(PartialEq, Eq, Clone, Debug)]
pub enum ActiveTab {
    AllApps,
    Vm(String),
    AddVm,
    Settings,
}

#[derive(PartialEq, Eq, Clone, Copy, Debug)]
pub enum VmSubView {
    Apps,
    Discover,
    Health,
    Settings,
}

#[derive(PartialEq, Eq, Clone, Copy)]
pub enum AppLayoutMode {
    Grid,
    List,
}

#[derive(PartialEq, Eq, Clone, Copy, Default)]
pub enum AppFilterMode {
    #[default]
    All,
    Pinned,
    Recent,
}

#[derive(PartialEq, Eq, Clone, Copy, Default)]
pub enum PresetSettingsTab {
    #[default]
    Basic,
    Devices,
    Display,
    Advanced,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LogLevel {
    Info,
    Success,
    Warn,
    Error,
}

#[derive(Clone)]
pub struct LogEntry {
    pub time_label: String,
    pub level: LogLevel,
    pub message: String,
}

/// 危险操作二次确认动作（严禁绑定全局 Enter 误触）
#[derive(Clone)]
pub enum ConfirmAction {
    PowerOffHard {
        vm: VmRecord,
    },
    RemoveVm {
        vm_id: String,
        vm_name: String,
    },
    DeleteApps {
        /// 支持按 VM 分组的单个或批量删除
        groups: Vec<(String, Vec<String>)>,
        summary: String,
    },
}

/// 编辑已发布应用属性弹窗状态
#[derive(Clone)]
pub struct EditAppModal {
    pub vm_id: String,
    pub alias: String,
    pub name: String,
    pub path: String,
    pub cmdline: String,
}

/// 编辑虚拟机显示名称与自定义图标弹窗状态（支持名称、文字、背景颜色与本地图片）
#[derive(Clone)]
pub struct EditVmBadgeModal {
    pub vm_id: String,
    pub vm_name: String,
    pub badge_text: String,
    pub badge_color: String,
    pub has_image: bool,
    pub pending_image_rgba: Option<(u32, u32, Vec<u8>)>,
    pub pending_remove_image: bool,
    pub decoding_image: bool,
    pub orig_name: String,
    pub orig_text: String,
    pub orig_color: String,
    pub orig_has_image: bool,
}

/// 虚拟机设置页独立编辑草稿（未点保存绝不随 UI 偏好顺手落盘）
#[derive(Clone, PartialEq, Eq)]
pub struct VmSettingsDraft {
    pub name: String,
    pub username: String,
    pub password: String,
    pub rdp_port: u16,
    pub wake_timeout_secs: u32,
    pub preset_id: String,
    pub auto_inject_rdp_cred: bool,
    pub headless_wake: bool,
    pub idle_auto_power: bool,
    pub idle_timeout_mins: u32,
    pub idle_power_action: IdlePowerAction,
}

impl VmSettingsDraft {
    pub fn from_vm(vm: &VmRecord) -> Self {
        Self {
            name: vm.name.clone(),
            username: vm.username.clone(),
            password: vm.password.clone(),
            rdp_port: vm.rdp_port,
            wake_timeout_secs: vm.wake_timeout_secs,
            preset_id: vm.preset_id.clone(),
            auto_inject_rdp_cred: vm.auto_inject_rdp_cred,
            headless_wake: vm.headless_wake,
            idle_auto_power: vm.idle_auto_power,
            idle_timeout_mins: vm.effective_idle_timeout_mins(),
            idle_power_action: vm.idle_power_action,
        }
    }

    pub fn is_dirty(&self, vm: &VmRecord) -> bool {
        self.name != vm.name
            || self.username != vm.username
            || self.password != vm.password
            || self.rdp_port != vm.rdp_port
            || self.wake_timeout_secs != vm.wake_timeout_secs
            || self.preset_id != vm.preset_id
            || self.auto_inject_rdp_cred != vm.auto_inject_rdp_cred
            || self.headless_wake != vm.headless_wake
            || self.idle_auto_power != vm.idle_auto_power
            || self.idle_timeout_mins != vm.effective_idle_timeout_mins()
            || self.idle_power_action != vm.idle_power_action
    }
}

/// 全局设置页独立编辑草稿
#[derive(Clone)]
pub struct SettingsDraft {
    pub presets: Vec<RdpPreset>,
    pub custom_vmrun_path: String,
}

impl SettingsDraft {
    pub fn from_store(store: &AppStore) -> Self {
        Self {
            presets: store.presets.clone(),
            custom_vmrun_path: store.custom_vmrun_path.clone(),
        }
    }

    pub fn is_dirty(&self, store: &AppStore) -> bool {
        self.presets != store.presets || self.custom_vmrun_path != store.custom_vmrun_path
    }
}

/// 手动添加虚拟机表单状态（从 God Struct 收口）
pub struct ManualVmForm {
    pub name: String,
    pub vmx_path: String,
    pub os_label: String,
    pub username: String,
    pub password: String,
}

impl Default for ManualVmForm {
    fn default() -> Self {
        Self {
            name: String::new(),
            vmx_path: String::new(),
            os_label: "Win10".into(),
            username: String::new(),
            password: String::new(),
        }
    }
}

impl ManualVmForm {
    pub fn reset_after_add(&mut self) {
        self.name.clear();
        self.vmx_path.clear();
        self.username.clear();
        self.password.clear();
    }
}

/// 预设面板 UI 交互状态（从 God Struct 收口）
#[derive(Default)]
pub struct PresetUiState {
    pub selected_idx: usize,
    pub tab: PresetSettingsTab,
    pub editing_meta: bool,
    pub rename_backup: Option<String>,
    pub rename_focus_next: bool,
    pub show_rdp_preview: bool,
    /// 按预设快照缓存 `.rdp` 预览文本，避免开启预览后每帧重建
    pub rdp_preview_cache: Option<(RdpPreset, String)>,
}

impl PresetUiState {
    pub fn reset_rename(&mut self) {
        self.editing_meta = false;
        self.rename_backup = None;
        self.rename_focus_next = false;
    }

    pub fn cached_rdp_preview(&mut self, preset: &RdpPreset) -> &str {
        let hit = self
            .rdp_preview_cache
            .as_ref()
            .map(|(cached, _)| cached == preset)
            .unwrap_or(false);
        if !hit {
            let txt = rdp_engine::build_preset_preview_rdp(preset);
            self.rdp_preview_cache = Some((preset.clone(), txt));
        }
        &self.rdp_preview_cache.as_ref().unwrap().1
    }
}

/// 按虚拟机完全隔离的临时 UI 状态（杜绝跨 VM 串台）
#[derive(Default)]
pub struct VmUiState {
    pub subview: Option<VmSubView>,
    pub app_search: String,
    pub candidate_filter: String,
    pub selected_app_alias: Option<String>,
    pub multi_select_mode: bool,
    pub selected_app_aliases: HashSet<String>,
    pub discover_multi_select: bool,
    pub selected_candidates: HashSet<String>,
    pub manual_exe_name: String,
    pub manual_exe_path: String,
    pub manual_exe_cmdline: String,
    pub show_password_plain: bool,
    pub settings_draft: Option<VmSettingsDraft>,
    /// 候选软件筛选结果索引缓存（按 `(scan_epoch, filter_lower)` 失效，避免每帧克隆 500 条候选软件）
    pub discover_cache_key: Option<(u64, String)>,
    pub discover_filtered_indices: Vec<usize>,
}

/// 后台任务计数与 IP 轮询代际号追踪器
#[derive(Default)]
struct JobTracker {
    global_jobs: usize,
    vm_jobs: HashMap<String, usize>,
    boot_ip_gen: HashMap<String, u64>,
}

impl JobTracker {
    fn is_global_busy(&self) -> bool {
        self.global_jobs > 0
    }

    fn is_any_busy(&self) -> bool {
        self.global_jobs > 0 || self.vm_jobs.values().any(|&c| c > 0)
    }

    fn is_vm_busy(&self, vm_id: &str) -> bool {
        self.vm_jobs.get(vm_id).copied().unwrap_or(0) > 0
    }

    fn inc_global(&mut self) {
        self.global_jobs += 1;
    }

    fn dec_global(&mut self) {
        self.global_jobs = self.global_jobs.saturating_sub(1);
    }

    fn inc_vm(&mut self, vm_id: &str) {
        *self.vm_jobs.entry(vm_id.to_string()).or_insert(0) += 1;
    }

    fn dec_vm(&mut self, vm_id: &str) {
        if let Some(cnt) = self.vm_jobs.get_mut(vm_id) {
            *cnt = cnt.saturating_sub(1);
            if *cnt == 0 {
                self.vm_jobs.remove(vm_id);
            }
        }
    }

    fn next_boot_ip_gen(&mut self, vm_id: &str) -> u64 {
        let entry = self.boot_ip_gen.entry(vm_id.to_string()).or_insert(0);
        *entry = entry.wrapping_add(1);
        *entry
    }

    fn is_current_boot_ip_gen(&self, vm_id: &str, gen: u64) -> bool {
        self.boot_ip_gen.get(vm_id).copied() == Some(gen)
    }
}

/// 统一图标 GPU 纹理缓存（含负缓存、预览单次上传与按前缀精准回收）
#[derive(Default)]
struct IconCache {
    textures: HashMap<String, Option<egui::TextureHandle>>,
}

impl IconCache {
    fn pub_key(vm_id: &str, alias: &str) -> String {
        format!("pub::{}::{}", vm_id, alias)
    }

    fn vm_badge_key(vm_id: &str) -> String {
        format!("vmbadge::{}", vm_id)
    }

    fn decode_and_cache_png_bytes(
        &mut self,
        ctx: &egui::Context,
        key: String,
        bytes: Option<Vec<u8>>,
    ) -> Option<egui::TextureId> {
        let decoded = bytes.and_then(|raw| load_png_texture(ctx, &key, &raw));
        let id = decoded.as_ref().map(|t| t.id());
        self.textures.insert(key, decoded);
        id
    }

    fn get_or_load_vm_badge(
        &mut self,
        ctx: &egui::Context,
        vm_id: &str,
    ) -> Option<egui::TextureId> {
        let key = Self::vm_badge_key(vm_id);
        if let Some(entry) = self.textures.get(&key) {
            return entry.as_ref().map(|t| t.id());
        }
        let bytes = store::load_vm_badge_png_bytes(vm_id);
        self.decode_and_cache_png_bytes(ctx, key, bytes)
    }

    /// 预览纹理仅在缓存失效（重新选图）时上传 GPU 一次，彻底避免每帧重传
    fn get_or_upload_vm_badge_preview(
        &mut self,
        ctx: &egui::Context,
        w: u32,
        h: u32,
        rgba: &[u8],
    ) -> egui::TextureId {
        if let Some(Some(existing)) = self.textures.get(TEX_KEY_VM_BADGE_PREVIEW) {
            return existing.id();
        }
        let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], rgba);
        let tex = ctx.load_texture(
            TEX_KEY_VM_BADGE_PREVIEW.to_string(),
            img,
            egui::TextureOptions::LINEAR,
        );
        let id = tex.id();
        self.textures
            .insert(TEX_KEY_VM_BADGE_PREVIEW.to_string(), Some(tex));
        id
    }

    fn clear_vm_badge_preview(&mut self) {
        self.textures.remove(TEX_KEY_VM_BADGE_PREVIEW);
    }

    fn invalidate_vm_badge(&mut self, vm_id: &str) {
        self.textures.remove(&Self::vm_badge_key(vm_id));
        self.clear_vm_badge_preview();
    }

    fn get_or_load_published(
        &mut self,
        ctx: &egui::Context,
        vm_id: &str,
        alias: &str,
    ) -> Option<egui::TextureId> {
        let key = Self::pub_key(vm_id, alias);
        if let Some(entry) = self.textures.get(&key) {
            return entry.as_ref().map(|t| t.id());
        }
        let bytes = store::load_icon_png_bytes(vm_id, alias);
        self.decode_and_cache_png_bytes(ctx, key, bytes)
    }

    fn get_or_load_b64(
        &mut self,
        ctx: &egui::Context,
        key: &str,
        b64: &Option<String>,
    ) -> Option<egui::TextureId> {
        if let Some(entry) = self.textures.get(key) {
            return entry.as_ref().map(|t| t.id());
        }
        let bytes = b64
            .as_ref()
            .and_then(|s| base64::engine::general_purpose::STANDARD.decode(s).ok());
        self.decode_and_cache_png_bytes(ctx, key.to_string(), bytes)
    }

    fn invalidate_pub(&mut self, vm_id: &str, alias: &str) {
        self.textures.remove(&Self::pub_key(vm_id, alias));
    }

    fn release_all_candidates(&mut self) {
        self.textures.retain(|k, _| !k.starts_with("cand::"));
    }

    fn release_vm_candidates(&mut self, vm_id: &str) {
        let prefix = format!("cand::{}::", vm_id);
        self.textures.retain(|k, _| !k.starts_with(&prefix));
    }

    fn release_vm_all(&mut self, vm_id: &str) {
        let pub_prefix = format!("pub::{}::", vm_id);
        let cand_prefix = format!("cand::{}::", vm_id);
        let badge_key = Self::vm_badge_key(vm_id);
        self.textures.retain(|k, _| {
            !k.starts_with(&pub_prefix) && !k.starts_with(&cand_prefix) && k != &badge_key
        });
    }
}

enum WorkerMsg {
    VmsScanned {
        scanned: Vec<ScannedVm>,
        known_states: HashMap<String, (VmRunState, Option<String>)>,
        silent: bool,
        scan_start_epoch: u64,
    },
    PowerDone {
        vm_id: String,
        vmx_path: String,
        action: VmPowerAction,
        res: Result<String, String>,
    },
    BootIpReady {
        vm_id: String,
        gen: u64,
        ip: Option<String>,
    },
    PublishedSynced {
        vm_id: String,
        updated_icon_aliases: Vec<String>,
        res: Result<Vec<PublishedApp>, String>,
    },
    CandidatesScanned {
        vm_id: String,
        res: Result<CandidateScanResult, String>,
    },
    HealthResult {
        vm_id: String,
        res: Result<Vec<HealthItem>, String>,
    },
    AppsBatchPublished {
        vm_id: String,
        apps: Vec<PublishedApp>,
        res: Result<PublishBatchOutcome, String>,
    },
    AppsDeleted {
        vm_id: String,
        aliases: Vec<String>,
        res: Result<(), String>,
    },
    ShortcutDone {
        vm_id: String,
        res: Result<String, String>,
    },
    Progress(String),
    LaunchDone {
        vm_id: String,
        app_alias: Option<String>,
        new_ip: Option<String>,
        sign_warning: Option<String>,
        res: Result<String, String>,
    },
    RdpDisconnected {
        vm_id: String,
        vm_name: String,
        count: usize,
    },
    RdpSignSetupDone(Result<rdp_engine::RdpSignCertInfo, String>),
    RdpSignUninstallDone(Result<(), String>),
    VmBadgeImageDecoded {
        vm_id: String,
        res: Result<(u32, u32, Vec<u8>), String>,
    },
    VmBadgeSaved {
        vm_id: String,
        res: Result<(), String>,
    },
    CredentialsCleared {
        vm_name: String,
        res: Result<(), String>,
    },
    VmrunDetected {
        detected: Option<(String, &'static str)>,
        warning: Option<String>,
    },
    VmwareGuiOpened {
        vm_id: String,
        vmx_path: String,
        was_running: bool,
        res: Result<String, String>,
    },
    ShortcutsMigrated(usize),
    IdleEvent(IdleMonitorEvent),
    UpdateChecked {
        manual: bool,
        res: Result<UpdateCheckOutcome, String>,
    },
    UpdateDownloadProgress {
        gen: u64,
        downloaded: u64,
        total: u64,
    },
    UpdateDownloadVerifying {
        gen: u64,
    },
    UpdateInstalled {
        gen: u64,
        version: String,
        relaunch_exe: PathBuf,
    },
    UpdateDownloadFailed {
        gen: u64,
        info: ReleaseUpdateInfo,
        cancelled: bool,
        err: String,
    },
}

enum LaunchKind {
    RemoteApp(PublishedApp),
    FullDesktop,
}

pub struct VmraCompanionApp {
    pub store: AppStore,
    state_map: HashMap<String, VmRunState>,
    known_vmx_keys: HashSet<String>,
    pub scanned_cache: Vec<ScannedVm>,
    pub cached_vmrun_detect: Option<(String, &'static str)>,
    pub cached_vmrun_warning: Option<String>,
    pub vmrun_detect_ready: bool,

    // Command 曜石布局状态
    pub rail_expanded: bool,
    pub show_inspector: bool,
    pub narrow_inspector_open: bool,

    pub active_tab: ActiveTab,
    pub app_layout: AppLayoutMode,
    pub app_filter: AppFilterMode,
    pub sort_asc: bool,

    // 跨 VM 统一命令启动台状态
    pub global_app_search: String,
    pub global_selected_app: Option<(String, String)>,
    pub global_multi_select: bool,
    pub global_selected_apps: HashSet<(String, String)>,

    /// 按 VM 隔离的临时 UI 状态
    pub vm_ui: HashMap<String, VmUiState>,
    pub settings_draft: Option<SettingsDraft>,
    pub preset_ui: PresetUiState,
    pub vmrun_editing_path: bool,
    pub focus_search_next: bool,
    brand_icon_tex: Option<egui::TextureHandle>,
    pub update_state: UpdateUiState,
    pub scroll_settings_to_about_frames: u8,
    update_cancel: Arc<AtomicBool>,
    update_download_gen: u64,

    pub confirm_dialog: Option<ConfirmAction>,
    pub edit_app_modal: Option<EditAppModal>,
    pub edit_vm_badge_modal: Option<EditVmBadgeModal>,

    pub manual_vm: ManualVmForm,

    pub candidates_by_vm: HashMap<String, CandidateScanResult>,
    pub scan_epoch: u64,
    pub health_by_vm: HashMap<String, Vec<HealthItem>>,
    icons: IconCache,
    jobs: JobTracker,

    /// 分级状态反馈与历史操作日志抽屉
    pub last_status: LogEntry,
    pub logs: VecDeque<LogEntry>,
    pub show_log_drawer: bool,
    /// 记录底部日志抽屉实时高度（含用户拖拽后的高度，供窄屏检视抽屉精准贴齐底边）
    pub log_drawer_height: f32,

    was_focused: bool,
    last_scan_instant: Instant,
    started_at: Instant,
    startup_trim_done: bool,
    unfocused_since: Option<Instant>,
    background_trim_done: bool,
    main_hwnd: Option<isize>,
    tray: Option<TrayController>,
    main_window_visible: Arc<AtomicBool>,
    allow_real_exit: Arc<AtomicBool>,
    power_state_epoch: Arc<AtomicU64>,
    hidden_in_tray: bool,
    /// 静默自启进托盘时等待 eframe 首帧 `post_rendering()` 结束后的隐藏倒计时（0 = 无需隐藏）
    pending_initial_hide_frames: u8,
    /// 已完成的启动渲染帧计数（用于无 DWM 斗篷环境下仍确保托盘延后到首帧 ShowWindow 之后创建）
    startup_frames_drawn: u8,
    tray_dirty: bool,
    window_cloak: StartupWindowCloak,
    idle_monitor: IdleMonitorHandle,
    vmx_display_name_cache: HashMap<String, Option<String>>,
    last_idle_snapshot_sig: Option<u64>,
    active_rdp_vm_ids: HashSet<String>,
    last_rdp_poll_instant: Option<Instant>,
    tray_refresh_gens: Arc<std::sync::Mutex<HashMap<String, u64>>>,
    tx: Sender<WorkerMsg>,
    rx: Receiver<WorkerMsg>,
}

fn format_hms_parts(h: u16, m: u16, s: u16) -> String {
    format!("{:02}:{:02}:{:02}", h % 24, m % 60, s % 60)
}

fn format_local_hms() -> String {
    let (h, m, s) = win_api::get_local_hms();
    format_hms_parts(h, m, s)
}

/// 纯函数：判断当前帧是否已安全度过主窗口首帧显形阶段，可以延后拉起系统托盘
fn should_activate_deferred_tray(
    startup_frames_drawn: u8,
    is_cloaked: bool,
    minimize_to_tray: bool,
    tray_active: bool,
) -> bool {
    minimize_to_tray && !tray_active && !is_cloaked && startup_frames_drawn >= 2
}

/// 纯函数：合并扫描结果与已知状态到 `AppStore`（避免重复扫描与 O(n²) 归一化）
fn merge_scanned_vms_into_store(
    store: &mut AppStore,
    scanned: &[ScannedVm],
    known_states: &HashMap<String, (VmRunState, Option<String>)>,
) -> bool {
    let auto_import = !store.initial_discovery_done && store.vms.is_empty();
    let mut store_dirty = false;

    let mut idx_by_key: HashMap<String, usize> = store
        .vms
        .iter()
        .enumerate()
        .map(|(i, v)| (normalize_vmx_key(&v.vmx_path), i))
        .collect();

    for s in scanned {
        let key = normalize_vmx_key(&s.vmx_path);
        if let Some(&idx) = idx_by_key.get(&key) {
            let ex = &mut store.vms[idx];
            if ex.os_label != s.os_label {
                ex.os_label = s.os_label.clone();
                store_dirty = true;
            }
            if !s.guest_ip.is_empty() && ex.last_ip != s.guest_ip {
                ex.last_ip = s.guest_ip.clone();
                store_dirty = true;
            }
        } else if auto_import && s.is_windows {
            let mut rec = VmRecord::from_vmx(
                s.name.clone(),
                s.vmx_path.clone(),
                s.os_label.clone(),
            );
            rec.last_ip = s.guest_ip.clone();
            let new_idx = store.vms.len();
            store.vms.push(rec);
            idx_by_key.insert(key, new_idx);
            store_dirty = true;
        }
    }

    for vm in &mut store.vms {
        let key = normalize_vmx_key(&vm.vmx_path);
        if let Some((_, Some(ip))) = known_states.get(&key) {
            if !ip.is_empty() && vm.last_ip != *ip {
                vm.last_ip = ip.clone();
                store_dirty = true;
            }
        }
    }

    if auto_import {
        store.initial_discovery_done = true;
        store_dirty = true;
    }
    store_dirty
}

/// 纯函数：将远程同步回来的已发布应用列表保留本机元数据（置顶、最后启动时间、命令行兜底）
fn merge_synced_published_apps(existing: &[PublishedApp], incoming: &mut [PublishedApp]) {
    let old_meta: HashMap<&str, (bool, u64, &str)> = existing
        .iter()
        .map(|a| (a.alias.as_str(), (a.pinned, a.last_launched_ts, a.cmdline.as_str())))
        .collect();
    for a in incoming {
        if let Some(&(pin, ts, old_cmd)) = old_meta.get(a.alias.as_str()) {
            a.pinned = pin;
            a.last_launched_ts = ts;
            if a.cmdline.is_empty() && !old_cmd.is_empty() {
                a.cmdline = old_cmd.to_string();
            }
        }
    }
}

/// 纯函数：批量删除应用后同步清理全局与单机选态
fn cleanup_selection_after_apps_deleted(
    vm_id: &str,
    del_set: &HashSet<String>,
    global_selected_app: &mut Option<(String, String)>,
    global_selected_apps: &mut HashSet<(String, String)>,
    vm_ui_st: &mut VmUiState,
) {
    if let Some((ref sel_vid, ref sel_al)) = *global_selected_app {
        if sel_vid == vm_id && del_set.contains(sel_al) {
            *global_selected_app = None;
        }
    }
    global_selected_apps.retain(|(vid, al)| !(vid == vm_id && del_set.contains(al)));

    if let Some(ref sel) = vm_ui_st.selected_app_alias {
        if del_set.contains(sel) {
            vm_ui_st.selected_app_alias = None;
        }
    }
    vm_ui_st.selected_app_aliases.retain(|a| !del_set.contains(a));
}

/// 纯函数：构造精简的启动上下文快照（仅携带当前所需预设与签名字段，避免克隆整库所有 VM）
fn build_lightweight_launch_store(store: &AppStore, vm: &VmRecord) -> AppStore {
    let preset = rdp_engine::resolve_preset(store, vm);
    AppStore {
        language: store.language,
        custom_vmrun_path: store.custom_vmrun_path.clone(),
        presets: vec![preset],
        vms: Vec::new(),
        ui_prefs: Default::default(),
        initial_discovery_done: store.initial_discovery_done,
        rdp_sign_enabled: store.rdp_sign_enabled,
        rdp_sign_sha256: store.rdp_sign_sha256.clone(),
        rdp_sign_sha1: store.rdp_sign_sha1.clone(),
        minimize_to_tray: store.minimize_to_tray,
        autostart_enabled: store.autostart_enabled,
        autostart_silent: store.autostart_silent,
        auto_check_updates: store.auto_check_updates,
        last_update_check_ts: store.last_update_check_ts,
        skipped_update_version: store.skipped_update_version.clone(),
        shortcuts_migrated_to_stable: store.shortcuts_migrated_to_stable,
        auto_refresh_guest_tray: store.auto_refresh_guest_tray,
    }
}

#[derive(Debug, PartialEq, Eq)]
enum EscAction {
    CloseLogDrawer,
    CloseNarrowInspector,
    BlockedByPopupOrRename,
    ClearGlobalSearch,
    ExitGlobalMultiSelect,
    ClearVmSearch(String),
    ExitVmMultiSelect(String),
    ClearDiscoverFilter(String),
    ExitDiscoverMultiSelect(String),
    ReturnAllApps,
    None,
}

#[allow(clippy::too_many_arguments)]
fn resolve_escape_action(
    show_log_drawer: bool,
    narrow_inspector_open: bool,
    any_popup_or_rename: bool,
    active_tab: &ActiveTab,
    global_app_search: &str,
    global_multi_select: bool,
    vm_subview: Option<VmSubView>,
    vm_ui_st: Option<&VmUiState>,
) -> EscAction {
    if show_log_drawer {
        return EscAction::CloseLogDrawer;
    }
    if narrow_inspector_open {
        return EscAction::CloseNarrowInspector;
    }
    if any_popup_or_rename {
        return EscAction::BlockedByPopupOrRename;
    }
    match active_tab {
        ActiveTab::AllApps => {
            if !global_app_search.is_empty() {
                EscAction::ClearGlobalSearch
            } else if global_multi_select {
                EscAction::ExitGlobalMultiSelect
            } else {
                EscAction::None
            }
        }
        ActiveTab::Vm(vm_id) => match (vm_subview.unwrap_or(VmSubView::Apps), vm_ui_st) {
            (VmSubView::Apps, Some(st)) if !st.app_search.is_empty() => {
                EscAction::ClearVmSearch(vm_id.clone())
            }
            (VmSubView::Apps, Some(st)) if st.multi_select_mode => {
                EscAction::ExitVmMultiSelect(vm_id.clone())
            }
            (VmSubView::Discover, Some(st)) if !st.candidate_filter.is_empty() => {
                EscAction::ClearDiscoverFilter(vm_id.clone())
            }
            (VmSubView::Discover, Some(st)) if st.discover_multi_select => {
                EscAction::ExitDiscoverMultiSelect(vm_id.clone())
            }
            _ => EscAction::None,
        },
        ActiveTab::AddVm | ActiveTab::Settings => EscAction::ReturnAllApps,
    }
}

impl VmraCompanionApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        outcome: store::StoreLoadOutcome,
        start_hidden: bool,
    ) -> Self {
        let main_hwnd = extract_win32_hwnd(cc);
        // 统一先挂接 DWM 隐身斗篷（正常启动防闪白；静默自启挡住 eframe 0.29 首帧强显窗口）
        let window_cloak = attach_command_window_cloak(cc);
        apply_command_theme(&cc.egui_ctx);
        let mut store = outcome.store;
        // 冷启动不在主 UI 线程同步扫描注册表/系统进程/PATH，延后至下方后台异步探测以加速首帧显示
        let cached_vmrun_detect = None;
        let cached_vmrun_warning = None;
        let (tx, rx) = mpsc::channel();

        // 开机自启持久化自愈
        let mut autostart_sync_warn: Option<String> = None;
        if store.autostart_enabled {
            if let Err(e) = win_api::sync_windows_autostart(true) {
                autostart_sync_warn = Some(if i18n::is_en() {
                    format!("Failed to calibrate Windows startup entry: {}", e)
                } else {
                    format!("开机自启路径校准失败：{}", e)
                });
            }
        } else if win_api::is_windows_autostart_registered() {
            store.autostart_enabled = true;
            let _ = win_api::sync_windows_autostart(true);
            let _ = store::save_store(&store);
        }

        let valid_ids: HashSet<String> = store.vms.iter().map(|v| v.id.clone()).collect();
        let active_tab = match &store.ui_prefs.active_vm_id {
            Some(id) if valid_ids.contains(id) => ActiveTab::Vm(id.clone()),
            _ => ActiveTab::AllApps,
        };
        let rail_expanded = store.ui_prefs.rail_expanded;
        let app_layout = if store.ui_prefs.is_list_view {
            AppLayoutMode::List
        } else {
            AppLayoutMode::Grid
        };
        let sort_asc = store.ui_prefs.sort_asc;
        let known_vmx_keys: HashSet<String> = store
            .vms
            .iter()
            .map(|v| normalize_vmx_key(&v.vmx_path))
            .collect();

        let init_entry = LogEntry {
            time_label: format_local_hms(),
            level: LogLevel::Info,
            message: tr(
                "正在检测本机 VMware 虚拟机状态...",
                "Scanning local VMware virtual machines...",
            )
            .into(),
        };

        let main_window_visible = Arc::new(AtomicBool::new(!start_hidden));
        let allow_real_exit = Arc::new(AtomicBool::new(false));
        let power_state_epoch = Arc::new(AtomicU64::new(0));
        let tx_idle = tx.clone();
        let idle_monitor = IdleMonitorHandle::start(
            cc.egui_ctx.clone(),
            main_window_visible.clone(),
            main_hwnd,
            power_state_epoch.clone(),
            move |ev| {
                let _ = tx_idle.send(WorkerMsg::IdleEvent(ev));
            },
        );
        let mut app = Self {
            store,
            state_map: HashMap::new(),
            known_vmx_keys,
            scanned_cache: Vec::new(),
            cached_vmrun_detect,
            cached_vmrun_warning,
            vmrun_detect_ready: false,
            rail_expanded,
            show_inspector: true,
            narrow_inspector_open: false,
            active_tab,
            app_layout,
            app_filter: AppFilterMode::All,
            sort_asc,
            global_app_search: String::new(),
            global_selected_app: None,
            global_multi_select: false,
            global_selected_apps: HashSet::new(),
            vm_ui: HashMap::new(),
            settings_draft: None,
            preset_ui: PresetUiState::default(),
            vmrun_editing_path: false,
            focus_search_next: false,
            brand_icon_tex: None,
            update_state: UpdateUiState::Idle,
            scroll_settings_to_about_frames: 0,
            update_cancel: Arc::new(AtomicBool::new(false)),
            update_download_gen: 0,
            confirm_dialog: None,
            edit_app_modal: None,
            edit_vm_badge_modal: None,
            manual_vm: ManualVmForm::default(),
            candidates_by_vm: HashMap::new(),
            scan_epoch: 0,
            health_by_vm: HashMap::new(),
            icons: IconCache::default(),
            jobs: JobTracker::default(),
            last_status: init_entry,
            logs: VecDeque::with_capacity(MAX_LOG_ENTRIES),
            show_log_drawer: false,
            log_drawer_height: LOG_DRAWER_DEFAULT_HEIGHT,
            was_focused: !start_hidden,
            last_scan_instant: Instant::now(),
            started_at: Instant::now(),
            startup_trim_done: false,
            unfocused_since: None,
            background_trim_done: false,
            main_hwnd,
            tray: None,
            main_window_visible,
            allow_real_exit,
            power_state_epoch,
            hidden_in_tray: start_hidden,
            pending_initial_hide_frames: if start_hidden { 2 } else { 0 },
            startup_frames_drawn: 0,
            tray_dirty: true,
            window_cloak,
            idle_monitor,
            vmx_display_name_cache: HashMap::new(),
            last_idle_snapshot_sig: None,
            active_rdp_vm_ids: HashSet::new(),
            last_rdp_poll_instant: None,
            tray_refresh_gens: Arc::new(std::sync::Mutex::new(HashMap::new())),
            tx,
            rx,
        };

        if let Some(warn) = outcome.warning {
            app.push_log(LogLevel::Warn, warn);
        }
        if let Some(warn) = autostart_sync_warn {
            app.push_log(LogLevel::Warn, warn);
        }
        // 异步探测 vmrun.exe 与 VIX 运行库，避免主线程首帧阻塞
        let custom_vmrun = app.store.custom_vmrun_path.clone();
        app.refresh_vmrun_detect_cache_async(custom_vmrun, cc.egui_ctx.clone());
        // 仅在固定启动副本已就绪且尚未完成一次性迁移时后台预检旧版桌面快捷方式（纯 Rust 预检，无需迁移时 0 PowerShell 进程）
        if !app.store.shortcuts_migrated_to_stable && store::stable_launcher_exe_path().is_file() {
            let tx_mig = app.tx.clone();
            let ctx_mig = cc.egui_ctx.clone();
            let vis_mig = app.main_window_visible.clone();
            let hwnd_mig = app.main_hwnd;
            thread::spawn(move || {
                if let Ok(cnt) = rdp_engine::migrate_desktop_shortcuts_to_stable_exe() {
                    let _ = tx_mig.send(WorkerMsg::ShortcutsMigrated(cnt));
                    win_api::wake_ui_for_state_event(&ctx_mig, &vis_mig, hwnd_mig);
                }
            });
        }
        // 仅在静默开机自启时立即挂托盘；正常打开窗口时延后到主窗口完成首帧显形后再创建托盘，
        // 彻底避免托盘宿主窗口/Shell_NotifyIconW 抢在主窗口首帧 ShowWindow 之前干扰前台显窗
        if start_hidden && app.store.minimize_to_tray {
            app.ensure_tray_active(&cc.egui_ctx);
        }
        app.sync_idle_monitor_snapshot();
        app.scan_local_vms(cc.egui_ctx.clone(), start_hidden);
        if updater::should_auto_check_now(
            app.store.auto_check_updates,
            start_hidden,
            app.store.last_update_check_ts,
            now_unix_secs(),
        ) {
            app.check_for_updates(cc.egui_ctx.clone(), false);
        }
        if start_hidden {
            trim_process_working_set();
        }
        app
    }

    fn spawn_worker<F>(&self, ctx: egui::Context, task: F)
    where
        F: FnOnce(&Sender<WorkerMsg>, &egui::Context) + Send + 'static,
    {
        let tx = self.tx.clone();
        let visible = self.main_window_visible.clone();
        let main_hwnd = self.main_hwnd;
        thread::spawn(move || {
            task(&tx, &ctx);
            win_api::wake_ui_for_state_event(&ctx, &visible, main_hwnd);
        });
    }

    fn rebuild_known_vmx_keys(&mut self) {
        self.known_vmx_keys.clear();
        for vm in &self.store.vms {
            self.known_vmx_keys.insert(normalize_vmx_key(&vm.vmx_path));
        }
    }

    pub fn push_log(&mut self, level: LogLevel, msg: impl Into<String>) {
        let entry = LogEntry {
            time_label: format_local_hms(),
            level,
            message: msg.into(),
        };
        self.last_status = entry.clone();
        if self.logs.len() >= MAX_LOG_ENTRIES {
            self.logs.pop_front();
        }
        self.logs.push_back(entry);
    }

    pub fn is_global_busy(&self) -> bool {
        self.jobs.is_global_busy()
    }

    pub fn is_any_busy(&self) -> bool {
        self.jobs.is_any_busy()
    }

    pub fn is_vm_busy(&self, vm_id: &str) -> bool {
        self.jobs.is_vm_busy(vm_id)
    }

    pub fn vm_ui_mut(&mut self, vm_id: &str) -> &mut VmUiState {
        self.vm_ui.entry(vm_id.to_string()).or_default()
    }

    pub fn current_subview(&self, vm_id: &str) -> VmSubView {
        self.vm_ui
            .get(vm_id)
            .and_then(|s| s.subview)
            .unwrap_or(VmSubView::Apps)
    }

    /// 释放「添加应用」页产生的临时候选软件 GPU 纹理
    fn release_candidate_textures(&mut self) {
        self.icons.release_all_candidates();
    }

    pub fn set_subview(&mut self, vm_id: &str, view: VmSubView) {
        let prev = self.current_subview(vm_id);
        self.vm_ui_mut(vm_id).subview = Some(view);
        if prev == VmSubView::Discover && view != VmSubView::Discover {
            self.release_candidate_textures();
        }
    }

    /// 跳转到设置中心并直接定位选中指定 RDP 预设（供单机连接设置联动跳转）
    pub fn open_settings_for_preset(&mut self, preset_id: &str) {
        let draft = self
            .settings_draft
            .get_or_insert_with(|| SettingsDraft::from_store(&self.store));
        if let Some(idx) = draft.presets.iter().position(|p| p.id == preset_id) {
            self.preset_ui.selected_idx = idx;
        }
        self.preset_ui.reset_rename();
        self.active_tab = ActiveTab::Settings;
        self.persist_ui_prefs();
    }

    /// 切换显示语言（即时生效并持久化，同步刷新系统托盘菜单语言）
    pub fn set_app_language(&mut self, lang: AppLanguage) {
        if self.store.language == lang {
            return;
        }
        self.store.language = lang;
        i18n::set_language(lang);
        self.tray_dirty = true;
        if self.save_store_checked() {
            self.push_log(
                LogLevel::Success,
                tr("界面语言已切换", "Display language updated"),
            );
        }
    }

    /// 统一宽屏/窄屏检视栏开关（消除 4 处重复分支）
    pub fn toggle_inspector(&mut self, wide: bool) {
        if wide {
            self.show_inspector = !self.show_inspector;
        } else {
            self.narrow_inspector_open = !self.narrow_inspector_open;
        }
    }

    /// 统一复制文本到剪贴板并写入状态栏日志
    pub fn copy_text_with_log(&mut self, ctx: &egui::Context, text: impl Into<String>, log_msg: impl Into<String>) {
        ctx.copy_text(text.into());
        self.push_log(LogLevel::Info, log_msg);
    }

    /// 后台异步重新探测 vmrun.exe，避免 UI 线程访问注册表与文件系统
    pub fn refresh_vmrun_detect_cache_async(&mut self, custom_path: String, ctx: egui::Context) {
        self.spawn_worker(ctx, move |tx, _| {
            let detected = vmware_bridge::locate_vmrun_with_type(&custom_path);
            let warning = detected
                .as_ref()
                .and_then(|(p, _)| vmware_bridge::check_vmrun_vix_warning(p));
            let _ = tx.send(WorkerMsg::VmrunDetected { detected, warning });
        });
    }

    pub fn persist_ui_prefs(&mut self) {
        self.store.ui_prefs.rail_expanded = self.rail_expanded;
        self.store.ui_prefs.is_list_view = self.app_layout == AppLayoutMode::List;
        self.store.ui_prefs.sort_asc = self.sort_asc;
        self.store.ui_prefs.active_vm_id = match &self.active_tab {
            ActiveTab::Vm(id) => Some(id.clone()),
            _ => None,
        };
        self.tray_dirty = true;
        if let Err(e) = store::save_store(&self.store) {
            self.push_log(
                LogLevel::Error,
                format!(
                    "{}: {}",
                    tr("保存界面偏好失败", "Failed to save UI preferences"),
                    e
                ),
            );
        }
    }

    pub fn save_store_checked(&mut self) -> bool {
        self.tray_dirty = true;
        match store::save_store(&self.store) {
            Ok(()) => true,
            Err(e) => {
                self.push_log(
                    LogLevel::Error,
                    format!("{}: {}", tr("保存配置失败", "Failed to save configuration"), e),
                );
                false
            }
        }
    }

    fn active_vm(&self) -> Option<&VmRecord> {
        if let ActiveTab::Vm(ref id) = self.active_tab {
            self.store.vms.iter().find(|v| v.id == *id)
        } else {
            None
        }
    }

    /// 纯内存查询运行状态（零同步 Path::exists 阻塞，由后台扫描统一刷新 state_map）
    pub fn vm_run_state(&self, vm: &VmRecord) -> VmRunState {
        self.state_map
            .get(&normalize_vmx_key(&vm.vmx_path))
            .copied()
            .unwrap_or(VmRunState::Stopped)
    }

    pub fn has_active_rdp(&self, vm_id: &str) -> bool {
        self.active_rdp_vm_ids.contains(vm_id)
    }

    pub fn refresh_active_rdp_states(&mut self) {
        self.last_rdp_poll_instant = Some(Instant::now());
        let mut targets: HashSet<(std::net::Ipv4Addr, u16)> = HashSet::new();
        for vm in &self.store.vms {
            if !self.vm_run_state(vm).is_running() {
                continue;
            }
            if let Ok(ip) = vm.last_ip.trim().parse::<std::net::Ipv4Addr>() {
                targets.insert((ip, vm.rdp_port));
            }
        }
        self.active_rdp_vm_ids.clear();
        if targets.is_empty() {
            return;
        }
        let endpoints = win_api::list_active_mstsc_for_endpoints(&targets);
        if endpoints.is_empty() {
            return;
        }
        for vm in &self.store.vms {
            if !self.vm_run_state(vm).is_running() {
                continue;
            }
            if let Ok(ip) = vm.last_ip.trim().parse::<std::net::Ipv4Addr>() {
                if endpoints.contains(&(ip, vm.rdp_port)) {
                    self.active_rdp_vm_ids.insert(vm.id.clone());
                }
            }
        }
    }

    fn bump_tray_refresh_gen(&self, vm_id: &str) -> u64 {
        if let Ok(mut map) = self.tray_refresh_gens.lock() {
            let e = map.entry(vm_id.to_string()).or_insert(0);
            *e = e.wrapping_add(1);
            *e
        } else {
            0
        }
    }

    fn schedule_delayed_tray_refresh(&self, vm: VmRecord, live_ip: String) {
        if !self.store.auto_refresh_guest_tray
            || vm.username.trim().is_empty()
            || vm.password.is_empty()
            || live_ip.trim().is_empty()
        {
            return;
        }
        let gen = self.bump_tray_refresh_gen(&vm.id);
        let gens = self.tray_refresh_gens.clone();
        let vm_id = vm.id.clone();
        let custom = self.store.custom_vmrun_path.clone();
        thread::spawn(move || {
            vmware_bridge::run_delayed_tray_refresh_schedule(&custom, &vm, &live_ip, || {
                gens.lock()
                    .ok()
                    .and_then(|m| m.get(&vm_id).copied())
                    .map(|cur| cur == gen)
                    .unwrap_or(false)
            });
        });
    }

    /// 精准断开宿主机连向指定虚拟机的 `mstsc.exe` 远程会话（不挂起、不关机）
    pub fn disconnect_rdp_for_vm(&mut self, vm: VmRecord, ctx: egui::Context) {
        if self.is_vm_busy(&vm.id) {
            return;
        }
        self.bump_tray_refresh_gen(&vm.id);
        self.jobs.inc_vm(&vm.id);
        let custom = self.store.custom_vmrun_path.clone();
        let peer_endpoints: Vec<(String, u16)> = self
            .store
            .vms
            .iter()
            .filter(|other| {
                other.id != vm.id
                    && self.vm_run_state(other).is_running()
                    && !other.last_ip.trim().is_empty()
            })
            .map(|other| (other.last_ip.clone(), other.rdp_port))
            .collect();
        self.spawn_worker(ctx, move |tx, _| {
            let count = vmware_bridge::disconnect_vm_rdp_sessions(
                &custom,
                &vm.vmx_path,
                &vm.last_ip,
                vm.rdp_port,
                &peer_endpoints,
            );
            let _ = tx.send(WorkerMsg::RdpDisconnected {
                vm_id: vm.id,
                vm_name: vm.name,
                count,
            });
        });
    }

    pub fn is_vmx_in_library(&self, vmx_path: &str) -> bool {
        self.known_vmx_keys.contains(&normalize_vmx_key(vmx_path))
    }

    pub fn unadded_windows_vm_count(&self) -> usize {
        self.scanned_cache
            .iter()
            .filter(|s| s.is_windows && !self.is_vmx_in_library(&s.vmx_path))
            .count()
    }

    pub fn total_published_apps_count(&self) -> usize {
        self.store.vms.iter().map(|v| v.published_apps.len()).sum()
    }

    pub fn select_vm(&mut self, vm_id: String) {
        self.release_candidate_textures();
        self.active_tab = ActiveTab::Vm(vm_id);
        self.persist_ui_prefs();
    }

    pub fn remove_vm_from_library(&mut self, vm_id: &str) {
        let removed = self.store.vms.iter().find(|v| v.id == vm_id).cloned();
        let name = removed.as_ref().map(|v| v.name.clone()).unwrap_or_default();
        let removed_vmx = removed.as_ref().map(|v| v.vmx_path.clone());

        // 凭据删除与沙箱目录清理由后台线程完成，不阻塞 UI 线程
        let id_owned = vm_id.to_string();
        thread::spawn(move || {
            if let Some(ref vm) = removed {
                let _ = rdp_engine::clear_vm_rdp_credentials(vm);
            }
            store::cleanup_vm_sandbox(&id_owned);
        });

        self.store.vms.retain(|v| v.id != vm_id);
        if let Some(ref vmx) = removed_vmx {
            self.vmx_display_name_cache.remove(vmx);
        }
        self.rebuild_known_vmx_keys();
        self.vm_ui.remove(vm_id);
        self.candidates_by_vm.remove(vm_id);
        self.health_by_vm.remove(vm_id);
        self.active_rdp_vm_ids.remove(vm_id);
        if let Ok(mut map) = self.tray_refresh_gens.lock() {
            map.remove(vm_id);
        }

        if let Some((ref sel_vm, _)) = self.global_selected_app {
            if sel_vm == vm_id {
                self.global_selected_app = None;
            }
        }
        self.global_selected_apps.retain(|(vid, _)| vid != vm_id);
        self.icons.release_vm_all(vm_id);
        if let Some(ref tray) = self.tray {
            tray.invalidate_icon_cache();
        }

        if self.active_tab == ActiveTab::Vm(vm_id.to_string()) {
            self.active_tab = ActiveTab::AllApps;
        }
        self.persist_ui_prefs();
        self.push_log(
            LogLevel::Success,
            format!("已从库中移除「{}」并清理本地缓存（未删除虚拟机磁盘文件）", name),
        );
    }

    pub fn add_vm_to_library(&mut self, mut rec: VmRecord) {
        let key = normalize_vmx_key(&rec.vmx_path);
        if let Some(ex) = self
            .store
            .vms
            .iter()
            .find(|v| normalize_vmx_key(&v.vmx_path) == key)
        {
            let id = ex.id.clone();
            self.select_vm(id);
            self.push_log(
                LogLevel::Info,
                format!("「{}」已在库中，已直接为你切换", rec.name),
            );
            return;
        }
        if rec.badge_color.trim().is_empty() {
            let existing: Vec<String> = self
                .store
                .vms
                .iter()
                .map(|v| v.badge_color.clone())
                .collect();
            rec.badge_color = crate::model::pick_distinct_vm_badge_color(&existing, &rec.id);
        }
        let id = rec.id.clone();
        let name = rec.name.clone();
        self.known_vmx_keys.insert(key);
        self.store.vms.push(rec);
        self.store.initial_discovery_done = true;
        self.select_vm(id);
        self.push_log(LogLevel::Success, format!("已添加虚拟机「{}」到库", name));
    }

    pub fn open_edit_vm_badge(&mut self, vm_id: &str) {
        if let Some(vm) = self.store.vms.iter().find(|v| v.id == vm_id) {
            let cur_color = if crate::model::parse_hex_rgb(&vm.badge_color).is_some() {
                vm.badge_color.clone()
            } else {
                let (r, g, b) = crate::model::effective_vm_badge_rgb(vm);
                format!("#{:02X}{:02X}{:02X}", r, g, b)
            };
            self.icons.clear_vm_badge_preview();
            self.edit_vm_badge_modal = Some(EditVmBadgeModal {
                vm_id: vm.id.clone(),
                vm_name: vm.name.clone(),
                badge_text: vm.badge_text.clone(),
                badge_color: cur_color.clone(),
                has_image: vm.badge_has_image,
                pending_image_rgba: None,
                pending_remove_image: false,
                decoding_image: false,
                orig_name: vm.name.clone(),
                orig_text: vm.badge_text.clone(),
                orig_color: cur_color,
                orig_has_image: vm.badge_has_image,
            });
        }
    }

    pub fn invalidate_vm_badge_tex(&mut self, vm_id: &str) {
        self.icons.invalidate_vm_badge(vm_id);
    }

    pub fn clear_vm_badge_preview_tex(&mut self) {
        self.icons.clear_vm_badge_preview();
    }

    pub fn icon_tex_vm_badge(
        &mut self,
        ctx: &egui::Context,
        vm_id: &str,
        has_image: bool,
    ) -> Option<egui::TextureId> {
        if !has_image {
            return None;
        }
        self.icons.get_or_load_vm_badge(ctx, vm_id)
    }

    pub fn icon_tex_vm_badge_preview(
        &mut self,
        ctx: &egui::Context,
        w: u32,
        h: u32,
        rgba: &[u8],
    ) -> egui::TextureId {
        self.icons.get_or_upload_vm_badge_preview(ctx, w, h, rgba)
    }

    /// 异步解码自定义虚拟机图标图片（彻底消除非 PNG 图片在 UI 线程调用 PowerShell GDI+ 的卡顿）
    pub fn decode_vm_badge_image_async(&mut self, vm_id: String, path: PathBuf, ctx: egui::Context) {
        self.spawn_worker(ctx, move |tx, _| {
            let res = store::decode_image_file_to_square_rgba(&path);
            let _ = tx.send(WorkerMsg::VmBadgeImageDecoded { vm_id, res });
        });
    }

    /// 异步落盘或移除自定义虚拟机图标 PNG
    pub fn save_vm_badge_image_async(
        &mut self,
        vm_id: String,
        rgba_opt: Option<(u32, u32, Vec<u8>)>,
        remove: bool,
        ctx: egui::Context,
    ) {
        self.spawn_worker(ctx, move |tx, _| {
            let res = if remove {
                store::remove_vm_badge_image(&vm_id);
                Ok(())
            } else if let Some((w, h, rgba)) = rgba_opt {
                store::save_vm_badge_rgba(&vm_id, w, h, &rgba)
            } else {
                Ok(())
            };
            let _ = tx.send(WorkerMsg::VmBadgeSaved { vm_id, res });
        });
    }

    /// 异步清理虚拟机残留 RDP 凭据（避免 UI 线程同步调用 Win32 CredDeleteW）
    pub fn clear_vm_rdp_credentials_async(&mut self, vm: VmRecord, ctx: egui::Context) {
        let vm_name = vm.name.clone();
        self.spawn_worker(ctx, move |tx, _| {
            let res = rdp_engine::clear_vm_rdp_credentials(&vm);
            let _ = tx.send(WorkerMsg::CredentialsCleared { vm_name, res });
        });
    }

    pub fn toggle_pin_app(&mut self, vm_id: &str, alias: &str) {
        let mut msg = None;
        if let Some(vm_mut) = self.store.vms.iter_mut().find(|v| v.id == vm_id) {
            if let Some(a) = vm_mut.published_apps.iter_mut().find(|x| x.alias == alias) {
                a.pinned = !a.pinned;
                msg = Some(if a.pinned {
                    format!("已收藏置顶「{}」", a.name)
                } else {
                    format!("已取消收藏「{}」", a.name)
                });
            }
        }
        self.save_store_checked();
        if let Some(m) = msg {
            self.push_log(LogLevel::Info, m);
        }
    }

    pub fn copy_rdp_for_app(&mut self, ctx: &egui::Context, vm: &VmRecord, pa: &PublishedApp) {
        let preset = rdp_engine::resolve_preset(&self.store, vm);
        let ip = if vm.last_ip.is_empty() {
            "127.0.0.1"
        } else {
            &vm.last_ip
        };
        let rdp_txt = rdp_engine::build_rdp_text(ip, vm, pa, &preset);
        ctx.copy_text(rdp_txt);
        self.push_log(
            LogLevel::Info,
            format!("已复制「{}」的完整 RDP 配置到剪贴板", pa.name),
        );
    }

    pub fn open_edit_app(&mut self, vm_id: &str, pa: &PublishedApp) {
        self.edit_app_modal = Some(EditAppModal {
            vm_id: vm_id.to_string(),
            alias: pa.alias.clone(),
            name: pa.name.clone(),
            path: pa.path.clone(),
            cmdline: pa.cmdline.clone(),
        });
    }

    /// 开启并初始化本机 RDP 免安全警告自动签名（生成自签证书并请求一次管理员授权信任）
    pub fn enable_rdp_signing(&mut self, ctx: egui::Context) {
        if self.jobs.is_global_busy() {
            return;
        }
        self.jobs.inc_global();
        self.push_log(
            LogLevel::Info,
            "正在初始化本机自签证书与系统发布者信任（请在 UAC 弹窗点击「是」）...",
        );
        self.spawn_worker(ctx, |tx, _| {
            let res = rdp_engine::setup_rdp_auto_signing();
            let _ = tx.send(WorkerMsg::RdpSignSetupDone(res));
        });
    }

    /// 仅关闭 RDP 自动签名（保留已注册的本机证书，方便随时重新秒开）
    pub fn disable_rdp_signing(&mut self) {
        self.store.rdp_sign_enabled = false;
        if self.save_store_checked() {
            self.push_log(
                LogLevel::Info,
                "已关闭 RemoteApp 自动签名（下次启动将恢复系统默认提示）",
            );
        }
    }

    /// 在已有本机证书的前提下直接重新开启自动签名（无需重复 UAC）
    pub fn resume_rdp_signing(&mut self) {
        if rdp_engine::is_valid_sha1_hex(&self.store.rdp_sign_sha1) {
            self.store.rdp_sign_enabled = true;
            if self.save_store_checked() {
                self.push_log(
                    LogLevel::Success,
                    tr(
                        "已重新开启 RemoteApp 自动签名（使用已安装的本机专属证书）",
                        "Re-enabled RemoteApp auto-signing using existing local certificate",
                    ),
                );
            }
        }
    }

    /// 彻底关闭并卸载清理本机自签证书与 TrustedCertThumbprints 注册表信任项
    pub fn uninstall_rdp_signing(&mut self, ctx: egui::Context) {
        if self.jobs.is_global_busy() {
            return;
        }
        self.jobs.inc_global();
        self.push_log(
            LogLevel::Info,
            "正在清理本机自签证书与系统信任指纹（请在 UAC 弹窗点击「是」）...",
        );
        let sha256 = self.store.rdp_sign_sha256.clone();
        let sha1 = self.store.rdp_sign_sha1.clone();
        self.spawn_worker(ctx, move |tx, _| {
            let res = rdp_engine::uninstall_rdp_auto_signing(&sha256, &sha1);
            let _ = tx.send(WorkerMsg::RdpSignUninstallDone(res));
        });
    }

    fn ensure_tray_active(&mut self, ctx: &egui::Context) {
        let snap = TraySnapshot::from_store(&self.store, &self.state_map);
        self.tray_dirty = false;
        if let Some(ref tray) = self.tray {
            tray.update_snapshot(snap);
            return;
        }
        let tray = TrayController::start(
            self.main_hwnd.unwrap_or(0),
            ctx.clone(),
            snap,
            self.main_window_visible.clone(),
            self.allow_real_exit.clone(),
            self.power_state_epoch.clone(),
        );
        self.idle_monitor
            .set_tray_snapshot(Some(tray.snapshot_handle()));
        self.tray = Some(tray);
    }

    fn compute_idle_snapshot_sig(&self) -> u64 {
        let mut h = DefaultHasher::new();
        self.store.custom_vmrun_path.hash(&mut h);
        self.store.vms.len().hash(&mut h);
        for vm in &self.store.vms {
            vm.id.hash(&mut h);
            vm.name.hash(&mut h);
            vm.vmx_path.hash(&mut h);
            vm.last_ip.hash(&mut h);
            vm.rdp_port.hash(&mut h);
            (self.vm_run_state(vm) as u8).hash(&mut h);
            self.is_vm_busy(&vm.id).hash(&mut h);
            vm.idle_auto_power.hash(&mut h);
            vm.effective_idle_timeout_mins().hash(&mut h);
            (vm.idle_power_action as u8).hash(&mut h);
        }
        h.finish()
    }

    fn sync_idle_monitor_snapshot(&mut self) {
        let sig = self.compute_idle_snapshot_sig();
        if self.last_idle_snapshot_sig == Some(sig) {
            return;
        }
        self.last_idle_snapshot_sig = Some(sig);

        let mut vms_out = Vec::with_capacity(self.store.vms.len());
        for vm in &self.store.vms {
            let vmx_display_name = if vm.idle_auto_power {
                self.vmx_display_name_cache
                    .entry(vm.vmx_path.clone())
                    .or_insert_with(|| vmware_bridge::read_vmx_display_name(&vm.vmx_path))
                    .clone()
            } else {
                None
            };
            vms_out.push(IdleVmConfig {
                vm_id: vm.id.clone(),
                vm_name: vm.name.clone(),
                vmx_path: vm.vmx_path.clone(),
                vmx_display_name,
                last_ip: vm.last_ip.clone(),
                rdp_port: vm.rdp_port,
                run_state: self.vm_run_state(vm),
                busy: self.is_vm_busy(&vm.id),
                enabled: vm.idle_auto_power,
                timeout_mins: vm.effective_idle_timeout_mins(),
                action: vm.idle_power_action,
            });
        }
        self.idle_monitor
            .update_snapshot(self.store.custom_vmrun_path.clone(), vms_out);
    }

    pub fn idle_countdown_for(&self, vm_id: &str) -> Option<IdleCountdownStatus> {
        self.idle_monitor.countdown_for(vm_id)
    }

    pub fn snooze_idle_for_vm(&mut self, vm_id: &str) {
        let Some(vm) = self.store.vms.iter().find(|v| v.id == vm_id) else {
            return;
        };
        let mins = vm.effective_idle_timeout_mins();
        let name = vm.name.clone();
        self.idle_monitor.snooze_vm(vm_id, mins);
        self.push_log(
            LogLevel::Info,
            if i18n::is_en() {
                format!("Snoozed idle auto-power for '{}' by {} min", name, mins)
            } else {
                format!("已将「{}」的空闲自动挂起/关机延后 {} 分钟", name, mins)
            },
        );
    }

    fn sync_tray_snapshot_if_needed(&mut self) {
        if !self.tray_dirty {
            return;
        }
        self.tray_dirty = false;
        let Some(ref tray) = self.tray else {
            return;
        };
        // 不再依赖主线程单侧签名缓存过滤，防止后台托盘/空闲监控线程修改快照后发生失步拦截
        tray.update_snapshot(TraySnapshot::from_store(&self.store, &self.state_map));
    }

    /// 立即生效并持久化「最小化到系统托盘与速启」设置
    pub fn set_minimize_to_tray(&mut self, ctx: &egui::Context, enabled: bool) {
        self.store.minimize_to_tray = enabled;
        if enabled {
            self.ensure_tray_active(ctx);
        } else {
            self.idle_monitor.set_tray_snapshot(None);
            if let Some(mut tray) = self.tray.take() {
                tray.shutdown();
            }
            self.hidden_in_tray = false;
            self.main_window_visible.store(true, Ordering::Release);
        }
        if self.save_store_checked() {
            self.push_log(
                LogLevel::Success,
                if enabled {
                    tr(
                        "已开启系统托盘：关闭窗口将收进托盘，右键可快速启动应用或控制虚拟机",
                        "System tray enabled: closing hides to tray; right-click tray to launch apps or manage VMs",
                    )
                } else {
                    tr(
                        "已关闭系统托盘驻留：关闭窗口将直接退出",
                        "System tray disabled: closing the window will quit",
                    )
                },
            );
        }
    }

    /// 立即生效并持久化「开机自动启动」设置（同步写入/清理 HKCU\...\Run 启动项）
    pub fn set_autostart_enabled(&mut self, enabled: bool) {
        match win_api::sync_windows_autostart(enabled) {
            Ok(()) => {
                self.store.autostart_enabled = enabled;
                if self.save_store_checked() {
                    self.push_log(
                        LogLevel::Success,
                        if enabled {
                            tr(
                                "已开启开机自动启动（已持久化写入当前用户启动项）",
                                "Windows startup enabled (written to current user Run registry key)",
                            )
                        } else {
                            tr(
                                "已关闭开机自动启动并清理系统启动项",
                                "Windows startup disabled and startup entry removed",
                            )
                        },
                    );
                }
            }
            Err(e) => {
                self.push_log(
                    LogLevel::Error,
                    if i18n::is_en() {
                        format!("Failed to update Windows startup setting: {}", e)
                    } else {
                        format!("设置开机自启失败：{}", e)
                    },
                );
            }
        }
    }

    /// 立即生效并持久化「开机自启时静默进入托盘」设置
    pub fn set_autostart_silent(&mut self, enabled: bool) {
        self.store.autostart_silent = enabled;
        if self.save_store_checked() {
            self.push_log(
                LogLevel::Info,
                if enabled {
                    tr(
                        "开机自启时将静默驻留系统托盘，不弹出主窗口",
                        "Will start silently in the system tray at login",
                    )
                } else {
                    tr(
                        "开机自启时将正常显示主窗口",
                        "Will show the main window normally at login",
                    )
                },
            );
        }
    }

    /// 立即生效并持久化「启动时自动检查更新」设置
    pub fn set_auto_check_updates(&mut self, enabled: bool) {
        self.store.auto_check_updates = enabled;
        if self.save_store_checked() {
            self.push_log(
                LogLevel::Info,
                if enabled {
                    tr(
                        "已开启启动时自动检查更新（每 24 小时最多检查一次，仅提示不自动下载）",
                        "Startup update checks enabled (at most once every 24h, notify only)",
                    )
                } else {
                    tr(
                        "已关闭启动时自动检查更新（仍可在关于页随时手动检查）",
                        "Startup update checks disabled (you can still check manually in About)",
                    )
                },
            );
        }
    }

    /// 立即生效并持久化「同步虚拟机托盘图标」设置（默认关闭；关闭时立即取消在途刷新）
    pub fn set_auto_refresh_guest_tray(&mut self, enabled: bool) {
        self.store.auto_refresh_guest_tray = enabled;
        if !enabled {
            if let Ok(mut map) = self.tray_refresh_gens.lock() {
                for v in map.values_mut() {
                    *v = v.wrapping_add(1);
                }
            }
        }
        if self.save_store_checked() {
            self.push_log(
                LogLevel::Info,
                if enabled {
                    tr(
                        "已开启同步虚拟机托盘图标（启动应用建连后 60 秒内自动刷新托盘区）",
                        "Sync guest tray icons enabled (auto-refreshes tray within 60s after connecting)",
                    )
                } else {
                    tr(
                        "已关闭同步虚拟机托盘图标",
                        "Sync guest tray icons disabled",
                    )
                },
            );
        }
    }

    /// 当前是否存在待用户处理的新版本提示（用于侧边栏「设置」红/蓝点提示）
    pub fn has_unskipped_update(&self) -> Option<&ReleaseUpdateInfo> {
        match &self.update_state {
            UpdateUiState::Available(info)
            | UpdateUiState::Downloading { info, .. }
            | UpdateUiState::Verifying { info } => Some(info),
            _ => None,
        }
    }

    /// 发起 GitHub Releases 版本检查（`manual=false` 为启动静默检查，失败或已忽略不打扰）
    pub fn check_for_updates(&mut self, ctx: egui::Context, manual: bool) {
        if matches!(
            self.update_state,
            UpdateUiState::Checking
                | UpdateUiState::Downloading { .. }
                | UpdateUiState::Verifying { .. }
        ) {
            return;
        }
        self.update_state = UpdateUiState::Checking;
        if manual {
            self.push_log(
                LogLevel::Info,
                tr(
                    "正在向 GitHub Releases 检查最新版本...",
                    "Checking GitHub Releases for updates...",
                ),
            );
        }
        self.spawn_worker(ctx, move |tx, _| {
            let res = updater::check_latest_release(env!("CARGO_PKG_VERSION"));
            let _ = tx.send(WorkerMsg::UpdateChecked { manual, res });
        });
    }

    /// 开始下载并校验可用新版本（完成后自动热替换固定启动副本并平滑重启）
    pub fn start_update_download(&mut self, ctx: egui::Context) {
        let info = match &self.update_state {
            UpdateUiState::Available(info) => info.clone(),
            _ => return,
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.update_cancel = cancel.clone();
        self.update_download_gen = self.update_download_gen.wrapping_add(1);
        let gen = self.update_download_gen;
        self.update_state = UpdateUiState::Downloading {
            info: info.clone(),
            downloaded: 0,
            total: info.exe_size,
        };
        self.push_log(
            LogLevel::Info,
            if i18n::is_en() {
                format!("Downloading update v{}...", info.version)
            } else {
                format!("正在下载更新 v{}...", info.version)
            },
        );

        let tx = self.tx.clone();
        let visible = self.main_window_visible.clone();
        let main_hwnd = self.main_hwnd;
        thread::spawn(move || {
            let staging_dir = store::update_staging_dir();
            let tx_prog = tx.clone();
            let ctx_prog = ctx.clone();
            let vis_prog = visible.clone();
            let tx_ver = tx.clone();
            let ctx_ver = ctx.clone();
            let vis_ver = visible.clone();

            let dl_res = updater::download_and_verify_update(
                &info,
                &staging_dir,
                &cancel,
                move |downloaded, total| {
                    let _ = tx_prog.send(WorkerMsg::UpdateDownloadProgress {
                        gen,
                        downloaded,
                        total,
                    });
                    win_api::request_repaint_if_visible(&ctx_prog, &vis_prog, main_hwnd);
                },
                move || {
                    let _ = tx_ver.send(WorkerMsg::UpdateDownloadVerifying { gen });
                    win_api::wake_ui_for_state_event(&ctx_ver, &vis_ver, main_hwnd);
                },
            );

            match dl_res {
                Ok(tmp_exe) => {
                    if cancel.load(Ordering::Acquire) {
                        let _ = std::fs::remove_file(&tmp_exe);
                        let _ = tx.send(WorkerMsg::UpdateDownloadFailed {
                            gen,
                            info,
                            cancelled: true,
                            err: String::new(),
                        });
                    } else {
                        match store::install_downloaded_update_exe(&tmp_exe, &info.version) {
                            Ok(relaunch_exe) => {
                                let _ = tx.send(WorkerMsg::UpdateInstalled {
                                    gen,
                                    version: info.version.clone(),
                                    relaunch_exe,
                                });
                            }
                            Err(err) => {
                                let _ = tx.send(WorkerMsg::UpdateDownloadFailed {
                                    gen,
                                    info,
                                    cancelled: false,
                                    err,
                                });
                            }
                        }
                    }
                }
                Err(err) => {
                    let cancelled = cancel.load(Ordering::Acquire);
                    let _ = tx.send(WorkerMsg::UpdateDownloadFailed {
                        gen,
                        info,
                        cancelled,
                        err,
                    });
                }
            }
            win_api::wake_ui_for_state_event(&ctx, &visible, main_hwnd);
        });
    }

    /// 取消正在进行的更新下载，立即恢复为可用更新态
    pub fn cancel_update_download(&mut self) {
        self.update_cancel.store(true, Ordering::Release);
        if let UpdateUiState::Downloading { info, .. } = &self.update_state {
            let info = info.clone();
            self.update_download_gen = self.update_download_gen.wrapping_add(1);
            self.update_state = UpdateUiState::Available(info);
            self.push_log(
                LogLevel::Info,
                tr("已取消下载更新", "Update download cancelled"),
            );
        }
    }

    /// 忽略当前提示的新版本（启动自动检查不再提示该版本，手动检查仍可查看）
    pub fn skip_available_update(&mut self) {
        if let UpdateUiState::Available(info) = &self.update_state {
            let ver = info.version.clone();
            self.store.skipped_update_version = ver.clone();
            self.update_state = UpdateUiState::Idle;
            if self.save_store_checked() {
                self.push_log(
                    LogLevel::Info,
                    if i18n::is_en() {
                        format!(
                            "Skipped v{} (manual update checks will still show it)",
                            ver
                        )
                    } else {
                        format!("已忽略版本 v{}（手动检查更新时仍可随时安装）", ver)
                    },
                );
            }
        }
    }

    /// 将主窗口优雅收进系统托盘并回收闲置内存（同步通知 Win32 与 winit 隐藏状态，避免状态脱节）
    fn hide_to_tray(&mut self, ctx: &egui::Context) {
        self.ensure_tray_active(ctx);
        self.sync_tray_snapshot_if_needed();
        self.hidden_in_tray = true;
        self.main_window_visible.store(false, Ordering::Release);
        self.background_trim_done = true;
        self.startup_trim_done = true;
        self.release_candidate_textures();
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        if let Some(hwnd) = self.main_hwnd {
            win_api::hide_window_hwnd(hwnd);
        }
        self.window_cloak.reveal_now();
        if let Some(ref tray) = self.tray {
            tray.notify_hidden_settle();
        }
        trim_process_working_set();
    }

    fn apply_boot_ip_ready(&mut self, vm_id: &str, ip: Option<String>) {
        let Some(new_ip) = ip else {
            return;
        };
        if let Some(vm) = self.store.vms.iter_mut().find(|v| v.id == vm_id) {
            let vm_name = vm.name.clone();
            vm.last_ip = new_ip.clone();
            let _ = store::save_store(&self.store);
            self.tray_dirty = true;
            self.push_log(
                LogLevel::Success,
                if i18n::is_en() {
                    format!("'{}' network ready, guest IP: {}", vm_name, new_ip)
                } else {
                    format!("「{}」网络已就绪，获取到最新 IP：{}", vm_name, new_ip)
                },
            );
        }
    }

    fn poll_tray_events(&mut self, ctx: &egui::Context) -> bool {
        let mut events = Vec::new();
        if let Some(ref tray) = self.tray {
            while let Some(ev) = tray.try_recv() {
                events.push(ev);
            }
        }
        let mut exit_now = false;
        for ev in events {
            match ev {
                TrayEvent::ShowMain => {
                    self.hidden_in_tray = false;
                    self.main_window_visible.store(true, Ordering::Release);
                    self.pending_initial_hide_frames = 0;
                    self.window_cloak.reveal_and_show();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    if self.last_scan_instant.elapsed() > Duration::from_secs(10) {
                        self.scan_local_vms(ctx.clone(), true);
                    }
                    if updater::should_auto_check_now(
                        self.store.auto_check_updates,
                        false,
                        self.store.last_update_check_ts,
                        now_unix_secs(),
                    ) {
                        self.check_for_updates(ctx.clone(), false);
                    }
                }
                TrayEvent::PowerDone {
                    vmx_path,
                    action,
                    res,
                } => match res {
                    Ok(msg) => {
                        self.power_state_epoch.fetch_add(1, Ordering::SeqCst);
                        let key = normalize_vmx_key(&vmx_path);
                        let next_st = action.next_run_state();
                        self.state_map.insert(key.clone(), next_st);
                        let matched_vm_id = self
                            .store
                            .vms
                            .iter()
                            .find(|v| normalize_vmx_key(&v.vmx_path) == key)
                            .map(|v| v.id.clone());
                        if let Some(ref vid) = matched_vm_id {
                            if action.should_disconnect_rdp_first() {
                                self.bump_tray_refresh_gen(vid);
                                self.active_rdp_vm_ids.remove(vid);
                            }
                            if next_st == VmRunState::Running {
                                self.idle_monitor.snooze_vm(vid, 1);
                            }
                        }
                        self.tray_dirty = true;
                        self.push_log(
                            LogLevel::Success,
                            if i18n::is_en() {
                                format!("Tray: {}", msg)
                            } else {
                                format!("托盘操作：{}", msg)
                            },
                        );
                    }
                    Err(e) => {
                        self.push_log(
                            LogLevel::Error,
                            if i18n::is_en() {
                                format!("Tray power action failed: {}", e)
                            } else {
                                format!("托盘电源操作失败：{}", e)
                            },
                        );
                    }
                },
                TrayEvent::BootIpReady { vm_id, ip } => self.apply_boot_ip_ready(&vm_id, ip),
                TrayEvent::RdpDisconnected {
                    vm_id,
                    vm_name,
                    count,
                } => {
                    self.bump_tray_refresh_gen(&vm_id);
                    self.active_rdp_vm_ids.remove(&vm_id);
                    if count > 0 {
                        self.push_log(
                            LogLevel::Info,
                            if i18n::is_en() {
                                format!("Tray: disconnected remote session of '{}'", vm_name)
                            } else {
                                format!("托盘操作：已断开「{}」的远程连接", vm_name)
                            },
                        );
                    }
                }
                TrayEvent::BatchPowerDone(res) => match res {
                    Ok(msg) => self.push_log(LogLevel::Success, msg),
                    Err(e) => self.push_log(LogLevel::Warn, e),
                },
                TrayEvent::StatesRefreshed {
                    states,
                    scan_start_epoch,
                } => {
                    if self.power_state_epoch.load(Ordering::SeqCst) == scan_start_epoch {
                        for (k, st) in states {
                            self.state_map.insert(k, st);
                        }
                    }
                }
                TrayEvent::RequestExit => {
                    self.allow_real_exit.store(true, Ordering::SeqCst);
                    self.idle_monitor.request_stop();
                    self.idle_monitor.set_tray_snapshot(None);
                    if let Some(mut tray) = self.tray.take() {
                        tray.shutdown();
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    ctx.request_repaint();
                    exit_now = true;
                }
            }
        }
        exit_now
    }

    pub fn scan_local_vms(&mut self, ctx: egui::Context, silent: bool) {
        if self.jobs.is_global_busy() {
            return;
        }
        self.jobs.inc_global();
        self.last_scan_instant = Instant::now();
        if !silent {
            self.push_log(
                LogLevel::Info,
                tr(
                    "正在扫描本机 VMware 虚拟机与实时运行状态...",
                    "Scanning local VMware virtual machines and live states...",
                ),
            );
        }
        let custom = self.store.custom_vmrun_path.clone();
        let known_paths: Vec<String> = self.store.vms.iter().map(|v| v.vmx_path.clone()).collect();
        let tray_snap = self.tray.as_ref().map(|t| t.snapshot_handle());
        let epoch_arc = self.power_state_epoch.clone();
        let scan_start_epoch = epoch_arc.load(Ordering::SeqCst);
        self.spawn_worker(ctx, move |tx, _| {
            let (scanned, known_states) =
                vmware_bridge::discover_and_refresh_vms(&custom, &known_paths);
            // 仅当扫描期间未发生更权威的电源状态变更时才回写托盘快照，彻底杜绝旧扫描覆盖新状态
            if epoch_arc.load(Ordering::SeqCst) == scan_start_epoch {
                if let Some(snap) = tray_snap {
                    if let Ok(mut g) = snap.lock() {
                        Arc::make_mut(&mut *g).update_vm_states_from_known(&known_states);
                    }
                }
            }
            let _ = tx.send(WorkerMsg::VmsScanned {
                scanned,
                known_states,
                silent,
                scan_start_epoch,
            });
        });
    }

    pub fn trigger_power_for_vm(
        &mut self,
        vm: VmRecord,
        action: VmPowerAction,
        ctx: egui::Context,
    ) {
        if self.is_vm_busy(&vm.id) {
            self.push_log(
                LogLevel::Warn,
                if i18n::is_en() {
                    format!("'{}' already has a background task running; please wait", vm.name)
                } else {
                    format!("「{}」当前已有后台任务正在执行，请稍候", vm.name)
                },
            );
            return;
        }
        if action.should_disconnect_rdp_first() {
            self.bump_tray_refresh_gen(&vm.id);
            self.active_rdp_vm_ids.remove(&vm.id);
        }
        let was_suspended = self.vm_run_state(&vm) == VmRunState::Suspended;
        let desc = match action {
            VmPowerAction::StartHeadless if was_suspended => tr("静默唤醒", "headless resume"),
            VmPowerAction::StartHeadless => tr("静默开机", "headless start"),
            VmPowerAction::StartGui if was_suspended => tr("窗口唤醒", "windowed resume"),
            VmPowerAction::StartGui => tr("窗口开机", "windowed start"),
            VmPowerAction::Suspend => tr("挂起", "suspend"),
            VmPowerAction::ShutdownSoft => tr("安全关机", "graceful shutdown"),
            VmPowerAction::PowerOffHard => tr("强制断电", "force power off"),
            VmPowerAction::Restart => tr("重启", "restart"),
        };
        if matches!(
            action,
            VmPowerAction::StartHeadless | VmPowerAction::StartGui | VmPowerAction::Restart
        ) {
            self.idle_monitor.snooze_vm(&vm.id, 1);
        }
        self.jobs.inc_vm(&vm.id);
        self.push_log(
            LogLevel::Info,
            if i18n::is_en() {
                format!("Running {} on '{}'...", desc, vm.name)
            } else {
                format!("正在对「{}」执行{}...", vm.name, desc)
            },
        );
        let custom = self.store.custom_vmrun_path.clone();
        let vm_id = vm.id.clone();
        let vmx = vm.vmx_path.clone();
        let last_ip = vm.last_ip.clone();
        let rdp_port = vm.rdp_port;
        let peer_running_eps: Vec<(String, u16)> = self
            .store
            .vms
            .iter()
            .filter(|other| {
                other.id != vm_id
                    && self.vm_run_state(other).is_running()
                    && !other.last_ip.trim().is_empty()
            })
            .map(|other| (other.last_ip.clone(), other.rdp_port))
            .collect();
        let epoch_arc = self.power_state_epoch.clone();
        epoch_arc.fetch_add(1, Ordering::SeqCst);
        self.spawn_worker(ctx, move |tx, _| {
            vmware_bridge::disconnect_rdp_before_power(
                &custom,
                &vmx,
                &last_ip,
                rdp_port,
                &peer_running_eps,
                action,
            );
            let res = vmware_bridge::vm_power_control(&custom, &vmx, action);
            epoch_arc.fetch_add(1, Ordering::SeqCst);
            let _ = tx.send(WorkerMsg::PowerDone {
                vm_id,
                vmx_path: vmx,
                action,
                res,
            });
        });
    }

    fn require_password_or_redirect(&mut self, vm: &VmRecord, action_desc: &str) -> bool {
        let missing_user = vm.username.trim().is_empty();
        let missing_pass = vm.password.is_empty();
        if missing_user || missing_pass {
            self.active_tab = ActiveTab::Vm(vm.id.clone());
            self.set_subview(&vm.id, VmSubView::Settings);
            self.push_log(
                LogLevel::Warn,
                if i18n::is_en() {
                    if missing_user && missing_pass {
                        format!(
                            "Enter the administrator username and password for '{}' before {}",
                            vm.name, action_desc
                        )
                    } else if missing_user {
                        format!(
                            "Enter the administrator username for '{}' before {}",
                            vm.name, action_desc
                        )
                    } else {
                        format!(
                            "Enter the administrator password for '{}' before {}",
                            vm.name, action_desc
                        )
                    }
                } else if missing_user && missing_pass {
                    format!(
                        "请先填写「{}」的管理员用户名和密码后再{}",
                        vm.name, action_desc
                    )
                } else if missing_user {
                    format!(
                        "请先填写「{}」的管理员用户名后再{}",
                        vm.name, action_desc
                    )
                } else {
                    format!("请先填写「{}」的管理员密码后再{}", vm.name, action_desc)
                },
            );
            return false;
        }
        true
    }

    fn sync_published_for_vm(&mut self, vm: VmRecord, ctx: egui::Context) {
        if self.is_vm_busy(&vm.id)
            || !self.require_password_or_redirect(&vm, tr("同步应用", "syncing apps"))
        {
            return;
        }
        self.jobs.inc_vm(&vm.id);
        self.push_log(
            LogLevel::Info,
            if i18n::is_en() {
                format!("Syncing added apps and icons from '{}'...", vm.name)
            } else {
                format!("正在同步「{}」已添加应用与图标...", vm.name)
            },
        );
        let custom = self.store.custom_vmrun_path.clone();
        self.spawn_worker(ctx, move |tx, _| {
            let mut updated_icon_aliases = Vec::new();
            let res = vmware_bridge::guest_fetch_published_apps(&custom, &vm).map(|mut apps| {
                // 纵深防御：再次过滤任何非法别名，防止被控客户机通过注册表键名路径穿越写宿主机文件
                apps.retain(|a| crate::model::is_safe_alias(&a.alias));
                // 图标落盘下沉至后台线程，避免主线程同步写大量 PNG/ICO
                for a in &mut apps {
                    if a.icon_png_b64.is_some() {
                        let _ = store::save_icon_assets(&vm.id, &a.alias, &a.icon_png_b64);
                        updated_icon_aliases.push(a.alias.clone());
                        a.icon_png_b64 = None;
                    }
                }
                apps
            });
            let _ = tx.send(WorkerMsg::PublishedSynced {
                vm_id: vm.id,
                updated_icon_aliases,
                res,
            });
        });
    }

    pub fn sync_published(&mut self, ctx: egui::Context) {
        if let Some(vm) = self.active_vm().cloned() {
            self.sync_published_for_vm(vm, ctx);
        }
    }

    fn scan_candidates_for_vm(&mut self, vm: VmRecord, ctx: egui::Context) {
        if self.is_vm_busy(&vm.id)
            || !self.require_password_or_redirect(&vm, tr("扫描虚拟机软件", "scanning guest software"))
        {
            return;
        }
        self.jobs.inc_vm(&vm.id);
        self.set_subview(&vm.id, VmSubView::Discover);
        self.push_log(
            LogLevel::Info,
            if i18n::is_en() {
                format!("Scanning Desktop and Start Menu apps in '{}'...", vm.name)
            } else {
                format!("正在扫描「{}」桌面与开始菜单软件...", vm.name)
            },
        );
        let custom = self.store.custom_vmrun_path.clone();
        self.spawn_worker(ctx, move |tx, _| {
            let res = vmware_bridge::guest_scan_candidates(&custom, &vm);
            let _ = tx.send(WorkerMsg::CandidatesScanned { vm_id: vm.id, res });
        });
    }

    pub fn scan_candidates(&mut self, ctx: egui::Context) {
        if let Some(vm) = self.active_vm().cloned() {
            self.scan_candidates_for_vm(vm, ctx);
        }
    }

    pub fn run_health_for_vm(&mut self, vm: VmRecord, auto_fix: bool, ctx: egui::Context) {
        if self.is_vm_busy(&vm.id)
            || !self.require_password_or_redirect(&vm, tr("执行环境检测", "running health checks"))
        {
            return;
        }
        self.jobs.inc_vm(&vm.id);
        self.set_subview(&vm.id, VmSubView::Health);
        self.push_log(
            LogLevel::Info,
            if auto_fix {
                if i18n::is_en() {
                    format!("Auto-fixing RDP, port, service, and firewall on '{}'...", vm.name)
                } else {
                    format!("正在一键修复「{}」的 RDP、监听端口、服务与防火墙...", vm.name)
                }
            } else if i18n::is_en() {
                format!("Running 7-point RemoteApp health check on '{}'...", vm.name)
            } else {
                format!("正在对「{}」执行 7 项 RemoteApp 环境深度检测...", vm.name)
            },
        );
        let custom = self.store.custom_vmrun_path.clone();
        self.spawn_worker(ctx, move |tx, _| {
            let res = if auto_fix {
                vmware_bridge::guest_auto_fix(&custom, &vm)
            } else {
                vmware_bridge::guest_health_check(&custom, &vm)
            };
            let _ = tx.send(WorkerMsg::HealthResult { vm_id: vm.id, res });
        });
    }

    pub fn run_health(&mut self, auto_fix: bool, ctx: egui::Context) {
        if let Some(vm) = self.active_vm().cloned() {
            self.run_health_for_vm(vm, auto_fix, ctx);
        }
    }

    pub fn publish_apps_batch(&mut self, vm: VmRecord, apps: Vec<PublishedApp>, ctx: egui::Context) {
        self.publish_apps_batch_with_opts(vm, apps, HashSet::new(), ctx);
    }

    pub fn publish_apps_batch_with_opts(
        &mut self,
        vm: VmRecord,
        mut apps: Vec<PublishedApp>,
        skip_icon_aliases: HashSet<String>,
        ctx: egui::Context,
    ) {
        if apps.is_empty()
            || self.is_vm_busy(&vm.id)
            || !self.require_password_or_redirect(&vm, tr("添加应用", "add apps"))
        {
            return;
        }
        self.jobs.inc_vm(&vm.id);
        self.push_log(
            LogLevel::Info,
            if i18n::is_en() {
                format!("Adding {} app(s) to '{}'...", apps.len(), vm.name)
            } else {
                format!("正在向「{}」添加 {} 个应用...", vm.name, apps.len())
            },
        );
        let custom = self.store.custom_vmrun_path.clone();
        self.spawn_worker(ctx, move |tx, _| {
            let res =
                vmware_bridge::guest_publish_apps_batch(&custom, &vm, &apps, &skip_icon_aliases);
            if let Ok(ref outcome) = res {
                // 图标落盘下沉至后台线程
                for app in &mut apps {
                    if app.icon_png_b64.is_none() {
                        if let Some(b64) = outcome.extracted_icons.get(&app.alias) {
                            app.icon_png_b64 = Some(b64.clone());
                        }
                    }
                    if app.icon_png_b64.is_some() {
                        let _ = store::save_icon_assets(&vm.id, &app.alias, &app.icon_png_b64);
                        app.icon_png_b64 = None;
                    }
                }
            }
            let _ = tx.send(WorkerMsg::AppsBatchPublished {
                vm_id: vm.id,
                apps,
                res,
            });
        });
    }

    pub fn delete_published_batch(
        &mut self,
        vm_id: String,
        aliases: Vec<String>,
        ctx: egui::Context,
    ) {
        let Some(vm) = self.store.vms.iter().find(|v| v.id == vm_id).cloned() else {
            return;
        };
        if aliases.is_empty()
            || self.is_vm_busy(&vm.id)
            || !self.require_password_or_redirect(&vm, tr("移除应用", "removing apps"))
        {
            return;
        }
        self.jobs.inc_vm(&vm.id);
        self.push_log(
            LogLevel::Info,
            if i18n::is_en() {
                format!("Removing {} app(s) from '{}'...", aliases.len(), vm.name)
            } else {
                format!("正在从「{}」移除 {} 个应用...", vm.name, aliases.len())
            },
        );
        let custom = self.store.custom_vmrun_path.clone();
        self.spawn_worker(ctx, move |tx, _| {
            let res = vmware_bridge::guest_delete_apps_batch(&custom, &vm, &aliases);
            if res.is_ok() {
                for a in &aliases {
                    store::cleanup_app_files(&vm.id, a);
                }
            }
            let _ = tx.send(WorkerMsg::AppsDeleted {
                vm_id: vm.id,
                aliases,
                res,
            });
        });
    }

    fn launch_with_wake(&mut self, vm: VmRecord, kind: LaunchKind, ctx: egui::Context) {
        if self.is_vm_busy(&vm.id) {
            let msg = match kind {
                LaunchKind::RemoteApp(_) => {
                    if i18n::is_en() {
                        format!("'{}' is busy with another task; please wait", vm.name)
                    } else {
                        format!("「{}」正在执行其他任务，请稍后再启动应用", vm.name)
                    }
                }
                LaunchKind::FullDesktop => {
                    if i18n::is_en() {
                        format!("'{}' is busy with another task; please wait", vm.name)
                    } else {
                        format!("「{}」正在执行其他任务，请稍候", vm.name)
                    }
                }
            };
            self.push_log(LogLevel::Warn, msg);
            return;
        }
        let store_snap = build_lightweight_launch_store(&self.store, &vm);
        self.idle_monitor.snooze_vm(&vm.id, 1);
        self.jobs.inc_vm(&vm.id);
        let start_msg = match &kind {
            LaunchKind::RemoteApp(app) => {
                if i18n::is_en() {
                    format!("Launching '{}' ({})...", app.name, vm.name)
                } else {
                    format!("正在启动「{}」({})...", app.name, vm.name)
                }
            }
            LaunchKind::FullDesktop => {
                if i18n::is_en() {
                    format!("Connecting full desktop of '{}'...", vm.name)
                } else {
                    format!("正在连接「{}」完整远程桌面...", vm.name)
                }
            }
        };
        self.push_log(LogLevel::Info, start_msg);

        let vis_progress = self.main_window_visible.clone();
        let hwnd_progress = self.main_hwnd;
        self.spawn_worker(ctx, move |tx, ctx_ref| {
            let tx_p = tx.clone();
            let ctx_p = ctx_ref.clone();
            let wake_res = vmware_bridge::ensure_vm_awake_and_get_ip(
                &store_snap.custom_vmrun_path,
                &vm,
                None,
                move |prog| {
                    let _ = tx_p.send(WorkerMsg::Progress(prog.message));
                    win_api::request_repaint_if_visible(&ctx_p, &vis_progress, hwnd_progress);
                },
            );
            let done_msg = match wake_res {
                Ok(ip) => match kind {
                    LaunchKind::RemoteApp(app) => {
                        let alias = app.alias.clone();
                        let (res, sign_warning) = match rdp_engine::launch_app(&store_snap, &vm, &ip, &app) {
                            Ok(outcome) => (
                                Ok(if i18n::is_en() {
                                    format!(
                                        "Launched '{}' ({} · {}:{})",
                                        app.name, vm.name, ip, vm.rdp_port
                                    )
                                } else {
                                    format!(
                                        "已无缝启动「{}」({} · {}:{})",
                                        app.name, vm.name, ip, vm.rdp_port
                                    )
                                }),
                                outcome.sign_warning,
                            ),
                            Err(e) => (Err(e), None),
                        };
                        WorkerMsg::LaunchDone {
                            vm_id: vm.id,
                            app_alias: Some(alias),
                            new_ip: Some(ip),
                            sign_warning,
                            res,
                        }
                    }
                    LaunchKind::FullDesktop => {
                        let (res, sign_warning) =
                            match rdp_engine::launch_full_desktop(&store_snap, &vm, &ip) {
                                Ok(outcome) => (
                                    Ok(if i18n::is_en() {
                                        format!(
                                            "Opened full desktop of '{}' ({}:{})",
                                            vm.name, ip, vm.rdp_port
                                        )
                                    } else {
                                        format!("已打开「{}」完整桌面 ({}:{})", vm.name, ip, vm.rdp_port)
                                    }),
                                    outcome.sign_warning,
                                ),
                                Err(e) => (Err(e), None),
                            };
                        WorkerMsg::LaunchDone {
                            vm_id: vm.id,
                            app_alias: None,
                            new_ip: Some(ip),
                            sign_warning,
                            res,
                        }
                    }
                },
                Err(e) => WorkerMsg::LaunchDone {
                    vm_id: vm.id,
                    app_alias: None,
                    new_ip: None,
                    sign_warning: None,
                    res: Err(e),
                },
            };
            let _ = tx.send(done_msg);
        });
    }

    pub fn launch_app_for_vm(&mut self, vm: VmRecord, app: PublishedApp, ctx: egui::Context) {
        self.launch_with_wake(vm, LaunchKind::RemoteApp(app), ctx);
    }

    pub fn launch_full_desktop_for_vm(&mut self, vm: VmRecord, ctx: egui::Context) {
        self.launch_with_wake(vm, LaunchKind::FullDesktop, ctx);
    }

    /// 直接通过本机 VMware Workstation / Player 图形窗口打开虚拟机完整控制台
    pub fn open_vm_in_vmware_window(&mut self, vm: VmRecord, ctx: egui::Context) {
        let was_running = self.vm_run_state(&vm).is_running();
        self.idle_monitor.snooze_vm(&vm.id, 1);
        let custom = self.store.custom_vmrun_path.clone();
        let vm_id = vm.id.clone();
        let vmx_path = vm.vmx_path.clone();
        let vm_name = vm.name.clone();
        self.push_log(
            LogLevel::Info,
            if i18n::is_en() {
                format!("Opening '{}' in VMware Console...", vm_name)
            } else {
                format!("正在使用 VMware 控制台打开「{}」...", vm_name)
            },
        );
        self.spawn_worker(ctx, move |tx, _| {
            let res = vmware_bridge::open_vm_in_vmware_gui(&custom, &vmx_path, was_running);
            let _ = tx.send(WorkerMsg::VmwareGuiOpened {
                vm_id,
                vmx_path,
                was_running,
                res,
            });
        });
    }

    /// 后台创建单个或批量动态唤醒桌面快捷方式（指向 --launch，无需虚拟机先开机）
    pub fn spawn_create_shortcuts(
        &mut self,
        vm: VmRecord,
        apps: Vec<PublishedApp>,
        ctx: egui::Context,
    ) {
        if apps.is_empty() || self.is_vm_busy(&vm.id) {
            return;
        }
        self.jobs.inc_vm(&vm.id);
        self.push_log(
            LogLevel::Info,
            if i18n::is_en() {
                format!(
                    "Creating {} auto-wake desktop shortcut(s) for '{}'...",
                    apps.len(),
                    vm.name
                )
            } else {
                format!("正在为「{}」创建 {} 个动态唤醒桌面快捷方式...", vm.name, apps.len())
            },
        );
        let vm_id = vm.id.clone();
        self.spawn_worker(ctx, move |tx, _| {
            let res = rdp_engine::create_desktop_shortcuts(&vm, &apps).map(|paths| {
                if paths.len() == 1 {
                    if i18n::is_en() {
                        format!("Created desktop shortcut: {}", paths[0].display())
                    } else {
                        format!("已生成动态唤醒桌面快捷方式：{}", paths[0].display())
                    }
                } else if i18n::is_en() {
                    format!(
                        "Created {} auto-wake desktop shortcuts on your desktop",
                        paths.len()
                    )
                } else {
                    format!(
                        "已在桌面批量生成 {} 个动态唤醒快捷方式（支持自动唤醒与动态 IP）",
                        paths.len()
                    )
                }
            });
            let _ = tx.send(WorkerMsg::ShortcutDone { vm_id, res });
        });
    }

    fn handle_vms_scanned(
        &mut self,
        scanned: Vec<ScannedVm>,
        known_states: HashMap<String, (VmRunState, Option<String>)>,
        silent: bool,
        scan_start_epoch: u64,
    ) {
        self.jobs.dec_global();
        let state_is_fresh = self.power_state_epoch.load(Ordering::SeqCst) == scan_start_epoch;
        if state_is_fresh {
            self.state_map.clear();
            for (k, (st, _)) in &known_states {
                self.state_map.insert(k.clone(), *st);
            }
            for s in &scanned {
                self.state_map
                    .insert(normalize_vmx_key(&s.vmx_path), s.run_state);
            }
        }

        let total = scanned.len();
        let running_cnt = scanned
            .iter()
            .filter(|x| x.run_state == VmRunState::Running)
            .count();

        let store_dirty = merge_scanned_vms_into_store(&mut self.store, &scanned, &known_states);
        self.rebuild_known_vmx_keys();
        self.scanned_cache = scanned;
        self.tray_dirty = true;

        if store_dirty {
            let _ = store::save_store(&self.store);
        }
        if !silent {
            if let Some(warn) = self.cached_vmrun_warning.clone() {
                self.push_log(LogLevel::Warn, warn);
            } else {
                self.push_log(
                    LogLevel::Success,
                    if i18n::is_en() {
                        format!(
                            "Ready · Detected {} local VM(s) ({} running), {} managed",
                            total,
                            running_cnt,
                            self.store.vms.len()
                        )
                    } else {
                        format!(
                            "就绪 · 本机扫描到 {} 台虚拟机（{} 台运行中），库中已管理 {} 台",
                            total,
                            running_cnt,
                            self.store.vms.len()
                        )
                    },
                );
            }
        }
    }

    fn handle_power_done(
        &mut self,
        ctx: &egui::Context,
        vm_id: String,
        vmx_path: String,
        action: VmPowerAction,
        res: Result<String, String>,
    ) {
        self.jobs.dec_vm(&vm_id);
        match res {
            Ok(msg) => {
                self.power_state_epoch.fetch_add(1, Ordering::SeqCst);
                let key = normalize_vmx_key(&vmx_path);
                let next_st = action.next_run_state();
                self.state_map.insert(key, next_st);
                self.tray_dirty = true;
                if next_st == VmRunState::Running {
                    let custom = self.store.custom_vmrun_path.clone();
                    let gen = self.jobs.next_boot_ip_gen(&vm_id);
                    let id_c = vm_id.clone();
                    let vmx_c = vmx_path.clone();
                    self.spawn_worker(ctx.clone(), move |tx, _| {
                        let ip = vmware_bridge::wait_for_guest_ip_after_boot(&custom, &vmx_c);
                        let _ = tx.send(WorkerMsg::BootIpReady {
                            vm_id: id_c,
                            gen,
                            ip,
                        });
                    });
                }
                self.push_log(LogLevel::Success, msg);
            }
            Err(e) => self.push_log(
                LogLevel::Error,
                if i18n::is_en() {
                    format!("Power action failed: {}", e)
                } else {
                    format!("电源操作失败：{}", e)
                },
            ),
        }
    }

    fn handle_published_synced(
        &mut self,
        vm_id: String,
        updated_icon_aliases: Vec<String>,
        res: Result<Vec<PublishedApp>, String>,
    ) {
        self.jobs.dec_vm(&vm_id);
        match res {
            Ok(mut apps) => {
                let cnt = apps.len();
                for alias in &updated_icon_aliases {
                    self.icons.invalidate_pub(&vm_id, alias);
                }
                if !updated_icon_aliases.is_empty() {
                    if let Some(ref tray) = self.tray {
                        tray.invalidate_icon_cache();
                    }
                }
                if let Some(vm) = self.store.vms.iter_mut().find(|v| v.id == vm_id) {
                    merge_synced_published_apps(&vm.published_apps, &mut apps);
                    vm.published_apps = apps;
                }
                self.save_store_checked();
                self.push_log(
                    LogLevel::Success,
                    if i18n::is_en() {
                        format!("Sync complete: {} RemoteApp(s) found", cnt)
                    } else {
                        format!("同步完成：共获取 {} 个 RemoteApp", cnt)
                    },
                );
            }
            Err(e) => self.push_log(
                LogLevel::Error,
                if i18n::is_en() {
                    format!("Sync failed: {}", e)
                } else {
                    format!("同步失败：{}", e)
                },
            ),
        }
    }

    fn handle_candidates_scanned(
        &mut self,
        vm_id: String,
        res: Result<CandidateScanResult, String>,
    ) {
        self.jobs.dec_vm(&vm_id);
        match res {
            Ok(scan_res) => {
                let cnt = scan_res.items.len();
                let trunc = scan_res.truncated;
                self.icons.release_vm_candidates(&vm_id);
                self.candidates_by_vm.insert(vm_id.clone(), scan_res);
                self.scan_epoch = self.scan_epoch.wrapping_add(1);
                self.vm_ui_mut(&vm_id).selected_candidates.clear();
                if trunc {
                    self.push_log(
                        LogLevel::Warn,
                        if i18n::is_en() {
                            format!(
                                "Scan complete: {} apps found (capped; filter or enter EXE path manually)",
                                cnt
                            )
                        } else {
                            format!(
                                "扫描完成：找到 {} 个软件（已达上限截断，可通过搜索筛选或手动输入 EXE 路径添加）",
                                cnt
                            )
                        },
                    );
                } else {
                    self.push_log(
                        LogLevel::Success,
                        if i18n::is_en() {
                            format!("Scan complete: {} discoverable app(s) found", cnt)
                        } else {
                            format!("扫描完成：共找到 {} 个可添加软件", cnt)
                        },
                    );
                }
            }
            Err(e) => self.push_log(
                LogLevel::Error,
                if i18n::is_en() {
                    format!("Scan failed: {}", e)
                } else {
                    format!("扫描失败：{}", e)
                },
            ),
        }
    }

    fn handle_apps_batch_published(
        &mut self,
        vm_id: String,
        apps: Vec<PublishedApp>,
        res: Result<PublishBatchOutcome, String>,
    ) {
        self.jobs.dec_vm(&vm_id);
        match res {
            Ok(outcome) => {
                let cnt = apps.len();
                if let Some(vm) = self.store.vms.iter_mut().find(|v| v.id == vm_id) {
                    for app in apps {
                        self.icons.invalidate_pub(&vm.id, &app.alias);
                        vm.published_apps.retain(|x| x.alias != app.alias);
                        vm.published_apps.push(app);
                    }
                }
                if let Some(ref tray) = self.tray {
                    tray.invalidate_icon_cache();
                }
                self.vm_ui_mut(&vm_id).selected_candidates.clear();
                self.save_store_checked();
                if !outcome.missing_paths.is_empty() {
                    self.push_log(
                        LogLevel::Warn,
                        if i18n::is_en() {
                            format!(
                                "Added {} app(s), but missing path(s) detected in VM: {}",
                                cnt,
                                outcome.missing_paths.join(", ")
                            )
                        } else {
                            format!(
                                "已写入 {} 个应用，但检测到虚拟机内路径不存在：{}",
                                cnt,
                                outcome.missing_paths.join("、")
                            )
                        },
                    );
                } else {
                    self.push_log(
                        LogLevel::Success,
                        if i18n::is_en() {
                            format!("Added {} app(s) to VM", cnt)
                        } else {
                            format!("已成功添加 {} 个应用到虚拟机", cnt)
                        },
                    );
                }
            }
            Err(e) => self.push_log(
                LogLevel::Error,
                if i18n::is_en() {
                    format!("Failed to add apps: {}", e)
                } else {
                    format!("添加失败：{}", e)
                },
            ),
        }
    }

    fn handle_apps_deleted(
        &mut self,
        vm_id: String,
        aliases: Vec<String>,
        res: Result<(), String>,
    ) {
        self.jobs.dec_vm(&vm_id);
        match res {
            Ok(()) => {
                let del_set: HashSet<String> = aliases.iter().cloned().collect();
                if let Some(vm) = self.store.vms.iter_mut().find(|v| v.id == vm_id) {
                    vm.published_apps.retain(|x| !del_set.contains(&x.alias));
                }
                for a in &aliases {
                    self.icons.invalidate_pub(&vm_id, a);
                }
                if let Some(ref tray) = self.tray {
                    tray.invalidate_icon_cache();
                }
                let ui_st = self.vm_ui.entry(vm_id.clone()).or_default();
                cleanup_selection_after_apps_deleted(
                    &vm_id,
                    &del_set,
                    &mut self.global_selected_app,
                    &mut self.global_selected_apps,
                    ui_st,
                );
                self.save_store_checked();
                self.push_log(
                    LogLevel::Success,
                    if i18n::is_en() {
                        format!("Removed {} RemoteApp(s) and cleaned local cache", aliases.len())
                    } else {
                        format!("已移除 {} 个 RemoteApp 并清理本地缓存", aliases.len())
                    },
                );
            }
            Err(e) => self.push_log(
                LogLevel::Error,
                if i18n::is_en() {
                    format!("Remove failed: {}", e)
                } else {
                    format!("移除失败：{}", e)
                },
            ),
        }
    }

    fn handle_launch_done(
        &mut self,
        vm_id: String,
        app_alias: Option<String>,
        new_ip: Option<String>,
        sign_warning: Option<String>,
        res: Result<String, String>,
    ) {
        self.jobs.dec_vm(&vm_id);
        let mut dirty = false;
        let mut launched_remoteapp_vm: Option<(VmRecord, String)> = None;
        if let Some(vm) = self.store.vms.iter_mut().find(|v| v.id == vm_id) {
            if let Some(ref ip) = new_ip {
                vm.last_ip = ip.clone();
                self.power_state_epoch.fetch_add(1, Ordering::SeqCst);
                self.state_map
                    .insert(normalize_vmx_key(&vm.vmx_path), VmRunState::Running);
                dirty = true;
            }
            if let Some(alias) = app_alias {
                if res.is_ok() {
                    if let Some(a) = vm.published_apps.iter_mut().find(|x| x.alias == alias) {
                        a.last_launched_ts = now_unix_secs();
                        dirty = true;
                    }
                    if let Some(ref ip) = new_ip {
                        launched_remoteapp_vm = Some((vm.clone(), ip.clone()));
                    }
                }
            }
        }
        if dirty {
            self.tray_dirty = true;
            let _ = store::save_store(&self.store);
        }
        match res {
            Ok(msg) => {
                // 给刚启动的 mstsc.exe 预留握手建连宽限，避免最短 1 分钟档位误判
                self.idle_monitor.snooze_vm(&vm_id, 1);
                self.active_rdp_vm_ids.insert(vm_id.clone());
                if let Some((vm_snap, live_ip)) = launched_remoteapp_vm {
                    self.schedule_delayed_tray_refresh(vm_snap, live_ip);
                }
                self.push_log(LogLevel::Success, msg);
                if let Some(warn) = sign_warning {
                    self.push_log(LogLevel::Warn, warn);
                }
            }
            Err(e) => self.push_log(
                LogLevel::Error,
                if i18n::is_en() {
                    format!("Launch failed: {}", e)
                } else {
                    format!("启动失败：{}", e)
                },
            ),
        }
    }

    fn poll_worker(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                WorkerMsg::VmsScanned {
                    scanned,
                    known_states,
                    silent,
                    scan_start_epoch,
                } => self.handle_vms_scanned(scanned, known_states, silent, scan_start_epoch),
                WorkerMsg::PowerDone {
                    vm_id,
                    vmx_path,
                    action,
                    res,
                } => self.handle_power_done(ctx, vm_id, vmx_path, action, res),
                WorkerMsg::BootIpReady { vm_id, gen, ip } => {
                    if self.jobs.is_current_boot_ip_gen(&vm_id, gen) {
                        self.apply_boot_ip_ready(&vm_id, ip);
                    }
                }
                WorkerMsg::PublishedSynced {
                    vm_id,
                    updated_icon_aliases,
                    res,
                } => self.handle_published_synced(vm_id, updated_icon_aliases, res),
                WorkerMsg::CandidatesScanned { vm_id, res } => {
                    self.handle_candidates_scanned(vm_id, res);
                }
                WorkerMsg::HealthResult { vm_id, res } => {
                    self.jobs.dec_vm(&vm_id);
                    match res {
                        Ok(items) => {
                            let fails = items.iter().filter(|x| x.level != "ok").count();
                            self.health_by_vm.insert(vm_id, items);
                            if fails == 0 {
                                self.push_log(
                                    LogLevel::Success,
                                    tr(
                                        "环境检测完成：全部 7 项检测均通过",
                                        "Health check complete: all 7 checks passed",
                                    ),
                                );
                            } else {
                                self.push_log(
                                    LogLevel::Warn,
                                    if i18n::is_en() {
                                        format!("Health check complete: {} issue(s) or warning(s) found", fails)
                                    } else {
                                        format!("环境检测完成：发现 {} 项异常或注意事项", fails)
                                    },
                                );
                            }
                        }
                        Err(e) => self.push_log(
                            LogLevel::Error,
                            if i18n::is_en() {
                                format!("Health check/fix failed: {}", e)
                            } else {
                                format!("检测/修复失败：{}", e)
                            },
                        ),
                    }
                }
                WorkerMsg::AppsBatchPublished { vm_id, apps, res } => {
                    self.handle_apps_batch_published(vm_id, apps, res);
                }
                WorkerMsg::AppsDeleted {
                    vm_id,
                    aliases,
                    res,
                } => self.handle_apps_deleted(vm_id, aliases, res),
                WorkerMsg::ShortcutDone { vm_id, res } => {
                    self.jobs.dec_vm(&vm_id);
                    match res {
                        Ok(msg) => self.push_log(LogLevel::Success, msg),
                        Err(e) => self.push_log(LogLevel::Error, format!("创建快捷方式失败：{}", e)),
                    }
                }
                WorkerMsg::Progress(line) => {
                    self.last_status = LogEntry {
                        time_label: format_local_hms(),
                        level: LogLevel::Info,
                        message: line,
                    };
                }
                WorkerMsg::LaunchDone {
                    vm_id,
                    app_alias,
                    new_ip,
                    sign_warning,
                    res,
                } => self.handle_launch_done(vm_id, app_alias, new_ip, sign_warning, res),
                WorkerMsg::RdpDisconnected {
                    vm_id,
                    vm_name,
                    count,
                } => {
                    self.jobs.dec_vm(&vm_id);
                    self.active_rdp_vm_ids.remove(&vm_id);
                    self.refresh_active_rdp_states();
                    self.push_log(
                        LogLevel::Info,
                        if count > 0 {
                            if i18n::is_en() {
                                format!(
                                    "Disconnected remote session of '{}' ({} process)",
                                    vm_name, count
                                )
                            } else {
                                format!("已断开「{}」的远程连接（虚拟机仍在后台运行）", vm_name)
                            }
                        } else if i18n::is_en() {
                            format!("No active remote session found for '{}'", vm_name)
                        } else {
                            format!("「{}」当前没有活跃的远程连接", vm_name)
                        },
                    );
                }
                WorkerMsg::RdpSignSetupDone(res) => {
                    self.jobs.dec_global();
                    match res {
                        Ok(info) => {
                            self.store.rdp_sign_enabled = true;
                            self.store.rdp_sign_sha256 = info.sha256.clone();
                            self.store.rdp_sign_sha1 = info.sha1.clone();
                            self.save_store_checked();
                            let short = &info.sha256[..12.min(info.sha256.len())];
                            self.push_log(
                                LogLevel::Success,
                                if i18n::is_en() {
                                    format!("Auto-signing enabled (cert SHA-256: {}...)", short)
                                } else {
                                    format!("已开启免警告自动签名（证书 SHA-256: {}...）", short)
                                },
                            );
                        }
                        Err(e) => {
                            self.push_log(
                                LogLevel::Warn,
                                format!(
                                    "{}: {}",
                                    tr("未能开启自动签名", "Could not enable auto-signing"),
                                    e
                                ),
                            );
                        }
                    }
                }
                WorkerMsg::RdpSignUninstallDone(res) => {
                    self.jobs.dec_global();
                    match res {
                        Ok(()) => {
                            self.store.rdp_sign_enabled = false;
                            self.store.rdp_sign_sha256.clear();
                            self.store.rdp_sign_sha1.clear();
                            self.save_store_checked();
                            self.push_log(
                                LogLevel::Success,
                                tr(
                                    "已关闭自动签名并彻底清理本机签名证书与注册表信任项",
                                    "Auto-signing disabled and local signing certificate removed",
                                ),
                            );
                        }
                        Err(e) => self.push_log(
                            LogLevel::Error,
                            format!(
                                "{}: {}",
                                tr("清理证书失败", "Failed to remove signing certificate"),
                                e
                            ),
                        ),
                    }
                }
                WorkerMsg::VmBadgeImageDecoded { vm_id, res } => {
                    if let Some(ref mut modal) = self.edit_vm_badge_modal {
                        if modal.vm_id == vm_id {
                            modal.decoding_image = false;
                            match res {
                                Ok(decoded) => {
                                    modal.pending_image_rgba = Some(decoded);
                                    modal.pending_remove_image = false;
                                    self.icons.clear_vm_badge_preview();
                                }
                                Err(e) => {
                                    self.push_log(LogLevel::Error, e);
                                }
                            }
                        }
                    }
                }
                WorkerMsg::VmBadgeSaved { vm_id, res } => {
                    self.icons.invalidate_vm_badge(&vm_id);
                    if let Err(e) = res {
                        self.push_log(LogLevel::Error, e);
                    }
                }
                WorkerMsg::CredentialsCleared { vm_name, res } => match res {
                    Ok(()) => {
                        self.push_log(
                            LogLevel::Success,
                            if i18n::is_en() {
                                format!("Cleared cached RDP credentials for '{}'", vm_name)
                            } else {
                                format!("已清理宿主机中「{}」的残留 RDP 凭据", vm_name)
                            },
                        );
                    }
                    Err(e) => self.push_log(LogLevel::Error, e),
                },
                WorkerMsg::VmrunDetected { detected, warning } => {
                    self.vmrun_detect_ready = true;
                    self.cached_vmrun_detect = detected;
                    self.cached_vmrun_warning = warning.clone();
                    if let Some(w) = warning {
                        self.push_log(LogLevel::Warn, w);
                    }
                }
                WorkerMsg::VmwareGuiOpened {
                    vm_id,
                    vmx_path,
                    was_running,
                    res,
                } => match res {
                    Ok(msg) => {
                        if !was_running {
                            self.power_state_epoch.fetch_add(1, Ordering::SeqCst);
                            let key = normalize_vmx_key(&vmx_path);
                            self.state_map.insert(key, VmRunState::Running);
                            self.tray_dirty = true;
                            let custom = self.store.custom_vmrun_path.clone();
                            let gen = self.jobs.next_boot_ip_gen(&vm_id);
                            let id_c = vm_id.clone();
                            let vmx_c = vmx_path.clone();
                            self.spawn_worker(ctx.clone(), move |tx, _| {
                                let ip = vmware_bridge::wait_for_guest_ip_after_boot(&custom, &vmx_c);
                                let _ = tx.send(WorkerMsg::BootIpReady {
                                    vm_id: id_c,
                                    gen,
                                    ip,
                                });
                            });
                        }
                        self.push_log(LogLevel::Success, msg);
                    }
                    Err(e) => self.push_log(
                        LogLevel::Error,
                        if i18n::is_en() {
                            format!("Failed to open VMware Console: {}", e)
                        } else {
                            format!("打开 VMware 控制台失败：{}", e)
                        },
                    ),
                },
                WorkerMsg::ShortcutsMigrated(cnt) => {
                    if !self.store.shortcuts_migrated_to_stable {
                        self.store.shortcuts_migrated_to_stable = true;
                        let _ = store::save_store(&self.store);
                    }
                    if cnt > 0 {
                        self.push_log(
                            LogLevel::Info,
                            if i18n::is_en() {
                                format!(
                                    "Updated {} desktop shortcut(s) to the stable launcher path",
                                    cnt
                                )
                            } else {
                                format!("已自动将 {} 个旧桌面快捷方式更新为固定启动路径", cnt)
                            },
                        );
                    }
                }
                WorkerMsg::IdleEvent(IdleMonitorEvent::ObservedState {
                    vmx_path,
                    state,
                    live_ip,
                }) => {
                    // 被动观测事件仅同步状态与实时 IP，不递增全局 power_state_epoch 以免误废正在进行的全量扫描
                    let key = normalize_vmx_key(&vmx_path);
                    self.state_map.insert(key.clone(), state);
                    if let Some(ip) = live_ip {
                        if !ip.is_empty() {
                            if let Some(vm) = self
                                .store
                                .vms
                                .iter_mut()
                                .find(|v| normalize_vmx_key(&v.vmx_path) == key)
                            {
                                if vm.last_ip != ip {
                                    vm.last_ip = ip;
                                    let _ = store::save_store(&self.store);
                                }
                            }
                        }
                    }
                    self.tray_dirty = true;
                }
                WorkerMsg::IdleEvent(IdleMonitorEvent::PowerTriggered(ev)) => {
                    let (verb_zh, verb_en) = match ev.action {
                        VmPowerAction::Suspend => ("挂起", "suspended"),
                        VmPowerAction::ShutdownSoft => ("关机", "shut down"),
                        _ => ("回收", "reclaimed"),
                    };
                    match ev.res {
                        Ok(_) => {
                            self.power_state_epoch.fetch_add(1, Ordering::SeqCst);
                            let key = normalize_vmx_key(&ev.vmx_path);
                            self.state_map.insert(key, ev.action.next_run_state());
                            self.tray_dirty = true;
                            self.push_log(
                                LogLevel::Info,
                                if i18n::is_en() {
                                    format!(
                                        "'{}' was idle for {} min with no active sessions and has been {}",
                                        ev.vm_name, ev.idle_mins, verb_en
                                    )
                                } else {
                                    format!(
                                        "「{}」已空闲 {} 分钟无活动连接，已自动{}",
                                        ev.vm_name, ev.idle_mins, verb_zh
                                    )
                                },
                            );
                        }
                        Err(e) => {
                            self.push_log(
                                LogLevel::Warn,
                                if i18n::is_en() {
                                    format!(
                                        "Idle auto-power ({}) failed for '{}': {}",
                                        verb_en, ev.vm_name, e
                                    )
                                } else {
                                    format!(
                                        "「{}」空闲自动{}失败：{}",
                                        ev.vm_name, verb_zh, e
                                    )
                                },
                            );
                        }
                    }
                }
                WorkerMsg::UpdateChecked { manual, res } => match res {
                    Ok(UpdateCheckOutcome::UpToDate) => {
                        self.store.last_update_check_ts = now_unix_secs();
                        let _ = store::save_store(&self.store);
                        if matches!(self.update_state, UpdateUiState::Checking) {
                            self.update_state = if manual {
                                UpdateUiState::UpToDate
                            } else {
                                UpdateUiState::Idle
                            };
                        }
                        if manual {
                            self.push_log(
                                LogLevel::Success,
                                if i18n::is_en() {
                                    format!(
                                        "You are already on the latest version (v{})",
                                        env!("CARGO_PKG_VERSION")
                                    )
                                } else {
                                    format!(
                                        "当前已是最新版本（v{}）",
                                        env!("CARGO_PKG_VERSION")
                                    )
                                },
                            );
                        }
                    }
                    Ok(UpdateCheckOutcome::UpdateAvailable(info)) => {
                        self.store.last_update_check_ts = now_unix_secs();
                        let _ = store::save_store(&self.store);
                        let is_skipped = !manual
                            && !self.store.skipped_update_version.is_empty()
                            && self.store.skipped_update_version == info.version;
                        if is_skipped {
                            if matches!(self.update_state, UpdateUiState::Checking) {
                                self.update_state = UpdateUiState::Idle;
                            }
                        } else {
                            let ver = info.version.clone();
                            self.update_state = UpdateUiState::Available(info);
                            if manual {
                                self.push_log(
                                    LogLevel::Success,
                                    if i18n::is_en() {
                                        format!("New version available: v{}", ver)
                                    } else {
                                        format!("发现新版本 v{}，可在关于页一键更新", ver)
                                    },
                                );
                            }
                        }
                    }
                    Err(err) => {
                        if manual {
                            self.update_state = UpdateUiState::Error(err.clone());
                            self.push_log(
                                LogLevel::Warn,
                                if i18n::is_en() {
                                    format!("Update check failed: {}", err)
                                } else {
                                    format!("检查更新失败：{}", err)
                                },
                            );
                        } else if matches!(self.update_state, UpdateUiState::Checking) {
                            self.update_state = UpdateUiState::Idle;
                        }
                    }
                },
                WorkerMsg::UpdateDownloadProgress {
                    gen,
                    downloaded,
                    total,
                } => {
                    if gen == self.update_download_gen {
                        if let UpdateUiState::Downloading {
                            downloaded: ref mut d,
                            total: ref mut t,
                            ..
                        } = self.update_state
                        {
                            *d = downloaded;
                            if total > 0 {
                                *t = total;
                            }
                        }
                    }
                }
                WorkerMsg::UpdateDownloadVerifying { gen } => {
                    if gen == self.update_download_gen {
                        if let UpdateUiState::Downloading { info, .. } =
                            std::mem::take(&mut self.update_state)
                        {
                            self.update_state = UpdateUiState::Verifying { info };
                        }
                    }
                }
                WorkerMsg::UpdateInstalled {
                    gen,
                    version,
                    relaunch_exe,
                } => {
                    if gen != self.update_download_gen {
                        continue;
                    }
                    if !self.store.skipped_update_version.is_empty() {
                        self.store.skipped_update_version.clear();
                        let _ = store::save_store(&self.store);
                    }
                    store::flush_pending_store_io();
                    match std::process::Command::new(&relaunch_exe)
                        .args(["--no-reexec", "--replace-running"])
                        .spawn()
                    {
                        Ok(_) => {
                            self.allow_real_exit.store(true, Ordering::SeqCst);
                            self.idle_monitor.request_stop();
                            self.idle_monitor.set_tray_snapshot(None);
                            if let Some(mut tray) = self.tray.take() {
                                tray.shutdown();
                            }
                            std::process::exit(0);
                        }
                        Err(e) => {
                            let msg = if i18n::is_en() {
                                format!(
                                    "Updated to v{}, but auto-restart failed ({}). Please reopen the app manually.",
                                    version, e
                                )
                            } else {
                                format!(
                                    "已成功写入 v{}，但自动重启失败（{}），请手动重新打开软件",
                                    version, e
                                )
                            };
                            self.update_state = UpdateUiState::Error(msg.clone());
                            self.push_log(LogLevel::Error, msg);
                        }
                    }
                }
                WorkerMsg::UpdateDownloadFailed {
                    gen,
                    info,
                    cancelled,
                    err,
                } => {
                    if gen != self.update_download_gen {
                        continue;
                    }
                    if cancelled {
                        self.update_state = UpdateUiState::Available(info);
                    } else {
                        self.update_state = UpdateUiState::Error(err.clone());
                        self.push_log(
                            LogLevel::Error,
                            if i18n::is_en() {
                                format!("Update failed: {}", err)
                            } else {
                                format!("更新失败：{}", err)
                            },
                        );
                    }
                }
            }
        }
    }

    /// 懒加载 32×32 编译期超采样品牌图标纹理（供设置页「关于」展示，与窗口/托盘图标同源）
    pub fn brand_icon_texture_id(&mut self, ctx: &egui::Context) -> egui::TextureId {
        self.brand_icon_tex
            .get_or_insert_with(|| {
                let icon = crate::ui::theme::generate_window_icon();
                let img = egui::ColorImage::from_rgba_unmultiplied(
                    [icon.width as usize, icon.height as usize],
                    &icon.rgba,
                );
                ctx.load_texture(
                    "vmra_brand_icon_32",
                    img,
                    egui::TextureOptions::LINEAR,
                )
            })
            .id()
    }

    /// 图标加载：按索引零拷贝读取已发布应用图标（拆分借用 `store` 与 `icons`，免去调用方克隆 `vm_id`/`alias`）
    pub fn icon_tex_published_by_idx(
        &mut self,
        ctx: &egui::Context,
        vm_idx: usize,
        app_idx: usize,
    ) -> Option<egui::TextureId> {
        let vm = self.store.vms.get(vm_idx)?;
        let app = vm.published_apps.get(app_idx)?;
        self.icons.get_or_load_published(ctx, &vm.id, &app.alias)
    }

    /// 按索引零拷贝加载候选软件临时图标（拆分借用 `candidates_by_vm` 与 `icons`，免去调用方克隆 Base64）
    pub fn icon_tex_candidate_by_idx(
        &mut self,
        ctx: &egui::Context,
        vm_id: &str,
        cand_idx: usize,
        cache_key: &str,
    ) -> Option<egui::TextureId> {
        let cand = self.candidates_by_vm.get(vm_id)?.items.get(cand_idx)?;
        self.icons.get_or_load_b64(ctx, cache_key, &cand.icon_png_b64)
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let (f5, ctrl_shift_r, ctrl_f, ctrl_b, ctrl_i, esc, tab) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::F5),
                i.modifiers.ctrl && i.modifiers.shift && i.key_pressed(egui::Key::R),
                i.modifiers.ctrl && i.key_pressed(egui::Key::F),
                i.modifiers.ctrl && i.key_pressed(egui::Key::B),
                i.modifiers.ctrl && i.key_pressed(egui::Key::I),
                i.key_pressed(egui::Key::Escape),
                !i.modifiers.ctrl && !i.modifiers.alt && i.key_pressed(egui::Key::Tab),
            )
        });

        // 1. 模态弹窗打开时屏蔽除 Esc 外的一切底层快捷键
        if self.confirm_dialog.is_some()
            || self.edit_app_modal.is_some()
            || self.edit_vm_badge_modal.is_some()
        {
            if esc {
                self.confirm_dialog = None;
                self.edit_app_modal = None;
                self.edit_vm_badge_modal = None;
                self.icons.clear_vm_badge_preview();
            }
            return;
        }

        // 2. Esc 分层退出
        if esc {
            let any_popup_or_rename = ctx.memory(|m| m.any_popup_open())
                || ctx.data(|d| {
                    d.get_temp::<(usize, egui::Pos2)>(egui::Id::new(PRESET_CTX_MENU_ID_KEY))
                        .is_some()
                })
                || self.preset_ui.editing_meta;
            let (vm_sub, vm_st) = match &self.active_tab {
                ActiveTab::Vm(id) => (Some(self.current_subview(id)), self.vm_ui.get(id)),
                _ => (None, None),
            };
            match resolve_escape_action(
                self.show_log_drawer,
                self.narrow_inspector_open,
                any_popup_or_rename,
                &self.active_tab,
                &self.global_app_search,
                self.global_multi_select,
                vm_sub,
                vm_st,
            ) {
                EscAction::CloseLogDrawer => self.show_log_drawer = false,
                EscAction::CloseNarrowInspector => self.narrow_inspector_open = false,
                EscAction::BlockedByPopupOrRename | EscAction::None => {}
                EscAction::ClearGlobalSearch => self.global_app_search.clear(),
                EscAction::ExitGlobalMultiSelect => {
                    self.global_multi_select = false;
                    self.global_selected_apps.clear();
                }
                EscAction::ClearVmSearch(id) => self.vm_ui_mut(&id).app_search.clear(),
                EscAction::ExitVmMultiSelect(id) => {
                    let st = self.vm_ui_mut(&id);
                    st.multi_select_mode = false;
                    st.selected_app_aliases.clear();
                }
                EscAction::ClearDiscoverFilter(id) => self.vm_ui_mut(&id).candidate_filter.clear(),
                EscAction::ExitDiscoverMultiSelect(id) => {
                    let st = self.vm_ui_mut(&id);
                    st.discover_multi_select = false;
                    st.selected_candidates.clear();
                }
                EscAction::ReturnAllApps => {
                    self.active_tab = ActiveTab::AllApps;
                    self.persist_ui_prefs();
                }
            }
            return;
        }

        // 3. Ctrl+Shift+R 全局刷新；F5 刷新当前视图
        if ctrl_shift_r {
            self.scan_local_vms(ctx.clone(), false);
        } else if f5 && !ctx.wants_keyboard_input() {
            match self.active_tab.clone() {
                ActiveTab::Vm(ref id) => match self.current_subview(id) {
                    VmSubView::Discover => self.scan_candidates(ctx.clone()),
                    VmSubView::Health => self.run_health(false, ctx.clone()),
                    _ => self.sync_published(ctx.clone()),
                },
                _ => self.scan_local_vms(ctx.clone(), false),
            }
        }

        // 4. Ctrl+F 随时聚焦命令搜索栏
        if ctrl_f {
            match self.active_tab.clone() {
                ActiveTab::AllApps => self.focus_search_next = true,
                ActiveTab::Vm(id) => {
                    let sub = self.current_subview(&id);
                    if !matches!(sub, VmSubView::Apps | VmSubView::Discover) {
                        self.set_subview(&id, VmSubView::Apps);
                    }
                    self.focus_search_next = true;
                }
                ActiveTab::AddVm | ActiveTab::Settings => {
                    self.active_tab = ActiveTab::AllApps;
                    self.focus_search_next = true;
                }
            }
        }

        // 5. Ctrl+B 切换导航轨宽/窄；Ctrl+I 切换右侧检视栏
        if ctrl_b {
            self.rail_expanded = !self.rail_expanded;
            self.persist_ui_prefs();
        }
        if ctrl_i {
            let wide = ctx.screen_rect().width() >= WIDE_INSPECTOR_THRESHOLD;
            self.toggle_inspector(wide);
        }

        // 6. Tab 在单台 VM 视图中快捷轮切子视图（非输入状态）
        if tab && !ctx.wants_keyboard_input() {
            if let ActiveTab::Vm(id) = self.active_tab.clone() {
                let next = match self.current_subview(&id) {
                    VmSubView::Apps => VmSubView::Discover,
                    VmSubView::Discover => VmSubView::Health,
                    VmSubView::Health => VmSubView::Settings,
                    VmSubView::Settings => VmSubView::Apps,
                };
                self.set_subview(&id, next);
            }
        }
    }

    fn handle_focus_auto_refresh(&mut self, ctx: &egui::Context) {
        let hwnd_visible = self
            .main_hwnd
            .map(win_api::is_window_visible_hwnd)
            .unwrap_or(true);
        let hwnd_iconic = self
            .main_hwnd
            .map(win_api::is_window_iconic_hwnd)
            .unwrap_or(false);
        if self.hidden_in_tray && self.pending_initial_hide_frames == 0 && hwnd_visible {
            // 若由二次启动单实例唤醒直接通过 Win32 ShowWindow 显窗，需同步刷新 winit 的 Visible 状态
            self.hidden_in_tray = false;
            self.main_window_visible.store(true, Ordering::Release);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        }
        // 主窗口已藏入托盘或最小化到任务栏时，绝不调度 request_repaint_after 定时唤醒，避免触发隐藏态空转
        if self.hidden_in_tray || !hwnd_visible || hwnd_iconic {
            self.was_focused = false;
            return;
        }
        let focused = hwnd_visible && ctx.input(|i| i.focused);
        if focused {
            let has_running_vm = self
                .store
                .vms
                .iter()
                .any(|v| self.vm_run_state(v).is_running());
            if !self.was_focused {
                if store::sync_external_launch_meta(&mut self.store) {
                    self.tray_dirty = true;
                }
                self.refresh_active_rdp_states();
                if self.last_scan_instant.elapsed() > Duration::from_secs(15) {
                    self.scan_local_vms(ctx.clone(), true);
                }
            } else if has_running_vm
                && self
                    .last_rdp_poll_instant
                    .map_or(true, |t| t.elapsed() >= Duration::from_secs(2))
            {
                self.refresh_active_rdp_states();
            } else if !has_running_vm && !self.active_rdp_vm_ids.is_empty() {
                self.active_rdp_vm_ids.clear();
            }
            if has_running_vm {
                ctx.request_repaint_after(Duration::from_secs(2));
            }
            self.unfocused_since = None;
            self.background_trim_done = false;
        } else {
            let since = *self.unfocused_since.get_or_insert_with(Instant::now);
            if !self.background_trim_done {
                if since.elapsed() >= Duration::from_secs(5) {
                    if !matches!(
                        &self.active_tab,
                        ActiveTab::Vm(id) if self.current_subview(id) == VmSubView::Discover
                    ) {
                        self.release_candidate_textures();
                    }
                    trim_process_working_set();
                    self.background_trim_done = true;
                } else {
                    ctx.request_repaint_after(Duration::from_secs(5) - since.elapsed());
                }
            }
        }

        if !self.startup_trim_done {
            let elapsed = self.started_at.elapsed();
            if elapsed >= Duration::from_millis(2500) {
                trim_process_working_set();
                self.startup_trim_done = true;
            } else {
                ctx.request_repaint_after(Duration::from_millis(2500) - elapsed);
            }
        }

        self.was_focused = focused;
    }
}

impl eframe::App for VmraCompanionApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        CmdPalette::CANVAS.to_normalized_gamma_f32()
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.idle_monitor.request_stop();
        self.idle_monitor.set_tray_snapshot(None);
        if let Some(mut tray) = self.tray.take() {
            tray.shutdown();
        }
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_worker(ctx);
        if self.poll_tray_events(ctx) {
            return;
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            if self.store.minimize_to_tray && !self.allow_real_exit.load(Ordering::SeqCst) {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.hide_to_tray(ctx);
                return;
            } else {
                self.idle_monitor.request_stop();
                self.idle_monitor.set_tray_snapshot(None);
                if let Some(mut tray) = self.tray.take() {
                    tray.shutdown();
                }
            }
        }
        let hwnd_visible = self
            .main_hwnd
            .map(win_api::is_window_visible_hwnd)
            .unwrap_or(true);
        let hwnd_iconic = self
            .main_hwnd
            .map(win_api::is_window_iconic_hwnd)
            .unwrap_or(false);
        if self.pending_initial_hide_frames == 0 && !self.window_cloak.is_cloaked() {
            if self.hidden_in_tray && hwnd_visible {
                // 若由二次启动单实例唤醒直接通过 Win32 ShowWindow 显窗，立即恢复可见状态
                self.hidden_in_tray = false;
                self.main_window_visible.store(true, Ordering::Release);
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                if updater::should_auto_check_now(
                    self.store.auto_check_updates,
                    false,
                    self.store.last_update_check_ts,
                    now_unix_secs(),
                ) {
                    self.check_for_updates(ctx.clone(), false);
                }
            }
            if (self.hidden_in_tray && !hwnd_visible) || hwnd_iconic {
                // 主窗口隐藏在托盘或最小化到任务栏时零绘制早退，绝不请求下一帧重绘，
                // 让 eframe 立即返回 EventResult::Wait，将主线程切回 0% CPU 休眠态。
                self.sync_tray_snapshot_if_needed();
                self.sync_idle_monitor_snapshot();
                self.was_focused = false;
                return;
            }
        }
        self.startup_frames_drawn = self.startup_frames_drawn.saturating_add(1);
        if self.pending_initial_hide_frames > 0 {
            self.pending_initial_hide_frames -= 1;
            if self.pending_initial_hide_frames == 0 {
                // eframe 首帧 post_rendering 已执行完毕，此时立刻隐藏窗口再摘除斗篷并直接早退，
                // 避免继续绘制一整帧把刚裁剪的工作集换入内存或让开屏 Spinner 触发多余重绘。
                self.hide_to_tray(ctx);
                self.sync_tray_snapshot_if_needed();
                self.sync_idle_monitor_snapshot();
                return;
            } else {
                ctx.request_repaint();
            }
        } else {
            let was_cloaked = self.window_cloak.is_cloaked();
            if self.window_cloak.tick_needs_repaint() {
                ctx.request_repaint();
            } else if was_cloaked {
                // 斗篷刚解除，同步向 winit 确认可见与聚焦状态，避免首开窗口停在后台或未激活
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            if should_activate_deferred_tray(
                self.startup_frames_drawn,
                self.window_cloak.is_cloaked(),
                self.store.minimize_to_tray,
                self.tray.is_some(),
            ) {
                self.ensure_tray_active(ctx);
            } else if self.startup_frames_drawn < 2
                && !self.window_cloak.is_cloaked()
                && self.store.minimize_to_tray
                && self.tray.is_none()
            {
                ctx.request_repaint();
            }
        }
        self.sync_tray_snapshot_if_needed();
        self.sync_idle_monitor_snapshot();
        self.handle_focus_auto_refresh(ctx);
        self.handle_shortcuts(ctx);

        let screen_w = ctx.screen_rect().width();
        let wide_for_inspector = screen_w >= WIDE_INSPECTOR_THRESHOLD;

        // 1. 底部极简命令底栏 + 可展开历史日志抽屉
        crate::ui::chrome::ui_bottom_bar_and_logs(self, ctx);

        // 2. 左侧极窄 VM 图标导航轨（64px ⇄ 212px）
        crate::ui::rail::ui_vm_rail(self, ctx);

        // 3. 右侧上下文智能检视栏
        let inspector_applicable = matches!(self.active_tab, ActiveTab::AllApps | ActiveTab::Vm(_));
        if inspector_applicable && wide_for_inspector && self.show_inspector {
            crate::ui::inspector::ui_inspector_panel(self, ctx);
        }

        // 4. 中央主命令舞台
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(CmdPalette::CANVAS))
            .show(ctx, |ui| match self.active_tab.clone() {
                ActiveTab::AllApps => {
                    crate::ui::launcher::ui_all_apps_stage(self, ctx, ui, wide_for_inspector);
                }
                ActiveTab::Vm(vm_id) => {
                    crate::ui::launcher::ui_single_vm_stage(
                        self,
                        ctx,
                        ui,
                        &vm_id,
                        wide_for_inspector,
                    );
                }
                ActiveTab::AddVm => {
                    crate::ui::workspace::ui_add_vm_workspace(self, ctx, ui);
                }
                ActiveTab::Settings => {
                    crate::ui::workspace::ui_global_settings_workspace(self, ctx, ui);
                }
            });

        // 5. 窄屏右侧浮层检视抽屉
        if inspector_applicable && !wide_for_inspector && self.narrow_inspector_open {
            crate::ui::inspector::ui_inspector_drawer(self, ctx);
        }

        // 6. 模态弹窗
        crate::ui::chrome::ui_confirm_modal(self, ctx);
        crate::ui::chrome::ui_edit_app_modal(self, ctx);
        crate::ui::chrome::ui_edit_vm_badge_modal(self, ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_hms_and_power_state_mapping() {
        assert_eq!(format_hms_parts(8, 0, 0), "08:00:00");
        assert_eq!(format_hms_parts(0, 30, 5), "00:30:05");
        assert_eq!(VmPowerAction::StartHeadless.next_run_state(), VmRunState::Running);
        assert_eq!(VmPowerAction::StartGui.next_run_state(), VmRunState::Running);
        assert_eq!(VmPowerAction::Restart.next_run_state(), VmRunState::Running);
        assert_eq!(VmPowerAction::Suspend.next_run_state(), VmRunState::Suspended);
        assert_eq!(VmPowerAction::ShutdownSoft.next_run_state(), VmRunState::Stopped);
        assert_eq!(VmPowerAction::PowerOffHard.next_run_state(), VmRunState::Stopped);
    }

    #[test]
    fn test_merge_scanned_vms_auto_import_and_update() {
        let mut store = AppStore::default();
        let scanned = vec![
            ScannedVm {
                name: "Win11".into(),
                vmx_path: r"D:\VMs\W11\w11.vmx".into(),
                os_label: "Win11".into(),
                is_windows: true,
                run_state: VmRunState::Running,
                guest_ip: "192.168.1.5".into(),
            },
            ScannedVm {
                name: "Ubuntu".into(),
                vmx_path: r"D:\VMs\Ubu\u.vmx".into(),
                os_label: "Ubuntu (非Windows)".into(),
                is_windows: false,
                run_state: VmRunState::Running,
                guest_ip: "192.168.1.6".into(),
            },
        ];
        let known = HashMap::new();
        assert!(merge_scanned_vms_into_store(&mut store, &scanned, &known));
        assert!(store.initial_discovery_done);
        assert_eq!(store.vms.len(), 1);
        assert_eq!(store.vms[0].last_ip, "192.168.1.5");

        // 二次扫描仅更新变化字段，不重复导入
        let mut known2 = HashMap::new();
        known2.insert(
            normalize_vmx_key(r"D:\VMs\W11\w11.vmx"),
            (VmRunState::Running, Some("192.168.1.99".into())),
        );
        assert!(merge_scanned_vms_into_store(&mut store, &scanned, &known2));
        assert_eq!(store.vms.len(), 1);
        assert_eq!(store.vms[0].last_ip, "192.168.1.99");
    }

    #[test]
    fn test_merge_synced_published_apps_preserves_local_meta() {
        let existing = vec![PublishedApp {
            alias: "code".into(),
            name: "Code".into(),
            path: r"C:\Code.exe".into(),
            icon_png_b64: None,
            pinned: true,
            last_launched_ts: 123456,
            cmdline: "--reuse-window".into(),
        }];
        let mut incoming = vec![PublishedApp {
            alias: "code".into(),
            name: "VS Code".into(),
            path: r"C:\Code.exe".into(),
            icon_png_b64: None,
            pinned: false,
            last_launched_ts: 0,
            cmdline: String::new(),
        }];
        merge_synced_published_apps(&existing, &mut incoming);
        assert!(incoming[0].pinned);
        assert_eq!(incoming[0].last_launched_ts, 123456);
        assert_eq!(incoming[0].cmdline, "--reuse-window");
    }

    #[test]
    fn test_cleanup_selection_after_apps_deleted_and_job_tracker_gen() {
        let mut g_sel = Some(("vm1".into(), "a1".into()));
        let mut g_multi: HashSet<(String, String)> = [
            ("vm1".into(), "a1".into()),
            ("vm1".into(), "a2".into()),
            ("vm2".into(), "a1".into()),
        ]
        .into_iter()
        .collect();
        let mut ui_st = VmUiState {
            selected_app_alias: Some("a1".into()),
            selected_app_aliases: ["a1".into(), "a2".into()].into_iter().collect(),
            ..Default::default()
        };
        let del: HashSet<String> = ["a1".into()].into_iter().collect();
        cleanup_selection_after_apps_deleted("vm1", &del, &mut g_sel, &mut g_multi, &mut ui_st);
        assert!(g_sel.is_none());
        assert!(!g_multi.contains(&("vm1".into(), "a1".into())));
        assert!(g_multi.contains(&("vm1".into(), "a2".into())));
        assert!(g_multi.contains(&("vm2".into(), "a1".into())));
        assert!(ui_st.selected_app_alias.is_none());
        assert_eq!(ui_st.selected_app_aliases.len(), 1);

        let mut jobs = JobTracker::default();
        let g1 = jobs.next_boot_ip_gen("vm1");
        let g2 = jobs.next_boot_ip_gen("vm1");
        assert!(!jobs.is_current_boot_ip_gen("vm1", g1));
        assert!(jobs.is_current_boot_ip_gen("vm1", g2));
    }

    #[test]
    fn test_escape_layered_resolution() {
        assert_eq!(
            resolve_escape_action(true, true, false, &ActiveTab::AllApps, "q", true, None, None),
            EscAction::CloseLogDrawer
        );
        assert_eq!(
            resolve_escape_action(false, true, false, &ActiveTab::AllApps, "q", true, None, None),
            EscAction::CloseNarrowInspector
        );
        assert_eq!(
            resolve_escape_action(false, false, true, &ActiveTab::AllApps, "q", true, None, None),
            EscAction::BlockedByPopupOrRename
        );
        assert_eq!(
            resolve_escape_action(false, false, false, &ActiveTab::AllApps, "q", true, None, None),
            EscAction::ClearGlobalSearch
        );
        assert_eq!(
            resolve_escape_action(false, false, false, &ActiveTab::AllApps, "", true, None, None),
            EscAction::ExitGlobalMultiSelect
        );
        let vm_st = VmUiState {
            candidate_filter: "wx".into(),
            ..Default::default()
        };
        assert_eq!(
            resolve_escape_action(
                false,
                false,
                false,
                &ActiveTab::Vm("v1".into()),
                "",
                false,
                Some(VmSubView::Discover),
                Some(&vm_st)
            ),
            EscAction::ClearDiscoverFilter("v1".into())
        );
        assert_eq!(
            resolve_escape_action(false, false, false, &ActiveTab::Settings, "", false, None, None),
            EscAction::ReturnAllApps
        );
    }

    #[test]
    fn test_deferred_tray_activation_guard() {
        // 第 1 帧（即使无 DWM 斗篷）绝不抢在 eframe 首帧 ShowWindow 前拉起托盘
        assert!(!should_activate_deferred_tray(1, false, true, false));
        // 斗篷尚未解除时不拉起托盘
        assert!(!should_activate_deferred_tray(2, true, true, false));
        assert!(!should_activate_deferred_tray(3, true, true, false));
        // 主窗口完成首帧显形且已解除斗篷后立即拉起托盘
        assert!(should_activate_deferred_tray(2, false, true, false));
        assert!(should_activate_deferred_tray(3, false, true, false));
        // 已拉起或未开启托盘设置时不重复触发
        assert!(!should_activate_deferred_tray(3, false, true, true));
        assert!(!should_activate_deferred_tray(3, false, false, false));
    }
}
