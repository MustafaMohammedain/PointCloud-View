//! The parts of the LAS format that COPC and plain LAS/LAZ files share.

use std::io::Cursor;

use anyhow::{bail, ensure, Context, Result};
use glam::DVec3;
use laz::record::{LayeredPointRecordDecompressor, RecordDecompressor, SequentialPointRecordDecompressor};
use laz::{DecompressionSelection, LazVlr};

use super::crs::{Crs, CrsRecords};
use super::file::{Bytes, PointFile};
use super::PointDetails;
use crate::octree::Aabb;
use crate::packed::Attrs;

/// LAS public header block, versions 1.0 to 1.4.
#[derive(Clone, Debug)]
pub struct LasHeader {
    pub version: (u8, u8),
    pub header_size: u16,
    pub data_offset: u64,
    pub num_vlrs: u32,
    pub format: u8,
    pub compressed: bool,
    pub record_len: usize,
    pub point_count: u64,
    pub scale: DVec3,
    pub offset: DVec3,
    /// As written in the header, which is not always true.
    pub bounds: Aabb,
    pub evlr_offset: u64,
    pub num_evlrs: u32,
}

impl LasHeader {
    pub fn read(file: &PointFile) -> Result<Self> {
        ensure!(file.len >= 227, "This is not a LAS or LAZ file (only {} bytes long)", file.len);
        let buf = file.read(0, file.len.min(375))?;
        Self::parse(&buf)
    }

    pub fn parse(buf: &[u8]) -> Result<Self> {
        ensure!(buf.len() >= 227 && &buf[0..4] == b"LASF", "This is not a LAS or LAZ file (no LASF signature)");
        let version = (buf[24], buf[25]);
        ensure!(version.0 == 1, "LAS version {}.{} is not supported", version.0, version.1);
        let header_size = buf.u16(94);
        let record_len = buf.u16(105) as usize;
        // bit 7 marks LAZ; bit 6 was used by early LASzip versions
        let format = buf[104] & 0x3F;
        let compressed = buf[104] & 0xC0 != 0;
        let extended = version.1 >= 4 && header_size >= 375 && buf.len() >= 375;
        let (evlr_offset, num_evlrs, count64) = if extended { (buf.u64(235), buf.u32(243), buf.u64(247)) } else { (0, 0, 0) };
        let point_count = if count64 > 0 { count64 } else { buf.u32(107) as u64 };
        let v = |at: usize| DVec3::new(buf.f64(at), buf.f64(at + 8), buf.f64(at + 16));
        let (scale, offset) = (v(131), v(155));
        ensure!(
            scale.is_finite() && offset.is_finite() && scale.abs().min_element() > 0.0,
            "The header is damaged (coordinate scale {}, {}, {})", scale.x, scale.y, scale.z
        );
        // stored as max x, min x, max y, min y, max z, min z
        let bounds = Aabb::new(
            DVec3::new(buf.f64(187), buf.f64(203), buf.f64(219)),
            DVec3::new(buf.f64(179), buf.f64(195), buf.f64(211)),
        );
        let layout = Layout::new(format)?;
        ensure!(
            record_len >= layout.min_len,
            "The header is damaged (point format {format} needs {} bytes per point, not {record_len})", layout.min_len
        );
        Ok(Self {
            version,
            header_size,
            data_offset: buf.u32(96) as u64,
            num_vlrs: buf.u32(100),
            format,
            compressed,
            record_len,
            point_count,
            scale,
            offset,
            bounds,
            evlr_offset,
            num_evlrs,
        })
    }

    pub fn world(&self, raw: [i32; 3]) -> DVec3 {
        DVec3::new(raw[0] as f64, raw[1] as f64, raw[2] as f64) * self.scale + self.offset
    }

    pub fn layout(&self) -> Layout {
        // checked in `parse`
        Layout::new(self.format).expect("known point format")
    }
}

/// Records before (VLR) and after (EVLR) the points.
#[derive(Default)]
pub struct Records {
    pub crs: Crs,
    pub laz: Option<LazVlr>,
    pub copc_info: Option<Vec<u8>>,
}

