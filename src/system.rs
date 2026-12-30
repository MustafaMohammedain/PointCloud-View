//! The few things the standard library doesn't know: local time, free memory, all processors, and safe writing.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::{Context, Result};

/// Local date and time as (year, month, day, hour, minute, second).
pub fn local_time() -> [u32; 6] {
    #[cfg(windows)]
    {
        #[repr(C)]
        #[derive(Default)]
        struct SystemTime {
            v: [u16; 8], // year, month, weekday, day, hour, minute, second, milliseconds
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GetLocalTime(t: *mut SystemTime);
        }
        let mut t = SystemTime::default();
        unsafe { GetLocalTime(&mut t) };
        [t.v[0], t.v[1], t.v[3], t.v[4], t.v[5], t.v[6]].map(u32::from)
    }
    #[cfg(not(windows))]
    {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
        let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400) as u32);
        // Howard Hinnant's civil_from_days
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        let year = (yoe + era * 400) as u32 + (month <= 2) as u32;
        [year, month, day, rem / 3600, rem / 60 % 60, rem % 60]
    }
}

/// Processors that this program can use, as the system counts them.
pub fn cores() -> usize {
    static CORES: OnceLock<usize> = OnceLock::new();
    *CORES.get_or_init(|| {
        let known = std::thread::available_parallelism().map_or(4, |n| n.get());
        // Windows puts them into groups of 64 at most, and the standard library only knows the first group
        #[cfg(windows)]
        let known = {
            #[link(name = "kernel32")]
            extern "system" {
                fn GetActiveProcessorCount(group: u16) -> u32;
            }
            const ALL_GROUPS: u16 = 0xFFFF;
            known.max(unsafe { GetActiveProcessorCount(ALL_GROUPS) } as usize)
        };
        known
    })
}

/// Makes the calling thread give way to others, so that the window stays quick while all processors are busy.
pub fn give_way() {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentThread() -> *mut std::ffi::c_void;
            fn SetThreadPriority(thread: *mut std::ffi::c_void, priority: i32) -> i32;
        }
        const BELOW_NORMAL: i32 = -1;
        unsafe { SetThreadPriority(GetCurrentThread(), BELOW_NORMAL) };
    }
}

/// Memory of the computer in bytes: all of it, and what programs can still use. 8 and 4 GB if the system doesn't tell.
pub fn memory() -> (u64, u64) {
    const FALLBACK: (u64, u64) = (8 << 30, 4 << 30);
    #[cfg(windows)]
    {
        #[repr(C)]
        #[derive(Default)]
        struct MemoryStatusEx {
            length: u32,
            load: u32,
            v: [u64; 7], // total and available: physical, page file, virtual; then available extended virtual
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GlobalMemoryStatusEx(m: *mut MemoryStatusEx) -> i32;
        }
        let mut m = MemoryStatusEx { length: std::mem::size_of::<MemoryStatusEx>() as u32, ..Default::default() };
        if unsafe { GlobalMemoryStatusEx(&mut m) } != 0 {
            return (m.v[0], m.v[1]);
        }
        FALLBACK
    }
    #[cfg(not(windows))]
    {
        let text = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
        let value = |name: &str| text.lines().find(|l| l.starts_with(name))?.split_whitespace().nth(1)?.parse::<u64>().ok();
        value("MemTotal").zip(value("MemAvailable")).map_or(FALLBACK, |(all, free)| (all * 1024, free * 1024))
    }
}

/// Writes a file in one go: either the new content is there completely, or the old file is still as it was.
pub fn write_safely(path: &Path, data: &[u8]) -> Result<()> {
    let name = path.file_name().context("The file has no name")?.to_string_lossy().to_string();
    let temporary = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    let write = || -> std::io::Result<()> {
        let mut f = std::fs::File::create(&temporary)?;
        f.write_all(data)?;
        // on the disk before the old file goes
        f.sync_all()?;
        drop(f);
        std::fs::rename(&temporary, path)
    };
    write().inspect_err(|_| drop(std::fs::remove_file(&temporary))).with_context(|| format!("{} cannot be written", path.display()))
}

/// The user's folder for documents. It can be on another drive or in OneDrive.
pub fn documents() -> PathBuf {
    #[cfg(windows)]
    {
        #[repr(C)]
        struct Guid(u32, u16, u16, [u8; 8]);
        #[link(name = "shell32")]
        extern "system" {
            fn SHGetKnownFolderPath(id: *const Guid, flags: u32, token: *mut std::ffi::c_void, path: *mut *mut u16) -> i32;
        }
        #[link(name = "ole32")]
        extern "system" {
            fn CoTaskMemFree(p: *mut std::ffi::c_void);
        }
        const DOCUMENTS: Guid = Guid(0xFDD3_9AD0, 0x238F, 0x46AF, [0xAD, 0xB4, 0x6C, 0x85, 0x48, 0x03, 0x69, 0xC7]);
        let mut text = std::ptr::null_mut();
        let found = unsafe { SHGetKnownFolderPath(&DOCUMENTS, 0, std::ptr::null_mut(), &mut text) } == 0 && !text.is_null();
        let path = found.then(|| {
            let len = (0..32_768).take_while(|&i| unsafe { *text.add(i) } != 0).count();
            String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, len) })
        });
        unsafe { CoTaskMemFree(text.cast()) };
        if let Some(p) = path {
            return p.into();
        }
    }
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
    home.map_or_else(std::env::temp_dir, |h| PathBuf::from(h).join("Documents"))
}

/// Where this program keeps its settings.
pub fn settings_folder() -> PathBuf {
    std::env::var_os("APPDATA").map_or_else(std::env::temp_dir, PathBuf::from).join("PointCloudView")
}

#[cfg(test)]
mod tests {
    #[test]
    fn values_are_plausible() {
        let t = super::local_time();
        assert!(t[0] >= 2024 && (1..=12).contains(&t[1]) && (1..=31).contains(&t[2]) && t[3] < 24);
        let (all, free) = super::memory();
        assert!(all >= free && free > 1 << 20);
        assert!(super::cores() >= std::thread::available_parallelism().map_or(1, |n| n.get()));
        super::give_way();
    }
}
