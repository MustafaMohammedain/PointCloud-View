//! Clumps of points that hang in the air: noise, fog, flocks of birds. They are dense enough to look like something, but they
//! touch nothing, and there is ground below them (or above, for echoes from under it).
//!
//! The octree tells which cells of the cloud have points without reading them. Cells that touch belong together. The
//! ground, with everything that stands on it, is one large group, and a clump in the air is a small one of its own.

use std::collections::HashSet;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::octree::{DecodedNode, NodeMap, NodeSet, VoxelKey};
use crate::packed::QUANT_BITS;
use crate::source::{CloudInfo, PointSource};
use crate::{stream, system};

/// Edge length of the smallest cells in metres. Something has to be at least that far from everything else. A tree whose
/// trunk was not scanned stays, and so does a roof without walls.
const CELL: f64 = 8.0;
/// So many sizes of cells are tried, each twice as large as the one before: from far away, only a few points of the
/// ground are read, and they only touch in large cells. The shader has the same number.
const SIZES: i32 = 5;
/// A group with more than one of this many points of the largest one is no noise.
const SMALL: u64 = 50;

/// For clouds without such points, in the numbers for the shader.
pub const NONE: u32 = 0xFF00;

/// Cells of the octree with nothing but such points.
#[derive(Default)]
pub struct Air {
    /// Level of the smallest cells.
    level: i32,
    cells: NodeSet,
}

impl Air {
    /// The level of the cells and the number of the cloud, for the shader.
    pub fn place(&self, cloud: u32) -> u32 {
        if self.cells.is_empty() { NONE } else { (self.level as u32) << 8 | cloud << 16 }
    }

    pub fn holds(&self, node: &DecodedNode, q: [u32; 3]) -> bool {
        let sizes = (self.level - SIZES + 1).max(1)..=self.level;
        !self.cells.is_empty() && node.aligned && sizes.into_iter().any(|l| self.cells.contains(&cell(node.key, q, l)))
    }
}

/// The cell that a point of a node is in.
pub fn cell(key: VoxelKey, q: [u32; 3], level: i32) -> VoxelKey {
    let down = level - key.level;
    if down <= 0 {
        return key.above(level);
    }
    let part = |k: i32, q: u32| k << down | (q >> (QUANT_BITS - down as u32)) as i32;
    VoxelKey { level, x: part(key.x, q[0]), y: part(key.y, q[1]), z: part(key.z, q[2]) }
}

/// The 26 cells that touch a cell.
pub fn around(k: VoxelKey) -> impl Iterator<Item = VoxelKey> {
    (0..27).filter(|i| *i != 13).map(move |i| VoxelKey { x: k.x + i % 3 - 1, y: k.y + i / 3 % 3 - 1, z: k.z + i / 9 - 1, ..k })
}

/// Cells of one size, with their points.
struct Grid {
    level: i32,
    /// The points of nodes down to this level are used: on a surface, they are not farther apart than a quarter of a cell.
    depth: i32,
    cells: NodeMap<u32>,
}

impl Grid {
    fn add(&mut self, n: &DecodedNode) {
        for p in &n.points {
            *self.cells.entry(cell(n.key, p.q(), self.level)).or_default() += 1;
        }
    }
}

/// Edge length of the smallest cells in the units of a cloud. A scan of a small thing has smaller ones.
pub fn cell_size(info: &CloudInfo, metre: f64) -> f64 {
    (CELL * metre).min(info.bounds.max_extent() / 100.0)
}

/// The cells for a cloud, from the smallest to the largest. `metre` is the length of a metre in its units.
fn grids(source: &dyn PointSource, metre: f64) -> Vec<Grid> {
    let info = source.info();
    let root = info.root.max_extent();
    let smallest = (root / cell_size(info, metre)).log2().floor().clamp(1.0, 18.0) as i32;
    let depth = |level: i32| (info.root_spacing * 4.0 / (root / (1u32 << level) as f64)).log2().ceil().max(0.0) as i32;
    (0..SIZES).map(|i| smallest - i).filter(|l| *l > 0).map(|level| Grid { level, depth: depth(level), cells: NodeMap::default() }).collect()
}

/// Looks for them in the background, again and again while more of the cloud is read.
#[derive(Default)]
pub struct Search {
    pub found: Arc<Air>,
    grids: Vec<Grid>,
    /// Nodes whose points are in the grids.
    done: NodeSet,
    running: Option<Receiver<(Vec<Grid>, Air)>>,
    since: Option<Instant>,
    took: Duration,
}