impl Records {
    pub fn read(file: &PointFile, h: &LasHeader) -> Result<Self> {
        let mut out = Records::default();
        let mut crs = CrsRecords::default();
        let mut take = |uid: &str, id: u16, data_at: u64, len: u64| -> Result<()> {
            const SANE: u64 = 64 * 1024 * 1024;
            if CrsRecords::wants(uid, id) && len <= SANE {
                if let Ok(d) = file.read(data_at, len) {
                    crs.add(id, &d);
                }
            } else if uid == LazVlr::USER_ID && id == LazVlr::RECORD_ID && len <= SANE {
                let d = file.read(data_at, len)?;
                out.laz = Some(LazVlr::from_buffer(&d).context("The LAZ settings in the file cannot be read")?);
            } else if uid == "copc" && id == 1 && (160..=SANE).contains(&len) {
                out.copc_info = Some(file.read(data_at, len)?);
            }
            Ok(())
        };

        // The count is wrong in some files, so stop where the points begin.
        let mut pos = h.header_size as u64;
        let end = if h.data_offset > pos { h.data_offset.min(file.len) } else { file.len };
        for _ in 0..h.num_vlrs {
            if pos + 54 > end {
                break;
            }
            let hdr = file.read(pos, 54)?;
            let len = hdr.u16(20) as u64;
            if pos + 54 + len > file.len {
                break;
            }
            take(&hdr.text(2, 16), hdr.u16(18), pos + 54, len)?;
            pos += 54 + len;
        }
        pos = h.evlr_offset;
        for _ in 0..h.num_evlrs {
            if pos == 0 || pos.saturating_add(60) > file.len {
                break;
            }
            let hdr = file.read(pos, 60)?;
            let len = hdr.u64(20);
            let Some(next) = pos.checked_add(60).and_then(|p| p.checked_add(len)).filter(|&n| n <= file.len) else {
                break;
            };
            take(&hdr.text(2, 16), hdr.u16(18), pos + 60, len)?;
            pos = next;
        }
        out.crs = crs.finish();
        Ok(out)
    }
}

/// Where the attributes are inside a point record.
#[derive(Copy, Clone, Debug)]
pub struct Layout {
    pub min_len: usize,
    /// Formats 6 to 10: four bits for returns, a full byte for the class.
    pub extended: bool,
    pub rgb: Option<usize>,
    gps: Option<usize>,
}

impl Layout {
    pub fn new(format: u8) -> Result<Self> {
        let (min_len, rgb, gps) = match format {
            0 => (20, None, None),
            1 => (28, None, Some(20)),
            2 => (26, Some(20), None),
            3 => (34, Some(28), Some(20)),
            4 => (57, None, Some(20)),
            5 => (63, Some(28), Some(20)),
            6 => (30, None, Some(22)),
            7 => (36, Some(30), Some(22)),
            8 => (38, Some(30), Some(22)),
            9 => (59, None, Some(22)),
            10 => (67, Some(30), Some(22)),
            f => bail!("LAS point format {f} is not supported"),
        };
        Ok(Self { min_len, extended: format >= 6, rgb, gps })
    }

    #[inline]
    pub fn xyz(&self, rec: &[u8]) -> [i32; 3] {
        [rec.i32(0), rec.i32(4), rec.i32(8)]
    }

    #[inline]
    pub fn rgb16(&self, rec: &[u8]) -> Option<[u16; 3]> {
        self.rgb.map(|o| [rec.u16(o), rec.u16(o + 2), rec.u16(o + 4)])
    }

    /// `wide`: the file uses all 16 bits of its colours. Many files store 0 to 255 in the 16 bits instead.
    #[inline]
    pub fn attrs(&self, rec: &[u8], wide: bool) -> Attrs {
        let (return_number, returns, class) = if self.extended {
            (rec[14] & 15, rec[14] >> 4, rec[16])
        } else {
            (rec[14] & 7, (rec[14] >> 3) & 7, rec[15] & 31)
        };
        let intensity = rec.u16(12);
        let rgb = match self.rgb16(rec) {
            Some(c) => c.map(|v| to_byte(v, wide)),
            // the room for colours serves for the flight line and the scan angle, see `Mode::FlightLine`
            None => {
                let (angle, source_id) = self.flight(rec);
                [(source_id ^ source_id >> 8) as u8, angle_code(angle), 0]
            }
        };
        Attrs { rgb, class, intensity, return_number, returns }
    }

    /// Scan angle in degrees and the number of the flight line.
    #[inline]
    fn flight(&self, rec: &[u8]) -> (f64, u16) {
        if self.extended {
            (rec.u16(18) as i16 as f64 * 0.006, rec.u16(20))
        } else {
            (rec[16] as i8 as f64, rec.u16(18))
        }
    }

