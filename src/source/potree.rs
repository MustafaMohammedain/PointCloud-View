//! Potree 2.0 folders (`metadata.json`, `hierarchy.bin`, `octree.bin`), with plain or Brotli-compressed nodes.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock, RwLockReadGuard};

use anyhow::{bail, ensure, Context, Result};
use glam::DVec3;
use serde::Deserialize;

use super::copc::attrs_of;
use super::crs::Crs;
use super::file::{Bytes, PointFile};
use super::las::{angle_code, to_byte, LasHeader, Records};
use super::location::Location;
use super::{Closest, CloudInfo, PointDetails, PointSource, Tree, NO_COLOURS};
use crate::octree::{Aabb, DecodedNode, HierarchyEntry, RawPoint, VoxelKey};
use crate::packed::{Attrs, PackedPoint};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Metadata {
    version: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    projection: String,
    points: u64,
    #[serde(default)]
    encoding: Option<String>,
    scale: [f64; 3],
    offset: [f64; 3],
    spacing: f64,
    bounding_box: MinMax,
    hierarchy: HierarchyInfo,
    attributes: Vec<Attribute>,
}

#[derive(Deserialize)]
struct MinMax {
    min: [f64; 3],
    max: [f64; 3],
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HierarchyInfo {
    first_chunk_size: u64,
}

#[derive(Deserialize)]
struct Attribute {
    name: String,
    size: usize,
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    min: Vec<f64>,
    #[serde(default)]
    max: Vec<f64>,
    #[serde(default)]
    histogram: Vec<u64>,
}

/// The `metadata.json` that belongs to `path`: the folder, or any of its three files.
/// `None` if it isn't a Potree cloud, an error if it is one that can't be read.
pub fn find_metadata(path: &Path) -> Result<Option<PathBuf>> {
    let own = |n: &str| path.file_name().is_some_and(|f| f.eq_ignore_ascii_case(n));
    let folder = if path.is_dir() {
        path
    } else if own("metadata.json") || own("hierarchy.bin") || own("octree.bin") || own("cloud.js") {
        path.parent().unwrap_or(Path::new("."))
    } else {
        return Ok(None);
    };
    let meta = folder.join("metadata.json");
    if !meta.is_file() {
        if folder.join("cloud.js").is_file() {
            bail!("This is a Potree 1 cloud (cloud.js). Convert the original file with PotreeConverter 2 to open it here.");
        }
        return Ok(None);
    }
    let missing: Vec<&str> = ["hierarchy.bin", "octree.bin"].into_iter().filter(|f| !folder.join(f).is_file()).collect();
    if !missing.is_empty() {
        if path.is_dir() && missing.len() == 2 {
            return Ok(None); // some other metadata.json
        }
        bail!("This Potree folder is not complete: {} is missing.", missing.join(" and "));
    }
    Ok(Some(meta))
}

/// The same for a web address: one of the three files, or the folder they are in.
pub fn metadata_address(location: &Location) -> Option<Location> {
    let path = location.url_path()?;
    let name = path.rsplit('/').next().unwrap_or("");
    if ["metadata.json", "hierarchy.bin", "octree.bin"].iter().any(|n| name.eq_ignore_ascii_case(n)) {
        return Some(location.sibling("metadata.json"));
    }
    // "https://host/clouds/site" and "https://host/clouds/site/"
    let is_folder = !name.contains('.') && path.split("://").nth(1)?.contains('/');
    is_folder.then(|| Location::Url(format!("{}/x", path.trim_end_matches('/'))).sibling("metadata.json")).map(|l| match (l, location) {
        (Location::Url(l), Location::Url(full)) => Location::Url(l + &full[path.len()..]),
        (l, _) => l,
    })
}

#[derive(Clone, Debug)]
struct Slot {
    offset: usize,
    size: usize,
    kind: Kind,
}

#[derive(Copy, Clone, Debug, PartialEq)]
enum Kind {
    U8,
    I8,
    U16,
    I16,
    U32,
    I32,
    F32,
    F64,
    Other,
}

impl Kind {
    fn parse(s: &str) -> Self {
        match s {
            "uint8" => Kind::U8,
            "int8" => Kind::I8,
            "uint16" => Kind::U16,
            "int16" => Kind::I16,
            "uint32" => Kind::U32,
            "int32" => Kind::I32,
            "float" => Kind::F32,
            "double" => Kind::F64,
            _ => Kind::Other,
        }
    }

