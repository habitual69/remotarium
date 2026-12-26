//! Fields for a remote, a folder or a file, which are chosen from lists or typed.
use super::{
    glass,
    option_form::{dropdown, error_text},
};
use crate::{
    folders::Folders,
    screens::shell::line,
    state::sentence,
    theme::{CONTROL, EDGE, FIELD, Tokens, regular, semibold},
};
use eframe::egui::{
    self, Color32, Id, Key, Label, Modifiers, Popup, PopupCloseBehavior, Rect, Response, RichText,
    ScrollArea, Sense, TextEdit, Ui, pos2, vec2,
};
use egui_phosphor::regular as icon;
use rt_core::location::Location;
use rt_forms::{Part, parts_of, write_parts};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Want {
    Folder,
    /// Files too.
    Any,
}

/// How a place is written in a field.
pub fn written(at: &Location) -> String {
    match at.is_local() {
        true => at.display(),
        false => at.full(),
    }
}

/// What the list of a field shows.
#[derive(Debug, Clone, Default, PartialEq)]
struct Look {
    open: bool,
    /// For this text.
    text: String,
    /// `None` for all remotes and drives.
    at: Option<Location>,
    /// Lower case. Only names with it are shown.
    part: String,
    /// The line that Enter chooses.
    marked: Option<usize>,
}

impl Look {
    /// For a text that is complete.
    fn whole(text: &str) -> Self {
        Self {
            text: text.into(),
            at: Location::parse(text),
            ..Self::default()
        }
    }
    /// For a text while it is typed: the names in its folder that fit so far.
    fn typed(text: &str) -> Self {
        let mut look = Self::whole(text);
        let done = text.ends_with(['/', '\\', ':']);
        match &look.at {
            None => look.part = text.trim().to_lowercase(),
            Some(at) if !done && !at.is_root() => {
                let name = at.path.rsplit('/').next().unwrap_or_default();
                look.part = name.to_lowercase();
                look.at = at.parent();
            }
            Some(_) => {}
        }
        look
    }
}

/// One line of the list.
struct Item {
    /// Above it, if it is the first of its kind.
    head: Option<&'static str>,
    glyph: &'static str,
    name: String,
    at: Location,
    is_dir: bool,
}

fn items(look: &Look, want: Want, from: &Folders) -> Vec<Item> {
    let fits = |name: &str| look.part.is_empty() || name.to_lowercase().contains(&look.part);
    let mut all = vec![];
    if let Some(at) = &look.at {
        let Some(Ok(names)) = from.get(at) else {
            return all;
        };
        for (name, is_dir) in names {
            if (*is_dir || want == Want::Any) && fits(name) {
                all.push(Item {
                    head: None,
                    glyph: if *is_dir { icon::FOLDER } else { icon::FILE },
                    name: name.clone(),
                    at: at.join(name),
                    is_dir: *is_dir,
                });
            }
        }
        return all;
    }
    let open = from.open.iter().map(|l| (icon::FOLDER_OPEN, l.clone()));
    let remotes = from.remotes.iter().map(|r| Location::remote(&r.name));
    let remotes = remotes.map(|l| (icon::CLOUD, l));
    let local = from.local.iter().map(|l| (icon::HARD_DRIVES, l.clone()));
    let groups: [(_, Vec<_>); 3] = [
        ("Open in Files", open.collect()),
        ("Remotes", remotes.collect()),
        ("This computer", local.collect()),
    ];
    for (head, places) in groups {
        let mut head = Some(head);
        for (glyph, at) in places {
            let name = written(&at);
            if fits(&name) {
                all.push(Item {
                    head: head.take(),
                    glyph,
                    name,
                    at,
                    is_dir: true,
                });
            }
        }
    }
    all
}

fn pressed(ui: &Ui, key: Key) -> bool {
    ui.input_mut(|i| i.consume_key(Modifiers::NONE, key))
}

/// A text field, and below it what there is to choose.
pub fn place(ui: &mut Ui, id: &str, value: &mut String, want: Want, from: &Folders) -> Response {
    ui.push_id(id, |ui| field(ui, value, want, from)).inner
}

