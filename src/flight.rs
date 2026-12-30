//! Travels along a line: a pipeline, a road or a river. The user can turn and zoom on the way.

use std::f64::consts::{PI, TAU};
use std::time::Instant;

use glam::{DVec2, DVec3};

use crate::camera::{Camera, Pose};
use crate::tools::Strip;

pub struct Flight {
    line: Strip,
    pub length: f64,
    /// Metres from the start.
    pub along: f64,
    /// Metres per second.
    pub speed: f64,
    pub playing: bool,
    last: Instant,
    /// Direction from the place on the line to the eye, compared with the way ahead.
    turn: f64,
    /// The pose that was set last, to notice when the user changes it.
    set: Option<Pose>,
}

impl Flight {
    /// `None` if the line has no length.
    pub fn new(line: Vec<DVec3>, camera: &mut Camera) -> Option<Self> {
        let line = Strip { line, width: 0.0 };
        let length = line.length();
        if length <= 0.0 {
            return None;
        }
        // from behind and above, close enough to see details
        let distance = (length * 0.25).clamp(8.0, 60.0);
        let mut f = Self { line, length, along: 0.0, speed: distance * 0.35, playing: true, last: Instant::now(), turn: PI, set: None };
        let pose = f.pose(&Pose { target: DVec3::ZERO, distance, yaw: 0.0, pitch: 0.42 })?;
        camera.go(pose, true);
        Some(f)
    }

    pub fn is_along(&self, line: &[DVec3]) -> bool {
        self.line.line == line
    }

    /// The way ahead, evened out so that the camera doesn't jerk at a bend.
    fn heading(&self, distance: f64) -> Option<f64> {
        let reach = (distance * 0.6).max(1.0);
        let (a, b) = (self.line.at((self.along - reach).max(0.0))?.0, self.line.at((self.along + reach).min(self.length))?.0);
        let d = (b - a).truncate();
        let d = if d.length() > 1e-6 { d } else { self.line.at(self.along)?.1 };
        Some(d.y.atan2(d.x))
    }

    fn pose(&mut self, now: &Pose) -> Option<Pose> {
        let (target, _): (DVec3, DVec2) = self.line.at(self.along)?;
        let pose = Pose { target, yaw: (self.heading(now.distance)? + self.turn).rem_euclid(TAU), ..*now };
        self.set = Some(pose);
        Some(pose)
    }

    /// Moves on. True while the picture changes.
    pub fn tick(&mut self, camera: &mut Camera) -> bool {
        let step = self.last.elapsed().as_secs_f64().min(0.1);
        self.last = Instant::now();
        if camera.is_flying() {
            // on the way to the start
            return true;
        }
        // the user has turned the view: keep it that way
        if let (Some(set), Some(heading)) = (self.set, self.heading(camera.pose.distance)) {
            if (camera.pose.yaw - set.yaw).abs() > 1e-9 {
                self.turn = (camera.pose.yaw - heading).rem_euclid(TAU);
            }
        }
        if self.playing {
            self.along += self.speed * step;
            if self.along >= self.length {
                self.along = self.length;
                self.playing = false;
            }
        }
        if let Some(pose) = self.pose(&camera.pose.clone()) {
            if pose != camera.pose {
                camera.go(pose, false);
                return true;
            }
        }
        self.playing
    }

    /// Goes on, from the start again if it has reached the end.
    pub fn play(&mut self) {
        self.playing = !self.playing;
        if self.playing && self.along >= self.length {
            self.along = 0.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::octree::Aabb;

    #[test]
    fn follows_the_line_and_keeps_what_the_user_does() {
        let mut c = Camera::new(Aabb::new(DVec3::ZERO, DVec3::splat(500.0)), false);
        assert!(Flight::new(vec![DVec3::ONE, DVec3::ONE], &mut c).is_none());
        let mut f = Flight::new(vec![DVec3::ZERO, DVec3::X * 200.0, DVec3::new(200.0, 200.0, 0.0)], &mut c).unwrap();
        while c.tick() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        f.playing = false;
        f.along = 80.0;
        assert!(f.tick(&mut c));
        assert!(c.pose.target.distance(DVec3::X * 80.0) < 1e-9);
        // it looks to the east, from the west
        assert!(c.pose.axes().2.x > 0.8 && c.pose.axes().2.y.abs() < 1e-6, "{}", c.pose.axes().2);
        assert!(!f.tick(&mut c), "nothing changes while it stands");
        // seen from the side now, also after the bend
        c.orbit(DVec2::new(100.0, 0.0), c.pose.target);
        let before = c.pose.yaw;
        f.tick(&mut c);
        assert!((c.pose.yaw - before).abs() < 1e-9);
        f.along = 390.0;
        f.tick(&mut c);
        assert!(((c.pose.yaw - before).rem_euclid(TAU) - PI / 2.0).abs() < 1e-6, "{} {before}", c.pose.yaw);
        assert!(c.pose.target.distance(DVec3::new(200.0, 190.0, 0.0)) < 1e-9);
        f.along = f.length;
        f.play();
        assert!(f.playing && f.along == 0.0);
    }
}
