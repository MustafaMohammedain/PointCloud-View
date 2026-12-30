//! The camera: it orbits, pans and zooms around the point under the cursor, in world coordinates (z is up).

use std::f64::consts::{FRAC_PI_2, PI, TAU};
use std::time::{Duration, Instant};

use glam::{DMat3, DVec2, DVec3, DVec4, Mat4, Vec3};

use crate::octree::Aabb;

const FLIGHT: Duration = Duration::from_millis(280);
pub const FIELD_OF_VIEW: f64 = 45.0 * PI / 180.0;

/// The part of the camera that a flight changes and that a finding stores.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Pose {
    pub target: DVec3,
    /// From the eye to the target. In a parallel view it sets the scale, as if it was a perspective one.
    pub distance: f64,
    /// Direction from the target to the eye, counted from east to north.
    pub yaw: f64,
    /// Height of the eye above the horizon: a quarter turn looks straight down.
    pub pitch: f64,
}

/// Which way the standard views look.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Preset {
    Plan,
    Front,
    Side,
    Oblique,
}

impl Preset {
    pub fn angles(self) -> (f64, f64) {
        match self {
            // north is up, east is right
            Preset::Plan => (-FRAC_PI_2, FRAC_PI_2),
            // from the south to the north
            Preset::Front => (-FRAC_PI_2, 0.0),
            // from the east to the west
            Preset::Side => (0.0, 0.0),
            Preset::Oblique => (-0.93, 0.54),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Camera {
    pub pose: Pose,
    pub parallel: bool,
    /// Box around the cloud.
    bounds: Aabb,
    flight: Option<(Pose, Pose, Instant)>,
    /// The whole cloud is in view and nobody has moved the camera since.
    fitted: bool,
}

/// Everything needed to draw one picture and to convert between the picture and the world.
#[derive(Clone, Debug)]
pub struct View {
    /// Coordinates sent to the graphics card are relative to this point, which keeps them exact.
    pub origin: DVec3,
    pub eye: DVec3,
    pub right: DVec3,
    pub up: DVec3,
    pub forward: DVec3,
    pub parallel: bool,
    /// Size of the picture in pixels.
    pub size: DVec2,
    /// Pixels per metre at a depth of 1 m, or everywhere in a parallel view.
    pub scale: f64,
    /// Nearest and farthest depth. A perspective view has no farthest one.
    pub near: f64,
    pub far: f64,
    /// Everything nearer than this depth is left out, to look through what is in front.
    pub front: f64,
}

impl Default for Camera {
    fn default() -> Self {
        let bounds = Aabb::new(DVec3::splat(-1.0), DVec3::splat(1.0));
        let (yaw, pitch) = Preset::Oblique.angles();
        let pose = Pose { target: DVec3::ZERO, distance: 5.0, yaw, pitch };
        Self { pose, parallel: false, bounds, flight: None, fitted: true }
    }
}

impl Pose {
    /// (right, up, forward). Also defined when looking straight down.
    pub fn axes(&self) -> (DVec3, DVec3, DVec3) {
        let ((sy, cy), (sp, cp)) = (self.yaw.sin_cos(), self.pitch.sin_cos());
        (DVec3::new(-sy, cy, 0.0), DVec3::new(-sp * cy, -sp * sy, cp), DVec3::new(-cp * cy, -cp * sy, -sp))
    }

    pub fn eye(&self) -> DVec3 {
        self.target - self.axes().2 * self.distance
    }

    fn blend(a: &Pose, b: &Pose, t: f64) -> Pose {
        Pose {
            target: a.target.lerp(b.target, t),
            // equal steps of zoom
            distance: (a.distance.ln() + (b.distance.ln() - a.distance.ln()) * t).exp(),
            yaw: a.yaw + (b.yaw - a.yaw) * t,
            pitch: a.pitch + (b.pitch - a.pitch) * t,
        }
    }
}

/// The room for a cloud in a picture of this size, from the middle to the edges, where half the height is 1. The controls
/// at the edges stay free.
pub fn room(size: DVec2) -> DVec2 {
    let free = DVec2::new(72.0, 30.0).min(size * 0.15);
    (size - 2.0 * free) / size.y.max(1.0)
}

impl Camera {
    pub fn new(bounds: Aabb, parallel: bool) -> Self {
        Self { bounds, parallel, ..Default::default() }
    }

    /// The box around everything that can be seen.
    pub fn set_bounds(&mut self, bounds: Aabb) {
        self.bounds = bounds;
    }

    fn radius(&self) -> f64 {
        self.bounds.radius().max(1e-3)
    }

    fn limits(&self) -> (f64, f64) {
        ((self.radius() * 1e-6).clamp(0.002, 0.05), self.radius() * 40.0)
    }

    /// The view of the whole cloud from this direction that fills a picture of this shape.
    fn fitting(&self, yaw: f64, pitch: f64, room: DVec2) -> Pose {
        let mut pose = Pose { target: self.bounds.center(), distance: 1.0, yaw, pitch };
        let (right, up, forward) = pose.axes();
        let tan = (FIELD_OF_VIEW * 0.5).tan();
        let (tan_h, tan_v) = (tan * room.x.max(0.05), tan * room.y.max(0.05));
        let corner = |i: usize| {
            let s = |bit: usize, lo: f64, hi: f64| if i >> bit & 1 == 1 { hi } else { lo };
            let (lo, hi) = (self.bounds.min, self.bounds.max);
            DVec3::new(s(0, lo.x, hi.x), s(1, lo.y, hi.y), s(2, lo.z, hi.z))
        };
        // the distance depends on the middle of the picture and the other way round, so go back and forth
        for _ in 0..12 {
            let (mut lo, mut hi) = (DVec2::splat(f64::MAX), DVec2::splat(f64::MIN));
            let mut distance = 0.0f64;
            for i in 0..8 {
                let d = corner(i) - pose.target;
                let (x, y, z) = (d.dot(right), d.dot(up), d.dot(forward));
                let depth = if self.parallel { 0.0 } else { z };
                distance = distance.max(x.abs() / tan_h - depth).max(y.abs() / tan_v - depth);
            }
            pose.distance = distance.max(self.radius() * 1e-3);
            for i in 0..8 {
                let d = corner(i) - pose.target;
                let depth = if self.parallel { pose.distance } else { (pose.distance + d.dot(forward)).max(1e-9) };
                let p = DVec2::new(d.dot(right), d.dot(up)) / depth;
                lo = lo.min(p);
                hi = hi.max(p);
            }
            let middle = (lo + hi) * 0.5 * pose.distance;
            pose.target += right * middle.x + up * middle.y;
        }
        pose
    }

    /// Shows the whole cloud. `animate` is off for a cloud that has just been opened.
    pub fn fit(&mut self, room: DVec2, animate: bool) {
        let pose = self.fitting(self.pose.yaw, self.pose.pitch, room);
        self.go(pose, animate);
        self.fitted = true;
    }

    /// Shows a part of the scene from the present direction.
    pub fn fit_box(&mut self, b: Aabb, room: DVec2, animate: bool) {
        let part = Self { bounds: b, ..self.clone() };
        self.go(part.fitting(self.pose.yaw, self.pose.pitch, room), animate);
    }

    /// Turns to a standard view: of the whole cloud if that is what is shown, otherwise of the place looked at.
    pub fn look(&mut self, preset: Preset, room: DVec2, animate: bool) {
        let (yaw, pitch) = preset.angles();
        let fitted = self.fitted;
        let pose = if fitted { self.fitting(yaw, pitch, room) } else { Pose { yaw, pitch, ..self.pose } };
        self.go(pose, animate);
        self.fitted = fitted;
    }

    /// Turns the plan view so that north is up, and keeps everything else.
    pub fn north_up(&mut self) {
        let pose = Pose { yaw: -FRAC_PI_2, ..self.pose };
        let fitted = self.fitted;
        self.go(pose, true);
        self.fitted = fitted;
    }

    /// Flies to a pose, the short way round.
    pub fn go(&mut self, mut to: Pose, animate: bool) {
        let (min, max) = self.limits();
        to.distance = to.distance.clamp(min, max);
        let turn = (to.yaw - self.pose.yaw + PI).rem_euclid(TAU) - PI;
        self.fitted = false;
        if animate {
            to.yaw = self.pose.yaw + turn;
            self.flight = Some((self.pose, to, Instant::now()));
        } else {
            self.pose = to;
            self.flight = None;
        }
    }

    pub fn is_flying(&self) -> bool {
        self.flight.is_some()
    }

    /// Moves on with a flight. True while there is one.
    pub fn tick(&mut self) -> bool {
        let Some((from, to, start)) = &self.flight else { return false };
        let t = start.elapsed().as_secs_f64() / FLIGHT.as_secs_f64();
        if t >= 1.0 {
            self.pose = *to;
            self.flight = None;
        } else {
            self.pose = Pose::blend(from, to, 1.0 - (1.0 - t).powi(3));
        }
        true
    }

    /// The user takes over: a flight ends where it is.
    fn take_over(&mut self) {
        self.tick();
        self.flight = None;
        self.fitted = false;
    }

    /// Puts the target at the depth of `anchor`, without a change to the picture. Panning then follows the cursor
    /// exactly, and the speed fits what is under it.
    pub fn anchor(&mut self, anchor: DVec3) {
        self.take_over();
        let (_, _, forward) = self.pose.axes();
        let depth = (anchor - self.pose.eye()).dot(forward);
        if self.parallel {
            self.pose.target += forward * (anchor - self.pose.target).dot(forward);
        } else if depth > self.limits().0 {
            self.pose.target = self.pose.eye() + forward * depth;
            self.pose.distance = depth;
        }
    }

    /// Turns by a drag of this many points. The picture turns around `pivot`.
    pub fn orbit(&mut self, drag: DVec2, pivot: DVec3) {
        self.take_over();
        const PER_POINT: f64 = 0.0055;
        let axes = |p: &Pose| {
            let (r, u, f) = p.axes();
            DMat3::from_cols(r, u, f)
        };
        let before = axes(&self.pose);
        self.pose.yaw = (self.pose.yaw - drag.x * PER_POINT).rem_euclid(TAU);
        self.pose.pitch = (self.pose.pitch + drag.y * PER_POINT).clamp(-FRAC_PI_2, FRAC_PI_2);
        let turn = axes(&self.pose) * before.transpose();
        self.pose.target = pivot + turn * (self.pose.target - pivot);
    }

    /// Moves by a drag of this many points in a picture of this height.
    pub fn pan(&mut self, drag: DVec2, height: f64) {
        self.take_over();
        let metres = 2.0 * self.pose.distance * (FIELD_OF_VIEW * 0.5).tan() / height.max(1.0);
        let (right, up, _) = self.pose.axes();
        self.pose.target += (up * drag.y - right * drag.x) * metres;
    }

    /// Walks to the right, ahead on the map, and up. A step of 1 is as long as the distance to the target.
    pub fn walk(&mut self, step: DVec3) {
        self.take_over();
        let right = self.pose.axes().0;
        let ahead = DVec3::new(-self.pose.yaw.cos(), -self.pose.yaw.sin(), 0.0);
        self.pose.target += (right * step.x + ahead * step.y + DVec3::Z * step.z) * self.pose.distance;
    }

    /// Makes everything `factor` times larger and keeps `pivot` where it is in the picture.
    pub fn zoom(&mut self, factor: f64, pivot: DVec3) {
        self.take_over();
        let (min, max) = self.limits();
        let distance = (self.pose.distance / factor).clamp(min, max);
        let f = distance / self.pose.distance;
        self.pose.target = pivot + (self.pose.target - pivot) * f;
        self.pose.distance = distance;
    }

    /// Zoom from a button: animated, around the middle of the picture.
    pub fn zoom_step(&mut self, factor: f64) {
        let mut to = self.flight.as_ref().map_or(self.pose, |f| f.1);
        to.distance /= factor;
        self.go(to, true);
    }

    pub fn view(&self, size: DVec2) -> View {
        let size = size.max(DVec2::ONE);
        let (right, up, forward) = self.pose.axes();
        let eye = self.pose.eye();
        let tan = (FIELD_OF_VIEW * 0.5).tan();
        if self.parallel {
            // everything in front of and behind the target is visible, at any scale
            let reach = self.radius() + (self.pose.target - self.bounds.center()).length() + 1.0;
            View {
                origin: self.pose.target,
                eye: self.pose.target - forward * reach,
                right,
                up,
                forward,
                parallel: true,
                size,
                scale: size.y / (2.0 * self.pose.distance * tan),
                near: 0.0,
                far: 2.0 * reach,
                front: 0.0,
            }
        } else {
            View {
                origin: eye,
                eye,
                right,
                up,
                forward,
                parallel: false,
                size,
                scale: size.y / (2.0 * tan),
                near: (self.pose.distance * 0.01).clamp(0.001, 1.0),
                far: f64::INFINITY,
                front: 0.0,
            }
        }
    }

    /// Metres per point of the picture at the target.
    pub fn metres_per_point(&self, height: f64) -> f64 {
        2.0 * self.pose.distance * (FIELD_OF_VIEW * 0.5).tan() / height.max(1.0)
    }

    /// Looking straight down?
    pub fn is_plan(&self) -> bool {
        self.pose.pitch > FRAC_PI_2 - 0.01
    }
}

impl View {
    /// Matrix for coordinates relative to `origin`. The depth is 1 near the eye and 0 far away, because floats have
    /// most of their digits near 0. That gives sharp edges over the whole range.
    pub fn matrix(&self) -> Mat4 {
        let view = Mat4::look_to_rh((self.eye - self.origin).as_vec3(), self.forward.as_vec3(), self.up.as_vec3());
        let (w, h) = (self.size.x / self.scale * 0.5, self.size.y / self.scale * 0.5);
        let projection = if self.parallel {
            Mat4::orthographic_rh(-w as f32, w as f32, -h as f32, h as f32, self.far as f32, self.near as f32)
        } else {
            Mat4::perspective_infinite_reverse_rh((2.0 * h.atan()) as f32, (w / h) as f32, self.near as f32)
        };
        projection * view
    }

    /// The depth from which on points are visible.
    pub fn nearest(&self) -> f64 {
        self.near.max(self.front)
    }

    pub fn depth(&self, p: DVec3) -> f64 {
        (p - self.eye).dot(self.forward)
    }

    /// Pixels per metre at this depth.
    pub fn pixels_per_metre(&self, depth: f64) -> f64 {
        if self.parallel { self.scale } else { self.scale / depth.max(self.near) }
    }

    /// Place in the picture in pixels, and the depth. `None` behind the eye.
    pub fn project(&self, p: DVec3) -> Option<(DVec2, f64)> {
        let d = p - self.eye;
        let depth = d.dot(self.forward);
        if depth <= self.near {
            return None;
        }
        let s = if self.parallel { self.scale } else { self.scale / depth };
        Some((self.size * 0.5 + DVec2::new(d.dot(self.right), -d.dot(self.up)) * s, depth))
    }

    /// The visible part of a line, in pixels. Lines that pass behind the eye are cut, not dropped.
    pub fn project_line(&self, a: DVec3, b: DVec3) -> Option<(DVec2, DVec2)> {
        let (da, db) = (self.depth(a), self.depth(b));
        let limit = self.near.max(1e-9) * 1.001;
        if da <= limit && db <= limit {
            return None;
        }
        let cut = |inside: DVec3, di: f64, outside: DVec3, d_out: f64| inside + (outside - inside) * ((di - limit) / (di - d_out));
        let (a, b) = if da <= limit {
            (cut(b, db, a, da), b)
        } else if db <= limit {
            (a, cut(a, da, b, db))
        } else {
            (a, b)
        };
        let at = |p: DVec3| {
            let d = p - self.eye;
            let s = if self.parallel { self.scale } else { self.scale / d.dot(self.forward).max(limit * 0.5) };
            self.size * 0.5 + DVec2::new(d.dot(self.right), -d.dot(self.up)) * s
        };
        Some((at(a), at(b)))
    }

    /// Start and direction of the line of sight through a pixel. The direction advances 1 m in depth.
    pub fn ray(&self, pixel: DVec2) -> (DVec3, DVec3) {
        let p = (pixel - self.size * 0.5) / self.scale;
        let across = self.right * p.x - self.up * p.y;
        if self.parallel { (self.eye + across, self.forward) } else { (self.eye, self.forward + across) }
    }

    /// Inward-facing planes (normal, distance) of the visible space, in world coordinates.
    pub fn planes(&self) -> [DVec4; 5] {
        let half = self.size * 0.5 / self.scale;
        let plane = |n: DVec3, at: DVec3| {
            let n = n.normalize();
            n.extend(-n.dot(at))
        };
        let near = plane(self.forward, self.eye + self.forward * self.nearest());
        if self.parallel {
            [
                plane(self.right, self.eye - self.right * half.x),
                plane(-self.right, self.eye + self.right * half.x),
                plane(self.up, self.eye - self.up * half.y),
                plane(-self.up, self.eye + self.up * half.y),
                near,
            ]
        } else {
            [
                plane(self.right + self.forward * half.x, self.eye),
                plane(-self.right + self.forward * half.x, self.eye),
                plane(self.up + self.forward * half.y, self.eye),
                plane(-self.up + self.forward * half.y, self.eye),
                near,
            ]
        }
    }

    /// Nearest depth of the visible part of a box, at least the near plane.
    pub fn nearest_depth(&self, b: &Aabb) -> f64 {
        let f = self.forward;
        let corner = DVec3::new(
            if f.x >= 0.0 { b.min.x } else { b.max.x },
            if f.y >= 0.0 { b.min.y } else { b.max.y },
            if f.z >= 0.0 { b.min.z } else { b.max.z },
        );
        self.depth(corner).max(self.nearest())
    }

    pub fn origin_f32(&self, p: DVec3) -> Vec3 {
        (p - self.origin).as_vec3()
    }
}

/// True if a part of the box may be visible.
pub fn box_in_planes(b: &Aabb, planes: &[DVec4]) -> bool {
    planes.iter().all(|p| {
        let n = p.truncate();
        let corner = DVec3::new(
            if n.x >= 0.0 { b.max.x } else { b.min.x },
            if n.y >= 0.0 { b.max.y } else { b.min.y },
            if n.z >= 0.0 { b.max.z } else { b.min.z },
        );
        n.dot(corner) + p.w >= 0.0
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: DVec2 = DVec2::new(1600.0, 900.0);

    fn camera(parallel: bool) -> Camera {
        let origin = DVec3::new(640_000.0, 2_600_000.0, 100.0);
        let mut c = Camera { parallel, ..Default::default() };
        c.set_bounds(Aabb::new(origin, origin + DVec3::new(3000.0, 180.0, 60.0)));
        c.fit(room(SIZE), false);
        c
    }

    fn corners(b: &Aabb) -> Vec<DVec3> {
        let pick = |i: usize, bit: usize, a: usize| if i >> bit & 1 == 1 { b.max[a] } else { b.min[a] };
        (0..8).map(|i| DVec3::new(pick(i, 0, 0), pick(i, 1, 1), pick(i, 2, 2))).collect()
    }

    #[test]
    fn plan_view_has_north_up_and_east_right() {
        for parallel in [false, true] {
            let mut c = camera(parallel);
            c.look(Preset::Plan, room(SIZE), false);
            let v = c.view(SIZE);
            let at = |d: DVec3| v.project(c.pose.target + d).unwrap().0;
            let o = at(DVec3::ZERO);
            let (e, n) = (at(DVec3::X * 100.0) - o, at(DVec3::Y * 100.0) - o);
            assert!(e.x > 1.0 && e.y.abs() < 1e-6 && n.y < -1.0 && n.x.abs() < 1e-6, "{e} {n}");
            // exactly from above: a mast is a point
            assert!((at(DVec3::Z * 20.0) - o).length() < 1e-6);
        }
    }

    #[test]
    fn fitting_shows_all_corners_and_uses_the_picture() {
        for parallel in [false, true] {
            for preset in [Preset::Oblique, Preset::Plan, Preset::Front, Preset::Side] {
                let mut c = camera(parallel);
                c.look(preset, room(SIZE), false);
                let v = c.view(SIZE);
                let p: Vec<DVec2> = corners(&c.bounds).iter().map(|&p| v.project(p).unwrap().0).collect();
                let (lo, hi) = p.iter().fold((p[0], p[0]), |(l, h), &q| (l.min(q), h.max(q)));
                assert!(lo.x >= 71.9 && lo.y >= 29.9 && hi.x <= SIZE.x - 71.9 && hi.y <= SIZE.y - 29.9, "{preset:?} {lo} {hi}");
                let used = (hi - lo) / SIZE;
                assert!(used.max_element() > 0.85, "{preset:?} {parallel} uses {used}");
            }
        }
    }

    #[test]
    fn matrix_and_projection_agree() {
        for parallel in [false, true] {
            let c = camera(parallel);
            let v = c.view(SIZE);
            let m = v.matrix();
            for p in corners(&c.bounds) {
                let clip = m * v.origin_f32(p).extend(1.0);
                let ndc = clip.truncate() / clip.w;
                assert!((0.0..=1.0).contains(&ndc.z), "{}", ndc.z);
                let px = DVec2::new((ndc.x as f64 * 0.5 + 0.5) * SIZE.x, (0.5 - ndc.y as f64 * 0.5) * SIZE.y);
                let (want, depth) = v.project(p).unwrap();
                assert!((px - want).length() < 0.05, "{px} {want}");
                assert!((clip.w as f64 - if parallel { 1.0 } else { depth }).abs() < 0.01);
                // and back again
                let (o, d) = v.ray(want);
                assert!((o + d * depth - p).length() < 1e-4);
                assert!(box_in_planes(&Aabb::new(p, p), &v.planes()));
            }
            let behind = v.eye - v.forward * 50.0;
            assert!(!box_in_planes(&Aabb::new(behind, behind), &v.planes()));
        }
    }

    #[test]
    fn zoom_and_orbit_keep_the_point_under_the_cursor() {
        for parallel in [false, true] {
            let mut c = camera(parallel);
            let pivot = DVec3::new(640_700.0, 2_600_020.0, 120.0);
            let at = |c: &Camera| c.view(SIZE).project(pivot).unwrap().0;
            let before = at(&c);
            for f in [1.2, 5.0, 100.0, 0.001, 3.0] {
                c.zoom(f, pivot);
                assert!((at(&c) - before).length() < 0.01, "zoom {f}: {} {before}", at(&c));
            }
            c.anchor(pivot);
            assert!((at(&c) - before).length() < 0.01);
            for d in [DVec2::new(120.0, -40.0), DVec2::new(-900.0, 300.0)] {
                c.orbit(d, pivot);
                assert!((at(&c) - before).length() < 0.01, "orbit");
            }
            // panning follows the cursor
            c.pan(DVec2::new(35.0, -12.0), SIZE.y);
            assert!((at(&c) - before - DVec2::new(35.0, -12.0)).length() < 0.01);
        }
    }

    #[test]
    fn zoom_comes_close_and_goes_back() {
        let mut c = camera(false);
        let start = c.pose;
        let pivot = DVec3::new(640_700.0, 2_600_020.0, 120.0);
        c.zoom(1e9, pivot);
        assert!(c.pose.distance < 0.02, "{}", c.pose.distance);
        c.zoom(start.distance.recip() * c.pose.distance, pivot);
        assert!((c.pose.target - start.target).length() < 1e-3 && (c.pose.distance / start.distance - 1.0).abs() < 1e-9);
    }

    #[test]
    fn lines_are_cut_at_the_eye() {
        let c = camera(false);
        let v = c.view(SIZE);
        let front = v.eye + v.forward * 100.0;
        let behind = v.eye - v.forward * 100.0 + v.right * 5.0;
        assert!(v.project_line(front, behind).is_some());
        assert!(v.project_line(behind, behind - v.forward).is_none());
        let (a, b) = v.project_line(front, front + v.right * 10.0).unwrap();
        assert_eq!((a, b), (v.project(front).unwrap().0, v.project(front + v.right * 10.0).unwrap().0));
    }
}
