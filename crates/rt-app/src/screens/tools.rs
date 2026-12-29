//! Tools in plain words, and every other command of rclone.
use super::{
    compare,
    shell::{icon_button, line},
    usage,
};
use crate::widgets::loader;
use crate::{
    dialogs::{Dialog, Question, problem},
    motion::swap,
    state::{Screen, State, sentence},
    theme::{CONTROL, EDGE, Tokens, regular, semibold},
    widgets::{
        command_form::{self, Act, Form, OutputAct},
        glass::{GAP, block, card, chip, glass, halves, heading, padded, picture, within},
        option_form::input,
        place_field::written,
    },
};
use eframe::egui::{
    self, AsIdSalt, Color32, CornerRadius, Frame, Id, Margin, Panel, Rect, RichText, ScrollArea,
    Sense, Ui, pos2, text::LayoutJob, vec2,
};
use egui_phosphor::regular as icon;
use rt_core::commands::{self, Call, Command, Home, home};
use std::collections::HashMap;

/// What to do, the command that does it, a picture, and more about it.
pub const TOOLS: [(&str, &str, &str, &str); 14] = [
    (
        "Compare two folders",
        "check",
        icon::SCALES,
        "See which files differ or are missing on one side.",
    ),
    (
        "What takes up space",
        "ncdu",
        icon::CHART_PIE_SLICE,
        "Add up the sizes, folder by folder.",
    ),
    (
        "Find duplicates",
        "dedupe",
        icon::COPY,
        "Look for the same file twice, and keep one of them.",
    ),
    (
        "Empty the trash",
        "cleanup",
        icon::TRASH,
        "Delete old versions and what is in the trash.",
    ),
    (
        "Remove empty folders",
        "rmdirs",
        icon::FOLDER_MINUS,
        "Tidy up folders that have no files in them.",
    ),
    (
        "Rename many files",
        "convmv",
        icon::TEXT_AA,
        "Change all names in a folder by the same rule.",
    ),
    (
        "Download from the web",
        "copyurl",
        icon::DOWNLOAD_SIMPLE,
        "Save the file behind a web address in your storage.",
    ),
    (
        "Write a text file",
        "rcat",
        icon::FILE_TEXT,
        "Type some text and save it as a file.",
    ),
    (
        "List checksums",
        "hashsum",
        icon::FINGERPRINT,
        "Make a list to check later that nothing changed.",
    ),
    (
        "Make an archive",
        "archive create",
        icon::FILE_ZIP,
        "Pack a folder into one file, such as a ZIP.",
    ),
    (
        "Unpack an archive",
        "archive extract",
        icon::BOX_ARROW_UP,
        "Take the files out of an archive.",
    ),
    (
        "Decrypt file names",
        "cryptdecode",
        icon::LOCK_KEY_OPEN,
        "See which file is behind an encrypted name.",
    ),
    (
        "Change storage class",
        "settier",
        icon::SNOWFLAKE,
        "Move files to cheaper or faster storage.",
    ),
    (
        "Delete files by rule",
        "delete",
        icon::FUNNEL_X,
        "Delete files by age, size or name.",
    ),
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
    /// Whether this version of rclone has it. Yes until rclone answers.
    fn knows(&self, path: &str) -> bool {
        match &self.all {
            Some(Ok(all)) if !all.is_empty() => all.iter().any(|c| c.path == path),
            _ => true,
        }
    }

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
                self.fill_compare();
                self.tools.view = View::Compare;
                Screen::Tools
            }
            Some(Home::Usage) => {
                self.tools.view = View::Usage;
                let open = self.pane(self.active).tab().at.as_ref();
                if self.tools.usage.place.is_empty() {
                    self.tools.usage.place = open.map(written).unwrap_or_default();
                }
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
        if matches!(path, "authorize" | "backend" | "help backend" | "settier") {
            self.load_providers();
        }
        let path = path.to_owned();
        self.tasks.run(async move {
            let help = commands::help(&rclone, &path).await;
            move |s: &mut Self| {
                let at = s.pane(s.active).tab().at.clone();
                if let Some(f) = s.tools.forms.get_mut(&path) {
                    f.loaded(help);
                    // Something that changes files should start with a decision.
                    if commands::only_reads(&path) {
                        f.fill_place(at.as_ref(), &s.places.remotes);
                    }
                }
            }
        });
    }

    /// Asks for a file on this computer, for an option of the open form.
    fn browse(&self, flag: String) {
        let View::Command(path) = &self.tools.view else {
            return;
        };
        let path = path.clone();
        self.tasks.run(async move {
            let dialog = rfd::AsyncFileDialog::new().set_title("Choose a file");
            let file = dialog.pick_file().await;
            move |s: &mut Self| {
                if let (Some(file), Some(f)) = (file, s.tools.forms.get_mut(&path)) {
                    f.add_file(&flag, &file.path().to_string_lossy());
                }
            }
        });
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
    let (menu, main) = halves(ui, 300.0);
    within(ui, menu, |ui| card(ui, false, |ui| list(ui, s)));
    let view = s.tools.view.clone();
    let below = |_: &View, _: &View| vec2(0.0, 14.0);
    let id = Id::unique("tool");
    within(ui, main, |ui| {
        swap(ui, id, &view, false, below, |ui| match view.clone() {
            View::Nothing => {
                if let Some(path) = page(ui, "tools", |ui| start(ui, s)) {
                    s.open_command(path);
                }
            }
            View::Compare => compare::show(ui, s),
            View::Usage => usage::show(ui, s),
            View::LeftOut(path, why) => page(ui, "left out", |ui| {
                block(ui, |ui| {
                    heading(ui, icon::PROHIBIT, &format!("rclone {path}"), "", |_| {});
                    ui.add_space(8.0);
                    ui.label(format!("Remotarium does not offer this command. {why}"));
                });
            }),
            View::Command(path) => command(ui, s, &path),
        })
    });
}

