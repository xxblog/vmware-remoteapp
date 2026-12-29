//! 零外部依赖自动更新引擎（纯 Windows 原生 `winhttp.dll` + `bcrypt.dll`）：
//! - 通过 GitHub Releases API 检查最新版本（遇 403/429 限流时自动回退 302 Location 兜底）；
//! - 严格强制 HTTPS 与 GitHub 官方域名白名单（每一跳重定向均独立校验，防御劫持与 SSRF）；
//! - 用户点击“立即更新”后流式下载至临时文件，并使用 CNG SHA-256 严格比对 `SHA256SUMS.txt`；
//! - 支持随时取消、进度回报与 24 小时自动检查节流。

use crate::i18n::{self, tr};
use crate::store::parse_semver;
use crate::win_api::to_wide_null;
use serde::Deserialize;
use std::ffi::{c_void, OsStr};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const GITHUB_REPO_OWNER: &str = "xxblog";
pub const GITHUB_REPO_NAME: &str = "vmware-remoteapp";
pub const GITHUB_RELEASES_URL: &str = "https://github.com/xxblog/vmware-remoteapp/releases";
const GITHUB_API_LATEST_URL: &str =
    "https://api.github.com/repos/xxblog/vmware-remoteapp/releases/latest";
const GITHUB_WEB_LATEST_URL: &str =
    "https://github.com/xxblog/vmware-remoteapp/releases/latest";
const ASSET_EXE_NAME: &str = "vmware-remoteapp.exe";
const ASSET_SHA256_NAME: &str = "SHA256SUMS.txt";

/// 启动自动检查更新节流间隔（24 小时）
pub const AUTO_CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60;

const MAX_REDIRECTS: usize = 6;
const MAX_TEXT_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const MAX_EXE_DOWNLOAD_BYTES: u64 = 64 * 1024 * 1024;
const DOWNLOAD_CHUNK_BYTES: usize = 64 * 1024;

// WinHTTP 标准常量（winhttp.h）
const WINHTTP_ACCESS_TYPE_DEFAULT_PROXY: u32 = 0;
const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;
const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
const WINHTTP_OPTION_SECURE_PROTOCOLS: u32 = 84;
const WINHTTP_OPTION_REDIRECT_POLICY: u32 = 88;
const WINHTTP_OPTION_REDIRECT_POLICY_NEVER: u32 = 0;
const WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2: u32 = 0x0000_0800;
const WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3: u32 = 0x0000_2000;
const WINHTTP_ADDREQ_FLAG_ADD: u32 = 0x2000_0000;
const WINHTTP_ADDREQ_FLAG_REPLACE: u32 = 0x8000_0000;
const WINHTTP_QUERY_CONTENT_LENGTH: u32 = 5;
const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
const WINHTTP_QUERY_LOCATION: u32 = 33;
const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;

#[link(name = "winhttp")]
extern "system" {
    fn WinHttpOpen(
        psz_agent_w: *const u16,
        dw_access_type: u32,
        psz_proxy_w: *const u16,
        psz_proxy_bypass_w: *const u16,
        dw_flags: u32,
    ) -> *mut c_void;
    fn WinHttpSetTimeouts(
        h_internet: *mut c_void,
        n_resolve_timeout: i32,
        n_connect_timeout: i32,
        n_send_timeout: i32,
        n_receive_timeout: i32,
    ) -> i32;
    fn WinHttpSetOption(
        h_internet: *mut c_void,
        dw_option: u32,
        lp_buffer: *const c_void,
        dw_buffer_length: u32,
    ) -> i32;
    fn WinHttpConnect(
        h_session: *mut c_void,
        pswz_server_name: *const u16,
        n_server_port: u16,
        dw_reserved: u32,
    ) -> *mut c_void;
    fn WinHttpOpenRequest(
        h_connect: *mut c_void,
        pwsz_verb: *const u16,
        pwsz_object_name: *const u16,
        pwsz_version: *const u16,
        pwsz_referrer: *const u16,
        ppwsz_accept_types: *const *const u16,
        dw_flags: u32,
    ) -> *mut c_void;
    fn WinHttpAddRequestHeaders(
        h_request: *mut c_void,
        lpsz_headers: *const u16,
        dw_headers_length: u32,
        dw_modifiers: u32,
    ) -> i32;
    fn WinHttpSendRequest(
        h_request: *mut c_void,
        lpsz_headers: *const u16,
        dw_headers_length: u32,
        lp_optional: *const c_void,
        dw_optional_length: u32,
        dw_total_length: u32,
        dw_context: usize,
    ) -> i32;
    fn WinHttpReceiveResponse(h_request: *mut c_void, lp_reserved: *mut c_void) -> i32;
    fn WinHttpQueryHeaders(
        h_request: *mut c_void,
        dw_info_level: u32,
        pwsz_name: *const u16,
        lp_buffer: *mut c_void,
        lpdw_buffer_length: *mut u32,
        lpdw_index: *mut u32,
    ) -> i32;
    fn WinHttpReadData(
        h_request: *mut c_void,
        lp_buffer: *mut c_void,
        dw_number_of_bytes_to_read: u32,
        lpdw_number_of_bytes_read: *mut u32,
    ) -> i32;
    fn WinHttpCloseHandle(h_internet: *mut c_void) -> i32;
}

#[link(name = "bcrypt")]
extern "system" {
    fn BCryptOpenAlgorithmProvider(
        ph_algorithm: *mut *mut c_void,
        psz_alg_id: *const u16,
        psz_implementation: *const u16,
        dw_flags: u32,
    ) -> i32;
    fn BCryptCloseAlgorithmProvider(h_algorithm: *mut c_void, dw_flags: u32) -> i32;
    fn BCryptGetProperty(
        h_object: *mut c_void,
        psz_property: *const u16,
        pb_output: *mut u8,
        cb_output: u32,
        pcb_result: *mut u32,
        dw_flags: u32,
    ) -> i32;
    fn BCryptCreateHash(
        h_algorithm: *mut c_void,
        ph_hash: *mut *mut c_void,
        pb_hash_object: *mut u8,
        cb_hash_object: u32,
        pb_secret: *const u8,
        cb_secret: u32,
        dw_flags: u32,
    ) -> i32;
    fn BCryptHashData(
        h_hash: *mut c_void,
        pb_input: *const u8,
        cb_input: u32,
        dw_flags: u32,
    ) -> i32;
    fn BCryptFinishHash(
        h_hash: *mut c_void,
        pb_output: *mut u8,
        cb_output: u32,
        dw_flags: u32,
    ) -> i32;
    fn BCryptDestroyHash(h_hash: *mut c_void) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetLastError() -> u32;
}

