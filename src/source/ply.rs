//! PLY files: text, or binary in either byte order. Only the vertices are used, faces are left out.

use anyhow::{bail, ensure, Context, Result};
use glam::DVec3;

use super::file::PointFile;
use super::memory::{MemorySource, Origin, Sample};
use super::{crs_beside, records, Progress};
use crate::text;

#[derive(Copy, Clone, Debug, PartialEq)]
pub(super) enum Kind {
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
}

impl Kind {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "char" | "int8" => Kind::I8,
            "uchar" | "uint8" => Kind::U8,
            "short" | "int16" => Kind::I16,
            "ushort" | "uint16" => Kind::U16,
            "int" | "int32" => Kind::I32,
            "uint" | "uint32" => Kind::U32,
            "float" | "float32" => Kind::F32,
            "double" | "float64" => Kind::F64,
            _ => return None,
        })
    }

    pub fn size(self) -> usize {
        match self {
            Kind::I8 | Kind::U8 => 1,
            Kind::I16 | Kind::U16 => 2,
            Kind::I32 | Kind::U32 | Kind::F32 => 4,
            Kind::F64 => 8,
        }
    }

    #[inline]
    pub fn read(self, b: &[u8], big: bool) -> f64 {
        macro_rules! get {
            ($t:ty, $n:literal) => {{
                let v: [u8; $n] = b[..$n].try_into().unwrap_or([0; $n]);
                (if big { <$t>::from_be_bytes(v) } else { <$t>::from_le_bytes(v) }) as f64
            }};
        }
        match self {
            Kind::I8 => b[0] as i8 as f64,
            Kind::U8 => b[0] as f64,
            Kind::I16 => get!(i16, 2),
            Kind::U16 => get!(u16, 2),
            Kind::I32 => get!(i32, 4),
            Kind::U32 => get!(u32, 4),
            Kind::F32 => get!(f32, 4),
            Kind::F64 => get!(f64, 8),
        }
    }
}

#[derive(Copy, Clone, PartialEq, Debug)]
enum Encoding {
    Text,
    Little,
    Big,
}

struct Property {
    name: String,
    /// `None` for a list, whose length differs from vertex to vertex.
    kind: Option<Kind>,
}

struct Element {
    name: String,
    count: u64,
    properties: Vec<Property>,
}

impl Element {
    fn size(&self) -> Option<usize> {
        self.properties.iter().map(|p| p.kind.map(Kind::size)).sum()
    }
}

struct Header {
    encoding: Encoding,
    elements: Vec<Element>,
    data: u64,
}

fn header(file: &PointFile) -> Result<Header> {
    let head = file.read(0, file.len.min(1 << 20))?;
    let end = head.windows(10).position(|w| w == b"end_header").context("The header of this PLY file has no end")?;
    let after = &head[end + 10..];
    let line_end = after.iter().position(|&b| b == b'\n').map_or(after.len(), |p| p + 1);
    let mut encoding = None;
    let mut elements: Vec<Element> = Vec::new();
    for line in String::from_utf8_lossy(&head[..end]).lines() {
        let w: Vec<&str> = line.split_whitespace().collect();
        match w.as_slice() {
            ["format", f, ..] => {
                encoding = Some(match *f {
                    "ascii" => Encoding::Text,
                    "binary_little_endian" => Encoding::Little,
                    "binary_big_endian" => Encoding::Big,
                    other => bail!("The PLY encoding {other} is not supported"),
                })
            }
            ["element", name, count] => elements.push(Element {
                name: name.to_string(),
                count: count.parse().context("The header of this PLY file is damaged")?,
                properties: Vec::new(),
            }),
            ["property", "list", _, _, name] => {
                let e = elements.last_mut().context("The header of this PLY file is damaged")?;
                e.properties.push(Property { name: name.to_lowercase(), kind: None });
            }
            ["property", kind, name] => {
                let kind = Kind::parse(kind).with_context(|| format!("The PLY number type {kind} is not supported"))?;
                let e = elements.last_mut().context("The header of this PLY file is damaged")?;
                e.properties.push(Property { name: name.to_lowercase(), kind: Some(kind) });
            }
            _ => {}
        }
    }
    Ok(Header {
        encoding: encoding.context("The header of this PLY file has no format line")?,
        elements,
        data: (end + 10 + line_end) as u64,
    })
}

