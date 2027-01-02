//! Our own window frame: title, buttons and edges, instead of the system's.
use crate::{
    desktop::tray::picture,
    motion::fade,
    theme::{Tokens, display, regular},
};
use eframe::egui::{
    self, Align2, Color32, ColorImage, Context, CursorIcon, Frame, Id, Panel, PointerButton, Pos2,
    Rect, ResizeDirection, Sense, TextureHandle, Ui, UiBuilder, ViewportCommand,
    os::OperatingSystem, pos2, vec2,
};
use egui_phosphor::regular as icon;

/// On a Mac the system's own title bar is what people expect.
pub const OWN: bool = !cfg!(target_os = "macos");

/// The same for the computer that shows the window.
fn is_own(ctx: &Context) -> bool {
    ctx.os() != OperatingSystem::Mac
}

/// Width of the window's buttons.
const BUTTON: f32 = 36.0;
pub const HEIGHT: f32 = 62.0;
/// How close to an edge the pointer changes the window's size.
const EDGE: f32 = 5.0;
const CORNER: f32 = 14.0;

/// The app's picture, drawn into `rect`.
pub fn logo(ui: &Ui, rect: Rect) {
    let id = Id::unique("logo");
    let known = ui.data(|d| d.get_temp::<TextureHandle>(id));
    let texture = known.unwrap_or_else(|| {
        let image = ColorImage::from_rgba_unmultiplied([64, 64], &picture(64));
        let new = ui.ctx().load_texture("logo", image, Default::default());
        ui.data_mut(|d| d.insert_temp(id, new.clone()));
        new
    });
    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    ui.painter()
        .image(texture.id(), rect, whole, Color32::WHITE);
}

/// Lets people move the window here. `behind` a dialog nothing gets the pointer, but a window
/// can still be moved.
pub fn grip(ui: &Ui, rect: Rect, name: &str, behind: bool) {
    if !is_own(ui.ctx()) {
        return;
    }
    let max = is_maximized(ui);
    // The very top changes the size of a window that is not maximized.
    let mut grip = rect;
    grip.min.y += if max { 0.0 } else { EDGE };
    let bar = ui.interact(grip, Id::unique(("grip", name)), Sense::click_and_drag());
    let left = PointerButton::Primary;
    let (inside, pressed, twice) = ui.input(|i| {
        let p = &i.pointer;
        let start = p.press_origin().or(p.interact_pos());
        let inside = behind && start.is_some_and(|p| grip.contains(p));
        (inside, p.primary_pressed(), p.button_double_clicked(left))
    });
    if bar.drag_started_by(left) || inside && pressed {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
    if bar.double_clicked() || inside && twice {
        ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!max));
    }
}

fn is_maximized(ui: &Ui) -> bool {
    ui.input(|i| i.viewport().maximized.unwrap_or(false))
}

/// The top of the window: what `add` draws, and the window's own buttons at the right.
pub fn title_bar(ui: &mut Ui, behind: bool, add: impl FnOnce(&mut Ui)) {
    Panel::top("title_bar")
        .exact_size(HEIGHT)
        .resizable(false)
        .show_separator_line(false)
        .frame(Frame::new())
        .show(ui, |ui| {
            let mut rect = ui.max_rect();
            let own = is_own(ui.ctx());
            if own {
                rect.max.x -= 3.0 * BUTTON + 10.0;
            }
            grip(ui, rect, "title", behind);
            ui.scope_builder(UiBuilder::new().max_rect(rect), add);
            if own {
                buttons(ui, behind);
            }
        });
}

/// Where the window's own buttons are, if it has any.
pub fn corner(ctx: &egui::Context) -> Option<Rect> {
    let size = egui::vec2(3.0 * BUTTON + 10.0, HEIGHT);
    let whole = ctx.content_rect();
    is_own(ctx).then(|| Rect::from_min_size(whole.right_top() - egui::vec2(size.x, 0.0), size))
}

