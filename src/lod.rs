//! Chooses the octree nodes of a picture: enough points for every pixel, and not more than the budget allows.

use std::cmp::Ordering;
use std::collections::{BinaryHeap, VecDeque};

use glam::DVec3;

use crate::air;
use crate::camera::{box_in_planes, View};
use crate::octree::{octant, Aabb, DecodedNode, NodeMap, VoxelKey, FEW};
use crate::packed::{gap_code, FrameNode};
use crate::source::{CloudInfo, Tree};
use crate::tools::Filter;

pub struct Limits {
    /// Most points in one picture.
    pub points: usize,
    /// Most points of its nodes. They have to be in memory, also where only some of them are drawn.
    pub held: usize,
    /// Finer nodes are added until the points are this close, in pixels.
    pub spacing: f64,
    /// Points that are closer together are left out, even if there is time for them.
    pub thin: bool,
}

/// Largest step, see `Selection::steps`.
const MOST_STEP: u32 = 12;

#[derive(Default)]
pub struct Selection {
    /// Nodes to draw, most important first. Nodes without points are included, as they lead to others.
    pub nodes: Vec<VoxelKey>,
    /// One for each of the nodes: only every 2^step-th of its points is drawn. They follow a curve through space, so
    /// these are spread evenly.
    pub steps: Vec<u8>,
    /// Parts of the tree that have to be read before it can be refined there.
    pub pages: Vec<VoxelKey>,
    /// Points in `nodes`, drawn or not.
    pub points: usize,
    /// The budget ended the refinement.
    pub cut: bool,
}

/// What is known about a node's points once it has been read.
#[derive(Copy, Clone)]
pub struct Read {
    pub bounds: Aabb,
    /// See `DecodedNode::gaps` and `DecodedNode::parts`.
    pub gaps: [f32; 8],
    pub parts: [u8; 8],
}

impl Read {
    pub fn new(n: &DecodedNode) -> Self {
        Self { bounds: n.bounds, gaps: n.gaps, parts: n.parts }
    }
}

type Known<'a> = Box<dyn Fn(&VoxelKey) -> Option<Read> + 'a>;

/// One dataset of the scene.
pub struct Part<'a> {
    pub tree: &'a Tree,
    pub info: &'a CloudInfo,
    pub known: Known<'a>,
    /// How far apart the points of a node are that has not been read yet, as a share of what the format promises. Most
    /// programs write nodes with several times as many points, and all of them would be read for nothing.
    pub dense: f64,
}

struct Candidate {
    priority: f64,
    part: usize,
    key: VoxelKey,
    /// The part of its cube that has points, and the pixels of a metre at its nearest place.
    cube: Aabb,
    scale: f64,
}

impl PartialEq for Candidate {
    fn eq(&self, o: &Self) -> bool {
        self.cmp(o) == Ordering::Equal
    }
}

impl Eq for Candidate {}

