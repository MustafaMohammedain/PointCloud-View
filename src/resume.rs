//! How a scene was left: the view, the colours, what was cut away and what was measured. The cards on the start page bring
//! it back with the scene. Whoever opens the same files in another way starts afresh.

use eframe::egui;
use glam::DVec3;
use serde::{Deserialize, Serialize};

use crate::colour::Mode;
use crate::notes::SavedView;
use crate::octree::Aabb;
use crate::preview;
use crate::source::location::Location;
use crate::system;
use crate::tools::{Shape, Strip};
use crate::world::{pose_of, saved_view, ClipBox, Compare, World};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Cut {
    on: bool,
    inverted: bool,
    min: [f64; 3],
    max: [f64; 3],
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Left {
    view: Option<SavedView>,
    mode: Option<Mode>,
    /// Ranges that the user has set. The others follow the data.
    elevation: Option<(f64, f64)>,
    intensity: Option<(f64, f64)>,
    brightness: Option<f32>,
    repeat: Option<f64>,
    classes: Option<[u32; 8]>,
    clip: Option<Cut>,
    slice: Option<(f64, f64)>,
    front: Option<f64>,
    /// Clouds on the left and on the right, and the place of the line between them.
    compare: Option<(String, String, f64)>,
    hidden: Vec<String>,
    measurements: Vec<(String, Vec<[f64; 3]>)>,
    /// The line and the width of the profile.
    profile: Option<(Vec<[f64; 3]>, f64)>,
}

impl Left {
    pub fn of(w: &World) -> Self {
        let place = |id: u32| w.layer(id).map(|l| l.source.info().location.to_string());
        let c = &w.colours;
        let clip = &w.clip;
        Self {
            view: Some(saved_view(&w.camera)),
            mode: Some(c.mode),
            elevation: (!w.auto_elevation).then_some(c.elevation),
            intensity: (!w.auto_intensity).then_some(c.intensity),
            brightness: (c.brightness != 1.0).then_some(c.brightness),
            repeat: (c.repeat > 1.0).then_some(c.repeat),
            classes: (w.classes.classes != [u32::MAX; 8]).then_some(w.classes.classes),
            clip: clip.on.then(|| Cut { on: true, inverted: clip.inverted, min: clip.area.min.to_array(), max: clip.area.max.to_array() }),
            slice: w.slice.on.then_some((w.slice.low, w.slice.high)),
            front: w.front.on.then_some(w.front.share),
            compare: w.compare.and_then(|c| Some((place(c.left)?, place(c.right)?, c.at))),
            hidden: w.layers.iter().filter(|l| !l.visible).map(|l| l.source.info().location.to_string()).collect(),
            measurements: w
                .measurements
                .iter()
                .map(|m| (Shape::ALL.iter().find(|s| s.0 == m.shape).map_or("", |s| s.1).to_string(), m.points.iter().map(DVec3::to_array).collect()))
                .collect(),
            profile: w.profile.as_ref().map(|p| (p.strip.line.iter().map(DVec3::to_array).collect(), p.strip.width)),
        }
    }

    /// Everything that doesn't depend on which clouds there are. To be called for the first one, so that it is seen the
    /// right way from the start.
    pub fn look(&self, w: &mut World) {
        if let Some(v) = &self.view {
            let (pose, parallel) = pose_of(v);
            w.camera.parallel = parallel;
            w.camera.pose = pose;
        }
        let c = &mut w.colours;
        c.mode = self.mode.unwrap_or(c.mode);
        c.brightness = self.brightness.unwrap_or(1.0).clamp(0.4, 2.5);
        c.repeat = self.repeat.unwrap_or(1.0).clamp(1.0, 60.0);
        if let Some(e) = self.elevation.filter(|e| e.0 <= e.1) {
            c.elevation = e;
            w.auto_elevation = false;
        }
        if let Some(i) = self.intensity.filter(|i| i.0 <= i.1) {
            c.intensity = i;
            w.auto_intensity = false;
        }
        w.classes.classes = self.classes.unwrap_or([u32::MAX; 8]);
        if let Some(cut) = &self.clip {
            let area = Aabb::new(DVec3::from_array(cut.min), DVec3::from_array(cut.max));
            if area.is_valid() {
                w.clip = ClipBox { on: cut.on, inverted: cut.inverted, area };
            }
        }
        if let Some((low, high)) = self.slice.filter(|s| s.0 <= s.1) {
            (w.slice.on, w.slice.low, w.slice.high) = (true, low, high);
        }
        if let Some(share) = self.front {
            (w.front.on, w.front.share) = (true, share.clamp(0.05, 1.2));
        }
    }

    /// The rest, once all clouds are there.
    pub fn complete(&self, w: &mut World, ctx: &egui::Context) {
        let find = |w: &World, place: &str| w.layers.iter().find(|l| l.source.info().location.to_string() == place).map(|l| l.id);
        for l in &mut w.layers {
            l.visible = !self.hidden.contains(&l.source.info().location.to_string());
        }
        w.changed_clouds();
        w.colours.mode = self.mode.filter(|m| w.modes().iter().any(|(k, _)| k == m)).unwrap_or(w.colours.mode);
        w.check_mode();
        if let Some((a, b, at)) = &self.compare {
            if let (Some(left), Some(right)) = (find(w, a), find(w, b)) {
                w.compare = Some(Compare { left, right, at: at.clamp(0.0, 1.0) });
            }
        }
        for (shape, points) in &self.measurements {
            if let Some((shape, _)) = Shape::ALL.into_iter().find(|s| s.1 == shape) {
                w.add_measurement(shape, points.iter().copied().map(DVec3::from_array).collect());
            }
        }
        if let Some((line, width)) = self.profile.as_ref().filter(|p| p.0.len() > 1) {
            w.strip_width = width.clamp(0.02, 500.0);
            w.start_profile(ctx, Strip { line: line.iter().copied().map(DVec3::from_array).collect(), width: w.strip_width });
            w.profile_view.open = true;
        }
        // another file may have taken the place of the old one
        let b = w.bounds();
        if b.gap(&Aabb::new(w.camera.pose.target, w.camera.pose.target)) > b.max_extent() * 3.0 {
            w.fit();
        }
    }

    pub fn store(&self, scene: &[Location]) {
        let file = preview::file(scene, "json");
        if let (Ok(text), Some(folder)) = (serde_json::to_string(self), file.parent()) {
            // not worth a message if it fails
            let _ = std::fs::create_dir_all(folder);
            let _ = system::write_safely(&file, text.as_bytes());
        }
    }

    pub fn load(scene: &[Location]) -> Option<Self> {
        serde_json::from_slice(&std::fs::read(preview::file(scene, "json")).ok()?).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::Notes;
    use crate::settings::Settings;
    use crate::source::{open_path, Progress};
    use std::time::Duration;

    #[test]
    fn a_scene_comes_back_as_it_was() {
        let p = std::env::temp_dir().join(format!("pcv_resume_{}.xyz", std::process::id()));
        let text: String = (0..400).map(|i| format!("{} {} {}\n", i % 20, i / 20, i % 3)).collect();
        std::fs::write(&p, text).unwrap();
        let ctx = egui::Context::default();
        let open = || {
            let mut w = World::new(&Settings::default());
            let source = open_path(&p, &Progress::default()).unwrap();
            let notes = Notes::open(&source.info().location, &source.info().display_name);
            w.add(&ctx, source, notes, None, Duration::ZERO, None);
            w
        };
        let mut w = open();
        w.camera.pose.distance = 7.5;
        w.camera.parallel = true;
        w.colours.mode = Mode::Elevation;
        (w.colours.elevation, w.auto_elevation) = ((0.5, 1.5), false);
        w.classes.set_class(0, false);
        w.clip = ClipBox { on: true, inverted: true, area: Aabb::new(DVec3::ZERO, DVec3::splat(4.0)) };
        (w.slice.on, w.slice.low, w.slice.high) = (true, 0.2, 0.9);
        w.add_measurement(Shape::Path, vec![DVec3::ZERO, DVec3::X, DVec3::ONE]);
        w.add_measurement(Shape::Circle, vec![DVec3::ZERO, DVec3::X, DVec3::Y]);
        w.start_profile(&ctx, Strip { line: vec![DVec3::ZERO, DVec3::new(5.0, 5.0, 0.0)], width: 0.5 });
        let left = Left::of(&w);
        let text = serde_json::to_string(&left).unwrap();
        let read: Left = serde_json::from_str(&text).unwrap();
        assert_eq!(read, left);

        let mut again = open();
        read.look(&mut again);
        read.complete(&mut again, &ctx);
        let same = Left::of(&again);
        assert_eq!((same.measurements, same.profile, same.clip), (left.measurements, left.profile, left.clip));
        assert_eq!((same.slice, same.classes, same.elevation, same.mode), (left.slice, left.classes, left.elevation, left.mode));
        assert!((again.camera.pose.target - w.camera.pose.target).length() < 1e-9 && again.camera.parallel);
        assert!((again.camera.pose.distance - 7.5).abs() < 1e-9);
        // a file from another version, or a broken one
        assert_eq!(serde_json::from_str::<Left>("{}").unwrap(), Left::default());
        assert!(serde_json::from_str::<Left>("{\"view\":3}").is_err());
        // the data is somewhere else now
        let mut far = left_with_view(DVec3::splat(1e6));
        far.mode = None;
        let mut w = open();
        far.look(&mut w);
        far.complete(&mut w, &ctx);
        assert!(w.camera.is_flying() || w.bounds().gap(&Aabb::new(w.camera.pose.target, w.camera.pose.target)) < 100.0);
        std::fs::remove_file(&p).unwrap();
    }

    fn left_with_view(target: DVec3) -> Left {
        let view = SavedView { position: (target + DVec3::Z).to_array(), focal: target.to_array(), up: [0.0, 1.0, 0.0], parallel: false, scale: 1.0, angle: 45.0, other: Default::default() };
        Left { view: Some(view), ..Default::default() }
    }
}