fn buttons(ui: &mut Ui, behind: bool) {
    let t = Tokens::of(ui);
    let (band, max) = (ui.max_rect(), is_maximized(ui));
    let (glyph, size) = if max {
        (icon::COPY_SIMPLE, "Restore the window")
    } else {
        (icon::SQUARE, "Maximize")
    };
    let clicked = ui.input(|i| {
        let at = i.pointer.press_origin().or(i.pointer.interact_pos());
        at.filter(|_| behind && i.pointer.primary_clicked())
    });
    for (i, glyph, label, command) in [
        (0.0, icon::X, "Close window", ViewportCommand::Close),
        (1.0, glyph, size, ViewportCommand::Maximized(!max)),
        (
            2.0,
            icon::MINUS,
            "Minimize",
            ViewportCommand::Minimized(true),
        ),
    ] {
        let right = band.right() - 10.0 - i * BUTTON;
        // Up to the top edge, where a maximized window is easiest to hit.
        let rect = Rect::from_x_y_ranges(right - BUTTON..=right, band.y_range());
        let r = ui.interact(rect, Id::unique(label), Sense::click());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
        let over = fade(ui.ctx(), r.id.with("over"), r.hovered() || r.has_focus());
        let (fill, color) = match i == 0.0 {
            true => (Color32::from_rgb(0xD6, 0x3B, 0x2E), Color32::WHITE),
            false => (t.raised, t.text),
        };
        let (fill, color) = (
            fill.gamma_multiply(over),
            t.muted.lerp_to_gamma(color, over),
        );
        let center = rect.center();
        ui.painter().circle_filled(center, 15.0, fill);
        let middle = Align2::CENTER_CENTER;
        ui.painter()
            .text(center, middle, glyph, regular(14.0), color);
        if r.clicked() || clicked.is_some_and(|p| rect.contains(p)) {
            ui.ctx().send_viewport_cmd(command);
        }
    }
}

/// The app's name, before there is anything else to show. `on` is the computer, if that is not
/// the one with this window. Returns where the text ends.
pub fn name(ui: &mut Ui, on: Option<&str>) -> f32 {
    let t = Tokens::of(ui);
    let rect = ui.max_rect();
    let at = Rect::from_center_size(pos2(rect.left() + 34.0, rect.center().y), vec2(26.0, 26.0));
    logo(ui, at);
    let left = Align2::LEFT_CENTER;
    let at = pos2(at.right() + 12.0, rect.center().y);
    let p = ui.painter();
    let name = p.text(at, left, "Remotarium", display(18.0), t.text);
    if let Some(on) = on {
        let at = pos2(name.right() + 10.0, at.y + 1.0);
        p.text(at, left, format!("on {on}"), regular(13.0), t.muted);
    }
    name.right()
}

/// Which edge or corner of `window` is at `p`.
fn edge(window: Rect, p: Pos2) -> Option<ResizeDirection> {
    use ResizeDirection as D;
    if !window.contains(p) || window.shrink(EDGE).contains(p) {
        return None;
    }
    let near = |a: f32, b: f32| (a - b).abs() <= CORNER;
    let (left, right) = (near(p.x, window.left()), near(p.x, window.right()));
    let (top, bottom) = (near(p.y, window.top()), near(p.y, window.bottom()));
    Some(match (left, right, top, bottom) {
        (true, _, true, _) => D::NorthWest,
        (_, true, true, _) => D::NorthEast,
        (true, _, _, true) => D::SouthWest,
        (_, true, _, true) => D::SouthEast,
        (true, ..) => D::West,
        (_, true, ..) => D::East,
        (_, _, true, _) => D::North,
        _ => D::South,
    })
}

/// Lets people change the window's size at its edges. Call last, so its pointer wins.
pub fn edges(ctx: &Context) {
    let whole = ctx.input(|i| {
        let v = i.viewport();
        v.maximized.unwrap_or(false) || v.fullscreen.unwrap_or(false)
    });
    if !is_own(ctx) || whole {
        return;
    }
    let window = ctx.content_rect();
    // Something being dragged, such as a file, only passes by.
    let (p, held, pressed) = ctx.input(|i| {
        let p = &i.pointer;
        (p.latest_pos(), p.any_down(), p.primary_pressed())
    });
    let Some(way) = p.and_then(|p| edge(window, p)) else {
        return;
    };
    if held && !pressed {
        return;
    }
    use ResizeDirection as D;
    ctx.set_cursor_icon(match way {
        D::North | D::South => CursorIcon::ResizeVertical,
        D::East | D::West => CursorIcon::ResizeHorizontal,
        D::NorthWest | D::SouthEast => CursorIcon::ResizeNwSe,
        D::NorthEast | D::SouthWest => CursorIcon::ResizeNeSw,
    });
    if pressed {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(way));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_and_corners_are_told_apart() {
        use ResizeDirection as D;
        let w = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        for (x, y, way) in [
            (2.0, 300.0, Some(D::West)),
            (799.0, 300.0, Some(D::East)),
            (400.0, 1.0, Some(D::North)),
            (400.0, 598.0, Some(D::South)),
            (1.0, 10.0, Some(D::NorthWest)),
            (790.0, 598.0, Some(D::SouthEast)),
            (400.0, 300.0, None),
            (12.0, 12.0, None),
            (900.0, 300.0, None),
        ] {
            assert_eq!(edge(w, pos2(x, y)), way, "{x} {y}");
        }
    }
}
