//! Running, waiting and finished transfers.
use crate::{
    dialogs::limit_box,
    format,
    screens::shell::top,
    state::{State, sentence},
    theme::{Tokens, display, semibold},
    widgets::{charts, glass::tile, job_row},
};
use eframe::egui::{Frame, Margin, RichText, ScrollArea, Ui};
use egui_phosphor::regular as icon;
use rt_core::jobs::{Job, JobState};

pub fn show(ui: &mut Ui, s: &mut State) {
    let Some(jobs) = s.core().map(|c| c.jobs.clone()) else {
        return;
    };
    let t = Tokens::of(ui);
    let all = jobs.jobs();
    let (done, open): (Vec<_>, Vec<_>) = all.iter().partition(|j| j.state.is_finished());
    let (waiting, running): (Vec<_>, Vec<_>) =
        open.into_iter().partition(|j| j.state == JobState::Queued);
    Frame::new()
        .inner_margin(Margin::symmetric(22, 18))
        .show(ui, |ui| {
            top(ui, "Queue and history", |ui| {
                    let paused = jobs.is_paused();
                    let text = if paused {
                        format!("{}  Resume queue", icon::PLAY)
                    } else {
                        format!("{}  Pause queue", icon::PAUSE)
                    };
                    let tip = "Transfers already running continue.";
                    if ui.button(text).on_hover_text(tip).clicked() {
                        jobs.set_paused(!paused);
                    }
                    let current = jobs.total_limit();
                    let r = match limit_box(ui, "limit", current.as_deref()) {
                        Ok((r, new)) => {
                            s.set_limit(new);
                            r
                        }
                        Err(r) => r,
                    };
                    let label = ui.label(RichText::new("Total speed limit").color(t.muted));
                    r.labelled_by(label.id);
            });
            if !running.is_empty() || s.traffic.is_moving() {
                speeds(ui, s);
            }
            ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                if all.is_empty() {
                    ui.add_space(40.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new("No transfers yet").font(semibold(16.0)));
                        ui.label(
                            RichText::new("In Files, select something and press F5 to copy it to the other pane.")
                                .color(t.muted),
                        );
                    });
                }
                section(ui, s, "Running", running.iter().rev().copied());
                section(ui, s, "Waiting", waiting.iter().rev().copied());
                section(ui, s, "Finished", done.iter().copied());
                if !done.is_empty() {
                    ui.add_space(8.0);
                    if ui.button("Clear finished").clicked()
                        && let Err(e) = jobs.clear_finished()
                    {
                        s.notify(sentence(&e.to_string()));
                    }
                }
            });
        });
}

/// How fast it went during the last minute.
fn speeds(ui: &mut Ui, s: &State) {
    let t = Tokens::of(ui);
    let [up, down] = s.speeds();
    tile(t).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_width(150.0);
                for (glyph, tint, value, what) in [
                    (icon::ARROW_UP, t.up, up, "Sending"),
                    (icon::ARROW_DOWN, t.down, down, "Receiving"),
                ] {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(glyph).size(14.0).color(tint));
                        ui.label(RichText::new(what).color(t.muted));
                    });
                    ui.label(RichText::new(format::speed(value)).font(display(18.0)));
                }
            });
            charts::traffic(ui, &s.traffic.samples, 104.0);
        });
    });
}

fn section<'a>(ui: &mut Ui, s: &mut State, title: &str, jobs: impl Iterator<Item = &'a Job>) {
    let t = Tokens::of(ui);
    let mut jobs = jobs.peekable();
    if jobs.peek().is_none() {
        return;
    }
    ui.add_space(10.0);
    ui.label(RichText::new(title).font(semibold(13.0)).color(t.muted));
    ui.add_space(2.0);
    for job in jobs {
        job_row::show(ui, s, job);
    }
}
