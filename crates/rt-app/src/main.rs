#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui::{IconData, ViewportBuilder};
use remotarium_app::{
    App,
    desktop::{
        instance::{Claim, claim},
        tray::picture,
    },
    screens::frame,
};
use rt_core::paths;

fn main() -> eframe::Result {
    let paths = match paths::find() {
        Ok(p) => p,
        Err(e) => {
            say(&format!("Remotarium could not create its data folder: {e}"));
            return Ok(());
        }
    };
    let instance = match claim(&paths.data) {
        Ok(Claim::First(i)) => Some(i),
        Ok(Claim::Second { shown }) => {
            if !shown {
                say("Remotarium is already running, but does not answer.");
            }
            return Ok(());
        }
        // Better to run without this than not at all.
        Err(_) => None,
    };
    let hidden = std::env::args().skip(1).any(|a| a == "--hidden");
    let icon = IconData {
        rgba: picture(64),
        width: 64,
        height: 64,
    };
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title("Remotarium")
            .with_icon(icon)
            .with_decorations(!frame::OWN)
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([900.0, 560.0]),
        ..Default::default()
    };
    eframe::run_native(
        "remotarium",
        options,
        Box::new(move |cc| Ok(Box::new(App::new(&cc.egui_ctx, paths, instance, hidden)?))),
    )
}

fn say(text: &str) {
    rfd::MessageDialog::new()
        .set_title("Remotarium")
        .set_description(text)
        .show();
}