    fn bytes(self) -> usize {
        match self {
            Kind::U8 | Kind::I8 | Kind::Other => 1,
            Kind::U16 | Kind::I16 => 2,
            Kind::U32 | Kind::I32 | Kind::F32 => 4,
            Kind::F64 => 8,
        }
    }

    fn read(self, b: &[u8]) -> f64 {
        match self {
            Kind::U8 | Kind::Other => b[0] as f64,
            Kind::I8 => b[0] as i8 as f64,
            Kind::U16 => b.u16(0) as f64,
            Kind::I16 => b.u16(0) as i16 as f64,
            Kind::U32 => b.u32(0) as f64,
            Kind::I32 => b.i32(0) as f64,
            Kind::F32 => f32::from_bits(b.u32(0)) as f64,
            Kind::F64 => b.f64(0),
        }
    }
}

/// The attributes the viewer knows, with their place in a point record.
struct Slots {
    record: usize,
    position: Slot,
    rgb: Option<Slot>,
    intensity: Option<Slot>,
    class: Option<Slot>,
    return_number: Option<Slot>,
    returns: Option<Slot>,
    source_id: Option<Slot>,
    gps_time: Option<Slot>,
    user_data: Option<Slot>,
}

impl Slots {
    fn new(attributes: &[Attribute]) -> Result<Self> {
        let mut at = 0;
        let mut found: Vec<(String, Slot)> = Vec::new();
        for a in attributes {
            found.push((a.name.to_lowercase(), Slot { offset: at, size: a.size, kind: Kind::parse(&a.kind) }));
            at += a.size;
        }
        let get = |names: &[&str], min_size: Option<usize>| {
            let s = found.iter().find(|(n, _)| names.contains(&n.as_str())).map(|(_, s)| s.clone())?;
            (s.size >= min_size.unwrap_or(s.kind.bytes())).then_some(s)
        };
        let position = get(&["position", "position_cartesian"], Some(12)).context("The cloud has no positions")?;
        ensure!(position.kind == Kind::I32, "Positions of this type are not supported");
        Ok(Self {
            record: at,
            position,
            rgb: get(&["rgb", "rgba"], Some(6)).filter(|s| s.kind == Kind::U16),
            intensity: get(&["intensity"], None),
            class: get(&["classification"], None),
            return_number: get(&["return number"], None),
            returns: get(&["number of returns"], None),
            source_id: get(&["point source id", "source id"], None),
            gps_time: get(&["gps-time", "gps time"], None),
            user_data: get(&["user data"], None),
        })
    }
}

/// One node's data, unpacked: the bytes of attribute `slot` of point `i`.
struct NodeData<'a> {
    bytes: &'a [u8],
    slots: &'a Slots,
    points: usize,
    /// Brotli nodes store attribute after attribute, positions and colours with interleaved bits.
    by_attribute: Option<Vec<usize>>,
}

impl NodeData<'_> {
    fn value(&self, slot: &Slot, i: usize) -> f64 {
        let at = match &self.by_attribute {
            Some(starts) => starts[slot.offset] + i * slot.size,
            None => i * self.slots.record + slot.offset,
        };
        slot.kind.read(&self.bytes[at..])
    }

    fn position(&self, i: usize) -> [i32; 3] {
        match &self.by_attribute {
            Some(starts) => {
                let at = starts[self.slots.position.offset] + i * 16;
                let (high, low) = (self.bytes.u64(at), self.bytes.u64(at + 8));
                [0, 1, 2].map(|a| (compact3(low >> a) | (compact3(high >> a) << 16)) as u32 as i32)
            }
            None => {
                let at = i * self.slots.record + self.slots.position.offset;
                [0, 4, 8].map(|o| self.bytes.i32(at + o))
            }
        }
    }

    fn rgb(&self, slot: &Slot, i: usize) -> [u16; 3] {
        match &self.by_attribute {
            Some(starts) => {
                let v = self.bytes.u64(starts[slot.offset] + i * 8);
                [0, 1, 2].map(|a| compact3(v >> a) as u16)
            }
            None => {
                let at = i * self.slots.record + slot.offset;
                [0, 2, 4].map(|o| self.bytes.u16(at + o))
            }
        }
    }
}

