use crate::i18n::{self, tr};
use crate::model::{
    is_safe_alias, CandidateScanResult, GuestCandidateApp, HealthItem, PublishedApp, VmRecord,
    VmRunState, DEFAULT_RDP_PORT,
};
use crate::proc_util::{
    format_cmd_error, ps_single_quote_escape, run_cmd_with_timeout, system32_tool_path,
    write_utf8_bom_file,
};
use crate::win_api;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::net::{TcpStream, ToSocketAddrs};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use winreg::enums::*;
use winreg::RegKey;

const TS_ALLOWLIST_REG_BASE: &str =
    r"HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Terminal Server\TSAppAllowList";
const TS_ALLOWLIST_APPS_REG: &str =
    r"HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Terminal Server\TSAppAllowList\Applications";

/// 纯 PowerShell 2.0 兼容公共前导（JSON 序列化 + 管理员校验 + 图标提取 + 无 BOM UTF-8 输出，彻底兼容 Win7~Win11）
/// 使用 ArrayList 替代 `@() +=` 消除大列表 O(n²) 拷贝开销。
const PS_GUEST_PRELUDE: &str = r#"
function Escape-VmraStr([string]$s){
if($null -eq $s){return ''}
$sb=New-Object System.Text.StringBuilder
for($i=0;$i -lt $s.Length;$i++){
$ch=$s[$i];$code=[int][char]$ch
if($ch -eq '\'){[void]$sb.Append('\\')}
elseif($ch -eq '"'){[void]$sb.Append('\"')}
elseif($code -eq 8){[void]$sb.Append('\b')}
elseif($code -eq 12){[void]$sb.Append('\f')}
elseif($code -eq 10){[void]$sb.Append('\n')}
elseif($code -eq 13){[void]$sb.Append('\r')}
elseif($code -eq 9){[void]$sb.Append('\t')}
elseif($code -lt 32){[void]$sb.Append(('\u{0:x4}' -f $code))}
else{[void]$sb.Append($ch)}
}
return $sb.ToString()
}
function ConvertTo-VmraJson($val){
if($null -eq $val){return 'null'}
if($val -is [bool]){if($val){return 'true'}else{return 'false'}}
if($val -is [int] -or $val -is [long] -or $val -is [double] -or $val -is [decimal] -or $val -is [uint32]){return [string]$val}
if($val -is [string]){return '"'+(Escape-VmraStr $val)+'"'}
if($val -is [System.Collections.IDictionary]){
$parts=New-Object System.Collections.ArrayList
foreach($k in $val.Keys){[void]$parts.Add('"'+(Escape-VmraStr ([string]$k))+'":'+(ConvertTo-VmraJson $val[$k]))}
return '{'+($parts -join ',')+'}'
}
if($val -is [System.Collections.IEnumerable]){
$parts=New-Object System.Collections.ArrayList
foreach($item in $val){[void]$parts.Add((ConvertTo-VmraJson $item))}
return '['+($parts -join ',')+']'
}
return '"'+(Escape-VmraStr ([string]$val))+'"'
}
function Test-VmraAdmin{
$ident=[Security.Principal.WindowsIdentity]::GetCurrent()
$princ=New-Object Security.Principal.WindowsPrincipal($ident)
return $princ.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}
function Get-VmraIconB64([string]$p){
if(!$p -or !(Test-Path -LiteralPath $p)){return $null}
try{
$ico=[System.Drawing.Icon]::ExtractAssociatedIcon($p)
if($ico){
$bmp=$ico.ToBitmap()
$ms=New-Object System.IO.MemoryStream
$bmp.Save($ms,[System.Drawing.Imaging.ImageFormat]::Png)
$b64=[Convert]::ToBase64String($ms.ToArray())
$ms.Dispose();$bmp.Dispose();$ico.Dispose()
return $b64
}
}catch{}
return $null
}
function Write-VmraOut($obj){
[System.IO.File]::WriteAllText($VMRA_OUT,(ConvertTo-VmraJson $obj),(New-Object System.Text.UTF8Encoding($false)))
}
"#;

/// 宿主机自动扫描到的本机 VMware 虚拟机实时快照
#[derive(Debug, Clone)]
pub struct ScannedVm {
    pub name: String,
    pub vmx_path: String,
    pub os_label: String,
    pub is_windows: bool,
    pub run_state: VmRunState,
    pub guest_ip: String,
}

/// 批量发布回传结果（含在虚拟机提取到的新图标与不存在路径告警）
#[derive(Debug, Clone, Default)]
pub struct PublishBatchOutcome {
    pub extracted_icons: HashMap<String, String>,
    pub missing_paths: Vec<String>,
}

/// 单次读取 `.vmx` 解析出的完整元数据（避免重复读盘 3~5 次）
#[derive(Debug, Clone, Default)]
struct VmxMeta {
    display_name: Option<String>,
    guest_os: Option<String>,
    checkpoint_vm_state: Option<String>,
    macs: Vec<String>,
}

fn parse_vmx_text(text: &str) -> VmxMeta {
    let mut meta = VmxMeta::default();
    for line in text.lines() {
        let Some((k, v)) = line.trim().split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim().trim_matches('"');
        if val.is_empty() {
            continue;
        }
        if key.eq_ignore_ascii_case("displayName") && meta.display_name.is_none() {
            meta.display_name = Some(val.to_string());
        } else if key.eq_ignore_ascii_case("guestOS") && meta.guest_os.is_none() {
            meta.guest_os = Some(val.to_string());
        } else if key.eq_ignore_ascii_case("checkpoint.vmState")
            && meta.checkpoint_vm_state.is_none()
        {
            meta.checkpoint_vm_state = Some(val.to_string());
        } else {
            let kl = key.to_ascii_lowercase();
            if kl.starts_with("ethernet")
                && (kl.ends_with(".address") || kl.ends_with(".generatedaddress"))
            {
                if let Some(m) = normalize_mac(val) {
                    if !meta.macs.contains(&m) {
                        meta.macs.push(m);
                    }
                }
            }
        }
    }
    meta
}

fn read_vmx_meta(vmx_path: &str) -> Option<VmxMeta> {
    let text = win_api::read_text_auto_encoding(Path::new(vmx_path)).ok()?;
    Some(parse_vmx_text(&text))
}

/// 读取 `.vmx` 内部的原始 `displayName`（供空闲监控精准匹配 VMware 控制台窗口标题）
pub fn read_vmx_display_name(vmx_path: &str) -> Option<String> {
    read_vmx_meta(vmx_path).and_then(|m| m.display_name)
}

/// 路径规范化（零额外分配复用到外部缓冲，消除正反斜杠、前缀与大小写差异）
pub(crate) fn normalize_vmx_key_into(path: &str, out: &mut String) {
    out.clear();
    let trimmed = path.trim().trim_matches('"');
    let stripped = trimmed.strip_prefix(r"\\?\").unwrap_or(trimmed);
    out.reserve(stripped.len());
    for ch in stripped.chars() {
        if ch == '/' {
            out.push('\\');
        } else if ch.is_ascii() {
            out.push(ch.to_ascii_lowercase());
        } else {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
        }
    }
}

/// 路径规范化（消除正反斜杠、前缀与大小写差异，杜绝同一虚拟机重复或误判）
pub fn normalize_vmx_key(path: &str) -> String {
    let mut out = String::new();
    normalize_vmx_key_into(path, &mut out);
    out
}

/// 根据 `vmrun.exe` 所在目录与宿主机实际安装产品判定驱动类型（解决 Player + 独立 VMware VIX 误传 `-T ws` 失败问题）
fn resolve_vmrun_driver_with_host(
    vmrun_path: &Path,
    host_has_workstation: bool,
    host_has_player: bool,
) -> &'static str {
    if let Some(dir) = vmrun_path.parent() {
        if dir.join("vmware.exe").is_file() {
            return "ws";
        }
        if dir.join("vmplayer.exe").is_file() {
            return "player";
        }
    }
    let low = vmrun_path.to_string_lossy().to_ascii_lowercase();
    if low.contains("player") {
        return "player";
    }
    if low.contains("vix") {
        if host_has_workstation {
            return "ws";
        }
        if host_has_player {
            return "player";
        }
    }
    if host_has_player && !host_has_workstation {
        return "player";
    }
    "ws"
}

fn dir_has_vix_runtime(dir: &Path) -> bool {
    dir.join("vix.dll").is_file()
        || dir.join("vixAllProducts.dll").is_file()
        || dir.join("VixAllProductsDyn.dll").is_file()
        || dir.join("Vix64AllProductsDyn.dll").is_file()
}

fn push_unique_existing_dir(out: &mut Vec<PathBuf>, seen: &mut HashSet<String>, dir: PathBuf) {
    if !dir.is_dir() {
        return;
    }
    let key = normalize_vmx_key(&dir.to_string_lossy());
    if !key.is_empty() && seen.insert(key) {
        out.push(dir);
    }
}

fn collect_program_files_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let mut seen = HashSet::new();
    for env_key in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Ok(val) = std::env::var(env_key) {
            push_unique_existing_dir(&mut roots, &mut seen, PathBuf::from(val.trim()));
        }
    }
    for fallback in [r"C:\Program Files (x86)", r"C:\Program Files"] {
        push_unique_existing_dir(&mut roots, &mut seen, PathBuf::from(fallback));
    }
    roots
}

/// 缓存本机注册表与系统默认目录中的 VIX 搜索目录（避免高频调用 `vmrun_base_cmd` 时每次反复读 6 个 HKLM 注册表键）
fn cached_system_vix_dirs() -> &'static [PathBuf] {
    static DIRS: OnceLock<Vec<PathBuf>> = OnceLock::new();
    DIRS.get_or_init(|| {
        let mut dirs = Vec::new();
        let mut seen = HashSet::new();
        let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
        const VIX_REG_KEYS: &[&str] = &[
            r"SOFTWARE\WOW6432Node\VMware, Inc.\VMware VIX",
            r"SOFTWARE\VMware, Inc.\VMware VIX",
            r"SOFTWARE\WOW6432Node\VMware, Inc.\VMware Workstation",
            r"SOFTWARE\VMware, Inc.\VMware Workstation",
            r"SOFTWARE\WOW6432Node\VMware, Inc.\VMware Player",
            r"SOFTWARE\VMware, Inc.\VMware Player",
        ];
        for reg in VIX_REG_KEYS {
            if let Ok(key) = hklm.open_subkey_with_flags(reg, KEY_READ) {
                if let Ok(dir) = key.get_value::<String, _>("InstallPath") {
                    push_unique_existing_dir(&mut dirs, &mut seen, PathBuf::from(dir.trim()));
                }
            }
        }
        for pf in collect_program_files_roots() {
            for sub in [
                r"VMware\VMware VIX",
                r"VMware\VMware Workstation",
                r"VMware\VMware Player",
            ] {
                push_unique_existing_dir(&mut dirs, &mut seen, pf.join(sub));
            }
        }
        dirs
    })
}

fn collect_vix_search_dirs(vmrun_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut seen = HashSet::new();

    if let Some(d) = vmrun_dir {
        push_unique_existing_dir(&mut dirs, &mut seen, d.to_path_buf());
        push_unique_existing_dir(&mut dirs, &mut seen, d.join("VIX"));
        if let Some(parent) = d.parent() {
            push_unique_existing_dir(&mut dirs, &mut seen, parent.join("VMware VIX"));
            push_unique_existing_dir(&mut dirs, &mut seen, parent.join("VMware Workstation"));
            push_unique_existing_dir(&mut dirs, &mut seen, parent.join("VMware Player"));
        }
    }
    for d in cached_system_vix_dirs() {
        push_unique_existing_dir(&mut dirs, &mut seen, d.clone());
    }
    dirs
}

fn any_system_path_has_vix_runtime() -> bool {
    let Some(path_os) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path_os).any(|d| dir_has_vix_runtime(&d))
}

fn vix_missing_warning_text() -> String {
    tr(
        "检测到 vmrun.exe 缺少运行库 vix.dll（常见于精简版 VMware 或 VMware Player 未安装 VIX）。请换用完整版 VMware Workstation，或单独安装官方 VMware VIX 组件后重试。",
        "vmrun.exe is missing vix.dll (common in stripped/lite VMware builds or VMware Player without VIX). Please install full VMware Workstation or the official VMware VIX package.",
    )
    .to_string()
}

/// 检查定位到的 `vmrun.exe` 在同目录、关联 VIX 目录及系统 PATH 中能否找到 `vix.dll` / `vixAllProducts*.dll`
pub fn check_vmrun_vix_warning(vmrun_path: &str) -> Option<String> {
    let p = Path::new(vmrun_path.trim());
    if !p.is_file() {
        return None;
    }
    let search_dirs = collect_vix_search_dirs(p.parent());
    if search_dirs.iter().any(|d| dir_has_vix_runtime(d)) || any_system_path_has_vix_runtime() {
        return None;
    }
    Some(vix_missing_warning_text())
}

fn detect_host_vmware_products() -> (bool, bool) {
    let mut has_ws = false;
    let mut has_player = false;
    for dir in cached_system_vix_dirs() {
        if dir.join("vmware.exe").is_file() {
            has_ws = true;
        }
        if dir.join("vmplayer.exe").is_file() {
            has_player = true;
        }
    }
    for dir in win_api::list_running_vmware_install_dirs() {
        if dir.join("vmware.exe").is_file() {
            has_ws = true;
        }
        if dir.join("vmplayer.exe").is_file() {
            has_player = true;
        }
    }
    (has_ws, has_player)
}

