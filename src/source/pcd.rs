//! PCD files of the Point Cloud Library: text, binary and compressed binary.

use anyhow::{bail, ensure, Context, Result};
use glam::DVec3;
use rayon::prelude::*;

use super::file::{Bytes, PointFile};
use super::memory::{chosen, MemorySource, Origin, Sample};
use super::ply::{Colour, Kind, CLASS_NAMES, INTENSITY_NAMES};
use super::{crs_beside, records, Progress};
use crate::text;

#[derive(Clone, Debug)]
struct Field {
    name: String,
    kind: Kind,
    /// Values per point; above 1 for descriptors, which are left out.
    count: usize,
    /// Place in a binary record.
    offset: usize,
    /// Place in a line of text.
    column: usize,
}

#[derive(Copy, Clone, PartialEq, Debug)]
enum Encoding {
    Text,
    Binary,
    Compressed,
}

struct Header {
    fields: Vec<Field>,
    record: usize,
    columns: usize,
    points: u64,
    encoding: Encoding,
    data: u64,
    /// The scanner's position is given but not applied, the same as other programs do it.
    viewpoint: bool,
}

fn header(file: &PointFile) -> Result<Header> {
    let head = file.read(0, file.len.min(1 << 20))?;
    let (mut names, mut sizes, mut types, mut counts) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let (mut points, mut width, mut height, mut viewpoint) = (None, None, None, false);
    let mut at = 0;
    let (encoding, data) = loop {
        let line_len = head[at..].iter().position(|&b| b == b'\n').context("This is not a valid PCD file")?;
        let line = String::from_utf8_lossy(&head[at..at + line_len]).to_string();
        at += line_len + 1;
        let mut w = line.split_whitespace();
        let Some(key) = w.next() else { continue };
        let rest: Vec<String> = w.map(str::to_string).collect();
        let whole = |r: &[String]| r.first().and_then(|v| v.parse::<u64>().ok());
        match key.to_ascii_uppercase().as_str() {
            // very old files say COLUMNS
            "FIELDS" | "COLUMNS" => names = rest,
            "SIZE" => sizes = rest,
            "TYPE" => types = rest,
            "COUNT" => counts = rest,
            "WIDTH" => width = whole(&rest),
            "HEIGHT" => height = whole(&rest),
            "POINTS" => points = whole(&rest),
            "VIEWPOINT" => viewpoint = !rest.is_empty() && rest.iter().map(|v| v.parse().unwrap_or(0.0)).ne([0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]),
            "DATA" => {
                let encoding = match rest.first().map(|s| s.to_ascii_lowercase()).as_deref() {
                    Some("ascii") => Encoding::Text,
                    Some("binary") => Encoding::Binary,
                    Some("binary_compressed") => Encoding::Compressed,
                    other => bail!("The PCD encoding {} is not supported", other.unwrap_or("(none)")),
                };
                break (encoding, at as u64);
            }
            _ => {}
        }
        ensure!(at < head.len(), "This is not a valid PCD file");
    };
    ensure!(!names.is_empty(), "This PCD file doesn't say which fields it has");
    let mut fields = Vec::new();
    let (mut offset, mut column) = (0, 0);
    for (i, name) in names.iter().enumerate() {
        let size = sizes.get(i).and_then(|s| s.parse::<usize>().ok()).unwrap_or(4);
        let kind = match (types.get(i).map(|t| t.to_ascii_uppercase()).as_deref().unwrap_or("F"), size) {
            ("F", 4) => Kind::F32,
            ("F", 8) => Kind::F64,
            ("U", 1) => Kind::U8,
            ("U", 2) => Kind::U16,
            ("U", 4) => Kind::U32,
            ("I", 1) => Kind::I8,
            ("I", 2) => Kind::I16,
            ("I", 4) => Kind::I32,
            (t, s) => bail!("The PCD field {name} has the type {t}{s}, which is not supported"),
        };
        let count = counts.get(i).and_then(|s| s.parse::<usize>().ok()).unwrap_or(1);
        ensure!(count <= 1 << 16, "The header of this PCD file is damaged");
        fields.push(Field { name: name.to_lowercase(), kind, count, offset, column });
        offset += kind.size() * count;
        column += count;
    }
    let points = points.or_else(|| width?.checked_mul(height.unwrap_or(1))).context("The number of points is missing in this PCD file")?;
    Ok(Header { fields, record: offset, columns: column, points, encoding, data, viewpoint })
}

