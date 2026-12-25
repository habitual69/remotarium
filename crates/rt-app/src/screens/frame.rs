//! Our own window frame: title, buttons and edges, instead of the system's.
use crate::{
    desktop::tray::picture,
    theme::{Tokens, regular},
};
use eframe::egui::{
    self, Align2, Color32, ColorImage, Context, CursorIcon, Frame, Id, Panel, Pos2, Rect,
    ResizeDirection, Sense, TextureHandle, Ui, ViewportCommand, pos2, vec2,
};
use egui_phosphor::regular as icon;

/// On a Mac the system's own title bar is what people expect.
pub const OWN: bool = !cfg!(target_os = "macos");

/// Width of the window's buttons.
const BUTTON: f32 = 46.0;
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

/// `behind` a dialog nothing gets the pointer, but a window can still be moved and closed.
pub fn title_bar(ui: &mut Ui, behind: bool) {
    if !OWN {
        return;
    }
    let t = Tokens::of(ui);
    Panel::top("title_bar")
        .exact_size(34.0)
        .resizable(false)
        .show_separator_line(false)
        .frame(Frame::new().fill(t.title))
        .show(ui, |ui| {
            let rect = ui.max_rect();
            let max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
            // The very top changes the size of a window that is not maximized.
            let mut grip = rect;
            grip.min.y += if max { 0.0 } else { EDGE };
            let bar = ui.interact(grip, Id::unique("title"), Sense::click_and_drag());
            let send = |c| ui.ctx().send_viewport_cmd(c);
            let buttons =
                Rect::from_x_y_ranges(rect.right() - 3.0 * BUTTON..=rect.right(), rect.y_range());
            let (start, pressed, clicked, twice) = ui.input(|i| {
                let p = &i.pointer;
                let left = egui::PointerButton::Primary;
                let start = p.press_origin().or(p.interact_pos());
                (
                    start.filter(|_| behind),
                    p.primary_pressed(),
                    p.primary_clicked(),
                    p.button_double_clicked(left),
                )
            });
            let on_bar = start.is_some_and(|p| grip.contains(p) && !buttons.contains(p));
            if bar.drag_started_by(egui::PointerButton::Primary) || on_bar && pressed {
                send(ViewportCommand::StartDrag);
            }
            if bar.double_clicked() || on_bar && twice {
                send(ViewportCommand::Maximized(!max));
            }
            let y = rect.center().y;
            let at = Rect::from_center_size(pos2(rect.left() + 21.0, y), vec2(18.0, 18.0));
            logo(ui, at);
            ui.painter().text(
                pos2(at.right() + 9.0, y),
                Align2::LEFT_CENTER,
                "Remotarium",
                regular(13.0),
                t.text,
            );
            let (glyph, size) = if max {
                (icon::COPY_SIMPLE, "Restore the window")
            } else {
                (icon::SQUARE, "Maximize")
            };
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
                let right = rect.right() - i * BUTTON;
                let rect = Rect::from_x_y_ranges(right - BUTTON..=right, rect.y_range());
                let r = ui.interact(rect, Id::unique(label), Sense::click());
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
                let over = r.hovered() || r.has_focus();
                let (fill, color) = match (over, i == 0.0) {
                    (true, true) => (Color32::from_rgb(0xC4, 0x2B, 0x1C), Color32::WHITE),
                    (true, false) => (t.raised, t.text),
                    _ => (Color32::TRANSPARENT, t.text),
                };
                ui.painter().rect_filled(rect, 0, fill);
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    glyph,
                    regular(14.0),
                    color,
                );
                if r.clicked() || clicked && start.is_some_and(|p| rect.contains(p)) {
                    ui.ctx().send_viewport_cmd(command);
                }
            }
        });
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
    if !OWN || whole {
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
