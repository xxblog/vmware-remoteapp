use crate::model::{HealthItem, RdpPreset};
use crate::win_api;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::sync::atomic::{AtomicU8, Ordering};

/// 用户持久化语言偏好（默认跟随 Windows 系统语言）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AppLanguage {
    #[default]
    Auto,
    ZhCn,
    EnUs,
}

/// 运行时实际生效的显示语言
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolvedLanguage {
    ZhCn,
    EnUs,
}

const LANG_ZH: u8 = 0;
const LANG_EN: u8 = 1;

static ACTIVE_LANG: AtomicU8 = AtomicU8::new(LANG_ZH);

/// 依据 Windows Primary Language ID（低 10 位）解析系统默认显示语言
pub fn resolve_lang_from_lcid(lang_id: u16) -> ResolvedLanguage {
    // 0x04 = LANG_CHINESE（含简体/繁体中文）
    if (lang_id & 0x03FF) == 0x04 {
        ResolvedLanguage::ZhCn
    } else {
        ResolvedLanguage::EnUs
    }
}

/// 探测当前 Windows 用户界面语言
pub fn detect_system_language() -> ResolvedLanguage {
    resolve_lang_from_lcid(win_api::get_user_default_ui_lang_id())
}

/// 将用户语言偏好解析为最终生效语言
pub fn resolve_language(pref: AppLanguage) -> ResolvedLanguage {
    match pref {
        AppLanguage::Auto => detect_system_language(),
        AppLanguage::ZhCn => ResolvedLanguage::ZhCn,
        AppLanguage::EnUs => ResolvedLanguage::EnUs,
    }
}

/// 更新进程全局生效语言（即时生效，所有 UI / 托盘 / 工作线程无锁读取）
pub fn set_language(pref: AppLanguage) -> ResolvedLanguage {
    let resolved = resolve_language(pref);
    let code = match resolved {
        ResolvedLanguage::ZhCn => LANG_ZH,
        ResolvedLanguage::EnUs => LANG_EN,
    };
    ACTIVE_LANG.store(code, Ordering::Relaxed);
    resolved
}

/// 读取当前进程生效语言
#[inline]
pub fn active_language() -> ResolvedLanguage {
    if ACTIVE_LANG.load(Ordering::Relaxed) == LANG_EN {
        ResolvedLanguage::EnUs
    } else {
        ResolvedLanguage::ZhCn
    }
}

/// 当前是否处于英文界面
#[inline]
pub fn is_en() -> bool {
    active_language() == ResolvedLanguage::EnUs
}

/// 零堆分配中英双语切换辅助（中文 / 英文静态文本）
#[inline]
pub fn tr<'a>(zh: &'a str, en: &'a str) -> &'a str {
    if is_en() {
        en
    } else {
        zh
    }
}

/// 返回内置预设在当前语言下的展示名称（若用户重命名过则尊重自定义名称，同时兼容老版本内置名称）
pub fn preset_display_name(preset: &RdpPreset) -> &str {
    match preset.id.as_str() {
        "balanced"
            if matches!(
                preset.name.as_str(),
                "默认" | "Standard" | "均衡日常" | "Balanced"
            ) =>
        {
            tr("默认", "Standard")
        }
        "hidpi"
            if matches!(
                preset.name.as_str(),
                "高分屏（2K/4K）" | "HiDPI (2K/4K)" | "4K 极清" | "4K Ultra Sharp"
            ) =>
        {
            tr("高分屏（2K/4K）", "HiDPI (2K/4K)")
        }
        "full_io"
            if matches!(
                preset.name.as_str(),
                "共享磁盘与外设" | "Shared Drives & Devices" | "办公外设协作" | "Office Peripherals"
            ) =>
        {
            tr("共享磁盘与外设", "Shared Drives & Devices")
        }
        "win7_fast"
            if matches!(
                preset.name.as_str(),
                "轻量（兼容 Win7）" | "Lightweight (Win7)" | "Win7 / 极速轻量" | "Win7 / Lightweight"
            ) =>
        {
            tr("轻量（兼容 Win7）", "Lightweight (Win7)")
        }
        _ => &preset.name,
    }
}