#[derive(Copy, Clone)]
enum Rgb {
    None,
    /// 0x00RRGGBB in one number, often declared as a float
    Packed(usize),
    Three([usize; 3], Colour),
}

struct Columns {
    xyz: [usize; 3],
    rgb: Rgb,
    intensity: Option<usize>,
    class: Option<usize>,
}

impl Columns {
    fn new(h: &Header) -> Result<Self> {
        let find = |names: &[&str]| names.iter().find_map(|n| h.fields.iter().position(|f| f.name == *n && f.count > 0));
        let one = |n: &str| find(&[n]);
        let xyz = one("x").zip(one("y")).zip(one("z")).context("This PCD file has no x, y and z")?;
        let rgb = match find(&["rgb", "rgba"]).filter(|&i| h.fields[i].kind.size() == 4) {
            Some(i) => Rgb::Packed(i),
            None => one("r").zip(one("g")).zip(one("b")).map_or(Rgb::None, |((r, g), b)| {
                let kind = h.fields[r].kind;
                Rgb::Three([r, g, b], Colour::guess(matches!(kind, Kind::F32 | Kind::F64), 0.0))
            }),
        };
        Ok(Self { xyz: [xyz.0 .0, xyz.0 .1, xyz.1], rgb, intensity: find(&INTENSITY_NAMES).or(one("i")), class: find(&CLASS_NAMES) })
    }

    /// `value` reads field `i` as a number, `bits` as the four bytes of a packed colour.
    #[inline]
    fn sample(&self, value: impl Fn(usize) -> f64, bits: impl Fn(usize) -> u32) -> Option<Sample> {
        let pos = DVec3::from_array(self.xyz.map(&value));
        pos.is_finite().then(|| Sample {
            pos,
            intensity: self.intensity.map_or(0.0, |i| value(i) as f32),
            rgb: match self.rgb {
                Rgb::None => [0; 3],
                Rgb::Packed(i) => {
                    let v = bits(i);
                    [(v >> 16) as u8, (v >> 8) as u8, v as u8]
                }
                Rgb::Three(c, colour) => c.map(|i| colour.byte(value(i))),
            },
            class: self.class.map_or(0, |i| value(i).clamp(0.0, 255.0) as u8),
        })
    }
}

