//! Two-pane file browser.
use super::shell::{icon_button, primary_button};
use crate::{
    dialogs::Dialog,
    pane::{Listing, Side},
    state::{HIDDEN_KEY, Screen, State, advice, sentence},
    theme::{RADIUS, ROW, Tokens, regular, semibold},
    transfers::Start,
    widgets::{
        file_table::{self, Dragged, Under, drop_target, under_id},
        option_form::input,
    },
};
use eframe::egui::{
    self, Align, Button, CentralPanel, Color32, DragAndDrop, FocusDirection, Frame, Id, Key,
    Layout, Margin, Modifiers, Panel, Rect, RichText, ScrollArea, Stroke, Ui,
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
    Play,
    /// `true` for the selected folder, `false` for the open one.
    Mount(bool),
    Share(bool),
    Hidden(bool),
    Export,
}

pub fn show(ui: &mut Ui, s: &mut State) {
    let half = ui.available_width() / 2.0;
    let left = Panel::left("left_pane")
        .default_size(half)
        .min_size(320.0)
        .resizable(true)
        .frame(Frame::new())
        .show(ui, |ui| pane(ui, s, Side::Left))
        .response
        .rect;
    let right = CentralPanel::no_frame()
        .show(ui, |ui| pane(ui, s, Side::Right))
        .response
        .rect;
    if s.dialog.is_none() {
        drops(ui, s, [(Side::Left, left), (Side::Right, right)]);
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
        Act::Delete => s.ask_delete(side),
        Act::Rename => s.ask_name(side, true),
        Act::NewFolder => s.ask_name(side, false),
        Act::Link => s.public_link(side),
        Act::Details => s.details(side),
        Act::Play => s.play(side),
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
        Act::AddRemote => {
            s.screen = Screen::Remotes;
            s.add_remote();
        }
    }
}

