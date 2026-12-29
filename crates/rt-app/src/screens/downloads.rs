//! Files on their way from the internet to a remote.
use super::shell::{icon_button, primary_button, progress, top};
use crate::{
    dialogs::{
        Dialog,
        download::{Form, Seen, loses},
    },
    format,
    pane::Side,
    screens::settings,
    state::{Screen, State, advice, sentence},
    theme::{CONTROL, Tokens, regular, semibold},
    widgets::{glass::tile, job_row, place_field::written},
};
use eframe::egui::{
    Align, Color32, Context, Frame, Label, Layout, Margin, RichText, ScrollArea, Ui, vec2,
};
use egui_phosphor::regular as icon;
use rt_core::{
    downloads::{Download, DownloadId, Need, Part, Source, Stage, aria2, look, torrent},
    jobs::{Job, JobState},
    location::Location,
};
use std::{
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant},
};

/// Where the last download went.
const TO_KEY: &str = "download_to";

impl State {
    /// Newest first.
    pub fn downloads(&self) -> Vec<Download> {
        match &self.pretend_downloads {
            Some(all) => all.clone(),
            None => self.core().map(|c| c.downloads.list()).unwrap_or_default(),
        }
    }
    /// How many work, or wait for their turn.
    pub fn active_downloads(&self) -> usize {
        self.core().map_or(0, |c| c.downloads.active())
    }

    fn download_form(&self, to: Option<Location>) -> Form {
        let last = || Location::parse(&self.store.setting(TO_KEY).ok()??);
        let open = || {
            let at = self.pane(self.active).tab().at.clone();
            at.filter(|at| !at.is_local())
        };
        let to = to.or_else(last).or_else(open);
        let all = self.core().map(|c| &c.downloads);
        let agent = all.map(|d| d.settings().agent).unwrap_or_default();
        let mut form = Form::new(to.as_ref(), agent);
        let lacks = all.is_some_and(|d| d.lacks_program());
        form.lacks = lacks.then_some(aria2::CAN_INSTALL);
        form.proxy = !self.proxy.address.is_empty();
        form
    }

    /// Opens the form, for this folder if there is one.
    pub fn ask_download(&mut self, to: Option<Location>) {
        let form = self.download_form(to);
        self.show(Dialog::Download(Box::new(form)));
    }

    /// Finds out what the links in the open form lead to.
    pub(crate) fn look_at_links(&mut self, ctx: &Context) {
        let (id, proxy) = (self.dialog_id, self.proxy.clone());
        let Some(Dialog::Download(d)) = &mut self.dialog else {
            return;
        };
        let turn = d.turn;
        let new = match d.unknown() {
            Ok(new) => new,
            Err(wait) => return ctx.request_repaint_after(wait),
        };
        for (line, url, browser) in new {
            let proxy = proxy.clone();
            self.tasks.run(async move {
                let found = look::look(&url, &browser, &proxy).await;
                let found = found.map(|f| (f.name, f.size));
                move |s: &mut Self| {
                    if let Some(Dialog::Download(d)) = s.dialog_for(id)
                        && d.turn == turn
                    {
                        d.found.insert(line, Seen::Known(found));
                    }
                }
            });
        }
    }

    /// Starts what the open form says.
    pub fn save_download(&mut self) {
        let Some(all) = self.core().map(|c| c.downloads.clone()) else {
            return;
        };
        let Some(Dialog::Download(d)) = &mut self.dialog else {
            return;
        };
        let done = match d.id {
            Some(id) => d.helped().map(|(url, browser)| {
                all.sign_in(id, Some(url), browser);
                None
            }),
            None => d.finish().and_then(|new| {
                let to = new.first().map(|n| written(&n.to));
                // The first one that is wrong comes back; the ones before it have started.
                new.into_iter().try_for_each(|n| all.add(n).map(drop))?;
                Ok(to)
            }),
        };
        match done {
            Err(e) => d.error = Some(e),
            Ok(to) => {
                self.dialog = None;
                self.screen = Screen::Downloads;
                if let Some(to) = to
                    && let Err(e) = self.store.set_setting(TO_KEY, Some(&to))
                {
                    self.complain(e.to_string());
                }
            }
        }
    }

