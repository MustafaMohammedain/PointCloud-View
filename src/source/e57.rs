//! E57 files (ASTM E2807), the exchange format of laser scanners. All scans are put together with their positions.

use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{bail, ensure, Context, Result};
use glam::{DQuat, DVec3};
use rayon::prelude::*;

use super::crs::Crs;
use super::file::{Bytes, PointFile};
use super::memory::{chosen, MemorySource, Origin, Sample};
use super::{crs_beside, records, Progress};
use crate::text;

/// Data read at a time.
const WINDOW: u64 = 48 << 20;

/// The file consists of blocks that end with a checksum. Offsets in the file count the checksums, lengths don't.
struct Blocks<'a> {
    file: &'a PointFile,
    size: u64,
    damaged: AtomicU64,
}

impl Blocks<'_> {
    fn logical(&self, physical: u64) -> u64 {
        physical / self.size * (self.size - 4) + (physical % self.size).min(self.size - 4)
    }

    /// Bytes without the checksums.
    fn read(&self, at: u64, len: u64) -> Result<Vec<u8>> {
        if len == 0 {
            return Ok(Vec::new());
        }
        let net = self.size - 4;
        let (first, last) = (at / net, (at.checked_add(len).context("The file is damaged")? - 1) / net);
        ensure!(last * self.size < self.file.len, "The file ends too early");
        const GROUP: u64 = 4096;
        let parts: Vec<Vec<u8>> = (0..(last - first + 1).div_ceil(GROUP))
            .into_par_iter()
            .map(|g| {
                let from = first + g * GROUP;
                let to = (from + GROUP).min(last + 1);
                let raw = self.file.read(from * self.size, (to * self.size).min(self.file.len) - from * self.size)?;
                let mut out = Vec::with_capacity(((to - from) * net) as usize);
                for block in raw.chunks(self.size as usize) {
                    let (data, sum) = block.split_at(block.len().saturating_sub(4));
                    if sum.len() == 4 && crc32c(data) != u32::from_be_bytes([sum[0], sum[1], sum[2], sum[3]]) {
                        self.damaged.fetch_add(1, Ordering::Relaxed);
                    }
                    out.extend_from_slice(data);
                }
                Ok(out)
            })
            .collect::<Result<_>>()?;
        let mut all = parts.concat();
        let skip = (at - first * net) as usize;
        ensure!(all.len() >= skip + len as usize, "The file ends too early");
        all.truncate(skip + len as usize);
        all.drain(..skip);
        Ok(all)
    }
}

/// Checksum of a block (Castagnoli polynomial), eight bytes at a time.
fn crc32c(data: &[u8]) -> u32 {
    const T: [[u32; 256]; 8] = {
        let mut t = [[0u32; 256]; 8];
        let mut i = 0;
        while i < 256 {
            let mut c = i as u32;
            let mut k = 0;
            while k < 8 {
                c = if c & 1 != 0 { (c >> 1) ^ 0x82F6_3B78 } else { c >> 1 };
                k += 1;
            }
            t[0][i] = c;
            i += 1;
        }
        let mut n = 1;
        while n < 8 {
            let mut i = 0;
            while i < 256 {
                t[n][i] = (t[n - 1][i] >> 8) ^ t[0][(t[n - 1][i] & 255) as usize];
                i += 1;
            }
            n += 1;
        }
        t
    };
    let mut c = !0u32;
    let eights = data.chunks_exact(8);
    let rest = eights.remainder();
    for b in eights {
        let v = b.u64(0) ^ c as u64;
        c = (0..8).fold(0, |s, i| s ^ T[7 - i][(v >> (8 * i) & 255) as usize]);
    }
    for &b in rest {
        c = (c >> 8) ^ T[0][((c ^ b as u32) & 255) as usize];
    }
    !c
}

/// An XML element. Prefixes of names are left out.
#[derive(Default, Debug)]
struct Element {
    name: String,
    attributes: Vec<(String, String)>,
    text: String,
    children: Vec<Element>,
}

