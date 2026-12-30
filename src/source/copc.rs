//! COPC 1.0 (`.copc.laz`): a LAZ file whose chunks are octree nodes. Nothing but the tree is read on opening.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, RwLock, RwLockReadGuard};

use anyhow::{anyhow, ensure, Context, Result};
use glam::DVec3;
use laz::{DecompressionSelection, LazVlr};

use super::file::{Bytes, PointFile};
use super::las::{decompress, viewer_fields, LasHeader, Layout, Records};
use super::{Closest, CloudInfo, PointDetails, PointSource, Tree, NO_COLOURS};
use crate::octree::{Aabb, DecodedNode, HierarchyEntry, RawPoint, VoxelKey};
use crate::packed::PackedPoint;

pub struct CopcSource {
    file: PointFile,
    header: LasHeader,
    layout: Layout,
    laz: LazVlr,
    info: CloudInfo,
    /// Colours use all 16 bits (and not 0 to 255 stored in 16 bits).
    wide_rgb: bool,
    tree: RwLock<Tree>,
    /// Pages read so far. In a damaged file they can point to each other in a circle.
    pages: Mutex<HashSet<u64>>,
}

impl CopcSource {
    pub fn open(file: PointFile, header: LasHeader, records: Records) -> Result<Self> {
        ensure!(
            matches!(header.format, 6..=8),
            "COPC files have point format 6, 7 or 8, not {}", header.format
        );
        let laz = records.laz.context("The LAZ settings are missing in this COPC file")?;
        ensure!(laz.items_size() as usize == header.record_len, "The LAZ settings don't fit the point records");
        let layout = header.layout();

        // COPC info record: centre xyz, half size, spacing, offset and size of the first page of the tree
        let c = records.copc_info.context("This is not a COPC file")?;
        let (center, half) = (DVec3::new(c.f64(0), c.f64(8), c.f64(16)), c.f64(24));
        ensure!(center.is_finite() && half.is_finite() && half > 0.0, "The COPC header is damaged");
        let root = Aabb::cube(center - DVec3::splat(half), half * 2.0);
        let (page_at, page_size) = (c.u64(40), c.u64(48));

        let mut tree = Tree::default();
        merge_page(&mut tree, &read_page(&file, page_at, page_size)?);
        ensure!(!tree.is_empty(), "The tree in this COPC file is empty");

        let bounds = if header.bounds.is_valid() && header.bounds.max_extent() > 0.0 { header.bounds } else { root };
        let mut notes = Vec::new();
        if header.point_count == 0 {
            notes.push("The header says that the file has no points.".to_string());
        }
        let info = CloudInfo {
            display_name: file.location.name(),
            location: file.location.clone(),
            format_label: format!("COPC · LAS {}.{} · format {}", header.version.0, header.version.1, header.format),
            point_count: header.point_count,
            thinned: 1,
            bounds,
            root,
            root_spacing: if c.f64(32) > 0.0 { c.f64(32) } else { half / 64.0 },
            has_rgb: layout.rgb.is_some(),
            has_lines: layout.rgb.is_none(),
            has_intensity: true,
            has_class: true,
            has_returns: true,
            crs: records.crs,
            file_size: file.len,
            classes: None,
            notes,
        };
        let pages = Mutex::new(HashSet::from([page_at]));
        let mut source = Self { file, header, layout, laz, info, wide_rgb: false, tree: RwLock::new(tree), pages };
        let coloured;
        (coloured, source.wide_rgb) = source.look_at_colours();
        if source.layout.rgb.is_some() && !coloured {
            source.layout.rgb = None;
            (source.info.has_rgb, source.info.has_lines) = (false, true);
            source.info.notes.push(NO_COLOURS.into());
        }
        Ok(source)
    }