    pub fn take_files(&mut self) {
        let Some(Dialog::DownloadFiles { id, files, .. }) = self.dialog.take() else {
            return;
        };
        if let Some(c) = self.core() {
            let take: Vec<_> = files.iter().map(|f| f.take).collect();
            c.downloads.choose(id, &take);
        }
    }

    pub fn remove_download(&mut self, id: DownloadId) {
        if let Some(c) = self.core() {
            c.downloads.remove(id);
        }
    }

    pub fn pick_torrent(&mut self) {
        self.tasks.run(async {
            let dialog = rfd::AsyncFileDialog::new().set_title("Open a torrent file");
            let file = dialog
                .add_filter("Torrents", &["torrent"])
                .pick_file()
                .await;
            move |s: &mut Self| {
                if let Some(f) = file {
                    s.open_torrent(f.path().to_path_buf());
                }
            }
        });
    }

    /// Shows what is in a torrent file, in the form that is open or in a new one.
    pub fn open_torrent(&mut self, path: PathBuf) {
        self.tasks.run(async move {
            let read = tokio::task::spawn_blocking(move || {
                let size = std::fs::metadata(&path).map_err(|e| e.to_string())?.len();
                if size > torrent::LARGEST as u64 {
                    return Err("this file is too large for a torrent".to_owned());
                }
                Source::torrent(&std::fs::read(&path).map_err(|e| e.to_string())?)
            });
            let read = read.await.unwrap_or_else(|e| Err(e.to_string()));
            move |s: &mut Self| {
                let (source, t) = match read {
                    Ok(t) => t,
                    Err(e) => return s.show_unread(&e),
                };
                let torrent = Some((source, t.name.clone(), Part::all(&t)));
                if let Some(Dialog::Download(d)) = &mut s.dialog
                    && d.id.is_none()
                {
                    (d.torrent, d.error) = (torrent, None);
                    return;
                }
                let mut form = s.download_form(None);
                form.torrent = torrent;
                s.show(Dialog::Download(Box::new(form)));
            }
        });
    }
    fn show_unread(&mut self, why: &str) {
        self.show(Dialog::message("The torrent file can't be used", why));
    }

    /// Fetches our own copy of aria2.
    pub fn install_aria2(&mut self) {
        let Some(all) = self.core().map(|c| c.downloads.clone()) else {
            return;
        };
        if self.aria2_progress.is_some() {
            return;
        }
        self.aria2_progress = Some((0, None));
        let (tasks, proxy) = (self.tasks.clone(), self.proxy.clone());
        self.tasks.run(async move {
            let last = Mutex::new(Instant::now());
            let progress = |done, total| {
                let mut last = last.lock().unwrap_or_else(|e| e.into_inner());
                if last.elapsed() > Duration::from_millis(50) {
                    *last = Instant::now();
                    tasks.send(move |s| s.aria2_progress = Some((done, total)));
                }
            };
            let r = aria2::install(&all.managed(), &proxy, progress).await;
            move |s: &mut Self| {
                s.aria2_progress = None;
                match r {
                    Ok(_) => {
                        all.find_program();
                        if let Some(Dialog::Download(d)) = &mut s.dialog {
                            d.lacks = None;
                        }
                    }
                    Err(e) => {
                        let text = e.to_string();
                        s.show(Dialog::message("aria2 could not be installed", &text));
                    }
                }
            }
        });
    }
}

enum Act {
    Pause,
    Resume,
    Help,
    Choose,
    Direct,
    StopSharing,
    Cancel,
    Remove,
    Open,
}

