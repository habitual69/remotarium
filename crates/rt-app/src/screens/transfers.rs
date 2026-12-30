//! Running, waiting and finished transfers.
use crate::{
    dialogs::limit_box,
    format,
    screens::shell::top,
    state::{State, sentence},
    theme::{Tokens, display, semibold},
    widgets::{charts, glass::tile, job_row, use_row},
};
use eframe::egui::{Frame, Margin, RichText, ScrollArea, Ui};
use egui_phosphor::regular as icon;
use rt_core::{
    activity::Use,
    jobs::{Job, JobState},
};

pub fn show(ui: &mut Ui, s: &mut State) {
    let Some(jobs) = s.core().map(|c| c.jobs.clone()) else {
        return;
    };
    let t = Tokens::of(ui);
    let all = jobs.jobs();
    let (done, open): (Vec<_>, Vec<_>) = all.iter().partition(|j| j.state.is_finished());
    let (asking, open): (Vec<_>, Vec<_>) =
        open.into_iter().partition(|j| j.state == JobState::Asking);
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
                let uses = s.uses();
                if all.is_empty() && uses.is_empty() {
                    ui.add_space(40.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new("No transfers yet").font(semibold(16.0)));
                        ui.label(
                            RichText::new("In Files, select something and press F5 to copy it to the other pane.")
                                .color(t.muted),
                        );
                    });
                }
                section(ui, s, "Waiting for your OK", asking.iter().rev().copied());
                section(ui, s, "Running", running.iter().rev().copied());
                section(ui, s, "Waiting", waiting.iter().rev().copied());
                let (now, before): (Vec<_>, Vec<_>) = uses.iter().partition(|u| u.active);
                files(ui, s, "In use now", &now);
                files(ui, s, "Played and opened", &before);
                section(ui, s, "Finished", done.iter().copied());
                if !done.is_empty() {
                    ui.add_space(8.0);
                    if ui.button("Clear finished").clicked()
                        && let Err(e) = jobs.clear_finished()
                    {
                        s.complain(sentence(&e.to_string()));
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

/// Files that are played, opened or saved on a drive. Many at once would hide the transfers.
fn files(ui: &mut Ui, s: &State, title: &str, uses: &[&Use]) {
    const FEW: usize = 4;
    let t = Tokens::of(ui);
    if uses.is_empty() {
        return;
    }
    ui.add_space(10.0);
    ui.label(RichText::new(title).font(semibold(13.0)).color(t.muted));
    ui.add_space(2.0);
    let id = ui.scope_id().with(("all", title));
    let whole = ui.data(|d| d.get_temp(id)).unwrap_or(false);
    tile(t).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        let n = if whole { uses.len() } else { FEW };
        for u in uses.iter().take(n) {
            use_row::show(ui, &s.use_line(u, t));
        }
    });
    if uses.len() > FEW {
        let text = match whole {
            true => "Show fewer".to_owned(),
            false => format!("Show all {}", uses.len()),
        };
        if ui.button(text).clicked() {
            ui.data_mut(|d| d.insert_temp(id, !whole));
        }
    }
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