impl Element {
    fn parse(xml: &str) -> Result<Element> {
        let damaged = || anyhow::anyhow!("The description inside this E57 file is damaged");
        let mut stack = vec![Element::default()];
        let mut rest = xml;
        while let Some(open) = rest.find('<') {
            if let Some(top) = stack.last_mut() {
                top.text += &unescape(&rest[..open]);
            }
            rest = &rest[open..];
            if let Some(r) = rest.strip_prefix("<![CDATA[") {
                let end = r.find("]]>").ok_or_else(damaged)?;
                stack.last_mut().ok_or_else(damaged)?.text += &r[..end];
                rest = &r[end + 3..];
                continue;
            }
            if let Some(r) = rest.strip_prefix("<!--") {
                rest = &r[r.find("-->").ok_or_else(damaged)? + 3..];
                continue;
            }
            // the end of the tag, not counting quoted text
            let mut quote = None;
            let end = rest
                .char_indices()
                .find(|&(_, c)| match (quote, c) {
                    (None, '"' | '\'') => {
                        quote = Some(c);
                        false
                    }
                    (Some(q), _) if q == c => {
                        quote = None;
                        false
                    }
                    (None, '>') => true,
                    _ => false,
                })
                .ok_or_else(damaged)?
                .0;
            let tag = &rest[1..end];
            rest = &rest[end + 1..];
            if tag.starts_with(['?', '!']) {
                continue;
            }
            if tag.starts_with('/') {
                let done = stack.pop().ok_or_else(damaged)?;
                stack.last_mut().ok_or_else(damaged)?.children.push(done);
                continue;
            }
            ensure!(stack.len() < 200, damaged());
            let (tag, closed) = tag.strip_suffix('/').map_or((tag, false), |t| (t, true));
            let name_end = tag.find(char::is_whitespace).unwrap_or(tag.len());
            let local = |n: &str| n.rsplit(':').next().unwrap_or(n).to_string();
            let mut e = Element { name: local(&tag[..name_end]), ..Default::default() };
            let mut a = tag[name_end..].trim();
            while let Some((key, r)) = a.split_once('=') {
                let r = r.trim_start();
                let q = r.chars().next().filter(|c| matches!(c, '"' | '\'')).ok_or_else(damaged)?;
                let close = r[1..].find(q).ok_or_else(damaged)? + 1;
                e.attributes.push((local(key.trim()), unescape(&r[1..close])));
                a = r[close + 1..].trim();
            }
            if closed {
                stack.last_mut().ok_or_else(damaged)?.children.push(e);
            } else {
                stack.push(e);
            }
        }
        ensure!(stack.len() == 1, damaged());
        stack.pop().and_then(|top| top.children.into_iter().next()).ok_or_else(damaged)
    }

    fn get(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.name == name)
    }

    fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    fn number(&self, name: &str) -> Option<f64> {
        self.attribute(name)?.trim().parse().ok()
    }

    /// The value of a number element. Integers may be stored scaled; an empty element means 0.
    fn value(&self) -> f64 {
        let v: f64 = self.text.trim().parse().unwrap_or(0.0);
        if self.attribute("type") == Some("ScaledInteger") {
            return v * self.number("scale").unwrap_or(1.0) + self.number("offset").unwrap_or(0.0);
        }
        v
    }

    fn child_value(&self, name: &str) -> Option<f64> {
        self.get(name).map(Element::value)
    }
}

fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

#[derive(Copy, Clone, Debug, PartialEq)]
enum Store {
    Single,
    Double,
    /// `bits` per value, counted from `min`
    Whole { bits: u32, min: i64 },
}

/// One number of a point record.
#[derive(Clone, Debug)]
struct Field {
    name: String,
    store: Store,
    scale: f64,
    offset: f64,
    /// Limits of the type.
    range: Option<(f64, f64)>,
}

