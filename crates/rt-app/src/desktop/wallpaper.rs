//! The picture on the desktop. No program can see what is right behind its own window, so the
//! glass of the widget shows this instead.
use eframe::egui::{Rect, pos2};
use image::{
    ImageReader, Rgba, RgbaImage,
    imageops::{self, FilterType},
};
use std::{path::PathBuf, time::SystemTime};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    Fill,
    /// All of it, with the color around it.
    Inside,
    Stretch,
    Center,
    Tile,
}

/// What is on one screen. Places are in pixels: left, top, right, bottom.
#[derive(Debug, Clone, PartialEq)]
pub struct Wallpaper {
    pub screen: [i32; 4],
    /// What the picture covers. More than the screen if it goes over all of them.
    pub covers: [i32; 4],
    /// With its time, as some desktops always use the same name.
    pub file: Option<(PathBuf, Option<SystemTime>)>,
    pub fit: Fit,
    pub color: [u8; 3],
}

fn size(r: [i32; 4]) -> [f32; 2] {
    [(r[2] - r[0]).max(1) as f32, (r[3] - r[1]).max(1) as f32]
}

fn holds(r: [i32; 4], [x, y]: [i32; 2]) -> bool {
    (r[0]..r[2]).contains(&x) && (r[1]..r[3]).contains(&y)
}

#[cfg(any(windows, target_os = "linux"))]
fn dated(file: PathBuf) -> (PathBuf, Option<SystemTime>) {
    let time = file.metadata().and_then(|m| m.modified()).ok();
    (file, time)
}

impl Wallpaper {
    pub fn is_at(&self, at: [i32; 2]) -> bool {
        holds(self.screen, at)
    }

    /// Where a part of the screen is in the picture, from 0 to 1.
    pub fn part(&self, [x, y]: [f32; 2], [w, h]: [f32; 2]) -> Rect {
        let [wide, high] = size(self.screen);
        let (x, y) = (x - self.screen[0] as f32, y - self.screen[1] as f32);
        let min = pos2(x / wide, y / high);
        Rect::from_min_max(min, pos2((x + w) / wide, (y + h) / high))
    }

    /// The whole screen without any windows, not larger than needed. Takes a moment.
    pub fn paint(&self, frosted: bool) -> Option<RgbaImage> {
        let most = if frosted { 480.0 } else { 1920.0 };
        let [wide, high] = size(self.covers);
        let scale = (most / size(self.screen)[0]).min(1.0);
        let px = |n: f32| (n * scale).round().max(1.0) as u32;
        let [r, g, b] = self.color;
        let mut all = RgbaImage::from_pixel(px(wide), px(high), Rgba([r, g, b, 255]));
        if let Some((file, _)) = &self.file {
            let picture = ImageReader::open(file).ok()?.with_guessed_format().ok()?;
            let picture = picture.decode().ok()?.into_rgba8();
            let (w, h) = (picture.width() as f32, picture.height() as f32);
            let (x, y) = (wide / w, high / h);
            let [x, y] = match self.fit {
                Fit::Fill => [x.max(y); 2],
                Fit::Inside => [x.min(y); 2],
                Fit::Stretch => [x, y],
                Fit::Center | Fit::Tile => [1.0; 2],
            };
            let picture = imageops::resize(&picture, px(w * x), px(h * y), FilterType::Triangle);
            if self.fit == Fit::Tile {
                imageops::tile(&mut all, &picture);
            } else {
                let middle = |all: u32, own: u32| (i64::from(all) - i64::from(own)) / 2;
                let x = middle(all.width(), picture.width());
                let y = middle(all.height(), picture.height());
                imageops::overlay(&mut all, &picture, x, y);
            }
        }
        if self.covers != self.screen {
            let [x, y] = [0, 1].map(|i| px((self.screen[i] - self.covers[i]).max(0) as f32));
            let [w, h] = size(self.screen).map(px);
            all = imageops::crop_imm(&all, x, y, w, h).to_image();
        }
        if !frosted {
            // A little softer, so that it does not compete with text.
            return Some(imageops::fast_blur(&all, 1.5));
        }
        let mut all = imageops::fast_blur(&all, 9.0);
        // Blur makes colors dull.
        for p in all.pixels_mut() {
            let [r, g, b, _] = p.0.map(f32::from);
            let gray = 0.3 * r + 0.59 * g + 0.11 * b;
            for c in &mut p.0[..3] {
                *c = (gray + (f32::from(*c) - gray) * 1.3).clamp(0.0, 255.0) as u8;
            }
        }
        Some(all)
    }
}

