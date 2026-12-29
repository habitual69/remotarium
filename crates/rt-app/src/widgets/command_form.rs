//! A form for any rclone command, made from its help, and what the command prints.
use super::{
    glass::{block, folding, grid, switch},
    loader,
    option_form::{dropdown, error_text, help_text, input, labelled},
    place_field::{Want, new_file, pick, place, remote, suggest, written},
};
use crate::{
    folders::Folders,
    format,
    screens::shell::{danger_button, line, primary_button},
    state::sentence,
    theme::{CONTROL, EDGE, FIELD, Tokens, regular, semibold},
};
use eframe::egui::{
    self, Align, Frame, Label, Layout, Margin, Response, RichText, ScrollArea, Sense, TextEdit, Ui,
    vec2,
};
use egui_phosphor::regular as icon;
use rt_core::{
    commands::{
        Call, Flag, HASHES, Help, Input, Kind, Param, RunId, RunInfo, RunState, input as reads,
        is_offered, is_secret, needs,
    },
    location::Location,
    remotes::RemoteInfo,
};
use std::collections::BTreeMap;

pub struct Form {
    pub path: String,
    /// One line about it.
    pub about: String,
    /// `None` until rclone answers.
    pub help: Option<Result<Help, String>>,
    params: Vec<(Param, String)>,
    flags: BTreeMap<String, String>,
    more: String,
    /// What the command reads.
    text: String,
    pub run: Option<RunId>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Run,
    /// See what it would do.
    Try,
}

impl Form {
    pub fn new(path: &str, about: &str) -> Self {
        Self {
            path: path.into(),
            about: about.into(),
            help: None,
            params: vec![],
            flags: BTreeMap::new(),
            more: String::new(),
            text: String::new(),
            run: None,
            error: None,
        }
    }

    pub fn loaded(&mut self, help: Result<Help, String>) {
        if let Ok(h) = &help {
            self.params = Call::new(&self.path, h).params;
        }
        self.help = Some(help);
    }

    /// Fills in the first place that is still empty: what is open, or the only remote.
    pub fn fill_place(&mut self, open: Option<&Location>, remotes: &[RemoteInfo]) {
        let path = self.path.clone();
        let empty = |(p, v): &&mut (Param, String)| p.is_place() && v.is_empty();
        let Some((p, v)) = self.params.iter_mut().find(empty) else {
            return;
        };
        let mut fits = remotes
            .iter()
            .filter(|r| only(&path).is_none_or(|k| r.kind == k));
        let one = match (fits.clone().count(), fits.next()) {
            (1, Some(r)) => Some(r.name.as_str()),
            _ => None,
        };
        let text = match p.kind {
            Kind::Remote => {
                let open = open.map(Location::root_name);
                let mut fits = remotes.iter().filter(|r| Some(r.name.as_str()) == open);
                let open = fits.find(|r| only(&path).is_none_or(|k| r.kind == k));
                let name = open.map(|r| r.name.as_str()).or(one);
                name.map(|n| format!("{n}{}", end(p)))
            }
            Kind::Folder | Kind::Any => open
                .map(written)
                .or(one.map(|n| written(&Location::remote(n)))),
            Kind::NewFile | Kind::Text => None,
        };
        *v = text.unwrap_or_default();
    }

    /// Adds a file to an option.
    pub fn add_file(&mut self, flag: &str, file: &str) {
        let list = matches!(&self.help, Some(Ok(h)) if h.flag(flag).is_some_and(Flag::is_list));
        let value = self.flags.entry(flag.into()).or_default();
        if !list || value.trim().is_empty() {
            *value = file.into();
        } else {
            *value = format!("{}\n{file}", value.trim_end());
        }
    }

    /// The command as it is filled in.
    pub fn call(&self) -> Call {
        let known = |name: &str| match &self.help {
            Some(Ok(h)) => h.flag(name),
            _ => None,
        };
        let mut flags = vec![];
        for (name, value) in self.flags.iter().filter(|(_, v)| !v.is_empty()) {
            if known(name).is_some_and(Flag::is_list) {
                let each = value.lines().map(str::trim).filter(|l| !l.is_empty());
                flags.extend(each.map(|l| (name.clone(), l.to_owned())));
            } else {
                flags.push((name.clone(), value.clone()));
            }
        }
        let text = || self.text.clone().into_bytes();
        Call {
            path: self.path.clone(),
            params: self.params.clone(),
            flags,
            more: self.more.clone(),
            input: (reads(&self.path) != Input::None).then(text),
            dry_run: false,
        }
    }

