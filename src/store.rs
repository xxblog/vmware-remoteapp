use crate::i18n::tr;
use crate::model::{now_unix_secs, AppStore};
use crate::proc_util::{ps_single_quote_escape, run_temp_ps1};
use crate::win_api;
use base64::Engine;
use image::ImageFormat;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

const BADGE_ICON_SIZE: u32 = 96;
const MAX_ICO_DIM: u32 = 256;

pub struct StoreLoadOutcome {
    pub store: AppStore,
    pub warning: Option<String>,
}

/// 进程级写盘互斥锁（避免多线程并发写盘冲突或托盘退出瞬间截断写盘）
fn store_io_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

/// 等待当前可能进行中的写盘操作完成（供进程退出前调用）
pub fn flush_pending_store_io() {
    let _guard = store_io_lock().lock();
}

/// 进程级只读根目录路径缓存（不触发文件系统建目录 syscall）
fn root_dir_cached() -> &'static Path {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        let base = std::env::var("APPDATA")
            .or_else(|_| std::env::var("LOCALAPPDATA"))
            .map(PathBuf::from)
            .unwrap_or_else(|_| std::env::temp_dir());
        base.join("VMware-RemoteApp-Studio")
    })
}

/// 返回用户本地数据根目录（供设置页一键打开数据目录）
pub fn data_root_dir() -> PathBuf {
    root_dir_cached().to_path_buf()
}

/// 固定稳定的启动器镜像目录（`%APPDATA%\VMware-RemoteApp-Studio\bin\`）
fn stable_bin_dir_from(root: &Path) -> PathBuf {
    root.join("bin")
}

/// 固定稳定的启动器可执行文件路径（桌面快捷方式与开机自启统一指向此路径，原文件移动/删除永不失效）
pub fn stable_launcher_exe_path() -> PathBuf {
    stable_bin_dir_from(root_dir_cached()).join("vmware-remoteapp.exe")
}

/// 返回可供快捷方式 / 开机自启写入的稳定可执行路径（优先固定副本，未就绪时安全回退当前 exe）
pub fn effective_stable_exe_path() -> Result<PathBuf, String> {
    let mirror = stable_launcher_exe_path();
    if mirror.is_file() {
        return Ok(mirror);
    }
    std::env::current_exe().map_err(|e| format!("无法获取当前程序路径: {}", e))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MirrorMeta {
    version: (u32, u32, u32),
    mtime_secs: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MirrorDecision {
    /// 字节完全一致，无需覆盖写盘
    UpToDate,
    /// 当前二进制更新（或镜像不存在/元数据损坏），需热替换升级镜像
    UpgradeMirror,
    /// 当前二进制明确旧于镜像（低版本，或同版本更旧编译），拒绝降级覆盖
    KeepNewerMirror,
}

/// 启动时稳定镜像同步结果
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MirrorSyncOutcome {
    /// 当前进程本身就是固定目录里的副本
    RunningFromMirror(PathBuf),
    /// 外部位置启动，镜像已就绪（或刚完成热替换升级），应由固定副本接管运行
    RelaunchFromMirror { mirror_exe: PathBuf, upgraded: bool },
    /// 检测到误启动了旧版 exe（版本号或同版构建时间落后于固定副本），拒绝降级并直接转交新版
    DelegateToNewerMirror(PathBuf),
    /// 开发调试构建或受环境限制时回退原地运行（保证程序绝不因镜像失败而无法打开）
    FallbackCurrent(PathBuf),
}

fn normalize_path_cmp_key(p: &Path) -> String {
    let raw = p.to_string_lossy();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    stripped.replace('/', "\\").to_ascii_lowercase()
}

pub(crate) fn parse_semver(raw: &str) -> Option<(u32, u32, u32)> {
    let core = raw
        .trim()
        .trim_start_matches(['v', 'V'])
        .split(['-', '+'])
        .next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

fn file_mtime_secs(path: &Path) -> u64 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn read_mirror_meta(meta_path: &Path) -> Option<MirrorMeta> {
    let text = fs::read_to_string(meta_path).ok()?;
    let mut version = None;
    let mut mtime_secs = None;
    for line in text.lines() {
        if let Some(v) = line.trim().strip_prefix("version=") {
            version = parse_semver(v);
        } else if let Some(m) = line.trim().strip_prefix("mtime_secs=") {
            mtime_secs = m.trim().parse::<u64>().ok();
        }
    }
    Some(MirrorMeta {
        version: version?,
        mtime_secs: mtime_secs.unwrap_or(0),
    })
}

fn write_mirror_meta(meta_path: &Path, version_str: &str, mtime_secs: u64) {
    let body = format!("version={}\nmtime_secs={}\n", version_str.trim(), mtime_secs);
    let _ = fs::write(meta_path, body);
}

/// 纯函数决策：是否升级固定镜像，还是拒绝降级转交固定镜像
fn decide_mirror_action(
    mirror_exists: bool,
    bytes_equal: bool,
    cur_ver: (u32, u32, u32),
    cur_mtime: u64,
    mirror_meta: Option<MirrorMeta>,
) -> MirrorDecision {
    if !mirror_exists {
        return MirrorDecision::UpgradeMirror;
    }
    if bytes_equal {
        return MirrorDecision::UpToDate;
    }
    let Some(meta) = mirror_meta else {
        // 元数据缺失时允许用当前版本自愈同步
        return MirrorDecision::UpgradeMirror;
    };
    if cur_ver > meta.version {
        MirrorDecision::UpgradeMirror
    } else if cur_ver < meta.version {
        MirrorDecision::KeepNewerMirror
    } else if cur_mtime >= meta.mtime_secs {
        // 同版本号但重新编译（如本地修复/补丁构建）：仅较新或同时间构建允许覆盖
        MirrorDecision::UpgradeMirror
    } else {
        MirrorDecision::KeepNewerMirror
    }
}

fn files_have_identical_bytes(a: &Path, b: &Path) -> bool {
    let (Ok(ma), Ok(mb)) = (fs::metadata(a), fs::metadata(b)) else {
        return false;
    };
    if ma.len() != mb.len() {
        return false;
    }
    match (fs::read(a), fs::read(b)) {
        (Ok(ba), Ok(bb)) => ba == bb,
        _ => false,
    }
}

const STALE_TMP_MIN_AGE_SECS: u64 = 10 * 60;

/// 清理固定镜像目录下不再被占用的 `.old` / `.tmp` 残留文件。
/// `clean_recent_tmp=false` 时仅清理 `.old` 及 10 分钟前的陈旧 `.tmp`，防止并发进程误删正在下载中的更新包。
fn cleanup_stale_mirror_files_in(bin_dir: &Path, clean_recent_tmp: bool) {
    let Ok(entries) = fs::read_dir(bin_dir) else {
        return;
    };
    let now_secs = now_unix_secs();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let lower = name.to_string_lossy().to_ascii_lowercase();
        let path = entry.path();
        if lower.ends_with(".old") {
            let _ = fs::remove_file(&path);
        } else if lower.ends_with(".tmp") {
            let is_stale = clean_recent_tmp
                || now_secs.saturating_sub(file_mtime_secs(&path)) >= STALE_TMP_MIN_AGE_SECS;
            if is_stale {
                let _ = fs::remove_file(&path);
            }
        }
    }
}

pub fn cleanup_stale_mirror_files() {
    cleanup_stale_mirror_files_in(&stable_bin_dir_from(root_dir_cached()), true);
}

/// Windows 无锁热替换正在运行的 `.exe`：
/// 1. 先复制到同目录 `.tmp`；
/// 2. 尝试原子替换目标；若目标正被旧进程占用，则利用 Windows 允许重命名运行中可执行文件的特性，
///    将旧目标移至 `.old` 后再把 `.tmp` 原子上位（带短退避重试，失败自动回滚 `.old` 防止原镜像丢失）。
fn hot_replace_executable(src_exe: &Path, dst_exe: &Path) -> Result<(), String> {
    ensure_parent_dir(dst_exe);
    let bin_dir = dst_exe
        .parent()
        .ok_or_else(|| "Invalid mirror directory".to_string())?;
    let stamp = &uuid::Uuid::new_v4().to_string()[..8];
    let tmp_path = bin_dir.join(format!("vmware-remoteapp.{}.tmp", stamp));
    fs::copy(src_exe, &tmp_path).map_err(|e| {
        format!(
            "{}: {}",
            tr("复制镜像临时文件失败", "Failed to stage update binary"),
            e
        )
    })?;

    if win_api::atomic_replace_file(&tmp_path, dst_exe).is_ok() {
        return Ok(());
    }

    // 目标文件被旧进程占用：先将旧目标改名让位（Windows 允许同卷重命名运行中的 exe）
    let mut moved_old: Option<PathBuf> = None;
    if dst_exe.exists() {
        let old_path = bin_dir.join(format!("vmware-remoteapp.{}.old", stamp));
        if let Err(e) = fs::rename(dst_exe, &old_path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!(
                "{}: {}",
                tr("无法为新版让位旧镜像", "Failed to rotate running binary"),
                e
            ));
        }
        moved_old = Some(old_path);
    }

    // 针对杀毒软件瞬时扫盘锁定增加短退避重试；若仍失败则立刻将旧版回滚归位
    let mut last_err = None;
    for attempt in 0..3 {
        match fs::rename(&tmp_path, dst_exe) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = Some(e);
                if attempt < 2 {
                    std::thread::sleep(Duration::from_millis(80 * (attempt as u64 + 1)));
                }
            }
        }
    }

    if let Some(old_path) = moved_old {
        let _ = fs::rename(&old_path, dst_exe);
    }
    let _ = fs::remove_file(&tmp_path);
    Err(format!(
        "{}: {}",
        tr("写入新版镜像失败", "Failed to install updated binary"),
        last_err.map(|e| e.to_string()).unwrap_or_default()
    ))
}

