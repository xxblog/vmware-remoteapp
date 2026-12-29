use crate::i18n::{self, tr, AppLanguage};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::cmp::Ordering as CmpOrdering;
use std::sync::OnceLock;
use uuid::Uuid;

pub const DEFAULT_RDP_PORT: u16 = 3389;
pub const DEFAULT_IDLE_TIMEOUT_MINS: u32 = 15;
pub const MIN_IDLE_TIMEOUT_MINS: u32 = 1;
pub const MAX_IDLE_TIMEOUT_MINS: u32 = 240;
const DEFAULT_WAKE_TIMEOUT_SECS: u32 = 90;
const MIN_WAKE_TIMEOUT_SECS: u32 = 15;
const MAX_WAKE_TIMEOUT_SECS: u32 = 300;
const DEFAULT_PRESET_ID: &str = "balanced";

/// 零堆分配忽略大小写字符串比较（ASCII 走单字节快速路径，非 ASCII 逐字符折叠）
pub fn cmp_str_ignore_case(a: &str, b: &str) -> CmpOrdering {
    if a.is_ascii() && b.is_ascii() {
        for (ba, bb) in a.bytes().zip(b.bytes()) {
            let ord = ba.to_ascii_lowercase().cmp(&bb.to_ascii_lowercase());
            if ord != CmpOrdering::Equal {
                return ord;
            }
        }
        return a.len().cmp(&b.len());
    }
    let mut ia = a.chars().flat_map(|c| c.to_lowercase());
    let mut ib = b.chars().flat_map(|c| c.to_lowercase());
    loop {
        match (ia.next(), ib.next()) {
            (Some(ca), Some(cb)) => {
                let ord = ca.cmp(&cb);
                if ord != CmpOrdering::Equal {
                    return ord;
                }
            }
            (None, None) => return CmpOrdering::Equal,
            (None, Some(_)) => return CmpOrdering::Less,
            (Some(_), None) => return CmpOrdering::Greater,
        }
    }
}

/// 虚拟机实时运行状态（区分运行、挂起、已关机与配置缺失）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VmRunState {
    Running,
    Suspended,
    #[default]
    Stopped,
    Missing,
}

impl VmRunState {
    pub fn is_running(self) -> bool {
        matches!(self, VmRunState::Running)
    }

    pub fn label(self) -> &'static str {
        match self {
            VmRunState::Running => tr("运行中", "Running"),
            VmRunState::Suspended => tr("已挂起", "Suspended"),
            VmRunState::Stopped => tr("已关机", "Stopped"),
            VmRunState::Missing => tr("VMX 文件缺失", "VMX Missing"),
        }
    }
}

/// 持久化工作区 UI 偏好（重启自动恢复导航轨、列表视图、排序方向与上次选中的虚拟机）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiPrefs {
    #[serde(default = "default_true")]
    pub rail_expanded: bool,
    #[serde(default = "default_true")]
    pub is_list_view: bool,
    #[serde(default = "default_true")]
    pub sort_asc: bool,
    #[serde(default)]
    pub active_vm_id: Option<String>,
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            rail_expanded: true,
            is_list_view: true,
            sort_asc: true,
            active_vm_id: None,
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_color_bpp() -> u8 {
    32
}

/// 宿主机统一持久化配置（所有虚拟机互不干扰）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppStore {
    #[serde(default)]
    pub language: AppLanguage,
    #[serde(default)]
    pub custom_vmrun_path: String,
    #[serde(default = "builtin_presets")]
    pub presets: Vec<RdpPreset>,
    #[serde(default)]
    pub vms: Vec<VmRecord>,
    #[serde(default)]
    pub ui_prefs: UiPrefs,
    /// 标记是否已完成首次自动发现，避免清空库后重启再次强制复活
    #[serde(default)]
    pub initial_discovery_done: bool,
    /// 是否开启本机自签证书自动签名 .rdp（消除 RemoteApp 未知发布者安全警告，默认关闭）
    #[serde(default)]
    pub rdp_sign_enabled: bool,
    /// 本机自签证书 SHA-256 指纹（供 TrustedCertThumbprints 使用）
    #[serde(default)]
    pub rdp_sign_sha256: String,
    /// 本机自签证书 SHA-1 指纹（供 rdpsign.exe /sha256 与 TrustedCertThumbprints 校验）
    #[serde(default)]
    pub rdp_sign_sha1: String,
    /// 关闭窗口时最小化到系统托盘并启用托盘速启菜单（默认关闭）
    #[serde(default)]
    pub minimize_to_tray: bool,
    /// 开机自动启动（持久化至配置并同步 HKCU\...\Run 注册表，默认关闭）
    #[serde(default)]
    pub autostart_enabled: bool,
    /// 开机自启时静默进入系统托盘（同时开启系统托盘与开机自启时生效，默认开启）
    #[serde(default = "default_true")]
    pub autostart_silent: bool,
    /// 启动时自动检查 GitHub Releases 新版本（每 24 小时最多检查一次，仅提示不静默下载，默认开启）
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    /// 上次自动检查更新的 Unix 时间戳（秒）
    #[serde(default)]
    pub last_update_check_ts: u64,
    /// 用户主动忽略的新版本号（如 "1.0.4"，手动检查更新仍可显示）
    #[serde(default)]
    pub skipped_update_version: String,
    /// 是否已完成旧桌面快捷方式向固定启动副本的一次性迁移（避免每次冷启动拉起 PowerShell 扫桌面）
    #[serde(default)]
    pub shortcuts_migrated_to_stable: bool,
    /// 启动 RemoteApp 建连后 60 秒内自动补刷虚拟机托盘图标（缓解 QQ/微信等偶发不显示，默认关闭）
    #[serde(default)]
    pub auto_refresh_guest_tray: bool,
}

