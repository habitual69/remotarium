//! The first screen: what was transferred, what is planned, and how full everything is.
use super::{files::add_remote, header::search_box, shell::progress};
use crate::{
    dashboard::{
        Period, Range, Show, change, colors, news, next_run, period, recent_failures, success,
    },
    dialogs::{Dialog, transfer::Edit},
    format,
    screens::shell::{line, primary_button},
    state::{Screen, State, job_title},
    theme::{Tokens, display, regular, semibold},
    widgets::{
        charts::{self, part, percent},
        glass::{card, chip, glass, hatch, round_button, segments},
        job_row,
    },
};
use eframe::egui::{
    self, Align, Align2, Button, Color32, Label, Layout, Popup, Rect, RichText, ScrollArea, Sense,
    Stroke, Ui, UiBuilder, pos2, vec2,
};
use egui_phosphor::regular as icon;
use jiff::{ToSpan, civil::Date};
use rt_core::{
    jobs::{Job, JobState},
    mounts::MountState,
    tally::Day,
};

type Card = fn(&mut Ui, &mut State, Rect, &[Day]);

const GAP: f32 = 10.0;
/// Lower than this, the page scrolls.
const LEAST: f32 = 640.0;

pub fn show(ui: &mut Ui, s: &mut State) {
    s.look_at_space(false);
    let mut rect = ui.available_rect_before_wrap().shrink(GAP);
    rect.min.y -= GAP;
    ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let size = vec2(rect.width(), rect.height().max(LEAST));
                let (page, _) = ui.allocate_exact_size(size, Sense::hover());
                parts(ui, s, page);
            });
    });
}

fn parts(ui: &mut Ui, s: &mut State, page: Rect) {
    let days = s.days();
    let height = (page.height() - GAP) * 0.57;
    let (mut top, mut below) = (page, page);
    top.set_height(height);
    below.min.y = top.bottom() + GAP;
    within(ui, top, |ui| {
        card(ui, false, |ui| {
            let mut chart = top;
            if top.width() > 700.0 {
                let mut calendar = top.shrink(7.0);
                calendar.min.x = calendar.right() - (top.width() * 0.2).clamp(248.0, 340.0);
                chart.max.x = calendar.left();
                planned(ui, s, calendar, &days);
            }
            transferred(ui, s, chart.shrink2(vec2(20.0, 16.0)), &days);
        });
    });
    let width = (below.width() - 2.0 * GAP) / 3.0;
    let cards: [Card; 3] = [now, storage, latest];
    for (i, show) in cards.into_iter().enumerate() {
        let left = below.left() + i as f32 * (width + GAP);
        let rect = Rect::from_min_size(pos2(left, below.top()), vec2(width, below.height()));
        within(ui, rect, |ui| {
            ui.push_id(i, |ui| {
                card(ui, false, |ui| {
                    show(ui, s, rect.shrink2(vec2(18.0, 14.0)), &days);
                });
            });
        });
    }
}

fn within<R>(ui: &mut Ui, rect: Rect, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.scope_builder(UiBuilder::new().max_rect(rect), add).inner
}

/// The first line of a card. Its controls are at the right.
fn head(ui: &mut Ui, title: &str, controls: impl FnOnce(&mut Ui)) {
    let row = vec2(ui.available_width(), 34.0);
    ui.allocate_ui_with_layout(row, Layout::right_to_left(Align::Center), |ui| {
        controls(ui);
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.add(Label::new(RichText::new(title).font(display(17.0))).truncate());
        });
    });
}

fn small(text: impl Into<String>) -> RichText {
    RichText::new(text).font(regular(12.5))
}

// What was transferred