/// 返回内置预设在当前语言下的展示说明（若用户修改过说明则尊重自定义说明，同时兼容老版本内置简介）
pub fn preset_display_summary(preset: &RdpPreset) -> &str {
    match preset.id.as_str() {
        "balanced"
            if matches!(
                preset.summary.as_str(),
                "默认推荐：不共享本地磁盘，兼顾清晰度与流畅度"
                    | "日常推荐：默认不共享本地磁盘，兼顾清晰度与流畅度"
            ) =>
        {
            tr(
                "默认推荐：不共享本地磁盘，兼顾清晰度与流畅度",
                "Recommended default: local drives off, balancing clarity and smoothness",
            )
        }
        "hidpi"
            if matches!(
                preset.summary.as_str(),
                "适合 2K/4K 屏幕：32 位色不压缩、字体平滑与视频加速，不共享本地磁盘"
                    | "无压缩真彩画质 + 字体平滑 + 视频加速，默认不共享本地磁盘"
            ) =>
        {
            tr(
                "适合 2K/4K 屏幕：32 位色不压缩、字体平滑与视频加速，不共享本地磁盘",
                "For 2K/4K displays: uncompressed 32-bit color, font smoothing & video acceleration; local drives off",
            )
        }
        "full_io"
            if matches!(
                preset.summary.as_str(),
                "共享本机磁盘、打印机与麦克风，适合信任的办公虚拟机（可改仅共享指定盘符）"
                    | "可信办公环境：同时开启本地磁盘、打印机与麦克风（可改仅共享指定盘符）"
            ) =>
        {
            tr(
                "共享本机磁盘、打印机与麦克风，适合信任的办公虚拟机（可改仅共享指定盘符）",
                "Shares local drives, printers & mic for trusted work VMs (can limit to specific drive letters)",
            )
        }
        "win7_fast"
            if matches!(
                preset.summary.as_str(),
                "关闭外设共享，使用 16 位色、数据压缩与 Win7 兼容模式，更省内存与 CPU"
                    | "零外设透传、低带宽强压缩、16 位色与 Win7 兼容跳过，最省内存与 CPU 资源"
            ) =>
        {
            tr(
                "关闭外设共享，使用 16 位色、数据压缩与 Win7 兼容模式，更省内存与 CPU",
                "No device sharing, 16-bit color, compression & Win7 compat mode for lower memory and CPU usage",
            )
        }
        _ => &preset.summary,
    }
}

/// 内置扫描补充的 Windows 系统工具中英双语映射表（顺序与 `vmware_bridge.rs` 中 `$builtinTools` 一致）
const BUILTIN_WINDOWS_TOOLS: &[(&str, &str)] = &[
    ("文件资源管理器 (此电脑)", "File Explorer (This PC)"),
    ("任务管理器", "Task Manager"),
    ("记事本", "Notepad"),
    ("画图", "Paint"),
    ("计算器", "Calculator"),
    ("截图工具", "Snipping Tool"),
    ("命令提示符 (CMD)", "Command Prompt (CMD)"),
    ("控制面板", "Control Panel"),
    ("注册表编辑器", "Registry Editor"),
    ("远程桌面连接", "Remote Desktop Connection"),
    ("写字板", "WordPad"),
    ("服务管理器", "Services"),
    ("设备管理器", "Device Manager"),
    ("磁盘管理", "Disk Management"),
    ("计算机管理", "Computer Management"),
    ("事件查看器", "Event Viewer"),
    ("系统配置 (msconfig)", "System Configuration (msconfig)"),
    ("资源监视器", "Resource Monitor"),
];

