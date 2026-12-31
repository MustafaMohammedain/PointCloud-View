//! Files on web servers, read in pieces with HTTP range requests.
//!
//! On Windows the requests go through WinHTTP, which is part of the system. It brings HTTPS, the certificates and the
//! proxy settings of the PC, so the program needs no web library of its own.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};

use super::file::ByteSource;

/// First piece of a file. It holds the header of a COPC file, which saves many small requests.
const HEAD: u64 = 64 * 1024;
/// Files up to this size are taken whole when the server doesn't do ranges.
const WHOLE: u64 = 64 * 1024 * 1024;
const ATTEMPTS: u32 = 4;

pub(super) struct Response {
    pub status: u32,
    pub content_range: Option<String>,
    pub body: Vec<u8>,
}

/// Where a request goes.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Target {
    pub secure: bool,
    pub host: String,
    pub port: u16,
    pub path: String,
}

impl Target {
    pub fn parse(url: &str) -> Result<Self> {
        let (scheme, rest) = url.split_once("://").context("This is not a web address")?;
        let secure = match scheme.to_ascii_lowercase().as_str() {
            "https" => true,
            "http" => false,
            other => bail!("Addresses that start with {other}:// are not supported"),
        };
        let rest = rest.split('#').next().unwrap_or(rest);
        let at = rest.find(['/', '?']).unwrap_or(rest.len());
        let (authority, path) = rest.split_at(at);
        let authority = authority.rsplit('@').next().unwrap_or(authority);
        let (host, port) = match authority.rsplit_once(':') {
            Some((h, p)) if p.bytes().all(|b| b.is_ascii_digit()) && !p.is_empty() => {
                (h, p.parse().context("The port in this address is not valid")?)
            }
            _ => (authority, if secure { 443 } else { 80 }),
        };
        if host.is_empty() {
            bail!("The address has no host name");
        }
        let path = if path.starts_with('/') { path.to_string() } else { format!("/{path}") };
        Ok(Self { secure, host: host.to_string(), port, path })
    }
}

pub struct HttpSource {
    target: Target,
    client: client::Client,
    head: Vec<u8>,
    len: u64,
    downloaded: AtomicU64,
}

impl HttpSource {
    /// Asks for the first piece, which also tells the size of the file.
    pub fn open(url: &str) -> Result<Box<dyn ByteSource>> {
        let target = Target::parse(url)?;
        let client = client::Client::new()?;
        let r = with_retries(|| client.get(&target, Some((0, HEAD - 1)), WHOLE, &AtomicU64::new(0)))?;
        match r.status {
            206 => {
                let len = r
                    .content_range
                    .as_deref()
                    .and_then(|v| v.rsplit('/').next()?.trim().parse::<u64>().ok())
                    .context("The server doesn't say how large the file is")?;
                let downloaded = AtomicU64::new(r.body.len() as u64);
                Ok(Box::new(Self { target, client, head: r.body, len, downloaded }))
            }
            200 => Ok(Box::new(r.body)),
            // a file of 0 bytes has no first piece
            416 => bail!("The file on the server is empty"),
            s => Err(status_error(s, &target.host)),
        }
    }
}

impl ByteSource for HttpSource {
    fn len(&self) -> u64 {
        self.len
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        if buf.is_empty() {
            return Ok(());
        }
        let end = offset + buf.len() as u64;
        if end <= self.head.len() as u64 {
            buf.copy_from_slice(&self.head[offset as usize..end as usize]);
            return Ok(());
        }
        let r = with_retries(|| self.client.get(&self.target, Some((offset, end - 1)), buf.len() as u64, &AtomicU64::new(0)))?;
        if r.status != 206 {
            return Err(status_error(r.status, &self.target.host));
        }
        if r.body.len() != buf.len() {
            bail!("The server sent {} instead of {} bytes", r.body.len(), buf.len());
        }
        buf.copy_from_slice(&r.body);
        self.downloaded.fetch_add(r.body.len() as u64, Ordering::Relaxed);
        Ok(())
    }

    fn bytes_read(&self) -> u64 {
        self.downloaded.load(Ordering::Relaxed)
    }
}

/// A whole answer of at most `limit` bytes, with the status of the server. `seen` tells how much has arrived.
pub fn fetch(url: &str, limit: u64, seen: &AtomicU64) -> Result<(u32, Vec<u8>)> {
    let target = Target::parse(url)?;
    let client = client::Client::new()?;
    let r = with_retries(|| client.get(&target, None, limit, seen))?;
    Ok((r.status, r.body))
}

