//! What only a desktop computer has: a tray icon, notifications, starting at login.
pub mod backdrop;
pub mod busy;
pub mod calm;
pub mod display;
pub mod entry;
pub mod instance;
pub mod login;
pub mod notify;
pub mod pick;
pub mod tray;
pub mod wallpaper;

/// What this computer offers. Empty in tests, so they never touch the real desktop.
#[derive(Default)]
pub struct Desktop {
    /// An icon can bring a hidden window back.
    pub tray: bool,
    pub notify: Option<notify::Notify>,
    /// Whether something fills the screen that no window should cover.
    pub busy: Option<fn() -> bool>,
    pub login: Option<Box<dyn login::Login>>,
}