/// How the numbers of a colour property become 0 to 255.
#[derive(Copy, Clone, PartialEq, Debug)]
pub(super) enum Colour {
    Byte,
    Wide,
    Unit,
    /// First coefficient of a Gaussian splat's spherical harmonics.
    Splat,
}

impl Colour {
    /// Decides by type and by the largest value seen.
    pub fn guess(real: bool, largest: f64) -> Self {
        match (real, largest) {
            (true, m) if m <= 1.0 => Colour::Unit,
            (_, m) if m > 255.0 => Colour::Wide,
            _ => Colour::Byte,
        }
    }

    #[inline]
    pub fn byte(self, v: f64) -> u8 {
        let v = match self {
            Colour::Byte => v,
            // 16-bit colours are made with the factor 256 or 257; both come out right this way
            Colour::Wide => (v / 256.0).floor(),
            Colour::Unit => v * 255.0,
            Colour::Splat => (0.5 + 0.282_094_791_773_878_14 * v) * 255.0,
        };
        v.round().clamp(0.0, 255.0) as u8
    }
}

/// Which property holds what: position in the list of properties.
#[derive(Clone, Copy)]
struct Columns {
    xyz: [usize; 3],
    rgb: Option<[usize; 3]>,
    intensity: Option<usize>,
    class: Option<usize>,
}

pub(super) const INTENSITY_NAMES: [&str; 6] =
    ["intensity", "scalar_intensity", "reflectance", "scalar_reflectance", "scalar_field", "amplitude"];
pub(super) const CLASS_NAMES: [&str; 5] = ["classification", "scalar_classification", "class", "label", "scalar_label"];

impl Columns {
    fn new(v: &Element) -> Result<(Self, bool)> {
        let find = |names: &[&str]| {
            names.iter().find_map(|n| v.properties.iter().position(|p| p.name == *n && p.kind.is_some()))
        };
        let three = |a: &str, b: &str, c: &str| Some([find(&[a])?, find(&[b])?, find(&[c])?]);
        let plain = three("red", "green", "blue")
            .or_else(|| three("diffuse_red", "diffuse_green", "diffuse_blue"))
            .or_else(|| three("r", "g", "b"));
        let splat = three("f_dc_0", "f_dc_1", "f_dc_2").filter(|_| plain.is_none());
        let columns = Columns {
            xyz: three("x", "y", "z").context("The vertices of this PLY file have no x, y and z")?,
            rgb: plain.or(splat),
            intensity: find(&INTENSITY_NAMES),
            class: find(&CLASS_NAMES),
        };
        Ok((columns, splat.is_some()))
    }

    #[inline]
    fn sample(&self, colour: Colour, value: impl Fn(usize) -> f64) -> Option<Sample> {
        let pos = DVec3::from_array(self.xyz.map(&value));
        pos.is_finite().then(|| Sample {
            pos,
            intensity: self.intensity.map_or(0.0, |i| value(i) as f32),
            rgb: self.rgb.map_or([0; 3], |c| c.map(|i| colour.byte(value(i)))),
            class: self.class.map_or(0, |i| value(i).clamp(0.0, 255.0) as u8),
        })
    }
}