impl Default for AppStore {
    fn default() -> Self {
        Self {
            language: AppLanguage::Auto,
            custom_vmrun_path: String::new(),
            presets: builtin_presets(),
            vms: Vec::new(),
            ui_prefs: UiPrefs::default(),
            initial_discovery_done: false,
            rdp_sign_enabled: false,
            rdp_sign_sha256: String::new(),
            rdp_sign_sha1: String::new(),
            minimize_to_tray: false,
            autostart_enabled: false,
            autostart_silent: true,
            auto_check_updates: true,
            last_update_check_ts: 0,
            skipped_update_version: String::new(),
            shortcuts_migrated_to_stable: false,
            auto_refresh_guest_tray: false,
        }
    }
}

/// 虚拟机空闲超时后的节能回收动作（默认挂起，保留内存现场不丢失未保存工作）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum IdlePowerAction {
    #[default]
    Suspend,
    Shutdown,
}

/// 单台 VMware 虚拟机完整档案（按 UUID 彻底隔离，密码落盘采用 DPAPI 加密）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VmRecord {
    pub id: String,
    pub name: String,
    pub vmx_path: String,
    pub os_label: String,
    #[serde(default)]
    pub last_ip: String,
    #[serde(default = "default_rdp_port")]
    pub rdp_port: u16,
    #[serde(default)]
    pub username: String,
    /// 运行时内存明文密码（绝不直接序列化落盘）
    #[serde(skip)]
    pub password: String,
    /// 磁盘持久化 DPAPI 加密密文
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password_enc: Option<String>,
    #[serde(default = "default_true")]
    pub auto_inject_rdp_cred: bool,
    #[serde(default = "default_true")]
    pub headless_wake: bool,
    #[serde(default = "default_wake_timeout")]
    pub wake_timeout_secs: u32,
    /// 空闲无活动会话超时后自动回收（挂起或关机，默认关闭）
    #[serde(default)]
    pub idle_auto_power: bool,
    /// 空闲等待分钟数（1~240，默认 15 分钟）
    #[serde(default = "default_idle_timeout_mins")]
    pub idle_timeout_mins: u32,
    /// 空闲到期执行动作（默认挂起）
    #[serde(default)]
    pub idle_power_action: IdlePowerAction,
    #[serde(default = "default_preset_id")]
    pub preset_id: String,
    /// 自定义左侧导航栏图标文字（留空按名称自动提取简短标识）
    #[serde(default)]
    pub badge_text: String,
    /// 自定义图标背景色（如 "#4F5BD5"，留空自动按 ID 分配配色）
    #[serde(default)]
    pub badge_color: String,
    /// 是否设置了自定义图标图片（独立 PNG 存在 vms/<id>/icons/vm_badge.png）
    #[serde(default)]
    pub badge_has_image: bool,
    #[serde(default)]
    pub published_apps: Vec<PublishedApp>,
}

fn default_rdp_port() -> u16 {
    DEFAULT_RDP_PORT
}

fn default_wake_timeout() -> u32 {
    DEFAULT_WAKE_TIMEOUT_SECS
}

fn default_idle_timeout_mins() -> u32 {
    DEFAULT_IDLE_TIMEOUT_MINS
}

fn default_preset_id() -> String {
    DEFAULT_PRESET_ID.to_string()
}

impl VmRecord {
    pub fn from_vmx(name: String, vmx_path: String, os_label: String) -> Self {
        let preset_id = if os_label.to_ascii_lowercase().contains('7') {
            "win7_fast".to_string()
        } else {
            default_preset_id()
        };
        Self {
            id: Uuid::new_v4().to_string(),
            name,
            vmx_path,
            os_label,
            last_ip: String::new(),
            rdp_port: default_rdp_port(),
            username: String::new(),
            password: String::new(),
            password_enc: None,
            auto_inject_rdp_cred: true,
            headless_wake: true,
            wake_timeout_secs: default_wake_timeout(),
            idle_auto_power: false,
            idle_timeout_mins: default_idle_timeout_mins(),
            idle_power_action: IdlePowerAction::Suspend,
            preset_id,
            badge_text: String::new(),
            badge_color: String::new(),
            badge_has_image: false,
            published_apps: Vec::new(),
        }
    }

    pub fn effective_wake_timeout_secs(&self) -> u32 {
        self.wake_timeout_secs
            .clamp(MIN_WAKE_TIMEOUT_SECS, MAX_WAKE_TIMEOUT_SECS)
    }

    pub fn effective_idle_timeout_mins(&self) -> u32 {
        self.idle_timeout_mins
            .clamp(MIN_IDLE_TIMEOUT_MINS, MAX_IDLE_TIMEOUT_MINS)
    }
}

/// 左侧虚拟机图标预设色板（克制低饱和度暗系语义色，与深邃曜石主题自然融合）
pub const VM_BADGE_PALETTE: &[&str] = &[
    "#6B78D6", // 雾霾靛紫
    "#3B9B90", // 鼠尾草青
    "#C28B46", // 暖砂琥珀
    "#C25D70", // 烟熏玫瑰
    "#4B89B8", // 静谧海蓝
    "#8E6BC9", // 淡暮紫罗兰
    "#4E9A6F", // 松林暗绿
    "#C0704A", // 陶土暖棕
    "#B36494", // 暮霭梅红
    "#5E7D94", // 铅灰钢蓝
];

/// 解析 `#RRGGBB` 十六进制颜色字符串
pub fn parse_hex_rgb(raw: &str) -> Option<(u8, u8, u8)> {
    let s = raw.trim().trim_start_matches('#');
    if s.len() != 6 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&s[0..2], 16).ok()?;
    let g = u8::from_str_radix(&s[2..4], 16).ok()?;
    let b = u8::from_str_radix(&s[4..6], 16).ok()?;
    Some((r, g, b))
}

