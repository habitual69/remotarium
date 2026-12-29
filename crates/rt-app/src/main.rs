#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui::{IconData, ViewportBuilder};
use remotarium_app::{
    App, canvas,
    desktop::{
        instance::{Claim, claim},
        tray::picture,
    },
    peek::worker,
    screens::frame,
};
use rt_core::paths;

/// Limits the memory of the helper that reads files for the preview, and nothing else.
#[global_allocator]
static MEMORY: worker::Limited = worker::Limited;

fn main() -> eframe::Result {
    if worker::serve() {
        return Ok(());
    }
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
    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title("Remotarium")
            .with_icon(icon)
            .with_decorations(!frame::OWN)
            .with_active(!hidden)
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([900.0, 560.0]),
        ..Default::default()
    };
    // Without this, Windows has no see-through windows and no blur for the desktop widget.
    #[cfg(windows)]
    {
        options.viewport.transparent = Some(true);
        options.wgpu_options.present_above_child_windows = true;
    }
    eframe::run_native(
        "remotarium",
        options,
        Box::new(move |cc| {
            canvas::install(&cc.egui_ctx, cc.wgpu_render_state.as_ref());
            let mut app = App::new(&cc.egui_ctx, paths, instance, hidden)?;
            app.state.widget.clear = can_be_clear(cc);
            Ok(Box::new(app))
        }),
    )
}

/// Whether windows can be see-through. On Windows only one way of drawing can do it.
fn can_be_clear(cc: &eframe::CreationContext) -> bool {
    let info = cc.wgpu_render_state.as_ref();
    let name = info.map(|r| r.adapter.get_info().backend.to_string());
    !cfg!(windows) || name.is_some_and(|n| n == "dx12")
}

fn say(text: &str) {
    rfd::MessageDialog::new()
        .set_title("Remotarium")
        .set_description(text)
        .show();
}
