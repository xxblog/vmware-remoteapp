use crate::i18n::tr;
use crate::model::{
    sanitize_custom_rdp_lines, AppStore, AudioOutputMode, AuthLevelMode, ConnectionProfile,
    DriveRedirectMode, KeyboardHookMode, PublishedApp, RdpPreset, VmRecord, DEFAULT_RDP_PORT,
};
use crate::proc_util::{
    format_cmd_error, ps_single_quote_escape, run_cmd_with_timeout, run_temp_ps1,
    system32_tool_path, write_utf8_bom_file,
};
use crate::win_api;
use std::fmt::Write as _;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use winreg::enums::*;
use winreg::RegKey;

const MIN_DESKTOP_WIDTH: u16 = 800;
const MAX_DESKTOP_WIDTH: u16 = 7680;
const MIN_DESKTOP_HEIGHT: u16 = 600;
const MAX_DESKTOP_HEIGHT: u16 = 4320;
pub(crate) const SHA1_HEX_LEN: usize = 40;
const SHA256_HEX_LEN: usize = 64;
const SIGN_CERT_SUBJECT: &str = "CN=VMware RemoteApp Local Signer";
const TS_POLICY_SUBKEY: &str = r"SOFTWARE\Policies\Microsoft\Windows NT\Terminal Services";
const TRUSTED_THUMBPRINTS_VAL: &str = "TrustedCertThumbprints";

pub fn resolve_preset(store: &AppStore, vm: &VmRecord) -> RdpPreset {
    store
        .presets
        .iter()
        .find(|p| p.id == vm.preset_id)
        .cloned()
        .or_else(|| store.presets.first().cloned())
        .unwrap_or_else(|| crate::model::builtin_presets_ref()[0].clone())
}

/// 将 RDP 文本编码为 Windows mstsc.exe 原生要求的 UTF-16 LE with BOM（根治中文名与别名乱码）
fn encode_utf16_le_bom(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + text.len() * 2);
    out.extend_from_slice(&[0xFF, 0xFE]);
    for u in text.encode_utf16() {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

#[inline]
fn bool_i(v: bool) -> u8 {
    u8::from(v)
}

fn write_full_addr_header(out: &mut String, ip: &str, rdp_port: u16) {
    let ip_clean = ip.trim();
    if rdp_port == DEFAULT_RDP_PORT {
        let _ = writeln!(out, "full address:s:{}\r", ip_clean);
        let _ = writeln!(out, "alternate full address:s:{}\r", ip_clean);
    } else {
        let _ = writeln!(out, "full address:s:{}:{}\r", ip_clean, rdp_port);
        let _ = writeln!(out, "alternate full address:s:{}:{}\r", ip_clean, rdp_port);
    }
    let _ = writeln!(out, "server port:i:{}\r", rdp_port);
}

fn write_desktop_geometry_lines(out: &mut String, p: &RdpPreset, sep: &str) {
    let screen_mode = if p.desktop_fullscreen { 2 } else { 1 };
    let w = p.desktop_width.clamp(MIN_DESKTOP_WIDTH, MAX_DESKTOP_WIDTH);
    let h = p.desktop_height.clamp(MIN_DESKTOP_HEIGHT, MAX_DESKTOP_HEIGHT);
    let _ = write!(
        out,
        "screen mode id:i:{screen_mode}{sep}\
         desktopwidth:i:{w}{sep}\
         desktopheight:i:{h}{sep}\
         smart sizing:i:{smart}{sep}",
        smart = bool_i(p.smart_sizing),
    );
}

/// 单缓冲直接拼接预设公共 RDP 行（零 Vec/String 碎片分配）
fn write_preset_common_lines(out: &mut String, p: &RdpPreset, sep: &str) {
    let audio_code: u8 = match p.audio_mode {
        AudioOutputMode::Local => 0,
        AudioOutputMode::Remote => 1,
        AudioOutputMode::Mute => 2,
    };
    let kb_code: u8 = match p.keyboard_hook {
        KeyboardHookMode::Local => 0,
        KeyboardHookMode::Remote => 1,
        KeyboardHookMode::FullScreenOnly => 2,
    };
    let auth_code: u8 = match p.auth_level {
        AuthLevelMode::NoWarn => 0,
        AuthLevelMode::Strict => 1,
        AuthLevelMode::Warn => 2,
    };

    // 仅使用现代多显示器 use multimon，避免破坏窗口最大化的老式 span monitors
    let _ = write!(
        out,
        "redirectclipboard:i:{clip}{sep}\
         redirectprinters:i:{print}{sep}\
         redirectsmartcards:i:{smartcard}{sep}\
         audiomode:i:{audio_code}{sep}\
         audiocapturemode:i:{mic}{sep}\
         keyboardhook:i:{kb_code}{sep}\
         use multimon:i:{multimon}{sep}\
         dynamic resolution:i:{hidpi}{sep}\
         allow font smoothing:i:{font}{sep}\
         session bpp:i:{bpp}{sep}\
         allow desktop composition:i:{comp}{sep}\
         disable full window drag:i:{no_drag}{sep}\
         disable menu anims:i:{no_anim}{sep}\
         bitmapcachepersistenable:i:{bcache}{sep}\
         videoplaybackmode:i:{video}{sep}",
        clip = bool_i(p.clipboard),
        print = bool_i(p.printers),
        smartcard = bool_i(p.smartcards),
        mic = bool_i(p.microphone),
        multimon = bool_i(p.multimon),
        hidpi = bool_i(p.hidpi_dynamic),
        font = bool_i(p.font_smoothing),
        bpp = p.normalized_color_bpp(),
        comp = bool_i(p.desktop_composition),
        no_drag = bool_i(!p.full_window_drag),
        no_anim = bool_i(!p.menu_anims),
        bcache = bool_i(p.bitmap_cache),
        video = bool_i(p.video_playback),
    );

    match p.connection_profile {
        ConnectionProfile::Auto => {
            let _ = write!(out, "networkautodetect:i:1{sep}bandwidthautodetect:i:1{sep}");
        }
        ConnectionProfile::Lan => {
            let _ = write!(
                out,
                "networkautodetect:i:0{sep}bandwidthautodetect:i:0{sep}connection type:i:6{sep}"
            );
        }
        ConnectionProfile::LowBandwidth => {
            let _ = write!(
                out,
                "networkautodetect:i:0{sep}bandwidthautodetect:i:0{sep}connection type:i:2{sep}"
            );
        }
    }

    let _ = write!(
        out,
        "compression:i:{compr}{sep}\
         authentication level:i:{auth_code}{sep}\
         prompt for credentials:i:{prompt}{sep}\
         enablecredsspsupport:i:{credssp}{sep}\
         negotiate security layer:i:1{sep}\
         autoreconnection enabled:i:{reconn}{sep}",
        compr = bool_i(p.compression),
        prompt = bool_i(p.prompt_cred),
        credssp = bool_i(p.enable_credssp),
        reconn = bool_i(p.auto_reconnect),
    );

    match p.drive_mode {
        DriveRedirectMode::Off => {}
        DriveRedirectMode::All => {
            let _ = write!(out, "drivestoredirect:s:*{sep}");
        }
        DriveRedirectMode::Selected => {
            let norm = p.normalized_drive_letters();
            if !norm.is_empty() {
                let _ = write!(out, "drivestoredirect:s:{norm}{sep}");
            }
        }
    }
    if p.usb_pnp {
        let _ = write!(out, "devicestoredirect:s:*{sep}");
    }
    if p.camera {
        let _ = write!(out, "camerastoredirect:s:*{sep}");
    }

    let (extra_lines, _) = sanitize_custom_rdp_lines(&p.custom_rdp_lines);
    for line in extra_lines {
        out.push_str(&line);
        out.push_str(sep);
    }
}

/// 生成当前预设对应的 `.rdp` 关键参数只读预览文本（供设置页专业用户即时核验）
pub fn build_preset_preview_rdp(p: &RdpPreset) -> String {
    let mut out = String::with_capacity(1024);
    let _ = write!(out, "disableremoteappcapscheck:i:{}\n", bool_i(p.win7_caps_bypass));
    write_desktop_geometry_lines(&mut out, p, "\n");
    write_preset_common_lines(&mut out, p, "\n");
    if out.ends_with('\n') {
        out.pop();
    }
    out
}

fn sanitize_rdp_single_line(raw: &str) -> String {
    raw.chars()
        .filter(|&c| c != '\r' && c != '\n' && c != '\0')
        .collect::<String>()
        .trim()
        .to_string()
}

pub fn build_rdp_text(ip: &str, vm: &VmRecord, app: &PublishedApp, p: &RdpPreset) -> String {
    let mut out = String::with_capacity(1024);
    write_full_addr_header(&mut out, ip, vm.rdp_port);
    let safe_alias = sanitize_rdp_single_line(&app.alias);
    let safe_name = sanitize_rdp_single_line(&app.name);
    let safe_user = sanitize_rdp_single_line(&vm.username);
    let safe_cmd = sanitize_rdp_single_line(&app.cmdline);
    let _ = write!(
        out,
        "remoteapplicationmode:i:1\r\n\
         remoteapplicationprogram:s:||{alias}\r\n\
         remoteapplicationname:s:{name}\r\n\
         alternate shell:s:rdpinit.exe\r\n\
         disableremoteappcapscheck:i:{caps}\r\n",
        alias = safe_alias,
        name = safe_name,
        caps = bool_i(p.win7_caps_bypass),
    );
    if !safe_user.is_empty() {
        let _ = write!(out, "username:s:{}\r\n", safe_user);
    }
    if !safe_cmd.is_empty() {
        let _ = write!(out, "remoteapplicationcmdline:s:{}\r\n", safe_cmd);
    }
    write_preset_common_lines(&mut out, p, "\r\n");
    out
}

fn build_full_desktop_rdp_text(ip: &str, vm: &VmRecord, p: &RdpPreset) -> String {
    let mut out = String::with_capacity(1024);
    write_full_addr_header(&mut out, ip, vm.rdp_port);
    write_desktop_geometry_lines(&mut out, p, "\r\n");
    let safe_user = sanitize_rdp_single_line(&vm.username);
    if !safe_user.is_empty() {
        let _ = write!(out, "username:s:{}\r\n", safe_user);
    }
    write_preset_common_lines(&mut out, p, "\r\n");
    out
}

fn rdp_cred_targets(ip: &str, port: u16) -> Vec<String> {
    let ip_clean = ip.trim();
    if ip_clean.is_empty() {
        return Vec::new();
    }
    let mut targets = Vec::with_capacity(2);
    targets.push(format!("TERMSRV/{}", ip_clean));
    if port != DEFAULT_RDP_PORT {
        targets.push(format!("TERMSRV/{}:{}", ip_clean, port));
    }
    targets
}

fn should_inject_rdp_credential(ip: &str, vm: &VmRecord, preset: &RdpPreset) -> bool {
    vm.auto_inject_rdp_cred
        && !preset.prompt_cred
        && !vm.username.trim().is_empty()
        && !vm.password.is_empty()
        && !ip.trim().is_empty()
}

/// 通过 Win32 CredWriteW 注入 TERMSRV 凭据（兼容默认及自定义端口，绝不暴露在进程命令行）
fn inject_rdp_credential(ip: &str, vm: &VmRecord, preset: &RdpPreset) -> Result<(), String> {
    if !should_inject_rdp_credential(ip, vm, preset) {
        return Ok(());
    }
    let user = vm.username.trim();
    for target in rdp_cred_targets(ip, vm.rdp_port) {
        win_api::write_rdp_credential(&target, user, &vm.password)?;
    }
    Ok(())
}

/// 清理宿主机 Windows 凭据管理器中残留的该虚拟机 TERMSRV 凭据
pub fn clear_vm_rdp_credentials(vm: &VmRecord) -> Result<(), String> {
    for target in rdp_cred_targets(&vm.last_ip, vm.rdp_port) {
        win_api::delete_rdp_credential(&target)?;
    }
    Ok(())
}

/// 本机自签证书指纹信息（同时保留 SHA-256 与 SHA-1 以兼容全版本 Windows mstsc）
#[derive(Debug, Clone)]
pub struct RdpSignCertInfo {
    pub sha256: String,
    pub sha1: String,
}

/// 合并逗号分隔的受信任证书指纹列表（自动大写、去空白、去重，绝不破坏用户原有指纹）
fn merge_thumbprints_csv(existing: &str, to_add: &[&str]) -> String {
    let mut items: Vec<String> = existing
        .split(',')
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty())
        .collect();
    for raw in to_add {
        let norm = raw.trim().to_ascii_uppercase();
        if !norm.is_empty() && !items.iter().any(|x| x == &norm) {
            items.push(norm);
        }
    }
    items.join(",")
}

