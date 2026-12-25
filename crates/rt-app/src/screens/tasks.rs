//! Saved tasks: the list, and what can be done with one.
use super::shell::primary_button;
use crate::{
    backend::ready,
    dialogs::{Dialog, schedule::Plan, transfer::Edit},
    format,
    state::{State, job_title, sentence},
    theme::{Tokens, regular, semibold},
    transfers::Start,
};
use eframe::egui::{
    self, Align, Button, Color32, Frame, Label, Layout, Margin, RichText, ScrollArea, Stroke, Ui,
    vec2,
};
use egui_phosphor::regular as icon;
use jiff::ZonedDateTime;
use rt_core::{
    import,
    jobs::{JobKind, JobSpec, JobState},
    options::OptionError,
    places, preview,
    schedule::When,
    tasks::{Task, TaskId},
};

impl State {
    pub fn load_tasks(&mut self) {
        match self.store.tasks() {
            Ok(t) => self.saved = t,
            Err(e) => self.notify(e.to_string()),
        }
    }

    fn saved_task(&self, id: TaskId) -> Option<Task> {
        self.saved.iter().find(|t| t.id == id).cloned()
    }

    pub fn is_running(&self, id: TaskId) -> bool {
        let jobs = self.core().map(|c| c.jobs.jobs()).unwrap_or_default();
        let mine = |j: &rt_core::jobs::Job| j.spec.task == Some(id) && !j.state.is_finished();
        jobs.iter().any(mine)
    }

    /// A sync always shows its preview. Others start at once if nothing is replaced.
    pub fn run_task(&mut self, id: TaskId, preview: bool) {
        let Some(mut spec) = self.saved_task(id).map(|t| t.spec) else {
            return;
        };
        if self.is_running(id) {
            return self.notify("This task is already running.");
        }
        spec.task = Some(id);
        if spec.kind.is_sync() {
            return self.ask_sync(spec);
        }
        self.check(
            spec,
            Start {
                preview,
                ..Default::default()
            },
        );
    }

    /// Opens the form with a transfer filled in.
    pub fn save_as_task(&mut self, mut spec: JobSpec) {
        let name = job_title(&spec);
        spec.task = None;
        self.show(Dialog::Task(Box::new(Edit::new(Task {
            id: 0,
            name,
            spec,
            last_run: None,
            schedule: None,
        }))));
    }

    /// Saves the form that is open.
    pub fn save_task(&mut self, run: bool) {
        let id = self.dialog_id;
        let Some(jobs) = self.core().map(|c| c.jobs.clone()) else {
            return;
        };
        let Some(Dialog::Task(d)) = &mut self.dialog else {
            return;
        };
        if d.busy {
            return;
        }
        let task = match d.finish() {
            Ok(t) => t,
            Err(e) => {
                d.error = Some(e);
                return;
            }
        };
        (d.busy, d.error) = (true, None);
        self.tasks.run(async move {
            let options = jobs.confirm(&task.spec.options).await;
            move |s: &mut Self| {
                let Some(Dialog::Task(d)) = s.dialog_for(id) else {
                    return;
                };
                d.busy = false;
                match options {
                    // Checked again when it runs, so rclone being away is no reason to refuse.
                    Ok(()) | Err(OptionError::Rclone(_)) => {}
                    Err(e) => {
                        d.error = Some(sentence(&e.to_string()));
                        return;
                    }
                }
                match s.store.save_task(&task) {
                    Ok(id) => {
                        s.close_dialog();
                        s.load_tasks();
                        s.notify(format!("Saved {}.", task.name));
                        if run {
                            s.run_task(id, false);
                        }
                    }
                    Err(e) => {
                        if let Some(Dialog::Task(d)) = &mut s.dialog {
                            d.error = Some(sentence(&e.to_string()));
                        }
                    }
                }
            }
        });
    }

    /// The time here. Pictures of the app have a fixed one.
    pub fn now(&self) -> ZonedDateTime {
        self.pretend_now.clone().unwrap_or_else(ZonedDateTime::now)
    }

