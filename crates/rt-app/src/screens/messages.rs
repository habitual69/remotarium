//! What the app has to say: for a moment at the bottom, and afterwards behind the bell.
use super::shell;
use crate::{
    format,
    state::State,
    theme::{Tokens, regular, semibold, solid},
};
use eframe::egui::{
    Align, Align2, Area, Color32, Context, Frame, Id, Label, Layout, Margin, Order, RichText, Role,
    ScrollArea, Sense, Shadow, StrokeKind, Ui, WidgetInfo, text::LayoutJob, vec2,
};
use egui_phosphor::regular as icon;
use rt_core::jobs::JobId;
use std::time::{Duration, Instant};

#[derive(Clone, PartialEq, Debug)]
pub struct Note {
    pub text: String,
    /// Something went wrong.
    pub bad: bool,
    /// In seconds since 1970.
    pub at: i64,
    /// The waiting sync that a click opens.
    pub asks: Option<JobId>,
}

const WIDTH: f32 = 340.0;
/// Of the round picture before a message.
const PICTURE: f32 = 30.0;

/// The messages of this session, inside a menu.
pub fn list(ui: &mut Ui, s: &mut State) {
    let t = Tokens::of(ui);
    ui.set_width(WIDTH);
    // The latest one is in the list.
    s.notice = None;
    // A menu stretches its texts from edge to edge, which is meant for buttons.
    ui.with_layout(Layout::top_down(Align::Min), |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let row = vec2(WIDTH, 34.0);
        ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
            ui.add_space(8.0);
            ui.label(RichText::new("Notifications").font(semibold(14.5)));
            if s.recent.is_empty() {
                return;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(6.0);
                if ui.button("Clear all").clicked() {
                    s.recent.clear();
                }
            });
        });
        ui.add_space(6.0);
        if s.recent.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space(22.0);
                ui.label(RichText::new(icon::BELL_SLASH).size(26.0).color(t.muted));
                ui.add_space(8.0);
                let text = RichText::new("No notifications yet").font(regular(13.0));
                ui.label(text.color(t.muted));
                ui.add_space(26.0);
            });
            return;
        }
        let today = s.now().date();
        let mut open = None;
        ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
            for (i, n) in s.recent.iter().enumerate() {
                if i > 0 {
                    let (line, _) = ui.allocate_exact_size(vec2(WIDTH, 1.0), Sense::hover());
                    let from = line.left() + 20.0 + PICTURE;
                    let to = line.right() - 8.0;
                    ui.painter().hline(from..=to, line.top(), (1.0, t.line));
                }
                let (day, time) = format::day_and_time(n.at, today);
                let around = Frame::new().inner_margin(Margin::symmetric(8, 10));
                let r = around.show(ui, |ui| {
                    ui.set_width(WIDTH - 16.0);
                    entry(ui, t, n, Some(format!("{day}, {time}")), WIDTH - 16.0);
                });
                let Some(job) = n.asks else { continue };
                let r = ui.interact(r.response.rect, ui.scope_id().with(i), Sense::click());
                r.widget_info(|| WidgetInfo::labeled(Role::Button, true, "See changes"));
                if r.hovered() || r.has_focus() {
                    let edge = (1.0, t.accent);
                    let inside = StrokeKind::Inside;
                    ui.painter().rect_stroke(r.rect, 12, edge, inside);
                }
                if r.clicked() {
                    open = Some(job);
                }
            }
        });
        if let Some(job) = open {
            ui.close();
            s.open_question(job);
        }
    });
}

