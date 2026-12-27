//! The icon near the clock. Linux has none yet: it would need GTK.
use crate::{backend::Tasks, state::State};

/// The app's picture: two panes on a rounded tile. `size` pixels wide, as RGBA.
pub fn picture(size: u32) -> Vec<u8> {
    const TILE: [f32; 3] = [38.0, 166.0, 146.0];
    const PANE: [f32; 3] = [240.0, 250.0, 248.0];
    // Distance to a rounded box, in parts of the whole. Negative inside.
    let round = |x: f32, y: f32, cx: f32, cy: f32, w: f32, h: f32, r: f32| {
        let (dx, dy) = ((x - cx).abs() - w + r, (y - cy).abs() - h + r);
        dx.max(dy).min(0.0) + dx.max(0.0).hypot(dy.max(0.0)) - r
    };
    let n = size as f32;
    let cover = |distance: f32| (0.5 - distance * n).clamp(0.0, 1.0);
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for py in 0..size {
        for px in 0..size {
            let (x, y) = ((px as f32 + 0.5) / n, (py as f32 + 0.5) / n);
            let tile = cover(round(x, y, 0.5, 0.5, 0.48, 0.48, 0.2));
            let left = round(x, y, 0.32, 0.5, 0.12, 0.26, 0.05);
            let right = round(x, y, 0.68, 0.5, 0.12, 0.26, 0.05);
            // The left pane is the one being read, so it is solid; the right one is open.
            let pane = cover(left).max(cover(right) - cover(right + 0.075));
            let mix = |i: usize| (TILE[i] + (PANE[i] - TILE[i]) * pane) as u8;
            out.extend([mix(0), mix(1), mix(2), (tile * 255.0) as u8]);
        }
    }
    out
}

#[cfg(any(windows, target_os = "macos"))]
mod system {
    use super::*;
    use std::sync::Arc;
    use tray_icon::{
        Icon, MouseButton, TrayIcon, TrayIconBuilder, TrayIconEvent,
        menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem},
    };

    pub struct Tray {
        icon: TrayIcon,
        pause: CheckMenuItem,
        widget: CheckMenuItem,
        shown: String,
    }

    impl Tray {
        /// Must run on the main thread.
        pub fn new(tasks: &Tasks) -> Option<Self> {
            let open = MenuItem::new("Open Remotarium", true, None);
            let pause = CheckMenuItem::new("Pause waiting transfers", true, false, None);
            let widget = CheckMenuItem::new("Show desktop widget", true, false, None);
            let quit = MenuItem::new("Quit", true, None);
            let line = PredefinedMenuItem::separator();
            let menu = Menu::with_items(&[&open, &widget, &pause, &line, &quit]).ok()?;

            let (open, hold, quit) = (open.into_id(), pause.id().clone(), quit.into_id());
            let card = widget.id().clone();
            let to = tasks.clone();
            MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
                if e.id == open {
                    to.send(State::show_window);
                } else if e.id == hold {
                    to.send(State::toggle_queue);
                } else if e.id == card {
                    to.send(State::toggle_widget);
                } else if e.id == quit {
                    to.send(State::ask_quit);
                }
            })));
            let to = tasks.clone();
            TrayIconEvent::set_event_handler(Some(move |e| {
                let left = MouseButton::Left;
                match e {
                    // A Mac opens the menu with this button instead.
                    TrayIconEvent::DoubleClick { button, .. }
                    | TrayIconEvent::Click { button, .. }
                        if button == left && cfg!(windows) =>
                    {
                        to.send(State::show_window);
                    }
                    _ => {}
                }
            }));

            let picture = Icon::from_rgba(picture(32), 32, 32).ok()?;
            let icon = TrayIconBuilder::new()
                .with_menu(Box::new(menu))
                .with_menu_on_left_click(cfg!(target_os = "macos"))
                .with_tooltip("Remotarium")
                .with_icon(picture)
                .build();
            Some(Self {
                icon: icon.ok()?,
                pause,
                widget,
                shown: String::new(),
            })
        }

        /// Called on every frame, so it does nothing if nothing changed.
        pub fn update(&mut self, s: &State) {
            let paused = s.core().is_some_and(|c| c.jobs.is_paused());
            if self.pause.is_checked() != paused {
                self.pause.set_checked(paused);
            }
            let on = s.widget.options.on;
            if self.widget.is_checked() != on {
                self.widget.set_checked(on);
            }
            let text = s.summary();
            if text != self.shown {
                let _ = self.icon.set_tooltip(Some(&text));
                self.shown = text;
            }
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod system {
    use super::*;

    pub struct Tray;

    impl Tray {
        pub fn new(_: &Tasks) -> Option<Self> {
            None
        }
        pub fn update(&mut self, _: &State) {}
    }
}

pub use system::Tray;

#[cfg(test)]
mod tests {
    #[test]
    fn picture_has_clear_corners_and_a_solid_middle() {
        let p = super::picture(32);
        assert_eq!(p.len(), 32 * 32 * 4);
        let alpha = |x: usize, y: usize| p[(y * 32 + x) * 4 + 3];
        assert_eq!((alpha(0, 0), alpha(31, 31)), (0, 0));
        assert_eq!((alpha(16, 16), alpha(2, 16)), (255, 255));
    }
}
