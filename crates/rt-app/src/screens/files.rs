//! Two-pane file browser.
use super::{
    carry::{self, Verb},
    shell::{icon_button, primary_button},
};
use crate::widgets::glass::check;
use crate::{
    dialogs::Dialog,
    format,
    motion::{self, MOVE, fade},
    pane::{Column, Listing, Side},
    state::{HIDDEN_KEY, Screen, State, advice, sentence},
    theme::{ROW, Tokens, display, regular, semibold},
    transfers::Start,
    widgets::{
        charts,
        file_table::{self, Dragged, Under, drop_target, under_id},
        glass::{card, glass},
        loader,
        option_form::input,
    },
};
use eframe::egui::{
    self, Align, Align2, Button, Color32, CursorIcon, DragAndDrop, FocusDirection, Frame, Id, Key,
    Label, Layout, Margin, Modifiers, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui,
    UiBuilder, containers::menu::MenuButton, pos2, vec2,
};
use egui_phosphor::regular as icon;
use rt_core::{export::Format, jobs::JobKind, location::Location, streams};

/// Something the person asked for. Collected while drawing, done afterwards.
enum Act {
    Open(Option<Location>),
    Activate,
    Up,
    Back,
    Refresh,
    NewTab,
    CloseTab(usize),
    Transfer(JobKind, bool),
    Sync,
    TwoWay,
    Compare,
    Usage,
    Delete,
    Rename,
    NewFolder,
    Link,
    Details,
    AddRemote,
    /// The drives of the computer with the window.
    Drives,
    Upload,
    Filter,
    Play,
    Preview,
    /// `true` for the selected folder, `false` for the open one.
    Mount(bool),
    Share(bool),
    Download,
    Hidden(bool),
    Export,
}

const GAP: f32 = 10.0;

pub fn show(ui: &mut Ui, s: &mut State) {
    // The panes keep their proportion when the window changes.
    let mut rect = ui.available_rect_before_wrap().shrink(GAP);
    rect.min.y -= GAP;
    let room = rect.width() - GAP;
    let least = 280.0_f32.min(room / 2.0);
    let id = Id::unique("split");
    let held = ui.ctx().is_being_dragged(id);
    if held {
        motion::jump(ui.ctx(), id, s.split);
    }
    let split = motion::follow(ui.ctx(), id, s.split, MOVE);
    let width = (room * split).clamp(least, room - least);
    let (mut left, mut right) = (rect, rect);
    left.set_width(width);
    right.set_left(left.right() + GAP);
    let between = Rect::from_x_y_ranges(left.right()..=right.left(), rect.y_range());
    for (side, rect) in [(Side::Left, left), (Side::Right, right)] {
        ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| pane(ui, s, side));
    }
    let handle = ui
        .interact(between, id, Sense::click_and_drag())
        .on_hover_and_drag_cursor(CursorIcon::ResizeHorizontal);
    if let Some(p) = handle.interact_pointer_pos().filter(|_| handle.dragged()) {
        let width = (p.x - GAP / 2.0 - rect.left()).clamp(least, room - least);
        s.split = width / room;
    }
    if handle.double_clicked() {
        s.split = 0.5;
    }
    let seen = fade(ui.ctx(), id.with("grip"), handle.hovered() || held);
    if seen > 0.0 {
        let grip = Rect::from_center_size(between.center(), vec2(4.0, 44.0 * seen));
        let color = Tokens::of(ui).muted.gamma_multiply(seen);
        ui.painter().rect_filled(grip, 2, color);
    }
    if !s.is_covered() {
        drops(ui, s, [(Side::Left, left), (Side::Right, right)]);
    }
}

pub fn add_remote(s: &mut State) {
    s.screen = Screen::Remotes;
    s.add_remote();
}

/// What people call this kind of storage.
pub fn kind_name(s: &State, at: &Location) -> String {
    if s.is_guest(at.root_name()) {
        return "Your other computer".into();
    }
    let all = &s.places.remotes;
    let kind = all.iter().find(|r| r.name == at.root_name());
    let kind = kind.map_or("", |r| r.kind.as_str());
    match kind {
        "drive" => "Google Drive",
        "google photos" => "Google Photos",
        "onedrive" => "OneDrive",
        "dropbox" => "Dropbox",
        "box" => "Box",
        "mega" => "Mega",
        "pcloud" => "pCloud",
        "iclouddrive" => "iCloud Drive",
        "protondrive" => "Proton Drive",
        "b2" => "Backblaze B2",
        "s3" => "S3 storage",
        "azureblob" => "Azure storage",
        "google cloud storage" => "Google Cloud Storage",
        "crypt" => "Encrypted remote",
        "smb" => "Network share",
        "sftp" => "SFTP server",
        "ftp" => "FTP server",
        "webdav" => "WebDAV server",
        "" => at.root_name(),
        // The type alone would say little about the others.
        _ => at.root_name(),
    }
    .to_owned()
}

fn title(s: &State, at: Option<&Location>) -> String {
    match at {
        None => "Places".into(),
        Some(l) if l.is_local() => format!("Local drive ({})", l.root_name()),
        Some(l) => kind_name(s, l),
    }
}