impl Field {
    fn new(e: &Element) -> Result<Self> {
        let (mut scale, mut offset) = (1.0, 0.0);
        let range;
        let store = match e.attribute("type").unwrap_or("Float") {
            "Float" => {
                range = e.number("minimum").zip(e.number("maximum"));
                if e.attribute("precision") == Some("single") { Store::Single } else { Store::Double }
            }
            kind @ ("Integer" | "ScaledInteger") => {
                let whole = |n: &str, or: i64| e.attribute(n).and_then(|v| v.trim().parse::<i64>().ok()).unwrap_or(or);
                let (min, max) = (whole("minimum", i64::MIN), whole("maximum", i64::MAX));
                ensure!(max >= min, "The description inside this E57 file is damaged");
                if kind == "ScaledInteger" {
                    scale = e.number("scale").unwrap_or(1.0);
                    offset = e.number("offset").unwrap_or(0.0);
                }
                range = Some((min as f64 * scale + offset, max as f64 * scale + offset));
                Store::Whole { bits: 64 - max.wrapping_sub(min).cast_unsigned().leading_zeros(), min }
            }
            other => bail!("The E57 number type {other} is not supported"),
        };
        Ok(Self { name: e.name.clone(), store, scale, offset, range })
    }

    fn bits(&self) -> u64 {
        match self.store {
            Store::Single => 32,
            Store::Double => 64,
            Store::Whole { bits, .. } => bits as u64,
        }
    }
}

/// The values of one field, as far as they have been read.
#[derive(Default)]
struct Stream {
    bytes: Vec<u8>,
    /// Bits of the first byte that are used up already.
    used: u64,
}

impl Stream {
    fn available(&self, bits: u64) -> u64 {
        (self.bytes.len() as u64 * 8 - self.used).checked_div(bits).unwrap_or(u64::MAX)
    }

    /// Value `i`. The buffer has to have 16 spare bytes at the end.
    #[inline]
    fn value(&self, f: &Field, i: u64) -> f64 {
        match f.store {
            Store::Single => f32::from_bits(self.bytes.u32(i as usize * 4)) as f64,
            Store::Double => self.bytes.f64(i as usize * 8),
            Store::Whole { bits: 0, min } => min as f64 * f.scale + f.offset,
            Store::Whole { bits, min } => {
                let at = self.used + i * bits as u64;
                let (byte, shift) = ((at / 8) as usize, (at % 8) as u32);
                let mut v = self.bytes.u64(byte) >> shift;
                if bits + shift > 64 {
                    v |= (self.bytes[byte + 8] as u64) << (64 - shift);
                }
                if bits < 64 {
                    v &= (1 << bits) - 1;
                }
                min.wrapping_add(v as i64) as f64 * f.scale + f.offset
            }
        }
    }

    fn drop_values(&mut self, bits: u64, n: u64) {
        let at = self.used + bits * n;
        self.bytes.drain(..((at / 8) as usize).min(self.bytes.len()));
        self.used = at % 8;
    }
}

struct Scan {
    offset: u64,
    count: u64,
    fields: Vec<Field>,
    rotation: DQuat,
    translation: DVec3,
    /// Lowest value, factor to 0..255, and what to add before the digits after the point are cut off.
    colour: Option<[(f64, f64, f64); 3]>,
}

