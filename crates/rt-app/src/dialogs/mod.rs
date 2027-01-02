//! Questions and messages shown above the app.
use crate::widgets::glass::{check, radio};
use crate::widgets::loader;
use crate::{
    folders::Folders,
    format,
    screens::shell::{danger_button, primary_button},
    state::{State, advice, sentence},
    theme::{CONTROL, FIELD, RADIUS, ROUND, Tokens, display, regular, semibold},
    widgets::{
        option_form::{dropdown, error_text},
        transfer_options::Draft,
    },
};
use asking::Asking;
use eframe::egui::{
    self, Align, Color32, Context, CornerRadius, Frame, Id, Key, Layout, Margin, Modal, Rect,
    RichText, ScrollArea, Sense, Shadow, TextEdit, Ui, pos2,
};
use egui_phosphor::regular as icon;
use jiff::{ZonedDateTime, civil::Date};
use mounts::Form;
use rt_core::{
    downloads::{DownloadId, Part},
    export::Format,
    import::Imported,
    jobs::{Consent, JobSpec},
    location::Location,
    mounts::MountId,
    safety::{Action, Item, Risk},
    shares::ShareId,
    tasks::TaskId,
};
use schedule::Plan;
use std::time::Duration;
use tokio::task::AbortHandle;
use transfer::{Edit, Sync, Transfer};

pub use command::Question;
pub use encrypt::Encrypt;
pub use handover::Handover;

pub mod asking;
pub mod chooser;
pub mod command;
pub mod connect;
pub mod download;
pub mod encrypt;
pub mod handover;
pub mod mounts;
pub mod schedule;
pub mod shares;
pub mod times;
pub mod transfer;

/// `None` while counting, `Some(None)` if it could not be counted.
type Total = Option<Option<(i64, i64)>>;

pub enum Dialog {
    Name {
        at: Location,
        /// The item to rename. `None` creates a folder.
        item: Option<Item>,
        name: String,
        error: Option<String>,
        busy: bool,
    },
    Delete {
        action: Action,
        size: Total,
        typed: String,
        task: AbortHandle,
    },
    Transfer(Box<Transfer>),
    Sync(Box<Sync>),
    /// A sync that started by itself and waits for an answer.
    Asking(Box<Asking>),
    /// Creating or changing a saved task.
    Task(Box<Edit>),
    RemoveTask {
        id: TaskId,
        name: String,
    },
    Schedule(Box<Plan>),
    Import(Imported),
    /// Before a command that changes things.
    Command(Box<Question>),
    /// The password of the rclone settings.
    Encrypt(Box<Encrypt>),
    /// Sending remotes to another device.
    Handover(Box<Handover>),
    /// Opening the Remotarium of another computer.
    Connect(Box<connect::Connect>),
    /// Another computer may use the drives of this one.
    Lend {
        key: String,
        name: String,
    },
    Share(Box<shares::Form>),
    RemoveShare {
        id: ShareId,
        name: String,
    },
    Download(Box<download::Form>),
    /// Which files of a magnet link to take.
    DownloadFiles {
        id: DownloadId,
        name: String,
        files: Vec<Part>,
    },
    RemoveDownload {
        id: DownloadId,
        name: String,
    },
    Mount(Box<Form>),
    Unmount {
        id: MountId,
        name: String,
        pending: Option<u64>,
    },
    RemoveMount {
        id: MountId,
        name: String,
    },
    Export {
        at: Location,
        subfolders: bool,
        format: Format,
    },
    Details {
        at: Location,
        time: Option<i64>,
        is_dir: bool,
        size: Total,
    },
    Link {
        name: String,
        url: String,
    },
    Message {
        title: String,
        text: String,
        details: String,
    },
    RemoveRemote {
        name: String,
    },
    /// Closing the window for the first time.
    Stay,
    Quit {
        transfers: bool,
        /// Files that mounted drives still have to upload. `None` if rclone can't tell.
        uploads: Option<u64>,
        /// Downloads that are not complete, and how many of them can't go on later.
        downloads: (usize, usize),
        /// Commands from the Tools screen.
        commands: usize,
        /// Folders that others can use now.
        shares: usize,
        /// Tasks that run by themselves.
        schedules: usize,
    },
}