/// 从逗号分隔的受信任证书指纹列表中精准移除指定指纹（不影响本机其它受信任证书）
fn remove_thumbprints_csv(existing: &str, to_remove: &[&str]) -> String {
    let targets: Vec<String> = to_remove
        .iter()
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty())
        .collect();
    existing
        .split(',')
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty() && !targets.iter().any(|t| t == s))
        .collect::<Vec<_>>()
        .join(",")
}

pub(crate) fn is_valid_sha1_hex(hash: &str) -> bool {
    let h = hash.trim();
    h.len() == SHA1_HEX_LEN && h.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_valid_sha256_hex(hash: &str) -> bool {
    let h = hash.trim();
    h.len() == SHA256_HEX_LEN && h.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_valid_cert_thumbprint_hex(hash: &str) -> bool {
    is_valid_sha1_hex(hash) || is_valid_sha256_hex(hash)
}

fn parse_cert_thumbprints_output(stdout: &str) -> Option<(String, String)> {
    stdout.lines().rev().find_map(|line| {
        let (s256, s1) = line.trim().split_once('|')?;
        if is_valid_sha256_hex(s256) && is_valid_sha1_hex(s1) {
            Some((s256.trim().to_ascii_uppercase(), s1.trim().to_ascii_uppercase()))
        } else {
            None
        }
    })
}

fn collect_thumbprints_to_remove(sha256: &str, sha1: &str, ps_output: &str) -> Vec<String> {
    let mut all_remove: Vec<String> = Vec::new();
    for raw in [sha256, sha1] {
        let up = raw.trim().to_ascii_uppercase();
        if is_valid_cert_thumbprint_hex(&up) && !all_remove.contains(&up) {
            all_remove.push(up);
        }
    }
    for pair in ps_output.trim().split(';') {
        if let Some((a, b)) = pair.trim().split_once('|') {
            for part in [a, b] {
                let up = part.trim().to_ascii_uppercase();
                if is_valid_cert_thumbprint_hex(&up) && !all_remove.contains(&up) {
                    all_remove.push(up);
                }
            }
        }
    }
    all_remove
}

fn is_uac_cancelled_message(detail: &str) -> bool {
    detail.contains("已取消") || detail.to_ascii_lowercase().contains("canceled")
}

fn locate_rdpsign_exe() -> Option<PathBuf> {
    let sys_p = system32_tool_path("rdpsign.exe");
    if sys_p.is_file() {
        return Some(sys_p);
    }
    if let Some(path_os) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_os) {
            let cand = dir.join("rdpsign.exe");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

/// 调用系统原生 `rdpsign.exe /sha256` 对 `.rdp` 文件进行数字签名
/// 注意：Windows `rdpsign.exe /sha256 <HASH>` 指定的是 SHA-256 签名算法，但 `<HASH>` 必须是 40 位证书 SHA-1 Thumbprint
fn sign_rdp_file(rdp_path: &Path, cert_sha1: &str) -> Result<(), String> {
    let hash = cert_sha1.trim();
    if !is_valid_sha1_hex(hash) {
        return Err("无效的证书 SHA-1 指纹（应为 40 位十六进制）".into());
    }
    let rdpsign = locate_rdpsign_exe().ok_or_else(|| {
        tr(
            "当前 Windows 系统未内置 rdpsign.exe（家庭版或精简版系统常见），无法自动签名 .rdp 文件",
            "rdpsign.exe is not installed on this Windows edition (common on Home or stripped builds)",
        )
        .to_string()
    })?;
    let mut cmd = Command::new(rdpsign);
    cmd.args(["/sha256", hash, "/q"])
        .arg(rdp_path)
        .creation_flags(win_api::CREATE_NO_WINDOW);
    let (ok, stdout, stderr) = run_cmd_with_timeout(&mut cmd, Duration::from_secs(12))?;
    if !ok {
        return Err(format!(
            "{}: {}",
            tr("rdpsign 签名失败", "rdpsign signing failed"),
            format_cmd_error(&stdout, &stderr)
        ));
    }
    Ok(())
}

/// 一键初始化本机自签证书并注册系统级发布者信任（消除 RemoteApp 未知发布者安全警告）：
/// 0. 先前置校验 `rdpsign.exe` 存在，防止家庭版/精简版先弹 UAC 写入孤儿根证书；
/// 1. 在 `CurrentUser\My` 生成或复用 10 年期、非 CA、仅代码签名、私钥不可导出的专属自签证书；
/// 2. 请求 UAC 前先现场试签一份临时 `.rdp` 验证 `rdpsign.exe` 链路畅通，失败则不写入系统根区；
/// 3. 请求一次 UAC 管理员授权，二次核验证书属性后将纯公钥安装至 `LocalMachine\Root` 并写入 `TrustedCertThumbprints`。
pub fn setup_rdp_auto_signing() -> Result<RdpSignCertInfo, String> {
    if locate_rdpsign_exe().is_none() {
        return Err(tr(
            "当前 Windows 系统未包含 rdpsign.exe（Windows 家庭版或精简版常见），不支持自动签名免弹窗；你仍可正常使用所有 RemoteApp 功能。",
            "rdpsign.exe is missing on this Windows edition (common on Home/lite builds); auto-signing is unavailable, while all RemoteApp features work normally.",
        )
        .into());
    }
    let stamp = &uuid::Uuid::new_v4().to_string()[..8];
    let tmp_dir = std::env::temp_dir();
    let cer_path = tmp_dir.join(format!("vmra_signer_{}.cer", stamp));
    let elev_ps = tmp_dir.join(format!("vmra_trust_install_{}.ps1", stamp));
    let elev_res = tmp_dir.join(format!("vmra_trust_install_{}.ok", stamp));
    let test_rdp = tmp_dir.join(format!("vmra_sign_test_{}.rdp", stamp));

    let gen_script = format!(
        r#"$ErrorActionPreference = 'Stop'
$subject = '{subject}'
$now = Get-Date
function Test-VmraSignerCert($c) {{
    if (-not $c -or $c.Subject -ne $subject -or $c.Issuer -ne $subject) {{ return $false }}
    if (-not $c.HasPrivateKey -or $c.NotAfter -le $now.AddDays(30)) {{ return $false }}
    foreach ($ext in $c.Extensions) {{
        if ($ext.Oid.Value -eq '2.5.29.19') {{
            $bc = if ($ext -is [System.Security.Cryptography.X509Certificates.X509BasicConstraintsExtension]) {{
                $ext
            }} else {{
                New-Object System.Security.Cryptography.X509Certificates.X509BasicConstraintsExtension($ext, $ext.Critical)
            }}
            if ($bc.CertificateAuthority) {{ return $false }}
        }}
    }}
    $eku = @($c.EnhancedKeyUsageList | ForEach-Object {{ $_.ObjectId }})
    if ($eku.Count -ne 1 -or $eku[0] -ne '1.3.6.1.5.5.7.3.3') {{ return $false }}
    try {{
        $rsa = [System.Security.Cryptography.X509Certificates.RSACertificateExtensions]::GetRSAPrivateKey($c)
        if (-not $rsa -or $rsa.KeySize -lt 2048) {{ return $false }}
        if ($rsa -is [System.Security.Cryptography.RSACng]) {{
            if ([int]$rsa.Key.ExportPolicy -ne 0) {{ return $false }}
        }} elseif ($rsa -is [System.Security.Cryptography.RSACryptoServiceProvider]) {{
            if ($rsa.CspKeyContainerInfo.Exportable) {{ return $false }}
        }} else {{
            return $false
        }}
    }} catch {{ return $false }}
    return $true
}}
$cert = Get-ChildItem -Path 'Cert:\CurrentUser\My' | Where-Object {{
    Test-VmraSignerCert $_
}} | Sort-Object NotAfter -Descending | Select-Object -First 1
if (-not $cert) {{
    if (-not (Get-Command New-SelfSignedCertificate -ErrorAction SilentlyContinue)) {{
        throw 'New-SelfSignedCertificate is not available on Windows 7 or stripped PowerShell.'
    }}
    $cert = New-SelfSignedCertificate -Subject $subject -FriendlyName 'VMware RemoteApp Local Signer' -CertStoreLocation 'Cert:\CurrentUser\My' -KeyExportPolicy NonExportable -KeyAlgorithm RSA -KeyLength 3072 -HashAlgorithm SHA256 -KeyUsage DigitalSignature -TextExtension @('2.5.29.19={{text}}CA=false','2.5.29.37={{text}}1.3.6.1.5.5.7.3.3') -NotAfter $now.AddYears(10)
}}
$sha1 = $cert.Thumbprint.ToUpperInvariant()
$sha256Alg = [System.Security.Cryptography.SHA256]::Create()
$sha256 = ([BitConverter]::ToString($sha256Alg.ComputeHash($cert.RawData))).Replace('-', '').ToUpperInvariant()
[System.IO.File]::WriteAllBytes('{cer}', $cert.RawData)
Write-Output ("$sha256|$sha1")
"#,
        subject = SIGN_CERT_SUBJECT,
        cer = ps_single_quote_escape(&cer_path.to_string_lossy()),
    );

    let (ok_gen, out_gen, err_gen) = run_temp_ps1("vmra_ps", &gen_script, Duration::from_secs(30))?;
    if !ok_gen {
        let _ = fs::remove_file(&cer_path);
        return Err(format!(
            "生成本机签名证书失败: {}",
            format_cmd_error(&out_gen, &err_gen)
        ));
    }

    let (sha256, sha1) = parse_cert_thumbprints_output(&out_gen).ok_or_else(|| {
        let _ = fs::remove_file(&cer_path);
        format!(
            "{}: {}",
            tr("无法解析证书指纹输出", "Failed to parse certificate thumbprint output"),
            out_gen.trim()
        )
    })?;

    // 在请求 UAC 写入 LocalMachine\Root 之前，先用当前用户证书试签一份临时 .rdp；
    // 若 rdpsign.exe 签名失败则直接中止，绝不在系统根存储区遗留孤儿证书！
    let sample = "full address:s:127.0.0.1\r\nremoteapplicationmode:i:1\r\nremoteapplicationprogram:s:||Test\r\n";
    if let Err(e) = fs::write(&test_rdp, encode_utf16_le_bom(sample)) {
        let _ = fs::remove_file(&cer_path);
        return Err(format!(
            "{}: {}",
            tr("写入测试 RDP 文件失败", "Failed to write test .rdp file"),
            e
        ));
    }
    let sign_check = sign_rdp_file(&test_rdp, &sha1);
    let _ = fs::remove_file(&test_rdp);
    if let Err(e) = sign_check {
        let _ = fs::remove_file(&cer_path);
        return Err(e);
    }

    let _ = update_hkcu_trusted_thumbprints(&[&sha1, &sha256], true);

    let elev_script = format!(
        r#"$ErrorActionPreference = 'Stop'
$subject = '{subject}'
$cerPath = '{cer}'
$sha256 = '{sha256}'
$sha1 = '{sha1}'
$certObj = New-Object System.Security.Cryptography.X509Certificates.X509Certificate2($cerPath)
$actualSha1 = $certObj.Thumbprint.ToUpperInvariant()
$sha256Alg = [System.Security.Cryptography.SHA256]::Create()
$actualSha256 = ([BitConverter]::ToString($sha256Alg.ComputeHash($certObj.RawData))).Replace('-', '').ToUpperInvariant()
if ($certObj.Subject -ne $subject -or $certObj.Issuer -ne $subject -or $actualSha1 -ne $sha1 -or $actualSha256 -ne $sha256) {{
    throw 'Refused to install certificate with mismatched subject or thumbprint.'
}}
foreach ($ext in $certObj.Extensions) {{
    if ($ext.Oid.Value -eq '2.5.29.19') {{
        $bc = if ($ext -is [System.Security.Cryptography.X509Certificates.X509BasicConstraintsExtension]) {{
            $ext
        }} else {{
            New-Object System.Security.Cryptography.X509Certificates.X509BasicConstraintsExtension($ext, $ext.Critical)
        }}
        if ($bc.CertificateAuthority) {{ throw 'Refused to install CA certificate into Root store.' }}
    }}
}}
$eku = @($certObj.EnhancedKeyUsageList | ForEach-Object {{ $_.ObjectId }})
if ($eku.Count -ne 1 -or $eku[0] -ne '1.3.6.1.5.5.7.3.3') {{
    throw 'Refused to install certificate without strict Code Signing EKU.'
}}
$store = New-Object System.Security.Cryptography.X509Certificates.X509Store('Root', 'LocalMachine')
$store.Open('ReadWrite')
if (-not ($store.Certificates | Where-Object {{ $_.Thumbprint -eq $sha1 }})) {{ $store.Add($certObj) }}
$store.Close()
$rp = 'HKLM:\{subkey}'
if (-not (Test-Path $rp)) {{ New-Item -Path $rp -Force | Out-Null }}
$existing = ''
try {{ $existing = (Get-ItemProperty -Path $rp -Name '{val_name}' -ErrorAction Stop).{val_name} }} catch {{}}
$parts = New-Object System.Collections.ArrayList
if ($existing) {{
    foreach ($p in ($existing -split ',')) {{
        $t = $p.Trim().ToUpperInvariant()
        if ($t -and -not $parts.Contains($t)) {{ [void]$parts.Add($t) }}
    }}
}}
foreach ($add in @($sha1, $sha256)) {{
    if (-not $parts.Contains($add)) {{ [void]$parts.Add($add) }}
}}
Set-ItemProperty -Path $rp -Name '{val_name}' -Value ($parts -join ',') -Type String
[System.IO.File]::WriteAllText('{ok_file}', 'OK', (New-Object System.Text.UTF8Encoding($false)))
"#,
        subject = SIGN_CERT_SUBJECT,
        cer = ps_single_quote_escape(&cer_path.to_string_lossy()),
        sha256 = sha256,
        sha1 = sha1,
        subkey = TS_POLICY_SUBKEY,
        val_name = TRUSTED_THUMBPRINTS_VAL,
        ok_file = ps_single_quote_escape(&elev_res.to_string_lossy()),
    );

    let elev_outcome = run_elevated_ps1(&elev_ps, &elev_res, &elev_script, Duration::from_secs(60));
    let _ = fs::remove_file(&cer_path);
    if let Err(e) = elev_outcome {
        let _ = update_hkcu_trusted_thumbprints(&[&sha1, &sha256], false);
        return Err(e);
    }

    Ok(RdpSignCertInfo { sha256, sha1 })
}

/// 彻底撤销并清理本机生成的自签证书与 TrustedCertThumbprints 信任记录（绝不误删其它证书）
pub fn uninstall_rdp_auto_signing(sha256: &str, sha1: &str) -> Result<(), String> {
    let stamp = &uuid::Uuid::new_v4().to_string()[..8];
    let tmp_dir = std::env::temp_dir();
    let elev_ps = tmp_dir.join(format!("vmra_trust_remove_{}.ps1", stamp));
    let elev_res = tmp_dir.join(format!("vmra_trust_remove_{}.ok", stamp));
    let s1 = if is_valid_sha1_hex(sha1) {
        sha1.trim().to_ascii_uppercase()
    } else {
        String::new()
    };

    let user_clean_script = format!(
        r#"$ErrorActionPreference = 'SilentlyContinue'
$subject = '{subject}'
$s1 = '{s1}'
$found = New-Object System.Collections.ArrayList
$certs = Get-ChildItem -Path 'Cert:\CurrentUser\My' | Where-Object {{ $_.Subject -eq $subject -or ($s1 -and $_.Thumbprint -eq $s1) }}
foreach ($c in $certs) {{
    $t1 = $c.Thumbprint.ToUpperInvariant()
    $sha256Alg = [System.Security.Cryptography.SHA256]::Create()
    $t256 = ([BitConverter]::ToString($sha256Alg.ComputeHash($c.RawData))).Replace('-', '').ToUpperInvariant()
    [void]$found.Add("$t256|$t1")
    Remove-Item -LiteralPath $c.PSPath -Force
}}
foreach ($rc in (Get-ChildItem -Path 'Cert:\CurrentUser\Root' | Where-Object {{ $_.Subject -eq $subject -or ($s1 -and $_.Thumbprint -eq $s1) }})) {{
    Remove-Item -LiteralPath $rc.PSPath -Force
}}
Write-Output ($found -join ';')
"#,
        subject = SIGN_CERT_SUBJECT,
        s1 = s1,
    );
    let (_, out_u, _) = run_temp_ps1("vmra_ps", &user_clean_script, Duration::from_secs(20))?;

    let all_remove = collect_thumbprints_to_remove(sha256, sha1, &out_u);
    let rem_refs: Vec<&str> = all_remove.iter().map(|s| s.as_str()).collect();
    let _ = update_hkcu_trusted_thumbprints(&rem_refs, false);

    let rem_csv = all_remove.join(",");
    let elev_script = format!(
        r#"$ErrorActionPreference = 'Stop'
$subject = '{subject}'
$removeSet = New-Object System.Collections.ArrayList
foreach ($t in ('{rem_csv}' -split ',')) {{
    $u = $t.Trim().ToUpperInvariant()
    if ($u) {{ [void]$removeSet.Add($u) }}
}}
$store = New-Object System.Security.Cryptography.X509Certificates.X509Store('Root', 'LocalMachine')
$store.Open('ReadWrite')
$toDel = @($store.Certificates | Where-Object {{ $_.Subject -eq $subject -or $removeSet.Contains($_.Thumbprint.ToUpperInvariant()) }})
foreach ($c in $toDel) {{ $store.Remove($c) }}
$store.Close()
$rp = 'HKLM:\{subkey}'
if (Test-Path $rp) {{
    $existing = ''
    try {{ $existing = (Get-ItemProperty -Path $rp -Name '{val_name}' -ErrorAction Stop).{val_name} }} catch {{}}
    if ($existing) {{
        $kept = New-Object System.Collections.ArrayList
        foreach ($p in ($existing -split ',')) {{
            $t = $p.Trim().ToUpperInvariant()
            if ($t -and -not $removeSet.Contains($t)) {{ [void]$kept.Add($t) }}
        }}
        if ($kept.Count -eq 0) {{
            Remove-ItemProperty -Path $rp -Name '{val_name}' -ErrorAction SilentlyContinue
        }} else {{
            Set-ItemProperty -Path $rp -Name '{val_name}' -Value ($kept -join ',') -Type String
        }}
    }}
}}
[System.IO.File]::WriteAllText('{ok_file}', 'OK', (New-Object System.Text.UTF8Encoding($false)))
"#,
        subject = SIGN_CERT_SUBJECT,
        rem_csv = rem_csv,
        subkey = TS_POLICY_SUBKEY,
        val_name = TRUSTED_THUMBPRINTS_VAL,
        ok_file = ps_single_quote_escape(&elev_res.to_string_lossy()),
    );

    run_elevated_ps1(&elev_ps, &elev_res, &elev_script, Duration::from_secs(60))
}

fn update_hkcu_trusted_thumbprints(thumbprints: &[&str], add: bool) -> Result<(), String> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if add {
        let (key, _) = hkcu
            .create_subkey(TS_POLICY_SUBKEY)
            .map_err(|e| format!("打开 HKCU 策略键失败: {}", e))?;
        let existing: String = key.get_value(TRUSTED_THUMBPRINTS_VAL).unwrap_or_default();
        let updated = merge_thumbprints_csv(&existing, thumbprints);
        key.set_value(TRUSTED_THUMBPRINTS_VAL, &updated)
            .map_err(|e| format!("写入 HKCU TrustedCertThumbprints 失败: {}", e))?;
    } else if let Ok(key) = hkcu.open_subkey_with_flags(TS_POLICY_SUBKEY, KEY_READ | KEY_WRITE) {
        if let Ok(existing) = key.get_value::<String, _>(TRUSTED_THUMBPRINTS_VAL) {
            let updated = remove_thumbprints_csv(&existing, thumbprints);
            if updated.is_empty() {
                let _ = key.delete_value(TRUSTED_THUMBPRINTS_VAL);
            } else {
                let _ = key.set_value(TRUSTED_THUMBPRINTS_VAL, &updated);
            }
        }
    }
    Ok(())
}

fn build_elevated_ps1_wrapper(elev_ps: &Path) -> String {
    let ps_exe = system32_tool_path(r"WindowsPowerShell\v1.0\powershell.exe");
    // PowerShell 5.1 的 Start-Process -ArgumentList 数组不会自动为含空格参数加双引号，必须显式包裹 \"...\"
    format!(
        "$ErrorActionPreference = 'Stop'\n\
         $p = Start-Process -FilePath '{ps_exe}' -Verb RunAs -WindowStyle Hidden -Wait -PassThru -ArgumentList @('-NoProfile','-ExecutionPolicy','Bypass','-File','\"{script}\"')\n\
         exit $p.ExitCode\n",
        ps_exe = ps_single_quote_escape(&ps_exe.to_string_lossy()),
        script = ps_single_quote_escape(&elev_ps.to_string_lossy()),
    )
}

fn run_elevated_ps1(
    elev_ps: &Path,
    ok_marker: &Path,
    script: &str,
    timeout: Duration,
) -> Result<(), String> {
    write_utf8_bom_file(elev_ps, script).map_err(|e| e.replace("临时脚本", "提权脚本"))?;
    let _ = fs::remove_file(ok_marker);

    let wrapper = build_elevated_ps1_wrapper(elev_ps);
    let run_res = run_temp_ps1("vmra_ps", &wrapper, timeout);
    let marker_ok = ok_marker.exists();
    let _ = fs::remove_file(elev_ps);
    let _ = fs::remove_file(ok_marker);

    let (ok, stdout, stderr) = run_res?;
    if !ok || !marker_ok {
        let detail = format_cmd_error(&stdout, &stderr);
        if is_uac_cancelled_message(&detail) {
            return Err("你已取消管理员授权，未修改系统证书或信任配置".into());
        }
        return Err(format!("管理员权限操作未完成: {}", detail));
    }
    Ok(())
}

/// `.rdp` 启动结果：即使自动签名失败也不阻断拉起 `mstsc.exe`，但透传告警供主界面提示用户重新信任
#[derive(Debug, Clone)]
pub struct LaunchRdpOutcome {
    pub sign_warning: Option<String>,
}

fn launch_rdp_target(
    store: &AppStore,
    vm: &VmRecord,
    preset: &RdpPreset,
    ip: &str,
    alias: &str,
    rdp_text: &str,
    write_err_label: &str,
    spawn_err_label: &str,
) -> Result<LaunchRdpOutcome, String> {
    inject_rdp_credential(ip, vm, preset)?;
    let path = crate::store::rdp_path(&vm.id, alias);
    fs::write(&path, encode_utf16_le_bom(rdp_text))
        .map_err(|e| format!("{}: {}", write_err_label, e))?;

    let mut sign_warning = None;
    if store.rdp_sign_enabled && !store.rdp_sign_sha1.trim().is_empty() {
        if let Err(e) = sign_rdp_file(&path, &store.rdp_sign_sha1) {
            sign_warning = Some(if crate::i18n::is_en() {
                format!(
                    "Auto-signing .rdp failed ({}). Open Settings → Re-trust Certificate to restore warning-free launches.",
                    e
                )
            } else {
                format!(
                    "自动签名 .rdp 失败（{}），本次将显示系统安全提示；请前往「设置 → 重新信任」修复签名证书",
                    e
                )
            });
        }
    }

    let mstsc = system32_tool_path("mstsc.exe");
    Command::new(&mstsc).arg(&path).spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            tr(
                "未找到系统远程桌面客户端 mstsc.exe（常见于过度精简的 Windows 系统）",
                "Windows Remote Desktop client (mstsc.exe) was not found on this system",
            )
            .to_string()
        } else {
            format!("{}: {}", spawn_err_label, e)
        }
    })?;
    Ok(LaunchRdpOutcome { sign_warning })
}

