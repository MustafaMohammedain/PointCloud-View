//! Positioned reads, so that many threads can read one file without sharing a cursor.

use std::fs::File;
use std::io;
use std::path::Path;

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

    /// Bytes that came over the network so far.
    fn downloaded(&self) -> u64 {
        0
    }
}

struct LocalFile {
    file: File,
    len: u64,
}

impl ByteSource for LocalFile {
    fn len(&self) -> u64 {
        self.len
    }

    fn read_at(&self, mut offset: u64, mut buf: &mut [u8]) -> Result<()> {
        #[cfg(unix)]
        use std::os::unix::fs::FileExt;
        #[cfg(windows)]
        use std::os::windows::fs::FileExt;
        while !buf.is_empty() {
            #[cfg(unix)]
            let n = self.file.read_at(buf, offset);
            #[cfg(windows)]
            let n = self.file.seek_read(buf, offset);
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
                let file = File::open(path).with_context(|| format!("Cannot open {}", path.display()))?;
                let len = file.metadata().with_context(|| format!("Cannot read {}", path.display()))?.len();
                Box::new(LocalFile { file, len })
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

    pub fn downloaded(&self) -> u64 {
        self.source.downloaded()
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