fn act(s: &mut State, side: Side, act: Act) {
    s.active = side;
    match act {
        Act::Open(at) => s.open(side, at),
        Act::Activate => s.activate(side),
        Act::Up => s.go_up(side),
        Act::Back => s.go_back(side),
        Act::Refresh => s.refresh(side),
        Act::NewTab => s.new_tab(side),
        Act::CloseTab(i) => s.pane_mut(side).close(i),
        Act::Transfer(kind, ask) => s.transfer(side, kind, ask),
        Act::Sync => s.sync(side, JobKind::Sync),
        Act::TwoWay => s.sync(side, JobKind::TwoWay),
        Act::Compare => s.compare_panes(),
        Act::Usage => {
            if let Some(at) = s.pane(side).tab().at.clone() {
                s.show_usage(&at);
            }
        }
        Act::Download => s.ask_download(s.pane(side).tab().at.clone()),
        Act::Delete => s.ask_delete(side),
        Act::Rename => s.ask_name(side, true),
        Act::NewFolder => s.ask_name(side, false),
        Act::Link => s.public_link(side),
        Act::Details => s.details(side),
        Act::Play => s.play(side),
        Act::Preview => s.peek(side),
        Act::Mount(selected) | Act::Share(selected) => {
            let tab = s.pane(side).tab();
            let Some(mut at) = tab.at.clone() else { return };
            if let ([one], true) = (&tab.selection()[..], selected) {
                at = at.join(&one.name);
            }
            match act {
                Act::Mount(_) => s.ask_mount(at),
                _ => s.ask_share(at),
            }
        }
        Act::Hidden(on) => {
            s.set_flag(HIDDEN_KEY, on);
            s.show_hidden(on);
        }
        Act::Export => {
            if let Some(at) = s.pane(side).tab().at.clone() {
                s.show(Dialog::Export {
                    at,
                    subfolders: false,
                    format: Format::Csv,
                });
            }
        }
        Act::AddRemote => add_remote(s),
        Act::Drives => s.ask_for_drives(side),
        Act::Upload => s.upload(side),
        Act::Filter => {
            let tab = s.pane_mut(side).tab_mut();
            tab.filter_open = !tab.filter_open;
            if !tab.filter_open {
                tab.filter.clear();
                tab.arrange();
            }
        }
    }
}

/// Must run before anything is drawn, or Tab would already have moved the focus.
pub fn keyboard(ctx: &egui::Context, s: &mut State) {
    if s.dialog.is_some() || s.palette.is_some() {
        return;
    }
    // Typing in a box, walking through buttons with Tab, and an open menu are left alone.
    if ctx.memory(|m| m.focused().is_some()) || egui::Popup::is_any_open(ctx) {
        return;
    }
    let (none, ctrl, shift) = (Modifiers::NONE, Modifiers::COMMAND, Modifiers::SHIFT);
    let hit = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
    let side = s.active;
    if hit(none, Key::Tab) {
        s.active = side.other();
        ctx.memory_mut(|m| m.move_focus(FocusDirection::None));
        return;
    }
    let page = (ctx.content_rect().height() / ROW) as isize - 8;
    for (key, by) in [
        (Key::ArrowDown, 1),
        (Key::ArrowUp, -1),
        (Key::PageDown, page),
        (Key::PageUp, -page),
        (Key::End, isize::MAX),
        (Key::Home, isize::MIN + 1),
    ] {
        for extend in [true, false] {
            if hit(if extend { shift } else { none }, key) {
                s.pane_mut(side).tab_mut().move_cursor(by, extend);
                ctx.memory_mut(|m| m.move_focus(FocusDirection::None));
            }
        }
    }
    if hit(ctrl, Key::A) {
        s.pane_mut(side).tab_mut().select_all();
    }
    if hit(ctrl, Key::F) {
        s.pane_mut(side).tab_mut().filter_open = true;
    }
    if hit(none, Key::Escape) {
        s.pane_mut(side).tab_mut().selected.clear();
    }
    if crate::peek::pressed(ctx, Key::Space) {
        return act(s, side, Act::Preview);
    }
    let active = s.pane(side).active;
    for (m, key, what) in [
        (none, Key::Enter, Act::Activate),
        (none, Key::Backspace, Act::Up),
        (Modifiers::ALT, Key::ArrowLeft, Act::Back),
        (none, Key::F2, Act::Rename),
        (shift, Key::F5, Act::Transfer(JobKind::Copy, true)),
        (none, Key::F5, Act::Transfer(JobKind::Copy, false)),
        (none, Key::F6, Act::Transfer(JobKind::Move, false)),
        (none, Key::F7, Act::NewFolder),
        (none, Key::Delete, Act::Delete),
        (ctrl, Key::R, Act::Refresh),
        (ctrl, Key::T, Act::NewTab),
        (ctrl, Key::W, Act::CloseTab(active)),
    ] {
        if hit(m, key) {
            return act(s, side, what);
        }
    }
}

