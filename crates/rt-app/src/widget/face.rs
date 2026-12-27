//! The widget itself. Only draws, and says what was clicked.
use super::{
    Action,
    board::{Board, Row},
    look::Ink,
    options::{Gauge, Options, Size},
    pen::{Pen, ROUND},
};
use crate::{
    format,
    theme::{regular, semibold, solid},
};
use eframe::egui::{
    Align2, CursorIcon, Id, PointerButton, Pos2, Rect, Response, Role, ScrollArea, Sense, Ui,
    UiBuilder, Vec2, WidgetInfo, pos2, scroll_area::ScrollBarVisibility, vec2,
};
use egui_phosphor::regular as icon;
use rt_core::network::Network;

const PAD: f32 = 20.0;
const ROW: f32 = 80.0;
/// More rows than this scroll.
const ROWS: usize = 4;
const LINE: f32 = 21.0;

const LEFT: Align2 = Align2::LEFT_CENTER;
const RIGHT: Align2 = Align2::RIGHT_CENTER;
const MIDDLE: Align2 = Align2::CENTER_CENTER;

/// How large the widget is, in points.
pub fn size(board: &Board, o: &Options) -> Vec2 {
    match o.size {
        Size::Small => vec2(196.0, 206.0),
        Size::Medium => vec2(420.0, 212.0),
        Size::Large if board.message.is_some() => vec2(420.0, 212.0),
        Size::Large => {
            let rows = board.rows.len().clamp(1, ROWS) as f32;
            let doing = board.doing.len().max(1) as f32;
            vec2(420.0, 10.0 + rows * ROW + 141.0 + doing * LINE)
        }
    }
}

/// `clear` if nothing solid is behind it.
pub fn show(ui: &mut Ui, board: &Board, o: &Options, ink: Ink, clear: bool, out: &mut Vec<Action>) {
    let rect = Rect::from_min_size(ui.max_rect().min, size(board, o));
    let painter = ui.painter().clone();
    let ink = if clear { ink.on_glass() } else { ink };
    let pen = Pen {
        p: &painter,
        ink,
        clear,
    };
    pen.surface(rect, ROUND, o.tint);
    // Below everything else, so that buttons come first.
    let whole = ui.interact(rect, Id::unique("widget"), Sense::click_and_drag());
    if whole.drag_started_by(PointerButton::Primary) {
        out.push(Action::Drag);
    }
    if whole.double_clicked() {
        out.push(Action::Open(None));
    }
    let mut face = Face {
        ui,
        pen,
        board,
        o,
        out,
    };
    match (board.message, o.size) {
        (Some(text), _) => face.message(rect, text),
        (_, Size::Small) => face.small(rect),
        (_, Size::Medium) => face.medium(rect),
        (_, Size::Large) => face.large(rect),
    }
    face.corner(rect);
    // Anywhere, also above a button.
    let menu = ui.input(|i| {
        let at = i.pointer.interact_pos();
        at.filter(|p| i.pointer.secondary_clicked() && rect.contains(*p))
    });
    if let Some(at) = menu {
        out.push(Action::Menu(at));
    }
}

struct Face<'a> {
    ui: &'a mut Ui,
    pen: Pen<'a>,
    board: &'a Board,
    o: &'a Options,
    out: &'a mut Vec<Action>,
}

