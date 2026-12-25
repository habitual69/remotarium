//! Questions and messages shown above the app.
use crate::{
    format,
    screens::shell::{danger_button, primary_button},
    state::{State, advice, job_title, sentence},
    theme::{RADIUS, Tokens, regular, semibold},
    widgets::option_form::error_text,
};
use eframe::egui::{
    self, Align, ComboBox, Context, Frame, Id, Key, Layout, Margin, Modal, RichText, ScrollArea,
    TextEdit, Ui,
};
use rt_core::{
    jobs::{Consent, Existing, JobId, JobKind, JobSpec},
    location::Location,
    preview::{Conflict, Preview},
    safety::{Action, Item, Risk},
};
use std::time::{Duration, Instant};
use tokio::task::AbortHandle;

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
    Transfer {
        spec: JobSpec,
        /// The finished job this one continues.
        old: Option<JobId>,
        /// `None` while checking.
        conflicts: Option<Result<Vec<Conflict>, String>>,
        ask: bool,
        opened: Instant,
        task: AbortHandle,
    },
    Sync {
        spec: JobSpec,
        preview: Option<Result<Preview, String>>,
        typed: String,
        task: AbortHandle,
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
    },
}

impl Dialog {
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
            Self::Delete { task, .. } | Self::Transfer { task, .. } | Self::Sync { task, .. } => {
                task.abort();
            }
            _ => {}
        }
    }
}

enum Done {
    No,
    Close,
    SaveName,
    Delete,
    Transfer,
    Sync,
    Remove,
    Stay,
    Quit,
    QuitLater,
}

pub fn show(ctx: &Context, s: &mut State) {
    let Some(dialog) = &mut s.dialog else { return };
    if let Dialog::Transfer {
        ask: false, opened, ..
    } = dialog
    {
        // Most copies start at once. Only explain the wait if there is one.
        let grace = Duration::from_millis(300);
        if let Some(left) = grace.checked_sub(opened.elapsed()) {
            return ctx.request_repaint_after(left);
        }
    }
    let first = ctx.data_mut(|d| {
        let last = d.get_temp_mut_or(Id::unique("dialog"), 0);
        std::mem::replace(last, s.dialog_id) != s.dialog_id
    });
    let t = if ctx.style_of(ctx.theme()).visuals.dark_mode {
        Tokens::DARK
    } else {
        Tokens::LIGHT
    };
    let frame = Frame::new()
        .fill(t.panel)
        .stroke((1.0, t.line))
        .corner_radius(RADIUS + 4)
        .inner_margin(Margin::same(22));
    let modal = Modal::new(Id::unique("modal"))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(460.0);
            body(ui, dialog, first)
        });
    let mut done = modal.inner;
    if matches!(done, Done::No) && ctx.input(|i| i.key_pressed(Key::Escape)) {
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
        Done::Quit => s.leave(),
        Done::QuitLater => {
            s.dialog = None;
            s.quit_when_done = true;
        }
        Done::Delete | Done::Transfer | Done::Sync | Done::Remove => {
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
                Dialog::Transfer {
                    spec,
                    old,
                    conflicts,
                    ..
                } => {
                    let consent = match conflicts {
                        Some(Ok(shown)) => Consent::Replace(shown),
                        _ => Consent::Unchecked,
                    };
                    s.submit(spec, consent, old);
                }
                Dialog::Sync {
                    spec,
                    preview: Some(Ok(preview)),
                    typed,
                    ..
                } => {
                    if let Ok(approved) = spec.sync_action(preview).approve(&typed) {
                        s.submit(spec, Consent::Sync(approved), None);
                    }
                }
                Dialog::RemoveRemote { name } => s.remove_remote(name),
                _ => {}
            }
        }
    }
}

