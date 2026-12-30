//! A sync that started by itself, would delete or replace files, and waits for an answer.
use super::{Done, footer, risk, title, transfer};
use crate::{
    format,
    screens::shell::danger_button,
    theme::Tokens,
    widgets::changes::{self, Shown},
};
use eframe::egui::{RichText, Ui};
use rt_core::safety::Risk;
use rt_core::{
    jobs::{JobId, JobSpec, Question},
    preview::Preview,
};

pub struct Asking {
    pub job: JobId,
    /// Of its task.
    pub name: String,
    pub spec: JobSpec,
    pub shown: Shown,
    /// Why it looks wrong, if it does.
    pub warning: Option<String>,
    /// When it looked. Seconds since 1970.
    pub at: i64,
    pub typed: String,
    /// When it came up, by the clock of the window.
    pub since: Option<f64>,
}

/// It comes up by itself, maybe right below a click that was meant for something else.
const HOLD: f64 = 0.6;

impl Asking {
    pub fn new(job: JobId, name: String, spec: JobSpec, q: &Question) -> Self {
        Self {
            job,
            name,
            spec,
            shown: q.preview.clone().into(),
            warning: q.warning.clone(),
            at: q.at as i64,
            typed: String::new(),
            since: None,
        }
    }
}

pub(super) fn show(ui: &mut Ui, d: &mut Asking) -> Done {
    let t = Tokens::of(ui);
    title(ui, &format!("{} is waiting for your OK", d.name));
    let mut other = Done::No;
    let ok = transfer::scrolled(ui, 0.0, |ui| {
        changes::route(ui, &d.spec);
        if let Some(why) = &d.warning {
            ui.label(RichText::new(why).color(t.danger));
        }
        if changes::show(ui, &mut d.shown, &d.spec) {
            other = Done::TwoWay;
        }
        ui.add_space(6.0);
        let action = d.spec.sync_action(Preview::default());
        let ok = match action.risk() {
            Risk::Confirm { .. } => true,
            // Everything in a remote is worth a second thought.
            Risk::TypeName { .. } => risk(ui, &action, &mut d.typed, false),
        };
        ui.horizontal(|ui| {
            let text = format!(
                "Nothing has changed yet. Checked {}.",
                format::date_time(d.at)
            );
            ui.label(RichText::new(text).color(t.muted));
            if ui.link("Check again").clicked() {
                other = Done::CheckAgain;
            }
        });
        ok
    });
    let mut done = Done::No;
    let now = ui.input(|i| i.time);
    let wait = *d.since.get_or_insert(now) + HOLD - now;
    if wait > 0.0 {
        ui.ctx().request_repaint_after_secs(wait as f32);
    }
    footer(ui, |ui| {
        let sync = ui.add_enabled_ui(ok && wait <= 0.0, |ui| danger_button(ui, "Sync"));
        if sync.inner.clicked() {
            done = Done::Answer(true);
        }
        let tip = "Nothing changes. It asks again after the next change.";
        if ui.button("Not now").on_hover_text(tip).clicked() {
            done = Done::Answer(false);
        }
        if ui.button("Edit task").clicked() {
            done = Done::EditTask;
        }
    });
    if done == Done::No { other } else { done }
}