impl Scan {
    fn new(e: &Element) -> Result<Option<Self>> {
        let Some(points) = e.get("points") else { return Ok(None) };
        let whole = |n: &str| points.attribute(n).and_then(|v| v.trim().parse::<u64>().ok());
        let count = whole("recordCount").unwrap_or(0);
        if count == 0 {
            return Ok(None);
        }
        let offset = whole("fileOffset").context("The description inside this E57 file is damaged")?;
        let prototype = points.get("prototype").context("The description inside this E57 file is damaged")?;
        let fields: Vec<Field> = prototype.children.iter().map(Field::new).collect::<Result<_>>()?;
        let part = |of: &str, n: &str, or: f64| {
            e.get("pose").and_then(|p| p.get(of)).map_or(or, |p| p.child_value(n).unwrap_or(0.0))
        };
        let r = DQuat::from_xyzw(part("rotation", "x", 0.0), part("rotation", "y", 0.0), part("rotation", "z", 0.0), part("rotation", "w", 1.0));
        let rotation = if r.is_finite() && r.length() > 1e-6 { r.normalize() } else { DQuat::IDENTITY };
        let translation = DVec3::new(part("translation", "x", 0.0), part("translation", "y", 0.0), part("translation", "z", 0.0));
        let limits = e.get("colorLimits");
        let colour = |c: &str| {
            let f = fields.iter().find(|f| f.name == format!("color{c}"))?;
            let limit = |end: &str| limits.and_then(|l| l.child_value(&format!("color{c}{end}")));
            let (lo, hi) = limit("Minimum").zip(limit("Maximum")).or(f.range).unwrap_or((0.0, 255.0));
            Some(match f.store {
                _ if hi <= lo => (0.0, 1.0, 0.0),
                Store::Whole { .. } => (lo, 256.0 / (hi - lo + 1.0), 0.0),
                _ => (lo, 255.0 / (hi - lo), 0.5),
            })
        };
        let colour = colour("Red").zip(colour("Green")).zip(colour("Blue")).map(|((r, g), b)| [r, g, b]);
        Ok(Some(Self { offset, count, fields, rotation, translation, colour }))
    }

    fn find(&self, name: &str) -> Option<usize> {
        self.fields.iter().position(|f| f.name == name)
    }

    fn read(&self, blocks: &Blocks, thin: u32, progress: &Progress, out: &mut Vec<Sample>) -> Result<()> {
        let three = |a: &str, b: &str, c: &str| Some([self.find(a)?, self.find(b)?, self.find(c)?]);
        let cartesian = three("cartesianX", "cartesianY", "cartesianZ");
        let spherical = three("sphericalRange", "sphericalAzimuth", "sphericalElevation");
        let place = cartesian.or(spherical).context("A scan in this E57 file has no coordinates")?;
        let invalid = self.find(if cartesian.is_some() { "cartesianInvalidState" } else { "sphericalInvalidState" });
        let rgb = three("colorRed", "colorGreen", "colorBlue").zip(self.colour);
        let (intensity, class) = (self.find("intensity"), self.find("classification"));

        // the section starts with its length and the place of the first packet
        let start = blocks.logical(self.offset);
        let head = blocks.read(start, 32)?;
        ensure!(head[0] == 1, "The points of a scan in this E57 file are not where they should be");
        let end = start + head.u64(8);
        let mut at = blocks.logical(head.u64(16));
        let mut streams: Vec<Stream> = self.fields.iter().map(|_| Stream::default()).collect();
        let mut done = 0u64;
        while done < self.count {
            let window = blocks.read(at, WINDOW.min(end.saturating_sub(at)))?;
            let mut p = 0usize;
            while p + 4 <= window.len() {
                let len = window.u16(p + 2) as usize + 1;
                if p + len > window.len() {
                    break;
                }
                if window[p] == 1 {
                    let n = window.u16(p + 4) as usize;
                    ensure!(n == streams.len() && 6 + 2 * n <= len, "A scan in this E57 file is damaged");
                    let mut from = p + 6 + 2 * n;
                    for (k, s) in streams.iter_mut().enumerate() {
                        let size = window.u16(p + 6 + 2 * k) as usize;
                        ensure!(from + size <= p + len, "A scan in this E57 file is damaged");
                        s.bytes.extend_from_slice(&window[from..from + size]);
                        from += size;
                    }
                }
                p += len;
            }
            ensure!(p > 0, "A scan in this E57 file ends too early");
            at += p as u64;
            let ready = self.fields.iter().zip(&streams).map(|(f, s)| s.available(f.bits())).min().unwrap_or(0);
            let n = ready.min(self.count - done);
            if n > 0 {
                streams.iter_mut().for_each(|s| s.bytes.extend_from_slice(&[0; 16]));
                let value = |k: usize, i: u64| streams[k].value(&self.fields[k], i);
                let part: Vec<Sample> = (0..n)
                    .into_par_iter()
                    .filter(|&i| chosen(done + i, thin) && invalid.is_none_or(|k| value(k, i) == 0.0))
                    .filter_map(|i| {
                        let v = place.map(|k| value(k, i));
                        let own = if cartesian.is_some() {
                            DVec3::from_array(v)
                        } else {
                            let [range, azimuth, elevation] = v;
                            DVec3::new(elevation.cos() * azimuth.cos(), elevation.cos() * azimuth.sin(), elevation.sin()) * range
                        };
                        let pos = self.rotation * own + self.translation;
                        pos.is_finite().then(|| Sample {
                            pos,
                            intensity: intensity.map_or(0.0, |k| value(k, i) as f32),
                            rgb: rgb.map_or([0; 3], |(k, limits)| {
                                [0, 1, 2].map(|c| {
                                    let (lo, factor, half) = limits[c];
                                    ((value(k[c], i) - lo) * factor + half).clamp(0.0, 255.0) as u8
                                })
                            }),
                            class: class.map_or(0, |k| value(k, i).clamp(0.0, 255.0) as u8),
                        })
                    })
                    .collect();
                out.extend(part);
                for (f, s) in self.fields.iter().zip(&mut streams) {
                    s.bytes.truncate(s.bytes.len() - 16);
                    s.drop_values(f.bits(), n);
                }
                done += n;
                progress.add(n)?;
            }
            ensure!(at < end || done == self.count, "A scan in this E57 file ends too early");
        }
        Ok(())
    }
}