fn field(ui: &mut Ui, value: &mut String, want: Want, from: &Folders) -> Response {
    let t = Tokens::of(ui);
    let id = ui.scope_id().with("place");
    let (edit, list) = (id.with("edit"), id.with("list"));
    let mut look: Look = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    if look.text != *value {
        let open = look.open;
        look = Look::whole(value);
        look.open = open;
    }
    let all = match look.open {
        true => items(&look, want, from),
        false => vec![],
    };
    // Typed to the end, or something new: then the list would only cover the next field.
    if look.open
        && !look.part.is_empty()
        && let Some(at) = &look.at
        && matches!(from.get(at), Some(Ok(_)))
    {
        let whole = Location::parse(value);
        match &all[..] {
            [] => look.open = false,
            [one] if Some(&one.at) == whole.as_ref() => {
                look = Look {
                    at: match one.is_dir {
                        true => whole,
                        false => one.at.parent(),
                    },
                    text: value.clone(),
                    ..Look::default()
                };
            }
            _ => {}
        }
    }
    // The keys go to the list, before the text field gets them.
    let mut chosen = None;
    let mut moved = false;
    if ui.memory(|m| m.has_focus(edit)) {
        if pressed(ui, Key::ArrowDown) {
            moved = look.open;
            look.marked = match look.marked {
                _ if !look.open || all.is_empty() => None,
                None => Some(0),
                Some(i) => Some((i + 1).min(all.len() - 1)),
            };
            show(&mut look, from);
        }
        if look.open && pressed(ui, Key::ArrowUp) {
            moved = true;
            look.marked = look.marked.and_then(|i| i.checked_sub(1));
        }
        if look.open && pressed(ui, Key::Enter) {
            match look.marked.filter(|i| *i < all.len()) {
                Some(i) => chosen = Some(i),
                None => look.open = false,
            }
        }
    }
    if look.open && pressed(ui, Key::Escape) {
        look.open = false;
    }

    let mut margin = FIELD;
    margin.right += 26;
    let r = ui.add(
        TextEdit::singleline(value)
            .id(edit)
            .hint_text("Choose, or type")
            .desired_width(f32::INFINITY)
            .margin(margin),
    );
    let at = pos2(r.rect.right() - 19.0, r.rect.center().y);
    let caret = Rect::from_center_size(at, vec2(30.0, r.rect.height() - 4.0));
    let caret = ui.interact(caret, id.with("caret"), Sense::click());
    caret.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Show places"));
    let color = if caret.hovered() { t.text } else { t.muted };
    let middle = egui::Align2::CENTER_CENTER;
    ui.painter()
        .text(at, middle, icon::CARET_DOWN, regular(14.0), color);

    if r.changed() {
        look = Look::typed(value);
        look.open = true;
    }
    let was_open = look.open;
    if look.open && chosen.is_none() {
        let popup = Popup::from_response(&r)
            .id(list)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .gap(4.0)
            .width(r.rect.width().max(320.0));
        let mut open = true;
        let act = popup.open_bool(&mut open).show(|ui| {
            ui.set_width(r.rect.width().max(320.0) - 14.0);
            body(ui, &look, &all, moved, want, from)
        });
        look.open = open;
        match act.map(|a| a.inner) {
            None | Some(Act::Nothing) => {}
            Some(Act::Choose(i)) => chosen = Some(i),
            Some(Act::Go(at)) => {
                if let Some(at) = &at {
                    *value = written(at);
                }
                look = Look {
                    open: true,
                    text: value.clone(),
                    at,
                    ..Look::default()
                };
                back(ui, edit, value);
            }
            Some(Act::Read(at)) => from.read(&at),
            Some(Act::Done) => look.open = false,
        }
    }
    if let Some(item) = chosen.and_then(|i| all.get(i)) {
        *value = written(&item.at);
        look = Look {
            // A file is the end, but a folder may have the right one in it.
            open: item.is_dir,
            text: value.clone(),
            at: match item.is_dir {
                true => Some(item.at.clone()),
                false => item.at.parent(),
            },
            ..Look::default()
        };
        back(ui, edit, value);
    }
    if caret.clicked() {
        look.open = !was_open;
        if look.open {
            show(&mut look, from);
            r.request_focus();
        }
    } else if r.clicked() && !look.open {
        show(&mut look, from);
    }
    // Tab leads to the next field.
    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Tab)) {
        look.open = false;
    }
    look.text.clone_from(value);
    if from.is_waiting() {
        ui.ctx().request_repaint();
    }
    ui.data_mut(|d| d.insert_temp(id, look));
    r
}