fn status_error(status: u32, host: &str) -> anyhow::Error {
    match status {
        200 => anyhow!("{host} only sends whole files. Streaming needs a server that supports range requests."),
        401 | 403 => anyhow!("{host} refuses access to this file (HTTP {status}). A signed link may have expired."),
        404 | 410 => anyhow!("There is no such file on {host} (HTTP {status})."),
        s => anyhow!("{host} answered with HTTP {s}."),
    }
}

/// Repeats a request after a dropped connection or a busy server, not after a clear no.
fn with_retries(mut request: impl FnMut() -> Result<Response>) -> Result<Response> {
    let mut wait = Duration::from_millis(250);
    for attempt in 1.. {
        let result = request();
        let again = match &result {
            Ok(r) => matches!(r.status, 408 | 429 | 500 | 502 | 503 | 504),
            Err(e) => !e.is::<Final>(),
        };
        if !again || attempt == ATTEMPTS {
            return result;
        }
        std::thread::sleep(wait);
        wait *= 3;
    }
    unreachable!()
}

/// An error that another attempt can't change, such as an unknown host name.
#[derive(Debug)]
struct Final(String);

impl std::fmt::Display for Final {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Final {}

#[cfg(windows)]
mod client {
    use std::ffi::c_void;
    use std::ptr::null;
    use std::sync::atomic::{AtomicU64, Ordering};

    use anyhow::{anyhow, bail, Result};

    use super::{Final, Response, Target};

    type Handle = *mut c_void;

    #[link(name = "winhttp", kind = "raw-dylib")]
    extern "system" {
        fn WinHttpOpen(agent: *const u16, access: u32, proxy: *const u16, bypass: *const u16, flags: u32) -> Handle;
        fn WinHttpSetTimeouts(h: Handle, resolve: i32, connect: i32, send: i32, receive: i32) -> i32;
        fn WinHttpConnect(session: Handle, host: *const u16, port: u16, reserved: u32) -> Handle;
        fn WinHttpOpenRequest(
            connection: Handle,
            verb: *const u16,
            path: *const u16,
            version: *const u16,
            referrer: *const u16,
            accept: *const *const u16,
            flags: u32,
        ) -> Handle;
        fn WinHttpSendRequest(
            request: Handle,
            headers: *const u16,
            headers_len: u32,
            data: *const c_void,
            data_len: u32,
            total: u32,
            context: usize,
        ) -> i32;
        fn WinHttpReceiveResponse(request: Handle, reserved: *mut c_void) -> i32;
        fn WinHttpQueryHeaders(
            request: Handle,
            info: u32,
            name: *const u16,
            buffer: *mut c_void,
            len: *mut u32,
            index: *mut u32,
        ) -> i32;
        fn WinHttpReadData(request: Handle, buffer: *mut c_void, len: u32, read: *mut u32) -> i32;
        fn WinHttpCloseHandle(h: Handle) -> i32;
    }

    const ACCESS_AUTOMATIC_PROXY: u32 = 4;
    const ACCESS_DEFAULT_PROXY: u32 = 0;
    const FLAG_SECURE: u32 = 0x0080_0000;
    const FLAG_ESCAPE_DISABLE: u32 = 0x40;
    const QUERY_STATUS_CODE: u32 = 19;
    const QUERY_CONTENT_RANGE: u32 = 53;
    const QUERY_FLAG_NUMBER: u32 = 0x2000_0000;

    /// Closes the WinHTTP handle when it goes out of scope.
    struct Owned(Handle);

    impl Owned {
        fn new(h: Handle) -> Result<Self> {
            if h.is_null() {
                return Err(last_error());
            }
            Ok(Self(h))
        }
    }

    impl Drop for Owned {
        fn drop(&mut self) {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }

    // WinHTTP handles may be used from any thread; the session keeps the connections open between requests.
    unsafe impl Send for Owned {}
    unsafe impl Sync for Owned {}

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    fn last_error() -> anyhow::Error {
        let code = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
        match code {
            12002 => anyhow!("The server doesn't answer (time-out)"),
            12005 | 12006 => Final("This is not a valid web address".into()).into(),
            12007 => Final("The server name is unknown. Check the address and the internet connection.".into()).into(),
            12029 => anyhow!("No connection to the server"),
            12030 | 12152 => anyhow!("The connection was cut"),
            12175 | 12037 | 12038 | 12045 | 12157 => {
                Final(format!("No secure connection to the server is possible (Windows error {code})")).into()
            }
            _ => anyhow!("The request failed (Windows error {code})"),
        }
    }

    pub struct Client {
        session: Owned,
    }

    impl Client {
        pub fn new() -> Result<Self> {
            let agent = wide(concat!("PointCloudView/", env!("CARGO_PKG_VERSION")));
            let open = |access| unsafe { WinHttpOpen(agent.as_ptr(), access, null(), null(), 0) };
            let mut h = open(ACCESS_AUTOMATIC_PROXY);
            if h.is_null() {
                h = open(ACCESS_DEFAULT_PROXY); // before Windows 8.1
            }
            let session = Owned::new(h)?;
            unsafe { WinHttpSetTimeouts(session.0, 10_000, 10_000, 30_000, 30_000) };
            Ok(Self { session })
        }

