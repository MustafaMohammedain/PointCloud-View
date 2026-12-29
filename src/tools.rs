//! Filters, picking, measuring and profiles. All in world coordinates.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use glam::{DVec2, DVec3, Vec3};
use rayon::prelude::*;

use crate::camera::View;
use crate::octree::{Aabb, DecodedNode, VoxelKey, BLOCK};
use crate::packed::PackedPoint;
use crate::source::PointSource;

/// Only the points inside the box, or only those outside of it.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Clip {
    pub area: Aabb,
    pub inverted: bool,
}

/// Which points are shown. Drawing, picking and profiles all follow it.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Filter {
    /// One bit per class.
    pub classes: [u32; 8],
    pub clip: Option<Clip>,
    /// Lowest and highest elevation.
    pub band: Option<(f64, f64)>,
}

impl Default for Filter {
    fn default() -> Self {
        Self { classes: [u32::MAX; 8], clip: None, band: None }
    }
}

impl Filter {
    pub fn class(&self, c: u8) -> bool {
        self.classes[c as usize >> 5] >> (c & 31) & 1 == 1
    }

    pub fn set_class(&mut self, c: u8, on: bool) {
        let bit = 1 << (c & 31);
        if on {
            self.classes[c as usize >> 5] |= bit;
        } else {
            self.classes[c as usize >> 5] &= !bit;
        }
    }

    pub fn place(&self, p: DVec3) -> bool {
        self.band.is_none_or(|(lo, hi)| p.z >= lo && p.z <= hi)
            && self.clip.is_none_or(|c| {
                (p.cmpge(c.area.min).all() && p.cmple(c.area.max).all()) != c.inverted
            })
    }

    /// False if no point in this box can be visible.
    pub fn may_show(&self, b: &Aabb) -> bool {
        self.band.is_none_or(|(lo, hi)| b.max.z >= lo && b.min.z <= hi)
            && self.clip.is_none_or(|c| if c.inverted { !c.area.contains_box(b) } else { c.area.intersects(b) })
    }
}

/// A point of the cloud under the cursor.
#[derive(Clone, Debug)]
pub struct Hit {
    pub pos: DVec3,
    pub depth: f64,
    pub node: Arc<DecodedNode>,
    pub point: PackedPoint,
}

impl Hit {
    /// The position without digits that are finer than the node can store: 636739.39 instead of 636739.389995985.
    pub fn tidy(&self) -> DVec3 {
        tidy(self.pos, self.node.step())
    }
}

fn tidy(p: DVec3, step: f64) -> DVec3 {
    let digits = -step.log10().floor();
    if !(0.0..=15.0).contains(&digits) {
        return p;
    }
    // dividing by a whole number gives the float that is closest to the decimal number
    let f = 10f64.powi(digits as i32);
    (p * f).round() / f
}

/// The point under the cursor: of the points close to it, the front surface counts, and there the closest point.
///
/// `reach` is a distance in pixels. If nothing is so close, the search widens.
pub fn pick(nodes: &[Arc<DecodedNode>], view: &View, pixel: DVec2, reach: f64, filter: &Filter) -> Option<Hit> {
    [1.0, 2.5, 5.0].iter().find_map(|wider| pick_within(nodes, view, pixel, reach * wider, filter))
}