/// The picture, the text next to it, and when it was.
fn entry(ui: &mut Ui, t: Tokens, n: &Note, when: Option<String>, width: f32) {
    let (glyph, color) = match n {
        n if n.bad => (icon::WARNING, t.danger),
        n if n.asks.is_some() => (icon::HAND, t.warn),
        _ => (icon::INFO, t.accent),
    };
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing = vec2(12.0, 3.0);
        let (round, _) = ui.allocate_exact_size(vec2(PICTURE, PICTURE), Sense::hover());
        let p = ui.painter();
        p.circle_filled(round.center(), PICTURE / 2.0, color.gamma_multiply(0.16));
        let middle = Align2::CENTER_CENTER;
        p.text(round.center(), middle, glyph, solid(16.0), color);
        ui.vertical(|ui| {
            ui.set_max_width(width - PICTURE - 12.0);
            let mut job = LayoutJob::simple(
                keep_together(&n.text),
                regular(13.0),
                t.text,
                ui.available_width(),
            );
            job.wrap.max_rows = 4;
            let text = ui.painter().layout_job(job);
            // One line is in the middle of the picture.
            if when.is_none() && text.rows.len() == 1 {
                ui.add_space((PICTURE - text.size().y) / 2.0);
            }
            ui.add(Label::new(text).selectable(false));
            if let Some(when) = when {
                let when = RichText::new(when).font(regular(11.5)).color(t.muted);
                ui.add(Label::new(when).selectable(false));
            }
        });
    });
}

/// Names of files are long and have no spaces. One would start on a line of its own and leave a
/// gap behind the word before it. Tied to that word, it breaks at its dots instead.
fn keep_together(text: &str) -> String {
    let long = |w: &str| w.chars().count() > 28;
    let mut out = String::with_capacity(text.len());
    for (i, w) in text.split(' ').enumerate() {
        if i > 0 {
            out.push(if long(w) { '\u{a0}' } else { ' ' });
        }
        out.push_str(w);
    }
    out
}

/// The latest message, which goes away by itself.
pub fn latest(ctx: &Context, s: &mut State) {
    const SHOWN: Duration = Duration::from_secs(5);
    let Some((note, since)) = &s.notice else {
        return;
    };
    let Some(left) = SHOWN.checked_sub(since.elapsed()) else {
        s.notice = None;
        return;
    };
    ctx.request_repaint_after(left);
    // In the middle of the screen next to the sidebar.
    let x = shell::sidebar_width(ctx, s) / 2.0;
    Area::new(Id::unique("notice"))
        .order(Order::Foreground)
        .anchor(Align2::CENTER_BOTTOM, [x, -132.0])
        .interactable(false)
        .show(ctx, |ui| {
            let t = Tokens::of(ui);
            let shadow = Shadow {
                offset: [0, 8],
                blur: 28,
                spread: 0,
                color: Color32::from_black_alpha(80),
            };
            Frame::new()
                .fill(t.raised)
                .stroke((1.0, t.line))
                .corner_radius(20)
                .shadow(shadow)
                .inner_margin(Margin {
                    left: 10,
                    right: 18,
                    top: 9,
                    bottom: 9,
                })
                .show(ui, |ui| entry(ui, t, note, None, 420.0));
        });
}

impl State {
    pub fn notify(&mut self, text: impl Into<String>) {
        self.say(text.into(), false);
    }

    /// Says that something went wrong.
    pub fn complain(&mut self, text: impl Into<String>) {
        self.say(text.into(), true);
    }

    fn say(&mut self, text: String, bad: bool) {
        let at = jiff::Timestamp::now().as_second();
        let note = Note {
            text,
            bad,
            at,
            asks: None,
        };
        self.keep(note.clone());
        self.notice = Some((note, Instant::now()));
    }

    /// Only behind the bell, for a question that comes up by itself.
    pub(crate) fn remember_question(&mut self, text: String, job: JobId) {
        // It asks anew after a second look.
        self.recent.retain(|n| n.asks != Some(job));
        self.keep(Note {
            text,
            bad: false,
            at: jiff::Timestamp::now().as_second(),
            asks: Some(job),
        });
    }

    fn keep(&mut self, note: Note) {
        self.recent.push_front(note);
        self.recent.truncate(20);
        self.unread = true;
    }
}
