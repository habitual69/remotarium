//! What takes up space, folder by folder.
use super::{
    shell::{line, primary_button},
    tools::{Tool, View, back_to_tools, page, tools},
};
use crate::widgets::loader;
use crate::{
    folders::Folders,
    format,
    state::{Screen, State, sentence},
    theme::{CONTROL, RADIUS, Tokens, regular, semibold},
    widgets::{
        glass::{GAP, block, card, heading},
        option_form::error_text,
        place_field::{Want, place, written},
    },
};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, Frame, Layout, Margin, Rect, RichText, ScrollArea,
    Sense, Ui, pos2, vec2,
};
use egui_phosphor::regular as icon;
use rt_core::{
    live::Live,
    location::Location,
    usage::{self, Part, Tree, join},
};

#[derive(Default)]
pub struct Form {
    pub place: String,
    /// The place that was looked at.
    pub top: String,
    /// The folder on screen, from there.
    at: String,
    pub live: Option<Live<Tree>>,
}

impl State {
    pub fn show_usage(&mut self, at: &Location) {
        self.tools.usage.place = at.full();
        (self.screen, self.tools.view) = (Screen::Tools, View::Usage);
        self.start_usage();
    }

    fn start_usage(&mut self) {
        let Some(rclone) = self.core().map(|c| c.rclone.clone()) else {
            return;
        };
        let u = &mut self.tools.usage;
        let place = u.place.trim_start().to_owned();
        if place.is_empty() {
            return;
        }
        let live = {
            let _inside = self.tasks.enter();
            usage::scan(rclone, place.clone())
        };
        self.tasks.repaint_on(live.changes());
        (u.top, u.live) = (place, Some(live));
        u.at.clear();
    }
}

enum Act {
    Start,
    Stop,
    Go(String),
    Files(Location),
    AllTools,
}

pub fn show(ui: &mut Ui, s: &mut State) {
    let mut act = None;
    let u = &mut s.tools.usage;
    ui.spacing_mut().item_spacing.y = GAP;
    block(ui, |ui| ask(ui, u, &s.folders, &mut act));
    if u.live.is_some() {
        card(ui, false, |ui| {
            let inside = Frame::new().inner_margin(Margin::symmetric(20, 16));
            inside.show(ui, |ui| found(ui, u, &mut act));
        });
    } else {
        // Whole remotes and drives, ready to be looked at.
        let remotes = s.places.remotes.iter().map(|r| Location::remote(&r.name));
        let all = remotes.zip(std::iter::repeat(icon::CLOUD));
        let local = s.places.local.iter().cloned();
        let all: Vec<_> = all
            .chain(local.zip(std::iter::repeat(icon::HARD_DRIVES)))
            .collect();
        let names: Vec<_> = all.iter().map(|(at, _)| at.display()).collect();
        let chosen = page(ui, "places", |ui| {
            tools(ui, all.len(), |i| Tool {
                glyph: all[i].1,
                name: &names[i],
                say: format!("Add up {}", names[i]),
                about: "Add up everything in it.".into(),
            })
        });
        if let Some(i) = chosen {
            u.place = written(&all[i].0);
            act = Some(Act::Start);
        }
    }
    match act {
        None => {}
        Some(Act::Start) => s.start_usage(),
        Some(Act::Stop) => {
            if let Some(l) = &mut s.tools.usage.live {
                l.stop();
            }
        }
        Some(Act::AllTools) => s.tools.view = View::Nothing,
        Some(Act::Go(at)) => s.tools.usage.at = at,
        Some(Act::Files(at)) => {
            s.screen = Screen::Files;
            s.open(s.active, Some(at));
        }
    }
}

/// `Live` still adds up.
fn is_running(u: &Form) -> bool {
    u.live
        .as_ref()
        .is_some_and(|l| !l.get().done && l.is_running())
}

fn ask(ui: &mut Ui, u: &mut Form, from: &Folders, act: &mut Option<Act>) {
    let running = is_running(u);
    let about = "Adds up the sizes, folder by folder. Nothing is changed.";
    let glyph = icon::CHART_PIE_SLICE;
    heading(ui, glyph, "What takes up space", about, |ui| {
        if back_to_tools(ui) {
            *act = Some(Act::AllTools);
        }
    });
    ui.add_space(12.0);
    let label = ui.label(RichText::new("Folder").font(semibold(13.5)));
    let size = vec2(ui.available_width(), CONTROL);
    let from_right = Layout::right_to_left(Align::Center);
    ui.allocate_ui_with_layout(size, from_right, |ui| {
        if running {
            if ui.button("Stop").clicked() {
                *act = Some(Act::Stop);
            }
        } else if primary_button(ui, "Add up the sizes").clicked() {
            *act = Some(Act::Start);
        }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            place(ui, "place", &mut u.place, Want::Folder, from).labelled_by(label.id);
        });
    });
}