/// 纯确定性挑选互不重复色板项（可供单测注入 salt 复现，零堆临时 Vec<String> 分配）
fn pick_distinct_vm_badge_color_with_salt(
    existing_colors: &[String],
    seed: &str,
    salt: u64,
) -> String {
    let mut unused: [&str; 10] = [""; 10];
    let mut unused_len = 0usize;
    for &palette_color in VM_BADGE_PALETTE {
        let is_used = existing_colors.iter().any(|c| {
            let trimmed = c.trim();
            !trimmed.is_empty() && trimmed.eq_ignore_ascii_case(palette_color)
        });
        if !is_used {
            unused[unused_len] = palette_color;
            unused_len += 1;
        }
    }
    let pool: &[&str] = if unused_len == 0 {
        VM_BADGE_PALETTE
    } else {
        &unused[..unused_len]
    };
    let mut h: u64 = 14695981039346656037 ^ salt.wrapping_mul(2654435761);
    for b in seed.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(1099511628211);
    }
    pool[(h as usize) % pool.len()].to_string()
}

/// 为新虚拟机挑选互不重复的随机色（优先从未被现有虚拟机使用的色板项里随机挑选）
pub fn pick_distinct_vm_badge_color(existing_colors: &[String], seed: &str) -> String {
    pick_distinct_vm_badge_color_with_salt(existing_colors, seed, now_unix_secs())
}

fn os_short_code(lower: &str) -> Option<&'static str> {
    if lower.contains("11") {
        Some("W11")
    } else if lower.contains("10") {
        Some("W10")
    } else if lower.contains("server") || lower.contains("srv") {
        Some("SRV")
    } else if lower.contains('8') {
        Some("W8")
    } else if lower.contains('7') {
        Some("W7")
    } else {
        None
    }
}

/// 读取虚拟机生效的图标底色 RGB（优先自定义色，回退按 ID 哈希色板）
pub fn effective_vm_badge_rgb(vm: &VmRecord) -> (u8, u8, u8) {
    if let Some(rgb) = parse_hex_rgb(&vm.badge_color) {
        return rgb;
    }
    let mut h: usize = 5381;
    for b in vm.id.bytes() {
        h = h.wrapping_mul(33).wrapping_add(b as usize);
    }
    parse_hex_rgb(VM_BADGE_PALETTE[h % VM_BADGE_PALETTE.len()]).unwrap_or((79, 91, 213))
}

/// 按拆分字段读取虚拟机生效的图标文字（供弹窗实时预览免克隆整份 `VmRecord`）
pub fn effective_vm_badge_text_parts(badge_text: &str, name: &str, os_label: &str) -> String {
    let custom = badge_text.trim();
    if !custom.is_empty() {
        return custom.chars().take(4).collect();
    }
    let trimmed = name.trim();
    if !trimmed.is_empty() {
        // 若名称本身就是以 "windows ..." 开头（如自动扫描的 "Windows 10 Enterprise..."），简写为系统代号
        if trimmed.len() >= 7 && trimmed.as_bytes()[..7].eq_ignore_ascii_case(b"windows") {
            let low = trimmed.to_ascii_lowercase();
            if let Some(code) = os_short_code(&low) {
                return code.into();
            }
        }
        // 仅采样前 5 个非空白字符即可无 Vec<char> 分配地精确判定 ASCII 长度与全字母数字约束
        let mut buf = ['\0'; 5];
        let mut count = 0usize;
        for ch in trimmed.chars().filter(|c| !c.is_whitespace()) {
            if count < buf.len() {
                buf[count] = ch;
                count += 1;
            } else {
                count = 6;
                break;
            }
        }
        if count > 0 {
            if buf[0].is_ascii() {
                let take_n = if count <= 4
                    && buf[..count].iter().all(|c| c.is_ascii_alphanumeric())
                {
                    count
                } else {
                    count.min(3)
                };
                let mut out = String::with_capacity(take_n);
                for &ch in &buf[..take_n] {
                    out.push(ch.to_ascii_uppercase());
                }
                return out;
            } else {
                let take_n = count.min(2);
                let mut out = String::with_capacity(take_n * 4);
                for &ch in &buf[..take_n] {
                    out.push(ch);
                }
                return out;
            }
        }
    }
    os_short_code(&os_label.to_ascii_lowercase())
        .unwrap_or("VM")
        .into()
}

/// 读取虚拟机生效的图标文字（优先用户自定义文字，其次从名称提取高辨识短标，最后回退系统缩写）
pub fn effective_vm_badge_text(vm: &VmRecord) -> String {
    effective_vm_badge_text_parts(&vm.badge_text, &vm.name, &vm.os_label)
}

/// 虚拟机中已发布的 RemoteApp（图标已拆出为本地 PNG/ICO 文件，不再膨胀 store.json）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublishedApp {
    pub alias: String,
    pub name: String,
    pub path: String,
    /// 仅用于后台任务与虚拟机同步回传新提取的图标，落盘前会自动转存独立 PNG/ICO 文件并清空
    #[serde(default, skip_serializing)]
    pub icon_png_b64: Option<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub last_launched_ts: u64,
    #[serde(default)]
    pub cmdline: String,
}

/// 通过 VMware Tools 免客户端扫描出的虚拟机内候选软件
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GuestCandidateApp {
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub cmdline: String,
    #[serde(default)]
    pub icon_png_b64: Option<String>,
}

/// 扫描候选软件结果（含是否达到上限的截断标识）
#[derive(Debug, Clone, Default)]
pub struct CandidateScanResult {
    pub items: Vec<GuestCandidateApp>,
    pub truncated: bool,
}

/// 虚拟机环境体检单项
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthItem {
    pub key: String,
    pub title: String,
    pub level: String,
    pub detail: String,
}

/// 宿主机本地磁盘映射安全策略（最小权限原则：默认关闭，支持按盘符精准隔离）
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum DriveRedirectMode {
    #[default]
    Off,
    Selected,
    All,
}

/// 远程音频输出策略
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum AudioOutputMode {
    #[default]
    Local,
    Remote,
    Mute,
}

