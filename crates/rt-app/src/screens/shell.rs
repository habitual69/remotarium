//! Window frame: sidebar navigation and the transfer bar.
use crate::{
    dialogs::fold,
    state::{Screen, State, job_title},
    theme::{RADIUS, Tokens, regular, semibold},
    widgets::job_row,
};
use eframe::egui::{
    self, Align2, Button, Color32, CornerRadius, Frame, Id, Label, Margin, Panel, ProgressBar,
    Rect, RichText, Sense, Stroke, Ui, pos2, vec2,
};
use egui_phosphor::regular as icon;
use rt_core::daemon::DaemonState;

const NAV: [(Screen, &str, &str); 7] = [
    (Screen::Files, icon::FOLDERS, "Files"),
    (Screen::Remotes, icon::CLOUD, "Remotes"),
    (Screen::Transfers, icon::ARROWS_DOWN_UP, "Transfers"),
    (Screen::Mounts, icon::HARD_DRIVES, "Mounts"),
    (Screen::Shares, icon::SHARE_NETWORK, "Shares"),
    (Screen::Tasks, icon::LIST_CHECKS, "Tasks"),
    (Screen::Tools, icon::TOOLBOX, "Tools"),
];

pub fn sidebar(ui: &mut Ui, s: &mut State) {
    let t = Tokens::of(ui);
    let status = match s.daemon_state() {
        Some(DaemonState::Ready { version }) => {
            format!("rclone {}", version.trim_start_matches('v'))
        }
        Some(DaemonState::Restarting { .. }) => "Restarting rclone…".into(),
        Some(DaemonState::Failed(_)) => "rclone stopped".into(),
        _ => "Starting rclone…".into(),
    };
    let active = s.active_jobs();
    let mounts = s.core().map(|c| c.mounts.list()).unwrap_or_default();
    let mounted = mounts.iter().filter(|m| m.state.is_on()).count();
    let shared = s.shared();
    Panel::left("sidebar")
        .exact_size(184.0)
        .resizable(false)
        .frame(
            Frame::new()
                .fill(t.panel)
                .inner_margin(Margin::symmetric(10, 14)),
        )
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.label(RichText::new("Remotarium").font(semibold(16.0)));
                let right = egui::Layout::right_to_left(egui::Align::Center);
                ui.with_layout(right, |ui| {
                    let text = "Search everything (Ctrl+K)";
                    if icon_button(ui, icon::MAGNIFYING_GLASS, text).clicked() {
                        s.toggle_palette();
                    }
                });
            });
            ui.add_space(14.0);
            for (screen, glyph, label) in NAV {
                let count = match screen {
                    Screen::Remotes => s.places.remotes.len(),
                    Screen::Transfers => active,
                    Screen::Mounts => mounted,
                    Screen::Shares => shared,
                    Screen::Tools => s.commands(),
                    _ => 0,
                };
                let count = if count == 0 {
                    String::new()
                } else {
                    count.to_string()
                };
                nav_item(ui, &mut s.screen, screen, glyph, label, &count);
            }
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.label(RichText::new(status).font(regular(12.0)).color(t.muted));
                });
                ui.add_space(4.0);
                nav_item(
                    ui,
                    &mut s.screen,
                    Screen::Settings,
                    icon::GEAR,
                    "Settings",
                    if s.newer_rclone.is_some() || s.newer_app.is_some() {
                        "new"
                    } else {
                        ""
                    },
                );
            });
        });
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
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, selected, label));
    let fill = if selected {
        t.selection
    } else if resp.hovered() || resp.has_focus() {
        t.raised
    } else {
        Color32::TRANSPARENT
    };
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(RADIUS), fill);
    let (color, font) = if selected {
        (t.text, semibold(14.0))
    } else {
        (t.text, regular(14.0))
    };
    let y = rect.center().y;
    let tint = if selected { t.accent } else { t.muted };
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
    p.text(
        pos2(rect.right() - 10.0, y),
        Align2::RIGHT_CENTER,
        n,
        regular(12.0),
        t.muted,
    );
    if resp.clicked() {
        *current = screen;
    }
}

/// The running transfer, on every screen but Transfers. Hidden when there is none.
pub fn transfer_bar(ui: &mut Ui, s: &mut State) {
    let Some(jobs) = s.core().map(|c| c.jobs.clone()) else {
        return;
    };
    let all = jobs.jobs();
    let mut open = all.iter().rev().filter(|j| !j.state.is_finished());
    let Some(job) = open.next() else { return };
    let waiting = open.count();
    let t = Tokens::of(ui);
    Panel::bottom("transfer_bar")
        .exact_size(52.0)
        .resizable(false)
        .frame(
            Frame::new()
                .fill(t.panel)
                .inner_margin(Margin::symmetric(16, 0)),
        )
        .show(ui, |ui| {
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
    filled(ui, text, t.accent, t.on_accent)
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