fn sync_mirror_with_paths(
    cur_exe: &Path,
    root_dir: &Path,
    cur_ver_str: &str,
) -> MirrorSyncOutcome {
    let bin_dir = stable_bin_dir_from(root_dir);
    cleanup_stale_mirror_files_in(&bin_dir, false);
    let mirror_exe = bin_dir.join("vmware-remoteapp.exe");
    let meta_path = bin_dir.join("mirror.meta");

    if normalize_path_cmp_key(cur_exe) == normalize_path_cmp_key(&mirror_exe) {
        // 确保运行中的固定副本自身也有最新元数据（兼容首次人工拷贝场景）
        if read_mirror_meta(&meta_path).is_none() {
            write_mirror_meta(&meta_path, cur_ver_str, file_mtime_secs(cur_exe));
        }
        return MirrorSyncOutcome::RunningFromMirror(mirror_exe);
    }

    let cur_ver = parse_semver(cur_ver_str).unwrap_or((1, 0, 0));
    let cur_mtime = file_mtime_secs(cur_exe);
    let mirror_exists = mirror_exe.is_file();
    let bytes_equal = mirror_exists && files_have_identical_bytes(cur_exe, &mirror_exe);
    let mirror_meta = mirror_exists.then(|| read_mirror_meta(&meta_path)).flatten();

    match decide_mirror_action(mirror_exists, bytes_equal, cur_ver, cur_mtime, mirror_meta) {
        MirrorDecision::UpToDate => {
            if mirror_meta.is_none() {
                write_mirror_meta(&meta_path, cur_ver_str, cur_mtime);
            }
            MirrorSyncOutcome::RelaunchFromMirror {
                mirror_exe,
                upgraded: false,
            }
        }
        MirrorDecision::UpgradeMirror => match hot_replace_executable(cur_exe, &mirror_exe) {
            Ok(()) => {
                write_mirror_meta(&meta_path, cur_ver_str, cur_mtime);
                MirrorSyncOutcome::RelaunchFromMirror {
                    mirror_exe,
                    upgraded: true,
                }
            }
            Err(_) => MirrorSyncOutcome::FallbackCurrent(cur_exe.to_path_buf()),
        },
        MirrorDecision::KeepNewerMirror => MirrorSyncOutcome::DelegateToNewerMirror(mirror_exe),
    }
}

/// 将已通过 SHA-256 校验的新版 `.exe` 原地热替换到固定启动副本并刷新元数据，返回可供重启拉起的路径。
/// 无论成功与否都会尽力清理暂存文件 `downloaded_tmp`。
pub fn install_downloaded_update_exe(
    downloaded_tmp: &Path,
    new_version: &str,
) -> Result<PathBuf, String> {
    install_downloaded_update_with_root(downloaded_tmp, root_dir_cached(), new_version)
}

fn install_downloaded_update_with_root(
    downloaded_tmp: &Path,
    root_dir: &Path,
    new_version: &str,
) -> Result<PathBuf, String> {
    use std::io::Read;
    let mut magic = [0u8; 2];
    let is_pe = fs::File::open(downloaded_tmp)
        .and_then(|mut f| f.read_exact(&mut magic))
        .is_ok()
        && magic == [0x4D, 0x5A];
    if !is_pe {
        let _ = fs::remove_file(downloaded_tmp);
        return Err(tr(
            "待安装文件不是有效的 Windows 可执行程序，已中止替换",
            "Update file is not a valid Windows executable; install aborted",
        )
        .into());
    }
    let bin_dir = stable_bin_dir_from(root_dir);
    let mirror_exe = bin_dir.join("vmware-remoteapp.exe");
    let meta_path = bin_dir.join("mirror.meta");
    let res = hot_replace_executable(downloaded_tmp, &mirror_exe);
    let _ = fs::remove_file(downloaded_tmp);
    res?;
    write_mirror_meta(&meta_path, new_version, file_mtime_secs(&mirror_exe));
    Ok(mirror_exe)
}

/// 返回自动更新流式下载的暂存目录（位于固定镜像目录同盘符，便于快速热替换与下次启动自动清理残留）
pub fn update_staging_dir() -> PathBuf {
    stable_bin_dir_from(root_dir_cached())
}

const STORE_IO_MUTEX_NAME: &str = r"Local\VMwareRemoteAppStudio_StoreIO";
const STORE_IO_MUTEX_TIMEOUT_MS: u32 = 5_000;

