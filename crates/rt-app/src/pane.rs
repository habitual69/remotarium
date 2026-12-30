//! One side of the file browser: its tabs, listing, sorting and selection. No drawing here.
use crate::format;
use rt_core::{
    files::Features,
    jobs::is_offline,
    location::Location,
    rc::types::{About, Entry},
    safety::Item,
};
use std::{cmp::Ordering, collections::HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    pub fn other(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Name,
    Size,
    Modified,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Listing {
    /// Remotes and drives to choose from.
    Places,
    Loading,
    Ready,
    Failed(String),
}

pub struct Row {
    pub entry: Entry,
    key: String,
    pub time: Option<i64>,
}

pub struct Tab {
    pub id: u64,
    pub at: Option<Location>,
    pub listing: Listing,
    /// It could not be read because there was no network, and not since.
    pub lost: bool,
    pub rows: Vec<Row>,
    /// Indexes into `rows`: filtered, then sorted.
    pub shown: Vec<usize>,
    pub sort: (Column, bool),
    pub filter: String,
    pub filter_open: bool,
    /// Whether names that start with a dot are shown.
    pub show_hidden: bool,
    /// How many are left out because of that.
    pub hidden: usize,
    pub selected: HashSet<String>,
    /// Position in `shown` that the keyboard moves from.
    pub cursor: Option<usize>,
    anchor: Option<usize>,
    /// Set when the cursor moved by keyboard and must be brought into view.
    pub reveal: bool,
    pub about: Option<About>,
    pub features: Features,
    back: Vec<Option<Location>>,
    /// Goes up with every request, so a late reply for an earlier folder is ignored.
    request: u64,
}

/// A request to send to rclone, and the ticket its reply must carry.
#[derive(Debug, Clone, PartialEq)]
pub struct Load {
    pub tab: u64,
    pub request: u64,
    pub at: Location,
    pub new_fs: bool,
}

impl Tab {
    pub fn new(id: u64) -> Self {
        Self {
            id,
            at: None,
            listing: Listing::Places,
            lost: false,
            rows: vec![],
            shown: vec![],
            sort: (Column::Name, true),
            filter: String::new(),
            filter_open: false,
            show_hidden: true,
            hidden: 0,
            selected: HashSet::new(),
            cursor: None,
            anchor: None,
            reveal: false,
            about: None,
            features: Features::default(),
            back: vec![],
            request: 0,
        }
    }

    pub fn title(&self) -> &str {
        self.at.as_ref().map_or("Places", Location::name)
    }

    #[must_use]
    pub fn open(&mut self, at: Option<Location>) -> Option<Load> {
        if at != self.at {
            self.back.push(self.at.clone());
        }
        self.go(at)
    }

    /// Makes the current folder the first one, for the folder opened at startup.
    pub fn forget_history(&mut self) {
        self.back.clear();
    }
    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }
    #[must_use]
    pub fn go_back(&mut self) -> Option<Load> {
        let at = self.back.pop()?;
        self.go(at)
    }

    /// To the parent folder, with the folder just left selected.
    #[must_use]
    pub fn go_up(&mut self) -> Option<Load> {
        let from = self.at.clone()?;
        let load = self.open(from.parent());
        self.selected.insert(from.name().to_owned());
        load
    }

    fn go(&mut self, at: Option<Location>) -> Option<Load> {
        let old_fs = self.at.as_ref().map(|a| a.fs.clone());
        self.at = at;
        self.lost = false;
        self.rows.clear();
        self.shown.clear();
        self.selected.clear();
        self.filter.clear();
        self.filter_open = false;
        (self.cursor, self.anchor) = (None, None);
        let new_fs = old_fs != self.at.as_ref().map(|a| a.fs.clone());
        if new_fs {
            self.about = None;
            self.features = Features::default();
        }
        self.load(new_fs)
    }

    /// Reads the same folder again. The old rows stay visible meanwhile.
    #[must_use]
    pub fn refresh(&mut self) -> Option<Load> {
        self.load(false)
    }

    /// After the network was away. What the storage can do may be unknown, too.
    #[must_use]
    pub fn reopen(&mut self) -> Option<Load> {
        self.lost = false;
        self.load(true)
    }

    /// Tries once more to read a folder that could not be reached. Until then it says so.
    #[must_use]
    pub fn try_again(&mut self) -> Option<Load> {
        let listing = self.listing.clone();
        let load = self.load(true);
        self.listing = listing;
        load
    }

    fn load(&mut self, new_fs: bool) -> Option<Load> {
        self.request += 1;
        let Some(at) = self.at.clone() else {
            self.listing = Listing::Places;
            return None;
        };
        self.listing = Listing::Loading;
        Some(Load {
            tab: self.id,
            request: self.request,
            at,
            new_fs,
        })
    }

    pub fn loaded(&mut self, request: u64, result: Result<Vec<Entry>, String>) {
        if request != self.request {
            return;
        }
        match result {
            Err(e) => {
                self.lost = self.at.as_ref().is_some_and(|a| !a.is_local()) && is_offline(&e);
                self.listing = Listing::Failed(e);
                self.rows.clear();
            }
            Ok(entries) => {
                self.lost = false;
                self.listing = Listing::Ready;
                let row = |entry: Entry| Row {
                    key: entry.name.to_lowercase(),
                    time: format::seconds(&entry.mod_time),
                    entry,
                };
                self.rows = entries.into_iter().map(row).collect();
                let names: HashSet<_> = self.rows.iter().map(|r| r.entry.name.as_str()).collect();
                self.selected.retain(|n| names.contains(n.as_str()));
            }
        }
        self.arrange();
        let first = self.shown.iter().position(|&i| self.is_selected(i));
        if first.is_some() && self.cursor.is_none() {
            self.move_to(first);
        }
    }

    pub fn is_selected(&self, row: usize) -> bool {
        self.selected.contains(&self.rows[row].entry.name)
    }

    fn move_to(&mut self, at: Option<usize>) {
        (self.cursor, self.anchor, self.reveal) = (at, at, true);
    }

    /// Applies the filter and sort order.
    pub fn arrange(&mut self) {
        let needle = self.filter.trim().to_lowercase();
        let rows = &self.rows;
        self.shown.clear();
        let hides = |r: &Row| !self.show_hidden && r.key.starts_with('.');
        self.hidden = rows.iter().filter(|r| hides(r)).count();
        self.shown.extend(
            (0..rows.len()).filter(|&i| {
                !hides(&rows[i]) && (needle.is_empty() || rows[i].key.contains(&needle))
            }),
        );
        let (column, ascending) = self.sort;
        self.shown.sort_unstable_by(|&a, &b| {
            let (a, b) = (&rows[a], &rows[b]);
            let by = match column {
                Column::Name => Ordering::Equal,
                Column::Size => a.entry.size.cmp(&b.entry.size),
                Column::Modified => a.time.cmp(&b.time),
            };
            let by = by.then_with(|| a.key.cmp(&b.key));
            let by = by.then_with(|| a.entry.name.cmp(&b.entry.name));
            let by = if ascending { by } else { by.reverse() };
            b.entry.is_dir.cmp(&a.entry.is_dir).then(by)
        });
        let end = self.shown.len();
        self.cursor = self.cursor.filter(|&c| c < end);
        self.anchor = self.anchor.filter(|&c| c < end);
    }

    pub fn sort_by(&mut self, column: Column) {
        let same = self.sort.0 == column;
        // Newest and largest first are what people want to see.
        self.sort = (
            column,
            if same {
                !self.sort.1
            } else {
                column == Column::Name
            },
        );
        self.arrange();
    }

    /// `toggle` is Ctrl, `extend` is Shift.
    pub fn click(&mut self, position: usize, toggle: bool, extend: bool) {
        let Some(&row) = self.shown.get(position) else {
            return;
        };
        let name = self.rows[row].entry.name.clone();
        if extend {
            let anchor = self.anchor.unwrap_or(position);
            if !toggle {
                self.selected.clear();
            }
            let range = anchor.min(position)..=anchor.max(position);
            for &i in &self.shown[range] {
                self.selected.insert(self.rows[i].entry.name.clone());
            }
            self.anchor = Some(anchor);
        } else if toggle {
            if !self.selected.remove(&name) {
                self.selected.insert(name);
            }
            self.anchor = Some(position);
        } else {
            self.selected.clear();
            self.selected.insert(name);
            self.anchor = Some(position);
        }
        self.cursor = Some(position);
    }

    pub fn move_cursor(&mut self, by: isize, extend: bool) {
        let Some(last) = self.shown.len().checked_sub(1) else {
            return;
        };
        let to = match self.cursor {
            Some(c) => c.saturating_add_signed(by).min(last),
            // The first arrow press only lands on the near end.
            None if by == 1 => 0,
            None if by == -1 => last,
            None => 0usize.saturating_add_signed(by).min(last),
        };
        self.click(to, false, extend);
        self.reveal = true;
    }

    pub fn select_all(&mut self) {
        let names = self.shown.iter().map(|&i| self.rows[i].entry.name.clone());
        self.selected = names.collect();
    }

    /// Selected items that are visible, in the order shown.
    pub fn selection(&self) -> Vec<Item> {
        self.shown
            .iter()
            .map(|&i| &self.rows[i].entry)
            .filter(|e| self.selected.contains(&e.name))
            .map(|e| Item {
                name: e.name.clone(),
                is_dir: e.is_dir,
                size: e.size,
            })
            .collect()
    }

    pub fn cursor_row(&self) -> Option<&Row> {
        self.rows.get(*self.shown.get(self.cursor?)?)
    }

    pub fn summary(&self) -> String {
        if self.selected.is_empty() {
            let n = format::count(self.shown.len(), "item");
            return match self.hidden {
                0 => n,
                h => format!("{n}, {h} hidden"),
            };
        }
        let items = self.selection();
        let n = items.len();
        // Folder sizes are unknown, so a total would mislead.
        if items.iter().any(|i| i.is_dir) {
            return format!("{n} selected");
        }
        let total = items.iter().map(|i| i.size.max(0)).sum();
        format!("{n} selected, {}", format::size(total))
    }
}

pub struct Pane {
    pub tabs: Vec<Tab>,
    pub active: usize,
}

impl Pane {
    pub fn new(id: u64) -> Self {
        Self {
            tabs: vec![Tab::new(id)],
            active: 0,
        }
    }
    pub fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }
    pub fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }
    pub fn close(&mut self, index: usize) {
        if self.tabs.len() > 1 && index < self.tabs.len() {
            self.tabs.remove(index);
            if self.active > index || self.active == self.tabs.len() {
                self.active -= 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, is_dir: bool, size: i64) -> Entry {
        Entry {
            name: name.into(),
            size,
            mod_time: format!("2026-12-{:02}T12:00:00Z", 10 + size.clamp(0, 9)),
            is_dir,
        }
    }

    fn tab(entries: Vec<Entry>) -> Tab {
        let mut t = Tab::new(1);
        let load = t.open(Some(Location::remote("g"))).unwrap();
        t.loaded(load.request, Ok(entries));
        t
    }
    fn names(t: &Tab) -> Vec<&str> {
        t.shown
            .iter()
            .map(|&i| t.rows[i].entry.name.as_str())
            .collect()
    }
    fn sample() -> Tab {
        tab(vec![
            entry("b.txt", false, 1),
            entry("Zoo", true, -1),
            entry("A.txt", false, 5),
            entry("apps", true, -1),
        ])
    }

    #[test]
    fn late_reply_does_not_replace_current_folder() {
        let mut t = Tab::new(1);
        let a = t.open(Some(Location::remote("a"))).unwrap();
        let b = t.open(Some(Location::remote("b"))).unwrap();
        t.loaded(b.request, Ok(vec![entry("from b", false, 1)]));
        t.loaded(a.request, Ok(vec![entry("from a", false, 1)]));
        assert_eq!(names(&t), ["from b"]);
        t.loaded(a.request, Err("late".into()));
        assert_eq!(t.listing, Listing::Ready);
    }

    #[test]
    fn a_lost_folder_says_so_until_it_is_read() {
        let mut t = Tab::new(1);
        let load = t.open(Some(Location::remote("g"))).unwrap();
        t.loaded(load.request, Err("directory not found".into()));
        assert!(!t.lost);
        let load = t.refresh().unwrap();
        t.loaded(load.request, Err("dial tcp: lookup g: no such host".into()));
        assert!(t.lost);
        let load = t.try_again().unwrap();
        assert!(t.lost && matches!(t.listing, Listing::Failed(_)));
        t.loaded(load.request, Ok(vec![entry("a", false, 1)]));
        assert!(!t.lost && t.listing == Listing::Ready);
    }

    #[test]
    fn sort_keeps_folders_first() {
        let mut t = sample();
        assert_eq!(names(&t), ["apps", "Zoo", "A.txt", "b.txt"]);
        t.sort_by(Column::Name);
        assert_eq!(names(&t), ["Zoo", "apps", "b.txt", "A.txt"]);
        t.sort_by(Column::Size);
        assert_eq!(names(&t)[2..], ["A.txt", "b.txt"]);
        t.sort_by(Column::Modified);
        assert_eq!(names(&t)[2..], ["A.txt", "b.txt"]);
    }

    #[test]
    fn hidden_items_are_never_acted_on() {
        let mut t = sample();
        t.select_all();
        t.filter = "TXT".into();
        t.arrange();
        let picked: Vec<_> = t.selection().into_iter().map(|i| i.name).collect();
        assert_eq!(picked, ["A.txt", "b.txt"]);
    }

    #[test]
    fn selection_works_like_a_file_manager() {
        let mut t = sample();
        t.click(0, false, false);
        t.click(2, false, true);
        assert_eq!(t.selection().len(), 3);
        t.click(1, true, false);
        assert_eq!(t.selection().len(), 2);
        t.move_cursor(1, false);
        assert_eq!(t.selection()[0].name, "A.txt");
        t.move_cursor(-99, true);
        assert_eq!(t.selection().len(), 3);
    }

    #[test]
    fn keys_work_before_anything_is_selected() {
        for (by, name) in [
            (1, "apps"),
            (-1, "b.txt"),
            (isize::MAX, "b.txt"),
            (isize::MIN + 1, "apps"),
        ] {
            let mut t = sample();
            t.move_cursor(by, false);
            assert_eq!(t.selection()[0].name, name, "{by}");
        }
    }

    #[test]
    fn refresh_keeps_what_is_still_there_selected() {
        let mut t = sample();
        t.select_all();
        let load = t.refresh().unwrap();
        assert_eq!(names(&t).len(), 4);
        t.loaded(load.request, Ok(vec![entry("b.txt", false, 1)]));
        assert_eq!(t.selected.len(), 1);
    }

    #[test]
    fn going_up_selects_the_folder_just_left() {
        let mut t = Tab::new(1);
        let _ = t.open(Some(Location::remote("g").join("Trip")));
        let load = t.go_up().unwrap();
        t.loaded(
            load.request,
            Ok(vec![entry("Trip", true, -1), entry("Zoo", true, -1)]),
        );
        assert_eq!(t.selection()[0].name, "Trip");
        assert_eq!(t.cursor, Some(0));
        let _ = t.go_back();
        assert_eq!(t.title(), "Trip");
    }

    #[test]
    fn closing_tabs_keeps_the_active_one() {
        let mut p = Pane::new(0);
        p.tabs.push(Tab::new(1));
        p.tabs.push(Tab::new(2));
        p.active = 1;
        p.close(0);
        assert_eq!(p.tab().id, 1);
        p.close(1);
        p.close(0);
        assert_eq!((p.tabs.len(), p.tab().id), (1, 1));
    }
}
