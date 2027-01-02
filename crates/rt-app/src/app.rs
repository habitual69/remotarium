//! The window: startup, the frame around every screen, and shutdown.
use crate::{
    backend::{Core, Tasks, Update},
    desktop::{Desktop, busy, display, instance::Instance, login, notify, tray::Tray},
    dialogs::{self, Dialog},
    leaving,
    motion::{self, Moves, swap},
    palette, peek,
    remote::window,
    screens::{
        carry, dashboard, downloads, files, frame, header, messages, mounts, remotes, settings,
        setup, shares, shell, tasks, tools, transfers,
    },
    state::{Screen, State},
    theme::{self, Tokens},
    widget,
    widgets::glass::card,
};
use eframe::egui::{
    self, Align, CentralPanel, Context, Frame, Id, Key, Layout, Margin, Modifiers, UiBuilder, Vec2,
    vec2,
};
use rt_core::{paths::Paths, secrets, store::Store};
use std::{
    error::Error,
    path::PathBuf,
    sync::{Arc, atomic::Ordering, mpsc::Receiver},
    time::Duration,
};
use tokio::runtime::Runtime;

pub struct App {
    pub state: State,
    updates: Receiver<Update>,
    tray: Option<Tray>,
    runtime: Option<Runtime>,
    /// The main window was drawn at least once.
    drawn: bool,
}

type Failure = Box<dyn Error + Send + Sync>;

impl App {
    pub fn new(
        ctx: &Context,
        paths: Paths,
        instance: Option<Instance>,
        hidden: bool,
    ) -> Result<Self, Failure> {
        let (store, problem) = match Store::open(&paths.data.join("remotarium.db")) {
            Ok(s) => (s, None),
            // Still usable without history. The file is left as it is.
            Err(e) => (Store::in_memory()?, Some(e.to_string())),
        };
        let mut app = Self::prepare(ctx, store, paths.data)?;
        app.state.portable = paths.portable;
        app.state.check_for_updates = true;
        // Only a build that was made for a release knows where the next one will be.
        app.state.releases = option_env!("REMOTARIUM_RELEASES").map(Into::into);
        if !paths.portable {
            app.state.secrets = Arc::new(secrets::System);
        }
        app.state.look_as_saved(ctx);
        if let Some(p) = problem {
            app.state.show(Dialog::Message {
                title: "Your history and settings could not be opened".into(),
                text: "Remotarium works, but will not remember changes this time.".into(),
                details: p,
            });
        }
        let tasks = app.state.tasks.clone();
        app.tray = Tray::new(&tasks);
        app.state.desktop = Desktop {
            // With Wayland alone, a window can't be hidden.
            tray: app.tray.is_some() && !display::is_limited(),
            notify: Some(notify::system(
                !paths.portable,
                &app.state.data,
                tasks.clone(),
            )),
            busy: Some(busy::is_busy),
            // Its place may be a stick that is not there the next time.
            login: login::system().filter(|_| !paths.portable),
        };
        if hidden && app.state.desktop.tray {
            app.state.started_hidden = true;
            app.state.hide_window();
            app.state.widget.unseen(true);
        }
        if let Some(i) = instance {
            let gone = app.state.gone.clone();
            i.serve(move || {
                let there = !gone.load(Ordering::Relaxed);
                if there {
                    tasks.send(State::show_window);
                }
                there
            });
        }
        app.state.screen = Screen::Dashboard;
        app.state.locate();
        Ok(app)
    }

    /// For a computer without a screen. Everything stays in `data`.
    pub fn headless(
        ctx: &Context,
        data: PathBuf,
        mounts: Option<PathBuf>,
    ) -> Result<Self, Failure> {
        // Without its settings a server would do nothing, and nobody would notice.
        let store = Store::open(&data.join("remotarium.db"))?;
        let secrets = secrets::File::new(data.join("secrets.json"));
        let mut app = Self::prepare(ctx, store, data)?;
        app.state.look_as_saved(ctx);
        app.state.secrets = Arc::new(secrets);
        app.state.check_for_updates = true;
        app.state.releases = option_env!("REMOTARIUM_RELEASES").map(Into::into);
        app.state.become_headless();
        app.state.mounts_for_all = mounts;
        app.state.screen = Screen::Dashboard;
        app.state.locate();
        Ok(app)
    }

    /// Starts with a given engine, skipping the search for rclone.
    pub fn with_core(
        ctx: &Context,
        data: PathBuf,
        connect: impl FnOnce(&State) -> Core,
    ) -> Result<Self, Failure> {
        let mut app = Self::prepare(ctx, Store::in_memory()?, data)?;
        let core = connect(&app.state);
        app.state.run(core);
        Ok(app)
    }

    fn prepare(ctx: &Context, store: Store, data: PathBuf) -> Result<Self, Failure> {
        theme::install(ctx);
        ctx.add_plugin(Moves::default());
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let (tasks, updates) = Tasks::new(runtime.handle().clone(), ctx.clone());
        Ok(Self {
            state: State::new(tasks, Arc::new(store), data),
            updates,
            tray: None,
            runtime: Some(runtime),
            drawn: false,
        })
    }
}

impl State {
    fn look_as_saved(&self, ctx: &Context) {
        let saved = |key| self.store.setting(key).ok().flatten();
        ctx.set_theme(settings::theme_from(saved(settings::THEME_KEY).as_deref()));
        motion::choose(ctx, saved(settings::MOTION_KEY).as_deref());
    }

    /// Nobody sees a widget here, and nobody looks at the window yet.
    pub fn become_headless(&mut self) {
        self.headless = true;
        self.hidden = true;
        self.widget.options.on = false;
    }
}

