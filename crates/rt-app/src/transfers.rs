//! Starting transfers: checks first, then questions if there are any.
use crate::{
    backend::{Core, ready},
    dialogs::{
        Dialog,
        transfer::{Check, Sync, Transfer},
    },
    pane::Side,
    state::{State, job_title, sentence},
    widgets::transfer_options::Matching,
};
use eframe::egui::Modifiers;
use rt_core::{
    command_line::{self, Shell},
    jobs::{Consent, Existing, JobId, JobKind, JobSpec},
    location::Location,
    preview::{self, Preview, PreviewError},
    safety::Item,
};
use tokio::task::AbortHandle;

#[derive(Debug, Clone, Copy, Default)]
pub struct Start {
    /// Always show the options. Otherwise a copy that replaces nothing just starts.
    pub ask: bool,
    /// Show what rclone would do. Implies `ask`.
    pub preview: bool,
    /// The job this one continues.
    pub old: Option<JobId>,
}

pub(crate) type Looked = (Check, Option<Result<Preview, String>>);

impl State {
    /// Copies or moves the selection to the other pane.
    pub fn transfer(&mut self, from: Side, kind: JobKind, ask: bool) {
        let Some((at, items)) = self.selected(from) else {
            return;
        };
        let Some(to) = self.pane(from.other()).tab().at.clone() else {
            return self.notify("Open a folder in the other pane first.");
        };
        self.prepare(kind, at, items, to, ask);
    }

    /// What dropping the selection on a folder would do. As in Explorer: a move within a drive
    /// and a copy to another one, always a move with Shift, always a copy with Ctrl.
    /// `None` if it can't go there.
    pub fn drag_to(&self, from: Side, to: &Location, keys: Modifiers) -> Option<JobSpec> {
        let (at, items) = self.selected(from)?;
        let moves = keys.shift || !keys.command && at.same_drive(to);
        let kind = if moves { JobKind::Move } else { JobKind::Copy };
        let spec = JobSpec::new(kind, at, items, to.clone());
        spec.check().is_ok().then_some(spec)
    }

    pub fn prepare(
        &mut self,
        kind: JobKind,
        from: Location,
        items: Vec<Item>,
        to: Location,
        ask: bool,
    ) {
        let ask = ask || kind == JobKind::Move;
        let spec = JobSpec::new(kind, from, items, to);
        self.check(
            spec,
            Start {
                ask,
                ..Default::default()
            },
        );
    }

    /// Looks for files that would be replaced, then asks or starts.
    pub fn check(&mut self, spec: JobSpec, mut how: Start) {
        how.ask |= how.preview;
        if let Err(e) = spec.check()
            && !how.ask
        {
            return self.complain(sentence(&e.to_string()));
        }
        let id = self.dialog_id + 1;
        let Some(task) = self.look(id, &spec, how.preview) else {
            return;
        };
        self.show(Dialog::Transfer(Box::new(Transfer::new(spec, how, task))));
    }

    fn look(&self, id: u64, spec: &JobSpec, preview: bool) -> Option<AbortHandle> {
        let (core, spec) = (self.core()?.clone(), spec.clone());
        Some(self.tasks.run(async move {
            ready(&core.daemon_state).await;
            let found = look(&core, &spec, preview).await;
            move |s: &mut Self| s.looked(id, found)
        }))
    }

    fn looked(&mut self, id: u64, (check, preview): Looked) {
        let Some(Dialog::Transfer(d)) = self.dialog_for(id) else {
            return;
        };
        if let (true, Check::Found(now)) = (d.go, &check) {
            // Someone who chose to keep files has already answered.
            let fine = d.spec.existing != Existing::Overwrite || preview::agreed(&d.agreed, now);
            if fine {
                let (spec, old) = (d.spec.clone(), d.old);
                let consent = Consent::Replace(now.clone());
                self.close_dialog();
                return self.submit(spec, consent, old);
            }
        }
        (d.go, d.ask) = (false, true);
        (d.check, d.preview) = (check, preview.map(|p| p.map(Into::into)));
    }

    /// Checks again, with the options as they are now.
    fn look_again(&mut self, go: bool, preview: bool) {
        let id = self.dialog_id;
        let Some(Dialog::Transfer(d)) = &self.dialog else {
            return;
        };
        let spec = d.spec.clone();
        let Some(task) = self.look(id, &spec, preview) else {
            return;
        };
        if let Some(Dialog::Transfer(d)) = &mut self.dialog {
            d.task.abort();
            (d.task, d.go, d.preview, d.checked) = (task, go, None, spec.options);
            if let Check::Found(c) = std::mem::replace(&mut d.check, Check::Working)
                && go
            {
                d.agreed = c;
            }
        }
    }

    /// The person pressed Copy or Move.
    pub fn start_transfer(&mut self) {
        let Some(Dialog::Transfer(d)) = &self.dialog else {
            return;
        };
        let consent = match &d.check {
            _ if d.changed() => return self.look_again(true, false),
            Check::Found(c) => Consent::Replace(c.clone()),
            Check::Unknown(_) => Consent::Unchecked,
            Check::Working | Check::Refused(_) => return,
        };
        let (spec, old) = (d.spec.clone(), d.old);
        self.close_dialog();
        self.submit(spec, consent, old);
    }

    pub fn preview(&mut self) {
        match &mut self.dialog {
            Some(Dialog::Transfer(_)) => self.look_again(false, true),
            Some(Dialog::Sync(d)) => {
                d.task.abort();
                d.preview = None;
                d.checked = d.now();
                let (id, spec) = (self.dialog_id, d.spec.clone());
                let task = self.preview_sync(id, spec);
                if let (Some(Dialog::Sync(d)), Some(task)) = (&mut self.dialog, task) {
                    d.task = task;
                }
            }
            _ => {}
        }
    }

