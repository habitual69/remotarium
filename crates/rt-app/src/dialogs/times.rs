//! Choosing when something runs by itself.
use crate::{
    format,
    theme::Tokens,
    widgets::{
        date_field::date_field,
        glass::{check, picks, segments},
        option_form::{dropdown, error_text, input},
    },
};
use eframe::egui::{Response, RichText, Ui};
use egui_phosphor::regular as icon;
use jiff::{ZonedDateTime, civil::Date};
use rt_core::{
    jobs::{JobKind, JobSpec},
    location::Location,
    schedule::{Clock, Look, Schedule, WEEKDAYS, When, next_from},
    tasks::Task,
    watching::sides,
};

#[derive(Debug, Clone, Copy, PartialEq)]
enum Shape {
    /// Not by itself.
    ByHand,
    Once,
    Daily,
    Weekly,
    Monthly,
    Hours,
    Minutes,
    Custom,
    /// Not at any time, but when files change.
    Changes,
}

impl Shape {
    /// The ones that repeat.
    const REPEAT: [(Self, &str); 6] = [
        (Self::Daily, "Daily"),
        (Self::Weekly, "Weekly"),
        (Self::Monthly, "Monthly"),
        (Self::Hours, "Hours"),
        (Self::Minutes, "Minutes"),
        (Self::Custom, "Cron"),
    ];
}

/// The form as it is filled in.
#[derive(Debug, Clone, PartialEq)]
pub struct Times {
    shape: Shape,
    /// Whether it may also not run by itself.
    optional: bool,
    /// The day of a single run, or the first day of one that repeats.
    pub date: Date,
    clock: String,
    days: [bool; 7],
    day: Option<u8>,
    hours: u8,
    minutes: u8,
    custom: String,
    /// How often to look for changes in cloud storage.
    look: Look,
    /// Whether it runs on changes already, so saving it starts nothing.
    follows: bool,
}

const USUAL: &str = "20:00";

impl Times {
    /// Every evening.
    pub fn daily(now: &ZonedDateTime) -> Self {
        let mut t = Self::once(now.date(), now);
        (t.shape, t.clock) = (Shape::Daily, USUAL.into());
        t
    }

    /// A single run on this day. What repeats would do so on such days.
    pub fn once(date: Date, now: &ZonedDateTime) -> Self {
        let mut t = Self {
            shape: Shape::Once,
            optional: false,
            date,
            clock: USUAL.into(),
            days: [false; 7],
            day: None,
            hours: 6,
            minutes: 30,
            custom: "0 20 * * *".into(),
            look: Look::Soon,
            follows: false,
        };
        if date == now.date() && now.hour() >= 20 {
            t.clock = match now.hour() {
                23 => "23:59".into(),
                h => format!("{}:00", h + 1),
            };
        }
        t.follow();
        t
    }

    /// For a task with or without a schedule. One that is off or over counts as none.
    pub fn of_task(task: &Task, now: &ZonedDateTime) -> Self {
        let live = task.schedule.as_ref().filter(|s| s.is_live(now));
        let mut t = match live {
            Some(s) => Self::of(s, &task.spec, now),
            None => Self::once(now.date(), now),
        };
        if live.is_none() {
            t.shape = Shape::ByHand;
        }
        t.optional = true;
        t
    }

    pub fn of(schedule: &Schedule, spec: &JobSpec, now: &ZonedDateTime) -> Self {
        let mut t = Self::daily(now);
        t.date = schedule.starts().unwrap_or(t.date).max(t.date);
        t.follow();
        let when = When::read(&schedule.when);
        t.custom = when.cron();
        let clock = match when {
            When::Once(at) => {
                (t.shape, t.date) = (Shape::Once, at.date());
                t.follow();
                t.clock = at.strftime("%H:%M").to_string();
                t.custom = "0 20 * * *".into();
                None
            }
            When::Minutes(n) => {
                (t.shape, t.minutes) = (Shape::Minutes, n);
                None
            }
            When::Hours(n) => {
                (t.shape, t.hours) = (Shape::Hours, n);
                None
            }
            When::Daily(c) => Some(c),
            When::Weekly(days, c) => {
                (t.shape, t.days) = (Shape::Weekly, days);
                Some(c)
            }
            When::Monthly(day, c) => {
                (t.shape, t.day) = (Shape::Monthly, day);
                Some(c)
            }
            When::Changes(look) => {
                (t.shape, t.follows) = (Shape::Changes, schedule.on);
                // Nobody chose how often as long as only this computer was followed.
                if sides(spec).iter().any(|s| !s.is_local()) {
                    t.look = look;
                }
                t.custom = "0 20 * * *".into();
                None
            }
            When::Custom(_) => {
                t.shape = Shape::Custom;
                None
            }
        };
        if let Some(c) = clock {
            t.clock = c.to_string();
        }
        t
    }

