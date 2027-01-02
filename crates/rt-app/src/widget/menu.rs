//! What opens with the right mouse button. A window of its own, because it is larger than the
//! smallest widget.
use super::{
    Action,
    board::Board,
    look::Ink,
    options::{Gauge, Look, Options, Size},
    pen::Pen,
};
use crate::theme::regular;
use eframe::egui::{
    Align2, Color32, CursorIcon, Id, Key, Rect, Role, Sense, Ui, Vec2, WidgetInfo, pos2, vec2,
};
use egui_phosphor::regular as icon;

const WIDTH: f32 = 236.0;
const HIGH: f32 = 29.0;
const PAD: f32 = 7.0;
pub const ROUND: f32 = 14.0;

enum Item {
    Head(&'static str),
    Line,
    /// A tick, the text, and what it does.
    Do(bool, String, Action),
}

fn items(board: &Board, o: &Options) -> Vec<Item> {
    let change = |on: bool, text: &str, set: &dyn Fn(&mut Options)| {
        let mut new = o.clone();
        set(&mut new);
        Item::Do(on, text.into(), Action::Change(new))
    };
    let mut all = vec![Item::Head("Size")];
    for (size, text) in [
        (Size::Small, "Small"),
        (Size::Medium, "Medium"),
        (Size::Large, "Large"),
    ] {
        all.push(change(o.size == size, text, &|o| o.size = size));
    }
    if o.size == Size::Small && board.rows.len() > 1 {
        all.push(Item::Line);
        all.push(Item::Head("Show"));
        let now = &board.picked(o.pick.as_deref()).at;
        all.push(change(now.is_none(), "All storage", &|o| o.pick = None));
        // The menu has to fit on the screen.
        for r in board.rows.iter().take(5) {
            let pick = Some(r.name.clone());
            all.push(change(*now == r.at, &r.name, &|o| o.pick = pick.clone()));
        }
    }
    all.push(Item::Line);
    all.push(Item::Head("Background"));
    for (look, text) in Look::ALL {
        all.push(change(o.look == look, text, &|o| o.look = look));
    }
    all.push(Item::Line);
    all.push(Item::Head("Gauges"));
    for (gauge, text) in [(Gauge::Rings, "Rings"), (Gauge::Bars, "Bars")] {
        all.push(change(o.gauge == gauge, text, &|o| o.gauge = gauge));
    }
    all.push(Item::Line);
    all.push(change(o.pinned, "Keep on top", &|o| o.pinned = !o.pinned));
    let text = "Drives of this computer";
    all.push(change(o.drives, text, &|o| o.drives = !o.drives));
    all.push(Item::Line);
    let open = Action::Open(None);
    all.push(Item::Do(false, "Open Remotarium".into(), open));
    all.push(Item::Do(false, "Remove widget".into(), Action::Close));
    all
}

fn height(i: &Item) -> f32 {
    match i {
        Item::Line => 9.0,
        Item::Head(_) => 25.0,
        Item::Do(..) => HIGH,
    }
}

pub fn size(board: &Board, o: &Options) -> Vec2 {
    let high: f32 = items(board, o).iter().map(height).sum();
    vec2(WIDTH, high + 2.0 * PAD)
}

/// Returns what was chosen. `Some(None)` closes the menu without a choice.
pub fn show(
    ui: &mut Ui,
    board: &Board,
    o: &Options,
    ink: Ink,
    clear: bool,
) -> Option<Option<Action>> {
    let rect = Rect::from_min_size(ui.max_rect().min, size(board, o));
    let painter = ui.painter().clone();
    let pen = Pen {
        p: &painter,
        ink,
        clear: false,
    };
    // Text of a menu has to be easy to read above anything.
    let fill = match clear {
        // Only Windows blurs what is behind it.
        true if cfg!(windows) => ink.back.gamma_multiply(0.72),
        true => ink.back.gamma_multiply(0.94),
        false => ink.back,
    };
    painter.rect_filled(rect, ROUND, fill);
    pen.surface_edge(rect, ROUND);
    let all = items(board, o);
    let count = all.iter().filter(|i| matches!(i, Item::Do(..))).count();
    let id = Id::unique("widget_menu");
    let mut at: Option<usize> = ui.data(|d| d.get_temp(id));
    let (down, up, enter, escape) = ui.input(|i| {
        let k = |k| i.key_pressed(k);
        (
            k(Key::ArrowDown),
            k(Key::ArrowUp),
            k(Key::Enter),
            k(Key::Escape),
        )
    });
    if down {
        at = Some(at.map_or(0, |a| (a + 1) % count));
    }
    if up {
        at = Some(at.map_or(count - 1, |a| (a + count - 1) % count));
    }
    let mut chosen = escape.then_some(None);
    let (mut y, mut n) = (rect.top() + PAD, 0);
    for item in all {
        let high = height(&item);
        let row = Rect::from_x_y_ranges(rect.left() + PAD..=rect.right() - PAD, y..=y + high);
        y += high;
        let left = Align2::LEFT_CENTER;
        let start = pos2(row.left() + 11.0, row.center().y);
        match item {
            Item::Line => {
                let x = row.x_range().shrink(4.0);
                painter.hline(x, row.center().y, (1.0, ink.line));
            }
            Item::Head(text) => {
                pen.text(start, left, text, regular(12.0), ink.soft, 200.0);
            }
            Item::Do(on, text, action) => {
                let r = ui.interact(row, id.with(n), Sense::click());
                let label = text.as_str();
                r.widget_info(|| WidgetInfo::selected(Role::MenuItem, true, on, label));
                let r = r.on_hover_cursor(CursorIcon::PointingHand);
                if r.hovered() && ui.input(|i| i.pointer.is_moving()) {
                    at = Some(n);
                }
                let color = if at == Some(n) {
                    painter.rect_filled(row, 8.0, Color32::from_rgb(0x2F, 0x6F, 0xD0));
                    Color32::WHITE
                } else {
                    ink.text
                };
                if on {
                    pen.text(start, left, icon::CHECK, regular(14.0), color, 20.0);
                }
                let words = start + vec2(23.0, 0.0);
                pen.text(words, left, &text, regular(13.5), color, row.width() - 44.0);
                if r.clicked() || enter && at == Some(n) {
                    chosen = Some(Some(action));
                }
                n += 1;
            }
        }
    }
    ui.data_mut(|d| match at.filter(|_| chosen.is_none()) {
        Some(at) => {
            d.insert_temp(id, at);
        }
        None => {
            d.remove::<usize>(id);
        }
    });
    chosen
}
