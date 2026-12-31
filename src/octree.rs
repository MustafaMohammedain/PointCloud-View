//! The octree all sources share: boxes, node keys, and nodes prepared for drawing and picking.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

use glam::DVec3;

use crate::packed::{gap_code, gap_from_code, Attrs, PackedPoint, QUANT_BITS, QUANT_MAX, QUANT_STEPS};

/// Axis-aligned box in world coordinates.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Aabb {
    pub min: DVec3,
    pub max: DVec3,
}

impl Aabb {
    pub fn new(min: DVec3, max: DVec3) -> Self {
        Self { min, max }
    }

    pub fn empty() -> Self {
        Self::new(DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY))
    }

    pub fn cube(min: DVec3, size: f64) -> Self {
        Self::new(min, min + DVec3::splat(size))
    }

    /// False for the box of "no points" and for headers that hold NaN or swapped limits.
    pub fn is_valid(&self) -> bool {
        self.min.is_finite() && self.max.is_finite() && self.min.cmple(self.max).all()
    }

    pub fn center(&self) -> DVec3 {
        (self.min + self.max) * 0.5
    }

    pub fn size(&self) -> DVec3 {
        self.max - self.min
    }

    /// Longest edge.
    pub fn max_extent(&self) -> f64 {
        self.size().max_element()
    }

    pub fn radius(&self) -> f64 {
        self.size().length() * 0.5
    }

    pub fn include(&mut self, p: DVec3) {
        self.min = self.min.min(p);
        self.max = self.max.max(p);
    }

    pub fn intersects(&self, o: &Aabb) -> bool {
        self.min.cmple(o.max).all() && self.max.cmpge(o.min).all()
    }

    /// Distance to another box, 0 if they touch.
    pub fn gap(&self, o: &Aabb) -> f64 {
        (self.min - o.max).max(o.min - self.max).max(DVec3::ZERO).length()
    }

    pub fn contains_box(&self, o: &Aabb) -> bool {
        self.min.cmple(o.min).all() && self.max.cmpge(o.max).all()
    }
}

