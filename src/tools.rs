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

/// A point under the cursor.
#[derive(Clone, Debug)]
pub struct Hit {
    /// The dataset it belongs to.
    pub layer: u32,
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
/// `reach` is a distance in pixels. If nothing is so close, the search widens. `hidden` tells about points that are not
/// drawn for another reason than the filter; it gets the place in `nodes`.
pub fn pick(nodes: &[(u32, Arc<DecodedNode>)], view: &View, pixel: DVec2, reach: f64, filter: &Filter, hidden: Hidden) -> Option<Hit> {
    [1.0, 2.5, 5.0].iter().find_map(|wider| pick_within(nodes, view, pixel, reach * wider, filter, hidden))
}

/// How far away the points around a place are, if there is none under the cursor itself.
pub fn depth_near(nodes: &[(u32, Arc<DecodedNode>)], view: &View, pixel: DVec2, reach: f64, filter: &Filter, hidden: Hidden) -> Option<f64> {
    [12.0, 30.0, 80.0].iter().find_map(|wider| pick_within(nodes, view, pixel, reach * wider, filter, hidden)).map(|h| h.depth)
}

pub type Hidden<'a> = &'a dyn Fn(usize, PackedPoint) -> bool;

fn pick_within(nodes: &[(u32, Arc<DecodedNode>)], view: &View, pixel: DVec2, reach: f64, filter: &Filter, hidden: Hidden) -> Option<Hit> {
    let (start, ray) = view.ray(pixel);
    // distance of a ball from the line of sight, compared with what the reach is at that depth
    let near_ray = |b: &Aabb| {
        let c = b.center() - start;
        let r = b.radius();
        let depth = c.dot(view.forward);
        if depth + r < view.nearest() {
            return false;
        }
        let widest = reach / view.pixels_per_metre(depth + r);
        let along = c.dot(ray) / ray.length_squared();
        (c - ray * along.max(0.0)).length() <= r + widest * ray.length()
    };
    let scale = view.scale as f32;
    let limit = (reach * reach) as f32;
    let near = view.nearest() as f32;
    // Most of it is skipped by looking at boxes. That is done before other threads would even be awake, and they may be busy
    // with reading.
    let candidates: Vec<(f32, f32, usize, usize)> = nodes
        .iter()
        .enumerate()
        .filter(|(_, (_, n))| !n.points.is_empty() && near_ray(&n.bounds) && filter.may_show(&n.bounds))
        .flat_map(|(at, (_, n))| {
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
                    if v.z > near && d <= limit && filter.class(p.class()) && filter.place(n.world(*p)) && !hidden(at, *p) {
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
    let (layer, node) = nodes[best.2].clone();
    let point = node.points[best.3];
    let pos = node.world(point);
    Some(Hit { layer, pos, depth: view.depth(pos), node, point })
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Shape {
    /// Between two points, with the way across and up.
    Distance,
    /// Along any number of points.
    Path,
    /// Of a polygon.
    Area,
    /// Through three points, for the diameter of a pipe or a tank.
    Circle,
}

impl Shape {
    pub const ALL: [(Shape, &'static str); 4] = [(Shape::Distance, "Distance"), (Shape::Path, "Path"), (Shape::Area, "Area"), (Shape::Circle, "Circle")];

    /// Number of points after which it is complete by itself.
    pub fn takes(self) -> usize {
        match self {
            Shape::Distance => 2,
            Shape::Circle => 3,
            Shape::Path | Shape::Area => usize::MAX,
        }
    }

    /// Fewest points that make sense.
    pub fn needs(self) -> usize {
        match self {
            Shape::Distance | Shape::Path => 2,
            Shape::Area | Shape::Circle => 3,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Measurement {
    pub id: usize,
    pub shape: Shape,
    pub points: Vec<DVec3>,
}

pub struct Circle {
    pub center: DVec3,
    pub radius: f64,
    /// Two directions at right angles in its plane.
    pub axes: (DVec3, DVec3),
}

impl Measurement {
    pub fn new(id: usize, shape: Shape, points: Vec<DVec3>) -> Self {
        Self { id, shape, points }
    }

    /// Along the points, in space.
    pub fn length(&self) -> f64 {
        self.points.windows(2).map(|w| w[0].distance(w[1])).sum()
    }

    /// The same on the map.
    pub fn horizontal(&self) -> f64 {
        self.points.windows(2).map(|w| w[0].truncate().distance(w[1].truncate())).sum()
    }

    pub fn dz(&self) -> f64 {
        self.points.last().zip(self.points.first()).map_or(0.0, |(b, a)| b.z - a.z)
    }

    /// Degrees from the first to the last point; zero if they are equal.
    pub fn slope(&self) -> f64 {
        let across = self.points.last().zip(self.points.first()).map_or(0.0, |(b, a)| b.truncate().distance(a.truncate()));
        self.dz().atan2(across).to_degrees()
    }

    /// Around a polygon, back to the first point.
    pub fn around(&self) -> f64 {
        self.length() + self.points.last().zip(self.points.first()).map_or(0.0, |(b, a)| b.distance(*a))
    }

    /// Twice the area as a vector at right angles to the polygon.
    fn double_area(&self) -> DVec3 {
        // counted from one of the points: products of large coordinates would lose digits
        let Some(o) = self.points.first() else { return DVec3::ZERO };
        self.points.windows(2).map(|w| (w[0] - *o).cross(w[1] - *o)).sum()
    }

    /// Area on the map.
    pub fn area(&self) -> f64 {
        self.double_area().z.abs() * 0.5
    }

    /// Area in the polygon's own plane, for walls and slopes.
    pub fn own_area(&self) -> f64 {
        self.double_area().length() * 0.5
    }

    /// The circle through the first three points. `None` if they are in a line.
    pub fn circle(&self) -> Option<Circle> {
        let &[p, q, r, ..] = self.points.as_slice() else { return None };
        let (a, b) = (p - r, q - r);
        let n = a.cross(b);
        let size = a.length().max(b.length());
        if n.length() < 1e-6 * size * size {
            return None;
        }
        let center = r + (b * a.length_squared() - a * b.length_squared()).cross(n) / (2.0 * n.length_squared());
        let radius = a.length() * b.length() * a.distance(b) / (2.0 * n.length());
        let x = (p - center).normalize_or(DVec3::X);
        Some(Circle { center, radius, axes: (x, n.normalize().cross(x)) })
    }

    pub fn center(&self) -> DVec3 {
        self.points.iter().sum::<DVec3>() / self.points.len().max(1) as f64
    }
}

#[derive(Copy, Clone, Debug)]
pub struct ProfilePoint {
    pub pos: DVec3,
    /// Metres from the start.
    pub along: f32,
    /// Which of the profile's clouds it is from.
    pub from: u32,
    pub point: PackedPoint,
}

/// A strip along a line on the map, seen from the side. The line has two points or more.
#[derive(Clone, Debug, PartialEq)]
pub struct Strip {
    pub line: Vec<DVec3>,
    /// Of the whole strip, half of it on either side.
    pub width: f64,
}

/// A straight part of a strip.
#[derive(Copy, Clone)]
struct Leg {
    a: DVec2,
    along: DVec2,
    length: f64,
    /// Length of the parts before it.
    start: f64,
}

impl Strip {
    pub fn length(&self) -> f64 {
        self.line.windows(2).map(|w| w[0].truncate().distance(w[1].truncate())).sum()
    }

    fn legs(&self) -> Vec<Leg> {
        let mut start = 0.0;
        let mut legs = Vec::with_capacity(self.line.len());
        for w in self.line.windows(2) {
            let d = (w[1] - w[0]).truncate();
            let length = d.length();
            legs.push(Leg { a: w[0].truncate(), along: d.normalize_or(DVec2::X), length, start });
            start += length;
        }
        legs
    }

    /// Place on the line at a distance from its start, and the direction there.
    pub fn at(&self, along: f64) -> Option<(DVec3, DVec2)> {
        let legs = self.legs();
        let i = legs.iter().rposition(|l| l.start <= along).unwrap_or(0);
        let l = legs.get(i)?;
        let t = if l.length > 0.0 { ((along - l.start) / l.length).clamp(0.0, 1.0) } else { 0.0 };
        Some((self.line[i].lerp(self.line[i + 1], t), l.along))
    }

    /// Both edges of every part, for drawing.
    pub fn edges(&self) -> Vec<[DVec3; 2]> {
        let mut out = Vec::new();
        for w in self.line.windows(2) {
            let side = ((w[1] - w[0]).truncate().normalize_or(DVec2::X).perp() * self.width * 0.5).extend(0.0);
            out.push([w[0] + side, w[1] + side]);
            out.push([w[0] - side, w[1] - side]);
        }
        out
    }
}

/// Distance from the start of the strip, if the point is in it. At a bend, the nearest part counts.
fn station(legs: &[Leg], half: f64, p: DVec2) -> Option<f64> {
    let mut best: Option<(f64, f64)> = None;
    for (i, l) in legs.iter().enumerate() {
        let d = p - l.a;
        let (s, off) = (d.dot(l.along), d.dot(l.along.perp()).abs());
        let found = if (0.0..=l.length).contains(&s) {
            (off, l.start + s)
        } else if i > 0 && s < 0.0 {
            // outside of the bend, between two parts
            (d.length(), l.start)
        } else {
            continue;
        };
        if found.0 <= half && best.is_none_or(|b| found.0 < b.0) {
            best = Some(found);
        }
    }
    best.map(|b| b.1)
}

impl Leg {
    /// False if the box is beside this part on the map.
    fn touches(&self, width: f64, b: &Aabb) -> bool {
        let across = self.along.perp();
        let middle = self.a + self.along * self.length * 0.5;
        let c = b.center().truncate() - middle;
        let h = b.size().truncate() * 0.5;
        // the bends reach a little farther than the ends
        let (l, w) = (self.length * 0.5 + width * 0.5, width * 0.5);
        // separating axes: those of the strip and those of the box
        c.dot(self.along).abs() <= l + h.dot(self.along.abs())
            && c.dot(across).abs() <= w + h.dot(across.abs())
            && c.x.abs() <= h.x + l * self.along.x.abs() + w * across.x.abs()
            && c.y.abs() <= h.y + l * self.along.y.abs() + w * across.y.abs()
    }
}

/// A cloud that a profile goes through.
#[derive(Clone)]
pub struct Through {
    pub source: Arc<dyn PointSource>,
    /// Number of its colour.
    pub slot: u32,
}

/// A profile that is read from the clouds in the background, level by level. It is usable from the first one on.
pub struct Profile {
    pub strip: Strip,
    pub clouds: Vec<Through>,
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
/// Points looked at by each processor, of which most can be outside the strip. That takes about four seconds.
const PROFILE_READ: u64 = 8_000_000;

type Cached = Box<dyn Fn(usize, &VoxelKey) -> Option<Arc<DecodedNode>> + Send + Sync>;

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
    pub fn start(clouds: Vec<Through>, strip: Strip, filter: Filter, cached: Cached, notify: Box<dyn Fn() + Send + Sync>) -> Self {
        let state = Arc::new(Mutex::new(ProfileState::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (s, t, strip2, clouds2) = (state.clone(), stop.clone(), strip.clone(), clouds.clone());
        let run = move || {
            let result = read_profile(&clouds2, &strip2, &filter, &*cached, &s, &t, &*notify);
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
        Self { strip, clouds, state, stop }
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

/// Reads the clouds together, one level after the other.
fn read_profile(
    clouds: &[Through],
    strip: &Strip,
    filter: &Filter,
    cached: &(dyn Fn(usize, &VoxelKey) -> Option<Arc<DecodedNode>> + Send + Sync),
    state: &Mutex<ProfileState>,
    stop: &AtomicBool,
    notify: &(dyn Fn() + Send + Sync),
) -> Result<()> {
    let most = PROFILE_READ * crate::system::cores() as u64;
    let legs = strip.legs();
    let half = strip.width * 0.5;
    let near = |b: &Aabb| -> Vec<Leg> { legs.iter().filter(|l| l.touches(strip.width, b)).copied().collect() };
    let mut level: Vec<(usize, VoxelKey)> = (0..clouds.len()).map(|i| (i, VoxelKey::ROOT)).collect();
    let mut read = 0u64;
    while !level.is_empty() {
        for (c, k) in &level {
            let source = &clouds[*c].source;
            let is_page = source.tree().get(k).is_some_and(|e| e.is_page());
            if is_page {
                source.load_page(*k)?;
            }
        }
        let count = |(c, k): &(usize, VoxelKey)| clouds[*c].source.tree().get(k).map_or(0, |e| e.point_count.max(0) as u64);
        let points: u64 = level.iter().map(count).sum();
        if read > 0 && read + points > most {
            state.lock().unwrap_or_else(|e| e.into_inner()).cut = true;
            break;
        }
        read += points;
        let room = PROFILE_POINTS - state.lock().unwrap_or_else(|e| e.into_inner()).points.len();
        let found = Mutex::new(Collector::new(room));
        level
            .par_iter()
            .enumerate()
            .filter(|(_, n)| count(n) > 0)
            .map(|(at, (from, k))| {
                if stop.load(Ordering::Relaxed) {
                    return Ok(());
                }
                let node = match cached(*from, k) {
                    Some(n) => n,
                    None => clouds[*from].source.decode(*k)?,
                };
                let legs = near(&node.bounds);
                if legs.is_empty() || !filter.may_show(&node.bounds) {
                    return Ok(());
                }
                let part = node
                    .points
                    .iter()
                    .filter(|p| filter.class(p.class()))
                    .filter_map(|p| {
                        let pos = node.world(*p);
                        let along = station(&legs, half, pos.truncate()).filter(|_| filter.place(pos))?;
                        Some(ProfilePoint { pos, along: along as f32, from: *from as u32, point: *p })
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
        level = level
            .iter()
            .flat_map(|(c, k)| (0..8).map(|i| (*c, k.child(i))))
            .filter(|(c, k)| {
                let source = &clouds[*c].source;
                let cube = k.cube(&source.info().root);
                source.tree().contains_key(k) && filter.may_show(&cube) && !near(&cube).is_empty()
            })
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

    fn nodes(src: &dyn PointSource) -> Vec<(u32, Arc<DecodedNode>)> {
        src.tree().keys().map(|k| (7, src.decode(*k).unwrap())).collect()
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
                    let hit = pick(&nodes, &view, px, 8.0, &Filter::default(), &|_, _| false);
                    let mut close: Vec<(f64, f64, DVec3)> = Vec::new();
                    for (_, n) in &nodes {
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
        let at = |f: &Filter| pick(&nodes, &view, roof, 8.0, f, &|_, _| false);
        let hit = at(&Filter::default()).unwrap();
        assert_eq!((hit.point.class(), hit.layer), (6, 7));
        // beside the cloud: nothing under the cursor, but the depth of its edge is known
        let corner = view.project(src.info().bounds.min).unwrap();
        let beside = corner.0 + (corner.0 - DVec2::splat(500.0)).normalize() * 90.0;
        assert!(pick(&nodes, &view, beside, 8.0, &Filter::default(), &|_, _| false).is_none());
        let depth = depth_near(&nodes, &view, beside, 8.0, &Filter::default(), &|_, _| false).unwrap();
        assert!((depth - corner.1).abs() < 20.0, "{depth} {}", corner.1);
        assert!(pick(&nodes, &view, roof, 8.0, &Filter::default(), &|_, p| p.class() == 6).is_none());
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
        let two = |b: DVec3| Measurement::new(1, Shape::Distance, vec![DVec3::ZERO, b]);
        let m = two(DVec3::new(3.0, 4.0, 5.0));
        assert_eq!((m.horizontal(), m.dz()), (5.0, 5.0));
        assert!((m.slope() - 45.0).abs() < 1e-9 && (m.length() - 50f64.sqrt()).abs() < 1e-12);
        assert_eq!((two(DVec3::ZERO).slope(), two(DVec3::Z).slope()), (0.0, 90.0));

        // a field of 40 x 30 m far away from the origin of the coordinates, on a slope of 45 degrees
        let o = DVec3::new(446_843.744, 2_472_234.228, 165.1);
        let field = [(0.0, 0.0), (40.0, 0.0), (40.0, 30.0), (0.0, 30.0)].map(|(x, y)| o + DVec3::new(x, y, x));
        let m = Measurement::new(2, Shape::Area, field.to_vec());
        assert!((m.area() - 1200.0).abs() < 1e-6, "{}", m.area());
        assert!((m.own_area() - 1200.0 * 2f64.sqrt()).abs() < 1e-6);
        assert!((m.around() - (60.0 + 80.0 * 2f64.sqrt())).abs() < 1e-6);
        let wall = [(0.0, 0.0), (8.0, 0.0), (8.0, 3.0), (0.0, 3.0)].map(|(x, z)| o + DVec3::new(x, 0.0, z));
        let m = Measurement::new(3, Shape::Area, wall.to_vec());
        assert!(m.area() < 1e-6 && (m.own_area() - 24.0).abs() < 1e-6);

        // a pipe of 32 inches that lies across
        let axis = DVec3::new(1.0, 2.0, 0.1).normalize();
        let (x, y) = (axis.cross(DVec3::Z).normalize(), axis.cross(axis.cross(DVec3::Z)).normalize());
        let on = |a: f64| o + (x * a.cos() + y * a.sin()) * 0.4064;
        let c = Measurement::new(4, Shape::Circle, vec![on(0.2), on(1.4), on(2.9)]).circle().unwrap();
        assert!((c.radius - 0.4064).abs() < 1e-7 && c.center.distance(o) < 1e-7, "{} {}", c.radius, c.center - o);
        assert!(c.axes.0.dot(axis).abs() < 1e-6 && c.axes.1.dot(axis).abs() < 1e-6 && c.axes.0.dot(c.axes.1).abs() < 1e-9);
        assert!(Measurement::new(5, Shape::Circle, vec![o, o + DVec3::X, o + DVec3::X * 3.0]).circle().is_none());
    }

    #[test]
    fn strips_follow_a_line_with_bends() {
        let line = vec![DVec3::ZERO, DVec3::new(10.0, 0.0, 0.0), DVec3::new(10.0, 20.0, 5.0)];
        let s = Strip { line, width: 2.0 };
        let legs = s.legs();
        let at = |x: f64, y: f64| station(&legs, 1.0, DVec2::new(x, y));
        assert_eq!(s.length(), 30.0);
        assert_eq!((at(4.0, 0.9), at(4.0, 1.1), at(-0.1, 0.0)), (Some(4.0), None, None));
        assert_eq!((at(10.5, 7.0), at(10.0, 20.1)), (Some(17.0), None));
        // on the outer side of the bend
        assert_eq!((at(10.6, -0.6), at(10.9, -0.9)), (Some(10.0), None));
        // inside the bend, the nearer part counts
        assert_eq!((at(9.2, 0.5), at(9.6, 0.7)), (Some(9.2), Some(10.7)));
        let (p, d) = s.at(20.0).unwrap();
        assert_eq!((p, d), (DVec3::new(10.0, 10.0, 2.5), DVec2::Y));
        assert_eq!(s.edges().len(), 4);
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
        let line = vec![o + DVec3::new(20.0, 128.0, 20.0), o + DVec3::new(120.0, 90.0, 20.0), o + DVec3::new(200.0, 150.0, 20.0)];
        for (line, clouds) in [(line[..2].to_vec(), 1), (line, 2)] {
            let strip = Strip { line, width: 3.0 };
            let through = vec![Through { source: src.clone(), slot: 0 }; clouds];
            let p = Profile::start(through, strip.clone(), Filter::default(), Box::new(|_, _| None), Box::new(|| ()));
            while !p.state().done {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let state = p.state();
            let legs = strip.legs();
            let inside = |p: DVec3| station(&legs, 1.5, p.truncate());
            let wanted: usize = nodes(&*src).iter().map(|(_, n)| n.points.iter().filter(|p| inside(n.world(**p)).is_some()).count()).sum();
            assert!(wanted > 500 && state.points.len() == wanted * clouds, "{} of {wanted}", state.points.len());
            assert!(!state.cut && state.error.is_none());
            for q in state.points.iter().step_by(50) {
                assert!((inside(q.pos).unwrap() - q.along as f64).abs() < 1e-3 && (q.from as usize) < clouds);
            }
        }
    }
}
