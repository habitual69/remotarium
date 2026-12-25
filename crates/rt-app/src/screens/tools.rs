//! Tools in plain words, and every other command of rclone.
use super::{
    compare,
    shell::{icon_button, line},
    usage,
};
use crate::{
    dialogs::{Dialog, Question, problem, waiting},
    state::{Screen, State, sentence},
    theme::{RADIUS, Tokens, regular, semibold},
    widgets::{
        command_form::{self, Act, Form, OutputAct},
        option_form::input,
    },
};
use eframe::egui::{
    self, Color32, CornerRadius, Frame, Margin, Panel, RichText, ScrollArea, Sense, Ui, pos2, vec2,
};
use egui_phosphor::regular as icon;
use rt_core::commands::{self, Call, Command, Home, home};
use std::collections::HashMap;

/// What to do, the command that does it, and a picture.
pub const TOOLS: [(&str, &str, &str); 14] = [
    ("Compare two folders", "check", icon::SCALES),
    ("What takes up space", "ncdu", icon::CHART_PIE_SLICE),
    ("Find duplicates", "dedupe", icon::COPY),
    ("Empty the trash", "cleanup", icon::TRASH),
    ("Remove empty folders", "rmdirs", icon::FOLDER_MINUS),
    ("Rename many files", "convmv", icon::TEXT_AA),
    ("Download from the web", "copyurl", icon::DOWNLOAD_SIMPLE),
    ("Write a text file", "rcat", icon::FILE_TEXT),
    ("List checksums", "hashsum", icon::FINGERPRINT),
    ("Make an archive", "archive create", icon::FILE_ZIP),
    ("Unpack an archive", "archive extract", icon::BOX_ARROW_UP),
    ("Decrypt file names", "cryptdecode", icon::LOCK_KEY_OPEN),
    ("Change storage class", "settier", icon::SNOWFLAKE),
    ("Delete files by rule", "delete", icon::FUNNEL_X),
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    Nothing,
    Compare,
    Usage,
    Command(String),
    LeftOut(String, &'static str),
}

#[derive(Default)]
pub struct Tools {
    pub view: View,
    /// Every command of the rclone in use.
    pub all: Option<Result<Vec<Command>, String>>,
    pub search: String,
    /// Kept, so that nothing typed or printed is lost by looking at something else.
    pub forms: HashMap<String, Form>,
    pub compare: compare::Form,
    pub usage: usage::Form,
}

impl Tools {
    /// For another rclone, which has other commands and has run none of them.
    pub fn renew(&mut self) {
        self.all = None;
        self.forms.clear();
        self.compare.live = None;
        self.usage.live = None;
        if matches!(self.view, View::Command(_)) {
            self.view = View::Nothing;
        }
    }
}

impl State {
    pub fn load_commands(&mut self) {
        let Some(rclone) = self.core().map(|c| c.rclone.clone()) else {
            return;
        };
        self.tasks.run(async move {
            let r = commands::all(&rclone).await;
            move |s: &mut Self| {
                // Another rclone may have taken over.
                if s.core().is_some_and(|c| c.rclone.binary == rclone.binary) {
                    s.tools.all = Some(r);
                }
            }
        });
    }

    /// Opens whatever does the work of an rclone command.
    pub fn open_command(&mut self, path: &str) {
        let screen = match home(path) {
            Some(Home::Files) => Screen::Files,
            Some(Home::Remotes) => Screen::Remotes,
            Some(Home::Mounts) => Screen::Mounts,
            Some(Home::Shares) => Screen::Shares,
            Some(Home::Tasks) => Screen::Tasks,
            Some(Home::Settings) => Screen::Settings,
            Some(Home::Compare) => {
                self.tools.compare.choose(path);
                self.tools.view = View::Compare;
                Screen::Tools
            }
            Some(Home::Usage) => {
                self.tools.view = View::Usage;
                Screen::Tools
            }
            Some(Home::LeftOut(why)) => {
                self.tools.view = View::LeftOut(path.into(), why);
                Screen::Tools
            }
            Some(Home::Form) | None => {
                self.open_form(path);
                Screen::Tools
            }
        };
        self.screen = screen;
    }

    fn open_form(&mut self, path: &str) {
        self.tools.view = View::Command(path.into());
        if self.tools.forms.contains_key(path) {
            return;
        }
        let Some(rclone) = self.core().map(|c| c.rclone.clone()) else {
            return;
        };
        let all = self.tools.all.as_ref().and_then(|r| r.as_ref().ok());
        let about = all.and_then(|a| a.iter().find(|c| c.path == path));
        let about = about.map_or("", |c| &c.about);
        self.tools.forms.insert(path.into(), Form::new(path, about));
        let path = path.to_owned();
        self.tasks.run(async move {
            let help = commands::help(&rclone, &path).await;
            move |s: &mut Self| {
                let at = s.pane(s.active).tab().at.clone();
                if let Some(f) = s.tools.forms.get_mut(&path) {
                    f.loaded(help);
                    // Something that changes files should start with a decision.
                    if commands::only_reads(&path)
                        && let Some(at) = at
                    {
                        f.fill_place(&at.full());
                    }
                }
            }
        });
    }

    /// The folders open in Files, for fields that take a place.
    pub fn open_places(&self) -> Vec<(String, String)> {
        let name = |l: &rt_core::location::Location| l.full();
        let sides = ["Left pane", "Right pane"].into_iter().zip(&self.panes);
        sides
            .filter_map(|(side, p)| Some((side.to_owned(), name(p.tab().at.as_ref()?))))
            .collect()
    }

    /// Runs what the open form says, or asks first.
    pub fn run_form(&mut self, act: Act) {
        let View::Command(path) = &self.tools.view else {
            return;
        };
        let Some(f) = self.tools.forms.get_mut(path) else {
            return;
        };
        let mut call = f.call();
        call.dry_run = act == Act::Try;
        if let Err(e) = call.check() {
            f.error = Some(e.to_string());
            return;
        }
        f.error = None;
        if call.only_reads() {
            return self.start_command(call, None);
        }
        let can_try = f.can_try();
        self.show(Dialog::Command(Box::new(Question::new(call, can_try))));
    }

    /// `agreed` after the person saw the whole command and confirmed it.
    pub fn start_command(&mut self, call: Call, agreed: Option<&str>) {
        let Some(commands) = self.core().map(|c| c.commands.clone()) else {
            return;
        };
        let path = call.path.clone();
        let started = {
            let _inside = self.tasks.enter();
            commands.start(call, agreed)
        };
        let Some(f) = self.tools.forms.get_mut(&path) else {
            return;
        };
        match started {
            Ok(id) => {
                if let Some(old) = f.run.replace(id) {
                    commands.remove(old);
                }
            }
            Err(e) => f.error = Some(e.to_string()),
        }
    }

    fn save_output(&self, text: String, name: String) {
        self.tasks.run(async move {
            let dialog = rfd::AsyncFileDialog::new()
                .set_title("Save what the command printed")
                .set_file_name(name);
            let file = dialog.save_file().await;
            let r = match file {
                Some(f) => f.write(text.as_bytes()).await.map_err(|e| e.to_string()),
                None => Ok(()),
            };
            move |s: &mut Self| {
                if let Err(e) = r {
                    s.show(Dialog::message("The output was not saved", &e));
                }
            }
        });
    }
}

pub fn show(ui: &mut Ui, s: &mut State) {
    if s.tools.all.is_none() {
        // Marks it as asked for. The answer replaces it.
        s.tools.all = Some(Ok(vec![]));
        s.load_commands();
    }
    list(ui, s);
    match s.tools.view.clone() {
        View::Nothing => {
            let t = Tokens::of(ui);
            ui.add_space(60.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("Choose a tool").font(semibold(16.0)));
                let text = "The list also has every other command of rclone, with a form for each.";
                ui.label(RichText::new(text).color(t.muted));
            });
        }
        View::Compare => compare::show(ui, s),
        View::Usage => usage::show(ui, s),
        View::LeftOut(path, why) => {
            page(ui, |ui| {
                ui.label(RichText::new(format!("rclone {path}")).font(semibold(18.0)));
                ui.add_space(6.0);
                ui.label(format!("Remotarium does not offer this command. {why}"));
            });
        }
        View::Command(path) => {
            let open = s.open_places();
            let id = s.tools.forms.get(&path).and_then(|f| f.run);
            let run = id.and_then(|id| s.core()?.commands.get(id));
            if let Some(run) = &run {
                let mut act = None;
                Panel::bottom("output")
                    .resizable(true)
                    .default_size(ui.available_height() * 0.45)
                    .size_range(90.0..=ui.available_height() - 120.0)
                    .frame(
                        Frame::new()
                            .fill(Tokens::of(ui).panel)
                            .inner_margin(Margin::symmetric(24, 12)),
                    )
                    .show(ui, |ui| act = command_form::output(ui, run));
                match act {
                    Some(OutputAct::Stop) => {
                        if let Some(c) = s.core() {
                            c.commands.stop(run.id);
                        }
                    }
                    Some(OutputAct::Copy) => {
                        s.tasks.copy_text(run.output().text());
                        s.notify("Copied what the command printed.");
                    }
                    Some(OutputAct::Save) => {
                        let name = format!("{}.txt", path.replace(' ', "-"));
                        s.save_output(run.output().text(), name);
                    }
                    None => {}
                }
            }
            let on = run.is_some_and(|r| r.state == commands::RunState::Running);
            let act = page(ui, |ui| {
                let f = s.tools.forms.get_mut(&path)?;
                command_form::show(ui, f, &open, on)
            });
            if let Some(act) = act {
                s.run_form(act);
            }
        }
    }
}

