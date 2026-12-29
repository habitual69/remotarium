//! What only a desktop computer has: a tray icon, notifications, starting at login.
pub mod backdrop;
pub mod calm;
pub mod instance;
pub mod login;
pub mod notify;
pub mod tray;

/// Shows a title and a text.
type Notify = Box<dyn Fn(&str, &str) + Send>;

/// What this computer offers. Empty in tests, so they never touch the real desktop.
#[derive(Default)]
pub struct Desktop {
    /// An icon can bring a hidden window back.
    pub tray: bool,
    pub notify: Option<Notify>,
    pub login: Option<Box<dyn login::Login>>,
}
