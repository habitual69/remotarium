//! Finds anything by its name. Opens with Ctrl+K.
use crate::{
    screens::{shell::line, tools::TOOLS},
    state::{Screen, State, job_title},
    theme::{RADIUS, Tokens, regular},
};
use eframe::egui::{
    self, Align2, Area, Context, Frame, Id, Key, Margin, Modifiers, Order, RichText, ScrollArea,
    Sense, TextEdit, vec2,
};
use rt_core::{location::Location, tasks::TaskId};

#[derive(Default)]
pub struct Palette {
    query: String,
    cursor: usize,
    /// Until the text field has the focus.
    opened: bool,
}

#[derive(Debug, Clone, PartialEq)]
enum Target {
    Screen(Screen),
    Place(Location),
    Task(TaskId),
    Command(String),
    Download,
    Connect,
}

struct Entry {
    text: String,
    /// What kind of thing it is.
    kind: &'static str,
    /// Also searched, but not shown.
    also: String,
    to: Target,
}

/// Whether every word is in the text. Both in lower case.
pub fn fits(text: &str, words: &str) -> bool {
    words.split_whitespace().all(|w| text.contains(w))
}

const SCREENS: [(Screen, &str); 10] = [
    (Screen::Dashboard, "Dashboard"),
    (Screen::Files, "Files"),
    (Screen::Remotes, "Remotes"),
    (Screen::Transfers, "Transfers"),
    (Screen::Downloads, "Downloads"),
    (Screen::Mounts, "Mounts"),
    (Screen::Shares, "Shares"),
    (Screen::Tasks, "Tasks"),
    (Screen::Tools, "Tools"),
    (Screen::Settings, "Settings"),
];

impl State {
    /// Opens the search, or closes it.
    pub fn toggle_palette(&mut self) {
        if self.palette.take().is_none() && !self.is_covered() {
            self.palette = Some(Palette::default());
            if self.tools.all.is_none() {
                self.tools.all = Some(Ok(vec![]));
                self.load_commands();
            }
        }
    }

    fn entries(&self, query: &str) -> Vec<Entry> {
        let new = |text: &str, kind, also: &str, to| Entry {
            text: text.to_owned(),
            kind,
            also: also.to_owned(),
            to,
        };
        let mut all = vec![];
        for (screen, name) in SCREENS {
            all.push(new(name, "Go to", "", Target::Screen(screen)));
        }
        let also = "web address url magnet torrent aria2";
        let text = "Download from a link…";
        all.push(new(text, "Start", also, Target::Download));
        if !self.is_headless() {
            let also = "server headless service pair code remote computer";
            let text = "Connect to another Remotarium…";
            all.push(new(text, "Open", also, Target::Connect));
        }
        for r in &self.places.remotes {
            let at = Location::remote(&r.name);
            all.push(new(&r.name, "Open", &r.kind, Target::Place(at)));
        }
        for l in &self.places.local {
            all.push(new(&l.display(), "Open", "", Target::Place(l.clone())));
        }
        for task in &self.saved {
            let also = job_title(&task.spec);
            all.push(new(&task.name, "Run task", &also, Target::Task(task.id)));
        }
        for (name, path, ..) in TOOLS {
            all.push(new(name, "Tool", path, Target::Command(path.into())));
        }
        let commands = self.tools.all.iter().flat_map(|r| r.iter().flatten());
        for c in commands {
            let text = format!("rclone {}", c.path);
            let to = Target::Command(c.path.clone());
            all.push(new(&text, "Command", &c.about, to));
        }
        let words = query.to_lowercase();
        all.retain(|e| {
            fits(
                &format!("{} {} {}", e.text, e.kind, e.also).to_lowercase(),
                &words,
            )
        });
        // What starts with the text comes first, then what has it in its name.
        all.sort_by_key(|e| {
            let name = e.text.to_lowercase();
            let name = name.trim_start_matches("rclone ");
            (!name.starts_with(&words), !fits(name, &words))
        });
        all
    }