    pub fn details(&self, rec: &[u8], pos: DVec3) -> PointDetails {
        let a = self.attrs(rec, false);
        let (angle, source_id) = self.flight(rec);
        PointDetails {
            pos,
            intensity: Some(a.intensity as f64),
            class: Some(a.class),
            return_number: Some(a.return_number),
            returns: Some(a.returns),
            rgb: self.rgb16(rec),
            gps_time: self.gps.map(|o| rec.f64(o)),
            source_id: Some(source_id),
            scan_angle: Some(angle),
            user_data: Some(rec[17]),
        }
    }
}

/// Degrees from -90 to 90 as a byte.
#[inline]
pub fn angle_code(degrees: f64) -> u8 {
    ((degrees + 90.0) * (255.0 / 180.0) + 0.5) as u8
}

#[inline]
pub fn angle_of(code: f64) -> f64 {
    code * (180.0 / 255.0) - 90.0
}

#[inline]
pub fn to_byte(v: u16, wide: bool) -> u8 {
    if wide {
        (v >> 8) as u8
    } else {
        v.min(255) as u8
    }
}

/// The fields the viewer shows. Skipping the others (GPS time, extra bytes) saves a good part of the decoding.
pub fn viewer_fields(layout: &Layout) -> DecompressionSelection {
    let fields = DecompressionSelection::base().decompress_z().decompress_classification().decompress_intensity();
    if layout.rgb.is_some() { fields.decompress_rgb() } else { fields.decompress_scan_angle().decompress_point_source_id() }
}

/// Decompresses one LAZ chunk and hands out its point records one by one.
///
/// It works in small batches, so a damaged point count ends with an error and not with a huge allocation.
pub fn decompress(
    laz: &LazVlr,
    data: Vec<u8>,
    points: usize,
    fields: DecompressionSelection,
    mut each: impl FnMut(&[u8]),
) -> Result<()> {
    const BATCH: usize = 2048;
    fn run<R>(d: &mut dyn RecordDecompressor<R>, points: usize, each: &mut dyn FnMut(&[u8])) -> Result<()> {
        let size = d.record_size();
        let mut buf = vec![0u8; size * points.min(BATCH)];
        let mut left = points;
        while left > 0 {
            let n = left.min(BATCH);
            let part = &mut buf[..n * size];
            d.decompress_many(part)?;
            part.chunks_exact(size).for_each(&mut *each);
            left -= n;
        }
        Ok(())
    }
    let input = Cursor::new(data);
    if laz.items().iter().any(|i| i.version() >= 3) {
        let mut d = LayeredPointRecordDecompressor::new(input);
        d.set_fields_from(laz.items())?;
        d.set_selection(fields);
        run(&mut d, points, &mut each)
    } else {
        let mut d = SequentialPointRecordDecompressor::new(input);
        d.set_fields_from(laz.items())?;
        run(&mut d, points, &mut each)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use laz::LazVlrBuilder;

    /// The changes in `vendor/laz`. Without them, each of these ends the whole program.
    #[test]
    fn damaged_blocks_end_with_an_error() {
        for (format, size) in [(1u8, 28), (3, 34), (6, 30), (7, 36)] {
            let laz = LazVlrBuilder::default().with_point_format(format, 0).unwrap().build();
            assert_eq!(laz.items_size(), size);
            // the first point, and then the same byte again and again: the last symbol of every table means "go on"
            for byte in [0xFF, 0x7F, 0x80, 0x00] {
                let mut data = vec![0u8; size as usize];
                if format >= 6 {
                    // the number of points, and layers of 4 GB
                    data.extend(5000u32.to_le_bytes());
                    data.extend([byte; 100]);
                }
                data.extend(std::iter::repeat_n(byte, 60_000));
                let mut n = 0;
                let _ = decompress(&laz, data, 5000, DecompressionSelection::all(), |_| n += 1);
                assert!(n <= 5000);
            }
            // layers that are there, but full of nonsense
            if format >= 6 {
                let layers = if format == 6 { 9 } else { 10 };
                let mut data = vec![0u8; size as usize];
                data.extend(5000u32.to_le_bytes());
                (0..layers).for_each(|_| data.extend(3000u32.to_le_bytes()));
                data.extend(std::iter::repeat_n(0xFF, 3000 * layers));
                let _ = decompress(&laz, data, 5000, DecompressionSelection::all(), |_| ());
            }
        }
    }
}