/// All tools at a glance, until one is chosen.
fn start(ui: &mut Ui, s: &State) -> Option<&'static str> {
    block(ui, |ui| {
        let about = "The list also has every other command of rclone, with a form for each.";
        heading(ui, icon::TOOLBOX, "Choose a tool", about, |_| {});
    });
    let all: Vec<_> = TOOLS.iter().filter(|t| s.tools.knows(t.1)).collect();
    let chosen = tools(ui, all.len(), |i| {
        let (name, _, glyph, about) = *all[i];
        Tool {
            glyph,
            name,
            say: name.into(),
            about: about.into(),
        }
    });
    chosen.map(|i| all[i].1)
}

/// Something to start, as a large button.
pub struct Tool<'a> {
    pub glyph: &'a str,
    pub name: &'a str,
    /// What a screen reader calls it.
    pub say: String,
    pub about: String,
}

/// Fills the width with large buttons. Returns the one that was clicked.
pub fn tools<'a>(ui: &mut Ui, n: usize, get: impl Fn(usize) -> Tool<'a>) -> Option<usize> {
    let mut chosen = None;
    let fit = ((ui.available_width() + GAP) / (230.0 + GAP)) as usize;
    let columns = fit.clamp(1, 4);
    let width = (ui.available_width() - GAP * (columns - 1) as f32) / columns as f32;
    ui.spacing_mut().item_spacing = vec2(GAP, GAP);
    for first in (0..n).step_by(columns) {
        ui.horizontal(|ui| {
            for i in first..n.min(first + columns) {
                if tool(ui, width, &get(i)) {
                    chosen = Some(i);
                }
            }
        });
    }
    chosen
}