    /// Opens the schedule of a task. For a sync it also looks what the task would do.
    pub fn ask_schedule(&mut self, id: TaskId) {
        let (task, core) = (self.saved_task(id), self.core().cloned());
        let (Some(task), Some(core)) = (task, core) else {
            return;
        };
        let (dialog, spec) = (self.dialog_id + 1, task.spec.clone());
        let look = self.tasks.run(async move {
            ready(&core.daemon_state).await;
            let places = places::of_job(&core.client, &spec).await;
            let preview = match spec.kind.is_sync() {
                true => Some(preview::dry_run(&core.rclone, &core.client, &spec).await),
                false => None,
            };
            move |s: &mut Self| {
                if let Some(Dialog::Schedule(d)) = s.dialog_for(dialog) {
                    d.places = Some(places.map_err(|e| e.to_string()));
                    d.preview = preview.map(|p| p.map_err(|e| e.to_string()));
                }
            }
        });
        self.show(Dialog::Schedule(Box::new(Plan::new(task, Some(look)))));
    }

    pub fn save_schedule(&mut self, remove: bool) {
        let now = self.now();
        let Some(Dialog::Schedule(d)) = &mut self.dialog else {
            return;
        };
        let schedule = match d.finish(&now) {
            _ if remove => None,
            Ok(s) => Some(s),
            Err(e) => {
                d.error = Some(e);
                return;
            }
        };
        let task = Task {
            schedule,
            ..d.task.clone()
        };
        match self.store.save_task(&task) {
            Ok(_) => {
                self.close_dialog();
                self.load_tasks();
            }
            Err(e) => d.error = Some(sentence(&e.to_string())),
        }
    }

    pub fn remove_task(&mut self, id: TaskId) {
        if let Err(e) = self.store.delete_task(id) {
            self.notify(sentence(&e.to_string()));
        }
        self.load_tasks();
    }

    /// Reads RcloneBrowser's file from its usual place, or asks where it is.
    fn find_import(&mut self) {
        self.tasks.run(async {
            let usual = import::default_path().filter(|p| p.is_file());
            let path = match usual {
                Some(p) => Some(p),
                None => {
                    let dialog = rfd::AsyncFileDialog::new()
                        .set_title("Open RcloneBrowser's tasks.bin")
                        .add_filter("RcloneBrowser tasks", &["bin"]);
                    let file = dialog.pick_file().await;
                    file.map(|f| f.path().to_path_buf())
                }
            };
            let bytes = path.map(std::fs::read);
            move |s: &mut Self| match bytes {
                None => {}
                Some(Ok(b)) => s.import(&b),
                Some(Err(e)) => {
                    s.show(Dialog::message(
                        "The file could not be read",
                        &e.to_string(),
                    ));
                }
            }
        });
    }

    /// Shows what would be imported. Tasks that are already here are left out.
    pub fn import(&mut self, bytes: &[u8]) {
        let mut found = import::read(bytes);
        let known = |t: &Task| {
            let same = |s: &Task| s.name == t.name && s.spec == t.spec;
            self.saved.iter().any(same)
        };
        let before = found.tasks.len();
        found.tasks.retain(|i| !known(&i.task));
        if found.tasks.is_empty() && found.skipped.is_empty() && found.problem.is_none() {
            return self.notify(if before > 0 {
                "All of these tasks are already here."
            } else {
                "This file has no tasks."
            });
        }
        self.show(Dialog::Import(found));
    }

    pub fn save_imported(&mut self, found: &import::Imported) {
        for i in &found.tasks {
            if let Err(e) = self.store.save_task(&i.task) {
                self.show(Dialog::message(
                    "Not all tasks were imported",
                    &e.to_string(),
                ));
                break;
            }
        }
        self.load_tasks();
    }
}

/// Decided while drawing, done afterwards.
enum Act {
    Run(bool),
    Edit,
    Schedule,
    Command,
    Remove,
}

pub fn show(ui: &mut Ui, s: &mut State) {
    let t = Tokens::of(ui);
    let now = s.now();
    let mut todo = None;
    Frame::new()
        .inner_margin(Margin::symmetric(24, 18))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading("Tasks");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if primary_button(ui, "New task").clicked() {
                        s.show(Dialog::Task(Box::new(Edit::blank())));
                    }
                    if ui.button("Import from RcloneBrowser…").clicked() {
                        s.find_import();
                    }
                });
            });
            ui.add_space(8.0);
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if s.saved.is_empty() {
                        ui.add_space(40.0);
                        ui.vertical_centered(|ui| {
                            ui.label(RichText::new("No tasks yet").font(semibold(16.0)));
                            let text = "A task is a copy, move or sync that you can run again with one click.";
                            ui.label(RichText::new(text).color(t.muted));
                        });
                    }
                    for task in &s.saved {
                        let running = s.is_running(task.id);
                        ui.push_id(task.id, |ui| {
                            if let Some(act) = row(ui, task, running, &now) {
                                todo = Some((task.clone(), act));
                            }
                        });
                    }
                });
        });
    let Some((task, act)) = todo else { return };
    match act {
        Act::Run(preview) => s.run_task(task.id, preview),
        Act::Edit => {
            s.show(Dialog::Task(Box::new(Edit::new(task))));
        }
        Act::Schedule => s.ask_schedule(task.id),
        Act::Command => s.copy_command(task.spec),
        Act::Remove => {
            s.show(Dialog::RemoveTask {
                id: task.id,
                name: task.name,
            });
        }
    }
}