/// 发现的可用新版本详情
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseUpdateInfo {
    /// 规范化版本号（不带 `v` 前缀，如 `"1.0.4"`）
    pub version: String,
    /// 原始 GitHub tag（如 `"v1.0.4"`）
    pub tag_name: String,
    /// GitHub Release 网页地址
    pub html_url: String,
    /// Release 更新日志正文（已清理首尾空白与 CRLF）
    pub release_notes: String,
    /// `vmware-remoteapp.exe` 官方 HTTPS 下载地址
    pub exe_url: String,
    /// 预期安装包大小（字节，0 表示未知）
    pub exe_size: u64,
    /// `SHA256SUMS.txt` 官方 HTTPS 下载地址
    pub sha256_url: String,
}

/// 更新检查结果
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheckOutcome {
    UpToDate,
    UpdateAvailable(ReleaseUpdateInfo),
}

/// UI 侧更新状态机
#[derive(Debug, Clone, Default)]
pub enum UpdateUiState {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(ReleaseUpdateInfo),
    Downloading {
        info: ReleaseUpdateInfo,
        downloaded: u64,
        total: u64,
    },
    Verifying {
        info: ReleaseUpdateInfo,
    },
    Error(String),
}

#[derive(Debug, Deserialize)]
struct GhReleaseResponse {
    #[serde(default)]
    tag_name: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GhReleaseAsset>,
}

#[derive(Debug, Deserialize)]
struct GhReleaseAsset {
    #[serde(default)]
    name: String,
    #[serde(default)]
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedHttpsUrl {
    host: String,
    port: u16,
    path_and_query: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UrlScope {
    ApiOrWeb,
    DownloadAsset,
}

/// RAII WinHTTP 句柄守卫，确保任意错误或提前返回路径零句柄泄漏
struct WinHttpHandle(*mut c_void);

impl WinHttpHandle {
    fn new(raw: *mut c_void) -> Option<Self> {
        (!raw.is_null()).then_some(Self(raw))
    }

    fn raw(&self) -> *mut c_void {
        self.0
    }
}

impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
            self.0 = ptr::null_mut();
        }
    }
}

struct BcryptAlgGuard(*mut c_void);

impl Drop for BcryptAlgGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = BCryptCloseAlgorithmProvider(self.0, 0);
            }
            self.0 = ptr::null_mut();
        }
    }
}

struct BcryptHashGuard(*mut c_void);

impl Drop for BcryptHashGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = BCryptDestroyHash(self.0);
            }
            self.0 = ptr::null_mut();
        }
    }
}

/// 严格解析 HTTPS URL（拒绝非 HTTPS、userinfo `@`、空白/控制字符、反斜杠与畸形主机点号，并剥离 `#fragment`）
fn parse_https_url(raw: &str) -> Result<ParsedHttpsUrl, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed
            .bytes()
            .any(|b| b <= 0x20 || b == 0x7F || b == b'\\')
    {
        return Err(tr("URL 包含非法字符", "URL contains invalid characters").into());
    }
    let without_frag = trimmed.split('#').next().unwrap_or(trimmed);
    let has_https_prefix = without_frag
        .as_bytes()
        .get(..8)
        .map(|p| p.eq_ignore_ascii_case(b"https://"))
        .unwrap_or(false);
    if !has_https_prefix {
        return Err(tr("仅允许使用安全的 HTTPS 连接", "Only secure HTTPS URLs are allowed").into());
    }
    let rest = &without_frag[8..];
    let (authority, path_and_query) = match rest.find(['/', '?']) {
        Some(idx) => {
            let auth = &rest[..idx];
            let tail = &rest[idx..];
            let pq = if tail.starts_with('/') {
                tail.to_string()
            } else {
                format!("/{}", tail)
            };
            (auth, pq)
        }
        None => (rest, "/".to_string()),
    };
    if authority.is_empty() || authority.contains('@') {
        return Err(tr("URL 主机段格式无效", "Invalid URL authority").into());
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p_str)) if !h.contains(':') => {
            let p = p_str
                .parse::<u16>()
                .ok()
                .filter(|&n| n > 0)
                .ok_or_else(|| tr("URL 端口号无效", "Invalid URL port").to_string())?;
            (h, p)
        }
        _ => (authority, 443u16),
    };
    if host.is_empty()
        || host.starts_with('.')
        || host.ends_with('.')
        || host.contains("..")
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    {
        return Err(tr("URL 主机名无效", "Invalid URL host").into());
    }
    Ok(ParsedHttpsUrl {
        host: host.to_ascii_lowercase(),
        port,
        path_and_query,
    })
}

/// 严格校验目标主机属于 GitHub 官方可信白名单（防伪造后缀如 `evilgithub.com` / `github.com.evil.com`）
fn is_allowed_host(host_lower: &str, scope: UrlScope) -> bool {
    match scope {
        UrlScope::ApiOrWeb => host_lower == "api.github.com" || host_lower == "github.com",
        UrlScope::DownloadAsset => {
            host_lower == "github.com"
                || host_lower == "api.github.com"
                || (host_lower.len() > ".githubusercontent.com".len()
                    && host_lower.ends_with(".githubusercontent.com"))
        }
    }
}

fn parse_and_validate_url(raw: &str, scope: UrlScope) -> Result<ParsedHttpsUrl, String> {
    let parsed = parse_https_url(raw)?;
    if parsed.port != 443 || !is_allowed_host(&parsed.host, scope) {
        return Err(if i18n::is_en() {
            format!("Blocked untrusted update host: {}", parsed.host)
        } else {
            format!("拒绝访问非官方更新主机: {}", parsed.host)
        });
    }
    Ok(parsed)
}

/// 校验外部浏览器打开的链接是否严格指向官方 `https://github.com/`
pub fn is_safe_github_web_url(raw: &str) -> bool {
    parse_https_url(raw)
        .map(|p| p.port == 443 && p.host == "github.com")
        .unwrap_or(false)
}

