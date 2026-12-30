//! One transfer in the list.
use crate::widgets::glass::tile;
use crate::{
    format,
    screens::shell::{icon_button, primary_button, progress},
    state::{State, advice, job_title, sentence},
    theme::{CONTROL, RADIUS, Tokens, regular, semibold},
};
use eframe::egui::{Align, Color32, Frame, Label, Layout, Margin, RichText, ScrollArea, Ui, vec2};
use egui_phosphor::regular as icon;
use rt_core::jobs::{Job, JobKind, JobState};

pub fn fraction(job: &Job) -> f32 {
    let s = &job.stats;
    if s.total_bytes > 0 {
        (s.bytes as f64 / s.total_bytes as f64).clamp(0.0, 1.0) as f32
    } else {
        0.0
    }
}
/// Rounds down, so it never says 100% early.
pub fn percent(fraction: f32) -> String {
    format!("{}%", (fraction * 100.0) as u32)
}
/// Time left and speed, when known.
pub fn rate(job: &Job) -> Vec<String> {
    let mut out = vec![];
    if job.state == JobState::Running {
        out.extend(job.stats.eta.map(format::eta));
        if job.stats.speed >= 1.0 {
            out.push(format::speed(job.stats.speed));
        }
    }
    out
}

pub fn show(ui: &mut Ui, s: &mut State, job: &Job) {
    let t = Tokens::of(ui);
    let running = matches!(job.state, JobState::Running | JobState::Starting);
    let (glyph, tint) = match job.state {
        JobState::Queued => (icon::CLOCK, t.muted),
        JobState::Asking => (icon::HAND, t.warn),
        JobState::Starting | JobState::Running => (icon::ARROW_RIGHT, t.accent),
        JobState::Succeeded => (icon::CHECK_CIRCLE, t.good),
        JobState::Failed => (icon::WARNING_CIRCLE, t.danger),
        JobState::Cancelled => (icon::PROHIBIT, t.muted),
        JobState::Interrupted => (icon::PLUG, t.warn),
    };
    ui.push_id(job.id, |ui| {
        tile(t).show(ui, |ui| {
            title_line(ui, s, job, glyph, tint);
            if running {
                details(ui, job, t);
            } else {
                note(ui, s, job, tint, t);
            }
        });
    });
}

fn title_line(ui: &mut Ui, s: &mut State, job: &Job, glyph: &str, tint: Color32) {
    let t = Tokens::of(ui);
    let row = vec2(ui.available_width(), CONTROL);
    ui.allocate_ui_with_layout(row, Layout::right_to_left(Align::Center), |ui| {
        actions(ui, s, job);
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.label(RichText::new(glyph).size(18.0).color(tint));
            ui.label(RichText::new(job_title(&job.spec)).font(semibold(14.0)));
            let mut route = format!("{}  to  {}", job.spec.from.display(), job.spec.to.display());
            if let Some(limit) = &job.spec.per_file_limit {
                let limit = limit.trim_end_matches('M');
                route.push_str(&format!("   {limit} MB/s for each file"));
            }
            ui.add(Label::new(RichText::new(route).font(regular(13.0)).color(t.muted)).truncate());
        });
    });
}

fn actions(ui: &mut Ui, s: &mut State, job: &Job) {
    let Some(jobs) = s.core().map(|c| c.jobs.clone()) else {
        return;
    };
    match job.state {
        JobState::Queued => {
            if icon_button(ui, icon::X, "Remove from queue").clicked() {
                jobs.stop(job.id);
            }
        }
        JobState::Starting | JobState::Running => {
            if icon_button(ui, icon::X, "Stop this transfer").clicked() {
                jobs.stop(job.id);
            }
        }
        JobState::Asking => {
            if primary_button(ui, "See changes").clicked() {
                s.open_question(job.id);
            }
            let tip = "Nothing changes. It asks again after the next change.";
            if ui.button("Not now").on_hover_text(tip).clicked() {
                jobs.stop(job.id);
            }
        }
        JobState::Succeeded => {}
        JobState::Failed | JobState::Cancelled | JobState::Interrupted => {
            {
                let text = match job.state {
                    _ if job.spec.kind.is_sync() => "Check again",
                    JobState::Failed if !job.failures.is_empty() => "Retry what failed",
                    JobState::Failed => "Retry",
                    _ => "Resume",
                };
                if ui.button(text).clicked() {
                    s.retry(job.id);
                }
            }
            let told = job.state == JobState::Cancelled;
            if (job.error.is_some() && !told) || !job.failures.is_empty() {
                let open = s.expanded_job == Some(job.id);
                if ui
                    .button(if open { "Hide details" } else { "Details" })
                    .clicked()
                {
                    s.expanded_job = (!open).then_some(job.id);
                }
            }
        }
    }
}