fn pane(ui: &mut Ui, s: &mut State, side: Side) {
    let mut todo = None;
    let whole = ui.available_rect_before_wrap();
    if ui.input(|i| {
        i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| whole.contains(p))
    }) && !s.is_covered()
        && !ui.ctx().any_popup_open()
    {
        s.active = side;
    }
    ui.push_id(side as usize, |ui| {
        card(ui, s.active == side, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let inside = Frame::new().inner_margin(Margin::symmetric(16, 0));
            inside.show(ui, |ui| {
                ui.add_space(10.0);
                heading(ui, s, side, &mut todo);
                ui.add_space(6.0);
                tabs(ui, s, side, &mut todo);
                path_box(ui, s, side, &mut todo);
                ui.add_space(8.0);
                if s.pane(side).tab().at.is_some() {
                    toolbar(ui, s, side, &mut todo);
                    filter(ui, s, side);
                    ui.add_space(8.0);
                }
            });
            let tab = s.pane(side).tab();
            let waits = tab.listing == Listing::Loading && tab.shown.is_empty();
            let place = Place {
                tab: tab.id,
                at: tab.at.clone(),
                waits,
            };
            let id = Id::unique(("folder", side as usize));
            motion::swap(ui, id, &place, waits, Place::way, |ui| {
                content(ui, s, side, &mut todo);
            });
        });
    });
    pill(ui, s, side, whole, &mut todo);
    if let Some(what) = todo {
        act(s, side, what);
    }
}

/// What the list of a pane shows.
#[derive(Clone, PartialEq)]
struct Place {
    tab: u64,
    at: Option<Location>,
    waits: bool,
}

impl Place {
    /// Folders inside come from the right, and what they are in from the left.
    fn way(&self, new: &Self) -> egui::Vec2 {
        let inside = |a: &Option<Location>, b: &Option<Location>| match (a, b) {
            (None, Some(_)) => true,
            (Some(a), Some(b)) => a.fs == b.fs && b.path.starts_with(&a.path),
            _ => false,
        };
        match () {
            () if self.tab != new.tab => vec2(if new.tab > self.tab { 28.0 } else { -28.0 }, 0.0),
            // Only the notice goes away.
            () if self.at == new.at => vec2(0.0, 10.0),
            () if inside(&self.at, &new.at) => vec2(28.0, 0.0),
            () if inside(&new.at, &self.at) => vec2(-28.0, 0.0),
            () => vec2(0.0, 14.0),
        }
    }
}

/// A small button with an icon. The first text that fits is used, or none.
struct Tool {
    glyph: &'static str,
    texts: [String; 2],
    /// What it does, for screen readers and as a hint.
    tip: String,
    on: bool,
    /// It is at work, and shows that instead of its icon.
    busy: bool,
}

impl Tool {
    fn new(glyph: &'static str, text: &str, tip: &str) -> Self {
        Self {
            glyph,
            texts: [text.into(), text.into()],
            tip: tip.into(),
            on: true,
            busy: false,
        }
    }

    fn width(&self, ui: &Ui, size: usize) -> f32 {
        let text = self.texts.get(size).map_or("", |t| t);
        let text = ui
            .painter()
            .layout_no_wrap(text.to_owned(), regular(12.0), Color32::WHITE);
        let gap = if text.size().x > 0.0 { 5.0 } else { 0.0 };
        text.size().x + gap + 14.0 + 18.0
    }

    /// Which size lets all of these fit into `room`. 2 is icons only.
    fn size(ui: &Ui, tools: &[Self], room: f32) -> usize {
        let gaps = tools.len() as f32 * TOOL_GAP;
        let all = |size| tools.iter().map(|t| t.width(ui, size)).sum::<f32>() + gaps;
        (0..2).find(|&size| all(size) <= room).unwrap_or(2)
    }

    fn show(&self, ui: &mut Ui, size: usize) -> egui::Response {
        let t = Tokens::of(ui);
        let sense = if self.on {
            Sense::click()
        } else {
            Sense::hover()
        };
        let (rect, r) = ui.allocate_exact_size(vec2(self.width(ui, size), 28.0), sense);
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, self.on, &self.tip));
        let over = self.on && (r.hovered() || r.has_focus());
        let over = fade(ui.ctx(), r.id.with("over"), over);
        let busy = fade(ui.ctx(), r.id.with("busy"), self.busy);
        let p = ui.painter();
        glass(p, t, rect, 14.0, t.panel.lerp_to_gamma(t.raised, over));
        let color = if self.on {
            t.text
        } else {
            t.muted.gamma_multiply(0.6)
        };
        let (left, y) = (rect.left() + 9.0, rect.center().y);
        let align = Align2::LEFT_CENTER;
        // Most folders are there before anyone could see it turn.
        if self.busy && busy > 0.8 {
            let at = pos2(left + 7.0, y);
            loader::paint(ui, loader::Kind::Turn, at, 17.0, t.text);
        } else {
            p.text(pos2(left, y), align, self.glyph, regular(14.0), color);
        }
        if let Some(text) = self.texts.get(size) {
            p.text(pos2(left + 19.0, y), align, text, regular(12.0), color);
        }
        r.on_hover_text(&self.tip)
    }
}

const TOOL_GAP: f32 = 5.0;

