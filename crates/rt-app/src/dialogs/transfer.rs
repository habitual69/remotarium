//! Dialogs about transfers: starting one, syncing, and saving one as a task.
use super::{
    Done, buttons, choose, limit_box, list, problem, risk, row, schedule::unasked, times::Times,
    title,
};
use crate::widgets::glass::{picks, radio};
use crate::widgets::loader;
use crate::{
    dashboard::on_day,
    folders::Folders,
    format,
    screens::shell::{danger_button, primary_button},
    state::{job_title, sentence},
    theme::{Tokens, semibold},
    transfers::Start,
    widgets::{
        option_form::{dropdown, error_text, input},
        place_field::{Want, place},
        transfer_options::Draft,
    },
};
use eframe::egui::{CollapsingHeader, RichText, ScrollArea, Ui};
use egui_phosphor::regular as icon;
use jiff::{ZonedDateTime, civil::Date};
use rt_core::{
    import::Imported,
    jobs::{Existing, JobId, JobKind, JobSpec},
    location::Location,
    options::Options,
    preview::{Conflict, Preview},
    schedule::Schedule,
    tasks::{Task, TaskId},
    two_way::Prefer,
};
use std::time::Instant;
use tokio::task::AbortHandle;

/// What is known about files that are already at the destination.
pub enum Check {
    Working,
    Found(Vec<Conflict>),
    /// They could not be listed. The person may start anyway.
    Unknown(String),
    /// rclone does not accept the options.
    Refused(String),
}

pub struct Transfer {
    pub spec: JobSpec,
    /// The finished job this one continues.
    pub old: Option<JobId>,
    pub check: Check,
    pub preview: Option<Result<Preview, String>>,
    /// The options that `check` is about.
    pub checked: Options,
    /// Conflicts the person has already agreed to.
    pub agreed: Vec<Conflict>,
    /// Start once checked, unless there is something new to ask.
    pub go: bool,
    /// Whether to show anything while checking.
    pub ask: bool,
    pub opened: Instant,
    pub task: AbortHandle,
    pub draft: Draft,
}

impl Transfer {
    pub fn new(mut spec: JobSpec, how: Start, task: AbortHandle) -> Self {
        let draft = Draft::new(&spec.options);
        // Written the same way as the form does, to notice changes.
        if let Ok(o) = draft.options() {
            spec.options = o;
        }
        Self {
            checked: spec.options.clone(),
            spec,
            old: how.old,
            check: Check::Working,
            preview: None,
            agreed: vec![],
            go: !how.ask,
            ask: how.ask,
            opened: Instant::now(),
            task,
            draft,
        }
    }
    pub fn changed(&self) -> bool {
        self.spec.options != self.checked
    }
}

/// Everything about a sync that changes its preview.
type Checked = (Options, Existing, Prefer);

pub struct Sync {
    pub spec: JobSpec,
    pub preview: Option<Result<Preview, String>>,
    /// What `preview` is about.
    pub checked: Checked,
    pub typed: String,
    pub task: AbortHandle,
    pub draft: Draft,
}

impl Sync {
    pub fn new(mut spec: JobSpec, task: AbortHandle) -> Self {
        let draft = Draft::new(&spec.options);
        if let Ok(o) = draft.options() {
            spec.options = o;
        }
        Self {
            checked: (spec.options.clone(), spec.existing, spec.prefer),
            spec,
            preview: None,
            typed: String::new(),
            task,
            draft,
        }
    }
    pub fn changed(&self) -> bool {
        self.checked != self.now()
    }
    pub fn now(&self) -> Checked {
        let s = &self.spec;
        (s.options.clone(), s.existing, s.prefer)
    }
}

/// Creating or changing a saved task.
pub struct Edit {
    pub task: Task,
    from: String,
    to: String,
    pub draft: Draft,
    /// When it runs by itself, if at all.
    pub times: Times,
    /// The times as they were.
    before: Times,
    /// For a task that is made from the calendar.
    plan: Option<Day>,
    pub error: Option<String>,
    pub busy: bool,
}

/// A day of the calendar, on which something is to run.
struct Day {
    day: Date,
    /// What runs then already: when, and which task.
    there: Vec<(String, TaskId, String)>,
    /// Saved tasks that never run by themselves so far.
    idle: Vec<(TaskId, String)>,
    /// Whether the kind of transfer still decides if it repeats.
    follows: bool,
}

