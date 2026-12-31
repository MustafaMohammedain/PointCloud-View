//! Point cloud files. Every format is offered to the viewer as one octree.

pub mod ascii;
pub mod copc;
pub mod cost;
pub mod crs;
pub mod e57;
pub mod file;
pub mod http;
pub mod las;
pub mod location;
pub mod many;
pub mod memory;
pub mod pcd;
pub mod plain_las;
pub mod ply;
pub mod potree;
mod records;
#[cfg(test)]
pub mod synthetic;

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLockReadGuard};

use anyhow::{bail, ensure, Result};
use glam::DVec3;

use crate::octree::{Aabb, DecodedNode, HierarchyEntry, NodeMap, VoxelKey};
use crate::packed::PackedPoint;
use crs::Crs;
use file::PointFile;
use location::Location;

/// What is known about a cloud before its points are read.
#[derive(Clone, Debug)]
pub struct CloudInfo {
    /// The file, or the folder of a Potree cloud.
    pub location: Location,
    pub display_name: String,
    pub format_label: String,
    pub point_count: u64,
    /// Only one of this many points was loaded, because the file is larger than the memory allows.
    pub thinned: u32,
    /// Box around the points.
    pub bounds: Aabb,
    /// Cube of the octree's root node.
    pub root: Aabb,
    /// Distance between points in the root node; it halves with every level.
    pub root_spacing: f64,
    pub has_rgb: bool,
    /// The number of the flight line and the scan angle take the place of the colours in its points.
    pub has_lines: bool,
    pub has_intensity: bool,
    pub has_class: bool,
    pub has_returns: bool,
    pub crs: Crs,
    pub file_size: u64,
    /// Points per class of the whole cloud, when the format says so.
    pub classes: Option<Vec<(u8, u64)>>,
    /// Things the user should know, such as a file that ends too early.
    pub notes: Vec<String>,
}

/// All attributes of one point, as stored in the file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PointDetails {
    pub pos: DVec3,
    /// Whole numbers in LAS files, any scale in others.
    pub intensity: Option<f64>,
    pub class: Option<u8>,
    pub return_number: Option<u8>,
    pub returns: Option<u8>,
    pub rgb: Option<[u16; 3]>,
    pub gps_time: Option<f64>,
    pub source_id: Option<u16>,
    pub scan_angle: Option<f64>,
    pub user_data: Option<u8>,
}

pub type Tree = NodeMap<HierarchyEntry>;

/// The distance between the points of the coarsest level. If what the file says can't be right, it is what most programs
/// use: with a wrong one, the cloud would never get finer, or all of it would be read at once.
fn spacing_of(stated: f64, root: &Aabb) -> f64 {
    let size = root.max_extent();
    if (size / 4096.0..=size / 4.0).contains(&stated) { stated } else { size / 128.0 }
}

/// An octree of points, read from a file or built in memory.
pub trait PointSource: Send + Sync {
    fn info(&self) -> &CloudInfo;

    /// The part of the tree that is known. COPC reads the rest when it is needed, see `load_page`.
    fn tree(&self) -> RwLockReadGuard<'_, Tree>;

    /// Reads the part of the tree that starts at `key`.
    fn load_page(&self, _key: VoxelKey) -> Result<()> {
        Ok(())
    }

    /// Reads a node's points. Safe to call from many threads at once.
    fn decode(&self, key: VoxelKey) -> Result<Arc<DecodedNode>>;

    /// True if `decode` only hands out what is in memory already.
    fn in_memory(&self) -> bool {
        false
    }

    /// Looks up a picked point in the file again, for its exact coordinates and all attributes.
    fn details(&self, node: &DecodedNode, point: PackedPoint) -> Result<PointDetails>;

    fn max_level(&self) -> i32 {
        self.tree().keys().map(|k| k.level).max().unwrap_or(0)
    }

    /// Factor and start value that turn stored intensities into those of the file.
    fn intensity_scale(&self) -> (f64, f64) {
        (1.0, 0.0)
    }

    /// How much was read so far, from a drive or a server.
    fn bytes_read(&self) -> u64 {
        0
    }
}

/// For files with room for colours that nobody has filled in. All points would be black.
pub const NO_COLOURS: &str = "The colours in this file are empty, so it is shown without them.";

/// Progress of a load that takes a while, and the way to stop it.
#[derive(Default)]
pub struct Progress {
    done: AtomicU64,
    total: AtomicU64,
    cancelled: AtomicBool,
    stage: Mutex<&'static str>,
    /// Only one of so many points is wanted, because there are many clouds to share the memory. 0 stands for 1.
    thin: AtomicU32,
}

impl Progress {
    pub fn start(&self, stage: &'static str, total: u64) {
        *self.stage.lock().unwrap_or_else(|e| e.into_inner()) = stage;
        self.done.store(0, Ordering::Relaxed);
        self.total.store(total, Ordering::Relaxed);
    }

    /// Adds to the progress; fails when the user has cancelled.
    pub fn add(&self, n: u64) -> Result<()> {
        self.done.fetch_add(n, Ordering::Relaxed);
        self.check()
    }