pub fn open(file: PointFile, progress: &Progress) -> Result<MemorySource> {
    ensure!(file.len >= 48, "This is not a valid E57 file");
    let head = file.read(0, 48)?;
    let size = head.u64(40);
    ensure!((64..=1 << 20).contains(&size), "This is not a valid E57 file (block size {size})");
    let blocks = Blocks { file: &file, size, damaged: AtomicU64::new(0) };
    let (xml_at, xml_len) = (head.u64(24), head.u64(32));
    ensure!(xml_len < 1 << 30 && xml_at < file.len, "This E57 file is damaged or not complete");
    let xml = blocks.read(blocks.logical(xml_at), xml_len).context("This E57 file is damaged or not complete")?;
    let root = Element::parse(&String::from_utf8_lossy(&xml))?;
    let mut scans = Vec::new();
    for s in root.get("data3D").map_or(&[][..], |d| &d.children) {
        scans.extend(Scan::new(s)?);
    }
    let count: u64 = scans.iter().map(|s| s.count).sum();
    ensure!(count > 0, "This file contains no points.");
    let thin = records::thinning(count, progress);
    progress.start("Reading points", count);
    let mut samples = Vec::with_capacity((count / thin as u64) as usize);
    let mut notes = Vec::new();
    let mut failed = 0;
    for s in &scans {
        let before = samples.len();
        if let Err(e) = s.read(&blocks, thin, progress, &mut samples) {
            progress.check()?;
            if scans.len() == 1 && samples.is_empty() {
                return Err(e);
            }
            failed += 1;
            let got = (samples.len() - before) as u64;
            notes.push(format!("{e:#}: {} of its {} points could be read.", text::count(got), text::count(s.count)));
        }
    }
    ensure!(!samples.is_empty(), "No points could be read from this file.");
    notes.truncate(3);
    let damaged = blocks.damaged.into_inner();
    if damaged > 0 {
        notes.push(format!("{} blocks of this file don't fit their checksum, so some points may be wrong.", text::count(damaged)));
    }
    let any = |name: &str| scans.iter().any(|s| s.find(name).is_some());
    let mut crs = root.get("coordinateMetadata").map(|c| Crs::from_text(c.text.trim())).unwrap_or_default();
    if crs.is_empty() {
        crs = crs_beside(&file.location);
    }
    let from = Origin {
        format_label: format!("E57 · {} scan{}", scans.len(), if scans.len() == 1 { "" } else { "s" }),
        count: if thin == 1 && failed == 0 { samples.len() as u64 } else { count },
        thinned: thin,
        has_rgb: scans.iter().any(|s| s.colour.is_some()),
        has_lines: false,
        has_intensity: any("intensity"),
        has_class: any("classification"),
        crs,
        file_size: file.len,
        location: file.location.clone(),
        notes,
    };
    MemorySource::from_samples(samples, from, progress)
}