/// 纯函数：从候选 `(vmrun_path, driver)` 列表中优先挑选同目录带 `vix.dll` 的完整安装
fn pick_best_vmrun_candidate(
    candidates: Vec<(PathBuf, &'static str)>,
) -> Option<(String, &'static str)> {
    let mut fallback: Option<(String, &'static str)> = None;
    let mut seen = HashSet::new();
    for (p, drv) in candidates {
        if !p.is_file() {
            continue;
        }
        let s = p.to_string_lossy().to_string();
        let key = normalize_vmx_key(&s);
        if !seen.insert(key) {
            continue;
        }
        if p.parent().map(dir_has_vix_runtime).unwrap_or(false) {
            return Some((s, drv));
        }
        if fallback.is_none() {
            fallback = Some((s, drv));
        }
    }
    fallback
}

/// 自动定位宿主机上的 `vmrun.exe` 与对应驱动类型（支持 Workstation、Player、独立 VIX、App Paths、PATH 及运行中绿色版目录）
pub fn locate_vmrun_with_type(custom_path: &str) -> Option<(String, &'static str)> {
    let (host_has_ws, host_has_player) = detect_host_vmware_products();
    let custom = custom_path.trim();
    if !custom.is_empty() && Path::new(custom).exists() {
        let drv = resolve_vmrun_driver_with_host(Path::new(custom), host_has_ws, host_has_player);
        return Some((custom.to_string(), drv));
    }
    let mut candidates: Vec<(PathBuf, &'static str)> = Vec::new();
    let mut push_candidate = |p: PathBuf| {
        let drv = resolve_vmrun_driver_with_host(&p, host_has_ws, host_has_player);
        candidates.push((p, drv));
    };

    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    const REG_CANDIDATES: &[&str] = &[
        r"SOFTWARE\WOW6432Node\VMware, Inc.\VMware Workstation",
        r"SOFTWARE\VMware, Inc.\VMware Workstation",
        r"SOFTWARE\WOW6432Node\VMware, Inc.\VMware Player",
        r"SOFTWARE\VMware, Inc.\VMware Player",
        r"SOFTWARE\WOW6432Node\VMware, Inc.\VMware VIX",
        r"SOFTWARE\VMware, Inc.\VMware VIX",
    ];
    for reg in REG_CANDIDATES {
        if let Ok(key) = hklm.open_subkey_with_flags(reg, KEY_READ) {
            if let Ok(dir) = key.get_value::<String, _>("InstallPath") {
                push_candidate(Path::new(dir.trim()).join("vmrun.exe"));
            }
        }
    }
    // 兼容部分绿色/精简版 VMware 仅写入 App Paths 键的场景
    const APP_PATH_KEYS: &[&str] = &[
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\vmware.exe",
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\vmplayer.exe",
    ];
    for reg in APP_PATH_KEYS {
        if let Ok(key) = hklm.open_subkey_with_flags(reg, KEY_READ) {
            if let Ok(exe_str) = key.get_value::<String, _>("") {
                let cleaned = exe_str.trim().trim_matches('"');
                if let Some(dir) = Path::new(cleaned).parent() {
                    push_candidate(dir.join("vmrun.exe"));
                }
            }
        }
    }
    // 兼容运行中的绿色版 / 非默认盘 VMware
    for dir in win_api::list_running_vmware_install_dirs() {
        push_candidate(dir.join("vmrun.exe"));
    }
    for pf in collect_program_files_roots() {
        for sub in [
            r"VMware\VMware Workstation\vmrun.exe",
            r"VMware\VMware Player\vmrun.exe",
            r"VMware\VMware VIX\vmrun.exe",
        ] {
            push_candidate(pf.join(sub));
        }
    }
    if let Some(path_os) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_os) {
            let cand = dir.join("vmrun.exe");
            if cand.is_file() {
                push_candidate(cand);
            }
        }
    }
    pick_best_vmrun_candidate(candidates)
}

/// 自动定位本机 VMware Workstation (`vmware.exe`) 或 Player (`vmplayer.exe`) 图形客户端
/// 返回 `(exe_path, is_workstation)`
pub fn locate_vmware_gui_exe(custom_vmrun: &str) -> Option<(PathBuf, bool)> {
    // 1. 优先从已定位的 vmrun.exe 同目录查找，确保与用户配置的 VMware 安装一致
    if let Some((vmrun, _)) = locate_vmrun_with_type(custom_vmrun) {
        if let Some(dir) = Path::new(&vmrun).parent() {
            let ws = dir.join("vmware.exe");
            if ws.is_file() {
                return Some((ws, true));
            }
            let pl = dir.join("vmplayer.exe");
            if pl.is_file() {
                return Some((pl, false));
            }
        }
    }

    // 2. 查注册表安装目录
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    const REG_CANDIDATES: &[(&str, bool)] = &[
        (r"SOFTWARE\WOW6432Node\VMware, Inc.\VMware Workstation", true),
        (r"SOFTWARE\VMware, Inc.\VMware Workstation", true),
        (r"SOFTWARE\WOW6432Node\VMware, Inc.\VMware Player", false),
        (r"SOFTWARE\VMware, Inc.\VMware Player", false),
    ];
    for &(reg, is_ws) in REG_CANDIDATES {
        if let Ok(key) = hklm.open_subkey_with_flags(reg, KEY_READ) {
            if let Ok(dir) = key.get_value::<String, _>("InstallPath") {
                let exe_name = if is_ws { "vmware.exe" } else { "vmplayer.exe" };
                let cand = Path::new(&dir).join(exe_name);
                if cand.is_file() {
                    return Some((cand, is_ws));
                }
            }
        }
    }

    // 3. 兜底常见安装路径
    const DEFAULT_GUI: &[(&str, bool)] = &[
        (r"C:\Program Files (x86)\VMware\VMware Workstation\vmware.exe", true),
        (r"C:\Program Files\VMware\VMware Workstation\vmware.exe", true),
        (r"C:\Program Files (x86)\VMware\VMware Player\vmplayer.exe", false),
        (r"C:\Program Files\VMware\VMware Player\vmplayer.exe", false),
    ];
    for &(p, is_ws) in DEFAULT_GUI {
        let cand = PathBuf::from(p);
        if cand.is_file() {
            return Some((cand, is_ws));
        }
    }
    None
}

/// 构造启动 VMware 图形窗口的命令行参数：
/// - Workstation 对未运行/挂起虚拟机传 `-x` 自动开机并打开控制台；
/// - 运行中虚拟机直接传 `.vmx` 前置附着控制台（不断开、不重启）；
/// - Player 直接传 `.vmx` 即可。
fn build_vmware_gui_args(vmx_path: &str, is_workstation: bool, is_running: bool) -> Vec<String> {
    if is_workstation && !is_running {
        vec!["-x".to_string(), vmx_path.to_string()]
    } else {
        vec![vmx_path.to_string()]
    }
}

/// 通过本机 VMware Workstation / Player 图形窗口打开虚拟机完整桌面
pub fn open_vm_in_vmware_gui(
    custom_vmrun: &str,
    vmx_path: &str,
    is_running: bool,
) -> Result<String, String> {
    if !Path::new(vmx_path).exists() {
        return Err(tr(
            "找不到该虚拟机的 .vmx 配置文件，请检查路径是否被移动或删除",
            "VM .vmx file not found. Please check whether it was moved or deleted.",
        )
        .to_string());
    }
    let (gui_exe, is_ws) = locate_vmware_gui_exe(custom_vmrun).ok_or_else(|| {
        tr(
            "未找到 VMware Workstation (vmware.exe) 或 Player (vmplayer.exe)，请检查安装路径",
            "Could not find VMware Workstation (vmware.exe) or Player (vmplayer.exe).",
        )
        .to_string()
    })?;
    let args = build_vmware_gui_args(vmx_path, is_ws, is_running);
    Command::new(&gui_exe).args(&args).spawn().map_err(|e| {
        if i18n::is_en() {
            format!("Failed to launch {}: {}", gui_exe.display(), e)
        } else {
            format!("无法启动 {}：{}", gui_exe.display(), e)
        }
    })?;

    Ok(if is_running {
        tr(
            "已在 VMware 控制台中打开该虚拟机",
            "Opened VM in VMware Console",
        )
        .to_string()
    } else {
        tr(
            "已通过 VMware 控制台启动并打开该虚拟机",
            "Starting and opening VM in VMware Console",
        )
        .to_string()
    })
}

fn vmrun_base_cmd(vmrun: &str, drv: &str) -> Command {
    let mut cmd = Command::new(vmrun);
    cmd.args(["-T", drv]).creation_flags(win_api::CREATE_NO_WINDOW);
    let vmrun_dir = Path::new(vmrun).parent();
    if let Some(dir) = vmrun_dir {
        if dir.is_dir() {
            cmd.current_dir(dir);
        }
    }
    // 将 vmrun 所在目录与本机 VMware VIX 目录前置注入子进程 PATH，防止绿色/精简/跨目录安装找不到 vix.dll
    let mut extra_dirs = collect_vix_search_dirs(vmrun_dir);
    if !extra_dirs.is_empty() {
        if let Some(existing) = std::env::var_os("PATH") {
            extra_dirs.extend(std::env::split_paths(&existing));
        }
        if let Ok(joined) = std::env::join_paths(extra_dirs) {
            cmd.env("PATH", joined);
        }
    }
    cmd
}

fn format_vmrun_error(vmrun: &str, stdout: &str, stderr: &str) -> String {
    let raw = format_cmd_error(stdout, stderr);
    let is_dll_missing = raw.contains("STATUS_DLL_NOT_FOUND")
        || raw.contains("0xC0000135")
        || raw.contains("STATUS_INVALID_IMAGE_FORMAT")
        || raw.contains("0xC000007B");
    if is_dll_missing {
        return vix_missing_warning_text();
    }
    if raw.is_empty() {
        if let Some(warn) = check_vmrun_vix_warning(vmrun) {
            return warn;
        }
    }
    raw
}

fn vmrun_guest_cmd(vmrun: &str, drv: &str, vm: &VmRecord) -> Command {
    let mut cmd = vmrun_base_cmd(vmrun, drv);
    cmd.args(["-gu", vm.username.trim(), "-gp", &vm.password]);
    cmd
}

/// 探测单个 .vmx 的名称与操作系统标签（单次读盘，供手动添加选择文件后自动填充）
pub fn probe_vmx_metadata(vmx_path: &str) -> (String, String, bool) {
    let meta = read_vmx_meta(vmx_path);
    let name = meta
        .as_ref()
        .and_then(|m| m.display_name.clone())
        .unwrap_or_else(|| fallback_vm_name(vmx_path));
    let (os_label, is_win) = meta
        .as_ref()
        .and_then(|m| m.guest_os.as_deref())
        .map(friendly_os)
        .unwrap_or_else(|| ("Windows".to_string(), true));
    (name, os_label, is_win)
}

fn detect_vm_run_state_with_meta(
    vmx_path: &str,
    running_set: &HashSet<String>,
    meta: Option<&VmxMeta>,
) -> VmRunState {
    if !Path::new(vmx_path).exists() {
        return VmRunState::Missing;
    }
    if running_set.contains(&normalize_vmx_key(vmx_path)) {
        return VmRunState::Running;
    }
    if let Some(state_file) = meta.and_then(|m| m.checkpoint_vm_state.as_deref()) {
        let trimmed = state_file.trim();
        if !trimmed.is_empty() {
            let parent = Path::new(vmx_path).parent().unwrap_or_else(|| Path::new("."));
            if parent.join(trimmed).exists() {
                return VmRunState::Suspended;
            }
        }
    }
    VmRunState::Stopped
}

/// 判定一台确认不在运行列表中的虚拟机当前属于已挂起、已关机还是文件缺失
pub fn detect_offline_vm_state(vmx_path: &str) -> VmRunState {
    let meta = read_vmx_meta(vmx_path);
    let empty = HashSet::new();
    detect_vm_run_state_with_meta(vmx_path, &empty, meta.as_ref())
}

fn sort_scanned_vms(list: &mut [ScannedVm]) {
    list.sort_by_cached_key(|v| {
        let rank = match v.run_state {
            VmRunState::Running => 0u8,
            VmRunState::Suspended => 1u8,
            VmRunState::Stopped => 2u8,
            VmRunState::Missing => 3u8,
        };
        (rank, !v.is_windows, v.name.to_lowercase())
    });
}

/// 并行探测一组运行中虚拟机的 Guest IP（仅对 Running 条目建线程，避免为关机虚拟机空建线程）
fn query_running_ips_parallel(
    vmrun_info: Option<&(String, &'static str)>,
    running_vmx_with_macs: Vec<(String, String, Vec<String>)>,
) -> HashMap<String, String> {
    let Some((exe, drv)) = vmrun_info else {
        return HashMap::new();
    };
    if running_vmx_with_macs.is_empty() {
        return HashMap::new();
    }
    thread::scope(|s| {
        let mut handles = Vec::with_capacity(running_vmx_with_macs.len());
        for (norm_key, vmx_path, macs) in &running_vmx_with_macs {
            handles.push(s.spawn(move || {
                let ip = query_guest_ip_with_macs(exe, drv, vmx_path, Some(macs.as_slice()));
                (norm_key.clone(), ip)
            }));
        }
        let mut map = HashMap::with_capacity(handles.len());
        for h in handles {
            if let Ok((k, Some(ip))) = h.join() {
                map.insert(k, ip);
            }
        }
        map
    })
}

/// 单趟合并发现本机虚拟机 + 刷新已知虚拟机状态（仅调用一次 `vmrun list` 且共享已查出的运行中 IP）
pub fn discover_and_refresh_vms(
    custom_vmrun: &str,
    known_vmx_paths: &[String],
) -> (Vec<ScannedVm>, HashMap<String, (VmRunState, Option<String>)>) {
    let vmrun_info = locate_vmrun_with_type(custom_vmrun);
    let running_set: HashSet<String> = vmrun_info
        .as_ref()
        .map(|(exe, drv)| list_running_vmx(exe, drv))
        .unwrap_or_default();

    // 1. 汇总 inventory 与正在运行的 VMX，并对每个 .vmx 仅读盘解析一次 VmxMeta
    let mut vmx_map: HashMap<String, (String, Option<String>)> = HashMap::new();
    for (path, name) in read_vmware_inventory() {
        let key = normalize_vmx_key(&path);
        vmx_map.entry(key).or_insert((path, name));
    }
    for running_key in &running_set {
        vmx_map
            .entry(running_key.clone())
            .or_insert_with(|| (running_key.clone(), None));
    }

    fn cached_vmx_meta<'a>(
        cache: &'a mut HashMap<String, Option<VmxMeta>>,
        norm_key: &str,
        vmx_path: &str,
    ) -> Option<&'a VmxMeta> {
        cache
            .entry(norm_key.to_string())
            .or_insert_with(|| read_vmx_meta(vmx_path))
            .as_ref()
    }

    let mut meta_cache: HashMap<String, Option<VmxMeta>> = HashMap::new();

    // 收集所有需要探测 IP 的 Running 虚拟机（合并 discovered + known，去重）
    let mut running_targets: HashMap<String, (String, Vec<String>)> = HashMap::new();
    let mut scanned_drafts: Vec<(String, String, String, VmRunState, String, bool)> =
        Vec::with_capacity(vmx_map.len());

    for (norm_key, (vmx_path, inv_name)) in vmx_map {
        let meta = cached_vmx_meta(&mut meta_cache, &norm_key, &vmx_path).cloned();
        let name = inv_name
            .or_else(|| meta.as_ref().and_then(|m| m.display_name.clone()))
            .unwrap_or_else(|| fallback_vm_name(&vmx_path));
        let run_state = detect_vm_run_state_with_meta(&vmx_path, &running_set, meta.as_ref());
        let (os_label, is_windows) = meta
            .as_ref()
            .and_then(|m| m.guest_os.as_deref())
            .map(friendly_os)
            .unwrap_or_else(|| ("Windows".to_string(), true));
        if run_state == VmRunState::Running {
            let macs = meta.map(|m| m.macs).unwrap_or_default();
            running_targets
                .entry(norm_key.clone())
                .or_insert_with(|| (vmx_path.clone(), macs));
        }
        scanned_drafts.push((norm_key, vmx_path, name, run_state, os_label, is_windows));
    }

    let mut known_states_draft: Vec<(String, VmRunState)> = Vec::with_capacity(known_vmx_paths.len());
    for p in known_vmx_paths {
        let norm_key = normalize_vmx_key(p);
        let meta = cached_vmx_meta(&mut meta_cache, &norm_key, p).cloned();
        let st = detect_vm_run_state_with_meta(p, &running_set, meta.as_ref());
        if st == VmRunState::Running {
            let macs = meta.map(|m| m.macs).unwrap_or_default();
            running_targets
                .entry(norm_key.clone())
                .or_insert_with(|| (p.clone(), macs));
        }
        known_states_draft.push((norm_key, st));
    }

    // 2. 一次性并行探测所有去重后的 Running VM IP
    let ip_tasks: Vec<(String, String, Vec<String>)> = running_targets
        .into_iter()
        .map(|(k, (p, m))| (k, p, m))
        .collect();
    let ip_map = query_running_ips_parallel(vmrun_info.as_ref(), ip_tasks);

    let mut list: Vec<ScannedVm> = scanned_drafts
        .into_iter()
        .map(|(norm_key, vmx_path, name, run_state, os_label, is_windows)| {
            let guest_ip = if run_state == VmRunState::Running {
                ip_map.get(&norm_key).cloned().unwrap_or_default()
            } else {
                String::new()
            };
            ScannedVm {
                name,
                vmx_path,
                os_label,
                is_windows,
                run_state,
                guest_ip,
            }
        })
        .collect();
    sort_scanned_vms(&mut list);

    let known_states: HashMap<String, (VmRunState, Option<String>)> = known_states_draft
        .into_iter()
        .map(|(norm_key, st)| {
            let ip = if st == VmRunState::Running {
                ip_map.get(&norm_key).cloned()
            } else {
                None
            };
            (norm_key, (st, ip))
        })
        .collect();

    (list, known_states)
}

/// 免客户端直通：在虚拟机内执行 7 项深度环境体检（兼容 Win7 PS 2.0 ~ Win11）
pub fn guest_health_check(custom_vmrun: &str, vm: &VmRecord) -> Result<Vec<HealthItem>, String> {
    let script = format!(
        r#"$ErrorActionPreference='SilentlyContinue'
$items=New-Object System.Collections.ArrayList
$cv=Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion'
$buildNum=0;[void][int]::TryParse("$($cv.CurrentBuild)",[ref]$buildNum)
$prod="$($cv.ProductName)"
if($buildNum -ge 22000 -and $prod -match 'Windows 10'){{$prod=$prod -replace 'Windows 10','Windows 11'}}
$prodFull="$prod (Build $buildNum)"
$ed="$($cv.EditionID)"
$isHome=(($ed -match '^Core') -or ($prod -match 'Home|家庭|家用'))
[void]$items.Add(@{{key='os';title='Windows 版本兼容性';level=$(if($isHome){{'warn'}}else{{'ok'}});detail=$(if($isHome){{"$prodFull：家庭版默认不支持 RDP 服务端，需升级专业版/企业版"}}else{{"$prodFull（支持 RemoteApp）"}})}})
$isAdmin=Test-VmraAdmin
[void]$items.Add(@{{key='uac';title='管理员提权权限 (UAC)';level=$(if($isAdmin){{'ok'}}else{{'fail'}});detail=$(if($isAdmin){{'当前会话已获得管理员提权令牌，可修改注册表与防火墙'}}else{{'当前账号受 UAC 令牌过滤限制，无法一键修复或添加应用。请改用内置 Administrator，或在虚拟机管理员终端开启 LocalAccountTokenFilterPolicy=1'}})}})
$ts=Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Terminal Server'
$rdpOn=($ts.fDenyTSConnections -eq 0)
[void]$items.Add(@{{key='rdp';title='远程桌面 (RDP) 开关';level=$(if($rdpOn){{'ok'}}else{{'fail'}});detail=$(if($rdpOn){{'已启用远程桌面 (fDenyTSConnections = 0)'}}else{{'未启用远程桌面 (fDenyTSConnections != 0)'}})}})
$rdpTcp=Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Terminal Server\WinStations\RDP-Tcp'
$actualPort={default_port}
if($rdpTcp -and $rdpTcp.PortNumber){{$actualPort=[int]$rdpTcp.PortNumber}}
$portOk=($actualPort -eq {port})
[void]$items.Add(@{{key='port';title='RDP 监听端口一致性 ({port})';level=$(if($portOk){{'ok'}}else{{'fail'}});detail=$(if($portOk){{"虚拟机 RDP-Tcp 监听端口为 $actualPort，与宿主机配置一致"}}else{{"虚拟机当前监听端口为 $actualPort，但宿主机设置为 {port}；点击一键修复可自动同步并重启服务"}})}})
$svc=Get-Service -Name 'TermService'
$svcOn=($svc -and $svc.Status -eq 'Running')
[void]$items.Add(@{{key='svc';title='TermService 服务状态';level=$(if($svcOn){{'ok'}}else{{'fail'}});detail=$(if($svcOn){{'Remote Desktop Services 运行正常'}}else{{'TermService 未运行，无法接受远程连接'}})}})
$allowPath='{allow_base}'
$allowAppsOk=Test-Path "$allowPath\Applications"
$allowCfg=Get-ItemProperty $allowPath
$allowEnabled=($allowAppsOk -and ($null -eq $allowCfg.fDisabledAllowList -or $allowCfg.fDisabledAllowList -eq 0))
[void]$items.Add(@{{key='reg';title='RemoteApp 白名单注册表';level=$(if($allowEnabled){{'ok'}}else{{'warn'}});detail=$(if($allowEnabled){{'TSAppAllowList\Applications 结构正常且已启用'}}else{{'尚未初始化或白名单未开启，点击一键修复自动配置'}})}})
$fwOk=$false
if(Get-Command 'Get-NetFirewallRule' -ErrorAction SilentlyContinue){{
$portStr='{port}'
$pfs=Get-NetFirewallPortFilter -ErrorAction SilentlyContinue|Where-Object{{($_.Protocol -eq 'TCP' -or $_.Protocol -eq 'Any') -and (@($_.LocalPort) -contains $portStr -or @($_.LocalPort) -contains 'Any')}}
if($pfs){{
$rules=$pfs|Get-NetFirewallRule -ErrorAction SilentlyContinue|Where-Object{{$_.Direction -eq 'Inbound' -and $_.Action -eq 'Allow' -and $_.Enabled -eq 'True'}}
foreach($r in $rules){{
$af=$r|Get-NetFirewallApplicationFilter -ErrorAction SilentlyContinue
$prog=if($af -and $af.Program){{"$($af.Program)"}}else{{'Any'}}
if($prog -eq 'Any' -or $prog -match '(?i)svchost\.exe$|\\System$|^System$'){{$fwOk=$true;break}}
}}
}}
}}else{{
try{{
$fwPol=New-Object -ComObject HNetCfg.FwPolicy2
foreach($r in $fwPol.Rules){{
if($r.Enabled -and $r.Direction -eq 1 -and $r.Action -eq 1 -and ($r.Protocol -eq 6 -or $r.Protocol -eq 256)){{
$lp="$($r.LocalPorts)"
if($lp -eq '*' -or $lp -eq 'Any' -or ($lp -split ','|ForEach-Object{{$_.Trim()}}) -contains '{port}'){{
$prog="$($r.ApplicationName)"
if(!$prog -or $prog -match '(?i)svchost\.exe$|\\System$|^System$'){{$fwOk=$true;break}}
}}
}}
}}
}}catch{{
$ruleTxt=(netsh advfirewall firewall show rule name="VMware-RemoteApp-RDP" verbose 2>&1) -join "`n"
if($LASTEXITCODE -eq 0 -and ($ruleTxt -match '\b{port}\b')){{$fwOk=$true}}
}}
}}
[void]$items.Add(@{{key='fw';title='防火墙 TCP {port} 入站放行';level=$(if($fwOk){{'ok'}}else{{'warn'}});detail=$(if($fwOk){{'已检测到已启用的 TCP {port} 入站放行规则'}}else{{'未检测到有效的 TCP {port} 入站放行规则，一键修复可自动添加'}})}})
Write-VmraOut $items"#,
        default_port = DEFAULT_RDP_PORT,
        port = vm.rdp_port,
        allow_base = TS_ALLOWLIST_REG_BASE,
    );
    let raw = run_guest_ps_and_fetch(custom_vmrun, vm, &script, Duration::from_secs(50))?;
    parse_json_array::<HealthItem>(&raw)
}