pub fn open(file: PointFile, progress: &Progress) -> Result<MemorySource> {
    let h = header(&file)?;
    let at = h.elements.iter().position(|e| e.name == "vertex").context("This PLY file has no vertices")?;
    let vertex = &h.elements[at];
    ensure!(vertex.count > 0, "This file contains no points.");
    let (columns, splat) = Columns::new(vertex)?;
    let thin = records::thinning(vertex.count, progress);
    let real = columns.rgb.is_some_and(|c| {
        c.iter().any(|&i| matches!(vertex.properties[i].kind, Some(Kind::F32 | Kind::F64)))
    });
    let colour_of = |largest: f64| if splat { Colour::Splat } else { Colour::guess(real, largest) };
    let mut notes = Vec::new();
    let mut count = vertex.count;

    let samples = if h.encoding == Encoding::Text {
        let before = h.elements[..at].iter().map(|e| e.count).sum();
        let start = records::skip_lines(&file, h.data, before)?;
        let more = h.elements[at + 1..].iter().any(|e| e.count > 0);
        let end = if more { records::skip_lines(&file, start, vertex.count)? } else { file.len };
        let width = vertex.properties.len();
        let parse = |line: &[u8], colour: Colour| {
            let mut v = [0.0f64; 64];
            let mut n = 0;
            for word in line.split(|b| b.is_ascii_whitespace()).filter(|w| !w.is_empty()).take(v.len()) {
                v[n] = records::number(word, false)?;
                n += 1;
            }
            (n >= width.min(v.len())).then(|| columns.sample(colour, |i| v.get(i).copied().unwrap_or(0.0)))?
        };
        ensure!(columns.xyz.iter().all(|&i| i < 64), "This PLY file has too many properties before x, y and z");
        let head = file.read(start, (end - start).min(256 * 1024))?;
        let largest = largest_colour(&columns, records::split_lines(&head).take(2000), |line, i| {
            let word = line.split(|b| b.is_ascii_whitespace()).filter(|w| !w.is_empty()).nth(i)?;
            records::number(word, false)
        });
        let colour = colour_of(largest);
        progress.start("Reading points", end - start);
        let parts = records::lines(&file, start..end, progress, |lines| {
            lines.filter(|(n, _)| super::memory::chosen(*n, thin)).filter_map(|(_, l)| parse(l, colour)).collect::<Vec<_>>()
        })?;
        parts.concat()
    } else {
        let big = h.encoding == Encoding::Big;
        let mut start = h.data;
        for e in &h.elements[..at] {
            let size = e.size().filter(|_| e.count < file.len).context("This PLY file has lists before its vertices, which is not supported")?;
            start += e.count * size as u64;
        }
        let size = vertex.size().context("This PLY file has lists in its vertices, which is not supported")?;
        let present = file.len.saturating_sub(start) / size as u64;
        if present < count {
            ensure!(present > 0, "This file contains no points.");
            notes.push(format!("The file ends too early: {} of {} points are there.", text::count(present), text::count(count)));
            count = present;
        }
        let mut offsets = Vec::new();
        let mut o = 0;
        for p in &vertex.properties {
            let kind = p.kind.unwrap_or(Kind::U8);
            offsets.push((o, kind));
            o += kind.size();
        }
        let value = |r: &[u8], i: usize| offsets[i].1.read(&r[offsets[i].0..], big);
        // colours are judged by three places in the file
        let look = count.min(2000);
        let mut largest = 0.0f64;
        for first in [0, (count - look) / 2, count - look] {
            let part = file.read(start + first * size as u64, look * size as u64)?;
            largest = largest.max(largest_colour(&columns, part.chunks_exact(size), |r, i| Some(value(r, i))));
        }
        let colour = colour_of(largest);
        records::fixed(&file, start, size, count, thin, progress, |r| columns.sample(colour, |i| value(r, i)))?
    };
    ensure!(!samples.is_empty(), "No points could be read from this file.");
    let encoding = match h.encoding {
        Encoding::Text => "text",
        Encoding::Little => "binary",
        Encoding::Big => "binary, big-endian",
    };
    let from = Origin {
        format_label: format!("PLY · {encoding}{}", if splat { " · Gaussian splats as points" } else { "" }),
        count: if thin == 1 { samples.len() as u64 } else { count },
        thinned: thin,
        has_rgb: columns.rgb.is_some(),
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

fn largest_colour<'a>(c: &Columns, rows: impl Iterator<Item = &'a [u8]>, value: impl Fn(&[u8], usize) -> Option<f64>) -> f64 {
    let Some(rgb) = c.rgb else { return 0.0 };
    rows.flat_map(|r| rgb.map(|i| value(r, i).unwrap_or(0.0))).fold(0.0, f64::max)
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::{open_path, PointSource};
    use super::*;
    use crate::octree::VoxelKey;

    /// (position, colour, intensity, class) of all points, sorted by x.
    pub fn points(src: &dyn PointSource) -> Vec<(DVec3, [u8; 3], f64, u8)> {
        let keys: Vec<VoxelKey> = src.tree().keys().copied().collect();
        let mut out = Vec::new();
        for k in keys {
            let n = src.decode(k).unwrap();
            for p in &n.points {
                let d = src.details(&n, *p).unwrap();
                out.push((d.pos, p.rgb(), d.intensity.unwrap_or(-1.0), p.class()));
            }
        }
        out.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
        out
    }

    fn write(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }

    #[test]
    fn text_and_binary_give_the_same_points() {
        let n = 5000;
        let point = |i: usize| (DVec3::new(i as f64 * 0.25, (i % 70) as f64, (i % 9) as f64 * 0.5), [(i % 256) as u8, 7, 250], i as f64 * 0.5);
        let head = |f: &str| {
            format!(
                "ply\nformat {f} 1.0\ncomment made for a test\nelement camera 2\nproperty float a\nelement vertex {n}\n\
                 property double x\nproperty double y\nproperty double z\nproperty uchar red\nproperty uchar green\n\
                 property uchar blue\nproperty float scalar_Intensity\nelement face 1\nproperty list uchar int vertex_indices\nend_header\n"
            )
        };
        let mut text = head("ascii") + "1.5\n2.5\n";
        let (mut le, mut be) = (head("binary_little_endian").into_bytes(), head("binary_big_endian").into_bytes());
        [1.5f32, 2.5].iter().for_each(|v| {
            le.extend(v.to_le_bytes());
            be.extend(v.to_be_bytes());
        });
        for i in 0..n {
            let (p, c, v) = point(i);
            text += &format!("{} {} {} {} {} {} {}\n", p.x, p.y, p.z, c[0], c[1], c[2], v);
            for a in p.to_array() {
                le.extend(a.to_le_bytes());
                be.extend(a.to_be_bytes());
            }
            le.extend(c);
            be.extend(c);
            le.extend((v as f32).to_le_bytes());
            be.extend((v as f32).to_be_bytes());
        }
        text += "3 0 1 2\n";
        [&mut le, &mut be].into_iter().for_each(|b| b.extend([3, 0, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0]));
        for (name, bytes) in [("pcv_t.ply", text.into_bytes()), ("pcv_le.ply", le), ("pcv_be.ply", be)] {
            let path = write(name, &bytes);
            let src = open_path(&path, &Progress::default()).unwrap();
            assert!(src.info().has_rgb && src.info().format_label.starts_with("PLY"));
            let got = points(&*src);
            assert_eq!(got.len(), n, "{name}");
            for (i, g) in got.iter().enumerate() {
                let w = point(i);
                assert!((g.0 - w.0).length() < 1e-3 && g.1 == w.1 && (g.2 - w.2).abs() < 0.05, "{name} {i}: {g:?} {w:?}");
            }
            std::fs::remove_file(path).unwrap();
        }
    }

    #[test]
    fn colours_of_all_kinds() {
        assert_eq!(Colour::guess(true, 1.0).byte(0.5), 128);
        assert_eq!(Colour::guess(true, 200.0).byte(99.6), 100);
        assert_eq!(Colour::guess(false, 65535.0).byte(65535.0), 255);
        assert_eq!(Colour::guess(false, 1.0).byte(1.0), 1);
        assert_eq!(Colour::Splat.byte(0.0), 128);
    }

    #[test]
    fn bad_files_are_explained() {
        for (text, want) in [
            ("ply\nformat ascii 1.0\nelement vertex 0\nproperty float x\nproperty float y\nproperty float z\nend_header\n", "contains no points"),
            ("ply\nformat ascii 1.0\nelement vertex 1\nproperty float x\nend_header\n1\n", "no x, y and z"),
            ("ply\nformat ascii 1.0\nelement vertex 1\n", "has no end"),
        ] {
            let path = write("pcv_bad.ply", text.as_bytes());
            let e = open_path(&path, &Progress::default()).err().unwrap().to_string();
            assert!(e.contains(want), "{e}");
        }
    }
}
