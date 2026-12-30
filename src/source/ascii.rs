//! Point clouds as text: XYZ, TXT, CSV and ASC with any order of columns, PTS, and PTX with scanner positions.

use std::ops::Range;

use anyhow::{ensure, Context, Result};
use glam::{DMat4, DVec3};

use super::file::PointFile;
use super::memory::{chosen, MemorySource, Origin, Sample};
use super::ply::{Colour, CLASS_NAMES, INTENSITY_NAMES};
use super::records::{lines, number, skip_lines, split_lines, thinning};
use super::{crs_beside, Progress};
use crate::text;

const MAX_COLUMNS: usize = 32;
/// Lines looked at to find out what the columns are.
const SAMPLE_LINES: usize = 500;

#[derive(Copy, Clone, PartialEq, Debug)]
enum Separator {
    Blank,
    Comma,
    Semicolon,
}

/// How a line is taken apart.
#[derive(Copy, Clone, PartialEq, Debug)]
struct Style {
    separator: Separator,
    decimal_comma: bool,
}

impl Style {
    fn of(line: &[u8]) -> Self {
        if line.contains(&b';') {
            return Self { separator: Separator::Semicolon, decimal_comma: true };
        }
        if line.contains(&b',') {
            // "640000,12 2600000,50 14,2": the commas are decimal points
            let words: Vec<&[u8]> = blanks(line).collect();
            let decimal = |w: &&[u8]| {
                let digits = |p: &[u8]| !p.is_empty() && p.iter().all(|b| b.is_ascii_digit() || *b == b'-');
                w.iter().position(|&b| b == b',').is_some_and(|i| digits(&w[..i]) && digits(&w[i + 1..]))
            };
            if words.len() >= 3 && words.iter().take(3).all(decimal) {
                return Self { separator: Separator::Blank, decimal_comma: true };
            }
            return Self { separator: Separator::Comma, decimal_comma: false };
        }
        Self { separator: Separator::Blank, decimal_comma: false }
    }

    /// Hands out the columns of a line. Returns how many there are.
    #[inline]
    fn split<'a>(&self, line: &'a [u8], mut each: impl FnMut(usize, &'a [u8])) -> usize {
        let mut n = 0;
        let mut give = |w: &'a [u8]| {
            each(n, w);
            n += 1;
        };
        match self.separator {
            Separator::Blank => blanks(line).for_each(&mut give),
            Separator::Comma => line.split(|&b| b == b',').for_each(&mut give),
            Separator::Semicolon => line.split(|&b| b == b';').for_each(&mut give),
        }
        n
    }

    /// The numbers of a line; text becomes NaN.
    fn numbers(&self, line: &[u8]) -> Vec<f64> {
        let mut out = Vec::new();
        self.split(line, |_, w| out.push(number(w, self.decimal_comma).unwrap_or(f64::NAN)));
        out
    }
}

fn blanks(line: &[u8]) -> impl Iterator<Item = &[u8]> {
    line.split(|b| b.is_ascii_whitespace()).filter(|w| !w.is_empty())
}

fn is_comment(line: &[u8]) -> bool {
    let l = line.trim_ascii_start();
    l.is_empty() || l.starts_with(b"#") || l.starts_with(b"//") || l.starts_with(b"%") || l.starts_with(b"!")
}

/// Which column holds what.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Columns {
    xyz: [usize; 3],
    rgb: Option<([usize; 3], Colour)>,
    intensity: Option<usize>,
    class: Option<usize>,
}

impl Columns {
    /// From a line of names. `None` if x, y and z are not among them.
    fn from_names(names: &[String]) -> Option<Self> {
        let clean: Vec<String> = names
            .iter()
            .map(|n| {
                let n = n.trim().trim_matches(['"', '#', '/', '\'']).trim().to_lowercase();
                // "X [m]", "Easting (m)"
                n.split(['[', '(']).next().unwrap_or("").trim().replace([' ', '-'], "_")
            })
            .collect();
        let find = |wanted: &[&str]| wanted.iter().find_map(|w| clean.iter().position(|c| c == w));
        let three = |a: &[&str], b: &[&str], c: &[&str]| Some([find(a)?, find(b)?, find(c)?]);
        let xyz = three(
            &["x", "easting", "east", "e", "x_coordinate", "coord_x", "pos_x", "longitude", "lon"],
            &["y", "northing", "north", "n", "y_coordinate", "coord_y", "pos_y", "latitude", "lat"],
            &["z", "elevation", "height", "h", "elev", "altitude", "alt", "z_coordinate", "coord_z", "pos_z"],
        )?;
        let rgb = three(&["r", "red", "rf"], &["g", "green", "gf"], &["b", "blue", "bf"]);
        Some(Self {
            xyz,
            rgb: rgb.map(|c| (c, Colour::Byte)),
            intensity: find(&INTENSITY_NAMES).or(find(&["i", "int"])),
            class: find(&CLASS_NAMES),
        })
    }