fn resolve_redirect_url(base: &ParsedHttpsUrl, location: &str) -> Result<String, String> {
    let loc = location.trim();
    let has_https_prefix = loc
        .as_bytes()
        .get(..8)
        .map(|p| p.eq_ignore_ascii_case(b"https://"))
        .unwrap_or(false);
    if has_https_prefix {
        Ok(loc.to_string())
    } else if loc.starts_with("//") {
        Ok(format!("https:{}", loc))
    } else if loc.starts_with('/') {
        Ok(format!("https://{}{}", base.host, loc))
    } else {
        Err(tr("重定向目标不是有效的 HTTPS 地址", "Redirect target is not a valid HTTPS URL").into())
    }
}

/// 纯函数：判断当前启动是否应触发自动检查更新（24 小时节流 + 静默进托盘时不打扰）
pub fn should_auto_check_now(
    auto_check_enabled: bool,
    start_hidden: bool,
    last_check_ts: u64,
    now_ts: u64,
) -> bool {
    if !auto_check_enabled || start_hidden {
        return false;
    }
    if last_check_ts == 0 {
        return true;
    }
    now_ts.saturating_sub(last_check_ts) >= AUTO_CHECK_INTERVAL_SECS
}

/// 标准化版本号字符串（去除首尾空白与 `v`/`V` 前缀）
pub fn normalize_version_str(raw: &str) -> String {
    raw.trim()
        .trim_start_matches(['v', 'V'])
        .to_string()
}

/// 纯函数：判断远端正式版本是否严格高于当前版本（防御降级、同版本重复提示与误推预发布版）
pub fn is_newer_version(remote_tag: &str, current_ver: &str) -> bool {
    let trimmed = remote_tag.trim();
    if trimmed.contains('-') {
        return false;
    }
    match (parse_semver(trimmed), parse_semver(current_ver)) {
        (Some(remote), Some(cur)) => remote > cur,
        _ => false,
    }
}

/// 纯函数：从 GitHub `releases/latest` 的 302 Location 头中提取正式版 tag 名称（如 `v1.0.4`）
pub fn extract_tag_from_redirect_location(location: &str) -> Option<String> {
    let trimmed = location.trim();
    let idx = trimmed.find("/releases/tag/")?;
    let after = &trimmed[idx + "/releases/tag/".len()..];
    let tag = after.split(['?', '#', '/']).next()?.trim();
    if tag.is_empty()
        || tag.contains('-')
        || !tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.')
        || parse_semver(tag).is_none()
    {
        return None;
    }
    Some(tag.to_string())
}

/// 纯函数：解析 `SHA256SUMS.txt` 中 `vmware-remoteapp.exe` 对应的 64 位小写 SHA-256 十六进制摘要
pub fn parse_sha256_for_asset(content: &str, target_filename: &str) -> Option<String> {
    let target_low = target_filename.to_ascii_lowercase();
    for line in content.lines() {
        let trimmed = line.trim().trim_start_matches('\u{feff}').trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let file_part = parts.next().unwrap_or("");
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let cleaned_name = file_part
            .trim_start_matches('*')
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if cleaned_name == target_low {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// 纯函数：从 GitHub Releases JSON 解析出更新结果（严格检查 draft/prerelease、版本大小与官方 HTTPS 附件地址）
fn parse_github_release_json(
    json_str: &str,
    current_ver: &str,
) -> Result<UpdateCheckOutcome, String> {
    let rel: GhReleaseResponse = serde_json::from_str(json_str).map_err(|e| {
        format!(
            "{}: {}",
            tr("解析 GitHub 发布信息失败", "Failed to parse GitHub release metadata"),
            e
        )
    })?;
    if rel.draft || rel.prerelease || rel.tag_name.trim().is_empty() {
        return Ok(UpdateCheckOutcome::UpToDate);
    }
    if !is_newer_version(&rel.tag_name, current_ver) {
        return Ok(UpdateCheckOutcome::UpToDate);
    }

    let exe_asset = rel
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(ASSET_EXE_NAME));
    let sha_asset = rel
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(ASSET_SHA256_NAME));

    let tag = rel.tag_name.trim().to_string();
    let version = normalize_version_str(&tag);
    let exe_url = exe_asset
        .map(|a| a.browser_download_url.trim().to_string())
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| {
            format!(
                "https://github.com/{}/{}/releases/download/{}/{}",
                GITHUB_REPO_OWNER, GITHUB_REPO_NAME, tag, ASSET_EXE_NAME
            )
        });
    let sha256_url = sha_asset
        .map(|a| a.browser_download_url.trim().to_string())
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| {
            format!(
                "https://github.com/{}/{}/releases/download/{}/{}",
                GITHUB_REPO_OWNER, GITHUB_REPO_NAME, tag, ASSET_SHA256_NAME
            )
        });

    parse_and_validate_url(&exe_url, UrlScope::DownloadAsset)?;
    parse_and_validate_url(&sha256_url, UrlScope::DownloadAsset)?;

    let html_url = if is_safe_github_web_url(rel.html_url.trim()) {
        rel.html_url.trim().to_string()
    } else {
        format!(
            "https://github.com/{}/{}/releases/tag/{}",
            GITHUB_REPO_OWNER, GITHUB_REPO_NAME, tag
        )
    };
    let notes = rel
        .body
        .unwrap_or_default()
        .replace("\r\n", "\n")
        .trim()
        .to_string();

    Ok(UpdateCheckOutcome::UpdateAvailable(ReleaseUpdateInfo {
        version,
        tag_name: tag,
        html_url,
        release_notes: notes,
        exe_url,
        exe_size: exe_asset.map(|a| a.size).unwrap_or(0),
        sha256_url,
    }))
}

fn open_winhttp_session(connect_timeout_ms: i32, receive_timeout_ms: i32) -> Result<WinHttpHandle, String> {
    let ua = format!("VMware-RemoteApp-Studio/{}", env!("CARGO_PKG_VERSION"));
    let ua_w = to_wide_null(OsStr::new(&ua));
    let raw = unsafe {
        let h = WinHttpOpen(
            ua_w.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            ptr::null(),
            ptr::null(),
            0,
        );
        if h.is_null() {
            WinHttpOpen(
                ua_w.as_ptr(),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                ptr::null(),
                ptr::null(),
                0,
            )
        } else {
            h
        }
    };
    let session = WinHttpHandle::new(raw).ok_or_else(|| {
        format!(
            "{} (WinHttpOpen err={})",
            tr("无法初始化网络会话", "Failed to initialize WinHTTP session"),
            unsafe { GetLastError() }
        )
    })?;
    unsafe {
        let _ = WinHttpSetTimeouts(
            session.raw(),
            connect_timeout_ms,
            connect_timeout_ms,
            10_000,
            receive_timeout_ms,
        );
        let mut protos = WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3;
        if WinHttpSetOption(
            session.raw(),
            WINHTTP_OPTION_SECURE_PROTOCOLS,
            &protos as *const u32 as *const c_void,
            std::mem::size_of::<u32>() as u32,
        ) == 0
        {
            protos = WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2;
            let _ = WinHttpSetOption(
                session.raw(),
                WINHTTP_OPTION_SECURE_PROTOCOLS,
                &protos as *const u32 as *const c_void,
                std::mem::size_of::<u32>() as u32,
            );
        }
    }
    Ok(session)
}