/// The same with a window and without one.
impl App {
    /// Everything that goes on by itself, also while nobody looks.
    pub fn step(&mut self, ctx: &Context) {
        while let Ok(update) = self.updates.try_recv() {
            update(&mut self.state);
        }
        self.state.tick();
        if self.state.traffic.is_moving() {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
        let (closing, focused) = ctx.input(|i| {
            let v = i.viewport();
            (v.close_requested(), v.focused)
        });
        self.state.in_front = focused.unwrap_or(true);
        if closing && !self.state.quitting {
            self.state.window_closed();
        }
        if let Some(wait) = self.state.update_widget() {
            ctx.request_repaint_after(wait);
        }
        self.state.wake_widget();
        if let Some(tray) = &mut self.tray {
            tray.update(&self.state);
        }
    }

    pub fn draw(&mut self, ui: &mut egui::Ui) {
        let s = &mut self.state;
        widget::window::show(ui.ctx(), s);
        if !std::mem::replace(&mut self.drawn, true) && s.hidden {
            // The first picture shows the window, even one that was only drawn for the widget.
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
        if let Some(other) = s.links.in_window() {
            window::page(ui, &other, s.dialog.is_some());
            let ctx = ui.ctx().clone();
            dialogs::show(&ctx, s);
            return messages::latest(&ctx, s);
        }
        let main = s.core().is_some() && s.places.loaded;
        let search = Modifiers::COMMAND;
        if main && ui.input_mut(|i| i.consume_key(search, Key::K)) {
            s.toggle_palette();
        }
        if main && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::B)) {
            s.widen(!s.wide);
        }
        if main && s.peek.is_some() {
            peek::keyboard(ui.ctx(), s);
        } else if main && s.screen == Screen::Files {
            files::keyboard(ui.ctx(), s);
        }
        let t = Tokens::of(ui);
        let background = Frame::new().fill(t.bg);
        CentralPanel::default().frame(background).show(ui, |ui| {
            let behind = s.is_covered();
            if setup::is_needed(s) {
                frame::title_bar(ui, behind, |ui| {
                    let mut rest = ui.max_rect();
                    rest.min.x = frame::name(ui, None) + 6.0;
                    let row = Layout::left_to_right(Align::Center);
                    ui.scope_builder(UiBuilder::new().max_rect(rest).layout(row), |ui| {
                        header::computer(ui, s)
                    });
                });
                return setup::show(ui, s);
            }
            shell::sidebar(ui, s);
            frame::title_bar(ui, behind, |ui| header::show(ui, s));
            shell::trouble(ui, s);
            shell::transfer_bar(ui, s);
            let whole = match s.screen {
                Screen::Files => Some(files::show as fn(&mut egui::Ui, &mut State)),
                Screen::Dashboard => Some(dashboard::show as _),
                _ => None,
            };
            let around = Frame::new().inner_margin(Margin {
                top: 0,
                ..Margin::same(10)
            });
            let screen = |ui: &mut egui::Ui, s: &mut State| match s.screen {
                Screen::Dashboard | Screen::Files => {}
                Screen::Remotes => remotes::show(ui, s),
                Screen::Transfers => transfers::show(ui, s),
                Screen::Downloads => downloads::show(ui, s),
                Screen::Mounts => mounts::show(ui, s),
                Screen::Shares => shares::show(ui, s),
                Screen::Tasks => tasks::show(ui, s),
                Screen::Tools => tools::show(ui, s),
                Screen::Settings => settings::show(ui, s),
            };
            // These have several cards of their own.
            let cards = match s.screen {
                Screen::Tools | Screen::Settings => true,
                Screen::Remotes => s.editor.is_some(),
                _ => false,
            };
            let page = (s.screen, s.editor.is_some());
            swap(ui, Id::unique("page"), &page, false, page_way, |ui| {
                if let Some(show) = whole {
                    CentralPanel::no_frame().show(ui, |ui| show(ui, s));
                    return;
                }
                let central = CentralPanel::default().frame(around);
                central.show(ui, |ui| match cards {
                    true => screen(ui, s),
                    false => card(ui, false, |ui| screen(ui, s)),
                });
            });
        });
        let ctx = ui.ctx().clone();
        peek::show(&ctx, s);
        s.after_preview();
        palette::show(&ctx, s);
        dialogs::show(&ctx, s);
        dialogs::chooser::show(&ctx, s);
        messages::latest(&ctx, s);
        carry::fly(&ctx, t);
        frame::edges(&ctx);
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.step(ctx);
    }

    /// Below all windows. The main one covers it, and the widget lets the desktop through.
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
    }
}

/// Pages come from where they are in the sidebar: from below if they are further down.
fn page_way(old: &(Screen, bool), new: &(Screen, bool)) -> Vec2 {
    match (shell::place(old.0), shell::place(new.0)) {
        (a, b) if a < b => vec2(0.0, 22.0),
        (a, b) if a > b => vec2(0.0, -22.0),
        // The form of a remote is behind the list of them.
        _ => vec2(if new.1 { 28.0 } else { -28.0 }, 0.0),
    }
}

impl Drop for App {
    /// For when the system closes us without asking. Usually there is nothing left to do.
    fn drop(&mut self) {
        let Some(runtime) = self.runtime.take() else {
            return;
        };
        let wizard = self
            .state
            .editor
            .take()
            .and_then(remotes::Editor::into_wizard);
        let core = self.state.core().cloned();
        runtime.block_on(async {
            let tidy = leaving::tidy(core, wizard);
            let _ = tokio::time::timeout(Duration::from_secs(8), tidy).await;
        });
        runtime.shutdown_timeout(Duration::from_secs(1));
    }
}