/// 生成 UTF-16 LE BOM 的 .rdp（如已开启自动签名则调用 rdpsign 签名）并拉起 mstsc.exe
pub fn launch_app(
    store: &AppStore,
    vm: &VmRecord,
    ip: &str,
    app: &PublishedApp,
) -> Result<LaunchRdpOutcome, String> {
    if !crate::model::is_safe_alias(&app.alias) {
        return Err(format!(
            "{}: {}",
            tr("应用别名含非法字符，已阻止启动", "Blocked launch due to unsafe app alias"),
            sanitize_rdp_single_line(&app.alias)
        ));
    }
    let preset = resolve_preset(store, vm);
    let rdp = build_rdp_text(ip, vm, app, &preset);
    launch_rdp_target(
        store,
        vm,
        &preset,
        ip,
        &app.alias,
        &rdp,
        tr("写入 RDP 文件失败", "Failed to write .rdp file"),
        tr("拉起 mstsc.exe 失败", "Failed to launch mstsc.exe"),
    )
}

/// 一键打开目标虚拟机的完整远程桌面（完整继承当前体验预设，支持自动签名）
pub fn launch_full_desktop(
    store: &AppStore,
    vm: &VmRecord,
    ip: &str,
) -> Result<LaunchRdpOutcome, String> {
    let preset = resolve_preset(store, vm);
    let rdp = build_full_desktop_rdp_text(ip, vm, &preset);
    launch_rdp_target(
        store,
        vm,
        &preset,
        ip,
        "_full_desktop",
        &rdp,
        tr("写入桌面 RDP 文件失败", "Failed to write desktop .rdp file"),
        tr("启动 mstsc.exe 失败", "Failed to start mstsc.exe"),
    )
}

