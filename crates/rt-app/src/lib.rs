//! Remotarium's egui interface.
mod app;
mod asking;
pub mod backend;
pub mod canvas;
pub mod dashboard;
pub mod desktop;
pub mod dialogs;
pub mod folders;
pub mod format;
pub mod leaving;
pub mod motion;
pub mod palette;
pub mod pane;
pub mod peek;
pub mod reconnect;
pub mod remote;
pub mod screens;
pub mod state;
pub mod theme;
pub mod traffic;
pub mod transfers;
pub mod widget;
pub mod widgets;

pub use app::App;