fn show(look: &mut Look, from: &Folders) {
    if !look.open {
        // Everything in the folder, and not only what fits.
        look.part.clear();
        if let Some(at) = &look.at {
            from.look(at);
        }
    }
    look.open = true;
}

/// Goes on in the text field, behind what is there.
fn back(ui: &Ui, edit: Id, value: &str) {
    ui.memory_mut(|m| m.request_focus(edit));
    let mut state = TextEdit::load_state(ui.ctx(), edit).unwrap_or_default();
    let end = egui::text::CCursor::new(value.chars().count());
    let range = egui::text::CCursorRange::one(end);
    state.cursor.set_char_range(Some(range));
    state.store(ui.ctx(), edit);
}

enum Act {
    Nothing,
    Choose(usize),
    /// Lists another folder.
    Go(Option<Location>),
    Read(Location),
    Done,
}

const ROW: f32 = 32.0;

fn body(ui: &mut Ui, look: &Look, all: &[Item], moved: bool, want: Want, from: &Folders) -> Act {
    let t = Tokens::of(ui);
    let mut act = Act::Nothing;
    if let Some(at) = &look.at {
        act = path(ui, at);
        ui.add_space(4.0);
        match from.get(at) {
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Loading…");
                });
                return act;
            }
            Some(Err(e)) => {
                error_text(ui, &sentence(e));
                if ui.button("Try again").clicked() {
                    return Act::Read(at.clone());
                }
                return act;
            }
            Some(Ok(_)) => {}
        }
    }
    if all.is_empty() {
        let text = match (&look.at, look.part.is_empty(), want) {
            (None, true, _) => "There is no remote yet. A path on this computer can be typed.",
            (None, false, _) => {
                "No remote or drive is called like this. It is used as you typed it."
            }
            (_, true, Want::Folder) => "There are no folders in here.",
            (_, true, Want::Any) => "This folder is empty.",
            (_, false, _) => "Nothing in here is called like this.",
        };
        ui.add(Label::new(RichText::new(text).font(regular(13.0)).color(t.muted)).wrap());
        return act;
    }
    // Headings are lines too, so that all are of one height and only the visible ones are drawn.
    let mut lines = vec![];
    for (i, item) in all.iter().enumerate() {
        lines.extend(item.head.map(Err));
        lines.push(Ok(i));
    }
    let most = ROW * 8.5;
    let mut area = ScrollArea::vertical()
        .id_salt(("places", &look.at))
        .max_height(most)
        // The list remembers how high it was, perhaps with much less in it.
        .min_scrolled_height(most.min(lines.len() as f32 * ROW))
        .auto_shrink([false, true]);
    if moved {
        let line = lines
            .iter()
            .position(|l| *l == Ok(look.marked.unwrap_or(0)));
        let top = line.unwrap_or(0) as f32 * ROW - ROW * 4.0;
        area = area.vertical_scroll_offset(top.max(0.0));
    }
    ui.spacing_mut().item_spacing.y = 0.0;
    area.show_rows(ui, ROW, lines.len(), |ui, range| {
        for l in &lines[range] {
            match l {
                Err(head) => {
                    let size = vec2(ui.available_width(), ROW);
                    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                    let mut rect = rect.shrink2(vec2(8.0, 0.0));
                    rect.min.y += 6.0;
                    line(ui, rect, head, semibold(12.0), t.muted);
                }
                Ok(i) => {
                    if entry(ui, &all[*i], look.marked == Some(*i)) {
                        act = Act::Choose(*i);
                    }
                }
            }
        }
    });
    act
}