        pub fn get(&self, t: &Target, range: Option<(u64, u64)>, limit: u64, seen: &AtomicU64) -> Result<Response> {
            let (host, verb, path) = (wide(&t.host), wide("GET"), wide(&t.path));
            let headers = range.map(|(a, b)| wide(&format!("Range: bytes={a}-{b}\r\n")));
            unsafe {
                let connection = Owned::new(WinHttpConnect(self.session.0, host.as_ptr(), t.port, 0))?;
                let flags = FLAG_ESCAPE_DISABLE | if t.secure { FLAG_SECURE } else { 0 };
                let request = Owned::new(WinHttpOpenRequest(
                    connection.0,
                    verb.as_ptr(),
                    path.as_ptr(),
                    null(),
                    null(),
                    null(),
                    flags,
                ))?;
                let (h, len) = headers.as_ref().map_or((null(), 0), |h| (h.as_ptr(), h.len() as u32 - 1));
                if WinHttpSendRequest(request.0, h, len, null(), 0, 0, 0) == 0
                    || WinHttpReceiveResponse(request.0, std::ptr::null_mut()) == 0
                {
                    return Err(last_error());
                }
                let mut status = 0u32;
                let mut size = 4u32;
                let query = QUERY_STATUS_CODE | QUERY_FLAG_NUMBER;
                if WinHttpQueryHeaders(request.0, query, null(), (&raw mut status).cast(), &mut size, std::ptr::null_mut()) == 0 {
                    return Err(last_error());
                }
                let mut text = [0u16; 128];
                let mut size = std::mem::size_of_val(&text) as u32;
                let found = WinHttpQueryHeaders(
                    request.0,
                    QUERY_CONTENT_RANGE,
                    null(),
                    text.as_mut_ptr().cast(),
                    &mut size,
                    std::ptr::null_mut(),
                ) != 0;
                let content_range = found.then(|| String::from_utf16_lossy(&text[..size as usize / 2]));

                let mut body: Vec<u8> = Vec::new();
                if matches!(status, 200 | 206) {
                    let mut part = vec![0u8; 256 * 1024];
                    loop {
                        let mut n = 0u32;
                        if WinHttpReadData(request.0, part.as_mut_ptr().cast(), part.len() as u32, &mut n) == 0 {
                            return Err(last_error());
                        }
                        if n == 0 {
                            break;
                        }
                        body.extend_from_slice(&part[..n as usize]);
                        seen.store(body.len() as u64, Ordering::Relaxed);
                        if body.len() as u64 > limit {
                            bail!(Final(super::status_error(200, &t.host).to_string()));
                        }
                    }
                }
                Ok(Response { status, content_range, body })
            }
        }
    }
}

/// Plain HTTP for tests on other systems.
#[cfg(not(windows))]
mod client {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpStream;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    use anyhow::{bail, Context, Result};

    use super::{Final, Response, Target};

    pub struct Client;

    impl Client {
        pub fn new() -> Result<Self> {
            Ok(Self)
        }