#[cfg(test)]
mod tests {
    use super::super::open_path;
    use super::super::ply::tests::points;
    use super::*;

    #[test]
    fn checksum_is_the_known_one() {
        assert_eq!(crc32c(b"123456789"), 0xE306_9283);
        assert_eq!(crc32c(&[0; 32]), 0x8A91_36AA);
    }

    #[test]
    fn reads_xml() {
        let e = Element::parse(
            "<?xml version=\"1.0\"?><!-- a > b --><a xmlns:n='x'><n:b t=\"1 > 0\" type='ScaledInteger' scale='0.5'>4</n:b><c/><d><![CDATA[<x>&]]></d>&amp;</a>",
        )
        .unwrap();
        assert_eq!((e.name.as_str(), e.text.as_str(), e.children.len()), ("a", "&", 3));
        assert_eq!((e.child_value("b"), e.get("b").unwrap().attribute("t")), (Some(2.0), Some("1 > 0")));
        assert_eq!(e.get("d").unwrap().text, "<x>&");
        assert!(Element::parse("<a><b></a>").is_err());
    }

    /// Adds the checksums.
    fn pages(logical: &[u8]) -> Vec<u8> {
        logical
            .chunks(1020)
            .flat_map(|c| {
                let mut b = c.to_vec();
                b.resize(1020, 0);
                let sum = crc32c(&b);
                b.extend(sum.to_be_bytes());
                b
            })
            .collect()
    }