/// Where the list is. Each part leads there.
fn path(ui: &mut Ui, at: &Location) -> Act {
    let t = Tokens::of(ui);
    let mut act = Act::Nothing;
    ui.horizontal(|ui| {
        ui.spacing_mut().interact_size.y = 26.0;
        ui.spacing_mut().item_spacing.x = 4.0;
        if glass::round_button(ui, icon::CARET_LEFT, 26.0, "All remotes and drives").clicked() {
            act = Act::Go(None);
        }
        let mut parts = vec![at.clone()];
        while let Some(up) = parts.last().and_then(Location::parent) {
            parts.push(up);
        }
        parts.reverse();
        let from_right = egui::Layout::right_to_left(egui::Align::Center);
        ui.with_layout(from_right, |ui| {
            if ui.button("Use this folder").clicked() {
                act = Act::Done;
            }
            let rest = egui::Layout::left_to_right(egui::Align::Center);
            ui.with_layout(rest, |ui| {
                // The last ones matter most.
                let first = parts.len().saturating_sub(3);
                if first > 0 {
                    ui.label("…");
                }
                for (i, part) in parts.iter().enumerate().skip(first) {
                    if i > first {
                        ui.label(RichText::new(icon::CARET_RIGHT).size(11.0).color(t.muted));
                    }
                    let name = match part.path.rsplit('/').next() {
                        Some("") | None => written(part),
                        Some(name) => name.to_owned(),
                    };
                    let last = i + 1 == parts.len();
                    let font = if last { semibold(13.0) } else { regular(13.0) };
                    let link = Label::new(RichText::new(name).font(font));
                    let link = link.truncate().sense(Sense::click());
                    if ui.add(link).clicked() {
                        act = Act::Go(Some(part.clone()));
                    }
                }
            });
        });
    });
    act
}

fn entry(ui: &mut Ui, item: &Item, marked: bool) -> bool {
    let t = Tokens::of(ui);
    let size = vec2(ui.available_width() - 4.0, ROW);
    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, marked, &item.name));
    let fill = match (marked, r.hovered()) {
        (true, _) => t.selection,
        (_, true) => t.raised,
        _ => Color32::TRANSPARENT,
    };
    let p = ui.painter();
    p.rect_filled(rect.shrink2(vec2(0.0, 1.0)), EDGE.min(9), fill);
    let middle = egui::Align2::CENTER_CENTER;
    let at = pos2(rect.left() + 18.0, rect.center().y);
    let color = if item.is_dir { t.accent } else { t.muted };
    p.text(at, middle, item.glyph, regular(16.0), color);
    let mut room = rect;
    room.min.x += 34.0;
    room.max.x -= 26.0;
    if item.is_dir {
        let at = pos2(rect.right() - 14.0, rect.center().y);
        p.text(at, middle, icon::CARET_RIGHT, regular(12.0), t.muted);
    }
    line(ui, room, &item.name, regular(13.5), t.text);
    r.clicked()
}

/// How rclone may use a folder that is one of several.
const MODES: [(&str, &str); 4] = [
    ("", "Read and write"),
    ("ro", "Read only"),
    ("nc", "No new files"),
    ("writeback", "Also save here what is read"),
];