impl Edit {
    pub fn new(task: Task, now: &ZonedDateTime) -> Self {
        let times = Times::of_task(&task, now);
        Self {
            before: times.clone(),
            times,
            from: task.spec.from.display(),
            to: task.spec.to.display(),
            draft: Draft::new(&task.spec.options),
            task,
            plan: None,
            error: None,
            busy: false,
        }
    }
    /// For a click on a day that is not over.
    pub fn on(day: Date, tasks: &[Task], now: &ZonedDateTime) -> Self {
        let runs = |t: &Task| t.schedule.as_ref().is_some_and(|s| s.is_live(now));
        let idle = tasks.iter().filter(|t| !runs(t));
        let mut e = Self::blank(now);
        e.times = Times::once(day, now);
        e.plan = Some(Day {
            day,
            there: on_day(tasks, day, now),
            idle: idle.map(|t| (t.id, t.name.clone())).collect(),
            follows: true,
        });
        e
    }
    /// Where nothing is filled in yet.
    pub fn blank(now: &ZonedDateTime) -> Self {
        let nowhere = Location::remote("");
        let spec = JobSpec::new(JobKind::Copy, nowhere.clone(), vec![], nowhere);
        let task = Task {
            id: 0,
            name: String::new(),
            spec,
            last_run: None,
            schedule: None,
        };
        let mut e = Self::new(task, now);
        (e.from, e.to) = Default::default();
        e
    }

    /// The task as filled in, or what is wrong with it.
    pub fn finish(&self) -> Result<Task, String> {
        let mut task = self.task.clone();
        task.name = task.name.trim().to_owned();
        if task.name.is_empty() && self.plan.is_none() {
            return Err("Give the task a name.".into());
        }
        task.spec = self.filled()?;
        if task.name.is_empty() {
            task.name = job_title(&task.spec);
        }
        Ok(task)
    }

    /// The schedule to save if nothing about it needs a person's consent. `None` if it does.
    pub fn keeps(&self, task: &Task, old: Option<Schedule>) -> Option<Option<Schedule>> {
        if !self.times.by_itself() {
            // Its times are still there if it is turned on again.
            return Some(old.map(|mut s| {
                s.on &= !self.before.by_itself();
                s
            }));
        }
        let same = self.times == self.before;
        old.filter(|s| same && s.covers(&task.spec)).map(Some)
    }

    pub fn filled(&self) -> Result<JobSpec, String> {
        let mut spec = self.task.spec.clone();
        let place = |field: &str, text: &str| {
            Location::parse(text).ok_or(format!(
                "{field} must be a remote with a folder, such as gdrive:Photos, or a full path on this computer."
            ))
        };
        spec.from = place("From", &self.from)?;
        spec.to = place("To", &self.to)?;
        spec.whole = spec.items.is_empty() && !spec.kind.is_sync();
        spec.options = self.draft.options().map_err(|e| sentence(&e.to_string()))?;
        spec.check().map_err(|e| sentence(&e.to_string()))?;
        Ok(spec)
    }
}

/// Everything between the title and the buttons, which must stay on the screen.
pub(super) fn scrolled<R>(ui: &mut Ui, below: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let most = (ui.ctx().content_rect().height() - 190.0 - below).max(140.0);
    let area = ScrollArea::vertical().id_salt("scrolled").max_height(most);
    area.auto_shrink([false, true]).show(ui, add).inner
}

pub(super) fn transfer(ui: &mut Ui, d: &mut Transfer) -> Done {
    title(ui, &format!("{}?", job_title(&d.spec)));
    let (ready, valid) = scrolled(ui, 60.0, |ui| {
        let ready = found(ui, d);
        ui.add_space(6.0);
        limit(ui, &mut d.spec);
        (ready, more(ui, &mut d.spec, &mut d.draft))
    });
    if let Some(done) = extras(ui, valid, ready) {
        return done;
    }
    let verb = if d.spec.kind == JobKind::Move {
        "Move"
    } else {
        "Copy"
    };
    let done = buttons(ui, |ui| {
        ui.add_enabled_ui(ready && valid, |ui| primary_button(ui, verb))
            .inner
            .clicked()
    });
    choose(done, Done::Transfer)
}

