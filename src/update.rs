//! New versions: asks GitHub for the latest release, downloads it, checks it, and puts it in the place of this program.
//!
//! Nothing of this happens by itself, unless the switch for it in the About window is on.

use std::fmt::Write as _;
use std::io::{Read, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};

use anyhow::{bail, ensure, Context, Result};
use eframe::egui;

use crate::source::http;

pub const PAGE: &str = "https://github.com/MustafaMohammedain/PointCloud-View";
pub const RELEASES: &str = "https://github.com/MustafaMohammedain/PointCloud-View/releases/latest";
const LATEST: &str = "https://api.github.com/repos/MustafaMohammedain/PointCloud-View/releases/latest";
/// Files from other places are not touched.
const DOWNLOADS: &str = "https://github.com/MustafaMohammedain/PointCloud-View/releases/download/";
const PROGRAM: &str = "PointCloud View.exe";
/// They are renewed where they lie beside the program.
const PAPERS: [&str; 4] = ["README.md", "LICENSE", "THIRD_PARTY_NOTICES.md", "OFL.txt"];
/// More than the package will ever need.
const MOST: u64 = 200 << 20;

pub type Version = [u32; 3];

/// "v0.4.5" or "0.4.5".
fn version(text: &str) -> Option<Version> {
    let mut parts = text.trim().trim_start_matches(['v', 'V']).split('.').map(|n| n.parse().ok());
    let v = [parts.next()??, parts.next()??, parts.next().unwrap_or(Some(0))?];
    parts.next().is_none().then_some(v)
}

pub fn own() -> Version {
    version(env!("CARGO_PKG_VERSION")).unwrap_or_default()
}

#[derive(Clone, Debug, PartialEq)]
struct Package {
    url: String,
    bytes: u64,
    sha256: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    version: Version,
    /// None if the program can't fetch it itself, for example because GitHub has no checksum for it.
    package: Option<Package>,
}

impl Release {
    pub fn name(&self) -> String {
        let [a, b, c] = self.version;
        format!("{a}.{b}.{c}")
    }

    pub fn bytes(&self) -> Option<u64> {
        self.package.as_ref().map(|p| p.bytes)
    }

    /// Reads GitHub's answer.
    fn parse(answer: &[u8], downloads: &str) -> Result<Self> {
        let r: serde_json::Value = serde_json::from_slice(answer).context("GitHub's answer can't be read")?;
        let version = r["tag_name"].as_str().and_then(version).context("The latest release on GitHub has no version number")?;
        let package = r["assets"].as_array().into_iter().flatten().find_map(|a| {
            let (name, url) = (a["name"].as_str()?, a["browser_download_url"].as_str()?);
            let sha256 = a["digest"].as_str()?.strip_prefix("sha256:")?.to_ascii_lowercase();
            let bytes = a["size"].as_u64().filter(|b| (1..=MOST).contains(b))?;
            let ours = name.to_ascii_lowercase().ends_with("-windows.zip") && url.starts_with(downloads) && sha256.len() == 64;
            ours.then(|| Package { url: url.into(), bytes, sha256 })
        });
        Ok(Self { version, package })
    }
}

/// Where the releases are. Another place is only for tests.
#[derive(Clone)]
pub struct Place {
    latest: String,
    downloads: String,
}

impl Default for Place {
    fn default() -> Self {
        Self { latest: LATEST.into(), downloads: DOWNLOADS.into() }
    }
}

impl Place {
    /// The latest release, if there is one.
    fn ask(&self) -> Result<Option<Release>> {
        let (status, answer) = http::fetch(&self.latest, 4 << 20, &AtomicU64::new(0))?;
        match status {
            200 => Release::parse(&answer, &self.downloads).map(Some),
            404 => Ok(None),
            403 | 429 => bail!("The question was refused (HTTP {status}), by this network or by GitHub, which answers only so many per hour."),
            s => bail!("GitHub answered with HTTP {s}."),
        }
    }
}

