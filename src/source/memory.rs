//! Clouds that are read completely: an octree is built for them in memory.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock, RwLockReadGuard};
use std::time::Duration;

use anyhow::{ensure, Context, Result};
use glam::DVec3;
use rayon::prelude::*;

use super::copc::attrs_of;
use super::crs::Crs;
use super::location::Location;
use super::{CloudInfo, PointDetails, PointSource, Progress, Tree, NO_COLOURS};
use crate::octree::{morton, Aabb, DecodedNode, HierarchyEntry, NodeMap, VoxelKey};
use crate::packed::{Attrs, PackedPoint, QUANT_BITS};
use crate::system;

/// Always allowed, however little memory is free.
pub const MIN_POINTS: u64 = 12_000_000;
/// Nodes with fewer points are not divided any further.
const LEAF_POINTS: usize = 40_000;
/// A node keeps at most one point per cell of a grid of 128 x 128 x 128 (2^7) cells.
const GRID_BITS: u32 = 7;
const MAX_LEVEL: u32 = QUANT_BITS - GRID_BITS;

/// How many points fit into the free memory, if building the octree takes `bytes` for each.
pub fn affordable_points(bytes: u64) -> u64 {
    (system::memory().1 / 10 * 6 / bytes).max(MIN_POINTS)
}

/// A point with integer coordinates, see `Coords`.
#[derive(Copy, Clone)]
pub struct Rec {
    pub raw: [i32; 3],
    pub attrs: Attrs,
}

/// Turns integer coordinates into world coordinates.
#[derive(Copy, Clone, Debug)]
pub struct Coords {
    pub scale: DVec3,
    pub offset: DVec3,
}

impl Coords {
    pub fn world(&self, raw: [i32; 3]) -> DVec3 {
        DVec3::new(raw[0] as f64, raw[1] as f64, raw[2] as f64) * self.scale + self.offset
    }
}

/// Smallest and largest integer coordinates.
pub type Limits = ([i32; 3], [i32; 3]);

pub const NO_LIMITS: Limits = ([i32::MAX; 3], [i32::MIN; 3]);

pub fn merge(a: Limits, b: Limits) -> Limits {
    let mut out = a;
    for i in 0..3 {
        out.0[i] = out.0[i].min(b.0[i]);
        out.1[i] = out.1[i].max(b.1[i]);
    }
    out
}

/// A point of a format without integer coordinates.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Sample {
    pub pos: DVec3,
    pub intensity: f32,
    pub rgb: [u8; 3],
    pub class: u8,
}

/// What a reader knows about its file, besides the points.
pub struct Origin {
    pub location: Location,
    pub format_label: String,
    /// Points in the file.
    pub count: u64,
    /// Only one of this many was read.
    pub thinned: u32,
    pub has_rgb: bool,
    pub has_lines: bool,
    pub has_intensity: bool,
    pub has_class: bool,
    pub crs: Crs,
    pub file_size: u64,
    pub notes: Vec<String>,
}

pub struct MemorySource {
    info: CloudInfo,
    tree: RwLock<Tree>,
    nodes: NodeMap<Arc<DecodedNode>>,
    /// Stored intensity to the file's own: factor and start value.
    intensity: (f64, f64),
}

/// The program is ending, and then the system takes back all memory at once.
pub static ENDING: AtomicBool = AtomicBool::new(false);

/// Closed clouds whose memory is still being given back.
static LEAVING: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

/// Gives memory back in the background. With many gigabytes it takes the system seconds, and the window must not wait.
pub fn give_back(what: impl Send + 'static) {
    if ENDING.load(Ordering::Relaxed) {
        return std::mem::forget(what);
    }
    let count = |by: isize| {
        let mut n = LEAVING.0.lock().unwrap_or_else(|e| e.into_inner());
        *n = n.saturating_add_signed(by);
        LEAVING.1.notify_all();
    };
    count(1);
    // it is dropped in any case, if need be right here
    let _ = std::thread::Builder::new().name("memory".into()).spawn(move || {
        drop(what);
        count(-1);
    }).inspect_err(|_| count(-1));
}