    pub fn check(&self) -> Result<()> {
        if self.cancelled.load(Ordering::Relaxed) {
            bail!("Cancelled");
        }
        Ok(())
    }

    pub fn thin_out(&self, one_of: u32) {
        self.thin.store(one_of, Ordering::Relaxed);
    }

    pub fn thinning(&self) -> u32 {
        self.thin.load(Ordering::Relaxed).max(1)
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    /// (what is being done, share from 0 to 1 if known)
    pub fn state(&self) -> (&'static str, Option<f32>) {
        let total = self.total.load(Ordering::Relaxed);
        let share = (total > 0).then(|| (self.done.load(Ordering::Relaxed) as f64 / total as f64).min(1.0) as f32);
        (*self.stage.lock().unwrap_or_else(|e| e.into_inner()), share)
    }
}

/// Name endings of the files this program opens, for file dialogs and messages.
pub const EXTENSIONS: [&str; 14] =
    ["las", "laz", "e57", "ply", "pcd", "pts", "ptx", "xyz", "txt", "csv", "asc", "xyzrgb", "json", "vpc"];

/// Opens a point cloud: a file, a Potree 2.0 folder, or the web address of one of them.
pub fn open(location: &Location, progress: &Progress) -> Result<Arc<dyn PointSource>> {
    if let Some(path) = location.path() {
        ensure!(path.exists(), "{} does not exist", path.display());
        if let Some(meta) = potree::find_metadata(path)? {
            return Ok(Arc::new(potree::PotreeSource::open(&Location::File(meta))?));
        }
        if path.is_dir() {
            // a folder that merely contains one point cloud is an easy guess
            return match many::expand(location, progress)?.as_slice() {
                [one] => open(&one.location, progress),
                _ => bail!("This folder has several point clouds. Open one of them."),
            };
        }
    } else if let Some(meta) = potree::metadata_address(location) {
        return Ok(Arc::new(potree::PotreeSource::open(&meta)?));
    }

    let file = PointFile::open(location)?;
    let start = file.read(0, file.len.min(16))?;
    if start.starts_with(b"LASF") {
        let header = las::LasHeader::read(&file)?;
        let records = las::Records::read(&file, &header)?;
        if records.copc_info.is_some() && header.compressed {
            return Ok(Arc::new(copc::CopcSource::open(file, header, records)?));
        }
        return Ok(Arc::new(plain_las::open(file, header, records, progress, None)?));
    }
    ensure!(file.len > 0, "This file is empty.");
    let name = location.name().to_ascii_lowercase();
    let ending = name.rsplit_once('.').map_or("", |(_, e)| e);
    let source = if start.starts_with(b"ply") {
        ply::open(file, progress)?
    } else if start.starts_with(b"ASTM-E57") {
        e57::open(file, progress)?
    } else if ending == "pcd" {
        pcd::open(file, progress)?
    } else if matches!(ending, "pts" | "ptx" | "xyz" | "txt" | "csv" | "asc" | "xyzrgb") {
        ascii::open(file, progress)?
    } else if matches!(ending, "las" | "laz") {
        bail!("This is not a LAS or LAZ file (no LASF signature)")
    } else if matches!(ending, "ply" | "e57") {
        bail!("This is not a valid {} file", ending.to_ascii_uppercase())
    } else {
        bail!("This kind of file is not supported. Supported are COPC, LAS, LAZ, Potree 2.0, E57, PLY, PCD, PTS, PTX, XYZ, TXT, CSV and ASC.")
    };
    Ok(Arc::new(source))
}

#[cfg(test)]
pub fn open_path(path: &Path, progress: &Progress) -> Result<Arc<dyn PointSource>> {
    open(&Location::File(path.to_path_buf()), progress)
}

pub fn is_las_name(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("las") || e.eq_ignore_ascii_case("laz"))
}

/// Coordinate system from a `.prj` file with the same name, for formats that can't store one.
pub(crate) fn crs_beside(location: &Location) -> Crs {
    let Some(path) = location.path() else { return Crs::default() };
    let read = |ending: &str| std::fs::read_to_string(path.with_extension(ending)).ok();
    match read("prj").or_else(|| read("PRJ")) {
        Some(text) if text.len() < 100_000 => Crs::from_text(text.trim()),
        _ => Crs::default(),
    }
}

/// Finds a picked point again: the nearest record, and of equally near ones the one with the same attributes.
pub(crate) struct Closest<T> {
    at: DVec3,
    best: Option<(f64, bool, T)>,
}

impl<T> Closest<T> {
    pub fn new(at: DVec3) -> Self {
        Self { at, best: None }
    }

    pub fn offer(&mut self, pos: DVec3, same: impl FnOnce() -> bool, item: impl FnOnce() -> T) {
        let d = (pos - self.at).length_squared();
        match &self.best {
            Some((b, _, _)) if d > *b => {}
            Some((b, true, _)) if d == *b => {}
            Some((b, false, _)) if d == *b => {
                if same() {
                    self.best = Some((d, true, item()));
                }
            }
            _ => self.best = Some((d, same(), item())),
        }
    }

    pub fn found(self) -> Option<T> {
        self.best.map(|b| b.2)
    }
}