impl Dialog {
    /// The options in this dialog, if it has any.
    pub fn draft(&mut self) -> Option<&mut Draft> {
        match self {
            Self::Transfer(d) => Some(&mut d.draft),
            Self::Sync(d) => Some(&mut d.draft),
            Self::Task(d) => Some(&mut d.draft),
            _ => None,
        }
    }
    /// The transfer as it is filled in, or what is wrong with it.
    pub fn spec(&self) -> Option<Result<JobSpec, String>> {
        match self {
            Self::Transfer(d) => Some(Ok(d.spec.clone())),
            Self::Sync(d) => Some(Ok(d.spec.clone())),
            Self::Task(d) => Some(d.filled()),
            _ => None,
        }
    }

    /// An error: what happened, what to do, and rclone's own words underneath.
    pub fn message(title: &str, raw: &str) -> Self {
        let (text, details) = match advice(raw) {
            Some(a) => (a.to_owned(), raw.to_owned()),
            None => (sentence(raw), String::new()),
        };
        Self::Message {
            title: title.into(),
            text,
            details,
        }
    }

    /// Stops work that only served this dialog.
    pub fn abandon(&self) {
        match self {
            Self::Delete { task, .. } => task.abort(),
            Self::Transfer(d) => d.task.abort(),
            Self::Sync(d) => d.task.abort(),
            Self::Schedule(d) => {
                if let Some(j) = &d.job {
                    j.abort();
                }
            }
            _ => {}
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Done {
    No,
    Close,
    SaveName,
    Delete,
    Transfer,
    Sync,
    /// To a sync that waits for it.
    Answer(bool),
    CheckAgain,
    EditTask,
    /// Instead of a sync that deletes files.
    TwoWay,
    /// See what would happen, before starting.
    Preview,
    SaveAs,
    Command,
    SaveTask {
        run: bool,
    },
    Import,
    /// Now, or only to see what would happen.
    Run {
        dry: bool,
    },
    Encrypt,
    Handover,
    Pair,
    OpenServer,
    ForgetServer,
    Lend,
    StopLending,
    SaveMount,
    SaveShare,
    Download,
    TakeFiles,
    OpenTorrent,
    InstallAria2,
    SaveSchedule {
        remove: bool,
    },
    /// The schedule of a saved task, for this day if it has none.
    AskSchedule {
        id: TaskId,
        day: Option<Date>,
    },
    /// To the form before.
    Back,
    /// Now, or once everything is uploaded.
    Unmount {
        now: bool,
    },
    Export,
    Remove,
    Stay,
    Quit,
    QuitLater,
}

/// Between the sides of a dialog and what is in it.
const SIDE: f32 = 24.0;

/// What a dialog lies on.
fn sheet(ctx: &Context) -> Frame {
    let t = if ctx.style_of(ctx.theme()).visuals.dark_mode {
        Tokens::DARK
    } else {
        Tokens::LIGHT
    };
    Frame::new()
        .fill(t.panel)
        .stroke((1.0, t.line))
        .corner_radius(ROUND)
        .shadow(Shadow {
            offset: [0, 16],
            blur: 48,
            spread: 0,
            color: Color32::from_black_alpha(110),
        })
        .inner_margin(Margin {
            left: SIDE as i8,
            right: SIDE as i8,
            top: 18,
            // The buttons go down to the edge.
            bottom: 0,
        })
}

pub fn show(ctx: &Context, s: &mut State) {
    s.look_at_links(ctx);
    s.update_connect();
    let Some(dialog) = &mut s.dialog else { return };
    if let Dialog::Transfer(d) = dialog
        && !d.ask
    {
        // Most copies start at once. Only explain the wait if there is one.
        let grace = Duration::from_millis(300);
        if let Some(left) = grace.checked_sub(d.opened.elapsed()) {
            return ctx.request_repaint_after(left);
        }
    }
    let first = ctx.data_mut(|d| {
        let last = d.get_temp_mut_or(Id::unique("dialog"), 0);
        std::mem::replace(last, s.dialog_id) != s.dialog_id
    });
    let frame = sheet(ctx);
    let now = s.pretend_now.clone().unwrap_or_else(ZonedDateTime::now);
    let wide = match dialog {
        // Lists of files, and forms with many choices.
        Dialog::Transfer(_)
        | Dialog::Sync(_)
        | Dialog::Asking(_)
        | Dialog::Schedule(_)
        | Dialog::Task(_) => 600.0,
        _ => 540.0,
    };
    let modal = Modal::new(Id::unique("modal"))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(wide);
            ui.push_id(s.dialog_id, |ui| body(ui, dialog, &s.folders, first, &now))
                .inner
        });
    let asked = dialog.draft().is_some_and(|d| std::mem::take(&mut d.asked));
    let mut done = modal.inner;
    if asked && matches!(done, Done::No) {
        return s.show_matches();
    }
    let closed = ctx.data_mut(|d| d.remove_temp::<()>(Id::unique("close_dialog")));
    let escape = || ctx.input(|i| i.key_pressed(Key::Escape));
    if matches!(done, Done::No) && (closed.is_some() || escape()) {
        done = Done::Close;
    }
    apply(s, done);
}

fn apply(s: &mut State, done: Done) {
    match done {
        Done::No => {}
        Done::Close => s.close_dialog(),
        Done::SaveName => s.save_name(),
        Done::Stay => s.stay_in_tray(),
        // Here nobody has looked yet at what is unfinished.
        Done::Quit if matches!(s.dialog, Some(Dialog::Stay)) => {
            s.dialog = None;
            s.ask_quit();
        }
        Done::Quit => s.leave(),
        Done::QuitLater => {
            s.dialog = None;
            s.quit_when_done = true;
        }
        Done::Transfer => s.start_transfer(),
        Done::Preview => s.preview(),
        Done::Answer(yes) => s.answer_dialog(yes),
        Done::CheckAgain => s.check_question_again(),
        Done::EditTask => s.edit_asking_task(),
        Done::TwoWay => s.make_two_way(),
        Done::SaveTask { run } => s.save_task(run),
        Done::Encrypt => s.encrypt(),
        Done::Handover => s.hand_over(),
        Done::Pair => s.pair(),
        Done::OpenServer => s.use_server(true),
        Done::ForgetServer => s.use_server(false),
        Done::StopLending => s.take_back_drives(),
        Done::Lend => {
            if let Some(Dialog::Lend { key, .. }) = s.dialog.take() {
                s.lend(key);
            }
        }
        Done::Run { dry } => {
            let Some(Dialog::Command(q)) = s.dialog.take() else {
                return;
            };
            let Question {
                mut call, typed, ..
            } = *q;
            call.dry_run = dry;
            s.start_command(call, Some(&typed));
        }
        Done::SaveMount => s.save_mount(),
        Done::SaveShare => s.save_share(),
        Done::Download => s.save_download(),
        Done::TakeFiles => s.take_files(),
        Done::OpenTorrent => s.pick_torrent(),
        Done::InstallAria2 => s.install_aria2(),
        Done::SaveSchedule { remove } => s.save_schedule(remove),
        Done::AskSchedule { id, day } => s.ask_schedule(id, day),
        Done::Back => {
            if let Some(Dialog::Schedule(d)) = &mut s.dialog
                && let Some(form) = d.back.take()
            {
                s.show(Dialog::Task(form));
            }
        }
        Done::SaveAs | Done::Command => {
            let spec = match &s.dialog {
                Some(Dialog::Transfer(d)) => d.spec.clone(),
                Some(Dialog::Sync(d)) => d.spec.clone(),
                _ => return,
            };
            if done == Done::Command {
                s.copy_command(spec);
            } else {
                s.save_as_task(spec);
            }
        }
        Done::Delete
        | Done::Sync
        | Done::Import
        | Done::Unmount { .. }
        | Done::Export
        | Done::Remove => {
            let Some(dialog) = s.dialog.take() else {
                return;
            };
            dialog.abandon();
            match dialog {
                Dialog::Delete { action, typed, .. } => {
                    if let Ok(approved) = action.approve(&typed) {
                        s.delete(approved);
                    }
                }
                Dialog::Sync(d) => {
                    let d = *d;
                    if let Some(Ok(preview)) = d.preview
                        && let action = d.spec.sync_action(preview.into())
                        && let Ok(approved) = action.approve(&d.typed)
                    {
                        s.submit(d.spec, Consent::Sync(approved), None);
                    }
                }
                Dialog::Import(found) => s.save_imported(&found),
                Dialog::RemoveTask { id, .. } => s.remove_task(id),
                Dialog::RemoveMount { id, .. } => s.remove_mount(id),
                Dialog::RemoveShare { id, .. } => s.remove_share(id),
                Dialog::RemoveDownload { id, .. } => s.remove_download(id),
                Dialog::Unmount { id, .. } => {
                    s.unmount(id, done == Done::Unmount { now: true });
                }
                Dialog::Export {
                    at,
                    subfolders,
                    format,
                } => s.export(at, subfolders, format),
                Dialog::RemoveRemote { name } => s.remove_remote(name),
                _ => {}
            }
        }
    }
}

fn body(
    ui: &mut Ui,
    dialog: &mut Dialog,
    folders: &Folders,
    first: bool,
    now: &ZonedDateTime,
) -> Done {
    let t = Tokens::of(ui);
    match dialog {
        Dialog::Name {
            at,
            item,
            name,
            error,
            busy,
        } => {
            let renaming = item.is_some();
            title(ui, if renaming { "Rename" } else { "New folder" });
            let place = ui.label(RichText::new(format!("In {}", at.display())).color(t.muted));
            let mut edit = TextEdit::singleline(name)
                .desired_width(f32::INFINITY)
                .margin(FIELD)
                .show(ui);
            if first {
                edit.response.request_focus();
                // Leave the extension out, since it rarely changes.
                let stem = match (item, name.rfind('.')) {
                    (Some(i), Some(dot)) if !i.is_dir && dot > 0 => &name[..dot],
                    _ => name.as_str(),
                };
                let range = egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(stem.chars().count()),
                );
                edit.state.cursor.set_char_range(Some(range));
                edit.state.store(ui.ctx(), edit.response.id);
            }
            // Not on Enter alone, which may be meant for the Cancel button.
            let enter = edit.response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if enter {
                edit.response.request_focus();
            }
            (*edit.response).clone().labelled_by(place.id);
            if let Some(e) = error {
                error_text(ui, e);
            }
            let label = if renaming { "Rename" } else { "Create folder" };
            let done = buttons(ui, |ui| {
                if *busy {
                    loader::small(ui, loader::Kind::Ring);
                }
                ui.add_enabled_ui(!*busy, |ui| primary_button(ui, label))
                    .inner
                    .clicked()
            });
            match done {
                _ if enter && !*busy => Done::SaveName,
                Some(true) => Done::SaveName,
                None => Done::Close,
                _ => Done::No,
            }
        }
        Dialog::Delete {
            action,
            size,
            typed,
            ..
        } => {
            let Action::Delete { items, .. } = &*action else {
                return Done::Close;
            };
            let heading = match &items[..] {
                [one] => format!("Delete {}?", one.name),
                all => format!("Delete {}?", format::count(all.len(), "item")),
            };
            title(ui, &heading);
            let ok = risk(ui, action, typed, first);
            total(ui, size);
            let done = buttons(ui, |ui| {
                ui.add_enabled_ui(ok, |ui| danger_button(ui, "Delete"))
                    .inner
                    .clicked()
            });
            choose(done, Done::Delete)
        }
        Dialog::Transfer(d) => transfer::transfer(ui, d),
        Dialog::Sync(d) => transfer::sync(ui, d),
        Dialog::Asking(d) => asking::show(ui, d),
        Dialog::Task(d) => transfer::edit(ui, d, folders, first, now),
        Dialog::Import(found) => transfer::import(ui, found),
        Dialog::Command(d) => command::show(ui, d, first),
        Dialog::Encrypt(d) => encrypt::show(ui, d, first),
        Dialog::Handover(d) => handover::show(ui, d, first),
        Dialog::Connect(d) => connect::show(ui, d, first),
        Dialog::Mount(d) => mounts::form(ui, d, folders, first),
        Dialog::Share(d) => shares::form(ui, d, folders, first),
        Dialog::Download(d) => download::form(ui, d, folders, first),
        Dialog::DownloadFiles { name, files, .. } => download::choosing(ui, name, files),
        Dialog::RemoveDownload { name, .. } => {
            title(ui, &format!("Stop downloading {name}?"));
            ui.label("What is here of it so far is deleted. Your remote is not touched.");
            let done = buttons(ui, |ui| danger_button(ui, "Stop and delete").clicked());
            choose(done, Done::Remove)
        }
        Dialog::Schedule(d) => schedule::show(ui, d, now),
        Dialog::RemoveShare { name, .. } => {
            title(ui, &format!("Remove the share {name}?"));
            ui.label("Your files are not touched. Its password is forgotten.");
            let done = buttons(ui, |ui| danger_button(ui, "Remove").clicked());
            choose(done, Done::Remove)
        }
        Dialog::Unmount { name, pending, .. } => {
            title(ui, &format!("Unmount {name}?"));
            ui.label(match pending {
                Some(n) => format!(
                    "Not uploaded yet: {} that you saved there.",
                    format::count(*n as usize, "file")
                ),
                None => {
                    "Remotarium can't tell whether everything you saved there is uploaded.".into()
                }
            });
            ui.label("If you unmount now, the rest is uploaded the next time you mount it.");
            let mut now = false;
            let done = buttons(ui, |ui| {
                let wait = primary_button(ui, "Unmount when finished").clicked();
                now = ui.button("Unmount now").clicked();
                wait
            });
            if now {
                return Done::Unmount { now };
            }
            choose(done, Done::Unmount { now })
        }
        Dialog::RemoveMount { name, .. } => {
            title(ui, &format!("Remove the mount {name}?"));
            ui.label("Your files are not touched.");
            let done = buttons(ui, |ui| danger_button(ui, "Remove").clicked());
            choose(done, Done::Remove)
        }
        Dialog::Export {
            at,
            subfolders,
            format,
        } => {
            title(ui, &format!("Export the list of files in {}", at.name()));
            radio(ui, format, Format::Csv, "Table with sizes and dates (CSV)");
            radio(ui, format, Format::Text, "Only the paths (text)");
            ui.add_space(6.0);
            check(ui, subfolders, "Include everything in subfolders");
            let done = buttons(ui, |ui| primary_button(ui, "Export…").clicked());
            choose(done, Done::Export)
        }
        Dialog::RemoveTask { name, .. } => {
            title(ui, &format!("Delete the task {name}?"));
            ui.label("Only the saved task is deleted. Your files are not touched.");
            let done = buttons(ui, |ui| danger_button(ui, "Delete").clicked());
            choose(done, Done::Remove)
        }
        Dialog::Details {
            at,
            time,
            is_dir,
            size,
        } => {
            title(ui, at.name());
            row(ui, "Location", &at.parent().unwrap_or(at.clone()).display());
            if let Some(time) = time {
                row(ui, "Modified", &format::date_time(*time));
            }
            match size {
                None => loader::line(ui, loader::Kind::Ticks, "Counting files…"),
                Some(None) => row(ui, "Size", "Could not be counted"),
                Some(Some((n, bytes))) => {
                    if *is_dir {
                        row(ui, "Contains", &format::count(*n as usize, "file"));
                    }
                    row(ui, "Size", &format::size(*bytes));
                }
            }
            closing(ui)
        }
        Dialog::Link { name, url } => {
            title(ui, &format!("Link to {name}"));
            let note = ui.label("Anyone with this link can open it.");
            let mut text = url.as_str();
            let edit = TextEdit::singleline(&mut text)
                .desired_width(f32::INFINITY)
                .margin(FIELD)
                .show(ui)
                .response;
            (*edit).clone().labelled_by(note.id);
            let done = buttons(ui, |ui| primary_button(ui, "Copy link").clicked());
            if done == Some(true) {
                ui.copy_text(url.clone());
            }
            choose(done, Done::Close)
        }
        Dialog::Message {
            title: heading,
            text,
            details,
        } => {
            title(ui, heading);
            ui.label(text.as_str());
            if !details.is_empty() {
                fold(ui, details);
            }
            closing(ui)
        }
        Dialog::RemoveRemote { name } => {
            title(ui, &format!("Remove {name}?"));
            ui.label("Remotarium and rclone will forget this remote and its sign-in. Your files on it are not touched.");
            let done = buttons(ui, |ui| danger_button(ui, "Remove").clicked());
            choose(done, Done::Remove)
        }
        Dialog::Lend { name, .. } => {
            title(ui, &format!("Let {name} use the drives of this computer?"));
            ui.label(format!("They appear there as a remote. Copies, syncs and schedules on {name} can then read, change and delete files here, and so can everybody who is paired with it."));
            ui.label("It works while Remotarium runs on this computer. To end it, open “Connect to another Remotarium…” here.");
            let done = buttons(ui, |ui| primary_button(ui, "Allow").clicked());
            choose(done, Done::Lend)
        }
        Dialog::Stay => {
            title(ui, "Remotarium keeps running");
            ui.label("Without its window, it goes on with transfers and schedules, and keeps drives and shares on. You find its icon near the clock. To end it, choose Quit there.");
            let mut quit = false;
            let done = buttons(ui, |ui| {
                let stay = primary_button(ui, "Close the window").clicked();
                quit = ui.button("Quit").clicked();
                stay
            });
            if quit {
                return Done::Quit;
            }
            choose(done, Done::Stay)
        }
        Dialog::Quit {
            transfers,
            uploads,
            downloads,
            commands,
            shares,
            schedules,
        } => {
            let busy = *transfers || *commands > 0 || downloads.0 > 0;
            let unfinished = busy || *uploads != Some(0);
            title(
                ui,
                if unfinished {
                    "Quit before this is finished?"
                } else {
                    "Quit Remotarium?"
                },
            );
            if *shares > 0 {
                let n = format::count(*shares, "folder");
                ui.label(format!("{n} that you share can't be reached any more."));
            }
            if *schedules > 0 {
                let n = format::count(*schedules, "task");
                ui.label(format!(
                    "{n} with a schedule can't run until you open Remotarium again."
                ));
            }
            if *transfers {
                ui.label("Transfers stop, and you can resume them the next time you open Remotarium. A delete or rename that is still running may be left half done.");
            }
            if downloads.0 > 0 {
                let n = format::count(downloads.0, "download");
                let it = if downloads.0 == 1 {
                    "It goes"
                } else {
                    "They go"
                };
                let over = match downloads.1 {
                    0 => String::new(),
                    all if all == downloads.0 => ", from the start".into(),
                    some => format!(", {some} of them from the start"),
                };
                let when = "on the next time you open Remotarium";
                ui.label(format!("Not complete: {n}. {it} {when}{over}."));
            }
            if *commands > 0 {
                let n = format::count(*commands, "command");
                ui.label(format!("Still running in Tools: {n}. If you quit now, the work is cut off in the middle."));
            }
            match uploads {
                Some(0) => {}
                Some(n) => {
                    let n = format::count(*n as usize, "file");
                    ui.label(format!("Not uploaded yet: {n} that you saved on a mounted drive. If you quit now, the rest is uploaded the next time you mount it."));
                }
                None => {
                    ui.label("Remotarium can't tell whether everything you saved on a mounted drive is uploaded. Anything left is uploaded the next time you mount it.");
                }
            }
            let mut wait = false;
            let done = buttons(ui, |ui| {
                let now = danger_button(ui, if unfinished { "Quit now" } else { "Quit" }).clicked();
                wait = unfinished && ui.button("Quit when finished").clicked();
                now
            });
            if wait {
                return Done::QuitLater;
            }
            choose(done, Done::Quit)
        }
    }
}