fn query_header_u32(request: &WinHttpHandle, info_level: u32) -> Option<u32> {
    let mut val: u32 = 0;
    let mut len: u32 = std::mem::size_of::<u32>() as u32;
    let ok = unsafe {
        WinHttpQueryHeaders(
            request.raw(),
            info_level | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            &mut val as *mut u32 as *mut c_void,
            &mut len,
            ptr::null_mut(),
        )
    };
    (ok != 0).then_some(val)
}

fn query_header_string(request: &WinHttpHandle, info_level: u32) -> Option<String> {
    let mut len_bytes: u32 = 0;
    unsafe {
        let _ = WinHttpQueryHeaders(
            request.raw(),
            info_level,
            ptr::null(),
            ptr::null_mut(),
            &mut len_bytes,
            ptr::null_mut(),
        );
    }
    if len_bytes == 0 || len_bytes > 16 * 1024 {
        return None;
    }
    let mut buf = vec![0u16; (len_bytes as usize / 2) + 2];
    let mut actual_bytes = (buf.len() * 2) as u32;
    let ok = unsafe {
        WinHttpQueryHeaders(
            request.raw(),
            info_level,
            ptr::null(),
            buf.as_mut_ptr() as *mut c_void,
            &mut actual_bytes,
            ptr::null_mut(),
        )
    };
    if ok == 0 {
        return None;
    }
    let chars = (actual_bytes as usize / 2).min(buf.len());
    let s = String::from_utf16_lossy(&buf[..chars]);
    Some(s.trim_end_matches('\0').trim().to_string())
}

fn query_content_length_u64(request: &WinHttpHandle) -> u64 {
    query_header_string(request, WINHTTP_QUERY_CONTENT_LENGTH)
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0)
}

/// 发起一次单跳 WinHTTP GET 请求（禁用自动重定向，由上层逐跳验证白名单后手动跟踪）
fn send_single_get(
    session: &WinHttpHandle,
    parsed: &ParsedHttpsUrl,
    extra_headers: &[&str],
) -> Result<(WinHttpHandle, WinHttpHandle, u32), String> {
    let host_w = to_wide_null(OsStr::new(&parsed.host));
    let conn = WinHttpHandle::new(unsafe {
        WinHttpConnect(session.raw(), host_w.as_ptr(), parsed.port, 0)
    })
    .ok_or_else(|| {
        format!(
            "{} (err={})",
            tr("连接更新服务器失败", "Failed to connect to update server"),
            unsafe { GetLastError() }
        )
    })?;

    let verb_w = to_wide_null(OsStr::new("GET"));
    let path_w = to_wide_null(OsStr::new(&parsed.path_and_query));
    let req = WinHttpHandle::new(unsafe {
        WinHttpOpenRequest(
            conn.raw(),
            verb_w.as_ptr(),
            path_w.as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    })
    .ok_or_else(|| {
        format!(
            "{} (err={})",
            tr("创建网络请求失败", "Failed to create HTTP request"),
            unsafe { GetLastError() }
        )
    })?;

    unsafe {
        let never = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
        if WinHttpSetOption(
            req.raw(),
            WINHTTP_OPTION_REDIRECT_POLICY,
            &never as *const u32 as *const c_void,
            std::mem::size_of::<u32>() as u32,
        ) == 0
        {
            return Err(format!(
                "{} (err={})",
                tr("设置安全重定向策略失败", "Failed to enforce redirect policy"),
                GetLastError()
            ));
        }
        // WinHTTP 规定带 WINHTTP_ADDREQ_FLAG_REPLACE 时必须逐条传入单个 Header
        for hdr in extra_headers {
            let trimmed = hdr.trim();
            if trimmed.is_empty() {
                continue;
            }
            let hdr_w = to_wide_null(OsStr::new(trimmed));
            if WinHttpAddRequestHeaders(
                req.raw(),
                hdr_w.as_ptr(),
                u32::MAX,
                WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
            ) == 0
            {
                return Err(format!(
                    "{} (err={})",
                    tr("设置请求头失败", "Failed to set HTTP request header"),
                    GetLastError()
                ));
            }
        }
        if WinHttpSendRequest(req.raw(), ptr::null(), 0, ptr::null(), 0, 0, 0) == 0 {
            return Err(format_winhttp_err(GetLastError()));
        }
        if WinHttpReceiveResponse(req.raw(), ptr::null_mut()) == 0 {
            return Err(format_winhttp_err(GetLastError()));
        }
    }

    let status = query_header_u32(&req, WINHTTP_QUERY_STATUS_CODE).unwrap_or(0);
    Ok((conn, req, status))
}

fn format_winhttp_err(code: u32) -> String {
    match code {
        12002 => tr(
            "连接 GitHub 超时，请检查网络或代理设置",
            "Timed out connecting to GitHub; check your network or proxy",
        )
        .into(),
        12007 => tr(
            "无法解析 GitHub 域名，请检查网络连接",
            "Could not resolve GitHub host; check your internet connection",
        )
        .into(),
        12029 | 12030 => tr(
            "无法连接到 GitHub 服务器，请检查网络或代理设置",
            "Could not connect to GitHub; check your network or proxy",
        )
        .into(),
        12037 | 12038 | 12044 | 12045 | 12175 => tr(
            "HTTPS 安全握手失败，请检查系统时间或代理证书",
            "HTTPS TLS handshake failed; check system clock or proxy certificate",
        )
        .into(),
        _ => if i18n::is_en() {
            format!("Network request failed (WinHTTP error {})", code)
        } else {
            format!("网络请求失败（WinHTTP 错误码 {}）", code)
        },
    }
}

/// 带白名单逐跳重定向校验的 HTTPS 文本抓取
fn http_get_text(
    url: &str,
    scope: UrlScope,
    extra_headers: &[&str],
    connect_timeout_ms: i32,
    receive_timeout_ms: i32,
) -> Result<(u32, String), String> {
    let session = open_winhttp_session(connect_timeout_ms, receive_timeout_ms)?;
    let mut cur_url = url.to_string();

    for _ in 0..=MAX_REDIRECTS {
        let parsed = parse_and_validate_url(&cur_url, scope)?;
        let (_conn, req, status) = send_single_get(&session, &parsed, extra_headers)?;
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let loc = query_header_string(&req, WINHTTP_QUERY_LOCATION).ok_or_else(|| {
                tr(
                    "服务器返回重定向但缺少 Location 头",
                    "Redirect response missing Location header",
                )
                .to_string()
            })?;
            cur_url = resolve_redirect_url(&parsed, &loc)?;
            continue;
        }

        let mut body = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            let mut read_n: u32 = 0;
            let ok = unsafe {
                WinHttpReadData(
                    req.raw(),
                    buf.as_mut_ptr() as *mut c_void,
                    buf.len() as u32,
                    &mut read_n,
                )
            };
            if ok == 0 {
                return Err(format_winhttp_err(unsafe { GetLastError() }));
            }
            if read_n == 0 {
                break;
            }
            if body.len().saturating_add(read_n as usize) > MAX_TEXT_RESPONSE_BYTES {
                return Err(tr("响应内容超出安全大小上限", "Response exceeds size limit").into());
            }
            body.extend_from_slice(&buf[..read_n as usize]);
        }
        let text = String::from_utf8_lossy(&body).into_owned();
        return Ok((status, text));
    }
    Err(tr("重定向次数过多，已中止请求", "Too many redirects").into())
}