    pub fn submit(&mut self, spec: JobSpec, consent: Consent, old: Option<JobId>) {
        let Some(jobs) = self.core().map(|c| c.jobs.clone()) else {
            return;
        };
        self.tasks.run(async move {
            let title = job_title(&spec);
            let r = match old {
                Some(old) => jobs.submit_again(old, spec, consent),
                None => jobs.submit(spec, consent),
            };
            move |s: &mut Self| match r {
                Ok(_) => s.notify(format!("Added to transfers: {title}")),
                Err(e) => s.not_started(&e.to_string()),
            }
        });
    }

    fn not_started(&mut self, why: &str) {
        self.show(Dialog::message("The transfer did not start", why));
    }

    /// Continues a job. The destination is checked again, since it may have changed.
    pub fn retry(&mut self, id: JobId) {
        let Some(core) = self.core().cloned() else {
            return;
        };
        let Some(job) = core.jobs.job(id) else { return };
        if job.spec.kind.is_sync() {
            return self.ask_sync(job.spec);
        }
        if self.retrying.replace(id) == Some(id) {
            return;
        }
        self.tasks.run(async move {
            ready(&core.daemon_state).await;
            let r = core.jobs.remaining(id).await;
            move |s: &mut Self| {
                s.retrying = None;
                let how = Start {
                    old: Some(id),
                    ..Default::default()
                };
                match r {
                    Ok(spec) => s.check(spec, how),
                    Err(e) => s.not_started(&e.to_string()),
                }
            }
        });
    }

    /// Shows what making the other pane's folder identical to this one would do, or both
    /// folders to each other.
    pub fn sync(&mut self, from: Side, kind: JobKind) {
        let places = (
            self.pane(from).tab().at.clone(),
            self.pane(from.other()).tab().at.clone(),
        );
        let (Some(from), Some(to)) = places else {
            return self.notify("Open a folder in both panes first.");
        };
        self.ask_sync(JobSpec::new(kind, from, vec![], to));
    }

    pub fn ask_sync(&mut self, spec: JobSpec) {
        if spec.from.contains(&spec.to) || spec.to.contains(&spec.from) {
            return self
                .notify("One of these folders is inside the other, so they can't be synced.");
        }
        let id = self.dialog_id + 1;
        let Some(task) = self.preview_sync(id, spec.clone()) else {
            return;
        };
        self.show(Dialog::Sync(Box::new(Sync::new(spec, task))));
    }

    fn preview_sync(&self, id: u64, spec: JobSpec) -> Option<AbortHandle> {
        let core = self.core()?.clone();
        Some(self.tasks.run(async move {
            ready(&core.daemon_state).await;
            let r = preview::dry_run(&core.rclone, &core.client, &spec).await;
            move |s: &mut Self| {
                if let Some(Dialog::Sync(d)) = s.dialog_for(id) {
                    d.preview = Some(r.map(Into::into).map_err(|e| e.to_string()));
                }
            }
        }))
    }

    /// Lists what the filters in the open dialog take and skip.
    pub fn show_matches(&mut self) {
        let (id, core) = (self.dialog_id, self.core().cloned());
        let (Some(core), Some(dialog)) = (core, &mut self.dialog) else {
            return;
        };
        let spec = match dialog.spec() {
            Some(Ok(s)) => s,
            Some(Err(e)) => return self.complain(e),
            None => return,
        };
        let options = spec.options.clone();
        let task = self.tasks.run(async move {
            ready(&core.daemon_state).await;
            let r = preview::matches(&core.client, &spec).await;
            move |s: &mut Self| {
                let draft = s.dialog_for(id).and_then(Dialog::draft);
                // Only if nobody asked for something else meanwhile.
                if let Some(m) = draft.and_then(|d| d.matching.as_mut())
                    && m.options == spec.options
                {
                    m.found = Some(r.map_err(|e| e.to_string()));
                }
            }
        });
        if let Some(d) = self.dialog.as_mut().and_then(Dialog::draft) {
            if let Some(old) = d.matching.take() {
                old.task.abort();
            }
            d.matching = Some(Matching {
                options,
                task,
                found: None,
            });
        }
    }

    /// Puts the rclone command that does the same on the clipboard.
    pub fn copy_command(&mut self, spec: JobSpec) {
        let Some(core) = self.core().cloned() else {
            return;
        };
        self.tasks.run(async move {
            let r = preview::narrowed(&core.client, &spec).await;
            let text = r.map(|s| command_line::text(&s, &core.rclone, Shell::HERE));
            move |s: &mut Self| match text {
                Ok(text) => {
                    s.tasks.copy_text(text);
                    s.notify("Copied. Unlike Remotarium, the command does not ask before it replaces or deletes files.");
                }
                Err(e) => s.complain(format!(
                    "There is no command for this. {}",
                    sentence(&e.to_string())
                )),
            }
        });
    }
}

pub(crate) async fn look(core: &Core, spec: &JobSpec, preview: bool) -> Looked {
    let narrow = match preview::narrowed(&core.client, spec).await {
        Ok(s) => s,
        Err(PreviewError::Failed(e)) => return (Check::Refused(e), None),
        Err(e) => return (Check::Unknown(e.to_string()), None),
    };
    let found = match preview::existing(&core.client, &narrow).await {
        Ok(e) => Check::Found(e.conflicts),
        Err(e) => return (Check::Unknown(e.to_string()), None),
    };
    if !preview {
        return (found, None);
    }
    let p = preview::dry_run(&core.rclone, &core.client, spec).await;
    (found, Some(p.map_err(|e| e.to_string())))
}