    /// Weekly and monthly runs are on such a day too, until somebody chooses others.
    fn follow(&mut self) {
        self.days = [false; 7];
        self.days[self.date.weekday().to_sunday_zero_offset() as usize] = true;
        let last = self.date.day() == self.date.days_in_month();
        self.day = (!last).then_some(self.date.day() as u8);
    }

    pub fn repeats(&self) -> bool {
        !matches!(self.shape, Shape::Once | Shape::ByHand)
    }
    pub fn repeat(&mut self, on: bool) {
        self.shape = if on { Shape::Daily } else { Shape::Once };
    }

    /// Whether it runs without a person who starts it.
    pub fn by_itself(&self) -> bool {
        self.shape != Shape::ByHand
    }

    /// Whether it runs when files change, and not at a time.
    pub fn on_changes(&self) -> bool {
        self.shape == Shape::Changes
    }

    pub fn when(&self) -> Result<When, String> {
        let clock = || clock(&self.clock).ok_or("Enter a time such as 20:00.".to_owned());
        Ok(match self.shape {
            Shape::ByHand => return Err("Choose when it runs.".into()),
            Shape::Once => {
                let c = clock()?;
                When::Once(self.date.at(c.hour as i8, c.minute as i8, 0, 0))
            }
            Shape::Minutes => When::Minutes(self.minutes),
            Shape::Hours => When::Hours(self.hours),
            Shape::Daily => When::Daily(clock()?),
            Shape::Weekly if self.days == [false; 7] => return Err("Choose a day.".into()),
            Shape::Weekly => When::Weekly(self.days, clock()?),
            Shape::Monthly => When::Monthly(self.day, clock()?),
            Shape::Changes => When::Changes(self.look),
            Shape::Custom => When::Custom(self.custom.trim().to_owned()),
        })
    }

    /// The first day of what repeats, unless that is now.
    fn starts(&self, now: &ZonedDateTime) -> Option<Date> {
        (self.repeats() && self.date > now.date()).then_some(self.date)
    }

    /// Why it would never run, if so.
    pub fn check(&self, now: &ZonedDateTime) -> Result<(), String> {
        match self.shape {
            Shape::Changes | Shape::ByHand => Ok(()),
            _ => self.first(now).map(drop),
        }
    }

    /// The first run, or why there is none.
    fn first(&self, now: &ZonedDateTime) -> Result<ZonedDateTime, String> {
        let when = self.when()?;
        next_from(&when.cron(), self.starts(now), now).ok_or_else(|| {
            match self.shape {
                Shape::Once => "This time has passed. Choose a later one.",
                _ => "There is no such time. A cron pattern has five parts, such as 0 20 * * *.",
            }
            .into()
        })
    }

    /// Makes a schedule run at these times.
    pub fn put(&self, schedule: &mut Schedule, now: &ZonedDateTime) -> Result<(), String> {
        schedule.when = self.when()?.cron();
        schedule.start_on(self.starts(now));
        Ok(())
    }

    /// Such as `Every day at 20:00, from 30 Dec 2026 on`.
    pub fn text(&self, now: &ZonedDateTime) -> String {
        let when = self.when().map_or(String::new(), |w| w.to_string());
        match self.starts(now) {
            Some(day) => format!("{when}, from {} on", day.strftime("%-d %b %Y")),
            None => when,
        }
    }

