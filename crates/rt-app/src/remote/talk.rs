//! The conversations between a program without a window and the app that shows it.
use crate::desktop::{notify::News, pick::Want};
use eframe::egui::os::OperatingSystem;
use rt_core::mpv::Open;
use serde::{Deserialize, Serialize};

/// Started by the app with the window.
#[derive(Serialize, Deserialize)]
pub enum There {
    /// Shows the interface.
    Screen(Facts),
    /// Goes on to a program there that waits at this port, such as rclone during a sign-in.
    Port(u16),
    /// Files follow that were dropped on the window.
    Drop,
    /// Remotes of the person follow, to be added there.
    Remotes,
    /// The person lets it use the drives of this computer. Nothing else goes through this
    /// connection, and it lasts as long as that.
    Drives { password: String },
}

/// Started by the program without a window.
#[derive(Serialize, Deserialize)]
pub enum Here {
    /// Asks the person for files, which follow.
    Pick { want: Want, many: bool },
    /// Asks the person where to save a file, which follows after an answer.
    Save(Want),
    /// Opens a film or song in the person's own player.
    Play { name: String, address: String },
    /// Plays a film or song in the preview.
    Film(Open),
    /// Goes on to rclone, which serves the drives.
    Drives,
}

/// Beside the pictures, in the same conversation.
#[derive(Serialize, Deserialize)]
pub enum Say {
    /// Another device shows the interface now.
    Taken(String),
    News(News),
    /// The preview of films needs it, or the person wants to look for it again.
    GetMpv,
    /// The person wants to see their own computer again.
    Back,
    /// The person wants to use the drives of their computer there.
    Drives,
}

/// What the program without a window should know about the computer with the window.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Facts {
    pub system: String,
    pub mpv: Mpv,
    /// What to type there to get mpv. `None` if the app gets it by itself.
    pub command: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub enum Mpv {
    #[default]
    Unknown,
    Missing(Option<String>),
    Ready {
        version: String,
        /// New enough for photos of iPhones.
        tiles: bool,
    },
}

impl Facts {
    /// Shortcuts and window buttons are those of the computer that the person sits at.
    pub fn system(&self) -> OperatingSystem {
        match self.system.as_str() {
            "macos" => OperatingSystem::Mac,
            "windows" => OperatingSystem::Windows,
            _ => OperatingSystem::Nix,
        }
    }
}

/// The first byte of what goes to the window.
pub const PICTURE: u8 = 0;
pub const SAY: u8 = 1;

/// No honest picture is larger, packed.
pub const LARGEST: usize = 256 << 20;

impl Say {
    pub fn message(&self) -> Vec<u8> {
        let mut out = vec![SAY];
        serde_json::to_writer(&mut out, self).expect("only plain values");
        out
    }
}

/// The port in an address of this very computer, and where it stands in the text.
pub fn own_port(address: &str) -> Option<(u16, std::ops::Range<usize>)> {
    if address.contains(|c: char| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let hosts = ["http://127.0.0.1:", "http://localhost:"];
    let start = hosts.iter().find(|h| address.starts_with(**h))?.len();
    let digits = address[start..].bytes().take_while(u8::is_ascii_digit);
    let range = start..start + digits.count();
    let after = address[range.end..].chars().next();
    let port = address[range.clone()].parse().ok()?;
    matches!(after, None | Some('/' | '?' | '#')).then_some((port, range))
}

#[cfg(test)]
mod tests {
    use super::own_port;

    #[test]
    fn only_addresses_of_this_computer_have_an_own_port() {
        let own = "http://127.0.0.1:53682/auth?state=x";
        let (port, at) = own_port(own).unwrap();
        assert_eq!((port, &own[at]), (53682, "53682"));
        assert_eq!(own_port("http://localhost:80").unwrap().0, 80);
        for other in [
            "http://127.0.0.1:80@evil.example/",
            "http://127.0.0.1:80.evil.example/",
            "http://192.168.1.4:80/",
            "https://127.0.0.1:80/",
            "http://127.0.0.1:/",
            "http://127.0.0.1:99999/",
            "http://127.0.0.1:80/a\n\\\\evil\\x",
        ] {
            assert!(own_port(other).is_none(), "{other}");
        }
    }
}