/// Collects every third bit: the inverse of PotreeConverter's Morton encoding.
#[inline]
fn compact3(mut v: u64) -> u64 {
    v &= 0x1249_2492_4924_9249;
    v = (v ^ (v >> 2)) & 0x10C3_0C30_C30C_30C3;
    v = (v ^ (v >> 4)) & 0x100F_00F0_0F00_F00F;
    v = (v ^ (v >> 8)) & 0x001F_0000_FF00_00FF;
    v = (v ^ (v >> 16)) & 0x001F_0000_0000_FFFF;
    (v ^ (v >> 32)) & 0x1F_FFFF
}

pub struct PotreeSource {
    info: CloudInfo,
    octree: PointFile,
    brotli: bool,
    scale: DVec3,
    offset: DVec3,
    slots: Slots,
    /// Sizes of all attributes in Brotli nodes, in file order: (offset in a plain record, bytes per point).
    packed_sizes: Vec<(usize, usize)>,
    wide_rgb: bool,
    tree: RwLock<Tree>,
}

impl PotreeSource {
    pub fn open(metadata: &Location) -> Result<Self> {
        let folder = metadata.folder();
        let text = PointFile::open(metadata)?.read_all()?;
        let text = String::from_utf8_lossy(&text);
        let m: Metadata = serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .with_context(|| format!("{metadata} is not a Potree 2.0 description"))?;
        ensure!(m.version.starts_with("2."), "Potree version {} is not supported, only 2.x", m.version);
        let encoding = m.encoding.as_deref().unwrap_or("DEFAULT").to_uppercase();
        ensure!(matches!(encoding.as_str(), "DEFAULT" | "UNCOMPRESSED" | "BROTLI"), "Encoding {encoding} is not supported");
        ensure!(m.scale.iter().all(|s| s.is_finite() && *s > 0.0), "The coordinate scale is damaged");

        let slots = Slots::new(&m.attributes)?;
        let (cube_min, cube_max) = (DVec3::from_array(m.bounding_box.min), DVec3::from_array(m.bounding_box.max));
        let root = Aabb::cube(cube_min, (cube_max - cube_min).max_element());
        ensure!(root.is_valid() && root.max_extent() > 0.0, "The bounding box is damaged");
        let position = m.attributes.iter().find(|a| a.name.eq_ignore_ascii_case("position"));
        let tight = position.filter(|a| a.min.len() >= 3 && a.max.len() >= 3).map(|a| {
            Aabb::new(DVec3::new(a.min[0], a.min[1], a.min[2]), DVec3::new(a.max[0], a.max[1], a.max[2]))
        });
        let bounds = tight.filter(|b| b.is_valid() && root.intersects(b)).unwrap_or(root);

        let hierarchy = PointFile::open(&metadata.sibling("hierarchy.bin"))?;
        let octree = PointFile::open(&metadata.sibling("octree.bin"))?;
        let tree = read_tree(&hierarchy.read_all()?, m.hierarchy.first_chunk_size)?;
        ensure!(tree.values().any(|e| e.point_count > 0), "This cloud contains no points.");

        let mut crs = Crs::from_text(&m.projection);
        if let (true, Some(folder)) = (crs.is_empty(), folder.path()) {
            crs = source_crs(folder, &m.name);
        }
        let find = |name: &str| m.attributes.iter().find(|a| a.name.eq_ignore_ascii_case(name));
        let classes = find("classification").filter(|a| a.histogram.iter().any(|n| *n > 0)).map(|a| {
            a.histogram.iter().take(256).enumerate().filter(|(_, n)| **n > 0).map(|(c, n)| (c as u8, *n)).collect()
        });
        // the largest colour value is in the metadata; if not, 16 bits are the rule for Potree 2
        let maybe_empty = find("rgb").is_some_and(|a| !a.max.is_empty() && a.max.iter().all(|v| *v == 0.0));
        let wide_rgb = find("rgb").is_none_or(|a| a.max.is_empty() || a.max.iter().any(|v| *v > 255.0));
        let info = CloudInfo {
            display_name: if m.name.trim().is_empty() { folder.name() } else { m.name.trim().to_string() },
            format_label: format!("Potree {} · {}", m.version, if encoding == "BROTLI" { "Brotli" } else { "plain" }),
            point_count: m.points,
            thinned: 1,
            bounds,
            root,
            root_spacing: if m.spacing > 0.0 { m.spacing } else { root.max_extent() / 128.0 },
            has_rgb: slots.rgb.is_some(),
            has_lines: slots.rgb.is_none() && slots.source_id.is_some(),
            has_intensity: slots.intensity.is_some(),
            has_class: slots.class.is_some(),
            has_returns: slots.returns.is_some(),
            crs,
            file_size: octree.len + hierarchy.len + text.len() as u64,
            classes,
            notes: Vec::new(),
            location: folder,
        };
        let mut packed_sizes = Vec::new();
        let mut at = 0;
        for a in &m.attributes {
            let packed = match a.name.to_lowercase().as_str() {
                "position" => 16,
                "rgb" => 8,
                _ => a.size,
            };
            packed_sizes.push((at, packed));
            at += a.size;
        }
        let mut source = Self {
            info,
            octree,
            brotli: encoding == "BROTLI",
            scale: DVec3::from_array(m.scale),
            offset: DVec3::from_array(m.offset),
            slots,
            packed_sizes,
            wide_rgb,
            tree: RwLock::new(tree),
        };
        // not every program writes the largest value, so the points have the last word
        if maybe_empty && source.slots.rgb.is_some() && !source.has_colours() {
            source.slots.rgb = None;
            (source.info.has_rgb, source.info.has_lines) = (false, source.slots.source_id.is_some());
            source.info.notes.push(NO_COLOURS.into());
        }
        Ok(source)
    }

