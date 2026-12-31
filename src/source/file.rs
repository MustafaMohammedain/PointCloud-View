//! Positioned reads, so that many threads can read one file without sharing a cursor.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::SystemTime;

use anyhow::{bail, Context, Result};

use super::http::HttpSource;
use super::location::Location;
use super::Progress;
use crate::stream::in_parallel;

/// Anything that can hand out a range of bytes: a file on a drive, or a file on a web server.
pub trait ByteSource: Send + Sync {
    fn len(&self) -> u64;

    /// Fills `buf` with the bytes from `offset` on. Called from many threads at once.
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<()>;

    /// How much was read so far.
    fn bytes_read(&self) -> u64;
}

/// A file on a drive. Every thread that reads gets the file for itself: Windows answers the requests to an open file one after
/// the other, however many threads ask. On a network drive that means to wait for every single node.
struct LocalFile {
    path: PathBuf,
    first: File,
    len: u64,
    changed: Option<SystemTime>,
    /// Opened once more for other threads, and free at the moment.
    spare: Mutex<Vec<File>>,
    read: AtomicU64,
}

impl LocalFile {
    /// More are closed again after use.
    const MOST_SPARE: usize = 64;

    fn open(path: &Path) -> io::Result<Self> {
        let first = File::open(path)?;
        let m = first.metadata()?;
        Ok(Self { path: path.to_path_buf(), len: m.len(), changed: m.modified().ok(), first, spare: Mutex::default(), read: AtomicU64::new(0) })
    }

    /// The file for one thread. None if it can't be opened again, or if another file has taken its place by now.
    fn own(&self) -> Option<File> {
        if let Some(f) = self.spare.lock().unwrap_or_else(|e| e.into_inner()).pop() {
            return Some(f);
        }
        let f = File::open(&self.path).ok()?;
        let m = f.metadata().ok()?;
        (m.len() == self.len && m.modified().ok() == self.changed).then_some(f)
    }

    fn give_back(&self, f: File) {
        let mut spare = self.spare.lock().unwrap_or_else(|e| e.into_inner());
        if spare.len() < Self::MOST_SPARE {
            spare.push(f);
        }
    }
}

fn read_fully(file: &File, mut offset: u64, mut buf: &mut [u8]) -> Result<()> {
    #[cfg(unix)]
    use std::os::unix::fs::FileExt;
    #[cfg(windows)]
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        #[cfg(unix)]
        let n = file.read_at(buf, offset);
        #[cfg(windows)]
        let n = file.seek_read(buf, offset);
        match n {
            Ok(0) => bail!("the file ends too early"),
            Ok(n) => {
                offset += n as u64;
                buf = &mut buf[n..];
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

impl ByteSource for LocalFile {
    fn len(&self) -> u64 {
        self.len
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        let own = self.own();
        let result = read_fully(own.as_ref().unwrap_or(&self.first), offset, buf);
        // after an error, for example when the network was gone, it is opened anew
        if let (Some(f), true) = (own, result.is_ok()) {
            self.give_back(f);
        }
        self.read.fetch_add(buf.len() as u64, Ordering::Relaxed);
        result
    }

    fn bytes_read(&self) -> u64 {
        self.read.load(Ordering::Relaxed)
    }
}

/// Bytes in memory, for small files from servers and for tests.
impl ByteSource for Vec<u8> {
    fn len(&self) -> u64 {
        self.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        let at = offset as usize;
        buf.copy_from_slice(self.get(at..at + buf.len()).context("the file ends too early")?);
        Ok(())
    }

    fn bytes_read(&self) -> u64 {
        0
    }
}

/// An open file with its location.
pub struct PointFile {
    source: Box<dyn ByteSource>,
    pub location: Location,
    pub len: u64,
}

impl PointFile {
    pub fn open(location: &Location) -> Result<Self> {
        let source: Box<dyn ByteSource> = match location {
            Location::File(path) => {
                Box::new(LocalFile::open(path).with_context(|| format!("Cannot open {}", path.display()))?)
            }
            Location::Url(url) => HttpSource::open(url)?,
        };
        Ok(Self { len: source.len(), source, location: location.clone() })
    }

    pub fn open_path(path: &Path) -> Result<Self> {
        Self::open(&Location::File(path.to_path_buf()))
    }

    /// Reads `len` bytes. The size is checked first: damaged files ask for absurd amounts of memory.
    pub fn read(&self, offset: u64, len: u64) -> Result<Vec<u8>> {
        if offset.checked_add(len).is_none_or(|end| end > self.len) {
            bail!("the file ends too early (it has {} bytes, {len} at {offset} are missing)", self.len);
        }
        let mut buf = vec![0u8; len as usize];
        self.source.read_at(offset, &mut buf).with_context(|| format!("Cannot read {}", self.location))?;
        Ok(buf)
    }

    pub fn read_all(&self) -> Result<Vec<u8>> {
        self.read(0, self.len)
    }

    /// The same for a file that can be large and far away: in many pieces at once, and with its progress.
    pub fn read_all_of(&self, what: &'static str, progress: &Progress) -> Result<Vec<u8>> {
        const PIECE: u64 = 256 * 1024;
        const AT_ONCE: usize = 16;
        if !self.location.is_url() || self.len <= PIECE {
            return self.read_all();
        }
        progress.start(what, self.len);
        let starts: Vec<u64> = (0..self.len.div_ceil(PIECE)).map(|i| i * PIECE).collect();
        let pieces = in_parallel(&starts, AT_ONCE, |at| {
            progress.check()?;
            let piece = self.read(*at, PIECE.min(self.len - at))?;
            progress.add(piece.len() as u64)?;
            Ok(piece)
        });
        Ok(pieces.into_iter().collect::<Result<Vec<_>>>()?.concat())
    }

    pub fn bytes_read(&self) -> u64 {
        self.source.bytes_read()
    }

    /// A normal reader from `start` on.
    pub fn reader(&self, start: u64) -> FileReader<'_> {
        FileReader { file: self, pos: start }
    }
}

pub struct FileReader<'a> {
    file: &'a PointFile,
    pos: u64,
}

impl io::Read for FileReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = (self.file.len.saturating_sub(self.pos)).min(buf.len() as u64) as usize;
        if n > 0 {
            self.file.source.read_at(self.pos, &mut buf[..n]).map_err(io::Error::other)?;
            self.pos += n as u64;
        }
        Ok(n)
    }
}