    /// `spec` says which folders are followed if it runs on changes.
    pub fn show(&mut self, ui: &mut Ui, spec: &JobSpec, now: &ZonedDateTime) {
        let t = Tokens::of(ui);
        let kinds = [
            (icon::HAND_TAP, "By hand"),
            (icon::CLOCK, "Once"),
            (icon::REPEAT, "Repeat"),
            (icon::LIGHTNING, "On changes"),
        ];
        let on = match self.shape {
            Shape::ByHand => 0,
            Shape::Once => 1,
            Shape::Changes => 3,
            _ => 2,
        };
        let skip = usize::from(!self.optional);
        if let Some(i) = picks(ui, &kinds[skip..], on - skip) {
            self.shape = match i + skip {
                0 => Shape::ByHand,
                1 => Shape::Once,
                2 => Shape::Daily,
                _ => Shape::Changes,
            };
        }
        ui.add_space(4.0);
        if !self.by_itself() {
            let text = "It runs only when you press Run.";
            ui.label(RichText::new(text).color(t.muted));
            return;
        }
        if self.on_changes() {
            return self.changes(ui, spec, now);
        }
        if self.repeats() {
            let on = Shape::REPEAT.iter().position(|s| s.0 == self.shape);
            let texts = Shape::REPEAT.map(|s| s.1);
            if let Some(i) = segments(ui, &texts, on.unwrap_or(0)) {
                self.shape = Shape::REPEAT[i].0;
            }
            ui.add_space(4.0);
        }
        match self.shape {
            Shape::Minutes => every(ui, &mut self.minutes, &[5, 10, 15, 20, 30], "minutes"),
            Shape::Hours => every(ui, &mut self.hours, &[1, 2, 3, 4, 6, 8, 12], "hours"),
            Shape::Weekly => {
                ui.horizontal(|ui| {
                    for i in [1, 2, 3, 4, 5, 6, 0] {
                        check(ui, &mut self.days[i], WEEKDAYS[i]);
                    }
                });
            }
            Shape::Monthly => {
                self.monthly(ui);
            }
            Shape::Custom => {
                let label = ui.label("Minute, hour, day, month and weekday");
                input(ui, &mut self.custom, "0 20 * * *", false).labelled_by(label.id);
            }
            Shape::ByHand | Shape::Once | Shape::Daily | Shape::Changes => {}
        }
        ui.horizontal(|ui| {
            let on = if self.repeats() { "Starting" } else { "On" };
            let label = ui.label(on);
            let before = self.date;
            date_field(ui, &mut self.date, now.date()).labelled_by(label.id);
            if self.date != before && !self.repeats() {
                self.follow();
            }
            if let Shape::Once | Shape::Daily | Shape::Weekly | Shape::Monthly = self.shape {
                ui.add_space(8.0);
                let label = ui.label("At");
                ui.scope(|ui| {
                    ui.set_max_width(90.0);
                    input(ui, &mut self.clock, USUAL, false).labelled_by(label.id);
                });
            }
        });
        match self.first(now) {
            Err(e) => error_text(ui, &e),
            Ok(at) => {
                let at = format::date_time(at.timestamp().as_second());
                let text = match self.repeats() {
                    true => format!("The next run is {at}."),
                    false => format!("It runs once, {at}."),
                };
                ui.label(RichText::new(text).color(t.muted));
            }
        }
    }

    fn changes(&mut self, ui: &mut Ui, spec: &JobSpec, now: &ZonedDateTime) {
        let t = Tokens::of(ui);
        let sides = sides(spec);
        let cloud = sides.iter().any(|s| !s.is_local());
        let here = sides.iter().any(Location::is_local);
        let place = match spec.kind {
            JobKind::TwoWay => "either folder or in the folders inside it",
            _ => "“From” or in the folders inside it",
        };
        let what = match spec.kind.is_sync() {
            true => "added, changed or deleted",
            false => "added or changed",
        };
        let mut text = format!("It runs whenever a file is {what} in {place}.");
        if here && !cloud {
            text.push_str(" That takes a few seconds, or until a file is completely written.");
        }
        ui.label(RichText::new(text).color(t.muted));
        if cloud {
            ui.horizontal(|ui| {
                let label = ui.label("Look for changes in the cloud");
                let name = |look: Look| match look {
                    Look::Soon => "As soon as possible".to_owned(),
                    Look::Minutes(1) => "Every minute".to_owned(),
                    Look::Minutes(n) => format!("Every {n} minutes"),
                };
                let list = dropdown("look", name(self.look)).show_ui(ui, |ui| {
                    let times = [1, 2, 5, 10, 15, 30, 60].map(Look::Minutes);
                    for look in [Look::Soon].into_iter().chain(times) {
                        ui.selectable_value(&mut self.look, look, name(look));
                    }
                });
                list.response.labelled_by(label.id);
            });
            let mut text = match self.look {
                Look::Soon => {
                    "Cloud storage can't tell when files change, so Remotarium lists the folder \
                     every few seconds. It does so less often where that takes long or costs money."
                }
                Look::Minutes(_) => {
                    "Cloud storage can't tell when files change, so Remotarium lists the folder \
                     that often."
                }
            }
            .to_owned();
            if here {
                text.push_str(" Changes on this computer are noticed at once.");
            }
            ui.label(RichText::new(text).color(t.muted));
        }
        ui.horizontal(|ui| {
            let label = ui.label("Starting");
            date_field(ui, &mut self.date, now.date()).labelled_by(label.id);
        });
        if !self.follows {
            let text = match self.starts(now) {
                Some(_) => "The first run is on that day, for everything that is there by then.",
                None => "The first run starts right away, for everything that is there already.",
            };
            ui.label(RichText::new(text).color(t.muted));
        }
    }