/// 同步当前可执行文件到固定稳定目录（`%APPDATA%\VMware-RemoteApp-Studio\bin\vmware-remoteapp.exe`）
/// - 自动处理高版本升级热替换、防旧版降级覆盖、同版更新识别；
/// - `target\debug\` 开发调试运行、设置 `VMRA_NO_MIRROR=1` 或同目录存在自定义 `opengl32.dll`（Mesa 软渲染自救）时自动跳过。
pub fn sync_stable_runtime_mirror() -> MirrorSyncOutcome {
    let Ok(cur_exe) = std::env::current_exe() else {
        return MirrorSyncOutcome::FallbackCurrent(PathBuf::new());
    };
    if std::env::var_os("VMRA_NO_MIRROR").is_some() {
        return MirrorSyncOutcome::FallbackCurrent(cur_exe);
    }
    let norm_cur = normalize_path_cmp_key(&cur_exe);
    if norm_cur.contains(r"\target\debug\") {
        return MirrorSyncOutcome::FallbackCurrent(cur_exe);
    }
    // 若用户在 exe 同目录放置了软件渲染 opengl32.dll（如 Mesa），保留原地运行使其生效
    if cur_exe
        .parent()
        .map(|d| d.join("opengl32.dll").is_file())
        .unwrap_or(false)
    {
        return MirrorSyncOutcome::FallbackCurrent(cur_exe);
    }
    sync_mirror_with_paths(&cur_exe, root_dir_cached(), env!("CARGO_PKG_VERSION"))
}

fn ensure_parent_dir(path: &Path) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
}

fn safe_path_component(raw: &str) -> String {
    if crate::model::is_safe_alias(raw) {
        raw.to_string()
    } else {
        crate::model::sanitize_alias(raw)
    }
}

fn vm_sandbox_path(vm_id: &str) -> PathBuf {
    root_dir_cached()
        .join("vms")
        .join(safe_path_component(vm_id))
}

fn rdp_path_readonly(vm_id: &str, alias: &str) -> PathBuf {
    vm_sandbox_path(vm_id)
        .join("rdp")
        .join(format!("{}.rdp", safe_path_component(alias)))
}

fn ico_path_readonly(vm_id: &str, alias: &str) -> PathBuf {
    vm_sandbox_path(vm_id)
        .join("icons")
        .join(format!("{}.ico", safe_path_component(alias)))
}

fn png_path_readonly(vm_id: &str, alias: &str) -> PathBuf {
    vm_sandbox_path(vm_id)
        .join("icons")
        .join(format!("{}.png", safe_path_component(alias)))
}

fn vm_badge_png_path_readonly(vm_id: &str) -> PathBuf {
    vm_sandbox_path(vm_id).join("icons").join("vm_badge.png")
}

pub fn crash_log_path() -> PathBuf {
    let p = root_dir_cached().join("crash.log");
    ensure_parent_dir(&p);
    p
}

pub fn rdp_path(vm_id: &str, alias: &str) -> PathBuf {
    let p = rdp_path_readonly(vm_id, alias);
    ensure_parent_dir(&p);
    p
}

/// 读取虚拟机自定义图标 PNG 字节（纯读路径，不触发建目录）
pub fn load_vm_badge_png_bytes(vm_id: &str) -> Option<Vec<u8>> {
    fs::read(vm_badge_png_path_readonly(vm_id)).ok()
}

/// 进程级 DPAPI 密文缓存：键为 vm_id，值为 (明文密码, DPAPI 密文)，避免每次写盘重复加密未变更密码
fn dpapi_cache() -> &'static Mutex<HashMap<String, (String, String)>> {
    static CACHE: OnceLock<Mutex<HashMap<String, (String, String)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn dpapi_cache_put(vm_id: &str, plain: &str, enc: &str) {
    if let Ok(mut guard) = dpapi_cache().lock() {
        guard.insert(vm_id.to_string(), (plain.to_string(), enc.to_string()));
    }
}

fn dpapi_cache_get(vm_id: &str, plain: &str) -> Option<String> {
    let guard = dpapi_cache().lock().ok()?;
    guard
        .get(vm_id)
        .filter(|(cached_plain, _)| cached_plain == plain)
        .map(|(_, enc)| enc.clone())
}

fn dpapi_cache_remove(vm_id: &str) {
    if let Ok(mut guard) = dpapi_cache().lock() {
        guard.remove(vm_id);
    }
}

fn fit_dimensions(w: u32, h: u32, max_dim: u32) -> (u32, u32) {
    if w <= max_dim && h <= max_dim {
        return (w.max(1), h.max(1));
    }
    let scale = (max_dim as f64 / w as f64).min(max_dim as f64 / h as f64);
    (
        ((w as f64 * scale).round() as u32).max(1),
        ((h as f64 * scale).round() as u32).max(1),
    )
}

/// 将任意图像编码为标准单帧 32-bit BGRA DIB Windows `.ico`（零额外 image/ico 特性依赖，兼容 Win7~Win11）
fn encode_image_to_ico_bytes(img: &image::DynamicImage) -> Vec<u8> {
    let rgba_src = img.to_rgba8();
    let (w0, h0) = rgba_src.dimensions();
    let rgba = if w0 > MAX_ICO_DIM || h0 > MAX_ICO_DIM {
        let (nw, nh) = fit_dimensions(w0, h0, MAX_ICO_DIM);
        image::imageops::resize(&rgba_src, nw, nh, image::imageops::FilterType::Triangle)
    } else {
        rgba_src
    };
    let (w, h) = (rgba.width().max(1), rgba.height().max(1));
    encode_rgba_to_single_ico(w, h, rgba.as_raw())
}

fn encode_rgba_to_single_ico(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    let wu = w as usize;
    let hu = h as usize;
    let and_row_bytes = ((wu + 31) / 32) * 4;
    let and_len = and_row_bytes * hu;
    let xor_len = wu * hu * 4;
    let dib_len = 40 + xor_len + and_len;

    let mut out = Vec::with_capacity(22 + dib_len);
    // ICONDIR (6 bytes)
    out.extend_from_slice(&0u16.to_le_bytes()); // Reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // Type = ICON
    out.extend_from_slice(&1u16.to_le_bytes()); // Count = 1

    // ICONDIRENTRY (16 bytes)
    out.push(if w >= 256 { 0 } else { w as u8 });
    out.push(if h >= 256 { 0 } else { h as u8 });
    out.push(0); // ColorCount
    out.push(0); // Reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // Planes
    out.extend_from_slice(&32u16.to_le_bytes()); // BitCount
    out.extend_from_slice(&(dib_len as u32).to_le_bytes());
    out.extend_from_slice(&22u32.to_le_bytes()); // ImageOffset = 6 + 16

    // BITMAPINFOHEADER (40 bytes)
    out.extend_from_slice(&40u32.to_le_bytes()); // biSize
    out.extend_from_slice(&(w as i32).to_le_bytes()); // biWidth
    out.extend_from_slice(&((h * 2) as i32).to_le_bytes()); // biHeight (XOR + AND)
    out.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    out.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    out.extend_from_slice(&0u32.to_le_bytes()); // biCompression = BI_RGB
    out.extend_from_slice(&(xor_len as u32).to_le_bytes()); // biSizeImage
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());

    // XOR mask: bottom-up BGRA
    for y in (0..hu).rev() {
        let row_start = y * wu * 4;
        for x in 0..wu {
            let idx = row_start + x * 4;
            out.push(rgba[idx + 2]); // B
            out.push(rgba[idx + 1]); // G
            out.push(rgba[idx]); // R
            out.push(rgba[idx + 3]); // A
        }
    }

    // AND mask: 1bpp bottom-up
    let mut and_row = vec![0u8; and_row_bytes];
    for y in (0..hu).rev() {
        and_row.fill(0);
        let row_start = y * wu * 4;
        for x in 0..wu {
            if rgba[row_start + x * 4 + 3] < 16 {
                and_row[x / 8] |= 1 << (7 - (x % 8));
            }
        }
        out.extend_from_slice(&and_row);
    }

    out
}

