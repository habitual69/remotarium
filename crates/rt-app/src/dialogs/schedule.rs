//! When a task runs by itself, and what a person agrees to with that.
use super::{Done, buttons, choose, problem, risk, row, times::Times, title, transfer};
use crate::widgets::loader;
use crate::{
    screens::shell::primary_button,
    theme::{Tokens, semibold},
    widgets::{
        glass::check,
        option_form::{error_text, input},
    },
};
use eframe::egui::{RichText, Ui};
use jiff::{ZonedDateTime, civil::Date};
use rt_core::{
    jobs::{Existing, JobKind, JobSpec},
    preview::Preview,
    safety::Approved,
    schedule::Schedule,
    tasks::Task,
};
use tokio::task::AbortHandle;
use transfer::Edit;

pub struct Plan {
    /// Its id is 0 if it is saved together with the schedule.
    pub task: Task,
    pub times: Times,
    /// The form that this came from, to go back to.
    pub back: Option<Box<Edit>>,
    /// Whether to run it as soon as it is saved.
    pub run: bool,
    on: bool,
    catch_up: bool,
    /// `None` until the preview suggests one.
    limit: Option<String>,
    /// What the task would do now. Only syncs have one.
    pub preview: Option<Result<Preview, String>>,
    /// What its remotes stand for now.
    pub places: Option<Result<String, String>>,
    /// The name of a whole remote that would be changed.
    pub typed: String,
    pub job: Option<AbortHandle>,
    pub error: Option<String>,
}

impl Plan {
    pub fn new(task: Task, job: Option<AbortHandle>, now: &ZonedDateTime) -> Self {
        let old = task.schedule.as_ref();
        Self {
            times: old.map_or_else(|| Times::daily(now), |s| Times::of(s, now)),
            back: None,
            run: false,
            on: old.is_none_or(|s| s.on),
            catch_up: old.is_none_or(|s| s.catch_up),
            limit: old.map(|s| s.max_delete.to_string()),
            task,
            preview: None,
            places: None,
            typed: String::new(),
            job,
            error: None,
        }
    }

    /// For a task that nothing was planned for.
    pub fn on_day(&mut self, day: Date, now: &ZonedDateTime) {
        self.on = true;
        self.times = Times::once(day, now);
        self.times.repeat(self.is_sync());
    }

    /// Chosen in the form of the task.
    pub fn runs_at(&mut self, times: Times) {
        (self.on, self.times) = (true, times);
    }

    fn is_sync(&self) -> bool {
        self.task.spec.kind.is_sync()
    }

    /// Whether nothing is missing to agree. Without the preview, which may be long.
    fn is_ready(&self, now: &ZonedDateTime) -> bool {
        let known = !self.is_sync() || matches!(self.preview, Some(Ok(_)));
        let typed = || {
            let action = self.task.spec.sync_action(Preview::default());
            !self.is_sync() || action.approve(&self.typed).is_ok()
        };
        let agrees = known && matches!(self.places, Some(Ok(_))) && typed();
        // Nothing runs while it is off, so there is nothing to agree to.
        let ok = agrees || (!self.on && self.task.schedule.is_some());
        ok && self.times.check(now).is_ok()
    }

    /// Both folders were never joined, which a person has to start.
    fn is_first(&self) -> bool {
        self.on && matches!(&self.preview, Some(Ok(p)) if p.first)
    }
    /// The first run of a two-way sync, which starts at once.
    pub fn first_run(&self) -> Option<(JobSpec, Approved)> {
        let preview = self.preview.as_ref()?.as_ref().ok()?;
        let spec = self.task.spec.clone();
        let approved = spec.sync_action(preview.clone()).approve(&self.typed);
        self.is_first().then_some((spec, approved.ok()?))
    }

    pub fn finish(&self, now: &ZonedDateTime) -> Result<Schedule, String> {
        self.times.check(now)?;
        let spec = &self.task.spec;
        let text = String::new();
        let mut new = match (&self.places, &self.preview, self.task.schedule.clone()) {
            (Some(Ok(places)), Some(Ok(p)), _) if self.is_sync() => {
                let action = spec.sync_action(p.clone());
                let approved = action.approve(&self.typed).map_err(|e| e.to_string())?;
                Schedule::new(&text, spec, places.clone(), Some(&approved), now)
                    .map_err(|e| e.to_string())?
            }
            (Some(Ok(places)), _, _) if !self.is_sync() => {
                Schedule::new(&text, spec, places.clone(), None, now).map_err(|e| e.to_string())?
            }
            (_, _, Some(old)) if !self.on => old,
            _ => return Err("Wait until you can see what this task would do.".into()),
        };
        if let Some(limit) = self.limit.as_ref().filter(|_| self.is_sync()) {
            let limit = limit.trim().parse();
            new.max_delete = limit.map_err(|_| "Enter how many files may be deleted.")?;
        }
        self.times.put(&mut new, now)?;
        (new.on, new.catch_up) = (self.on, self.catch_up);
        Ok(new)
    }
}

