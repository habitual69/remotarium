//! What is around every screen: navigation, status and the running transfer.
use crate::{
    dialogs::fold,
    format,
    state::{Screen, State, job_title},
    theme::{RADIUS, ROUND, Tokens, regular, semibold},
    widgets::{
        charts::{self, part, percent},
        job_row,
    },
};
use eframe::egui::{
    self, Align2, Button, Color32, CornerRadius, Frame, Id, Label, Margin, Panel, ProgressBar,
    Rect, RichText, Sense, Stroke, Ui, pos2, vec2,
};
use egui_phosphor::regular as icon;
use rt_core::{daemon::DaemonState, jobs::Job};

type Nav = (Screen, &'static str, &'static str);
const NAV: [(&str, &[Nav]); 2] = [
    (
        "EXPLORER",
        &[
            (Screen::Files, icon::FOLDER, "Files"),
            (Screen::Remotes, icon::CLOUD, "Remotes"),
            (Screen::Transfers, icon::ARROWS_DOWN_UP, "Transfers"),
            (Screen::Mounts, icon::HARD_DRIVE, "Mounts"),
        ],
    ),
    (
        "SHARING & TOOLS",
        &[
            (Screen::Shares, icon::SHARE_NETWORK, "Shares"),
            (Screen::Tasks, icon::LIST_CHECKS, "Tasks"),
            (Screen::Tools, icon::TOOLBOX, "Tools"),
            (Screen::Settings, icon::GEAR, "Settings"),
        ],
    ),
];

/// How much room the picture of the storage needs below the list of screens.
const STORAGE: f32 = 196.0;

pub fn sidebar(ui: &mut Ui, s: &mut State) {
    let t = Tokens::of(ui);
    let active = s.active_jobs();
    let mounts = s.core().map(|c| c.mounts.list()).unwrap_or_default();
    let mounted = mounts.iter().filter(|m| m.state.is_on()).count();
    let shared = s.shared();
    let news = s.newer_rclone.is_some() || s.newer_app.is_some();
    Panel::left("sidebar")
        .exact_size(188.0)
        .resizable(false)
        .frame(
            Frame::new()
                .fill(t.panel)
                .inner_margin(Margin::symmetric(12, 10)),
        )
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (section, screens) in NAV {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().interact_size.y = 20.0;
                    ui.add_space(4.0);
                    ui.label(RichText::new(section).font(semibold(11.5)).color(t.muted));
                });
                for (screen, glyph, label) in screens {
                    let count = match screen {
                        Screen::Remotes => s.places.remotes.len(),
                        Screen::Transfers => active,
                        Screen::Mounts => mounted,
                        Screen::Shares => shared,
                        Screen::Tools => s.commands(),
                        _ => 0,
                    };
                    let count = match count {
                        0 if *screen == Screen::Settings && news => "new".into(),
                        0 => String::new(),
                        n => n.to_string(),
                    };
                    nav_item(ui, &mut s.screen, *screen, glyph, label, &count);
                }
                ui.add_space(8.0);
            }
            let room = ui.available_height();
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                if room >= STORAGE && storage(ui, s) {
                    return;
                }
                ui.horizontal(|ui| {
                    ui.add_space(4.0);
                    let text = RichText::new(engine(s)).font(regular(12.0));
                    ui.label(text.color(t.muted));
                });
            });
        });
}

/// What rclone is doing.
fn engine(s: &State) -> String {
    match s.daemon_state() {
        Some(DaemonState::Ready { version }) => {
            format!("rclone {}", version.trim_start_matches('v'))
        }
        Some(DaemonState::Restarting { .. }) => "Restarting rclone…".into(),
        Some(DaemonState::Failed(_)) => "rclone stopped".into(),
        _ => "Starting rclone…".into(),
    }
}