#[derive(Deserialize)]
struct FixResp {
    ok: bool,
    #[serde(default)]
    error: String,
}

/// 免客户端直通：一键真实修复虚拟机 RDP、端口、服务、注册表与防火墙（带提权校验，绝不伪造成功）
pub fn guest_auto_fix(custom_vmrun: &str, vm: &VmRecord) -> Result<Vec<HealthItem>, String> {
    let fix_script = format!(
        r#"$ErrorActionPreference='Stop'
if(-not (Test-VmraAdmin)){{
Write-VmraOut @{{ok=$false;error='当前直通账号无管理员提权权限（受 UAC 限制）。请改用内置 Administrator，或在虚拟机中以管理员运行：reg add HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System /v LocalAccountTokenFilterPolicy /t REG_DWORD /d 1 /f'}}
exit 0
}}
Set-ItemProperty -Path 'HKLM:\SYSTEM\CurrentControlSet\Control\Terminal Server' -Name 'fDenyTSConnections' -Value 0 -Type DWord
$allowBase='{allow_base}'
if(-not (Test-Path -LiteralPath $allowBase)){{New-Item -Path $allowBase -Force|Out-Null}}
if(-not (Test-Path -LiteralPath "$allowBase\Applications")){{New-Item -Path "$allowBase\Applications" -Force|Out-Null}}
Set-ItemProperty -Path $allowBase -Name 'fDisabledAllowList' -Value 0 -Type DWord
$rdpTcpPath='HKLM:\SYSTEM\CurrentControlSet\Control\Terminal Server\WinStations\RDP-Tcp'
$curPort=(Get-ItemProperty -Path $rdpTcpPath -ErrorAction SilentlyContinue).PortNumber
$portChanged=($curPort -ne {port})
if($portChanged){{Set-ItemProperty -Path $rdpTcpPath -Name 'PortNumber' -Value {port} -Type DWord}}
sc.exe config TermService start= auto|Out-Null
if($portChanged){{Restart-Service -Name 'TermService' -Force -ErrorAction SilentlyContinue}}
else{{$svc=Get-Service -Name 'TermService' -ErrorAction SilentlyContinue;if($svc -and $svc.Status -ne 'Running'){{Start-Service -Name 'TermService' -ErrorAction SilentlyContinue}}}}
$ErrorActionPreference='SilentlyContinue'
netsh advfirewall firewall delete rule name="VMware-RemoteApp-RDP"|Out-Null
netsh advfirewall firewall add rule name="VMware-RemoteApp-RDP" dir=in action=allow protocol=TCP localport={port} enable=yes|Out-Null
Write-VmraOut @{{ok=$true;error=''}}"#,
        allow_base = TS_ALLOWLIST_REG_BASE,
        port = vm.rdp_port,
    );
    let raw = run_guest_ps_and_fetch(custom_vmrun, vm, &fix_script, Duration::from_secs(60))?;
    let resp: FixResp = serde_json::from_str(&raw).map_err(|e| {
        format!(
            "{}: {}",
            tr("解析一键修复结果失败", "Failed to parse auto-fix response"),
            e
        )
    })?;
    if !resp.ok {
        return Err(if resp.error.is_empty() || resp.error.contains("UAC") {
            tr(
                "当前直通账号无管理员提权权限（受 UAC 限制）。请改用内置 Administrator，或在虚拟机中以管理员运行：reg add HKLM\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Policies\\System /v LocalAccountTokenFilterPolicy /t REG_DWORD /d 1 /f",
                "Current guest account lacks administrator elevation (UAC token filtering). Use the built-in Administrator account, or run as admin inside the VM: reg add HKLM\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Policies\\System /v LocalAccountTokenFilterPolicy /t REG_DWORD /d 1 /f",
            )
            .into()
        } else {
            resp.error
        });
    }
    guest_health_check(custom_vmrun, vm)
}

fn filter_safe_published_apps(mut apps: Vec<PublishedApp>) -> Vec<PublishedApp> {
    apps.retain(|a| is_safe_alias(&a.alias));
    apps
}

/// 免客户端直通：读取虚拟机里已发布的 RemoteApp（含 RequiredCommandLine 与原生图标）
pub fn guest_fetch_published_apps(
    custom_vmrun: &str,
    vm: &VmRecord,
) -> Result<Vec<PublishedApp>, String> {
    let script = format!(
        r#"$ErrorActionPreference='SilentlyContinue'
Add-Type -AssemblyName System.Drawing
$base='{apps_reg}'
$list=New-Object System.Collections.ArrayList
if(Test-Path -LiteralPath $base){{
foreach($k in Get-ChildItem -LiteralPath $base){{
$p=Get-ItemProperty -LiteralPath $k.PSPath
$exe="$($p.Path)"
$iconPath=if($p.IconPath){{"$($p.IconPath)"}}else{{$exe}}
$b64=Get-VmraIconB64 $iconPath
$reqCmd=if($p.RequiredCommandLine){{"$($p.RequiredCommandLine)"}}else{{''}}
[void]$list.Add(@{{alias=$k.PSChildName;name=if($p.Name){{"$($p.Name)"}}else{{$k.PSChildName}};path=$exe;cmdline=$reqCmd;icon_png_b64=$b64}})
}}
}}
Write-VmraOut $list"#,
        apps_reg = TS_ALLOWLIST_APPS_REG,
    );
    let raw = run_guest_ps_and_fetch(custom_vmrun, vm, &script, Duration::from_secs(60))?;
    parse_json_array::<PublishedApp>(&raw).map(filter_safe_published_apps)
}

#[derive(Deserialize)]
struct RawScanPayload {
    #[serde(default)]
    items: Vec<GuestCandidateApp>,
    #[serde(default)]
    truncated: bool,
}

/// 构建 5 层全量软件扫描脚本（兼容 Win7 PS 2.0 ~ Win11，复用公共图标提取并用 ArrayList 避免 O(n²)）
fn build_scan_candidates_ps_script() -> &'static str {
    r#"$ErrorActionPreference='SilentlyContinue'
Add-Type -AssemblyName System.Drawing
$ws=New-Object -ComObject WScript.Shell
$seen=@{};$iconCache=@{};$list=New-Object System.Collections.ArrayList;$maxItems=500;$truncated=$false
$badNameRe='uninstall|卸载|readme|help|帮助|website|官网|release notes|license|许可|更新|updater|诊断|反馈|bug\s*report|redistributable|runtime|sdk\b|language pack|\bkb\d{5,}\b|security update|hotfix'
$badExeRe='^(unins|uninstall|setup|install|update|updater|upgrade|crash|reporter|bugreport|helper|elevat|msiexec|rundll32|regsvr32|cmdow|vc_redist|dotnetfx|ndp\d|dxsetup|vcredist)'
function Expand-CleanPath([string]$raw){
if(!$raw){return ''}
$p=$raw.Trim().Trim('"').Trim()
if(!$p){return ''}
return ([System.Environment]::ExpandEnvironmentVariables($p)).Trim().Trim('"').Trim()
}
function Get-CachedIconB64([string]$iconSrc){
if(!$iconSrc){return $null}
$ik=$iconSrc.ToLower()
if($iconCache.ContainsKey($ik)){return $iconCache[$ik]}
$b64=Get-VmraIconB64 $iconSrc
$iconCache[$ik]=$b64
return $b64
}
function Add-VmraCandidate([string]$name,[string]$exePath,[string]$cmdline,[string]$iconSrc,[bool]$skipNoiseCheck){
if($script:list.Count -ge $script:maxItems){$script:truncated=$true;return}
$t=Expand-CleanPath $exePath
if(!$t -or !($t.ToLower().EndsWith('.exe')) -or !(Test-Path -LiteralPath $t)){return}
$args=if($cmdline){$cmdline.Trim()}else{''}
if($t.ToLower().EndsWith('\explorer.exe') -and !$args){$args='::{20D04FE0-3AEA-1069-A2D8-08002B30309D}'}
$baseExe=[System.IO.Path]::GetFileNameWithoutExtension($t)
$cleanName=if($name){$name.Trim()}else{$baseExe}
if(!$cleanName){$cleanName=$baseExe}
if(!$skipNoiseCheck){
if($cleanName -match $script:badNameRe){return}
if($baseExe -match $script:badExeRe){return}
if($t -match '\\Windows\\Installer\\|\\Temp\\|\\AppData\\Local\\Temp\\'){return}
}
$key=($t.ToLower()+'|'+$args.ToLower())
if($script:seen.ContainsKey($key)){return}
$script:seen[$key]=$true
$resolvedIco=$t
if($iconSrc){
$candIco=Expand-CleanPath $iconSrc
if($candIco -and ($candIco.ToLower().EndsWith('.exe') -or $candIco.ToLower().EndsWith('.ico')) -and (Test-Path -LiteralPath $candIco)){$resolvedIco=$candIco}
}
$b64=Get-CachedIconB64 $resolvedIco
[void]$script:list.Add(@{name=$cleanName;path=$t;cmdline=$args;icon_png_b64=$b64})
}
function Scan-ShortcutDir([string]$dirPath,[bool]$recurse,[bool]$includeRawExe){
if(!$dirPath -or !(Test-Path -LiteralPath $dirPath)){return}
$lnkFiles=if($recurse){Get-ChildItem -LiteralPath $dirPath -Filter '*.lnk' -Recurse}else{Get-ChildItem -LiteralPath $dirPath -Filter '*.lnk'}
foreach($f in $lnkFiles){
if($script:truncated){return}
$n=$f.BaseName
if($n -match $script:badNameRe){continue}
try{
$sc=$ws.CreateShortcut($f.FullName)
$t="$($sc.TargetPath)"
$args=if($sc.Arguments){"$($sc.Arguments)".Trim()}else{''}
$icoHint=if($sc.IconLocation){("$($sc.IconLocation)".Split(','))[0]}else{''}
Add-VmraCandidate $n $t $args $icoHint $false
}catch{}
}
if($includeRawExe -and !$script:truncated){
foreach($exe in Get-ChildItem -LiteralPath $dirPath -Filter '*.exe'){
if($script:truncated){return}
Add-VmraCandidate $exe.BaseName $exe.FullName '' $exe.FullName $false
}
}
}
$realDesktop=[Environment]::GetFolderPath('Desktop')
if($realDesktop){Scan-ShortcutDir $realDesktop $false $true}
Scan-ShortcutDir "$env:USERPROFILE\Desktop" $false $true
Scan-ShortcutDir "$env:PUBLIC\Desktop" $false $true
Scan-ShortcutDir "$env:APPDATA\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar" $false $false
$winDir=if($env:SystemRoot){$env:SystemRoot}else{'C:\Windows'}
$sys32=Join-Path $winDir 'System32'
$builtinTools=@(
@('文件资源管理器 (此电脑)',(Join-Path $winDir 'explorer.exe'),'::{20D04FE0-3AEA-1069-A2D8-08002B30309D}'),
@('任务管理器',(Join-Path $sys32 'Taskmgr.exe'),''),
@('记事本',(Join-Path $sys32 'notepad.exe'),''),
@('画图',(Join-Path $sys32 'mspaint.exe'),''),
@('计算器',(Join-Path $sys32 'calc.exe'),''),
@('截图工具',(Join-Path $sys32 'SnippingTool.exe'),''),
@('命令提示符 (CMD)',(Join-Path $sys32 'cmd.exe'),''),
@('Windows PowerShell',(Join-Path $sys32 'WindowsPowerShell\v1.0\powershell.exe'),''),
@('控制面板',(Join-Path $sys32 'control.exe'),''),
@('注册表编辑器',(Join-Path $winDir 'regedit.exe'),''),
@('远程桌面连接',(Join-Path $sys32 'mstsc.exe'),''),
@('写字板',(Join-Path $env:ProgramFiles 'Windows NT\Accessories\wordpad.exe'),''),
@('服务管理器',(Join-Path $sys32 'mmc.exe'),'services.msc'),
@('设备管理器',(Join-Path $sys32 'mmc.exe'),'devmgmt.msc'),
@('磁盘管理',(Join-Path $sys32 'mmc.exe'),'diskmgmt.msc'),
@('计算机管理',(Join-Path $sys32 'mmc.exe'),'compmgmt.msc'),
@('事件查看器',(Join-Path $sys32 'mmc.exe'),'eventvwr.msc'),
@('系统配置 (msconfig)',(Join-Path $sys32 'msconfig.exe'),''),
@('资源监视器',(Join-Path $sys32 'perfmon.exe'),'/res')
)
foreach($bt in $builtinTools){if($script:truncated){break};Add-VmraCandidate $bt[0] $bt[1] $bt[2] $bt[1] $true}
Scan-ShortcutDir "$env:APPDATA\Microsoft\Windows\Start Menu\Programs" $true $false
Scan-ShortcutDir "$env:ProgramData\Microsoft\Windows\Start Menu\Programs" $true $false
foreach($apRoot in @('HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths','HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths')){
if($script:truncated){break}
if(!(Test-Path -LiteralPath $apRoot)){continue}
foreach($k in Get-ChildItem -LiteralPath $apRoot){
if($script:truncated){break}
$props=Get-ItemProperty -LiteralPath $k.PSPath
$exe=Expand-CleanPath "$($props.'(default)')"
if(!$exe -or !($exe.ToLower().EndsWith('.exe')) -or !(Test-Path -LiteralPath $exe)){continue}
$friendly=''
try{
$vi=[System.Diagnostics.FileVersionInfo]::GetVersionInfo($exe)
if($vi.FileDescription -and $vi.FileDescription.Trim().Length -gt 1){$friendly=$vi.FileDescription.Trim()}
elseif($vi.ProductName -and $vi.ProductName.Trim().Length -gt 1){$friendly=$vi.ProductName.Trim()}
}catch{}
if(!$friendly){$friendly=[System.IO.Path]::GetFileNameWithoutExtension($exe)}
Add-VmraCandidate $friendly $exe '' $exe $false
}
}
foreach($uRoot in @('HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall','HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall','HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall')){
if($script:truncated){break}
if(!(Test-Path -LiteralPath $uRoot)){continue}
foreach($k in Get-ChildItem -LiteralPath $uRoot){
if($script:truncated){break}
$p=Get-ItemProperty -LiteralPath $k.PSPath
$dn="$($p.DisplayName)".Trim()
if(!$dn -or $p.SystemComponent -eq 1 -or $p.ParentKeyName -or ($dn -match $script:badNameRe)){continue}
$foundExe=''
$dispIco="$($p.DisplayIcon)"
if($dispIco){
$cand=Expand-CleanPath (($dispIco -split ',')[0])
if($cand -and $cand.ToLower().EndsWith('.exe') -and (Test-Path -LiteralPath $cand)){
$bn=[System.IO.Path]::GetFileNameWithoutExtension($cand)
if(!($bn -match $script:badExeRe)){$foundExe=$cand}
}
}
if(!$foundExe){
$loc=Expand-CleanPath "$($p.InstallLocation)"
if($loc -and (Test-Path -LiteralPath $loc)){
$exes=@(Get-ChildItem -LiteralPath $loc -Filter '*.exe'|Where-Object{!($_.BaseName -match $script:badExeRe)})
if($exes.Count -eq 1){$foundExe=$exes[0].FullName}
elseif($exes.Count -gt 1){
$dnLow=$dn.ToLower()
$matched=$exes|Where-Object{$dnLow.Contains($_.BaseName.ToLower())}|Select-Object -First 1
if($matched){$foundExe=$matched.FullName}
}
}
}
if($foundExe){Add-VmraCandidate $dn $foundExe '' $foundExe $false}
}
}
Write-VmraOut @{items=$list;truncated=$truncated}"#
}