/// The right side, which scrolls.
pub fn page<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::CentralPanel::no_frame()
        .show(ui, |ui| {
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    Frame::new()
                        .inner_margin(Margin::symmetric(24, 18))
                        .show(ui, |ui| {
                            ui.set_max_width(640.0);
                            add(ui)
                        })
                        .inner
                })
                .inner
        })
        .inner
}

fn list(ui: &mut Ui, s: &mut State) {
    let t = Tokens::of(ui);
    let on: Vec<String> = s.core().map_or(vec![], |c| {
        let all = c.commands.list().into_iter();
        all.filter(|r| r.state == commands::RunState::Running)
            .map(|r| r.call.path)
            .collect()
    });
    let mut chosen = None;
    let mut again = false;
    Panel::left("tools")
        .exact_size(248.0)
        .resizable(false)
        .frame(Frame::new().inner_margin(Margin {
            left: 16,
            right: 8,
            top: 18,
            bottom: 8,
        }))
        .show(ui, |ui| {
            ui.heading("Tools");
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let clear = !s.tools.search.is_empty();
                let room = if clear { 38.0 } else { 0.0 };
                let size = vec2(ui.available_width() - room, 32.0);
                let field = |ui: &mut Ui| input(ui, &mut s.tools.search, "Search commands", false);
                let r = ui.allocate_ui(size, field).inner;
                r.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Search commands")
                });
                if clear && icon_button(ui, icon::X, "Clear the search").clicked() {
                    s.tools.search.clear();
                }
            });
            ui.add_space(4.0);
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    let words = s.tools.search.to_lowercase();
                    let is_open = |path: &str| match &s.tools.view {
                        View::Command(p) => p == path,
                        View::LeftOut(p, _) => p == path,
                        View::Compare => path == "check",
                        View::Usage => path == "ncdu",
                        View::Nothing => false,
                    };
                    let known = match &s.tools.all {
                        Some(Ok(all)) => &all[..],
                        _ => &[],
                    };
                    for (name, path, glyph) in TOOLS {
                        if !known.is_empty() && !known.iter().any(|c| c.path == path) {
                            continue; // Not in this version of rclone.
                        }
                        let text = format!("{name} {path}").to_lowercase();
                        if !crate::palette::fits(&text, &words) {
                            continue;
                        }
                        let busy = on.iter().any(|p| p == path);
                        if entry(ui, glyph, name, "", is_open(path), busy) {
                            chosen = Some(path.to_owned());
                        }
                    }
                    ui.add_space(10.0);
                    let title = RichText::new("All commands").font(regular(12.5));
                    ui.label(title.color(t.muted));
                    match &s.tools.all {
                        None => {}
                        Some(Err(e)) => {
                            problem(ui, "rclone did not list its commands.", e);
                            again = ui.button("Try again").clicked();
                        }
                        Some(Ok(all)) if all.is_empty() => waiting(ui, "Asking rclone…"),
                        Some(Ok(all)) => {
                            for c in all {
                                let text = format!("{} {}", c.path, c.about).to_lowercase();
                                if !crate::palette::fits(&text, &words) {
                                    continue;
                                }
                                let busy = on.contains(&c.path);
                                if entry(ui, "", &c.path, &c.about, is_open(&c.path), busy) {
                                    chosen = Some(c.path.clone());
                                }
                            }
                        }
                    }
                });
        });
    if again {
        s.tools.all = None;
    }
    if let Some(path) = chosen {
        s.open_command(&path);
    }
}

fn entry(ui: &mut Ui, glyph: &str, name: &str, about: &str, open: bool, busy: bool) -> bool {
    let t = Tokens::of(ui);
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, open, name));
    if !ui.is_rect_visible(rect) {
        return r.clicked();
    }
    let fill = if open {
        t.selection
    } else if r.hovered() || r.has_focus() {
        t.raised
    } else {
        Color32::TRANSPARENT
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(RADIUS), fill);
    let mut at = rect.shrink2(vec2(8.0, 0.0));
    if !glyph.is_empty() {
        let tint = if open { t.accent } else { t.muted };
        ui.painter().text(
            pos2(at.left(), at.center().y),
            egui::Align2::LEFT_CENTER,
            glyph,
            regular(16.0),
            tint,
        );
        at.min.x += 26.0;
    }
    if busy {
        let dot = pos2(rect.right() - 12.0, rect.center().y);
        ui.painter().circle_filled(dot, 3.5, t.accent);
        at.max.x -= 12.0;
    }
    line(ui, at, name, regular(13.5), t.text);
    let r = if about.is_empty() {
        r
    } else {
        r.on_hover_text(sentence(about))
    };
    r.clicked()
}
