//! App settings.
use super::setup::pick_rclone;
use crate::{
    state::State,
    theme::{Tokens, semibold},
};
use eframe::egui::{Frame, Margin, RichText, ThemePreference, Ui};

pub const THEME_KEY: &str = "theme";

pub fn theme_from(name: Option<&str>) -> ThemePreference {
    match name {
        Some("light") => ThemePreference::Light,
        Some("dark") => ThemePreference::Dark,
        _ => ThemePreference::System,
    }
}

pub fn show(ui: &mut Ui, s: &mut State) {
    let t = Tokens::of(ui);
    Frame::new()
        .inner_margin(Margin::symmetric(24, 18))
        .show(ui, |ui| {
            ui.heading("Settings");
            ui.add_space(12.0);
            ui.label(RichText::new("Appearance").font(semibold(14.0)));
            let now = ui.ctx().options(|o| o.theme_preference);
            ui.horizontal(|ui| {
                for (choice, text, key) in [
                    (ThemePreference::System, "Same as system", "system"),
                    (ThemePreference::Light, "Light", "light"),
                    (ThemePreference::Dark, "Dark", "dark"),
                ] {
                    if ui.radio(now == choice, text).clicked() {
                        ui.ctx().set_theme(choice);
                        if let Err(e) = s.store.set_setting(THEME_KEY, Some(key)) {
                            s.notify(e.to_string());
                        }
                    }
                }
            });
            ui.add_space(16.0);
            ui.label(RichText::new("rclone").font(semibold(14.0)));
            let Some(core) = s.core() else { return };
            let path = core.rclone.binary.display().to_string();
            ui.label(if path == "rclone" {
                "Using the copy found on your system PATH.".into()
            } else {
                format!("Using {path}")
            });
            let busy = s.is_busy();
            let custom = s.rclone_setting().is_some();
            ui.horizontal(|ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    if ui.button("Choose another…").clicked() {
                        pick_rclone(s);
                    }
                    if custom && ui.button("Find it automatically").clicked() {
                        s.use_rclone(None);
                    }
                });
            });
            if busy {
                ui.label(
                    RichText::new(
                        "Wait for transfers and other changes to finish before changing this.",
                    )
                    .color(t.muted),
                );
            }
            ui.add_space(16.0);
            ui.label(RichText::new("Backups").font(semibold(14.0)));
            ui.label(format!(
                "Your rclone settings are copied to {} before Remotarium first changes them.",
                s.data.join("backups").display()
            ));
        });
}