/// Where it goes and what is there already. Returns whether it may start.
fn found(ui: &mut Ui, d: &mut Transfer) -> bool {
    let t = Tokens::of(ui);
    row(ui, "From", &d.spec.from.display());
    // The exact final path, so a folder's contents are never a surprise.
    let to = match &d.spec.items[..] {
        [one] => d.spec.to.join(&one.name),
        _ => d.spec.to.clone(),
    };
    row(ui, "To", &to.display());
    ui.add_space(6.0);
    let changed = d.changed();
    let mut ready = true;
    match &d.check {
        Check::Working => {
            ready = false;
            loader::line(
                ui,
                loader::Kind::Chase,
                "Checking for files that already exist…",
            );
        }
        Check::Refused(e) => {
            ready = changed;
            if !changed {
                problem(ui, "rclone can't do this with these options.", e);
            }
        }
        Check::Unknown(e) => {
            problem(
                ui,
                "Existing files could not be checked. Choose what should happen to them.",
                e,
            );
            existing(ui, &mut d.spec);
        }
        Check::Found(c) => {
            let shown = d.preview.as_ref().filter(|_| !changed);
            match shown {
                Some(Ok(p)) => changes(ui, p, &d.spec),
                Some(Err(e)) => problem(ui, "There is no preview.", e),
                None if c.is_empty() => {
                    let text = "Nothing at the destination will be replaced.";
                    ui.label(RichText::new(text).color(t.muted));
                }
                None => {
                    let n = format::count(c.len(), "file");
                    let text = format!("{n} already there with different contents:");
                    ui.label(RichText::new(text).font(semibold(14.0)).color(t.warn));
                    list(ui, "conflicts", c.len(), |i| replaced(&c[i]));
                }
            }
            if !c.is_empty() && existing(ui, &mut d.spec) {
                d.preview = None;
            }
        }
    }
    ready
}

pub(super) fn sync(ui: &mut Ui, d: &mut Sync) -> Done {
    let both = d.spec.kind == JobKind::TwoWay;
    if both {
        title(ui, "Keep both folders the same?");
    } else {
        title(ui, &format!("Sync {}?", d.spec.from.name()));
    }
    let changed = d.changed();
    let (ok, ready, valid) = scrolled(ui, 60.0, |ui| {
        // Without a preview nothing can be approved yet, but the risk is the same.
        let known = d.preview.as_ref().and_then(|p| p.as_ref().ok());
        let first = known.is_some_and(|p| p.first);
        let action = d.spec.sync_action(Preview {
            first,
            ..Default::default()
        });
        let ok = risk(ui, &action, &mut d.typed, false);
        let mut ready = false;
        if both {
            prefer(ui, &mut d.spec, first);
        }
        match &d.preview {
            None => loader::line(ui, loader::Kind::Chase, "Checking what would change…"),
            Some(_) if changed => {
                ui.label("The options changed. Look at what this sync would do now.");
            }
            Some(Err(e)) => problem(ui, "This could not be checked, so it can't start.", e),
            Some(Ok(p)) => {
                ready = true;
                changes(ui, p, &d.spec);
            }
        }
        ui.add_space(6.0);
        limit(ui, &mut d.spec);
        let valid = more(ui, &mut d.spec, &mut d.draft);
        (ok, ready, valid)
    });
    if let Some(done) = extras(ui, valid, false) {
        return done;
    }
    if changed && d.preview.is_some() {
        let done = buttons(ui, |ui| {
            ui.add_enabled_ui(valid, |ui| primary_button(ui, "Preview changes"))
                .inner
                .clicked()
        });
        return choose(done, Done::Preview);
    }
    let done = buttons(ui, |ui| {
        ui.add_enabled_ui(ok && ready && valid, |ui| danger_button(ui, "Sync"))
            .inner
            .clicked()
    });
    choose(done, Done::Sync)
}

fn limit(ui: &mut Ui, spec: &mut JobSpec) {
    ui.horizontal(|ui| {
        let label = ui.label("Speed limit for each file");
        let r = match limit_box(ui, "per_file", spec.per_file_limit.as_deref()) {
            Ok((r, new)) => {
                spec.per_file_limit = new;
                r
            }
            Err(r) => r,
        };
        r.labelled_by(label.id);
    });
}

