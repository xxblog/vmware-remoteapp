use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// 在编译期零外部依赖渲染 4×4 超采样矢量品牌图标：
/// 1. 输出 `vmra_window_icon_32.rgba` 供主程序与启动器窗口标题栏复用，保证 PE/托盘/窗口三处图标 100% 视觉一致；
/// 2. 在 Windows 目标下生成多分辨率 `.ico` 并通过 `rc.exe` 嵌入 PE 资源节（ID = 1）。
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");
    println!("cargo:rerun-if-env-changed=PROFILE");

    let out_dir = match env::var("OUT_DIR") {
        Ok(v) => PathBuf::from(v),
        Err(e) => {
            println!("cargo:warning=无法读取 OUT_DIR: {}", e);
            return;
        }
    };

    // 统一生成 32x32 矢量超采样窗口图标原始 RGBA，供 icons.rs 通过 include_bytes! 直接读取
    let window_rgba = render_command_icon_rgba(32, false);
    let rgba_path = out_dir.join("vmra_window_icon_32.rgba");
    if let Err(e) = fs::write(&rgba_path, &window_rgba) {
        println!("cargo:warning=写入窗口图标像素文件失败: {}", e);
    }

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let ico_path = out_dir.join("vmra_app.ico");
    let ico_running_path = out_dir.join("vmra_app_running.ico");
    let manifest_path = out_dir.join("vmra_app.manifest");
    let rc_path = out_dir.join("vmra_app.rc");
    let res_path = out_dir.join("vmra_app.res");

    // 覆盖 Windows 100%~200% DPI 常见托盘/窗口/桌面快捷方式尺寸（裁剪 128px 未压缩 DIB 帧可无痛瘦身 ~68 KB）
    let icon_sizes = &[16, 20, 24, 32, 48, 64];
    let ico_bytes = build_multi_res_ico(icon_sizes, Some(&window_rgba), false);
    if let Err(e) = fs::write(&ico_path, &ico_bytes) {
        println!("cargo:warning=写入应用图标 .ico 失败: {}", e);
        return;
    }

    // 资源 ID = 2：带右下角绿色播放三角 ▶ 角标的「虚拟机运行中」托盘图标（仅托盘使用，覆盖 100%~200% DPI 原生帧）
    let ico_running_bytes = build_multi_res_ico(&[16, 20, 24, 32], None, true);
    if let Err(e) = fs::write(&ico_running_path, &ico_running_bytes) {
        println!("cargo:warning=写入运行态托盘图标 .ico 失败: {}", e);
        return;
    }

    // 嵌入标准 Per-Monitor V2 DPI 清单，确保主窗口建起前的原生诊断 MessageBoxW 在高分屏上也清晰锐利
    let manifest_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2, PerMonitor</dpiAwareness>
    </windowsSettings>
  </application>
