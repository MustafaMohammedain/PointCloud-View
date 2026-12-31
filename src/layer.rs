//! One open cloud: where its points come from, what is loaded of it, and what belongs to it alone.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui;
use glam::DVec3;

use crate::air::{self, Air, Search};
use crate::lod::{self, Drawn, Selection};
use crate::notes::Notes;
use crate::octree::{Aabb, DecodedNode, HierarchyEntry, NodeMap, VoxelKey};
use crate::packed::{gap_code, PackedPoint, QUANT_BITS};
use crate::renderer::{GpuNode, Uploader};
use crate::source::las::angle_of;
use crate::source::location::Location;
use crate::source::{PointSource, Tree};
use crate::stream::{CardFull, Stream};
use crate::system;
use crate::tools::Filter;

/// Steps in which heights are counted.
const STEPS: usize = 2048;
/// Nodes that say enough about how the points of a cloud are spread.
const ENOUGH: usize = 12;

pub struct Layer {
    /// Never used again, also when the cloud is closed.
    pub id: u32,
    /// Number of its colour.
    pub slot: u32,
    pub source: Arc<dyn PointSource>,
    /// The folder or the list of tiles that it was opened with.
    pub group: Option<Location>,
    pub stream: Stream<Option<Arc<GpuNode>>>,
    pub notes: Notes,
    pub opened_in: Duration,
    pub visible: bool,
    /// The facts about it are unfolded in the list.
    pub unfolded: bool,
    pub sample: Option<Sample>,
    pub selection: Selection,
    /// Loaded nodes of the current picture.
    pub drawn: Vec<Arc<DecodedNode>>,
    pub drawn_points: usize,
    /// Nodes that are read for a pick at full density.
    pub focus: Vec<VoxelKey>,
    /// Typical distance between its points, and the size of the tree that says so.
    typical: f64,
    /// Points that are closer than this to a surface don't stand alone.
    close: f64,
    typical_of: usize,
    /// On a server or a network drive.
    pub is_far: bool,
    /// See `lod::Part`, and from how many nodes it comes.
    dense: f64,
    dense_of: usize,
    /// Octants with nothing but lonely points, per node. Looked up again when more of the tree is known.
    lonely: NodeMap<u8>,
    lonely_of: usize,
    lonely_since: Instant,
    /// Which points of the drawn nodes stand alone. Only kept while they are hidden.
    alone: NodeMap<(u8, u32)>,
    /// Clumps of points that touch nothing. Only looked for while they are hidden.
    air: Search,
}

/// How the points are spread over heights, intensities and scan angles, from the coarse nodes. These cover the whole cloud.
///
/// Only values that occur are kept, with their share of the points: there can be thousands of tiles.
pub struct Sample {
    nodes: usize,
    /// By step between the lowest and the highest one.
    heights: Vec<(u16, f32)>,
    intensities: Vec<(u16, f32)>,
    angles: Vec<(u16, f32)>,
    /// Flight lines that were seen, up to two.
    pub lines: usize,
}

impl Sample {
    /// `total` is the number of points in the cloud.
    fn of(nodes: &[Arc<DecodedNode>], tree: &Tree, total: u64, (low, high): (f64, f64)) -> Self {
        let stands_for = Weights::new(nodes, tree, total);
        let span = (high - low).max(1e-9);
        let mut heights = vec![0.0; STEPS];
        let mut intensities = vec![0.0; 65_536];
        let mut angles = vec![0.0; 256];
        let mut lines = [false; 256];
        let mut all = 0.0;
        for n in nodes {
            for p in some_of(n) {
                let weight = stands_for.points(tree, n, p.q());
                let at = (n.origin.z + p.q()[2] as f64 * n.step() - low) / span * STEPS as f64;
                heights[(at.max(0.0) as usize).min(STEPS - 1)] += weight;
                intensities[p.intensity() as usize] += weight;
                let [line, angle, _] = p.rgb();
                angles[angle as usize] += weight;
                lines[line as usize] = true;
                all += weight;
            }
        }
        // a few thousand values are enough
        let fine = if intensities[8192..].iter().any(|v| *v > 0.0) { 16 } else { 1 };
        let kept = |counts: &[f64], step: usize| -> Vec<(u16, f32)> {
            let sums = counts.chunks(step).enumerate().map(|(i, c)| ((i * step) as u16, c.iter().sum::<f64>()));
            sums.filter(|(_, v)| *v > 0.0).map(|(i, v)| (i, (v / f64::max(all, 1.0)) as f32)).collect()
        };
        Self {
            nodes: nodes.len(),
            heights: kept(&heights, 1),
            intensities: kept(&intensities, fine),
            angles: kept(&angles, 1),
            lines: lines.iter().filter(|l| **l).count(),
        }
    }
}

