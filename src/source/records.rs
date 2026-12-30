//! Reading large files piece by piece on all cores: fixed-size records and lines of text.

use anyhow::{Context, Result};
use rayon::prelude::*;

use super::file::PointFile;
use super::memory::{affordable_points, chosen, Sample};
use super::Progress;

/// Memory needed per point from reading to the finished octree.
const BUILD_BYTES: u64 = 64;
/// Bytes read as one piece.
const PIECE: u64 = 4 << 20;
/// A longer line is not a line of a point cloud.
const LONGEST_LINE: u64 = 1 << 20;

/// Only one of this many points can be kept, given how many there are.
pub fn thinning(count: u64, progress: &Progress) -> u32 {
    (count.div_ceil(affordable_points(BUILD_BYTES)) as u32).max(progress.thinning())
}

/// Reads `count` records of `size` bytes from `start` on. `parse` returns nothing for records without a usable point.
pub fn fixed(
    file: &PointFile,
    start: u64,
    size: usize,
    count: u64,
    thin: u32,
    progress: &Progress,
    parse: impl Fn(&[u8]) -> Option<Sample> + Sync,
) -> Result<Vec<Sample>> {
    let per_piece = (PIECE / size as u64).max(1);
    progress.start("Reading points", count);
    let parts: Vec<Vec<Sample>> = (0..count.div_ceil(per_piece))
        .into_par_iter()
        .map(|i| {
            let first = i * per_piece;
            let n = per_piece.min(count - first);
            progress.check()?;
            let data = file.read(start + first * size as u64, n * size as u64)?;
            let out = data
                .chunks_exact(size)
                .enumerate()
                .filter(|(k, _)| chosen(first + *k as u64, thin))
                .filter_map(|(_, r)| parse(r))
                .collect();
            progress.add(n)?;
            Ok(out)
        })
        .collect::<Result<_>>()?;
    Ok(parts.concat())
}

/// Hands the lines between two places of a text file to `parse`, together with a number for thinning. The numbers
/// grow by one from line to line inside a piece. The results come back in file order.
pub fn lines<T: Send>(
    file: &PointFile,
    range: std::ops::Range<u64>,
    progress: &Progress,
    parse: impl Fn(&mut dyn Iterator<Item = (u64, &[u8])>) -> T + Sync,
) -> Result<Vec<T>> {
    let count = (range.end - range.start).div_ceil(PIECE);
    (0..count)
        .into_par_iter()
        .map(|i| {
            progress.check()?;
            let first = range.start + i * PIECE;
            let last = (first + PIECE).min(range.end);
            let data = whole_lines(file, first, last, &range)?;
            // far apart, so that the pieces don't all leave out the same places
            let numbers = i * (1 << 40)..;
            let out = parse(&mut numbers.zip(split_lines(&data)));
            progress.add(last - first)?;
            Ok(out)
        })
        .collect()
}

/// The lines that begin between `first` and `last`, however far they reach.
fn whole_lines(file: &PointFile, first: u64, last: u64, range: &std::ops::Range<u64>) -> Result<Vec<u8>> {
    // one byte earlier, to see whether a line begins right at `first`
    let from = if first > range.start { first - 1 } else { first };
    let mut more = 4096;
    loop {
        let to = (last + more).min(range.end);
        let mut data = file.read(from, to - from)?;
        let begin = if first > range.start {
            match data.iter().position(|&b| b == b'\n') {
                Some(p) if from + (p as u64) + 1 < last => p + 1,
                _ => return Ok(Vec::new()), // the piece lies inside one long line
            }
        } else {
            0
        };
        // the last line ends with the first line break at or after `last - 1`
        let tail = (last - 1 - from) as usize;
        match data[tail..].iter().position(|&b| b == b'\n') {
            Some(p) => data.truncate(tail + p + 1),
            None if to < range.end && more < LONGEST_LINE => {
                more *= 16;
                continue;
            }
            None => {}
        }
        data.drain(..begin);
        return Ok(data);
    }
}