    fn monthly(&mut self, ui: &mut Ui) -> Response {
        let name = |day: Option<u8>| match day {
            Some(n) => format!("day {n}"),
            None => "the last day".into(),
        };
        let r = ui.horizontal(|ui| {
            let label = ui.label("On");
            let list = dropdown("day", name(self.day)).show_ui(ui, |ui| {
                for day in (1..=31).map(Some).chain([None]) {
                    ui.selectable_value(&mut self.day, day, name(day));
                }
            });
            list.response.labelled_by(label.id)
        });
        if let Some(day) = self.day.filter(|d| *d > 28) {
            let text = format!("Months without a day {day} are left out.");
            ui.label(RichText::new(text).color(Tokens::of(ui).warn));
        }
        r.inner
    }
}

fn every(ui: &mut Ui, value: &mut u8, all: &[u8], unit: &str) {
    ui.horizontal(|ui| {
        let label = ui.label("Every");
        dropdown(unit, format!("{value} {unit}"))
            .show_ui(ui, |ui| {
                for n in all {
                    ui.selectable_value(value, *n, format!("{n} {unit}"));
                }
            })
            .response
            .labelled_by(label.id);
    });
}

/// `20:00`, `8:30 pm` or `8 pm`.
fn clock(text: &str) -> Option<Clock> {
    let text = text.trim().to_lowercase();
    let half = [("am", 0), ("pm", 12)];
    let half = half
        .iter()
        .find_map(|(end, add)| Some((text.strip_suffix(end)?.trim_end(), *add)));
    let (digits, add) = half.unwrap_or((&text, 0));
    let (hour, minute) = match digits.split_once(':') {
        Some(parts) => parts,
        None => (digits, half.map(|_| "0")?),
    };
    let mut hour: u8 = hour.trim().parse().ok()?;
    if half.is_some() {
        hour = Some(hour).filter(|h| (1..=12).contains(h))? % 12 + add;
    }
    let minute = minute.trim().parse().ok().filter(|m| *m < 60)?;
    (hour < 24).then_some(Clock { hour, minute })
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::{civil::date, tz::TimeZone};

    fn at(day: i8, hour: i8) -> ZonedDateTime {
        let at = date(2026, 12, day).at(hour, 30, 0, 0);
        at.to_zoned_datetime(TimeZone::UTC).unwrap()
    }

    #[test]
    fn times_as_people_write_them() {
        for (text, want) in [
            ("20:00", Some((20, 0))),
            (" 7:05 ", Some((7, 5))),
            ("8:30 pm", Some((20, 30))),
            ("8PM", Some((20, 0))),
            ("12 am", Some((0, 0))),
            ("12:10 pm", Some((12, 10))),
            ("20", None),
            ("24:00", None),
            ("13 pm", None),
            ("9:75", None),
            ("", None),
        ] {
            let got = clock(text).map(|c| (c.hour, c.minute));
            assert_eq!(got, want, "{text}");
        }
    }

    #[test]
    fn a_day_sets_what_repeats() {
        // A Wednesday.
        let mut t = Times::once(date(2026, 12, 30), &at(25, 12));
        let cron = |t: &Times| t.when().unwrap().cron();
        assert_eq!(cron(&t), "2026-12-30T20:00");
        t.repeat(true);
        assert_eq!(cron(&t), "0 20 * * *");
        assert_eq!(t.first(&at(25, 12)).unwrap().date(), date(2026, 12, 30));
        assert!(t.text(&at(25, 12)).ends_with("from 30 Dec 2026 on"));
        t.shape = Shape::Weekly;
        assert_eq!(cron(&t), "0 20 * * 3");
        t.shape = Shape::Monthly;
        assert_eq!(cron(&t), "0 20 30 * *");
        let last = Times::once(date(2026, 12, 31), &at(25, 12));
        assert_eq!(last.day, None);
    }

    #[test]
    fn running_on_changes_needs_no_time() {
        let mut t = Times::once(date(2026, 12, 25), &at(25, 12));
        (t.shape, t.clock) = (Shape::Changes, "never".into());
        assert_eq!(t.when().unwrap().cron(), "changes/auto");
        assert!(t.check(&at(25, 12)).is_ok());
        assert_eq!(t.text(&at(25, 12)), "Whenever the folder changes");
        // It can wait for a day, too.
        assert!(t.text(&at(24, 12)).ends_with("from 25 Dec 2026 on"));
    }

    #[test]
    fn today_starts_with_a_time_to_come() {
        let clock = |hour| Times::once(date(2026, 12, 25), &at(25, hour)).clock;
        assert_eq!(
            [clock(12), clock(20), clock(23)],
            ["20:00", "21:00", "23:59"]
        );
        let mut t = Times::once(date(2026, 12, 25), &at(25, 12));
        t.clock = "9:00".into();
        assert!(t.first(&at(25, 12)).unwrap_err().contains("passed"));
    }
}