impl Search {
    /// `nodes` are those of the picture. To be called for every picture. Tells after what time it wants to be called again.
    pub fn step(&mut self, source: &Arc<dyn PointSource>, metre: f64, nodes: &[Arc<DecodedNode>], wake: impl FnOnce() + Send + 'static) -> Option<Duration> {
        match self.running.as_ref().map(Receiver::try_recv) {
            Some(Err(TryRecvError::Empty)) => return None,
            Some(Ok((grids, air))) => (self.grids, self.found) = (grids, Arc::new(air)),
            // it has ended badly, and the next one starts from the beginning
            Some(Err(TryRecvError::Disconnected)) => self.done.clear(),
            None => {}
        }
        if self.running.take().is_some() {
            self.took = self.since.map_or(Duration::ZERO, |t| t.elapsed());
            self.since = Some(Instant::now());
        }
        if self.grids.is_empty() {
            self.grids = grids(&**source, metre);
            self.done.clear();
        }
        let deepest = self.grids.iter().map(|g| g.depth).max()?;
        let new = |n: &&Arc<DecodedNode>| n.key.level <= deepest && n.aligned && !self.done.contains(&n.key);
        let new: Vec<Arc<DecodedNode>> = nodes.iter().filter(new).cloned().collect();
        if new.is_empty() {
            return None;
        }
        // while a cloud is coming in, there is something new all the time
        let pause = (self.took * 4).max(Duration::from_millis(200));
        if let Some(left) = self.since.and_then(|t| pause.checked_sub(t.elapsed())).filter(|d| !d.is_zero()) {
            return Some(left);
        }
        self.done.extend(new.iter().map(|n| n.key));
        self.since = Some(Instant::now());
        let (send, receive) = channel();
        let (source, mut grids, done) = (source.clone(), std::mem::take(&mut self.grids), self.done.clone());
        let work = move || {
            system::give_way();
            let air = find(&*source, &mut grids, &new, &done);
            let _ = send.send((grids, air));
            wake();
        };
        // without a thread the clumps stay
        if std::thread::Builder::new().name(stream::THREAD_NAME.into()).spawn(work).is_ok() {
            self.running = Some(receive);
        }
        None
    }
}

fn find(source: &dyn PointSource, grids: &mut [Grid], new: &[Arc<DecodedNode>], done: &NodeSet) -> Air {
    let mut air = Air { level: grids[0].level, cells: NodeSet::default() };
    let deepest = grids.iter().map(|g| g.depth).max().unwrap_or(0);
    // parts of the tree with points that have not been read
    let missing: Vec<VoxelKey> = {
        let tree = source.tree();
        tree.iter().filter(|(k, e)| k.level <= deepest && e.point_count != 0 && !done.contains(k)).map(|(k, _)| *k).collect()
    };
    for g in grids {
        for n in new {
            if n.key.level <= g.depth {
                g.add(n);
            }
        }
        let unread: NodeSet = missing.iter().filter(|k| k.level <= g.depth).copied().collect();
        air.cells.extend(hanging(&g.cells, &unread));
    }
    air
}

/// The small groups of cells that touch nothing and hang above or below one of the large groups, with the empty cells around
/// them: more points of the same clump can be there. `unread` are parts of the tree that nothing is known about yet.
fn hanging(cells: &NodeMap<u32>, unread: &NodeSet) -> NodeSet {
    let levels: HashSet<i32> = unread.iter().map(|k| k.level).collect();
    let is_unread = |k: &VoxelKey| levels.iter().any(|l| unread.contains(&k.above(*l)));
    let mut seen = NodeSet::default();
    let mut groups: Vec<(u64, Vec<VoxelKey>)> = Vec::new();
    for first in cells.keys() {
        if !seen.insert(*first) {
            continue;
        }
        let (mut points, mut group, mut at) = (0, vec![*first], 0);
        while let Some(k) = group.get(at).copied() {
            at += 1;
            points += cells[&k] as u64;
            group.extend(around(k).filter(|n| cells.contains_key(n) && seen.insert(*n)));
        }
        groups.push((points, group));
    }
    let most = groups.iter().map(|g| g.0).max().unwrap_or(0);
    let (large, small): (Vec<_>, Vec<_>) = groups.into_iter().partition(|g| g.0 * SMALL >= most);
    let ground: HashSet<(i32, i32)> = large.iter().flat_map(|g| &g.1).map(|k| (k.x, k.y)).collect();
    let over_ground = |k: &VoxelKey| (0..9).any(|i| ground.contains(&(k.x + i % 3 - 1, k.y + i / 3 - 1)));
    let mut out = NodeSet::default();
    for (_, group) in small {
        let hangs = group.iter().filter(|k| over_ground(k)).count() * 2 >= group.len();
        if hangs && !group.iter().any(|k| is_unread(k) || around(*k).any(|n| is_unread(&n))) {
            out.extend(group.iter().flat_map(|k| around(*k)).filter(|n| !cells.contains_key(n)));
            out.extend(group);
        }
    }
    out
}