fn body(ui: &mut Ui, dialog: &mut Dialog, first: bool) -> Done {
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
                .margin(Margin::symmetric(10, 7))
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
                    ui.spinner();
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
        Dialog::Transfer {
            spec, conflicts, ..
        } => transfer(ui, spec, conflicts),
        Dialog::Sync {
            spec,
            preview,
            typed,
            ..
        } => {
            title(ui, &format!("Sync {}?", spec.from.name()));
            // Without a preview nothing can be approved yet, but the risk is the same.
            let action = spec.sync_action(Preview::default());
            let ok = risk(ui, &action, typed, false);
            let mut ready = false;
            match preview {
                None => waiting(ui, "Checking what would change…"),
                Some(Err(e)) => problem(ui, "This could not be checked, so it can't start.", e),
                Some(Ok(p)) => {
                    ready = true;
                    sync_preview(ui, p);
                }
            }
            let done = buttons(ui, |ui| {
                let enabled = ok && ready;
                ui.add_enabled_ui(enabled, |ui| danger_button(ui, "Sync"))
                    .inner
                    .clicked()
            });
            choose(done, Done::Sync)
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
                None => waiting(ui, "Counting files…"),
                Some(None) => row(ui, "Size", "Could not be counted"),
                Some(Some((n, bytes))) => {
                    if *is_dir {
                        row(ui, "Contains", &format::count(*n as usize, "file"));
                    }
                    row(ui, "Size", &format::size(*bytes));
                }
            }
            ui.add_space(12.0);
            if ui.button("Close").clicked() {
                Done::Close
            } else {
                Done::No
            }
        }
        Dialog::Link { name, url } => {
            title(ui, &format!("Link to {name}"));
            let note = ui.label("Anyone with this link can open it.");
            let mut text = url.as_str();
            let edit = TextEdit::singleline(&mut text)
                .desired_width(f32::INFINITY)
                .margin(Margin::symmetric(10, 7))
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
            ui.add_space(12.0);
            let close = ui.button("Close");
            if close.clicked() {
                Done::Close
            } else {
                Done::No
            }
        }
        Dialog::RemoveRemote { name } => {
            title(ui, &format!("Remove {name}?"));
            ui.label("Remotarium and rclone will forget this remote and its sign-in. Your files on it are not touched.");
            let done = buttons(ui, |ui| danger_button(ui, "Remove").clicked());
            choose(done, Done::Remove)
        }
        Dialog::Stay => {
            title(ui, "Remotarium keeps running");
            ui.label("Without its window, it goes on with transfers and keeps drives mounted. You find it near the clock. To end it, choose Quit there.");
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
        Dialog::Quit { transfers, uploads } => {
            title(ui, "Quit before this is finished?");
            if *transfers {
                ui.label("Transfers stop, and you can resume them the next time you open Remotarium. A delete or rename that is still running may be left half done.");
            }
            match uploads {
                Some(0) => {}
                Some(n) => {
                    let n = format::count(*n as usize, "file");
                    ui.label(format!("{n} that you saved on a mounted drive still have to be uploaded. If you quit now, they are uploaded the next time you mount it."));
                }
                None => {
                    ui.label("Remotarium can't tell whether everything you saved on a mounted drive is uploaded. Anything left is uploaded the next time you mount it.");
                }
            }
            let mut wait = false;
            let done = buttons(ui, |ui| {
                let now = danger_button(ui, "Quit now").clicked();
                wait = ui.button("Quit when finished").clicked();
                now
            });
            if wait {
                return Done::QuitLater;
            }
            choose(done, Done::Quit)
        }
    }
}

