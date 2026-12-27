//! How the widget is set up.
use rt_core::store::Store;
use serde::{Deserialize, Serialize};

const KEY: &str = "widget";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Size {
    Small,
    #[default]
    Medium,
    Large,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Gauge {
    #[default]
    Rings,
    Bars,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Look {
    /// No background of its own: the wallpaper shows through.
    Glass,
    /// The same, but blurred.
    #[default]
    Frosted,
    Dark,
    Light,
    /// Dark or light, like the app.
    App,
}

impl Look {
    pub const ALL: [(Self, &str); 5] = [
        (Self::Glass, "Glass"),
        (Self::Frosted, "Frosted"),
        (Self::Dark, "Dark"),
        (Self::Light, "Light"),
        (Self::App, "Same as the app"),
    ];
    pub fn is_clear(self) -> bool {
        matches!(self, Self::Glass | Self::Frosted)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub on: bool,
    pub size: Size,
    pub gauge: Gauge,
    pub look: Look,
    /// Color in the glass, from none at 0 to nearly solid at 1.
    pub tint: f32,
    /// Above other windows instead of behind them.
    pub pinned: bool,
    /// Show drives of this computer, too.
    pub drives: bool,
    /// The place in the small size. `None` is all of them together.
    pub pick: Option<String>,
    /// Its top left corner, in pixels on Windows and in points elsewhere.
    pub place: Option<[i32; 2]>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            on: false,
            size: Size::default(),
            gauge: Gauge::default(),
            look: Look::default(),
            tint: 0.0,
            pinned: false,
            drives: false,
            pick: None,
            place: None,
        }
    }
}

impl Options {
    /// As it was left. Whatever can't be read is as it was at first.
    pub fn saved(store: &Store) -> Self {
        let text = store.setting(KEY).ok().flatten().unwrap_or_default();
        let mut o: Self = serde_json::from_str(&text).unwrap_or_default();
        if !(0.0..=1.0).contains(&o.tint) {
            o.tint = 0.0;
        }
        o
    }
    pub fn save(&self, store: &Store) -> Result<(), String> {
        let text = serde_json::to_string(self).map_err(|e| e.to_string())?;
        store
            .set_setting(KEY, Some(&text))
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_stay_as_they_were_left() {
        let store = Store::in_memory().unwrap();
        assert_eq!(Options::saved(&store), Options::default());
        let mine = Options {
            on: true,
            size: Size::Large,
            gauge: Gauge::Bars,
            look: Look::App,
            tint: 0.75,
            pinned: true,
            drives: true,
            pick: Some("gdrive".into()),
            place: Some([-1200, 40]),
        };
        mine.save(&store).unwrap();
        assert_eq!(Options::saved(&store), mine);
    }

    #[test]
    fn broken_options_do_no_harm() {
        let store = Store::in_memory().unwrap();
        for text in ["", "{", r#"{"size":"Huge"}"#, r#"{"tint":7.0}"#, "[]"] {
            store.set_setting(KEY, Some(text)).unwrap();
            assert_eq!(Options::saved(&store), Options::default(), "{text}");
        }
        // Saved by an older or a newer version.
        let text = r#"{"on":true,"wings":2}"#;
        store.set_setting(KEY, Some(text)).unwrap();
        let o = Options::saved(&store);
        assert!(o.on && o.size == Size::Medium);
    }
}