/// 免客户端直通：5 层全量扫描虚拟机可添加应用
pub fn guest_scan_candidates(
    custom_vmrun: &str,
    vm: &VmRecord,
) -> Result<CandidateScanResult, String> {
    let script = build_scan_candidates_ps_script();
    let raw = run_guest_ps_and_fetch(custom_vmrun, vm, script, Duration::from_secs(90))?;
    let parsed: RawScanPayload =
        serde_json::from_str(&raw).map_err(|e| format!("解析扫描结果失败: {}", e))?;
    Ok(CandidateScanResult {
        items: parsed.items,
        truncated: parsed.truncated,
    })
}

fn build_delete_apps_ps_script(aliases: &[String]) -> Result<String, String> {
    for a in aliases {
        if !is_safe_alias(a) {
            return Err(format!("检测到不安全的应用别名「{}」，已拒绝执行注册表删除", a));
        }
    }
    let mut script = format!(
        "$ErrorActionPreference='Stop'\n$base='{}'\n",
        TS_ALLOWLIST_APPS_REG
    );
    for a in aliases {
        let _ = writeln!(
            script,
            "$target=Join-Path $base '{}';if(Test-Path -LiteralPath $target){{Remove-Item -LiteralPath $target -Recurse -Force}}",
            ps_single_quote_escape(a),
        );
    }
    script.push_str("Write-VmraOut @{ok=$true}\n");
    Ok(script)
}

/// 免客户端直通：安全批量删除一个或多个 RemoteApp 注册表项（强校验别名 + 单引号 LiteralPath）
pub fn guest_delete_apps_batch(
    custom_vmrun: &str,
    vm: &VmRecord,
    aliases: &[String],
) -> Result<(), String> {
    if aliases.is_empty() {
        return Ok(());
    }
    let script = build_delete_apps_ps_script(aliases)?;
    let _ = run_guest_ps_and_fetch(custom_vmrun, vm, &script, Duration::from_secs(45))?;
    Ok(())
}

#[derive(Deserialize)]
struct PublishRespItem {
    alias: String,
    #[serde(default)]
    exists: bool,
    #[serde(default)]
    icon_png_b64: Option<String>,
}

fn build_publish_apps_ps_script(
    base_reg_path: &str,
    apps: &[PublishedApp],
    skip_icon_aliases: &HashSet<String>,
) -> String {
    let mut script = format!(
        "$ErrorActionPreference='Stop'\n\
         try {{ Add-Type -AssemblyName System.Drawing }} catch {{}}\n\
         $base='{base}'\n\
         $appsRoot=Join-Path $base 'Applications'\n\
         if(-not (Test-Path -LiteralPath $base)){{New-Item -Path $base -Force|Out-Null}}\n\
         if(-not (Test-Path -LiteralPath $appsRoot)){{New-Item -Path $appsRoot -Force|Out-Null}}\n\
         Set-ItemProperty -LiteralPath $base -Name 'fDisabledAllowList' -Value 0 -Type DWord\n\
         $results=New-Object System.Collections.ArrayList\n",
        base = ps_single_quote_escape(base_reg_path),
    );

    for app in apps {
        let cmd_setting = if app.cmdline.trim().is_empty() { 1 } else { 2 };
        let need_icon = if app.icon_png_b64.is_none() && !skip_icon_aliases.contains(&app.alias) {
            "true"
        } else {
            "false"
        };
        let _ = write!(
            script,
            "$alias='{alias}';$exePath='{path}';$k=Join-Path $appsRoot $alias\n\
             if(-not (Test-Path -LiteralPath $k)){{New-Item -Path $k -Force|Out-Null}}\n\
             Set-ItemProperty -LiteralPath $k -Name 'Name' -Value '{name}'\n\
             Set-ItemProperty -LiteralPath $k -Name 'Path' -Value $exePath\n\
             Set-ItemProperty -LiteralPath $k -Name 'VPath' -Value $exePath\n\
             Set-ItemProperty -LiteralPath $k -Name 'IconPath' -Value $exePath\n\
             Set-ItemProperty -LiteralPath $k -Name 'IconIndex' -Value 0 -Type DWord\n\
             Set-ItemProperty -LiteralPath $k -Name 'CommandLineSetting' -Value {cmd_setting} -Type DWord\n\
             Set-ItemProperty -LiteralPath $k -Name 'RequiredCommandLine' -Value '{cmd}'\n\
             Set-ItemProperty -LiteralPath $k -Name 'ShowInTSWA' -Value 0 -Type DWord\n\
             $exists=Test-Path -LiteralPath $exePath\n\
             $b64=if($exists -and ${need_icon}){{Get-VmraIconB64 $exePath}}else{{$null}}\n\
             [void]$results.Add(@{{alias=$alias;exists=$exists;icon_png_b64=$b64}})\n",
            alias = ps_single_quote_escape(&app.alias),
            name = ps_single_quote_escape(&app.name),
            path = ps_single_quote_escape(&app.path),
            cmd = ps_single_quote_escape(app.cmdline.trim()),
            cmd_setting = cmd_setting,
            need_icon = need_icon,
        );
    }
    script.push_str("Write-VmraOut $results\n");
    script
}

fn map_publish_outcome(apps: &[PublishedApp], items: Vec<PublishRespItem>) -> PublishBatchOutcome {
    let path_by_alias: HashMap<&str, &str> = apps
        .iter()
        .map(|a| (a.alias.as_str(), a.path.as_str()))
        .collect();
    let mut outcome = PublishBatchOutcome::default();
    for it in items {
        if !it.exists {
            if let Some(&path) = path_by_alias.get(it.alias.as_str()) {
                outcome.missing_paths.push(path.to_string());
            }
        }
        if let Some(b64) = it.icon_png_b64 {
            outcome.extracted_icons.insert(it.alias, b64);
        }
    }
    outcome
}

/// 免客户端直通：单次脚本批量发布应用（安全单引号 LiteralPath、无损增量建键绝不清空旧应用、正确设置 CommandLineSetting）
pub fn guest_publish_apps_batch(
    custom_vmrun: &str,
    vm: &VmRecord,
    apps: &[PublishedApp],
    skip_icon_aliases: &HashSet<String>,
) -> Result<PublishBatchOutcome, String> {
    if apps.is_empty() {
        return Ok(PublishBatchOutcome::default());
    }
    for app in apps {
        if !is_safe_alias(&app.alias) {
            return Err(format!(
                "{}: {}",
                tr("应用别名含非法字符，已阻止写入", "Invalid characters in app alias"),
                app.alias
            ));
        }
    }
    let script = build_publish_apps_ps_script(TS_ALLOWLIST_REG_BASE, apps, skip_icon_aliases);
    let raw = run_guest_ps_and_fetch(custom_vmrun, vm, &script, Duration::from_secs(60))?;
    let items = parse_json_array::<PublishRespItem>(&raw)?;
    Ok(map_publish_outcome(apps, items))
}

/// 快速路径回退缓存 IP 的 ARP/MAC 归属核验：
/// 若 `.vmx` 存在已知网卡 MAC，必须拒绝任何 MAC 冲突条目，并且仅在 ARP 表中明确命中 `(last_ip, 任一本机 MAC)` 时才放行
/// （同时兼容 NAT + Host-Only 双网卡虚拟机）；无法通过 ARP 证实归属时返回 `None`，交由慢速唤醒路径通过 VMware Tools 获取实时 IP。
fn verify_quick_fallback_ip_with_arp(
    vm_macs: &[String],
    arp_rows: &[(String, String)],
    last_ip: &str,
) -> Option<String> {
    let clean = last_ip.trim();
    if !is_usable_guest_ipv4(clean) {
        return None;
    }
    if vm_macs.is_empty() {
        return Some(clean.to_string());
    }
    if arp_ip_conflicts_with_macs(vm_macs, arp_rows, clean) {
        return None;
    }
    let ip_belongs_to_vm = arp_rows
        .iter()
        .any(|(ip, mac)| ip == clean && vm_macs.iter().any(|m| m == mac));
    ip_belongs_to_vm.then(|| clean.to_string())
}

/// 快速检查目标 VM 是否已在运行且 RDP 端口立即可用（核实归属防 IP 漂移错连）
pub fn quick_check_vm_ready_ip(custom_vmrun: &str, vm: &VmRecord) -> Option<String> {
    let (vmrun, drv) = locate_vmrun_with_type(custom_vmrun)?;
    let running = list_running_vmx(&vmrun, drv);
    if !running.contains(&normalize_vmx_key(&vm.vmx_path)) {
        return None;
    }
    let vm_macs = read_vmx_meta(&vm.vmx_path)
        .map(|m| m.macs)
        .unwrap_or_default();
    if let Some(live_ip) =
        query_guest_ip_with_macs(&vmrun, drv, &vm.vmx_path, Some(vm_macs.as_slice()))
    {
        if is_tcp_open(&live_ip, vm.rdp_port, 500) {
            return Some(live_ip);
        }
        return None;
    }
    // Tools 暂未返回 IP 时，仅在已确认本 VM 正在运行、端口可达且 ARP/MAC 明确证实归属本机时才接受缓存 last_ip
    let last_ip = vm.last_ip.trim();
    if is_usable_guest_ipv4(last_ip) && is_tcp_open(last_ip, vm.rdp_port, 500) {
        let rows = if vm_macs.is_empty() {
            Vec::new()
        } else {
            read_host_arp_entries()
        };
        return verify_quick_fallback_ip_with_arp(&vm_macs, &rows, last_ip);
    }
    None
}

/// 唤醒等待的结构化阶段（替代脆弱的子串匹配，供快捷方式进度浮窗三阶段步骤条精确驱动）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WakeStage {
    Waking,
    WaitingNetwork,
    Launching,
}

impl WakeStage {
    pub fn step_index(self) -> usize {
        match self {
            Self::Waking => 0,
            Self::WaitingNetwork => 1,
            Self::Launching => 2,
        }
    }
}

#[derive(Debug, Clone)]
pub struct WakeProgress {
    pub stage: WakeStage,
    pub message: String,
}

/// 自动唤醒 VMware 虚拟机并等待目标 RDP 端口就绪，返回最新验证过的 Guest IP（薄泛型壳避免多份单态化膨胀）
pub fn ensure_vm_awake_and_get_ip<F>(
    custom_vmrun: &str,
    vm: &VmRecord,
    cancel: Option<Arc<AtomicBool>>,
    mut on_progress: F,
) -> Result<String, String>
where
    F: FnMut(WakeProgress),
{
    ensure_vm_awake_and_get_ip_impl(custom_vmrun, vm, cancel, &mut on_progress)
}

fn ensure_vm_awake_and_get_ip_impl(
    custom_vmrun: &str,
    vm: &VmRecord,
    cancel: Option<Arc<AtomicBool>>,
    on_progress: &mut dyn FnMut(WakeProgress),
) -> Result<String, String> {
    let is_cancelled = || {
        cancel
            .as_ref()
            .map(|c| c.load(Ordering::Relaxed))
            .unwrap_or(false)
    };

    if !Path::new(&vm.vmx_path).exists() {
        return Err(if crate::i18n::is_en() {
            format!("VM configuration file not found: {}", vm.vmx_path)
        } else {
            format!("虚拟机配置文件不存在：{}", vm.vmx_path)
        });
    }

    let (vmrun, drv) = locate_vmrun_with_type(custom_vmrun).ok_or_else(|| {
        tr(
            "未找到 VMware vmrun.exe，请确认已安装 VMware Workstation 或 Player",
            "VMware vmrun.exe not found. Please ensure VMware Workstation or Player is installed.",
        )
        .to_string()
    })?;

    // 进入唤醒循环前单次预读取 .vmx 网卡 MAC，避免循环内反复读盘
    let vm_macs = read_vmx_meta(&vm.vmx_path)
        .map(|m| m.macs)
        .unwrap_or_default();

    // 1. 先核实本机是否已在运行，杜绝停机时旧 IP 漂移连到别的虚拟机
    let running = list_running_vmx(&vmrun, drv);
    let already_running = running.contains(&normalize_vmx_key(&vm.vmx_path));

    if already_running {
        if let Some(live_ip) =
            query_guest_ip_with_macs(&vmrun, drv, &vm.vmx_path, Some(vm_macs.as_slice()))
        {
            if is_tcp_open(&live_ip, vm.rdp_port, 500) {
                on_progress(WakeProgress {
                    stage: WakeStage::Launching,
                    message: if crate::i18n::is_en() {
                        format!("VM '{}' ready ({}:{}), launching...", vm.name, live_ip, vm.rdp_port)
                    } else {
                        format!("「{}」已就绪（{}:{}），正在拉起...", vm.name, live_ip, vm.rdp_port)
                    },
                });
                return Ok(live_ip);
            }
        }
    } else {
        if is_cancelled() {
            return Err(tr("已取消启动", "Launch cancelled").into());
        }
        on_progress(WakeProgress {
            stage: WakeStage::Waking,
            message: if crate::i18n::is_en() {
                format!(
                    "Waking VM '{}' ({})...",
                    vm.name,
                    if vm.headless_wake { "headless" } else { "windowed" }
                )
            } else {
                format!(
                    "正在{}唤醒虚拟机「{}」...",
                    if vm.headless_wake { "后台无头" } else { "前台窗口" },
                    vm.name
                )
            },
        });
        let mode = if vm.headless_wake { "nogui" } else { "gui" };
        let mut cmd = vmrun_base_cmd(&vmrun, drv);
        cmd.args(["start", &vm.vmx_path, mode]);
        let (ok, stdout, stderr) = run_cmd_with_timeout(&mut cmd, Duration::from_secs(45))?;
        if !ok {
            return Err(format!(
                "{}: {}",
                tr("VMware 启动失败", "VMware start failed"),
                format_vmrun_error(&vmrun, &stdout, &stderr)
            ));
        }
    }

    // 2. 轮询获取最新 Guest IP 并等待自定义 RDP 端口就绪
    let effective_secs = vm.effective_wake_timeout_secs();
    let timeout = Duration::from_secs(effective_secs as u64);
    let start = Instant::now();
    let mut current_ip = String::new();
    let last_ip_clean = vm.last_ip.trim().to_string();

    while start.elapsed() < timeout {
        if is_cancelled() {
            return Err(tr("已取消唤醒等待", "Wake wait cancelled").into());
        }
        if let Some(ip) = query_guest_ip_via_vmrun(&vmrun, drv, &vm.vmx_path) {
            current_ip = ip;
        } else {
            let arp_ip = if !vm_macs.is_empty() {
                let rows = read_host_arp_entries();
                lookup_ip_by_macs(&vm_macs, &rows)
            } else {
                None
            };

            if let Some(ip) = arp_ip {
                current_ip = ip;
            } else if start.elapsed() >= Duration::from_secs(4)
                && is_usable_guest_ipv4(&last_ip_clean)
                && is_tcp_open(&last_ip_clean, vm.rdp_port, 500)
            {
                if vm_macs.is_empty() {
                    current_ip = last_ip_clean.clone();
                } else {
                    // 探测端口可能刷新宿主机内核 ARP 缓存；拉取新鲜 ARP 快照做 MAC 匹配与冲突核验
                    let rows = read_host_arp_entries();
                    if let Some(verified) = lookup_ip_by_macs(&vm_macs, &rows) {
                        current_ip = verified;
                    } else if !arp_ip_conflicts_with_macs(&vm_macs, &rows, &last_ip_clean) {
                        current_ip = last_ip_clean.clone();
                    }
                }
            }
        }
        if !current_ip.is_empty() && is_tcp_open(&current_ip, vm.rdp_port, 700) {
            on_progress(WakeProgress {
                stage: WakeStage::Launching,
                message: if crate::i18n::is_en() {
                    format!("Network ready ({}:{}), launching...", current_ip, vm.rdp_port)
                } else {
                    format!("网络已就绪（{}:{}），正在拉起应用...", current_ip, vm.rdp_port)
                },
            });
            thread::sleep(Duration::from_millis(500));
            return Ok(current_ip);
        }
        let elapsed_secs = start.elapsed().as_secs().min(effective_secs as u64);
        on_progress(WakeProgress {
            stage: WakeStage::WaitingNetwork,
            message: if crate::i18n::is_en() {
                format!(
                    "Waiting for '{}' network & RDP({}) ({}/{}s) IP: {}...",
                    vm.name,
                    vm.rdp_port,
                    elapsed_secs,
                    effective_secs,
                    if current_ip.is_empty() {
                        "resolving"
                    } else {
                        &current_ip
                    }
                )
            } else {
                format!(
                    "等待「{}」网络与 RDP({}) 就绪 ({}/{}s) IP: {}...",
                    vm.name,
                    vm.rdp_port,
                    elapsed_secs,
                    effective_secs,
                    if current_ip.is_empty() {
                        "获取中"
                    } else {
                        &current_ip
                    }
                )
            },
        });
        thread::sleep(Duration::from_millis(1000));
    }

    Err(if crate::i18n::is_en() {
        format!(
            "Timed out waiting for '{}' ({}s). Check VMware Tools and inbound firewall TCP port {}.",
            vm.name, effective_secs, vm.rdp_port
        )
    } else {
        format!(
            "等待虚拟机「{}」就绪超时（{}s），请检查 VMware Tools 运行状态与防火墙 TCP {} 端口。",
            vm.name, effective_secs, vm.rdp_port
        )
    })
}

