//! Tells about syncs that start by themselves, and asks about those that would lose files.
use crate::{
    desktop::notify::{Answer, Kind, Message, News},
    dialogs::{Dialog, asking::Asking, transfer::Edit},
    format,
    state::{Screen, State, job_title, sentence},
};
use rt_core::{
    jobs::{Existing, Job, JobId, JobKind, JobSpec, JobState, Question},
    location::Location,
    preview::Tally,
    tasks::TaskId,
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::Arc,
    time::{Duration, Instant},
};

/// Whether to tell before a sync starts by itself.
pub const SYNC_KEY: &str = "tell_before_sync";
/// New files may keep arriving. More often than this is no news.
const OFTEN: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct Syncs {
    /// Questions that were told, and are still open.
    asked: HashMap<JobId, Arc<Question>>,
    /// Those that nobody has seen in the window yet.
    unseen: VecDeque<JobId>,
    /// Runs whose start was told, or was not worth it.
    told: HashSet<JobId>,
    last: HashMap<TaskId, Instant>,
}

/// Such as "3 new, 1 updated".
pub fn counted(n: Tally) -> String {
    let all = [
        (n.new, "new"),
        (n.updated, "updated"),
        (n.deleted, "deleted"),
    ];
    let some = all.iter().filter(|(n, _)| *n > 0);
    let some: Vec<_> = some.map(|(n, text)| format!("{n} {text}")).collect();
    some.join(", ")
}

/// Where that happens.
fn place(n: Tally, spec: &JobSpec) -> String {
    let at = |l: &Location| format!("in {}", l.display());
    match n.back {
        0 => at(&spec.to),
        b if b == n.total() => at(&spec.from),
        _ => "in both folders".into(),
    }
}

impl State {
    /// What to call the task of a job.
    pub fn task_name(&self, spec: &JobSpec) -> String {
        let mine = self.saved.iter().find(|t| Some(t.id) == spec.task);
        mine.map_or_else(|| job_title(spec), |t| t.name.clone())
    }

    /// The question of a task, if it has one.
    pub fn question_of(&self, id: TaskId) -> Option<(JobId, Arc<Question>)> {
        let jobs = &self.core()?.jobs;
        let asks = |j: &Job| j.spec.task == Some(id) && j.state == JobState::Asking;
        let job = jobs.jobs().into_iter().find(asks)?;
        Some((job.id, jobs.question(job.id)?))
    }

    /// Called once per frame, before drawing.
    pub(crate) fn look_at_syncs(&mut self, all: &[Job]) {
        for job in all.iter().filter(|j| j.spec.scheduled) {
            if let Some(n) = job.plan.filter(|_| self.syncs.told.insert(job.id)) {
                self.tell_start(job, n);
            }
        }
        let asks = |id: &JobId| {
            all.iter()
                .any(|j| j.id == *id && j.state == JobState::Asking)
        };
        let over: Vec<_> = self.syncs.asked.keys().copied().collect();
        for id in over.into_iter().filter(|id| !asks(id)) {
            self.syncs.asked.remove(&id);
            self.syncs.unseen.retain(|j| *j != id);
            if let Some(notify) = &self.desktop.notify {
                notify(News::Over(id));
            }
            if matches!(&self.dialog, Some(Dialog::Asking(d)) if d.job == id) {
                self.close_dialog();
            }
        }
        for job in all.iter().filter(|j| j.state == JobState::Asking) {
            let question = self.core().and_then(|c| c.jobs.question(job.id));
            let Some(q) = question else { continue };
            // It asks again after a second look, with other files.
            let known = self.syncs.asked.get(&job.id);
            if known.is_some_and(|old| Arc::ptr_eq(old, &q)) {
                continue;
            }
            self.syncs.asked.insert(job.id, q.clone());
            self.ask_about(job, &q);
        }
        if self.is_covered() || self.palette.is_some() || self.core().is_none() {
            return;
        }
        if let Some(id) = self.syncs.unseen.pop_front() {
            self.open_question(id);
        }
    }

    fn tell_start(&mut self, job: &Job, n: Tally) {
        let now = Instant::now();
        let task = job.spec.task.unwrap_or_default();
        let last = self.syncs.last.get(&task);
        let soon = last.is_some_and(|at| now.duration_since(*at) < OFTEN);
        if n.total() == 0 || soon || !self.flag(SYNC_KEY, true) {
            return;
        }
        self.syncs.last.insert(task, now);
        let message = Message {
            kind: Kind::Sync,
            title: format!("Syncing {}", self.task_name(&job.spec)),
            body: format!("{} {}", counted(n), place(n, &job.spec)),
            buttons: vec![],
            open: Answer::Show(Screen::Transfers),
            about: None,
        };
        if let Some(notify) = &self.desktop.notify {
            notify(News::Show(message));
        }
    }