/// The name of the storage. The right pane also has what concerns both of them.
fn heading(ui: &mut Ui, s: &mut State, side: Side, todo: &mut Option<Act>) {
    let title = title(s, s.pane(side).tab().at.as_ref());
    ui.horizontal(|ui| {
        ui.set_min_height(28.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = TOOL_GAP;
            more(ui, s, side, todo);
            let to = s.pane(s.active.other()).tab().at.as_ref();
            if side == Side::Right
                && let Some(to) = to
                && s.pane(side).tab().at.is_some()
            {
                let chosen = !s.pane(s.active).tab().selected.is_empty();
                let mut tools = [
                    Tool::new(icon::FILES, "Compare", "Compare both panes"),
                    Tool::new(
                        icon::ARROWS_LEFT_RIGHT,
                        "Sync both",
                        "Two-way sync: keep both panes the same",
                    ),
                    Tool {
                        texts: [
                            format!("Copy to {}", short(to.root_name(), 10)),
                            "Copy".into(),
                        ],
                        on: chosen,
                        ..Tool::new(icon::COPY, "", "Copy the selected files to the other pane")
                    },
                ];
                tools[0].texts[1] = "Compare".into();
                tools[1].texts[1] = "Sync".into();
                let name =
                    ui.painter()
                        .layout_no_wrap(title.clone(), display(16.0), Color32::WHITE);
                let size = Tool::size(ui, &tools, ui.available_width() - name.size().x - 4.0);
                let acts = [
                    Act::Compare,
                    Act::TwoWay,
                    Act::Transfer(JobKind::Copy, false),
                ];
                for (i, (tool, what)) in tools.iter().zip(acts).enumerate() {
                    if tool.show(ui, size).clicked() {
                        // A copy starts from the pane that has the selection.
                        if i == 2 && s.active != side {
                            let from = s.active;
                            act(s, from, what);
                        } else {
                            *todo = Some(what);
                        }
                    }
                }
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let title = RichText::new(title).font(display(16.0));
                ui.add(Label::new(title).truncate());
            });
        });
    });
}

fn short(name: &str, most: usize) -> String {
    let mut out: String = name.chars().take(most).collect();
    if out.len() < name.len() {
        out.push('…');
    }
    out
}

fn more(ui: &mut Ui, s: &State, side: Side, todo: &mut Option<Act>) {
    let t = Tokens::of(ui);
    let at = s.pane(side).tab().at.clone();
    let dots = RichText::new(icon::DOTS_THREE_VERTICAL)
        .size(17.0)
        .color(t.muted);
    let dots = Button::new(dots)
        .fill(Color32::TRANSPARENT)
        .stroke(Stroke::NONE);
    let (more, _) = MenuButton::from_button(dots).ui(ui, |ui| {
        if ui.button("New tab").clicked() {
            *todo = Some(Act::NewTab);
        }
        let mut on = s.pane(side).tab().show_hidden;
        if check(ui, &mut on, "Show hidden files").changed() {
            *todo = Some(Act::Hidden(on));
            ui.close();
        }
        let Some(at) = &at else { return };
        if s.is_drive(at) {
            let mut on = at.is_shared_with_me();
            if check(ui, &mut on, "Shared with me").changed() {
                *todo = Some(Act::Open(Some(at.shared_with_me(on))));
                ui.close();
            }
        }
        ui.separator();
        if ui.button("One-way sync to the other pane…").clicked() {
            *todo = Some(Act::Sync);
        }
        if ui.button("Two-way sync with the other pane…").clicked() {
            *todo = Some(Act::TwoWay);
        }
        if ui.button("Compare with the other pane").clicked() {
            *todo = Some(Act::Compare);
        }
        ui.separator();
        if ui.button("Download from a link to here…").clicked() {
            *todo = Some(Act::Download);
        }
        if !at.is_local() && ui.button("Mount this folder…").clicked() {
            *todo = Some(Act::Mount(false));
        }
        if ui.button("Share this folder…").clicked() {
            *todo = Some(Act::Share(false));
        }
        if ui.button("What takes up space").clicked() {
            *todo = Some(Act::Usage);
        }
        if ui.button("Export the list of files…").clicked() {
            *todo = Some(Act::Export);
        }
    });
    more.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "More actions"));
}

/// Where the pane is, with a ring that says how much is free there.
fn path_box(ui: &mut Ui, s: &mut State, side: Side, todo: &mut Option<Act>) {
    let t = Tokens::of(ui);
    let tab = s.pane(side).tab();
    let (at, back) = (tab.at.clone(), tab.can_go_back());
    let space = tab.about.and_then(|a| a.free.zip(a.total));
    ui.horizontal(|ui| {
        ui.set_min_height(34.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if let Some((free, total)) = space {
                let part = charts::part(free, total);
                let text = charts::percent(part);
                let tip = format!(
                    "{text} free: {} of {}",
                    format::size(free),
                    format::size(total)
                );
                let r = charts::ring(ui, 34.0, 3.0, &[(part, t.parts[0])], &tip);
                let middle = Align2::CENTER_CENTER;
                ui.painter()
                    .text(r.rect.center(), middle, text, regular(9.5), t.text);
            }
            let size = vec2(ui.available_width(), 34.0);
            let left = Layout::left_to_right(Align::Center);
            ui.allocate_ui_with_layout(size, left, |ui| {
                let rect = ui.max_rect();
                let p = ui.painter();
                p.rect(rect, 17, t.bg, (1.0, t.line), StrokeKind::Inside);
                ui.set_clip_rect(ui.clip_rect().intersect(rect));
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.spacing_mut().button_padding = vec2(6.0, 3.0);
                ui.add_space(6.0);
                if back && icon_button(ui, icon::ARROW_LEFT, "Back (Alt+Left)").clicked() {
                    *todo = Some(Act::Back);
                }
                place_menu(ui, s, at.as_ref(), todo);
                if let Some(at) = &at {
                    crumbs(ui, at, todo);
                }
            });
        });
    });
}