/// 带白名单逐跳重定向校验的 HTTPS 流式下载到磁盘文件（独占句柄防并发误删，支持取消与限频进度回调）
fn http_download_to_file<F>(
    url: &str,
    dst_path: &Path,
    expected_total: u64,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<u64, String>
where
    F: FnMut(u64, u64),
{
    let session = open_winhttp_session(10_000, 60_000)?;
    let mut cur_url = url.to_string();

    for _ in 0..=MAX_REDIRECTS {
        if cancel.load(Ordering::Acquire) {
            return Err(tr("已取消下载", "Download cancelled").into());
        }
        let parsed = parse_and_validate_url(&cur_url, UrlScope::DownloadAsset)?;
        let (_conn, req, status) = send_single_get(&session, &parsed, &[])?;
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let loc = query_header_string(&req, WINHTTP_QUERY_LOCATION).ok_or_else(|| {
                tr("下载重定向缺少 Location 头", "Download redirect missing Location header")
                    .to_string()
            })?;
            cur_url = resolve_redirect_url(&parsed, &loc)?;
            continue;
        }
        if status != 200 {
            return Err(if i18n::is_en() {
                format!("Download failed with HTTP {}", status)
            } else {
                format!("下载安装包失败（HTTP {}）", status)
            });
        }

        let header_total = query_content_length_u64(&req);
        let total = if header_total > 0 {
            header_total
        } else {
            expected_total
        };
        if total > MAX_EXE_DOWNLOAD_BYTES {
            return Err(tr("安装包大小超出安全限制", "Download exceeds maximum allowed size").into());
        }

        // 独占创建（share_mode(0) 禁用共享删除），从内核层阻止并发启动的快捷方式/副进程误删正在写入的 .tmp
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(dst_path)
            .map_err(|e| {
                format!(
                    "{}: {}",
                    tr("无法创建下载临时文件", "Failed to create temporary download file"),
                    e
                )
            })?;
        let mut buf = vec![0u8; DOWNLOAD_CHUNK_BYTES];
        let mut downloaded: u64 = 0;
        let mut last_report: Option<Instant> = None;

        loop {
            if cancel.load(Ordering::Acquire) {
                drop(file);
                let _ = fs::remove_file(dst_path);
                return Err(tr("已取消下载", "Download cancelled").into());
            }
            let mut read_n: u32 = 0;
            let ok = unsafe {
                WinHttpReadData(
                    req.raw(),
                    buf.as_mut_ptr() as *mut c_void,
                    buf.len() as u32,
                    &mut read_n,
                )
            };
            if ok == 0 {
                drop(file);
                let _ = fs::remove_file(dst_path);
                return Err(format_winhttp_err(unsafe { GetLastError() }));
            }
            if read_n == 0 {
                break;
            }
            downloaded = downloaded.saturating_add(read_n as u64);
            if downloaded > MAX_EXE_DOWNLOAD_BYTES {
                drop(file);
                let _ = fs::remove_file(dst_path);
                return Err(
                    tr("安装包大小超出安全限制", "Download exceeds maximum allowed size").into(),
                );
            }
            if let Err(e) = file.write_all(&buf[..read_n as usize]) {
                drop(file);
                let _ = fs::remove_file(dst_path);
                return Err(format!(
                    "{}: {}",
                    tr("写入临时文件失败", "Failed to write temporary download file"),
                    e
                ));
            }
            if last_report.map_or(true, |t| t.elapsed() >= Duration::from_millis(80)) {
                on_progress(downloaded, total);
                last_report = Some(Instant::now());
            }
        }
        if let Err(e) = file.flush() {
            drop(file);
            let _ = fs::remove_file(dst_path);
            return Err(format!(
                "{}: {}",
                tr("刷新临时文件失败", "Failed to flush temporary download file"),
                e
            ));
        }
        drop(file);
        if header_total > 0 && downloaded != header_total {
            let _ = fs::remove_file(dst_path);
            return Err(tr(
                "下载连接被提前中断，文件不完整，请重试",
                "Download connection was interrupted before completion; please retry",
            )
            .into());
        }
        on_progress(downloaded, total.max(downloaded));
        return Ok(downloaded);
    }
    Err(tr("下载重定向次数过多", "Too many download redirects").into())
}