/// How full the drive in the active pane is. `false` if that is unknown.
fn storage(ui: &mut Ui, s: &State) -> bool {
    let t = Tokens::of(ui);
    let about = s.pane(s.active).tab().about;
    let Some((free, total)) = about.and_then(|a| a.free.zip(a.total)) else {
        return false;
    };
    let [up, down] = s.speeds();
    let size = vec2(ui.available_width(), STORAGE - 12.0);
    ui.allocate_ui_with_layout(size, egui::Layout::top_down(egui::Align::Min), |ui| {
        Frame::new()
            .fill(t.raised.gamma_multiply(0.45))
            .stroke((1.0, t.line))
            .corner_radius(ROUND)
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_min_size(size - vec2(24.0, 20.0));
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.spacing_mut().interact_size.y = 16.0;
                ui.vertical_centered(|ui| {
                    let free_part = part(free, total);
                    let text = percent(free_part);
                    let tip = format!("{text} free");
                    let r = charts::ring(ui, 72.0, 7.0, &[(free_part, t.up)], &tip);
                    charts::in_ring(ui, r.rect, &text, "", 17.0);
                    ui.add_space(2.0);
                    let text = format!("{} free of {}", format::size(free), format::size(total));
                    ui.label(RichText::new(text).font(regular(12.0)).color(t.muted));
                });
                for (glyph, tint, name, value) in [
                    (icon::ARROW_UP, t.up, "Upload", up),
                    (icon::ARROW_DOWN, t.down, "Download", down),
                ] {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(RichText::new(glyph).size(13.0).color(tint));
                        ui.label(RichText::new(name).font(regular(12.0)).color(t.muted));
                        let right = egui::Layout::right_to_left(egui::Align::Center);
                        ui.with_layout(right, |ui| {
                            ui.label(RichText::new(format::speed(value)).font(regular(12.0)));
                        });
                    });
                }
                let (line, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 5.0), Sense::hover());
                hline(ui, line, line.center().y);
                ui.label(RichText::new(engine(s)).font(regular(12.0)).color(t.muted));
            });
    });
    true
}

/// The rounded box that a screen or a pane is in. Fills all the room there is.
pub fn card<R>(ui: &mut Ui, border: Color32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let t = Tokens::of(ui);
    let rect = ui.available_rect_before_wrap();
    ui.painter().rect(
        rect,
        CornerRadius::same(ROUND),
        t.panel,
        (1.0, border),
        egui::StrokeKind::Inside,
    );
    let inside = rect.shrink(1.0);
    let r = ui.scope_builder(egui::UiBuilder::new().max_rect(inside), |ui| {
        ui.set_clip_rect(ui.clip_rect().intersect(inside));
        add(ui)
    });
    ui.advance_cursor_after_rect(rect);
    r.inner
}

pub fn icon_text(ui: &mut Ui, glyph: &str, tint: Color32, text: &str) {
    let t = Tokens::of(ui);
    ui.horizontal(|ui| {
        ui.spacing_mut().interact_size.y = 16.0;
        ui.label(RichText::new(glyph).size(14.0).color(tint));
        ui.label(RichText::new(text).size(13.0).color(t.muted));
    });
}

/// One line at the bottom of the window: is everything all right?
pub fn status_bar(ui: &mut Ui, s: &State) {
    let t = Tokens::of(ui);
    let (color, text) = match s.daemon_state() {
        Some(DaemonState::Ready { .. }) => (t.up, "Connected to rclone".to_owned()),
        Some(DaemonState::Failed(_)) => (t.danger, engine(s)),
        _ => (t.warn, engine(s)),
    };
    let limit = s.core().and_then(|c| c.jobs.total_limit());
    let limit = match limit {
        Some(l) => format!("Speed limit: {} MB/s", l.trim_end_matches('M')),
        None => "Speed limit: none".into(),
    };
    let jobs = s.core().map(|c| c.jobs.jobs()).unwrap_or_default();
    let syncs = |j: &&rt_core::jobs::Job| j.spec.kind.is_sync() && !j.state.is_finished();
    let sync = if jobs.iter().any(|j| syncs(&j)) {
        "Sync: running"
    } else {
        "Sync: idle"
    };
    Panel::bottom("status")
        .exact_size(26.0)
        .resizable(false)
        .show_separator_line(false)
        .frame(
            Frame::new()
                .fill(t.panel)
                .inner_margin(Margin::symmetric(16, 0)),
        )
        .show(ui, |ui| {
            let band = ui.max_rect().expand2(vec2(16.0, 0.0));
            hline(ui, band, band.top());
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let (dot, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                ui.painter().circle_filled(dot.center(), 4.0, color);
                let jobs = format!("Active jobs: {}", s.active_jobs());
                for (i, text) in [text, jobs, limit, sync.into()].into_iter().enumerate() {
                    if i > 0 {
                        let (gap, _) = ui.allocate_exact_size(vec2(1.0, 12.0), Sense::hover());
                        ui.painter().rect_filled(gap, 0, t.line);
                    }
                    ui.label(RichText::new(text).font(regular(12.0)).color(t.muted));
                }
            });
        });
}

