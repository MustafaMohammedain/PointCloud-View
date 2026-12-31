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
    /// Dark at the top and lighter below, or the other way round in the light theme.
    Studio,
    Sky,
    Black,
    White,
}

/// Who chooses how many points are drawn.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Detail {
    /// A point for every pixel, as far as the computer can take it. See `tuner.rs`.
    Auto,
    /// Finer than the screen, at the cost of speed.
    Highest,
    /// The user, with the numbers below.
    Own,
}

/// Files of older versions have no number.
const VERSION: u32 = 5;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub version: u32,
    pub theme: Theme,
    pub panel: bool,
    pub ramp: Ramp,
    pub reverse: bool,
    /// Even steps in the colour ramp, 0 for a smooth one.
    pub steps: u32,
    /// Points as large as the gaps around them, instead of one size for all.
    pub adaptive: bool,
    /// Share of the gap that an adaptive point covers.
    pub fill: f64,
    /// Size of all points in pixels, if they are not adaptive.
    pub size: f64,
    /// Fills the small gaps that are left between the points of a surface.
    pub close_gaps: bool,
    pub round: bool,
    /// Leaves out points far away from any surface.
    pub hide_alone: bool,
    pub shading: bool,
    pub shading_strength: f64,
    /// Light from one side, which shows the shape of the ground.
    pub relief: bool,
    pub relief_strength: f64,
    pub contours: bool,
    /// Distance between the contour lines, 0 to follow the scale.
    pub contour_interval: f64,
    pub backdrop: Backdrop,
    pub detail: Detail,
    /// Millions of points in one picture. This and the next two only count for `Detail::Own`.
    pub budget: f64,
    /// Distance between points that is aimed for, in pixels.
    pub spacing: f64,
    /// Memory for points in megabytes.
    pub memory: f64,
    /// Fewer points while the camera moves, if the graphics card can't keep up.
    pub smooth: bool,
    pub full_density: bool,
    /// Tells about COPC when a file has to be read completely and that takes a while.
    pub suggest_copc: bool,
    pub window: Option<[f32; 2]>,
    pub maximized: bool,
    /// Ask once a day whether there is a newer version.
    pub look_for_updates: bool,
    /// The day of the last question, see `update.rs`.
    pub looked_on: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: VERSION,
            theme: Theme::Dark,
            panel: true,
            ramp: Ramp::Aurora,
            reverse: false,
            steps: 0,
            adaptive: true,
            fill: 0.5,
            size: 2.0,
            close_gaps: true,
            round: true,
            hide_alone: false,
            shading: true,
            shading_strength: 1.0,
            relief: true,
            relief_strength: 0.6,
            contours: false,
            contour_interval: 0.0,
            backdrop: Backdrop::Studio,
            detail: Detail::Auto,
            budget: 20.0,
            spacing: 1.0,
            memory: 2048.0,
            smooth: true,
            full_density: true,
            suggest_copc: true,
            window: None,
            maximized: true,
            look_for_updates: false,
            looked_on: 0,
        }
    }
}

impl Settings {
    fn path() -> PathBuf {
        system::settings_folder().join("settings.json")
    }

    pub fn load() -> Self {
        Self::parse(&std::fs::read_to_string(Self::path()).unwrap_or_default())
    }

    fn parse(text: &str) -> Self {
        // one bad value doesn't cost the others
        let mut s = Self::from_parts(text);
        let d = Self::default();
        if s.version < 4 {
            // Small points were the way around large ones in the air. Those are gone.
            (s.fill, s.adaptive, s.backdrop) = (d.fill, d.adaptive, d.backdrop);
        }
        if s.version < 5 {
            // Until then the first start was in a small window, which was remembered as if it had been chosen.
            s.maximized = true;
        }
        s.version = VERSION;
        let within = |v: &mut f64, lo: f64, hi: f64, or: f64| *v = if v.is_finite() { v.clamp(lo, hi) } else { or };
        within(&mut s.fill, 0.3, 3.0, d.fill);
        within(&mut s.size, 1.0, 12.0, d.size);
        within(&mut s.shading_strength, 0.1, 3.0, d.shading_strength);
        within(&mut s.relief_strength, 0.1, 1.0, d.relief_strength);
        within(&mut s.contour_interval, 0.0, 1000.0, d.contour_interval);
        // what is too much for this computer is only known once its card is, see `tuner.rs`
        within(&mut s.budget, 0.5, 1e5, d.budget);
        within(&mut s.spacing, 0.3, 6.0, d.spacing);
        within(&mut s.memory, 256.0, 4e6, d.memory);
        s.steps = s.steps.min(64);
        s.window = s.window.filter(|w| w.iter().all(|v| v.is_finite() && (400.0..=10_000.0).contains(v)));
        s
    }

