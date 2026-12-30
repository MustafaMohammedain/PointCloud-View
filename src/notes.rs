//! Notes: marked places in a cloud with a title and a text. They are stored next to the cloud in `<name>.inspection.json`,
//! the format that Point Cloud Viewer uses too. There they are called findings and have a category and a severity. This
//! program leaves those as they are.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result};
use glam::DVec3;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::octree::Aabb;
use crate::source::location::Location;
use crate::system;

const FILE_SUFFIX: &str = ".inspection.json";
const FORMAT: &str = "point-cloud-viewer-inspection";
/// Changes are saved when nothing more has been typed for this long.
const SAVE_AFTER: Duration = Duration::from_millis(700);
const TRY_AGAIN: Duration = Duration::from_secs(5);

/// Local time as YYYY-MM-DDTHH:MM:SS.
pub fn now() -> String {
    let [y, mo, d, h, mi, s] = system::local_time();
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}")
}

/// A camera position as Point Cloud Viewer stores it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedView {
    pub position: [f64; 3],
    pub focal: [f64; 3],
    #[serde(default = "up")]
    pub up: [f64; 3],
    #[serde(default)]
    pub parallel: bool,
    /// Half the height of a parallel picture in metres.
    #[serde(default)]
    pub scale: f64,
    /// Vertical field of view in degrees.
    #[serde(default = "angle")]
    pub angle: f64,
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

fn up() -> [f64; 3] {
    [0.0, 0.0, 1.0]
}

fn angle() -> f64 {
    45.0
}

fn point_kind() -> String {
    "point".into()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub id: String,
    /// "point" or "box"
    #[serde(default = "point_kind")]
    pub kind: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    /// East, north, elevation; the centre of a box.
    pub position: [f64; 3],
    /// Length, width and height of a box in metres.
    #[serde(default)]
    pub size: Option<[f64; 3]>,
    /// Direction of the length, clockwise from north in degrees.
    #[serde(default)]
    pub bearing: f64,
    #[serde(default)]
    pub view: Option<SavedView>,
    #[serde(default = "now")]
    pub created: String,
    #[serde(default = "now")]
    pub updated: String,
    /// What other programs have added stays in the file.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

impl Note {
    pub fn new(id: String, place: DVec3) -> Self {
        let time = now();
        // Point Cloud Viewer looks for these
        let other = [("category", "Other"), ("severity", "Medium")].map(|(k, v)| (k.to_string(), Value::from(v)));
        Self {
            id,
            kind: point_kind(),
            title: String::new(),
            description: String::new(),
            position: place.to_array(),
            size: None,
            bearing: 0.0,
            view: None,
            created: time.clone(),
            updated: time,
            other: other.into_iter().collect(),
        }
    }

    pub fn box_size(&self) -> Option<DVec3> {
        self.size.filter(|_| self.kind == "box").map(DVec3::from_array)
    }

    pub fn center(&self) -> DVec3 {
        DVec3::from_array(self.position)
    }

    /// Corners of a box: four at the bottom, then four at the top in the same order.
    pub fn corners(&self) -> Option<[DVec3; 8]> {
        let half = self.box_size()? * 0.5;
        let (sin, cos) = self.bearing.to_radians().sin_cos();
        let (along, across) = (DVec3::new(sin, cos, 0.0) * half.x, DVec3::new(cos, -sin, 0.0) * half.y);
        let ring = [along + across, along - across, -along - across, -along + across];
        Some(std::array::from_fn(|i| self.center() + ring[i % 4] + DVec3::Z * if i < 4 { -half.z } else { half.z }))
    }

    /// Where its label goes: the top of a box.
    pub fn label_place(&self) -> DVec3 {
        self.center() + DVec3::Z * self.box_size().map_or(0.0, |s| s.z * 0.5)
    }

    pub fn bounds(&self) -> Aabb {
        let mut b = Aabb::new(self.center(), self.center());
        self.corners().into_iter().flatten().for_each(|c| b.include(c));
        b
    }

    fn is_usable(&self) -> bool {
        self.position.iter().all(|v| v.is_finite()) && self.size.is_none_or(|s| s.iter().all(|v| v.is_finite()))
    }
}

/// The other parts of the file, kept as they are.
#[derive(Clone, Debug, Default, PartialEq)]
struct Rest {
    top: Map<String, Value>,
    /// Entries of the list that this program doesn't understand.
    entries: Vec<Value>,
}

struct Content {
    list: Vec<Note>,
    rest: Rest,
}

fn parse(text: &str) -> Result<Content> {
    let value: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).context("it is not valid JSON")?;
    let Value::Object(mut top) = value else { anyhow::bail!("it holds no notes") };
    let list = match top.remove("findings") {
        Some(Value::Array(l)) => l,
        None | Some(Value::Null) => Vec::new(),
        Some(_) => anyhow::bail!("its notes are not a list"),
    };
    let mut out = Content { list: Vec::new(), rest: Rest { top, entries: Vec::new() } };
    for entry in list {
        // an empty value is as good as a missing one
        let mut cleaned = entry.clone();
        if let Value::Object(m) = &mut cleaned {
            m.retain(|_, v| !v.is_null());
        }
        match serde_json::from_value::<Note>(cleaned) {
            Ok(f) if f.is_usable() => out.list.push(f),
            _ => out.rest.entries.push(entry),
        }
    }
    Ok(out)
}