fn tool(ui: &mut Ui, width: f32, tool: &Tool) -> bool {
    let t = Tokens::of(ui);
    let (rect, r) = ui.allocate_exact_size(vec2(width, 132.0), Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &tool.say));
    if !ui.is_rect_visible(rect) {
        return r.clicked();
    }
    let over = r.hovered() || r.has_focus();
    let p = ui.painter();
    glass(p, t, rect, 18.0, if over { t.raised } else { t.panel });
    if over {
        let inside = egui::StrokeKind::Inside;
        p.rect_stroke(rect, 18, (1.0, t.accent.gamma_multiply(0.7)), inside);
    }
    let inner = rect.shrink(18.0);
    let at = Rect::from_min_size(inner.min, vec2(38.0, 38.0));
    picture(p, t, at, tool.glyph, t.accent);
    let title = pos2(inner.left(), at.bottom() + 8.0);
    let title = Rect::from_min_size(title, vec2(inner.width(), 20.0));
    line(ui, title, tool.name, semibold(14.5), t.text);
    let about = tool.about.clone();
    let mut job = LayoutJob::simple(about, regular(12.5), t.muted, inner.width());
    job.wrap.max_rows = 2;
    let words = ui.painter().layout_job(job);
    let at = pos2(inner.left(), title.bottom() + 2.0);
    ui.painter().galley(at, words, t.muted);
    r.clicked()
}

/// The form of a command, what it does with it, and what it printed.
fn command(ui: &mut Ui, s: &mut State, path: &str) {
    let id = s.tools.forms.get(path).and_then(|f| f.run);
    let run = id.and_then(|id| s.core()?.commands.get(id));
    let above = Frame::new().inner_margin(Margin {
        top: GAP as i8,
        ..Margin::ZERO
    });
    if let Some(run) = &run {
        let mut act = None;
        Panel::bottom("output")
            .resizable(true)
            .show_separator_line(false)
            .default_size(ui.available_height() * 0.45)
            .size_range(110.0..=(ui.available_height() - 220.0).max(120.0))
            .frame(above)
            .show(ui, |ui| {
                card(ui, false, |ui| {
                    let inside = Frame::new().inner_margin(Margin::symmetric(18, 12));
                    inside.show(ui, |ui| act = command_form::output(ui, run));
                });
            });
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
    let Some(f) = s.tools.forms.get_mut(path) else {
        return;
    };
    let mut act = None;
    if matches!(f.help, Some(Ok(_))) {
        Panel::bottom("command_actions")
            .resizable(false)
            .show_separator_line(false)
            .frame(above)
            .show(ui, |ui| {
                act = padded(ui, 14, |ui| command_form::actions(ui, f, on));
            });
    }
    let known = TOOLS.iter().find(|t| t.1 == path);
    let full = format!("rclone {path}");
    let (title, glyph) = known.map_or((full.as_str(), icon::TERMINAL_WINDOW), |t| (t.0, t.2));
    let about = match known {
        Some(_) => format!("{full}: {}", f.about),
        None => f.about.clone(),
    };
    let (mut all_tools, mut browse) = (false, None);
    page(ui, ("command", path), |ui| {
        let t = Tokens::of(ui);
        block(ui, |ui| {
            heading(ui, glyph, title, &about, |ui| {
                all_tools = back_to_tools(ui);
                let (color, text) = match commands::only_reads(path) {
                    true => (t.good, "Changes nothing"),
                    false => (t.warn, "Can change files"),
                };
                chip(ui, color, text);
            });
        });
        browse = command_form::show(ui, f, &s.folders);
    });
    if let Some(flag) = browse {
        s.browse(flag);
    }
    if all_tools {
        s.tools.view = View::Nothing;
    }
    match act {
        Some(command_form::Press::Run(act)) => s.run_form(act),
        Some(command_form::Press::Copy(text)) => {
            s.tasks.copy_text(text);
            s.notify("Copied the command.");
        }
        None => {}
    }
}

/// The way from a tool to all of them.
pub fn back_to_tools(ui: &mut Ui) -> bool {
    let text = format!("{}  All tools", icon::ARROW_LEFT);
    let r = ui.button(text);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "All tools"));
    r.clicked()
}

/// The right side, which scrolls. For cards, with the same space between them everywhere.
pub fn page<R>(ui: &mut Ui, id: impl AsIdSalt, add: impl FnOnce(&mut Ui) -> R) -> R {
    let area = |ui: &mut Ui| {
        let area = ScrollArea::vertical().id_salt(id);
        let area = area.auto_shrink([false, false]);
        area.show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = GAP;
            add(ui)
        })
        .inner
    };
    egui::CentralPanel::no_frame().show(ui, area).inner
}