fn row(ui: &mut Ui, task: &Task, running: bool, now: &ZonedDateTime) -> Option<Act> {
    let t = Tokens::of(ui);
    let mut todo = None;
    let glyph = match task.spec.kind {
        JobKind::Copy => icon::COPY,
        JobKind::Move => icon::ARROW_RIGHT,
        JobKind::Sync => icon::ARROWS_CLOCKWISE,
        JobKind::TwoWay => icon::ARROWS_LEFT_RIGHT,
    };
    Frame::new()
        .inner_margin(Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let size = vec2(ui.available_width(), 30.0);
            ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
                let dots = RichText::new(icon::DOTS_THREE_VERTICAL)
                    .size(17.0)
                    .color(t.muted);
                let dots = Button::new(dots)
                    .fill(Color32::TRANSPARENT)
                    .stroke(Stroke::NONE);
                let menu = egui::containers::menu::MenuButton::from_button(dots);
                let (more, _) = menu.ui(ui, |ui| {
                    let mut item = |ui: &mut Ui, text: &str, act: Act| {
                        if ui.button(text).clicked() {
                            todo = Some(act);
                        }
                    };
                    item(ui, "Preview", Act::Run(true));
                    item(ui, "Edit or rename…", Act::Edit);
                    item(ui, "Schedule…", Act::Schedule);
                    item(ui, "Copy as command", Act::Command);
                    ui.separator();
                    item(ui, "Delete…", Act::Remove);
                });
                let name = format!("More actions for {}", task.name);
                more.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Button, true, name.as_str())
                });
                let run = ui.add_enabled(!running, Button::new("Run"));
                if run.clicked() {
                    todo = Some(Act::Run(false));
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.label(RichText::new(glyph).size(18.0).color(t.accent));
                    ui.label(RichText::new(&task.name).font(semibold(14.0)));
                    let (from, to) = (task.spec.from.display(), task.spec.to.display());
                    let route = RichText::new(format!("{from}  to  {to}"))
                        .font(regular(13.0))
                        .color(t.muted);
                    ui.add(Label::new(route).truncate());
                });
            });
            let times = [Some(last_run(task, running, t)), next_run(task, now, t)];
            for (text, color) in times.into_iter().flatten() {
                ui.horizontal(|ui| {
                    ui.spacing_mut().interact_size.y = 18.0;
                    ui.add_space(27.0);
                    let text = RichText::new(text).font(regular(13.0)).color(color);
                    ui.add(Label::new(text).truncate());
                });
            }
        });
    todo
}

fn next_run(task: &Task, now: &ZonedDateTime, t: Tokens) -> Option<(String, Color32)> {
    let schedule = task.schedule.as_ref().filter(|s| s.on)?;
    if !schedule.covers(&task.spec) {
        let text =
            "Does not run by itself, because it was changed. Open its schedule to allow it again.";
        return Some((text.into(), t.warn));
    }
    let at = format::date_time(schedule.next(now)?.timestamp().as_second());
    let when = When::read(&schedule.when);
    Some((format!("Next run {at}. {when}."), t.muted))
}

fn last_run(task: &Task, running: bool, t: Tokens) -> (String, Color32) {
    if running {
        return ("Running now".into(), t.accent);
    }
    let Some(last) = &task.last_run else {
        return ("Has not run yet".into(), t.muted);
    };
    let when = format::date_time(last.at as i64);
    let error = last.error.as_deref().unwrap_or_default();
    match last.state {
        JobState::Succeeded => (format!("Finished {when}"), t.muted),
        JobState::Cancelled => (format!("Stopped {when}"), t.muted),
        _ => {
            let why = crate::state::advice(error).map_or_else(|| sentence(error), str::to_owned);
            (format!("Not finished {when}. {why}"), t.danger)
        }
    }
}