    fn from_parts(text: &str) -> Self {
        let Ok(serde_json::Value::Object(mut parts)) = serde_json::from_str(text) else { return Self::default() };
        let Ok(serde_json::Value::Object(mut all)) = serde_json::to_value(Self::default()) else { return Self::default() };
        parts.entry("version").or_insert(0.into());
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

const MOST: usize = 12;

/// Clouds that were open together.
pub type Scene = Vec<Location>;

/// One cloud is stored as a text, several ones as a list of them.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Stored {
    One(String),
    Several(Vec<String>),
}

fn read_scenes(text: &str) -> Vec<Scene> {
    let list: Vec<Stored> = serde_json::from_str(text).unwrap_or_default();
    let scene = |s: &Stored| match s {
        Stored::One(t) => vec![Location::parse(t)],
        Stored::Several(all) => all.iter().map(|t| Location::parse(t)).collect(),
    };
    list.iter().map(scene).filter(|s| !s.is_empty()).take(MOST).collect()
}

fn write_scenes(list: &[Scene]) -> Vec<Stored> {
    let text = |l: &Location| match l {
        Location::File(p) => p.display().to_string(),
        Location::Url(u) => u.clone(),
    };
    list.iter().map(|s| if let [one] = s.as_slice() { Stored::One(text(one)) } else { Stored::Several(s.iter().map(text).collect()) }).collect()
}

/// Scenes opened before, the last one first.
pub fn load_recent() -> Vec<Scene> {
    let read = |p: PathBuf| std::fs::read_to_string(p).ok();
    let folder = system::settings_folder();
    // the first version of this program had another name
    let text = read(folder.join("recent.json")).or_else(|| read(folder.with_file_name("COPCViewer").join("recent.json")));
    read_scenes(&text.unwrap_or_default())
}

/// Puts a scene at the top of the list. Links with a query are left out: it is often a key that is valid for a while.
pub fn remember(list: &mut Vec<Scene>, scene: &[Location]) {
    if scene.is_empty() || scene.iter().any(Location::has_query) {
        return;
    }
    let same = |a: &Scene| a.len() == scene.len() && a.iter().all(|l| scene.contains(l));
    list.retain(|s| !same(s));
    list.insert(0, scene.to_vec());
    list.truncate(MOST);
    save_recent(list);
}

pub fn save_recent(list: &[Scene]) {
    store("recent.json", &write_scenes(list));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_bad_value_leaves_the_rest() {
        let s = Settings::parse(r#"{"theme":"light","budget":"many","size":4.5,"unknown":1,"memory":1e9}"#);
        assert_eq!((s.theme, s.budget, s.size, s.memory), (Theme::Light, 20.0, 4.5, 4e6));
        assert_eq!(Settings::parse("nonsense"), Settings::default());
        assert_eq!(Settings::parse(&serde_json::to_string(&s).unwrap()), s);
    }

    #[test]
    fn scenes_of_one_and_several_clouds_are_kept() {
        let old = read_scenes(r#"["/data/a.copc.laz", "https://h.net/b.copc.laz"]"#);
        assert_eq!(old, [vec![Location::parse("/data/a.copc.laz")], vec![Location::parse("https://h.net/b.copc.laz")]]);
        let all = vec![old[0].clone(), vec![old[0][0].clone(), old[1][0].clone()]];
        let text = serde_json::to_string(&write_scenes(&all)).unwrap();
        assert!(text.starts_with("[\"/data/a.copc.laz\",["), "{text}");
        assert_eq!(read_scenes(&text), all);
        assert!(read_scenes("nonsense").is_empty());
    }

    #[test]
    fn small_points_of_an_older_version_are_reset_once() {
        let old = r#"{"theme":"light","ramp":"Turbo","fill":0.3,"budget":60.0,"backdrop":"Black"}"#;
        let mut s = Settings::parse(old);
        assert_eq!((s.fill, s.ramp, s.budget, s.detail), (0.5, Ramp::Turbo, 60.0, Detail::Auto));
        s.fill = 0.4;
        assert_eq!(Settings::parse(&serde_json::to_string(&s).unwrap()).fill, 0.4);
        // what was chosen in version 4 stays
        assert_eq!(Settings::parse(r#"{"version":4,"fill":0.3}"#).fill, 0.3);
    }

    #[test]
    fn the_window_fills_the_screen_until_another_size_is_chosen() {
        assert!(Settings::parse("").maximized);
        let mut s = Settings::parse(r#"{"version":4,"maximized":false,"window":[1440.0,880.0]}"#);
        assert!(s.maximized);
        s.maximized = false;
        let again = Settings::parse(&serde_json::to_string(&s).unwrap());
        assert_eq!((again.maximized, again.window), (false, Some([1440.0, 880.0])));
    }
}