fn pick_within(nodes: &[Arc<DecodedNode>], view: &View, pixel: DVec2, reach: f64, filter: &Filter) -> Option<Hit> {
    let (start, ray) = view.ray(pixel);
    // distance of a ball from the line of sight, compared with what the reach is at that depth
    let near_ray = |b: &Aabb| {
        let c = b.center() - start;
        let r = b.radius();
        let depth = c.dot(view.forward);
        if depth + r < view.near {
            return false;
        }
        let widest = reach / view.pixels_per_metre(depth + r);
        let along = c.dot(ray) / ray.length_squared();
        (c - ray * along.max(0.0)).length() <= r + widest * ray.length()
    };
    let scale = view.scale as f32;
    let limit = (reach * reach) as f32;
    let near = view.near as f32;
    let candidates: Vec<(f32, f32, usize, usize)> = nodes
        .par_iter()
        .enumerate()
        .filter(|(_, n)| !n.points.is_empty() && near_ray(&n.bounds) && filter.may_show(&n.bounds))
        .flat_map_iter(|(at, n)| {
            let step = n.step();
            // in the axes of the picture, counted from the line of sight
            let o = n.origin - start;
            let axes = [view.right, -view.up, view.forward];
            let origin = Vec3::new(o.dot(axes[0]) as f32, o.dot(axes[1]) as f32, o.dot(axes[2]) as f32);
            let part = |a: usize| Vec3::new((axes[0][a] * step) as f32, (axes[1][a] * step) as f32, (axes[2][a] * step) as f32);
            let (ax, ay, az) = (part(0), part(1), part(2));
            let slope = Vec3::new(ray.dot(axes[0]) as f32, ray.dot(axes[1]) as f32, 0.0);
            let mut found = Vec::new();
            for (b, block) in n.blocks.iter().enumerate() {
                let corner = |q: [u32; 3]| n.origin + DVec3::new(q[0] as f64, q[1] as f64, q[2] as f64) * step;
                if !near_ray(&Aabb::new(corner(block.min), corner(block.max))) {
                    continue;
                }
                let first = b * BLOCK;
                for (i, p) in n.points[first..(first + BLOCK).min(n.points.len())].iter().enumerate() {
                    let q = p.q();
                    let v = origin + ax * q[0] as f32 + ay * q[1] as f32 + az * q[2] as f32;
                    let off = v - slope * v.z;
                    let s = if view.parallel { scale } else { scale / v.z };
                    let d = (off.x * off.x + off.y * off.y) * s * s;
                    if v.z > near && d <= limit && filter.class(p.class()) && filter.place(n.world(*p)) {
                        found.push((v.z, d, at, first + i));
                    }
                }
            }
            found.into_iter()
        })
        .collect();
    let front = candidates.iter().map(|c| c.0).fold(f32::MAX, f32::min);
    // surfaces seen at a flat angle reach far back within the circle
    let back = front + (reach * 6.0 / view.pixels_per_metre(front as f64)) as f32;
    let best = candidates.iter().filter(|c| c.0 <= back).min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.total_cmp(&b.0)))?;
    let node = nodes[best.2].clone();
    let point = node.points[best.3];
    let pos = node.world(point);
    Some(Hit { pos, depth: view.depth(pos), node, point })
}

/// Distance between two points.
#[derive(Clone, Debug)]
pub struct Measurement {
    pub id: usize,
    pub a: DVec3,
    pub b: DVec3,
}

impl Measurement {
    pub fn length(&self) -> f64 {
        self.a.distance(self.b)
    }

    /// On the map.
    pub fn horizontal(&self) -> f64 {
        self.a.truncate().distance(self.b.truncate())
    }

    pub fn dz(&self) -> f64 {
        self.b.z - self.a.z
    }

    /// Degrees; zero for two equal points.
    pub fn slope(&self) -> f64 {
        self.dz().atan2(self.horizontal()).to_degrees()
    }
}

#[derive(Copy, Clone, Debug)]
pub struct ProfilePoint {
    pub pos: DVec3,
    /// Metres from the start.
    pub along: f32,
    pub point: PackedPoint,
}

/// A strip between two points, seen from the side.
#[derive(Clone, Debug, PartialEq)]
pub struct Strip {
    pub a: DVec3,
    pub b: DVec3,
    /// Of the whole strip, half of it on either side.
    pub width: f64,
}

impl Strip {
    pub fn length(&self) -> f64 {
        self.a.truncate().distance(self.b.truncate())
    }

    fn along(&self) -> DVec2 {
        (self.b - self.a).truncate().normalize_or(DVec2::X)
    }

    /// To the left of the direction from a to b.
    pub fn across(&self) -> DVec2 {
        self.along().perp()
    }

    fn position(&self, p: DVec3) -> Option<f64> {
        let d = (p - self.a).truncate();
        let s = d.dot(self.along());
        (s >= 0.0 && s <= self.length() && d.dot(self.across()).abs() <= self.width * 0.5).then_some(s)
    }

    /// False if the box is beside the strip on the map.
    fn touches(&self, b: &Aabb) -> bool {
        let (along, across) = (self.along(), self.across());
        let middle = (self.a + self.b).truncate() * 0.5;
        let c = b.center().truncate() - middle;
        let h = b.size().truncate() * 0.5;
        let (l, w) = (self.length() * 0.5, self.width * 0.5);
        // separating axes: those of the strip and those of the box
        c.dot(along).abs() <= l + h.dot(along.abs())
            && c.dot(across).abs() <= w + h.dot(across.abs())
            && c.x.abs() <= h.x + l * along.x.abs() + w * across.x.abs()
            && c.y.abs() <= h.y + l * along.y.abs() + w * across.y.abs()
    }
}