    fn ask_about(&mut self, job: &Job, q: &Question) {
        let (id, n) = (job.id, q.preview.tally());
        let name = self.task_name(&job.spec);
        let message = Message {
            kind: Kind::Asks,
            title: format!("{name} is waiting for your OK"),
            body: format!("{} {}", counted(n), place(n, &job.spec)),
            buttons: vec![
                ("See changes", Answer::Question(id)),
                ("Not now", Answer::NotNow(id)),
            ],
            open: Answer::Question(id),
            about: Some(id),
        };
        if let Some(notify) = &self.desktop.notify {
            notify(News::Show(message));
        }
        self.remember_question(format!("{name} is waiting for your OK: {}", counted(n)), id);
        self.syncs.unseen.retain(|j| *j != id);
        self.syncs.unseen.push_back(id);
        // Not over a film, a game or a presentation.
        let busy = self.desktop.busy.as_ref().is_some_and(|b| b());
        if (self.hidden || !self.in_front) && !busy {
            self.show_window();
        }
    }

    /// Shows what a waiting sync would do.
    pub fn open_question(&mut self, id: JobId) {
        let found = self.core().and_then(|c| {
            let job = c.jobs.job(id)?;
            Some((c.jobs.question(id)?, job.spec))
        });
        self.syncs.unseen.retain(|j| *j != id);
        let Some((q, spec)) = found else {
            return self.notify("This sync no longer waits for an answer.");
        };
        let name = self.task_name(&spec);
        self.show(Dialog::Asking(Box::new(Asking::new(id, name, spec, &q))));
    }

    /// The person clicked on a message of the system.
    pub fn answered(&mut self, answer: Answer) {
        if self.leaving {
            return;
        }
        match answer {
            Answer::Show(screen) => {
                self.show_window();
                self.screen = screen;
            }
            Answer::Question(id) => {
                self.show_window();
                let open = matches!(&self.dialog, Some(Dialog::Asking(d)) if d.job == id);
                if open {
                    return;
                }
                // Something half filled in stays, and the question comes after it.
                if self.is_covered() && self.syncs.asked.contains_key(&id) {
                    self.syncs.unseen.retain(|j| *j != id);
                    return self.syncs.unseen.push_front(id);
                }
                self.open_question(id);
            }
            Answer::NotNow(id) => self.answer_sync(id, false),
        }
    }

    /// Takes the answer from the open question.
    pub(crate) fn answer_dialog(&mut self, yes: bool) {
        let Some(Dialog::Asking(d)) = self.dialog.take() else {
            return;
        };
        if !yes {
            return self.answer_sync(d.job, false);
        }
        let action = d.spec.sync_action((*d.shown).clone());
        let jobs = self.core().map(|c| c.jobs.clone());
        if let (Ok(approved), Some(jobs)) = (action.approve(&d.typed), jobs)
            && let Err(e) = jobs.answer(d.job, approved)
        {
            self.complain(sentence(&e.to_string()));
        }
    }

    fn answer_sync(&mut self, id: JobId, yes: bool) {
        debug_assert!(!yes, "a yes needs what was shown");
        // Only a question. The same job may run by now.
        if self.syncs.asked.contains_key(&id)
            && let Some(core) = self.core()
        {
            core.jobs.stop(id);
        }
    }

    pub(crate) fn check_question_again(&mut self) {
        let Some(Dialog::Asking(d)) = self.dialog.take() else {
            return;
        };
        let looked = self.core().map(|c| c.jobs.look_again(d.job));
        match looked {
            Some(Err(e)) => self.complain(sentence(&e.to_string())),
            _ => self.notify(format!("Checking {} again…", d.name)),
        }
    }

    /// Opens the task of the open question.
    pub(crate) fn edit_asking_task(&mut self) {
        let spec = match &self.dialog {
            Some(Dialog::Asking(d)) => &d.spec,
            _ => return,
        };
        let task = self.saved.iter().find(|t| Some(t.id) == spec.task);
        if let Some(task) = task.cloned() {
            let form = Edit::new(task, &self.now());
            self.show(Dialog::Task(Box::new(form)));
        }
    }

    /// The person would rather keep files than have a one-way sync delete them.
    pub(crate) fn make_two_way(&mut self) {
        let (spec, form) = match self.dialog.take() {
            Some(Dialog::Asking(d)) => (d.spec, None),
            Some(Dialog::Sync(d)) => (d.spec.clone(), None),
            Some(Dialog::Schedule(d)) => (d.task.spec.clone(), d.back),
            other => return self.dialog = other,
        };
        let task = self.saved.iter().find(|t| Some(t.id) == spec.task).cloned();
        let now = self.now();
        let form = form.or_else(|| Some(Box::new(Edit::new(task?, &now))));
        if let Some(mut form) = form {
            form.turn_two_way();
            self.show(Dialog::Task(form));
            return self.notify("Check the task and save it. You see what it does first.");
        }
        self.ask_sync(JobSpec {
            kind: JobKind::TwoWay,
            existing: Existing::Overwrite,
            task: None,
            scheduled: false,
            ..spec
        });
    }

    /// How many there are of these files, and how they are spoken of.
    pub fn question_text(q: &Question) -> String {
        let n = q.preview.tally();
        let files = format::count(n.total(), "change");
        format!("Waits for your OK. {files}: {}", counted(n))
    }
}