/// 按指定语言返回内置系统工具展示名（非内置工具原样返回，不影响第三方软件名）
pub fn builtin_tool_display_name_for<'a>(raw_name: &'a str, en: bool) -> &'a str {
    for &(zh, en_name) in BUILTIN_WINDOWS_TOOLS {
        if raw_name == zh || raw_name == en_name {
            return if en { en_name } else { zh };
        }
    }
    raw_name
}

/// 按当前界面语言返回内置系统工具展示名（切换语言后无需重新扫描即可即时生效）
pub fn builtin_tool_display_name(raw_name: &str) -> &str {
    builtin_tool_display_name_for(raw_name, is_en())
}

/// 若为内置系统工具，返回其另一种语言的别名（供搜索框支持中英文双语双向检索）
pub fn builtin_tool_alt_name(raw_name: &str) -> Option<&'static str> {
    for &(zh, en_name) in BUILTIN_WINDOWS_TOOLS {
        if raw_name == zh {
            return Some(en_name);
        }
        if raw_name == en_name {
            return Some(zh);
        }
    }
    None
}

/// 从中文端口检测详情中提取虚拟机实际监听端口号（供英文展示实时还原）
fn extract_actual_port_from_detail(detail: &str, fallback: u16) -> u16 {
    if let Some(pos) = detail.find("端口为 ") {
        let rest = &detail[pos + "端口为 ".len()..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(p) = digits.parse::<u16>() {
            return p;
        }
    }
    fallback
}

/// 按指定语言本地化 7 项环境检测卡片的标题与详情（切换语言后无需重新检测即可实时生效）
pub fn localize_health_item_for<'a>(
    item: &'a HealthItem,
    rdp_port: u16,
    en: bool,
) -> (Cow<'a, str>, Cow<'a, str>) {
    if !en {
        return (Cow::Borrowed(&item.title), Cow::Borrowed(&item.detail));
    }
    let ok = item.level == "ok";
    match item.key.as_str() {
        "os" => {
            let title = Cow::Borrowed("Windows Edition Compatibility");
            let prod = item
                .detail
                .split("：")
                .next()
                .unwrap_or(&item.detail)
                .split("（")
                .next()
                .unwrap_or(&item.detail)
                .trim();
            let detail = if ok {
                Cow::Owned(format!("{} (RemoteApp supported)", prod))
            } else {
                Cow::Owned(format!(
                    "{}: Home edition does not support RDP server by default (Pro/Enterprise required)",
                    prod
                ))
            };
            (title, detail)
        }
        "uac" => (
            Cow::Borrowed("Administrator Elevation (UAC)"),
            Cow::Borrowed(if ok {
                "Elevated administrator token active; registry and firewall changes are allowed"
            } else {
                "Restricted by UAC token filtering; cannot auto-fix or add apps. Use the built-in Administrator account or enable LocalAccountTokenFilterPolicy=1 in the VM."
            }),
        ),
        "rdp" => (
            Cow::Borrowed("Remote Desktop (RDP) Enabled"),
            Cow::Borrowed(if ok {
                "Remote Desktop is enabled (fDenyTSConnections = 0)"
            } else {
                "Remote Desktop is disabled (fDenyTSConnections != 0)"
            }),
        ),
        "port" => {
            let actual = extract_actual_port_from_detail(&item.detail, rdp_port);
            let title = Cow::Owned(format!("RDP Listening Port Match ({})", rdp_port));
            let detail = if ok {
                Cow::Owned(format!(
                    "Guest RDP-Tcp listens on port {}, matching host settings",
                    actual
                ))
            } else {
                Cow::Owned(format!(
                    "Guest currently listens on port {}, while host is set to {}; click Auto-Fix to sync and restart TermService",
                    actual, rdp_port
                ))
            };
            (title, detail)
        }
        "svc" => (
            Cow::Borrowed("TermService Status"),
            Cow::Borrowed(if ok {
                "Remote Desktop Services (TermService) is running"
            } else {
                "TermService is not running and cannot accept remote connections"
            }),
        ),
        "reg" => (
            Cow::Borrowed("RemoteApp AllowList Registry"),
            Cow::Borrowed(if ok {
                r"TSAppAllowList\Applications is initialized and enabled"
            } else {
                "Not initialized or allow-list is disabled; click Auto-Fix to configure automatically"
            }),
        ),
        "fw" => (
            Cow::Owned(format!("Firewall Inbound TCP {} Rule", rdp_port)),
            Cow::Owned(if ok {
                format!("Active inbound allow rule detected for TCP port {}", rdp_port)
            } else {
                format!(
                    "No active inbound allow rule found for TCP port {}; click Auto-Fix to add one",
                    rdp_port
                )
            }),
        ),
        _ => (Cow::Borrowed(&item.title), Cow::Borrowed(&item.detail)),
    }
}