fn crop_and_resize_square_rgba(
    img: &image::DynamicImage,
    target_size: u32,
) -> Result<(u32, u32, Vec<u8>), String> {
    let rgba_src = img.to_rgba8();
    let (w, h) = rgba_src.dimensions();
    if w == 0 || h == 0 {
        return Err(tr("图片尺寸无效", "Invalid image dimensions").into());
    }
    let side = w.min(h);
    let cropped =
        image::imageops::crop_imm(&rgba_src, (w - side) / 2, (h - side) / 2, side, side).to_image();
    let rgba = if side == target_size {
        cropped
    } else {
        image::imageops::resize(
            &cropped,
            target_size,
            target_size,
            image::imageops::FilterType::Triangle,
        )
    };
    Ok((rgba.width(), rgba.height(), rgba.into_raw()))
}

/// 将任意常见图片（PNG 原生零进程解码，JPG/BMP/ICO/GIF/TIFF 等自动借用系统 GDI+ 转换）居中裁剪为 96×96 RGBA 字节
pub fn decode_image_file_to_square_rgba(src: &Path) -> Result<(u32, u32, Vec<u8>), String> {
    let img = if let Some(native) = fs::read(src)
        .ok()
        .and_then(|b| image::load_from_memory_with_format(&b, ImageFormat::Png).ok())
    {
        native
    } else {
        // 回退用 Windows 内置 System.Drawing 转换 JPG / BMP / ICO / GIF / TIFF 为内存 PNG（带超时保护）
        let tmp_png = std::env::temp_dir().join(format!(
            "vmra_badge_conv_{}.png",
            uuid::Uuid::new_v4()
        ));
        let ps_src = ps_single_quote_escape(&src.to_string_lossy());
        let ps_dst = ps_single_quote_escape(&tmp_png.to_string_lossy());
        let is_ico = src
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("ico"))
            .unwrap_or(false);
        let script = if is_ico {
            format!(
                "Add-Type -AssemblyName System.Drawing\n\
                 try {{\n\
                     $ic = New-Object System.Drawing.Icon('{0}')\n\
                     $bmp = $ic.ToBitmap()\n\
                     $bmp.Save('{1}', [System.Drawing.Imaging.ImageFormat]::Png)\n\
                     $bmp.Dispose(); $ic.Dispose()\n\
                 }} catch {{\n\
                     $img = [System.Drawing.Image]::FromFile('{0}')\n\
                     $img.Save('{1}', [System.Drawing.Imaging.ImageFormat]::Png)\n\
                     $img.Dispose()\n\
                 }}\n",
                ps_src, ps_dst
            )
        } else {
            format!(
                "Add-Type -AssemblyName System.Drawing\n\
                 $img = [System.Drawing.Image]::FromFile('{}')\n\
                 $img.Save('{}', [System.Drawing.Imaging.ImageFormat]::Png)\n\
                 $img.Dispose()\n",
                ps_src, ps_dst
            )
        };
        let run_res = run_temp_ps1("vmra_img", &script, Duration::from_secs(20));
        let ok = matches!(run_res, Ok((true, _, _))) && tmp_png.exists();
        if !ok {
            let _ = fs::remove_file(&tmp_png);
            return Err(tr(
                "不支持的图片格式或文件已损坏（推荐使用 PNG / JPG / ICO / BMP）",
                "Unsupported or corrupted image format (PNG / JPG / ICO / BMP recommended)",
            )
            .into());
        }
        let bytes = fs::read(&tmp_png)
            .map_err(|e| format!("{}: {}", tr("读取转换后的图片失败", "Failed to read converted image"), e))?;
        let _ = fs::remove_file(&tmp_png);
        image::load_from_memory_with_format(&bytes, ImageFormat::Png)
            .map_err(|e| format!("{}: {}", tr("解析图片失败", "Failed to decode image"), e))?
    };

    crop_and_resize_square_rgba(&img, BADGE_ICON_SIZE)
}

