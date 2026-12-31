//! What it costs to open clouds. COPC and Potree clouds are read while they are looked at. All others are read completely into
//! memory: with thousands of tiles, that can be far more than a computer has, or weeks of downloading.

use anyhow::Result;
use glam::DVec2;

use super::file::PointFile;
use super::las::LasHeader;
use super::many::Tile;
use super::memory::MIN_POINTS;
use super::Progress;
use crate::stream::in_parallel;

/// Bytes that a point takes in memory, and while its octree is built.
const KEPT: u64 = 20;
const BUILD: u64 = 40;
/// Nobody has to be asked before this much is downloaded.
const DOWNLOAD: u64 = 1 << 30;
/// From a server, more than this is not worth waiting for to see one of many points.
const FAR_TOO_MUCH: u64 = 40 << 30;
/// So many files are looked at. If there are more, these stand for the others.
const LOOKS: (usize, usize) = (4000, 32);

/// What there is to say before clouds are opened.
#[derive(Clone, Debug, PartialEq)]
pub struct Cost {
    /// All clouds, and those that have to be read completely.
    pub clouds: usize,
    pub whole: usize,
    /// What the latter have together.
    pub points: u64,
    pub bytes: u64,
    /// Not all of them were looked at.
    pub estimated: bool,
    pub remote: bool,
    /// Points that there is room for.
    pub room: u64,
    /// Only one of so many points can be shown, or nothing if it makes no sense to read them all.
    pub thin: Option<u32>,
    /// The clouds next to each other in the middle that fit, and all that don't have to be read completely.
    pub part: Vec<usize>,
}

/// Files that take a while because they have to be read completely, every time that they are opened.
#[derive(Clone, Debug, PartialEq)]
pub struct Slow {
    /// How many there are, and the name of the first one.
    pub files: usize,
    pub name: String,
    pub points: u64,
    /// Points that the free memory has room for.
    pub room: u64,
    /// All of them are LAS or LAZ files, which can be converted.
    pub las: bool,
}

/// Points that a processor core reads from a LAZ file in a second, less what is lost when many of them share the work.
const A_SECOND: u64 = 600_000;
/// Nobody minds to wait this long, in seconds.
const SOON: u64 = 3;

/// Looks at the files that have to be read completely. None if they are open in a moment anyway.
pub fn slow(tiles: &[Tile], whole: &[bool], free: u64, cores: usize) -> Option<Slow> {
    let read: Vec<&Tile> = tiles.iter().zip(whole).filter(|(_, w)| **w).map(|(t, _)| t).collect();
    let first = read.first()?;
    // a few of them are enough to know what the others are like
    let looks: Vec<Look> = read.iter().take(16).filter_map(|t| look(t).ok()).collect();
    let points = looks.iter().map(|l| l.points).sum::<u64>().checked_div(looks.len() as u64)?.saturating_mul(read.len() as u64);
    // several files are built one after the other
    let room = (free / 10 * 6 / if read.len() == 1 { KEPT + BUILD } else { KEPT }).max(MIN_POINTS);
    let long = points > A_SECOND * cores as u64 * SOON;
    (long || points > room).then(|| Slow { files: read.len(), name: first.location.name(), points, room, las: looks.iter().all(|l| l.las) })
}

/// What the start of a file tells.
#[derive(Copy, Clone, Default)]
struct Look {
    las: bool,
    whole: bool,
    points: u64,
    bytes: u64,
    middle: Option<DVec2>,
}

/// True if the name says that a cloud opens at once.
pub fn opens_at_once(t: &Tile) -> bool {
    let name = t.location.name().to_ascii_lowercase();
    name.ends_with(".copc.laz") || name == "metadata.json" || t.location.path().is_some_and(|p| p.is_dir())
}

fn look(t: &Tile) -> Result<Look> {
    let file = PointFile::open(&t.location)?;
    let start = file.read(0, file.len.min(589))?;
    if !start.starts_with(b"LASF") {
        // the other formats take about this much for a point
        return Ok(Look { las: false, whole: true, points: file.len / 25, bytes: file.len, middle: None });
    }
    let h = LasHeader::parse(&start)?;
    // the description of a COPC file comes right behind the header
    let at = h.header_size as usize + 2;
    let copc = h.compressed && start.get(at..at + 4) == Some(b"copc");
    let middle = Some(h.bounds.center().truncate()).filter(|m| m.is_finite());
    Ok(Look { las: true, whole: !copc, points: h.point_count, bytes: file.len, middle })
}