/// A profile that is read from the cloud in the background, level by level. It is usable from the first one on.
pub struct Profile {
    pub strip: Strip,
    state: Arc<Mutex<ProfileState>>,
    stop: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct ProfileState {
    pub points: Vec<ProfilePoint>,
    /// Grows with every change.
    pub version: u64,
    pub done: bool,
    /// The strip has more points than are used.
    pub cut: bool,
    pub error: Option<String>,
}

const PROFILE_POINTS: usize = 3_000_000;
/// Points looked at, of which most can be outside the strip.
const PROFILE_READ: u64 = 60_000_000;

type Cached = Box<dyn Fn(&VoxelKey) -> Option<Arc<DecodedNode>> + Send + Sync>;

fn thin<T>(v: &mut Vec<T>, every: usize) {
    if every > 1 {
        let mut i = 0;
        v.retain(|_| {
            i += 1;
            (i - 1) % every == 0
        });
        v.shrink_to_fit();
    }
}

/// Collects the points of one level. If they are far more than there is room for, they are thinned evenly on the way, so
/// that a wide strip through a large cloud doesn't fill the memory.
struct Collector<T> {
    room: usize,
    /// Only every so many-th point is kept.
    every: usize,
    count: usize,
    parts: Vec<(usize, Vec<T>)>,
}

impl<T> Collector<T> {
    fn new(room: usize) -> Self {
        Self { room, every: 1, count: 0, parts: Vec::new() }
    }

    fn add(&mut self, at: usize, mut part: Vec<T>) {
        thin(&mut part, self.every);
        self.count += part.len();
        self.parts.push((at, part));
        while self.count > self.room.max(1) * 2 {
            self.every *= 2;
            self.parts.iter_mut().for_each(|(_, p)| thin(p, 2));
            self.count = self.parts.iter().map(|(_, p)| p.len()).sum();
            // nodes with a single point keep it, whatever happens
            if self.count <= self.parts.len() {
                break;
            }
        }
    }