/// The options. Returns whether they make sense so far.
fn more(ui: &mut Ui, spec: &mut JobSpec, draft: &mut Draft) -> bool {
    let title = match spec.options.iter().count() {
        0 => "More options".into(),
        n => format!("More options ({n} set)"),
    };
    CollapsingHeader::new(title)
        .id_salt("more_options")
        .show(ui, |ui| {
            if spec.kind == JobKind::Sync {
                existing(ui, spec);
                ui.add_space(6.0);
            }
            draft.show(ui, spec.kind);
        });
    let checked = draft.options().map_err(|e| e.to_string()).and_then(|o| {
        spec.options = o;
        spec.check().map_err(|e| e.to_string())
    });
    if let Err(e) = &checked {
        error_text(ui, &sentence(e));
    }
    checked.is_ok()
}

/// What else can be done with this transfer.
fn extras(ui: &mut Ui, valid: bool, preview: bool) -> Option<Done> {
    ui.add_space(8.0);
    let mut done = None;
    ui.add_enabled_ui(valid, |ui| {
        ui.horizontal(|ui| {
            if preview && ui.button("Preview").clicked() {
                done = Some(Done::Preview);
            }
            if ui.button("Save as task…").clicked() {
                done = Some(Done::SaveAs);
            }
            if ui.button("Copy as command").clicked() {
                done = Some(Done::Command);
            }
        });
    });
    done
}

/// Which version keeps its name if both sides changed.
fn prefer(ui: &mut Ui, spec: &mut JobSpec, first: bool) {
    ui.add_space(4.0);
    ui.label("If a file changed on both sides, this version wins:");
    for (choice, text) in [
        (Prefer::Newer, "The newer one".to_owned()),
        (Prefer::From, format!("The one in {}", spec.from.display())),
        (Prefer::To, format!("The one in {}", spec.to.display())),
    ] {
        radio(ui, &mut spec.prefer, choice, text);
    }
    let t = Tokens::of(ui);
    let text = if first {
        "This time the other version is replaced. In later runs it is kept next to it."
    } else {
        "The other version is kept next to it, with “conflict” in its name."
    };
    ui.label(RichText::new(text).color(t.muted));
    ui.add_space(6.0);
}

/// What a two-way sync does on each side.
fn both_changes(ui: &mut Ui, p: &Preview, spec: &JobSpec) {
    let t = Tokens::of(ui);
    let head = |ui: &mut Ui, text: String, color| {
        ui.label(RichText::new(text).font(semibold(14.0)).color(color));
    };
    let nothing = [&p.copies, &p.deletes, &p.back, &p.back_deletes, &p.both];
    if nothing.iter().all(|l| l.is_empty()) {
        ui.label("Both folders are the same already.");
        return;
    }
    if p.drastic {
        let text = "Every file changed, or more than half are deleted. Look at the lists before you go on.";
        head(ui, text.into(), t.danger);
    }
    for (id, place, copies, deletes) in [
        ("to", &spec.to, &p.copies, &p.deletes),
        ("from", &spec.from, &p.back, &p.back_deletes),
    ] {
        if copies.is_empty() && deletes.is_empty() {
            continue;
        }
        head(ui, format!("In {}", place.display()), t.text);
        if !copies.is_empty() {
            let n = format::count(copies.len(), "file");
            ui.label(format!("Add or replace {n}:"));
            list(ui, &format!("{id}_copies"), copies.len(), |i| {
                copies[i].clone()
            });
        }
        if !deletes.is_empty() {
            let n = format::count(deletes.len(), "item");
            ui.label(RichText::new(format!("Delete {n}:")).color(t.danger));
            list(ui, &format!("{id}_deletes"), deletes.len(), |i| {
                deletes[i].clone()
            });
        }
    }
    if !p.both.is_empty() {
        let n = format::count(p.both.len(), "file");
        head(ui, format!("Changed on both sides: {n}"), t.warn);
        list(ui, "both", p.both.len(), |i| p.both[i].clone());
    }
    replaces(ui, p);
}

/// Losing newer work matters most, so it comes first.
fn replaces(ui: &mut Ui, p: &Preview) {
    if p.replaces.is_empty() {
        return;
    }
    let t = Tokens::of(ui);
    let n = format::count(p.replaces.len(), "file");
    let text = RichText::new(format!("Replace {n}:"));
    ui.label(text.font(semibold(14.0)).color(t.warn));
    let (newer, older): (Vec<_>, Vec<_>) = p.replaces.iter().partition(|c| c.loses_newer());
    if !newer.is_empty() {
        let n = format::count(newer.len(), "file");
        ui.label(format!(
            "{n} at the destination would be replaced by an older one."
        ));
    }
    let all: Vec<_> = newer.into_iter().chain(older).collect();
    list(ui, "replaces", all.len(), |i| replaced(all[i]));
}