    /// Looks at the first nodes: are there any colours, and do they use all 16 bits? Deciding node by node made single dark
    /// nodes light up.
    fn look_at_colours(&self) -> (bool, bool) {
        let Some(at) = self.layout.rgb else { return (false, false) };
        let mut nodes: Vec<(VoxelKey, HierarchyEntry)> =
            self.tree().iter().filter(|(_, e)| e.point_count > 0).map(|(k, e)| (*k, *e)).collect();
        nodes.sort_unstable_by_key(|(k, _)| *k);
        let only_rgb = DecompressionSelection::base().decompress_rgb();
        // what can't be read says nothing about colours
        let (mut read, mut low, mut high) = (0, 0u8, 0u8);
        for (k, e) in nodes.iter().take(6) {
            let look = |p: &[u8]| {
                low |= p[at] | p[at + 2] | p[at + 4];
                high |= p[at + 1] | p[at + 3] | p[at + 5];
            };
            read += self.records(*k, e, only_rgb, look).is_ok() as usize;
            if high != 0 {
                break;
            }
        }
        (read == 0 || low | high != 0, high != 0)
    }

    fn entry(&self, key: VoxelKey) -> Result<HierarchyEntry> {
        self.tree().get(&key).copied().with_context(|| format!("The tree has no node {key:?}"))
    }

    fn records(
        &self,
        key: VoxelKey,
        e: &HierarchyEntry,
        fields: DecompressionSelection,
        each: impl FnMut(&[u8]),
    ) -> Result<()> {
        let data = self.file.read(e.offset, e.byte_size as u64)?;
        decompress(&self.laz, data, e.point_count.max(0) as usize, fields, each)
            .with_context(|| format!("Node {key:?} cannot be decompressed"))
    }
}

impl PointSource for CopcSource {
    fn info(&self) -> &CloudInfo {
        &self.info
    }

    fn tree(&self) -> RwLockReadGuard<'_, Tree> {
        self.tree.read().unwrap_or_else(|e| e.into_inner())
    }

    fn load_page(&self, key: VoxelKey) -> Result<()> {
        let entry = self.entry(key)?;
        if !entry.is_page() {
            return Ok(());
        }
        let first_time = self.pages.lock().unwrap_or_else(|e| e.into_inner()).insert(entry.offset);
        let page = if first_time {
            read_page(&self.file, entry.offset, entry.byte_size as u64)
        } else {
            Err(anyhow!("The tree of this file is damaged (a page points back to itself)"))
        };
        let mut tree = self.tree.write().unwrap_or_else(|e| e.into_inner());
        // The pointer goes first, so that a page that can't be read is not asked for again.
        if tree.get(&key).is_some_and(|e| e.is_page()) {
            tree.insert(key, HierarchyEntry { offset: 0, byte_size: 0, point_count: 0 });
            merge_page(&mut tree, &page?);
        }
        Ok(())
    }

    fn decode(&self, key: VoxelKey) -> Result<Arc<DecodedNode>> {
        let entry = self.entry(key)?;
        let cube = key.cube(&self.info.root);
        if entry.point_count <= 0 || entry.byte_size == 0 {
            return Ok(Arc::new(DecodedNode::empty(key, &cube)));
        }
        let mut raw: Vec<RawPoint> = Vec::with_capacity((entry.point_count as usize).min(1 << 20));
        self.records(key, &entry, viewer_fields(&self.layout), |r| {
            raw.push(RawPoint { pos: self.header.world(self.layout.xyz(r)), attrs: self.layout.attrs(r, self.wide_rgb) })
        })?;
        let spacing = self.info.root_spacing / (1u64 << key.level.clamp(0, 30)) as f64;
        Ok(Arc::new(DecodedNode::from_raw(key, &cube, self.layout.rgb.is_some(), spacing, &raw)))
    }

    fn details(&self, node: &DecodedNode, point: PackedPoint) -> Result<PointDetails> {
        let mut best = Closest::new(node.world(point));
        self.records(node.key, &self.entry(node.key)?, DecompressionSelection::all(), |r| {
            let pos = self.header.world(self.layout.xyz(r));
            best.offer(pos, || self.layout.attrs(r, self.wide_rgb) == attrs_of(point), || self.layout.details(r, pos));
        })?;
        best.found().context("The point is no longer in the file")
    }

    fn downloaded(&self) -> u64 {
        self.file.downloaded()
    }
}