/// Downloads a release and puts it in the place of the program `exe`.
fn install(package: &Package, exe: &Path, seen: &AtomicU64) -> Result<()> {
    let (status, zip) = http::fetch(&package.url, package.bytes, seen)?;
    ensure!(status == 200, "GitHub answered with HTTP {status}.");
    ensure!(sha256(&zip) == package.sha256, "The download is not the file that was published. Nothing has been changed.");
    let program = unpack(&zip, PROGRAM)?.context("The program is missing in the download")?;
    ensure!(program.starts_with(b"MZ"), "The program in the download is damaged");
    replace(exe, &program)?;
    let folder = exe.parent().unwrap_or(Path::new(""));
    // where the source code lies, these belong to it
    if !folder.join("Cargo.toml").exists() {
        for name in PAPERS.into_iter().filter(|n| folder.join(n).is_file()) {
            if let Ok(Some(paper)) = unpack(&zip, name) {
                let _ = crate::system::write_safely(&folder.join(name), &paper);
            }
        }
    }
    Ok(())
}

/// The names that a replaced program gets. Usually it is the first one.
fn old_names(exe: &Path) -> impl Iterator<Item = PathBuf> + '_ {
    (0..10).map(|i| exe.with_extension(if i == 0 { "old".to_string() } else { format!("old{i}") }))
}

/// Windows doesn't let a running program be overwritten, but it can be renamed.
fn replace(exe: &Path, program: &[u8]) -> Result<()> {
    const CANT: &str = "The folder of the program can't be changed. Download the new version from GitHub and put it where you like";
    let new = exe.with_extension("new");
    let write = || -> std::io::Result<()> {
        let mut f = std::fs::File::create(&new)?;
        f.write_all(program)?;
        f.sync_all()
    };
    let swap = || -> std::io::Result<()> {
        write()?;
        // an old one can still be running
        let old = old_names(exe).find(|o| !o.exists() || std::fs::remove_file(o).is_ok()).ok_or(std::io::ErrorKind::AlreadyExists)?;
        std::fs::rename(exe, &old)?;
        std::fs::rename(&new, exe).inspect_err(|_| drop(std::fs::rename(&old, exe)))
    };
    swap().inspect_err(|_| drop(std::fs::remove_file(&new))).context(CANT)
}

/// The file of this program, as it was called when it was started.
fn this_program() -> Option<&'static Path> {
    static EXE: OnceLock<Option<PathBuf>> = OnceLock::new();
    EXE.get_or_init(|| std::env::current_exe().ok()).as_deref()
}

/// Removes the program that was replaced last time. It may need a moment to end.
pub fn clean_up() {
    let Some(exe) = this_program() else { return };
    if old_names(exe).any(|o| o.exists()) {
        std::thread::spawn(move || {
            for _ in 0..40 {
                if old_names(exe).filter(|o| o.exists()).all(|o| std::fs::remove_file(o).is_ok()) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        });
    }
}

/// Starts the program again, with these clouds.
pub fn start_again(clouds: &[String]) {
    if let Some(exe) = this_program() {
        let again = std::process::Command::new(exe).arg(crate::AGAIN).args(clouds).spawn();
        if let Err(e) = again {
            crate::show_error(&format!("The new version is installed, but it could not be started: {e}"));
        }
    }
}

/// Days since 1970.
pub fn today() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86_400)
}

pub enum State {
    Idle,
    Asking,
    /// There is nothing newer.
    Newest,
    Found(Release),
    Loading(Release, Arc<AtomicU64>),
    /// The new version is in place and runs from the next start on.
    Ready(Release),
    Failed(String),
}

enum News {
    Latest(Option<Release>),
    Installed,
}

pub struct Updater {
    pub state: State,
    place: Place,
    news: Option<Receiver<Result<News>>>,
    /// Nobody has asked, so nobody wants to hear that it didn't work.
    quiet: bool,
}

impl Updater {
    pub fn new(place: Place) -> Self {
        Self { state: State::Idle, place, news: None, quiet: false }
    }