    pub fn can_try(&self) -> bool {
        matches!(&self.help, Some(Ok(h)) if self.call().can_try(h))
    }
}

/// The type of storage that a command is only for.
fn only(path: &str) -> Option<&'static str> {
    (path == "cryptdecode").then_some("crypt")
}
/// What follows the name of a remote.
fn end(p: &Param) -> &'static str {
    if p.name.ends_with(':') { ":" } else { "" }
}

/// The fields of a command, in cards. Returns an option for which to choose a file.
pub fn show(ui: &mut Ui, f: &mut Form, from: &Folders) -> Option<String> {
    let mut browse = None;
    let help = match &f.help {
        None => {
            let text = "Asking rclone about this command…";
            block(ui, |ui| loader::line(ui, loader::Kind::Dots, text));
            return None;
        }
        Some(Err(e)) => {
            let text = "rclone did not explain this command.";
            block(ui, |ui| crate::dialogs::problem(ui, text, e));
            return None;
        }
        Some(Ok(h)) => h,
    };
    let first = needs(&f.path);
    let needed = first.and_then(|n| help.flag(n));
    let reads = reads(&f.path);
    if !f.params.is_empty() || needed.is_some() || reads != Input::None {
        block(ui, |ui| {
            // What can be chosen may depend on the place.
            let at = f.params.iter().find(|(p, _)| p.is_place());
            let at = at.map_or(String::new(), |(_, v)| v.clone());
            grid(ui, f.params.len(), 300.0, |ui, i| {
                let (p, value) = &mut f.params[i];
                param(ui, &f.path, (i, p), value, &at, from);
            });
            match reads {
                Input::None => {}
                Input::Text => labelled(ui, "Contents of the file", "", "", None, |ui| {
                    let edit = TextEdit::multiline(&mut f.text).desired_rows(8);
                    let edit = edit.desired_width(f32::INFINITY);
                    ui.add(edit.margin(FIELD))
                }),
                Input::Secret => labelled(ui, "Password", "", "", None, |ui| {
                    input(ui, &mut f.text, "", true)
                }),
            }
            if let Some(flag) = needed {
                control(ui, flag, &mut f.flags, "Choose…", from, &mut browse);
            }
        });
    }
    let mut groups: Vec<_> = help.groups.iter().collect();
    // What only this command has comes first.
    groups.sort_by_key(|g| !g.name.is_empty());
    for g in groups {
        let offered = g.flags.iter().filter(|f| is_offered(&f.name));
        let offered = offered.filter(|f| Some(f.name.as_str()) != first);
        let (switches, others): (Vec<&Flag>, Vec<&Flag>) = offered.partition(|f| f.is_switch());
        let all = switches.len() + others.len();
        if all == 0 {
            continue;
        }
        let title = match g.name.as_str() {
            "" => "Options of this command".to_owned(),
            name => format!("{name} options"),
        };
        let each = switches.iter().chain(&others);
        let title = match each.filter(|x| f.flags.contains_key(&x.name)).count() {
            0 => title,
            n => format!("{title} ({n} set)"),
        };
        let open = g.name.is_empty() && all < 16;
        folding(ui, ("group", &g.name), &title, open, |ui| {
            for part in [&switches, &others] {
                grid(ui, part.len(), 260.0, |ui, i| {
                    control(ui, part[i], &mut f.flags, "Default", from, &mut browse);
                });
            }
        });
    }
    block(ui, |ui| {
        let help = "Anything else that rclone understands.";
        labelled(ui, "Further options", help, "", None, |ui| {
            input(ui, &mut f.more, "--max-depth 2", false)
        });
    });
    let title = "What rclone says about this command";
    folding(ui, "about", title, false, |ui| help_text(ui, &help.about));
    browse
}