/// More points of a node would say the same and only take longer.
fn some_of(n: &DecodedNode) -> std::iter::StepBy<std::slice::Iter<'_, PackedPoint>> {
    n.points.iter().step_by(n.points.len() / 8000 + 1)
}

/// The deepest node of the tree at the place of a point, down to a level.
fn deepest(tree: &Tree, node: &DecodedNode, q: [u32; 3], level: i32) -> VoxelKey {
    let mut key = node.key;
    for bit in (0..QUANT_BITS).rev() {
        if key.level >= level || !node.aligned {
            break;
        }
        let child = key.child((0..3).fold(0, |o, a| o | ((q[a] >> bit & 1) as usize) << a));
        if !tree.contains_key(&child) {
            break;
        }
        key = child;
    }
    key
}

/// How many points of the whole cloud a point of the coarse nodes stands for.
///
/// These nodes are thinned to an even distance. The few points along the path of a scanner in the air are as many there as
/// the thousands of times more on the ground below, and would stretch every scale. The tree knows how many there really are.
struct Weights {
    /// Points of the cloud and points of the sample, by the node of this level that they are in.
    places: NodeMap<(f64, f64)>,
}

impl Weights {
    const LEVEL: i32 = 5;

    fn new(nodes: &[Arc<DecodedNode>], tree: &Tree, total: u64) -> Self {
        let count = |e: &HierarchyEntry| e.point_count.max(0) as f64;
        let known: f64 = tree.values().map(count).sum();
        let unread = tree.values().filter(|e| e.is_page()).count();
        // what is below a part of the tree that was not read yet
        let page = (total as f64 - known).max(0.0) / unread.max(1) as f64;
        let mut places: NodeMap<(f64, f64)> = NodeMap::default();
        for (key, e) in tree.iter() {
            places.entry(key.above(Self::LEVEL)).or_default().0 += if e.is_page() { page } else { count(e) };
        }
        for n in nodes {
            for p in some_of(n) {
                places.entry(deepest(tree, n, p.q(), Self::LEVEL)).or_default().1 += 1.0;
            }
        }
        Self { places }
    }

    fn points(&self, tree: &Tree, node: &DecodedNode, q: [u32; 3]) -> f64 {
        let place = deepest(tree, node, q, Self::LEVEL);
        let (all, seen) = self.places.get(&place).copied().unwrap_or((1.0, 1.0));
        let share = all / seen.max(1.0);
        // where the tree only goes on beside the point, most points of its node are not here either
        if place.level < Self::LEVEL && (0..8).any(|i| tree.contains_key(&place.child(i))) {
            let most = 4f64.powi(place.level - node.key.level) * (node.points.len() / 8000 + 1) as f64;
            return share.min(most);
        }
        share
    }
}

/// First and last step after leaving out a share of the counts at both ends: the odd point far above or below.
fn between(counts: &[f64], share: f64) -> (usize, usize) {
    let edge = counts.iter().sum::<f64>() * share;
    let mut sum = 0.0;
    let low = counts.iter().position(|c| (sum += c, sum > edge).1).unwrap_or(0);
    sum = 0.0;
    let high = counts.iter().rposition(|c| (sum += c, sum > edge).1).unwrap_or(counts.len() - 1);
    (low, high.max(low))
}

/// What the colours and sliders need to know about all visible clouds together.
pub struct Spread {
    /// Elevations worth a place on a slider: without the odd point far away, with some room.
    pub shown: (f64, f64),
    /// Points per height step in that range, the fullest one is 1.
    pub heights: Vec<f32>,
    pub elevation: (f64, f64),
    pub intensity: (f64, f64),
    /// In degrees.
    pub angle: (f64, f64),
}

const HEIGHT_STEPS: usize = 72;

