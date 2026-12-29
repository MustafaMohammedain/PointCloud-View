//! What the program remembers: the look, the drawing options and the clouds opened last.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::colour::Ramp;
use crate::source::location::Location;
use crate::system;
use crate::theme::Theme;

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Backdrop {
    /// The colour of the window.
    Window,
    Black,
    White,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: Theme,
    pub panel: bool,
    pub ramp: Ramp,
    /// Points as large as the gaps around them, instead of one size for all.
    pub adaptive: bool,
    /// Share of the gap that an adaptive point covers.
    pub fill: f64,
    /// Size of all points in pixels, if they are not adaptive.
    pub size: f64,
    pub round: bool,
    pub shading: bool,
    pub shading_strength: f64,
    pub backdrop: Backdrop,
    /// Millions of points in one picture.
    pub budget: f64,
    /// Distance between points that is aimed for, in pixels.
    pub spacing: f64,
    /// Memory for points in megabytes.
    pub memory: f64,
    /// Fewer points while the camera moves, if the graphics card can't keep up.
    pub smooth: bool,
    pub full_density: bool,
    pub window: Option<[f32; 2]>,
    pub maximized: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: Theme::Dark,
            panel: true,
            ramp: Ramp::Turbo,
            adaptive: true,
            fill: 1.0,
            size: 2.0,
            round: true,
            shading: true,
            shading_strength: 1.0,
            backdrop: Backdrop::Window,
            budget: 8.0,
            spacing: 1.2,
            memory: 1536.0,
            smooth: true,
            full_density: true,
            window: None,
            maximized: false,
        }
    }
}

impl Settings {
    fn path() -> PathBuf {
        system::settings_folder().join("settings.json")
    }

    pub fn load() -> Self {
        let text = std::fs::read_to_string(Self::path()).unwrap_or_default();
        // one bad value doesn't cost the others
        let mut s: Self = serde_json::from_str(&text).unwrap_or_else(|_| Self::from_parts(&text));
        let d = Self::default();
        let within = |v: &mut f64, lo: f64, hi: f64, or: f64| *v = if v.is_finite() { v.clamp(lo, hi) } else { or };
        within(&mut s.fill, 0.3, 3.0, d.fill);
        within(&mut s.size, 1.0, 12.0, d.size);
        within(&mut s.shading_strength, 0.1, 3.0, d.shading_strength);
        within(&mut s.budget, 0.5, 60.0, d.budget);
        within(&mut s.spacing, 0.5, 6.0, d.spacing);
        within(&mut s.memory, 256.0, 16_384.0, d.memory);
        s.window = s.window.filter(|w| w.iter().all(|v| v.is_finite() && (400.0..=10_000.0).contains(v)));
        s
    }

    fn from_parts(text: &str) -> Self {
        let Ok(serde_json::Value::Object(parts)) = serde_json::from_str(text) else { return Self::default() };
        let Ok(serde_json::Value::Object(mut all)) = serde_json::to_value(Self::default()) else { return Self::default() };
        for (k, v) in parts {
            let mut attempt = all.clone();
            attempt.insert(k, v);
            if serde_json::from_value::<Self>(serde_json::Value::Object(attempt.clone())).is_ok() {
                all = attempt;
            }
        }
        serde_json::from_value(serde_json::Value::Object(all)).unwrap_or_default()
    }

    pub fn save(&self) {
        store("settings.json", self);
    }
}

fn store(name: &str, value: &impl Serialize) {
    let folder = system::settings_folder();
    let _ = std::fs::create_dir_all(&folder);
    if let Ok(text) = serde_json::to_string_pretty(value) {
        // not worth a message if it fails
        let _ = system::write_safely(&folder.join(name), text.as_bytes());
    }
}

const MOST: usize = 10;

/// Clouds opened before, the last one first.
pub fn load_recent() -> Vec<Location> {
    let read = |p: PathBuf| std::fs::read_to_string(p).ok();
    let folder = system::settings_folder();
    // the first version of this program had another name
    let text = read(folder.join("recent.json")).or_else(|| read(folder.with_file_name("COPCViewer").join("recent.json")));
    let list: Vec<String> = text.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    list.iter().map(|t| Location::parse(t)).take(MOST).collect()
}

/// Puts a cloud at the top of the list. Links with a query are left out: it is often a key that is valid for a while.
pub fn remember(list: &mut Vec<Location>, cloud: &Location) {
    if cloud.has_query() {
        return;
    }
    list.retain(|l| l != cloud);
    list.insert(0, cloud.clone());
    list.truncate(MOST);
    save_recent(list);
}

pub fn save_recent(list: &[Location]) {
    let text = |l: &Location| match l {
        Location::File(p) => p.display().to_string(),
        Location::Url(u) => u.clone(),
    };
    store("recent.json", &list.iter().map(text).collect::<Vec<_>>());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_bad_value_leaves_the_rest() {
        let s = Settings::from_parts(r#"{"theme":"light","budget":"many","size":4.5,"unknown":1}"#);
        assert_eq!((s.theme, s.budget, s.size), (Theme::Light, 8.0, 4.5));
        assert_eq!(Settings::from_parts("nonsense"), Settings::default());
        let text = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&text).unwrap(), s);
    }
}