    /// Looks at the first node with points. What can't be read says nothing about colours.
    fn has_colours(&self) -> bool {
        let first = self.tree().iter().filter(|(_, e)| e.point_count > 0).map(|(k, _)| *k).min();
        let Some((key, slot)) = first.zip(self.slots.rgb.as_ref()) else { return true };
        self.with_node(key, |d| (0..d.points).any(|i| d.rgb(slot, i) != [0; 3])).unwrap_or(true)
    }

    /// Reads and unpacks a node, and hands it to `f`.
    fn with_node<T>(&self, key: VoxelKey, f: impl FnOnce(NodeData) -> T) -> Result<T> {
        let e = self.tree().get(&key).copied().with_context(|| format!("The tree has no node {key:?}"))?;
        let points = e.point_count.max(0) as usize;
        let mut bytes = self.octree.read(e.offset, e.byte_size as u64).with_context(|| format!("Node {key:?}"))?;
        let mut by_attribute = None;
        if self.brotli {
            let per_point: usize = self.packed_sizes.iter().map(|s| s.1).sum();
            let wanted = per_point * points;
            let mut out = Vec::with_capacity(wanted.min(1 << 28));
            brotli::Decompressor::new(&bytes[..], 1 << 16)
                .take(wanted as u64)
                .read_to_end(&mut out)
                .with_context(|| format!("Node {key:?} cannot be decompressed"))?;
            ensure!(out.len() == wanted, "Node {key:?} is damaged ({} of {wanted} bytes)", out.len());
            // where each attribute starts, found by its offset in a plain record
            let mut starts = vec![0; self.slots.record + 1];
            let mut at = 0;
            for &(offset, size) in &self.packed_sizes {
                starts[offset] = at;
                at += size * points;
            }
            by_attribute = Some(starts);
            bytes = out;
        } else {
            ensure!(bytes.len() >= points * self.slots.record, "Node {key:?} is damaged");
        }
        Ok(f(NodeData { bytes: &bytes, slots: &self.slots, points, by_attribute }))
    }

    fn world(&self, raw: [i32; 3]) -> DVec3 {
        DVec3::new(raw[0] as f64, raw[1] as f64, raw[2] as f64) * self.scale + self.offset
    }

    fn attrs(&self, d: &NodeData, i: usize) -> Attrs {
        let s = &self.slots;
        let whole = |slot: &Option<Slot>| slot.as_ref().map_or(0.0, |s| d.value(s, i));
        let intensity = whole(&s.intensity).clamp(0.0, 65535.0) as u16;
        Attrs {
            rgb: match &s.rgb {
                Some(slot) => d.rgb(slot, i).map(|v| to_byte(v, self.wide_rgb)),
                None => {
                    let line = whole(&s.source_id) as u16;
                    [(line ^ line >> 8) as u8, angle_code(0.0), 0]
                }
            },
            class: whole(&s.class) as u8,
            intensity,
            return_number: whole(&s.return_number) as u8 & 15,
            returns: whole(&s.returns) as u8 & 15,
        }
    }
}