impl Spread {
    pub fn of<'a>(layers: impl Iterator<Item = &'a Layer> + Clone) -> Option<Self> {
        let known = layers.filter_map(|l| Some((l.source.info(), l.sample.as_ref()?)));
        let limits = known.clone().fold(None, |all: Option<(f64, f64)>, (i, _)| {
            let (a, b) = (i.bounds.min.z, i.bounds.max.z);
            Some(all.map_or((a, b), |(lo, hi)| (lo.min(a), hi.max(b))))
        })?;
        let span = (limits.1 - limits.0).max(1e-9);
        let mut z = vec![0.0; STEPS];
        let mut intensity = vec![0.0; 65_536];
        let mut angle = vec![0.0; 256];
        for (info, s) in known {
            // a cloud of many points counts more, but a small one is not lost beside a very large one
            let weight = (info.point_count.max(1) as f64).sqrt();
            let own = info.bounds.max.z - info.bounds.min.z;
            for &(i, v) in &s.heights {
                // a step of this cloud can cover several of the common ones and the other way round
                let at = |i: f64| (info.bounds.min.z + own * i / STEPS as f64 - limits.0) / span * STEPS as f64;
                let (a, b) = (at(i as f64), at(i as f64 + 1.0));
                let (first, last) = ((a.max(0.0) as usize).min(STEPS - 1), (b.max(0.0) as usize).min(STEPS - 1));
                let part = v as f64 * weight / (last - first + 1) as f64;
                z[first..=last].iter_mut().for_each(|c| *c += part);
            }
            s.intensities.iter().for_each(|&(i, v)| intensity[i as usize] += v as f64 * weight);
            if info.has_lines {
                s.angles.iter().for_each(|&(i, v)| angle[i as usize] += v as f64 * weight);
            }
        }
        let (lo, hi) = between(&z, 0.004);
        let (i_lo, i_hi) = between(&intensity, 0.01);
        let (a_lo, a_hi) = between(&angle, 0.01);
        let at = |i: usize| limits.0 + i as f64 / STEPS as f64 * span;
        let room = ((hi - lo) / 3).max(4);
        let (from, to) = (lo.saturating_sub(room), (hi + 1 + room).min(STEPS));
        let step = |i: usize| from + (to - from) * i / HEIGHT_STEPS;
        let steps: Vec<f64> = (0..HEIGHT_STEPS).map(|i| z[step(i)..step(i + 1).max(step(i) + 1).min(STEPS)].iter().sum()).collect();
        let most = steps.iter().copied().fold(1e-300, f64::max);
        Some(Self {
            shown: (at(from), at(to)),
            // the root makes small numbers visible
            heights: steps.iter().map(|&c| (c / most).sqrt() as f32).collect(),
            elevation: (at(lo), at(hi + 1)),
            intensity: (i_lo as f64, (i_hi as f64).max(i_lo as f64 + 1.0)),
            angle: (angle_of(a_lo as f64), angle_of((a_hi as f64).max(a_lo as f64 + 1.0))),
        })
    }
}

/// The loaded nodes of a picture.
#[derive(Default)]
pub struct Part {
    pub nodes: NodeMap<Drawn>,
    pub gpu: NodeMap<Arc<GpuNode>>,
}

/// Points of a node whose class is shown.
fn seen(n: &DecodedNode, filter: &Filter) -> u32 {
    if n.classes.iter().all(|(c, _)| filter.class(*c)) {
        return n.points.len() as u32;
    }
    n.classes.iter().filter(|(c, _)| filter.class(*c)).map(|(_, n)| n).sum()
}

impl Layer {
    /// While the tree of a cloud grows, lonely points are looked up again after this time.
    const LOOK_AGAIN: Duration = Duration::from_secs(1);

