//! Addresses that stand for several clouds: a folder with tiles, and a virtual point cloud (`.vpc`), a list of tiles as QGIS
//! and PDAL write it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{bail, ensure, Context, Result};
use glam::DVec2;
use serde_json::Value;

use super::file::PointFile;
use super::location::Location;
use super::{potree, Progress, EXTENSIONS};

/// One of the clouds behind an address, with what a list of tiles tells about it.
#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    pub location: Location,
    pub points: Option<u64>,
    pub middle: Option<DVec2>,
}

impl From<Location> for Tile {
    fn from(location: Location) -> Self {
        Self { location, points: None, middle: None }
    }
}

/// The clouds behind an address. For most of them that is the address itself.
pub fn expand(location: &Location, progress: &Progress) -> Result<Vec<Tile>> {
    let ending = |e: &str| location.url_path().map_or_else(|| location.path().is_some_and(|p| has_ending(p, e)), |p| p.to_ascii_lowercase().ends_with(&format!(".{e}")));
    let all = if ending("vpc") {
        let data = PointFile::open(location)?.read_all_of("Reading the list of tiles", progress)?;
        tiles(&String::from_utf8_lossy(&data), location).with_context(|| format!("{} is not a virtual point cloud", location.name()))?
    } else if let Some(folder) = location.path().filter(|p| p.is_dir()) {
        if potree::find_metadata(folder)?.is_some() {
            return Ok(vec![location.clone().into()]);
        }
        clouds_in(folder)?.into_iter().map(|p| Location::File(p).into()).collect()
    } else {
        return Ok(vec![location.clone().into()]);
    };
    Ok(all)
}

fn has_ending(p: &Path, ending: &str) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case(ending))
}

/// Clouds in a folder, by name.
fn clouds_in(folder: &Path) -> Result<Vec<PathBuf>> {
    let is_cloud = |p: &PathBuf| {
        // text files and JSON files are often something else
        let known = EXTENSIONS.iter().any(|e| has_ending(p, e)) && !["txt", "csv", "json", "vpc"].iter().any(|e| has_ending(p, e));
        known && p.is_file() || p.is_dir() && potree::find_metadata(p).ok().flatten().is_some()
    };
    let read = std::fs::read_dir(folder).with_context(|| format!("Cannot open the folder {}", folder.display()))?;
    let mut inside: Vec<PathBuf> = read.flatten().map(|e| e.path()).filter(is_cloud).collect();
    if inside.is_empty() {
        bail!("This folder has no point clouds, and is no Potree 2.0 cloud either (metadata.json, hierarchy.bin and octree.bin).");
    }
    inside.sort();
    Ok(inside)
}

/// Files listed in a virtual point cloud: the data of each of its tiles, without overviews.
fn tiles(text: &str, list: &Location) -> Result<Vec<Tile>> {
    let value: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).context("it is not valid JSON")?;
    let features = value["features"].as_array().context("it has no list of tiles")?;
    let mut out: Vec<Tile> = Vec::new();
    let mut known: HashSet<String> = HashSet::new();
    for f in features {
        let Some(assets) = f["assets"].as_object() else { continue };
        let role = |a: &Value, r: &str| a["roles"].as_array().is_some_and(|all| all.iter().any(|v| v == r));
        let data = assets.get("data").or_else(|| assets.values().find(|a| role(a, "data"))).or_else(|| assets.values().find(|a| !role(a, "overview")));
        if let Some(href) = data.and_then(|a| a["href"].as_str()) {
            let location = beside(list, href);
            if known.insert(location.to_string()) {
                let p = &f["properties"];
                // west, south, (lowest,) east, north, (highest), in the coordinates of the points
                let b: Vec<f64> = p["proj:bbox"].as_array().map(|b| b.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
                let half = b.len() / 2;
                let middle = (matches!(b.len(), 4 | 6)).then(|| DVec2::new(b[0] + b[half], b[1] + b[half + 1]) * 0.5).filter(|m| m.is_finite());
                out.push(Tile { location, points: p["pc:count"].as_u64(), middle });
            }
        }
    }
    ensure!(!out.is_empty(), "it lists no files");
    Ok(out)
}

/// An address written in a file, seen from the place of that file.
fn beside(list: &Location, href: &str) -> Location {
    let own = Location::parse(href);
    if own.is_url() || own.path().is_some_and(Path::is_absolute) || href.starts_with("\\\\") || href.get(1..3).is_some_and(|c| c == ":\\" || c == ":/") {
        return own;
    }
    let mut at = list.folder();
    let parts: Vec<&str> = href.split(['/', '\\']).filter(|p| !p.is_empty() && *p != ".").collect();
    for p in parts {
        at = match (&at, p) {
            (_, "..") => at.folder(),
            (Location::File(folder), p) => Location::File(folder.join(p)),
            (Location::Url(_), p) => Location::parse(&format!("{}/{p}", at.to_string().trim_end_matches('/'))),
        };
    }
    at
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_of_tiles_becomes_their_files() {
        let text = r#"{"type":"FeatureCollection","features":[
            {"type":"Feature","assets":{"data":{"href":"./tiles/a.copc.laz","roles":["data"]},"overview":{"href":"./o.copc.laz","roles":["overview"]}}},
            {"type":"Feature","assets":{"overview":{"href":"./o.copc.laz","roles":["overview"]},"points":{"href":"../b.laz","roles":["data"]}}},
            {"type":"Feature","properties":{"pc:count":7,"proj:bbox":[10,20,0,30,60,5]},"assets":{"data":{"href":"https://h.net/c.copc.laz"}}},
            {"type":"Feature","assets":{"data":{"href":"D:\\survey\\d.laz"}}}]}"#;
        let names = |l: &Location| tiles(text, l).unwrap().iter().map(|t| t.location.to_string().replace('\\', "/")).collect::<Vec<_>>();
        let here = names(&Location::File(PathBuf::from("/data/area/all.vpc")));
        assert_eq!(here, ["/data/area/tiles/a.copc.laz", "/data/b.laz", "https://h.net/c.copc.laz", "D:/survey/d.laz"]);
        let c = &tiles(text, &Location::parse("/a.vpc")).unwrap()[2];
        assert_eq!((c.points, c.middle), (Some(7), Some(DVec2::new(20.0, 40.0))));
        let there = names(&Location::parse("https://h.net/x/all.vpc"));
        assert_eq!(there[..2], ["https://h.net/x/tiles/a.copc.laz", "https://h.net/b.laz"]);
        assert!(tiles("{}", &Location::parse("/a.vpc")).is_err() && tiles(r#"{"features":[]}"#, &Location::parse("/a.vpc")).is_err());
    }

    #[test]
    fn a_folder_stands_for_what_is_in_it() {
        let d = std::env::temp_dir().join(format!("pcv_many_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert!(expand(&Location::File(d.clone()), &Progress::default()).is_err());
        for n in ["b.laz", "a.copc.laz", "readme.txt", "c.E57", "x.json"] {
            std::fs::write(d.join(n), "x").unwrap();
        }
        let names: Vec<String> = expand(&Location::File(d.clone()), &Progress::default()).unwrap().iter().map(|t| t.location.name()).collect();
        assert_eq!(names, ["a.copc.laz", "b.laz", "c.E57"]);
        let one = Location::File(d.join("b.laz"));
        assert_eq!(expand(&one, &Progress::default()).unwrap(), [one.into()]);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