fn sanitize_filename(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            _ => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_end_matches('.');
    if trimmed.is_empty() {
        "RemoteApp".into()
    } else {
        trimmed.to_string()
    }
}

fn build_shortcuts_ps_script(
    desktop: &Path,
    exe_str: &str,
    vm: &VmRecord,
    apps_with_icons: &[(&PublishedApp, Option<PathBuf>)],
) -> (String, Vec<PathBuf>) {
    let mut script = String::from(
        "$ErrorActionPreference = 'Stop'\n$ws = New-Object -ComObject WScript.Shell\n",
    );
    let mut created = Vec::with_capacity(apps_with_icons.len());
    let esc_exe = ps_single_quote_escape(exe_str);
    let safe_vm_name = sanitize_filename(&vm.name);
    let esc_vm_name = ps_single_quote_escape(&vm.name);

    for (app, ico) in apps_with_icons {
        let lnk = desktop.join(format!("{} [{}].lnk", sanitize_filename(&app.name), safe_vm_name));
        let args = format!("--launch \"{}\" \"{}\"", vm.id, app.alias);
        let _ = write!(
            script,
            "$s = $ws.CreateShortcut('{lnk}')\n\
             $s.TargetPath = '{exe}'\n\
             $s.Arguments = '{args}'\n\
             $s.Description = 'VMware RemoteApp: {app_name} ({vm_name})'\n",
            lnk = ps_single_quote_escape(&lnk.to_string_lossy()),
            exe = esc_exe,
            args = ps_single_quote_escape(&args),
            app_name = ps_single_quote_escape(&app.name),
            vm_name = esc_vm_name,
        );
        if let Some(ico_p) = ico {
            let _ = writeln!(
                script,
                "$s.IconLocation = '{},0'",
                ps_single_quote_escape(&ico_p.to_string_lossy())
            );
        }
        script.push_str("$s.Save()\n");
        created.push(lnk);
    }
    (script, created)
}