fn transferred(ui: &mut Ui, s: &mut State, rect: Rect, days: &[Day]) {
    let t = Tokens::of(ui);
    let (range, show) = (s.dashboard.range, s.dashboard.show);
    let today = s.now().date();
    let p = period(days, today, range, show);
    let title = match show {
        Show::Everything => "Transferred",
        Show::Sent => "Sent to the cloud",
        Show::Received => "Received",
    };
    let left = within(ui, rect, |ui| {
        head(ui, title, |ui| {
            let r = round_button(ui, icon::FUNNEL_SIMPLE, 32.0, "Choose what counts");
            Popup::menu(&r).show(|ui| {
                for (what, text) in [
                    (Show::Everything, "Everything"),
                    (Show::Sent, "Sent to the cloud"),
                    (Show::Received, "Received"),
                ] {
                    if ui.selectable_label(what == show, text).clicked() {
                        s.dashboard.show = what;
                    }
                }
            });
            let all = [Range::Week, Range::Month, Range::Year];
            let on = all.iter().position(|r| *r == range).unwrap_or_default();
            if let Some(i) = segments(ui, &["Week", "Month", "Year"], on) {
                s.dashboard.range = all[i];
            }
        });
        total(ui, &p, range);
        ui.available_rect_before_wrap()
    });
    let mut plot = left;
    plot.max = rect.max;
    plot.min.y += 6.0;
    if p.total == 0 {
        let text = match days {
            [] => "Nothing was transferred yet. In Files, drag something to another drive.",
            _ => "Nothing was transferred in this time.",
        };
        let middle = Align2::CENTER_CENTER;
        ui.painter()
            .text(plot.center(), middle, text, regular(13.5), t.muted);
        return;
    }
    let bar = |b: &crate::dashboard::Bar| charts::Bar {
        name: b.name.clone(),
        value: show.of(&b.sum),
        tip: [b.full.clone(), format::size(show.of(&b.sum)), ended(&b.sum)],
    };
    let bars: Vec<_> = p.bars.iter().map(bar).collect();
    let label = format!("{title}: {} in all", format::size(p.total));
    charts::bars(ui, plot, &bars, &label);
}

/// How the transfers of a day ended, in words.
fn ended(day: &Day) -> String {
    let done = (day.done > 0).then(|| format!("{} finished", day.done));
    let failed = (day.failed > 0).then(|| format!("{} failed", day.failed));
    let all: Vec<_> = done.into_iter().chain(failed).collect();
    all.join(", ")
}

fn total(ui: &mut Ui, p: &Period, range: Range) {
    let t = Tokens::of(ui);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        ui.label(RichText::new(format::size(p.total)).font(display(34.0)));
        let Some(more) = change(p.total, p.before) else {
            return;
        };
        let (glyph, color) = match more {
            0.. => (icon::ARROW_UP, t.good),
            _ => (icon::ARROW_DOWN, t.muted),
        };
        // From a very small number to a large one, a percentage says nothing.
        let much = match more.abs() {
            0..=999 => format!("{glyph} {}%", more.abs()),
            _ => format!("{glyph} much more"),
        };
        let text = ui.painter().layout_no_wrap(much, semibold(11.5), t.panel);
        let size = text.size() + vec2(16.0, 6.0);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        ui.painter().rect_filled(rect, size.y / 2.0, color);
        let at = rect.center() - text.size() / 2.0;
        ui.painter().galley(at, text, t.panel);
        let before = match range {
            Range::Week => "the 7 days before",
            Range::Month => "the 30 days before",
            Range::Year => "a year earlier",
        };
        let text = format!("{} {before}", format::size(p.before));
        ui.add(Label::new(small(text).color(t.muted)).truncate());
    });
}

// The calendar

