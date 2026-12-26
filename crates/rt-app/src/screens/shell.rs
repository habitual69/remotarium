//! What is around every screen: navigation, and the running transfer.
use super::frame;
use crate::{
    dialogs::fold,
    state::{Screen, State, job_title},
    theme::{Tokens, display, regular, semibold, solid},
    widgets::{glass::glass, job_row},
};
use eframe::egui::{
    self, Align2, Button, Color32, Frame, Id, Label, Margin, Panel, ProgressBar, Rect, RichText,
    Sense, Stroke, Ui, pos2, vec2,
};
use egui_phosphor::regular as icon;
use rt_core::{daemon::DaemonState, jobs::Job};

const NAV: [(Screen, &str, &str); 9] = [
    (Screen::Dashboard, icon::HOUSE, "Dashboard"),
    (Screen::Files, icon::FOLDER, "Files"),
    (Screen::Remotes, icon::CLOUD, "Remotes"),
    (Screen::Transfers, icon::ARROWS_DOWN_UP, "Transfers"),
    (Screen::Mounts, icon::HARD_DRIVE, "Mounts"),
    (Screen::Shares, icon::SHARE_NETWORK, "Shares"),
    (Screen::Tasks, icon::CALENDAR_CHECK, "Tasks"),
    (Screen::Tools, icon::TOOLBOX, "Tools"),
    (Screen::Settings, icon::GEAR_SIX, "Settings"),
];

pub const RAIL: f32 = 66.0;
/// One entry of the rail.
const STEP: f32 = 44.0;

/// The rail at the left edge, from the top of the window to its bottom.
pub fn rail(ui: &mut Ui, s: &mut State) {
    let t = Tokens::of(ui);
    let mounts = s.core().map(|c| c.mounts.list()).unwrap_or_default();
    let mounted = mounts.iter().filter(|m| m.state.is_on()).count();
    let news = s.newer_rclone.is_some() || s.newer_app.is_some();
    Panel::left("rail")
        .exact_size(RAIL)
        .resizable(false)
        .show_separator_line(false)
        .frame(Frame::new())
        .show(ui, |ui| {
            let whole = ui.max_rect();
            let mut rect = whole.shrink(10.0);
            rect.max.x = whole.right();
            glass(ui.painter(), t, rect, rect.width() / 2.0, t.panel);
            let mut top = whole;
            top.set_height(frame::HEIGHT);
            frame::grip(ui, top, "rail", s.dialog.is_some());
            let x = rect.center().x;
            let at = pos2(x, rect.top() + 28.0);
            frame::logo(ui, Rect::from_center_size(at, vec2(28.0, 28.0)));

            let size = vec2(STEP, STEP);
            let quit = Rect::from_center_size(pos2(x, rect.bottom() - 28.0), size);
            let room = rect.top() + 54.0..=quit.top();
            let height = NAV.len() as f32 * STEP;
            let middle = (room.start() + room.end()) / 2.0;
            let first = (middle - height / 2.0).max(*room.start());
            for (i, (screen, glyph, label)) in NAV.into_iter().enumerate() {
                let count = match screen {
                    Screen::Transfers => s.active_jobs(),
                    Screen::Mounts => mounted,
                    Screen::Shares => s.shared(),
                    Screen::Tools => s.commands(),
                    Screen::Settings => usize::from(news),
                    _ => 0,
                };
                let at = pos2(x - STEP / 2.0, first + i as f32 * STEP);
                let item = Rect::from_min_size(at, size);
                let on = s.screen == screen;
                let r = ui.interact(item, Id::unique(("rail", label)), Sense::click());
                r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, label));
                entry(ui, &r, glyph, on);
                if count > 0 {
                    let note = (screen != Screen::Settings).then(|| count.to_string());
                    badge(ui, item, note);
                }
                if r.clicked() {
                    s.screen = screen;
                }
                r.on_hover_text(label);
            }
            let label = "Quit Remotarium";
            let r = ui.interact(quit, Id::unique(label), Sense::click());
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
            entry(ui, &r, icon::SIGN_OUT, false);
            if r.on_hover_text(label).clicked() {
                s.ask_quit();
            }
        });
}