fn toolbar(ui: &mut Ui, s: &mut State, side: Side, todo: &mut Option<Act>) {
    let tab = s.pane(side).tab();
    let cloud = tab.at.as_ref().is_some_and(|a| !a.is_local());
    let loading = tab.listing == Listing::Loading;
    let mut tools = vec![(
        Tool::new(icon::FOLDER_PLUS, "New folder", "New folder (F7)"),
        Some(Act::NewFolder),
    )];
    if cloud {
        let tip = "Copy files from this computer to here";
        tools.push((
            Tool::new(icon::UPLOAD_SIMPLE, "Upload", tip),
            Some(Act::Upload),
        ));
    }
    // Its icon is the best known, so its text goes first.
    let again = Tool {
        texts: ["Refresh".into(), String::new()],
        on: !loading,
        busy: loading,
        ..Tool::new(icon::ARROW_CLOCKWISE, "Refresh", "Refresh (Ctrl+R)")
    };
    tools.push((again, Some(Act::Refresh)));
    let find = Tool::new(
        icon::MAGNIFYING_GLASS,
        "Search",
        "Filter this folder (Ctrl+F)",
    );
    tools.push((find, Some(Act::Filter)));
    let sort = Tool::new(icon::ARROWS_DOWN_UP, "Sort", "Sort");
    tools.push((sort, None));
    if side == Side::Left {
        let tip = "One-way sync: make the other pane the same as this one";
        let sync = Tool::new(icon::ARROW_LINE_RIGHT, "Sync", tip);
        tools.push((sync, Some(Act::Sync)));
    }
    let (tools, acts): (Vec<_>, Vec<_>) = tools.into_iter().unzip();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = TOOL_GAP;
        let size = Tool::size(ui, &tools, ui.available_width() + TOOL_GAP);
        for (tool, what) in tools.iter().zip(acts) {
            let r = tool.show(ui, size);
            match what {
                Some(what) if r.clicked() => *todo = Some(what),
                None => sort_menu(&r, s, side),
                _ => {}
            }
        }
    });
}

fn sort_menu(button: &egui::Response, s: &mut State, side: Side) {
    egui::Popup::menu(button).show(|ui| {
        let tab = s.pane_mut(side).tab_mut();
        for (column, name) in [
            (Column::Name, "Name"),
            (Column::Size, "Size"),
            (Column::Modified, "Modified"),
        ] {
            let on = tab.sort.0 == column;
            let arrow = match (on, tab.sort.1) {
                (false, _) => "",
                (_, true) => icon::ARROW_UP,
                (_, false) => icon::ARROW_DOWN,
            };
            let text = Button::selectable(on, name).right_text(arrow);
            if ui.add(text).clicked() {
                tab.sort_by(column);
            }
        }
    });
}

fn tabs(ui: &mut Ui, s: &mut State, side: Side, todo: &mut Option<Act>) {
    let t = Tokens::of(ui);
    let pane = s.pane_mut(side);
    if pane.tabs.len() < 2 {
        return;
    }
    ScrollArea::horizontal().id_salt("tabs").show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for i in 0..pane.tabs.len() {
                let on = i == pane.active;
                let text = RichText::new(pane.tabs[i].title()).font(if on {
                    semibold(13.0)
                } else {
                    regular(13.0)
                });
                let fill = if on { t.selection } else { t.raised };
                let r = ui.add(Button::new(text).fill(fill).stroke(Stroke::NONE));
                drop_target(ui, r.rect, || pane.tabs[i].at.clone());
                if r.clicked() {
                    pane.active = i;
                }
                if on && icon_button(ui, icon::X, "Close tab").clicked() || r.middle_clicked() {
                    *todo = Some(Act::CloseTab(i));
                }
            }
        });
    });
}

fn remote_icon(s: &State, remote: &str) -> &'static str {
    match s.is_guest(remote) {
        true => icon::LAPTOP,
        false => icon::CLOUD,
    }
}