</assembly>
"#;
    if let Err(e) = fs::write(&manifest_path, manifest_xml) {
        println!("cargo:warning=写入 DPI 清单 .manifest 失败: {}", e);
        return;
    }

    // 在 OUT_DIR 下使用纯 ASCII 相对文件名执行 rc.exe，避免含非 ASCII 路径导致资源编译器失败
    // 同时嵌入标准 Windows VS_VERSION_INFO 版本资源（自动同步 Cargo.toml 版本号，完善文件属性页元数据）
    let pkg_ver = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".to_string());
    let ver_major: u16 = env::var("CARGO_PKG_VERSION_MAJOR")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let ver_minor: u16 = env::var("CARGO_PKG_VERSION_MINOR")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let ver_patch: u16 = env::var("CARGO_PKG_VERSION_PATCH")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let file_ver_quad = format!("{}.{}.{}.0", ver_major, ver_minor, ver_patch);
    let rc_content = format!(
        "1 ICON \"vmra_app.ico\"\r\n\
         2 ICON \"vmra_app_running.ico\"\r\n\
         1 24 \"vmra_app.manifest\"\r\n\
         \r\n\
         1 VERSIONINFO\r\n\
         FILEVERSION {maj},{min},{pat},0\r\n\
         PRODUCTVERSION {maj},{min},{pat},0\r\n\
         FILEFLAGSMASK 0x3fL\r\n\
         FILEFLAGS 0x0L\r\n\
         FILEOS 0x40004L\r\n\
         FILETYPE 0x1L\r\n\
         FILESUBTYPE 0x0L\r\n\
         BEGIN\r\n\
             BLOCK \"StringFileInfo\"\r\n\
             BEGIN\r\n\
                 BLOCK \"040904B0\"\r\n\
                 BEGIN\r\n\
                     VALUE \"FileDescription\", \"VMware RemoteApp Studio\\0\"\r\n\
                     VALUE \"FileVersion\", \"{file_ver}\\0\"\r\n\
                     VALUE \"InternalName\", \"vmware-remoteapp\\0\"\r\n\
                     VALUE \"LegalCopyright\", \"Copyright (c) 2026 VMware RemoteApp Studio Contributors (MIT License)\\0\"\r\n\
                     VALUE \"OriginalFilename\", \"vmware-remoteapp.exe\\0\"\r\n\
                     VALUE \"ProductName\", \"VMware RemoteApp Studio\\0\"\r\n\
                     VALUE \"ProductVersion\", \"{prod_ver}\\0\"\r\n\
                 END\r\n\
             END\r\n\
             BLOCK \"VarFileInfo\"\r\n\
             BEGIN\r\n\
                 VALUE \"Translation\", 0x0409, 1200\r\n\
             END\r\n\
         END\r\n",
        maj = ver_major,
        min = ver_minor,
        pat = ver_patch,
        file_ver = file_ver_quad,
        prod_ver = pkg_ver,
    );
    if let Err(e) = fs::write(&rc_path, rc_content) {
        println!("cargo:warning=写入资源脚本 .rc 失败: {}", e);
        return;
    }

    if env::var("PROFILE").as_deref() == Ok("release")
        && env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        // 仅对 Release 主二进制启用 MSVC 深度 COMDAT 函数折叠与剥离调试目录，不干扰 cargo test 增量链接
        println!("cargo:rustc-link-arg-bin=vmware-remoteapp=/INCREMENTAL:NO");
        println!("cargo:rustc-link-arg-bin=vmware-remoteapp=/OPT:REF");
        println!("cargo:rustc-link-arg-bin=vmware-remoteapp=/OPT:ICF=5");
        println!("cargo:rustc-link-arg-bin=vmware-remoteapp=/DEBUG:NONE");
    }

    let Some(rc_exe) = locate_rc_exe() else {
        println!("cargo:warning=未找到 rc.exe，跳过 PE 图标资源嵌入");
        return;
    };

    let output = Command::new(&rc_exe)
        .current_dir(&out_dir)
        .args(["/nologo", "/fo", "vmra_app.res", "vmra_app.rc"])
        .output();

    match output {
        Ok(o) if o.status.success() && res_path.exists() => {
            // 仅链接到主二进制 vmware-remoteapp.exe，不干扰 cargo test 测试可执行文件
            println!(
                "cargo:rustc-link-arg-bin=vmware-remoteapp={}",
                res_path.display()
            );
        }
        Ok(o) => {
            let msg = String::from_utf8_lossy(&o.stderr);
            println!(
                "cargo:warning=rc.exe 编译图标资源失败 ({}): {}",
                o.status,
                msg.trim()
            );
        }
        Err(e) => {
            println!("cargo:warning=无法启动 rc.exe: {}", e);
        }
    }
}

fn find_rc_under_kits_bin(kits_bin: &Path, arch_dir: &str) -> Option<PathBuf> {
    if !kits_bin.is_dir() {
        return None;
    }
    if let Ok(entries) = fs::read_dir(kits_bin) {
        let mut versions: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|x| x.path()))
            .filter(|p| p.is_dir())
            .collect();
        versions.sort();
        versions.reverse();
        for v in versions {
            let cand = v.join(arch_dir).join("rc.exe");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    let fallback = kits_bin.join(arch_dir).join("rc.exe");
    fallback.is_file().then_some(fallback)
}

