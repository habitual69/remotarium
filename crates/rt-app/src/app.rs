//! The window: startup, the frame around every screen, and shutdown.
use crate::{
    backend::{Core, Tasks, Update},
    dialogs::{self, Dialog},
    screens::{files, remotes, settings, setup, shell, transfers},
    state::{Screen, State},
    theme::{self, Tokens},
};
use eframe::egui::{
    self, Align2, Area, CentralPanel, Context, Frame, Id, Margin, Order, ViewportCommand,
};
use rt_core::{paths, store::Store};
use std::{
    error::Error,
    path::PathBuf,
    sync::{Arc, mpsc::Receiver},
    time::Duration,
};
use tokio::runtime::Runtime;

pub struct App {
    pub state: State,
    updates: Receiver<Update>,
    runtime: Option<Runtime>,
}

type Failure = Box<dyn Error + Send + Sync>;

impl App {
    pub fn new(ctx: &Context) -> Result<Self, Failure> {
        let data = paths::data_dir()?;
        let (store, problem) = match Store::open(&data.join("remotarium.db")) {
            Ok(s) => (s, None),
            // Still usable without history. The file is left as it is.
            Err(e) => (Store::in_memory()?, Some(e.to_string())),
        };
        let mut app = Self::prepare(ctx, store, data)?;
        let saved = app.state.store.setting(settings::THEME_KEY).ok().flatten();
        ctx.set_theme(settings::theme_from(saved.as_deref()));
        if let Some(p) = problem {
            app.state.show(Dialog::Message {
                title: "Your history and settings could not be opened".into(),
                text: "Remotarium works, but will not remember changes this time.".into(),
                details: p,
            });
        }
        app.state.locate();
        Ok(app)
    }

    /// Starts with a given engine, skipping the search for rclone.
    pub fn with_core(
        ctx: &Context,
        data: PathBuf,
        connect: impl FnOnce(&Tasks, Arc<Store>) -> Core,
    ) -> Result<Self, Failure> {
        let mut app = Self::prepare(ctx, Store::in_memory()?, data)?;
        let core = connect(&app.state.tasks, app.state.store.clone());
        app.state.run(core);
        Ok(app)
    }

    fn prepare(ctx: &Context, store: Store, data: PathBuf) -> Result<Self, Failure> {
        theme::install(ctx);
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let (tasks, updates) = Tasks::new(runtime.handle().clone(), ctx.clone());
        Ok(Self {
            state: State::new(tasks, Arc::new(store), data),
            updates,
            runtime: Some(runtime),
        })
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        while let Ok(update) = self.updates.try_recv() {
            update(&mut self.state);
        }
        self.state.tick();
        let closing = ctx.input(|i| i.viewport().close_requested());
        if closing && !self.state.quitting && self.state.active_jobs() > 0 {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.state.show(Dialog::Quit);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let s = &mut self.state;
        let main = s.core().is_some() && s.places.loaded;
        if main && s.screen == Screen::Files {
            files::keyboard(ui.ctx(), s);
        }
        let background = Frame::new().fill(Tokens::of(ui).bg);
        let setting_up = CentralPanel::default().frame(background).show(ui, |ui| {
            if setup::show(ui, s) {
                return;
            }
            shell::sidebar(ui, s);
            if s.screen != Screen::Transfers {
                shell::transfer_bar(ui, s);
            }
            shell::trouble(ui, s);
            CentralPanel::no_frame().show(ui, |ui| match s.screen {
                Screen::Files => files::show(ui, s),
                Screen::Remotes => remotes::show(ui, s),
                Screen::Transfers => transfers::show(ui, s),
                Screen::Settings => settings::show(ui, s),
            });
        });
        drop(setting_up);
        let ctx = ui.ctx().clone();
        dialogs::show(&ctx, s);
        notice(&ctx, s);
    }
}

/// A short message that goes away by itself.
fn notice(ctx: &Context, s: &mut State) {
    const SHOWN: Duration = Duration::from_secs(5);
    let Some((text, since)) = &s.notice else {
        return;
    };
    let Some(left) = SHOWN.checked_sub(since.elapsed()) else {
        s.notice = None;
        return;
    };
    ctx.request_repaint_after(left);
    Area::new(Id::unique("notice"))
        .order(Order::Foreground)
        .anchor(Align2::CENTER_BOTTOM, [92.0, -66.0])
        .interactable(false)
        .show(ctx, |ui| {
            let t = Tokens::of(ui);
            Frame::new()
                .fill(t.raised)
                .stroke((1.0, t.line))
                .corner_radius(theme::RADIUS)
                .inner_margin(Margin::symmetric(16, 10))
                .show(ui, |ui| ui.label(text));
        });
}

impl Drop for App {
    /// Leaves neither an rclone process nor a half-made remote behind.
    fn drop(&mut self) {
        let Some(runtime) = self.runtime.take() else {
            return;
        };
        let wizard = self
            .state
            .editor
            .take()
            .and_then(remotes::Editor::into_wizard);
        let daemon = self.state.core().and_then(|c| c.daemon.clone());
        runtime.block_on(async {
            let tidy = async {
                if let Some(w) = wizard {
                    let _ = w.cancel().await;
                }
                if let Some(d) = daemon {
                    d.shutdown().await;
                }
            };
            let _ = tokio::time::timeout(Duration::from_secs(6), tidy).await;
        });
        runtime.shutdown_timeout(Duration::from_secs(1));
    }
}