fn place_menu(ui: &mut Ui, s: &State, at: Option<&Location>, todo: &mut Option<Act>) {
    let shared = at.is_some_and(Location::is_shared_with_me);
    let (glyph, name) = match at {
        None => (icon::SQUARES_FOUR, "Places"),
        Some(l) if l.is_local() => (icon::DESKTOP, l.root_name()),
        Some(l) => (remote_icon(s, l.root_name()), l.root_name()),
    };
    let note = if shared { ", shared with me" } else { "" };
    let text = format!("{glyph}  {name}{note}  {}", icon::CARET_DOWN);
    let text = RichText::new(text).font(semibold(13.0));
    let button = Button::new(text)
        .fill(Color32::TRANSPARENT)
        .stroke(Stroke::NONE);
    let (button, _) = MenuButton::from_button(button).ui(ui, |ui| {
        ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
            for r in &s.places.remotes {
                let text = format!("{}  {}", remote_icon(s, &r.name), r.name);
                if ui.button(text).clicked() {
                    *todo = Some(Act::Open(Some(Location::remote(&r.name))));
                }
            }
            if let Some(name) = s.drives_to_ask_for()
                && ui
                    .button(format!("{}  Drives of {name}…", icon::LAPTOP))
                    .clicked()
            {
                *todo = Some(Act::Drives);
            }
            ui.separator();
            if let Some(top) = at.filter(|a| !a.is_root())
                && ui
                    .button(format!(
                        "{}  Top of {}",
                        icon::ARROW_LINE_UP,
                        top.root_name()
                    ))
                    .clicked()
            {
                let (fs, path) = (top.fs.clone(), String::new());
                *todo = Some(Act::Open(Some(Location { fs, path })));
            }
            for l in &s.places.local {
                if ui
                    .button(format!("{}  {}", icon::DESKTOP, l.display()))
                    .clicked()
                {
                    *todo = Some(Act::Open(Some(l.clone())));
                }
            }
        });
    });
    // Dropping on it means the top of this drive.
    drop_target(ui, button.rect, || {
        let fs = at?.fs.clone();
        Some(Location {
            fs,
            path: String::new(),
        })
    });
}

fn crumbs(ui: &mut Ui, at: &Location, todo: &mut Option<Act>) {
    let t = Tokens::of(ui);
    ui.spacing_mut().item_spacing.x = 2.0;
    ui.spacing_mut().button_padding.x = 6.0;
    let mut places = vec![];
    let mut place = Some(at.clone());
    while let Some(p) = place {
        place = p.parent();
        places.push(p);
    }
    let width = |ui: &Ui, text: &str| {
        let g = ui
            .painter()
            .layout_no_wrap(text.to_owned(), regular(14.0), t.text);
        g.size().x + 30.0
    };
    // Keep the deepest folders when space is short. The first one is on the place button.
    let mut room = ui.available_width() - 40.0;
    let mut shown = 0;
    for p in &places[..places.len() - 1] {
        room -= width(ui, p.name());
        if room < 0.0 && shown > 0 {
            break;
        }
        shown += 1;
    }
    let arrow = |ui: &mut Ui| ui.label(RichText::new(icon::CARET_RIGHT).size(12.0).color(t.muted));
    if places.len() > 1 {
        let hidden = places.len() - 1 - shown;
        let first = (hidden > 0).then(|| (places[shown].clone(), "…".to_owned()));
        let rest = places[..shown]
            .iter()
            .rev()
            .map(|p| (p.clone(), p.name().to_owned()));
        let last = places[0].clone();
        for (p, name) in first.into_iter().chain(rest) {
            arrow(ui);
            let color = if p == last { t.text } else { t.muted };
            let b = Button::new(RichText::new(name).size(13.0).color(color))
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::NONE);
            let r = ui.add(b.truncate());
            drop_target(ui, r.rect, || Some(p.clone()));
            if r.clicked() {
                *todo = Some(Act::Open(Some(p)));
            }
        }
    }
}

fn filter(ui: &mut Ui, s: &mut State, side: Side) {
    let active = s.active == side;
    let tab = s.pane_mut(side).tab_mut();
    if !tab.filter_open {
        return;
    }
    ui.add_space(4.0);
    let r = input(ui, &mut tab.filter, "Show names containing…", false);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Filter"));
    let seen = ui.scope_id().with("filter_seen");
    let new =
        ui.data_mut(|d| std::mem::replace(d.get_temp_mut_or(seen, 0), tab.id + 1) != tab.id + 1);
    if new && active {
        r.request_focus();
    }
    if r.changed() {
        tab.arrange();
    }
    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
        tab.filter.clear();
        tab.filter_open = false;
        tab.arrange();
    }
    if !tab.filter_open {
        ui.data_mut(|d| d.insert_temp(seen, 0u64));
    }
}