fn locate_rc_exe() -> Option<PathBuf> {
    if let Ok(path_var) = env::var("PATH") {
        for dir in env::split_paths(&path_var) {
            let cand = dir.join("rc.exe");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }

    let arch_dir = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86") => "x86",
        Ok("aarch64") => "arm64",
        _ => "x64",
    };

    if let Ok(sdk_dir) = env::var("WindowsSdkDir") {
        let bin = PathBuf::from(sdk_dir).join("bin");
        if let Some(found) = find_rc_under_kits_bin(&bin, arch_dir) {
            return Some(found);
        }
    }

    let mut kit_roots = Vec::new();
    for env_key in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Ok(pf) = env::var(env_key) {
            kit_roots.push(PathBuf::from(pf).join(r"Windows Kits\10\bin"));
        }
    }
    kit_roots.push(PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin"));

    for root in kit_roots {
        if let Some(found) = find_rc_under_kits_bin(&root, arch_dir) {
            return Some(found);
        }
    }
    None
}

/// 生成标准 Windows 多帧 32bpp DIB ICO（全版本 Win7~Win11 原生兼容）
fn build_multi_res_ico(
    sizes: &[u32],
    cached_32_rgba: Option<&[u8]>,
    running_badge: bool,
) -> Vec<u8> {
    let mut frames: Vec<(u32, Vec<u8>)> = Vec::with_capacity(sizes.len());
    for &sz in sizes {
        let payload = if sz == 32 {
            if let Some(cached) = cached_32_rgba {
                encode_dib_frame(sz, cached)
            } else {
                let rgba = render_command_icon_rgba(sz, running_badge);
                encode_dib_frame(sz, &rgba)
            }
        } else {
            let rgba = render_command_icon_rgba(sz, running_badge);
            encode_dib_frame(sz, &rgba)
        };
        frames.push((sz, payload));
    }

    let count = frames.len() as u16;
    let header_len = 6usize + 16usize * frames.len();
    let total_payload: usize = frames.iter().map(|(_, d)| d.len()).sum();
    let mut out = Vec::with_capacity(header_len + total_payload);

    // ICONDIR
    out.extend_from_slice(&0u16.to_le_bytes()); // Reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // Type = ICON
    out.extend_from_slice(&count.to_le_bytes());

    // ICONDIRENTRY table
    let mut offset = header_len as u32;
    for (sz, data) in &frames {
        let dim = if *sz >= 256 { 0u8 } else { *sz as u8 };
        out.push(dim);
        out.push(dim);
        out.push(0);
        out.push(0);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += data.len() as u32;
    }

    for (_, data) in frames {
        out.extend_from_slice(&data);
    }
    out
}

/// 将 RGBA 像素编码为标准 ICO 32bpp BITMAPINFOHEADER + BGRA (bottom-up) + AND mask
fn encode_dib_frame(size: u32, rgba: &[u8]) -> Vec<u8> {
    let w = size as usize;
    let h = size as usize;
    let and_row_bytes = ((w + 31) / 32) * 4;
    let and_len = and_row_bytes * h;
    let xor_len = w * h * 4;

    let mut buf = Vec::with_capacity(40 + xor_len + and_len);
    buf.extend_from_slice(&40u32.to_le_bytes());
    buf.extend_from_slice(&(size as i32).to_le_bytes());
    buf.extend_from_slice(&((size * 2) as i32).to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes());
    buf.extend_from_slice(&32u16.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&(xor_len as u32).to_le_bytes());
    buf.extend_from_slice(&0i32.to_le_bytes());
    buf.extend_from_slice(&0i32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());

    // XOR mask: bottom-up BGRA
    for y in (0..h).rev() {
        let row_start = y * w * 4;
        for x in 0..w {
            let idx = row_start + x * 4;
            buf.push(rgba[idx + 2]);
            buf.push(rgba[idx + 1]);
            buf.push(rgba[idx]);
            buf.push(rgba[idx + 3]);
        }
    }

    // AND mask: 1bpp bottom-up（循环外复用单行缓冲）
    let mut row = vec![0u8; and_row_bytes];
    for y in (0..h).rev() {
        row.fill(0);
        let row_start = y * w * 4;
        for x in 0..w {
            if rgba[row_start + x * 4 + 3] < 16 {
                row[x / 8] |= 1 << (7 - (x % 8));
            }
        }
        buf.extend_from_slice(&row);
    }

    buf
}