/// 将 96×96 RGBA 图像零拷贝借用并原子落盘为虚拟机自定义图标 PNG（避免并发读盘读到半截损坏文件）
pub fn save_vm_badge_rgba(vm_id: &str, w: u32, h: u32, rgba: &[u8]) -> Result<(), String> {
    use image::ImageEncoder;
    let expected_len = (w as usize).saturating_mul(h as usize).saturating_mul(4);
    if w == 0 || h == 0 || rgba.len() != expected_len {
        return Err(tr("图标像素数据长度无效", "Invalid icon pixel buffer length").to_string());
    }
    let dst = vm_badge_png_path_readonly(vm_id);
    ensure_parent_dir(&dst);
    let tmp = dst.with_extension(format!(
        "png.{}.tmp",
        &uuid::Uuid::new_v4().to_string()[..8]
    ));
    let write_res = (|| -> Result<(), String> {
        let mut f = fs::File::create(&tmp).map_err(|e| e.to_string())?;
        image::codecs::png::PngEncoder::new(&mut f)
            .write_image(rgba, w, h, image::ExtendedColorType::Rgba8)
            .map_err(|e| e.to_string())
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(format!(
            "{}: {}",
            tr("保存虚拟机图标失败", "Failed to save VM icon"),
            e
        ));
    }
    if let Err(e) = win_api::atomic_replace_file(&tmp, &dst) {
        let _ = fs::remove_file(&tmp);
        return Err(format!(
            "{}: {}",
            tr("替换虚拟机图标失败", "Failed to replace VM icon"),
            e
        ));
    }
    Ok(())
}

/// 删除虚拟机自定义图标图片（纯删除，不触发建目录）
pub fn remove_vm_badge_image(vm_id: &str) {
    let _ = fs::remove_file(vm_badge_png_path_readonly(vm_id));
}

fn write_icon_assets_to_paths(png_dst: &Path, ico_dst: &Path, b64: &Option<String>) -> Option<PathBuf> {
    let raw = b64.as_ref()?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(raw).ok()?;
    let img = image::load_from_memory_with_format(&bytes, ImageFormat::Png).ok()?;
    ensure_parent_dir(png_dst);
    let _ = fs::write(png_dst, &bytes);
    let ico_bytes = encode_image_to_ico_bytes(&img);
    if fs::write(ico_dst, &ico_bytes).is_ok() && ico_dst.exists() {
        Some(ico_dst.to_path_buf())
    } else {
        None
    }
}

/// 将 Base64 PNG 图标同时落盘为独立 `.png`（UI 加载）与 `.ico`（桌面快捷方式）
pub fn save_icon_assets(vm_id: &str, alias: &str, b64: &Option<String>) -> Option<PathBuf> {
    if !crate::model::is_safe_alias(vm_id) || !crate::model::is_safe_alias(alias) {
        return None;
    }
    let png_dst = png_path_readonly(vm_id, alias);
    let ico_dst = ico_path_readonly(vm_id, alias);
    write_icon_assets_to_paths(&png_dst, &ico_dst, b64)
}

/// 确保快捷方式所需的 `.ico` 存在（优先复用已存 `.ico`，否则从 `.png` 或 Base64 生成）
pub fn ensure_icon_ico(vm_id: &str, alias: &str, b64: &Option<String>) -> Option<PathBuf> {
    if !crate::model::is_safe_alias(vm_id) || !crate::model::is_safe_alias(alias) {
        return None;
    }
    let ico = ico_path_readonly(vm_id, alias);
    if ico.exists() {
        return Some(ico);
    }
    if let Some(p) = save_icon_assets(vm_id, alias, b64) {
        return Some(p);
    }
    let png = png_path_readonly(vm_id, alias);
    if let Ok(bytes) = fs::read(&png) {
        if let Ok(img) = image::load_from_memory_with_format(&bytes, ImageFormat::Png) {
            ensure_parent_dir(&ico);
            if fs::write(&ico, encode_image_to_ico_bytes(&img)).is_ok() {
                return Some(ico);
            }
        }
    }
    None
}

/// 读取独立缓存的 `.png` 图标字节（纯读路径，不触发建目录）
pub fn load_icon_png_bytes(vm_id: &str, alias: &str) -> Option<Vec<u8>> {
    if !crate::model::is_safe_alias(vm_id) || !crate::model::is_safe_alias(alias) {
        return None;
    }
    fs::read(png_path_readonly(vm_id, alias)).ok()
}

/// 移除单个应用时清理宿主机磁盘缓存（.rdp / .ico / .png，纯删除不触发建目录）
pub fn cleanup_app_files(vm_id: &str, alias: &str) {
    if !crate::model::is_safe_alias(vm_id) || !crate::model::is_safe_alias(alias) {
        return;
    }
    let _ = fs::remove_file(rdp_path_readonly(vm_id, alias));
    let _ = fs::remove_file(ico_path_readonly(vm_id, alias));
    let _ = fs::remove_file(png_path_readonly(vm_id, alias));
}

/// 移除虚拟机时清理整套宿主机沙箱目录（纯删除不触发建目录）
pub fn cleanup_vm_sandbox(vm_id: &str) {
    dpapi_cache_remove(vm_id);
    let dir = vm_sandbox_path(vm_id);
    if dir.exists() {
        let _ = fs::remove_dir_all(dir);
    }
}

fn externalize_vm_app_icons<F>(vm: &mut crate::model::VmRecord, save_icon: &mut F) -> bool
where
    F: FnMut(&str, &str, &Option<String>),
{
    let mut changed = false;
    for app in &mut vm.published_apps {
        if app.icon_png_b64.is_some() {
            save_icon(&vm.id, &app.alias, &app.icon_png_b64);
            app.icon_png_b64 = None;
            changed = true;
        }
    }
    changed
}

/// 可测试的纯配置加载解密与校验引擎（可注入解密器，不耦合真实文件系统与 DPAPI）
fn hydrate_loaded_store_with<FDec>(store: &mut AppStore, mut decrypt: FDec) -> Vec<String>
where
    FDec: FnMut(&str, &str) -> Result<String, String>,
{
    if store.presets.is_empty() {
        store.presets = crate::model::builtin_presets();
    } else {
        crate::model::migrate_legacy_builtin_preset_labels(&mut store.presets);
    }

    let mut warnings: Vec<String> = Vec::new();
    for vm in &mut store.vms {
        if let Some(ref enc) = vm.password_enc {
            match decrypt(&vm.id, enc) {
                Ok(plain) => vm.password = plain,
                Err(_) => {
                    vm.password.clear();
                    warnings.push(if crate::i18n::is_en() {
                        format!(
                            "Failed to decrypt password for '{}' (Windows user or machine may have changed); please re-enter it",
                            vm.name
                        )
                    } else {
                        format!(
                            "「{}」密码解密失败（可能更换了系统用户或电脑），请重新填写密码",
                            vm.name
                        )
                    });
                }
            }
        }
    }

    warnings
}

pub fn load_store() -> StoreLoadOutcome {
    load_store_from_path(&root_dir_cached().join("store.json"))
}

fn load_store_from_path(path: &Path) -> StoreLoadOutcome {
    if !path.exists() {
        return StoreLoadOutcome {
            store: AppStore::default(),
            warning: None,
        };
    }

    let raw = match fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => {
            return StoreLoadOutcome {
                store: AppStore::default(),
                warning: Some(format!(
                    "{} ({})",
                    tr(
                        "读取本地配置失败，已临时使用空配置",
                        "Failed to read local store, falling back to empty config"
                    ),
                    e
                )),
            };
        }
    };

    let mut store = match serde_json::from_str::<AppStore>(&raw) {
        Ok(s) => s,
        Err(e) => {
            // 配置损坏绝不静默覆盖：立即备份损坏文件并告警
            let backup = path.with_extension(format!("json.corrupt.{}", now_unix_secs()));
            let _ = fs::copy(path, &backup);
            return StoreLoadOutcome {
                store: AppStore::default(),
                warning: Some(if crate::i18n::is_en() {
                    format!(
                        "Local config is corrupted ({}); backed up to {} and reset",
                        e,
                        backup.display()
                    )
                } else {
                    format!(
                        "本地配置文件已损坏（{}），已自动备份至 {} 并重置为空配置",
                        e,
                        backup.display()
                    )
                }),
            };
        }
    };

    let warnings = hydrate_loaded_store_with(&mut store, |vm_id, enc| {
        let plain = win_api::unprotect_secret(enc)?;
        if !plain.is_empty() && enc.starts_with(win_api::DPAPI_PREFIX) {
            dpapi_cache_put(vm_id, &plain, enc);
        }
        Ok(plain)
    });

    let warning = if warnings.is_empty() {
        None
    } else {
        Some(warnings.join(tr("；", "; ")))
    };
    StoreLoadOutcome { store, warning }
}

/// 将磁盘中由外部进程（桌面快捷方式/托盘 CLI）更新过的易变启动元数据合并到目标配置中，
/// 防止后台驻留的主进程保存界面偏好或更新时间戳时把最新的 `last_launched_ts` / `last_ip` 全量覆写抹掉。
fn merge_external_launch_meta(target: &mut AppStore, disk: &AppStore) -> bool {
    let mut changed = false;
    for vm in &mut target.vms {
        let Some(disk_vm) = disk.vms.iter().find(|d| d.id == vm.id) else {
            continue;
        };
        // 仅基于双方共同存在的应用判断磁盘是否存在更新的外部启动记录，避免主界面刚删除最近启动应用后误用磁盘旧 IP 覆盖内存新 IP
        let mut any_shared_app_advanced = false;
        for app in &mut vm.published_apps {
            if let Some(disk_app) = disk_vm
                .published_apps
                .iter()
                .find(|da| da.alias == app.alias)
            {
                if disk_app.last_launched_ts > app.last_launched_ts {
                    app.last_launched_ts = disk_app.last_launched_ts;
                    any_shared_app_advanced = true;
                    changed = true;
                }
            }
        }
        let disk_ip = disk_vm.last_ip.trim();
        if !disk_ip.is_empty()
            && ((any_shared_app_advanced && vm.last_ip != disk_ip)
                || vm.last_ip.trim().is_empty())
        {
            vm.last_ip = disk_ip.to_string();
            changed = true;
        }
    }
    changed
}

