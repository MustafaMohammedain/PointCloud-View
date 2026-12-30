//! Plain LAS and LAZ files. They have no octree, so all points are read and an octree is built in memory.

use std::io::BufReader;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use anyhow::{bail, ensure, Context, Result};
use laz::laszip::ChunkTable;
use laz::{LasZipDecompressor, LazVlr};
use rayon::prelude::*;

use super::file::PointFile;
use super::las::{decompress, viewer_fields, LasHeader, Layout, Records};
use super::memory::{affordable_points, chosen, kept, merge, Coords, Limits, MemorySource, Origin, Rec, NO_LIMITS};
use super::Progress;
use crate::packed::Attrs;
use crate::text;

/// Memory needed per point while the octree is built (16 finally).
const BUILD_BYTES: u64 = 60;
/// Points read as one piece from an uncompressed file.
const LAS_PIECE: u64 = 100_000;

/// A piece of the file that can be read on its own.
struct Piece {
    offset: u64,
    bytes: u64,
    first: u64,
    count: u64,
}

/// `limit`: at most this many points, or as many as the free memory allows.
pub fn open(
    file: PointFile,
    header: LasHeader,
    records: Records,
    progress: &Progress,
    limit: Option<u64>,
) -> Result<MemorySource> {
    let mut notes = Vec::new();
    ensure!(header.data_offset < file.len || header.point_count > 0, "This file contains no points.");
    let mut count = header.point_count;
    let mut source = Reader { file: &file, header: &header, layout: header.layout(), laz: None };
    let mut pieces = Vec::new();
    if header.compressed {
        ensure!(count > 0, "This file contains no points.");
        let laz = records.laz.as_ref().context("The LAZ settings are missing in this file")?;
        ensure!(laz.items_size() as usize == header.record_len, "The LAZ settings don't fit the point records");
        source.laz = Some(laz);
        pieces = source.laz_pieces(laz, count).unwrap_or_default();
    } else {
        let end = if header.evlr_offset > header.data_offset { header.evlr_offset.min(file.len) } else { file.len };
        let present = end.saturating_sub(header.data_offset) / header.record_len as u64;
        if count == 0 && present > 0 {
            notes.push(format!("The header says 0 points, but the file has {}.", text::count(present)));
            count = present;
        } else if present < count {
            notes.push(format!(
                "The file ends too early: {} of {} points are there.",
                text::count(present), text::count(count)
            ));
            count = present;
        }
        ensure!(count > 0, "This file contains no points.");
        pieces.extend((0..count.div_ceil(LAS_PIECE)).map(|i| {
            let first = i * LAS_PIECE;
            let n = LAS_PIECE.min(count - first);
            let size = header.record_len as u64;
            Piece { offset: header.data_offset + first * size, bytes: n * size, first, count: n }
        }));
    }

    let affordable = limit.unwrap_or_else(|| affordable_points(BUILD_BYTES));
    let thin = (count.div_ceil(affordable.max(1)) as u32).max(progress.thinning());

    progress.start("Reading points", count);
    let wide = AtomicBool::new(source.has_wide_colours(&pieces));
    let (recs, bounds) = loop {
        let assumed = wide.load(Ordering::Relaxed);
        let read = if pieces.is_empty() {
            source.read_in_sequence(count, thin, &wide, progress, &mut notes)?
        } else {
            source.read_in_parallel(&pieces, count, thin, &wide, progress, &mut notes)?
        };
        // 16-bit colours turned up later than in the first look: once more, with the right scale
        if assumed == wide.load(Ordering::Relaxed) {
            break read;
        }
        notes.clear();
        progress.start("Reading points", count);
    };
    ensure!(!recs.is_empty(), "No points could be read from this file.");
    let kind = if header.compressed { "LAZ" } else { "LAS" };
    let from = Origin {
        format_label: format!("{kind} {}.{} · format {}", header.version.0, header.version.1, header.format),
        count,
        thinned: thin,
        has_rgb: source.layout.rgb.is_some(),
        has_lines: source.layout.rgb.is_none(),
        has_intensity: true,
        has_class: true,
        crs: records.crs,
        file_size: file.len,
        location: file.location.clone(),
        notes,
    };
    MemorySource::build(recs, Coords { scale: header.scale, offset: header.offset }, bounds, from, progress)
}

struct Reader<'a> {
    file: &'a PointFile,
    header: &'a LasHeader,
    layout: Layout,
    laz: Option<&'a LazVlr>,
}