pub(super) fn changes(ui: &mut Ui, p: &Preview, spec: &JobSpec) {
    if spec.kind == JobKind::TwoWay {
        return both_changes(ui, p, spec);
    }
    let sync = spec.kind == JobKind::Sync;
    let t = Tokens::of(ui);
    let new = p.copies.len().saturating_sub(p.replaces.len());
    let head = |ui: &mut Ui, text: String, color| {
        ui.label(RichText::new(text).font(semibold(14.0)).color(color));
    };
    ui.label(format!(
        "Copy {} in all, {}. {} of them new.",
        format::count(p.copies.len(), "file"),
        format::size(p.copy_bytes),
        new
    ));
    if !p.copies.is_empty() {
        ui.collapsing("Show these files", |ui| {
            list(ui, "copies", p.copies.len(), |i| p.copies[i].clone());
        });
    }
    replaces(ui, p);
    if !sync {
    } else if p.deletes.is_empty() {
        ui.label("Nothing will be deleted.");
    } else {
        let n = format::count(p.deletes.len(), "item");
        head(ui, format!("Delete {n}:"), t.danger);
        list(ui, "deletes", p.deletes.len(), |i| p.deletes[i].clone());
    }
}

/// Two lines: the file, and what changes about it.
fn replaced(c: &Conflict) -> String {
    let date = |time: &str| format::seconds(time).map_or(String::new(), format::date);
    let note = if c.loses_newer() { "  (older)" } else { "" };
    format!(
        "{}\n{} {}  replaced by  {} {}{note}",
        c.path,
        format::size(c.old_size),
        date(&c.old_time),
        format::size(c.new_size),
        date(&c.new_time),
    )
}

/// Returns whether the choice changed.
fn existing(ui: &mut Ui, spec: &mut JobSpec) -> bool {
    ui.add_space(4.0);
    let before = spec.existing;
    let keep = match spec.kind {
        JobKind::Sync => "Never replace files",
        _ => "Keep them and leave these files where they are",
    };
    let replace = match spec.kind {
        JobKind::Sync => "Replace files that differ",
        _ => "Replace them",
    };
    for (choice, text) in [
        (Existing::Overwrite, replace),
        (Existing::ReplaceOlder, "Replace only older files"),
        (Existing::Skip, keep),
    ] {
        // rclone would delete the files such a move skips.
        if choice == Existing::ReplaceOlder && spec.kind == JobKind::Move {
            continue;
        }
        radio(ui, &mut spec.existing, choice, text);
    }
    spec.existing != before
}

pub(super) fn edit(
    ui: &mut Ui,
    d: &mut Edit,
    from: &Folders,
    first: bool,
    now: &ZonedDateTime,
) -> Done {
    if d.plan.is_some() {
        return planned(ui, d, from, now);
    }
    title(
        ui,
        if d.task.id == 0 {
            "New task"
        } else {
            "Edit task"
        },
    );
    scrolled(ui, 30.0, |ui| {
        named(ui, d, "Photo backup", first);
        filling(ui, d, from, now);
    });
    if let Some(e) = &d.error {
        error_text(ui, e);
    }
    let mut run = false;
    let done = buttons(ui, |ui| {
        if d.busy {
            loader::small(ui, loader::Kind::Ring);
        }
        ui.add_enabled_ui(!d.busy, |ui| {
            let save = primary_button(ui, "Save").clicked();
            run = ui.button("Save and run").clicked();
            save
        })
        .inner
    });
    if run {
        return Done::SaveTask { run };
    }
    choose(done, Done::SaveTask { run })
}