pub fn show(ui: &mut Ui, s: &mut State) {
    let Some(core) = s.core().map(|c| c.downloads.clone()) else {
        return;
    };
    let t = Tokens::of(ui);
    let all = s.downloads();
    let mut todo = None;
    drop_file(ui, s);
    Frame::new()
        .inner_margin(Margin::symmetric(22, 18))
        .show(ui, |ui| {
            top(ui, "From the internet to your remotes", |ui| {
                if primary_button(ui, "Add download").clicked() {
                    s.ask_download(None);
                }
                let paused = core.is_paused();
                let text = match paused {
                    true => format!("{}  Resume all", icon::PLAY),
                    false => format!("{}  Pause all", icon::PAUSE),
                };
                let tip = "Those that go straight to a remote continue.";
                if ui.button(text).on_hover_text(tip).clicked() {
                    core.set_paused(!paused);
                }
            });
            if core.lacks_program() || s.aria2_progress.is_some() {
                missing(ui, s);
            }
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if all.is_empty() {
                        ui.add_space(40.0);
                        ui.vertical_centered(|ui| {
                            ui.label(RichText::new("No downloads yet").font(semibold(16.0)));
                            let text =
                                "Paste a web link or a magnet link, or drop a torrent file here.";
                            ui.label(RichText::new(text).color(t.muted));
                        });
                    }
                    for (name, which) in SECTIONS {
                        let part: Vec<_> = all.iter().filter(|d| which(d.stage)).collect();
                        if part.is_empty() {
                            continue;
                        }
                        ui.add_space(10.0);
                        ui.label(RichText::new(name).font(semibold(13.0)).color(t.muted));
                        ui.add_space(2.0);
                        for d in part {
                            let job = core.job(d);
                            let act = ui.push_id(d.id, |ui| row(ui, d, job.as_ref())).inner;
                            todo = todo.take().or(act.map(|a| (d.clone(), a)));
                        }
                    }
                    if all.iter().any(Download::is_over) {
                        ui.add_space(8.0);
                        if ui.button("Clear finished").clicked() {
                            core.clear_finished();
                        }
                    }
                });
        });
    let Some((d, act)) = todo else { return };
    match act {
        Act::Pause => core.pause(d.id),
        Act::Resume => core.resume(d.id),
        Act::Direct => core.go_direct(d.id),
        Act::StopSharing => core.stop_sharing(d.id),
        Act::Help => {
            s.show(Dialog::Download(Box::new(Form::help(&d))));
        }
        Act::Choose => {
            let (id, name, files) = (d.id, d.name, d.files);
            s.show(Dialog::DownloadFiles { id, name, files });
        }
        Act::Cancel | Act::Remove if loses(&d) => {
            let (id, name) = (d.id, d.name.clone());
            s.show(Dialog::RemoveDownload { id, name });
        }
        Act::Cancel => core.cancel(d.id),
        Act::Remove => core.remove(d.id),
        Act::Open => {
            s.screen = Screen::Files;
            s.open(Side::Left, Some(d.to));
        }
    }
}

type Which = fn(Stage) -> bool;
const SECTIONS: [(&str, Which); 4] = [
    ("Needs you", |s| matches!(s, Stage::Needs(_))),
    ("Running", Stage::is_running),
    ("Waiting", |s| matches!(s, Stage::Waiting | Stage::Paused)),
    ("Finished", Stage::is_finished),
];

/// A torrent file that is dropped on the page.
fn drop_file(ui: &Ui, s: &mut State) {
    let files = ui.input(|i| {
        let files = i.raw.dropped_files.iter();
        files.map(|f| f.path().to_path_buf()).collect::<Vec<_>>()
    });
    let is_torrent = |p: &PathBuf| {
        p.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("torrent"))
    };
    if files.is_empty() || s.dialog.is_some() {
        return;
    }
    match files.into_iter().find(is_torrent) {
        Some(f) => s.open_torrent(f),
        None => s.notify("Only torrent files can be dropped here."),
    }
}

/// Says that aria2 is not there, with a way to get it.
fn missing(ui: &mut Ui, s: &mut State) {
    let t = Tokens::of(ui);
    tile(t).show(ui, |ui| {
        let text = "aria2 downloads links, magnets and torrents, and it is not on this computer.";
        if let Some((done, total)) = s.aria2_progress {
            ui.label(RichText::new("Installing aria2…").font(semibold(14.0)));
            let part = total.map_or(0.0, |t| done as f32 / t.max(1) as f32);
            progress(ui, part, ui.available_width());
            return;
        }
        settings_row(
            ui,
            "aria2 is missing",
            text,
            |ui| match aria2::CAN_INSTALL {
                true => {
                    if primary_button(ui, "Install aria2").clicked() {
                        s.install_aria2();
                    }
                }
                false => {
                    if ui.button("Look again").clicked()
                        && let Some(c) = s.core()
                    {
                        c.downloads.find_program();
                    }
                    if ui.button("Copy command").clicked() {
                        s.tasks.copy_text(settings::GET_ARIA2.into());
                    }
                    ui.label(RichText::new(settings::GET_ARIA2).monospace());
                }
            },
        );
    });
    ui.add_space(4.0);
}
use crate::widgets::glass::setting as settings_row;