/// 4×4 超采样矢量渲染 Command 曜石电光双窗品牌图标（可选右下角绿色播放三角 ▶ 运行角标）
fn render_command_icon_rgba(size: u32, running_badge: bool) -> Vec<u8> {
    let n = size as usize;
    let mut out = vec![0u8; n * n * 4];
    let samples = 4usize;
    let inv = 1.0_f32 / (samples * samples) as f32;

    for y in 0..n {
        for x in 0..n {
            let mut acc_r = 0.0_f32;
            let mut acc_g = 0.0_f32;
            let mut acc_b = 0.0_f32;
            let mut acc_a = 0.0_f32;

            for sy in 0..samples {
                for sx in 0..samples {
                    let u = (x as f32 + (sx as f32 + 0.5) / samples as f32) / n as f32;
                    let v = (y as f32 + (sy as f32 + 0.5) / samples as f32) / n as f32;
                    let [r, g, b, a] = sample_command_icon(u, v, running_badge);
                    acc_r += r * a;
                    acc_g += g * a;
                    acc_b += b * a;
                    acc_a += a;
                }
            }

            let alpha = (acc_a * inv).clamp(0.0, 1.0);
            let idx = (y * n + x) * 4;
            if alpha > 0.001 {
                let r = (acc_r * inv / alpha).clamp(0.0, 255.0);
                let g = (acc_g * inv / alpha).clamp(0.0, 255.0);
                let b = (acc_b * inv / alpha).clamp(0.0, 255.0);
                out[idx] = r.round() as u8;
                out[idx + 1] = g.round() as u8;
                out[idx + 2] = b.round() as u8;
                out[idx + 3] = (alpha * 255.0).round() as u8;
            }
        }
    }

    out
}

fn sdf_rounded_box(px: f32, py: f32, cx: f32, cy: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - hx + r;
    let qy = (py - cy).abs() - hy + r;
    let out_d = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let in_d = qx.max(qy).min(0.0);
    out_d + in_d - r
}

/// 精确 2D 三角形有向距离场（内部 <= 0，外部 > 0，用于 4×4 超采样右下角绿色播放三角 ▶）
fn sdf_triangle(px: f32, py: f32, p0: (f32, f32), p1: (f32, f32), p2: (f32, f32)) -> f32 {
    let e0 = (p1.0 - p0.0, p1.1 - p0.1);
    let e1 = (p2.0 - p1.0, p2.1 - p1.1);
    let e2 = (p0.0 - p2.0, p0.1 - p2.1);
    let v0 = (px - p0.0, py - p0.1);
    let v1 = (px - p1.0, py - p1.1);
    let v2 = (px - p2.0, py - p2.1);

    let dot = |a: (f32, f32), b: (f32, f32)| a.0 * b.0 + a.1 * b.1;
    let clamp01 = |t: f32| t.clamp(0.0, 1.0);

    let t0 = clamp01(dot(v0, e0) / dot(e0, e0));
    let pq0 = (v0.0 - e0.0 * t0, v0.1 - e0.1 * t0);
    let t1 = clamp01(dot(v1, e1) / dot(e1, e1));
    let pq1 = (v1.0 - e1.0 * t1, v1.1 - e1.1 * t1);
    let t2 = clamp01(dot(v2, e2) / dot(e2, e2));
    let pq2 = (v2.0 - e2.0 * t2, v2.1 - e2.1 * t2);

    let s = (e0.0 * e2.1 - e0.1 * e2.0).signum();
    let d_sq = dot(pq0, pq0).min(dot(pq1, pq1)).min(dot(pq2, pq2));
    let side = (s * (v0.0 * e0.1 - v0.1 * e0.0))
        .min(s * (v1.0 * e1.1 - v1.1 * e1.0))
        .min(s * (v2.0 * e2.1 - v2.1 * e2.0));
    if side >= 0.0 {
        -d_sq.sqrt()
    } else {
        d_sq.sqrt()
    }
}