/// Windows 组合键（Win / Alt+Tab）生效位置
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum KeyboardHookMode {
    Local,
    Remote,
    #[default]
    FullScreenOnly,
}

/// 网络与带宽优化模式
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum ConnectionProfile {
    Auto,
    #[default]
    Lan,
    LowBandwidth,
}

/// 服务器证书身份校验级别（对应 mstsc authentication level）
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum AuthLevelMode {
    #[default]
    NoWarn,
    Warn,
    Strict,
}

/// 智能护栏提醒级别
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardrailLevel {
    Danger,
    Warn,
    Tip,
}

/// 预设配置实时安全与体验护栏提醒
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetGuardrail {
    pub level: GuardrailLevel,
    pub message: Cow<'static, str>,
    pub quick_fix_disable_all_drives: bool,
}

fn default_desktop_width() -> u16 {
    1600
}

fn default_desktop_height() -> u16 {
    900
}

fn parse_drive_flags(raw: &str) -> [bool; 26] {
    let mut flags = [false; 26];
    for ch in raw.chars() {
        let up = ch.to_ascii_uppercase();
        if up.is_ascii_uppercase() {
            flags[(up as u8 - b'A') as usize] = true;
        }
    }
    flags
}

/// 规范化磁盘映射盘符字符串（提取 A-Z 去重排序，输出 `D:;E:;` 官方格式）
fn normalize_drive_letters(raw: &str) -> String {
    let flags = parse_drive_flags(raw);
    let mut out = String::new();
    for (idx, &on) in flags.iter().enumerate() {
        if on {
            out.push((b'A' + idx as u8) as char);
            out.push_str(":;");
        }
    }
    out
}

/// 校验并清理专家附加 `.rdp` 原生行：
/// - 忽略空行与 `#` / `//` 注释；
/// - 验证 `<key>:<i|s|b>:<value>` 语法；
/// - 拦截可能破坏寻址或数字签名的核心保留键。
pub fn sanitize_custom_rdp_lines(raw: &str) -> (Vec<String>, Vec<String>) {
    const RESERVED_KEYS: &[&str] = &[
        "full address",
        "alternate full address",
        "server port",
        "remoteapplicationmode",
        "remoteapplicationprogram",
        "remoteapplicationname",
        "alternate shell",
        "signscope",
        "signature",
    ];
    let mut valid = Vec::new();
    let mut warnings = Vec::new();
    for (idx, line) in raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("//") {
            continue;
        }
        let mut parts = trimmed.splitn(3, ':');
        let key = parts.next().unwrap_or("").trim();
        let kind = parts.next().unwrap_or("").trim();
        let val = parts.next();
        if key.is_empty() || !matches!(kind, "i" | "s" | "b") || val.is_none() {
            warnings.push(if i18n::is_en() {
                format!(
                    "Custom RDP line {} is invalid (expected key:i:1 or key:s:val): {}",
                    idx + 1,
                    trimmed
                )
            } else {
                format!(
                    "附加参数第 {} 行格式无效（需形如 key:i:1 或 key:s:val）：{}",
                    idx + 1,
                    trimmed
                )
            });
            continue;
        }
        let key_low = key.to_ascii_lowercase();
        if RESERVED_KEYS.contains(&key_low.as_str()) {
            warnings.push(if i18n::is_en() {
                format!(
                    "Custom RDP line {} uses reserved key '{}', ignored to protect connection/signing",
                    idx + 1,
                    key
                )
            } else {
                format!(
                    "附加参数第 {} 行包含核心保留字段「{}」，已自动忽略以防破坏连接或数字签名",
                    idx + 1,
                    key
                )
            });
            continue;
        }
        valid.push(format!("{}:{}:{}", key, kind, val.unwrap_or("")));
    }
    (valid, warnings)
}

/// 开箱即用的 RDP 体验预设（三层渐进参数体系）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RdpPreset {
    pub id: String,
    pub name: String,
    pub summary: String,

    // --- 第一层：常用体验 ---
    pub clipboard: bool,
    #[serde(default)]
    pub drive_mode: DriveRedirectMode,
    #[serde(default)]
    pub drive_letters: String,
    #[serde(default)]
    pub audio_mode: AudioOutputMode,
    pub multimon: bool,
    pub hidpi_dynamic: bool,

    // --- 第二层：外设与交互 ---
    pub printers: bool,
    pub microphone: bool,
    #[serde(default)]
    pub smartcards: bool,
    #[serde(default)]
    pub usb_pnp: bool,
    #[serde(default)]
    pub camera: bool,
    #[serde(default)]
    pub keyboard_hook: KeyboardHookMode,
    #[serde(default = "default_true")]
    pub desktop_fullscreen: bool,
    #[serde(default = "default_desktop_width")]
    pub desktop_width: u16,
    #[serde(default = "default_desktop_height")]
    pub desktop_height: u16,
    #[serde(default = "default_true")]
    pub smart_sizing: bool,

    // --- 第三层：画质、网络与专家调优 ---
    pub font_smoothing: bool,
    #[serde(default = "default_color_bpp")]
    pub color_bpp: u8,
    #[serde(default = "default_true")]
    pub desktop_composition: bool,
    #[serde(default = "default_true")]
    pub full_window_drag: bool,
    #[serde(default)]
    pub menu_anims: bool,
    #[serde(default = "default_true")]
    pub bitmap_cache: bool,
    #[serde(default = "default_true")]
    pub video_playback: bool,
    #[serde(default)]
    pub connection_profile: ConnectionProfile,
    pub compression: bool,
    #[serde(default = "default_true")]
    pub auto_reconnect: bool,
    pub prompt_cred: bool,
    #[serde(default)]
    pub auth_level: AuthLevelMode,
    #[serde(default = "default_true")]
    pub enable_credssp: bool,
    pub win7_caps_bypass: bool,
    #[serde(default)]
    pub custom_rdp_lines: String,
}