    /// Two scans with positions, 13-bit coordinates that run across packets, colours and gaps.
    #[test]
    fn puts_scans_together() {
        const N: usize = 4000;
        let physical = |l: usize| l / 1020 * 1024 + l % 1020;
        let mut file = vec![0u8; 48];
        let mut starts = Vec::new();
        for scan in 0..2 {
            starts.push(physical(file.len()));
            let head = file.len();
            file.resize(head + 32, 0);
            let first = physical(file.len());
            // bit stream for x, bytes for the others
            let mut bits = vec![0u8; (N * 13).div_ceil(8)];
            for i in 0..N {
                let v = (i * 2 + scan) as u32; // 0..8191 stands for -100 and up
                (0..13).filter(|b| v >> b & 1 == 1).for_each(|b| bits[(i * 13 + b) / 8] |= 1 << ((i * 13 + b) % 8));
            }
            let y: Vec<u8> = (0..N).flat_map(|i| (i as f32 * 0.5).to_le_bytes()).collect();
            let red: Vec<u8> = (0..N).map(|i| (i % 256) as u8).collect();
            let bad: Vec<u8> = (0..N.div_ceil(8)).map(|_| 0b1000_0000).collect(); // every eighth point is missing
            // fields with a single possible value have empty streams
            let all = [bits, y, vec![], red, vec![], vec![], bad];
            let mut at = [0usize; 7];
            while (0..7).any(|k| at[k] < all[k].len()) {
                let take: Vec<usize> = (0..7).map(|k| (all[k].len() - at[k]).min([777, 5000, 0, 1301, 0, 0, 333][k])).collect();
                let len = (6 + 14 + take.iter().sum::<usize>()).next_multiple_of(4);
                let begin = file.len();
                file.extend([1, 0]);
                file.extend((len as u16 - 1).to_le_bytes());
                file.extend(7u16.to_le_bytes());
                take.iter().for_each(|&t| file.extend((t as u16).to_le_bytes()));
                for k in 0..7 {
                    file.extend(&all[k][at[k]..at[k] + take[k]]);
                    at[k] += take[k];
                }
                file.resize(begin + len, 0);
            }
            let len = (file.len() - head) as u64;
            file[head] = 1;
            file[head + 8..head + 16].copy_from_slice(&len.to_le_bytes());
            file[head + 16..head + 24].copy_from_slice(&(first as u64).to_le_bytes());
        }
        let scan = |i: usize| {
            format!(
                "<vectorChild type=\"Structure\"><pose type=\"Structure\"><rotation type=\"Structure\"><w type=\"Float\">0.7071067811865476</w><x type=\"Float\"/><y type=\"Float\"/><z type=\"Float\">0.7071067811865476</z></rotation>\
                 <translation type=\"Structure\"><x type=\"Float\">{}</x><y type=\"Float\">2600000</y><z type=\"Float\">5</z></translation></pose>\
                 <points type=\"CompressedVector\" fileOffset=\"{}\" recordCount=\"{N}\"><prototype type=\"Structure\">\
                 <cartesianX type=\"ScaledInteger\" minimum=\"-100\" maximum=\"8091\" scale=\"0.01\"/><cartesianY type=\"Float\" precision=\"single\"/>\
                 <cartesianZ type=\"Integer\" minimum=\"3\" maximum=\"3\"/><colorRed type=\"Integer\" minimum=\"0\" maximum=\"255\"/>\
                 <colorGreen type=\"Integer\" minimum=\"7\" maximum=\"7\"/><colorBlue type=\"Integer\" minimum=\"9\" maximum=\"9\"/>\
                 <cartesianInvalidState type=\"Integer\" minimum=\"0\" maximum=\"1\"/></prototype></points></vectorChild>",
                640_000 + i * 5000, starts[i]
            )
        };
        let xml = format!("<?xml version=\"1.0\"?><e57Root type=\"Structure\"><data3D type=\"Vector\">{}{}</data3D><coordinateMetadata type=\"String\"><![CDATA[EPSG:32640]]></coordinateMetadata></e57Root>", scan(0), scan(1));
        let xml_at = physical(file.len());
        file.extend(xml.as_bytes());
        file[0..8].copy_from_slice(b"ASTM-E57");
        file[24..32].copy_from_slice(&(xml_at as u64).to_le_bytes());
        file[32..40].copy_from_slice(&(xml.len() as u64).to_le_bytes());
        file[40..48].copy_from_slice(&1024u64.to_le_bytes());
        let path = std::env::temp_dir().join("pcv_two.e57");
        let mut bytes = pages(&file);
        std::fs::write(&path, &bytes).unwrap();
        let src = open_path(&path, &Progress::default()).unwrap();
        assert_eq!((src.info().crs.epsg.as_deref(), src.info().point_count), (Some("32640"), 2 * N as u64 * 7 / 8));
        assert!(src.info().has_rgb && !src.info().has_intensity && src.info().notes.is_empty());
        let mut got = points(&*src);
        got.sort_by(|a, b| (a.0.x > 642_500.0, a.0.y).partial_cmp(&(b.0.x > 642_500.0, b.0.y)).unwrap());
        let wanted = (0..2 * N).filter(|i| i % N % 8 != 7).map(|i| {
            let (scan, i) = (i / N, i % N);
            // turned by 90 degrees and moved
            let x = (i * 2 + scan) as f64 * 0.01 - 1.0;
            (DVec3::new((640_000 + scan * 5000) as f64 - i as f64 * 0.5, 2_600_000.0 + x, 8.0), [(i % 256) as u8, 7, 9])
        });
        for (g, w) in got.iter().zip(wanted) {
            assert!((g.0 - w.0).length() < 1e-3 && g.1.iter().zip(w.1).all(|(a, b)| a.abs_diff(b) <= 0), "{g:?} {w:?}");
        }
        // a damaged block is reported
        bytes[3000] ^= 1;
        std::fs::write(&path, &bytes).unwrap();
        let src = open_path(&path, &Progress::default()).unwrap();
        assert!(src.info().notes[0].contains("checksum"), "{:?}", src.info().notes);
        std::fs::remove_file(&path).unwrap();
    }
}