fn list(ui: &mut Ui, s: &mut State) {
    let on: Vec<String> = s.core().map_or(vec![], |c| {
        let all = c.commands.list().into_iter();
        all.filter(|r| r.state == commands::RunState::Running)
            .map(|r| r.call.path)
            .collect()
    });
    let mut chosen = None;
    let mut again = false;
    let inside = Frame::new().inner_margin(Margin {
        left: 12,
        right: 8,
        top: 14,
        bottom: 6,
    });
    inside.show(ui, |ui| {
        ui.horizontal(|ui| {
            let clear = !s.tools.search.is_empty();
            let room = if clear { 42.0 } else { 4.0 };
            let size = vec2(ui.available_width() - room, CONTROL);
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
            .id_salt("commands")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                let words = s.tools.search.to_lowercase();
                let is_open = |path: &str| match &s.tools.view {
                    View::Command(p) => p == path,
                    View::LeftOut(p, _) => p == path,
                    View::Compare => path == "check",
                    View::Usage => path == "ncdu",
                    View::Nothing => false,
                };
                let fits = |text: String| crate::palette::fits(&text.to_lowercase(), &words);
                let mut first = true;
                for (name, path, glyph, about) in TOOLS {
                    if !s.tools.knows(path) || !fits(format!("{name} {path}")) {
                        continue;
                    }
                    if std::mem::take(&mut first) {
                        group(ui, "Tools");
                    }
                    let busy = on.iter().any(|p| p == path);
                    if entry(ui, glyph, name, about, is_open(path), busy) {
                        chosen = Some(path.to_owned());
                    }
                }
                match &s.tools.all {
                    None => {}
                    Some(Err(e)) => {
                        problem(ui, "rclone did not list its commands.", e);
                        again = ui.button("Try again").clicked();
                    }
                    Some(Ok(all)) if all.is_empty() => {
                        loader::line(ui, loader::Kind::Dots, "Asking rclone…")
                    }
                    Some(Ok(all)) => {
                        // The others are above, under a name that says what they do.
                        let own = |c: &&Command| TOOLS.iter().any(|t| t.1 == c.path);
                        let found = all.iter().filter(|c| !own(c));
                        let found = found.filter(|c| fits(format!("{} {}", c.path, c.about)));
                        let mut first = true;
                        for c in found {
                            if std::mem::take(&mut first) {
                                group(ui, "Other commands");
                            }
                            let (about, busy) = (sentence(&c.about), on.contains(&c.path));
                            let glyph = icon::TERMINAL_WINDOW;
                            if entry(ui, glyph, &c.path, &about, is_open(&c.path), busy) {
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

fn group(ui: &mut Ui, name: &str) {
    let t = Tokens::of(ui);
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().interact_size.y = 0.0;
        ui.add_space(8.0);
        ui.label(RichText::new(name).font(semibold(12.5)).color(t.muted));
    });
    ui.add_space(4.0);
}

fn entry(ui: &mut Ui, glyph: &str, name: &str, about: &str, open: bool, busy: bool) -> bool {
    let t = Tokens::of(ui);
    let size = vec2(ui.available_width() - 4.0, 52.0);
    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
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
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(EDGE), fill);
    let at = pos2(rect.left() + 8.0 + 17.0, rect.center().y);
    let at = Rect::from_center_size(at, vec2(34.0, 34.0));
    picture(p, t, at, glyph, if open { t.accent } else { t.muted });
    let mut room = rect;
    room.min.x = at.right() + 11.0;
    room.max.x -= 10.0;
    if busy {
        let dot = pos2(rect.right() - 12.0, rect.center().y);
        p.circle_filled(dot, 3.5, t.accent);
        room.max.x -= 12.0;
    }
    let (upper, lower) = room
        .shrink2(vec2(0.0, 8.0))
        .split_top_bottom_at_fraction(0.52);
    line(ui, upper, name, semibold(13.5), t.text);
    line(ui, lower, about, regular(12.0), t.muted);
    r.on_hover_text(about).clicked()
}