impl Reader<'_> {
    /// The LAZ chunks. `None` if the chunk table is missing or doesn't fit; then the file is read from front to back.
    fn laz_pieces(&self, laz: &LazVlr, count: u64) -> Option<Vec<Piece>> {
        let mut r = BufReader::new(self.file.reader(self.header.data_offset));
        let table = ChunkTable::read_from(&mut r, laz).ok()?;
        let mut offset = self.header.data_offset + 8;
        let mut first = 0u64;
        let mut out = Vec::with_capacity(table.len());
        for e in &table {
            if first >= count {
                break;
            }
            let n = e.point_count.min(count - first);
            let end = offset.checked_add(e.byte_count)?;
            if n == 0 || end > self.file.len {
                return None;
            }
            out.push(Piece { offset, bytes: e.byte_count, first, count: n });
            offset = end;
            first += n;
        }
        (first == count).then_some(out)
    }

    fn piece(&self, p: &Piece, each: &mut dyn FnMut(&[u8])) -> Result<()> {
        let data = self.file.read(p.offset, p.bytes)?;
        match self.laz {
            Some(laz) => decompress(laz, data, p.count as usize, viewer_fields(&self.layout), each),
            None => {
                data.chunks_exact(self.header.record_len).for_each(each);
                Ok(())
            }
        }
    }

    /// A look at a few pieces across the file: are the colours 16-bit, or 0 to 255 in 16-bit fields?
    fn has_wide_colours(&self, pieces: &[Piece]) -> bool {
        let n = pieces.len();
        self.layout.rgb.is_some()
            && n > 0
            && [0, n / 3, n * 2 / 3].par_iter().any(|&i| {
                let mut wide = false;
                let _ = self.piece(&pieces[i], &mut |r| wide |= self.layout.rgb16(r).is_some_and(|c| c.iter().any(|&v| v > 255)));
                wide
            })
    }

    fn read_in_parallel(
        &self,
        pieces: &[Piece],
        count: u64,
        thin: u32,
        wide: &AtomicBool,
        progress: &Progress,
        notes: &mut Vec<String>,
    ) -> Result<(Vec<Rec>, Limits)> {
        let empty = Rec { raw: [0; 3], attrs: Attrs::default() };
        let mut recs = vec![empty; count.div_ceil(thin as u64) as usize];
        // every piece gets its own part of the result to write to
        let mut parts = Vec::with_capacity(pieces.len());
        let mut rest = recs.as_mut_slice();
        for p in pieces {
            let n = kept(p.first + p.count, thin) - kept(p.first, thin);
            let (part, tail) = rest.split_at_mut(n as usize);
            parts.push((p, part));
            rest = tail;
        }
        let is_wide = wide.load(Ordering::Relaxed);
        let failed = Mutex::new((0u64, None::<anyhow::Error>));
        let done: Vec<(Limits, usize)> = parts
            .into_par_iter()
            .map(|(p, part)| -> Result<(Limits, usize)> {
                progress.check()?;
                let mut c = Collector::new(self, p.first, thin, is_wide, part);
                let result = self.piece(p, &mut |r| c.take(r));
                if c.found_wide {
                    wide.store(true, Ordering::Relaxed);
                }
                let out = (c.limits, c.used);
                if let Err(e) = result {
                    let mut f = failed.lock().unwrap_or_else(|e| e.into_inner());
                    f.0 += p.count - (c.index - p.first);
                    f.1.get_or_insert(e);
                }
                progress.add(p.count)?;
                Ok(out)
            })
            .collect::<Result<_>>()?;

        // parts that could not be read leave gaps; close them
        let mut limits = NO_LIMITS;
        let (mut from, mut to) = (0, 0);
        for (p, (l, used)) in pieces.iter().zip(&done) {
            limits = merge(limits, *l);
            if from != to {
                recs.copy_within(from..from + used, to);
            }
            to += used;
            from += (kept(p.first + p.count, thin) - kept(p.first, thin)) as usize;
        }
        recs.truncate(to);
        if let (lost, Some(e)) = failed.into_inner().unwrap_or_else(|e| e.into_inner()) {
            if recs.is_empty() {
                return Err(e);
            }
            notes.push(format!("{} of {} points are damaged and were left out.", text::count(lost), text::count(count)));
        }
        Ok((recs, limits))
    }

    /// For LAZ files without a usable chunk table.
    fn read_in_sequence(
        &self,
        count: u64,
        thin: u32,
        wide: &AtomicBool,
        progress: &Progress,
        notes: &mut Vec<String>,
    ) -> Result<(Vec<Rec>, Limits)> {
        let laz = self.laz.context("No points could be read from this file.")?;
        let r = BufReader::with_capacity(1 << 20, self.file.reader(self.header.data_offset));
        let mut d = LasZipDecompressor::new(r, laz.clone()).context("The LAZ data cannot be read")?;
        let mut recs: Vec<Rec> = Vec::new();
        let mut limits = NO_LIMITS;
        let mut rec = vec![0u8; self.header.record_len];
        let is_wide = wide.load(Ordering::Relaxed);
        for i in 0..count {
            if let Err(e) = d.decompress_one(&mut rec) {
                if recs.is_empty() {
                    bail!("The LAZ data cannot be read: {e}");
                }
                notes.push(format!(
                    "The file ends too early: {} of {} points could be read.",
                    text::count(i), text::count(count)
                ));
                break;
            }
            let raw = self.layout.xyz(&rec);
            limits = merge(limits, (raw, raw));
            if !is_wide && self.layout.rgb16(&rec).is_some_and(|c| c.iter().any(|&v| v > 255)) {
                wide.store(true, Ordering::Relaxed);
            }
            if chosen(i, thin) {
                recs.push(Rec { raw, attrs: self.layout.attrs(&rec, is_wide) });
            }
            if i % 65_536 == 0 {
                progress.add(65_536)?;
            }
        }
        Ok((recs, limits))
    }
}