/// A new task and its schedule in one.
fn planned(ui: &mut Ui, d: &mut Edit, from: &Folders, now: &ZonedDateTime) -> Done {
    title(ui, "Schedule a task");
    let mut done = None;
    scrolled(ui, 30.0, |ui| {
        done = d.plan.as_ref().and_then(|p| around(ui, p));
        filling(ui, d, from, now);
        let hint = d.filled().map(|s| job_title(&s));
        named(ui, d, hint.as_deref().unwrap_or("Photo backup"), false);
        let t = Tokens::of(ui);
        ui.label(RichText::new(alone(&d.task.spec)).color(t.muted));
    });
    if let Some(done) = done {
        return done;
    }
    if let Some(e) = &d.error {
        error_text(ui, e);
    }
    let text = match d.task.spec.kind.is_sync() {
        true => "Preview changes",
        false => "Schedule",
    };
    let done = buttons(ui, |ui| {
        if d.busy {
            loader::small(ui, loader::Kind::Ring);
        }
        let save = ui.add_enabled_ui(!d.busy, |ui| primary_button(ui, text));
        save.inner.clicked()
    });
    choose(done, Done::SaveTask { run: false })
}

/// What to know about a task that runs by itself.
fn alone(spec: &JobSpec) -> String {
    let text = "It runs while Remotarium is open, also without its window, or else as soon as \
                you open it.";
    match spec.kind.is_sync() {
        true => text.into(),
        false => format!("{} {text}", unasked(spec)),
    }
}

/// What runs on that day already, and what else could.
fn around(ui: &mut Ui, p: &Day) -> Option<Done> {
    let mut done = None;
    if !p.there.is_empty() {
        let day = p.day.strftime("%A, %-d %B");
        ui.label(RichText::new(format!("Planned for {day}")).font(semibold(14.0)));
        for (at, id, name) in &p.there {
            ui.horizontal(|ui| {
                ui.label(RichText::new(at).color(Tokens::of(ui).muted));
                if ui.link(name).on_hover_text("Change its schedule").clicked() {
                    done = Some(Done::AskSchedule { id: *id, day: None });
                }
            });
        }
        ui.add_space(10.0);
    }
    if !p.idle.is_empty() {
        ui.horizontal(|ui| {
            let label = ui.label(RichText::new("Task").font(semibold(14.0)));
            let list = dropdown("idle", "A new one")
                .width(300.0)
                .show_ui(ui, |ui| {
                    let _ = ui.selectable_label(true, "A new one");
                    for (id, name) in &p.idle {
                        if ui.selectable_label(false, name).clicked() {
                            done = Some(Done::AskSchedule {
                                id: *id,
                                day: Some(p.day),
                            });
                        }
                    }
                });
            list.response.labelled_by(label.id);
        });
        ui.add_space(4.0);
    }
    done
}

fn named(ui: &mut Ui, d: &mut Edit, hint: &str, first: bool) {
    let label = ui.label(RichText::new("Name").font(semibold(14.0)));
    let name = input(ui, &mut d.task.name, hint, false).labelled_by(label.id);
    ui.add_space(4.0);
    if first {
        name.request_focus();
    }
}