/// `Ok` holds the new choice if one was made.
pub fn limit_box(
    ui: &mut Ui,
    id: &str,
    current: Option<&str>,
) -> Result<(egui::Response, Option<String>), egui::Response> {
    let name = |r: Option<&str>| match r {
        None => "Unlimited".to_owned(),
        Some(r) => format!("{} MB/s", r.trim_end_matches('M')),
    };
    let mut chosen = None;
    let r = dropdown(id, name(current))
        .show_ui(ui, |ui| {
            for rate in [
                None,
                Some("1M"),
                Some("2M"),
                Some("5M"),
                Some("10M"),
                Some("25M"),
                Some("50M"),
                Some("100M"),
            ] {
                if ui.selectable_label(rate == current, name(rate)).clicked() {
                    chosen = Some(rate.map(str::to_owned));
                }
            }
        })
        .response;
    match chosen {
        Some(c) => Ok((r, c)),
        None => Err(r),
    }
}

/// Explains the risk and returns whether the person has done enough to confirm it.
fn risk(ui: &mut Ui, action: &Action, typed: &mut String, focus: bool) -> bool {
    match action.risk() {
        Risk::Confirm { paths, note } => {
            list(ui, "paths", paths.len(), |i| paths[i].clone());
            ui.label(note);
            true
        }
        Risk::TypeName { name, note } => {
            ui.label(note);
            ui.add_space(6.0);
            let label =
                ui.label(RichText::new(format!("Type {name} to continue")).font(semibold(14.0)));
            let edit = ui.add(
                TextEdit::singleline(typed)
                    .desired_width(f32::INFINITY)
                    .margin(FIELD),
            );
            if focus {
                edit.request_focus();
            }
            edit.labelled_by(label.id);
            *typed == name
        }
    }
}