    fn go(&mut self, to: Target) {
        match to {
            Target::Screen(s) => self.screen = s,
            Target::Place(at) => {
                self.screen = Screen::Files;
                self.open(self.active, Some(at));
            }
            Target::Task(id) => {
                self.screen = Screen::Tasks;
                self.run_task(id, false);
            }
            Target::Command(path) => self.open_command(&path),
            Target::Download => self.ask_download(None),
            Target::Connect => self.ask_connect(),
        }
    }
}

pub fn show(ctx: &Context, s: &mut State) {
    let Some(mut p) = s.palette.take() else {
        return;
    };
    // Taken before the text field sees them.
    let hit = |k| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
    let (close, enter) = (hit(Key::Escape), hit(Key::Enter));
    let step = isize::from(hit(Key::ArrowDown)) - isize::from(hit(Key::ArrowUp));
    if close || s.dialog.is_some() {
        return;
    }
    let all = s.entries(&p.query);
    let last = all.len().saturating_sub(1);
    p.cursor = p.cursor.saturating_add_signed(step).min(last);
    let mut chosen = enter.then_some(p.cursor);
    let inside = Area::new(Id::unique("palette"))
        .order(Order::Foreground)
        .anchor(Align2::CENTER_TOP, vec2(0.0, 90.0))
        .show(ctx, |ui| {
            let t = Tokens::of(ui);
            Frame::new()
                .fill(t.panel)
                .stroke((1.0, t.line))
                .corner_radius(RADIUS + 10)
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.set_width(520.0);
                    let edit = TextEdit::singleline(&mut p.query)
                        .hint_text("Go to a screen, a remote, a task or any command")
                        .desired_width(f32::INFINITY)
                        .margin(Margin::symmetric(10, 8));
                    let r = ui.add(edit);
                    r.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Search everything")
                    });
                    if !std::mem::replace(&mut p.opened, true) {
                        r.request_focus();
                    }
                    if r.changed() {
                        p.cursor = 0;
                    }
                    ui.add_space(6.0);
                    if all.is_empty() {
                        ui.label(RichText::new("Nothing has this name.").color(t.muted));
                        return;
                    }
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let list = ScrollArea::vertical().max_height(360.0);
                    list.show(ui, |ui| {
                        for (i, e) in all.iter().enumerate() {
                            let size = vec2(ui.available_width(), 30.0);
                            let (rect, r) = ui.allocate_exact_size(size, Sense::click());
                            let name = format!("{} {}", e.kind, e.text);
                            r.widget_info(|| {
                                let on = i == p.cursor;
                                egui::WidgetInfo::selected(egui::Role::Button, true, on, &name)
                            });
                            if r.clicked() {
                                chosen = Some(i);
                            }
                            if i == p.cursor && step != 0 {
                                ui.scroll_to_rect(rect, None);
                            }
                            if !ui.is_rect_visible(rect) {
                                continue;
                            }
                            let fill = match (i == p.cursor, r.hovered()) {
                                (true, _) => t.selection,
                                (_, true) => t.raised,
                                _ => egui::Color32::TRANSPARENT,
                            };
                            ui.painter().rect_filled(rect, RADIUS, fill);
                            let at = rect.shrink2(vec2(10.0, 0.0));
                            let kind = Align2::RIGHT_CENTER;
                            let font = regular(12.5);
                            let end = at.right_center();
                            ui.painter().text(end, kind, e.kind, font, t.muted);
                            let mut room = at;
                            room.max.x -= 90.0;
                            line(ui, room, &e.text, regular(14.0), t.text);
                        }
                    });
                });
        })
        .response;
    // A click beside it closes it.
    let beside = |i: &egui::InputState| {
        let at = i.pointer.interact_pos();
        i.pointer.any_pressed() && at.is_some_and(|p| !inside.rect.contains(p))
    };
    if let Some(e) = chosen.and_then(|i| all.into_iter().nth(i)) {
        s.go(e.to);
    } else if !ctx.input(beside) {
        s.palette = Some(p);
    }
}