/// Several folders in one value, below each other. Each has a name, or a way to use it.
pub fn several(ui: &mut Ui, id: &str, value: &mut String, named: bool, from: &Folders) -> Response {
    ui.push_id(id, |ui| {
        let t = Tokens::of(ui);
        let key = ui.scope_id().with("parts");
        // Kept as they are on screen, also the empty ones, as long as they mean the same.
        let kept: Option<Vec<Part>> = ui.data(|d| d.get_temp(key));
        let kept = kept.filter(|k| write_parts(k, named) == *value);
        let mut parts = kept.unwrap_or_else(|| parts_of(value, named));
        if parts.is_empty() {
            parts.push(Part::default());
        }
        let many = parts.len() > 1;
        let mut gone = None;
        let mut first: Option<Response> = None;
        for (i, part) in parts.iter_mut().enumerate() {
            ui.push_id(i, |ui| {
                ui.horizontal(|ui| {
                    let end = if many { 38.0 } else { 0.0 };
                    let size = vec2(ui.available_width() - end, CONTROL);
                    let field = |ui: &mut Ui| place(ui, "at", &mut part.place, Want::Folder, from);
                    let r = ui.allocate_ui(size, field).inner;
                    first.get_or_insert(r);
                    if many && glass::round_button(ui, icon::X, 30.0, "Remove").clicked() {
                        gone = Some(i);
                    }
                });
                ui.horizontal(|ui| {
                    let label = if named { "Shown as" } else { "Allowed" };
                    let label = RichText::new(label).font(regular(13.0));
                    let label = ui.label(label.color(t.muted));
                    if named {
                        let hint = Part {
                            name: String::new(),
                            ..part.clone()
                        };
                        let hint = hint.called().to_owned();
                        super::option_form::input(ui, &mut part.name, &hint, false)
                            .labelled_by(label.id);
                        return;
                    }
                    let now = MODES.iter().find(|(m, _)| *m == part.mode);
                    let list = dropdown("mode", now.map_or("", |(_, text)| *text));
                    let list = list.width(ui.available_width()).show_ui(ui, |ui| {
                        for (mode, text) in MODES {
                            if ui.selectable_label(mode == part.mode, text).clicked() {
                                part.mode = mode.into();
                            }
                        }
                    });
                    list.response.labelled_by(label.id);
                });
                ui.add_space(8.0);
            });
        }
        if let Some(i) = gone {
            parts.remove(i);
        }
        if ui
            .button(format!("{}  Add another folder", icon::PLUS))
            .clicked()
        {
            parts.push(Part::default());
        }
        *value = write_parts(&parts, named);
        ui.data_mut(|d| d.insert_temp(key, parts));
        first.expect("there is always one")
    })
    .inner
}

/// A folder, and the name of a file that will be in it.
pub fn new_file(ui: &mut Ui, id: &str, value: &mut String, from: &Folders) -> Response {
    ui.push_id(id, |ui| {
        let key = ui.scope_id().with("folder");
        let kept: Option<String> = ui.data(|d| d.get_temp(key));
        // As typed, as long as it still means the same.
        let (mut folder, mut name) = split(value);
        if let Some(kept) = kept.filter(|k| join(k, &name) == *value) {
            folder = kept;
        }
        let r = field(ui, &mut folder, Want::Folder, from);
        ui.add_space(8.0);
        let label = ui.label(RichText::new("Name of the file").font(semibold(13.5)));
        super::option_form::input(ui, &mut name, "notes.txt", false).labelled_by(label.id);
        *value = join(&folder, &name);
        ui.data_mut(|d| d.insert_temp(key, folder));
        r
    })
    .inner
}

/// The folder and the name in it.
fn split(value: &str) -> (String, String) {
    let is_local = Location::parse(value).is_some_and(|l| l.is_local());
    let ends = |c| c == '/' || c == ':' || (is_local && c == '\\');
    let i = value.rfind(ends).map_or(0, |i| i + 1);
    let (folder, name) = value.split_at(i);
    let short = folder.trim_end_matches(['/', '\\']);
    // `/` and `C:\` are nothing without their end.
    let folder = match short.is_empty() || short.ends_with(':') {
        true => folder,
        false => short,
    };
    (folder.into(), name.into())
}

fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() || folder.ends_with(['/', '\\', ':']) {
        return format!("{folder}{name}");
    }
    let is_local = Location::parse(folder).is_some_and(|l| l.is_local());
    let between = if is_local && cfg!(windows) { '\\' } else { '/' };
    format!("{folder}{between}{name}")
}