        pub fn get(&self, t: &Target, range: Option<(u64, u64)>, limit: u64, seen: &AtomicU64) -> Result<Response> {
            if t.secure {
                bail!(Final("HTTPS is only available in the Windows version".into()));
            }
            let mut s = TcpStream::connect((t.host.as_str(), t.port)).context("No connection to the server")?;
            s.set_read_timeout(Some(Duration::from_secs(30)))?;
            let range = range.map(|(a, b)| format!("Range: bytes={a}-{b}\r\n")).unwrap_or_default();
            write!(s, "GET {} HTTP/1.1\r\nHost: {}\r\n{range}Connection: close\r\n\r\n", t.path, t.host)?;
            let mut r = BufReader::new(s);
            let mut line = String::new();
            r.read_line(&mut line)?;
            let status = line.split(' ').nth(1).and_then(|v| v.parse().ok()).context("Not an HTTP answer")?;
            let mut content_range = None;
            loop {
                line.clear();
                r.read_line(&mut line)?;
                let l = line.trim_end();
                if l.is_empty() {
                    break;
                }
                if let Some((name, value)) = l.split_once(':') {
                    if name.eq_ignore_ascii_case("content-range") {
                        content_range = Some(value.trim().to_string());
                    }
                }
            }
            let mut body = Vec::new();
            if matches!(status, 200 | 206) {
                r.take(limit + 1).read_to_end(&mut body)?;
                seen.store(body.len() as u64, Ordering::Relaxed);
                if body.len() as u64 > limit {
                    bail!(Final(super::status_error(200, &t.host).to_string()));
                }
            }
            Ok(Response { status, content_range, body })
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicUsize;
    use std::sync::Arc;

    /// A small web server for a folder. It counts requests; `fail_every` makes some of them fail.
    pub(crate) fn serve(folder: PathBuf, ranges: bool, fail_every: usize) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let count = Arc::new(AtomicUsize::new(0));
        let counter = count.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (folder, counter) = (folder.clone(), counter.clone());
                std::thread::spawn(move || {
                    let n = counter.fetch_add(1, Ordering::Relaxed) + 1;
                    let mut r = BufReader::new(stream.try_clone().unwrap());
                    let mut lines = Vec::new();
                    loop {
                        let mut l = String::new();
                        if r.read_line(&mut l).unwrap_or(0) == 0 || l.trim().is_empty() {
                            break;
                        }
                        lines.push(l.trim().to_string());
                    }
                    let mut s = stream;
                    let path = lines[0].split(' ').nth(1).unwrap().split('?').next().unwrap().trim_start_matches('/').to_string();
                    if fail_every > 0 && n % fail_every == 0 {
                        let _ = write!(s, "HTTP/1.1 503 Busy\r\nContent-Length: 0\r\n\r\n");
                        return;
                    }
                    let Ok(data) = std::fs::read(folder.join(path)) else {
                        let _ = write!(s, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
                        return;
                    };
                    let range = lines.iter().find_map(|l| l.strip_prefix("Range: bytes=")).filter(|_| ranges);
                    let (head, part) = match range {
                        Some(v) => {
                            let (a, b) = v.split_once('-').unwrap();
                            let a: usize = a.parse().unwrap();
                            let b = b.parse::<usize>().unwrap().min(data.len() - 1);
                            (format!("206 Partial Content\r\nContent-Range: bytes {a}-{b}/{}", data.len()), &data[a..=b])
                        }
                        None => ("200 OK".to_string(), &data[..]),
                    };
                    let _ = write!(s, "HTTP/1.1 {head}\r\nContent-Length: {}\r\n\r\n", part.len());
                    let _ = s.write_all(part);
                });
            }
        });
        (base, count)
    }

    #[test]
    fn splits_addresses() {
        let t = Target::parse("https://u:p@host.net:8443/a/b.laz?x=1#frag").unwrap();
        assert_eq!(t, Target { secure: true, host: "host.net".into(), port: 8443, path: "/a/b.laz?x=1".into() });
        assert_eq!(Target::parse("http://host").unwrap().path, "/");
        assert!(Target::parse("ftp://host/x").is_err());
        assert!(Target::parse("https:///x").is_err());
    }

    #[test]
    fn reads_ranges_and_survives_a_busy_server() {
        let dir = std::env::temp_dir().join("pcv_http");
        std::fs::create_dir_all(&dir).unwrap();
        let data: Vec<u8> = (0..300_000u32).map(|i| (i * 7 + i / 256) as u8).collect();
        std::fs::write(dir.join("f.bin"), &data).unwrap();
        let (base, count) = serve(dir.clone(), true, 3);
        let s = HttpSource::open(&format!("{base}/f.bin?key=1")).unwrap();
        assert_eq!(s.len(), 300_000);
        let read = |at: u64, n: usize| {
            let mut b = vec![0; n];
            s.read_at(at, &mut b).unwrap();
            b
        };
        assert_eq!(read(10, 1000), data[10..1010]);
        assert_eq!(count.load(Ordering::Relaxed), 1, "the first piece is kept");
        for at in [65_000, 150_000, 299_000] {
            assert_eq!(read(at, 1000), data[at as usize..at as usize + 1000]);
        }
        let error = |url: String| HttpSource::open(&url).err().unwrap().to_string();
        assert!(error(format!("{base}/none.bin")).contains("no such file"));
        // a long list comes in pieces, with its progress
        let long: Vec<u8> = (0..1_100_000u32).map(|i| (i * 7 + i / 256) as u8).collect();
        std::fs::write(dir.join("long.vpc"), &long).unwrap();
        let progress = crate::source::Progress::default();
        let list = |p| crate::source::file::PointFile::open(&crate::source::location::Location::parse(&format!("{base}/long.vpc"))).unwrap().read_all_of("List", p);
        assert_eq!(list(&progress).unwrap(), long);
        assert_eq!(progress.state(), ("List", Some(1.0)));
        progress.cancel();
        assert!(list(&progress).is_err());
        // a server without ranges is fine for small files
        let (base, _) = serve(dir.clone(), false, 0);
        assert_eq!(HttpSource::open(&format!("{base}/f.bin")).unwrap().len(), 300_000);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
