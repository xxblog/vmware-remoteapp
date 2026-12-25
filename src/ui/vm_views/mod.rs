mod discover;
mod health;
mod settings;

pub use discover::ui_vm_discover;
pub use health::ui_vm_health;
pub use settings::ui_vm_settings;

use crate::ui::theme::{primary_btn, secondary_btn, CmdIcon, CmdPalette};
use eframe::egui;

/// 共享居中加载态 / 空状态引导占位（供软件扫描与环境体检子视图复用）
pub(super) fn ui_centered_status_placeholder(
    ui: &mut egui::Ui,
    top_space: f32,
    busy: bool,
    busy_text: &str,
    idle_text: &str,
    btn_icon: CmdIcon,
    btn_label: &str,
    btn_primary: bool,
) -> bool {
    let mut clicked = false;
    ui.add_space(top_space);
    ui.vertical_centered(|ui| {
        if busy {
            ui.add(egui::Spinner::new().size(20.0).color(CmdPalette::ACCENT));
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new(busy_text)
                    .size(12.5)
                    .color(CmdPalette::TEXT_2),
            );
        } else {
            ui.label(
                egui::RichText::new(idle_text)
                    .size(13.0)
                    .color(CmdPalette::TEXT_2),
            );
            ui.add_space(10.0);
            let resp = if btn_primary {
                primary_btn(ui, Some(btn_icon), btn_label, true, false)
            } else {
                secondary_btn(ui, Some(btn_icon), btn_label, true, false)
            };
            if resp.clicked() {
                clicked = true;
            }
        }
    });
    clicked
}