/// Looks at clouds before they are opened. Tells which of them have to be read completely, and what is to be said about that
/// if it is a lot. `free` is the memory that is left.
pub fn of(tiles: &[Tile], free: u64, threads: usize, progress: &Progress) -> Result<(Vec<bool>, Option<Cost>)> {
    let candidates: Vec<usize> = (0..tiles.len()).filter(|i| !opens_at_once(&tiles[*i])).collect();
    let mut whole = vec![false; tiles.len()];
    let remote = candidates.iter().any(|i| tiles[*i].location.is_url());
    // a single file on a disk is thinned out if it has to be, and the window says so
    if candidates.is_empty() || candidates.len() == 1 && !remote {
        candidates.iter().for_each(|i| whole[*i] = true);
        return Ok((whole, None));
    }
    let looks = candidates.len().min(if remote { LOOKS.1 } else { LOOKS.0 });
    let chosen: Vec<usize> = (0..looks).map(|i| candidates[i * candidates.len() / looks]).collect();
    progress.start("Looking at the files", looks as u64);
    let found = in_parallel(&chosen, threads, |i| {
        progress.add(1)?;
        // one that can't be opened now is taken for one like the others; what is wrong with it is told later
        Ok(look(&tiles[*i]).ok())
    });
    let found: Vec<Option<Look>> = found.into_iter().collect::<Result<_>>()?;
    let read: Vec<&Look> = found.iter().flatten().filter(|l| l.whole).collect();
    if read.is_empty() {
        return Ok((whole, None));
    }
    let mean = |f: fn(&Look) -> u64| read.iter().map(|l| f(l)).sum::<u64>() / read.len() as u64;
    let usual = Look { las: true, whole: true, points: mean(|l| l.points), bytes: mean(|l| l.bytes), middle: None };
    // those that were not looked at are like the others
    let mut all = vec![usual; tiles.len()];
    chosen.iter().zip(&found).for_each(|(i, l)| all[*i] = l.unwrap_or(usual));
    for i in candidates {
        whole[i] = all[i].whole;
        all[i].points = tiles[i].points.unwrap_or(all[i].points);
        all[i].middle = all[i].middle.or(tiles[i].middle);
    }
    let cost = judge(&all, &whole, free, remote).map(|c| Cost { estimated: looks < c.whole, ..c });
    Ok((whole, cost))
}

fn judge(all: &[Look], whole: &[bool], free: u64, remote: bool) -> Option<Cost> {
    let read: Vec<usize> = (0..all.len()).filter(|i| whole[*i]).collect();
    let sum = |f: fn(&Look) -> u64| read.iter().map(|i| f(&all[*i])).sum::<u64>();
    let (points, bytes) = (sum(|l| l.points), sum(|l| l.bytes));
    let largest = read.iter().map(|i| all[*i].points).max()?;
    let memory = (free / 10 * 6).max(1);
    let needs = |points: u64, largest: u64| points.saturating_mul(KEPT).saturating_add(largest.saturating_mul(BUILD));
    let fits = needs(points, largest) <= memory;
    if fits && !(remote && bytes > DOWNLOAD) {
        return None;
    }
    let thin = needs(points, largest).div_ceil(memory).min(u32::MAX as u64) as u32;
    let thin = (fits || !remote || bytes <= FAR_TOO_MUCH).then_some(thin);

    // from the middle outwards; without places, the order of the names has to do
    let mut order: Vec<(f64, usize)> = {
        let mut x: Vec<f64> = read.iter().filter_map(|i| all[*i].middle).map(|m| m.x).collect();
        let mut y: Vec<f64> = read.iter().filter_map(|i| all[*i].middle).map(|m| m.y).collect();
        x.sort_unstable_by(f64::total_cmp);
        y.sort_unstable_by(f64::total_cmp);
        let middle = (!x.is_empty()).then(|| DVec2::new(x[x.len() / 2], y[y.len() / 2]));
        let away = |i: usize| all[i].middle.zip(middle).map_or(f64::INFINITY, |(a, b)| a.distance(b));
        read.iter().map(|&i| (away(i), i)).collect()
    };
    order.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut n, mut down, mut top) = (0, 0, 0);
    let mut part: Vec<usize> = (0..all.len()).filter(|i| !whole[*i]).collect();
    for (_, i) in order {
        (n, down, top) = (n + all[i].points, down + all[i].bytes, top.max(all[i].points));
        if needs(n, top) > memory || remote && down > DOWNLOAD {
            break;
        }
        part.push(i);
    }
    part.sort_unstable();
    Some(Cost { clouds: all.len(), whole: read.len(), points, bytes, estimated: false, remote, room: memory / KEPT, thin, part })
}