/// Tells whether a file has been changed by someone else.
type Stamp = Option<(SystemTime, u64)>;

fn stamp(path: &Path) -> Stamp {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// The notes of one cloud and the file they are stored in.
pub struct Notes {
    pub list: Vec<Note>,
    pub path: PathBuf,
    cloud: String,
    rest: Rest,
    seen: Stamp,
    /// The file could not be read. It is set aside before anything is written.
    unreadable: bool,
    removed: HashSet<String>,
    changed: Option<Instant>,
    /// Something the user should know about the file.
    pub message: Option<String>,
    /// The last attempt to save failed.
    pub error: Option<String>,
}

impl Notes {
    /// Loads the notes of a cloud, or starts with none.
    pub fn open(cloud: &Location, display_name: &str) -> Self {
        Self::open_in(cloud, display_name, &system::documents().join("PointCloud View"))
    }

    fn open_in(cloud: &Location, display_name: &str, documents: &Path) -> Self {
        let beside = beside(cloud, display_name);
        let own = own_place(cloud, display_name, documents);
        // notes that could not be saved next to the cloud were kept in the documents; the newer file counts
        let time = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        let path = match beside {
            Some(p) if !own.exists() || time(&p) >= time(&own) => p,
            _ => own,
        };
        let mut notes = Self {
            list: Vec::new(),
            seen: stamp(&path),
            path,
            cloud: cloud.name(),
            rest: Rest::default(),
            unreadable: false,
            removed: HashSet::new(),
            changed: None,
            message: None,
            error: None,
        };
        if notes.seen.is_none() {
            return notes;
        }
        let read = std::fs::read_to_string(&notes.path).context("it cannot be opened").and_then(|t| parse(&t));
        let name = notes.file_name();
        match read {
            Ok(content) => {
                if !content.rest.entries.is_empty() {
                    notes.message = Some(format!(
                        "{} of the entries in {name} cannot be read. They stay in the file as they are.",
                        content.rest.entries.len()
                    ));
                }
                notes.list = content.list;
                notes.rest = content.rest;
            }
            Err(e) => {
                notes.unreadable = true;
                notes.message = Some(format!(
                    "{name} cannot be read ({e:#}). It is not touched. If you add notes here, it is kept under another name first."
                ));
            }
        }
        notes
    }

    pub fn file_name(&self) -> String {
        self.path.file_name().map_or_else(String::new, |n| n.to_string_lossy().to_string())
    }

    pub fn next_id(&self) -> String {
        let used = self.list.iter().map(|f| &f.id).chain(&self.removed);
        let last = used.filter_map(|id| id.strip_prefix("F-")?.parse::<u32>().ok()).max().unwrap_or(0);
        format!("F-{:03}", last + 1)
    }

    pub fn get(&self, id: &str) -> Option<&Note> {
        self.list.iter().find(|f| f.id == id)
    }

    pub fn add(&mut self, f: Note) {
        self.removed.remove(&f.id);
        self.list.push(f);
        self.touch();
    }

    /// Puts a removed note back where it was.
    pub fn restore(&mut self, at: usize, f: Note) {
        self.removed.remove(&f.id);
        self.list.insert(at.min(self.list.len()), f);
        self.touch();
    }

    pub fn remove(&mut self, id: &str) -> Option<(usize, Note)> {
        let at = self.list.iter().position(|f| f.id == id)?;
        let f = self.list.remove(at);
        self.removed.insert(f.id.clone());
        self.touch();
        Some((at, f))
    }

    /// Call after every change. It is saved a moment later.
    pub fn touch(&mut self) {
        self.changed = Some(Instant::now());
    }

    pub fn is_saved(&self) -> bool {
        self.changed.is_none()
    }

    /// Saves if there are changes and the user has paused. Returns when to look again.
    pub fn tick(&mut self) -> Option<Duration> {
        let (now, due) = (Instant::now(), self.changed? + SAVE_AFTER);
        if now < due {
            return Some(due - now);
        }
        self.save();
        // after a failure try again later: a network drive may come back
        self.changed.is_some().then(|| {
            self.changed = Some(now + TRY_AGAIN - SAVE_AFTER);
            TRY_AGAIN
        })
    }

    /// Saves at once if there are changes, for example before the program ends.
    pub fn save_now(&mut self) {
        if self.changed.is_some() {
            self.save();
        }
    }

    fn save(&mut self) {
        match self.write() {
            Ok(()) => {
                self.changed = None;
                self.error = None;
            }
            Err(e) => self.error = Some(format!("The notes are not saved: {e:#}")),
        }
    }

    fn write(&mut self) -> Result<()> {
        let now_there = stamp(&self.path);
        if self.unreadable && now_there.is_some() {
            let kept = self.set_aside("unreadable")?;
            self.message = Some(format!("The unreadable file with notes is now called {kept}."));
            self.unreadable = false;
        } else if now_there.is_some() && now_there != self.seen {
            // another program has written to the file since
            let kept = self.set_aside("before-merge")?;
            if let Ok(theirs) = std::fs::read_to_string(&self.path).map_err(Into::into).and_then(|t| parse(&t)) {
                self.merge(theirs);
            }
            self.message = Some(format!(
                "Another program has changed {} too. Both versions were put together, the other one is kept as {kept}.",
                self.file_name()
            ));
        }
        let mut top = self.rest.top.clone();
        top.insert("format".into(), FORMAT.into());
        top.entry("version").or_insert(1.into());
        top.insert("cloud".into(), self.cloud.clone().into());
        top.insert("saved".into(), now().into());
        top.entry("meta").or_insert_with(|| Value::Object(Map::new()));
        let mut list = self.list.iter().map(serde_json::to_value).collect::<Result<Vec<_>, _>>()?;
        list.extend(self.rest.entries.iter().cloned());
        top.insert("findings".into(), list.into());
        let text = serde_json::to_string_pretty(&top)?;
        if let Some(folder) = self.path.parent() {
            std::fs::create_dir_all(folder).with_context(|| format!("{} cannot be created", folder.display()))?;
        }
        system::write_safely(&self.path, text.as_bytes())?;
        self.seen = stamp(&self.path);
        Ok(())
    }

    /// Copies the file as it is to a name that is not used yet.
    fn set_aside(&self, why: &str) -> Result<String> {
        let [y, mo, d, h, mi, s] = system::local_time();
        let name = self.file_name();
        let stem = name.strip_suffix(".json").unwrap_or(&name);
        let copy = format!("{stem}.{why}-{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}.json");
        std::fs::copy(&self.path, self.path.with_file_name(&copy)).context("The old file with notes cannot be kept")?;
        Ok(copy)
    }

    /// Adds what is only in the other version. Of a note in both, the one changed last counts.
    fn merge(&mut self, theirs: Content) {
        for f in theirs.list {
            match self.list.iter_mut().find(|m| m.id == f.id) {
                // two notes that were added at the same time got the same number
                Some(mine) if f.created != mine.created && f.position != mine.position => {
                    let id = self.next_id();
                    self.list.push(Note { id, ..f });
                }
                Some(mine) if f.updated > mine.updated => *mine = f,
                Some(_) => {}
                None if !self.removed.contains(&f.id) => self.list.push(f),
                None => {}
            }
        }
        for e in theirs.rest.entries {
            if !self.rest.entries.contains(&e) {
                self.rest.entries.push(e);
            }
        }
        for (k, v) in theirs.rest.top {
            self.rest.top.insert(k, v);
        }
    }

    /// Stores the notes in another place from now on, when the folder of the cloud can't be written to.
    pub fn move_to(&mut self, path: PathBuf) {
        self.path = path;
        // what is there already is put together with these, see `write`
        self.seen = None;
        self.unreadable = false;
        self.save();
        if self.error.is_some() {
            self.touch();
        }
    }

    /// The folder of this program in the user's documents.
    pub fn move_to_documents(&mut self, cloud: &Location, display_name: &str) {
        let own = own_place(cloud, display_name, &system::documents().join("PointCloud View"));
        self.move_to(own);
    }
}

impl Drop for Notes {
    /// Also when the program ends because of an error.
    fn drop(&mut self) {
        self.save_now();
    }
}

/// Name of the cloud without the ending of its format.
pub fn stem(cloud: &Location, display_name: &str) -> String {
    let is_folder = cloud.path().is_some_and(Path::is_dir);
    let name = if is_folder && !display_name.trim().is_empty() { display_name.trim().to_string() } else { cloud.name() };
    // a Potree cloud may be named by a path
    let name = name.rsplit(['/', '\\']).next().unwrap_or("cloud").to_string();
    let low = name.to_ascii_lowercase();
    let endings = [".copc.laz"].into_iter().map(String::from).chain(crate::source::EXTENSIONS.iter().map(|e| format!(".{e}")));
    let ending = endings.into_iter().find(|e| low.ends_with(e.as_str()) && low.len() > e.len()).unwrap_or_default();
    let stem: String = name[..name.len() - ending.len()].chars().map(|c| if "<>:\"|?*".contains(c) || c.is_control() { '_' } else { c }).collect();
    let stem = stem.trim().trim_end_matches('.').to_string();
    if stem.is_empty() { "cloud".into() } else { stem }
}

/// Next to the cloud: `line.copc.laz` and the folder `line_potree` with a cloud named "line" share `line.inspection.json`.
fn beside(cloud: &Location, display_name: &str) -> Option<PathBuf> {
    let folder = cloud.path()?.parent()?;
    Some(folder.join(stem(cloud, display_name) + FILE_SUFFIX))
}

/// In the documents, for clouds from the web and for folders that can't be written to.
fn own_place(cloud: &Location, display_name: &str, folder: &Path) -> PathBuf {
    // clouds from different places can have the same name
    let text = cloud.to_string().to_lowercase();
    let hash = text.bytes().fold(0xCBF2_9CE4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01B3));
    folder.join(format!("{} {:06x}{FILE_SUFFIX}", stem(cloud, display_name), hash & 0xFF_FFFF))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pcv_notes_{name}"));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn open(d: &Path) -> Notes {
        Notes::open_in(&Location::File(d.join("line.copc.laz")), "line.copc.laz", &d.join("documents"))
    }

    fn files(d: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        v.sort();
        v
    }

    #[test]
    fn file_names() {
        let name = |p: &str| beside(&Location::File(PathBuf::from(p)), "").unwrap().file_name().unwrap().to_string_lossy().to_string();
        assert_eq!(name("/d/sample_line.COPC.LAZ"), "sample_line.inspection.json");
        assert_eq!(name("/d/scan.v2.e57"), "scan.v2.inspection.json");
        assert_eq!(name("/d/points"), "points.inspection.json");
        let d = folder("names");
        std::fs::create_dir_all(d.join("x_potree")).unwrap();
        let potree = Location::File(d.join("x_potree"));
        assert_eq!(beside(&potree, "sample_line").unwrap(), d.join("sample_line.inspection.json"));
        let web = Location::parse("https://h.net/a/b.copc.laz?key=1");
        assert!(beside(&web, "").is_none());
        let own = |l: &Location| own_place(l, "", Path::new("/docs"));
        let p = own(&web);
        assert!(p.starts_with(Path::new("/docs")) && p.file_name().unwrap().to_string_lossy().starts_with("b "));
        assert_eq!(p, own(&Location::parse("https://h.net/a/b.copc.laz?key=2")));
        assert_ne!(p, own(&Location::parse("https://h.net/c/b.copc.laz")));
    }

    #[test]
    fn saves_and_loads() {
        let d = folder("roundtrip");
        let mut p = open(&d);
        assert_eq!((p.next_id().as_str(), p.is_saved()), ("F-001", true));
        p.add(Note::new(p.next_id(), DVec3::new(640_010.0, 2_600_020.0, 15.5)));
        let size = Some([10.0, 3.5, 2.5]);
        p.add(Note { kind: "box".into(), size, bearing: 90.0, ..Note::new(p.next_id(), DVec3::new(640_005.0, 2_600_000.0, 10.0)) });
        assert!(p.tick().is_some() && !p.path.exists(), "it waits for a pause");
        p.save_now();
        assert!(p.is_saved() && p.error.is_none(), "{:?}", p.error);
        let q = open(&d);
        assert_eq!(q.list, p.list);
        let b = &q.list[1];
        assert_eq!((b.bearing, b.box_size().unwrap().x), (90.0, 10.0));
        let size = b.bounds().size();
        assert!((size.x - 10.0).abs() < 1e-6 && (size.y - 3.5).abs() < 1e-6, "{size}");
        assert_eq!(files(&d), ["line.inspection.json"]);
    }

    #[test]
    fn nothing_in_the_file_is_lost() {
        let d = folder("tolerant");
        let text = r#"{"format":"point-cloud-viewer-inspection","version":3,"cloud":"line","saved":"x","reviewer":"MM",
            "meta":{"title":"T","client":"Acme"},
            "findings":[{"id":"F-001","kind":"point","position":[1,2,3],"title":null,"photo":"a.jpg","severity":"High"},
                        {"id":"F-002","kind":"point","position":[1,2]},
                        {"id":"F-007","kind":"box","position":[1,2,3],"size":[4,5,6],"view":{"position":[0,0,9],"focal":[0,0,0],"lens":7}}]}"#;
        std::fs::write(d.join("line.inspection.json"), text).unwrap();
        let mut p = open(&d);
        assert_eq!(p.list.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(), ["F-001", "F-007"]);
        assert!(p.message.as_deref().unwrap().contains("1 of the entries"));
        assert_eq!(p.next_id(), "F-008");
        p.list[0].title = "here".into();
        p.touch();
        p.save_now();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&p.path).unwrap()).unwrap();
        assert_eq!((&v["reviewer"], &v["version"], &v["meta"]["client"]), (&"MM".into(), &3.into(), &"Acme".into()));
        let list = v["findings"].as_array().unwrap();
        assert_eq!((list.len(), &list[0]["photo"], &list[0]["severity"], &list[0]["title"]), (3, &"a.jpg".into(), &"High".into(), &"here".into()));
        assert_eq!((&list[1]["view"]["lens"], &list[2]["position"]), (&7.into(), &serde_json::json!([1, 2])));
    }

    #[test]
    fn an_unreadable_file_is_kept() {
        let d = folder("broken");
        std::fs::write(d.join("line.inspection.json"), "{\"findings\": [ {\"id\"").unwrap();
        let mut p = open(&d);
        assert!(p.list.is_empty() && p.message.as_deref().unwrap().contains("cannot be read"));
        p.save_now();
        assert_eq!(files(&d).len(), 1, "opening alone changes nothing");
        p.add(Note::new(p.next_id(), DVec3::ONE));
        p.save_now();
        let f = files(&d);
        assert_eq!(f.len(), 2, "{f:?}");
        let kept = f.iter().find(|n| n.contains("unreadable")).unwrap();
        assert!(std::fs::read_to_string(d.join(kept)).unwrap().starts_with("{\"findings\": [ {\"id\""));
        assert_eq!(open(&d).list.len(), 1);
    }

    #[test]
    fn changes_of_another_program_are_merged() {
        let d = folder("merge");
        let mut a = open(&d);
        for i in 0..3 {
            a.add(Note::new(a.next_id(), DVec3::splat(i as f64)));
        }
        a.save_now();
        let mut b = open(&d);
        b.list[0].title = "changed there".into();
        b.list[0].updated = "2999-01-01T00:00:00".into();
        b.add(Note::new(b.next_id(), DVec3::splat(9.0)));
        b.touch();
        std::thread::sleep(Duration::from_millis(20));
        b.save_now();
        a.list[1].title = "changed here".into();
        a.remove("F-003");
        a.save_now();
        assert!(a.message.as_deref().unwrap().contains("Another program"));
        let c = open(&d);
        let titles: Vec<(&str, &str)> = c.list.iter().map(|f| (f.id.as_str(), f.title.as_str())).collect();
        assert_eq!(titles, [("F-001", "changed there"), ("F-002", "changed here"), ("F-004", "")]);
        assert!(files(&d).iter().any(|n| n.contains("before-merge")));
        // an undone removal comes back in its place
        let mut c = c;
        let (at, f) = c.remove("F-002").unwrap();
        assert_eq!(c.next_id(), "F-005");
        c.restore(at, f);
        assert_eq!(c.list[1].id, "F-002");
    }

    #[test]
    fn a_failed_save_is_reported_and_can_go_elsewhere() {
        let d = folder("fail");
        let mut p = open(&d);
        // a folder in the way can't be replaced by a file
        std::fs::create_dir_all(d.join("line.inspection.json").join("x")).unwrap();
        p.add(Note::new(p.next_id(), DVec3::ONE));
        p.save_now();
        assert!(!p.is_saved() && p.error.is_some());
        p.move_to(d.join("documents").join("line.inspection.json"));
        assert!(p.is_saved() && p.error.is_none(), "{:?}", p.error);
    }

    #[test]
    fn saves_even_if_the_program_ends_because_of_an_error() {
        let d = folder("panic");
        let place = d.clone();
        let _ = std::thread::Builder::new().name(crate::stream::THREAD_NAME.into()).spawn(move || {
            let mut p = open(&place);
            p.add(Note::new(p.next_id(), DVec3::ONE));
            panic!("the graphics card is gone");
        }).unwrap().join();
        assert_eq!(open(&d).list.len(), 1);
    }

    #[test]
    fn two_new_notes_with_the_same_number_both_stay() {
        let d = folder("numbers");
        let (mut a, mut b) = (open(&d), open(&d));
        a.add(Note { title: "mine".into(), ..Note::new("F-001".into(), DVec3::splat(1.0)) });
        b.add(Note { title: "theirs".into(), created: "2020-01-01T00:00:00".into(), ..Note::new("F-001".into(), DVec3::splat(2.0)) });
        b.save_now();
        a.save_now();
        let titles: Vec<(String, String)> = open(&d).list.iter().map(|f| (f.id.clone(), f.title.clone())).collect();
        assert_eq!(titles, [("F-001".into(), "mine".into()), ("F-002".into(), "theirs".to_string())]);
    }

    #[test]
    fn newer_notes_in_the_documents_are_found_and_not_overwritten() {
        let d = folder("newer");
        let own = own_place(&Location::File(d.join("line.copc.laz")), "line.copc.laz", &d.join("documents"));
        let mut p = open(&d);
        p.add(Note::new("F-001".into(), DVec3::splat(1.0)));
        p.save_now();
        // the folder can't be written to any more, so the next session keeps its notes in the documents
        let mut q = open(&d);
        q.add(Note::new("F-002".into(), DVec3::splat(2.0)));
        std::thread::sleep(Duration::from_millis(20));
        q.move_to(own.clone());
        let r = open(&d);
        assert_eq!((r.path.clone(), r.list.len()), (own.clone(), 2));
        // moving onto a file that is there already keeps what it holds
        let mut s = Notes::open_in(&Location::File(d.join("other.laz")), "other.laz", &d.join("documents"));
        s.add(Note::new("F-007".into(), DVec3::splat(7.0)));
        s.move_to(own);
        assert!(s.is_saved() && open(&d).list.len() == 3, "{:?}", open(&d).list);
    }
}