    fn start(&mut self, ctx: &egui::Context, work: impl FnOnce() -> Result<News> + Send + 'static) {
        let (send, news) = channel();
        self.news = Some(news);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = send.send(work());
            ctx.request_repaint();
        });
    }

    pub fn look(&mut self, ctx: &egui::Context, quiet: bool) {
        if self.news.is_some() || matches!(self.state, State::Ready(_)) {
            return;
        }
        (self.state, self.quiet) = (State::Asking, quiet);
        let place = self.place.clone();
        self.start(ctx, move || place.ask().map(News::Latest));
    }

    /// Fetches the version that was found.
    pub fn install(&mut self, ctx: &egui::Context) {
        let State::Found(release) = &self.state else { return };
        let (Some(package), Some(exe)) = (release.package.clone(), this_program()) else { return };
        let seen = Arc::new(AtomicU64::new(0));
        self.state = State::Loading(release.clone(), seen.clone());
        self.start(ctx, move || install(&package, exe, &seen).map(|_| News::Installed));
    }

    /// Takes over what has happened in the background. Returns a version that was found without a question.
    pub fn tick(&mut self) -> Option<String> {
        let news = match self.news.as_ref()?.try_recv() {
            Ok(n) => n,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(anyhow::anyhow!("It was interrupted.")),
        };
        self.news = None;
        let mut found = None;
        self.state = match (news, std::mem::replace(&mut self.state, State::Idle)) {
            (Ok(News::Latest(Some(r))), _) if r.version > own() => {
                found = self.quiet.then(|| r.name());
                State::Found(r)
            }
            (Ok(News::Latest(_)), _) => State::Newest,
            (Ok(News::Installed), State::Loading(r, _)) => State::Ready(r),
            (Ok(News::Installed), other) => other,
            (Err(_), State::Asking) if self.quiet => State::Idle,
            (Err(e), _) => State::Failed(format!("{e:#}")),
        };
        found
    }

    /// True if there is something newer than what is running.
    pub fn has_news(&self) -> bool {
        matches!(self.state, State::Found(_) | State::Loading(..) | State::Ready(_))
    }
}

/// How much of a download is there, from 0 to 1.
pub fn share(release: &Release, seen: &AtomicU64) -> f32 {
    seen.load(Ordering::Relaxed) as f32 / release.bytes().unwrap_or(1).max(1) as f32
}

/// A file from a ZIP archive, whatever folder it is in there.
fn unpack(zip: &[u8], wanted: &str) -> Result<Option<Vec<u8>>> {
    const BROKEN: &str = "The download is damaged";
    let number = |at: usize, size: usize| -> Result<usize> {
        let b = at.checked_add(size).and_then(|end| zip.get(at..end)).context(BROKEN)?;
        Ok(b.iter().rev().fold(0, |v, b| v << 8 | *b as usize))
    };
    // the list of files is at the end, followed by a comment that is usually empty
    let end = zip.windows(4).rposition(|w| w == b"PK\x05\x06").context(BROKEN)?;
    let (files, mut at) = (number(end + 10, 2)?, number(end + 16, 4)?);
    for _ in 0..files {
        ensure!(number(at, 4)? == 0x0201_4b50, BROKEN);
        let (method, packed, size) = (number(at + 10, 2)?, number(at + 20, 4)?, number(at + 24, 4)?);
        let (name, extra, comment, place) = (number(at + 28, 2)?, number(at + 30, 2)?, number(at + 32, 2)?, number(at + 42, 4)?);
        let full = String::from_utf8_lossy(zip.get(at + 46..at + 46 + name).context(BROKEN)?).into_owned();
        at += 46 + name + extra + comment;
        if full.rsplit(['/', '\\']).next() != Some(wanted) {
            continue;
        }
        let start = place + 30 + number(place + 26, 2)? + number(place + 28, 2)?;
        let data = zip.get(start..start + packed).context(BROKEN)?;
        ensure!(size as u64 <= MOST, BROKEN);
        let content = match method {
            0 => data.to_vec(),
            8 => {
                let mut v = Vec::with_capacity(size);
                flate2::read::DeflateDecoder::new(data).take(size as u64 + 1).read_to_end(&mut v).context(BROKEN)?;
                v
            }
            _ => bail!(BROKEN),
        };
        ensure!(content.len() == size, BROKEN);
        return Ok(Some(content));
    }
    Ok(None)
}

