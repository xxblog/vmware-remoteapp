use super::palette::CmdPalette;
use std::path::Path;

/// 输入框占位提示文本（低调暗钢灰，避免与已输入的亮白正文混淆）
pub fn hint_text(text: &str) -> egui::RichText {
    egui::RichText::new(text).color(CmdPalette::TEXT_HINT)
}

/// 提取可执行文件短文件名（零堆分配返回借用切片）
pub fn short_exe_name(path: &str) -> &str {
    Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("RemoteApp")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::tr;
    use crate::model::VmRunState;
    use crate::ui::theme::icons::{app_placeholder_spec, generate_window_icon};
    use crate::ui::theme::palette::{blend_color32, health_level_style, state_colors};
    use crate::ui::theme::widgets::shimmer_segment_rect;
    use egui::{Color32, Pos2, Rect};

    #[test]
    fn test_theme_pure_helpers() {
        assert_eq!(short_exe_name(r"C:\Program Files\App\Code.exe"), "Code.exe");
        assert_eq!(short_exe_name(""), "RemoteApp");

        assert_eq!(state_colors(VmRunState::Running).0, CmdPalette::GREEN);
        assert_eq!(state_colors(VmRunState::Missing).0, CmdPalette::RED);
        assert_eq!(health_level_style("ok").0, tr("正常", "OK"));
        assert_eq!(health_level_style("warn").0, tr("注意", "Warn"));
        assert_eq!(health_level_style("fail").0, tr("异常", "Issue"));

        let mid = blend_color32(Color32::from_rgb(100, 200, 0), Color32::from_rgb(0, 0, 100), 0.5);
        assert_eq!(mid, Color32::from_rgb(50, 100, 50));

        let (ch, _, _) = app_placeholder_spec("  wechat");
        assert_eq!(ch, "W");
        let (ch_empty, _, _) = app_placeholder_spec("   ");
        assert_eq!(ch_empty, "A");

        let bar = Rect::from_min_max(Pos2::new(10.0, 0.0), Pos2::new(210.0, 4.0));
        let seg = shimmer_segment_rect(bar, 0.5);
        assert!(seg.min.x >= bar.min.x && seg.max.x <= bar.max.x);
        assert!(seg.width() > 1.0);

        let icon = generate_window_icon();
        assert_eq!((icon.width, icon.height, icon.rgba.len()), (32, 32, 32 * 32 * 4));
        assert!(icon.rgba.iter().any(|&b| b != 0));
    }
}