/// Must run before anything is drawn, or Tab would already have moved the focus.
pub fn keyboard(ctx: &egui::Context, s: &mut State) {
    if s.dialog.is_some() || s.palette.is_some() {
        return;
    }
    // Typing in a box, or walking through buttons with Tab, is left alone.
    if ctx.memory(|m| m.focused().is_some()) || ctx.any_popup_open() {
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
    let t = Tokens::of(ui);
    let mut todo = None;
    let top = ui.max_rect();
    if s.active == side {
        ui.painter()
            .hline(top.x_range(), top.top() + 1.0, Stroke::new(2.0, t.accent));
    }
    if ui.input(|i| {
        i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| top.contains(p))
    }) && s.dialog.is_none()
        && !ui.ctx().any_popup_open()
    {
        s.active = side;
    }
    ui.push_id(side as usize, |ui| {
        Panel::bottom("footer")
            .exact_size(50.0)
            .resizable(false)
            .frame(Frame::new().inner_margin(Margin::symmetric(14, 0)))
            .show(ui, |ui| footer(ui, s, side, &mut todo));
        CentralPanel::no_frame().show(ui, |ui| {
            ui.add_space(10.0);
            Frame::new()
                .inner_margin(Margin::symmetric(10, 0))
                .show(ui, |ui| {
                    tabs(ui, s, side, &mut todo);
                    header(ui, s, side, &mut todo);
                    filter(ui, s, side);
                });
            ui.add_space(6.0);
            content(ui, s, side, &mut todo);
        });
    });
    if let Some(what) = todo {
        act(s, side, what);
    }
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
                let fill = if on { t.selection } else { t.panel };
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

fn header(ui: &mut Ui, s: &mut State, side: Side, todo: &mut Option<Act>) {
    let t = Tokens::of(ui);
    let at = s.pane(side).tab().at.clone();
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let dots = Button::new(
                RichText::new(icon::DOTS_THREE_VERTICAL)
                    .size(17.0)
                    .color(t.muted),
            )
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::NONE);
            let (more, _) = egui::containers::menu::MenuButton::from_button(dots).ui(ui, |ui| {
                if ui.button("New tab").clicked() {
                    *todo = Some(Act::NewTab);
                }
                let mut on = s.pane(side).tab().show_hidden;
                if ui.checkbox(&mut on, "Show hidden files").changed() {
                    *todo = Some(Act::Hidden(on));
                    ui.close();
                }
                let Some(at) = &at else { return };
                if s.is_drive(at) {
                    let mut on = at.is_shared_with_me();
                    if ui.checkbox(&mut on, "Shared with me").changed() {
                        *todo = Some(Act::Open(Some(at.shared_with_me(on))));
                        ui.close();
                    }
                }
                ui.separator();
                if ui.button("Sync this folder to the other pane…").clicked() {
                    *todo = Some(Act::Sync);
                }
                if ui.button("Keep both panes the same…").clicked() {
                    *todo = Some(Act::TwoWay);
                }
                if ui.button("Compare with the other pane").clicked() {
                    *todo = Some(Act::Compare);
                }
                ui.separator();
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
            more.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, "More actions")
            });
            if at.is_some() {
                if icon_button(ui, icon::MAGNIFYING_GLASS, "Filter this folder (Ctrl+F)").clicked()
                {
                    let tab = s.pane_mut(side).tab_mut();
                    tab.filter_open = !tab.filter_open;
                    if !tab.filter_open {
                        tab.filter.clear();
                        tab.arrange();
                    }
                }
                if icon_button(ui, icon::FOLDER_PLUS, "New folder (F7)").clicked() {
                    *todo = Some(Act::NewFolder);
                }
                if s.pane(side).tab().listing == Listing::Loading {
                    ui.add_sized([30.0, 20.0], egui::Spinner::new());
                } else if icon_button(ui, icon::ARROW_CLOCKWISE, "Refresh (Ctrl+R)").clicked() {
                    *todo = Some(Act::Refresh);
                }
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                if s.pane(side).tab().can_go_back()
                    && icon_button(ui, icon::ARROW_LEFT, "Back (Alt+Left)").clicked()
                {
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

fn place_menu(ui: &mut Ui, s: &State, at: Option<&Location>, todo: &mut Option<Act>) {
    let shared = at.is_some_and(Location::is_shared_with_me);
    let (glyph, name) = match at {
        None => (icon::SQUARES_FOUR, "Places"),
        Some(l) if l.is_local() => (icon::DESKTOP, l.root_name()),
        Some(l) => (icon::CLOUD, l.root_name()),
    };
    let note = if shared { ", shared with me" } else { "" };
    let text = format!("{glyph}  {name}{note}  {}", icon::CARET_DOWN);
    let button = ui.menu_button(RichText::new(text).font(semibold(14.0)), |ui| {
        ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
            for r in &s.places.remotes {
                if ui.button(format!("{}  {}", icon::CLOUD, r.name)).clicked() {
                    *todo = Some(Act::Open(Some(Location::remote(&r.name))));
                }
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
    drop_target(ui, button.response.rect, || {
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
            let b = Button::new(RichText::new(name).color(color))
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
            return middle(ui, |ui| {
                ui.label(RichText::new("This folder could not be opened").font(semibold(16.0)));
                let text = advice(&e).map_or_else(|| sentence(&e), str::to_owned);
                ui.label(RichText::new(text).color(t.muted));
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
        let text = match (&tab.listing, tab.rows.is_empty()) {
            (Listing::Loading, _) => "Opening…",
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
        } else if one && streams::is_media(&items[0].name) {
            item(ui, true, "Play", "Enter", Act::Play);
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
    let mut add = false;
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
                        place(ui, icon::CLOUD, &r.name, Location::remote(&r.name));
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
                });
        });
    if add {
        *todo = Some(Act::AddRemote);
    }
}

fn middle(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.add_space(ui.available_height() * 0.3);
    ui.vertical_centered(|ui| {
        ui.set_max_width(380.0);
        add(ui);
    });
}

fn footer(ui: &mut Ui, s: &State, side: Side, todo: &mut Option<Act>) {
    let t = Tokens::of(ui);
    let tab = s.pane(side).tab();
    if tab.at.is_none() {
        return;
    }
    let items = tab.selection();
    let other = s.pane(side.other()).tab();
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if let Some(free) = tab.about.and_then(|a| a.free) {
            let text = format!("{} free", crate::format::size(free));
            ui.label(RichText::new(text).font(regular(13.0)).color(t.muted));
        }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            if s.active == side && !items.is_empty() {
                if let Some(to) = &other.at {
                    let mut name: String = to.name().chars().take(18).collect();
                    if name.len() < to.name().len() {
                        name.push('…');
                    }
                    let arrow = if side == Side::Left {
                        icon::ARROW_RIGHT
                    } else {
                        icon::ARROW_LEFT
                    };
                    if primary_button(ui, &format!("Copy to {name}  {arrow}")).clicked() {
                        *todo = Some(Act::Transfer(JobKind::Copy, false));
                    }
                    if ui.button("Move").clicked() {
                        *todo = Some(Act::Transfer(JobKind::Move, false));
                    }
                }
                if icon_button(ui, icon::TRASH, "Delete selected (Del)").clicked() {
                    *todo = Some(Act::Delete);
                }
                if tab.features.public_link
                    && items.len() == 1
                    && icon_button(ui, icon::LINK_SIMPLE, "Get public link").clicked()
                {
                    *todo = Some(Act::Link);
                }
            }
            ui.add(egui::Label::new(RichText::new(tab.summary()).color(t.muted)).truncate());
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
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::unique("drop")));
    let mark = |rect: Rect| {
        painter.rect_stroke(
            rect.shrink(1.0),
            RADIUS,
            (2.0, t.accent),
            egui::StrokeKind::Inside,
        );
    };

    let files = ctx.input(|i| {
        let files = i.raw.dropped_files.iter();
        files.map(|f| f.path().to_path_buf()).collect::<Vec<_>>()
    });
    if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
        mark(under.unwrap_or(panes[s.active as usize]).1);
    }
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
        return;
    };
    let from = drag.0;
    // A folder under the pointer, or else the one that the whole pane shows.
    let to = folder.or_else(|| {
        let (side, rect) = under?;
        Some(Under(s.pane(side).tab().at.clone()?, rect))
    });
    let keys = ctx.input(|i| i.modifiers);
    let spec = to.as_ref().and_then(|to| s.drag_to(from, &to.0, keys));
    if let Some(p) = pointer {
        let n = crate::format::count(s.pane(from).tab().selection().len(), "item");
        let text = match &spec {
            Some(spec) => {
                let verb = match spec.kind {
                    JobKind::Move => "Move",
                    _ => "Copy",
                };
                format!("{verb} {n} to {}", spec.to.name())
            }
            None => n,
        };
        let g = painter.layout_no_wrap(text, regular(13.0), t.text);
        let mut at = p + egui::vec2(14.0, 10.0);
        // Stay inside the window.
        at.x = at.x.min(ctx.content_rect().right() - g.size().x - 10.0);
        let back = Rect::from_min_size(at, g.size()).expand(6.0);
        painter.rect(
            back,
            RADIUS,
            t.raised,
            (1.0, t.line),
            egui::StrokeKind::Inside,
        );
        painter.galley(at, g, t.text);
    }
    let (Some(spec), Some(Under(_, rect))) = (spec, to) else {
        return;
    };
    mark(rect);
    if ctx.input(|i| i.pointer.any_released()) {
        DragAndDrop::clear_payload(ctx);
        s.active = from;
        // Asks only if something would be replaced.
        s.check(spec, Start::default());
    }
}
