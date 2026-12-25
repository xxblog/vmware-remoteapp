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

fn ensure_parent_dir(path: &Path) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
}

fn vm_sandbox_path(vm_id: &str) -> PathBuf {
    root_dir_cached().join("vms").join(vm_id)
}

fn rdp_path_readonly(vm_id: &str, alias: &str) -> PathBuf {
    vm_sandbox_path(vm_id)
        .join("rdp")
        .join(format!("{}.rdp", alias))
}

fn ico_path_readonly(vm_id: &str, alias: &str) -> PathBuf {
    vm_sandbox_path(vm_id)
        .join("icons")
        .join(format!("{}.ico", alias))
}

fn png_path_readonly(vm_id: &str, alias: &str) -> PathBuf {
    vm_sandbox_path(vm_id)
        .join("icons")
        .join(format!("{}.png", alias))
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

/// 将任意图像编码为标准单帧 32-bit BGRA DIB Windows `.ico`（零额外 image/ico 特性依赖，兼容 Win7~Win11）
fn encode_image_to_ico_bytes(img: &image::DynamicImage) -> Vec<u8> {
    let resized;
    let rgba = if img.width() > MAX_ICO_DIM || img.height() > MAX_ICO_DIM {
        resized = img.resize(MAX_ICO_DIM, MAX_ICO_DIM, image::imageops::FilterType::Triangle);
        resized.to_rgba8()
    } else {
        img.to_rgba8()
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
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 {
        return Err("图片尺寸无效".into());
    }
    let side = w.min(h);
    let cropped = img.crop_imm((w - side) / 2, (h - side) / 2, side, side);
    let resized = cropped.resize_exact(
        target_size,
        target_size,
        image::imageops::FilterType::Triangle,
    );
    let rgba = resized.to_rgba8();
    Ok((rgba.width(), rgba.height(), rgba.into_raw()))
}

/// 将任意常见图片（PNG 原生零进程解码，JPG/BMP/ICO/GIF/TIFF 等自动借用系统 GDI+ 转换）居中裁剪为 96×96 RGBA 字节
pub fn decode_image_file_to_square_rgba(src: &Path) -> Result<(u32, u32, Vec<u8>), String> {
    let img = if let Ok(native) = image::open(src) {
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

/// 将 96×96 RGBA 图像零拷贝借用保存为虚拟机自定义图标 PNG
pub fn save_vm_badge_rgba(vm_id: &str, w: u32, h: u32, rgba: &[u8]) -> Result<(), String> {
    let buf: image::ImageBuffer<image::Rgba<u8>, &[u8]> = image::ImageBuffer::from_raw(w, h, rgba)
        .ok_or_else(|| "图标像素数据长度无效".to_string())?;
    let dst = vm_badge_png_path_readonly(vm_id);
    ensure_parent_dir(&dst);
    buf.save_with_format(&dst, ImageFormat::Png)
        .map_err(|e| format!("保存虚拟机图标失败：{}", e))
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
    let png_dst = png_path_readonly(vm_id, alias);
    let ico_dst = ico_path_readonly(vm_id, alias);
    write_icon_assets_to_paths(&png_dst, &ico_dst, b64)
}

/// 确保快捷方式所需的 `.ico` 存在（优先复用已存 `.ico`，否则从 `.png` 或 Base64 生成）
pub fn ensure_icon_ico(vm_id: &str, alias: &str, b64: &Option<String>) -> Option<PathBuf> {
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
    fs::read(png_path_readonly(vm_id, alias)).ok()
}

/// 移除单个应用时清理宿主机磁盘缓存（.rdp / .ico / .png，纯删除不触发建目录）
pub fn cleanup_app_files(vm_id: &str, alias: &str) {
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

pub fn save_store(store: &AppStore) -> Result<(), String> {
    save_store_to_path(store, &root_dir_cached().join("store.json"))
}

fn save_store_to_path(store: &AppStore, path: &Path) -> Result<(), String> {
    let _io_guard = store_io_lock().lock();
    let mut persisted = store.clone();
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
}
