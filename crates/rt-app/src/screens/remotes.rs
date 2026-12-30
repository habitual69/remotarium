//! Remotes: the list, and adding or editing one.
use super::{
    shell::{icon_button, primary_button, top},
    tools::{Tool, page, tools},
};
use crate::widgets::loader;
use crate::{
    dialogs::{Dialog, fold},
    folders::Folders,
    state::{Screen, State, advice, sentence},
    theme::{CONTROL, EDGE, FIELD, Tokens, regular, semibold},
    widgets::{
        glass::{GAP, block, card, grid, halves, heading, padded, tile, within},
        option_form::{self, error_text, input, labelled},
    },
};
use eframe::egui::{
    self, Align, Button, Color32, Frame, Label, Layout, Margin, Panel, RichText, ScrollArea,
    Stroke, TextEdit, Ui, vec2,
};
use egui_phosphor::regular as icon;
use rt_core::{
    location::Location,
    rc::types::Provider,
    remotes::{RemoteError, RemoteWizard, Step},
};
use rt_forms::{Field, FieldKind, Form, Values, parts_of, question};
use std::sync::Arc;
use tokio::task::AbortHandle;

/// Shown first, because most people want one of these.
const POPULAR: [&str; 10] = [
    "drive", "onedrive", "dropbox", "s3", "b2", "sftp", "webdav", "smb", "box", "crypt",
];

pub struct Editor {
    id: u64,
    /// Saved values, when changing an existing remote.
    stored: Option<Values>,
    provider: Option<Provider>,
    form: Form,
    search: String,
    name: String,
    named: bool,
    values: Values,
    advanced: bool,
    /// Problems are shown only after the first try.
    checked: bool,
    error: Option<String>,
    stage: Stage,
    wizard: Option<RemoteWizard>,
}

enum Stage {
    Form,
    Working,
    Ask {
        field: Box<Field>,
        values: Values,
        error: String,
    },
    SignIn {
        url: Option<String>,
        task: AbortHandle,
    },
}

impl Editor {
    fn new(id: u64) -> Self {
        Self {
            id,
            stored: None,
            provider: None,
            form: Form { fields: vec![] },
            search: String::new(),
            name: String::new(),
            named: false,
            values: Values::new(),
            advanced: false,
            checked: false,
            error: None,
            stage: Stage::Form,
            wizard: None,
        }
    }

    fn choose(&mut self, p: &Provider, taken: &[String]) {
        self.form = Form::from_provider(p);
        self.values.clear();
        (self.checked, self.advanced, self.error) = (false, false, None);
        if !self.named {
            let names = (1..).map(|i| {
                if i == 1 {
                    p.name.clone()
                } else {
                    format!("{}{i}", p.name)
                }
            });
            self.name = names
                .into_iter()
                .find(|n| !taken.contains(n))
                .unwrap_or_default();
        }
        self.provider = Some(p.clone());
    }

    /// Whether this service signs in through the browser.
    fn signs_in(&self) -> bool {
        let options = self.provider.iter().flat_map(|p| &p.options);
        options.into_iter().any(|o| o.name == "token")
            && self.form.fields.iter().any(|f| f.option.name == "auth_url")
    }

    /// Problems, leaving out saved passwords, which stay as they are.
    fn problems(&self) -> Vec<(String, String)> {
        let mut all = self.form.validate(&self.values);
        all.retain(|(name, _)| !self.keeps(name));
        for f in &self.form.fields {
            let value = f.value(&self.values);
            let places = match f.kind {
                FieldKind::Place => vec![value.to_owned()],
                FieldKind::Places { named } => {
                    let parts = parts_of(value, named).into_iter();
                    parts.map(|p| p.place).collect()
                }
                _ => continue,
            };
            let own = |p: &String| {
                Location::parse(p)
                    .is_some_and(|l| !l.is_local() && l.root_name() == self.name.trim())
            };
            if places.iter().any(own) {
                let text = "A remote can't be built on itself. Choose another one.";
                all.push((f.option.name.clone(), text.into()));
            }
        }
        all
    }
    fn keeps(&self, name: &str) -> bool {
        let saved = self.stored.as_ref().is_some_and(|s| s.contains_key(name));
        let blank = self.values.get(name).is_none_or(String::is_empty);
        let password = |f: &Field| f.option.name == name && f.kind == FieldKind::Password;
        saved && blank && self.form.fields.iter().any(password)
    }

