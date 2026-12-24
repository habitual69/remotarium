//! Remotarium's egui interface.
pub mod mock;
pub mod screens;
pub mod theme;

use eframe::egui::{self, CentralPanel, Frame};
use screens::shell::Screen;

/// The design mockup: real screens drawn from fake data.
pub struct App {
    pub screen: Screen,
    remotes: screens::remotes::State,
}

impl App {
    pub fn new(ctx: &egui::Context) -> Self {
        theme::install(ctx);
        Self {
            screen: Screen::Files,
            remotes: Default::default(),
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        screens::shell::sidebar(ui, &mut self.screen);
        if self.screen != Screen::Transfers {
            screens::shell::transfer_bar(ui);
        }
        let bg = theme::Tokens::of(ui).bg;
        CentralPanel::default()
            .frame(Frame::new().fill(bg))
            .show(ui, |ui| match self.screen {
                Screen::Files => screens::files::show(ui),
                Screen::Remotes => screens::remotes::show(ui, &mut self.remotes),
                Screen::Transfers => screens::transfers::show(ui),
                _ => {
                    ui.centered_and_justified(|ui| ui.label("Not designed yet"));
                }
            });
    }
}