fn picture(d: &Download, t: Tokens) -> (&'static str, Color32) {
    match d.stage {
        Stage::Waiting => (icon::CLOCK, t.muted),
        Stage::Paused => (icon::PAUSE_CIRCLE, t.muted),
        Stage::Looking => (icon::MAGNIFYING_GLASS, t.accent),
        Stage::Downloading => (icon::DOWNLOAD_SIMPLE, t.accent),
        Stage::Sharing => (icon::SHARE_NETWORK, t.accent),
        Stage::Uploading => (icon::UPLOAD_SIMPLE, t.accent),
        Stage::Needs(_) => (icon::HAND_POINTING, t.warn),
        Stage::Done => (icon::CHECK_CIRCLE, t.good),
        Stage::Failed => (icon::WARNING_CIRCLE, t.danger),
        Stage::Cancelled => (icon::PROHIBIT, t.muted),
    }
}

fn row(ui: &mut Ui, d: &Download, job: Option<&Job>) -> Option<Act> {
    let t = Tokens::of(ui);
    let mut todo = None;
    tile(t).show(ui, |ui| {
        let size = vec2(ui.available_width(), CONTROL);
        ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
            todo = actions(ui, d);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let (glyph, tint) = picture(d, t);
                ui.label(RichText::new(glyph).size(18.0).color(tint));
                let to = RichText::new(format!("to  {}", d.to.display()));
                let to = to.font(regular(13.0)).color(t.muted);
                // The name leaves some room for where it goes.
                let most = (ui.available_width() * 0.62).max(80.0);
                ui.scope(|ui| {
                    ui.set_max_width(most);
                    let name = RichText::new(&d.name).font(semibold(14.0));
                    ui.add(Label::new(name).truncate());
                });
                ui.add(Label::new(to).truncate());
            });
        });
        match d.stage {
            Stage::Downloading | Stage::Uploading => running(ui, d, job),
            _ => {
                ui.spacing_mut().interact_size.y = 18.0;
                ui.horizontal(|ui| {
                    ui.add_space(27.0);
                    let (text, color) = note(d, t);
                    let text = RichText::new(text).font(regular(13.0)).color(color);
                    ui.add(Label::new(text).wrap());
                });
            }
        }
    });
    todo
}

fn actions(ui: &mut Ui, d: &Download) -> Option<Act> {
    let mut todo = None;
    let mut set = |yes: bool, act| {
        if yes {
            todo = Some(act);
        }
    };
    match d.stage {
        Stage::Failed | Stage::Needs(_) => {
            set(
                icon_button(ui, icon::TRASH, "Remove").clicked(),
                Act::Remove,
            );
        }
        Stage::Done | Stage::Cancelled => {}
        _ => set(
            icon_button(ui, icon::X, "Stop this download").clicked(),
            Act::Cancel,
        ),
    }
    match d.stage {
        Stage::Waiting | Stage::Looking | Stage::Downloading if !d.direct => {
            set(icon_button(ui, icon::PAUSE, "Pause").clicked(), Act::Pause);
        }
        Stage::Paused => set(icon_button(ui, icon::PLAY, "Resume").clicked(), Act::Resume),
        Stage::Sharing => set(ui.button("Stop sharing").clicked(), Act::StopSharing),
        Stage::Needs(Need::SignIn | Need::Page) => {
            set(ui.button("Sign in…").clicked(), Act::Help);
        }
        Stage::Needs(Need::Files) => {
            set(ui.button("Choose files…").clicked(), Act::Choose);
        }
        Stage::Needs(Need::Space) => {
            set(ui.button("Try again").clicked(), Act::Resume);
            if matches!(&d.source, Source::Link(u) if u.starts_with("http")) {
                let text = "Send straight to the remote";
                set(ui.button(text).clicked(), Act::Direct);
            }
        }
        Stage::Failed => {
            let text = if d.fetched {
                "Upload again"
            } else {
                "Try again"
            };
            set(ui.button(text).clicked(), Act::Resume);
        }
        Stage::Cancelled => set(ui.button("Start again").clicked(), Act::Resume),
        Stage::Done => set(ui.button("Open folder").clicked(), Act::Open),
        _ => {}
    }
    todo
}