impl PointSource for PotreeSource {
    fn info(&self) -> &CloudInfo {
        &self.info
    }

    fn tree(&self) -> RwLockReadGuard<'_, Tree> {
        self.tree.read().unwrap_or_else(|e| e.into_inner())
    }

    fn decode(&self, key: VoxelKey) -> Result<Arc<DecodedNode>> {
        let cube = key.cube(&self.info.root);
        if self.tree().get(&key).is_none_or(|e| e.point_count <= 0) {
            return Ok(Arc::new(DecodedNode::empty(key, &cube)));
        }
        let raw: Vec<RawPoint> = self.with_node(key, |d| {
            (0..d.points).map(|i| RawPoint { pos: self.world(d.position(i)), attrs: self.attrs(&d, i) }).collect()
        })?;
        let spacing = self.info.root_spacing / (1u64 << key.level.clamp(0, 30)) as f64;
        Ok(Arc::new(DecodedNode::from_raw(key, &cube, self.slots.rgb.is_some(), spacing, &raw)))
    }

    fn details(&self, node: &DecodedNode, point: PackedPoint) -> Result<PointDetails> {
        self.with_node(node.key, |d| {
            let mut best = Closest::new(node.world(point));
            for i in 0..d.points {
                best.offer(self.world(d.position(i)), || self.attrs(&d, i) == attrs_of(point), || i);
            }
            let i = best.found()?;
            let s = &self.slots;
            let value = |slot: &Option<Slot>| slot.as_ref().map(|s| d.value(s, i));
            Some(PointDetails {
                pos: self.world(d.position(i)),
                intensity: value(&s.intensity),
                class: value(&s.class).map(|v| v as u8),
                return_number: value(&s.return_number).map(|v| v as u8),
                returns: value(&s.returns).map(|v| v as u8),
                rgb: s.rgb.as_ref().map(|slot| d.rgb(slot, i)),
                gps_time: value(&s.gps_time),
                source_id: value(&s.source_id).map(|v| v as u16),
                scan_angle: None,
                user_data: value(&s.user_data).map(|v| v as u8),
            })
        })?
        .context("The point is no longer in the file")
    }

    fn downloaded(&self) -> u64 {
        self.octree.downloaded()
    }
}

/// Reads `hierarchy.bin`: chunks of 22-byte records in breadth-first order. A record of type 2 points to another chunk.
fn read_tree(file: &[u8], first_chunk: u64) -> Result<Tree> {
    const PROXY: u8 = 2;
    let mut tree = Tree::default();
    let mut chunks = vec![(0u64, first_chunk, VoxelKey::ROOT)];
    let mut chunks_read = 0u64;
    while let Some((offset, size, top)) = chunks.pop() {
        chunks_read += 1;
        ensure!(chunks_read <= file.len() as u64 / 22 + 1, "hierarchy.bin is damaged (it points back to itself)");
        let end = offset.checked_add(size).filter(|&e| e <= file.len() as u64).context("hierarchy.bin ends too early")?;
        let data = &file[offset as usize..end as usize];
        let mut keys = vec![top];
        for (i, r) in data.chunks_exact(22).enumerate() {
            let Some(&key) = keys.get(i) else { break };
            let (kind, children) = (r[0], r[1]);
            let (points, at, bytes) = (r.u32(2), r.u64(6), r.u64(14));
            if kind == PROXY && i > 0 {
                chunks.push((at, bytes, key));
                continue;
            }
            // Some converter versions give a count to nodes without data, so the size decides. Nodes without points
            // stay in the tree: they lead to the ones below.
            let point_count = if bytes == 0 { 0 } else { points.min(i32::MAX as u32) as i32 };
            let byte_size = u32::try_from(bytes).context("hierarchy.bin is damaged (node too large)")?;
            tree.insert(key, HierarchyEntry { offset: at, byte_size, point_count });
            for c in 0..8u8 {
                if children & (1 << c) != 0 {
                    // Potree counts children with x as the highest bit
                    let own = ((c >> 2) & 1) | (c & 2) | ((c & 1) << 2);
                    let child = key.child(own as usize);
                    ensure!(child.is_valid(), "hierarchy.bin is damaged (too deep)");
                    keys.push(child);
                }
            }
        }
    }
    Ok(tree)
}