fn planned(ui: &mut Ui, s: &mut State, rect: Rect, days: &[Day]) {
    let t = Tokens::of(ui);
    glass(ui.painter(), t, rect, 14.0, t.raised.gamma_multiply(0.45));
    let now = s.now();
    let today = now.date();
    let month = s.dashboard.month.unwrap_or_else(|| today.first_of_month());
    let chosen = s.dashboard.day.unwrap_or(today);
    let runs = s.runs(month).clone();
    let inside = rect.shrink(12.0);
    within(ui, inside, |ui| {
        let row = vec2(inside.width(), 32.0);
        let (row, _) = ui.allocate_exact_size(row, Sense::hover());
        let name = month.strftime("%B %Y").to_string();
        let middle = Align2::CENTER_CENTER;
        ui.painter()
            .text(row.center(), middle, name, display(14.5), t.text);
        for (glyph, tip, by, left) in [
            (icon::CARET_LEFT, "The month before", -1, row.left()),
            (icon::CARET_RIGHT, "The next month", 1, row.right() - 30.0),
        ] {
            let at = Rect::from_min_size(pos2(left, row.top() + 1.0), vec2(30.0, 30.0));
            if within(ui, at, |ui| round_button(ui, glyph, 30.0, tip)).clicked() {
                s.dashboard.month = month.checked_add(by.months()).ok();
            }
        }
    });

    let pill = 58.0;
    let grid = Rect::from_min_max(
        inside.min + vec2(0.0, 36.0),
        inside.max - vec2(0.0, pill + 8.0),
    );
    let first = month.weekday().to_monday_zero_offset() as i32;
    let last = i32::from(month.days_in_month());
    let weeks = (first + last + 6) / 7;
    let (wide, high) = (grid.width() / 7.0, (grid.height() - 18.0) / weeks as f32);
    for (i, letter) in ["M", "T", "W", "T", "F", "S", "S"].into_iter().enumerate() {
        let at = pos2(grid.left() + (i as f32 + 0.5) * wide, grid.top() + 8.0);
        let middle = Align2::CENTER_CENTER;
        ui.painter()
            .text(at, middle, letter, regular(11.0), t.muted);
    }
    for i in 0..weeks * 7 {
        let at = grid.min + vec2((i % 7) as f32 * wide, 18.0 + (i / 7) as f32 * high);
        let cell = Rect::from_min_size(at, vec2(wide, high)).shrink(1.5);
        let Some(date) = Date::new(month.year(), month.month(), (i - first + 1) as i8)
            .ok()
            .filter(|_| i >= first)
        else {
            hatch(ui.painter(), cell, 7.0, 6.0, (1.5, t.line));
            continue;
        };
        let tally = days.iter().find(|d| d.date == date);
        let coming = runs.get(&date).map_or(0, Vec::len);
        let r = ui.interact(cell, ui.scope_id().with(date.day()), Sense::click());
        let mut label = date.strftime("%-d %B").to_string();
        if coming > 0 {
            label = format!("{label}, {} planned", format::count(coming, "task"));
        }
        r.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, true, date == chosen, &label)
        });
        let over = r.hovered() || r.has_focus();
        let (fill, color) = match (date == today, over) {
            (true, _) => (t.parts[0], Color32::WHITE),
            (_, true) => (t.line, t.text),
            _ => (t.raised, t.text),
        };
        let p = ui.painter();
        p.rect_filled(cell, 7, fill);
        if date == chosen {
            let inside = egui::StrokeKind::Inside;
            p.rect_stroke(cell, 7, (1.5, t.text), inside);
        }
        let middle = Align2::CENTER_CENTER;
        let day = date.day().to_string();
        p.text(cell.center(), middle, day, regular(12.0), color);
        // What was, and what will be.
        let failed = tally.is_some_and(|d| d.failed > 0);
        let dot = match (coming > 0, tally, date == today) {
            (true, _, true) => Some(Color32::WHITE),
            (true, _, _) => Some(t.accent),
            (_, Some(_), _) if failed => Some(t.danger),
            (_, Some(_), true) => Some(Color32::WHITE),
            (_, Some(_), _) => Some(t.good),
            _ => None,
        };
        if let Some(dot) = dot {
            p.circle_filled(cell.center_bottom() - vec2(0.0, 4.0), 1.7, dot);
        }
        if r.clicked() {
            s.dashboard.day = Some(date);
        }
    }

    let mut foot = inside;
    foot.min.y = foot.bottom() - pill;
    glass(ui.painter(), t, foot, 16.0, t.panel);
    let round = foot.left_center() + vec2(27.0, 0.0);
    ui.painter().circle_filled(round, 17.0, t.raised);
    let tally = days.iter().find(|d| d.date == chosen);
    let (glyph, large, note) = of_day(chosen, today, tally, runs.get(&chosen));
    let middle = Align2::CENTER_CENTER;
    ui.painter()
        .text(round, middle, glyph, regular(17.0), t.text);
    let mut text = foot.shrink2(vec2(12.0, 8.0));
    text.min.x = round.x + 27.0;
    let (mut upper, mut lower) = (text, text);
    upper.max.y = text.top() + 25.0;
    lower.min.y = upper.bottom();
    line(ui, upper, &large, display(20.0), t.text);
    line(ui, lower, &note, regular(11.5), t.muted);
}