    pub fn new(ctx: &egui::Context, id: u32, slot: u32, source: Arc<dyn PointSource>, notes: Notes, uploader: Option<Uploader>, opened_in: Duration) -> Self {
        let repaint = ctx.clone();
        let stream = Stream::new(
            source.clone(),
            Box::new(move |n| match &uploader {
                // the library panics when there is no room
                Some(u) if !n.points.is_empty() => match catch_unwind(AssertUnwindSafe(|| u.upload(&n.points))) {
                    Ok(g) => Ok(Some(Arc::new(g))),
                    Err(_) => Err(CardFull.into()),
                },
                _ => Ok(None),
            }),
            Box::new(move || repaint.request_repaint()),
        );
        let is_far = source.info().location.path().is_none_or(system::is_on_network);
        let close = air::cell_size(source.info(), source.info().crs.unit.per_metre());
        Self {
            id,
            slot,
            source,
            group: None,
            stream,
            notes,
            opened_in,
            visible: true,
            unfolded: false,
            sample: None,
            selection: Selection::default(),
            drawn: Vec::new(),
            drawn_points: 0,
            focus: Vec::new(),
            typical: f64::INFINITY,
            typical_of: 0,
            is_far,
            dense: 1.0,
            dense_of: 0,
            lonely: NodeMap::default(),
            lonely_of: 0,
            lonely_since: Instant::now(),
            close,
            alone: NodeMap::default(),
            air: Search::default(),
        }
    }

    /// The clumps in the air that are known by now. Looks for more of them in the background.
    pub fn in_air(&mut self, ctx: &egui::Context) -> Arc<Air> {
        let repaint = ctx.clone();
        if let Some(later) = self.air.step(&self.source, self.source.info().crs.unit.per_metre(), &self.drawn, move || repaint.request_repaint()) {
            ctx.request_repaint_after(later);
        }
        if self.source.tree().len() != self.lonely_of {
            ctx.request_repaint_after(Self::LOOK_AGAIN);
        }
        self.air.found.clone()
    }

    pub fn name(&self) -> &str {
        &self.source.info().display_name
    }

    pub fn bounds(&self) -> Aabb {
        self.source.info().bounds
    }

    /// Distance between the points of a level that the format promises.
    fn spacing(&self, key: &VoxelKey) -> f64 {
        self.source.info().root_spacing / (1u64 << key.level.clamp(0, 62)) as f64
    }

    /// See `lod::Part`.
    pub fn dense(&self) -> f64 {
        self.dense
    }

    /// Typical distance between neighbouring points in this cloud.
    pub fn typical(&self) -> f64 {
        self.typical
    }

    /// Looks up what has changed since the last picture. True if there are new nodes.
    pub fn begin(&mut self) -> bool {
        let new = self.stream.collect();
        self.stream.next_frame();
        // not with every node, or the choice of nodes would never come to rest
        if self.stream.gaps.len() >= (self.dense_of * 2).max(4) {
            let mut all = self.stream.gaps.clone();
            all.sort_unstable_by(f32::total_cmp);
            self.dense = (all[all.len() / 2] as f64).clamp(0.05, 1.0);
            self.dense_of = all.len();
        }
        let known = self.source.tree().len();
        // the tree of a COPC file is read bit by bit
        if known > self.typical_of + self.typical_of / 2 {
            self.typical = lod::typical(&self.source.tree(), self.source.info());
            self.typical_of = known;
            self.lonely.clear();
        }
        if known != self.lonely_of && self.lonely_since.elapsed() >= Self::LOOK_AGAIN {
            self.lonely.clear();
            (self.lonely_of, self.lonely_since) = (known, Instant::now());
        }
        new
    }

    /// Takes the coarse nodes as a sample of the cloud. True if there is a better one than before.
    pub fn take_sample(&mut self) -> bool {
        let before = self.sample.as_ref().map_or(0, |s| s.nodes);
        if before >= ENOUGH {
            return false;
        }
        let mut nodes: Vec<Arc<DecodedNode>> = Vec::new();
        let mut level = vec![VoxelKey::ROOT];
        let tree = self.source.tree();
        for _ in 0..4 {
            nodes.extend(level.iter().filter_map(|k| self.stream.peek(k)).filter(|l| !l.node.points.is_empty()).map(|l| l.node.clone()));
            if nodes.len() >= ENOUGH || nodes.iter().map(|n| n.points.len()).sum::<usize>() > 100_000 {
                break;
            }
            level = level.iter().flat_map(|k| (0..8).map(|i| k.child(i))).filter(|k| tree.contains_key(k)).collect();
        }
        if nodes.len() <= before {
            return false;
        }
        let b = self.source.info().bounds;
        let sample = Sample::of(&nodes, &tree, self.source.info().point_count, (b.min.z, b.max.z));
        drop(tree);
        self.sample = Some(sample);
        true
    }