    /// What to send: everything for a new remote, only differences for an existing one.
    fn changes(&self) -> Values {
        let mut out = self.form.submit(&self.values);
        let Some(stored) = &self.stored else {
            return out;
        };
        out.retain(|k, v| stored.get(k) != Some(v));
        for f in &self.form.fields {
            let name = &f.option.name;
            let cleared = self.values.get(name).is_some_and(String::is_empty);
            if cleared && stored.get(name).is_some_and(|v| !v.is_empty()) && !self.keeps(name) {
                out.insert(name.clone(), String::new());
            }
        }
        out
    }
}

impl State {
    /// Returns to a setup that is already under way, instead of abandoning it.
    pub fn add_remote(&mut self) {
        if self.editor.is_some() {
            return;
        }
        self.editor = Some(Editor::new(self.next_id()));
        self.load_providers();
    }

    pub fn edit_remote(&mut self, name: String) {
        let Some(remotes) = self.core().map(|c| c.remotes.clone()) else {
            return;
        };
        self.tasks.run(async move {
            let r = tokio::try_join!(remotes.values(&name), remotes.providers());
            move |s: &mut Self| match r {
                Ok((mut values, providers)) => {
                    let kind = values.get("type").cloned().unwrap_or_default();
                    let Some(p) = providers.iter().find(|p| p.name == kind) else {
                        let text = format!("this rclone does not know the type {kind}");
                        s.show(Dialog::message("This remote can't be edited", &text));
                        return;
                    };
                    if s.editor.is_some() {
                        return;
                    }
                    let mut e = Editor::new(s.next_id());
                    e.choose(p, &[]);
                    e.name = name;
                    e.stored = Some(values.clone());
                    // Saved passwords are scrambled, so showing them would only confuse.
                    let secret = |f: &&Field| f.kind == FieldKind::Password;
                    for f in e.form.fields.iter().filter(secret) {
                        values.remove(&f.option.name);
                    }
                    e.values = values;
                    s.editor = Some(e);
                }
                Err(e) => {
                    s.show(Dialog::message(
                        "This remote can't be edited",
                        &e.to_string(),
                    ));
                }
            }
        });
    }

    pub(crate) fn load_providers(&mut self) {
        let (None, Some(remotes)) = (&self.providers, self.core().map(|c| c.remotes.clone()))
        else {
            return;
        };
        self.tasks.run(async move {
            let r = remotes.providers().await;
            move |s: &mut Self| match r {
                Ok(mut all) => {
                    let rank =
                        |p: &Provider| POPULAR.iter().position(|n| *n == p.name).unwrap_or(99);
                    all.sort_by_cached_key(|p| (rank(p), p.description.to_lowercase()));
                    s.providers = Some(Arc::new(all));
                }
                Err(e) => {
                    if let Some(ed) = &mut s.editor {
                        ed.error = Some(e.to_string());
                    }
                }
            }
        });
    }

    fn save_remote(&mut self) {
        let Some(remotes) = self.core().map(|c| c.remotes.clone()) else {
            return;
        };
        let Some(e) = &mut self.editor else { return };
        let Some(provider) = e.provider.clone() else {
            return;
        };
        (e.checked, e.error) = (true, None);
        let problems = e.problems();
        if !problems.is_empty() {
            // Make sure the problem can be seen.
            let hidden =
                |f: &Field| f.option.advanced && problems.iter().any(|p| p.0 == f.option.name);
            e.advanced |= e.form.fields.iter().any(hidden);
            return;
        }
        e.stage = Stage::Working;
        let (id, name, values, new) = (
            e.id,
            e.name.trim().to_owned(),
            e.changes(),
            e.stored.is_none(),
        );
        self.tasks.clone().run_change(self, async move {
            let r = if new {
                remotes.create(&name, &provider, &values).await
            } else {
                remotes.edit(&name, &provider, &values).await
            };
            move |s: &mut Self| {
                let r = r.map(|(wizard, step)| {
                    match s.editor.as_mut().filter(|e| e.id == id) {
                        Some(e) => e.wizard = Some(wizard),
                        // Cancelled while rclone was still answering.
                        None => s.discard(wizard),
                    }
                    step
                });
                s.next_step(id, r);
            }
        });
    }