/// 开机后后台静默等待 Guest IP 就绪（最多 45 秒，拿到立刻返回，供 UI 异步刷新 IP）
pub fn wait_for_guest_ip_after_boot(custom_vmrun: &str, vmx_path: &str) -> Option<String> {
    let (vmrun, drv) = locate_vmrun_with_type(custom_vmrun)?;
    let vm_macs = read_vmx_meta(vmx_path).map(|m| m.macs).unwrap_or_default();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(45) {
        if let Some(ip) = query_guest_ip_with_macs(&vmrun, drv, vmx_path, Some(vm_macs.as_slice())) {
            return Some(ip);
        }
        thread::sleep(Duration::from_secs(3));
    }
    None
}

/// 虚拟机电源操作类型
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VmPowerAction {
    StartHeadless,
    StartGui,
    Suspend,
    ShutdownSoft,
    PowerOffHard,
    Restart,
}

impl VmPowerAction {
    /// 电源动作执行成功后的预期虚拟机运行态（由主程序与系统托盘共同复用）
    pub fn next_run_state(self) -> VmRunState {
        match self {
            VmPowerAction::StartHeadless | VmPowerAction::StartGui | VmPowerAction::Restart => {
                VmRunState::Running
            }
            VmPowerAction::Suspend => VmRunState::Suspended,
            VmPowerAction::ShutdownSoft | VmPowerAction::PowerOffHard => VmRunState::Stopped,
        }
    }

    /// 挂起/关机/断电/重启前是否应先断开连向该虚拟机的 RDP 会话，杜绝 0x204 断连弹窗
    pub fn should_disconnect_rdp_first(self) -> bool {
        matches!(
            self,
            VmPowerAction::Suspend
                | VmPowerAction::ShutdownSoft
                | VmPowerAction::PowerOffHard
                | VmPowerAction::Restart
        )
    }
}

/// 在执行挂起/关机/断电/重启前精准断开宿主机连向该虚拟机 RDP 端点的 `mstsc.exe`：
/// 优先实时探测当前 Guest IP（防 DHCP 换 IP 后误断另一台虚拟机或断不开自身）；
/// 若实时查询未就绪再回退缓存 IP，并校验不与其他运行中虚拟机共享同端点防误杀。
/// 精准断开宿主机连向目标虚拟机的 `mstsc.exe` 远程会话（不挂起、不关机，绝不误伤他机连接）。
/// 优先命中缓存 `last_ip` 且无同端点并发冲突时直接秒断（0 次 `vmrun` 调用）；未命中时再查实时 IP 兜底。
pub fn disconnect_vm_rdp_sessions(
    custom_vmrun: &str,
    vmx_path: &str,
    cached_last_ip: &str,
    rdp_port: u16,
    peer_running_endpoints: &[(String, u16)],
) -> usize {
    let fallback = cached_last_ip.trim();
    let conflicts_with_peer = !fallback.is_empty()
        && peer_running_endpoints
            .iter()
            .any(|(pip, pport)| *pport == rdp_port && pip.trim().eq_ignore_ascii_case(fallback));
    if !fallback.is_empty()
        && !conflicts_with_peer
        && win_api::has_active_mstsc_for_endpoint(fallback, rdp_port)
    {
        return win_api::disconnect_mstsc_sessions_for_endpoint(fallback, rdp_port);
    }
    if let Some(live_ip) = query_live_guest_ip_fast(custom_vmrun, vmx_path) {
        return win_api::disconnect_mstsc_sessions_for_endpoint(&live_ip, rdp_port);
    }
    if fallback.is_empty() || conflicts_with_peer {
        return 0;
    }
    win_api::disconnect_mstsc_sessions_for_endpoint(fallback, rdp_port)
}

pub fn disconnect_rdp_before_power(
    custom_vmrun: &str,
    vmx_path: &str,
    cached_last_ip: &str,
    rdp_port: u16,
    peer_running_endpoints: &[(String, u16)],
    action: VmPowerAction,
) -> usize {
    if !action.should_disconnect_rdp_first() {
        return 0;
    }
    disconnect_vm_rdp_sessions(
        custom_vmrun,
        vmx_path,
        cached_last_ip,
        rdp_port,
        peer_running_endpoints,
    )
}

/// 生成客户机交互会话内静默广播 `TaskbarCreated` 的纯 ASCII 路径无关 PowerShell 脚本：
/// - 采用纯内存 .NET `DefinePInvokeMethod` 动态绑定 `user32.dll`，完全不调用 `Add-Type` / `csc.exe` / `cvtres.exe`，
///   耗时仅 ~30ms 且物理杜绝编译子进程闪黑框，兼容 PowerShell 2.0–5.1 (Win7–Win11)；
/// - 立即广播一次后按 `extra_delays_secs` 顺延补刷（如 `&[5, 20]` 对应 5s / 10s / 30s），
///   顺延前先核验 `rdpinit` 仍在运行，断开则提前退出并由 `$MyInvocation.MyCommand.Path` 自动清理同名 `.vbs` 与 `.ps1`。
fn build_taskbar_broadcast_ps_script(extra_delays_secs: &[u64]) -> String {
    let delays_lit = if extra_delays_secs.is_empty() {
        "@()".to_string()
    } else {
        let joined: Vec<String> = extra_delays_secs.iter().map(|s| s.to_string()).collect();
        format!("@({})", joined.join(","))
    };
    format!(
        "$ErrorActionPreference='SilentlyContinue'\n\
         try {{\n\
         $asm=[AppDomain]::CurrentDomain.DefineDynamicAssembly((New-Object Reflection.AssemblyName 'VmraTrayAsm'),[Reflection.Emit.AssemblyBuilderAccess]::Run)\n\
         $mod=$asm.DefineDynamicModule('VmraTrayMod')\n\
         $tb=$mod.DefineType('VmraU32',[Reflection.TypeAttributes]'Public,Abstract,Sealed,BeforeFieldInit')\n\
         $ma=[Reflection.MethodAttributes]'Public,Static,PinvokeImpl'\n\
         $cc=[Reflection.CallingConventions]::Standard\n\
         $ca=[Runtime.InteropServices.CallingConvention]::Winapi\n\
         $cs=[Runtime.InteropServices.CharSet]::Unicode\n\
         $m1=$tb.DefinePInvokeMethod('RegisterWindowMessageW','user32.dll',$ma,$cc,[uint32],@([string]),$ca,$cs)\n\
         $m1.SetImplementationFlags($m1.GetMethodImplementationFlags() -bor [Reflection.MethodImplAttributes]::PreserveSig)\n\
         $m2=$tb.DefinePInvokeMethod('PostMessageW','user32.dll',$ma,$cc,[bool],@([IntPtr],[uint32],[IntPtr],[IntPtr]),$ca,$cs)\n\
         $m2.SetImplementationFlags($m2.GetMethodImplementationFlags() -bor [Reflection.MethodImplAttributes]::PreserveSig)\n\
         $t=$tb.CreateType()\n\
         $m=$t::RegisterWindowMessageW('TaskbarCreated')\n\
         if($m -ne 0){{\n\
         [void]$t::PostMessageW([IntPtr]0xffff,$m,[IntPtr]::Zero,[IntPtr]::Zero)\n\
         foreach($d in {delays}){{\n\
         Start-Sleep -Seconds $d\n\
         if(-not (Get-Process -Name 'rdpinit' -ErrorAction SilentlyContinue)){{break}}\n\
         [void]$t::PostMessageW([IntPtr]0xffff,$m,[IntPtr]::Zero,[IntPtr]::Zero)\n\
         }}\n\
         }}\n\
         }} finally {{\n\
         $self=$MyInvocation.MyCommand.Path\n\
         if($self){{\n\
         $vbs=[System.IO.Path]::ChangeExtension($self,'.vbs')\n\
         Remove-Item -LiteralPath $vbs,$self -Force -ErrorAction SilentlyContinue\n\
         }}\n\
         }}\n",
        delays = delays_lit,
    )
}

/// 生成通过 Windows 原生 GUI 子系统 `wscript.exe` 以 `SW_HIDE (0)` 零黑框启动同名 `.ps1` 的纯 ASCII `.vbs` 包装器
/// （动态基于 `WScript.ScriptFullName` 推导 `.ps1` 路径，天然支持中文/空格用户名且零编码乱码风险）。
fn build_silent_vbs_launcher() -> String {
    "p = Left(WScript.ScriptFullName, Len(WScript.ScriptFullName) - 4) & \".ps1\"\r\n\
     CreateObject(\"WScript.Shell\").Run \"C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File \"\"\" & p & \"\"\"\", 0, False\r\n"
        .to_string()
}

/// 生成在非交互 `vmrun runProgramInGuest` 中运行的引导脚本：
/// - 在纯 RemoteApp (`rdpinit.exe`) 会话里没有 `explorer.exe` / `vmtoolsd -n vmusr`，
///   `vmrun -interactive` 会直接报 `The specified guest user must be logged in interactively`；
/// - 改为通过 Windows 原生 `Schedule.Service` COM 创建一次性隐藏任务（`LogonType = 3` / `TASK_LOGON_INTERACTIVE_TOKEN`），
///   由 Task Scheduler 直接投递到当前用户活跃的 RemoteApp 交互会话中执行无黑框 `wscript.exe`（禁用 WSH 时回退 `powershell.exe`）；
/// - 交互脚本写入当前用户自己的 `%LOCALAPPDATA%\Temp`（通过 `ProfileList\<SID>` 精准定位，避开 `C:\Windows\Temp` 对未提升交互令牌 `Access Denied` 的权限坑）；
/// - 触发后立即删除计划任务并清理引导脚本，失败时将精简诊断写入 `guest_err` 供宿主机回传定位。
fn build_taskbar_bootstrap_ps_script(
    stamp: &str,
    guest_boot: &str,
    guest_err: &str,
    broadcast_ps: &str,
    vbs_launcher: &str,
) -> String {
    use base64::Engine as _;
    let ps_b64 = base64::engine::general_purpose::STANDARD.encode(broadcast_ps.as_bytes());
    let vbs_b64 = base64::engine::general_purpose::STANDARD.encode(vbs_launcher.as_bytes());
    let task_name = format!("VMRA_TraySync_{}", stamp);
    format!(
        "$ErrorActionPreference='Stop'\n\
         $boot='{boot}'\n\
         $errFile='{err_file}'\n\
         $tn='{tn}'\n\
         $ps=''\n\
         $vbs=''\n\
         $launched=$false\n\
         $folder=$null\n\
         $diag=New-Object System.Collections.ArrayList\n\
         try {{\n\
         $id=[System.Security.Principal.WindowsIdentity]::GetCurrent()\n\
         $uid=$id.Name\n\
         $sid=$id.User.Value\n\
         $dir=''\n\
         try {{\n\
         $prof=(Get-ItemProperty -LiteralPath ('HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\ProfileList\\'+$sid) -Name ProfileImagePath -ErrorAction SilentlyContinue).ProfileImagePath\n\
         if($prof){{\n\
         $tdir=Join-Path $prof 'AppData\\Local\\Temp'\n\
         if(-not (Test-Path -LiteralPath $tdir)){{New-Item -ItemType Directory -Path $tdir -Force -ErrorAction SilentlyContinue | Out-Null}}\n\
         if(Test-Path -LiteralPath $tdir){{$dir=$tdir}}\n\
         }}\n\
         }} catch {{}}\n\
         if(-not $dir){{\n\
         $lad=[Environment]::GetFolderPath('LocalApplicationData')\n\
         if($lad -and (-not $lad.StartsWith($env:SystemRoot,[System.StringComparison]::OrdinalIgnoreCase))){{\n\
         $tdir=Join-Path $lad 'Temp'\n\
         if(Test-Path -LiteralPath $tdir){{$dir=$tdir}}\n\
         }}\n\
         }}\n\
         if(-not $dir){{$dir='C:\\Users\\Public'}}\n\
         $ps=Join-Path $dir 'vmra_tray_{stamp}.ps1'\n\
         $vbs=Join-Path $dir 'vmra_tray_{stamp}.vbs'\n\
         [System.IO.File]::WriteAllBytes($ps,[System.Convert]::FromBase64String('{ps_b64}'))\n\
         [System.IO.File]::WriteAllBytes($vbs,[System.Convert]::FromBase64String('{vbs_b64}'))\n\
         $svc=New-Object -ComObject Schedule.Service\n\
         $svc.Connect()\n\
         $folder=$svc.GetFolder('\\')\n\
         $cands=New-Object System.Collections.ArrayList\n\
         if(Test-Path -LiteralPath 'C:\\Windows\\System32\\wscript.exe'){{\n\
         [void]$cands.Add(@('wscript','C:\\Windows\\System32\\wscript.exe',('//B //Nologo \"'+$vbs+'\"')))\n\
         }}\n\
         [void]$cands.Add(@('ps','C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe',('-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File \"'+$ps+'\"')))\n\
         foreach($c in $cands){{\n\
         try {{\n\
         $td=$svc.NewTask(0)\n\
         $td.Settings.Enabled=$true\n\
         $td.Settings.Hidden=$true\n\
         $td.Settings.AllowDemandStart=$true\n\
         $td.Settings.DisallowStartIfOnBatteries=$false\n\
         $td.Settings.StopIfGoingOnBatteries=$false\n\
         $td.Settings.ExecutionTimeLimit='PT2M'\n\
         $td.Principal.UserId=$uid\n\
         $td.Principal.LogonType=3\n\
         $act=$td.Actions.Create(0)\n\
         $act.Path=$c[1]\n\
         $act.Arguments=$c[2]\n\
         $task=$folder.RegisterTaskDefinition($tn,$td,6,$null,$null,3)\n\
         $null=$task.Run($null)\n\
         $r=267011\n\
         for($i=0;$i -lt 10;$i++){{\n\
         Start-Sleep -Milliseconds 350\n\
         $r=$task.LastTaskResult\n\
         if($r -eq 0 -or $r -eq 267009){{$launched=$true;break}}\n\
         if($r -ne 267011 -and $r -ne 267045){{break}}\n\
         }}\n\
         if($launched){{break}}\n\
         [void]$diag.Add(($c[0]+('=0x{{0:X8}}' -f [int]$r)))\n\
         if($r -eq -2147023584){{break}}\n\
         }} catch {{\n\
         [void]$diag.Add(($c[0]+'_err='+$_.Exception.Message))\n\
         }}\n\
         }}\n\
         if(-not $launched){{\n\
         $msg='uid='+$uid+'; dir='+$dir+'; '+($diag -join '; ')\n\
         [System.IO.File]::WriteAllText($errFile,$msg,[System.Text.Encoding]::UTF8)\n\
         exit 1\n\
         }}\n\
         }} catch {{\n\
         try{{[System.IO.File]::WriteAllText($errFile,('fatal='+$_.Exception.Message),[System.Text.Encoding]::UTF8)}}catch{{}}\n\
         exit 1\n\
         }} finally {{\n\
         if($null -ne $folder){{try{{$folder.DeleteTask($tn,0)}}catch{{}}}}\n\
         Remove-Item -LiteralPath $boot -Force -ErrorAction SilentlyContinue\n\
         if(-not $launched){{\n\
         if($vbs){{Remove-Item -LiteralPath $vbs -Force -ErrorAction SilentlyContinue}}\n\
         if($ps){{Remove-Item -LiteralPath $ps -Force -ErrorAction SilentlyContinue}}\n\
         }}\n\
         }}\n",
        boot = ps_single_quote_escape(guest_boot),
        err_file = ps_single_quote_escape(guest_err),
        tn = ps_single_quote_escape(&task_name),
        stamp = ps_single_quote_escape(stamp),
        ps_b64 = ps_b64,
        vbs_b64 = vbs_b64,
    )
}