    /// From the values, for files that don't name their columns.
    fn guess(rows: &[Vec<f64>], intensity_first: bool) -> Self {
        let width = rows.iter().map(Vec::len).min().unwrap_or(0);
        let column = |c: usize| rows.iter().map(move |r| r[c]);
        let bytes = |c: usize| c < width && column(c).all(|v| (0.0..=255.0).contains(&v) && v.fract() == 0.0);
        // point numbers in front: 1, 2, 3 ...
        let numbered = width >= 4 && rows.len() > 2 && column(0).all(|v| v.fract() == 0.0) && rows.windows(2).all(|w| w[1][0] == w[0][0] + 1.0);
        let at = numbered as usize;
        let rest = at + 3;
        let rgb_at = |c: usize| (bytes(c) && bytes(c + 1) && bytes(c + 2)).then_some([c, c + 1, c + 2]);
        let normals = |c: usize| {
            c + 2 < width
                && rows.iter().all(|r| {
                    let l = (r[c] * r[c] + r[c + 1] * r[c + 1] + r[c + 2] * r[c + 2]).sqrt();
                    (l - 1.0).abs() < 0.02 || l == 0.0
                })
                && column(c).chain(column(c + 1)).any(|v| v.fract() != 0.0)
        };
        let (mut rgb, mut intensity) = (None, None);
        if normals(rest) {
            rgb = rgb_at(rest + 3);
        } else if width == rest + 1 || width == rest + 2 {
            intensity = Some(rest);
        } else {
            let (first, second) = (rgb_at(rest), rgb_at(rest + 1));
            if second.is_some() && (intensity_first || first.is_none()) {
                (rgb, intensity) = (second, Some(rest));
            } else if first.is_some() {
                rgb = first;
                intensity = (width > rest + 3).then_some(rest + 3);
            } else if width > rest {
                intensity = Some(rest);
            }
        }
        let numeric = |c: &usize| column(*c).all(f64::is_finite);
        Self { xyz: [at, at + 1, at + 2], rgb: rgb.map(|c| (c, Colour::Byte)), intensity: intensity.filter(numeric), class: None }
    }

    fn last(&self) -> usize {
        self.xyz.iter().copied().max().unwrap_or(0)
    }

    #[inline]
    fn sample(&self, v: &[f64]) -> Option<Sample> {
        let get = |i: usize| v.get(i).copied().unwrap_or(0.0);
        let pos = DVec3::from_array(self.xyz.map(get));
        pos.is_finite().then(|| Sample {
            pos,
            intensity: self.intensity.map(get).filter(|v| v.is_finite()).unwrap_or(0.0) as f32,
            rgb: self.rgb.map_or([0; 3], |(c, colour)| c.map(|i| colour.byte(get(i)))),
            class: self.class.map_or(0, |i| get(i).clamp(0.0, 255.0) as u8),
        })
    }

    /// Looks at the values once more: are the colours 0 to 1, 0 to 255 or 16-bit?
    fn judge_colours(&mut self, rows: &[Vec<f64>]) {
        if let Some((c, colour)) = &mut self.rgb {
            let values = || rows.iter().flat_map(|r| c.map(|i| r.get(i).copied().unwrap_or(0.0)));
            *colour = Colour::guess(values().any(|v| v.fract() != 0.0), values().fold(0.0, f64::max));
        }
    }
}

/// Lines with a common layout and scanner position.
struct Part {
    range: Range<u64>,
    transform: Option<DMat4>,
}