fn sync_preview(ui: &mut Ui, p: &Preview) {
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
    if !p.replaces.is_empty() {
        let n = format::count(p.replaces.len(), "file");
        head(ui, format!("Replace {n}:"), t.warn);
        // Losing newer work matters most, so it comes first.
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
    if p.deletes.is_empty() {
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

fn transfer(
    ui: &mut Ui,
    spec: &mut JobSpec,
    conflicts: &mut Option<Result<Vec<Conflict>, String>>,
) -> Done {
    let t = Tokens::of(ui);
    title(ui, &format!("{}?", job_title(spec)));
    row(ui, "From", &spec.from.display());
    // The exact final path, so a folder's contents are never a surprise.
    let to = match &spec.items[..] {
        [one] => spec.to.join(&one.name),
        _ => spec.to.clone(),
    };
    row(ui, "To", &to.display());
    ui.add_space(6.0);
    let mut ready = true;
    match conflicts {
        None => {
            ready = false;
            waiting(ui, "Checking for files that already exist…");
        }
        Some(Err(e)) => {
            problem(
                ui,
                "Existing files could not be checked. Choose what should happen to them.",
                e,
            );
            existing(ui, spec);
        }
        Some(Ok(c)) if c.is_empty() => {
            ui.label(RichText::new("Nothing at the destination will be replaced.").color(t.muted));
        }
        Some(Ok(c)) => {
            let n = format::count(c.len(), "file");
            let text = format!("{n} already there with different contents:");
            ui.label(RichText::new(text).font(semibold(14.0)).color(t.warn));
            list(ui, "conflicts", c.len(), |i| replaced(&c[i]));
            existing(ui, spec);
        }
    }
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let label = ui.label("Speed limit for each file");
        limit_box(ui, "per_file", spec.per_file_limit.as_deref())
            .map_or_else(
                |r| r,
                |(r, new)| {
                    spec.per_file_limit = new;
                    r
                },
            )
            .labelled_by(label.id);
    });
    let verb = if spec.kind == JobKind::Move {
        "Move"
    } else {
        "Copy"
    };
    let done = buttons(ui, |ui| {
        ui.add_enabled_ui(ready, |ui| primary_button(ui, verb))
            .inner
            .clicked()
    });
    choose(done, Done::Transfer)
}

fn existing(ui: &mut Ui, spec: &mut JobSpec) {
    ui.add_space(4.0);
    for (choice, text) in [
        (Existing::Overwrite, "Replace them"),
        (Existing::ReplaceOlder, "Replace only older files"),
        (
            Existing::Skip,
            "Keep them and leave these files where they are",
        ),
    ] {
        // rclone would delete the files such a move skips.
        if choice == Existing::ReplaceOlder && spec.kind == JobKind::Move {
            continue;
        }
        ui.radio_value(&mut spec.existing, choice, text);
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
    let r = ComboBox::from_id_salt(id)
        .selected_text(name(current))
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
                    .margin(Margin::symmetric(10, 7)),
            );
            if focus {
                edit.request_focus();
            }
            edit.labelled_by(label.id);
            *typed == name
        }
    }
}

fn title(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).font(semibold(18.0))).wrap());
    ui.add_space(6.0);
}

fn row(ui: &mut Ui, name: &str, value: &str) {
    let t = Tokens::of(ui);
    ui.horizontal(|ui| {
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

fn list(ui: &mut Ui, id: &str, n: usize, text: impl Fn(usize) -> String) {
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
        None => waiting(ui, "Counting files…"),
        Some(Some((n, bytes))) => {
            let n = format::count(*n as usize, "file");
            ui.label(RichText::new(format!("{n}, {}", format::size(*bytes))).font(semibold(14.0)));
        }
        Some(None) => {
            ui.label("The number of files could not be counted.");
        }
    }
}

fn waiting(ui: &mut Ui, text: &str) {
    ui.horizontal(|ui| {
        ui.spinner();
        ui.label(text);
    });
}

fn problem(ui: &mut Ui, text: &str, raw: &str) {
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

/// Cancel, plus the main action on the right. `None` means Cancel.
fn buttons(ui: &mut Ui, main: impl FnOnce(&mut Ui) -> bool) -> Option<bool> {
    ui.add_space(14.0);
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), 32.0),
        Layout::right_to_left(Align::Center),
        |ui| {
            let main = main(ui);
            (!ui.button("Cancel").clicked()).then_some(main)
        },
    )
    .inner
}

fn choose(clicked: Option<bool>, action: Done) -> Done {
    match clicked {
        None => Done::Close,
        Some(true) => action,
        Some(false) => Done::No,
    }
}