fn param(
    ui: &mut Ui,
    path: &str,
    (i, p): (usize, &Param),
    value: &mut String,
    // The place that the command is about.
    at: &str,
    from: &Folders,
) {
    let (label, hint) = named(path, p);
    let label = match p.optional {
        true => format!("{label} (optional)"),
        false => label,
    };
    labelled(ui, &label, "", "", None, |ui| {
        let id = format!("param {i}");
        match p.kind {
            Kind::Remote => return remote(ui, &id, value, only(path), end(p), from),
            Kind::Folder => return place(ui, &id, value, Want::Folder, from),
            Kind::Any => return place(ui, &id, value, Want::Any, from),
            Kind::NewFile => return new_file(ui, &id, value, from),
            Kind::Text => {}
        }
        match (path, p.name.as_str()) {
            (_, "hash") => return choice(ui, &id, value, &HASHES, "Choose…"),
            (_, "tier") => return suggest(ui, &id, value, hint, &from.tiers(at)),
            ("backend", "command") => {
                if let Some(all @ [_, ..]) = from.special(at) {
                    let help = ("help".into(), "Explains all of them".into());
                    let all = all.iter().map(|c| (c.name.clone(), c.short.clone()));
                    let all: Vec<_> = std::iter::once(help).chain(all).collect();
                    return pick(ui, &id, value, &all, "Choose…");
                }
            }
            ("authorize", "backendname") | ("help backend", _) => {
                if let Some(all) = &from.providers {
                    let all = all.iter().map(|p| (p.name.clone(), p.description.clone()));
                    let all: Vec<_> = all.collect();
                    return pick(ui, &id, value, &all, "Choose…");
                }
            }
            _ => {}
        }
        ui.push_id(id, |ui| input(ui, value, hint, false)).inner
    });
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Press {
    Run(Act),
    Copy(String),
}

/// The command as it is so far, and the buttons that run it.
/// `running` is set while its last run goes on.
pub fn actions(ui: &mut Ui, f: &Form, running: bool) -> Option<Press> {
    let (call, can_try) = (f.call(), f.can_try());
    let text = call.text();
    let mut press = None;
    if let Some(e) = &f.error {
        error_text(ui, &sentence(e));
        ui.add_space(4.0);
    }
    let preview = |ui: &mut Ui, press: &mut Option<Press>| {
        let t = Tokens::of(ui);
        let size = vec2(ui.available_width(), CONTROL);
        let (rect, r) = ui.allocate_exact_size(size, Sense::click());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &text));
        let over = r.hovered() || r.has_focus();
        let edge = if over { t.muted } else { t.line };
        let inside = egui::StrokeKind::Inside;
        ui.painter().rect(rect, EDGE, t.bg, (1.0, edge), inside);
        let at = egui::Align2::RIGHT_CENTER;
        let right = rect.right_center() - vec2(12.0, 0.0);
        ui.painter()
            .text(right, at, icon::COPY, regular(16.0), t.muted);
        let mut room = rect.shrink2(vec2(14.0, 0.0));
        room.max.x -= 22.0;
        line(ui, room, &text, egui::FontId::monospace(12.5), t.muted);
        if r.on_hover_text("Click to copy this command").clicked() {
            *press = Some(Press::Copy(text.clone()));
        }
    };
    let wide = ui.available_width() > 560.0;
    if !wide {
        preview(ui, &mut press);
    }
    let size = vec2(ui.available_width(), CONTROL);
    let from_right = Layout::right_to_left(Align::Center);
    ui.allocate_ui_with_layout(size, from_right, |ui| {
        ui.add_enabled_ui(!running, |ui| {
            let run = match call.only_reads() {
                true => primary_button(ui, "Run"),
                false => danger_button(ui, "Run…"),
            };
            if run.clicked() {
                press = Some(Press::Run(Act::Run));
            }
            if can_try && ui.button("Try without changes").clicked() {
                press = Some(Press::Run(Act::Try));
            }
        });
        if wide {
            ui.add_space(4.0);
            preview(ui, &mut press);
        }
    });
    press
}