fn content(ui: &mut Ui, s: &mut State, side: Side, todo: &mut Option<Act>) {
    let t = Tokens::of(ui);
    match s.pane(side).tab().listing.clone() {
        Listing::Places => return places(ui, s, todo),
        Listing::Failed(e) => {
            let lost = s.pane(side).tab().lost;
            return middle(ui, |ui| {
                ui.label(RichText::new("This folder could not be opened").font(semibold(16.0)));
                let text = match advice(&e) {
                    _ if lost => "The service can't be reached. The folder opens by itself as \
                                  soon as there is a connection again."
                        .to_owned(),
                    Some(text) => text.to_owned(),
                    None => sentence(&e),
                };
                ui.label(RichText::new(text).color(t.muted));
                if let Some(way) = s.way_into(side, &e) {
                    ui.add_space(4.0);
                    ui.label("Remotarium has a user of its own there. To let it in, type this:");
                    ui.add(Label::new(RichText::new(way).monospace()).selectable(true));
                }
                ui.add_space(8.0);
                if ui.button("Try again").clicked() {
                    *todo = Some(Act::Refresh);
                }
                if advice(&e).is_some() {
                    crate::dialogs::fold(ui, &e);
                }
            });
        }
        _ => {}
    }
    let tab = s.pane(side).tab();
    if tab.shown.is_empty() {
        if tab.listing == Listing::Loading {
            return loader::wide(ui, loader::Kind::Iris, "Opening…");
        }
        let text = match (&tab.listing, tab.rows.is_empty()) {
            (_, true) => "This folder is empty",
            _ if tab.filter.trim().is_empty() => "Everything in here is hidden",
            _ => "No names match the filter",
        };
        return middle(ui, |ui| {
            ui.label(RichText::new(text).color(t.muted));
            if tab.hidden > 0 && ui.button("Show hidden files").clicked() {
                *todo = Some(Act::Hidden(true));
            }
        });
    }
    let local = tab.at.as_ref().is_some_and(Location::is_local);
    let features = tab.features;
    let events = file_table::show(ui, side, s.pane_mut(side).tab_mut());
    if events.activate {
        *todo = Some(Act::Activate);
    }
    let Some(row) = events.menu else { return };
    let items = s.pane(side).tab().selection();
    row.context_menu(|ui| {
        let one = items.len() == 1;
        let mut item = |ui: &mut Ui, on: bool, text: &str, key: &str, what: Act| {
            let mut b = Button::new(text);
            if !key.is_empty() {
                b = b.shortcut_text(key);
            }
            if ui.add_enabled(on, b).clicked() {
                *todo = Some(what);
            }
        };
        if one && items[0].is_dir {
            item(ui, true, "Open", "Enter", Act::Activate);
            if !local {
                item(ui, true, "Mount as a drive…", "", Act::Mount(true));
            }
            item(ui, true, "Share with other devices…", "", Act::Share(true));
            ui.separator();
        } else if one {
            item(ui, true, "Preview", "Space", Act::Preview);
            if streams::is_media(&items[0].name) {
                item(ui, true, "Play", "Enter", Act::Play);
            }
            ui.separator();
        }
        item(
            ui,
            true,
            "Copy to other pane",
            "F5",
            Act::Transfer(JobKind::Copy, false),
        );
        item(
            ui,
            true,
            "Copy with options…",
            "Shift+F5",
            Act::Transfer(JobKind::Copy, true),
        );
        item(
            ui,
            true,
            "Move to other pane…",
            "F6",
            Act::Transfer(JobKind::Move, false),
        );
        ui.separator();
        item(ui, one, "Rename…", "F2", Act::Rename);
        item(ui, true, "Delete…", "Del", Act::Delete);
        ui.separator();
        if features.public_link {
            item(ui, one, "Get public link", "", Act::Link);
        }
        item(ui, one, "Details", "", Act::Details);
    });
}

fn places(ui: &mut Ui, s: &State, todo: &mut Option<Act>) {
    let t = Tokens::of(ui);
    let (remotes, local) = (&s.places.remotes, &s.places.local);
    let (mut add, mut ask) = (false, false);
    ScrollArea::vertical()
        .id_salt("places")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            Frame::new()
                .inner_margin(Margin::symmetric(14, 4))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let head = |ui: &mut Ui, text: &str| {
                        ui.add_space(8.0);
                        ui.label(RichText::new(text).font(semibold(13.0)).color(t.muted));
                    };
                    let mut place = |ui: &mut Ui, glyph: &str, name: &str, at: Location| {
                        let b = Button::new(format!("{glyph}   {name}"))
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::NONE)
                            .right_text("")
                            .min_size(egui::vec2(ui.available_width(), 34.0));
                        let r = ui.add(b);
                        drop_target(ui, r.rect, || Some(at.clone()));
                        if r.clicked() {
                            *todo = Some(Act::Open(Some(at)));
                        }
                    };
                    head(ui, "Remotes");
                    for r in remotes {
                        place(
                            ui,
                            remote_icon(s, &r.name),
                            &r.name,
                            Location::remote(&r.name),
                        );
                    }
                    if let Some(e) = &s.places.error {
                        ui.label(RichText::new(sentence(e)).color(t.danger));
                    } else if remotes.is_empty() && s.places.loaded {
                        ui.label("Add your cloud storage to browse it here.");
                        ui.add_space(4.0);
                        add = primary_button(ui, "Add a remote").clicked();
                    }
                    head(ui, "This computer");
                    for l in local {
                        place(ui, icon::DESKTOP, &l.display(), l.clone());
                    }
                    if let Some(name) = s.drives_to_ask_for() {
                        head(ui, "The computer you sit at");
                        let text = format!("{}   Use the drives of {name}…", icon::LAPTOP);
                        ask = ui.button(text).clicked();
                    }
                });
        });
    if add {
        *todo = Some(Act::AddRemote);
    }
    if ask {
        *todo = Some(Act::Drives);
    }
}

fn middle(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.add_space(ui.available_height() * 0.3);
    ui.vertical_centered(|ui| {
        ui.set_max_width(380.0);
        add(ui);
    });
}