/// 轻量从磁盘 `store.json` 同步外部快捷方式/托盘进程写入的 `last_launched_ts` 与 `last_ip` 到主程序内存（不走 DPAPI 解密）
pub fn sync_external_launch_meta(store: &mut AppStore) -> bool {
    let path = root_dir_cached().join("store.json");
    let Ok(raw) = fs::read_to_string(&path) else {
        return false;
    };
    let Ok(disk) = serde_json::from_str::<AppStore>(&raw) else {
        return false;
    };
    merge_external_launch_meta(store, &disk)
}

/// 极轻只读提取磁盘 `store.json` 中各虚拟机最新 `last_ip`（供托盘右键即时同步外部快捷方式写入的 IP，不走 DPAPI）
pub fn read_vm_last_ips_readonly() -> std::collections::HashMap<String, String> {
    #[derive(serde::Deserialize)]
    struct MinVmIp {
        id: String,
        #[serde(default)]
        last_ip: String,
    }
    #[derive(serde::Deserialize)]
    struct MinStoreIps {
        #[serde(default)]
        vms: Vec<MinVmIp>,
    }
    let path = root_dir_cached().join("store.json");
    let Ok(raw) = fs::read_to_string(&path) else {
        return std::collections::HashMap::new();
    };
    let Ok(parsed) = serde_json::from_str::<MinStoreIps>(&raw) else {
        return std::collections::HashMap::new();
    };
    parsed
        .vms
        .into_iter()
        .filter_map(|v| {
            let ip = v.last_ip.trim().to_string();
            (!ip.is_empty()).then_some((v.id, ip))
        })
        .collect()
}

pub fn save_store(store: &AppStore) -> Result<(), String> {
    let _proc_lock = win_api::NamedMutexLock::acquire(STORE_IO_MUTEX_NAME, STORE_IO_MUTEX_TIMEOUT_MS);
    save_store_to_path_with_merge(store, &root_dir_cached().join("store.json"), true)
}

/// 在跨进程互斥锁保护下执行「读取最新配置 -> 就地修改 -> 原子写回」，防止桌面快捷方式与主程序并发覆写 `store.json`
pub fn update_store_locked<F>(mutate: F) -> Result<(), String>
where
    F: FnOnce(&mut AppStore) -> bool,
{
    let _proc_lock = win_api::NamedMutexLock::acquire(STORE_IO_MUTEX_NAME, STORE_IO_MUTEX_TIMEOUT_MS);
    let path = root_dir_cached().join("store.json");
    let mut store = load_store_from_path(&path).store;
    if mutate(&mut store) {
        save_store_to_path_with_merge(&store, &path, false)?;
    }
    Ok(())
}

#[cfg(test)]
fn save_store_to_path(store: &AppStore, path: &Path) -> Result<(), String> {
    save_store_to_path_with_merge(store, path, false)
}