    fn lonely(&mut self, n: &DecodedNode) -> u8 {
        if n.few.is_empty() {
            return 0;
        }
        if let Some(known) = self.lonely.get(&n.key) {
            return *known;
        }
        let found = lod::alone(&self.source.tree(), n, self.spacing(&n.key), self.typical, self.close);
        self.lonely.insert(n.key, found);
        found
    }

    /// `seen` are its points that the classes shown leave over, and `step` tells how many of them are drawn.
    fn describe(&self, n: &DecodedNode, seen: u32, step: u32) -> Drawn {
        let spacing = self.spacing(&n.key);
        let alone = self.lonely.get(&n.key).copied().unwrap_or(0);
        let tree = self.source.tree();
        let last = (0..8).filter(|&i| n.aligned && !tree.contains_key(&n.key.child(i))).fold(0, |m, i| m | 1 << i);
        drop(tree);
        Drawn {
            origin: n.origin,
            size: n.size,
            gap: n.gap,
            gaps: n.gaps,
            wide: n.wide,
            fine_gap: n.fine_gap,
            thinner: Drawn::thinner(seen, n.points.len() as u32),
            step,
            has_rgb: n.has_rgb,
            aligned: n.aligned,
            empty: seen == 0,
            filled: (0..8).filter(|&i| n.octants[i] > 0).fold(0, |m, i| m | 1 << i),
            alone,
            // points that stand alone are farther apart than half of what is usual on their level
            alone_code: if alone == 0 { 0 } else { gap_code((spacing * 0.5 / n.size) as f32) },
            usual: gap_code(n.gap / n.size as f32),
            last,
            widest: (self.typical * lod::WIDEST).min(n.size) as f32,
        }
    }

    /// Collects the chosen nodes that are there, and asks for the others.
    pub fn gather(&mut self, keep_alone: bool, filter: &Filter) -> Part {
        let mut part = Part::default();
        let root = self.source.info().root;
        self.drawn.clear();
        self.drawn_points = 0;
        self.alone.clear();
        let (chosen, steps) = (std::mem::take(&mut self.selection.nodes), std::mem::take(&mut self.selection.steps));
        for (&key, &step) in chosen.iter().zip(&steps) {
            if self.source.tree().get(&key).is_none_or(|e| e.point_count == 0) {
                let cube = key.cube(&root);
                part.nodes.insert(key, Drawn { origin: cube.min, size: cube.max_extent(), aligned: true, empty: true, ..Default::default() });
                continue;
            }
            let Some(l) = self.stream.get(&key) else { continue };
            let (node, gpu) = (l.node.clone(), l.gpu.clone());
            let seen = seen(&node, filter);
            self.lonely(&node);
            let d = self.describe(&node, seen, step as u32);
            if keep_alone {
                self.alone.insert(key, (d.alone, d.alone_code));
            }
            part.nodes.insert(key, d);
            self.drawn_points += lod::part_of(seen as usize, step as u32);
            self.drawn.push(node);
            if let Some(g) = gpu.filter(|_| seen > 0) {
                part.gpu.insert(key, g);
            }
        }
        (self.selection.nodes, self.selection.steps) = (chosen, steps);
        // nodes for a pick at full density come first, then the picture from coarse to fine
        for k in &self.focus {
            self.stream.get(k);
        }
        let wanted = self.focus.iter().chain(&self.selection.pages).chain(&self.selection.nodes).copied();
        let tree = self.source.tree();
        let wanted: Vec<VoxelKey> = wanted.filter(|k| tree.get(k).is_some_and(|e| e.point_count != 0)).collect();
        drop(tree);
        self.stream.want(wanted.into_iter());
        part
    }

    /// The nodes of the current picture once more, for a picture of another size.
    pub fn again(&self, filter: &Filter) -> Part {
        let mut part = Part::default();
        for n in &self.drawn {
            let seen = seen(n, filter);
            part.nodes.insert(n.key, self.describe(n, seen, 0));
            if let Some(g) = self.stream.peek(&n.key).and_then(|l| l.gpu.clone()).filter(|_| seen > 0) {
                part.gpu.insert(n.key, g);
            }
        }
        part
    }