/// What the calendar says about one day: an icon, a number and a note.
fn of_day(
    day: Date,
    today: Date,
    tally: Option<&Day>,
    runs: Option<&Vec<(jiff::civil::Time, String)>>,
) -> (&'static str, String, String) {
    let name = if day == today {
        "Today".to_owned()
    } else {
        day.strftime("%-d %B").to_string()
    };
    let first = runs.and_then(|r| r.first());
    let next = first.map(|(at, task)| format!("{task}, {}", at.strftime("%H:%M")));
    match (tally, next) {
        (Some(d), next) => {
            let more = next.unwrap_or_else(|| ended(d));
            let note = [name, more].into_iter().filter(|t| !t.is_empty());
            let note = note.collect::<Vec<_>>().join(": ");
            (icon::CHART_BAR, format::size(d.bytes), note)
        }
        (None, Some(next)) => {
            let n = format::count(runs.map_or(0, Vec::len), "task");
            (icon::CLOCK, n, format!("{name}: {next}"))
        }
        (None, None) if day < today => (icon::CALENDAR_BLANK, "Nothing".into(), name),
        (None, None) => (icon::CALENDAR_BLANK, "Nothing planned".into(), name),
    }
}

// Right now

fn now(ui: &mut Ui, s: &mut State, rect: Rect, _: &[Day]) {
    let t = Tokens::of(ui);
    let jobs = s.core().map(|c| c.jobs.jobs()).unwrap_or_default();
    let paused = s.core().is_some_and(|c| c.jobs.is_paused());
    let time = s.now();
    let mut find = rect;
    find.min.y = find.bottom() - 38.0;
    let mut tiles = rect;
    tiles.max.y = find.top() - 10.0;
    tiles.min.y = tiles.bottom() - 72.0;
    let mut text = rect;
    text.max.y = tiles.top() - 6.0;
    within(ui, text, |ui| {
        ui.set_clip_rect(ui.clip_rect().intersect(text));
        head(ui, "Right now", |ui| {
            let tip = "Open transfers";
            if round_button(ui, icon::ARROW_UP_RIGHT, 32.0, tip).clicked() {
                s.screen = Screen::Transfers;
            }
        });
        ui.spacing_mut().item_spacing.y = 4.0;
        if s.places.remotes.is_empty() {
            let text = "Add your cloud storage to browse it, copy files and more.";
            ui.add(Label::new(small(text).color(t.muted)).wrap());
            ui.add_space(4.0);
            if primary_button(ui, "Add a remote").clicked() {
                add_remote(s);
            }
            return;
        }
        if let Some(job) = jobs.iter().rev().find(|j| j.state == JobState::Running) {
            ui.add_space(2.0);
            let width = ui.available_width();
            progress(ui, job_row::fraction(job), width);
            ui.add_space(2.0);
        }
        let all = news(&jobs, paused, next_run(&s.saved, &time), &time);
        let words = small(all.join(" ")).color(t.muted);
        ui.add(Label::new(words).wrap());
        if recent_failures(&jobs, &time) > 0 && ui.link(small("See what went wrong")).clicked() {
            s.screen = Screen::Transfers;
        }
    });

    let active = jobs.iter().filter(|j| !j.state.is_finished()).count();
    let (word, color) = match (active, paused) {
        (_, true) => ("Paused", t.warn),
        (0, _) => ("Idle", t.muted),
        _ => ("Running", t.parts[0]),
    };
    let mounts = s.core().map(|c| c.mounts.list()).unwrap_or_default();
    let on = mounts.iter().filter(|m| m.state.is_on()).count();
    let left: u64 = mounts.iter().map(|m| waiting(&m.state)).sum();
    let drives = match (on, left) {
        (0, _) => ("Off".to_owned(), t.muted),
        (_, 0) => ("All uploaded".to_owned(), t.good),
        (_, n) => (format!("{n} to upload"), t.warn),
    };
    let half = (tiles.width() - 10.0) / 2.0;
    for (i, name, n, (word, color), to) in [
        (
            0.0,
            "Transfers",
            active,
            (word.to_owned(), color),
            Screen::Transfers,
        ),
        (1.0, "Mounted drives", on, drives, Screen::Mounts),
    ] {
        let at = pos2(tiles.left() + i * (half + 10.0), tiles.top());
        let tile = Rect::from_min_size(at, vec2(half, tiles.height()));
        let r = ui.interact(tile, ui.scope_id().with(name), Sense::click());
        let label = format!("{name}: {n}, {word}");
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
        let over = r.hovered() || r.has_focus();
        let fill = if over { t.line } else { t.raised };
        ui.painter().rect_filled(tile, 14, fill);
        let inside = tile.shrink2(vec2(12.0, 9.0));
        let mut upper = inside;
        upper.set_height(16.0);
        line(ui, upper, name, regular(12.5), t.muted);
        let number = ui
            .painter()
            .layout_no_wrap(n.to_string(), display(24.0), t.text);
        let at = inside.left_bottom() - vec2(0.0, number.size().y);
        let next = at.x + number.size().x + 8.0;
        ui.painter().galley(at, number, t.text);
        let word = ui.painter().layout_no_wrap(word, semibold(11.0), t.panel);
        let size = word.size() + vec2(14.0, 5.0);
        let at = pos2(next, inside.bottom() - size.y - 5.0);
        let back = Rect::from_min_size(at, size);
        if back.right() <= tile.right() - 4.0 {
            ui.painter().rect_filled(back, size.y / 2.0, color);
            let at = back.center() - word.size() / 2.0;
            ui.painter().galley(at, word, t.panel);
        }
        if r.clicked() {
            s.screen = to;
        }
    }
    let text = "Find a remote, task or command";
    if within(ui, find, |ui| {
        search_box(ui, find.width(), text, "Find anything")
    })
    .clicked()
    {
        s.toggle_palette();
    }
}