/// What to call a parameter, and an example.
fn named(path: &str, p: &Param) -> (String, &'static str) {
    let name = match (path, p.name.as_str()) {
        ("backend", "command") => return ("Special command".into(), "help"),
        ("backend", "args") => "What it needs",
        ("authorize", "backendname") | ("help backend", _) => "Type of storage",
        _ if p.kind == Kind::Remote => "Remote",
        _ if p.kind == Kind::NewFile => "Folder",
        (_, "address") => return ("Web address".into(), "https://"),
        (_, "hash") => "Kind of checksum",
        (_, "tier") => return ("Storage class".into(), "DEEP_ARCHIVE"),
        (_, "encryptedfilename") => "Encrypted names",
        ("about", _) => "Remote or drive",
        _ if p.kind == Kind::Folder && p.name != "destination" => "Folder",
        (_, "remote:path" | "remote" | "path") => "Folder or file",
        (_, "source:path" | "source" | "source:sourcepath") => "From",
        (_, "dest:path" | "destination" | "dest:destpath") => "To",
        (_, other) => return (word(other), ""),
    };
    (name.into(), "")
}

/// `max-depth` as `Max depth`.
fn word(name: &str) -> String {
    let text = name.replace(['-', '_'], " ");
    let mut c = text.chars();
    c.next()
        .map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

fn example(kind: &str) -> &'static str {
    match kind {
        "Duration" => "30s, 10m, 1h",
        "SizeSuffix" => "100k, 10M, 1G",
        "BwTimetable" => "5M",
        "Time" => "2026-12-31",
        "int" | "int64" | "uint32" | "float" => "0",
        _ => "",
    }
}

pub fn choice(ui: &mut Ui, id: &str, value: &mut String, all: &[&str], none: &str) -> Response {
    let text = if value.is_empty() {
        none
    } else {
        value.as_str()
    };
    let mut new = None;
    let r = dropdown(id, text)
        .width(ui.available_width())
        .truncate()
        .show_ui(ui, |ui| {
            for v in std::iter::once("").chain(all.iter().copied()) {
                let text = if v.is_empty() { none } else { v };
                if ui.selectable_label(v == value, text).clicked() {
                    new = Some(v.to_owned());
                }
            }
        })
        .response;
    if let Some(v) = new {
        *value = v;
    }
    r
}

/// Options that take a folder, and those that take a file on this computer.
const FOLDERS: [&str; 3] = ["backup-dir", "compare-dest", "copy-dest"];
const FILES: [&str; 10] = [
    "exclude-from",
    "files-from",
    "files-from-raw",
    "files-from0",
    "filter-from",
    "include-from",
    "metadata-exclude-from",
    "metadata-filter-from",
    "metadata-include-from",
    "ca-cert",
];