/// On the screen with this pixel. Takes a moment, so not while drawing. `None` if the desktop
/// doesn't tell.
#[cfg(windows)]
pub fn find(at: [i32; 2]) -> Option<Wallpaper> {
    use windows::{
        Win32::{
            System::Com::{
                CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
                CoUninitialize,
            },
            UI::Shell::{
                DWPOS_CENTER, DWPOS_FIT, DWPOS_SPAN, DWPOS_STRETCH, DWPOS_TILE, DesktopWallpaper,
                IDesktopWallpaper,
            },
        },
        core::{PCWSTR, PWSTR, Result},
    };
    /// Takes the text, and gives its memory back.
    unsafe fn take(text: PWSTR) -> String {
        // SAFETY: the system made this text for us.
        unsafe {
            let own = text.to_string().unwrap_or_default();
            CoTaskMemFree(Some(text.0.cast()));
            own
        }
    }
    let ask = || -> Result<Option<Wallpaper>> {
        // SAFETY: all pointers are ours or come from the system, and texts are given back.
        unsafe {
            let desktop: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL)?;
            let (mut found, mut covers) = (None, [i32::MAX, i32::MAX, i32::MIN, i32::MIN]);
            for i in 0..desktop.GetMonitorDevicePathCount()? {
                let id = take(desktop.GetMonitorDevicePathAt(i)?);
                let id: Vec<u16> = id.encode_utf16().chain([0]).collect();
                let id = PCWSTR(id.as_ptr());
                // Screens that are not connected any more have none.
                let Ok(r) = desktop.GetMonitorRECT(id) else {
                    continue;
                };
                let r = [r.left, r.top, r.right, r.bottom];
                covers = [
                    covers[0].min(r[0]),
                    covers[1].min(r[1]),
                    covers[2].max(r[2]),
                    covers[3].max(r[3]),
                ];
                if holds(r, at) {
                    found = Some((r, take(desktop.GetWallpaper(id)?)));
                }
            }
            let Some((screen, file)) = found else {
                return Ok(None);
            };
            let how = desktop.GetPosition()?;
            let fit = match how {
                DWPOS_CENTER => Fit::Center,
                DWPOS_TILE => Fit::Tile,
                DWPOS_STRETCH => Fit::Stretch,
                DWPOS_FIT => Fit::Inside,
                _ => Fit::Fill,
            };
            let [r, g, b, _] = desktop.GetBackgroundColor()?.0.to_le_bytes();
            Ok(Some(Wallpaper {
                screen,
                covers: if how == DWPOS_SPAN { covers } else { screen },
                file: (!file.is_empty()).then(|| dated(file.into())),
                fit,
                color: [r, g, b],
            }))
        }
    };
    // SAFETY: this is undone below on the same thread, after everything from it is gone.
    unsafe {
        let ready = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let found = ask().ok().flatten();
        if ready {
            CoUninitialize();
        }
        found
    }
}

/// Knows GNOME, which Ubuntu has, and Cinnamon.
#[cfg(target_os = "linux")]
pub fn find(at: [i32; 2]) -> Option<Wallpaper> {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let has = |name| desktop.split(':').any(|d| d == name);
    let place = if ["GNOME", "Unity", "Budgie"].into_iter().any(has) {
        "org.gnome.desktop"
    } else if has("X-Cinnamon") {
        "org.cinnamon.desktop"
    } else {
        return None;
    };
    let ask = |args: &[&str]| {
        let out = std::process::Command::new("gsettings").args(args).output();
        Some(String::from_utf8_lossy(&out.ok()?.stdout).into_owned())
    };
    let all = ask(&["list-recursively", &format!("{place}.background")])?;
    let value = |key: &str| {
        let mut lines = all
            .lines()
            .filter_map(|l| l.split_once(' ')?.1.split_once(' '));
        let (_, value) = lines.find(|(k, _)| *k == key)?;
        Some(value.trim().trim_matches('\'').to_owned())
    };
    let interface = format!("{place}.interface");
    let dark = ask(&["get", &interface, "color-scheme"]).is_some_and(|s| s.contains("dark"));
    let file = dark.then(|| value("picture-uri-dark")).flatten();
    let file = file
        .filter(|f| !f.is_empty())
        .or_else(|| value("picture-uri"))?;
    let hex = value("primary-color").unwrap_or_default();
    let part = |i: usize| {
        let two = hex.get(1 + 2 * i..3 + 2 * i);
        two.and_then(|t| u8::from_str_radix(t, 16).ok())
            .unwrap_or(0)
    };
    let how = value("picture-options").unwrap_or_default();
    let (screen, covers) = screens(at)?;
    Some(Wallpaper {
        screen,
        covers: if how == "spanned" { covers } else { screen },
        file: (how != "none").then(|| dated(path(&file))),
        fit: match how.as_str() {
            "wallpaper" => Fit::Tile,
            "centered" => Fit::Center,
            "scaled" => Fit::Inside,
            "stretched" => Fit::Stretch,
            _ => Fit::Fill,
        },
        color: [0, 1, 2].map(part),
    })
}

/// The file of an address such as `file:///home/me/My%20picture.jpg`.
#[cfg(target_os = "linux")]
fn path(address: &str) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    let text = address
        .strip_prefix("file://")
        .unwrap_or(address)
        .as_bytes();
    let (mut out, mut i) = (vec![], 0);
    while i < text.len() {
        let code = (text[i] == b'%')
            .then(|| text.get(i + 1..i + 3))
            .flatten()
            .and_then(|t| u8::from_str_radix(std::str::from_utf8(t).ok()?, 16).ok());
        out.push(code.unwrap_or(text[i]));
        i += if code.is_some() { 3 } else { 1 };
    }
    std::ffi::OsString::from_vec(out).into()
}

/// The screen with this pixel, and all of them together.
#[cfg(target_os = "linux")]
fn screens(at: [i32; 2]) -> Option<([i32; 4], [i32; 4])> {
    use x11rb::{connection::Connection, protocol::randr::ConnectionExt};
    let (x, number) = x11rb::connect(None).ok()?;
    let root = x.setup().roots.get(number)?;
    let all = [
        0,
        0,
        root.width_in_pixels.into(),
        root.height_in_pixels.into(),
    ];
    let screens = x.randr_get_monitors(root.root, true).ok()?.reply().ok()?;
    let mut screens = screens.monitors.iter().map(|m| {
        let (x, y) = (i32::from(m.x), i32::from(m.y));
        [x, y, x + i32::from(m.width), y + i32::from(m.height)]
    });
    Some((screens.find(|s| holds(*s, at))?, all))
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn find(_: [i32; 2]) -> Option<Wallpaper> {
    None
}