impl PartialOrd for Candidate {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

impl Ord for Candidate {
    fn cmp(&self, o: &Self) -> Ordering {
        // the rest makes the order the same in every frame
        self.priority.total_cmp(&o.priority).then_with(|| (o.part, o.key).cmp(&(self.part, self.key)))
    }
}

fn overlap(a: &Aabb, b: &Aabb) -> Aabb {
    Aabb::new(a.min.max(b.min), a.max.min(b.max))
}

/// Chooses nodes for all datasets together: what adds most to the picture comes first, wherever it is from.
///
/// If there are more points than may be drawn, some are left out where they are closer together than asked for. A
/// thousand tiles seen from far away are only a few pixels each, but the coarsest nodes have as many points as ever. If
/// that is not enough either, all datasets become coarser together, instead of some of them missing.
pub fn select(parts: &[Part], view: &View, limits: &Limits, filter: &Filter) -> Vec<Selection> {
    if !limits.thin {
        let all = choose(parts, view, limits, filter, false);
        if !all.iter().any(|s| s.cut) {
            return all;
        }
    }
    choose(parts, view, limits, filter, true)
}

/// Distance between the points of a node in pixels, if they were spread over the largest side of its box.
fn apart(points: usize, cube: &Aabb, scale: f64) -> f64 {
    let mut e = cube.size().max(DVec3::ZERO).to_array();
    e.sort_unstable_by(f64::total_cmp);
    (e[2] * e[1] / points.max(1) as f64).sqrt() * scale
}

/// The step at which points are still closer together than `spacing`. A pixel needs more than one of them on average,
/// because they lie at random.
fn spare(apart: f64, spacing: f64) -> u32 {
    if apart <= 0.0 {
        return 0;
    }
    ((0.7 * spacing / apart).log2() * 2.0).floor().clamp(0.0, MOST_STEP as f64) as u32
}

/// Points that are drawn of `n` with a step.
pub fn part_of(n: usize, step: u32) -> usize {
    n.div_ceil(1 << step)
}

fn choose(parts: &[Part], view: &View, limits: &Limits, filter: &Filter, thin: bool) -> Vec<Selection> {
    let planes = view.planes();
    let mut out: Vec<Selection> = parts.iter().map(|_| Selection::default()).collect();
    let mut heap = BinaryHeap::new();
    // the header's limits are sometimes a little too tight
    let clouds: Vec<Aabb> = parts
        .iter()
        .map(|p| {
            let slack = DVec3::splat(p.info.root.max_extent() * 1e-3);
            Aabb::new(p.info.bounds.min - slack, p.info.bounds.max + slack)
        })
        .collect();
    let scale = |cube: &Aabb| view.pixels_per_metre(view.nearest_depth(cube));
    let mut tops: Vec<(usize, f64)> = Vec::new();
    for (part, c) in clouds.iter().enumerate() {
        if box_in_planes(c, &planes) {
            let own = scale(c);
            // the large ones first, if there is not enough memory for all
            let priority = 1e12 + (c.radius() * own).min(1e12);
            heap.push(Candidate { priority, part, key: VoxelKey::ROOT, cube: *c, scale: own });
            let points = parts[part].tree.get(&VoxelKey::ROOT).map_or(0, |e| e.point_count.max(0) as usize);
            tops.push((points, apart(points, c, own)));
        }
    }
    // the closest distance with which all of them can be in the picture
    let mut coarse = limits.spacing;
    if thin {
        let all = |spacing: f64| tops.iter().map(|&(n, apart)| part_of(n, spare(apart, spacing))).sum::<usize>();
        while all(coarse) > limits.points && coarse < limits.spacing * 64.0 {
            coarse *= std::f64::consts::SQRT_2;
        }
        out.iter_mut().for_each(|s| s.cut = coarse > limits.spacing);
    }
    let (mut drawn, mut held) = (0, 0);
    while let Some(Candidate { key, part, cube, scale: own, .. }) = heap.pop() {
        let Part { tree, info, known, dense } = &parts[part];
        let Some(entry) = tree.get(&key) else { continue };
        if entry.is_page() {
            out[part].pages.push(key);
            continue;
        }
        let points = entry.point_count.max(0) as usize;
        let step = match (thin, key == VoxelKey::ROOT) {
            (false, _) => 0,
            (true, true) => spare(apart(points, &cube, own), coarse),
            (true, false) => spare(apart(points, &cube, own), limits.spacing),
        };
        if held > 0 && (drawn + part_of(points, step) > limits.points || held + points > limits.held) {
            out.iter_mut().for_each(|s| s.cut = true);
            break;
        }
        // where its own points are is known once it has been read
        let known = known(&key);
        let hidden = known.is_some_and(|Read { bounds: b, .. }| b.is_valid() && !(box_in_planes(&b, &planes) && filter.may_show(&b)));
        if !hidden || points == 0 {
            let s = &mut out[part];
            s.nodes.push(key);
            s.steps.push(step as u8);
            s.points += points;
            drawn += part_of(points, step);
            held += points;
        }
        let promised = info.root_spacing / (1u64 << key.level.clamp(0, 62)) as f64;
        let spacing = |octant: usize| match known {
            _ if points == 0 => promised,
            Some(n) => n.gaps[octant] as f64,
            None => promised * dense,
        };
        // Some programs pick a node's points at random. Where the scanner stood still, all of them can lie on half a metre,
        // as if nothing were around it. The list of nodes tells better: finer ones are only where there are points.
        let blank = |octant: usize, child: &VoxelKey| {
            let parts = known.filter(|_| points > 0).map_or(u8::MAX, |n| n.parts[octant]);
            (0..8).filter(|i| parts & (1 << i) == 0).map(|i| child.child(i)).find_map(|k| {
                let e = tree.get(&k)?;
                let holds = e.point_count != 0 || (0..8).any(|i| tree.contains_key(&k.child(i)));
                let cube = overlap(&k.cube(&info.root), &clouds[part]);
                (holds && cube.is_valid() && box_in_planes(&cube, &planes) && filter.may_show(&cube)).then(|| info.root.max_extent() / (1u64 << k.level.clamp(0, 62)) as f64)
            })
        };
        for i in 0..8 {
            let child = key.child(i);
            if !tree.contains_key(&child) {
                continue;
            }
            let cube = overlap(&child.cube(&info.root), &clouds[part]);
            if !cube.is_valid() || !box_in_planes(&cube, &planes) || !filter.may_show(&cube) {
                continue;
            }
            let scale = scale(&cube);
            let mut px = spacing(i as usize) * scale;
            if px <= limits.spacing {
                match blank(i as usize, &child) {
                    Some(size) if size * scale > limits.spacing => px = size * scale,
                    _ => continue,
                }
            }
            heap.push(Candidate { priority: px * attention(view, &cube), part, key: child, cube, scale });
        }
    }
    out
}

/// Boxes in the middle of the picture come before those at its edge.
fn attention(view: &View, b: &Aabb) -> f64 {
    let Some((p, depth)) = view.project(b.center()) else { return 0.6 };
    let half = view.size * 0.5;
    // a large box near the edge still reaches into the middle
    let reach = b.radius() * view.pixels_per_metre(depth);
    let off = ((p - half).length() - reach).max(0.0) / half.length();
    1.0 / (1.0 + off.min(2.0))
}

/// Nodes around a place down to the finest level, the finest first. For picks at full density.
pub fn around(tree: &Tree, root: &Aabb, place: DVec3, radius: f64, most: usize) -> Vec<VoxelKey> {
    let near = |k: &VoxelKey| {
        let c = k.cube(root);
        (place - place.clamp(c.min, c.max)).length()
    };
    let mut level = vec![VoxelKey::ROOT];
    let mut out = Vec::new();
    while !level.is_empty() {
        let mut next: Vec<(f64, VoxelKey)> = Vec::new();
        for k in &level {
            let Some(e) = tree.get(k) else { continue };
            if e.is_page() || e.point_count > 0 {
                out.push(*k);
            }
            next.extend((0..8).map(|i| k.child(i)).filter(|c| tree.contains_key(c)).map(|c| (near(&c), c)));
        }
        next.retain(|(d, _)| *d <= radius);
        next.sort_by(|a, b| a.0.total_cmp(&b.0));
        // the node that holds the place, and its closest neighbours
        next.truncate(4);
        level = next.into_iter().map(|n| n.1).collect();
    }
    out.reverse();
    out.truncate(most);
    out
}

/// What the table of a frame needs to know about a node.
#[derive(Copy, Clone, Default)]
pub struct Drawn {
    pub origin: DVec3,
    pub size: f64,
    pub gap: f32,
    /// The same for each octant, see `DecodedNode::gaps`.
    pub gaps: [f32; 8],
    /// See `DecodedNode::wide`.
    pub wide: [f32; 8],
    pub fine_gap: f32,
    /// Its points are this much farther apart because some classes are hidden: 1 and 0.2 for each step, up to 15.
    pub thinner: u32,
    /// Only every 2^step-th of its points is drawn.
    pub step: u32,
    pub has_rgb: bool,
    /// The node's positions are counted from its cube, so its children can be found by them.
    pub aligned: bool,
    pub empty: bool,
    /// Octants in which it has points of its own, one bit each.
    pub filled: u8,
    /// Octants whose points stand alone, see `alone`.
    pub alone: u8,
    /// Its own points only do if their gap code is not above this one, which means a large gap.
    pub alone_code: u32,
    /// Gap code of its usual point.
    pub usual: u32,
    /// Octants in which the cloud has nothing finer, one bit each.
    pub last: u8,
    /// The largest gap there that is believed, see `WIDEST`.
    pub widest: f32,
}

/// Where the cloud has no finer points, a gap is closed up to this many times the usual distance between points. What is
/// thinner is no surface, but the path of the scanner, a wire or dust. Its points would become larger than anything else.
pub const WIDEST: f64 = 2.0;

/// On ground that is scanned evenly, but at random places, 95 % of it have no gaps above this many times the usual one.
const EVEN: f32 = 2.0;

impl Drawn {
    /// The distance between points in an octant that decides how they are drawn. Where the ground is uneven, that of its
    /// thinner part counts.
    fn gap_in(&self, octant: usize) -> f64 {
        let gap = self.gaps[octant].max(self.wide[octant] / EVEN) * self.thinned();
        // a point that stands for others has to be larger than a dot there, too
        let believed = self.last >> octant & 1 == 1 && self.step == 0;
        (if believed { gap.min(self.widest * self.thinned()) } else { gap }) as f64
    }