/// Below every screen: the running transfer, and short ways to the screens used most.
pub fn dock(ui: &mut Ui, s: &mut State) {
    let job = running(s).filter(|_| s.screen != Screen::Transfers);
    let window = ui.ctx().content_rect().size();
    let small = window.y < 680.0 || window.x < 1080.0 && job.is_some();
    if small && job.is_none() {
        return;
    }
    Panel::bottom("dock")
        .exact_size(54.0)
        .resizable(false)
        .show_separator_line(false)
        .frame(Frame::new().inner_margin(Margin {
            left: 14,
            right: 14,
            top: 0,
            bottom: 10,
        }))
        .show(ui, |ui| {
            let rect = ui.max_rect();
            let width = DOCK.len() as f32 * 40.0 + 8.0;
            let Some((job, waiting)) = job else {
                let middle = Rect::from_center_size(rect.center(), vec2(width, rect.height()));
                return dock_items(ui, s, middle);
            };
            let mut left = rect;
            if !small {
                let mut right = rect;
                right.set_left(rect.right() - width);
                left.set_right(right.left() - 12.0);
                dock_items(ui, s, right);
            }
            ui.scope_builder(egui::UiBuilder::new().max_rect(left), |ui| {
                let t = Tokens::of(ui);
                card(ui, t.line, |ui| {
                    let inside = Frame::new().inner_margin(Margin::symmetric(12, 0));
                    inside.show(ui, |ui| transfer(ui, s, &job, waiting));
                });
            });
        });
}

const DOCK: [(Screen, &str, &str); 6] = [
    (Screen::Files, icon::SQUARES_FOUR, "Go to Files"),
    (Screen::Tasks, icon::ARROWS_CLOCKWISE, "Go to Tasks"),
    (Screen::Mounts, icon::FOLDER, "Go to Mounts"),
    (Screen::Transfers, icon::PULSE, "Go to Transfers"),
    (Screen::Settings, icon::GEAR, "Go to Settings"),
    (Screen::Tools, icon::TERMINAL_WINDOW, "Go to Tools"),
];

fn dock_items(ui: &mut Ui, s: &mut State, rect: Rect) {
    let t = Tokens::of(ui);
    let round = CornerRadius::same(ROUND + 2);
    let border = (1.0, t.line);
    let inside = egui::StrokeKind::Inside;
    ui.painter().rect(rect, round, t.panel, border, inside);
    for (i, (screen, glyph, label)) in DOCK.into_iter().enumerate() {
        let left = rect.left() + 4.0 + i as f32 * 40.0;
        let item = Rect::from_min_size(pos2(left, rect.top()), vec2(40.0, rect.height()));
        let on = s.screen == screen;
        let r = ui.interact(item, Id::unique(label), Sense::click());
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, label));
        let back = item.shrink2(vec2(3.0, 5.0));
        let over = r.hovered() || r.has_focus();
        if on || over {
            let line = if on { t.accent } else { t.line };
            let round = CornerRadius::same(RADIUS);
            ui.painter()
                .rect(back, round, t.raised, (1.0, line), inside);
        }
        let color = if on || over { t.text } else { t.muted };
        let middle = Align2::CENTER_CENTER;
        ui.painter()
            .text(item.center(), middle, glyph, regular(19.0), color);
        if r.on_hover_text(label).clicked() {
            s.screen = screen;
        }
    }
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

fn nav_item(ui: &mut Ui, current: &mut Screen, screen: Screen, glyph: &str, label: &str, n: &str) {
    let t = Tokens::of(ui);
    let selected = *current == screen;
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, selected, label));
    let fill = if selected {
        t.fill
    } else if resp.hovered() || resp.has_focus() {
        t.raised
    } else {
        Color32::TRANSPARENT
    };
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(RADIUS), fill);
    let (color, font) = if selected {
        (t.on_accent, semibold(14.0))
    } else {
        (t.text, regular(14.0))
    };
    let y = rect.center().y;
    let tint = if selected { t.on_accent } else { t.muted };
    p.text(
        pos2(rect.left() + 10.0, y),
        Align2::LEFT_CENTER,
        glyph,
        regular(18.0),
        tint,
    );
    p.text(
        pos2(rect.left() + 38.0, y),
        Align2::LEFT_CENTER,
        label,
        font,
        color,
    );
    if !n.is_empty() {
        let n = p.layout_no_wrap(n.to_owned(), regular(12.0), tint);
        let size = vec2(n.size().x.max(8.0) + 12.0, 18.0);
        let at = Rect::from_center_size(pos2(rect.right() - 8.0 - size.x / 2.0, y), size);
        if !selected {
            p.rect_filled(at, CornerRadius::same(9), t.raised);
        }
        p.galley(at.center() - n.size() / 2.0, n, tint);
    }
    if resp.clicked() {
        *current = screen;
    }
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
            .fill(t.accent),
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
    filled(ui, text, t.danger, t.bg)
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