/// 免客户端直通：通过非交互 `vmrun runProgramInGuest` + Windows 原生 `Schedule.Service`
/// (`TASK_LOGON_INTERACTIVE_TOKEN`) 将静默广播脚本投递到客户机当前用户的 RemoteApp 交互会话，
/// 广播 `TaskbarCreated` 促使 QQ / 微信等应用重新注册托盘图标并同步至宿主机右下角。
fn guest_broadcast_taskbar_created(
    custom_vmrun: &str,
    vm: &VmRecord,
    extra_delays_secs: &[u64],
) -> Result<(), String> {
    if vm.username.trim().is_empty() || vm.password.is_empty() {
        return Err(tr(
            "请先填写虚拟机管理员用户名和密码后再刷新托盘",
            "Please configure the guest administrator username and password first.",
        )
        .into());
    }
    let (vmrun, drv) = locate_vmrun_with_type(custom_vmrun).ok_or_else(|| {
        tr(
            "未找到 VMware vmrun.exe，请确认本机已安装 VMware Workstation 或 Player",
            "VMware vmrun.exe not found. Please ensure VMware Workstation or Player is installed.",
        )
        .to_string()
    })?;

    let stamp = &uuid::Uuid::new_v4().to_string()[..8];
    let host_boot = std::env::temp_dir().join(format!("vmra_tray_boot_{}.ps1", stamp));
    let host_err = std::env::temp_dir().join(format!("vmra_tray_err_{}.txt", stamp));
    let guest_boot = format!(r"C:\Windows\Temp\vmra_tray_boot_{}.ps1", stamp);
    let guest_err = format!(r"C:\Windows\Temp\vmra_tray_err_{}.txt", stamp);

    let broadcast_ps = build_taskbar_broadcast_ps_script(extra_delays_secs);
    let vbs_launcher = build_silent_vbs_launcher();
    let bootstrap_ps = build_taskbar_bootstrap_ps_script(
        stamp,
        &guest_boot,
        &guest_err,
        &broadcast_ps,
        &vbs_launcher,
    );

    write_utf8_bom_file(&host_boot, &bootstrap_ps)?;

    let mut copy_boot = vmrun_guest_cmd(&vmrun, drv, vm);
    copy_boot.args([
        "CopyFileFromHostToGuest",
        &vm.vmx_path,
        &host_boot.to_string_lossy(),
        &guest_boot,
    ]);
    let res_copy = run_cmd_with_timeout(&mut copy_boot, Duration::from_secs(20));
    let _ = fs::remove_file(&host_boot);
    let (ok_copy, out_copy, err_copy) = res_copy?;
    if !ok_copy {
        return Err(format!(
            "{}: {}",
            tr(
                "无法向虚拟机发送托盘刷新指令",
                "Failed to send tray refresh script to guest VM",
            ),
            format_vmrun_error(&vmrun, &out_copy, &err_copy)
        ));
    }

    let mut run_boot = vmrun_guest_cmd(&vmrun, drv, vm);
    run_boot.args([
        "runProgramInGuest",
        &vm.vmx_path,
        r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
        "-NoProfile",
        "-ExecutionPolicy",
        "Bypass",
        "-WindowStyle",
        "Hidden",
        "-File",
        &guest_boot,
    ]);
    let (ok_run, out_run, err_run) =
        match run_cmd_with_timeout(&mut run_boot, Duration::from_secs(25)) {
            Ok(r) => r,
            Err(e) => {
                cleanup_guest_file(&vmrun, drv, vm, &guest_boot);
                cleanup_guest_file(&vmrun, drv, vm, &guest_err);
                return Err(e);
            }
        };
    if !ok_run {
        cleanup_guest_file(&vmrun, drv, vm, &guest_boot);
        // 仅在失败时拉回一行精简诊断信息，成功路径零额外开销
        let mut guest_diag = String::new();
        let mut copy_err = vmrun_guest_cmd(&vmrun, drv, vm);
        copy_err.args([
            "CopyFileFromGuestToHost",
            &vm.vmx_path,
            &guest_err,
            &host_err.to_string_lossy(),
        ]);
        if matches!(
            run_cmd_with_timeout(&mut copy_err, Duration::from_secs(10)),
            Ok((true, _, _))
        ) {
            if let Ok(raw) = fs::read_to_string(&host_err) {
                guest_diag = raw.trim_start_matches('\u{feff}').trim().to_string();
            }
            let _ = fs::remove_file(&host_err);
        }
        cleanup_guest_file(&vmrun, drv, vm, &guest_err);

        let detail = if !guest_diag.is_empty() {
            guest_diag
        } else {
            format_vmrun_error(&vmrun, &out_run, &err_run)
        };
        let base = tr(
            "刷新虚拟机托盘失败（请确认已有活跃远程会话且账号密码与 VMware Tools 正常）",
            "Failed to refresh guest tray icons (ensure an active remote session exists and VMware Tools / credentials are valid)",
        );
        return Err(if detail.trim().is_empty() {
            base.to_string()
        } else {
            format!("{}: {}", base, detail)
        });
    }
    Ok(())
}

/// 建连后的前密后疏托盘补刷时间表（相对 `mstsc.exe` 建连成功时刻）：
/// - 主路径：建连后 1.5s 立即派发单次 `vmrun`，脚本在虚拟机交互会话内按 `+[3, 4, 6, 10, 15, 20]` 顺延，
///   覆盖约 2s → 5s → 9s → 15s → 25s → 40s → 60s，用完即走、断开即自毁；
/// - 容错重试：若首次派发时客户机交互登录尚未完成，在建连后 5s / 10s / 20s 优雅重试并补齐至 ~60s。
const TRAY_REFRESH_CONNECT_WAIT_MAX_SECS: u64 = 25;
const TRAY_REFRESH_CHECKPOINTS_MS: &[(u64, &[u64])] = &[
    (1_500, &[3, 4, 6, 10, 15, 20]),
    (5_000, &[4, 6, 10, 15, 20]),
    (10_000, &[5, 10, 15, 20]),
    (20_000, &[10, 15, 20]),
];

/// 启动 RemoteApp 后的「建连即触发 + 60 秒前密后疏」自动静默刷托盘调度：
/// - 先以 400ms 间隔探测对应 `(ip, port)` 是否已建立活跃 `mstsc.exe` 连接（最长等 25s）；
/// - 一旦建连，约 1.5s 后单次 `vmrun` 投递覆盖 2s–60s 的前密后疏补刷序列，失败则在 5s/10s/20s 容错补发；
/// - 中途取消、未建连或远程连接已断开时立即提前退出，零额外资源浪费。
pub fn run_delayed_tray_refresh_schedule<F>(
    custom_vmrun: &str,
    vm: &VmRecord,
    live_ip: &str,
    should_continue: F,
) where
    F: Fn() -> bool,
{
    if vm.username.trim().is_empty() || vm.password.is_empty() || live_ip.trim().is_empty() {
        return;
    }

    // 阶段 1：等待 mstsc.exe 实际建立 TCP 连接（最多 25s，每秒最多查 ~2.5 次本地 TCP 表）
    let connect_deadline = Instant::now() + Duration::from_secs(TRAY_REFRESH_CONNECT_WAIT_MAX_SECS);
    let connected_at = loop {
        if !should_continue() {
            return;
        }
        if win_api::has_active_mstsc_for_endpoint(live_ip, vm.rdp_port) {
            break Instant::now();
        }
        let now = Instant::now();
        if now >= connect_deadline {
            return;
        }
        thread::sleep((connect_deadline - now).min(Duration::from_millis(400)));
    };

    // 阶段 2：按建连后前密后疏时间点派发单次 vmrun 补刷；任一轮成功或远程连接已断开即立刻退出
    for &(at_ms, extra_delays) in TRAY_REFRESH_CHECKPOINTS_MS {
        let target = Duration::from_millis(at_ms);
        while connected_at.elapsed() < target {
            if !should_continue() {
                return;
            }
            let rem = target.saturating_sub(connected_at.elapsed());
            thread::sleep(rem.min(Duration::from_millis(350)));
        }
        if !should_continue() {
            return;
        }
        if !win_api::has_active_mstsc_for_endpoint(live_ip, vm.rdp_port) {
            // 建连后又断开了：说明用户已关闭远程会话，直接终止不再无效重试
            return;
        }
        if guest_broadcast_taskbar_created(custom_vmrun, vm, extra_delays).is_ok() {
            return;
        }
    }
}

/// 快速开关/挂起/重启 VMware 虚拟机（带超时与 Workstation/Player 自适配）
pub fn vm_power_control(
    custom_vmrun: &str,
    vmx_path: &str,
    action: VmPowerAction,
) -> Result<String, String> {
    let (vmrun, drv) = locate_vmrun_with_type(custom_vmrun).ok_or_else(|| {
        tr(
            "未找到 VMware vmrun.exe，请确认已安装 VMware Workstation 或 Player",
            "vmrun.exe not found. Please verify VMware Workstation or Player is installed.",
        )
        .to_string()
    })?;

    let (args, ok_msg): ([&str; 3], &str) = match action {
        VmPowerAction::StartHeadless => (
            ["start", vmx_path, "nogui"],
            tr(
                "已后台无头启动虚拟机，正在等待获取 IP...",
                "Started VM headless, waiting for guest IP...",
            ),
        ),
        VmPowerAction::StartGui => (
            ["start", vmx_path, "gui"],
            tr(
                "已前台窗口启动虚拟机，正在等待获取 IP...",
                "Started VM in window, waiting for guest IP...",
            ),
        ),
        VmPowerAction::Suspend => (
            ["suspend", vmx_path, "soft"],
            tr("已挂起虚拟机", "VM suspended"),
        ),
        VmPowerAction::ShutdownSoft => (
            ["stop", vmx_path, "soft"],
            tr("已发送安全关机指令", "Graceful shutdown command sent"),
        ),
        VmPowerAction::PowerOffHard => (
            ["stop", vmx_path, "hard"],
            tr("已强制关闭虚拟机电源", "VM powered off forcefully"),
        ),
        VmPowerAction::Restart => (
            ["reset", vmx_path, "soft"],
            tr(
                "已发送重启指令，正在等待网络恢复...",
                "Restart command sent, waiting for network...",
            ),
        ),
    };

    let mut cmd = vmrun_base_cmd(&vmrun, drv);
    cmd.args(args);
    let (ok, stdout, stderr) = run_cmd_with_timeout(&mut cmd, Duration::from_secs(60))?;
    if !ok {
        return Err(format!(
            "{}: {}",
            tr("电源操作失败", "Power action failed"),
            format_vmrun_error(&vmrun, &stdout, &stderr)
        ));
    }
    Ok(ok_msg.to_string())
}

/// 底层核心管线：通过 `vmrun` 静默下发临时 `.ps1` 到虚拟机执行、拉回结果并彻底清理宿主机与虚拟机临时文件
fn run_guest_ps_and_fetch(
    custom_vmrun: &str,
    vm: &VmRecord,
    ps_script: &str,
    timeout: Duration,
) -> Result<String, String> {
    if vm.username.trim().is_empty() {
        return Err(tr(
            "请先填写虚拟机的 Windows 管理员用户名（用于 VMware Tools 免客户端直通）",
            "Please enter the guest Windows administrator username first (required for VMware Tools).",
        )
        .into());
    }
    if vm.password.is_empty() {
        return Err(tr(
            "请先在「设置」填写虚拟机管理员密码（VMware Tools 默认禁止空密码直通）",
            "Please enter the guest administrator password in Settings (VMware Tools blocks empty passwords).",
        )
        .into());
    }
    let (vmrun, drv) = locate_vmrun_with_type(custom_vmrun).ok_or_else(|| {
        tr(
            "未找到 VMware vmrun.exe，请确认本机已安装 VMware Workstation 或 Player",
            "VMware vmrun.exe not found. Please ensure VMware Workstation or Player is installed.",
        )
        .to_string()
    })?;

    let stamp = &uuid::Uuid::new_v4().to_string()[..8];
    let host_ps = std::env::temp_dir().join(format!("vmra_{}.ps1", stamp));
    let host_out = std::env::temp_dir().join(format!("vmra_{}.json", stamp));
    let guest_ps = format!(r"C:\Windows\Temp\vmra_{}.ps1", stamp);
    let guest_out = format!(r"C:\Windows\Temp\vmra_{}.json", stamp);

    let wrapped_script = format!(
        "$VMRA_OUT = '{}'\n{}\ntry {{\n{}\n}} finally {{\nRemove-Item -LiteralPath '{}' -Force -ErrorAction SilentlyContinue\n}}\n",
        guest_out, PS_GUEST_PRELUDE, ps_script, guest_ps
    );
    write_utf8_bom_file(&host_ps, &wrapped_script)?;

    let mut copy_in_cmd = vmrun_guest_cmd(&vmrun, drv, vm);
    copy_in_cmd.args([
        "CopyFileFromHostToGuest",
        &vm.vmx_path,
        &host_ps.to_string_lossy(),
        &guest_ps,
    ]);
    let copy_in_res = run_cmd_with_timeout(&mut copy_in_cmd, Duration::from_secs(25));
    let _ = fs::remove_file(&host_ps);

    let (ok_in, out_in, err_in) = copy_in_res?;
    if !ok_in {
        return Err(format!(
            "{}: {}",
            tr(
                "无法直通虚拟机（请确认虚拟机已开机、已安装 VMware Tools 且账号密码正确）",
                "Cannot reach guest VM (ensure it is powered on, VMware Tools is installed, and credentials are correct)",
            ),
            format_vmrun_error(&vmrun, &out_in, &err_in)
        ));
    }

    let mut run_cmd = vmrun_guest_cmd(&vmrun, drv, vm);
    run_cmd.args([
        "runProgramInGuest",
        &vm.vmx_path,
        r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
        "-NoProfile",
        "-ExecutionPolicy",
        "Bypass",
        "-WindowStyle",
        "Hidden",
        "-File",
        &guest_ps,
    ]);

    let (ok_run, out_run, err_run) = match run_cmd_with_timeout(&mut run_cmd, timeout) {
        Ok(res) => res,
        Err(e) => {
            cleanup_guest_file(&vmrun, drv, vm, &guest_ps);
            cleanup_guest_file(&vmrun, drv, vm, &guest_out);
            return Err(e);
        }
    };
    if !ok_run {
        cleanup_guest_file(&vmrun, drv, vm, &guest_ps);
        cleanup_guest_file(&vmrun, drv, vm, &guest_out);
        return Err(if i18n::is_en() {
            format!(
                "Guest script execution failed (if UAC is enabled, use built-in Administrator or set LocalAccountTokenFilterPolicy=1): {}",
                format_cmd_error(&out_run, &err_run)
            )
        } else {
            format!(
                "虚拟机内脚本执行失败（若开启了 UAC 请改用内置 Administrator 或开启 LocalAccountTokenFilterPolicy）：{}",
                format_cmd_error(&out_run, &err_run)
            )
        });
    }

    let mut copy_out_cmd = vmrun_guest_cmd(&vmrun, drv, vm);
    copy_out_cmd.args([
        "CopyFileFromGuestToHost",
        &vm.vmx_path,
        &guest_out,
        &host_out.to_string_lossy(),
    ]);
    let copy_out_res = run_cmd_with_timeout(&mut copy_out_cmd, Duration::from_secs(25));
    cleanup_guest_file(&vmrun, drv, vm, &guest_out);

    let (ok_out, out_out, err_out) = copy_out_res?;
    if !ok_out {
        let _ = fs::remove_file(&host_out);
        return Err(format!(
            "{}: {}",
            tr("未能从虚拟机拉取执行结果", "Failed to fetch script output from guest VM"),
            format_cmd_error(&out_out, &err_out)
        ));
    }

    let content = fs::read_to_string(&host_out).unwrap_or_default();
    let _ = fs::remove_file(&host_out);
    Ok(content.trim_start_matches('\u{feff}').trim().to_string())
}

fn cleanup_guest_file(vmrun: &str, drv: &str, vm: &VmRecord, guest_path: &str) {
    let mut del_cmd = vmrun_guest_cmd(vmrun, drv, vm);
    del_cmd.args(["deleteFileInGuest", &vm.vmx_path, guest_path]);
    let _ = run_cmd_with_timeout(&mut del_cmd, Duration::from_secs(10));
}

fn parse_json_array<T: serde::de::DeserializeOwned>(raw: &str) -> Result<Vec<T>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "null" {
        return Ok(Vec::new());
    }
    if trimmed.starts_with('[') {
        serde_json::from_str::<Vec<T>>(trimmed).map_err(|e| format!("解析 JSON 列表失败: {}", e))
    } else {
        let single =
            serde_json::from_str::<T>(trimmed).map_err(|e| format!("解析 JSON 对象失败: {}", e))?;
        Ok(vec![single])
    }
}

fn is_tcp_open(host: &str, port: u16, timeout_ms: u64) -> bool {
    let Ok(addrs) = format!("{}:{}", host.trim(), port).to_socket_addrs() else {
        return false;
    };
    let timeout = Duration::from_millis(timeout_ms);
    for a in addrs {
        if TcpStream::connect_timeout(&a, timeout).is_ok() {
            return true;
        }
    }
    false
}

fn parse_vmrun_list_output(stdout: &str) -> HashSet<String> {
    let mut set = HashSet::new();
    for line in stdout.lines().skip(1) {
        let s = line.trim();
        if s.len() >= 4 && s[s.len() - 4..].eq_ignore_ascii_case(".vmx") {
            set.insert(normalize_vmx_key(s));
        }
    }
    set
}

fn list_running_vmx_checked(vmrun: &str, drv: &str, timeout: Duration) -> Option<HashSet<String>> {
    let mut cmd = vmrun_base_cmd(vmrun, drv);
    cmd.arg("list");
    match run_cmd_with_timeout(&mut cmd, timeout) {
        Ok((true, stdout, _)) => Some(parse_vmrun_list_output(&stdout)),
        _ => None,
    }
}

fn list_running_vmx(vmrun: &str, drv: &str) -> HashSet<String> {
    list_running_vmx_checked(vmrun, drv, Duration::from_secs(10)).unwrap_or_default()
}

/// 返回当前所有正在运行的 VMX 规范化路径集合（未检测到 vmrun 或执行失败/超时返回 None，绝不误判为全关机）
pub fn list_running_vmx_keys(custom_vmrun: &str) -> Option<HashSet<String>> {
    let (vmrun, drv) = locate_vmrun_with_type(custom_vmrun)?;
    list_running_vmx_checked(&vmrun, drv, Duration::from_secs(5))
}