    fn next_step(&mut self, id: u64, r: Result<Step, RemoteError>) {
        let Some(e) = self.editor.as_mut().filter(|e| e.id == id) else {
            return;
        };
        match r {
            Err(err) => {
                e.error = Some(err.to_string());
                if e.wizard.is_none() || !matches!(e.stage, Stage::Ask { .. }) {
                    e.stage = Stage::Form;
                    // Starting over must not find the half-made remote in the way.
                    if let Some(w) = e.wizard.take() {
                        self.discard(w);
                    }
                }
            }
            Ok(Step::Ask { question: q, error }) => {
                e.stage = Stage::Ask {
                    field: Box::new(question(q)),
                    values: Values::new(),
                    error,
                };
            }
            Ok(Step::SignIn) => self.sign_in(),
            Ok(Step::Done) => {
                let (name, new) = (e.name.trim().to_owned(), e.stored.is_none());
                self.editor = None;
                self.load_places();
                if let Some(streams) = self.core().map(|c| c.streams.clone()) {
                    self.tasks.run(async move {
                        streams.renew().await;
                        |_: &mut Self| {}
                    });
                }
                let at = Location::remote(&name);
                if new {
                    self.notify(format!("Added {name}."));
                    self.screen = Screen::Files;
                    self.open(self.active, Some(at));
                } else {
                    self.notify(format!("Saved {name}."));
                    let tabs = self.panes.iter().flat_map(|p| &p.tabs);
                    let open: Vec<_> = tabs
                        .filter_map(|t| t.at.clone())
                        .filter(|l| l.fs == at.fs)
                        .collect();
                    for l in open {
                        self.refresh_place(&l);
                    }
                }
            }
        }
    }

    fn sign_in(&mut self) {
        // rclone needs the port on this computer now.
        self.links.sign_in = None;
        let tasks = self.tasks.clone();
        let Some(e) = &mut self.editor else { return };
        let (id, Some(mut wizard)) = (e.id, e.wizard.clone()) else {
            return;
        };
        let task = self.tasks.run(async move {
            let r = wizard
                .sign_in(|url| {
                    tasks.open_url(url.clone());
                    tasks.send(move |s| {
                        let e = s.editor.as_mut().filter(|e| e.id == id);
                        if let Some(Stage::SignIn { url: u, .. }) = e.map(|e| &mut e.stage) {
                            *u = Some(url);
                        }
                    });
                })
                .await;
            move |s: &mut Self| {
                if let Some(e) = s.editor.as_mut().filter(|e| e.id == id) {
                    e.wizard = Some(wizard);
                }
                s.next_step(id, r);
            }
        });
        e.stage = Stage::SignIn { url: None, task };
    }

    fn answer(&mut self, text: String) {
        let Some(e) = &mut self.editor else { return };
        let (id, Some(mut wizard)) = (e.id, e.wizard.clone()) else {
            return;
        };
        e.error = None;
        e.stage = Stage::Working;
        self.tasks.run(async move {
            let r = wizard.answer(&text).await;
            move |s: &mut Self| {
                if let Some(e) = s.editor.as_mut().filter(|e| e.id == id) {
                    e.wizard = Some(wizard);
                }
                s.next_step(id, r);
            }
        });
    }

    fn cancel_editor(&mut self) {
        let Some(e) = self.editor.take() else { return };
        if let Stage::SignIn { task, .. } = &e.stage {
            task.abort();
        }
        if let Some(w) = e.wizard {
            self.discard(w);
        }
    }

    /// Removes a half-made remote. Does nothing to one that existed before.
    fn discard(&self, w: RemoteWizard) {
        self.tasks.run(async move {
            let r = w.cancel().await;
            move |s: &mut Self| {
                if let Err(e) = r {
                    s.complain(format!(
                        "The unfinished remote was not removed. {}",
                        sentence(&e.to_string())
                    ));
                }
                s.load_places();
            }
        });
    }
}