fn waiting(state: &MountState) -> u64 {
    match state {
        MountState::On { pending, .. } | MountState::Unmounting { pending, .. } => {
            pending.unwrap_or(0)
        }
        _ => 0,
    }
}

// Storage

/// More places than there are colors share the last part.
struct Slice {
    name: String,
    value: i64,
    color: Color32,
    tip: String,
}

fn slices(s: &State, t: Tokens) -> Vec<Slice> {
    let spaces = &s.dashboard.spaces;
    let known = spaces.iter().filter(|s| s.total.is_some()).count();
    // The same color for a place in both views.
    let colors = colors(spaces.len(), known);
    let (mut out, mut rest, mut names) = (vec![], 0, vec![]);
    for (i, space) in spaces.iter().enumerate() {
        let value = match s.dashboard.free {
            true => space.free(),
            false => Some(space.used),
        };
        let Some(value) = value else {
            continue;
        };
        let name = space.at.root_name().to_owned();
        let Some(&color) = colors.get(i) else {
            rest += value;
            names.push(name);
            continue;
        };
        let used = format::size(space.used);
        let tip = match space.total {
            Some(total) => format!("{used} of {} used", format::size(total)),
            None => format!("{used} used"),
        };
        out.push(Slice {
            name,
            value,
            color: t.parts[color],
            tip,
        });
    }
    if rest > 0 {
        out.push(Slice {
            name: "Others".into(),
            value: rest,
            color: t.shine,
            tip: names.join(", "),
        });
    }
    out
}