fn blend_over(dst: [f32; 4], src: [f32; 4]) -> [f32; 4] {
    let sa = src[3];
    let da = dst[3];
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 0.0001 {
        return [0.0; 4];
    }
    [
        (src[0] * sa + dst[0] * da * (1.0 - sa)) / out_a,
        (src[1] * sa + dst[1] * da * (1.0 - sa)) / out_a,
        (src[2] * sa + dst[2] * da * (1.0 - sa)) / out_a,
        out_a,
    ]
}

fn sample_command_icon(u: f32, v: f32, running_badge: bool) -> [f32; 4] {
    // 1. 曜石圆角底盘
    let d_bg = sdf_rounded_box(u, v, 0.5, 0.5, 0.44, 0.44, 0.16);
    let mut col = if d_bg <= 0.0 {
        // 微妙纵深冷蓝渐变底
        let grad = (u * 0.35 + v * 0.65).clamp(0.0, 1.0);
        let mut c = [
            14.0 + grad * 10.0,
            17.0 + grad * 12.0,
            27.0 + grad * 18.0,
            1.0,
        ];

        // 细腻紫蓝外描边
        if d_bg > -0.042 {
            c = blend_over(c, [86.0, 99.0, 168.0, 0.92]);
        }

        // 2. 后窗（电光靛紫 #6E7BF2，左上偏移）
        let d_back = sdf_rounded_box(u, v, 0.41, 0.41, 0.21, 0.21, 0.055);
        if d_back <= 0.0 {
            if d_back > -0.055 {
                c = blend_over(c, [110.0, 123.0, 242.0, 1.0]);
            } else {
                c = blend_over(c, [110.0, 123.0, 242.0, 0.16]);
            }
        }

        // 3. 前窗（翡翠直通绿 #34D399，右下偏移，带深色内底遮挡后窗交叉线更利落）
        let d_front = sdf_rounded_box(u, v, 0.59, 0.59, 0.21, 0.21, 0.055);
        if d_front <= 0.0 {
            if d_front > -0.055 {
                c = blend_over(c, [52.0, 211.0, 153.0, 1.0]);
            } else {
                c = blend_over(c, [15.0, 23.0, 32.0, 0.92]);
                c = blend_over(c, [52.0, 211.0, 153.0, 0.18]);
            }
        }
        c
    } else {
        [0.0, 0.0, 0.0, 0.0]
    };

    // 4. 运行中托盘角标：右下角带完整 360° 深色隔离描边的鲜亮绿色播放三角 ▶（整体严格留在 [0,1] 画布内不被裁切）
    if running_badge {
        let d_tri = sdf_triangle(u, v, (0.48, 0.44), (0.48, 0.92), (0.92, 0.68));
        if d_tri <= 0.062 {
            col = blend_over(col, [10.0, 13.0, 20.0, 0.98]);
        }
        if d_tri <= 0.0 {
            // 顶部微亮 (#4ADE80) -> 底部饱满翠绿 (#22C55E)，在暗/浅色任务栏上均有极高对比度
            let t = ((v - 0.44) / 0.48).clamp(0.0, 1.0);
            let r = 74.0 - t * 40.0;
            let g = 222.0 - t * 25.0;
            let b = 128.0 - t * 34.0;
            col = blend_over(col, [r, g, b, 1.0]);
        }
    }

    col
}