/// 轻量短超时快查一组已知虚拟机的实时运行态（仅 `vmrun list` + 本地 `.vmx` 休眠标记，不查 IP；超时返回 None 自动兜底）
pub fn refresh_vm_states_fast(
    custom_vmrun: &str,
    vmx_paths: &[String],
    timeout: Duration,
) -> Option<HashMap<String, VmRunState>> {
    if vmx_paths.is_empty() {
        return Some(HashMap::new());
    }
    let (vmrun, drv) = locate_vmrun_with_type(custom_vmrun)?;
    let running = list_running_vmx_checked(&vmrun, drv, timeout)?;
    let mut states = HashMap::with_capacity(vmx_paths.len());
    for vmx in vmx_paths {
        let key = normalize_vmx_key(vmx);
        let st = if !Path::new(vmx).exists() {
            VmRunState::Missing
        } else if running.contains(&key) {
            VmRunState::Running
        } else {
            let meta = read_vmx_meta(vmx);
            detect_vm_run_state_with_meta(vmx, &running, meta.as_ref())
        };
        states.insert(key, st);
    }
    Some(states)
}

/// 实时查询单台运行中虚拟机的 Guest IP（用于托盘隐身或 DHCP 变更时核实最新 IP）
pub fn query_live_guest_ip(custom_vmrun: &str, vmx_path: &str) -> Option<String> {
    let (vmrun, drv) = locate_vmrun_with_type(custom_vmrun)?;
    query_guest_ip_with_macs(&vmrun, drv, vmx_path, None)
}

/// 短超时快速查询单台运行中虚拟机的实时 Guest IP（仅 2 秒超时 getGuestIPAddress，用于电源断连防 IP 漂移误杀）
pub fn query_live_guest_ip_fast(custom_vmrun: &str, vmx_path: &str) -> Option<String> {
    let (vmrun, drv) = locate_vmrun_with_type(custom_vmrun)?;
    let mut cmd = vmrun_base_cmd(&vmrun, drv);
    cmd.args(["getGuestIPAddress", vmx_path]);
    if let Ok((true, stdout, _)) = run_cmd_with_timeout(&mut cmd, Duration::from_secs(2)) {
        let ip = stdout.trim();
        if is_usable_guest_ipv4(ip) {
            return Some(ip.to_string());
        }
    }
    None
}

/// 实时核实单台虚拟机当前是否处于运行状态（未找到 vmrun 或命令超时返回 None，绝不误判为关机）
pub fn is_vm_currently_running(custom_vmrun: &str, vmx_path: &str) -> Option<bool> {
    let running = list_running_vmx_keys(custom_vmrun)?;
    Some(running.contains(&normalize_vmx_key(vmx_path)))
}

/// 判断是否为有效的可直连客户机 IPv4（排除回环、APIPA 169.254.x.x、组播与全零地址）
fn is_usable_guest_ipv4(raw: &str) -> bool {
    let Ok(addr) = raw.trim().parse::<std::net::Ipv4Addr>() else {
        return false;
    };
    !addr.is_unspecified()
        && !addr.is_loopback()
        && !addr.is_link_local()
        && !addr.is_multicast()
        && !addr.is_broadcast()
}

fn query_guest_ip_via_vmrun(vmrun: &str, drv: &str, vmx_path: &str) -> Option<String> {
    // 1. 原生 getGuestIPAddress
    {
        let mut cmd = vmrun_base_cmd(vmrun, drv);
        cmd.args(["getGuestIPAddress", vmx_path]);
        if let Ok((true, stdout, _)) = run_cmd_with_timeout(&mut cmd, Duration::from_secs(5)) {
            let ip = stdout.trim();
            if is_usable_guest_ipv4(ip) {
                return Some(ip.to_string());
            }
        }
    }

    // 2. 无头模式直读 guestVar ip
    {
        let mut cmd = vmrun_base_cmd(vmrun, drv);
        cmd.args(["readVariable", vmx_path, "guestVar", "ip"]);
        if let Ok((true, stdout, _)) = run_cmd_with_timeout(&mut cmd, Duration::from_secs(5)) {
            for line in stdout.lines() {
                let ip = line.trim();
                if is_usable_guest_ipv4(ip) {
                    return Some(ip.to_string());
                }
            }
        }
    }
    None
}

/// 三级无头兼容精准 IP 探测（支持传入已预读 MAC 避免重复读盘）
fn query_guest_ip_with_macs(
    vmrun: &str,
    drv: &str,
    vmx_path: &str,
    preloaded_macs: Option<&[String]>,
) -> Option<String> {
    if let Some(ip) = query_guest_ip_via_vmrun(vmrun, drv, vmx_path) {
        return Some(ip);
    }
    let owned_macs;
    let macs = match preloaded_macs {
        Some(m) => m,
        None => {
            owned_macs = read_vmx_meta(vmx_path).map(|m| m.macs).unwrap_or_default();
            owned_macs.as_slice()
        }
    };
    if macs.is_empty() {
        return None;
    }
    let arp_rows = read_host_arp_entries();
    lookup_ip_by_macs(macs, &arp_rows)
}

fn normalize_mac(raw: &str) -> Option<String> {
    let hex: String = raw
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if hex.len() == 12 {
        Some(hex)
    } else {
        None
    }
}

fn parse_arp_table(stdout: &str) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    for line in stdout.lines() {
        let mut iter = line.split_whitespace();
        let (Some(ip), Some(mac_raw)) = (iter.next(), iter.next()) else {
            continue;
        };
        if is_usable_guest_ipv4(ip) {
            if let Some(mac) = normalize_mac(mac_raw) {
                rows.push((ip.to_string(), mac));
            }
        }
    }
    rows
}

fn read_host_arp_entries() -> Vec<(String, String)> {
    let mut cmd = Command::new(system32_tool_path("arp.exe"));
    cmd.arg("-a").creation_flags(win_api::CREATE_NO_WINDOW);
    if let Ok((true, stdout, _)) = run_cmd_with_timeout(&mut cmd, Duration::from_secs(4)) {
        parse_arp_table(&stdout)
    } else {
        Vec::new()
    }
}

fn lookup_ip_by_macs(vm_macs: &[String], arp_rows: &[(String, String)]) -> Option<String> {
    for (ip, mac) in arp_rows {
        if vm_macs.iter().any(|m| m == mac) {
            return Some(ip.clone());
        }
    }
    None
}

/// 若 ARP 表中该 IP 明确对应到别的 MAC 地址，说明发生了 IP 漂移，严禁错连
fn arp_ip_conflicts_with_macs(
    vm_macs: &[String],
    arp_rows: &[(String, String)],
    candidate_ip: &str,
) -> bool {
    if vm_macs.is_empty() {
        return false;
    }
    arp_rows
        .iter()
        .any(|(ip, mac)| ip == candidate_ip && !vm_macs.iter().any(|m| m == mac))
}

/// 解码 VMware 配置文件（`.vmls` / `.ini` / `.vmx`）中的 `|HH` 十六进制转义序列（如 `|22` 或 UTF-8 中文路径转义）
fn decode_vmware_config_value(raw: &str) -> String {
    if !raw.contains('|') {
        return raw.to_string();
    }
    let bytes = raw.as_bytes();
    let mut out_bytes: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'|' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                out_bytes.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        }
        out_bytes.push(bytes[i]);
        i += 1;
    }
    win_api::decode_windows_bytes(&out_bytes)
}

fn parse_inventory_vmls_text(text: &str) -> Vec<(String, Option<String>)> {
    let mut cfgs: HashMap<String, String> = HashMap::new();
    let mut names: HashMap<String, String> = HashMap::new();
    for line in text.lines() {
        if let Some((k, v)) = line.trim().split_once('=') {
            let k = k.trim();
            let v = decode_vmware_config_value(v.trim().trim_matches('"'));
            if v.is_empty() {
                continue;
            }
            if let Some(p) = k.strip_suffix(".config") {
                cfgs.insert(p.to_string(), v);
            } else if let Some(p) = k.strip_suffix(".displayName") {
                names.insert(p.to_string(), v);
            }
        }
    }
    cfgs.into_iter()
        .map(|(p, vmx)| {
            let name = names.remove(&p);
            (vmx, name)
        })
        .collect()
}

fn parse_preferences_ini_text(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let l = line.trim();
        let is_mru = l.starts_with("pref.mruVM") && l.contains(".filename");
        let is_opened = l.starts_with("pref.openedObj") && l.contains(".file");
        if is_mru || is_opened {
            if let Some((_, v)) = l.split_once('=') {
                let vmx = decode_vmware_config_value(v.trim().trim_matches('"'));
                if vmx.len() >= 4 && vmx[vmx.len() - 4..].eq_ignore_ascii_case(".vmx") {
                    out.push(vmx);
                }
            }
        }
    }
    out
}

fn read_vmware_inventory() -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    let Ok(appdata) = std::env::var("APPDATA") else {
        return out;
    };
    let dir = PathBuf::from(appdata).join("VMware");

    if let Ok(text) = win_api::read_text_auto_encoding(&dir.join("inventory.vmls")) {
        for (vmx, name) in parse_inventory_vmls_text(&text) {
            if Path::new(&vmx).exists() {
                out.push((vmx, name));
            }
        }
    }

    if let Ok(text) = win_api::read_text_auto_encoding(&dir.join("preferences.ini")) {
        for vmx in parse_preferences_ini_text(&text) {
            if Path::new(&vmx).exists() {
                out.push((vmx, None));
            }
        }
    }

    out
}

fn fallback_vm_name(vmx: &str) -> String {
    Path::new(vmx)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("VMware VM")
        .to_string()
}