fn details(ui: &mut Ui, job: &Job, t: Tokens) {
    let stats = &job.stats;
    ui.add_space(4.0);
    let width = ui.available_width();
    progress(ui, fraction(job), width);
    ui.horizontal(|ui| {
        ui.label(RichText::new(percent(fraction(job))).font(semibold(14.0)));
        ui.label(format!(
            "{} of {}",
            format::size(stats.bytes),
            format::size(stats.total_bytes)
        ));
        let files = format!(
            "{} of {}",
            stats.transfers,
            format::count(stats.total_transfers as usize, "file")
        );
        ui.label(RichText::new(files).color(t.muted));
        if stats.errors > 0 {
            let n = format::count(stats.errors as usize, "problem");
            ui.label(RichText::new(n).color(t.danger));
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            for text in rate(job) {
                ui.label(text);
            }
        });
    });
    ui.spacing_mut().interact_size.y = 20.0;
    ui.spacing_mut().item_spacing.y = 4.0;
    for file in &stats.transferring {
        let done = if file.size > 0 {
            file.bytes as f32 / file.size as f32
        } else {
            0.0
        };
        ui.horizontal(|ui| {
            let name = vec2(ui.available_width() - 270.0, 22.0);
            ui.allocate_ui_with_layout(name, Layout::left_to_right(Align::Center), |ui| {
                ui.set_min_width(ui.available_width());
                ui.add(Label::new(RichText::new(&file.name).font(regular(13.0))).truncate());
            });
            progress(ui, done, 160.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let speed = format::speed(file.speed_avg);
                ui.label(RichText::new(speed).font(regular(13.0)).color(t.muted));
            });
        });
    }
}

fn note(ui: &mut Ui, s: &State, job: &Job, tint: Color32, t: Tokens) {
    let stats = &job.stats;
    let moved = format!(
        "{}, {}",
        format::count(stats.transfers as usize, "file"),
        format::size(stats.bytes)
    );
    let error = job.error.as_deref().unwrap_or_default();
    let when = job
        .finished_at
        .map_or(String::new(), |t| format::date_time(t as i64));
    let (text, color) = match job.state {
        JobState::Queued => return,
        JobState::Asking => {
            let question = s.core().and_then(|c| c.jobs.question(job.id));
            let Some(q) = question else { return };
            (State::question_text(&q), tint)
        }
        JobState::Succeeded if !job.left.is_empty() => {
            let n = format::count(job.left.len(), "item");
            let text = "stayed where it was, because the destination has files with the same name";
            (format!("Moved, but {n} {text}.  {when}"), t.warn)
        }
        // Moving a folder within one place copies nothing.
        JobState::Succeeded if stats.transfers == 0 && job.spec.kind == JobKind::Move => {
            (format!("Moved.  {when}"), t.muted)
        }
        // rclone counts nothing when everything was already there.
        JobState::Succeeded if stats.transfers == 0 => {
            (format!("Nothing needed copying.  {when}"), t.muted)
        }
        JobState::Succeeded => (format!("{moved}.  {when}"), t.muted),
        JobState::Cancelled if !error.is_empty() => {
            (format!("{}  {when}", sentence(error)), t.muted)
        }
        JobState::Cancelled => (format!("Stopped after {moved}.  {when}"), t.muted),
        JobState::Failed => {
            let what = match job.failures.len() {
                0 => String::new(),
                1 => format!("{} failed. ", job.failures[0].name),
                n => format!("{n} items failed. "),
            };
            let why = advice(error).map_or_else(|| sentence(error), str::to_owned);
            let soon = if job.again {
                " It is tried again soon."
            } else {
                ""
            };
            (format!("{what}{why}{soon}"), tint)
        }
        _ => (format!("{} {moved} finished.", sentence(error)), tint),
    };
    ui.spacing_mut().item_spacing.y = 2.0;
    ui.spacing_mut().interact_size.y = 18.0;
    ui.horizontal(|ui| {
        ui.add_space(27.0);
        ui.add(Label::new(RichText::new(text).font(regular(13.0)).color(color)).truncate());
    });
    if s.expanded_job != Some(job.id) {
        return;
    }
    Frame::new()
        .fill(t.raised.gamma_multiply(0.6))
        .corner_radius(RADIUS)
        .inner_margin(Margin::symmetric(12, 8))
        .outer_margin(Margin {
            left: 27,
            ..Margin::ZERO
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                let line = |ui: &mut Ui, text: String| {
                    ui.add(Label::new(RichText::new(text).font(regular(13.0))).wrap());
                };
                for f in &job.failures {
                    line(ui, format!("{}: {}", f.name, f.error));
                }
                if job.failures.is_empty() {
                    line(ui, error.to_owned());
                }
            });
        });
}
