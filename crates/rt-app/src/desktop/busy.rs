//! Whether the person watches a film, plays a game or presents something.

#[cfg(windows)]
pub fn is_busy() -> bool {
    use windows::Win32::UI::Shell::{
        QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
        SHQueryUserNotificationState,
    };
    // SAFETY: it has no arguments.
    let state = unsafe { SHQueryUserNotificationState() };
    let full = [
        QUNS_BUSY,
        QUNS_PRESENTATION_MODE,
        QUNS_RUNNING_D3D_FULL_SCREEN,
    ];
    state.is_ok_and(|s| full.contains(&s))
}

/// Nobody tells, so a window may come up.
#[cfg(not(windows))]
pub fn is_busy() -> bool {
    false
}