    /// How much farther apart its points are than all of them would be.
    pub fn thinned(&self) -> f32 {
        (1.0 + self.thinner as f32 * 0.2) * (self.step as f32 * 0.5).exp2()
    }

    /// For points of which only `seen` of `all` are shown.
    pub fn thinner(seen: u32, all: u32) -> u32 {
        (((all as f64 / seen.max(1) as f64).sqrt() - 1.0) * 5.0).round().clamp(0.0, 15.0) as u32
    }
}

/// The distance between neighbouring points that half of the points have, as far as the tree is known.
///
/// It comes from the nodes without children, in which a surface is as dense as it gets. The area of the cloud would say less:
/// a corridor covers only a small part of the box around it.
pub fn typical(tree: &Tree, info: &CloudInfo) -> f64 {
    let mut leaves: Vec<(f64, u64)> = tree
        .iter()
        .filter(|(k, e)| e.point_count > 0 && !(0..8).any(|i| tree.contains_key(&k.child(i))))
        .map(|(k, e)| (info.root.max_extent() / (1u64 << k.level.clamp(0, 62)) as f64 / (e.point_count as f64).sqrt(), e.point_count as u64))
        .collect();
    leaves.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let half = leaves.iter().map(|l| l.1).sum::<u64>() / 2;
    let mut sum = 0;
    let known = leaves.iter().find(|l| (sum += l.1, sum > half).1).map_or(f64::INFINITY, |l| l.0);
    // while only the top of the tree is known, its leaves are not the real ones
    let s = info.bounds.size();
    let area = (s.x * s.y).max(s.x * s.z).max(s.y * s.z);
    known.min((area / info.point_count.max(1) as f64).sqrt())
}

/// Octants of a node where points stand alone: nothing finer is there, although the node is coarser than the cloud is on
/// average, there are too few points for a surface, and no surface is next to them. `typical` is the average distance
/// between points, and `close` tells how far away the surface has to be at least.
pub fn alone(tree: &Tree, node: &DecodedNode, spacing: f64, typical: f64, close: f64) -> u8 {
    if spacing < 3.0 * typical || !node.aligned {
        return 0;
    }
    // Not much coarser than the average, only very few points are dust. Clumps of more points are found in another way, see
    // `air.rs`.
    let few = if spacing < 8.0 * typical { FEW / 16 } else { FEW };
    let lonely = |i: &usize| (1..few).contains(&node.octants[*i]) && !tree.contains_key(&node.key.child(*i));
    let mut found = (0..8).filter(lonely).fold(0u8, |m, i| m | 1 << i);
    // A surface has points down to the usual distance, so the tree goes down to there. Behind a bump of the ground, or
    // under trees, a few points can also be all that was seen of the surface next to them.
    let down = (spacing / typical).min(node.size / close).log2().floor().max(1.0) as i32;
    let level = node.key.level + down;
    let is_surface = |c: VoxelKey| {
        (node.key.level + 1..=level).any(|l| tree.get(&c.above(l)).is_some_and(|e| e.is_page() || l == level && e.point_count != 0))
    };
    let mut last = None;
    for q in &node.few {
        let bit = 1 << octant(*q);
        let own = air::cell(node.key, *q, level);
        // the points are in order, so many of them in a row are in the same cell
        if found & bit != 0 && last.replace(own) != Some(own) {
            if is_surface(own) || air::around(own).any(is_surface) {
                found &= !bit;
            }
        }
    }
    found
}

/// Puts the nodes of a dataset in order for the shader: the children of a node follow each other, so that it can walk down
/// the tree. `flags` and `air` go into every entry. The entries are added to those of other datasets.
///
/// Also tells for each node whether one pixel for each of its points is enough, because they are not farther apart than
/// `dense` pixels.
pub fn table(nodes: &NodeMap<Drawn>, view: &View, flags: u32, air: u32, dense: f64, out: &mut Vec<FrameNode>) -> Vec<(VoxelKey, bool)> {
    let base = out.len();
    let mut tops: Vec<VoxelKey> = nodes.keys().filter(|k| k.parent().is_none_or(|p| !nodes.contains_key(&p))).copied().collect();
    tops.sort_unstable();
    let mut order: Vec<(VoxelKey, bool)> = Vec::with_capacity(nodes.len());
    let mut queue = VecDeque::new();
    for top in tops {
        order.push((top, false));
        queue.push_back(order.len() - 1);
        while let Some(at) = queue.pop_front() {
            let key = order[at].0;
            let n = &nodes[&key];
            let first_child = (base + order.len()) as u32;
            let mut child_mask = 0;
            for i in 0..8 {
                let c = key.child(i);
                if nodes.contains_key(&c) {
                    child_mask |= 1 << i;
                    order.push((c, false));
                    queue.push_back(order.len() - 1);
                }
            }
            if out.len() < base + order.len() {
                out.resize(base + order.len(), FrameNode::default());
            }
            let o = view.origin_f32(n.origin);
            out[base + at] = FrameNode {
                origin: o.to_array(),
                size: n.size as f32,
                gap: if n.empty { f32::MAX } else { n.fine_gap * n.thinned() },
                flags: flags | n.has_rgb as u32 | n.thinner << 4 | n.step << 20 | (n.alone as u32) << 8 | n.alone_code << 24,
                child_mask: n.usual << 8 | (n.last as u32) << 16 | gap_code(n.widest / n.size.max(1e-9) as f32) << 24 | if n.aligned { child_mask } else { 0 },
                first_child,
                key: [key.x, key.y, key.z].map(|v| v as u32),
                place: key.level as u32 | if n.aligned { air } else { air::NONE },
            };
        }
    }
    // from the finest nodes to the coarsest: where finer ones are drawn, they set the size of the points
    for at in (0..order.len()).rev() {
        let n = &nodes[&order[at].0];
        let f = out[base + at];
        let close = |i: usize| {
            let min = n.origin + DVec3::new((i & 1) as f64, (i >> 1 & 1) as f64, (i >> 2) as f64) * n.size * 0.5;
            let depth = view.nearest_depth(&Aabb::new(min, min + n.size * 0.5));
            !n.empty && n.gap_in(i) * view.pixels_per_metre(depth) <= dense
        };
        order[at].1 = (0..8).filter(|i| n.empty || n.filled >> i & 1 == 1).all(|i| {
            let child = f.child_mask >> i & 1 == 1;
            let slot = f.first_child as usize + (f.child_mask & ((1 << i) - 1)).count_ones() as usize;
            child && order[slot - base].1 || close(i)
        });
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::{Camera, Preset};
    use crate::octree::{HierarchyEntry, RawPoint};
    use crate::packed::Attrs;
    use crate::source::{open_path, synthetic, Progress};
    use glam::DVec2;

    fn one(tree: &Tree, info: &CloudInfo, view: &View, limits: &Limits, filter: &Filter) -> Selection {
        select(&[Part { tree, info, known: Box::new(|_| None), dense: 1.0 }], view, limits, filter).remove(0)
    }

    /// Any description of a cloud, to be changed by the test.
    fn some_info(name: &str) -> CloudInfo {
        let path = std::env::temp_dir().join(name);
        synthetic::write_las(&path, &synthetic::scene(1000)).unwrap();
        let info = open_path(&path, &Progress::default()).unwrap().info().clone();
        std::fs::remove_file(&path).unwrap();
        info
    }

    #[test]
    fn refines_where_the_camera_is_and_respects_the_budget() {
        let path = std::env::temp_dir().join("pcv_lod.las");
        synthetic::write_las(&path, &synthetic::scene(400_000)).unwrap();
        let src = open_path(&path, &Progress::default()).unwrap();
        std::fs::remove_file(&path).unwrap();
        let (tree, info) = (src.tree(), src.info());
        let size = DVec2::new(800.0, 600.0);
        let all = Filter::default();
        for parallel in [false, true] {
            let mut cam = Camera::default();
            cam.parallel = parallel;
            cam.set_bounds(info.bounds);
            cam.fit(DVec2::new(size.x / size.y, 1.0), false);
            let far = one(&tree, info, &cam.view(size), &Limits { points: 100_000_000, held: usize::MAX, spacing: 1.0, thin: false }, &all);
            assert_eq!(far.nodes[0], VoxelKey::ROOT);
            assert!(!far.cut && far.points > 10_000, "{}", far.points);
            // close up, finer nodes of a small part are used and the rest is left out
            let spot = info.bounds.min + DVec3::new(30.0, 30.0, 10.0);
            cam.look(Preset::Plan, DVec2::new(1.3, 1.0), false);
            cam.zoom(30.0, spot);
            let near = one(&tree, info, &cam.view(size), &Limits { points: 100_000_000, held: usize::MAX, spacing: 1.0, thin: false }, &all);
            let deepest = |s: &Selection| s.nodes.iter().map(|k| k.level).max().unwrap();
            assert!(deepest(&near) >= deepest(&far), "{parallel}");
            assert!(near.nodes.len() < tree.len() / 2, "{} of {}", near.nodes.len(), tree.len());
            let cut = one(&tree, info, &cam.view(size), &Limits { points: 20_000, held: usize::MAX, spacing: 0.01, thin: false }, &all);
            assert!(cut.cut && cut.points <= 20_000 && cut.nodes[0] == VoxelKey::ROOT);
            // a height slice above everything leaves only the root
            let sky = Filter { band: Some((1e4, 2e4)), ..Default::default() };
            let s = one(&tree, info, &cam.view(size), &Limits { points: 100_000_000, held: usize::MAX, spacing: 0.1, thin: false }, &sky);
            assert_eq!(s.nodes, [VoxelKey::ROOT]);
        }
    }

    #[test]
    fn nodes_with_more_points_than_promised_are_fine_enough_earlier() {
        // a flat survey, four children for every node
        let entry = HierarchyEntry { offset: 0, byte_size: 1, point_count: 50_000 };
        let mut tree = Tree::default();
        let mut level = vec![VoxelKey::ROOT];
        for _ in 0..6 {
            tree.extend(level.iter().map(|k| (*k, entry)));
            level = level.iter().flat_map(|k| (0..4).map(|i| k.child(i))).collect();
        }
        let mut info = some_info("pcv_lod3.las");
        info.root = Aabb::cube(DVec3::ZERO, 100.0);
        info.bounds = Aabb::new(DVec3::ZERO, DVec3::new(100.0, 100.0, 1.0));
        info.root_spacing = 100.0 / 128.0;
        let mut cam = Camera::default();
        cam.parallel = true;
        cam.set_bounds(info.bounds);
        cam.look(Preset::Plan, DVec2::new(1.0, 1.0), false);
        let view = cam.view(DVec2::new(1000.0, 1000.0));
        let limits = Limits { points: usize::MAX, held: usize::MAX, spacing: 1.0, thin: false };
        let count = |dense: f64, read: bool| {
            let known = move |k: &VoxelKey| read.then(|| Read { bounds: k.cube(&Aabb::cube(DVec3::ZERO, 100.0)), gaps: [100.0 / 128.0 / (1 << k.level) as f32 * 0.5; 8], parts: [15; 8] });
            select(&[Part { tree: &tree, info: &info, known: Box::new(known), dense }], &view, &limits, &Filter::default())[0].nodes.len()
        };
        let promised = count(1.0, false);
        assert!(promised > 60, "{promised}");
        // with points twice as close, one level less is enough, whether that is known from other nodes or from these
        for n in [count(0.5, false), count(1.0, true)] {
            assert!(n < promised / 3 && n >= promised / 5, "{n} of {promised}");
        }
        // they are never taken for coarser than promised
        assert_eq!(count(1.0, false), promised);
        // where one octant is thin or empty, only that one gets finer nodes
        let thin = |gap: f32, parts: u8| {
            let known = move |k: &VoxelKey| {
                let gaps = std::array::from_fn(|i| if i == 1 { gap } else { 1e-6 });
                let parts = std::array::from_fn(|i| if i == 1 { parts } else { 15 });
                (k.level == 0).then(|| Read { bounds: k.cube(&Aabb::cube(DVec3::ZERO, 100.0)), gaps, parts })
            };
            let part = Part { tree: &tree, info: &info, known: Box::new(known), dense: 1e-6 };
            select(&[part], &view, &limits, &Filter::default()).remove(0).nodes
        };
        assert_eq!(thin(1e-6, 15), [VoxelKey::ROOT]);
        assert_eq!(thin(0.7, 15), [VoxelKey::ROOT, VoxelKey::ROOT.child(1)]);
        assert_eq!(thin(50.0, 15), [VoxelKey::ROOT, VoxelKey::ROOT.child(1)]);
        // all of its points lie in one eighth of the octant, but there are finer nodes in others
        assert_eq!(thin(1e-6, 1), [VoxelKey::ROOT, VoxelKey::ROOT.child(1)]);
        // the same with real points: the scanner stood still in this octant, and its ground is only in finer nodes
        let pile: Vec<RawPoint> = (0..3000)
            .map(|i| DVec3::new((i % 15) as f64, (i / 15 % 15) as f64, (i / 225) as f64) * 0.03 + DVec3::new(55.0, 5.0, 0.5))
            .map(|pos| RawPoint { pos, attrs: Attrs::default() })
            .collect();
        let root = DecodedNode::from_raw(VoxelKey::ROOT, &info.root, false, info.root_spacing, &pile);
        assert!(root.gaps[1] < 0.05 && root.parts[1] == 1);
        let known = |k: &VoxelKey| (k.level == 0).then(|| Read::new(&root));
        let part = Part { tree: &tree, info: &info, known: Box::new(known), dense: 1e-6 };
        assert!(select(&[part], &view, &limits, &Filter::default())[0].nodes.contains(&VoxelKey::ROOT.child(1)));
    }

    #[test]
    fn walks_through_nodes_without_points() {
        let mut tree = Tree::default();
        let deep = VoxelKey { level: 3, x: 3, y: 3, z: 0 };
        let mut k = Some(deep);
        while let Some(key) = k {
            let n = if key == deep { 50 } else { 0 };
            tree.insert(key, HierarchyEntry { offset: 0, byte_size: n as u32, point_count: n });
            k = key.parent();
        }
        let page = VoxelKey { level: 1, x: 1, y: 0, z: 0 };
        tree.insert(page, HierarchyEntry { offset: 0, byte_size: 9, point_count: HierarchyEntry::PAGE });
        let info = some_info("pcv_lod2.las");
        let mut cam = Camera::default();
        cam.set_bounds(info.bounds);
        cam.fit(DVec2::ONE, false);
        let limits = Limits { points: 1000, held: usize::MAX, spacing: 0.001, thin: false };
        let s = one(&tree, &info, &cam.view(DVec2::splat(900.0)), &limits, &Filter::default());
        assert_eq!((s.points, s.nodes.last(), s.pages), (50, Some(&deep), vec![page]));
        let place = deep.cube(&info.root).center();
        assert_eq!(around(&tree, &info.root, place, 1.0, 10), [deep]);
    }

    #[test]
    fn two_clouds_share_the_points() {
        let path = std::env::temp_dir().join("pcv_lod3.las");
        synthetic::write_las(&path, &synthetic::scene(200_000)).unwrap();
        let src = open_path(&path, &Progress::default()).unwrap();
        std::fs::remove_file(&path).unwrap();
        let (tree, info) = (src.tree(), src.info());
        let mut far = info.clone();
        for b in [&mut far.bounds, &mut far.root] {
            *b = Aabb::new(b.min + DVec3::X * 1500.0, b.max + DVec3::X * 1500.0);
        }
        let mut cam = Camera::default();
        cam.set_bounds(info.bounds);
        cam.fit(DVec2::ONE, false);
        let part = |info| Part { tree: &tree, info, known: Box::new(|_: &VoxelKey| None), dense: 1.0 };
        let filter = Filter::default();
        let limits = Limits { points: 60_000, held: usize::MAX, spacing: 0.1, thin: false };
        let s = select(&[part(info), part(&far)], &cam.view(DVec2::splat(900.0)), &limits, &filter);
        // the second one is out of sight
        assert!(s[0].points > 30_000 && s[1].points == 0 && s[1].nodes.is_empty(), "{} {}", s[0].points, s[1].points);
        let s = select(&[part(info), part(info)], &cam.view(DVec2::splat(900.0)), &limits, &filter);
        assert!(s[0].points + s[1].points <= 60_000 && s[0].cut && s[1].cut);
        assert!(s[0].points.abs_diff(s[1].points) < 30_000 && s[1].points > 0);
    }

    #[test]
    fn hundreds_of_tiles_fit_into_a_picture() {
        // 40 x 40 tiles of 100 m with 60 000 points each
        let path = std::env::temp_dir().join("pcv_lod6.las");
        synthetic::write_las(&path, &synthetic::scene(1000)).unwrap();
        let info = open_path(&path, &Progress::default()).unwrap().info().clone();
        std::fs::remove_file(&path).unwrap();
        let mut tree = Tree::default();
        tree.insert(VoxelKey::ROOT, HierarchyEntry { offset: 0, byte_size: 1, point_count: 60_000 });
        let tiles: Vec<CloudInfo> = (0..1600)
            .map(|i| {
                let at = DVec3::new((i % 40) as f64 * 100.0, (i / 40) as f64 * 100.0, 0.0);
                CloudInfo { bounds: Aabb::new(at, at + DVec3::new(100.0, 100.0, 5.0)), root: Aabb::cube(at, 100.0), root_spacing: 0.8, ..info.clone() }
            })
            .collect();
        let parts: Vec<Part> = tiles.iter().map(|info| Part { tree: &tree, info, known: Box::new(|_| None), dense: 1.0 }).collect();
        let mut cam = Camera::default();
        cam.set_bounds(Aabb::new(DVec3::ZERO, DVec3::new(4000.0, 4000.0, 5.0)));
        cam.look(Preset::Plan, DVec2::ONE, false);
        cam.fit(DVec2::ONE, false);
        let view = cam.view(DVec2::splat(1200.0));
        let all = Filter::default();
        // everything if the card can take it
        let s = select(&parts, &view, &Limits { points: 200_000_000, held: usize::MAX, spacing: 1.0, thin: false }, &all);
        assert!(s.iter().all(|s| s.nodes.len() == 1 && s.steps == [0] && !s.cut));
        // in a movement there are fewer points of each tile, but more than one for a pixel, and no tile is missing
        let s = select(&parts, &view, &Limits { points: 20_000_000, held: usize::MAX, spacing: 1.0, thin: false }, &all);
        assert!(s.iter().all(|s| s.nodes.len() == 1 && s.steps[0] > 0 && !s.cut));
        let drawn: usize = s.iter().map(|s| part_of(s.points, s.steps[0] as u32)).sum();
        let pixels = 1200.0 * 1200.0;
        assert!((1.5..6.0).contains(&(drawn as f64 / pixels)), "{drawn}");
        // in a movement there are only as many as the distance asks for
        let count = |spacing: f64| {
            let s = select(&parts, &view, &Limits { points: 200_000_000, held: usize::MAX, spacing, thin: true }, &all);
            assert!(s.iter().all(|s| s.nodes.len() == 1 && !s.cut));
            s.iter().map(|s| part_of(s.points, s.steps[0] as u32)).sum::<usize>() as f64
        };
        assert!((3.0..6.0).contains(&(count(1.0) / count(2.0))), "{} {}", count(1.0), count(2.0));
        // a slow card can only take a few of them: all tiles are coarse then, but there
        let s = select(&parts, &view, &Limits { points: 150_000, held: usize::MAX, spacing: 1.0, thin: false }, &all);
        assert!(s.iter().all(|s| s.nodes.len() == 1 && s.steps[0] >= 8 && s.cut));
        let drawn: usize = s.iter().map(|s| part_of(s.points, s.steps[0] as u32)).sum();
        assert!((70_000..=150_000).contains(&drawn), "{drawn}");
        // the memory only has room for some of them
        let s = select(&parts, &view, &Limits { points: 200_000_000, held: 30_000_000, spacing: 1.0, thin: false }, &all);
        assert_eq!(s.iter().map(|s| s.points).sum::<usize>(), 30_000_000);
        assert!(s[0].cut);
    }

    #[test]
    fn lonely_points_are_told_from_thin_surfaces() {
        let path = std::env::temp_dir().join("pcv_lod4.las");
        let mut points = synthetic::scene(300_000);
        // a few birds, high above the scene
        let scene = points.len();
        for i in 0..12 {
            let mut p = points[i * 100].clone();
            p.z = synthetic::ORIGIN.z + 150.0 + (i * 7 % 60) as f64;
            points.push(p);
        }
        synthetic::write_las(&path, &points).unwrap();
        let src = open_path(&path, &Progress::default()).unwrap();
        std::fs::remove_file(&path).unwrap();
        let (tree, info) = (src.tree(), src.info());
        let t = typical(&tree, info);
        let average = (256.0f64 * 256.0 / scene as f64).sqrt();
        assert!((0.3..2.0).contains(&(t / average)), "{t} {average}");
        let (mut birds, mut others) = (0, 0);
        for k in tree.keys() {
            let n = src.decode(*k).unwrap();
            let spacing = info.root_spacing / (1u64 << k.level) as f64;
            let mask = alone(&tree, &n, spacing, t, air::cell_size(info, 1.0));
            let code = crate::packed::gap_code((spacing * 0.5 / n.size) as f32);
            for p in &n.points {
                let q = p.q().map(|v| (v >> (crate::packed::QUANT_BITS - 1)) as usize);
                let found = mask >> (q[0] | q[1] << 1 | q[2] << 2) & 1 == 1 && p.gap_code() <= code;
                match n.world(*p).z > synthetic::ORIGIN.z + 149.0 {
                    true => birds += found as usize,
                    false => others += found as usize,
                }
            }
        }
        assert!(birds >= 11 && others < scene / 2000, "{birds} birds and {others} others");
    }

    /// Behind a bump, a scanner sees little of the ground. What it sees is no noise.
    #[test]
    fn a_few_points_in_a_gap_of_the_ground_are_not_lonely() {
        let path = std::env::temp_dir().join("pcv_lod7.las");
        // about 20 points per square metre, with gaps of 5 m in which there are only a few
        let in_gap = |p: &synthetic::Pt| [p.x - synthetic::ORIGIN.x, p.y - synthetic::ORIGIN.y].iter().all(|v| v.rem_euclid(16.0) < 5.0);
        let mut kept = 0;
        let mut points = synthetic::scene(1_300_000);
        points.retain(|p| !in_gap(p) || { kept += 1; kept % 60 == 0 });
        synthetic::write_las(&path, &points).unwrap();
        let src = open_path(&path, &Progress::default()).unwrap();
        std::fs::remove_file(&path).unwrap();
        let (tree, info) = (src.tree(), src.info());
        let t = typical(&tree, info);
        let mut found = 0;
        for k in tree.keys() {
            let n = src.decode(*k).unwrap();
            let mask = alone(&tree, &n, info.root_spacing / (1u64 << k.level) as f64, t, air::cell_size(info, 1.0));
            found += (0..8).filter(|i| mask >> i & 1 == 1).map(|i| n.octants[i]).sum::<u32>();
        }
        assert!(found < 20, "{found}");
    }

    #[test]
    fn table_puts_children_in_a_row() {
        let keys = [(0, 0, 0, 0), (1, 0, 0, 0), (1, 1, 1, 0), (2, 2, 2, 0), (2, 3, 2, 1), (3, 0, 0, 0)];
        let nodes: NodeMap<Drawn> = keys
            .iter()
            .map(|&(level, x, y, z)| {
                let k = VoxelKey { level, x, y, z };
                (k, Drawn { size: 1.0, fine_gap: level as f32, has_rgb: true, aligned: true, alone_code: 9, alone: 1, usual: 77, last: 5, widest: 0.5, ..Default::default() })
            })
            .collect();
        let view = Camera::default().view(DVec2::splat(100.0));
        // behind the entries of another cloud
        let mut t = vec![FrameNode::default(); 4];
        let order = table(&nodes, &view, 3 << 16, 0xFF00, 1.0, &mut t);
        assert_eq!((t.len(), order.len()), (10, 6));
        for (i, (key, _)) in order.iter().enumerate() {
            let slot = i + 4;
            assert_eq!((t[slot].flags, t[slot].child_mask >> 8 & 0xFFFF), (1 | 1 << 8 | 3 << 16 | 9 << 24, 77 | 5 << 8));
            for i in 0..8 {
                let has = t[slot].child_mask >> i & 1 == 1;
                assert_eq!(has, nodes.contains_key(&key.child(i)));
                if has {
                    let at = t[slot].first_child + (t[slot].child_mask & ((1 << i) - 1)).count_ones();
                    assert_eq!(order[at as usize - 4].0, key.child(i));
                    assert_eq!(t[at as usize].gap, key.child(i).level as f32);
                }
            }
        }
    }

    #[test]
    fn hidden_classes_make_points_larger() {
        assert_eq!((Drawn::thinner(100, 100), Drawn::thinner(25, 100), Drawn::thinner(0, 100)), (0, 5, 15));
        let quarter = Drawn { thinner: 5, gap: 1.0, fine_gap: 0.5, ..Default::default() };
        assert_eq!(quarter.thinned(), 2.0);
        let mut nodes = NodeMap::default();
        nodes.insert(VoxelKey::ROOT, quarter);
        let mut t = Vec::new();
        table(&nodes, &Camera::default().view(DVec2::splat(100.0)), 1 << 16, 0xFF00, 1.0, &mut t);
        assert_eq!((t[0].gap, t[0].flags >> 4 & 15), (1.0, 5));
        // every fourth point: twice as far apart once more
        assert_eq!(Drawn { step: 2, ..quarter }.thinned(), 4.0);
    }

    #[test]
    fn dense_nodes_are_found() {
        let cam = Camera::default();
        let view = cam.view(DVec2::splat(1000.0));
        // 0.004 m are a pixel at the distance of the camera
        let pixel = 1.0 / view.pixels_per_metre(cam.pose.distance);
        let node = |gap: f64, filled: u8| Drawn { origin: DVec3::splat(-0.01), size: 0.02, gap: gap as f32, gaps: [gap as f32; 8], filled, aligned: true, ..Default::default() };
        let root = VoxelKey::ROOT;
        let dense = |nodes: &NodeMap<Drawn>| {
            let order = table(nodes, &view, 0, air::NONE, 1.05, &mut Vec::new());
            order.iter().find(|o| o.0 == root).unwrap().1
        };
        let mut nodes = NodeMap::default();
        nodes.insert(root, node(pixel * 0.9, 255));
        assert!(dense(&nodes));
        // its own points are too far apart, and only one of two octants has finer ones
        nodes.insert(root, node(pixel * 3.0, 0b11));
        nodes.insert(root.child(0), node(pixel * 0.9, 255));
        assert!(!dense(&nodes));
        nodes.insert(root.child(1), node(pixel * 0.9, 255));
        assert!(dense(&nodes));
        nodes.insert(root.child(1), node(pixel * 2.0, 1));
        assert!(!dense(&nodes));
        // dense on the whole, but thin in one octant
        let mut gaps = [(pixel * 0.9) as f32; 8];
        gaps[3] *= 3.0;
        nodes.insert(root.child(1), Drawn { gaps, ..node(pixel * 0.9, 255) });
        assert!(!dense(&nodes));
        // close together as a rule, but not on all of the ground
        let wide = |times: f64| [(pixel * 0.9 * times) as f32; 8];
        nodes.insert(root.child(1), Drawn { wide: wide(2.1), ..node(pixel * 0.9, 255) });
        assert!(dense(&nodes));
        nodes.insert(root.child(1), Drawn { wide: wide(3.0), ..node(pixel * 0.9, 255) });
        assert!(!dense(&nodes));
        // points that are far apart where the cloud ends are no surface: dots are enough, unless they stand for others
        let end = Drawn { last: 1, widest: (pixel * 0.3) as f32, ..node(pixel * 2.0, 1) };
        nodes.insert(root.child(1), end);
        assert!(dense(&nodes));
        nodes.insert(root.child(1), Drawn { step: 2, ..end });
        assert!(!dense(&nodes));
    }
}