    /// The points in the order of the nodes, and whether some are missing.
    fn finish(mut self) -> (Vec<T>, bool) {
        self.parts.sort_by_key(|(at, _)| *at);
        let (count, room) = (self.count, self.room);
        let all = self.parts.into_iter().flat_map(|(_, p)| p);
        if count <= room {
            return (all.collect(), self.every > 1);
        }
        let share = |i: usize| (i as u128 * room as u128 / count as u128) as usize;
        (all.enumerate().filter(|(i, _)| share(i + 1) > share(*i)).map(|(_, p)| p).collect(), true)
    }
}

impl Profile {
    /// `cached` hands out nodes that are in memory already.
    pub fn start(
        source: Arc<dyn PointSource>,
        strip: Strip,
        filter: Filter,
        cached: Cached,
        notify: Box<dyn Fn() + Send + Sync>,
    ) -> Self {
        let state = Arc::new(Mutex::new(ProfileState::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (s, t, strip2) = (state.clone(), stop.clone(), strip.clone());
        let run = move || {
            let result = read_profile(&*source, &strip2, &filter, &*cached, &s, &t, &*notify);
            let mut s = s.lock().unwrap_or_else(|e| e.into_inner());
            s.error = result.err().map(|e| format!("{e:#}"));
            s.done = true;
            s.version += 1;
            drop(s);
            notify();
        };
        if std::thread::Builder::new().name(crate::stream::THREAD_NAME.into()).spawn(run).is_err() {
            state.lock().unwrap_or_else(|e| e.into_inner()).done = true;
        }
        Self { strip, state, stop }
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, ProfileState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn read_profile(
    source: &dyn PointSource,
    strip: &Strip,
    filter: &Filter,
    cached: &(dyn Fn(&VoxelKey) -> Option<Arc<DecodedNode>> + Send + Sync),
    state: &Mutex<ProfileState>,
    stop: &AtomicBool,
    notify: &(dyn Fn() + Send + Sync),
) -> Result<()> {
    let root = source.info().root;
    let mut level = vec![VoxelKey::ROOT];
    let mut read = 0u64;
    while !level.is_empty() {
        for k in &level {
            let is_page = source.tree().get(k).is_some_and(|e| e.is_page());
            if is_page {
                source.load_page(*k)?;
            }
        }
        let count = |k: &VoxelKey| source.tree().get(k).map_or(0, |e| e.point_count.max(0) as u64);
        let points: u64 = level.iter().map(count).sum();
        if read > 0 && read + points > PROFILE_READ {
            state.lock().unwrap_or_else(|e| e.into_inner()).cut = true;
            break;
        }
        read += points;
        let room = PROFILE_POINTS - state.lock().unwrap_or_else(|e| e.into_inner()).points.len();
        let found = Mutex::new(Collector::new(room));
        level
            .par_iter()
            .enumerate()
            .filter(|(_, k)| count(k) > 0)
            .map(|(at, k)| {
                if stop.load(Ordering::Relaxed) {
                    return Ok(());
                }
                let node = match cached(k) {
                    Some(n) => n,
                    None => source.decode(*k)?,
                };
                if !strip.touches(&node.bounds) || !filter.may_show(&node.bounds) {
                    return Ok(());
                }
                let part = node
                    .points
                    .iter()
                    .filter(|p| filter.class(p.class()))
                    .filter_map(|p| {
                        let pos = node.world(*p);
                        let along = strip.position(pos).filter(|_| filter.place(pos))?;
                        Some(ProfilePoint { pos, along: along as f32, point: *p })
                    })
                    .collect();
                found.lock().unwrap_or_else(|e| e.into_inner()).add(at, part);
                Ok(())
            })
            .collect::<Result<()>>()?;
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        {
            let (points, cut) = found.into_inner().unwrap_or_else(|e| e.into_inner()).finish();
            let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
            s.points.extend(points);
            s.cut |= cut;
            s.version += 1;
            if s.cut {
                return Ok(());
            }
        }
        notify();
        let tree = source.tree();
        level = level
            .iter()
            .flat_map(|k| (0..8).map(|i| k.child(i)))
            .filter(|c| tree.contains_key(c) && strip.touches(&c.cube(&root)) && filter.may_show(&c.cube(&root)))
            .collect();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::{Camera, Preset};
    use crate::source::{open_path, synthetic, Progress};

    fn cloud(name: &str, n: usize) -> Arc<dyn PointSource> {
        let path = std::env::temp_dir().join(name);
        synthetic::write_las(&path, &synthetic::scene(n)).unwrap();
        let src = open_path(&path, &Progress::default()).unwrap();
        std::fs::remove_file(&path).unwrap();
        src
    }

    fn nodes(src: &dyn PointSource) -> Vec<Arc<DecodedNode>> {
        src.tree().keys().map(|k| src.decode(*k).unwrap()).collect()
    }

    #[test]
    fn filters_agree_with_each_other() {
        let mut f = Filter::default();
        f.set_class(200, false);
        assert!(!f.class(200) && f.class(199) && f.class(201));
        f.set_class(200, true);
        assert_eq!(f, Filter::default());
        let area = Aabb::new(DVec3::ZERO, DVec3::splat(10.0));
        for inverted in [false, true] {
            f.clip = Some(Clip { area, inverted });
            f.band = Some((2.0, 8.0));
            let inside = Aabb::new(DVec3::splat(4.0), DVec3::splat(5.0));
            let outside = Aabb::new(DVec3::splat(20.0), DVec3::splat(21.0));
            assert_eq!((f.place(inside.min), f.may_show(&inside)), (!inverted, !inverted));
            assert!(!f.place(outside.min) && !f.may_show(&outside), "above the band");
            f.band = None;
            assert_eq!((f.place(outside.min), f.may_show(&outside)), (inverted, inverted));
        }
    }

    /// The nearest drawn surface under the cursor, compared with a search through all points.
    #[test]
    fn picks_the_visible_point_under_the_cursor() {
        let src = cloud("pcv_pick.las", 300_000);
        let nodes = nodes(&*src);
        let size = DVec2::new(1200.0, 800.0);
        for parallel in [false, true] {
            let mut cam = Camera::default();
            cam.parallel = parallel;
            cam.set_bounds(src.info().bounds);
            cam.look(Preset::Oblique, DVec2::new(1.5, 1.0), false);
            let mut hits = 0;
            for zoom in [1.0, 12.0] {
                cam.zoom(zoom, src.info().bounds.center());
                let view = cam.view(size);
                for i in 0..60 {
                    let px = DVec2::new(100.0 + (i % 10) as f64 * 100.0, 150.0 + (i / 10) as f64 * 90.0);
                    let hit = pick(&nodes, &view, px, 8.0, &Filter::default());
                    let mut close: Vec<(f64, f64, DVec3)> = Vec::new();
                    for n in &nodes {
                        for p in &n.points {
                            let w = n.world(*p);
                            if let Some((q, depth)) = view.project(w) {
                                let d = q.distance(px);
                                if d <= 7.99 {
                                    close.push((depth, d, w));
                                }
                            }
                        }
                    }
                    let Some(front) = close.iter().map(|c| c.0).min_by(f64::total_cmp) else { continue };
                    let hit = hit.expect("there are points under the cursor");
                    let back = front + 48.0 / view.pixels_per_metre(front);
                    let best = close.iter().filter(|c| c.0 <= back).map(|c| c.1).min_by(f64::total_cmp).unwrap();
                    let d = view.project(hit.pos).unwrap().0.distance(px);
                    assert!((d - best).abs() < 0.05, "{px}: {d} instead of {best}");
                    hits += 1;
                }
            }
            assert!(hits > 50, "{hits}");
        }
    }

    #[test]
    fn picks_follow_the_filter() {
        let src = cloud("pcv_pick2.las", 100_000);
        let nodes = nodes(&*src);
        let mut cam = Camera::default();
        cam.set_bounds(src.info().bounds);
        cam.look(Preset::Plan, DVec2::ONE, false);
        let view = cam.view(DVec2::splat(1000.0));
        let roof = view.project(synthetic::ORIGIN + DVec3::new(128.0, 128.0, 50.0)).unwrap().0;
        let at = |f: &Filter| pick(&nodes, &view, roof, 8.0, f);
        assert_eq!(at(&Filter::default()).unwrap().point.class(), 6);
        let mut f = Filter::default();
        f.set_class(6, false);
        assert!(at(&f).is_none());
        let f = Filter { band: Some((0.0, 40.0)), ..Default::default() };
        assert!(at(&f).is_none());
    }

    #[test]
    fn positions_have_no_meaningless_digits() {
        let p = tidy(DVec3::new(636739.389995985, 849097.0000246717, 426.51005808830195), 0.00056);
        assert_eq!(p, DVec3::new(636739.39, 849097.0, 426.5101));
        // degrees need more of them
        let p = tidy(DVec3::new(58.38291234567, 23.5, 12.0), 1e-9);
        assert_eq!(p, DVec3::new(58.382912346, 23.5, 12.0));
        assert_eq!(tidy(DVec3::splat(1.5), 0.0), DVec3::splat(1.5));
    }

    #[test]
    fn measurement_math() {
        let m = Measurement { id: 1, a: DVec3::ZERO, b: DVec3::new(3.0, 4.0, 5.0) };
        assert_eq!((m.horizontal(), m.dz()), (5.0, 5.0));
        assert!((m.slope() - 45.0).abs() < 1e-9 && (m.length() - 50f64.sqrt()).abs() < 1e-12);
        assert_eq!(Measurement { id: 2, a: m.a, b: m.a }.slope(), 0.0);
        assert_eq!(Measurement { id: 3, a: m.a, b: DVec3::Z }.slope(), 90.0);
    }

    #[test]
    fn too_many_points_are_thinned_evenly() {
        // 400 nodes with 1000 points each, but room for 30,000
        let mut c = Collector::new(30_000);
        let mut most = 0;
        for n in (0..400).rev() {
            c.add(n, (0..1000).map(|i| n * 1000 + i).collect());
            most = most.max(c.count);
        }
        assert!(most <= 60_000, "{most}");
        let (points, cut) = c.finish();
        assert!(cut && points.len() == 30_000, "{}", points.len());
        assert!(points.windows(2).all(|w| w[0] < w[1]));
        let per_node: Vec<usize> = (0..400).map(|n| points.iter().filter(|p| **p / 1000 == n).count()).collect();
        assert!(per_node.iter().all(|c| (70..=80).contains(c)), "{per_node:?}");
        // with enough room, all of them stay
        let mut c = Collector::new(5);
        c.add(1, vec![3, 4]);
        c.add(0, vec![1, 2]);
        assert_eq!(c.finish(), (vec![1, 2, 3, 4], false));
        // many nodes with one point each
        let mut c = Collector::new(3);
        (0..50).for_each(|i| c.add(i, vec![i]));
        assert_eq!(c.finish(), (vec![16, 33, 49], true));
    }

    #[test]
    fn profile_holds_every_point_of_its_strip() {
        let src = cloud("pcv_profile.las", 200_000);
        let o = synthetic::ORIGIN;
        let strip = Strip { a: o + DVec3::new(20.0, 128.0, 20.0), b: o + DVec3::new(200.0, 90.0, 20.0), width: 3.0 };
        let p = Profile::start(src.clone(), strip.clone(), Filter::default(), Box::new(|_| None), Box::new(|| ()));
        while !p.state().done {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let state = p.state();
        let wanted: usize =
            nodes(&*src).iter().map(|n| n.points.iter().filter(|p| strip.position(n.world(**p)).is_some()).count()).sum();
        assert!(wanted > 500 && state.points.len() == wanted, "{} of {wanted}", state.points.len());
        assert!(!state.cut && state.error.is_none());
        for q in state.points.iter().step_by(50) {
            let d = (q.pos - strip.a).truncate();
            assert!(d.dot(strip.across()).abs() <= 1.5 && (d.dot(strip.along()) - q.along as f64).abs() < 1e-3);
        }
    }
}
