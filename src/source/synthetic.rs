//! Writes small COPC, LAS and Potree files for the tests.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

use anyhow::Result;
use glam::DVec3;
use laz::record::{LayeredPointRecordCompressor, RecordCompressor};
use laz::LazVlrBuilder;

use crate::octree::VoxelKey;

pub const ORIGIN: DVec3 = DVec3::new(640_000.0, 2_600_000.0, 10.0);
pub const SIZE: f64 = 256.0;
const SCALE: f64 = 0.001;
const RECORD: usize = 36;

#[derive(Copy, Clone)]
pub struct Pt {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub intensity: u16,
    pub class: u8,
    pub rgb: [u8; 3],
}

/// Repeatable random numbers.
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> f64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Rolling ground (class 2) with a block building (class 6) in the middle.
pub fn scene(n: usize) -> Vec<Pt> {
    let mut r = Rng(0xC09C_2026);
    (0..n)
        .map(|i| {
            let (x, y) = (r.next() * SIZE * 0.999, r.next() * SIZE * 0.999);
            let building = (96.0..160.0).contains(&x) && (96.0..160.0).contains(&y);
            let z = if building { 50.0 } else { 20.0 + 6.0 * (x / 40.0).sin() * (y / 50.0).cos() };
            Pt {
                x: ORIGIN.x + (x * 1000.0).round() / 1000.0,
                y: ORIGIN.y + (y * 1000.0).round() / 1000.0,
                z: ORIGIN.z + (z * 1000.0).round() / 1000.0,
                intensity: (i % 2000) as u16,
                class: if building { 6 } else { 2 },
                rgb: if building { [200, 60, 50] } else { [(x / 2.0) as u8, 140, 90] },
            }
        })
        .collect()
}

fn record(p: &Pt) -> [u8; RECORD] {
    let mut r = [0u8; RECORD];
    for (a, (v, o)) in [(p.x, ORIGIN.x), (p.y, ORIGIN.y), (p.z, ORIGIN.z)].into_iter().enumerate() {
        r[a * 4..a * 4 + 4].copy_from_slice(&(((v - o) / SCALE).round() as i32).to_le_bytes());
    }
    r[12..14].copy_from_slice(&p.intensity.to_le_bytes());
    r[14] = 0x21; // first of two returns
    r[16] = p.class;
    r[22..30].copy_from_slice(&(p.x - ORIGIN.x).to_le_bytes());
    for c in 0..3 {
        r[30 + c * 2..32 + c * 2].copy_from_slice(&((p.rgb[c] as u16) << 8).to_le_bytes());
    }
    r
}

/// LAS 1.4 header for point format 7.
pub fn header(points: &[Pt], data_offset: u32, vlrs: u32, compressed: bool) -> Vec<u8> {
    let mut h = vec![0u8; 375];
    h[0..4].copy_from_slice(b"LASF");
    h[24] = 1;
    h[25] = 4;
    h[94..96].copy_from_slice(&375u16.to_le_bytes());
    h[96..100].copy_from_slice(&data_offset.to_le_bytes());
    h[100..104].copy_from_slice(&vlrs.to_le_bytes());
    h[104] = 7 | if compressed { 0x80 } else { 0 };
    h[105..107].copy_from_slice(&(RECORD as u16).to_le_bytes());
    let mut at = 131;
    let mut put = |v: f64| {
        h[at..at + 8].copy_from_slice(&v.to_le_bytes());
        at += 8;
    };
    (0..3).for_each(|_| put(SCALE));
    (0..3).for_each(|a| put(ORIGIN[a]));
    for a in 0..3 {
        let v = |p: &Pt| [p.x, p.y, p.z][a];
        put(points.iter().map(v).fold(f64::MIN, f64::max));
        put(points.iter().map(v).fold(f64::MAX, f64::min));
    }
    h[247..255].copy_from_slice(&(points.len() as u64).to_le_bytes());
    h
}

pub fn write_las(path: &Path, points: &[Pt]) -> Result<()> {
    let mut out = header(points, 375, 0, false);
    points.iter().for_each(|p| out.extend_from_slice(&record(p)));
    Ok(std::fs::write(path, out)?)
}

fn vlr(user: &str, id: u16, data: &[u8]) -> Vec<u8> {
    let mut v = vec![0u8; 54];
    v[2..2 + user.len()].copy_from_slice(user.as_bytes());
    v[18..20].copy_from_slice(&id.to_le_bytes());
    v[20..22].copy_from_slice(&(data.len() as u16).to_le_bytes());
    v.extend_from_slice(data);
    v
}