fn filling(ui: &mut Ui, d: &mut Edit, from: &Folders, now: &ZonedDateTime) {
    let spec = &mut d.task.spec;
    let all = [
        (JobKind::Copy, icon::COPY, "Copy"),
        (JobKind::Move, icon::ARROW_RIGHT, "Move"),
        (JobKind::Sync, icon::ARROWS_CLOCKWISE, "Sync"),
        (JobKind::TwoWay, icon::ARROWS_LEFT_RIGHT, "Two-way sync"),
    ];
    // A sync always covers a whole folder.
    let fits = |k: JobKind| !k.is_sync() || spec.items.is_empty();
    let all: Vec<_> = all.into_iter().filter(|x| fits(x.0)).collect();
    let on = all.iter().position(|x| x.0 == spec.kind);
    let texts: Vec<_> = all.iter().map(|x| (x.1, x.2)).collect();
    if let Some(i) = picks(ui, &texts, on.unwrap_or(usize::MAX)) {
        spec.kind = all[i].0;
        // Keeping folders the same takes more than one run.
        if d.plan.as_ref().is_some_and(|p| p.follows) {
            d.times.repeat(spec.kind.is_sync());
        }
    }
    ui.add_space(6.0);
    if spec.kind == JobKind::Move && spec.existing == Existing::ReplaceOlder {
        spec.existing = Existing::Overwrite;
    }
    for (name, value) in [("From", &mut d.from), ("To", &mut d.to)] {
        let label = ui.label(RichText::new(name).font(semibold(14.0)));
        place(ui, name, value, Want::Folder, from).labelled_by(label.id);
        ui.add_space(4.0);
    }
    let t = Tokens::of(ui);
    let names: Vec<_> = spec.items.iter().map(|i| i.name.as_str()).collect();
    let what = match (&names[..], spec.kind) {
        ([], JobKind::Sync) if d.times.by_itself() => {
            "Each run makes “To” identical to “From”. You see what that changes first.".into()
        }
        ([], JobKind::TwoWay) if d.times.by_itself() => {
            "Each run makes changes on either side on the other one. You see them first.".into()
        }
        ([], JobKind::Sync) => {
            "Makes “To” identical to “From”, and shows what it would change first.".into()
        }
        ([], JobKind::TwoWay) => {
            "Makes changes on either side on the other one, and shows them first.".into()
        }
        ([], _) => "Everything inside “From” goes into “To”.".into(),
        (names, _) => format!("Only: {}", names.join(", ")),
    };
    ui.label(RichText::new(what).color(t.muted));
    let brief = d.plan.is_some();
    ui.add_space(6.0);
    ui.label(RichText::new("When").font(semibold(14.0)));
    let before = d.times.repeats();
    // Which folders are followed depends on what is typed so far.
    let typed = |text: &str| Location::parse(text).unwrap_or_default();
    let so_far = JobSpec {
        from: typed(&d.from),
        to: typed(&d.to),
        ..spec.clone()
    };
    d.times.show(ui, &so_far, now);
    match &mut d.plan {
        Some(p) => p.follows &= d.times.repeats() == before && !d.times.on_changes(),
        None => {
            if d.times.by_itself() {
                ui.label(RichText::new(alone(spec)).color(t.muted));
            }
            ui.add_space(6.0);
            choices(ui, spec);
        }
    }
    let title = match d.draft.options() {
        Ok(o) if o.is_empty() => "More options".into(),
        Ok(o) => format!("More options ({} set)", o.iter().count()),
        Err(_) => "More options (one can't be read)".into(),
    };
    CollapsingHeader::new(title)
        .id_salt("more_options")
        .show(ui, |ui| {
            if brief {
                choices(ui, spec);
                ui.add_space(6.0);
            }
            if spec.kind == JobKind::Sync {
                existing(ui, spec);
                ui.add_space(6.0);
            }
            d.draft.show(ui, spec.kind);
        });
}

/// What happens to files that are on both sides, and how fast it goes.
fn choices(ui: &mut Ui, spec: &mut JobSpec) {
    if spec.kind == JobKind::TwoWay {
        prefer(ui, spec, false);
    }
    if !spec.kind.is_sync() {
        ui.add_space(4.0);
        ui.label("If files are already there with different contents:");
        existing(ui, spec);
    }
    ui.add_space(4.0);
    limit(ui, spec);
}

pub(super) fn import(ui: &mut Ui, found: &Imported) -> Done {
    let t = Tokens::of(ui);
    let n = format::count(found.tasks.len(), "task");
    title(ui, &format!("Import {n} from RcloneBrowser?"));
    let most = ui.ctx().content_rect().height() * 0.5;
    ScrollArea::vertical()
        .max_height(most)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for i in &found.tasks {
                ui.label(RichText::new(&i.task.name).font(semibold(14.0)));
                let spec = &i.task.spec;
                let route = format!(
                    "{}\n{}  to  {}",
                    job_title(spec),
                    spec.from.display(),
                    spec.to.display()
                );
                ui.label(RichText::new(route).color(t.muted));
                for note in &i.notes {
                    ui.label(RichText::new(sentence(note)).color(t.warn));
                }
                ui.add_space(6.0);
            }
            for (name, why) in &found.skipped {
                ui.label(RichText::new(format!("{name} is left out")).font(semibold(14.0)));
                ui.label(RichText::new(sentence(why)).color(t.muted));
                ui.add_space(6.0);
            }
        });
    if let Some(p) = &found.problem {
        let text = format!("Some of the file could not be read: {p}.");
        ui.label(RichText::new(text).color(t.danger));
    }
    ui.label("Default options from RcloneBrowser's own settings are not part of its tasks. If you used any, add them to the tasks here.");
    let done = buttons(ui, |ui| {
        let some = !found.tasks.is_empty();
        ui.add_enabled_ui(some, |ui| primary_button(ui, "Import"))
            .inner
            .clicked()
    });
    choose(done, Done::Import)
}