/// 精准识别 VMware guestOS 标签与是否为 Windows（优先识别 Server 避免 windows9srv 误判为 Win10）
fn friendly_os(raw: &str) -> (String, bool) {
    let l = raw.to_ascii_lowercase();
    if l.contains("darwin") || l.contains("macos") {
        ("macOS (非Windows)".into(), false)
    } else if l.starts_with("win") {
        if l.contains("srv") || l.contains("server") || l.contains("longhorn") || l.contains("net") {
            ("WinServer".into(), true)
        } else if l.contains("windows11") {
            ("Win11".into(), true)
        } else if l.contains("windows9") || l.contains("windows10") {
            ("Win10".into(), true)
        } else if l.contains("windows8") {
            ("Win8".into(), true)
        } else if l.contains("windows7") {
            ("Win7".into(), true)
        } else {
            ("Windows".into(), true)
        }
    } else if l.contains("ubuntu") {
        ("Ubuntu (非Windows)".into(), false)
    } else if l.contains("linux")
        || l.contains("debian")
        || l.contains("centos")
        || l.contains("fedora")
        || l.contains("rhel")
        || l.contains("suse")
        || l.contains("arch")
    {
        ("Linux (非Windows)".into(), false)
    } else {
        (format!("{} (非Windows)", raw), false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detect_vm_run_state(vmx_path: &str, running_set: &HashSet<String>) -> VmRunState {
        let meta = read_vmx_meta(vmx_path);
        detect_vm_run_state_with_meta(vmx_path, running_set, meta.as_ref())
    }

    #[test]
    fn test_friendly_os_classification() {
        assert_eq!(friendly_os("windows9srv-64"), ("WinServer".into(), true));
        assert_eq!(friendly_os("windows2019srv-64"), ("WinServer".into(), true));
        assert_eq!(friendly_os("windows11-64"), ("Win11".into(), true));
        assert_eq!(friendly_os("windows9-64"), ("Win10".into(), true));
        assert_eq!(friendly_os("windows7-64"), ("Win7".into(), true));
        assert_eq!(friendly_os("ubuntu-64").1, false);
        assert_eq!(friendly_os("darwin21-64").1, false);
        assert_eq!(friendly_os("centos8-64").1, false);
    }

    #[test]
    fn test_normalize_vmx_key_and_driver_classify() {
        assert_eq!(
            normalize_vmx_key(r#"\\?\D:/VMs/Win10/Win10.vmx"#),
            normalize_vmx_key(r"d:\vms\win10\win10.vmx")
        );
        let mut reuse = String::from("old");
        normalize_vmx_key_into(r#"  "C:/VM/A.vmx"  "#, &mut reuse);
        assert_eq!(reuse, r"c:\vm\a.vmx");

        assert_eq!(
            resolve_vmrun_driver_with_host(
                Path::new(r"C:\Program Files (x86)\VMware\VMware Player\vmrun.exe"),
                false,
                true
            ),
            "player"
        );
        assert_eq!(
            resolve_vmrun_driver_with_host(
                Path::new(r"C:\Program Files (x86)\VMware\VMware Workstation\vmrun.exe"),
                true,
                false
            ),
            "ws"
        );
        assert_eq!(
            resolve_vmrun_driver_with_host(
                Path::new(r"C:\Program Files (x86)\VMware\VMware VIX\vmrun.exe"),
                false,
                true
            ),
            "player"
        );

        assert_eq!(
            build_vmware_gui_args(r"D:\vm\win10.vmx", true, false),
            vec!["-x".to_string(), r"D:\vm\win10.vmx".to_string()]
        );
        assert_eq!(
            build_vmware_gui_args(r"D:\vm\win10.vmx", true, true),
            vec![r"D:\vm\win10.vmx".to_string()]
        );
        assert_eq!(
            build_vmware_gui_args(r"D:\vm\win10.vmx", false, false),
            vec![r"D:\vm\win10.vmx".to_string()]
        );
    }

    #[test]
    fn test_parse_vmx_inventory_list_arp_conflict_and_sort() {
        let vmx_txt = r#"
displayName = "Office Win11"
guestOS = "windows11-64"
checkpoint.vmState = "Office.vmss"
ethernet0.address = "00:50:56:3B:AD:B5"
ethernet1.generatedAddress = "00:0c:29:7b:33:b0"
"#;
        let meta = parse_vmx_text(vmx_txt);
        assert_eq!(meta.display_name.as_deref(), Some("Office Win11"));
        assert_eq!(meta.guest_os.as_deref(), Some("windows11-64"));
        assert_eq!(meta.checkpoint_vm_state.as_deref(), Some("Office.vmss"));
        assert_eq!(meta.macs.len(), 2);

        let inv_txt = r#"
vmlist1.config = "D:\VMs\A\A.vmx"
vmlist1.displayName = "VM-A"
vmlist2.config = "D:\VMs\B\B.vmx"
"#;
        let inv = parse_inventory_vmls_text(inv_txt);
        assert_eq!(inv.len(), 2);
        assert!(inv.iter().any(|(p, n)| p == r"D:\VMs\A\A.vmx" && n.as_deref() == Some("VM-A")));

        let pref_txt = r#"
pref.mruVM0.filename = "D:\VMs\C\C.vmx"
pref.mruVM1.filename = "D:\not_a_vm.txt"
"#;
        assert_eq!(parse_preferences_ini_text(pref_txt), vec![r"D:\VMs\C\C.vmx"]);

        let list_out = "Total running VMs: 2\nD:\\VMs\\A\\A.vmx\nD:\\VMs\\B\\B.VMX\n";
        let run = parse_vmrun_list_output(list_out);
        assert_eq!(run.len(), 2);
        assert!(run.contains(r"d:\vms\b\b.vmx"));

        let arp_rows = vec![
            ("192.168.1.10".into(), "0050563badb5".into()),
            ("192.168.1.20".into(), "aabbccddeeff".into()),
        ];
        assert!(!arp_ip_conflicts_with_macs(&meta.macs, &arp_rows, "192.168.1.10"));
        assert!(arp_ip_conflicts_with_macs(&meta.macs, &arp_rows, "192.168.1.20"));
        assert!(!arp_ip_conflicts_with_macs(&[], &arp_rows, "192.168.1.20"));

        let mut scanned = vec![
            ScannedVm {
                name: "B".into(),
                vmx_path: "".into(),
                os_label: "".into(),
                is_windows: true,
                run_state: VmRunState::Stopped,
                guest_ip: "".into(),
            },
            ScannedVm {
                name: "Linux".into(),
                vmx_path: "".into(),
                os_label: "".into(),
                is_windows: false,
                run_state: VmRunState::Running,
                guest_ip: "".into(),
            },
            ScannedVm {
                name: "Win".into(),
                vmx_path: "".into(),
                os_label: "".into(),
                is_windows: true,
                run_state: VmRunState::Running,
                guest_ip: "".into(),
            },
        ];
        sort_scanned_vms(&mut scanned);
        assert_eq!(scanned[0].name, "Win");
        assert_eq!(scanned[1].name, "Linux");
        assert_eq!(scanned[2].name, "B");
    }

    #[test]
    fn test_delete_script_validation_and_publish_outcome_mapping() {
        assert!(build_delete_apps_ps_script(&["bad$(id)".into()]).is_err());
        let ok_s = build_delete_apps_ps_script(&["App_1".into()]).unwrap();
        assert!(ok_s.contains("Join-Path $base 'App_1'"));

        let apps = vec![
            PublishedApp {
                alias: "A".into(),
                name: "App A".into(),
                path: r"C:\a.exe".into(),
                icon_png_b64: None,
                pinned: false,
                last_launched_ts: 0,
                cmdline: String::new(),
            },
            PublishedApp {
                alias: "B".into(),
                name: "App B".into(),
                path: r"C:\b.exe".into(),
                icon_png_b64: None,
                pinned: false,
                last_launched_ts: 0,
                cmdline: String::new(),
            },
        ];
        let resp = vec![
            PublishRespItem {
                alias: "A".into(),
                exists: false,
                icon_png_b64: None,
            },
            PublishRespItem {
                alias: "B".into(),
                exists: true,
                icon_png_b64: Some("png_b64".into()),
            },
        ];
        let outcome = map_publish_outcome(&apps, resp);
        assert_eq!(outcome.missing_paths, vec![r"C:\a.exe"]);
        assert_eq!(outcome.extracted_icons.get("B").map(String::as_str), Some("png_b64"));
    }

    #[test]
    fn test_parse_json_array_variants() {
        let empty: Vec<HealthItem> = parse_json_array("").unwrap();
        assert!(empty.is_empty());
        let null_v: Vec<HealthItem> = parse_json_array("null").unwrap();
        assert!(null_v.is_empty());
        let single: Vec<HealthItem> =
            parse_json_array(r#"{"key":"os","title":"OS","level":"ok","detail":"Win11"}"#)
                .unwrap();
        assert_eq!(single.len(), 1);
        let arr: Vec<HealthItem> =
            parse_json_array(r#"[{"key":"a","title":"A","level":"ok","detail":"1"}]"#).unwrap();
        assert_eq!(arr.len(), 1);
    }

    #[test]
    fn test_ps2_json_helper_executes_on_powershell() {
        let ps = format!(
            "{}\n$obj = @(@{{ name = '微信 \"测试\"'; path = 'C:\\Program Files\\App.exe'; ok = $true; n = 3389; empty = $null }})\nWrite-Output (ConvertTo-VmraJson $obj)",
            PS_GUEST_PRELUDE
        );
        let mut cmd = Command::new("powershell.exe");
        cmd.args(["-NoProfile", "-Command", &ps])
            .creation_flags(win_api::CREATE_NO_WINDOW);
        let (ok, stdout, stderr) =
            run_cmd_with_timeout(&mut cmd, Duration::from_secs(15)).expect("PowerShell 应成功执行");
        assert!(ok, "stderr: {}", stderr);
        let parsed: serde_json::Value =
            serde_json::from_str(stdout.trim()).expect("输出应为合法 JSON");
        assert!(parsed.is_array());
        assert_eq!(parsed[0]["path"], r"C:\Program Files\App.exe");
        assert_eq!(parsed[0]["ok"], true);
        assert_eq!(parsed[0]["n"], 3389);
        assert!(parsed[0]["empty"].is_null());
    }

    #[test]
    fn test_detect_vm_run_state_four_states() {
        let dir = std::env::temp_dir().join(format!("vmra_state_test_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let vmx = dir.join("TestWin10.vmx");
        let vmss = dir.join("TestWin10.vmss");
        let vmx_str = vmx.to_string_lossy().to_string();

        let empty_run = HashSet::new();
        assert_eq!(detect_vm_run_state(&vmx_str, &empty_run), VmRunState::Missing);

        fs::write(&vmx, "displayName = \"Win10\"\nguestOS = \"windows9-64\"\n").unwrap();
        assert_eq!(detect_vm_run_state(&vmx_str, &empty_run), VmRunState::Stopped);

        fs::write(
            &vmx,
            "displayName = \"Win10\"\ncheckpoint.vmState = \"TestWin10.vmss\"\n",
        )
        .unwrap();
        fs::write(&vmss, b"dummy").unwrap();
        assert_eq!(
            detect_vm_run_state(&vmx_str, &empty_run),
            VmRunState::Suspended
        );

        let mut run_set = HashSet::new();
        run_set.insert(normalize_vmx_key(&vmx_str));
        assert_eq!(detect_vm_run_state(&vmx_str, &run_set), VmRunState::Running);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_usable_guest_ipv4_and_arp_mac_lookup() {
        assert!(is_usable_guest_ipv4("192.168.184.129"));
        assert!(is_usable_guest_ipv4("10.0.0.15"));
        assert!(!is_usable_guest_ipv4("127.0.0.1"));
        assert!(!is_usable_guest_ipv4("169.254.12.34"));
        assert!(!is_usable_guest_ipv4("0.0.0.0"));
        assert!(!is_usable_guest_ipv4("255.255.255.255"));
        assert!(!is_usable_guest_ipv4("Error: Tools not running"));

        let vmx_text = r#"
ethernet0.present = "TRUE"
ethernet0.addressType = "static"
ethernet0.address = "00:50:56:3B:AD:B5"
ethernet1.generatedAddress = "00:0c:29:7b:33:b0"
"#;
        let macs = parse_vmx_text(vmx_text).macs;
        assert_eq!(macs.len(), 2);

        let arp_sample = r#"
Interface: 192.168.184.1 --- 0x13
  Internet Address      Physical Address      Type
  192.168.184.129       00-50-56-3b-ad-b5     dynamic
  192.168.184.254       00-50-56-fc-9e-20     dynamic
  192.168.184.255       ff-ff-ff-ff-ff-ff     static
"#;
        let rows = parse_arp_table(arp_sample);
        assert_eq!(
            lookup_ip_by_macs(&macs, &rows).as_deref(),
            Some("192.168.184.129")
        );
    }

    #[test]
    fn test_publish_script_preserves_existing_registry_apps() {
        let test_base = format!(
            r"HKCU:\Software\VMRA_PublishRegTest_{}",
            &uuid::Uuid::new_v4().to_string()[..8]
        );
        let app_a = PublishedApp {
            alias: "AppA".into(),
            name: "App A".into(),
            path: r"C:\Windows\notepad.exe".into(),
            icon_png_b64: Some("dummy".into()),
            pinned: false,
            last_launched_ts: 0,
            cmdline: String::new(),
        };
        let app_b = PublishedApp {
            alias: "AppB".into(),
            name: "App B".into(),
            path: r"C:\Windows\regedit.exe".into(),
            icon_png_b64: Some("dummy".into()),
            pinned: false,
            last_launched_ts: 0,
            cmdline: String::new(),
        };

        let empty_skip = HashSet::new();
        let s1 = build_publish_apps_ps_script(&test_base, &[app_a], &empty_skip);
        let s2 = build_publish_apps_ps_script(&test_base, &[app_b], &empty_skip);
        let out_file = std::env::temp_dir().join(format!(
            "vmra_regtest_{}.json",
            &uuid::Uuid::new_v4().to_string()[..8]
        ));
        let ps_file = std::env::temp_dir().join(format!(
            "vmra_regtest_{}.ps1",
            &uuid::Uuid::new_v4().to_string()[..8]
        ));

        let combined = format!(
            "$VMRA_OUT = '{}'\n{}\ntry {{\n{}\n{}\n$names = (Get-ChildItem -LiteralPath '{}\\Applications' | ForEach-Object {{ $_.PSChildName }}) | Sort-Object\nWrite-Output ($names -join ',')\n}} finally {{\nRemove-Item -LiteralPath '{}' -Recurse -Force -ErrorAction SilentlyContinue\n}}\n",
            ps_single_quote_escape(&out_file.to_string_lossy()),
            PS_GUEST_PRELUDE,
            s1,
            s2,
            test_base,
            test_base,
        );
        write_utf8_bom_file(&ps_file, &combined).unwrap();

        let mut cmd = Command::new("powershell.exe");
        cmd.args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            &ps_file.to_string_lossy(),
        ])
        .creation_flags(win_api::CREATE_NO_WINDOW);

        let (ok, stdout, stderr) = run_cmd_with_timeout(&mut cmd, Duration::from_secs(15)).unwrap();
        let _ = fs::remove_file(&ps_file);
        let _ = fs::remove_file(&out_file);
        assert!(ok, "PowerShell 注册表测试失败: {} {}", stdout, stderr);
        assert_eq!(
            stdout.trim(),
            "AppA,AppB",
            "第二次添加 AppB 后必须同时保留旧应用 AppA"
        );
    }

    #[test]
    fn test_scan_candidates_script_discovers_explorer_and_apps() {
        let out_file = std::env::temp_dir().join(format!(
            "vmra_scan_test_{}.json",
            &uuid::Uuid::new_v4().to_string()[..8]
        ));
        let ps_file = std::env::temp_dir().join(format!(
            "vmra_scan_test_{}.ps1",
            &uuid::Uuid::new_v4().to_string()[..8]
        ));
        let wrapped = format!(
            "$VMRA_OUT = '{}'\n{}\n{}\n",
            ps_single_quote_escape(&out_file.to_string_lossy()),
            PS_GUEST_PRELUDE,
            build_scan_candidates_ps_script()
        );
        write_utf8_bom_file(&ps_file, &wrapped).unwrap();

        let mut cmd = Command::new("powershell.exe");
        cmd.args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            &ps_file.to_string_lossy(),
        ])
        .creation_flags(win_api::CREATE_NO_WINDOW);

        let (ok, stdout, stderr) = run_cmd_with_timeout(&mut cmd, Duration::from_secs(45)).unwrap();
        let raw = fs::read_to_string(&out_file).unwrap_or_default();
        let _ = fs::remove_file(&ps_file);
        let _ = fs::remove_file(&out_file);

        assert!(ok, "扫描脚本执行失败: {} {}", stdout, stderr);
        let parsed: RawScanPayload =
            serde_json::from_str(raw.trim_start_matches('\u{feff}')).expect("扫描 JSON 解析失败");
        assert!(
            parsed.items.len() >= 10,
            "扫描应发现至少 10 个内置工具与已装软件，实际: {}",
            parsed.items.len()
        );

        let explorer = parsed
            .items
            .iter()
            .find(|c| c.path.to_lowercase().ends_with("\\explorer.exe"))
            .expect("扫描结果必须包含文件资源管理器 (explorer.exe)");
        assert!(
            explorer.cmdline.contains("20D04FE0-3AEA-1069-A2D8-08002B30309D"),
            "资源管理器应附带「此电脑」独立窗口参数，实际: {}",
            explorer.cmdline
        );

        let mut uniq = HashSet::new();
        for it in &parsed.items {
            let k = format!("{}|{}", it.path.to_lowercase(), it.cmdline.trim().to_lowercase());
            assert!(uniq.insert(k), "不应存在重复的扫描候选: {}", it.path);
        }
    }

    #[test]
    fn test_vix_runtime_candidate_selection_and_error_hint() {
        let root = std::env::temp_dir().join(format!(
            "vmra_vix_test_{}",
            &uuid::Uuid::new_v4().to_string()[..8]
        ));
        let stripped_dir = root.join("VMware_Lite");
        let full_dir = root.join("VMware_Full");
        fs::create_dir_all(&stripped_dir).unwrap();
        fs::create_dir_all(&full_dir).unwrap();

        let lite_vmrun = stripped_dir.join("vmrun.exe");
        let full_vmrun = full_dir.join("vmrun.exe");
        fs::write(&lite_vmrun, b"MZ").unwrap();
        fs::write(&full_vmrun, b"MZ").unwrap();
        fs::write(full_dir.join("vix.dll"), b"MZ").unwrap();

        // 候选列表中残缺版在前、完整版在后时，应优先选中带 vix.dll 的完整版
        let picked = pick_best_vmrun_candidate(vec![
            (lite_vmrun.clone(), "ws"),
            (full_vmrun.clone(), "ws"),
        ])
        .expect("应找到可用 vmrun");
        assert_eq!(picked.0, full_vmrun.to_string_lossy());

        // 仅有残缺版时仍应返回该路径，以便向用户给出精准缺 vix.dll 诊断而非误报未安装
        let picked_lite = pick_best_vmrun_candidate(vec![(lite_vmrun.clone(), "ws")])
            .expect("仅有残缺版时也应回退返回路径");
        assert_eq!(picked_lite.0, lite_vmrun.to_string_lossy());

        // DLL 加载失败退出码应转为可读的 vix.dll 诊断提示
        let hint = format_vmrun_error(
            &lite_vmrun.to_string_lossy(),
            "",
            "Process failed to load required DLL (STATUS_DLL_NOT_FOUND (0xC0000135))",
        );
        assert!(hint.contains("vix.dll"));

        // 独立 VMware VIX 目录下包含 Vix64AllProductsDyn.dll 应识别为完整运行库，且在纯 Player 宿主机上判定为 player
        let vix_dir = root.join("VMware VIX");
        fs::create_dir_all(&vix_dir).unwrap();
        let vix_vmrun = vix_dir.join("vmrun.exe");
        fs::write(&vix_vmrun, b"MZ").unwrap();
        fs::write(vix_dir.join("Vix64AllProductsDyn.dll"), b"MZ").unwrap();
        assert!(dir_has_vix_runtime(&vix_dir));
        assert_eq!(resolve_vmrun_driver_with_host(&vix_vmrun, false, true), "player");
        assert_eq!(resolve_vmrun_driver_with_host(&vix_vmrun, true, true), "ws");
        assert_eq!(
            resolve_vmrun_driver_with_host(
                Path::new(r"C:\Program Files (x86)\VMware\VMware Workstation 17 Player\vmrun.exe"),
                false,
                false
            ),
            "player"
        );

        // VMware |HH 十六进制中文路径解码与 pref.openedObj 解析
        assert_eq!(
            decode_vmware_config_value(r"D:\VMs\|e6|b5|8b|e8|af|95\Win10.vmx"),
            r"D:\VMs\测试\Win10.vmx"
        );
        let opened = parse_preferences_ini_text("pref.openedObj0.file = \"E:\\VM\\old.vmx\"\n");
        assert_eq!(opened, vec![r"E:\VM\old.vmx"]);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_filter_safe_published_apps_and_quick_arp_fallback() {
        let make_app = |alias: &str| PublishedApp {
            alias: alias.into(),
            name: "N".into(),
            path: r"C:\a.exe".into(),
            icon_png_b64: None,
            pinned: false,
            last_launched_ts: 0,
            cmdline: String::new(),
        };
        let filtered = filter_safe_published_apps(vec![
            make_app("VS_Code"),
            make_app("微信"),
            make_app("../../../../Users/Public/pwn"),
            make_app("C:evil"),
            make_app("App\r\ndrivestoredirect:s:*"),
        ]);
        let aliases: Vec<&str> = filtered.iter().map(|a| a.alias.as_str()).collect();
        assert_eq!(aliases, vec!["VS_Code", "微信"]);

        let vm_macs = vec!["0050563badb5".to_string()];
        let arp_match = vec![("192.168.1.10".into(), "0050563badb5".into())];
        let arp_conflict = vec![("192.168.1.10".into(), "aabbccddeeff".into())];
        let arp_missing: Vec<(String, String)> = Vec::new();
        let arp_moved = vec![("192.168.1.99".into(), "0050563badb5".into())];

        assert_eq!(
            verify_quick_fallback_ip_with_arp(&vm_macs, &arp_match, "192.168.1.10").as_deref(),
            Some("192.168.1.10")
        );
        assert_eq!(
            verify_quick_fallback_ip_with_arp(&vm_macs, &arp_conflict, "192.168.1.10"),
            None,
            "ARP MAC 冲突时快速路径绝不能连错主机"
        );
        assert_eq!(
            verify_quick_fallback_ip_with_arp(&vm_macs, &arp_missing, "192.168.1.10"),
            None,
            "ARP 缺失无法证实归属时应回退慢速路径"
        );
        assert_eq!(
            verify_quick_fallback_ip_with_arp(&vm_macs, &arp_moved, "192.168.1.10"),
            None,
            "本机 MAC 对应 IP 已变更时不得继续连旧 IP"
        );
        assert_eq!(
            verify_quick_fallback_ip_with_arp(&[], &arp_missing, "192.168.1.10").as_deref(),
            Some("192.168.1.10")
        );

        // 双网卡（NAT + Host-Only）场景：第二张网卡对应的 last_ip 也应精准命中放行
        let dual_macs = vec!["0050563badb5".to_string(), "000c297b33b0".to_string()];
        let dual_arp = vec![
            ("192.168.184.10".into(), "0050563badb5".into()),
            ("192.168.56.20".into(), "000c297b33b0".into()),
        ];
        assert_eq!(
            verify_quick_fallback_ip_with_arp(&dual_macs, &dual_arp, "192.168.56.20").as_deref(),
            Some("192.168.56.20")
        );

        // TaskbarCreated 纯内存 P/Invoke 广播脚本、路径无关无黑框 VBS 包装与 Schedule.Service 交互投递校验
        let ps_once = build_taskbar_broadcast_ps_script(&[]);
        assert!(ps_once.contains("DefinePInvokeMethod('RegisterWindowMessageW'"));
        assert!(ps_once.contains("RegisterWindowMessageW('TaskbarCreated')"));
        assert!(!ps_once.contains("Add-Type"), "不应依赖 csc.exe 编译");
        assert!(ps_once.contains("foreach($d in @())"));
        let ps_sched = build_taskbar_broadcast_ps_script(TRAY_REFRESH_CHECKPOINTS_MS[0].1);
        assert!(ps_sched.contains("foreach($d in @(3,4,6,10,15,20))"));
        assert!(ps_sched.contains("Get-Process -Name 'rdpinit'"));
        // 核验前密后疏时间表：单调不减且总覆盖接近 60s
        let first_span: u64 = TRAY_REFRESH_CHECKPOINTS_MS[0].1.iter().sum();
        assert_eq!(first_span, 58, "1.5s 起跳 + 58s 顺延 ≈ 60s 覆盖窗口");
        assert!(
            TRAY_REFRESH_CHECKPOINTS_MS[0]
                .1
                .windows(2)
                .all(|w| w[0] <= w[1]),
            "补刷间隔应保持前密后疏"
        );
        let vbs = build_silent_vbs_launcher();
        assert!(vbs.contains("WScript.ScriptFullName"));
        assert!(vbs.contains("WScript.Shell"));
        assert!(vbs.contains(", 0, False"));
        let boot = build_taskbar_bootstrap_ps_script(
            "deadbeef",
            r"C:\Windows\Temp\vmra_tray_boot_deadbeef.ps1",
            r"C:\Windows\Temp\vmra_tray_err_deadbeef.txt",
            &ps_sched,
            &vbs,
        );
        assert!(boot.contains("ProfileList\\"));
        assert!(boot.contains("Schedule.Service"));
        assert!(boot.contains("$td.Principal.LogonType=3"));
        assert!(boot.contains("DeleteTask($tn,0)"));
        assert!(boot.contains("FromBase64String('"));
        assert!(boot.contains("VMRA_TraySync_deadbeef"));
    }
}
