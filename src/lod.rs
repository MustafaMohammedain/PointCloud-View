//! Chooses the octree nodes of a picture: enough points for every pixel, and not more than the budget allows.

use std::cmp::Ordering;
use std::collections::{BinaryHeap, VecDeque};

use glam::DVec3;

use crate::camera::{box_in_planes, View};
use crate::octree::{Aabb, NodeMap, VoxelKey};
use crate::packed::FrameNode;
use crate::source::{CloudInfo, Tree};
use crate::tools::Filter;

pub struct Limits {
    /// Most points in one picture.
    pub points: usize,
    /// Finer nodes are added until the points are this close, in pixels.
    pub spacing: f64,
}

#[derive(Default)]
pub struct Selection {
    /// Nodes to draw, most important first. Nodes without points are included, as they lead to others.
    pub nodes: Vec<VoxelKey>,
    /// Parts of the tree that have to be read before it can be refined there.
    pub pages: Vec<VoxelKey>,
    /// Points in `nodes`.
    pub points: usize,
    /// The budget ended the refinement.
    pub cut: bool,
}

struct Candidate {
    priority: f64,
    key: VoxelKey,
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
        // the key makes the order the same in every frame
        self.priority.total_cmp(&o.priority).then_with(|| o.key.cmp(&self.key))
    }
}

fn overlap(a: &Aabb, b: &Aabb) -> Aabb {
    Aabb::new(a.min.max(b.min), a.max.min(b.max))
}