/// How far it is, in which step.
fn running(ui: &mut Ui, d: &Download, job: Option<&Job>) {
    let t = Tokens::of(ui);
    let to = d.to.root_name();
    let upload = job.filter(|_| d.stage == Stage::Uploading);
    let (step, part, amount) = match d.stage {
        Stage::Uploading => {
            let step = match upload.map(|j| j.state) {
                Some(JobState::Queued) => "waiting for other transfers".into(),
                _ => format!("sending to {to}"),
            };
            let part = upload.map_or(0.0, job_row::fraction);
            let amount = upload.filter(|j| j.stats.total_bytes > 0).map(|j| {
                let (now, all) = (j.stats.bytes, j.stats.total_bytes);
                format!("{} of {}", format::size(now), format::size(all))
            });
            (format!("Step 2 of 2: {step}"), part, amount)
        }
        _ => {
            let step = match d.direct {
                true => format!("Straight to {to}"),
                false => "Step 1 of 2: downloading to this computer".into(),
            };
            let size = d.size.filter(|n| *n > 0);
            let part = size.map_or(0.0, |n| (d.done as f64 / n as f64).min(1.0) as f32);
            let amount = match size {
                Some(n) => format!("{} of {}", format::size(d.done), format::size(n)),
                None => format::size(d.done),
            };
            (step, part, Some(amount))
        }
    };
    ui.add_space(4.0);
    progress(ui, part, ui.available_width());
    ui.horizontal(|ui| {
        if d.size.is_some() || upload.is_some() {
            ui.label(RichText::new(job_row::percent(part)).font(semibold(14.0)));
        }
        if let Some(a) = amount {
            ui.label(a);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let rate = match upload {
                Some(j) => job_row::rate(j),
                None => rate(d),
            };
            for text in rate {
                ui.label(text);
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(Label::new(RichText::new(step).color(t.muted)).truncate());
            });
        });
    });
}

/// Time left and speed, when known.
fn rate(d: &Download) -> Vec<String> {
    if d.speed < 1.0 {
        return vec![];
    }
    let left = d.size.map(|n| (n - d.done).max(0) as f64 / d.speed);
    let mut out: Vec<_> = left.map(format::eta).into_iter().collect();
    out.push(format::speed(d.speed));
    out
}

fn note(d: &Download, t: Tokens) -> (String, Color32) {
    let why = d.error.as_deref().unwrap_or_default();
    let when = d
        .finished_at
        .map_or(String::new(), |t| format::date_time(t as i64));
    let size = d.size.map(format::size);
    let there = match (d.done, &size) {
        (0, None) => String::new(),
        (0, Some(all)) => all.clone(),
        (n, None) => format::size(n),
        (n, Some(all)) => format!("{} of {all}", format::size(n)),
    };
    match d.stage {
        Stage::Waiting => (there, t.muted),
        Stage::Paused => (format!("Paused.  {there}"), t.muted),
        Stage::Looking => {
            let text = match &d.source {
                Source::Magnet(_) => "Looking for others who can tell what is in it…",
                Source::Torrent(_) => "Starting…",
                Source::Link(_) => "Asking the server…",
            };
            (text.into(), t.muted)
        }
        Stage::Sharing => (
            "Complete, and shared with others for now. It goes to your remote afterwards.".into(),
            t.muted,
        ),
        Stage::Needs(Need::Files) => {
            let n = format::count(d.files.len(), "file");
            (
                format!("It contains {n}, {}.", size.unwrap_or_default()),
                t.warn,
            )
        }
        Stage::Needs(Need::Space) => {
            let size = size.unwrap_or_default();
            (
                format!("There is not enough space on this computer for {size}."),
                t.warn,
            )
        }
        Stage::Needs(_) => (sentence(why), t.warn),
        Stage::Failed => {
            let text = advice(why).map_or_else(|| sentence(why), str::to_owned);
            let kept = if d.fetched {
                " The file is still on this computer."
            } else {
                ""
            };
            (format!("{text}{kept}"), t.danger)
        }
        Stage::Cancelled => (format!("Stopped.  {when}"), t.muted),
        Stage::Done => (format!("{}.  {when}", size.unwrap_or_default()), t.muted),
        Stage::Downloading | Stage::Uploading => (String::new(), t.muted),
    }
}