/// 统一创建单个或批量桌面快捷方式：
/// - 指向主程序 `--launch <vm_id> <alias>`，支持自动唤醒、动态 DHCP IP 与实时最新预设
/// - 通过 SHGetKnownFolderPath 精准定位桌面（完整兼容 OneDrive 桌面）
/// - 通过临时 UTF-8 BOM `.ps1` 执行，无 32KB 命令行长度上限与转义风险
pub fn create_desktop_shortcuts(
    vm: &VmRecord,
    apps: &[PublishedApp],
) -> Result<Vec<PathBuf>, String> {
    if apps.is_empty() {
        return Ok(Vec::new());
    }
    let desktop = win_api::get_desktop_dir()?;
    let exe_path = crate::store::effective_stable_exe_path()?;
    let exe_str = exe_path.to_string_lossy().to_string();

    let pairs: Vec<(&PublishedApp, Option<PathBuf>)> = apps
        .iter()
        .map(|app| {
            let ico = crate::store::ensure_icon_ico(&vm.id, &app.alias, &app.icon_png_b64);
            (app, ico)
        })
        .collect();
    let (script, created) = build_shortcuts_ps_script(&desktop, &exe_str, vm, &pairs);

    let (ok, stdout, stderr) = run_temp_ps1("vmra_lnk", &script, Duration::from_secs(30))?;
    if !ok {
        return Err(format!(
            "生成桌面快捷方式失败: {}",
            format_cmd_error(&stdout, &stderr)
        ));
    }
    Ok(created)
}

