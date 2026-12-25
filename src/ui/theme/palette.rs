use crate::i18n::tr;
use crate::model::VmRunState;
use egui::Color32;

/// Command · 深邃曜石命令舱设计系统色板
pub struct CmdPalette;

impl CmdPalette {
    // 背景层级（带微妙冷蓝底色的曜石深渊）
    pub const RAIL: Color32 = Color32::from_rgb(11, 13, 18); // #0B0D12 极深左侧导航轨/底栏
    pub const CANVAS: Color32 = Color32::from_rgb(17, 20, 27); // #11141B 主工作台画布
    pub const SURFACE: Color32 = Color32::from_rgb(23, 27, 36); // #171B24 浮层卡片/检视栏/命令条
    pub const SURFACE_BTN: Color32 = Color32::from_rgb(26, 31, 42); // 次按钮默认底
    pub const SURFACE_HOVER: Color32 = Color32::from_rgb(30, 36, 48); // #1E2430 悬停态
    pub const SURFACE_FOCUS: Color32 = Color32::from_rgb(29, 36, 59); // #1D243B 键盘焦点/选中行
    pub const INPUT: Color32 = Color32::from_rgb(13, 16, 23); // #0D1017 输入框槽底
    pub const DISABLED_SURFACE: Color32 = Color32::from_rgb(20, 23, 31); // 禁用态卡片/按钮底
    pub(super) const KBD_BG: Color32 = Color32::from_rgb(20, 24, 34); // 快捷键键帽底
    pub(super) const PRIMARY_DISABLED: Color32 = Color32::from_rgb(30, 34, 46); // 禁用态主按钮底
    // 注意：egui 内部使用 sRGB 伽马空间的预乘 Alpha，白色 6/255 透明度的精确预乘值为 (42, 42, 42, 6)
    pub const ROW_HOVER_TINT: Color32 = Color32::from_rgba_premultiplied(42, 42, 42, 6);

    // 微光描边
    pub const BORDER: Color32 = Color32::from_rgb(33, 39, 52); // 细腻微光分隔边
    pub const BORDER_STRONG: Color32 = Color32::from_rgb(51, 59, 77); // 悬停/强调结构边
    // 白色 16/255 透明度的精确 sRGB 预乘值为 (71, 71, 71, 16)
    pub const HAIRLINE_TOP: Color32 = Color32::from_rgba_premultiplied(71, 71, 71, 16);

    // 文字阶梯
    pub const TEXT_1: Color32 = Color32::from_rgb(243, 244, 246); // #F3F4F6 冷白主字
    pub const TEXT_2: Color32 = Color32::from_rgb(156, 163, 175); // #9CA3AF 银灰次字
    pub const TEXT_3: Color32 = Color32::from_rgb(94, 103, 122); // #5E677A 暗钢灰弱提示
    pub const TEXT_HINT: Color32 = Color32::from_rgb(82, 91, 110); // #525B6E 输入框占位提示

    // 品牌电光靛紫
    pub const ACCENT: Color32 = Color32::from_rgb(110, 123, 242); // #6E7BF2 主强调色
    pub const ACCENT_HOVER: Color32 = Color32::from_rgb(129, 140, 248); // #818CF8 悬停态
    pub const ACCENT_FILL: Color32 = Color32::from_rgb(79, 91, 213); // #4F5BD5 主实心按钮底
    pub(super) const ACCENT_PRESSED: Color32 = Color32::from_rgb(68, 79, 196); // 主按钮按下底
    pub const ACCENT_SOFT: Color32 = Color32::from_rgb(28, 34, 58); // 淡靛紫胶囊底

    // 语义微光色
    pub const GREEN: Color32 = Color32::from_rgb(52, 211, 153); // #34D399 翡翠运行绿
    pub const GREEN_SOFT: Color32 = Color32::from_rgb(18, 45, 38);
    pub const AMBER: Color32 = Color32::from_rgb(251, 191, 36); // #FBBF24 暖金挂起/警告
    pub const AMBER_SOFT: Color32 = Color32::from_rgb(50, 39, 18);
    pub const RED: Color32 = Color32::from_rgb(248, 113, 113); // #F87171 绯红危险/异常
    pub const RED_SOFT: Color32 = Color32::from_rgb(54, 24, 28);
    pub(super) const RED_SOFT_HOVER: Color32 = Color32::from_rgb(66, 26, 30);
    pub(super) const RED_FILL: Color32 = Color32::from_rgb(185, 48, 54);
    pub(super) const RED_FILL_HOVER: Color32 = Color32::from_rgb(210, 58, 64);
    pub(super) const RED_DISABLED: Color32 = Color32::from_rgb(24, 24, 30);
}

/// 跨模块共享的底部状态栏与日志抽屉默认高度（实时拖拽高度另存入 `app.log_drawer_height`）
pub const BOTTOM_STATUS_BAR_HEIGHT: f32 = 28.0;
pub const LOG_DRAWER_DEFAULT_HEIGHT: f32 = 164.0;

/// 线性混合两个 RGB 颜色（`t` 为 `a` 的权重，范围 `0.0..=1.0`）
#[inline]
pub(super) fn blend_color32(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| -> u8 {
        ((x as f32) * t + (y as f32) * (1.0 - t)).clamp(0.0, 255.0) as u8
    };
    Color32::from_rgb(mix(a.r(), b.r()), mix(a.g(), b.g()), mix(a.b(), b.b()))
}

/// 语义状态微光色（翡翠/暖金/暗灰/绯红）
pub fn state_colors(state: VmRunState) -> (Color32, Color32) {
    match state {
        VmRunState::Running => (CmdPalette::GREEN, CmdPalette::GREEN_SOFT),
        VmRunState::Suspended => (CmdPalette::AMBER, CmdPalette::AMBER_SOFT),
        VmRunState::Missing => (CmdPalette::RED, CmdPalette::RED_SOFT),
        VmRunState::Stopped => (CmdPalette::TEXT_3, Color32::from_rgb(28, 32, 42)),
    }
}

/// 统一环境体检级别文案与配色
pub fn health_level_style(level: &str) -> (&'static str, Color32, Color32) {
    match level {
        "ok" => (tr("正常", "OK"), CmdPalette::GREEN, CmdPalette::GREEN_SOFT),
        "warn" => (tr("注意", "Warn"), CmdPalette::AMBER, CmdPalette::AMBER_SOFT),
        _ => (tr("异常", "Issue"), CmdPalette::RED, CmdPalette::RED_SOFT),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_translucent_palette_constants_are_properly_premultiplied() {
        assert_eq!(
            CmdPalette::ROW_HOVER_TINT,
            Color32::from_rgba_unmultiplied(255, 255, 255, 6)
        );
        assert_eq!(
            CmdPalette::HAIRLINE_TOP,
            Color32::from_rgba_unmultiplied(255, 255, 255, 16)
        );
        assert_eq!(health_level_style("warn").0, tr("注意", "Warn"));
    }
}