fn save_store_to_path_with_merge(
    store: &AppStore,
    path: &Path,
    merge_disk_launch_meta: bool,
) -> Result<(), String> {
    let _io_guard = store_io_lock().lock();
    let mut persisted = store.clone();
    if merge_disk_launch_meta {
        if let Ok(raw) = fs::read_to_string(path) {
            if let Ok(disk) = serde_json::from_str::<AppStore>(&raw) {
                let _ = merge_external_launch_meta(&mut persisted, &disk);
            }
        }
    }
    for vm in &mut persisted.vms {
        if vm.password.is_empty() {
            vm.password_enc = None;
            dpapi_cache_remove(&vm.id);
        } else if let Some(cached_enc) = dpapi_cache_get(&vm.id, &vm.password) {
            vm.password_enc = Some(cached_enc);
        } else {
            let enc = win_api::protect_secret(&vm.password)?;
            dpapi_cache_put(&vm.id, &vm.password, &enc);
            vm.password_enc = Some(enc);
        }
        // 确保落盘 JSON 绝不内嵌图标 Base64
        externalize_vm_app_icons(vm, &mut |vm_id, alias, b64| {
            let _ = save_icon_assets(vm_id, alias, b64);
        });
    }

    ensure_parent_dir(path);
    let tmp = path.with_extension(format!(
        "json.{}.tmp",
        &uuid::Uuid::new_v4().to_string()[..8]
    ));
    let json = serde_json::to_string_pretty(&persisted).map_err(|e| e.to_string())?;
    fs::write(&tmp, json).map_err(|e| {
        format!(
            "{}: {}",
            tr("写入临时配置失败", "Failed to write temporary config"),
            e
        )
    })?;
    if let Err(e) = win_api::atomic_replace_file(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::VmRecord;

    fn make_sample_png_bytes(w: u32, h: u32) -> Vec<u8> {
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let idx = ((y * w + x) * 4) as usize;
                rgba[idx] = ((x * 255) / w.max(1)) as u8;
                rgba[idx + 1] = ((y * 255) / h.max(1)) as u8;
                rgba[idx + 2] = 180;
                rgba[idx + 3] = 255;
            }
        }
        let buf: image::ImageBuffer<image::Rgba<u8>, Vec<u8>> =
            image::ImageBuffer::from_raw(w, h, rgba).unwrap();
        let mut out = std::io::Cursor::new(Vec::new());
        buf.write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn test_corrupt_store_is_backed_up_not_lost() {
        let dir = std::env::temp_dir().join(format!("vmra_store_test_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("store.json");
        fs::write(&p, "{corrupted json!!!").unwrap();

        let outcome = load_store_from_path(&p);
        assert!(outcome.warning.is_some());
        let backups: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains("corrupt"))
            .collect();
        assert_eq!(backups.len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_save_and_reload_encrypts_password() {
        let dir = std::env::temp_dir().join(format!("vmra_store_enc_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("store.json");

        let mut store = AppStore::default();
        let mut vm = VmRecord::from_vmx("Win11".into(), r"D:\Win11.vmx".into(), "Win11".into());
        vm.password = "TopSecret#99".into();
        let vm_id = vm.id.clone();
        store.vms.push(vm);

        save_store_to_path(&store, &p).expect("保存配置应成功");
        let raw_on_disk = fs::read_to_string(&p).unwrap();
        assert!(!raw_on_disk.contains("TopSecret#99"), "磁盘文件不得出现明文密码");
        assert!(raw_on_disk.contains("dpapi:"), "磁盘文件应包含 DPAPI 密文");

        // 二次保存应命中缓存不改变密文；修改密码后则重新加密
        save_store_to_path(&store, &p).expect("二次保存应命中缓存成功");
        let raw_second = fs::read_to_string(&p).unwrap();
        assert_eq!(raw_on_disk, raw_second);

        let reloaded = load_store_from_path(&p);
        assert!(reloaded.warning.is_none());
        assert_eq!(reloaded.store.vms[0].password, "TopSecret#99");

        dpapi_cache_remove(&vm_id);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_hydrate_loaded_store_decrypt_failure_warning_and_preset_fallback() {
        let mut store = AppStore::default();
        store.presets.clear();
        let mut vm = VmRecord::from_vmx("TestVM".into(), r"D:\t.vmx".into(), "Win10".into());
        vm.password_enc = Some("dpapi:corrupted".into());
        store.vms.push(vm);

        let warnings = hydrate_loaded_store_with(&mut store, |_vm_id, _enc| Err("mock fail".into()));
        assert_eq!(warnings.len(), 1);
        assert!(store.vms[0].password.is_empty());
        assert_eq!(store.presets.len(), 4);

        // 验证老版本 store.json 中的全部 4 套旧内置预设名称与简介经加载迁移后，与新版出厂预设完全一致（不误触发“恢复默认”）
        let mut legacy_store = AppStore::default();
        legacy_store.presets[0].name = "均衡日常".into();
        legacy_store.presets[0].summary =
            "日常推荐：默认不共享本地磁盘，兼顾清晰度与流畅度".into();
        legacy_store.presets[1].name = "4K 极清".into();
        legacy_store.presets[1].summary =
            "无压缩真彩画质 + 字体平滑 + 视频加速，默认不共享本地磁盘".into();
        legacy_store.presets[2].name = "办公外设协作".into();
        legacy_store.presets[2].summary =
            "可信办公环境：同时开启本地磁盘、打印机与麦克风（可改仅共享指定盘符）".into();
        legacy_store.presets[3].name = "Win7 / 极速轻量".into();
        legacy_store.presets[3].summary =
            "零外设透传、低带宽强压缩、16 位色与 Win7 兼容跳过，最省内存与 CPU 资源".into();
        let w2 = hydrate_loaded_store_with(&mut legacy_store, |_, _| Ok(String::new()));
        assert!(w2.is_empty());
        assert_eq!(legacy_store.presets, crate::model::builtin_presets());
    }

    #[test]
    fn test_ico_encoding_and_decode_png_and_ico_roundtrip() {
        let dir = std::env::temp_dir().join(format!("vmra_img_test_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();

        // 1. 生成非正方形 PNG，验证居中裁剪缩放为 96x96
        let png_bytes = make_sample_png_bytes(64, 32);
        let png_file = dir.join("sample.png");
        fs::write(&png_file, &png_bytes).unwrap();
        let (w, h, rgba) = decode_image_file_to_square_rgba(&png_file).expect("PNG 解码应成功");
        assert_eq!((w, h, rgba.len()), (96, 96, 96 * 96 * 4));

        // 2. 用自研 ICO 编码器输出标准 32bpp DIB ICO，并校验头字段 + 系统回退解码闭环
        let b64 = Some(base64::engine::general_purpose::STANDARD.encode(&png_bytes));
        let out_png = dir.join("out.png");
        let out_ico = dir.join("out.ico");
        let ico_p = write_icon_assets_to_paths(&out_png, &out_ico, &b64).expect("应成功写入 PNG+ICO");
        let ico_bytes = fs::read(&ico_p).unwrap();
        assert_eq!(&ico_bytes[0..6], &[0, 0, 1, 0, 1, 0]); // ICONDIR: 1 icon
        assert_eq!(ico_bytes[6], 64); // width
        assert_eq!(ico_bytes[7], 32); // height

        let (iw, ih, irgba) = decode_image_file_to_square_rgba(&ico_p).expect("ICO 系统回退解码应成功");
        assert_eq!((iw, ih, irgba.len()), (96, 96, 96 * 96 * 4));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_readonly_and_cleanup_do_not_create_ghost_dirs() {
        let ghost_id = format!("ghost_vm_{}", uuid::Uuid::new_v4());
        assert!(load_icon_png_bytes(&ghost_id, "app").is_none());
        assert!(load_vm_badge_png_bytes(&ghost_id).is_none());
        cleanup_app_files(&ghost_id, "app");
        remove_vm_badge_image(&ghost_id);
        assert!(
            !vm_sandbox_path(&ghost_id).exists(),
            "只读查询与清理操作绝不应创建幽灵目录"
        );
    }

    #[test]
    fn test_stable_mirror_version_decisions_and_hot_replace() {
        assert_eq!(parse_semver("1.0.0"), Some((1, 0, 0)));
        assert_eq!(parse_semver("v1.2.3-beta.1"), Some((1, 2, 3)));
        assert_eq!(parse_semver("2.1"), Some((2, 1, 0)));
        assert_eq!(parse_semver("bad"), None);

        let v100 = MirrorMeta {
            version: (1, 0, 0),
            mtime_secs: 1000,
        };
        let v110 = MirrorMeta {
            version: (1, 1, 0),
            mtime_secs: 2000,
        };

        // 首次安装镜像
        assert_eq!(
            decide_mirror_action(false, false, (1, 0, 0), 1000, None),
            MirrorDecision::UpgradeMirror
        );
        // 完全相同字节跳过写盘
        assert_eq!(
            decide_mirror_action(true, true, (1, 0, 0), 1000, Some(v100)),
            MirrorDecision::UpToDate
        );
        // 高版本自动升级
        assert_eq!(
            decide_mirror_action(true, false, (1, 1, 0), 1500, Some(v100)),
            MirrorDecision::UpgradeMirror
        );
        // 误点旧版本严格拒绝降级
        assert_eq!(
            decide_mirror_action(true, false, (1, 0, 0), 9999, Some(v110)),
            MirrorDecision::KeepNewerMirror
        );
        // 同版本较新编译允许更新，同版本更旧编译拒绝倒退
        assert_eq!(
            decide_mirror_action(true, false, (1, 0, 0), 1005, Some(v100)),
            MirrorDecision::UpgradeMirror
        );
        assert_eq!(
            decide_mirror_action(true, false, (1, 0, 0), 900, Some(v100)),
            MirrorDecision::KeepNewerMirror
        );

        // 端到端文件系统测试：首次同步 -> 同字节免写 -> 高版本热替换 -> 旧版本拒降级转交新版
        let tmp_root =
            std::env::temp_dir().join(format!("vmra_mirror_test_{}", uuid::Uuid::new_v4()));
        let ext_dir = tmp_root.join("downloads");
        let data_dir = tmp_root.join("appdata");
        fs::create_dir_all(&ext_dir).unwrap();
        let exe_v1 = ext_dir.join("v1.exe");
        let exe_v2 = ext_dir.join("v2.exe");
        fs::write(&exe_v1, b"VMRA_BIN_V1_PAYLOAD").unwrap();
        fs::write(&exe_v2, b"VMRA_BIN_V2_PAYLOAD_NEW").unwrap();

        let mirror_exe = stable_bin_dir_from(&data_dir).join("vmware-remoteapp.exe");

        // 1. 首次 v1 同步
        let r1 = sync_mirror_with_paths(&exe_v1, &data_dir, "1.0.0");
        assert_eq!(
            r1,
            MirrorSyncOutcome::RelaunchFromMirror {
                mirror_exe: mirror_exe.clone(),
                upgraded: true,
            }
        );
        assert_eq!(fs::read(&mirror_exe).unwrap(), b"VMRA_BIN_V1_PAYLOAD");

        // 2. 再次运行相同 v1 -> 无需覆盖升级
        let r2 = sync_mirror_with_paths(&exe_v1, &data_dir, "1.0.0");
        assert_eq!(
            r2,
            MirrorSyncOutcome::RelaunchFromMirror {
                mirror_exe: mirror_exe.clone(),
                upgraded: false,
            }
        );

        // 3. 运行本身就是镜像 -> RunningFromMirror
        let r3 = sync_mirror_with_paths(&mirror_exe, &data_dir, "1.0.0");
        assert_eq!(r3, MirrorSyncOutcome::RunningFromMirror(mirror_exe.clone()));

        // 4. 运行高版本 v1.1.0 -> 自动升级镜像
        let r4 = sync_mirror_with_paths(&exe_v2, &data_dir, "1.1.0");
        assert_eq!(
            r4,
            MirrorSyncOutcome::RelaunchFromMirror {
                mirror_exe: mirror_exe.clone(),
                upgraded: true,
            }
        );
        assert_eq!(fs::read(&mirror_exe).unwrap(), b"VMRA_BIN_V2_PAYLOAD_NEW");

        // 5. 误点旧版 v1.0.0 -> 拒绝降级，直接转交运行固定副本 v1.1.0
        let r5 = sync_mirror_with_paths(&exe_v1, &data_dir, "1.0.0");
        assert_eq!(
            r5,
            MirrorSyncOutcome::DelegateToNewerMirror(mirror_exe.clone())
        );
        assert_eq!(
            fs::read(&mirror_exe).unwrap(),
            b"VMRA_BIN_V2_PAYLOAD_NEW",
            "旧版本绝不得覆盖固定副本中的高版本"
        );

        let _ = fs::remove_dir_all(&tmp_root);
    }

    #[test]
    fn test_install_downloaded_update_hot_replaces_and_updates_meta() {
        let tmp_root =
            std::env::temp_dir().join(format!("vmra_update_install_test_{}", uuid::Uuid::new_v4()));
        let bin_dir = stable_bin_dir_from(&tmp_root);
        fs::create_dir_all(&bin_dir).unwrap();
        let mirror_exe = bin_dir.join("vmware-remoteapp.exe");
        let meta_path = bin_dir.join("mirror.meta");
        fs::write(&mirror_exe, b"MZ_OLD_V1_0_3").unwrap();
        write_mirror_meta(&meta_path, "1.0.3", 1000);

        // 1. 拒绝非 PE (无 MZ 魔数) 文件，自动清理暂存文件且绝不破坏现有镜像
        let bad_tmp = bin_dir.join("bad.update.tmp");
        fs::write(&bad_tmp, b"NOT_AN_EXE").unwrap();
        assert!(install_downloaded_update_with_root(&bad_tmp, &tmp_root, "1.0.4").is_err());
        assert!(!bad_tmp.exists(), "非法暂存文件应被立即清理");
        assert_eq!(fs::read(&mirror_exe).unwrap(), b"MZ_OLD_V1_0_3");

        // 2. 合法 PE 文件原地热替换成功、更新 mirror.meta、清理暂存文件
        let good_tmp = bin_dir.join("good.update.tmp");
        fs::write(&good_tmp, b"MZ_NEW_V1_0_4_BINARY").unwrap();
        let installed = install_downloaded_update_with_root(&good_tmp, &tmp_root, "1.0.4")
            .expect("合法更新包应成功热替换");
        assert_eq!(installed, mirror_exe);
        assert!(!good_tmp.exists(), "暂存文件安装后应被清理");
        assert_eq!(fs::read(&mirror_exe).unwrap(), b"MZ_NEW_V1_0_4_BINARY");
        let meta = read_mirror_meta(&meta_path).expect("mirror.meta 应已写入新版本");
        assert_eq!(meta.version, (1, 0, 4));

        let _ = fs::remove_dir_all(&tmp_root);
    }

    #[test]
    fn test_alias_path_traversal_is_blocked_in_store_helpers() {
        let vm_id = "vm_safe_1";
        let sandbox = vm_sandbox_path(vm_id);
        for bad_alias in [
            "../../../../Users/Public/pwn",
            r"..\..\pwn",
            "C:evil",
            "C:\\Windows\\evil",
            "bad\r\nline",
        ] {
            assert!(save_icon_assets(vm_id, bad_alias, &Some("AAAA".into())).is_none());
            assert!(ensure_icon_ico(vm_id, bad_alias, &Some("AAAA".into())).is_none());
            assert!(load_icon_png_bytes(vm_id, bad_alias).is_none());
            assert!(png_path_readonly(vm_id, bad_alias).starts_with(&sandbox));
            assert!(ico_path_readonly(vm_id, bad_alias).starts_with(&sandbox));
            assert!(rdp_path_readonly(vm_id, bad_alias).starts_with(&sandbox));
        }
    }

    #[test]
    fn test_merge_external_launch_meta_preserves_newer_cli_writes() {
        let mut mem = AppStore::default();
        let mut vm = VmRecord::from_vmx("Win10".into(), r"D:\w10.vmx".into(), "Win10".into());
        vm.last_ip = "192.168.1.10".into();
        vm.published_apps.push(crate::model::PublishedApp {
            alias: "QQ".into(),
            name: "QQ".into(),
            path: r"C:\QQ.exe".into(),
            icon_png_b64: None,
            pinned: true,
            last_launched_ts: 1000,
            cmdline: String::new(),
        });
        let mut disk = mem.clone();
        mem.vms.push(vm.clone());
        let mut vm_disk = vm;
        vm_disk.last_ip = "192.168.1.22".into();
        vm_disk.published_apps[0].last_launched_ts = 2500;
        disk.vms.push(vm_disk);

        assert!(merge_external_launch_meta(&mut mem, &disk));
        assert_eq!(mem.vms[0].published_apps[0].last_launched_ts, 2500);
        assert_eq!(mem.vms[0].last_ip, "192.168.1.22");

        // 若磁盘比内存旧，则不得倒退覆盖内存中的新时间戳与 IP
        disk.vms[0].published_apps[0].last_launched_ts = 1500;
        disk.vms[0].last_ip = "192.168.1.99".into();
        assert!(!merge_external_launch_meta(&mut mem, &disk));
        assert_eq!(mem.vms[0].published_apps[0].last_launched_ts, 2500);
        assert_eq!(mem.vms[0].last_ip, "192.168.1.22");

        // 若主界面刚删除了最近启动的应用（磁盘仍保留该旧应用的高时间戳），不得误用磁盘旧 IP 覆盖内存新 IP
        disk.vms[0].published_apps.push(crate::model::PublishedApp {
            alias: "DeletedApp".into(),
            name: "DeletedApp".into(),
            path: r"C:\del.exe".into(),
            icon_png_b64: None,
            pinned: false,
            last_launched_ts: 9999,
            cmdline: String::new(),
        });
        disk.vms[0].last_ip = "192.168.1.88".into();
        assert!(!merge_external_launch_meta(&mut mem, &disk));
        assert_eq!(mem.vms[0].last_ip, "192.168.1.22");
    }
}