/// Waits until closed clouds are out of the memory. Otherwise the next one would find less room than there is.
pub fn wait_for_room(progress: &Progress) -> Result<()> {
    let mut n = LEAVING.0.lock().unwrap_or_else(|e| e.into_inner());
    if *n > 0 {
        progress.start("Making room in the memory", 0);
    }
    while *n > 0 {
        progress.check()?;
        n = LEAVING.1.wait_timeout(n, Duration::from_millis(100)).unwrap_or_else(|e| e.into_inner()).0;
    }
    Ok(())
}

impl Drop for MemorySource {
    fn drop(&mut self) {
        give_back(std::mem::take(&mut self.nodes));
    }
}

impl MemorySource {
    pub fn build(mut recs: Vec<Rec>, coords: Coords, limits: Limits, mut from: Origin, progress: &Progress) -> Result<Self> {
        ensure!(!recs.is_empty(), "This file contains no points.");
        ensure!(recs.len() < u32::MAX as usize, "This file has too many points for one octree in memory");
        progress.start("Building the octree", 0);
        if from.has_rgb && recs.iter().all(|r| r.attrs.rgb == [0; 3]) {
            from.has_rgb = false;
            from.notes.push(NO_COLOURS.into());
        }
        let returns = recs.iter().any(|r| r.attrs.returns > 0);
        let grid = Grid::new(&coords, &limits);
        let built = build(&mut recs, &grid, from.has_rgb, progress)?;
        let mut tree = Tree::default();
        let mut classes = [0u64; 256];
        for (k, n) in &built {
            tree.insert(*k, HierarchyEntry { offset: 0, byte_size: 0, point_count: n.points.len() as i32 });
            n.classes.iter().for_each(|&(c, m)| classes[c as usize] += m as u64);
        }
        let (a, b) = (coords.world(limits.0), coords.world(limits.1));
        let thin = from.thinned.max(1);
        let info = CloudInfo {
            display_name: from.location.name(),
            location: from.location,
            format_label: from.format_label,
            point_count: from.count,
            thinned: thin,
            bounds: Aabb::new(a.min(b), a.max(b)),
            root: Aabb::cube(grid.origin, grid.size),
            root_spacing: grid.size / (1u32 << GRID_BITS) as f64,
            has_rgb: from.has_rgb,
            has_lines: from.has_lines,
            has_intensity: from.has_intensity,
            has_class: from.has_class,
            has_returns: returns,
            crs: from.crs,
            file_size: from.file_size,
            classes: Some((0..256).filter(|&c| classes[c] > 0).map(|c| (c as u8, classes[c] * thin as u64)).collect()),
            notes: from.notes,
        };
        let nodes = built.into_iter().map(|(k, n)| (k, Arc::new(n))).collect();
        Ok(Self { info, tree: RwLock::new(tree), nodes, intensity: (1.0, 0.0) })
    }

    /// For formats that store coordinates as decimal numbers.
    pub fn from_samples(samples: Vec<Sample>, from: Origin, progress: &Progress) -> Result<Self> {
        progress.start("Sorting out coordinates", 0);
        ensure!(!samples.is_empty(), "This file contains no points.");
        let (bounds, low, high, whole) = samples
            .par_iter()
            .fold(
                || (Aabb::empty(), f32::MAX, f32::MIN, true),
                |(mut b, lo, hi, w), s| {
                    b.include(s.pos);
                    (b, lo.min(s.intensity), hi.max(s.intensity), w && s.intensity.fract() == 0.0)
                },
            )
            .reduce(
                || (Aabb::empty(), f32::MAX, f32::MIN, true),
                |mut a, b| {
                    a.0.include(b.0.min);
                    a.0.include(b.0.max);
                    (a.0, a.1.min(b.1), a.2.max(b.2), a.3 && b.3)
                },
            );
        ensure!(bounds.is_valid(), "The coordinates in this file are not usable");
        // The step the file's coordinates were written in, such as 0.001 m, keeps them exact. If they follow none, it is
        // the finest one that fits into 31 bits: 0.001 mm for a cloud of 1 km.
        let extent = bounds.max_extent().max(1e-9);
        let coarse = extent.log10().floor() as i32;
        let offset = (bounds.min / 10f64.powi(coarse)).floor() * 10f64.powi(coarse);
        let finest = (extent / (1u64 << 30) as f64).log10().ceil() as i32;
        let fits = |exponent: &i32| {
            let unit = 10f64.powi(*exponent);
            let whole = |s: &Sample| {
                let v = (s.pos - offset) / unit;
                (v - v.round()).abs().max_element() < 1e-3
            };
            // most steps are ruled out by the first few points
            samples.iter().take(1000).all(whole) && samples.par_iter().all(whole)
        };
        let unit = 10f64.powi((finest + 1..=(finest + 6).min(0)).rev().find(fits).unwrap_or(finest));
        let coords = Coords { scale: DVec3::splat(unit), offset };
        // whole numbers up to 65,535 stay as they are, others are spread over the 16 bits
        let intensity = if whole && low >= 0.0 && high <= 65535.0 || high <= low {
            (1.0, 0.0)
        } else {
            ((high - low) as f64 / 65535.0, low as f64)
        };
        let recs: Vec<Rec> = samples
            .par_iter()
            .map(|s| {
                let q = ((s.pos - offset) / unit).round();
                Rec {
                    raw: [q.x as i32, q.y as i32, q.z as i32],
                    attrs: Attrs {
                        rgb: s.rgb,
                        class: s.class,
                        intensity: ((s.intensity as f64 - intensity.1) / intensity.0).round().clamp(0.0, 65535.0) as u16,
                        return_number: 0,
                        returns: 0,
                    },
                }
            })
            .collect();
        drop(samples);
        progress.check()?;
        let limits = recs.par_iter().map(|r| (r.raw, r.raw)).reduce(|| NO_LIMITS, merge);
        let mut source = Self::build(recs, coords, limits, from, progress)?;
        source.intensity = intensity;
        Ok(source)
    }
}