impl RdpPreset {
    pub fn normalized_drive_letters(&self) -> String {
        normalize_drive_letters(&self.drive_letters)
    }

    pub fn has_drive_letter(&self, ch: char) -> bool {
        let up = ch.to_ascii_uppercase();
        self.drive_letters
            .chars()
            .any(|c| c.to_ascii_uppercase() == up)
    }

    pub fn toggle_drive_letter(&mut self, ch: char) {
        let up = ch.to_ascii_uppercase();
        if !up.is_ascii_uppercase() {
            return;
        }
        let mut flags = parse_drive_flags(&self.drive_letters);
        let idx = (up as u8 - b'A') as usize;
        flags[idx] = !flags[idx];
        let mut out = String::new();
        for (i, &on) in flags.iter().enumerate() {
            if on {
                if !out.is_empty() {
                    out.push(';');
                }
                out.push((b'A' + i as u8) as char);
                out.push(':');
            }
        }
        self.drive_letters = out;
    }

    pub fn normalized_color_bpp(&self) -> u8 {
        match self.color_bpp {
            16 => 16,
            24 => 24,
            _ => 32,
        }
    }

    /// 是否开启了涉及宿主机文件/硬件权限的高敏外设映射
    pub fn has_elevated_permissions(&self) -> bool {
        self.drive_mode != DriveRedirectMode::Off
            || self.microphone
            || self.printers
            || self.smartcards
            || self.usb_pnp
            || self.camera
    }

    /// 实时生成安全约束与体验冲突提醒列表
    pub fn collect_guardrails(&self) -> Vec<PresetGuardrail> {
        let mut out = Vec::new();
        match self.drive_mode {
            DriveRedirectMode::All => out.push(PresetGuardrail {
                level: GuardrailLevel::Warn,
                message: Cow::Borrowed(tr(
                    "已共享宿主机全部磁盘，虚拟机内程序可读写任意盘符，建议关闭或改用「指定盘符」。",
                    "All host drives are shared; guest apps can read/write any drive. Disable or restrict to selected letters.",
                )),
                quick_fix_disable_all_drives: true,
            }),
            DriveRedirectMode::Selected => {
                if self.normalized_drive_letters().is_empty() {
                    out.push(PresetGuardrail {
                        level: GuardrailLevel::Warn,
                        message: Cow::Borrowed(tr(
                            "已选「指定盘符」，请勾选至少一个盘符（如 D:）。",
                            "Selected drives mode is active—please check at least one drive letter (e.g. D:).",
                        )),
                        quick_fix_disable_all_drives: false,
                    });
                }
            }
            DriveRedirectMode::Off => {}
        }

        if !self.enable_credssp {
            out.push(PresetGuardrail {
                level: GuardrailLevel::Danger,
                message: Cow::Borrowed(tr(
                    "已关闭 NLA 加密登录，连接安全性会下降，仅建议排查极旧系统登录失败时临时关闭。",
                    "NLA (CredSSP) is disabled, lowering connection security. Only disable temporarily for legacy guests.",
                )),
                quick_fix_disable_all_drives: false,
            });
        }

        if self.usb_pnp || self.camera || self.smartcards {
            out.push(PresetGuardrail {
                level: GuardrailLevel::Warn,
                message: Cow::Borrowed(tr(
                    "已开放高隐私硬件透传（USB / 摄像头 / 智能卡），请确保虚拟机环境可信。",
                    "Sensitive hardware passthrough (USB / Camera / Smart Card) is enabled. Ensure the guest VM is trusted.",
                )),
                quick_fix_disable_all_drives: false,
            });
        }

        if self.auth_level == AuthLevelMode::Strict {
            out.push(PresetGuardrail {
                level: GuardrailLevel::Warn,
                message: Cow::Borrowed(tr(
                    "证书校验设为「严格阻止」时，本地自签证书虚拟机可能会被直接拒绝连接。",
                    "Strict certificate verification may reject local VMs using self-signed RDP certificates.",
                )),
                quick_fix_disable_all_drives: false,
            });
        }

        if self.prompt_cred {
            out.push(PresetGuardrail {
                level: GuardrailLevel::Tip,
                message: Cow::Borrowed(tr(
                    "开启「每次问密码」将覆盖单台虚拟机设置中的免密自动登录。",
                    "Always prompting for credentials overrides per-VM auto-login.",
                )),
                quick_fix_disable_all_drives: false,
            });
        }

        if self.normalized_color_bpp() == 16 && self.hidpi_dynamic {
            out.push(PresetGuardrail {
                level: GuardrailLevel::Tip,
                message: Cow::Borrowed(tr(
                    "16 位色深搭配高分屏易出现色带断层，建议高分屏使用 32 位。",
                    "16-bit color may show banding on HiDPI displays; 32-bit is recommended.",
                )),
                quick_fix_disable_all_drives: false,
            });
        }

        let (_, warns) = sanitize_custom_rdp_lines(&self.custom_rdp_lines);
        for w in warns.into_iter().take(2) {
            out.push(PresetGuardrail {
                level: GuardrailLevel::Warn,
                message: Cow::Owned(w),
                quick_fix_disable_all_drives: false,
            });
        }

        out
    }
}

impl Default for RdpPreset {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            summary: String::new(),
            clipboard: true,
            drive_mode: DriveRedirectMode::Off,
            drive_letters: String::new(),
            audio_mode: AudioOutputMode::Local,
            multimon: true,
            hidpi_dynamic: true,
            printers: false,
            microphone: false,
            smartcards: false,
            usb_pnp: false,
            camera: false,
            keyboard_hook: KeyboardHookMode::FullScreenOnly,
            desktop_fullscreen: true,
            desktop_width: default_desktop_width(),
            desktop_height: default_desktop_height(),
            smart_sizing: true,
            font_smoothing: true,
            color_bpp: default_color_bpp(),
            desktop_composition: true,
            full_window_drag: true,
            menu_anims: false,
            bitmap_cache: true,
            video_playback: true,
            connection_profile: ConnectionProfile::Lan,
            compression: true,
            auto_reconnect: true,
            prompt_cred: false,
            auth_level: AuthLevelMode::NoWarn,
            enable_credssp: true,
            win7_caps_bypass: true,
            custom_rdp_lines: String::new(),
        }
    }
}