fn entry(ui: &Ui, r: &egui::Response, glyph: &str, on: bool) {
    let t = Tokens::of(ui);
    let over = r.hovered() || r.has_focus();
    let (fill, color) = match (on, over) {
        (true, _) => (t.fill, t.on_accent),
        (_, true) => (t.raised, t.text),
        _ => (Color32::TRANSPARENT, t.muted),
    };
    let back = r.rect.shrink(3.0);
    ui.painter().rect_filled(back, 12, fill);
    let font = if on { solid(19.0) } else { regular(19.0) };
    let middle = Align2::CENTER_CENTER;
    ui.painter().text(back.center(), middle, glyph, font, color);
}

/// How many things are on there, or only a dot.
fn badge(ui: &Ui, item: Rect, text: Option<String>) {
    let t = Tokens::of(ui);
    let at = item.right_top() + vec2(-10.0, 10.0);
    let p = ui.painter();
    let Some(text) = text else {
        p.circle(at, 4.5, t.parts[0], (2.0, t.panel));
        return;
    };
    let text = p.layout_no_wrap(text, semibold(10.0), Color32::WHITE);
    let size = vec2(text.size().x.max(6.0) + 9.0, 15.0);
    let back = Rect::from_center_size(at, size);
    let outside = egui::StrokeKind::Outside;
    p.rect(back, 7, t.parts[0], (2.0, t.panel), outside);
    p.galley(back.center() - text.size() / 2.0, text, Color32::WHITE);
}

/// What rclone is doing.
pub fn engine(s: &State) -> String {
    match s.daemon_state() {
        Some(DaemonState::Ready { version }) => {
            format!("rclone {}", version.trim_start_matches('v'))
        }
        Some(DaemonState::Restarting { .. }) => "Restarting rclone…".into(),
        Some(DaemonState::Failed(_)) => "rclone stopped".into(),
        _ => "Starting rclone…".into(),
    }
}

/// Below every screen that does not show it anyway: the running transfer.
pub fn transfer_bar(ui: &mut Ui, s: &State) {
    if matches!(s.screen, Screen::Transfers | Screen::Dashboard) {
        return;
    }
    let Some((job, waiting)) = running(s) else {
        return;
    };
    let t = Tokens::of(ui);
    Panel::bottom("transfer_bar")
        .exact_size(56.0)
        .resizable(false)
        .show_separator_line(false)
        .frame(Frame::new().inner_margin(Margin {
            left: 10,
            right: 10,
            top: 0,
            bottom: 10,
        }))
        .show(ui, |ui| {
            let rect = ui.max_rect();
            glass(ui.painter(), t, rect, rect.height() / 2.0, t.panel);
            let inside = rect.shrink2(vec2(18.0, 0.0));
            ui.scope_builder(egui::UiBuilder::new().max_rect(inside), |ui| {
                transfer(ui, s, &job, waiting);
            });
        });
}

/// What a screen is about, with its buttons at the right.
pub fn top(ui: &mut Ui, title: &str, buttons: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            buttons(ui);
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add(Label::new(RichText::new(title).font(display(17.0))).truncate());
            });
        });
    });
    ui.add_space(12.0);
}

/// One line of text inside `rect`, cut off where it does not fit. For rows that are a button as
/// a whole, where a label of its own would be read out twice.
pub fn line(ui: &Ui, rect: Rect, text: &str, font: egui::FontId, color: Color32) {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width());
    let text = ui.painter().layout_job(job);
    let at = pos2(rect.left(), rect.center().y - text.size().y / 2.0);
    ui.painter().galley(at, text, color);
}

/// The transfer that runs now, and how many wait behind it.
fn running(s: &State) -> Option<(Job, usize)> {
    let all = s.core()?.jobs.jobs();
    let mut open = all.iter().rev().filter(|j| !j.state.is_finished());
    let job = open.next()?.clone();
    Some((job, open.count()))
}