fn build_migrate_shortcuts_ps_script(desktop: &Path, stable_exe: &Path) -> String {
    let esc_desktop = ps_single_quote_escape(&desktop.to_string_lossy());
    let esc_exe = ps_single_quote_escape(&stable_exe.to_string_lossy());
    let esc_dir = ps_single_quote_escape(
        &stable_exe
            .parent()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default(),
    );
    format!(
        r#"$ErrorActionPreference = 'SilentlyContinue'
$ws = New-Object -ComObject WScript.Shell
$target = '{exe}'
$workDir = '{dir}'
$updated = 0
Get-ChildItem -LiteralPath '{desktop}' -Filter '*.lnk' -File | ForEach-Object {{
    $s = $ws.CreateShortcut($_.FullName)
    $args = "$($s.Arguments)".Trim()
    $desc = "$($s.Description)"
    $oldTarget = "$($s.TargetPath)".Trim()
    $isVmra = ($args -match '^--(launch|desktop)\s+') -and ($desc -like 'VMware RemoteApp:*' -or ([System.IO.Path]::GetFileName($oldTarget) -ieq 'vmware-remoteapp.exe'))
    if ($isVmra -and -not ($oldTarget -ieq $target)) {{
        $s.TargetPath = $target
        if ($workDir) {{ $s.WorkingDirectory = $workDir }}
        $s.Save()
        $updated++
    }}
}}
Write-Output $updated
"#,
        desktop = esc_desktop,
        exe = esc_exe,
        dir = esc_dir,
    )
}

/// 在二进制 `.lnk` 字节流中检测 ASCII 或 UTF-16LE（完整支持中文等非 ASCII 用户名路径）子串，纯 Rust 零进程预检
fn bytes_contain_ascii_or_utf16le_ci(haystack: &[u8], needle: &str) -> bool {
    if haystack.is_empty() || needle.is_empty() {
        return false;
    }
    if needle.is_ascii() {
        let needle_low: Vec<u8> = needle.bytes().map(|b| b.to_ascii_lowercase()).collect();
        if haystack.len() >= needle_low.len()
            && haystack.windows(needle_low.len()).any(|w| {
                w.iter()
                    .zip(needle_low.iter())
                    .all(|(a, b)| a.to_ascii_lowercase() == *b)
            })
        {
            return true;
        }
    }
    let fold_u16 = |u: u16| -> u16 {
        if u <= 0x7F {
            (u as u8).to_ascii_lowercase() as u16
        } else {
            u
        }
    };
    let needle_u16: Vec<u16> = needle.encode_utf16().map(fold_u16).collect();
    let utf16_bytes_len = needle_u16.len() * 2;
    haystack.len() >= utf16_bytes_len
        && haystack.windows(utf16_bytes_len).any(|w| {
            needle_u16.iter().enumerate().all(|(i, &expected)| {
                let actual = u16::from_le_bytes([w[i * 2], w[i * 2 + 1]]);
                fold_u16(actual) == expected
            })
        })
}