/// Writes a COPC file with four levels. Node (3, x, y, z) and everything below (2, ...) with odd x come in deferred
/// pages, as real writers do it. Returns the points.
pub fn write_copc(path: &Path, n: usize) -> Result<Vec<Pt>> {
    let points = scene(n);
    write_copc_points(path, &points, |i| if i % 32 == 0 { 0 } else if i % 8 == 0 { 1 } else if i % 2 == 0 { 2 } else { 3 })?;
    Ok(points)
}

/// The same with a free choice of the level each point goes to.
pub fn write_copc_points(path: &Path, points: &[Pt], level: impl Fn(usize) -> i32) -> Result<()> {
    let mut nodes: BTreeMap<VoxelKey, Vec<&Pt>> = BTreeMap::new();
    for (i, p) in points.iter().enumerate() {
        let level = level(i);
        let cell = SIZE / (1 << level) as f64;
        let c = |v: f64, o: f64| (((v - o) / cell) as i32).clamp(0, (1 << level) - 1);
        let key = VoxelKey { level, x: c(p.x, ORIGIN.x), y: c(p.y, ORIGIN.y), z: c(p.z, ORIGIN.z) };
        nodes.entry(key).or_default().push(p);
    }
    let laz = LazVlrBuilder::default().with_point_format(7, 0)?.with_variable_chunk_size().build();
    let mut laz_bytes = Vec::new();
    laz.write_to(&mut laz_bytes)?;
    let data_offset = 375 + 54 + 160 + 54 + laz_bytes.len();

    let entry = |k: &VoxelKey, offset: u64, size: usize, count: i32| {
        let mut e: Vec<u8> = [k.level, k.x, k.y, k.z].map(i32::to_le_bytes).concat();
        e.extend_from_slice(&offset.to_le_bytes());
        e.extend_from_slice(&(size as i32).to_le_bytes());
        e.extend_from_slice(&count.to_le_bytes());
        e
    };
    // Chunks start behind the 8 bytes that point to the chunk table.
    let mut data = vec![0u8; 8];
    let mut found = BTreeMap::new();
    for (k, pts) in &nodes {
        let mut blob = Vec::new();
        {
            let mut c = LayeredPointRecordCompressor::new(&mut blob);
            c.set_fields_from(laz.items())?;
            for p in pts {
                c.compress_next(&record(p))?;
            }
            c.done()?;
        }
        found.insert(*k, ((data_offset + data.len()) as u64, blob.len(), pts.len() as i32));
        data.extend_from_slice(&blob);
    }
    // Every parent has an entry, without points if it has none of its own.
    for k in nodes.keys() {
        let mut up = k.parent();
        while let Some(p) = up {
            found.entry(p).or_insert((0, 0, 0));
            up = p.parent();
        }
    }
    let deferred = |k: &VoxelKey| {
        let mut top = *k;
        while top.level > 2 {
            top = top.parent().unwrap();
        }
        (k.level >= 2 && top.x % 2 == 1).then_some(top)
    };
    let mut pages: BTreeMap<VoxelKey, Vec<u8>> = BTreeMap::new();
    let mut root_page = Vec::new();
    for (k, &(offset, size, count)) in &found {
        let e = entry(k, offset, size, count);
        match deferred(k) {
            Some(top) => pages.entry(top).or_default().extend_from_slice(&e),
            None => root_page.extend_from_slice(&e),
        }
    }
    for (top, page) in &pages {
        root_page.extend_from_slice(&entry(top, (data_offset + data.len()) as u64, page.len(), -1));
        data.extend_from_slice(page);
    }
    let root_at = (data_offset + data.len()) as u64;
    data.extend_from_slice(&root_page);

    let mut info = vec![0u8; 160];
    let half = SIZE * 0.5;
    let values = [ORIGIN.x + half, ORIGIN.y + half, ORIGIN.z + half, half, SIZE / 128.0];
    values.iter().enumerate().for_each(|(i, v)| info[i * 8..i * 8 + 8].copy_from_slice(&v.to_le_bytes()));
    info[40..48].copy_from_slice(&root_at.to_le_bytes());
    info[48..56].copy_from_slice(&(root_page.len() as u64).to_le_bytes());

    let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
    f.write_all(&header(points, data_offset as u32, 2, true))?;
    f.write_all(&vlr("copc", 1, &info))?;
    f.write_all(&vlr("laszip encoded", 22204, &laz_bytes))?;
    f.write_all(&data)?;
    f.flush()?;
    Ok(())
}
