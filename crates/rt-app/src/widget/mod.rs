//! A small card on the desktop: how full everything is, what runs, and the network.
pub mod board;
pub mod face;
pub mod lens;
pub mod look;
pub mod menu;
pub mod options;
pub mod pen;
pub mod window;

use crate::{
    screens::dashboard::going,
    state::{Phase, Screen, State},
    theme::Tokens,
};
use board::{Board, Doing, Facts};
use eframe::egui::Pos2;
use lens::Pane;
use options::Options;
use rt_core::{
    daemon::DaemonState,
    jobs::Job,
    location::Location,
    network::{self, Network},
    store::Store,
};
use std::{
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

/// What someone did with the widget.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// It is being moved.
    Drag,
    /// Opens the app, perhaps at a place.
    Open(Option<Location>),
    Menu(Pos2),
    /// Whether waiting transfers are held back.
    Pause(bool),
    Change(Options),
    Close,
}

/// What its windows draw. They do that on their own, without the main window.
#[derive(Default)]
struct Shared {
    board: Board,
    options: Options,
    /// Windows without a background work here.
    clear: bool,
    app_is_dark: bool,
    /// It is bright behind the widget.
    behind: Option<bool>,
    looked: Option<Instant>,
    /// It is on the screen.
    seen: bool,
    /// It was moved to its place, or to where it was dragged.
    at: Option<[i32; 2]>,
    /// Where the menu is.
    menu: Option<[i32; 2]>,
    /// The menu had the keyboard, so losing it closes the menu.
    menu_used: bool,
    /// The desktop that the glass shows.
    pane: Option<Arc<Pane>>,
    /// When somebody last looked at it, and whether that goes on.
    pane_looked: Option<Instant>,
    pane_busy: bool,
    /// When it was last dragged.
    dragged: Option<Instant>,
}

pub struct Widget {
    pub options: Options,
    /// Windows can be see-through on this computer.
    pub clear: bool,
    shared: Arc<Mutex<Shared>>,
    made: Option<Instant>,
    /// It was moved, and that is not saved yet.
    moved: Option<Instant>,
    /// Where its window opens, in points.
    first: Option<Pos2>,
    unseen: bool,
}

/// The widget is never newer or older than this.
const EACH: Duration = Duration::from_secs(1);
/// The time of the next run and the network change without telling us.
const IDLE: Duration = Duration::from_secs(10);

impl Widget {
    pub fn new(store: &Store) -> Self {
        Self {
            options: Options::saved(store),
            clear: true,
            shared: Arc::default(),
            made: None,
            moved: None,
            first: None,
            unseen: false,
        }
    }
    /// Keeps people from seeing the main window while it has to be shown at a hidden start.
    pub fn unseen(&mut self, on: bool) {
        let changed = std::mem::replace(&mut self.unseen, on) != on;
        #[cfg(windows)]
        if changed {
            crate::desktop::backdrop::cloak(on);
        }
        #[cfg(not(windows))]
        let _ = changed;
    }
    fn shared(&self) -> MutexGuard<'_, Shared> {
        lock(&self.shared)
    }
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    // Whatever it holds is drawn anew a second later.
    shared.lock().unwrap_or_else(|e| e.into_inner())
}

impl State {
    /// What the widget says now.
    pub fn board(&self) -> Board {
        let core = self.core();
        let jobs = core.map(|c| c.jobs.jobs()).unwrap_or_default();
        let message = match (&self.phase, self.daemon_state()) {
            (Phase::NeedRclone(_), _) => Some("Open Remotarium to finish setting it up"),
            (_, Some(DaemonState::NeedsConfigPassword { .. })) => {
                Some("Open Remotarium and type your password")
            }
            _ if !self.places.loaded => Some("Starting…"),
            _ => None,
        };
        let doing = going(self, &jobs, Tokens::DARK).into_iter().map(|l| {
            let parts = [l.much, l.more];
            let more: Vec<_> = parts.into_iter().filter(|p| !p.is_empty()).collect();
            Doing {
                glyph: l.glyph,
                text: l.name,
                more: more.join(" · "),
            }
        });
        let now = self.now();
        Board::new(Facts {
            message,
            remotes: &self.places.remotes,
            spaces: &self.dashboard.spaces,
            silent: &self.dashboard.silent,
            asking: self.dashboard.asking,
            jobs: &jobs,
            tasks: &self.saved,
            paused: core.is_some_and(|c| c.jobs.is_paused()),
            network: self.network(&jobs),
            speeds: self.speeds(),
            samples: &self.traffic.samples,
            doing: doing.collect(),
            drives: self.widget.options.drives,
            now: &now,
        })
    }

    /// Whether storage can be reached, as far as it is known without asking.
    pub(crate) fn network(&self, jobs: &[Job]) -> Network {
        // Pictures of the app are the same without a network.
        let route = self.pretend_now.is_some() || network::has_route();
        let now = self.now().timestamp().as_second();
        network::state(route, jobs, now, self.connection.since)
    }