impl PointSource for MemorySource {
    fn info(&self) -> &CloudInfo {
        &self.info
    }

    fn tree(&self) -> RwLockReadGuard<'_, Tree> {
        self.tree.read().unwrap_or_else(|e| e.into_inner())
    }

    fn decode(&self, key: VoxelKey) -> Result<Arc<DecodedNode>> {
        self.nodes.get(&key).cloned().context("This node does not exist")
    }

    fn in_memory(&self) -> bool {
        true
    }

    fn intensity_scale(&self) -> (f64, f64) {
        self.intensity
    }

    /// The positions in memory are the file's own (see `Grid`), so nothing has to be read again.
    fn details(&self, node: &DecodedNode, point: PackedPoint) -> Result<PointDetails> {
        let a = attrs_of(point);
        Ok(PointDetails {
            pos: node.world(point),
            intensity: self.info.has_intensity.then_some(a.intensity as f64 * self.intensity.0 + self.intensity.1),
            class: self.info.has_class.then_some(a.class),
            return_number: self.info.has_returns.then_some(a.return_number),
            returns: self.info.has_returns.then_some(a.returns),
            rgb: self.info.has_rgb.then(|| a.rgb.map(u16::from)),
            ..Default::default()
        })
    }
}

/// One point of every `thin` consecutive ones, at a changing place: a fixed step would show up as stripes.
#[inline]
pub fn chosen(index: u64, thin: u32) -> bool {
    thin == 1 || index % thin as u64 == pick_in(index / thin as u64, thin)
}

#[inline]
fn pick_in(block: u64, thin: u32) -> u64 {
    (block.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 33) % thin as u64
}

/// How many of the first `n` points are chosen.
pub fn kept(n: u64, thin: u32) -> u64 {
    let blocks = n / thin as u64;
    blocks + (n % thin as u64 > pick_in(blocks, thin)) as u64
}

/// The root cube, laid out so that the file's coordinates are steps of it. That way no digit is lost, except in the
/// top levels of clouds longer than 2 million steps (2 km for millimetres).
struct Grid {
    origin: DVec3,
    size: f64,
    min: [f64; 3],
    /// file steps to grid steps, per axis
    factor: [f64; 3],
    /// the cube has 2^bits grid steps
    bits: u32,
}

impl Grid {
    fn new(h: &Coords, limits: &Limits) -> Self {
        let scale = h.scale.abs();
        let unit = scale.min_element();
        // a negative scale turns the axis round, so its lower end is the largest number
        let low = |a: usize| if h.scale[a] < 0.0 { limits.1[a] } else { limits.0[a] };
        let min = [low(0) as f64, low(1) as f64, low(2) as f64];
        let factor = [h.scale.x / unit, h.scale.y / unit, h.scale.z / unit];
        let extent = (0..3).map(|a| (limits.1[a] as f64 - limits.0[a] as f64) * factor[a].abs()).fold(1.0, f64::max);
        let bits = ((extent + 1.0).log2().ceil() as u32).clamp(4, 62);
        Self {
            origin: h.world([low(0), low(1), low(2)]),
            size: unit * (bits as f64).exp2(),
            min,
            factor,
            bits,
        }
    }

