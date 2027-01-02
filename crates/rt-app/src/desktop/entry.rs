//! The place of an AppImage among the other programs. Linux shows an icon in its dock and in its
//! list of programs only for those that have an entry there, and nobody installs an AppImage.
use std::path::PathBuf;

/// The name of the entry, and what the windows call themselves. It has to be the same.
pub const ID: &str = "remotarium";

/// What people open. The program itself is in a folder that only exists while it runs.
pub fn program() -> Option<PathBuf> {
    let image = std::env::var_os("APPIMAGE").filter(|_| cfg!(target_os = "linux"));
    image
        .map(PathBuf::from)
        .or_else(|| std::env::current_exe().ok())
}

/// Adds it, or changes it if the file is somewhere else now. Without it only the icon is missing.
#[cfg(target_os = "linux")]
pub fn add() {
    if std::env::var_os("APPIMAGE").is_none() {
        return;
    }
    let (Some(program), Some(data)) = (program(), dirs::data_dir()) else {
        return;
    };
    let icon = data.join(format!("icons/hicolor/512x512/apps/{ID}.png"));
    let (Some(program), Some(icon_path)) = (program.to_str(), icon.to_str()) else {
        return;
    };
    let text = text(program, icon_path);
    let _ = keep(&icon, include_bytes!("../../../../packaging/icon.png"));
    let _ = keep(
        &data.join(format!("applications/{ID}.desktop")),
        text.as_bytes(),
    );
}

#[cfg(target_os = "linux")]
fn keep(path: &std::path::Path, what: &[u8]) -> std::io::Result<()> {
    if std::fs::read(path).is_ok_and(|now| now == what) {
        return Ok(());
    }
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(path, what)
}

/// With `TryExec` the entry hides itself once the file is deleted.
#[cfg(target_os = "linux")]
fn text(program: &str, icon: &str) -> String {
    let plain = |s: &str| s.replace('\\', r"\\");
    let mut quoted = String::new();
    for c in program.chars() {
        match c {
            '"' | '`' | '$' | '\\' => quoted.extend(['\\', c]),
            '%' => quoted.push_str("%%"),
            c => quoted.push(c),
        }
    }
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Remotarium\n\
         Comment=Browse, copy, sync, mount and share cloud storage with rclone\n\
         Exec=\"{}\"\n\
         TryExec={}\n\
         Icon={}\n\
         Categories=Utility;\n\
         Terminal=false\n\
         StartupWMClass={ID}\n",
        plain(&quoted),
        plain(program),
        plain(icon),
    )
}