/// PotreeConverter doesn't store the coordinate system. The original file often lies next to the folder and has it.
fn source_crs(folder: &Path, name: &str) -> Crs {
    let Some(parent) = folder.parent() else { return Crs::default() };
    let own = Location::File(folder.to_path_buf()).name();
    let mut stems = vec![name.trim().to_string(), own.trim_end_matches("_potree").to_string()];
    stems.retain(|s| !s.is_empty() && !s.contains(['/', '\\']));
    for stem in &stems {
        for ext in ["", ".copc.laz", ".laz", ".las"] {
            let path = parent.join(format!("{stem}{ext}"));
            if !super::is_las_name(&path) || !path.is_file() {
                continue;
            }
            let read = || -> Result<Crs> {
                let f = PointFile::open_path(&path)?;
                Ok(Records::read(&f, &LasHeader::read(&f)?)?.crs)
            };
            if let Ok(crs) = read() {
                if !crs.is_empty() {
                    return crs;
                }
            }
        }
    }
    Crs::default()
}

#[cfg(test)]
mod tests {
    use super::super::synthetic::{self, Pt, ORIGIN};
    use super::super::{open as open_any, open_path as open, Progress};
    use super::*;
    use crate::octree::morton;
    use std::io::Write;

    /// Writes a Potree 2.0 folder with an empty root node and all points in its children.
    fn write_potree(dir: &Path, points: &[Pt], brotli: bool) {
        let _ = std::fs::remove_dir_all(dir);
        std::fs::create_dir_all(dir).unwrap();
        let mut nodes: Vec<Vec<&Pt>> = vec![Vec::new(); 8];
        let half = synthetic::SIZE * 0.5;
        for p in points {
            let b = |v: f64, o: f64| (v - o >= half) as usize;
            nodes[b(p.x, ORIGIN.x) << 2 | b(p.y, ORIGIN.y) << 1 | b(p.z, ORIGIN.z)].push(p);
        }
        let mut octree = Vec::new();
        let mut hierarchy = Vec::new();
        let mut rec = |kind: u8, mask: u8, n: usize, at: usize, size: usize| {
            hierarchy.extend_from_slice(&[kind, mask]);
            hierarchy.extend_from_slice(&(n as u32).to_le_bytes());
            hierarchy.extend_from_slice(&(at as u64).to_le_bytes());
            hierarchy.extend_from_slice(&(size as u64).to_le_bytes());
        };
        let mask = (0..8).filter(|&c| !nodes[c].is_empty()).fold(0u8, |m, c| m | 1 << c);
        rec(0, mask, 17, 0, 0); // a count without data, as some converter versions write it
        for n in nodes.iter().filter(|n| !n.is_empty()) {
            let raw = |p: &Pt| [p.x - ORIGIN.x, p.y - ORIGIN.y, p.z - ORIGIN.z].map(|v| (v * 1000.0).round() as u32);
            let mut plain = Vec::new();
            if brotli {
                for p in n {
                    let q = raw(p);
                    plain.extend_from_slice(&morton(q.map(|v| v >> 16)).to_le_bytes());
                    plain.extend_from_slice(&morton(q.map(|v| v & 0xFFFF)).to_le_bytes());
                }
                n.iter().for_each(|p| plain.extend_from_slice(&p.intensity.to_le_bytes()));
                n.iter().for_each(|p| plain.push(p.class));
                n.iter().for_each(|p| plain.extend_from_slice(&morton(p.rgb.map(|v| (v as u32) << 8)).to_le_bytes()));
                let mut packed = Vec::new();
                brotli::CompressorWriter::new(&mut packed, 4096, 4, 22).write_all(&plain).unwrap();
                plain = packed;
            } else {
                for p in n {
                    raw(p).iter().for_each(|v| plain.extend_from_slice(&v.to_le_bytes()));
                    plain.extend_from_slice(&p.intensity.to_le_bytes());
                    plain.push(p.class);
                    p.rgb.iter().for_each(|&v| plain.extend_from_slice(&((v as u16) << 8).to_le_bytes()));
                }
            }
            rec(1, 0, n.len(), octree.len(), plain.len());
            octree.extend_from_slice(&plain);
        }
        let meta = serde_json::json!({
            "version": "2.0", "name": "test", "points": points.len(), "projection": "EPSG:32640",
            "encoding": if brotli { "BROTLI" } else { "DEFAULT" },
            "scale": [0.001, 0.001, 0.001], "offset": ORIGIN.to_array(), "spacing": 2.0,
            "boundingBox": { "min": ORIGIN.to_array(), "max": (ORIGIN + DVec3::splat(synthetic::SIZE)).to_array() },
            "hierarchy": { "firstChunkSize": hierarchy.len(), "stepSize": 4, "depth": 1 },
            "attributes": [
                { "name": "position", "size": 12, "type": "int32" },
                { "name": "intensity", "size": 2, "type": "uint16" },
                { "name": "classification", "size": 1, "type": "uint8", "histogram": [0, 0, 5, 0, 0, 0, 7] },
                { "name": "rgb", "size": 6, "type": "uint16", "max": [65280, 65280, 65280] }
            ]
        });
        std::fs::write(dir.join("metadata.json"), meta.to_string()).unwrap();
        std::fs::write(dir.join("hierarchy.bin"), &hierarchy).unwrap();
        std::fs::write(dir.join("octree.bin"), &octree).unwrap();
    }