/// The same where the folders are shown already.
fn consent(ui: &mut Ui, action: &Action, typed: &mut String) -> bool {
    match action.risk() {
        Risk::Confirm { note, .. } => {
            ui.label(RichText::new(note).color(Tokens::of(ui).muted));
            true
        }
        Risk::TypeName { .. } => risk(ui, action, typed, false),
    }
}

/// What the dialog is about, and a way out.
fn title(ui: &mut Ui, text: &str) {
    let t = Tokens::of(ui);
    let all = ui.available_rect_before_wrap();
    ui.scope(|ui| {
        ui.set_max_width(all.width() - 44.0);
        ui.add(egui::Label::new(RichText::new(text).font(display(19.0))).wrap());
    });
    let rect = Rect::from_min_size(
        pos2(all.right() - 24.0, all.top() - 4.0),
        egui::vec2(32.0, 32.0),
    );
    let r = ui.interact(rect, ui.scope_id().with("close"), Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Close this window"));
    let over = r.hovered() || r.has_focus();
    let (fill, color) = match over {
        true => (t.raised, t.text),
        false => (t.panel, t.muted),
    };
    ui.painter().rect_filled(rect, 10, fill);
    let middle = egui::Align2::CENTER_CENTER;
    ui.painter()
        .text(rect.center(), middle, icon::X, regular(17.0), color);
    if r.clicked() {
        ui.data_mut(|d| d.insert_temp(Id::unique("close_dialog"), ()));
    }
    ui.add_space(8.0);
    edge(ui);
    ui.add_space(14.0);
}

/// A line from one side of the dialog to the other.
fn edge(ui: &mut Ui) {
    let (all, y) = (
        ui.max_rect().expand2(egui::vec2(SIDE, 0.0)),
        ui.cursor().top(),
    );
    let line = Tokens::of(ui).line;
    ui.painter().hline(all.x_range(), y, (1.0, line));
}

fn row(ui: &mut Ui, name: &str, value: &str) {
    let t = Tokens::of(ui);
    let from_left = Layout::left_to_right(Align::Min);
    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 20.0), from_left, |ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(76.0, 20.0),
            Layout::left_to_right(Align::Min),
            |ui| {
                ui.set_min_width(76.0);
                ui.label(RichText::new(name).color(t.muted));
            },
        );
        ui.add(egui::Label::new(value).wrap());
    });
}