/// A list of remotes. `kind` leaves only those of one type, and `end` follows the name.
pub fn remote(
    ui: &mut Ui,
    id: &str,
    value: &mut String,
    kind: Option<&str>,
    end: &str,
    from: &Folders,
) -> Response {
    let fits = |k: &str| kind.is_none_or(|w| w == k);
    let all = from.remotes.iter().filter(|r| fits(&r.kind));
    let all: Vec<_> = all
        .map(|r| (format!("{}{end}", r.name), r.kind.clone()))
        .collect();
    let none = match (all.is_empty(), kind) {
        (true, Some("crypt")) => "There is no encrypted remote",
        (true, _) => "There is no remote yet",
        _ => "Choose…",
    };
    pick(ui, id, value, &all, none)
}

/// A list of values, with a word about each.
pub fn pick(
    ui: &mut Ui,
    id: &str,
    value: &mut String,
    all: &[(String, String)],
    none: &str,
) -> Response {
    let t = Tokens::of(ui);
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
            if ui.selectable_label(value.is_empty(), none).clicked() {
                new = Some(String::new());
            }
            for (v, about) in all {
                let about = RichText::new(about).font(regular(12.0)).color(t.muted);
                let one = egui::Button::selectable(v == value, v.as_str());
                if ui.add(one.right_text(about).truncate()).clicked() {
                    new = Some(v.clone());
                }
            }
        })
        .response;
    if let Some(v) = new {
        *value = v;
    }
    r
}

/// A text field with some values to choose from.
pub fn suggest(
    ui: &mut Ui,
    id: &str,
    value: &mut String,
    hint: &str,
    all: &[(String, String)],
) -> Response {
    if all.is_empty() {
        let field = |ui: &mut Ui| super::option_form::input(ui, value, hint, false);
        return ui.push_id(id, field).inner;
    }
    ui.push_id(id, |ui| {
        ui.horizontal(|ui| {
            let size = vec2((ui.available_width() - 104.0).max(80.0), CONTROL);
            let field = |ui: &mut Ui| super::option_form::input(ui, value, hint, false);
            let r = ui.allocate_ui(size, field).inner;
            ui.menu_button("Choose", |ui| {
                for (v, about) in all {
                    if ui.button(v).on_hover_text(about).clicked() {
                        value.clone_from(v);
                    }
                }
            });
            r
        })
        .inner
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_lists_the_folder_so_far() {
        let look = |t: &str| {
            let l = Look::typed(t);
            (l.at.map(|a| written(&a)), l.part)
        };
        let at = |t: &str| Some(t.to_owned());
        assert_eq!(look(""), (None, String::new()));
        assert_eq!(look("Gdr"), (None, "gdr".into()));
        assert_eq!(look("gdrive:"), (at("gdrive:"), String::new()));
        assert_eq!(look("gdrive:Pho"), (at("gdrive:"), "pho".into()));
        assert_eq!(look("gdrive:Photos/"), (at("gdrive:Photos"), String::new()));
        assert_eq!(look("gdrive:a/b"), (at("gdrive:a"), "b".into()));
        // Made up on the spot, which only rclone understands.
        assert_eq!(look(":s3").0, None);
        if cfg!(windows) {
            assert_eq!(look("D:"), (at("D:\\"), String::new()));
            assert_eq!(look("D:\\Back"), (at("D:\\"), "back".into()));
        }
    }

    #[test]
    fn a_new_file_is_a_folder_and_a_name() {
        let mut all = vec![
            ("gdrive:", "a.txt", "gdrive:a.txt"),
            ("gdrive:b/c", "a.txt", "gdrive:b/c/a.txt"),
            ("gdrive:b", "", "gdrive:b/"),
            ("", "", ""),
        ];
        if cfg!(windows) {
            all.push(("D:\\", "a", "D:\\a"));
            all.push(("D:\\b", "a", "D:\\b\\a"));
        }
        for (folder, name, whole) in all {
            assert_eq!(join(folder, name), whole);
            assert_eq!(split(whole), (folder.to_owned(), name.to_owned()));
        }
    }
}