fn found(ui: &mut Ui, u: &Form, act: &mut Option<Act>) {
    let t = Tokens::of(ui);
    let running = is_running(u);
    let Some(live) = &u.live else { return };
    let tree = live.get();
    if let Some(e) = &tree.error {
        let text = "Not everything could be read, so there may be more.";
        ui.label(RichText::new(text).color(t.danger));
        error_text(ui, &sentence(e));
    }
    if running {
        loader::line(ui, loader::Kind::Ticks, "Adding up. The sizes still grow.");
    } else if !tree.done {
        ui.label("Stopped before the end, so there is more.");
    }
    ui.horizontal_wrapped(|ui| {
        let mut up = String::new();
        if ui.link(&u.top).clicked() {
            *act = Some(Act::Go(String::new()));
        }
        for part in u.at.split('/').filter(|p| !p.is_empty()) {
            up = join(&up, part);
            ui.label(RichText::new(icon::CARET_RIGHT).color(t.muted));
            if ui.link(part).clicked() {
                *act = Some(Act::Go(up.clone()));
            }
        }
    });
    let (size, files) = tree.total(&u.at);
    ui.horizontal(|ui| {
        let text = format!(
            "{} in {}",
            format::size(size as i64),
            format::count(files as usize, "file")
        );
        ui.label(RichText::new(text).font(semibold(14.0)));
        if let Some(top) = Location::parse(&u.top) {
            let at = u.at.split('/').filter(|p| !p.is_empty());
            let at = at.fold(top, |l, p| l.join(p));
            if ui.button("Open in Files").clicked() {
                *act = Some(Act::Files(at));
            }
        }
    });
    if tree.unknown > 0 {
        let n = format::count(tree.unknown as usize, "file");
        let text = format!("{n} have a size that this storage does not tell.");
        ui.label(RichText::new(text).color(t.muted));
    }
    ui.add_space(4.0);
    let parts = tree.parts(&u.at);
    let most = parts.iter().map(|p| p.size).max().unwrap_or(0).max(1);
    ScrollArea::vertical()
        .id_salt(("parts", &u.at))
        .auto_shrink([false, false])
        .show_rows(ui, 40.0, parts.len(), |ui, range| {
            for p in &parts[range] {
                if part(ui, p, size, most) {
                    *act = Some(Act::Go(join(&u.at, &p.name)));
                }
            }
        });
}

/// One line with a bar behind its size. Returns whether to open it.
fn part(ui: &mut Ui, p: &Part, whole: u64, most: u64) -> bool {
    let t = Tokens::of(ui);
    let name = match p.name.as_str() {
        "" => format!(
            "{} more, all smaller",
            format::count(p.files as usize, "file")
        ),
        n => n.to_owned(),
    };
    let sense = if p.is_dir {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), sense);
    let share = p.size as f32 / whole.max(1) as f32;
    let text = format!("{}, {:.0} %", format::size(p.size as i64), share * 100.0);
    let label = format!("{name}, {text}");
    let role = if p.is_dir {
        egui::Role::Button
    } else {
        egui::Role::Label
    };
    r.widget_info(|| egui::WidgetInfo::labeled(role, true, &label));
    if p.is_dir && (r.hovered() || r.has_focus()) {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(RADIUS), t.raised);
    }
    let (y, bar) = (rect.center().y, (rect.width() * 0.32).max(120.0));
    let glyph = if p.is_dir { icon::FOLDER } else { icon::FILE };
    let at = pos2(rect.left() + 8.0, y);
    ui.painter()
        .text(at, Align2::LEFT_CENTER, glyph, regular(18.0), t.muted);
    let right = rect.right() - 130.0;
    let track = Rect::from_min_max(pos2(right - bar, y - 4.0), pos2(right, y + 4.0));
    ui.painter()
        .rect_filled(track, CornerRadius::same(4), t.raised);
    let mut filled = track;
    // Compared with the largest, so that small parts can still be told apart.
    filled.set_width(bar * p.size as f32 / most as f32);
    let fill = if p.is_dir { t.accent } else { t.muted };
    let fill = if p.size == 0 {
        Color32::TRANSPARENT
    } else {
        fill
    };
    ui.painter()
        .rect_filled(filled, CornerRadius::same(4), fill);
    let at = pos2(rect.right() - 8.0, y);
    ui.painter()
        .text(at, Align2::RIGHT_CENTER, text, regular(13.0), t.muted);
    let room = Rect::from_min_max(
        pos2(rect.left() + 34.0, rect.top()),
        pos2(track.left() - 12.0, rect.bottom()),
    );
    line(ui, room, &name, regular(14.0), t.text);
    r.clicked()
}
