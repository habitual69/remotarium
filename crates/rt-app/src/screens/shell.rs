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
    Sense, Stroke, Ui, lerp, pos2, vec2,
};
use egui_phosphor::regular as icon;
use rt_core::{daemon::DaemonState, jobs::Job};

const NAV: [(Screen, &str, &str); 10] = [
    (Screen::Dashboard, icon::HOUSE, "Dashboard"),
    (Screen::Files, icon::FOLDER, "Files"),
    (Screen::Remotes, icon::CLOUD, "Remotes"),
    (Screen::Transfers, icon::ARROWS_DOWN_UP, "Transfers"),
    (Screen::Downloads, icon::DOWNLOAD_SIMPLE, "Downloads"),
    (Screen::Mounts, icon::HARD_DRIVE, "Mounts"),
    (Screen::Shares, icon::SHARE_NETWORK, "Shares"),
    (Screen::Tasks, icon::CALENDAR_CHECK, "Tasks"),
    (Screen::Tools, icon::TOOLBOX, "Tools"),
    (Screen::Settings, icon::GEAR_SIX, "Settings"),
];

const NARROW: f32 = 66.0;
const WIDE: f32 = 204.0;
/// One entry of the sidebar.
const STEP: f32 = 44.0;

/// From 0 to 1 while the sidebar opens.
fn opened(ctx: &egui::Context, s: &State) -> f32 {
    ctx.animate_bool_with_time(Id::unique("sidebar"), s.wide, 0.12)
}

pub fn sidebar_width(ctx: &egui::Context, s: &State) -> f32 {
    lerp(NARROW..=WIDE, opened(ctx, s))
}

/// The sidebar, from the top of the window to its bottom: pictures, and names if it is wide.
pub fn sidebar(ui: &mut Ui, s: &mut State) {
    let t = Tokens::of(ui);
    let mounts = s.core().map(|c| c.mounts.list()).unwrap_or_default();
    let mounted = mounts.iter().filter(|m| m.state.is_on()).count();
    let news = s.newer_rclone.is_some() || s.newer_app.is_some();
    let open = opened(ui.ctx(), s);
    Panel::left("sidebar")
        .exact_size(sidebar_width(ui.ctx(), s))
        .resizable(false)
        .show_separator_line(false)
        .frame(Frame::new())
        .show(ui, |ui| {
            let whole = ui.max_rect();
            let mut rect = whole.shrink(10.0);
            rect.max.x = whole.right();
            ui.set_clip_rect(ui.clip_rect().intersect(rect));
            glass(ui.painter(), t, rect, (NARROW - 10.0) / 2.0, t.panel);
            let mut top = whole;
            top.set_height(frame::HEIGHT);
            frame::grip(ui, top, "sidebar", s.dialog.is_some());
            // The pictures stay where they are.
            let x = rect.left() + (NARROW - 10.0) / 2.0;
            let logo = pos2(x, rect.top() + 28.0);
            frame::logo(ui, Rect::from_center_size(logo, vec2(28.0, 28.0)));
            let title = logo + vec2(23.0, 0.0);
            let left = Align2::LEFT_CENTER;
            let color = t.text.gamma_multiply(open);
            ui.painter()
                .text(title, left, "Remotarium", display(15.5), color);

            let below = logo + vec2(0.0, 40.0);
            let beside = pos2(rect.right() - 23.0, logo.y);
            let at = below + (beside - below) * open;
            let label = match s.wide {
                true => "Hide names (Ctrl+B)",
                false => "Show names (Ctrl+B)",
            };
            let square = Rect::from_center_size(at, vec2(34.0, 34.0));
            let r = ui.interact(square, Id::unique("widen"), Sense::click());
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
            entry(ui, &r, (icon::SIDEBAR_SIMPLE, ""), false, 0.0);
            if r.on_hover_text(label).clicked() {
                s.widen(!s.wide);
            }

            let row = |y: f32, height: f32| {
                let across = rect.left() + 6.0..=rect.right() - 6.0;
                Rect::from_x_y_ranges(across, y..=y + height)
            };
            let quit = row(rect.bottom() - 50.0, STEP);
            // Right below the button, which is next to the logo in a wide sidebar.
            let first = rect.top() + lerp(94.0..=58.0, open);
            let step = ((quit.top() - first) / NAV.len() as f32).min(STEP);
            for (i, (screen, glyph, label)) in NAV.into_iter().enumerate() {
                let count = match screen {
                    Screen::Transfers => s.active_jobs(),
                    Screen::Downloads => s.active_downloads(),
                    Screen::Mounts => mounted,
                    Screen::Shares => s.shared(),
                    Screen::Tools => s.commands(),
                    Screen::Settings => usize::from(news),
                    _ => 0,
                };
                let item = row(first + i as f32 * step, step);
                let on = s.screen == screen;
                let r = ui.interact(item, Id::unique(("sidebar", label)), Sense::click());
                r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, label));
                entry(ui, &r, (glyph, label), on, open);
                if count > 0 {
                    let note = (screen != Screen::Settings).then(|| count.to_string());
                    badge(ui, item, note, open);
                }
                if r.clicked() {
                    s.screen = screen;
                }
                if !s.wide {
                    r.on_hover_text(label);
                }
            }
            let label = "Quit Remotarium";
            let r = ui.interact(quit, Id::unique(label), Sense::click());
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
            entry(ui, &r, (icon::SIGN_OUT, label), false, open);
            if r.clicked() {
                s.ask_quit();
            }
            if !s.wide {
                r.on_hover_text(label);
            }
        });
}

/// A picture with its name, which is as clear as the sidebar is open.
fn entry(ui: &Ui, r: &egui::Response, what: (&str, &str), on: bool, open: f32) {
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
    let middle = back.left_center() + vec2(back.width().min(38.0) / 2.0, 0.0);
    ui.painter()
        .text(middle, Align2::CENTER_CENTER, what.0, font, color);
    if open > 0.0 {
        let font = if on { semibold(13.5) } else { regular(13.5) };
        let at = middle + vec2(29.0, 0.0);
        let color = color.gamma_multiply(open);
        ui.painter()
            .text(at, Align2::LEFT_CENTER, what.1, font, color);
    }
}

/// How many things are on there, or only a dot.
fn badge(ui: &Ui, item: Rect, text: Option<String>, open: f32) {
    let t = Tokens::of(ui);
    // At the corner of the picture, or at the end of the row.
    let corner = item.right_top() + vec2(-10.0, 10.0);
    let at = corner + (item.right_center() - vec2(18.0, 0.0) - corner) * open;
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
    let button = |ui: &mut Ui| {
        // Smaller than buttons with text.
        ui.spacing_mut().interact_size.y = 0.0;
        ui.spacing_mut().button_padding = vec2(4.0, 4.0);
        let glyph = RichText::new(glyph).size(17.0).color(t.muted);
        let button = Button::new(glyph).fill(Color32::TRANSPARENT);
        ui.add_sized([30.0, 30.0], button.stroke(Stroke::NONE))
    };
    let r = ui.scope(button).inner.on_hover_text(tip);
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