pub fn is_builtin_preset_id(id: &str) -> bool {
    matches!(id, "balanced" | "hidpi" | "full_io" | "win7_fast")
}

/// 进程级只读内置预设缓存（热渲染路径免重复构造 4 套完整结构体）
pub fn builtin_presets_ref() -> &'static [RdpPreset] {
    static BUILTINS: OnceLock<Vec<RdpPreset>> = OnceLock::new();
    BUILTINS.get_or_init(|| {
        vec![
            RdpPreset {
                id: "balanced".into(),
                name: "默认".into(),
                summary: "默认推荐：不共享本地磁盘，兼顾清晰度与流畅度".into(),
                ..RdpPreset::default()
            },
            RdpPreset {
                id: "hidpi".into(),
                name: "高分屏（2K/4K）".into(),
                summary: "适合 2K/4K 屏幕：32 位色不压缩、字体平滑与视频加速，不共享本地磁盘"
                    .into(),
                desktop_width: 1920,
                desktop_height: 1080,
                menu_anims: true,
                compression: false,
                ..RdpPreset::default()
            },
            RdpPreset {
                id: "full_io".into(),
                name: "共享磁盘与外设".into(),
                summary: "共享本机磁盘、打印机与麦克风，适合信任的办公虚拟机（可改仅共享指定盘符）"
                    .into(),
                drive_mode: DriveRedirectMode::All,
                printers: true,
                microphone: true,
                ..RdpPreset::default()
            },
            RdpPreset {
                id: "win7_fast".into(),
                name: "轻量（兼容 Win7）".into(),
                summary: "关闭外设共享，使用 16 位色、数据压缩与 Win7 兼容模式，更省内存与 CPU"
                    .into(),
                audio_mode: AudioOutputMode::Mute,
                multimon: false,
                hidpi_dynamic: false,
                keyboard_hook: KeyboardHookMode::Local,
                desktop_fullscreen: false,
                desktop_width: 1280,
                desktop_height: 720,
                font_smoothing: false,
                color_bpp: 16,
                desktop_composition: false,
                full_window_drag: false,
                video_playback: false,
                connection_profile: ConnectionProfile::LowBandwidth,
                ..RdpPreset::default()
            },
        ]
    })
}

pub fn builtin_presets() -> Vec<RdpPreset> {
    builtin_presets_ref().to_vec()
}

/// 兼容升级：将老版本 `store.json` 中尚未被用户自定义改名的旧内置预设名称与简介平滑迁移到新版表述
pub fn migrate_legacy_builtin_preset_labels(presets: &mut [RdpPreset]) {
    let factory = builtin_presets_ref();
    for preset in presets.iter_mut() {
        let Some(def) = factory.iter().find(|f| f.id == preset.id) else {
            continue;
        };
        let is_legacy_name = match preset.id.as_str() {
            "balanced" => matches!(preset.name.as_str(), "均衡日常" | "Balanced"),
            "hidpi" => matches!(preset.name.as_str(), "4K 极清" | "4K Ultra Sharp"),
            "full_io" => matches!(preset.name.as_str(), "办公外设协作" | "Office Peripherals"),
            "win7_fast" => matches!(preset.name.as_str(), "Win7 / 极速轻量" | "Win7 / Lightweight"),
            _ => false,
        };
        if is_legacy_name {
            preset.name = def.name.clone();
        }
        let is_legacy_summary = match preset.id.as_str() {
            "balanced" => preset.summary == "日常推荐：默认不共享本地磁盘，兼顾清晰度与流畅度",
            "hidpi" => preset.summary == "无压缩真彩画质 + 字体平滑 + 视频加速，默认不共享本地磁盘",
            "full_io" => {
                preset.summary
                    == "可信办公环境：同时开启本地磁盘、打印机与麦克风（可改仅共享指定盘符）"
            }
            "win7_fast" => {
                preset.summary
                    == "零外设透传、低带宽强压缩、16 位色与 Win7 兼容跳过，最省内存与 CPU 资源"
            }
            _ => false,
        };
        if is_legacy_summary {
            preset.summary = def.summary.clone();
        }
    }
}

/// FNV-1a 32-bit 稳定短哈希（供纯中文名生成稳定 ASCII 别名）
fn fnv1a_hex(raw: &str) -> String {
    let mut h: u32 = 0x811c_9dc5;
    for b in raw.as_bytes() {
        h ^= *b as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    format!("{:08x}", h)
}

/// 生成跨版本 mstsc 与 PowerShell 注册表绝对安全的纯 ASCII 别名
pub fn sanitize_alias(raw: &str) -> String {
    let mut out = String::new();
    let mut last_sep = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            last_sep = false;
        } else if (ch == '_' || ch == '-' || ch == ' ') && !out.is_empty() && !last_sep {
            out.push('_');
            last_sep = true;
        }
    }
    let trimmed = out.trim_matches('_').to_string();
    if trimmed.is_empty() {
        format!("App_{}", fnv1a_hex(raw))
    } else if trimmed.len() > 48 {
        trimmed[..48].trim_end_matches('_').to_string()
    } else {
        trimmed
    }
}