pub(super) fn attrs_of(p: PackedPoint) -> crate::packed::Attrs {
    crate::packed::Attrs {
        rgb: p.rgb(),
        class: p.class(),
        intensity: p.intensity(),
        return_number: p.return_number(),
        returns: p.returns(),
    }
}

fn read_page(file: &PointFile, offset: u64, size: u64) -> Result<Vec<(VoxelKey, HierarchyEntry)>> {
    ensure!(size % 32 == 0, "The tree of this COPC file is damaged (page of {size} bytes)");
    let page = file.read(offset, size).context("The tree of this COPC file cannot be read")?;
    Ok(page
        .chunks_exact(32)
        .map(|c| {
            let key = VoxelKey { level: c.i32(0), x: c.i32(4), y: c.i32(8), z: c.i32(12) };
            (key, HierarchyEntry { offset: c.u64(16), byte_size: c.i32(24).max(0) as u32, point_count: c.i32(28) })
        })
        .collect())
}

/// Adds a page to the tree. Parents that a writer left out are added without points, so that every node is reachable.
fn merge_page(tree: &mut Tree, page: &[(VoxelKey, HierarchyEntry)]) {
    for (key, entry) in page {
        if !key.is_valid() || entry.point_count < HierarchyEntry::PAGE {
            continue;
        }
        tree.insert(*key, *entry);
    }
    for (key, _) in page {
        let mut up = key.is_valid().then(|| key.parent()).flatten();
        while let Some(k) = up {
            if tree.contains_key(&k) {
                break;
            }
            tree.insert(k, HierarchyEntry { offset: 0, byte_size: 0, point_count: 0 });
            up = k.parent();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{open_path as open, synthetic, Progress};
    use super::*;

    fn all_points(src: &dyn PointSource) -> (usize, usize) {
        loop {
            let pages: Vec<VoxelKey> = src.tree().iter().filter(|(_, e)| e.is_page()).map(|(k, _)| *k).collect();
            if pages.is_empty() {
                break;
            }
            pages.iter().for_each(|k| src.load_page(*k).unwrap());
        }
        let keys: Vec<VoxelKey> = src.tree().keys().copied().collect();
        (keys.len(), keys.iter().map(|k| src.decode(*k).unwrap().points.len()).sum())
    }

    #[test]
    fn reads_every_point_through_deferred_pages() {
        let path = std::env::temp_dir().join("pcv_copc_roundtrip.copc.laz");
        let points = synthetic::write_copc(&path, 40_000).unwrap();
        let src = open(&path, &Progress::default()).unwrap();
        assert!(src.info().format_label.starts_with("COPC"));
        assert_eq!(src.info().point_count, 40_000);
        assert!(src.tree().values().any(|e| e.is_page()), "the test file has to have a deferred page");
        assert_eq!(all_points(&*src).1, 40_000);

        // positions and colours survive
        let root = src.decode(VoxelKey::ROOT).unwrap();
        for p in root.points.iter().take(200) {
            let d = src.details(&root, *p).unwrap();
            assert!((d.pos - root.world(*p)).length() < 0.001);
            assert!(points.iter().any(|q| (DVec3::new(q.x, q.y, q.z) - d.pos).length() < 0.0011));
            assert_eq!(d.rgb.unwrap().map(|v| (v >> 8) as u8), p.rgb());
            assert_eq!(d.gps_time, Some(d.pos.x - synthetic::ORIGIN.x));
        }
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn empty_colours_are_no_colours() {
        let path = std::env::temp_dir().join("pcv_copc_black.copc.laz");
        let mut points = synthetic::scene(20_000);
        points.iter_mut().for_each(|p| p.rgb = [0; 3]);
        synthetic::write_copc_points(&path, &points, |i| (i % 3) as i32).unwrap();
        let src = open(&path, &Progress::default()).unwrap();
        assert!(!src.info().has_rgb && src.info().has_lines && src.info().notes.len() == 1);
        assert!(!src.decode(VoxelKey::ROOT).unwrap().has_rgb);
        // a single coloured point is enough
        points[0].rgb = [0, 3, 0];
        synthetic::write_copc_points(&path, &points, |i| (i % 3) as i32).unwrap();
        assert!(open(&path, &Progress::default()).unwrap().info().has_rgb);
        std::fs::remove_file(&path).unwrap();
        // the same for files that are read completely
        let path = std::env::temp_dir().join("pcv_black.las");
        points[0].rgb = [0; 3];
        synthetic::write_las(&path, &points).unwrap();
        let src = open(&path, &Progress::default()).unwrap();
        assert!(!src.info().has_rgb && src.info().notes.len() == 1);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn streams_from_a_web_server_without_loading_the_file() {
        let dir = std::env::temp_dir().join("pcv_copc_web");
        std::fs::create_dir_all(&dir).unwrap();
        synthetic::write_copc(&dir.join("a.copc.laz"), 60_000).unwrap();
        let (base, requests) = super::super::http::tests::serve(dir.clone(), true, 5);
        let url = super::super::location::Location::parse(&format!("{base}/a.copc.laz?sig=1"));
        let src = super::super::open(&url, &Progress::default()).unwrap();
        assert_eq!(src.info().display_name, "a.copc.laz");
        assert!(src.downloaded() < src.info().file_size / 2, "{} of {}", src.downloaded(), src.info().file_size);
        assert_eq!(all_points(&*src).1, 60_000);
        assert!(requests.load(std::sync::atomic::Ordering::Relaxed) > 5);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn missing_parents_are_added() {
        let mut tree = Tree::default();
        let deep = VoxelKey { level: 4, x: 9, y: 3, z: 0 };
        merge_page(&mut tree, &[(deep, HierarchyEntry { offset: 1, byte_size: 1, point_count: 7 })]);
        let mut k = deep;
        while let Some(p) = k.parent() {
            assert!(tree.contains_key(&p));
            k = p;
        }
        assert_eq!(k, VoxelKey::ROOT);
    }

    #[test]
    fn a_page_that_points_to_itself_ends() {
        let path = std::env::temp_dir().join("pcv_copc_selfpage.copc.laz");
        synthetic::write_copc(&path, 5_000).unwrap();
        let mut bytes = std::fs::read(&path).unwrap();
        // make the deferred page the pointer to itself
        let src = open(&path, &Progress::default()).unwrap();
        let (key, e) = src.tree().iter().find(|(_, e)| e.is_page()).map(|(k, e)| (*k, *e)).unwrap();
        let at = e.offset as usize;
        bytes[at..at + 16].copy_from_slice(&[key.level, key.x, key.y, key.z].map(i32::to_le_bytes).concat());
        bytes[at + 16..at + 24].copy_from_slice(&e.offset.to_le_bytes());
        bytes[at + 24..at + 28].copy_from_slice(&(e.byte_size as i32).to_le_bytes());
        bytes[at + 28..at + 32].copy_from_slice(&(-1i32).to_le_bytes());
        std::fs::write(&path, &bytes).unwrap();
        let src = open(&path, &Progress::default()).unwrap();
        let results: Vec<bool> = (0..3).map(|_| src.load_page(key).is_ok()).collect();
        assert_eq!(results, [true, false, true], "read once, refused once, then settled");
        assert!(!src.tree()[&key].is_page());
        std::fs::remove_file(&path).unwrap();
    }
}
