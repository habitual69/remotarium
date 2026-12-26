//! A form for any rclone command, made from its help, and what the command prints.
use super::option_form::{error_text, help_text, input, labelled};
use crate::widgets::glass::check;
use crate::{
    format,
    screens::shell::{danger_button, primary_button},
    state::sentence,
    theme::{RADIUS, Tokens, regular, semibold},
};
use eframe::egui::{
    self, CollapsingHeader, ComboBox, Frame, Label, Margin, Response, RichText, ScrollArea,
    TextEdit, Ui, vec2,
};
use rt_core::commands::{
    Call, Flag, HASHES, Help, Input, Param, RunId, RunInfo, RunState, input as reads, is_offered,
    is_secret, needs,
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

    /// Fills in the first place that is still empty.
    pub fn fill_place(&mut self, place: &str) {
        let mut empty = self.params.iter_mut();
        if let Some((_, v)) = empty.find(|(p, v)| p.place && v.is_empty()) {
            *v = place.into();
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

/// A place in a text field, with the folders that are open in Files one click away.
pub fn place(
    ui: &mut Ui,
    id: &str,
    value: &mut String,
    hint: &str,
    open: &[(String, String)],
) -> Response {
    ui.push_id(id, |ui| {
        ui.horizontal(|ui| {
            let room = if open.is_empty() { 0.0 } else { 104.0 };
            let size = vec2((ui.available_width() - room).max(80.0), 32.0);
            let r = ui.allocate_ui(size, |ui| input(ui, value, hint, false));
            if !open.is_empty() {
                ui.menu_button("From Files", |ui| {
                    for (name, place) in open {
                        if ui.button(format!("{name}: {place}")).clicked() {
                            value.clone_from(place);
                        }
                    }
                });
            }
            r.inner
        })
        .inner
    })
    .inner
}

/// `running` is set while its last run goes on.
pub fn show(ui: &mut Ui, f: &mut Form, open: &[(String, String)], running: bool) -> Option<Act> {
    let t = Tokens::of(ui);
    ui.label(RichText::new(format!("rclone {}", f.path)).font(semibold(18.0)));
    ui.label(RichText::new(&f.about).color(t.muted));
    ui.add_space(10.0);
    let help = match &f.help {
        None => {
            crate::dialogs::waiting(ui, "Asking rclone about this command…");
            return None;
        }
        Some(Err(e)) => {
            crate::dialogs::problem(ui, "rclone did not explain this command.", e);
            return None;
        }
        Some(Ok(h)) => h,
    };
    for (i, (p, value)) in f.params.iter_mut().enumerate() {
        let (label, hint) = named(&f.path, p);
        let label = if p.optional {
            format!("{label} (optional)")
        } else {
            label
        };
        labelled(ui, &label, "", "", None, |ui| {
            let id = format!("param {i}");
            if p.name == "hash" {
                choice(ui, &id, value, &HASHES, "Choose…")
            } else if p.place {
                place(ui, &id, value, "gdrive:Photos", open)
            } else {
                ui.push_id(id, |ui| input(ui, value, hint, false)).inner
            }
        });
    }
    match reads(&f.path) {
        Input::None => {}
        Input::Text => labelled(ui, "Contents of the file", "", "", None, |ui| {
            let edit = TextEdit::multiline(&mut f.text).desired_rows(5);
            let edit = edit.desired_width(f32::INFINITY);
            ui.add(edit.margin(Margin::symmetric(10, 7)))
        }),
        Input::Secret => labelled(ui, "Password", "", "", None, |ui| {
            input(ui, &mut f.text, "", true)
        }),
    }
    let mut groups: Vec<_> = help.groups.iter().collect();
    // What only this command has comes first.
    groups.sort_by_key(|g| !g.name.is_empty());
    let first = needs(&f.path);
    if let Some(flag) = first.and_then(|n| help.flag(n)) {
        control(ui, flag, &mut f.flags, "Choose…");
    }
    for g in groups {
        let mut flags = g.flags.iter().filter(|f| is_offered(&f.name));
        let mut flags: Vec<_> = flags
            .by_ref()
            .filter(|f| Some(f.name.as_str()) != first)
            .collect();
        flags.sort_by_key(|f| !f.is_switch());
        if flags.is_empty() {
            continue;
        }
        let title = match g.name.as_str() {
            "" => "Options of this command".to_owned(),
            name => format!("{name} options"),
        };
        let set = flags.iter().filter(|x| f.flags.contains_key(&x.name));
        let title = match set.count() {
            0 => title,
            n => format!("{title} ({n} set)"),
        };
        CollapsingHeader::new(title)
            .id_salt(("group", &g.name))
            .default_open(g.name.is_empty() && flags.len() < 16)
            .show(ui, |ui| {
                for flag in flags {
                    control(ui, flag, &mut f.flags, "Default");
                }
            });
    }
    ui.add_space(6.0);
    let help_line = "Anything else that rclone understands, such as --max-depth 2.";
    labelled(ui, "Further options", help_line, "", None, |ui| {
        input(ui, &mut f.more, "", false)
    });
    CollapsingHeader::new("What rclone says about this command")
        .id_salt("about")
        .show(ui, |ui| help_text(ui, &help.about));
    ui.add_space(8.0);
    if let Some(e) = &f.error {
        error_text(ui, &sentence(e));
    }
    let (call, can_try) = (f.call(), f.can_try());
    let mut act = None;
    ui.horizontal(|ui| {
        ui.add_enabled_ui(!running, |ui| {
            let run = match call.only_reads() {
                true => primary_button(ui, "Run"),
                false => danger_button(ui, "Run…"),
            };
            if run.clicked() {
                act = Some(Act::Run);
            }
            if can_try && ui.button("Try without changes").clicked() {
                act = Some(Act::Try);
            }
        });
    });
    act
}

/// What to call a parameter, and an example.
fn named(path: &str, p: &Param) -> (String, &'static str) {
    let name = match (path, p.name.as_str()) {
        ("rcat", _) => "File to write",
        ("backend", "command") => return ("Special command, or help for a list".into(), "help"),
        (_, "address") => return ("Web address".into(), "https://"),
        (_, "hash") => "Kind of checksum",
        (_, "tier") => return ("Storage class".into(), "DEEP_ARCHIVE"),
        (_, "encryptedfilename") => "Encrypted names",
        (_, "remote:path" | "remote" | "path") => "Folder or file",
        (_, "source:path" | "source" | "source:sourcepath") => "From",
        (_, "dest:path" | "destination" | "dest:destpath") => "To",
        (_, "remote:") => "Remote",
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

fn choice(ui: &mut Ui, id: &str, value: &mut String, all: &[&str], none: &str) -> Response {
    let text = if value.is_empty() {
        none
    } else {
        value.as_str()
    };
    let mut new = None;
    let r = ComboBox::from_id_salt(id)
        .selected_text(text)
        .width(220.0)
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

fn control(ui: &mut Ui, flag: &Flag, flags: &mut BTreeMap<String, String>, none: &str) {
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
            let t = Tokens::of(ui);
            if check(ui, &mut on, &label).changed() {
                value = if on == usual {
                    String::new()
                } else {
                    on.to_string()
                };
            }
            ui.add(Label::new(RichText::new(help).font(regular(12.5)).color(t.muted)).wrap());
            ui.add_space(6.0);
            return;
        }
        labelled(ui, &label, help, "", None, |ui| {
            let choices = flag.choices();
            if !choices.is_empty() && !flag.is_list() {
                return choice(ui, "choice", &mut value, &choices, none);
            }
            if flag.is_list() {
                let edit = TextEdit::multiline(&mut value).desired_rows(2);
                let edit = edit.hint_text("One for each line");
                let edit = edit.desired_width(f32::INFINITY);
                return ui.add(edit.margin(Margin::symmetric(10, 7)));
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
                ui.spinner();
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
        .fill(t.raised.gamma_multiply(0.6))
        .corner_radius(RADIUS)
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