/// 按当前界面语言本地化 7 项环境检测卡片
pub fn localize_health_item<'a>(
    item: &'a HealthItem,
    rdp_port: u16,
) -> (Cow<'a, str>, Cow<'a, str>) {
    localize_health_item_for(item, rdp_port, is_en())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_lcid_resolution_and_display_helpers() {
        // 0x0804 = zh-CN, 0x0404 = zh-TW, 0x0409 = en-US, 0x0411 = ja-JP
        assert_eq!(resolve_lang_from_lcid(0x0804), ResolvedLanguage::ZhCn);
        assert_eq!(resolve_lang_from_lcid(0x0404), ResolvedLanguage::ZhCn);
        assert_eq!(resolve_lang_from_lcid(0x0409), ResolvedLanguage::EnUs);
        assert_eq!(resolve_lang_from_lcid(0x0411), ResolvedLanguage::EnUs);

        assert_eq!(resolve_language(AppLanguage::ZhCn), ResolvedLanguage::ZhCn);
        assert_eq!(resolve_language(AppLanguage::EnUs), ResolvedLanguage::EnUs);

        // 不修改进程全局 ACTIVE_LANG，避免与并发执行的其它单测竞争
        let text = tr("设置", "Settings");
        assert!(text == "设置" || text == "Settings");
    }

    #[test]
    fn test_builtin_tool_and_health_localization() {
        assert_eq!(
            builtin_tool_display_name_for("文件资源管理器 (此电脑)", true),
            "File Explorer (This PC)"
        );
        assert_eq!(builtin_tool_display_name_for("记事本", true), "Notepad");
        assert_eq!(builtin_tool_display_name_for("Notepad", false), "记事本");
        assert_eq!(builtin_tool_display_name_for("QQ", true), "QQ");
        assert_eq!(builtin_tool_alt_name("任务管理器"), Some("Task Manager"));
        assert_eq!(builtin_tool_alt_name("Calculator"), Some("计算器"));
        assert_eq!(builtin_tool_alt_name("WeChat"), None);

        let os_item = HealthItem {
            key: "os".into(),
            title: "Windows 版本兼容性".into(),
            level: "ok".into(),
            detail: "Windows 11 Pro (Build 22631)（支持 RemoteApp）".into(),
        };
        let (os_t, os_d) = localize_health_item_for(&os_item, 3389, true);
        assert_eq!(os_t, "Windows Edition Compatibility");
        assert_eq!(os_d, "Windows 11 Pro (Build 22631) (RemoteApp supported)");

        let port_item = HealthItem {
            key: "port".into(),
            title: "RDP 监听端口一致性 (3390)".into(),
            level: "fail".into(),
            detail: "虚拟机当前监听端口为 3389，但宿主机设置为 3390；点击一键修复可自动同步并重启服务".into(),
        };
        let (pt, pd) = localize_health_item_for(&port_item, 3390, true);
        assert_eq!(pt, "RDP Listening Port Match (3390)");
        assert!(pd.contains("3389") && pd.contains("3390"));
    }
}