pub fn open(file: PointFile, progress: &Progress) -> Result<MemorySource> {
    let h = header(&file)?;
    ensure!(h.points > 0, "This file contains no points.");
    ensure!(h.record > 0, "The header of this PCD file is damaged");
    let mut columns = Columns::new(&h)?;
    let thin = records::thinning(h.points, progress);
    let mut notes = Vec::new();
    let mut count = h.points;

    let samples = match h.encoding {
        Encoding::Text => {
            let end = file.len;
            progress.start("Reading points", end - h.data);
            let fields = &h.fields;
            let parse = |line: &[u8]| {
                let words: Vec<&[u8]> = line.split(|b| b.is_ascii_whitespace()).filter(|w| !w.is_empty()).collect();
                if words.len() < h.columns {
                    return None;
                }
                let value = |i: usize| records::number(words[fields[i].column], false).unwrap_or(f64::NAN);
                // written as a whole number, or as the float that has the same bytes
                let bits = |i: usize| {
                    let w = std::str::from_utf8(words[fields[i].column]).unwrap_or("");
                    let packed = if fields[i].kind == Kind::F32 && !w.bytes().all(|b| b.is_ascii_digit()) {
                        w.parse::<f32>().ok().map(f32::to_bits)
                    } else {
                        w.parse::<u32>().ok()
                    };
                    packed.unwrap_or(0)
                };
                columns.sample(value, bits)
            };
            records::lines(&file, h.data..end, progress, |lines| {
                lines.filter(|(n, _)| chosen(*n, thin)).filter_map(|(_, l)| parse(l)).collect::<Vec<_>>()
            })?
            .concat()
        }
        Encoding::Binary => {
            let present = file.len.saturating_sub(h.data) / h.record as u64;
            if present < count {
                ensure!(present > 0, "This file contains no points.");
                notes.push(format!("The file ends too early: {} of {} points are there.", text::count(present), text::count(count)));
                count = present;
            }
            let look = file.read(h.data, h.record as u64 * count.min(2000))?;
            columns.judge_colours(look.chunks_exact(h.record), &h.fields);
            records::fixed(&file, h.data, h.record, count, thin, progress, |r| {
                let part = |i: usize| &r[h.fields[i].offset..];
                columns.sample(|i| h.fields[i].kind.read(part(i), false), |i| part(i).u32(0))
            })?
        }
        Encoding::Compressed => {
            progress.start("Unpacking", 0);
            let sizes = file.read(h.data, 8)?;
            let (packed, unpacked) = (sizes.u32(0) as u64, sizes.u32(4) as u64);
            let wanted = h.record as u64 * count;
            ensure!(unpacked >= wanted, "This PCD file is damaged ({unpacked} of {wanted} bytes)");
            let data = lzf(&file.read(h.data + 8, packed)?, unpacked as usize)?;
            progress.check()?;
            // field after field, not point after point
            let start = |i: usize| h.fields[i].offset * count as usize;
            let stride = |i: usize| h.fields[i].kind.size() * h.fields[i].count;
            let value = |k: usize, i: usize| h.fields[i].kind.read(&data[start(i) + k * stride(i)..], false);
            if let Rgb::Three(c, colour) = &mut columns.rgb {
                let real = matches!(h.fields[c[0]].kind, Kind::F32 | Kind::F64);
                let look = (0..count.min(2000) as usize).flat_map(|k| c.map(|i| value(k, i)));
                *colour = Colour::guess(real, look.fold(0.0, f64::max));
            }
            (0..count as usize)
                .into_par_iter()
                .filter(|&k| chosen(k as u64, thin))
                .filter_map(|k| columns.sample(|i| value(k, i), |i| data[start(i) + k * stride(i)..].u32(0)))
                .collect()
        }
    };
    ensure!(!samples.is_empty(), "No points could be read from this file.");
    if h.viewpoint {
        notes.push("The file gives a scanner position (VIEWPOINT). The points are shown as stored, it is not applied.".into());
    }
    let encoding = match h.encoding {
        Encoding::Text => "text",
        Encoding::Binary => "binary",
        Encoding::Compressed => "compressed",
    };
    let from = Origin {
        format_label: format!("PCD · {encoding}"),
        count: if thin == 1 { samples.len() as u64 } else { count },
        thinned: thin,
        has_rgb: !matches!(columns.rgb, Rgb::None),
        has_lines: false,
        has_intensity: columns.intensity.is_some(),
        has_class: columns.class.is_some(),
        crs: crs_beside(&file.location),
        file_size: file.len,
        location: file.location.clone(),
        notes,
    };
    MemorySource::from_samples(samples, from, progress)
}

impl Columns {
    fn judge_colours<'a>(&mut self, rows: impl Iterator<Item = &'a [u8]>, fields: &[Field]) {
        if let Rgb::Three(c, colour) = &mut self.rgb {
            let kind = fields[c[0]].kind;
            let values = rows.flat_map(|r| c.map(|i| fields[i].kind.read(&r[fields[i].offset..], false)));
            *colour = Colour::guess(matches!(kind, Kind::F32 | Kind::F64), values.fold(0.0, f64::max));
        }
    }
}