    /// Position in grid steps.
    #[inline]
    fn steps(&self, raw: [i32; 3]) -> [u64; 3] {
        let s = |a: usize| ((raw[a] as f64 - self.min[a]) * self.factor[a]).round().max(0.0) as u64;
        [s(0), s(1), s(2)]
    }

    /// Position inside the node at `level` that contains it, in steps of that node.
    #[inline]
    fn in_node(&self, steps: [u64; 3], level: u32) -> [u32; 3] {
        let node_bits = self.bits as i32 - level as i32;
        let shift = node_bits - QUANT_BITS as i32;
        steps.map(|v| {
            if node_bits <= 0 {
                return 0;
            }
            let inside = v & ((1u64 << node_bits) - 1);
            if shift >= 0 { (inside >> shift) as u32 } else { (inside << -shift) as u32 }
        })
    }
}

/// Builds the octree: every node takes one point per grid cell, its children get the rest.
fn build(recs: &mut Vec<Rec>, grid: &Grid, has_rgb: bool, progress: &Progress) -> Result<Vec<(VoxelKey, DecodedNode)>> {
    // Sorted along the space-filling curve, every node is one consecutive range.
    let mut order: Vec<(u64, u32)> =
        recs.par_iter().enumerate().map(|(i, r)| (morton(grid.in_node(grid.steps(r.raw), 0)), i as u32)).collect();
    progress.check()?;
    order.par_sort_unstable();
    progress.check()?;
    let sorted: Vec<Rec> = order.par_iter().map(|&(_, i)| recs[i as usize]).collect();
    *recs = Vec::new();
    let codes: Vec<u64> = order.par_iter().map(|&(c, _)| c).collect();
    drop(order);

    progress.start("Building the octree", sorted.len() as u64);
    let b = Builder { recs: &sorted, codes: &codes, grid, has_rgb, progress, out: Mutex::new(Vec::new()), placed: AtomicU64::new(0) };
    let mut free = vec![true; sorted.len()];
    b.node(VoxelKey::ROOT, 0, &mut free, sorted.len())?;
    let nodes = b.out.into_inner().unwrap_or_else(|e| e.into_inner());
    debug_assert_eq!(b.placed.into_inner(), sorted.len() as u64);
    Ok(nodes)
}

struct Builder<'a> {
    recs: &'a [Rec],
    codes: &'a [u64],
    grid: &'a Grid,
    has_rgb: bool,
    progress: &'a Progress,
    out: Mutex<Vec<(VoxelKey, DecodedNode)>>,
    placed: AtomicU64,
}