    /// Nothing of it is shown.
    pub fn rest(&mut self) {
        self.selection = Selection::default();
        self.drawn.clear();
        self.drawn_points = 0;
        self.focus.clear();
        self.stream.want(std::iter::empty());
    }

    /// Nodes in which a point is looked for: those of the picture and the ones read for this.
    pub fn pick_nodes(&self) -> impl Iterator<Item = Arc<DecodedNode>> + '_ {
        let extra = self.focus.iter().filter(|k| !self.drawn.iter().any(|n| n.key == **k));
        self.drawn.iter().cloned().chain(extra.filter_map(|k| self.stream.peek(k)).map(|l| l.node.clone()))
    }

    /// True for a point far away from any surface, as the shader decides it.
    pub fn is_alone(&self, node: &DecodedNode, p: PackedPoint) -> bool {
        if matches!(p.class(), 7 | 18) || self.air.found.holds(node, p.q()) {
            return true;
        }
        let Some(own) = self.alone.get(&node.key) else { return false };
        let q = p.q();
        let (mut key, mut at) = (node.key, *own);
        for bit in (0..QUANT_BITS).rev() {
            let octant = (0..3).fold(0, |o, a| o | ((q[a] >> bit & 1) as usize) << a);
            let child = key.child(octant);
            match self.alone.get(&child).filter(|_| node.aligned) {
                Some(c) => (key, at) = (child, *c),
                None => return at.0 >> octant & 1 == 1 && (key != node.key || p.gap_code() <= at.1),
            }
        }
        false
    }

    /// True if nodes of the picture are still missing.
    pub fn is_loading(&self) -> bool {
        let (waiting, busy) = self.stream.pending();
        waiting + busy > 0
    }

    /// Points around a place, at full density.
    pub fn around(&self, place: DVec3, radius: f64, most: usize) -> Vec<VoxelKey> {
        lod::around(&self.source.tree(), &self.source.info().root, place, radius, most)
    }

    pub fn has_points(&self, key: &VoxelKey) -> bool {
        self.source.tree().get(key).is_some_and(|e| e.point_count != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_odd_point_far_away_does_not_count() {
        let mut counts = vec![0.0; 100];
        counts[2] = 1.0;
        counts[40..60].iter_mut().for_each(|c| *c = 100.0);
        counts[97] = 3.0;
        assert_eq!(between(&counts, 0.004), (40, 59));
        assert_eq!(between(&counts, 0.0), (2, 97));
        assert_eq!(between(&[0.0; 8], 0.01), (0, 7));
    }

    #[test]
    fn points_in_the_air_do_not_stretch_the_scale() {
        let entry = |point_count| HierarchyEntry { offset: 0, byte_size: 1, point_count };
        // ground in the lower half of the cube with millions of points, and in the upper half a string that ends early
        let mut tree = Tree::default();
        tree.insert(VoxelKey::ROOT, entry(20_000));
        for i in 0..4 {
            tree.insert(VoxelKey::ROOT.child(i), entry(50_000));
            tree.insert(VoxelKey::ROOT.child(i).child(0), entry(900_000));
            tree.insert(VoxelKey::ROOT.child(i).child(1), entry(HierarchyEntry::PAGE));
        }
        tree.insert(VoxelKey::ROOT.child(4), entry(300));
        let cube = Aabb::cube(DVec3::ZERO, 100.0);
        let mut node = DecodedNode::empty(VoxelKey::ROOT, &cube);
        let top = 1u32 << QUANT_BITS;
        for i in 0..20_000u32 {
            let [x, y] = [i % 141, i / 141].map(|v| v * (top / 142));
            let z = if i % 5 == 0 { top / 10 * 9 } else { top / 10 };
            node.points.push(PackedPoint::new([x, y, z], Default::default()));
        }
        // a fifth of the coarse points is in the air, but only one of thousands of all points
        let s = Sample::of(&[Arc::new(node)], &tree, 10_000_000, (0.0, 100.0));
        let air: f32 = s.heights.iter().filter(|(i, _)| *i as usize > STEPS / 2).map(|(_, v)| v).sum();
        let all: f32 = s.heights.iter().map(|(_, v)| v).sum();
        assert!((all - 1.0).abs() < 1e-3 && air < 0.004, "{air} of {all}");
    }
}