/// Two numbers for a cell of a cloud: where to look for it in the table, and what to find there. The shader does the same.
fn code(cloud: u32, k: &VoxelKey) -> (u32, u32) {
    let v = [k.x as u32, k.y as u32, k.z as u32, cloud | (k.level as u32) << 16];
    let mix = |m: [u32; 4]| v.iter().zip(m).fold(0, |h, (v, m)| h ^ v.wrapping_mul(m));
    let mut at = mix([0x8DA6_B343, 0xD816_3841, 0xCB1A_B31F, 0x9E37_79B9]);
    at = (at ^ at >> 15).wrapping_mul(0x85EB_CA6B);
    let mut what = mix([0x27D4_EB2F, 0x1656_67B1, 0x9E37_79B1, 0x85EB_CA77]);
    what = (what ^ what >> 13).wrapping_mul(0xC2B2_AE35);
    (at ^ at >> 13, (what ^ what >> 16) | 1)
}

/// All cells of all clouds as a hash table for the graphics card. The first number is its size less one, or 0 without cells.
pub fn table(all: &[(u32, Arc<Air>)]) -> Vec<u32> {
    let count: usize = all.iter().map(|a| a.1.cells.len()).sum();
    if count == 0 {
        return vec![0; 4];
    }
    let size = (count * 2).next_power_of_two().max(4);
    let mut out = vec![0; size + 1];
    out[0] = size as u32 - 1;
    for (cloud, air) in all {
        for k in &air.cells {
            let (mut at, what) = code(*cloud, k);
            while out[1 + (at as usize & (size - 1))] != 0 {
                at = at.wrapping_add(1);
            }
            out[1 + (at as usize & (size - 1))] = what;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(x: i32, y: i32, z: i32) -> VoxelKey {
        VoxelKey { level: 6, x, y, z }
    }

    /// Ground of 40 x 40 cells with a pylon on it.
    fn ground() -> NodeMap<u32> {
        let mut c: NodeMap<u32> = (0..1600).map(|i| (key(i % 40, i / 40, 5), 20_000)).collect();
        c.extend((6..12).map(|z| (key(10, 10, z), 300)));
        c
    }

    #[test]
    fn only_clumps_that_touch_nothing_hang_in_the_air() {
        let mut c = ground();
        // a wire from the pylon, two clumps in the air, an echo from below, and a rock beside the ground
        c.extend((11..30).map(|x| (key(x, 10, 11), 40)));
        let clumps = [key(20, 20, 12), key(21, 20, 13), key(5, 30, 9), key(30, 30, 1)];
        c.extend(clumps.map(|k| (k, 900)));
        c.insert(key(45, 5, 5), 900);
        let found = hanging(&c, &NodeSet::default());
        let of = |found: &NodeSet| c.keys().filter(|k| found.contains(k)).count();
        assert!(clumps.iter().all(|k| found.contains(k)) && of(&found) == 4);
        // what is close to them belongs to them, but not what is on the ground
        assert!(found.contains(&key(5, 31, 10)) && !found.contains(&key(5, 30, 6)) && !found.contains(&key(30, 30, 5)));
        // as long as it is not known what is next to it, a clump stays
        let unread: NodeSet = [key(20, 20, 14).above(5)].into_iter().collect();
        assert_eq!(of(&hanging(&c, &unread)), 2);
        // a deck without visible legs has far more points than any noise
        let mut c = c.clone();
        c.extend((0..100).map(|i| (key(25 + i % 10, 2 + i / 10, 9), 20_000)));
        assert!(!hanging(&c, &NodeSet::default()).contains(&key(28, 5, 9)));
    }

    #[test]
    fn a_point_finds_its_cell_from_every_level() {
        let deep = VoxelKey { level: 8, x: 83, y: 5, z: 40 };
        assert_eq!(cell(deep, [0; 3], 6), key(20, 1, 10));
        // the same place seen from two levels above: a quarter into the node, then half of that
        let q = |v: f64| (v * (1u32 << QUANT_BITS) as f64) as u32;
        assert_eq!(cell(VoxelKey { level: 4, x: 5, y: 0, z: 2 }, [q(0.01), q(0.3), q(0.6)], 6), key(20, 1, 10));
    }

    #[test]
    fn the_table_holds_every_cell_and_nothing_else() {
        let air = |n: i32| Arc::new(Air { level: 6, cells: (0..n).map(|i| key(i % 17, i / 17 % 13, i / 221)).collect() });
        let t = table(&[(1, air(3000)), (7, air(10))]);
        let find = |cloud: u32, k: VoxelKey| {
            let (mut at, what) = code(cloud, &k);
            loop {
                match t[1 + (at & t[0]) as usize] {
                    0 => return false,
                    v if v == what => return true,
                    _ => at = at.wrapping_add(1),
                }
            }
        };
        assert!((0..3000).all(|i| find(1, key(i % 17, i / 17 % 13, i / 221))));
        assert!(find(7, key(3, 0, 0)) && !find(7, key(11, 0, 0)));
        assert!((0..5000).filter(|i| find(1, key(30 + i, 2, 3))).count() < 2);
        assert_eq!(table(&[])[0], 0);
    }
}
