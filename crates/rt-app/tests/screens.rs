use eframe::egui::Theme;
use egui_kittest::{Harness, SnapshotResults};
use remotarium_app::{App, screens::shell::Screen};

#[test]
fn main_screens_match_their_snapshots() {
    let mut results = SnapshotResults::new();
    for (theme, mode) in [(Theme::Dark, "dark"), (Theme::Light, "light")] {
        for (screen, name) in [
            (Screen::Files, "files"),
            (Screen::Remotes, "add_remote"),
            (Screen::Transfers, "transfers"),
        ] {
            let mut harness = Harness::builder()
                .with_size([1280.0, 800.0])
                .with_theme(theme)
                .allow_missing_glyphs()
                .build_eframe(|cc| {
                    let mut app = App::new(&cc.egui_ctx);
                    app.screen = screen;
                    app
                });
            harness.run_steps(4);
            results.add(harness.try_snapshot(format!("{name}_{mode}")));
        }
    }
}
