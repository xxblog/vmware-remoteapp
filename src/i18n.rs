use crate::model::RdpPreset;
use crate::win_api;
use serde::{Deserialize, Serialize};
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

/// 返回内置预设在当前语言下的展示名称（若用户重命名过则尊重自定义名称）
pub fn preset_display_name(preset: &RdpPreset) -> &str {
    match preset.id.as_str() {
        "balanced" if preset.name == "均衡日常" || preset.name == "Balanced" => {
            tr("均衡日常", "Balanced")
        }
        "hidpi" if preset.name == "4K 极清" || preset.name == "4K Ultra Sharp" => {
            tr("4K 极清", "4K Ultra Sharp")
        }
        "full_io" if preset.name == "办公外设协作" || preset.name == "Office Peripherals" => {
            tr("办公外设协作", "Office Peripherals")
        }
        "win7_fast"
            if preset.name == "Win7 / 极速轻量" || preset.name == "Win7 / Lightweight" =>
        {
            tr("Win7 / 极速轻量", "Win7 / Lightweight")
        }
        _ => &preset.name,
    }
}

/// 返回内置预设在当前语言下的展示说明（若用户修改过说明则尊重自定义说明）
pub fn preset_display_summary(preset: &RdpPreset) -> &str {
    match preset.id.as_str() {
        "balanced"
            if preset.summary == "日常推荐：默认不共享本地磁盘，兼顾清晰度与流畅度" =>
        {
            tr(
                "日常推荐：默认不共享本地磁盘，兼顾清晰度与流畅度",
                "Recommended daily profile: local drives off by default, balancing clarity and smoothness",
            )
        }
        "hidpi"
            if preset.summary
                == "无压缩真彩画质 + 字体平滑 + 视频加速，默认不共享本地磁盘" =>
        {
            tr(
                "无压缩真彩画质 + 字体平滑 + 视频加速，默认不共享本地磁盘",
                "Uncompressed 32-bit color, font smoothing & video acceleration; local drives off by default",
            )
        }
        "full_io"
            if preset.summary
                == "可信办公环境：同时开启本地磁盘、打印机与麦克风（可改仅共享指定盘符）" =>
        {
            tr(
                "可信办公环境：同时开启本地磁盘、打印机与麦克风（可改仅共享指定盘符）",
                "Trusted office setup: redirects local drives, printers & mic (can restrict to specific letters)",
            )
        }
        "win7_fast"
            if preset.summary
                == "零外设透传、低带宽强压缩、16 位色与 Win7 兼容跳过，最省内存与 CPU 资源" =>
        {
            tr(
                "零外设透传、低带宽强压缩、16 位色与 Win7 兼容跳过，最省内存与 CPU 资源",
                "No device redirection, strong compression, 16-bit color & Win7 compat bypass for minimal overhead",
            )
        }
        _ => &preset.summary,
    }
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
}