pub fn select(
    tree: &Tree,
    info: &CloudInfo,
    view: &View,
    limits: &Limits,
    filter: &Filter,
    bounds: impl Fn(&VoxelKey) -> Option<Aabb>,
) -> Selection {
    let planes = view.planes();
    let mut out = Selection::default();
    let mut heap = BinaryHeap::from([Candidate { priority: f64::INFINITY, key: VoxelKey::ROOT }]);
    // the header's limits are sometimes a little too tight
    let slack = DVec3::splat(info.root.max_extent() * 1e-3);
    let cloud = Aabb::new(info.bounds.min - slack, info.bounds.max + slack);
    while let Some(Candidate { key, .. }) = heap.pop() {
        let Some(entry) = tree.get(&key) else { continue };
        if entry.is_page() {
            out.pages.push(key);
            continue;
        }
        let points = entry.point_count.max(0) as usize;
        if out.points > 0 && out.points + points > limits.points {
            out.cut = true;
            break;
        }
        // where its own points are is known once it has been read
        let hidden = bounds(&key).is_some_and(|b| b.is_valid() && !(box_in_planes(&b, &planes) && filter.may_show(&b)));
        if !hidden || points == 0 {
            out.nodes.push(key);
            out.points += points;
        }
        let spacing = info.root_spacing / (1u64 << key.level.clamp(0, 62)) as f64;
        for i in 0..8 {
            let child = key.child(i);
            if !tree.contains_key(&child) {
                continue;
            }
            let cube = overlap(&child.cube(&info.root), &cloud);
            if !cube.is_valid() || !box_in_planes(&cube, &planes) || !filter.may_show(&cube) {
                continue;
            }
            let px = spacing * view.pixels_per_metre(view.nearest_depth(&cube));
            if px <= limits.spacing {
                continue;
            }
            heap.push(Candidate { priority: px * attention(view, &cube), key: child });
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
#[derive(Copy, Clone)]
pub struct Drawn {
    pub origin: DVec3,
    pub size: f64,
    pub gap: f32,
    pub fine_gap: f32,
    pub has_rgb: bool,
    /// The node's positions are counted from its cube, so its children can be found by them.
    pub aligned: bool,
    pub empty: bool,
}

/// Puts nodes in order for the shader: the children of a node follow each other, so that it can walk down the tree.
pub fn table(nodes: &NodeMap<Drawn>, view: &View) -> (Vec<FrameNode>, Vec<VoxelKey>) {
    let mut tops: Vec<VoxelKey> = nodes.keys().filter(|k| k.parent().is_none_or(|p| !nodes.contains_key(&p))).copied().collect();
    tops.sort_unstable();
    let mut order: Vec<VoxelKey> = Vec::with_capacity(nodes.len());
    let mut out: Vec<FrameNode> = Vec::with_capacity(nodes.len());
    let mut queue = VecDeque::new();
    for top in tops {
        order.push(top);
        queue.push_back(order.len() - 1);
        while let Some(at) = queue.pop_front() {
            let key = order[at];
            let n = &nodes[&key];
            let first_child = order.len() as u32;
            let mut child_mask = 0;
            for i in 0..8 {
                let c = key.child(i);
                if nodes.contains_key(&c) {
                    child_mask |= 1 << i;
                    order.push(c);
                    queue.push_back(order.len() - 1);
                }
            }
            if out.len() < order.len() {
                out.resize(order.len(), FrameNode::default());
            }
            let o = view.origin_f32(n.origin);
            out[at] = FrameNode {
                origin: o.to_array(),
                size: n.size as f32,
                gap: if n.empty { f32::MAX } else { n.fine_gap },
                flags: n.has_rgb as u32,
                child_mask: if n.aligned { child_mask } else { 0 },
                first_child,
            };
        }
    }
    (out, order)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::{Camera, Preset};
    use crate::octree::HierarchyEntry;
    use crate::source::{open_path, synthetic, Progress};
    use glam::DVec2;

    fn none(_: &VoxelKey) -> Option<Aabb> {
        None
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
            let far = select(&tree, info, &cam.view(size), &Limits { points: 100_000_000, spacing: 1.0 }, &all, none);
            assert_eq!(far.nodes[0], VoxelKey::ROOT);
            assert!(!far.cut && far.points > 10_000, "{}", far.points);
            // close up, finer nodes of a small part are used and the rest is left out
            let spot = info.bounds.min + DVec3::new(30.0, 30.0, 10.0);
            cam.look(Preset::Plan, DVec2::new(1.3, 1.0), false);
            cam.zoom(30.0, spot);
            let near = select(&tree, info, &cam.view(size), &Limits { points: 100_000_000, spacing: 1.0 }, &all, none);
            let deepest = |s: &Selection| s.nodes.iter().map(|k| k.level).max().unwrap();
            assert!(deepest(&near) >= deepest(&far), "{parallel}");
            assert!(near.nodes.len() < tree.len() / 2, "{} of {}", near.nodes.len(), tree.len());
            let cut = select(&tree, info, &cam.view(size), &Limits { points: 20_000, spacing: 0.01 }, &all, none);
            assert!(cut.cut && cut.points <= 20_000 && cut.nodes[0] == VoxelKey::ROOT);
            // a height slice above everything leaves only the root
            let sky = Filter { band: Some((1e4, 2e4)), ..Default::default() };
            let s = select(&tree, info, &cam.view(size), &Limits { points: 100_000_000, spacing: 0.1 }, &sky, none);
            assert_eq!(s.nodes, [VoxelKey::ROOT]);
        }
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
        let path = std::env::temp_dir().join("pcv_lod2.las");
        synthetic::write_las(&path, &synthetic::scene(1000)).unwrap();
        let info = open_path(&path, &Progress::default()).unwrap().info().clone();
        std::fs::remove_file(&path).unwrap();
        let mut cam = Camera::default();
        cam.set_bounds(info.bounds);
        cam.fit(DVec2::ONE, false);
        let limits = Limits { points: 1000, spacing: 0.001 };
        let s = select(&tree, &info, &cam.view(DVec2::splat(900.0)), &limits, &Filter::default(), none);
        assert_eq!((s.points, s.nodes.last(), s.pages), (50, Some(&deep), vec![page]));
        let place = deep.cube(&info.root).center();
        assert_eq!(around(&tree, &info.root, place, 1.0, 10), [deep]);
    }

    #[test]
    fn table_puts_children_in_a_row() {
        let keys = [(0, 0, 0, 0), (1, 0, 0, 0), (1, 1, 1, 0), (2, 2, 2, 0), (2, 3, 2, 1), (3, 0, 0, 0)];
        let nodes: NodeMap<Drawn> = keys
            .iter()
            .map(|&(level, x, y, z)| {
                let k = VoxelKey { level, x, y, z };
                (k, Drawn { origin: DVec3::ZERO, size: 1.0, gap: 0.0, fine_gap: level as f32, has_rgb: true, aligned: true, empty: false })
            })
            .collect();
        let view = Camera::default().view(DVec2::splat(100.0));
        let (t, order) = table(&nodes, &view);
        assert_eq!((t.len(), order.len()), (6, 6));
        for (slot, key) in order.iter().enumerate() {
            for i in 0..8 {
                let has = t[slot].child_mask >> i & 1 == 1;
                assert_eq!(has, nodes.contains_key(&key.child(i)));
                if has {
                    let at = t[slot].first_child + (t[slot].child_mask & ((1 << i) - 1)).count_ones();
                    assert_eq!(order[at as usize], key.child(i));
                    assert_eq!(t[at as usize].gap, key.child(i).level as f32);
                }
            }
        }
    }
}