impl Builder<'_> {
    /// `free[i]` tells whether point `start + i` has no node yet; `left` is how many of them there are.
    fn node(&self, key: VoxelKey, start: usize, free: &mut [bool], left: usize) -> Result<()> {
        if left == 0 {
            return Ok(());
        }
        self.progress.check()?;
        let level = key.level as u32;
        let leaf = left <= LEAF_POINTS || level >= MAX_LEVEL;
        let mut points = Vec::with_capacity(if leaf { left } else { 1 << 14 });
        let mut take = |i: usize, free: &mut [bool]| {
            let r = &self.recs[start + i];
            points.push(PackedPoint::new(self.grid.in_node(self.grid.steps(r.raw), level), r.attrs));
            free[i] = false;
        };
        if leaf {
            (0..free.len()).for_each(|i| {
                if free[i] {
                    take(i, free);
                }
            });
        } else {
            // the points of a grid cell follow each other; take a random one of them
            let shift = 3 * (QUANT_BITS - GRID_BITS - level);
            let (mut cell, mut best) = (u64::MAX, None::<(u64, usize)>);
            for i in 0..free.len() {
                if !free[i] {
                    continue;
                }
                let c = self.codes[start + i] >> shift;
                if c != cell {
                    if let Some((_, b)) = best.take() {
                        take(b, free);
                    }
                    cell = c;
                }
                let lot = (self.codes[start + i] ^ (i as u64) << 40).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 20;
                if best.is_none_or(|(b, _)| lot < b) {
                    best = Some((lot, i));
                }
            }
            if let Some((_, b)) = best {
                take(b, free);
            }
        }
        let n = points.len();
        let size = self.grid.size / (1u64 << level) as f64;
        let origin = self.grid.origin + DVec3::new(key.x as f64, key.y as f64, key.z as f64) * size;
        let spacing = if leaf { 0.0 } else { size / (1u32 << GRID_BITS) as f64 };
        let node = DecodedNode::from_packed(key, origin, size, self.has_rgb, spacing, points, true);
        self.out.lock().unwrap_or_else(|e| e.into_inner()).push((key, node));
        self.placed.fetch_add(n as u64, Ordering::Relaxed);
        self.progress.add(n as u64)?;
        if n == left {
            return Ok(());
        }

        // hand the rest to the children, each with its own part of `free`
        let codes = &self.codes[start..start + free.len()];
        let shift = 3 * (QUANT_BITS - level - 1);
        let mut parts = Vec::with_capacity(8);
        let (mut rest, mut from) = (free, 0usize);
        for c in 0..8usize {
            let len = codes[from..].partition_point(|v| (v >> shift & 7) as usize <= c);
            let (part, tail) = rest.split_at_mut(len);
            if len > 0 {
                parts.push((key.child(c), start + from, part));
            }
            rest = tail;
            from += len;
        }
        parts.into_par_iter().try_for_each(|(k, s, part)| {
            let left = part.iter().filter(|f| **f).count();
            self.node(k, s, part, left)
        })
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    fn origin(count: u64) -> Origin {
        Origin {
            location: Location::parse("test.ply"),
            format_label: "PLY".into(),
            count,
            thinned: 1,
            has_rgb: false,
            has_lines: false,
            has_intensity: true,
            has_class: false,
            crs: Crs::default(),
            file_size: 0,
            notes: Vec::new(),
        }
    }

    #[test]
    fn a_closed_cloud_leaves_the_memory_without_a_wait() {
        /// Takes as long to go as a very large cloud.
        struct Heavy(Arc<AtomicBool>);
        impl Drop for Heavy {
            fn drop(&mut self) {
                std::thread::sleep(Duration::from_millis(400));
                self.0.store(true, Ordering::Relaxed);
            }
        }
        let gone = Arc::new(AtomicBool::new(false));
        let start = std::time::Instant::now();
        give_back(Heavy(gone.clone()));
        assert!(start.elapsed() < Duration::from_millis(200) && !gone.load(Ordering::Relaxed));
        // who doesn't want to wait for the room doesn't have to
        let cancelled = Progress::default();
        cancelled.cancel();
        assert!(wait_for_room(&cancelled).is_err());
        wait_for_room(&Progress::default()).unwrap();
        assert!(gone.load(Ordering::Relaxed));
    }

    #[test]
    fn decimal_coordinates_stay_exact() {
        for (at, extent) in [(512_000.0, 3000.0), (0.0, 0.15), (-7_000_000.0, 40_000.0)] {
            let samples: Vec<Sample> = (0..60_000)
                .map(|i| {
                    let t = i as f64 / 60_000.0;
                    let v = |f: f64| ((at + extent * (t * f).fract()) * 1e6).round() / 1e6;
                    Sample { pos: DVec3::new(v(1.0), v(37.0), v(411.0)), intensity: t as f32 * 0.5, rgb: [0; 3], class: 0 }
                })
                .collect();
            let src = MemorySource::from_samples(samples.clone(), origin(60_000), &Progress::default()).unwrap();
            let mut found = Vec::new();
            for k in src.tree().keys() {
                let n = src.decode(*k).unwrap();
                found.extend(n.points.iter().map(|p| (n.world(*p), src.details(&n, *p).unwrap().intensity.unwrap())));
            }
            assert_eq!(found.len(), 60_000);
            found.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
            let tolerance = extent * 1e-6; // a two-millionth of the root node, at the top levels only
            for (f, s) in found.iter().zip(&samples) {
                assert!((f.0 - s.pos).abs().max_element() <= tolerance, "{} {}", f.0, s.pos);
                assert!((f.1 - s.intensity as f64).abs() < 1e-4);
            }
        }
    }
}
