//! When a task runs by itself.
use super::{Done, buttons, choose, problem, title, transfer, waiting};
use crate::{
    format,
    screens::shell::primary_button,
    theme::{Tokens, semibold},
    widgets::option_form::{error_text, input},
};
use eframe::egui::{ComboBox, RichText, Ui};
use jiff::ZonedDateTime;
use rt_core::{
    jobs::{Existing, JobKind},
    preview::Preview,
    schedule::{Clock, Schedule, WEEKDAYS, When, next},
    tasks::Task,
};
use tokio::task::AbortHandle;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Shape {
    Minutes,
    Hours,
    Daily,
    Weekly,
    Monthly,
    Custom,
}

impl Shape {
    const ALL: [(Self, &str); 6] = [
        (Self::Minutes, "Every few minutes"),
        (Self::Hours, "Every few hours"),
        (Self::Daily, "Every day"),
        (Self::Weekly, "On some days of the week"),
        (Self::Monthly, "Once a month"),
        (Self::Custom, "Other (cron)"),
    ];
}

pub struct Plan {
    pub task: Task,
    shape: Shape,
    minutes: u8,
    hours: u8,
    clock: String,
    days: [bool; 7],
    day: Option<u8>,
    custom: String,
    on: bool,
    catch_up: bool,
    /// `None` until the preview suggests one.
    limit: Option<String>,
    /// What the task would do now. Only syncs have one.
    pub preview: Option<Result<Preview, String>>,
    pub job: Option<AbortHandle>,
    pub error: Option<String>,
}

impl Plan {
    pub fn new(task: Task, job: Option<AbortHandle>) -> Self {
        let old = task.schedule.as_ref();
        let when = When::read(old.map_or("0 20 * * *", |s| &s.when));
        let mut p = Self {
            shape: Shape::Daily,
            minutes: 30,
            hours: 6,
            clock: "20:00".into(),
            days: [false, true, true, true, true, true, false],
            day: Some(1),
            custom: when.cron(),
            on: old.is_none_or(|s| s.on),
            catch_up: old.is_none_or(|s| s.catch_up),
            limit: old.map(|s| s.max_delete.to_string()),
            task,
            preview: None,
            job,
            error: None,
        };
        let clock = match when {
            When::Minutes(n) => {
                (p.shape, p.minutes) = (Shape::Minutes, n);
                None
            }
            When::Hours(n) => {
                (p.shape, p.hours) = (Shape::Hours, n);
                None
            }
            When::Daily(c) => Some(c),
            When::Weekly(days, c) => {
                (p.shape, p.days) = (Shape::Weekly, days);
                Some(c)
            }
            When::Monthly(day, c) => {
                (p.shape, p.day) = (Shape::Monthly, day);
                Some(c)
            }
            When::Custom(_) => {
                p.shape = Shape::Custom;
                None
            }
        };
        if let Some(c) = clock {
            p.clock = c.to_string();
        }
        p
    }

    fn is_sync(&self) -> bool {
        self.task.spec.kind.is_sync()
    }

    fn when(&self) -> Result<When, String> {
        let clock = || {
            let parts = self.clock.trim().split_once(':');
            let read = |t: &str, below: u8| t.trim().parse().ok().filter(|n| *n < below);
            let clock = parts.and_then(|(h, m)| {
                Some(Clock {
                    hour: read(h, 24)?,
                    minute: read(m, 60)?,
                })
            });
            clock.ok_or("Enter a time such as 20:00.".to_owned())
        };
        Ok(match self.shape {
            Shape::Minutes => When::Minutes(self.minutes),
            Shape::Hours => When::Hours(self.hours),
            Shape::Daily => When::Daily(clock()?),
            Shape::Weekly if self.days == [false; 7] => return Err("Choose a day.".into()),
            Shape::Weekly => When::Weekly(self.days, clock()?),
            Shape::Monthly => When::Monthly(self.day, clock()?),
            Shape::Custom => When::Custom(self.custom.trim().to_owned()),
        })
    }

    pub fn finish(&self, now: &ZonedDateTime) -> Result<Schedule, String> {
        let when = self.when()?.cron();
        if next(&when, now).is_none() {
            return Err(
                "There is no such time. A cron pattern has five parts, such as 0 20 * * *.".into(),
            );
        }
        let old = self.task.schedule.clone();
        let agreed = match &self.preview {
            _ if !self.is_sync() => Some(0),
            Some(Ok(p)) if !p.first => Some(p.deletes.len() + p.back_deletes.len()),
            _ => None,
        };
        let mut new = match (agreed, old) {
            (Some(shown), _) => Schedule::new(&when, &self.task.spec, shown, now),
            // Nothing runs, so there is nothing to agree to.
            (None, Some(old)) if !self.on => old,
            _ => return Err("Wait until you can see what this task would do.".into()),
        };
        if let Some(limit) = self.limit.as_ref().filter(|_| self.is_sync()) {
            let limit = limit.trim().parse();
            new.max_delete = limit.map_err(|_| "Enter how many files may be deleted.")?;
        }
        (new.when, new.on, new.catch_up) = (when, self.on, self.catch_up);
        Ok(new)
    }
}

