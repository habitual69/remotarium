//! A field for a day, which is chosen from a month.
use super::glass::round_button;
use crate::theme::{Tokens, regular, semibold};
use eframe::egui::{
    self, Align2, Button, Color32, Id, Popup, PopupCloseBehavior, Rect, Response, Sense, Ui, pos2,
    vec2,
};
use egui_phosphor::regular as icon;
use jiff::{ToSpan, civil::Date};

const CELL: f32 = 34.0;

/// Days before `first` can't be chosen.
pub fn date_field(ui: &mut Ui, day: &mut Date, first: Date) -> Response {
    let text = day.strftime("%a, %-d %b %Y").to_string();
    let r = ui.add(Button::new(format!("{}  {text}", icon::CALENDAR_BLANK)));
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &text));
    let kept = r.id.with("month");
    let popup = Popup::menu(&r).close_behavior(PopupCloseBehavior::CloseOnClickOutside);
    let open = popup.show(|ui| {
        if let Some(new) = month(ui, kept, *day, first) {
            *day = new;
            ui.close();
        }
    });
    if open.is_none() {
        // The next time it starts with the month of the day.
        ui.data_mut(|d| d.remove_temp::<Date>(kept));
    }
    r
}

fn month(ui: &mut Ui, kept: Id, day: Date, first: Date) -> Option<Date> {
    let t = Tokens::of(ui);
    let mut month: Date = ui
        .data(|d| d.get_temp(kept))
        .unwrap_or_else(|| day.first_of_month());
    let width = 7.0 * CELL;
    ui.set_width(width);
    let middle = Align2::CENTER_CENTER;
    let (head, _) = ui.allocate_exact_size(vec2(width, 34.0), Sense::hover());
    let name = month.strftime("%B %Y").to_string();
    ui.painter()
        .text(head.center(), middle, name, semibold(14.0), t.text);
    for (glyph, tip, by, left) in [
        (icon::CARET_LEFT, "Earlier", -1, head.left()),
        (icon::CARET_RIGHT, "Later", 1, head.right() - 30.0),
    ] {
        let at = Rect::from_min_size(pos2(left, head.top() + 2.0), vec2(30.0, 30.0));
        let button = |ui: &mut Ui| round_button(ui, glyph, 30.0, tip);
        let child = egui::UiBuilder::new().max_rect(at);
        if ui.scope_builder(child, button).inner.clicked() {
            month = month.checked_add(by.months()).unwrap_or(month);
        }
    }
    let before = month.weekday().to_monday_zero_offset() as i32;
    let weeks = (before + i32::from(month.days_in_month()) + 6) / 7;
    let size = vec2(width, 20.0 + weeks as f32 * CELL);
    let (grid, _) = ui.allocate_exact_size(size, Sense::hover());
    for (i, letter) in ["M", "T", "W", "T", "F", "S", "S"].into_iter().enumerate() {
        let at = pos2(grid.left() + (i as f32 + 0.5) * CELL, grid.top() + 9.0);
        ui.painter()
            .text(at, middle, letter, regular(11.0), t.muted);
    }
    let mut chosen = None;
    for n in 1..=month.days_in_month() {
        let Ok(date) = Date::new(month.year(), month.month(), n) else {
            continue;
        };
        let i = before + i32::from(n) - 1;
        let at = vec2((i % 7) as f32 * CELL, 20.0 + (i / 7) as f32 * CELL);
        let cell = Rect::from_min_size(grid.min + at, vec2(CELL, CELL)).shrink(1.5);
        let may = date >= first;
        let sense = if may { Sense::click() } else { Sense::hover() };
        let r = ui.interact(cell, kept.with(n), sense);
        let label = date.strftime("%-d %B %Y").to_string();
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, may, date == day, &label));
        let over = may && (r.hovered() || r.has_focus());
        let (fill, color) = match (date == day, over) {
            (true, _) => (t.fill, t.on_accent),
            (_, true) => (t.line, t.text),
            _ if may => (t.raised, t.text),
            _ => (Color32::TRANSPARENT, t.muted.gamma_multiply(0.6)),
        };
        ui.painter().rect_filled(cell, 7, fill);
        ui.painter()
            .text(cell.center(), middle, n.to_string(), regular(13.0), color);
        if r.clicked() {
            chosen = Some(date);
        }
    }
    ui.data_mut(|d| d.insert_temp(kept, month));
    chosen
}