    pub fn set_widget(&mut self, options: Options) {
        if let Err(e) = options.save(&self.store) {
            self.complain(e);
        }
        self.widget.options = options;
        self.widget.made = None;
    }
    pub fn toggle_widget(&mut self) {
        let mut o = self.widget.options.clone();
        o.on = !o.on;
        self.set_widget(o);
    }

    pub fn widget_did(&mut self, action: Action) {
        match action {
            // Its window does these.
            Action::Drag | Action::Menu(_) => {}
            Action::Open(at) => {
                self.show_window();
                if at.is_some() {
                    self.screen = Screen::Files;
                    self.open(self.active, at);
                }
            }
            Action::Pause(paused) => {
                if let Some(c) = self.core() {
                    c.jobs.set_paused(paused);
                }
                self.widget.made = None;
            }
            Action::Change(options) => self.set_widget(options),
            Action::Close => {
                let mut o = self.widget.options.clone();
                o.on = false;
                self.set_widget(o);
            }
        }
    }

    /// Called on every frame. Returns when to look again.
    pub fn update_widget(&mut self) -> Option<Duration> {
        if let Some(moved) = self.widget.moved
            && moved.elapsed() >= EACH
        {
            // Not while it is still being dragged.
            self.widget.moved = None;
            if let Err(e) = self.widget.options.save(&self.store) {
                self.complain(e);
            }
        }
        if !self.widget.options.on || self.leaving {
            return self.widget.moved.map(|_| EACH);
        }
        self.look_at_space(false);
        if let Some(made) = self.widget.made
            && let Some(left) = EACH.checked_sub(made.elapsed())
        {
            return Some(left);
        }
        self.widget.made = Some(Instant::now());
        let board = self.board();
        let busy = board.running > 0 || self.widget.moved.is_some();
        let options = self.widget.options.clone();
        let clear = self.widget.clear;
        let mut shared = self.widget.shared();
        let same = shared.board == board && shared.options == options;
        shared.board = board;
        shared.options = options;
        shared.clear = clear;
        drop(shared);
        if !same {
            self.tasks.redraw(window::ids());
        }
        Some(if busy { EACH } else { IDLE })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Tasks;

    fn state(runtime: &tokio::runtime::Runtime) -> State {
        let (tasks, _) = Tasks::new(runtime.handle().clone(), Default::default());
        let store = Arc::new(Store::in_memory().unwrap());
        State::new(tasks, store, Default::default())
    }

    #[test]
    fn what_was_chosen_is_kept() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let mut s = state(&runtime);
        assert!(!s.widget.options.on, "it is off at first");
        assert_eq!(s.update_widget(), None);
        s.toggle_widget();
        assert!(Options::saved(&s.store).on);
        let mut o = s.widget.options.clone();
        o.size = options::Size::Large;
        s.widget_did(Action::Change(o.clone()));
        assert_eq!(Options::saved(&s.store), o);
        s.widget_did(Action::Close);
        assert!(!Options::saved(&s.store).on);
        assert_eq!(Options::saved(&s.store).size, options::Size::Large);
    }

    #[test]
    fn what_the_widget_does_reaches_the_main_window() {
        use eframe::egui::{Context, ViewportId};
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let ctx = Context::default();
        let asked = Arc::new(Mutex::new(vec![]));
        let all = asked.clone();
        ctx.set_request_repaint_callback(move |i| all.lock().unwrap().push(i.viewport_id));
        let (tasks, _updates) = Tasks::new(runtime.handle().clone(), ctx.clone());
        let id = window::ids()[0];
        let input = eframe::egui::RawInput {
            viewport_id: id,
            viewports: std::iter::once((id, Default::default())).collect(),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |_| {
            asked.lock().unwrap().clear();
            tasks.send(|_| {});
        });
        out.textures_delta.clear();
        assert!(asked.lock().unwrap().contains(&ViewportId::ROOT));
    }

    #[test]
    fn it_is_drawn_from_what_the_app_knows() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let mut s = state(&runtime);
        s.toggle_widget();
        assert!(s.update_widget().is_some_and(|d| d <= IDLE));
        assert_eq!(s.widget.shared().board.message, Some("Starting…"));
        s.places.loaded = true;
        // At once after a change, and otherwise once a second.
        s.set_widget(s.widget.options.clone());
        s.update_widget();
        let text = Some("Add your cloud storage in Remotarium");
        assert_eq!(s.widget.shared().board.message, text);
        s.places.loaded = false;
        s.update_widget();
        assert_eq!(s.widget.shared().board.message, text);
    }

    #[test]
    fn a_click_opens_the_place_in_files() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let mut s = state(&runtime);
        s.hidden = true;
        s.screen = Screen::Settings;
        s.widget_did(Action::Open(None));
        assert!(!s.hidden && s.screen == Screen::Settings);
        let at = Some(Location::remote("gdrive"));
        s.widget_did(Action::Open(at.clone()));
        assert!(s.screen == Screen::Files);
        assert_eq!(s.pane(s.active).tab().at, at);
    }
}