pub(super) fn show(ui: &mut Ui, d: &mut Plan, now: &ZonedDateTime) -> Done {
    title(ui, &format!("Schedule {}", d.task.name));
    transfer::scrolled(ui, 60.0, |ui| fields(ui, d, now));
    let plan = d.finish(now);
    if let Some(e) = &d.error {
        error_text(ui, e);
    }
    let old = d.task.schedule.is_some();
    let mut remove = false;
    let done = buttons(ui, |ui| {
        let save = ui.add_enabled_ui(plan.is_ok(), |ui| primary_button(ui, "Save"));
        remove = old && ui.button("Remove schedule").clicked();
        save.inner.clicked()
    });
    if remove {
        return Done::SaveSchedule { remove };
    }
    choose(done, Done::SaveSchedule { remove })
}

fn fields(ui: &mut Ui, d: &mut Plan, now: &ZonedDateTime) {
    let t = Tokens::of(ui);
    ui.checkbox(&mut d.on, "Run this task by itself");
    let text = "It runs while Remotarium is open, also when its window is closed.";
    ui.label(RichText::new(text).color(t.muted));
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let label = ui.label("How often");
        let name = |s: Shape| Shape::ALL.iter().find(|(x, _)| *x == s).map_or("", |x| x.1);
        ComboBox::from_id_salt("shape")
            .width(220.0)
            .selected_text(name(d.shape))
            .show_ui(ui, |ui| {
                for (shape, text) in Shape::ALL {
                    ui.selectable_value(&mut d.shape, shape, text);
                }
            })
            .response
            .labelled_by(label.id);
    });
    let number = |ui: &mut Ui, id: &str, value: &mut u8, all: &[u8], unit: &str| {
        ui.horizontal(|ui| {
            let label = ui.label("Every");
            ComboBox::from_id_salt(id)
                .selected_text(format!("{value} {unit}"))
                .show_ui(ui, |ui| {
                    for n in all {
                        ui.selectable_value(value, *n, format!("{n} {unit}"));
                    }
                })
                .response
                .labelled_by(label.id);
        });
    };
    match d.shape {
        Shape::Minutes => number(ui, "min", &mut d.minutes, &[5, 10, 15, 20, 30], "minutes"),
        Shape::Hours => number(ui, "hours", &mut d.hours, &[1, 2, 3, 4, 6, 8, 12], "hours"),
        Shape::Daily => {}
        Shape::Weekly => {
            ui.horizontal(|ui| {
                for i in [1, 2, 3, 4, 5, 6, 0] {
                    ui.checkbox(&mut d.days[i], WEEKDAYS[i]);
                }
            });
        }
        Shape::Monthly => {
            ui.horizontal(|ui| {
                let label = ui.label("On");
                let name = |day: Option<u8>| match day {
                    Some(n) => format!("day {n}"),
                    None => "the last day".into(),
                };
                ComboBox::from_id_salt("day")
                    .selected_text(name(d.day))
                    .show_ui(ui, |ui| {
                        // Later days don't exist in every month.
                        for day in (1..=28).map(Some).chain([None]) {
                            ui.selectable_value(&mut d.day, day, name(day));
                        }
                    })
                    .response
                    .labelled_by(label.id);
            });
        }
        Shape::Custom => {
            let label = ui.label("Minute, hour, day, month and weekday");
            input(ui, &mut d.custom, "0 20 * * *", false).labelled_by(label.id);
        }
    }
    if let Shape::Daily | Shape::Weekly | Shape::Monthly = d.shape {
        ui.horizontal(|ui| {
            let label = ui.label("At");
            ui.scope(|ui| {
                ui.set_max_width(90.0);
                input(ui, &mut d.clock, "20:00", false).labelled_by(label.id);
            });
        });
    }
    match d.when() {
        Err(e) => error_text(ui, &e),
        Ok(when) => match next(&when.cron(), now) {
            Some(at) if d.on => {
                let at = format::date_time(at.timestamp().as_second());
                ui.label(RichText::new(format!("The next run is {at}.")).color(t.muted));
            }
            Some(_) => {}
            None => error_text(ui, "There is no such time."),
        },
    }
    ui.add_space(4.0);
    let text = "If it could not run in time, run it as soon as possible";
    ui.checkbox(&mut d.catch_up, text);
    ui.add_space(8.0);
    agreement(ui, d);
}

/// What the person agrees to by saving.
fn agreement(ui: &mut Ui, d: &mut Plan) {
    let spec = &d.task.spec;
    if !spec.kind.is_sync() {
        let text = match (spec.kind, spec.existing) {
            (JobKind::Move, Existing::Overwrite) => {
                "It moves files without asking, and replaces files at the destination that differ."
            }
            (JobKind::Move, _) => "It moves files without asking.",
            (_, Existing::Overwrite) => {
                "It replaces files at the destination that differ, without asking."
            }
            (_, Existing::ReplaceOlder) => "It replaces older files without asking.",
            (_, Existing::Skip) => "It replaces nothing.",
        };
        ui.label(text);
        return;
    }
    match &d.preview {
        None => waiting(ui, "Checking what it would do now…"),
        Some(Err(e)) => problem(
            ui,
            "This could not be checked, so it can't be scheduled.",
            e,
        ),
        Some(Ok(p)) if p.first => {
            ui.label(
                "Run this task once yourself first. The first run joins both folders, and you \
                 should see what it replaces.",
            );
        }
        Some(Ok(p)) => {
            ui.label(RichText::new("If it ran now, it would do this").font(semibold(14.0)));
            transfer::changes(ui, p, spec);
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