pub(super) fn show(ui: &mut Ui, d: &mut Plan, now: &ZonedDateTime) -> Done {
    title(ui, &format!("Schedule {}", d.task.name));
    transfer::scrolled(ui, 30.0, |ui| fields(ui, d, now));
    let ready = d.is_ready(now);
    if let Some(e) = &d.error {
        error_text(ui, e);
    }
    let old = d.task.schedule.is_some() && d.back.is_none();
    let text = match (d.is_first(), d.back.is_some()) {
        (true, _) => "Sync now and schedule",
        (_, true) => "Schedule",
        _ => "Save",
    };
    let (mut remove, mut back) = (false, false);
    let done = buttons(ui, |ui| {
        let save = ui.add_enabled_ui(ready, |ui| primary_button(ui, text));
        remove = old && ui.button("Remove schedule").clicked();
        back = d.back.is_some() && ui.button("Back").clicked();
        save.inner.clicked()
    });
    if remove {
        return Done::SaveSchedule { remove };
    }
    if back {
        return Done::Back;
    }
    choose(done, Done::SaveSchedule { remove })
}

fn fields(ui: &mut Ui, d: &mut Plan, now: &ZonedDateTime) {
    let t = Tokens::of(ui);
    if d.back.is_some() {
        // All of this was just filled in.
        row(ui, "From", &d.task.spec.from.display());
        row(ui, "To", &d.task.spec.to.display());
        row(ui, "When", &d.times.text(now));
    } else {
        check(ui, &mut d.on, "Run this task by itself");
        let text = "It runs while Remotarium is open, also when its window is closed.";
        ui.label(RichText::new(text).color(t.muted));
        ui.add_space(6.0);
        d.times.show(ui, &d.task.spec, now);
        ui.add_space(4.0);
        let text = match d.times.on_changes() {
            true => "Also run for changes from while Remotarium was closed",
            false => "If it could not run in time, run it as soon as possible",
        };
        check(ui, &mut d.catch_up, text);
    }
    ui.add_space(8.0);
    agreement(ui, d);
}

/// What a copy or move does without asking.
pub(super) fn unasked(spec: &JobSpec) -> &'static str {
    match (spec.kind, spec.existing) {
        (JobKind::Move, Existing::Overwrite) => {
            "It moves files without asking, and replaces files at the destination that differ."
        }
        (JobKind::Move, _) => "It moves files without asking.",
        (_, Existing::Overwrite) => {
            "It replaces files at the destination that differ, without asking."
        }
        (_, Existing::ReplaceOlder) => "It replaces older files without asking.",
        (_, Existing::Skip) => "It replaces nothing.",
    }
}

/// What the person agrees to by saving.
fn agreement(ui: &mut Ui, d: &mut Plan) {
    let spec = &d.task.spec;
    if let Some(Err(e)) = &d.places {
        problem(
            ui,
            "This could not be checked, so it can't be scheduled.",
            e,
        );
        return;
    }
    if !spec.kind.is_sync() {
        row(ui, "From", &spec.from.display());
        row(ui, "To", &spec.to.display());
        ui.label(unasked(spec));
        return;
    }
    match &d.preview {
        None => loader::line(ui, loader::Kind::Chase, "Checking what it would do now…"),
        Some(Err(e)) => problem(
            ui,
            "This could not be checked, so it can't be scheduled.",
            e,
        ),
        Some(Ok(p)) => {
            let text = match p.first {
                true => "These folders were never synced with each other. Now, it does this",
                false => "If it ran now, it would do this",
            };
            ui.label(RichText::new(text).font(semibold(14.0)));
            transfer::changes(ui, p, spec);
            ui.add_space(6.0);
            let action = spec.sync_action(Preview {
                first: p.first,
                ..Preview::default()
            });
            risk(ui, &action, &mut d.typed, false);
            if p.first {
                ui.label("From then on, each run makes changes on either side on the other one, also when files were deleted.");
            }
            let text = "Each run also replaces files that differ, however many there are.";
            ui.label(text);
            let shown = p.deletes.len() + p.back_deletes.len();
            let limit = d.limit.get_or_insert_with(|| shown.max(50).to_string());
            ui.add_space(6.0);
            let text = "Do nothing if more files than this would be deleted";
            let label = ui.label(text);
            ui.scope(|ui| {
                ui.set_max_width(90.0);
                input(ui, limit, "50", false).labelled_by(label.id);
            });
        }
    }
}
