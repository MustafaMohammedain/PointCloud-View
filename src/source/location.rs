//! Where a cloud is: on a drive or behind a web address.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Location {
    File(PathBuf),
    Url(String),
}

impl Location {
    /// A web address or a path, as typed, pasted or passed on the command line.
    pub fn parse(text: &str) -> Self {
        let t = text.trim().trim_matches('"').trim();
        let lower = t.to_ascii_lowercase();
        if lower.starts_with("http://") || lower.starts_with("https://") {
            return Location::Url(encode(t));
        }
        // Public buckets can be read through their web address.
        if let Some((bucket, key)) = lower.starts_with("s3://").then(|| t[5..].split_once('/')).flatten() {
            return Location::Url(encode(&format!("https://{bucket}.s3.amazonaws.com/{key}")));
        }
        Location::File(PathBuf::from(t))
    }

    pub fn is_url(&self) -> bool {
        matches!(self, Location::Url(_))
    }

    pub fn path(&self) -> Option<&Path> {
        match self {
            Location::File(p) => Some(p),
            Location::Url(_) => None,
        }
    }

    /// Splits a web address into everything before the query, and the query with its question mark.
    fn split_query(url: &str) -> (&str, &str) {
        let at = url.find(['?', '#']).unwrap_or(url.len());
        (&url[..at], &url[at..])
    }

    /// Last part of the path, without a query.
    pub fn name(&self) -> String {
        match self {
            Location::File(p) => p.file_name().map_or_else(|| p.display().to_string(), |s| s.to_string_lossy().to_string()),
            Location::Url(u) => {
                let path = Self::split_query(u).0.trim_end_matches('/');
                let name = path.rsplit('/').next().unwrap_or(path);
                decode_percent(name)
            }
        }
    }

    /// The path of a web address without its query.
    pub fn url_path(&self) -> Option<&str> {
        match self {
            Location::File(_) => None,
            Location::Url(u) => Some(Self::split_query(u).0),
        }
    }

    pub fn has_query(&self) -> bool {
        matches!(self, Location::Url(u) if !Self::split_query(u).1.is_empty())
    }

    /// The host of a web address.
    pub fn host(&self) -> Option<&str> {
        match self {
            Location::File(_) => None,
            Location::Url(u) => u.split("://").nth(1)?.split(['/', '?', '#']).next(),
        }
    }

    /// The folder this is in.
    pub fn folder(&self) -> Location {
        match self {
            Location::File(p) => Location::File(p.parent().map(Path::to_path_buf).unwrap_or_default()),
            Location::Url(u) => {
                let (path, query) = Self::split_query(u);
                Location::Url(format!("{}{query}", path.rfind('/').filter(|&i| i > 7).map_or(path, |i| &path[..i])))
            }
        }
    }

    /// A file next to this one. The query of an address stays, as it often is the key.
    pub fn sibling(&self, name: &str) -> Location {
        match self {
            Location::File(p) => Location::File(p.parent().unwrap_or(Path::new("")).join(name)),
            Location::Url(u) => {
                let (path, query) = Self::split_query(u);
                let folder = path.rfind('/').filter(|&i| i > 7).map_or(path, |i| &path[..i]);
                Location::Url(format!("{folder}/{name}{query}"))
            }
        }
    }
}

impl std::fmt::Display for Location {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Location::File(p) => write!(f, "{}", p.display()),
            // keys in the query don't belong on the screen
            Location::Url(u) => write!(f, "{}", Self::split_query(u).0),
        }
    }
}

/// Spaces and letters outside of ASCII become percent signs with their UTF-8 bytes, as servers expect it.
fn encode(url: &str) -> String {
    let host_at = url.find("://").map_or(0, |i| i + 3);
    let path_at = url[host_at..].find(['/', '?']).map_or(url.len(), |i| host_at + i);
    let mut out = url[..path_at].to_string();
    for b in url[path_at..].bytes() {
        match b {
            b'!'..=b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn decode_percent(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| s.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(v) => {
                out.push(v);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_and_paths() {
        let u = Location::parse(" https://host.net/data/My%20cloud.copc.laz?sig=a%2Fb&x=1 ");
        assert!(u.is_url());
        assert_eq!(u.name(), "My cloud.copc.laz");
        assert_eq!(u.host(), Some("host.net"));
        assert!(u.has_query() && !Location::parse("http://a.b/x.laz").has_query());
        assert_eq!(u.to_string(), "https://host.net/data/My%20cloud.copc.laz");
        assert_eq!(u.sibling("octree.bin"), Location::Url("https://host.net/data/octree.bin?sig=a%2Fb&x=1".into()));
        assert_eq!(u.folder().name(), "data");
        assert_eq!(Location::parse("http://a.b/x.laz").sibling("y"), Location::Url("http://a.b/y".into()));
        assert_eq!(Location::parse("s3://bucket/a/b.laz"), Location::Url("https://bucket.s3.amazonaws.com/a/b.laz".into()));
        let arabic = Location::parse("https://a.b/مسح 1.laz");
        assert_eq!(arabic, Location::Url("https://a.b/%D9%85%D8%B3%D8%AD%201.laz".into()));
        assert_eq!(arabic.name(), "مسح 1.laz");
        let f = Location::parse("\"C:/data/a.laz\"");
        assert_eq!(f.name(), "a.laz");
        assert_eq!(f.sibling("b.laz"), Location::File(PathBuf::from("C:/data/b.laz")));
    }
}