/// 保证同虚拟机内别名绝对唯一，防止同名/符号过滤后重名（如 C++ 与 C#）静默覆盖
pub fn unique_alias(existing: &[PublishedApp], raw_name: &str) -> String {
    let base = sanitize_alias(raw_name);
    let exists = |cand: &str| existing.iter().any(|a| a.alias.eq_ignore_ascii_case(cand));
    if !exists(&base) {
        return base;
    }
    for n in 2..=9999 {
        let cand = format!("{}_{}", base, n);
        if !exists(&cand) {
            return cand;
        }
    }
    format!("{}_{}", base, &Uuid::new_v4().to_string()[..6])
}

/// 校验注册表别名安全性（禁止路径穿越、Windows 盘符/保留字符、控制字符与 PowerShell/RDP 注入字符）
pub fn is_safe_alias(alias: &str) -> bool {
    if alias.is_empty()
        || alias.len() > 128
        || alias == "."
        || alias == ".."
        || alias.contains("..")
        || alias.starts_with([' ', '.'])
        || alias.ends_with([' ', '.'])
    {
        return false;
    }
    if alias.chars().any(|c| {
        c.is_control()
            || matches!(
                c,
                '\\' | '/' | ':' | '*' | '?' | '<' | '>' | '$' | '`' | '"' | '\'' | ';' | '|' | '&'
            )
    }) {
        return false;
    }
    let upper = alias.to_ascii_uppercase();
    let stem = upper.split('.').next().unwrap_or("");
    !matches!(
        stem,
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

pub fn now_unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_and_unique_alias() {
        assert_eq!(sanitize_alias("VS Code"), "VS_Code");
        assert_eq!(sanitize_alias("C++"), "C");
        assert_eq!(sanitize_alias("C#"), "C");
        // 纯中文生成稳定 ASCII 哈希别名，不随机波动
        let wx1 = sanitize_alias("微信");
        let wx2 = sanitize_alias("微信");
        assert_eq!(wx1, wx2);
        assert!(wx1.starts_with("App_"));
        assert!(wx1.is_ascii());

        let existing = vec![PublishedApp {
            alias: "C".into(),
            name: "C++".into(),
            path: r"C:\cpp.exe".into(),
            icon_png_b64: None,
            pinned: false,
            last_launched_ts: 0,
            cmdline: String::new(),
        }];
        assert_eq!(unique_alias(&existing, "C#"), "C_2");
    }

    #[test]
    fn test_is_safe_alias() {
        assert!(is_safe_alias("VS_Code_2"));
        assert!(is_safe_alias("_full_desktop"));
        assert!(is_safe_alias("微信")); // 允许旧注册表已有合法中文键读取，但不允许注入字符
        assert!(!is_safe_alias(""));
        assert!(!is_safe_alias("."));
        assert!(!is_safe_alias(".."));
        assert!(!is_safe_alias(r"..\Other"));
        assert!(!is_safe_alias("../../../../Users/Public/x"));
        assert!(!is_safe_alias("C:evil"));
        assert!(!is_safe_alias("foo:bar"));
        assert!(!is_safe_alias("app\r\ndrivestoredirect:s:*"));
        assert!(!is_safe_alias("app$(whoami)"));
        assert!(!is_safe_alias("a\"b"));
        assert!(!is_safe_alias("bad."));
        assert!(!is_safe_alias("CON"));
    }

    #[test]
    fn test_cmp_str_ignore_case() {
        assert_eq!(cmp_str_ignore_case("abc", "ABC"), CmpOrdering::Equal);
        assert_eq!(cmp_str_ignore_case("App", "beta"), CmpOrdering::Less);
        assert_eq!(cmp_str_ignore_case("微信", "微信"), CmpOrdering::Equal);
    }

    #[test]
    fn test_effective_timeout_and_builtin_presets() {
        let mut vm = VmRecord::from_vmx("W7".into(), r"C:\W7.vmx".into(), "Win7".into());
        assert_eq!(vm.preset_id, "win7_fast");
        vm.wake_timeout_secs = 5;
        assert_eq!(vm.effective_wake_timeout_secs(), 15);
        vm.wake_timeout_secs = 999;
        assert_eq!(vm.effective_wake_timeout_secs(), 300);
        assert!(is_builtin_preset_id("balanced"));
        assert!(!is_builtin_preset_id("custom_abc"));

        // 安全默认：均衡日常与 4K 极清默认关闭宿主机磁盘映射
        let presets = builtin_presets();
        assert_eq!(presets[0].drive_mode, DriveRedirectMode::Off);
        assert_eq!(presets[1].drive_mode, DriveRedirectMode::Off);
        assert_eq!(presets[2].drive_mode, DriveRedirectMode::All);
        assert_eq!(presets[3].drive_mode, DriveRedirectMode::Off);
    }

    #[test]
    fn test_rdp_preset_safety_defaults_and_guardrails() {
        assert_eq!(normalize_drive_letters("e, d: D; f"), "D:;E:;F:;");
        assert_eq!(normalize_drive_letters("123!@#"), "");

        let mut p = builtin_presets().remove(0);
        assert!(p.collect_guardrails().is_empty(), "安全默认预设不应触发风险警告");

        p.drive_mode = DriveRedirectMode::Selected;
        assert!(
            !p.collect_guardrails().is_empty(),
            "选了指定盘符但为空时应提示"
        );
        p.toggle_drive_letter('d');
        p.toggle_drive_letter('e');
        assert_eq!(p.normalized_drive_letters(), "D:;E:;");
        assert!(p.collect_guardrails().is_empty());

        p.drive_mode = DriveRedirectMode::All;
        p.enable_credssp = false;
        let guards = p.collect_guardrails();
        assert!(guards.iter().any(|g| g.quick_fix_disable_all_drives));
        assert!(guards.iter().any(|g| g.level == GuardrailLevel::Danger));

        let (valid, warns) = sanitize_custom_rdp_lines(
            "# 注释\nvideoplaybackmode:i:1\nfull address:s:evil\nbad_line_without_type\nselectedmonitors:s:0,1\n",
        );
        assert_eq!(
            valid,
            vec!["videoplaybackmode:i:1", "selectedmonitors:s:0,1"]
        );
        assert_eq!(warns.len(), 2);
    }

    #[test]
    fn test_vm_badge_distinct_color_and_text() {
        assert_eq!(parse_hex_rgb("#4F5BD5"), Some((0x4F, 0x5B, 0xD5)));
        assert_eq!(parse_hex_rgb("invalid"), None);

        let mut used = Vec::new();
        for i in 0..VM_BADGE_PALETTE.len() {
            let c = pick_distinct_vm_badge_color(&used, &format!("vm-{}", i));
            assert!(!used.contains(&c), "色板尚未耗尽前不应分配重复颜色");
            used.push(c);
        }

        let mut vm1 = VmRecord::from_vmx("pc01".into(), r"D:\pc01.vmx".into(), "Win10".into());
        let vm2 = VmRecord::from_vmx(
            "Windows 10 Enterprise LTSC".into(),
            r"D:\w10.vmx".into(),
            "Win10".into(),
        );
        assert_eq!(effective_vm_badge_text(&vm1), "PC01");
        assert_eq!(effective_vm_badge_text(&vm2), "W10");
        vm1.badge_text = "办公".into();
        assert_eq!(effective_vm_badge_text(&vm1), "办公");
    }

    #[test]
    fn test_minimal_store_deserialization_defaults() {
        let minimal_json = r#"{"vms":[]}"#;
        let parsed: AppStore =
            serde_json::from_str(minimal_json).expect("精简 JSON 应正确应用默认值");
        assert_eq!(parsed.language, AppLanguage::Auto);
        assert!(parsed.ui_prefs.rail_expanded);
        assert!(!parsed.minimize_to_tray);
        assert!(!parsed.autostart_enabled);
        assert!(parsed.autostart_silent);
        assert!(!parsed.auto_refresh_guest_tray);
    }

    #[test]
    fn test_elevated_permissions_and_drive_toggle() {
        let mut p = builtin_presets_ref()[0].clone();
        assert!(!p.has_elevated_permissions());
        p.camera = true;
        assert!(p.has_elevated_permissions());
        p.camera = false;
        p.drive_mode = DriveRedirectMode::Selected;
        assert!(p.has_elevated_permissions());

        p.toggle_drive_letter('e');
        p.toggle_drive_letter('d');
        assert_eq!(p.drive_letters, "D:;E:");
        assert!(p.has_drive_letter('D'));
        assert!(p.has_drive_letter('e'));
        p.toggle_drive_letter('D');
        assert_eq!(p.drive_letters, "E:");
        p.toggle_drive_letter('1'); // 非字母被忽略
        assert_eq!(p.drive_letters, "E:");
    }

    #[test]
    fn test_vm_badge_text_edge_cases_and_deterministic_color() {
        let zh_vm = VmRecord::from_vmx("财务办公机".into(), r"D:\a.vmx".into(), "Win10".into());
        assert_eq!(effective_vm_badge_text(&zh_vm), "财务");

        let long_ascii = VmRecord::from_vmx("DevServer01".into(), r"D:\b.vmx".into(), "Win11".into());
        assert_eq!(effective_vm_badge_text(&long_ascii), "DEV");

        let with_dash = VmRecord::from_vmx("a-b".into(), r"D:\c.vmx".into(), "Win10".into());
        assert_eq!(effective_vm_badge_text(&with_dash), "A-B");

        let empty_name = VmRecord::from_vmx("   ".into(), r"D:\d.vmx".into(), "Windows Server 2022".into());
        assert_eq!(effective_vm_badge_text(&empty_name), "SRV");

        let win8_empty = VmRecord::from_vmx("".into(), r"D:\f.vmx".into(), "Win8.1".into());
        assert_eq!(effective_vm_badge_text(&win8_empty), "W8");

        let unknown_os = VmRecord::from_vmx("".into(), r"D:\e.vmx".into(), "Other".into());
        assert_eq!(effective_vm_badge_text(&unknown_os), "VM");

        let c1 = pick_distinct_vm_badge_color_with_salt(&[], "seed-a", 42);
        let c2 = pick_distinct_vm_badge_color_with_salt(&[], "seed-a", 42);
        assert_eq!(c1, c2);
        assert!(VM_BADGE_PALETTE.contains(&c1.as_str()));
    }

    #[test]
    fn test_builtin_presets_ref_exact_values() {
        let builtins = builtin_presets_ref();
        assert_eq!(builtins.len(), 4);
        assert_eq!(builtins[1].desktop_width, 1920);
        assert!(!builtins[1].compression);
        assert!(builtins[1].menu_anims);
        assert!(
            builtins[2].printers
                && builtins[2].microphone
                && builtins[2].drive_mode == DriveRedirectMode::All
        );
        assert_eq!(builtins[3].normalized_color_bpp(), 16);
        assert_eq!(builtins[3].audio_mode, AudioOutputMode::Mute);
        assert_eq!(builtins[3].connection_profile, ConnectionProfile::LowBandwidth);
        assert!(!builtins[3].desktop_fullscreen);
    }

    #[test]
    fn test_migrate_legacy_builtin_preset_labels_preserves_custom_names() {
        let mut presets = builtin_presets();
        presets[0].name = "均衡日常".into();
        presets[0].summary = "日常推荐：默认不共享本地磁盘，兼顾清晰度与流畅度".into();
        presets[1].name = "4K 极清".into();
        presets[2].name = "我的办公专用".into();
        presets[3].name = "Win7 / 极速轻量".into();

        migrate_legacy_builtin_preset_labels(&mut presets);
        assert_eq!(presets[0].name, "默认");
        assert_eq!(presets[0].summary, builtin_presets_ref()[0].summary);
        assert_eq!(presets[1].name, "高分屏（2K/4K）");
        assert_eq!(presets[2].name, "我的办公专用");
        assert_eq!(presets[3].name, "轻量（兼容 Win7）");
    }
}