impl io::Seek for FileReader<'_> {
    fn seek(&mut self, to: io::SeekFrom) -> io::Result<u64> {
        let target = match to {
            io::SeekFrom::Start(p) => Some(p),
            io::SeekFrom::End(d) => self.file.len.checked_add_signed(d),
            io::SeekFrom::Current(d) => self.pos.checked_add_signed(d),
        };
        self.pos = target.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.pos)
    }
}

/// Little-endian values out of a byte slice.
pub trait Bytes {
    fn u16(&self, at: usize) -> u16;
    fn u32(&self, at: usize) -> u32;
    fn i32(&self, at: usize) -> i32;
    fn u64(&self, at: usize) -> u64;
    fn f64(&self, at: usize) -> f64;
    /// Text up to the first zero byte.
    fn text(&self, at: usize, len: usize) -> String;
}

impl Bytes for [u8] {
    #[inline]
    fn u16(&self, at: usize) -> u16 {
        u16::from_le_bytes([self[at], self[at + 1]])
    }
    #[inline]
    fn u32(&self, at: usize) -> u32 {
        u32::from_le_bytes([self[at], self[at + 1], self[at + 2], self[at + 3]])
    }
    #[inline]
    fn i32(&self, at: usize) -> i32 {
        self.u32(at) as i32
    }
    #[inline]
    fn u64(&self, at: usize) -> u64 {
        self.u32(at) as u64 | ((self.u32(at + 4) as u64) << 32)
    }
    #[inline]
    fn f64(&self, at: usize) -> f64 {
        f64::from_bits(self.u64(at))
    }
    fn text(&self, at: usize, len: usize) -> String {
        let raw = &self[at..at + len];
        let end = raw.iter().position(|&b| b == 0).unwrap_or(len);
        String::from_utf8_lossy(&raw[..end]).trim().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn many_threads_read_one_file() {
        let path = std::env::temp_dir().join("pcv_threads.bin");
        let data: Vec<u8> = (0..400_000u32).flat_map(u32::to_le_bytes).collect();
        std::fs::write(&path, &data).unwrap();
        let file = PointFile::open(&Location::File(path.clone())).unwrap();
        let places: Vec<u64> = (0..200).map(|i| i * 7919 % 1500 * 1000).collect();
        let read = in_parallel(&places, 16, |&at| file.read(at, 5000).unwrap());
        assert!(places.iter().zip(&read).all(|(&at, r)| r[..] == data[at as usize..at as usize + 5000]));
        assert_eq!(file.bytes_read(), 200 * 5000);
        // what was there when the file was opened stays readable where the system allows it, and nothing else is mixed in
        let other = path.with_extension("other");
        std::fs::write(&other, vec![0u8; data.len() + 1]).unwrap();
        let replaced = std::fs::rename(&other, &path).is_ok();
        let read = in_parallel(&places, 40, |&at| file.read(at, 5000).unwrap());
        assert!(places.iter().zip(&read).all(|(&at, r)| r[..] == data[at as usize..at as usize + 5000]), "{replaced}");
        drop(file);
        drop(std::fs::remove_file(&path));
        drop(std::fs::remove_file(&other));
    }
}