    #[test]
    fn reads_plain_and_brotli_below_an_empty_root() {
        let points = synthetic::scene(20_000);
        for brotli in [false, true] {
            let dir = std::env::temp_dir().join(format!("pcv_potree_{brotli}"));
            write_potree(&dir, &points, brotli);
            // the folder, or any file in it
            let src = open(&dir.join("octree.bin"), &Progress::default()).unwrap();
            assert_eq!(src.info().crs.epsg.as_deref(), Some("32640"));
            assert_eq!(src.info().classes, Some(vec![(2, 5), (6, 7)]));
            assert_eq!(src.tree()[&VoxelKey::ROOT].point_count, 0);
            let mut n = 0;
            for key in src.tree().keys() {
                let node = src.decode(*key).unwrap();
                assert!(node.aligned, "{key:?}");
                n += node.points.len();
                for p in node.points.iter().step_by(500) {
                    let d = src.details(&node, *p).unwrap();
                    let q = points.iter().find(|q| (DVec3::new(q.x, q.y, q.z) - d.pos).length() < 1e-6).expect("point");
                    assert_eq!((q.class, q.intensity, q.rgb), (p.class(), p.intensity(), p.rgb()));
                }
            }
            assert_eq!(n, 20_000);
            // Windows keeps a folder while its files are open
            drop(src);
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn reads_from_a_web_server() {
        let points = synthetic::scene(6_000);
        let dir = std::env::temp_dir().join("pcv_potree_web");
        write_potree(&dir.join("site"), &points, false);
        let (base, requests) = super::super::http::tests::serve(dir.clone(), true, 0);
        for address in ["/site", "/site/", "/site/metadata.json", "/site/octree.bin?key=7"] {
            let src = open_any(&Location::parse(&format!("{base}{address}")), &Progress::default()).unwrap();
            assert_eq!(src.tree().keys().map(|k| src.decode(*k).unwrap().points.len()).sum::<usize>(), 6_000);
            assert!(src.downloaded() > 0 && src.info().location.name() == "site", "{:?}", src.info().location);
        }
        assert!(requests.load(std::sync::atomic::Ordering::Relaxed) < 60);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn explains_what_is_wrong_with_a_folder() {
        let dir = std::env::temp_dir().join("pcv_potree_bad");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let message = |d: &Path| open(d, &Progress::default()).err().unwrap().to_string();
        assert!(message(&dir).contains("no point clouds"));
        std::fs::write(dir.join("cloud.js"), "{}").unwrap();
        assert!(message(&dir).contains("Potree 1"));
        std::fs::write(dir.join("metadata.json"), "{}").unwrap();
        std::fs::write(dir.join("octree.bin"), "").unwrap();
        assert!(message(&dir).contains("hierarchy.bin is missing"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