impl Editor {
    /// For quitting in the middle of setup.
    pub fn into_wizard(self) -> Option<RemoteWizard> {
        self.wizard
    }
}

pub fn show(ui: &mut Ui, s: &mut State) {
    if s.editor.is_some() {
        editor(ui, s);
    } else {
        list(ui, s);
    }
}

fn list(ui: &mut Ui, s: &mut State) {
    let t = Tokens::of(ui);
    Frame::new()
        .inner_margin(Margin::symmetric(22, 18))
        .show(ui, |ui| {
            top(ui, "Your cloud storage", |ui| {
                if primary_button(ui, "Add a remote").clicked() {
                    s.add_remote();
                }
                if !s.places.remotes.is_empty() && ui.button("Send to another device…").clicked()
                {
                    s.ask_handover();
                }
            });
            if let Some(e) = &s.places.error {
                error_text(ui, &sentence(e));
            } else if s.places.remotes.is_empty() {
                ui.label(
                    RichText::new("Add your cloud storage to browse it, copy files and more.")
                        .color(t.muted),
                );
                if s.is_headless() {
                    let text = "Or bring those of your own computer: choose “Send to another \
                                device…” on this page of its own window.";
                    ui.label(RichText::new(text).color(t.muted));
                }
            }
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for r in s.places.remotes.clone() {
                        ui.push_id(&r.name, |ui| {
                            tile(t).show(ui, |ui| {
                                let row = vec2(ui.available_width(), CONTROL);
                                ui.allocate_ui_with_layout(
                                    row,
                                    Layout::right_to_left(Align::Center),
                                    |ui| {
                                        if icon_button(ui, icon::TRASH, "Remove").clicked() {
                                            s.show(Dialog::RemoveRemote {
                                                name: r.name.clone(),
                                            });
                                        }
                                        if icon_button(ui, icon::PENCIL_SIMPLE, "Edit").clicked() {
                                            s.edit_remote(r.name.clone());
                                        }
                                        if ui.button("Open").clicked() {
                                            s.screen = Screen::Files;
                                            s.open(s.active, Some(Location::remote(&r.name)));
                                        }
                                        ui.with_layout(
                                            Layout::left_to_right(Align::Center),
                                            |ui| {
                                                ui.label(
                                                    RichText::new(icon::CLOUD)
                                                        .size(18.0)
                                                        .color(t.accent),
                                                );
                                                ui.label(
                                                    RichText::new(&r.name).font(semibold(14.0)),
                                                );
                                                ui.add(
                                                    Label::new(
                                                        RichText::new(&r.kind).color(t.muted),
                                                    )
                                                    .truncate(),
                                                );
                                            },
                                        );
                                    },
                                );
                            });
                        });
                    }
                });
        });
}

/// Decided while drawing, done afterwards.
enum Act {
    Cancel,
    Save,
    Answer(String),
    OpenPage(String),
}

fn editor(ui: &mut Ui, s: &mut State) {
    let providers = s.providers.clone();
    let taken: Vec<_> = s.places.remotes.iter().map(|r| r.name.clone()).collect();
    let from = &s.folders;
    let Some(e) = &mut s.editor else { return };
    let mut todo = None;
    let main = if e.stored.is_none() {
        let open = matches!(e.stage, Stage::Form);
        let (menu, main) = halves(ui, 320.0);
        within(ui, menu, |ui| {
            card(ui, false, |ui| {
                let inside = Frame::new().inner_margin(Margin::symmetric(14, 16));
                inside.show(ui, |ui| {
                    ui.add_enabled_ui(open, |ui| {
                        provider_list(ui, e, providers.as_ref().map(|p| &p[..]), &taken);
                    });
                });
            });
        });
        main
    } else {
        ui.available_rect_before_wrap()
    };
    within(ui, main, |ui| {
        let above = Frame::new().inner_margin(Margin {
            top: GAP as i8,
            ..Margin::ZERO
        });
        Panel::bottom("wizard_actions")
            .resizable(false)
            .show_separator_line(false)
            .frame(above)
            .show(ui, |ui| {
                padded(ui, 14, |ui| {
                    let size = vec2(ui.available_width(), CONTROL);
                    let from_right = Layout::right_to_left(Align::Center);
                    ui.allocate_ui_with_layout(size, from_right, |ui| actions(ui, e, &mut todo));
                });
            });
        page(ui, "wizard", |ui| match (&e.provider, providers.as_ref()) {
            (None, Some(all)) => popular(ui, e, all, &taken),
            _ => stage(ui, e, from, &mut todo),
        });
    });
    match todo {
        None => {}
        Some(Act::Cancel) => s.cancel_editor(),
        Some(Act::Save) => s.save_remote(),
        Some(Act::Answer(a)) => s.answer(a),
        Some(Act::OpenPage(url)) => s.tasks.open_url(url),
    }
}