fn transfer(ui: &mut Ui, s: &State, job: &Job, waiting: usize) {
    let Some(jobs) = s.core().map(|c| c.jobs.clone()) else {
        return;
    };
    let t = Tokens::of(ui);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if icon_button(ui, icon::X, "Stop this transfer").clicked() {
            jobs.stop(job.id);
        }
        let paused = jobs.is_paused();
        let (glyph, tip) = if paused {
            (icon::PLAY, "Resume the queue")
        } else {
            (
                icon::PAUSE,
                "Pause the queue. The current transfer continues.",
            )
        };
        if icon_button(ui, glyph, tip).clicked() {
            jobs.set_paused(!paused);
        }
        if waiting > 0 {
            ui.label(RichText::new(format!("{waiting} more")).color(t.muted));
        }
        for text in job_row::rate(job) {
            ui.label(text);
        }
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.label(RichText::new(icon::ARROW_RIGHT).size(18.0).color(t.accent));
            let done = job_row::fraction(job);
            let title = format!("{} to {}", job_title(&job.spec), job.spec.to.display());
            let room = (ui.available_width() - 270.0).max(80.0);
            ui.scope(|ui| {
                ui.set_max_width(room);
                ui.add(Label::new(title).truncate());
            });
            progress(ui, done, 180.0);
            ui.label(RichText::new(job_row::percent(done)).font(semibold(14.0)));
        });
    });
}

/// Something that is not over yet, above every screen.
fn banner(ui: &mut Ui, id: &str, add: impl FnOnce(&mut Ui)) {
    let t = Tokens::of(ui);
    Panel::top(Id::unique(id))
        .resizable(false)
        .frame(
            Frame::new()
                .fill(t.panel)
                .inner_margin(Margin::symmetric(16, 8)),
        )
        .show(ui, add);
}

/// Says that rclone is down, with a way out.
pub fn trouble(ui: &mut Ui, s: &mut State) {
    let t = Tokens::of(ui);
    if s.quit_when_done {
        banner(ui, "quit_when_done", |ui| {
            ui.horizontal(|ui| {
                ui.label("Remotarium quits when everything is finished.");
                if ui.button("Keep it open").clicked() {
                    s.quit_when_done = false;
                }
            });
        });
    }
    let (text, details) = match s.daemon_state() {
        Some(DaemonState::Restarting { .. }) => ("rclone stopped. Restarting it…", None),
        Some(DaemonState::Failed(e)) => (
            "rclone keeps stopping, so nothing can be read or copied.",
            Some(e),
        ),
        _ => return,
    };
    banner(ui, "trouble", |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(icon::WARNING).size(18.0).color(t.warn));
            ui.label(text);
            if details.is_some() && ui.button("Start again").clicked() {
                s.locate();
            }
        });
        if let Some(d) = details {
            fold(ui, &d);
        }
    });
}

pub fn progress(ui: &mut Ui, value: f32, width: f32) {
    let t = Tokens::of(ui);
    ui.add(
        ProgressBar::new(value)
            .desired_width(width)
            .desired_height(6.0)
            .corner_radius(3)
            .fill(t.parts[0]),
    );
}

pub fn icon_button(ui: &mut Ui, glyph: &str, tip: &str) -> egui::Response {
    let t = Tokens::of(ui);
    let r = ui
        .add_sized(
            [30.0, 30.0],
            Button::new(RichText::new(glyph).size(17.0).color(t.muted))
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::NONE),
        )
        .on_hover_text(tip);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
    r
}

pub fn primary_button(ui: &mut Ui, text: &str) -> egui::Response {
    let t = Tokens::of(ui);
    filled(ui, text, t.fill, t.on_accent)
}

/// For actions that delete.
pub fn danger_button(ui: &mut Ui, text: &str) -> egui::Response {
    let t = Tokens::of(ui);
    filled(ui, text, t.danger, t.panel)
}

fn filled(ui: &mut Ui, text: &str, fill: Color32, color: Color32) -> egui::Response {
    ui.add(
        Button::new(RichText::new(text).font(semibold(14.0)).color(color))
            .fill(fill)
            .stroke(Stroke::NONE),
    )
}

pub fn hline(ui: &Ui, rect: Rect, y: f32) {
    let t = Tokens::of(ui);
    ui.painter()
        .hline(rect.x_range(), y, Stroke::new(1.0, t.line));
}