/// Takes the points of one piece: all of them for the limits, one of `thin` for the result.
struct Collector<'a> {
    reader: &'a Reader<'a>,
    index: u64,
    thin: u32,
    wide: bool,
    found_wide: bool,
    limits: Limits,
    out: &'a mut [Rec],
    used: usize,
}

impl<'a> Collector<'a> {
    fn new(reader: &'a Reader<'a>, first: u64, thin: u32, wide: bool, out: &'a mut [Rec]) -> Self {
        Self { reader, index: first, thin, wide, found_wide: false, limits: NO_LIMITS, out, used: 0 }
    }

    #[inline]
    fn take(&mut self, rec: &[u8]) {
        let layout = &self.reader.layout;
        let raw = layout.xyz(rec);
        for a in 0..3 {
            self.limits.0[a] = self.limits.0[a].min(raw[a]);
            self.limits.1[a] = self.limits.1[a].max(raw[a]);
        }
        if !self.wide && layout.rgb16(rec).is_some_and(|c| c.iter().any(|&v| v > 255)) {
            self.found_wide = true;
        }
        if chosen(self.index, self.thin) {
            if let Some(slot) = self.out.get_mut(self.used) {
                *slot = Rec { raw, attrs: layout.attrs(rec, self.wide) };
                self.used += 1;
            }
        }
        self.index += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::super::synthetic::{self, Pt, ORIGIN};
    use super::super::{open_path, Progress};
    use super::*;
    use crate::octree::VoxelKey;
    use crate::source::PointSource;
    use glam::DVec3;

    fn temp(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(name)
    }

    /// Every point has to be in the tree once, at its exact position, below parents that exist.
    fn check(src: &dyn PointSource, points: &[Pt]) {
        let mut found: Vec<[i64; 3]> = Vec::new();
        let mm = |p: DVec3| [0, 1, 2].map(|a| ((p[a] - ORIGIN[a]) * 1000.0).round() as i64);
        for (k, e) in src.tree().iter() {
            let n = src.decode(*k).unwrap();
            assert_eq!(n.points.len() as i32, e.point_count);
            assert!(k.parent().is_none_or(|p| src.tree().contains_key(&p)));
            let cube = k.cube(&src.info().root);
            for p in &n.points {
                let w = n.world(*p);
                assert!((mm(w).map(|v| v as f64 / 1000.0).iter().zip([w.x - ORIGIN.x, w.y - ORIGIN.y, w.z - ORIGIN.z])).all(|(a, b)| (a - b).abs() < 1e-6));
                assert!((w - cube.min).min_element() > -1e-6 && (cube.max - w).min_element() > -1e-6);
                found.push(mm(w));
            }
        }
        let mut wanted: Vec<[i64; 3]> = points.iter().map(|p| mm(DVec3::new(p.x, p.y, p.z))).collect();
        found.sort_unstable();
        wanted.sort_unstable();
        assert_eq!(found, wanted);
    }

    #[test]
    fn builds_a_complete_and_exact_octree() {
        let path = temp("pcv_plain.las");
        let points = synthetic::scene(260_000);
        synthetic::write_las(&path, &points).unwrap();
        let src = open_path(&path, &Progress::default()).unwrap();
        assert!(src.max_level() >= 1);
        check(&*src, &points);
        // the root is an even sample of the whole area, not a thick bundle of points
        let root = src.decode(VoxelKey::ROOT).unwrap();
        assert!((3_000..30_000).contains(&root.points.len()), "{}", root.points.len());
        assert_eq!(src.info().classes.as_ref().unwrap().iter().map(|c| c.1).sum::<u64>(), 260_000);
        std::fs::remove_file(&path).unwrap();
    }

    /// Two far patches: the first version lost whole nodes here, because their parents had no points.
    #[test]
    fn keeps_points_of_separate_patches() {
        let path = temp("pcv_patches.las");
        let mut r = synthetic::Rng(5);
        let points: Vec<Pt> = (0..90_000)
            .map(|i| {
                let far = (i % 2) as f64 * 4000.0;
                let v = |r: &mut synthetic::Rng| (r.next() * 20_000.0).round() / 1000.0;
                Pt { x: ORIGIN.x + far + v(&mut r), y: ORIGIN.y + far + v(&mut r), z: ORIGIN.z, intensity: 1, class: 2, rgb: [9; 3] }
            })
            .collect();
        synthetic::write_las(&path, &points).unwrap();
        let src = open_path(&path, &Progress::default()).unwrap();
        assert_eq!(src.tree().values().map(|e| e.point_count as usize).sum::<usize>(), 90_000);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_cut_off_file_opens_with_a_note() {
        let path = temp("pcv_cut.las");
        let points = synthetic::scene(5_000);
        synthetic::write_las(&path, &points).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        std::fs::write(&path, &bytes[..375 + 36 * 3000 + 11]).unwrap();
        let src = open_path(&path, &Progress::default()).unwrap();
        assert_eq!(src.info().point_count, 3000);
        assert!(src.info().notes[0].contains("ends too early"), "{:?}", src.info().notes);
        check(&*src, &points[..3000]);
        // no points at all is an error with a clear text, not a cloud of size -inf
        std::fs::write(&path, &bytes[..375]).unwrap();
        assert_eq!(open_path(&path, &Progress::default()).err().unwrap().to_string(), "This file contains no points.");
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn wrong_header_limits_do_not_move_points() {
        let path = temp("pcv_limits.las");
        let points = synthetic::scene(2_000);
        synthetic::write_las(&path, &points).unwrap();
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[179..187].copy_from_slice(&(ORIGIN.x + 5.0).to_le_bytes()); // max x far too small
        std::fs::write(&path, &bytes).unwrap();
        let src = open_path(&path, &Progress::default()).unwrap();
        assert!(src.info().bounds.size().x > 200.0);
        check(&*src, &points);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn thinning_keeps_one_of_n_everywhere() {
        for thin in [1u32, 2, 3, 7] {
            for n in [0u64, 1, 6, 7, 8, 1000, 12_345] {
                assert_eq!((0..n).filter(|&i| chosen(i, thin)).count() as u64, kept(n, thin), "{n} by {thin}");
            }
        }
        let path = temp("pcv_thin.las");
        synthetic::write_las(&path, &synthetic::scene(10_000)).unwrap();
        let file = PointFile::open_path(&path).unwrap();
        let h = LasHeader::read(&file).unwrap();
        let r = Records::read(&file, &h).unwrap();
        let src = super::open(file, h, r, &Progress::default(), Some(3_000)).unwrap();
        assert_eq!((src.info().thinned, src.info().point_count), (4, 10_000));
        assert_eq!(src.tree().values().map(|e| e.point_count).sum::<i32>(), 2_500);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn cancelling_stops_the_load() {
        let path = temp("pcv_cancel.las");
        synthetic::write_las(&path, &synthetic::scene(1_000)).unwrap();
        let p = Progress::default();
        p.cancel();
        assert_eq!(open_path(&path, &p).err().unwrap().to_string(), "Cancelled");
        std::fs::remove_file(&path).unwrap();
    }
}