pub(crate) fn list(ui: &mut Ui, id: &str, n: usize, text: impl Fn(usize) -> String) {
    let t = Tokens::of(ui);
    Frame::new()
        .fill(t.bg)
        .corner_radius(RADIUS)
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let lines = if n > 0 { text(0).lines().count() } else { 1 };
            let height = 17.0 * lines as f32;
            ui.spacing_mut().item_spacing.y = 4.0;
            // Two lists and the buttons must fit the smallest window.
            let most = (ui.ctx().content_rect().height() * 0.2).clamp(60.0, 180.0);
            ScrollArea::vertical()
                .id_salt(id)
                .max_height(most)
                .auto_shrink([false, true])
                .show_rows(ui, height, n, |ui, range| {
                    for i in range {
                        let text = text(i);
                        let line = |ui: &mut Ui, s: &str, c| {
                            let s = RichText::new(s).font(regular(13.0)).color(c);
                            let size = egui::vec2(ui.available_width(), 17.0);
                            let left = Layout::left_to_right(Align::Center);
                            ui.allocate_ui_with_layout(size, left, |ui| {
                                ui.set_min_width(size.x);
                                ui.add(egui::Label::new(s).truncate());
                            });
                        };
                        ui.scope(|ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            ui.spacing_mut().interact_size.y = 0.0;
                            for (k, l) in text.lines().enumerate() {
                                line(ui, l, if k == 0 { t.text } else { t.muted });
                            }
                        });
                    }
                });
        });
}