fn actions(ui: &mut Ui, e: &mut Editor, todo: &mut Option<Act>) {
    match &e.stage {
        Stage::Form => {
            let text = match (&e.stored, e.signs_in()) {
                (Some(_), _) => "Save",
                (None, true) => "Continue to sign in",
                (None, false) => "Add remote",
            };
            let ready = e.provider.is_some();
            if ui
                .add_enabled_ui(ready, |ui| primary_button(ui, text))
                .inner
                .clicked()
            {
                *todo = Some(Act::Save);
            }
        }
        Stage::Ask { field, values, .. } => {
            let ready = field.problem(values).is_none();
            if ui
                .add_enabled_ui(ready, |ui| primary_button(ui, "Continue"))
                .inner
                .clicked()
            {
                *todo = Some(Act::Answer(field.value(values).to_owned()));
            }
        }
        Stage::SignIn { url: Some(url), .. } if ui.button("Open the page again").clicked() => {
            *todo = Some(Act::OpenPage(url.clone()));
        }
        _ => {}
    }
    let busy = matches!(e.stage, Stage::Working);
    if ui.add_enabled(!busy, Button::new("Cancel")).clicked() {
        *todo = Some(Act::Cancel);
    }
}

fn provider_list(ui: &mut Ui, e: &mut Editor, all: Option<&[Provider]>, taken: &[String]) {
    let t = Tokens::of(ui);
    let hint = all.map_or("Search".into(), |a| {
        format!("Search {} storage types", a.len())
    });
    let r = ui.add(
        TextEdit::singleline(&mut e.search)
            .hint_text(hint)
            .desired_width(f32::INFINITY)
            .margin(FIELD),
    );
    r.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Search storage types")
    });
    ui.add_space(8.0);
    let Some(all) = all else {
        loader::wide(ui, loader::Kind::Dots, "Asking rclone…");
        return;
    };
    let needle = e.search.trim().to_lowercase();
    let found: Vec<_> = all
        .iter()
        .filter(|p| p.name.contains(&needle) || p.description.to_lowercase().contains(&needle))
        .collect();
    if found.is_empty() {
        ui.label(RichText::new("No storage type matches").color(t.muted));
    }
    let mut chosen = None;
    ScrollArea::vertical()
        .id_salt("storage")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for p in found {
                let on = e.provider.as_ref().is_some_and(|c| c.name == p.name);
                let font = if on { semibold(14.0) } else { regular(14.0) };
                let text = Button::new(RichText::new(&p.description).font(font).color(t.text))
                    .fill(match on {
                        true => t.selection,
                        false => Color32::TRANSPARENT,
                    })
                    .stroke(Stroke::NONE)
                    .corner_radius(EDGE)
                    .right_text("")
                    .truncate()
                    .min_size(vec2(ui.available_width(), 42.0));
                let r = ui.add(text).on_hover_text(&p.name);
                r.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::ListBoxOption, true, on, &p.description)
                });
                if r.clicked() {
                    chosen = Some(p);
                }
            }
        });
    if let Some(p) = chosen {
        e.choose(p, taken);
    }
}

/// The storage most people have, as large buttons.
fn popular(ui: &mut Ui, e: &mut Editor, all: &[Provider], taken: &[String]) {
    let glyph = icon::CLOUD;
    block(ui, |ui| {
        let about = "The list has every other kind of storage that rclone knows.";
        let title = "Choose where your files are stored";
        heading(ui, icon::PLUS, title, about, |_| {});
        if let Some(err) = &e.error {
            error_text(ui, &sentence(err));
        }
    });
    let known = POPULAR.iter();
    let known = known.filter_map(|n| all.iter().find(|p| p.name == *n));
    let known: Vec<_> = known.collect();
    if let Some(i) = tools(ui, known.len(), |i| {
        let p = known[i];
        Tool {
            glyph,
            name: &p.description,
            say: format!("Set up {}", p.description),
            about: format!("Called “{}” in rclone.", p.name),
        }
    }) {
        e.choose(known[i], taken);
    }
}