pub fn split_lines(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    data.split(|&b| b == b'\n').map(|l| l.strip_suffix(b"\r").unwrap_or(l)).filter(|l| !l.is_empty())
}

/// Where line `n` after `start` begins (or the end of the file, if there are fewer).
pub fn skip_lines(file: &PointFile, start: u64, n: u64) -> Result<u64> {
    if n == 0 {
        return Ok(start);
    }
    let pieces = (file.len - start).div_ceil(PIECE);
    let read = |i: u64| {
        let at = start + i * PIECE;
        file.read(at, PIECE.min(file.len - at)).context("The file cannot be read")
    };
    let mut left = n;
    // a group of pieces at a time, so that nothing is read far beyond the wanted line
    let group = rayon::current_num_threads() as u64 * 4;
    for g in 0..pieces.div_ceil(group) {
        let ids = g * group..((g + 1) * group).min(pieces);
        let counts: Vec<u64> = ids
            .clone()
            .into_par_iter()
            .map(|i| Ok(read(i)?.iter().filter(|&&b| b == b'\n').count() as u64))
            .collect::<Result<_>>()?;
        for (i, c) in ids.zip(counts) {
            if c < left {
                left -= c;
                continue;
            }
            let data = read(i)?;
            let at = data.iter().enumerate().filter(|(_, &b)| b == b'\n').nth(left as usize - 1);
            return Ok(start + i * PIECE + at.map_or(0, |(p, _)| p as u64 + 1));
        }
    }
    Ok(file.len)
}

/// The numbers of a line. Stops at the first text that is not a number.
#[inline]
pub fn number(text: &[u8], decimal_comma: bool) -> Option<f64> {
    let text = text.trim_ascii();
    let text = text.strip_prefix(b"\"").and_then(|t| t.strip_suffix(b"\"")).unwrap_or(text);
    if decimal_comma && text.contains(&b',') {
        let s: String = text.iter().map(|&b| if b == b',' { '.' } else { b as char }).collect();
        return s.parse().ok();
    }
    std::str::from_utf8(text).ok()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::super::location::Location;
    use super::*;

    #[test]
    fn every_line_is_read_once() {
        // lines of all lengths, so that piece ends fall on every place of a line
        let path = std::env::temp_dir().join("pcv_lines.txt");
        let mut text = String::new();
        let mut wanted = Vec::new();
        let mut i = 0u64;
        while text.len() < 3 * PIECE as usize {
            wanted.push(i);
            text += &format!("{i}{}\n", " ".repeat((i % 97) as usize));
            i += 1;
        }
        text += &i.to_string(); // no line break at the end
        wanted.push(i);
        std::fs::write(&path, &text).unwrap();
        let file = PointFile::open(&Location::File(path.clone())).unwrap();
        for start in [0, 2, 4, PIECE / 2] {
            // from the next line on
            let from = if start == 0 { 0 } else { start + text[start as usize..].find('\n').unwrap() as u64 + 1 };
            let got: Vec<u64> = lines(&file, from..file.len, &Progress::default(), |l| {
                l.map(|(_, t)| number(t, false).unwrap() as u64).collect::<Vec<_>>()
            })
            .unwrap()
            .concat();
            assert_eq!(got.first(), wanted.get(text[..from as usize].matches('\n').count()));
            assert_eq!(got, wanted[wanted.len() - got.len()..]);
        }
        for n in [1u64, 5, 1000, i - 1] {
            let at = skip_lines(&file, 0, n).unwrap() as usize;
            assert!(text[at..].starts_with(&format!("{n}")), "{n}");
        }
        assert_eq!(skip_lines(&file, 0, i + 50).unwrap(), file.len);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn numbers_in_all_notations() {
        assert_eq!(number(b" 640000.125 ", false), Some(640000.125));
        assert_eq!(number(b"-1.5e3", false), Some(-1500.0));
        assert_eq!(number(b"12,75", true), Some(12.75));
        assert_eq!(number(b"\"7\"", false), Some(7.0));
        assert_eq!(number(b"abc", false), None);
    }
}