fn control(
    ui: &mut Ui,
    flag: &Flag,
    flags: &mut BTreeMap<String, String>,
    none: &str,
    from: &Folders,
    browse: &mut Option<String>,
) {
    let mut value = flags.get(&flag.name).cloned().unwrap_or_default();
    let (label, help) = match flag.name.as_str() {
        "dedupe-mode" => (
            "What to do with duplicates".into(),
            "“list” only shows them, and “skip” deletes only exact copies. The others also keep \
             just one of the different versions, or give each its own name.",
        ),
        "name-transform" => (
            "How to change the names".into(),
            "One change for each line, such as prefix=2026-, suffix_keep_extension=-old, \
             replace=old:new or all,lowercase.",
        ),
        name => (word(name), flag.help.as_str()),
    };
    ui.push_id(&flag.name, |ui| {
        if flag.is_switch() {
            // Some are on unless they are turned off.
            let usual = flag.default == "true";
            let mut on = value == "true" || (usual && value.is_empty());
            if switch(ui, &mut on, &label).changed() {
                value = if on == usual {
                    String::new()
                } else {
                    on.to_string()
                };
            }
            let t = Tokens::of(ui);
            let help = RichText::new(help).font(regular(12.5)).color(t.muted);
            ui.add(Label::new(help).wrap());
            ui.add_space(8.0);
            return;
        }
        labelled(ui, &label, help, "", None, |ui| {
            let choices = flag.choices();
            if !choices.is_empty() && !flag.is_list() {
                return choice(ui, "choice", &mut value, &choices, none);
            }
            if FOLDERS.contains(&flag.name.as_str()) {
                // One field for each, and an empty one for the next.
                let mut all: Vec<_> = value.lines().map(str::to_owned).collect();
                if all.is_empty() || flag.is_list() {
                    all.push(String::new());
                }
                let mut fields = all.iter_mut().enumerate();
                let (_, first) = fields.next().expect("there is always one");
                let r = place(ui, "0", first, Want::Folder, from);
                for (i, one) in fields {
                    ui.add_space(4.0);
                    place(ui, &i.to_string(), one, Want::Folder, from);
                }
                all.retain(|one| !one.is_empty());
                value = all.join("\n");
                return r;
            }
            if FILES.contains(&flag.name.as_str()) && ui.button("Browse…").clicked() {
                *browse = Some(flag.name.clone());
            }
            if flag.is_list() {
                let edit = TextEdit::multiline(&mut value).desired_rows(2);
                let edit = edit.hint_text("One for each line");
                let edit = edit.desired_width(f32::INFINITY);
                return ui.add(edit.margin(FIELD));
            }
            let hint = match flag.default.as_str() {
                "" => example(&flag.kind),
                d => d,
            };
            input(ui, &mut value, hint, is_secret(&flag.name))
        });
    });
    if value.is_empty() {
        flags.remove(&flag.name);
    } else {
        flags.insert(flag.name.clone(), value);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputAct {
    Stop,
    Copy,
    Save,
}

/// What a command printed, and how it ended.
pub fn output(ui: &mut Ui, run: &RunInfo) -> Option<OutputAct> {
    let t = Tokens::of(ui);
    let mut act = None;
    let out = run.output();
    ui.horizontal(|ui| {
        let tried = run.call.dry_run;
        match &run.state {
            RunState::Running => {
                loader::small(ui, loader::Kind::Dots);
                ui.label("Running…");
                if ui.button("Stop").clicked() {
                    act = Some(OutputAct::Stop);
                }
            }
            RunState::Done if tried => {
                ui.label(RichText::new("Nothing was changed").font(semibold(14.0)));
            }
            RunState::Done => {
                ui.label(RichText::new("Finished").font(semibold(14.0)));
            }
            RunState::Stopped => {
                ui.label(RichText::new("Stopped").font(semibold(14.0)));
            }
            RunState::Failed(_) => {
                let text = RichText::new("Not finished").font(semibold(14.0));
                ui.label(text.color(t.danger));
            }
        }
        if !out.is_empty() {
            let n = format::count(out.len() + out.dropped, "line");
            ui.label(RichText::new(n).color(t.muted));
            if ui.button("Copy").clicked() {
                act = Some(OutputAct::Copy);
            }
            if ui.button("Save…").clicked() {
                act = Some(OutputAct::Save);
            }
        }
    });
    if let RunState::Failed(why) = &run.state {
        error_text(ui, &sentence(why));
    }
    if out.dropped > 0 {
        let n = format::count(out.dropped, "earlier line");
        ui.label(RichText::new(format!("{n} not kept.")).color(t.muted));
    }
    if out.is_empty() {
        if run.state == RunState::Done {
            ui.label(RichText::new("It printed nothing.").color(t.muted));
        }
        return act;
    }
    ui.add_space(4.0);
    Frame::new()
        .fill(t.bg)
        .corner_radius(EDGE)
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ScrollArea::both()
                .id_salt(("output", run.id))
                .auto_shrink([false, false])
                .stick_to_bottom(true)
                .show_rows(ui, 17.0, out.len(), |ui, range| {
                    for line in range.filter_map(|i| out.get(i)) {
                        let color = if line.err { t.warn } else { t.text };
                        let text = RichText::new(&line.text).monospace().size(12.5);
                        let size = vec2(ui.available_width(), 17.0);
                        let left = egui::Layout::left_to_right(egui::Align::Center);
                        ui.allocate_ui_with_layout(size, left, |ui| {
                            ui.add(Label::new(text.color(color)).extend());
                        });
                    }
                });
        });
    act
}