fn stage(ui: &mut Ui, e: &mut Editor, from: &Folders, todo: &mut Option<Act>) {
    let Some(p) = &e.provider else { return };
    let title = match &e.stored {
        Some(_) => format!("Edit {}", e.name),
        None => p.description.clone(),
    };
    let about = format!("Called “{}” in rclone.", p.name);
    block(ui, |ui| {
        heading(ui, icon::CLOUD, &title, &about, |_| {});
    });
    block(ui, |ui| step(ui, e, from, todo));
}

fn step(ui: &mut Ui, e: &mut Editor, from: &Folders, todo: &mut Option<Act>) {
    let t = Tokens::of(ui);
    if let Some(err) = &e.error {
        let text = advice(err).map_or_else(|| sentence(err), str::to_owned);
        error_text(ui, &text);
        if advice(err).is_some() {
            fold(ui, err);
        }
        ui.add_space(8.0);
    }
    match &mut e.stage {
        Stage::Working => {
            loader::line(ui, loader::Kind::Dots, "Setting up…");
        }
        Stage::SignIn { .. } => {
            let text = "Finish signing in on the page that opened in your browser.";
            loader::line(ui, loader::Kind::Ring, text);
            ui.label(RichText::new("Remotarium never sees your password.").color(t.muted));
        }
        Stage::Ask {
            field,
            values,
            error,
        } => {
            // rclone's wording assumes a terminal, so use our own where it would confuse.
            if field.option.name == "config_refresh_token" {
                ui.label("This remote is already signed in.");
                ui.horizontal(|ui| {
                    if ui.button("Keep the current sign-in").clicked() {
                        *todo = Some(Act::Answer("false".into()));
                    }
                    if ui.button("Sign in again").clicked() {
                        *todo = Some(Act::Answer("true".into()));
                    }
                });
                return;
            }
            let problem = (!error.is_empty()).then(|| sentence(error));
            let mut shown = (**field).clone();
            // This question is the whole page, so do not hide part of it.
            shown.summary = format!("{}\n{}", shown.summary, std::mem::take(&mut shown.details));
            ui.push_id(&field.option.name, |ui| {
                option_form::field(ui, &shown, values, problem.as_deref(), false, from);
            });
        }
        Stage::Form => form(ui, e, from),
    }
}

fn form(ui: &mut Ui, e: &mut Editor, from: &Folders) {
    if e.stored.is_none() {
        let help = "Shown in Remotarium and used by rclone.";
        let before = e.name.clone();
        let blank = (e.checked && e.name.trim().is_empty()).then_some("Enter a name");
        labelled(ui, "Name", help, "", blank, |ui| {
            input(ui, &mut e.name, "", false)
        });
        e.named |= e.name != before;
    }
    let problems = if e.checked { e.problems() } else { vec![] };
    let draw = |ui: &mut Ui, e: &mut Editor, advanced: bool| {
        let fields: Vec<_> = e
            .form
            .visible_fields(&e.values, advanced)
            .cloned()
            .collect();
        grid(ui, fields.len(), 300.0, |ui, i| {
            let name = &fields[i].option.name;
            let problem = problems.iter().find(|p| p.0 == *name).map(|p| p.1.as_str());
            let stored = e.keeps(name);
            option_form::field(ui, &fields[i], &mut e.values, problem, stored, from);
        });
    };
    draw(ui, e, false);
    ui.add_space(4.0);
    let (glyph, text) = if e.advanced {
        (icon::CARET_DOWN, "Hide advanced options")
    } else {
        (icon::CARET_RIGHT, "Show advanced options")
    };
    if ui.button(format!("{glyph}  {text}")).clicked() {
        e.advanced = !e.advanced;
    }
    ui.add_space(12.0);
    if e.advanced {
        draw(ui, e, true);
    }
}