/// 当 GitHub REST API 触发 403/429 限流时，改用 `releases/latest` 302 Location 头免配额检查最新版本
fn check_latest_via_web_redirect(current_ver: &str) -> Result<UpdateCheckOutcome, String> {
    let session = open_winhttp_session(6_000, 10_000)?;
    let mut cur_url = GITHUB_WEB_LATEST_URL.to_string();

    for _ in 0..=MAX_REDIRECTS {
        let parsed = parse_and_validate_url(&cur_url, UrlScope::ApiOrWeb)?;
        let (_conn, req, status) = send_single_get(&session, &parsed, &[])?;
        if !matches!(status, 301 | 302 | 303 | 307 | 308) {
            return Err(if i18n::is_en() {
                format!("GitHub update check returned HTTP {}", status)
            } else {
                format!("检查更新失败（GitHub 返回 HTTP {}）", status)
            });
        }
        let loc = query_header_string(&req, WINHTTP_QUERY_LOCATION).ok_or_else(|| {
            tr(
                "无法读取 GitHub 最新版本地址",
                "Could not read GitHub latest release redirect location",
            )
            .to_string()
        })?;
        let next_url = resolve_redirect_url(&parsed, &loc)?;
        // 严格验证跳转目标仍处于官方 GitHub 域名白名单内
        let validated = parse_and_validate_url(&next_url, UrlScope::ApiOrWeb)?;
        if let Some(tag) = extract_tag_from_redirect_location(&validated.path_and_query) {
            if !is_newer_version(&tag, current_ver) {
                return Ok(UpdateCheckOutcome::UpToDate);
            }
            let version = normalize_version_str(&tag);
            let exe_url = format!(
                "https://github.com/{}/{}/releases/download/{}/{}",
                GITHUB_REPO_OWNER, GITHUB_REPO_NAME, tag, ASSET_EXE_NAME
            );
            let sha256_url = format!(
                "https://github.com/{}/{}/releases/download/{}/{}",
                GITHUB_REPO_OWNER, GITHUB_REPO_NAME, tag, ASSET_SHA256_NAME
            );
            let html_url = format!(
                "https://github.com/{}/{}/releases/tag/{}",
                GITHUB_REPO_OWNER, GITHUB_REPO_NAME, tag
            );
            return Ok(UpdateCheckOutcome::UpdateAvailable(ReleaseUpdateInfo {
                version,
                tag_name: tag,
                html_url,
                release_notes: String::new(),
                exe_url,
                exe_size: 0,
                sha256_url,
            }));
        }
        if validated.path_and_query.ends_with("/releases") {
            return Ok(UpdateCheckOutcome::UpToDate);
        }
        cur_url = next_url;
    }
    Err(tr("重定向次数过多，已中止请求", "Too many redirects").into())
}

/// 查询 GitHub Releases 最新正式版本（无阻塞请在后台线程调用）
pub fn check_latest_release(current_ver: &str) -> Result<UpdateCheckOutcome, String> {
    let headers = [
        "Accept: application/vnd.github+json",
        "X-GitHub-Api-Version: 2022-11-28",
    ];
    let (status, body) = http_get_text(
        GITHUB_API_LATEST_URL,
        UrlScope::ApiOrWeb,
        &headers,
        6_000,
        12_000,
    )?;
    if status == 200 {
        return parse_github_release_json(&body, current_ver);
    }
    if status == 403 || status == 429 {
        return check_latest_via_web_redirect(current_ver);
    }
    Err(if i18n::is_en() {
        format!("GitHub update check returned HTTP {}", status)
    } else {
        format!("检查更新失败（GitHub 返回 HTTP {}）", status)
    })
}

/// 使用 Windows CNG (`bcrypt.dll`) 计算任意字节流的 SHA-256（小写 64 位十六进制）
pub fn sha256_reader<R: Read>(reader: &mut R) -> Result<String, String> {
    let alg_w = to_wide_null(OsStr::new("SHA256"));
    let prop_w = to_wide_null(OsStr::new("ObjectLength"));

    let mut alg_raw: *mut c_void = ptr::null_mut();
    let st = unsafe { BCryptOpenAlgorithmProvider(&mut alg_raw, alg_w.as_ptr(), ptr::null(), 0) };
    if st < 0 || alg_raw.is_null() {
        return Err(format!(
            "{} (0x{:08X})",
            tr("初始化系统 SHA-256 引擎失败", "Failed to initialize Windows SHA-256 provider"),
            st as u32
        ));
    }
    let _alg_guard = BcryptAlgGuard(alg_raw);

    let mut obj_len: u32 = 0;
    let mut res_len: u32 = 0;
    let st_prop = unsafe {
        BCryptGetProperty(
            alg_raw,
            prop_w.as_ptr(),
            &mut obj_len as *mut u32 as *mut u8,
            std::mem::size_of::<u32>() as u32,
            &mut res_len,
            0,
        )
    };
    if st_prop < 0 || res_len != 4 || obj_len == 0 || obj_len > 64 * 1024 {
        return Err(format!(
            "{} (0x{:08X})",
            tr("读取 SHA-256 缓冲长度失败", "Failed to query SHA-256 hash object length"),
            st_prop as u32
        ));
    }

    // 使用 Vec<u64> 强保证 8 字节对齐，满足 CNG pbHashObject 内部结构对齐要求
    let mut hash_obj = vec![0u64; (obj_len as usize).div_ceil(8)];
    let mut hash_raw: *mut c_void = ptr::null_mut();
    let st_create = unsafe {
        BCryptCreateHash(
            alg_raw,
            &mut hash_raw,
            hash_obj.as_mut_ptr() as *mut u8,
            obj_len,
            ptr::null(),
            0,
            0,
        )
    };
    if st_create < 0 || hash_raw.is_null() {
        return Err(format!(
            "{} (0x{:08X})",
            tr("创建 SHA-256 上下文失败", "Failed to create SHA-256 hash context"),
            st_create as u32
        ));
    }
    let _hash_guard = BcryptHashGuard(hash_raw);

    let mut buf = vec![0u8; DOWNLOAD_CHUNK_BYTES];
    loop {
        let n = reader.read(&mut buf).map_err(|e| {
            format!(
                "{}: {}",
                tr("读取文件计算校验和失败", "Failed to read file for SHA-256 checksum"),
                e
            )
        })?;
        if n == 0 {
            break;
        }
        let st_data = unsafe { BCryptHashData(hash_raw, buf.as_ptr(), n as u32, 0) };
        if st_data < 0 {
            return Err(format!(
                "{} (0x{:08X})",
                tr("SHA-256 计算失败", "SHA-256 hashing failed"),
                st_data as u32
            ));
        }
    }

    let mut digest = [0u8; 32];
    let st_fin = unsafe { BCryptFinishHash(hash_raw, digest.as_mut_ptr(), 32, 0) };
    if st_fin < 0 {
        return Err(format!(
            "{} (0x{:08X})",
            tr("SHA-256 结束计算失败", "Failed to finalize SHA-256 digest"),
            st_fin as u32
        ));
    }

    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(hex, "{:02x}", b);
    }
    Ok(hex)
}