fn storage(ui: &mut Ui, s: &mut State, rect: Rect, _: &[Day]) {
    let t = Tokens::of(ui);
    let mut foot = rect;
    foot.min.y = foot.bottom() - 46.0;
    within(ui, rect, |ui| {
        head(ui, "Storage", |ui| {
            let on = usize::from(s.dashboard.free);
            if let Some(i) = segments(ui, &["Used", "Free"], on) {
                s.dashboard.free = i == 1;
            }
        });
    });
    let all = slices(s, t);
    let mut body = rect;
    body.min.y += 44.0;
    body.max.y = foot.top() - 10.0;
    if all.is_empty() {
        let text = if s.dashboard.asking {
            "Asking your storage how full it is…"
        } else {
            "Nothing says how full it is."
        };
        let middle = Align2::CENTER_CENTER;
        ui.painter()
            .text(body.center(), middle, text, regular(13.0), t.muted);
        return;
    }
    let sum: i64 = all.iter().map(|a| a.value).sum();
    let size = body.height().min(body.width() * 0.46);
    let ring = Rect::from_center_size(
        pos2(body.left() + size / 2.0 + 2.0, body.center().y),
        vec2(size, size),
    );
    let parts: Vec<_> = all.iter().map(|a| (part(a.value, sum), a.color)).collect();
    let word = if s.dashboard.free { "Free" } else { "Used" };
    let label = format!("{word} space: {} in all", format::size(sum));
    let over = charts::donut(ui, ring, &parts, &label);
    let (large, note) = match over {
        Some(i) => (percent(parts[i].0), all[i].name.clone()),
        None => (format::size(sum), format!("{word} in all")),
    };
    let middle = Align2::CENTER_CENTER;
    let p = ui.painter();
    let up = ring.center() - vec2(0.0, size * 0.04);
    p.text(up, middle, large, display(size * 0.135), t.text);
    let down = Rect::from_center_size(
        ring.center() + vec2(0.0, size * 0.075),
        vec2(size * 0.52, 14.0),
    );
    let note = p.layout_no_wrap(note, regular(11.0), t.muted);
    let at = pos2(
        (down.center().x - note.size().x / 2.0).max(down.left()),
        down.top(),
    );
    p.with_clip_rect(down.expand(1.0)).galley(at, note, t.muted);

    let mut names = body;
    names.min.x = ring.right() + 14.0;
    let high = (names.height() / all.len() as f32).min(24.0);
    let top = names.center().y - high * all.len() as f32 / 2.0;
    for (i, a) in all.iter().enumerate() {
        let at = pos2(names.left(), top + i as f32 * high);
        let row = Rect::from_min_size(at, vec2(names.width(), high));
        let r = ui.interact(row, ui.scope_id().with(("place", i)), Sense::hover());
        let value = format::size(a.value);
        let label = format!("{}: {value}", a.name);
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &label));
        let y = row.center().y;
        let p = ui.painter();
        p.circle_filled(pos2(row.left() + 4.0, y), 4.0, a.color);
        let right = Align2::RIGHT_CENTER;
        let end = p.text(row.right_center(), right, value, regular(12.0), t.muted);
        let mut name = row;
        name.min.x += 15.0;
        name.max.x = end.left() - 6.0;
        let color = if over == Some(i) { t.text } else { t.muted };
        line(ui, name, &a.name, regular(12.5), color);
        r.on_hover_text(&a.tip);
    }

    ui.painter()
        .rect_filled(foot, 14, t.raised.gamma_multiply(0.7));
    let full = |a: &&crate::dashboard::Space| a.total.map(|t| part(a.used, t));
    let spaces = s.dashboard.spaces.iter();
    let fullest = spaces.max_by(|a, b| full(a).partial_cmp(&full(b)).expect("no NaN"));
    let fullest = fullest.and_then(|a| Some((a.at.root_name(), full(&a)?)));
    let mut text = match fullest {
        Some((name, part)) => format!("{name} is the fullest, with {} used.", percent(part)),
        None => String::new(),
    };
    if s.dashboard.unknown > 0 {
        let n = format::count(s.dashboard.unknown, "place");
        text.push_str(&format!(" {n} can't say."));
    }
    let nearly = fullest.is_some_and(|f| f.1 >= 0.9);
    let (glyph, color) = match nearly {
        true => (icon::WARNING, t.warn),
        false => (icon::CHART_DONUT, t.muted),
    };
    let left = Align2::LEFT_CENTER;
    let at = foot.left_center() + vec2(13.0, 0.0);
    ui.painter().text(at, left, glyph, regular(16.0), color);
    let mut words = foot.shrink2(vec2(8.0, 0.0));
    words.min.x += 32.0;
    words.max.x -= 30.0;
    line(ui, words, text.trim(), regular(12.0), t.muted);
    let at = Rect::from_center_size(foot.right_center() - vec2(22.0, 0.0), vec2(28.0, 28.0));
    let again = within(ui, at, |ui| {
        round_button(ui, icon::ARROW_CLOCKWISE, 28.0, "Ask again")
    });
    if again.clicked() {
        s.look_at_space(true);
    }
}

// The latest transfers

