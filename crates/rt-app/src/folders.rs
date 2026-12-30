//! What fields for a place offer: remotes, drives, and the folders in them.
use crate::state::{Places, State};
use rt_core::{
    location::Location,
    rc::types::{Provider, Special},
    remotes::RemoteInfo,
};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

/// After this long, a folder is read again when someone looks at it.
const FRESH: Duration = Duration::from_secs(60);

/// Names, and whether each is a folder.
pub type Listing = Result<Vec<(String, bool)>, String>;

#[derive(Default)]
struct Known {
    asked: Option<Instant>,
    /// Stays while it is read again.
    listing: Option<Listing>,
}

#[derive(Default)]
pub struct Folders {
    /// Open in Files, the one in use first.
    pub open: Vec<Location>,
    pub remotes: Vec<RemoteInfo>,
    pub local: Vec<Location>,
    pub providers: Option<Arc<Vec<Provider>>>,
    known: HashMap<Location, Known>,
    /// Asked for while drawing, and read before the next frame.
    wanted: RefCell<HashSet<Location>>,
    /// For which start of rclone all of this is.
    engine: u64,
}

impl Folders {
    /// What is in a folder. `None` until rclone answers.
    pub fn get(&self, at: &Location) -> Option<&Listing> {
        let known = self.known.get(at);
        let old = known.and_then(|k| k.asked);
        let failed = matches!(known, Some(k) if matches!(k.listing, Some(Err(_))));
        if old.is_none_or(|t| t.elapsed() > FRESH) && !failed {
            self.read(at);
        }
        known.and_then(|k| k.listing.as_ref())
    }
    /// Reads it, also if it is known.
    pub fn read(&self, at: &Location) {
        self.wanted.borrow_mut().insert(at.clone());
    }
    /// Someone starts to look, and may have repaired what was wrong.
    pub fn look(&self, at: &Location) {
        let failed = |k: &Known| matches!(k.listing, Some(Err(_)));
        if self.known.get(at).is_some_and(failed) {
            self.read(at);
        }
    }
    /// The network is there again, so what failed may work now.
    pub fn forget_failed(&mut self) {
        self.known.retain(|_, k| !matches!(k.listing, Some(Err(_))));
    }
    pub fn is_waiting(&self) -> bool {
        !self.wanted.borrow().is_empty()
    }

    /// The type of storage behind a place, such as `drive`.
    pub fn kind_of(&self, place: &str) -> Option<&str> {
        let at = Location::parse(place)?;
        if at.is_local() {
            return Some("local");
        }
        let name = at.root_name();
        let info = self.remotes.iter().find(|r| r.name == name)?;
        Some(&info.kind)
    }
    fn provider(&self, place: &str) -> Option<&Provider> {
        let kind = self.kind_of(place)?;
        self.providers.as_ref()?.iter().find(|p| p.name == kind)
    }
    /// What only this type of storage can do.
    pub fn special(&self, place: &str) -> Option<&[Special]> {
        Some(&self.provider(place)?.command_help)
    }
    /// Classes of storage at a place, with a line about each.
    pub fn tiers(&self, place: &str) -> Vec<(String, String)> {
        let Some(p) = self.provider(place) else {
            return vec![];
        };
        let about = |o: &&_| {
            let o: &rt_core::rc::types::ProviderOption = o;
            matches!(o.name.as_str(), "storage_class" | "access_tier")
        };
        let mut all: Vec<(String, String)> = vec![];
        for e in p.options.iter().filter(about).flat_map(|o| &o.examples) {
            // Several services of one type repeat some.
            if !e.value.is_empty() && !all.iter().any(|(v, _)| *v == e.value) {
                let line = e.help.lines().next().unwrap_or_default();
                all.push((e.value.clone(), line.to_owned()));
            }
        }
        if all.is_empty() && p.name == "azureblob" {
            let names = ["hot", "cool", "cold", "archive"];
            all = names.map(|n| (n.to_owned(), String::new())).into();
        }
        all
    }

    fn update(&mut self, places: &Places, open: Vec<Location>, engine: u64) {
        if self.engine != engine {
            self.known.clear();
            self.engine = engine;
        }
        self.open = open;
        if self.remotes != places.remotes {
            self.remotes.clone_from(&places.remotes);
        }
        if self.local != places.local {
            self.local.clone_from(&places.local);
        }
    }
}

impl State {
    /// Once a frame, before drawing.
    pub(crate) fn update_folders(&mut self) {
        let mut open = vec![];
        for side in [self.active, self.active.other()] {
            if let Some(at) = &self.pane(side).tab().at
                && !open.contains(at)
            {
                open.push(at.clone());
            }
        }
        self.folders.update(&self.places, open, self.engine);
        self.folders.providers.clone_from(&self.providers);
        let Some(net) = self.core().map(|c| c.network.clone()) else {
            return;
        };
        for at in std::mem::take(&mut *self.folders.wanted.borrow_mut()) {
            let known = self.folders.known.entry(at.clone()).or_default();
            known.asked = Some(Instant::now());
            if matches!(known.listing, Some(Err(_))) {
                known.listing = None;
            }
            let (net, engine) = (net.clone(), self.engine);
            self.tasks.run(async move {
                let r = net.list(&at).await;
                let listing = r.map_err(|e| e.to_string()).map(|all| {
                    let all = all.into_iter().map(|e| (e.name, e.is_dir));
                    let mut all: Vec<_> = all.collect();
                    all.sort_by_cached_key(|(n, dir)| (!dir, n.to_lowercase()));
                    all
                });
                move |s: &mut Self| {
                    if s.folders.engine == engine {
                        let known = s.folders.known.entry(at).or_default();
                        known.listing = Some(listing);
                    }
                }
            });
        }
    }
}
