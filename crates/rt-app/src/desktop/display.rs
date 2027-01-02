//! How Linux shows our windows. With Wayland no program can say where a window goes, that it stays
//! below the others, hide it, or make it larger later. The widget and the icon in the top bar need
//! all of that. X11 can do it, and desktops with Wayland understand that, too.
use std::sync::atomic::{AtomicBool, Ordering};

static LIMITED: AtomicBool = AtomicBool::new(false);

/// Whether this desktop only has Wayland, so that the widget can't be placed.
pub fn is_limited() -> bool {
    LIMITED.load(Ordering::Relaxed)
}

#[cfg(target_os = "linux")]
pub fn choose(options: &mut eframe::NativeOptions) {
    use eframe::wgpu::PresentMode;
    use winit::platform::x11::EventLoopBuilderExtX11;
    let has = |name| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    if !has("WAYLAND_DISPLAY") {
        return;
    }
    if std::env::var("DISPLAY").is_ok_and(|d| answers(&d)) {
        options.event_loop_builder = Some(Box::new(|b| {
            b.with_x11();
        }));
        return;
    }
    LIMITED.store(true, Ordering::Relaxed);
    // Waiting for the screen can take seconds there while nothing else moves, and a click is then
    // none any more. Wayland itself tells us when to draw, so this does not draw more often.
    options.wgpu_options.surface.present_mode = PresentMode::AutoNoVsync;
}

/// Whether there is an X server at `:0` or the like. Without one the program would not start.
#[cfg(target_os = "linux")]
fn answers(display: &str) -> bool {
    let number = display.strip_prefix(':').unwrap_or_default();
    let number = number.split('.').next().unwrap_or_default();
    let socket = format!("/tmp/.X11-unix/X{number}");
    !number.is_empty() && std::os::unix::net::UnixStream::connect(socket).is_ok()
}