/// Unpacks LZF, the compression of `binary_compressed` files.
fn lzf(input: &[u8], size: usize) -> Result<Vec<u8>> {
    let damaged = || anyhow::anyhow!("This PCD file is damaged (its data cannot be unpacked)");
    let mut out: Vec<u8> = Vec::with_capacity(size.min(input.len().saturating_mul(300)));
    let mut i = 0;
    while i < input.len() {
        let c = input[i] as usize;
        i += 1;
        if c < 32 {
            out.extend_from_slice(input.get(i..i + c + 1).ok_or_else(damaged)?);
            i += c + 1;
        } else {
            let mut len = c >> 5;
            if len == 7 {
                len += *input.get(i).ok_or_else(damaged)? as usize;
                i += 1;
            }
            let back = ((c & 31) << 8) + *input.get(i).ok_or_else(damaged)? as usize + 1;
            i += 1;
            let from = out.len().checked_sub(back).ok_or_else(damaged)?;
            // may overlap with what is being written
            for k in 0..len + 2 {
                out.push(out[from + k]);
            }
        }
        if out.len() > size {
            return Err(damaged());
        }
    }
    ensure!(out.len() == size, "This PCD file is damaged ({} of {size} bytes)", out.len());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::super::ply::tests::points;
    use super::super::open_path;
    use super::*;

    /// Only literal runs, and one back reference when the input starts with a repeated byte.
    fn pack(data: &[u8]) -> Vec<u8> {
        data.chunks(32).flat_map(|c| [&[c.len() as u8 - 1], c].concat()).collect()
    }

    #[test]
    fn unpacks_back_references() {
        // "abc" and then 9 bytes from 3 back: abcabcabcabc
        assert_eq!(lzf(&[2, b'a', b'b', b'c', 7 << 5, 0, 2], 12).unwrap(), b"abcabcabcabc");
        assert!(lzf(&[7 << 5, 0, 200], 12).is_err());
        assert!(lzf(&[2, b'a'], 3).is_err());
    }

    #[test]
    fn all_three_encodings_give_the_same_points() {
        let n = 3000usize;
        let point = |i: usize| ([i as f32 * 0.5, (i % 40) as f32, 2.0], [(i % 256) as u8, 20, 30], (i % 500) as f32);
        let head = |f: &str| {
            format!(
                "# .PCD v0.7\nVERSION 0.7\nFIELDS x y z rgb intensity\nSIZE 4 4 4 4 4\nTYPE F F F F F\nCOUNT 1 1 1 1 1\n\
                 WIDTH {}\nHEIGHT 1\nVIEWPOINT 0 0 0 1 0 0 0\nPOINTS {}\nDATA {f}\n",
                n + 1, n + 1
            )
        };
        let packed = |c: [u8; 3]| u32::from_be_bytes([0, c[0], c[1], c[2]]);
        let mut text = head("ascii");
        let mut binary = head("binary").into_bytes();
        let mut fields: [Vec<u8>; 5] = Default::default();
        for i in 0..n {
            let (p, c, v) = point(i);
            text += &format!("{} {} {} {:e} {}\n", p[0], p[1], p[2], f32::from_bits(packed(c)), v);
            let row = [p[0].to_le_bytes(), p[1].to_le_bytes(), p[2].to_le_bytes(), packed(c).to_le_bytes(), v.to_le_bytes()];
            for (f, b) in fields.iter_mut().zip(row) {
                binary.extend(b);
                f.extend(b);
            }
        }
        // organised clouds mark missing points with NaN
        text += "nan nan nan 0 0\n";
        for f in &mut fields {
            binary.extend(f32::NAN.to_le_bytes());
            f.extend(f32::NAN.to_le_bytes());
        }
        let raw = fields.concat();
        let zipped = pack(&raw);
        let mut compressed = head("binary_compressed").into_bytes();
        compressed.extend((zipped.len() as u32).to_le_bytes());
        compressed.extend((raw.len() as u32).to_le_bytes());
        compressed.extend(zipped);
        for (name, bytes) in [("pcv_a.pcd", text.into_bytes()), ("pcv_b.pcd", binary), ("pcv_c.pcd", compressed)] {
            let path = std::env::temp_dir().join(name);
            std::fs::write(&path, &bytes).unwrap();
            let src = open_path(&path, &Progress::default()).unwrap();
            assert!(src.info().notes.is_empty(), "{:?}", src.info().notes);
            let got = points(&*src);
            assert_eq!(got.len(), n, "{name}");
            for (i, g) in got.iter().enumerate() {
                let w = point(i);
                assert!((g.0 - glam::Vec3::from(w.0).as_dvec3()).length() < 1e-3 && g.1 == w.1 && g.2 == w.2 as f64, "{name} {g:?}");
            }
            std::fs::remove_file(path).unwrap();
        }
    }
}