/// 计算磁盘文件的 SHA-256 十六进制摘要（小写）
pub fn sha256_file(path: &Path) -> Result<String, String> {
    let mut f = File::open(path).map_err(|e| {
        format!(
            "{}: {}",
            tr("无法打开文件计算校验和", "Failed to open file for SHA-256 verification"),
            e
        )
    })?;
    sha256_reader(&mut f)
}

/// 下载新版可执行文件与 `SHA256SUMS.txt`，强制校验 PE 魔数与 SHA-256 哈希；
/// 任何失败或取消都会自动删除临时文件并返回清晰错误。
pub fn download_and_verify_update<F, V>(
    info: &ReleaseUpdateInfo,
    staging_dir: &Path,
    cancel: &AtomicBool,
    on_progress: F,
    on_verifying: V,
) -> Result<PathBuf, String>
where
    F: FnMut(u64, u64),
    V: FnOnce(),
{
    if !is_newer_version(&info.tag_name, env!("CARGO_PKG_VERSION")) {
        return Err(tr("目标版本不高于当前版本，已取消更新", "Target version is not newer").into());
    }
    fs::create_dir_all(staging_dir).map_err(|e| {
        format!(
            "{}: {}",
            tr("无法创建更新暂存目录", "Failed to create update staging directory"),
            e
        )
    })?;

    // 1. 先拉取并解析官方 SHA256SUMS.txt，确保具备有效校验基准后再下载二进制
    if cancel.load(Ordering::Acquire) {
        return Err(tr("已取消下载", "Download cancelled").into());
    }
    let (sha_status, sha_text) = http_get_text(
        &info.sha256_url,
        UrlScope::DownloadAsset,
        &[],
        10_000,
        15_000,
    )?;
    if sha_status != 200 {
        return Err(if i18n::is_en() {
            format!(
                "Could not fetch SHA256SUMS.txt (HTTP {}); please update manually from Releases",
                sha_status
            )
        } else {
            format!(
                "无法获取官方校验文件 SHA256SUMS.txt（HTTP {}），请前往 Releases 手动下载",
                sha_status
            )
        });
    }
    let expected_sha = parse_sha256_for_asset(&sha_text, ASSET_EXE_NAME).ok_or_else(|| {
        tr(
            "校验文件 SHA256SUMS.txt 中未找到有效的可执行文件摘要，已中止更新",
            "SHA256SUMS.txt does not contain a valid executable checksum; update aborted",
        )
        .to_string()
    })?;

    // 2. 流式下载安装包到独立临时文件
    let stamp = &uuid::Uuid::new_v4().to_string()[..8];
    let tmp_exe = staging_dir.join(format!("vmware-remoteapp.update.{}.tmp", stamp));
    let downloaded = http_download_to_file(
        &info.exe_url,
        &tmp_exe,
        info.exe_size,
        cancel,
        on_progress,
    )?;
    if downloaded < 1024 {
        let _ = fs::remove_file(&tmp_exe);
        return Err(tr("下载的文件不完整，已自动清理", "Downloaded file is incomplete").into());
    }

    // 3. 校验 PE 魔数 MZ 与 SHA-256 严格一致
    on_verifying();
    if cancel.load(Ordering::Acquire) {
        let _ = fs::remove_file(&tmp_exe);
        return Err(tr("已取消下载", "Download cancelled").into());
    }
    let mut magic = [0u8; 2];
    let magic_ok = File::open(&tmp_exe)
        .and_then(|mut f| f.read_exact(&mut magic))
        .is_ok()
        && magic == [0x4D, 0x5A];
    if !magic_ok {
        let _ = fs::remove_file(&tmp_exe);
        return Err(tr("下载文件不是有效的 Windows 可执行程序", "Downloaded file is not a valid Windows executable").into());
    }

    let actual_sha = match sha256_file(&tmp_exe) {
        Ok(h) => h,
        Err(e) => {
            let _ = fs::remove_file(&tmp_exe);
            return Err(e);
        }
    };
    if actual_sha != expected_sha {
        let _ = fs::remove_file(&tmp_exe);
        return Err(if i18n::is_en() {
            format!(
                "SHA-256 mismatch (expected {}..., got {}...); discarded for safety",
                &expected_sha[..12],
                &actual_sha[..12]
            )
        } else {
            format!(
                "安装包 SHA-256 校验不一致（期望 {}…，实际 {}…），已自动删除",
                &expected_sha[..12],
                &actual_sha[..12]
            )
        });
    }

    Ok(tmp_exe)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn test_url_parsing_and_github_whitelist_security() {
        // 合法官方地址放行
        assert!(parse_and_validate_url(GITHUB_API_LATEST_URL, UrlScope::ApiOrWeb).is_ok());
        assert!(parse_and_validate_url(GITHUB_WEB_LATEST_URL, UrlScope::ApiOrWeb).is_ok());
        assert!(parse_and_validate_url(
            "https://objects.githubusercontent.com/github-production-release-asset/123?sig=abc",
            UrlScope::DownloadAsset
        )
        .is_ok());
        assert!(parse_and_validate_url(
            "https://release-assets.githubusercontent.com/a/b",
            UrlScope::DownloadAsset
        )
        .is_ok());

        // 严格拦截 HTTP、非标准端口、userinfo 欺骗、伪造域名后缀与非法字符
        assert!(parse_and_validate_url("http://github.com/xxblog/vmware-remoteapp", UrlScope::DownloadAsset).is_err());
        assert!(parse_and_validate_url("https://github.com:8443/x", UrlScope::DownloadAsset).is_err());
        assert!(parse_and_validate_url("https://github.com@evil.com/x", UrlScope::DownloadAsset).is_err());
        assert!(parse_and_validate_url("https://evilgithub.com/x", UrlScope::DownloadAsset).is_err());
        assert!(parse_and_validate_url("https://github.com.evil.com/x", UrlScope::DownloadAsset).is_err());
        assert!(parse_and_validate_url("https://evilgithubusercontent.com/x", UrlScope::DownloadAsset).is_err());
        assert!(parse_and_validate_url("https://.githubusercontent.com/x", UrlScope::DownloadAsset).is_err());
        assert!(parse_and_validate_url("https://a..githubusercontent.com/x", UrlScope::DownloadAsset).is_err());
        assert!(parse_and_validate_url("https://objects.githubusercontent.com/a", UrlScope::ApiOrWeb).is_err());
        assert!(parse_and_validate_url("https://github.com/a\\b", UrlScope::DownloadAsset).is_err());
        assert!(is_safe_github_web_url("https://github.com/xxblog/vmware-remoteapp/releases"));
        assert!(!is_safe_github_web_url("https://github.com@evil.com/x"));
        assert!(!is_safe_github_web_url("http://github.com/x"));

        // 大小写协议头与 #fragment 剥离
        let with_frag = parse_https_url("HTTPS://GitHub.com/xxblog/vmware-remoteapp/releases#top").unwrap();
        assert_eq!(with_frag.host, "github.com");
        assert_eq!(with_frag.path_and_query, "/xxblog/vmware-remoteapp/releases");

        let base = parse_https_url("https://github.com/xxblog/vmware-remoteapp/releases/latest").unwrap();
        assert_eq!(
            resolve_redirect_url(&base, "/xxblog/vmware-remoteapp/releases/tag/v1.0.4").unwrap(),
            "https://github.com/xxblog/vmware-remoteapp/releases/tag/v1.0.4"
        );
        assert_eq!(
            resolve_redirect_url(&base, "//objects.githubusercontent.com/asset/1").unwrap(),
            "https://objects.githubusercontent.com/asset/1"
        );
        assert!(resolve_redirect_url(&base, "http://github.com/bad").is_err());
        // 多字节非 ASCII 输入绝不触发 UTF-8 切片 panic
        assert!(parse_https_url("中文测试非法地址").is_err());
        assert!(resolve_redirect_url(&base, "中文测试重定向目标").is_err());
    }

    #[test]
    fn test_version_compare_redirect_tag_and_auto_check_throttle() {
        assert!(is_newer_version("v1.0.4", "1.0.3"));
        assert!(is_newer_version("V1.0.4", "1.0.3"));
        assert!(is_newer_version("1.1.0", "1.0.9"));
        assert!(!is_newer_version("v1.0.4-rc.1", "1.0.3"));
        assert!(!is_newer_version("1.0.4.9", "1.0.3"));
        assert!(!is_newer_version("v1.0.3", "1.0.3"));
        assert!(!is_newer_version("v1.0.2", "1.0.3"));
        assert!(!is_newer_version("invalid", "1.0.3"));

        assert_eq!(
            extract_tag_from_redirect_location(
                "https://github.com/xxblog/vmware-remoteapp/releases/tag/v1.0.4"
            )
            .as_deref(),
            Some("v1.0.4")
        );
        assert_eq!(
            extract_tag_from_redirect_location("/xxblog/vmware-remoteapp/releases/tag/v2.0.0?ref=1")
                .as_deref(),
            Some("v2.0.0")
        );
        assert_eq!(
            extract_tag_from_redirect_location("/xxblog/vmware-remoteapp/releases/tag/v2.0.0-beta.1"),
            None
        );
        assert_eq!(
            extract_tag_from_redirect_location("https://github.com/xxblog/vmware-remoteapp/releases"),
            None
        );

        // 自动检查节流逻辑
        assert!(!should_auto_check_now(false, false, 0, 100_000));
        assert!(!should_auto_check_now(true, true, 0, 100_000));
        assert!(should_auto_check_now(true, false, 0, 100_000));
        assert!(!should_auto_check_now(true, false, 100_000, 100_000 + AUTO_CHECK_INTERVAL_SECS - 1));
        assert!(should_auto_check_now(true, false, 100_000, 100_000 + AUTO_CHECK_INTERVAL_SECS));
    }

    #[test]
    fn test_parse_sha256_and_github_release_json() {
        let valid_hex = "b6d97c4ac2d9b814f0b4906edc2faf31664b4b072ea60515dd79adcac7aa7968";
        let sums = format!(
            "\u{feff}# comment\n{}  *dist/vmware-remoteapp.exe\n1234 bad.exe\n",
            valid_hex.to_uppercase()
        );
        assert_eq!(
            parse_sha256_for_asset(&sums, "vmware-remoteapp.exe").as_deref(),
            Some(valid_hex)
        );
        assert_eq!(parse_sha256_for_asset("short  vmware-remoteapp.exe", "vmware-remoteapp.exe"), None);

        let json = r####"{
            "tag_name": "v1.0.4",
            "html_url": "https://github.com/xxblog/vmware-remoteapp/releases/tag/v1.0.4",
            "body": "### Fixed\r\n- Fix dark scrollbar\r\n",
            "draft": false,
            "prerelease": false,
            "assets": [
                {
                    "name": "vmware-remoteapp.exe",
                    "browser_download_url": "https://github.com/xxblog/vmware-remoteapp/releases/download/v1.0.4/vmware-remoteapp.exe",
                    "size": 2754048
                },
                {
                    "name": "SHA256SUMS.txt",
                    "browser_download_url": "https://github.com/xxblog/vmware-remoteapp/releases/download/v1.0.4/SHA256SUMS.txt",
                    "size": 88
                }
            ]
        }"####;
        let out = parse_github_release_json(json, "1.0.3").expect("合法发布 JSON 应解析成功");
        match out {
            UpdateCheckOutcome::UpdateAvailable(info) => {
                assert_eq!(info.version, "1.0.4");
                assert_eq!(info.exe_size, 2754048);
                assert_eq!(info.release_notes, "### Fixed\n- Fix dark scrollbar");
            }
            _ => panic!("应识别出 v1.0.4 更新"),
        }
        assert_eq!(
            parse_github_release_json(json, "1.0.4").unwrap(),
            UpdateCheckOutcome::UpToDate
        );

        let prerelease_json = json.replace("\"prerelease\": false", "\"prerelease\": true");
        assert_eq!(
            parse_github_release_json(&prerelease_json, "1.0.3").unwrap(),
            UpdateCheckOutcome::UpToDate
        );
    }

    #[test]
    fn test_bcrypt_sha256_nist_vectors_and_file() {
        // NIST 标准测试向量：空串 & "abc"
        let empty = sha256_reader(&mut Cursor::new(&[][..])).unwrap();
        assert_eq!(
            empty,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        let abc = sha256_reader(&mut Cursor::new(b"abc")).unwrap();
        assert_eq!(
            abc,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        let tmp = std::env::temp_dir().join(format!("vmra_sha_test_{}.bin", uuid::Uuid::new_v4()));
        fs::write(&tmp, b"abc").unwrap();
        assert_eq!(sha256_file(&tmp).unwrap(), abc);
        let _ = fs::remove_file(&tmp);
    }
}