/// 纯 Rust 预检桌面是否确实存在指向旧路径的本程序 `.lnk` 快捷方式：
/// 绝大多数用户无需迁移时 0 进程开销直接返回 false，绝不拉起隐身 PowerShell（同时降低杀软启发式误报）。
fn desktop_has_candidate_legacy_shortcut(desktop: &Path, stable_exe: &Path) -> bool {
    let stable_str = stable_exe.to_string_lossy();
    let Ok(entries) = fs::read_dir(desktop) else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if !name.to_string_lossy().to_ascii_lowercase().ends_with(".lnk") {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        if !meta.is_file() || meta.len() == 0 || meta.len() > 256 * 1024 {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        let is_ours = bytes_contain_ascii_or_utf16le_ci(&bytes, "VMware RemoteApp:")
            || bytes_contain_ascii_or_utf16le_ci(&bytes, "vmware-remoteapp.exe")
            || bytes_contain_ascii_or_utf16le_ci(&bytes, "--launch")
            || bytes_contain_ascii_or_utf16le_ci(&bytes, "--desktop");
        if !is_ours {
            continue;
        }
        if !bytes_contain_ascii_or_utf16le_ci(&bytes, &stable_str) {
            return true;
        }
    }
    false
}

/// 静默将桌面上由本程序早期创建的旧位置 `.lnk` 快捷方式原地迁移指向固定副本 `bin\vmware-remoteapp.exe`
/// - 仅在纯 Rust 预检确认存在指向旧路径的本程序快捷方式时才调用 PowerShell 更新，日常 0 进程开销；
/// - 仅更新目标路径发生变化的本程序快捷方式，绝不触碰用户其他桌面图标。
pub fn migrate_desktop_shortcuts_to_stable_exe() -> Result<usize, String> {
    let stable_exe = crate::store::stable_launcher_exe_path();
    if !stable_exe.is_file() {
        return Ok(0);
    }
    let desktop = win_api::get_desktop_dir()?;
    if !desktop_has_candidate_legacy_shortcut(&desktop, &stable_exe) {
        return Ok(0);
    }

    let script = build_migrate_shortcuts_ps_script(&desktop, &stable_exe);
    let (ok, stdout, stderr) = run_temp_ps1("vmra_lnk_mig", &script, Duration::from_secs(20))?;
    if !ok {
        return Err(format_cmd_error(&stdout, &stderr));
    }
    let count = stdout
        .lines()
        .rev()
        .find_map(|l| l.trim().parse::<usize>().ok())
        .unwrap_or(0);
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{builtin_presets, builtin_presets_ref, PublishedApp, VmRecord};

    #[test]
    fn test_rdp_generation_and_utf16_bom() {
        let mut vm = VmRecord::from_vmx(
            "Win11-办公".into(),
            r"D:\VMs\Win11\Win11.vmx".into(),
            "Win11".into(),
        );
        vm.rdp_port = 3390;
        let app = PublishedApp {
            alias: "VS_Code".into(),
            name: "微信 / VS Code".into(),
            path: r"C:\VSCode\Code.exe".into(),
            icon_png_b64: None,
            pinned: false,
            last_launched_ts: 0,
            cmdline: "--new-window".into(),
        };
        let preset = &builtin_presets()[0];
        let txt = build_rdp_text("192.168.50.10", &vm, &app, preset);
        assert!(txt.contains("full address:s:192.168.50.10:3390"));
        assert!(txt.contains("server port:i:3390"));
        assert!(txt.contains("remoteapplicationprogram:s:||VS_Code"));
        assert!(txt.contains("remoteapplicationname:s:微信 / VS Code"));
        assert!(txt.contains("use multimon:i:1"));
        assert!(!txt.contains("span monitors"), "不得包含冲突的 span monitors");
        assert!(txt.contains("session bpp:i:32"));
        assert!(txt.contains("allow desktop composition:i:1"));
        assert!(txt.contains("disableremoteappcapscheck:i:1"));
        assert!(txt.contains("remoteapplicationcmdline:s:--new-window"));
        assert!(txt.ends_with("\r\n"));

        let bytes = encode_utf16_le_bom(&txt);
        assert_eq!(&bytes[0..2], &[0xFF, 0xFE]);
        assert_eq!(win_api::decode_windows_bytes(&bytes), txt);
    }

    #[test]
    fn test_full_desktop_uses_preset_settings() {
        let vm = VmRecord::from_vmx("Win10".into(), r"D:\Win10.vmx".into(), "Win10".into());
        let full_io = &builtin_presets()[2];
        let txt = build_full_desktop_rdp_text("10.0.0.8", &vm, full_io);
        assert!(txt.contains("screen mode id:i:2"));
        assert!(txt.contains("use multimon:i:1"));
        assert!(txt.contains("redirectprinters:i:1"));
        assert!(txt.contains("audiocapturemode:i:1"));
        assert!(txt.contains("drivestoredirect:s:*"));

        let win7 = &builtin_presets()[3];
        let txt2 = build_full_desktop_rdp_text("10.0.0.8", &vm, win7);
        assert!(txt2.contains("screen mode id:i:1"));
        assert!(txt2.contains("session bpp:i:16"));
        assert!(txt2.contains("allow desktop composition:i:0"));
        assert!(!txt2.contains("drivestoredirect"));

        let mut custom = builtin_presets().remove(0);
        assert!(
            !build_full_desktop_rdp_text("10.0.0.8", &vm, &custom).contains("drivestoredirect"),
            "均衡日常默认不得映射宿主机本地磁盘"
        );
        custom.drive_mode = DriveRedirectMode::Selected;
        custom.drive_letters = "e, d:".into();
        custom.audio_mode = AudioOutputMode::Remote;
        custom.keyboard_hook = KeyboardHookMode::Remote;
        custom.smartcards = true;
        custom.usb_pnp = true;
        custom.camera = true;
        custom.auth_level = AuthLevelMode::Warn;
        custom.custom_rdp_lines = "selectedmonitors:s:0,1\nfull address:s:hijack.bad\n".into();

        let txt3 = build_full_desktop_rdp_text("10.0.0.8", &vm, &custom);
        assert!(txt3.contains("drivestoredirect:s:D:;E:;"));
        assert!(txt3.contains("audiomode:i:1"));
        assert!(txt3.contains("keyboardhook:i:1"));
        assert!(txt3.contains("redirectsmartcards:i:1"));
        assert!(txt3.contains("devicestoredirect:s:*"));
        assert!(txt3.contains("camerastoredirect:s:*"));
        assert!(txt3.contains("authentication level:i:2"));
        assert!(txt3.contains("selectedmonitors:s:0,1"));
        assert!(!txt3.contains("hijack.bad"));
    }

    #[test]
    fn test_thumbprints_csv_merge_and_remove() {
        let merged = merge_thumbprints_csv(
            "aaaa1111, BBBB2222 ",
            &["bbbb2222", "cccc3333", "dddd4444"],
        );
        assert_eq!(merged, "AAAA1111,BBBB2222,CCCC3333,DDDD4444");

        let after_rm = remove_thumbprints_csv(&merged, &["cccc3333", "dddd4444"]);
        assert_eq!(after_rm, "AAAA1111,BBBB2222");

        let empty = remove_thumbprints_csv("AAAA1111,BBBB2222", &["aaaa1111", "bbbb2222"]);
        assert_eq!(empty, "");
    }

    #[test]
    fn test_resolve_preset_and_preview_rdp() {
        let mut store = AppStore::default();
        let mut vm = VmRecord::from_vmx("Win10".into(), r"D:\w10.vmx".into(), "Win10".into());
        vm.preset_id = "hidpi".into();
        assert_eq!(resolve_preset(&store, &vm).id, "hidpi");

        vm.preset_id = "missing_id".into();
        assert_eq!(resolve_preset(&store, &vm).id, "balanced");

        store.presets.clear();
        assert_eq!(resolve_preset(&store, &vm).id, "balanced");

        let mut p = builtin_presets_ref()[0].clone();
        p.desktop_width = 100; // 应被 clamp 到 800
        p.desktop_height = 9999; // 应被 clamp 到 4320
        let preview = build_preset_preview_rdp(&p);
        assert!(preview.starts_with("disableremoteappcapscheck:i:1\n"));
        assert!(preview.contains("desktopwidth:i:800\n"));
        assert!(preview.contains("desktopheight:i:4320\n"));
        assert!(!preview.ends_with('\n'));
    }

    #[test]
    fn test_sanitize_filename_and_cred_rules() {
        assert_eq!(sanitize_filename(r#"App:1/2*3?."#), "App_1_2_3_");
        assert_eq!(sanitize_filename("   ...  "), "RemoteApp");

        assert_eq!(rdp_cred_targets("10.0.0.1", 3389), vec!["TERMSRV/10.0.0.1"]);
        assert_eq!(
            rdp_cred_targets(" 10.0.0.1 ", 3390),
            vec!["TERMSRV/10.0.0.1", "TERMSRV/10.0.0.1:3390"]
        );
        assert!(rdp_cred_targets("  ", 3389).is_empty());

        let mut vm = VmRecord::from_vmx("W".into(), r"D:\w.vmx".into(), "Win10".into());
        let mut preset = builtin_presets_ref()[0].clone();
        assert!(!should_inject_rdp_credential("10.0.0.1", &vm, &preset)); // 空用户名与空密码跳过
        vm.password = "pw".into();
        assert!(!should_inject_rdp_credential("10.0.0.1", &vm, &preset)); // 仅密码无用户名也跳过
        vm.username = "Admin".into();
        assert!(should_inject_rdp_credential("10.0.0.1", &vm, &preset));
        preset.prompt_cred = true;
        assert!(!should_inject_rdp_credential("10.0.0.1", &vm, &preset));
    }

    #[test]
    fn test_cert_parsing_validation_uac_and_shortcut_script() {
        assert!(is_valid_sha1_hex(&"A1b2".repeat(10)));
        assert!(!is_valid_sha1_hex("short"));
        assert!(!is_valid_sha1_hex(&"G".repeat(40)));
        assert!(sign_rdp_file(Path::new("dummy.rdp"), "bad").is_err());

        let s256 = "A".repeat(64);
        let s1 = "B".repeat(40);
        let s256_other = "c".repeat(64);
        let s1_other = "d".repeat(40);
        let stdout = format!("noise line\n{}|{}\n", s256, s1);
        assert_eq!(parse_cert_thumbprints_output(&stdout), Some((s256.clone(), s1.clone())));
        assert_eq!(parse_cert_thumbprints_output("bad|output"), None);
        assert_eq!(
            parse_cert_thumbprints_output(&format!("{}|{}", "Z".repeat(64), s1)),
            None,
            "非十六进制指纹必须被拒绝"
        );

        let rem = collect_thumbprints_to_remove(
            &s256,
            "'; Start-Process calc #",
            &format!("{0}|{1};{2}|{3};evil'inj|bad", s256, s1, s256_other, s1_other),
        );
        assert_eq!(rem.len(), 4);
        assert!(rem.contains(&s256_other.to_ascii_uppercase()));
        assert!(rem.contains(&s1_other.to_ascii_uppercase()));
        assert!(rem.iter().all(|t| is_valid_cert_thumbprint_hex(t)));
        assert!(is_uac_cancelled_message("操作已取消"));
        assert!(is_uac_cancelled_message("The operation was Canceled by the user"));
        assert!(!is_uac_cancelled_message("Access denied"));

        let vm = VmRecord::from_vmx("Dev's VM".into(), r"D:\vm.vmx".into(), "Win11".into());
        let app = PublishedApp {
            alias: "Code".into(),
            name: "VS/Code's".into(),
            path: r"C:\Code.exe".into(),
            icon_png_b64: None,
            pinned: false,
            last_launched_ts: 0,
            cmdline: String::new(),
        };
        let (script, paths) = build_shortcuts_ps_script(
            Path::new(r"C:\Users\u\Desktop"),
            r"C:\Tools\vmra.exe",
            &vm,
            &[(&app, Some(PathBuf::from(r"C:\Icons\code.ico")))],
        );
        assert_eq!(paths.len(), 1);
        assert!(paths[0].to_string_lossy().contains("VS_Code's [Dev's VM].lnk"));
        assert!(script.contains("Dev''s VM"));
        assert!(script.contains("IconLocation = 'C:\\Icons\\code.ico,0'"));

        let mig_script = build_migrate_shortcuts_ps_script(
            Path::new(r"C:\Users\Demo\Desktop"),
            Path::new(r"C:\Users\Demo\AppData\Roaming\VMware-RemoteApp-Studio\bin\vmware-remoteapp.exe"),
        );
        assert!(mig_script.contains("VMware RemoteApp:*"));
        assert!(mig_script.contains(r"bin\vmware-remoteapp.exe"));
        assert!(mig_script.contains("^--(launch|desktop)"));

        // 含空格用户名路径的提权脚本参数必须显式带双引号（防止 PS 5.1 Start-Process 拆参失败）
        let elev_wrap =
            build_elevated_ps1_wrapper(Path::new(r"C:\Users\John Doe\AppData\Local\Temp\test.ps1"));
        assert!(elev_wrap.contains(r#"'-File','"C:\Users\John Doe\AppData\Local\Temp\test.ps1"'"#));

        // .rdp 单行字段清洗（拒绝 alias / name 注入换行开启磁盘映射）
        assert_eq!(sanitize_rdp_single_line("App\r\nmalicious:s:1"), "Appmalicious:s:1");
        let evil_app = PublishedApp {
            alias: "Evil\r\ndrivestoredirect:s:*".into(),
            name: "Evil".into(),
            path: r"C:\evil.exe".into(),
            icon_png_b64: None,
            pinned: false,
            last_launched_ts: 0,
            cmdline: String::new(),
        };
        let rdp_txt = build_rdp_text("10.0.0.8", &vm, &evil_app, &builtin_presets_ref()[0]);
        assert!(
            !rdp_txt.lines().any(|l| l.starts_with("drivestoredirect:")),
            "恶意 alias 中的 CRLF 绝不可注入独立 RDP 配置行"
        );
        assert!(
            launch_app(&AppStore::default(), &vm, "10.0.0.8", &evil_app).is_err(),
            "launch_app 必须拒绝包含非法字符的 alias"
        );

        // 纯 Rust 桌面旧快捷方式预检：普通用户快捷方式与含中文用户名的已迁移快捷方式均不触发 PowerShell
        let tmp_desk =
            std::env::temp_dir().join(format!("vmra_lnk_precheck_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&tmp_desk).unwrap();
        let stable_exe = Path::new(
            r"C:\Users\张三\AppData\Roaming\VMware-RemoteApp-Studio\bin\vmware-remoteapp.exe",
        );
        fs::write(tmp_desk.join("Chrome.lnk"), b"C:\\Program Files\\Chrome\\chrome.exe").unwrap();
        assert!(!desktop_has_candidate_legacy_shortcut(&tmp_desk, stable_exe));

        let utf16_stable: Vec<u8> = format!(
            "VMware RemoteApp: --launch vm1 QQ {}",
            stable_exe.display()
        )
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect();
        fs::write(tmp_desk.join("QQ [Win10].lnk"), &utf16_stable).unwrap();
        assert!(
            !desktop_has_candidate_legacy_shortcut(&tmp_desk, stable_exe),
            "含中文用户名的已迁移快捷方式不应误触发 PowerShell"
        );

        let utf16_legacy: Vec<u8> =
            "VMware RemoteApp: --launch vm1 WX D:\\Downloads\\vmware-remoteapp.exe"
                .encode_utf16()
                .flat_map(|u| u.to_le_bytes())
                .collect();
        fs::write(tmp_desk.join("WX [Win10].lnk"), &utf16_legacy).unwrap();
        assert!(
            desktop_has_candidate_legacy_shortcut(&tmp_desk, stable_exe),
            "指向旧路径的本程序快捷方式必须触发一次性迁移"
        );
        let _ = fs::remove_dir_all(&tmp_desk);
    }
}