pub fn open(file: PointFile, progress: &Progress) -> Result<MemorySource> {
    let name = file.location.name().to_ascii_lowercase();
    let head = file.read(0, file.len.min(1 << 20))?;
    ensure!(!head.starts_with(&[0xFF, 0xFE]) && !head.starts_with(&[0xFE, 0xFF]), "This text file has the encoding UTF-16. Save it as UTF-8 or ANSI.");
    ensure!(!head.iter().take(4096).any(|&b| b == 0), "This is not a text file with points");
    let start = if head.starts_with(&[0xEF, 0xBB, 0xBF]) { 3 } else { 0 };
    let text = &head[start as usize..];
    let ptx = name.ends_with(".ptx");
    let mut parts = vec![Part { range: start..file.len, transform: None }];
    if ptx {
        parts = ptx_scans(&file, start, progress)?;
    }

    let first_part = parts.first().map_or(start..file.len, |p| p.range.clone());
    let data = if ptx { file.read(first_part.start, (first_part.end - first_part.start).min(1 << 20))? } else { text.to_vec() };
    // the last line may be cut off
    let whole = if (data.len() as u64) < first_part.end - first_part.start { data.iter().rposition(|&b| b == b'\n').unwrap_or(data.len()) } else { data.len() };
    let data = &data[..whole];
    let first = split_lines(data).find(|l| !is_comment(l) && Style::of(l).split(l, |_, _| {}) > 1).context("This file contains no points.")?;
    let mut style = Style::of(first);

    // names of the columns, perhaps in a comment
    let mut named = None;
    for l in split_lines(data).take(50) {
        let title = l.trim_ascii_start();
        let title = title.strip_prefix(b"//").or(title.strip_prefix(b"#")).unwrap_or(title);
        let title_style = if title.contains(&b'\t') && !title.contains(&b',') { Style { separator: Separator::Blank, decimal_comma: false } } else { Style::of(title) };
        let mut words = Vec::new();
        title_style.split(title, |_, w| words.push(String::from_utf8_lossy(w).to_string()));
        if let Some(c) = Columns::from_names(&words) {
            named = Some(c);
            break;
        }
    }
    let is_point = |l: &[u8], style: Style| {
        let v = style.numbers(l);
        (v.len() >= 3 && v.iter().filter(|v| v.is_finite()).count() >= 3).then_some(v)
    };
    // the first line can be a title that is no title we know
    if is_point(first, style).is_none() {
        if let Some(l) = split_lines(data).filter(|l| !is_comment(l)).nth(1) {
            style = Style::of(l);
        }
    }
    let rows: Vec<Vec<f64>> = split_lines(data).filter(|l| !is_comment(l)).filter_map(|l| is_point(l, style)).take(SAMPLE_LINES).collect();
    ensure!(!rows.is_empty(), "No points were found in this file. Each line needs at least x, y and z.");
    let mut columns = named.unwrap_or_else(|| {
        // missing points in PTX files are all zero
        let real: Vec<Vec<f64>> = rows.iter().filter(|r| !ptx || r[..3] != [0.0; 3]).cloned().collect();
        Columns::guess(if real.is_empty() { &rows } else { &real }, ptx || name.ends_with(".pts"))
    });
    ensure!(columns.last() < MAX_COLUMNS, "This file has too many columns");
    columns.judge_colours(&rows);

    let sampled = split_lines(data).take(20_000);
    let (n, bytes) = sampled.fold((0u64, 0u64), |(n, b), l| (n + 1, b + l.len() as u64 + 1));
    let estimate = file.len / (bytes / n.max(1)).max(1);
    let thin = thinning(estimate, progress);
    progress.start("Reading points", parts.iter().map(|p| p.range.end - p.range.start).sum());
    let mut samples: Vec<Sample> = Vec::new();
    let (mut unreadable, mut total) = (0u64, 0u64);
    for part in &parts {
        let read = lines(&file, part.range.clone(), progress, |lines| {
            let mut out = Vec::new();
            let (mut bad, mut count) = (0u64, 0u64);
            let mut v = [0.0f64; MAX_COLUMNS];
            for (i, line) in lines {
                if is_comment(line) {
                    continue;
                }
                let chosen = chosen(i, thin);
                count += 1;
                if !chosen {
                    continue;
                }
                let mut numbers = 0;
                let n = style.split(line, |k, w| {
                    if k < MAX_COLUMNS {
                        v[k] = number(w, style.decimal_comma).unwrap_or(f64::NAN);
                        numbers += v[k].is_finite() as usize;
                    }
                });
                let sample = (n > columns.last()).then(|| columns.sample(&v[..n.min(MAX_COLUMNS)])).flatten();
                match sample {
                    Some(s) if ptx && s.pos == DVec3::ZERO => count -= 1,
                    Some(mut s) => {
                        if let Some(t) = &part.transform {
                            s.pos = t.transform_point3(s.pos);
                        }
                        out.push(s);
                    }
                    // titles, and the number of points that PTS files have in front of each scan
                    None if numbers <= 1 => count -= 1,
                    None => bad += 1,
                }
            }
            (out, bad, count)
        })?;
        for (out, bad, count) in read {
            samples.extend(out);
            unreadable += bad;
            total += count;
        }
    }
    ensure!(!samples.is_empty(), "No points were found in this file. Each line needs at least x, y and z.");
    let mut notes = Vec::new();
    if unreadable > 0 {
        notes.push(format!("{} lines could not be read and were left out.", text::count(unreadable * thin as u64)));
    }
    let kind = name.rsplit('.').next().unwrap_or("txt").to_ascii_uppercase();
    let label = match parts.len() {
        1 => format!("{kind} · text"),
        n => format!("{kind} · {n} scans"),
    };
    let from = Origin {
        format_label: label,
        count: if thin == 1 { samples.len() as u64 } else { total },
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

/// PTX: for each scan ten lines with its size, scanner position and transformation, then one line per point.
fn ptx_scans(file: &PointFile, start: u64, progress: &Progress) -> Result<Vec<Part>> {
    const DAMAGED: &str = "This is not a valid PTX file";
    let style = Style { separator: Separator::Blank, decimal_comma: false };
    let mut at = start;
    let mut parts = Vec::new();
    while at < file.len {
        progress.check()?;
        let head = file.read(at, (file.len - at).min(8192))?;
        let mut top = Vec::new();
        let mut used = 0usize;
        for l in head.split_inclusive(|&b| b == b'\n') {
            used += l.len();
            let v = style.numbers(l);
            if !v.is_empty() {
                top.push(v);
            }
            if top.len() == 10 {
                break;
            }
        }
        if top.is_empty() {
            break; // blank lines at the end
        }
        let size = |i: usize| top.get(i).filter(|v| v.len() == 1 && v[0] >= 0.0).map(|v| v[0] as u64);
        let (columns, rows) = size(0).zip(size(1)).context(DAMAGED)?;
        ensure!(top.len() == 10 && top[6..].iter().all(|r| r.len() >= 4 && r[..4].iter().all(|v| v.is_finite())), DAMAGED);
        // the four lines are the columns of the matrix, the last one is the position
        let m: Vec<f64> = top[6..].iter().flat_map(|r| r[..4].to_vec()).collect();
        let begin = at + used as u64;
        let end = skip_lines(file, begin, columns.checked_mul(rows).context(DAMAGED)?)?;
        if end > begin {
            let transform = DMat4::from_cols_slice(&m);
            parts.push(Part { range: begin..end, transform: Some(transform) });
        }
        at = end;
    }
    ensure!(!parts.is_empty(), "This file contains no points.");
    Ok(parts)
}

#[cfg(test)]
mod tests {
    use super::super::open_path;
    use super::super::ply::tests::points;
    use super::*;

    fn cloud(name: &str, text: &str) -> (Vec<(DVec3, [u8; 3], f64, u8)>, super::super::CloudInfo) {
        let path = std::env::temp_dir().join(format!("pcv_ascii_{name}"));
        std::fs::write(&path, text).unwrap();
        let src = open_path(&path, &Progress::default()).unwrap_or_else(|e| panic!("{name}: {e:#}"));
        std::fs::remove_file(&path).unwrap();
        (points(&*src), src.info().clone())
    }

    fn rows(n: usize, line: impl Fn(usize) -> String) -> String {
        (0..n).map(|i| line(i) + "\n").collect()
    }

    #[test]
    fn finds_the_columns_by_name() {
        let t = "Point;Northing (m);Easting (m);Height;Red;Green;Blue;Classification\n".to_string()
            + &rows(50, |i| format!("P{i};2600000,5;{},25;12,75;{i};0;255;6", 640_000 + i));
        let (p, info) = cloud("a.csv", &t);
        assert_eq!(p.len(), 50);
        assert!((p[3].0 - DVec3::new(640_003.25, 2_600_000.5, 12.75)).length() < 1e-6);
        assert_eq!((p[3].1, p[3].3, info.has_intensity, info.has_class), ([3, 0, 255], 6, false, true));
        assert!(info.notes.is_empty(), "{:?}", info.notes);
        // CloudCompare writes its titles as a comment
        let t = "//X,Y,Z,Rf,Gf,Bf,Intensity\n".to_string() + &rows(20, |i| format!("{i}.5,2,3,0.5,1.0,0.0,{i}"));
        let (p, _) = cloud("b.asc", &t);
        assert_eq!((p[4].1, p[4].2), ([128, 255, 0], 4.0));
    }

    #[test]
    fn guesses_the_columns_without_names() {
        let (p, info) = cloud("a.xyz", &rows(30, |i| format!("{i}.25 7.5 -3")));
        assert_eq!((p.len(), info.has_rgb, info.has_intensity), (30, false, false));
        let (p, _) = cloud("b.xyz", &rows(30, |i| format!("{i}.25 7.5 -3 {i} 20 30")));
        assert_eq!(p[9].1, [9, 20, 30]);
        // PTS: number of points first, intensity before the colours and below zero
        let (p, info) = cloud("a.pts", &("30\n".to_string() + &rows(30, |i| format!("{i}.25 7.5 -3 {} {i} 20 30", i as i32 * 10 - 100))));
        assert_eq!((p.len(), p[9].1), (30, [9, 20, 30]));
        assert!((p[9].2 + 10.0).abs() < 0.01 && info.notes.is_empty());
        // point numbers and normals are left out
        let (p, _) = cloud("c.txt", &rows(30, |i| format!("{}\t{i}.25\t7.5\t-3\t812", i + 100)));
        assert_eq!((p[9].0.x, p[9].2), (9.25, 812.0));
        let (p, info) = cloud("d.xyz", &rows(30, |i| format!("{i}.25 7.5 -3 0.6 -0.8 0.0 1 2 3")));
        assert_eq!((p[9].1, info.has_intensity), ([1, 2, 3], false));
        // decimal commas between blanks
        let (p, _) = cloud("e.txt", &rows(30, |i| format!("{i},25 7,5 -3,125")));
        assert_eq!(p[9].0, DVec3::new(9.25, 7.5, -3.125));
    }

    #[test]
    fn unreadable_lines_are_counted() {
        let mut t = rows(1000, |i| format!("{i}.5, 2.0, 3.0"));
        t += "12, 13, x\n\n4 5\n";
        let (p, info) = cloud("bad.csv", &t);
        assert_eq!(p.len(), 1000);
        assert!(info.notes[0].starts_with("1 lines") || info.notes[0].starts_with("2 lines"), "{:?}", info.notes);
    }

    #[test]
    fn ptx_scans_are_put_in_place() {
        let scan = |x: f64, n: usize| {
            format!("{n}\n2\n{x} 0 0\n1 0 0\n0 1 0\n0 0 1\n0 1 0 0\n-1 0 0 0\n0 0 1 0\n{x} 50 10 1\n")
                + &rows(2 * n, |i| if i % 5 == 0 { "0 0 0 0.5 0 0 0".into() } else { format!("{i} 2 3 0.{} 9 8 7", i % 10) })
        };
        let (p, info) = cloud("two.ptx", &(scan(1000.0, 10) + &scan(5000.0, 30)));
        assert_eq!((p.len(), info.format_label.as_str()), (16 + 48, "PTX · 2 scans"));
        // x becomes y, y becomes -x
        let q = p.iter().find(|p| p.0.x > 2000.0 && (p.0.y - 57.0).abs() < 1e-6).unwrap();
        assert!((q.0 - DVec3::new(4998.0, 57.0, 13.0)).length() < 1e-6 && q.1 == [9, 8, 7] && (q.2 - 0.7).abs() < 1e-3, "{q:?}");
    }
}