fn total(ui: &mut Ui, size: &Total) {
    match size {
        None => loader::line(ui, loader::Kind::Ticks, "Counting files…"),
        Some(Some((n, bytes))) => {
            let n = format::count(*n as usize, "file");
            ui.label(RichText::new(format!("{n}, {}", format::size(*bytes))).font(semibold(14.0)));
        }
        Some(None) => {
            ui.label("The number of files could not be counted.");
        }
    }
}

pub(crate) fn problem(ui: &mut Ui, text: &str, raw: &str) {
    let t = Tokens::of(ui);
    ui.label(RichText::new(text).color(t.danger));
    if let Some(a) = advice(raw) {
        ui.label(a);
    }
    fold(ui, raw);
}

pub fn fold(ui: &mut Ui, details: &str) {
    ui.collapsing("Details", |ui| {
        ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(details).monospace().size(12.0)).wrap());
        });
    });
}

/// The buttons at the end of a dialog, from the right.
fn footer<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let t = Tokens::of(ui);
    ui.add_space(12.0);
    let (left, right) = (ui.max_rect().left() - SIDE, ui.max_rect().right() + SIDE);
    let top = ui.cursor().top();
    let height = CONTROL + 28.0;
    let band = Rect::from_min_max(pos2(left, top), pos2(right, top + height));
    let below = CornerRadius {
        sw: ROUND - 1,
        se: ROUND - 1,
        ..CornerRadius::ZERO
    };
    ui.painter()
        .rect_filled(band, below, t.bg.gamma_multiply(0.55));
    edge(ui);
    ui.spacing_mut().item_spacing.y = 0.0;
    let size = egui::vec2(ui.available_width(), height);
    let from_right = Layout::right_to_left(Align::Center);
    ui.allocate_ui_with_layout(size, from_right, add).inner
}

/// Cancel, plus the main action on the right. `None` means Cancel.
fn buttons(ui: &mut Ui, main: impl FnOnce(&mut Ui) -> bool) -> Option<bool> {
    footer(ui, |ui| {
        let main = main(ui);
        (!ui.button("Cancel").clicked()).then_some(main)
    })
}

/// For a dialog that only tells something.
fn closing(ui: &mut Ui) -> Done {
    match footer(ui, |ui| ui.button("Close").clicked()) {
        true => Done::Close,
        false => Done::No,
    }
}

fn choose(clicked: Option<bool>, action: Done) -> Done {
    match clicked {
        None => Done::Close,
        Some(true) => action,
        Some(false) => Done::No,
    }
}
