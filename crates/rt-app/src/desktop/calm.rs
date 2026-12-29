//! Whether the person asked their computer for less movement.

#[cfg(windows)]
pub fn is_wanted() -> bool {
    use windows::{
        Win32::UI::WindowsAndMessaging::{
            SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
        },
        core::BOOL,
    };
    let mut moves = BOOL(1);
    // SAFETY: this asks for one BOOL and gets the address of one.
    let known = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut moves).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    known.is_ok() && !moves.as_bool()
}

/// Starts a program, so don't wait for it while drawing.
#[cfg(not(windows))]
pub fn is_wanted() -> bool {
    let (program, args, calm): (_, &[&str], _) = match cfg!(target_os = "macos") {
        true => (
            "defaults",
            &["read", "com.apple.universalaccess", "reduceMotion"],
            "1",
        ),
        false => (
            "gsettings",
            &["get", "org.gnome.desktop.interface", "enable-animations"],
            "false",
        ),
    };
    let out = std::process::Command::new(program).args(args).output();
    out.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == calm)
}