#[cfg(test)]
mod tests {
    use super::super::{location::Location, synthetic};
    use super::*;

    /// 10 x 10 tiles.
    fn tiles(points: u64, bytes: u64) -> Vec<Look> {
        (0..100).map(|i| Look { las: true, whole: true, points, bytes, middle: Some(DVec2::new((i % 10) as f64, (i / 10) as f64)) }).collect()
    }

    #[test]
    fn only_what_is_too_much_is_worth_a_question() {
        const GB: u64 = 1 << 30;
        let whole = [true; 100];
        assert_eq!(judge(&tiles(1_000_000, 5_000_000), &whole, 16 * GB, false), None);
        // 100 tiles of 50 million points for 16 GB
        let all = tiles(50_000_000, 250_000_000);
        let c = judge(&all, &whole, 16 * GB, false).unwrap();
        assert_eq!((c.points, c.whole, c.thin), (5_000_000_000, 100, Some(10)));
        // the part is next to each other in the middle
        assert!((5..12).contains(&c.part.len()), "{:?}", c.part);
        assert!(c.part.iter().all(|i| all[*i].middle.unwrap().distance(DVec2::splat(5.0)) < 2.0));
        // small enough for the memory, but a long download
        let c = judge(&tiles(1_000_000, 50_000_000), &whole, 16 * GB, true).unwrap();
        assert_eq!((c.thin, c.part.len()), (Some(1), 21));
        // nobody waits for terabytes
        let c = judge(&tiles(2_000_000_000, 10 * GB), &whole, 16 * GB, true).unwrap();
        assert!(c.thin.is_none() && c.part.is_empty());
        // tiles that open at once are always there
        let mut some = whole;
        some[..40].fill(false);
        let c = judge(&all, &some, 16 * GB, false).unwrap();
        assert!(c.whole == 60 && (0..40).all(|i| c.part.contains(&i)));
    }

    #[test]
    fn copc_files_are_known_by_what_is_in_them() {
        let d = std::env::temp_dir().join(format!("pcv_cost_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        // the names tell nothing here
        synthetic::write_copc(&d.join("a.laz"), 20_000).unwrap();
        synthetic::write_las(&d.join("b.las"), &synthetic::scene(3000)).unwrap();
        std::fs::write(d.join("c.laz"), "nothing").unwrap();
        // d.las is missing
        let tiles: Vec<Tile> = ["a.laz", "b.las", "c.laz", "d.las"].map(|n| Location::File(d.join(n)).into()).to_vec();
        let (whole, cost) = of(&tiles, 1 << 34, 2, &Progress::default()).unwrap();
        assert_eq!((whole, cost), (vec![false, true, true, true], None));
        // hardly any memory
        let cost = of(&tiles, 100_000, 2, &Progress::default()).unwrap().1.unwrap();
        assert_eq!((cost.clouds, cost.whole, cost.points, cost.estimated), (4, 3, 4500, false));
        assert!(cost.thin == Some(4) && cost.part.contains(&0));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn copc_is_suggested_where_it_helps() {
        let folder = std::env::temp_dir();
        let (las, other) = (folder.join("pcv_slow.las"), folder.join("pcv_slow.ply"));
        synthetic::write_las(&las, &synthetic::scene(5000)).unwrap();
        std::fs::write(&other, vec![b'x'; 100_000]).unwrap();
        let tile = |p: &std::path::Path| Tile::from(Location::File(p.to_path_buf()));
        let free = 16 << 30;
        // open in a moment
        assert_eq!(slow(&[tile(&las)], &[true], free, 8), None);
        // on a computer that needs very long for them
        let s = slow(&[tile(&las), tile(&las)], &[true, true], free, 0).unwrap();
        assert_eq!((s.files, s.points, s.las, s.name.as_str()), (2, 10_000, true, "pcv_slow.las"));
        assert!(s.room > slow(&[tile(&las)], &[true], free, 0).unwrap().room);
        assert!(!slow(&[tile(&las), tile(&other)], &[true, true], free, 0).unwrap().las);
        // what opens at once doesn't count, and neither does what is not there
        assert_eq!(slow(&[tile(&las)], &[false], free, 0), None);
        assert_eq!(slow(&[tile(&folder.join("pcv_not_there.las"))], &[true], free, 0), None);
        drop((std::fs::remove_file(&las), std::fs::remove_file(&other)));
    }
}