/// Octree node address, as in the COPC 1.0 specification.
#[derive(Copy, Clone, Debug, Hash, Eq, PartialEq, Ord, PartialOrd)]
pub struct VoxelKey {
    pub level: i32,
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl VoxelKey {
    pub const ROOT: Self = Self { level: 0, x: 0, y: 0, z: 0 };

    /// The node's cube inside the root cube.
    pub fn cube(&self, root: &Aabb) -> Aabb {
        let step = root.max_extent() / (1u64 << self.level.clamp(0, 62)) as f64;
        Aabb::cube(root.min + DVec3::new(self.x as f64, self.y as f64, self.z as f64) * step, step)
    }

    /// Child `i`: bit 0 is the upper half in x, bit 1 in y, bit 2 in z.
    pub fn child(&self, i: usize) -> VoxelKey {
        let i = i as i32;
        VoxelKey {
            level: self.level + 1,
            x: self.x * 2 + (i & 1),
            y: self.y * 2 + ((i >> 1) & 1),
            z: self.z * 2 + ((i >> 2) & 1),
        }
    }

    pub fn parent(&self) -> Option<VoxelKey> {
        (self.level > 0).then(|| VoxelKey {
            level: self.level - 1,
            x: self.x >> 1,
            y: self.y >> 1,
            z: self.z >> 1,
        })
    }

    /// The node of a level that this one is in, or itself if it is above.
    pub fn above(&self, level: i32) -> VoxelKey {
        let up = (self.level - level).max(0);
        VoxelKey { level: self.level - up, x: self.x >> up, y: self.y >> up, z: self.z >> up }
    }

    /// False for keys that can't exist, as damaged files have them.
    pub fn is_valid(&self) -> bool {
        let ok = |v: i32| v >= 0 && (self.level >= 31 || (v as i64) < (1i64 << self.level));
        (0..=30).contains(&self.level) && ok(self.x) && ok(self.y) && ok(self.z)
    }
}

/// Fast hasher for `VoxelKey`: the tree walk makes thousands of look-ups per frame.
#[derive(Default, Clone, Copy)]
pub struct KeyHasher(u64);

impl Hasher for KeyHasher {
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 29)
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_i32(b as i32);
        }
    }
    fn write_i32(&mut self, v: i32) {
        self.0 = (self.0.rotate_left(23) ^ v as u32 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

pub type NodeMap<T> = HashMap<VoxelKey, T, BuildHasherDefault<KeyHasher>>;
pub type NodeSet = HashSet<VoxelKey, BuildHasherDefault<KeyHasher>>;

/// Where a node's points are in the file.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct HierarchyEntry {
    pub offset: u64,
    pub byte_size: u32,
    /// Number of points; 0 for a node that only has children; `PAGE` when the entry points to more of the tree.
    pub point_count: i32,
}

impl HierarchyEntry {
    pub const PAGE: i32 = -1;

    pub fn is_page(&self) -> bool {
        self.point_count == Self::PAGE
    }
}

/// Limits of `BLOCK` consecutive points, in steps of the node.
#[derive(Copy, Clone, Debug)]
pub struct Block {
    pub min: [u32; 3],
    pub max: [u32; 3],
}

/// Points per block. Points are sorted along a space-filling curve, so a block is a small patch of the cloud.
pub const BLOCK: usize = 256;

/// With fewer points, an octant can be nothing but dust and birds.
pub const FEW: u32 = 400;

/// Number of the octant that a place in a node is in.
pub fn octant(q: [u32; 3]) -> usize {
    (0..3).fold(0, |o, a| o | ((q[a] >> (QUANT_BITS - 1)) as usize & 1) << a)
}

/// An octree node, ready for the GPU and for picking.
#[derive(Debug)]
pub struct DecodedNode {
    pub key: VoxelKey,
    /// Lower corner of the cube the positions are stored in.
    pub origin: DVec3,
    /// Edge length of that cube.
    pub size: f64,
    /// Sorted along a space-filling curve.
    pub points: Vec<PackedPoint>,
    pub blocks: Vec<Block>,
    /// Box around the points. Much smaller than the cube for a flat survey.
    pub bounds: Aabb,
    /// Typical distance between neighbouring points.
    pub gap: f32,
    /// Distance in its densest tenth. Points of coarser nodes among them are drawn with this one, or a dense pipe on
    /// thinly scanned ground would be covered by points as large as those of the ground.
    pub fine_gap: f32,
    /// The distance that counts in each octant: `gap`, or a larger one where a good part of the ground is thinner. Most
    /// points can lie on a dense strip that covers hardly anything. As large as the octant where there are no points.
    pub gaps: [f32; 8],
    /// The distance that is not exceeded on nearly all of each octant's ground, see `wide_gaps`.
    pub wide: [f32; 8],
    /// Which eighths of each octant hold points, one bit each. The file's list says which of them have finer nodes.
    pub parts: [u8; 8],
    pub has_rgb: bool,
    /// Points per classification code, only the codes that occur.
    pub classes: Vec<(u8, u32)>,
    /// Points per octant.
    pub octants: [u32; 8],
    /// Places of the points in octants with fewer than `FEW` of them, see `lod::alone`.
    pub few: Vec<[u32; 3]>,
    /// False when points lay outside the node's cube, so that the cube had to be enlarged.
    pub aligned: bool,
}

/// A point with its position, before a node is made of it.
#[derive(Copy, Clone, Debug)]
pub struct RawPoint {
    pub pos: DVec3,
    pub attrs: Attrs,
}

impl DecodedNode {
    pub fn empty(key: VoxelKey, cube: &Aabb) -> Self {
        Self {
            key,
            origin: cube.min,
            size: cube.max_extent(),
            points: Vec::new(),
            blocks: Vec::new(),
            bounds: Aabb::empty(),
            gap: 0.0,
            fine_gap: 0.0,
            gaps: [cube.max_extent() as f32 * 0.5; 8],
            wide: [cube.max_extent() as f32 * 0.5; 8],
            parts: [0; 8],
            has_rgb: false,
            classes: Vec::new(),
            octants: [0; 8],
            few: Vec::new(),
            aligned: true,
        }
    }

    pub fn bytes(&self) -> usize {
        self.points.len() * std::mem::size_of::<PackedPoint>() + self.blocks.len() * std::mem::size_of::<Block>()
    }

    /// Edge length of one quantisation step.
    pub fn step(&self) -> f64 {
        self.size / QUANT_STEPS
    }

    pub fn world(&self, p: PackedPoint) -> DVec3 {
        let [x, y, z] = p.q();
        self.origin + DVec3::new(x as f64, y as f64, z as f64) * self.step()
    }

    /// Makes a node from points in any order. `spacing` is the distance between points the format promises, if any.
    pub fn from_raw(key: VoxelKey, cube: &Aabb, has_rgb: bool, spacing: f64, raw: &[RawPoint]) -> Self {
        // Writers sometimes put points slightly outside the cube they belong to. Clamping would move them.
        let mut frame = *cube;
        let tolerance = cube.max_extent() / QUANT_STEPS;
        let mut data = Aabb::empty();
        for p in raw {
            data.include(p.pos);
        }
        let mut aligned = true;
        if !raw.is_empty()
            && ((cube.min - data.min).max_element() > tolerance || (data.max - cube.max).max_element() > tolerance)
        {
            let min = cube.min.min(data.min);
            let max = cube.max.max(data.max);
            frame = Aabb::cube(min, (max - min).max_element() * (1.0 + 1e-9));
            aligned = false;
        }
        let size = frame.max_extent().max(1e-9);
        let inv = QUANT_STEPS / size;
        let mut points: Vec<PackedPoint> = Vec::with_capacity(raw.len());
        for p in raw {
            let q = (p.pos - frame.min) * inv;
            let c = |v: f64| v.round().clamp(0.0, QUANT_MAX as f64) as u32;
            points.push(PackedPoint::new([c(q.x), c(q.y), c(q.z)], p.attrs));
        }
        let mut node = Self::from_packed(key, frame.min, size, has_rgb, spacing, points, false);
        node.aligned = aligned;
        if !aligned {
            // its eighths are not those of the octree, so nothing can be said about them
            node.parts = [u8::MAX; 8];
        }
        node
    }

    /// Makes a node from packed points. `sorted` says that they already follow the space-filling curve.
    pub fn from_packed(
        key: VoxelKey,
        origin: DVec3,
        size: f64,
        has_rgb: bool,
        spacing: f64,
        mut points: Vec<PackedPoint>,
        sorted: bool,
    ) -> Self {
        if !sorted {
            sort_along_curve(&mut points);
        }
        let limit = if spacing.is_finite() && spacing > 0.0 { (spacing / size) as f32 * 1.5 } else { 1.0 };
        // a file can promise anything, also points that are closer together than positions can be told apart
        let limit = limit.clamp(4.0 / QUANT_STEPS as f32, 1.0);
        let (gap, fine_gap) = measure_gaps(&mut points, limit);
        let wide = wide_gaps(&points).map(|g| g * size as f32);
        mark_single(&mut points, gap, limit);
        let gaps = octant_gaps(&points, gap, if spacing.is_finite() && spacing > 0.0 { (spacing / size) as f32 } else { 1.0 }).map(|g| g * size as f32);
        let (gap, fine_gap) = (gap * size as f32, fine_gap * size as f32);

        let mut lo = [u32::MAX; 3];
        let mut hi = [0u32; 3];
        let mut blocks = Vec::with_capacity(points.len().div_ceil(BLOCK));
        for chunk in points.chunks(BLOCK) {
            let mut b = Block { min: [u32::MAX; 3], max: [0; 3] };
            for p in chunk {
                let q = p.q();
                for a in 0..3 {
                    b.min[a] = b.min[a].min(q[a]);
                    b.max[a] = b.max[a].max(q[a]);
                }
            }
            for a in 0..3 {
                lo[a] = lo[a].min(b.min[a]);
                hi[a] = hi[a].max(b.max[a]);
            }
            blocks.push(b);
        }
        let step = size / QUANT_STEPS;
        let at = |q: [u32; 3]| origin + DVec3::new(q[0] as f64, q[1] as f64, q[2] as f64) * step;
        let bounds = if points.is_empty() { Aabb::empty() } else { Aabb::new(at(lo), at(hi)) };

        let mut histogram = [0u32; 256];
        let mut octants = [0u32; 8];
        let mut parts = [0u8; 8];
        for p in &points {
            histogram[p.class() as usize] += 1;
            let o = octant(p.q());
            octants[o] += 1;
            parts[o] |= 1 << octant(p.q().map(|v| v << 1));
        }
        let few = match octants.iter().any(|n| (1..FEW).contains(n)) {
            true => points.iter().map(|p| p.q()).filter(|q| octants[octant(*q)] < FEW).collect(),
            false => Vec::new(),
        };
        let classes = (0u16..256).filter(|&c| histogram[c as usize] > 0).map(|c| (c as u8, histogram[c as usize])).collect();
        Self { key, origin, size, points, blocks, bounds, gap, fine_gap, gaps, wide, parts, has_rgb, classes, octants, few, aligned: true }
    }
}

/// Spreads the low 21 bits so that two zero bits follow each of them.
#[inline]
pub fn spread3(v: u32) -> u64 {
    let mut x = v as u64 & 0x1F_FFFF;
    x = (x | (x << 32)) & 0x001F_0000_0000_FFFF;
    x = (x | (x << 16)) & 0x001F_0000_FF00_00FF;
    x = (x | (x << 8)) & 0x100F_00F0_0F00_F00F;
    x = (x | (x << 4)) & 0x10C3_0C30_C30C_30C3;
    (x | (x << 2)) & 0x1249_2492_4924_9249
}

/// Position along the space-filling (Morton) curve. Its top three bits are the child index.
#[inline]
pub fn morton(q: [u32; 3]) -> u64 {
    spread3(q[0]) | (spread3(q[1]) << 1) | (spread3(q[2]) << 2)
}

/// Sorts by the top 10 bits per axis of the curve (radix sort: three passes, no comparisons).
fn sort_along_curve(points: &mut Vec<PackedPoint>) {
    const BITS: u32 = 10;
    const BUCKETS: usize = 1 << BITS;
    if points.len() < 2 {
        return;
    }
    let shift = QUANT_BITS - BITS;
    let mut order: Vec<(u32, u32)> = Vec::with_capacity(points.len());
    let mut count = [[0u32; BUCKETS]; 3];
    let (mut last, mut in_order) = (0, true);
    for (i, p) in points.iter().enumerate() {
        let [x, y, z] = p.q();
        let k = spread10(x >> shift) | (spread10(y >> shift) << 1) | (spread10(z >> shift) << 2);
        in_order &= last <= k;
        last = k;
        for (pass, c) in count.iter_mut().enumerate() {
            c[(k >> (pass as u32 * BITS)) as usize & (BUCKETS - 1)] += 1;
        }
        order.push((k, i as u32));
    }
    if in_order {
        return;
    }
    let mut other = vec![(0u32, 0u32); order.len()];
    for (pass, count) in count.iter_mut().enumerate() {
        let mut sum = 0;
        for c in count.iter_mut() {
            sum += std::mem::replace(c, sum);
        }
        for &(k, i) in &order {
            let slot = &mut count[(k >> (pass as u32 * BITS)) as usize & (BUCKETS - 1)];
            other[*slot as usize] = (k, i);
            *slot += 1;
        }
        std::mem::swap(&mut order, &mut other);
    }
    *points = order.iter().map(|&(_, i)| points[i as usize]).collect();
}

/// `spread3` for ten bits.
#[inline]
fn spread10(v: u32) -> u32 {
    let mut x = v & 0x3FF;
    x = (x | (x << 16)) & 0x0300_00FF;
    x = (x | (x << 8)) & 0x0300_F00F;
    x = (x | (x << 4)) & 0x030C_30C3;
    (x | (x << 2)) & 0x0924_9249
}

/// Neighbours looked at on each side along the curve.
const NEIGHBOURS: usize = 4;

#[inline(always)]
fn lesser(a: f32, b: f32) -> f32 {
    if a < b { a } else { b }
}

#[inline(always)]
fn greater(a: f32, b: f32) -> f32 {
    if a > b { a } else { b }
}

/// Stores with every point how far its neighbours are. Returns the typical distance and that of the densest tenth, as
/// fractions of the node.
///
/// Neighbours are taken along the curve instead of searched in space. That misses some, so the second nearest of the
/// eight is used and evened out with the points around it. `limit` is the largest gap believed. The loops are simple
/// on purpose: the compiler turns them into vector instructions.
fn measure_gaps(points: &mut [PackedPoint], limit: f32) -> (f32, f32) {
    let n = points.len();
    if n < 3 {
        points.iter_mut().for_each(|p| p.set_gap(limit));
        return (limit, limit);
    }
    const FAR: f32 = 1e30;
    // padded on both sides, so that every point has all its neighbours
    let pad = NEIGHBOURS;
    let mut axis: [Vec<f32>; 3] = std::array::from_fn(|_| vec![0.0; n + 2 * pad]);
    for (i, p) in points.iter().enumerate() {
        let q = p.q();
        for a in 0..3 {
            axis[a][i + pad] = q[a] as f32;
        }
    }
    // squared distances to the nearest and the second nearest
    let mut first = vec![FAR; n + 2 * pad];
    let mut second = vec![FAR; n + 2 * pad];
    let mut d = vec![0.0f32; n + pad];
    for k in 1..=NEIGHBOURS {
        if k >= n {
            break;
        }
        let pairs = n - k;
        let [x, y, z] = &axis;
        let (x0, x1) = (&x[pad..pad + pairs], &x[pad + k..pad + k + pairs]);
        let (y0, y1) = (&y[pad..pad + pairs], &y[pad + k..pad + k + pairs]);
        let (z0, z1) = (&z[pad..pad + pairs], &z[pad + k..pad + k + pairs]);
        for i in 0..pairs {
            let (dx, dy, dz) = (x1[i] - x0[i], y1[i] - y0[i], z1[i] - z0[i]);
            d[i] = dx * dx + dy * dy + dz * dz;
        }
        // each distance counts for both of its points
        for start in [pad, pad + k] {
            let (f, s) = (&mut first[start..start + pairs], &mut second[start..start + pairs]);
            for i in 0..pairs {
                let v = d[i];
                let more = greater(f[i], v);
                f[i] = lesser(f[i], v);
                s[i] = lesser(s[i], more);
            }
        }
    }
    // Even out over the neighbourhood: a median of five resists the odd far neighbour.
    for i in 0..pad {
        second[i] = second[pad];
        second[pad + n + i] = second[pad + n - 1];
    }
    let mut middle = vec![0.0f32; n];
    let s = &second[pad - 2..pad + n + 2];
    for i in 0..n {
        let (a, b, c, e, f) = (s[i], s[i + 1], s[i + 2], s[i + 3], s[i + 4]);
        let (a, b) = (lesser(a, b), greater(a, b));
        let (c, e) = (lesser(c, e), greater(c, e));
        // the smallest and the largest of the first four can't be the middle one
        let (low, high) = (greater(a, c), lesser(b, e));
        middle[i] = greater(lesser(low, high), lesser(greater(low, high), f));
    }
    let floor = 1.0 / QUANT_STEPS as f32;
    let mut histogram = [0u32; 256];
    for (p, m) in points.iter_mut().zip(&middle) {
        p.set_gap((m.sqrt() * floor).clamp(floor, limit));
        histogram[p.gap_code() as usize] += 1;
    }
    // low codes stand for large gaps
    let share = |of_all: f32| {
        let mut left = (n as f32 * of_all) as i64;
        let code = histogram.iter().position(|&c| {
            left -= c as i64;
            left < 0
        });
        code.map_or(limit, |c| gap_from_code(c as u32))
    };
    let typical = share(0.5);
    (typical, share(0.9).max(typical / 8.0))
}

/// See `DecodedNode::gaps`, as fractions of the node. `usual` is the distance that half of the points have, and `promised`
/// the largest one that the format allows.
///
/// Many files don't keep that promise: their coarse nodes are a random sample of the cloud. A dense rail across thin asphalt
/// gets nearly all points of such a node, and the few on the asphalt are much farther apart than they should be. So the
/// ground of each octant is divided into cells, and those with too few points are thin.
fn octant_gaps(points: &[PackedPoint], usual: f32, promised: f32) -> [f32; 8] {
    /// Points at random have different distances as well. From this many times the usual one on, ground is thin.
    const THIN: f32 = 2.5;
    /// Share of the ground that may be thin without counting.
    const PART: f32 = 0.05;
    /// Cells along an octant.
    const GRID: usize = 16;
    const CELL: f32 = 0.5 / GRID as f32;
    let shift = QUANT_BITS - 1 - GRID.ilog2();
    let (mut low, mut high) = ([[u32::MAX; 3]; 8], [[0u32; 3]; 8]);
    for p in points {
        let q = p.q();
        let o = octant(q);
        for a in 0..3 {
            low[o][a] = low[o][a].min(q[a]);
            high[o][a] = high[o][a].max(q[a]);
        }
    }
    // looked at from the side on which the points take up the most room
    let flat: [usize; 8] = std::array::from_fn(|o| (0..3).min_by_key(|&a| (high[o][a].saturating_sub(low[o][a]), 2 - a)).unwrap_or(2));
    let mut cells = [[0u32; GRID * GRID]; 8];
    for p in points {
        let q = p.q();
        let o = octant(q);
        let at = |a: usize| (q[a] >> shift) as usize % GRID;
        cells[o][at((flat[o] + 1) % 3) + at((flat[o] + 2) % 3) * GRID] += 1;
    }
    // with more points than this, a cell is as dense as usual
    let enough = (CELL / (usual * THIN)).powi(2);
    cells.map(|cells| {
        let used = cells.iter().filter(|n| **n > 0).count();
        if used == 0 {
            // whatever is there, it is only in finer nodes
            return 0.5;
        }
        // Beside dense ground, a cell can have few points because the ground ends in it, or leaves the octant.
        let open = |x: usize, y: usize| {
            let around = |v: usize| v.saturating_sub(1)..=(v + 1).min(GRID - 1);
            around(y).all(|y| around(x).all(|x| cells[x + y * GRID] as f32 <= enough))
        };
        let (mut thin, mut points, mut free) = (0, 0, [0usize; GRID]);
        let mut rows = [(GRID, 0); GRID];
        for y in 0..GRID {
            for x in (0..GRID).filter(|&x| open(x, y)) {
                free[y] += 1;
                let n = cells[x + y * GRID];
                if n > 0 {
                    (thin, points) = (thin + 1, points + n);
                    rows[y] = (rows[y].0.min(x), rows[y].1.max(x));
                }
            }
        }
        if thin == 0 || (thin as f32) < used as f32 * PART {
            return usual.min(promised);
        }
        // the open ground between the first and the last row with points on it
        let mut with = (0..GRID).filter(|&y| rows[y].0 <= rows[y].1);
        let first = with.next().unwrap_or(0);
        let last = with.last().unwrap_or(first);
        let ground: usize = free[first..=last].iter().sum();
        (CELL * (ground.max(thin) as f32 / points as f32).sqrt()).max(usual * THIN)
    })
}

/// The distance between points in each octant that is not exceeded on 95 % of its ground, as a fraction of the node. The
/// usual distance says little where the ground gets thinner: few points stand there, but they stand for much of it.
fn wide_gaps(points: &[PackedPoint]) -> [f32; 8] {
    const REST: f32 = 0.05;
    let mut histogram = [[0u32; 256]; 8];
    for p in points {
        histogram[octant(p.q())][p.gap_code() as usize] += 1;
    }
    histogram.map(|h| {
        let ground = |(code, n): (usize, &u32)| *n as f32 * gap_from_code(code as u32).powi(2);
        let mut left = h.iter().enumerate().map(ground).sum::<f32>() * REST;
        // low codes stand for large gaps
        let code = h.iter().enumerate().position(|c| {
            left -= ground(c);
            left < 0.0
        });
        code.map_or(0.0, |c| gap_from_code(c as u32))
    })
}

/// Finds points that stand by themselves or with a few others, such as the top of a lamp post. A point is drawn as large
/// as the space around it, so that surfaces look closed. These have much space, but there is nothing to close: they would
/// only be the largest points of the picture.
///
/// Many points with large gaps close to each other are a thinly scanned surface. `usual` is the typical gap of the node,
/// and `limit` the largest one, both as fractions of it.
fn mark_single(points: &mut [PackedPoint], usual: f32, limit: f32) {
    /// Points with large gaps around a point, itself included, from which on they are a surface.
    const SURFACE: u32 = 8;
    let code = gap_code(usual);
    // 1.8 and 1.25 times the usual gap
    let (large, wide) = (code.saturating_sub(13), code.saturating_sub(5));
    if points.len() < 3 || !points.iter().any(|p| p.gap_code() <= large) {
        return;
    }
    // Cells of about the largest gap. With the ones next to it, a cell reaches to the points that matter.
    let bits = (1.0 / (limit * 1.34)).log2().floor().clamp(2.0, 6.0) as u32;
    let last = (1usize << bits) - 1;
    let mut cells = vec![0u8; 1 << (3 * bits)];
    let cell = |p: &PackedPoint| p.q().map(|v| (v >> (QUANT_BITS - bits)) as usize);
    let slot = |x: usize, y: usize, z: usize| x | y << bits | z << (2 * bits);
    for p in points.iter().filter(|p| p.gap_code() <= wide) {
        let [x, y, z] = cell(p);
        let c = &mut cells[slot(x, y, z)];
        *c = c.saturating_add(1);
    }
    for p in points.iter_mut().filter(|p| p.gap_code() <= large) {
        let [x, y, z] = cell(p).map(|v| v.saturating_sub(1)..=(v + 1).min(last));
        let around = |z: usize| -> u32 { y.clone().flat_map(|y| x.clone().map(move |x| (x, y))).map(|(x, y)| cells[slot(x, y, z)] as u32).sum() };
        if z.map(around).sum::<u32>() < SURFACE {
            p.set_single();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn random(seed: &mut u64) -> f64 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed >> 11) as f64 / (1u64 << 53) as f64
    }

    #[test]
    fn boxes_know_their_distance() {
        let cube = |x: f64, y: f64| Aabb::cube(DVec3::new(x, y, 0.0), 1.0);
        assert_eq!(cube(0.0, 0.0).gap(&cube(0.5, 0.5)), 0.0);
        assert_eq!(cube(0.0, 0.0).gap(&cube(4.0, 5.0)), 5.0);
        assert_eq!(cube(4.0, 5.0).gap(&cube(0.0, 0.0)), 5.0);
    }

    #[test]
    fn keys_children_and_parents_agree() {
        let k = VoxelKey { level: 3, x: 5, y: 2, z: 7 };
        for i in 0..8 {
            let c = k.child(i);
            assert_eq!(c.parent(), Some(k));
        }
        assert_eq!(VoxelKey::ROOT.parent(), None);
        assert!(k.is_valid());
        assert!(!VoxelKey { level: 3, x: 8, y: 0, z: 0 }.is_valid());
        assert!(!VoxelKey { level: 3, x: -1, y: -1, z: -1 }.is_valid());
        let root = Aabb::cube(DVec3::new(100.0, 200.0, 0.0), 80.0);
        assert_eq!(k.cube(&root), Aabb::cube(DVec3::new(150.0, 220.0, 70.0), 10.0));
    }

    #[test]
    fn curve_order_follows_the_children() {
        for i in 0..8u32 {
            let q = [(i & 1) << 20, ((i >> 1) & 1) << 20, ((i >> 2) & 1) << 20];
            assert_eq!(morton(q) >> 60, i as u64);
        }
    }

    #[test]
    fn node_keeps_positions_attributes_and_bounds() {
        let mut seed = 42;
        let cube = Aabb::cube(DVec3::new(512_000.0, 2_458_000.0, 60.0), 3000.0);
        let raw: Vec<RawPoint> = (0..5000)
            .map(|i| RawPoint {
                pos: cube.min + DVec3::new(random(&mut seed) * 3000.0, random(&mut seed) * 180.0, 50.0 + random(&mut seed)),
                attrs: Attrs { rgb: [1, 2, 3], class: (i % 3) as u8, intensity: i as u16, return_number: 1, returns: 1 },
            })
            .collect();
        let node = DecodedNode::from_raw(VoxelKey::ROOT, &cube, true, 0.0, &raw);
        assert_eq!(node.points.len(), 5000);
        assert!(node.aligned);
        for p in &node.points {
            let source = raw[p.intensity() as usize];
            assert!((node.world(*p) - source.pos).abs().max_element() <= node.step() * 0.5 + 1e-6);
            assert_eq!(p.class(), source.attrs.class);
        }
        // 1.4 mm for a 3 km node; the 16-bit positions used before had 46 mm.
        assert!(node.step() < 0.0015);
        assert_eq!(node.classes.iter().map(|c| c.1).sum::<u32>(), 5000);
        assert!(node.bounds.size().z < 1.1);
        let codes: Vec<u64> = node.points.iter().map(|p| morton(p.q()) >> 33).collect();
        assert!(codes.windows(2).all(|w| w[0] <= w[1]));
        for (b, chunk) in node.blocks.iter().zip(node.points.chunks(BLOCK)) {
            for p in chunk {
                let q = p.q();
                assert!((0..3).all(|a| b.min[a] <= q[a] && q[a] <= b.max[a]));
            }
        }
    }

    #[test]
    fn points_outside_their_cube_are_not_moved() {
        let cube = Aabb::cube(DVec3::ZERO, 10.0);
        let raw: Vec<RawPoint> =
            [-3.0, 5.0, 14.0].iter().map(|&x| RawPoint { pos: DVec3::new(x, 1.0, 1.0), attrs: Attrs::default() }).collect();
        let node = DecodedNode::from_raw(VoxelKey::ROOT, &cube, false, 0.0, &raw);
        assert!(!node.aligned);
        assert!((node.bounds.min.x + 3.0).abs() < 1e-4 && (node.bounds.max.x - 14.0).abs() < 1e-4);
    }

    /// The estimate has to be close to the real distance, also where a dense object lies on sparse ground.
    #[test]
    fn gaps_are_realistic() {
        let mut seed = 7;
        let cube = Aabb::cube(DVec3::ZERO, 47.0);
        let mut raw = Vec::new();
        // ground with 37 points per m2: 0.164 m apart
        for _ in 0..(47.0 * 47.0 * 37.0) as usize {
            let p = DVec3::new(random(&mut seed) * 47.0, random(&mut seed) * 47.0, 20.0 + random(&mut seed) * 0.02);
            raw.push(RawPoint { pos: p, attrs: Attrs { class: 2, ..Default::default() } });
        }
        // a pipe of 0.324 m with 560 points per m2: 0.042 m apart
        for _ in 0..(47.0 * 0.324 * std::f64::consts::PI * 560.0) as usize {
            let a = random(&mut seed) * std::f64::consts::TAU;
            let p = DVec3::new(random(&mut seed) * 47.0, 23.0 + 0.162 * a.cos(), 20.6 + 0.162 * a.sin());
            raw.push(RawPoint { pos: p, attrs: Attrs { class: 14, ..Default::default() } });
        }
        let node = DecodedNode::from_raw(VoxelKey::ROOT, &cube, false, 0.0, &raw);
        let median = |class: u8| {
            let mut g: Vec<f32> = node.points.iter().filter(|p| p.class() == class).map(|p| p.gap() * 47.0).collect();
            g.sort_by(f32::total_cmp);
            (g[g.len() / 10], g[g.len() / 2], g[g.len() * 9 / 10])
        };
        println!("ground {:?} (0.164), pipe {:?} (0.042), node {}", median(2), median(14), node.gap);
        assert!((0.10..0.26).contains(&median(2).1));
        assert!((0.025..0.08).contains(&median(14).1));
    }

    /// A block with a dense strip is not dense everywhere, although most of its points say so.
    #[test]
    fn thin_ground_beside_a_dense_strip_is_noticed() {
        let mut seed = 5;
        let cube = Aabb::cube(DVec3::ZERO, 40.0);
        let mut raw = Vec::new();
        let mut add = |n: usize, from: (f64, f64), to: (f64, f64)| {
            for _ in 0..n {
                let (x, y) = (from.0 + random(&mut seed) * (to.0 - from.0), from.1 + random(&mut seed) * (to.1 - from.1));
                raw.push(RawPoint { pos: DVec3::new(x, y, 5.0 + random(&mut seed) * 0.02), attrs: Attrs::default() });
            }
        };
        // one octant with a strip of 900 points per m2 on ground with 9, one with 900 everywhere, one with 9, one empty
        add(36_000, (0.0, 0.0), (2.0, 20.0));
        add(3_240, (2.0, 0.0), (20.0, 20.0));
        add(360_000, (20.0, 0.0), (40.0, 19.9));
        add(3_600, (0.0, 20.0), (19.9, 40.0));
        let node = DecodedNode::from_raw(VoxelKey::ROOT, &cube, false, 40.0 / 128.0, &raw);
        println!("{} {:?}", node.gap, node.gaps);
        assert!((0.02..0.05).contains(&node.gap));
        assert!((0.2..0.5).contains(&node.gaps[0]) && (0.2..0.5).contains(&node.gaps[2]));
        assert_eq!((node.gaps[1], node.gaps[3]), (node.gap, 20.0));
        assert_eq!(node.parts, [15, 15, 15, 0, 0, 0, 0, 0]);

        // a random sample of a rail and of ground that is a thousand times thinner
        let mut raw = Vec::new();
        for i in 0..50_000 {
            let (x, y, z) = if i % 1000 == 0 { (random(&mut seed) * 19.9, random(&mut seed) * 19.9, 5.0) } else { (random(&mut seed) * 0.3, random(&mut seed) * 19.9, 5.6) };
            raw.push(RawPoint { pos: DVec3::new(x, y, z), attrs: Attrs::default() });
        }
        let node = DecodedNode::from_raw(VoxelKey::ROOT, &cube, false, 40.0 / 128.0, &raw);
        // 50 points on 400 m2 are 2.8 m apart, whatever the format promises
        assert!(node.gap < 0.05 && (1.5..5.0).contains(&node.gaps[0]), "{} {:?}", node.gap, node.gaps);
    }

    #[test]
    fn ground_that_gets_thinner_is_wide_in_places() {
        let mut seed = 9;
        let mut raw = Vec::new();
        for _ in 0..60_000 {
            // one octant with 200 points per m2 everywhere, one in which they get fewer from left to right
            let (x, y) = (random(&mut seed) * 20.0, random(&mut seed) * 20.0);
            raw.push(DVec3::new(x, y, 5.0));
            if random(&mut seed) < (-x / 7.0).exp() {
                raw.push(DVec3::new(x + 20.0, y, 5.0));
            }
        }
        let raw: Vec<RawPoint> = raw.into_iter().map(|pos| RawPoint { pos, attrs: Attrs::default() }).collect();
        let node = DecodedNode::from_raw(VoxelKey::ROOT, &Aabb::cube(DVec3::ZERO, 40.0), false, 40.0 / 128.0, &raw);
        // even ground at random places, see `lod::EVEN`
        assert!((1.6..2.0).contains(&(node.wide[0] / node.gap)), "{} {:?}", node.gap, node.wide);
        assert!(node.wide[1] > node.gap * 3.0, "{} {:?}", node.gap, node.wide);
        assert_eq!(node.wide[3], 0.0);
    }

    /// A lamp post and a wire are no surface, thin ground beside something dense is one.
    #[test]
    fn single_points_are_found() {
        let mut seed = 11;
        let cube = Aabb::cube(DVec3::ZERO, 50.0);
        for dense in [false, true] {
            let mut raw = Vec::new();
            let mut add = |pos: DVec3, class: u8| raw.push(RawPoint { pos, attrs: Attrs { class, ..Default::default() } });
            // ground with 10 points per m2: 0.32 m apart
            for _ in 0..25_000 {
                add(DVec3::new(random(&mut seed) * 50.0, random(&mut seed) * 50.0, 10.0 + random(&mut seed) * 0.03), 2);
            }
            // the tops of nine lamps with three points each, 8 m above it
            for i in 0..27 {
                let lamp = DVec3::new((i / 9) as f64 * 12.0 + 9.0, (i / 3 % 3) as f64 * 12.0 + 9.0, 18.0);
                add(lamp + DVec3::new(random(&mut seed), random(&mut seed), random(&mut seed)) * 0.7, 19);
            }
            // a wall with 900 points per m2, more points than the ground has
            for _ in 0..if dense { 45_000 } else { 0 } {
                add(DVec3::new(20.0 + random(&mut seed) * 10.0, 25.0, 10.0 + random(&mut seed) * 5.0), 6);
            }
            let node = DecodedNode::from_raw(VoxelKey::ROOT, &cube, false, 50.0 / 128.0, &raw);
            let single = |class: u8| {
                let of: Vec<bool> = node.points.iter().filter(|p| p.class() == class).map(|p| p.is_single()).collect();
                of.iter().filter(|s| **s).count() as f64 / of.len() as f64
            };
            assert!(single(19) > 0.6 && single(2) < 0.002, "{dense}: lamps {}, ground {}, usual gap {}", single(19), single(2), node.gap);
            assert!(!dense || single(6) == 0.0);
            // the others have a neighbour close by
            let largest = node.points.iter().filter(|p| p.class() == 19 && !p.is_single()).map(|p| p.gap() * 50.0).fold(0.0, f32::max);
            assert!(largest < 1.9 * node.gap, "{largest} {}", node.gap);
        }
    }

    #[test]
    fn any_promised_distance_will_do() {
        let cube = Aabb::cube(DVec3::ZERO, 10.0);
        let raw: Vec<RawPoint> = (0..500).map(|i| RawPoint { pos: DVec3::new((i % 25) as f64 * 0.4, (i / 25) as f64 * 0.4, 1.0), attrs: Attrs::default() }).collect();
        for spacing in [0.0, 1e-300, 1e-9, 1e-4, 0.08, 1e9, f64::NAN, f64::INFINITY, -1.0] {
            let n = DecodedNode::from_raw(VoxelKey::ROOT, &cube, false, spacing, &raw);
            assert!(n.points.len() == 500 && n.gap > 0.0 && n.gap <= 10.1, "{spacing}: {}", n.gap);
        }
    }
}