fn latest(ui: &mut Ui, s: &mut State, rect: Rect, days: &[Day]) {
    let t = Tokens::of(ui);
    let jobs = s.core().map(|c| c.jobs.jobs()).unwrap_or_default();
    let now = s.now();
    within(ui, rect, |ui| {
        head(ui, "Latest transfers", |ui| {
            if round_button(ui, icon::PLUS, 32.0, "Create a task").clicked() {
                s.show(Dialog::Task(Box::new(Edit::blank())));
            }
        });
        let from = now.date().saturating_sub(30.days());
        if let Some(good) = success(days, from) {
            let size = vec2(rect.width(), 32.0);
            let (row, r) = ui.allocate_exact_size(size, Sense::hover());
            let label = format!("{} finished without a problem in 30 days", percent(good));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &label));
            let p = ui.painter();
            p.rect_filled(row, 16, t.raised);
            let (left, right) = (Align2::LEFT_CENTER, Align2::RIGHT_CENTER);
            let at = row.left_center() + vec2(13.0, 0.0);
            let name = p.text(at, left, "Went well", regular(12.0), t.muted);
            let at = row.right_center() - vec2(13.0, 0.0);
            p.text(at, right, percent(good), semibold(12.0), t.text);
            let bars = Rect::from_x_y_ranges(
                name.right() + 10.0..=at.x - 40.0,
                row.top() + 9.0..=row.bottom() - 9.0,
            );
            charts::meter(ui, bars, good, t.parts[4]);
            r.on_hover_text(label);
        }
        if jobs.is_empty() {
            ui.add_space(16.0);
            let text = "There are none yet. In Files, select something and press F5 to copy it.";
            ui.add(Label::new(small(text).color(t.muted)).wrap());
            return;
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add_space(4.0);
        let room = rect.bottom() - 28.0 - ui.cursor().top();
        let n = ((room / 40.0) as usize).max(1);
        for job in jobs.iter().take(n) {
            row(ui, job, now.date());
        }
    });
    let mut foot = rect;
    foot.min.y = foot.bottom() - 24.0;
    let clicked = within(ui, foot, |ui| {
        ui.spacing_mut().button_padding.x = 0.0;
        let text = format!("View all transfers  {}", icon::ARROW_UP_RIGHT);
        let text = RichText::new(text).font(semibold(12.5));
        let button = Button::new(text)
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::NONE);
        ui.add(button).clicked()
    });
    if clicked {
        s.screen = Screen::Transfers;
    }
}

fn row(ui: &mut Ui, job: &Job, today: Date) {
    let t = Tokens::of(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    let faint = Stroke::new(1.0, t.line.gamma_multiply(0.7));
    ui.painter().hline(rect.x_range(), rect.bottom(), faint);
    let (word, color) = match job.state {
        JobState::Queued => ("Waiting", t.muted),
        JobState::Starting | JobState::Running => ("Running", t.parts[0]),
        JobState::Succeeded => ("Finished", t.good),
        JobState::Failed => ("Failed", t.danger),
        JobState::Cancelled => ("Stopped", t.muted),
        JobState::Interrupted => ("Cut off", t.warn),
    };
    let (day, time) = match job.finished_at {
        Some(at) => format::day_and_time(at as i64, today),
        None if job.state.is_finished() => Default::default(),
        None => ("Now".into(), job_row::percent(job_row::fraction(job))),
    };
    let mut left = rect;
    left.set_width(50.0);
    let (mut upper, mut lower) = (left, left);
    upper.max.y = rect.center().y + 1.0;
    lower.min.y = rect.center().y - 1.0;
    line(ui, upper, &day, regular(12.0), t.text);
    line(ui, lower, &time, regular(11.0), t.muted);
    let size = format::size(job.stats.bytes);
    let end = ui.painter().text(
        rect.right_center(),
        Align2::RIGHT_CENTER,
        size,
        semibold(12.0),
        t.text,
    );
    let mut rest = rect;
    rest.min.x = left.right() + 4.0;
    rest.max.x = end.left() - 8.0;
    let at = Rect::from_min_max(rest.min + vec2(0.0, 9.0), rest.max);
    let state = within(ui, at, |ui| chip(ui, color, word));
    rest.min.x = state.rect.right() + 10.0;
    if rest.width() > 30.0 {
        line(ui, rest, &job_title(&job.spec), regular(12.5), t.text);
    }
    // What was put inside moved the next row up.
    ui.advance_cursor_after_rect(rect);
}