impl Face<'_> {
    fn button(&mut self, rect: Rect, name: &str) -> Response {
        let id = self.ui.scope_id().with(name);
        let r = self.ui.interact(rect, id, Sense::click());
        r.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
        r.on_hover_cursor(CursorIcon::PointingHand)
    }

    /// Moves slowly to its new value.
    fn part(&self, row: &Row) -> f32 {
        let id = Id::unique(("full", &row.name));
        let part = row.full.unwrap_or(0.0);
        self.ui.ctx().animate_value_with_time(id, part, 0.6)
    }

    fn message(&mut self, rect: Rect, text: &str) {
        let (c, ink) = (rect.center(), self.pen.ink);
        let up = c - vec2(0.0, 26.0);
        let soft = ink.soft;
        self.pen
            .text(up, MIDDLE, icon::CLOUD, regular(34.0), soft, 60.0);
        let words = self.ui.painter().layout(
            text.to_owned(),
            regular(13.5),
            ink.text,
            rect.width() - 2.0 * PAD,
        );
        // Each line on its own, in the middle.
        let mut y = c.y + 14.0;
        for row in &words.rows {
            let line = row.text();
            let at = pos2(c.x, y);
            let wide = rect.width();
            self.pen
                .text(at, MIDDLE, line.trim(), regular(13.5), ink.text, wide);
            y += 18.0;
        }
        if self.button(rect.shrink(40.0), "Open Remotarium").clicked() {
            self.out.push(Action::Open(None));
        }
    }

    /// A place with its text below it, `width` wide.
    fn column(&mut self, top: Pos2, width: f32, ring: f32, row: &Row) {
        let ink = self.pen.ink;
        let (said, strong) = (ink.tone(row.said).0, ink.tone(row.tone).1);
        let part = self.part(row);
        let x = top.x;
        let middle = pos2(x, top.y + ring / 2.0);
        let glyph = regular(ring * 0.36);
        match self.o.gauge {
            Gauge::Rings => {
                self.pen.ring(middle, ring, part, strong);
                self.pen
                    .text(middle, MIDDLE, row.glyph, glyph, ink.text, ring);
            }
            Gauge::Bars => {
                let at = middle - vec2(0.0, ring * 0.16);
                self.pen.text(at, MIDDLE, row.glyph, glyph, ink.text, ring);
                let size = vec2(width.min(ring * 1.7), 9.0);
                let at = pos2(x, top.y + ring - 8.0);
                self.pen.bar(Rect::from_center_size(at, size), part, strong);
            }
        }
        let mut y = top.y + ring + 15.0;
        let percent = row.percent();
        for (text, font, color, step) in [
            (&percent, regular(13.5), ink.soft, 19.0),
            (&row.name, semibold(15.0), ink.text, 19.0),
            (&row.brief, regular(13.0), said, 0.0),
        ] {
            self.pen.text(pos2(x, y), MIDDLE, text, font, color, width);
            y += step;
        }
        let area = Rect::from_x_y_ranges(x - width / 2.0..=x + width / 2.0, top.y..=y + 10.0);
        self.open(area, row);
    }

    /// Clicking a place shows its files.
    fn open(&mut self, area: Rect, row: &Row) {
        let used = match row.full {
            Some(_) => format!("{} used, ", row.percent()),
            None => String::new(),
        };
        let name = format!("{}: {used}{}", row.name, row.status);
        if self.button(area, &name).clicked() {
            self.out.push(Action::Open(row.at.clone()));
        }
    }

    fn small(&mut self, rect: Rect) {
        let row = self.board.picked(self.o.pick.as_deref()).clone();
        let top = pos2(rect.center().x, rect.top() + 20.0);
        self.column(top, rect.width() - 2.0 * PAD, 78.0, &row);
        self.network(pos2(rect.center().x, rect.bottom() - 21.0), true);
    }

    fn medium(&mut self, rect: Rect) {
        let n = self.board.rows.len();
        let pages = n.div_ceil(3);
        let id = Id::unique("widget_page");
        let page = self.ui.data(|d| d.get_temp::<usize>(id)).unwrap_or(0);
        let page = page.min(pages.saturating_sub(1));
        let rows = &self.board.rows[page * 3..n.min(page * 3 + 3)];
        // As many columns as there are places, so that they are in the middle.
        let columns = n.min(3) as f32;
        let width = (rect.width() - 2.0 * PAD) / columns;
        for (i, row) in rows.iter().enumerate() {
            let x = rect.left() + PAD + (i as f32 + 0.5) * width;
            self.column(
                pos2(x, rect.top() + 18.0),
                width.min(180.0) - 10.0,
                62.0,
                row,
            );
        }
        let y = rect.bottom() - 28.0;
        if pages > 1 {
            // Dots for the pages. Clicking them shows the next one.
            let start = rect.center().x - (pages - 1) as f32 * 5.0;
            let y = y - 24.0;
            for i in 0..pages {
                let color = match i == page {
                    true => self.pen.ink.text,
                    false => self.pen.ink.track,
                };
                let at = pos2(start + i as f32 * 10.0, y);
                self.pen.p.circle_filled(at, 2.5, color);
            }
            let size = vec2(pages as f32 * 10.0 + 24.0, 18.0);
            let area = Rect::from_center_size(pos2(rect.center().x, y), size);
            if self.button(area, "Show more places").clicked() {
                let next = (page + 1) % pages;
                self.ui.data_mut(|d| d.insert_temp(id, next));
            }
        }
        self.network(pos2(rect.left() + PAD, y), false);
        self.pause(pos2(rect.right() - PAD, y));
    }

    fn large(&mut self, rect: Rect) {
        let all = self.board.rows.len();
        let shown = all.clamp(1, ROWS);
        let mut list = rect;
        list.min.y += 10.0;
        list.set_height(shown as f32 * ROW);
        // Rows scroll below the edges of the card, and not over its corners.
        let board = self.board;
        let (o, ink, clear) = (self.o, self.pen.ink, self.pen.clear);
        let out = &mut *self.out;
        self.ui
            .scope_builder(UiBuilder::new().max_rect(list), |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                ScrollArea::vertical()
                    .max_height(list.height())
                    .auto_shrink(false)
                    .scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        for (i, row) in board.rows.iter().enumerate() {
                            let size = vec2(list.width(), ROW);
                            let (at, _) = ui.allocate_exact_size(size, Sense::hover());
                            let painter = ui.painter().clone();
                            let mut face = Face {
                                ui: &mut *ui,
                                pen: Pen {
                                    p: &painter,
                                    ink,
                                    clear,
                                },
                                board,
                                o,
                                out: &mut *out,
                            };
                            face.row(at, row);
                            if i + 1 < all {
                                let x = at.left() + PAD..=at.right() - PAD;
                                painter.hline(x, at.bottom(), (1.0, ink.line));
                            }
                        }
                    });
            });

        let (left, right) = (rect.left() + PAD, rect.right() - PAD);
        let mut y = list.bottom() + 18.0;
        self.network(pos2(left, y), false);
        let text = "Last minute";
        self.pen
            .text(pos2(right, y), RIGHT, text, regular(12.5), ink.soft, 90.0);
        y += 14.0;
        let graph = Rect::from_x_y_ranges(left..=right, y..=y + 44.0);
        self.pen.graph(graph, &self.board.samples);
        let label = "Speed of transfers during the last minute";
        let r = self
            .ui
            .interact(graph, Id::unique("widget_graph"), Sense::hover());
        r.widget_info(|| WidgetInfo::labeled(Role::Image, true, label));
        y = graph.bottom() + 28.0;
        self.pen.text(
            pos2(left, y),
            LEFT,
            "Transfers",
            regular(13.5),
            ink.soft,
            120.0,
        );
        self.pause(pos2(right, y));
        y += 32.0;
        for d in &self.board.doing {
            let at = pos2(left, y);
            self.pen
                .text(at, LEFT, d.glyph, regular(14.0), ink.soft, 20.0);
            let end = pos2(right, y);
            let more = self
                .pen
                .text(end, RIGHT, &d.more, regular(12.5), ink.soft, 130.0);
            let room = more.left() - left - 32.0;
            let at = pos2(left + 22.0, y);
            self.pen
                .text(at, LEFT, &d.text, regular(13.0), ink.text, room);
            let area = Rect::from_x_y_ranges(left..=right, y - LINE / 2.0..=y + LINE / 2.0);
            let id = self.ui.scope_id().with(("doing", y as i32));
            let r = self.ui.interact(area, id, Sense::hover());
            let label = format!("{} {}", d.text, d.more);
            r.widget_info(|| WidgetInfo::labeled(Role::Label, true, label.trim()));
            y += LINE;
        }
    }

    /// One place, with all there is to say about it.
    fn row(&mut self, rect: Rect, row: &Row) {
        let ink = self.pen.ink;
        let (said, strong) = (ink.tone(row.said).0, ink.tone(row.tone).1);
        let part = self.part(row);
        let ring = 52.0;
        let middle = pos2(rect.left() + PAD + ring / 2.0, rect.center().y);
        let rings = self.o.gauge == Gauge::Rings;
        if rings {
            self.pen.ring(middle, ring, part, strong);
        }
        let size = if rings { 19.0 } else { 30.0 };
        let text = ink.text;
        self.pen
            .text(middle, MIDDLE, row.glyph, regular(size), text, ring);

        let left = middle.x + ring / 2.0 + 16.0;
        let right = rect.right() - PAD;
        // Three lines, or two around a bar.
        let step = if rings { 20.0 } else { 22.0 };
        let line = |i: f32| rect.center().y + (i - 1.0) * step;
        let percent = match row.full {
            Some(_) => row.percent(),
            None => String::new(),
        };
        let mut end = right;
        let at = pos2(end, line(0.0));
        let r = self
            .pen
            .text(at, RIGHT, &percent, regular(13.0), ink.soft, 60.0);
        end = r.left() - if percent.is_empty() { 0.0 } else { 12.0 };
        let speeds = row.speeds.iter().zip([icon::ARROW_UP, icon::ARROW_DOWN]);
        for (speed, glyph) in speeds {
            let Some(speed) = speed else { continue };
            let text = format!("{glyph} {speed}");
            let at = pos2(end, line(0.0));
            let soft = ink.soft;
            let r = self.pen.text(at, RIGHT, &text, regular(13.0), soft, 110.0);
            end = r.left() - 12.0;
        }
        let at = pos2(left, line(0.0));
        let room = end - left;
        self.pen
            .text(at, LEFT, &row.name, semibold(15.0), ink.text, room);
        let room = right - left;
        if !rings {
            let bar = Rect::from_x_y_ranges(left..=right, line(1.0) - 6.0..=line(1.0) + 2.0);
            self.pen.bar(bar, part, strong);
            let at = pos2(left, line(2.0) - 2.0);
            self.pen
                .text(at, LEFT, &row.status, regular(13.0), said, room);
        } else {
            let at = pos2(left, line(1.0));
            self.pen
                .text(at, LEFT, &row.status, regular(13.0), said, room);
            let at = pos2(left, line(2.0));
            self.pen
                .text(at, LEFT, &row.note, regular(12.5), ink.soft, room);
        }
        self.open(rect.shrink2(vec2(8.0, 6.0)), row);
    }

    /// Whether there is a network, and how fast it is used.
    fn network(&mut self, at: Pos2, middle: bool) {
        let ink = self.pen.ink;
        let (color, word) = match self.board.network {
            Network::Online => (ink.good.1, "Online"),
            Network::Off => (ink.bad.1, "No network"),
            Network::NoAnswer => (ink.warn.1, "No answer"),
        };
        let mut parts = vec![];
        let [up, down] = self.board.speeds;
        for (glyph, speed, color) in [
            (icon::ARROW_DOWN, down, ink.down),
            (icon::ARROW_UP, up, ink.up),
        ] {
            if speed >= 1.0 {
                parts.push((glyph, format::speed(speed), color));
            }
        }
        // Speeds say that it works, and there is little room.
        let words = parts.is_empty() || self.board.network != Network::Online || !middle;
        let font = regular(12.5);
        let wide = |text: &str| {
            let g = self.ui.painter();
            let g = g.layout_no_wrap(text.to_owned(), regular(12.5), ink.text);
            g.size().x
        };
        let mut all = 7.0;
        if words {
            all += 7.0 + wide(word);
        }
        for (_, speed, _) in &parts {
            all += 26.0 + wide(speed);
        }
        let mut x = if middle { at.x - all / 2.0 } else { at.x };
        let start = x;
        let dot = pos2(x + 3.5, at.y);
        if self.pen.clear {
            self.pen.p.circle_filled(dot, 5.0, ink.halo);
        }
        self.pen.p.circle_filled(dot, 3.5, color);
        x += 7.0;
        if words {
            let at = pos2(x + 7.0, at.y);
            let r = self.pen.text(at, LEFT, word, font.clone(), ink.soft, 90.0);
            x = r.right();
        }
        for (glyph, speed, color) in &parts {
            let at = pos2(x + 10.0, at.y);
            let glyph = self.pen.text(at, LEFT, glyph, regular(12.5), *color, 20.0);
            let at = pos2(glyph.right() + 3.0, at.y);
            let r = self.pen.text(at, LEFT, speed, font.clone(), ink.text, 90.0);
            x = r.right();
        }
        let area = Rect::from_x_y_ranges(start..=x.max(start + 1.0), at.y - 9.0..=at.y + 9.0);
        let r = self
            .ui
            .interact(area, Id::unique("widget_network"), Sense::hover());
        let speeds: String = parts.iter().map(|p| format!(", {}", p.1)).collect();
        let label = format!("{word}{speeds}");
        r.widget_info(|| WidgetInfo::labeled(Role::Label, true, &label));
    }

    /// Lets transfers run, or holds the waiting ones back. Its right end is at `end`.
    fn pause(&mut self, end: Pos2) {
        let ink = self.pen.ink;
        let texts = ["Running", "Paused"];
        let on = usize::from(self.board.paused);
        let width = 72.0;
        let whole = Rect::from_min_max(
            pos2(end.x - 2.0 * width - 6.0, end.y - 16.0),
            pos2(end.x, end.y + 16.0),
        );
        self.pen.p.rect_filled(whole, 10.0, ink.well);
        for (i, text) in texts.into_iter().enumerate() {
            let left = whole.left() + 3.0 + i as f32 * width;
            let item = Rect::from_min_size(pos2(left, whole.top() + 3.0), vec2(width, 26.0));
            let id = Id::unique(("widget_pause", i));
            let r = self.ui.interact(item, id, Sense::click());
            r.widget_info(|| WidgetInfo::selected(Role::Button, true, i == on, text));
            let r = r.on_hover_cursor(CursorIcon::PointingHand);
            let color = match (i == on, r.hovered()) {
                (true, _) | (_, true) => ink.text,
                _ => ink.soft,
            };
            if i == on {
                self.pen.p.rect_filled(item, 7.5, ink.chosen);
            }
            let font = if i == on {
                semibold(12.5)
            } else {
                regular(12.5)
            };
            self.pen
                .text(item.center(), MIDDLE, text, font, color, width);
            if r.clicked() && i != on {
                self.out.push(Action::Pause(i == 1));
            }
        }
    }

    /// Buttons that are seen while the pointer is here.
    fn corner(&mut self, rect: Rect) {
        let ink = self.pen.ink;
        let seen = self.ui.rect_contains_pointer(rect);
        let pin = match self.o.pinned {
            true => ("Stop keeping on top", solid(14.0), icon::PUSH_PIN),
            false => ("Keep on top", regular(14.0), icon::PUSH_PIN),
        };
        let dots = ("Widget menu", regular(17.0), icon::DOTS_THREE);
        for (i, (name, font, glyph)) in [dots, pin].into_iter().enumerate() {
            let at = rect.right_top() + vec2(-24.0 - i as f32 * 28.0, 22.0);
            let area = Rect::from_center_size(at, vec2(26.0, 26.0));
            let r = self.button(area, name);
            if !seen && !r.has_focus() {
                continue;
            }
            // Text may be below them.
            self.pen
                .p
                .circle_filled(at, 13.0, ink.back.gamma_multiply(0.92));
            self.pen.p.circle_filled(at, 13.0, ink.well);
            let color = if r.hovered() { ink.text } else { ink.soft };
            self.pen.p.text(at, MIDDLE, glyph, font, color);
            if r.clicked() {
                self.out.push(match i {
                    0 => Action::Menu(area.left_bottom()),
                    _ => {
                        let mut o = self.o.clone();
                        o.pinned = !o.pinned;
                        Action::Change(o)
                    }
                });
            }
        }
    }
}