/// The checksum that GitHub shows for a file (FIPS 180-4).
fn sha256(data: &[u8]) -> String {
    /// The first 32 bits of the fractional part of a root of the first prime numbers.
    fn of_primes<const N: usize>(root: impl Fn(f64) -> f64, power: u32) -> [u32; N] {
        let mut primes = (2u128..).filter(|n| (2..*n).take_while(|d| d * d <= *n).all(|d| n % d != 0));
        std::array::from_fn(|_| {
            let n = primes.next().unwrap_or(2);
            // f64 is not exact enough for the last bit, so the root of n · 2^(32·power) is found in whole numbers
            let target = n << (32 * power);
            let mut r = (root(n as f64) * 4_294_967_296.0) as u128;
            while r.pow(power) > target {
                r -= 1;
            }
            while (r + 1).pow(power) <= target {
                r += 1;
            }
            r as u32
        })
    }
    let k: [u32; 64] = of_primes(f64::cbrt, 3);
    let mut h: [u32; 8] = of_primes(f64::sqrt, 2);
    let mut end = data[data.len() / 64 * 64..].to_vec();
    end.push(0x80);
    end.resize((end.len() + 8).div_ceil(64) * 64 - 8, 0);
    end.extend((data.len() as u64 * 8).to_be_bytes());
    for block in data.chunks_exact(64).chain(end.chunks_exact(64)) {
        let mut w = [0u32; 64];
        for (w, b) in w.iter_mut().zip(block.chunks_exact(4)) {
            *w = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        }
        for i in 16..64 {
            let (a, b) = (w[i - 15], w[i - 2]);
            let s0 = a.rotate_right(7) ^ a.rotate_right(18) ^ (a >> 3);
            let s1 = b.rotate_right(17) ^ b.rotate_right(19) ^ (b >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let choice = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7].wrapping_add(s1).wrapping_add(choice).wrapping_add(k[i]).wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let most = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            v.rotate_right(1);
            v[4] = v[4].wrapping_add(t1);
            v[0] = t1.wrapping_add(s0).wrapping_add(most);
        }
        h.iter_mut().zip(v).for_each(|(h, v)| *h = h.wrapping_add(v));
    }
    h.iter().fold(String::new(), |mut s, v| {
        let _ = write!(s, "{v:08x}");
        s
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::source::http::tests::serve;

    /// A ZIP archive as other programs write it.
    pub(crate) fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let (mut all, mut list) = (Vec::new(), Vec::new());
        for (i, (name, data)) in files.iter().enumerate() {
            let method = if i % 2 == 0 { 8u16 } else { 0 };
            let packed = if method == 8 {
                let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                e.write_all(data).unwrap();
                e.finish().unwrap()
            } else {
                data.to_vec()
            };
            let sizes = [(packed.len() as u32).to_le_bytes(), (data.len() as u32).to_le_bytes()].concat();
            let start = all.len() as u32;
            all.extend([b"PK\x03\x04".as_slice(), &[20, 0, 0, 0], &method.to_le_bytes(), &[0; 8], &sizes, &(name.len() as u16).to_le_bytes(), &[0, 0], name.as_bytes(), &packed].concat());
            list.extend([b"PK\x01\x02".as_slice(), &[20, 0, 20, 0, 0, 0], &method.to_le_bytes(), &[0; 8], &sizes, &(name.len() as u16).to_le_bytes(), &[0; 12], &start.to_le_bytes(), name.as_bytes()].concat());
        }
        let (n, at) = ((files.len() as u16).to_le_bytes(), (all.len() as u32).to_le_bytes());
        [all, list.clone(), b"PK\x05\x06".to_vec(), vec![0; 4], n.to_vec(), n.to_vec(), (list.len() as u32).to_le_bytes().to_vec(), at.to_vec(), vec![0, 0]].concat()
    }

    fn answer(tag: &str, url: &str, zip: &[u8], digest: &str) -> String {
        serde_json::json!({ "tag_name": tag, "assets": [
            { "name": "Source.zip", "browser_download_url": "x", "size": 1 },
            { "name": "PointCloud-View-9.0.0-Windows.zip", "browser_download_url": url, "size": zip.len(), "digest": digest },
        ]})
        .to_string()
    }

    #[test]
    fn versions_are_compared_as_numbers() {
        assert_eq!(version("v0.4.5"), Some([0, 4, 5]));
        assert_eq!(version(" 1.2 "), Some([1, 2, 0]));
        assert!(version("v0.10.0") > version("0.9.9"));
        for bad in ["", "v", "1", "1.x.2", "1.2.3.4", "0.5.0-beta"] {
            assert_eq!(version(bad), None, "{bad}");
        }
        assert!(own() >= [0, 4, 5]);
    }

    #[test]
    fn checksums_are_right() {
        assert_eq!(sha256(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(sha256(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"), "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1");
        assert_eq!(sha256(&vec![b'a'; 1_000_000]), "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0");
    }

    #[test]
    fn only_files_of_this_project_with_a_checksum_are_taken() {
        let sum = format!("sha256:{}", "AB".repeat(32));
        let ours = format!("{DOWNLOADS}v9.0.0/PointCloud-View-9.0.0-Windows.zip");
        let of = |url: &str, sum: &str| Release::parse(answer("v9.0.0", url, b"123", sum).as_bytes(), DOWNLOADS).unwrap();
        let r = of(&ours, &sum);
        assert_eq!((r.name().as_str(), r.bytes()), ("9.0.0", Some(3)));
        assert_eq!(r.package.unwrap().sha256, "ab".repeat(32));
        assert_eq!(of("https://example.com/PointCloud-View-9.0.0-Windows.zip", &sum).package, None);
        assert_eq!(of(&ours, "sha256:12").package, None);
        assert_eq!(of(&ours, "").package, None);
        assert!(Release::parse(b"<html>", DOWNLOADS).is_err());
        assert!(Release::parse(b"{\"tag_name\":\"nightly\"}", DOWNLOADS).is_err());
        assert_eq!(Release::parse(b"{\"tag_name\":\"v1.0.0\"}", DOWNLOADS).unwrap().package, None);
    }

    #[test]
    fn unpacks_and_notices_damage() {
        let text = b"some text that is long enough, long enough, long enough".as_slice();
        let z = zip(&[("PointCloud View/README.md", text), ("PointCloud View/a.txt", b"plain"), ("LICENSE", b"")]);
        assert_eq!(unpack(&z, "README.md").unwrap().unwrap(), text);
        assert_eq!(unpack(&z, "a.txt").unwrap().unwrap(), b"plain");
        assert_eq!(unpack(&z, "LICENSE").unwrap().unwrap(), b"");
        assert_eq!(unpack(&z, "EADME.md").unwrap(), None);
        assert!(unpack(b"", "a").is_err() && unpack(&z[..z.len() / 2], "a").is_err());
        // any changed byte gives an error or other content, but never a crash
        for i in 0..z.len() {
            for v in [0, 0xFF, z[i] ^ 1] {
                let mut broken = z.clone();
                broken[i] = v;
                let _ = (unpack(&broken, "README.md"), unpack(&broken, "a.txt"));
            }
        }
    }

    #[test]
    fn a_new_version_takes_the_place_of_the_old_one() {
        let dir = std::env::temp_dir().join(format!("pcv_update_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (web, home) = (dir.join("web"), dir.join("program"));
        std::fs::create_dir_all(&web).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        let (base, _) = serve(web.clone(), true, 0);
        let place = Place { latest: format!("{base}/latest.json"), downloads: base.clone() };
        assert!(place.ask().unwrap().is_none(), "nothing has been published");

        let z = zip(&[("PointCloud View/PointCloud View.exe", b"MZ new"), ("PointCloud View/README.md", b"new text"), ("PointCloud View/LICENSE", b"new licence")]);
        std::fs::write(web.join("new.zip"), &z).unwrap();
        let publish = |sum: &str| std::fs::write(web.join("latest.json"), answer("v9.0.0", &format!("{base}/new-windows.zip"), &z, sum)).unwrap();
        std::fs::rename(web.join("new.zip"), web.join("new-windows.zip")).unwrap();
        let exe = home.join("PointCloud View.exe");
        std::fs::write(&exe, "MZ old").unwrap();
        std::fs::write(home.join("README.md"), "old text").unwrap();
        let read = |name: &str| std::fs::read_to_string(home.join(name)).ok();
        let seen = AtomicU64::new(0);

        publish(&format!("sha256:{}", "00".repeat(32)));
        let wrong = place.ask().unwrap().unwrap();
        assert!(install(wrong.package.as_ref().unwrap(), &exe, &seen).unwrap_err().to_string().contains("Nothing has been changed"));
        assert_eq!((read("PointCloud View.exe").unwrap(), read("PointCloud View.old")), ("MZ old".into(), None));

        publish(&format!("sha256:{}", sha256(&z)));
        let right = place.ask().unwrap().unwrap();
        install(right.package.as_ref().unwrap(), &exe, &seen).unwrap();
        assert_eq!(share(&right, &seen), 1.0);
        assert_eq!((read("PointCloud View.exe").unwrap(), read("PointCloud View.old").unwrap()), ("MZ new".into(), "MZ old".into()));
        assert_eq!((read("README.md").unwrap(), read("LICENSE"), read("PointCloud View.new")), ("new text".into(), None, None));

        // beside the source code only the program is new
        std::fs::write(home.join("Cargo.toml"), "").unwrap();
        std::fs::write(home.join("README.md"), "of the sources").unwrap();
        install(right.package.as_ref().unwrap(), &exe, &seen).unwrap();
        assert_eq!(read("README.md").unwrap(), "of the sources");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