/// Floats over the end of the list: what is in it, or what can be done with the selection.
fn pill(ui: &Ui, s: &State, side: Side, pane: Rect, todo: &mut Option<Act>) {
    let t = Tokens::of(ui);
    let tab = s.pane(side).tab();
    if tab.at.is_none() || tab.shown.is_empty() && tab.listing != Listing::Ready {
        return;
    }
    let items = tab.selection();
    let other = s.pane(side.other()).tab();
    let act = s.active == side && !items.is_empty();
    let free = tab.about.and_then(|a| a.free);
    egui::Area::new(ui.scope_id().with(("pill", side as usize)))
        .order(egui::Order::Middle)
        .fixed_pos(pane.center_bottom() - vec2(0.0, 10.0))
        .pivot(Align2::CENTER_BOTTOM)
        .constrain_to(pane)
        .movable(false)
        .show(ui.ctx(), |ui| {
            ui.set_max_width(pane.width() - 40.0);
            Frame::new()
                .fill(t.raised)
                .stroke((1.0, t.line))
                .corner_radius(18)
                .inner_margin(Margin::symmetric(14, 3))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.set_height(26.0);
                        ui.spacing_mut().button_padding = vec2(9.0, 3.0);
                        ui.spacing_mut().interact_size.y = 24.0;
                        let small =
                            |text: String| RichText::new(text).font(regular(12.5)).color(t.muted);
                        ui.label(small(tab.summary()));
                        if let Some(free) = free.filter(|_| !act) {
                            ui.label(small("·".into()));
                            ui.label(small(format!("{} free", format::size(free))));
                        }
                        if !act {
                            return;
                        }
                        if let Some(to) = &other.at {
                            let arrow = if side == Side::Left {
                                icon::ARROW_RIGHT
                            } else {
                                icon::ARROW_LEFT
                            };
                            let text = format!("Copy to {}  {arrow}", short(to.name(), 12));
                            if primary_button(ui, &text).clicked() {
                                *todo = Some(Act::Transfer(JobKind::Copy, false));
                            }
                            if ui.button("Move").clicked() {
                                *todo = Some(Act::Transfer(JobKind::Move, false));
                            }
                        }
                        ui.spacing_mut().item_spacing.x = 2.0;
                        if icon_button(ui, icon::TRASH, "Delete selected (Del)").clicked() {
                            *todo = Some(Act::Delete);
                        }
                        if tab.features.public_link
                            && items.len() == 1
                            && icon_button(ui, icon::LINK_SIMPLE, "Get public link").clicked()
                        {
                            *todo = Some(Act::Link);
                        }
                    });
                });
        });
}

/// Files dragged between panes, or in from the desktop.
fn drops(ui: &Ui, s: &mut State, panes: [(Side, Rect); 2]) {
    let ctx = ui.ctx();
    let t = Tokens::of(ui);
    let pointer = ctx.pointer_latest_pos();
    let under = panes
        .into_iter()
        .find(|(_, r)| pointer.is_some_and(|p| r.contains(p)));
    // Files that are still on their way from another computer were dropped there, too.
    s.aimed = under.map(|(side, _)| side);

    let files = ctx.input(|i| {
        let files = i.raw.dropped_files.iter();
        files.map(|f| f.path().to_path_buf()).collect::<Vec<_>>()
    });
    if !files.is_empty() {
        // Always asks first, because not every system reports where the files were dropped.
        let side = under.map_or(s.active, |(side, _)| side);
        s.active = side;
        return s.dropped(side, files);
    }

    let folder = ctx.data_mut(|d| {
        let folder = d.get_temp::<Under>(under_id());
        d.remove::<Under>(under_id());
        folder
    });
    let Some(drag) = DragAndDrop::payload::<Dragged>(ctx) else {
        // Esc, for example.
        if carry::is_carried(ctx) {
            carry::release(ctx, None);
        }
        let outside = ctx.input(|i| !i.raw.hovered_files.is_empty());
        let pane = under.unwrap_or(panes[s.active as usize]).1;
        return carry::mark(ctx, t, outside.then_some(pane));
    };
    let from = drag.0;
    // A folder under the pointer, or else the one that the whole pane shows.
    let to = folder.or_else(|| {
        let (side, rect) = under?;
        Some(Under(s.pane(side).tab().at.clone()?, rect))
    });
    let keys = ctx.input(|i| i.modifiers);
    let spec = to.as_ref().and_then(|to| s.drag_to(from, &to.0, keys));
    let place = to.map(|Under(_, rect)| rect).filter(|_| spec.is_some());
    carry::mark(ctx, t, place);
    if let Some(p) = pointer {
        let n = s.pane(from).tab().selection().len();
        let (verb, text) = match &spec {
            Some(spec) if spec.kind == JobKind::Move => {
                (Verb::Move, format!("Move to {}", spec.to.name()))
            }
            Some(spec) => (Verb::Copy, format!("Copy to {}", spec.to.name())),
            None => (Verb::Nothing, format::count(n, "item")),
        };
        carry::show(ctx, t, p, n, verb, text);
    }
    if !ctx.input(|i| i.pointer.any_released()) {
        return;
    }
    carry::release(ctx, place);
    if let Some(spec) = spec {
        DragAndDrop::clear_payload(ctx);
        s.active = from;
        // Asks only if something would be replaced.
        s.check(spec, Start::default());
    }
}
