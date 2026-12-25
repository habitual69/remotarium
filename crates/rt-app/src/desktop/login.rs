//! Starting with the computer.
use auto_launch::{AutoLaunch, AutoLaunchBuilder, WindowsEnableMode};

pub trait Login: Send {
    fn is_on(&self) -> bool;
    fn set(&self, on: bool) -> Result<(), String>;
}

impl Login for AutoLaunch {
    fn is_on(&self) -> bool {
        self.is_enabled().unwrap_or(false)
    }
    fn set(&self, on: bool) -> Result<(), String> {
        let done = if on { self.enable() } else { self.disable() };
        done.map_err(|e| e.to_string())
    }
}

/// `None` where the system has no such thing.
pub fn system() -> Option<Box<dyn Login>> {
    let program = std::env::current_exe().ok()?;
    let auto = AutoLaunchBuilder::new()
        .set_app_name("Remotarium")
        .set_app_path(program.to_str()?)
        .set_args(&["--hidden"])
        // Asking for more would need an administrator.
        .set_windows_enable_mode(WindowsEnableMode::CurrentUser)
        .build();
    Some(Box::new(auto.ok()?))
}
