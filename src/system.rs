//! The few things the standard library doesn't know: local time, free memory, all processors, and safe writing.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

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

/// The time until the screen shows the next picture, and the time between two of them. None if the system doesn't tell.
pub fn next_refresh() -> Option<(Duration, Duration)> {
    #[cfg(windows)]
    {
        /// DWM_TIMING_INFO, which has no gaps between its fields. Only two of them are used here.
        #[repr(C, align(8))]
        struct Timing([u8; Self::SIZE]);
        impl Timing {
            const SIZE: usize = 292;
            const PERIOD: usize = 12;
            const LAST: usize = 28;
            fn value(&self, at: usize) -> i64 {
                i64::from_le_bytes(self.0[at..at + 8].try_into().unwrap_or_default())
            }
        }
        #[link(name = "dwmapi")]
        extern "system" {
            fn DwmGetCompositionTimingInfo(window: *mut std::ffi::c_void, info: *mut Timing) -> i32;
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn QueryPerformanceCounter(ticks: *mut i64) -> i32;
            fn QueryPerformanceFrequency(ticks: *mut i64) -> i32;
        }
        let mut t = Timing([0; Timing::SIZE]);
        t.0[..4].copy_from_slice(&(Timing::SIZE as u32).to_le_bytes());
        let (mut now, mut second) = (0, 0);
        let told = unsafe {
            DwmGetCompositionTimingInfo(std::ptr::null_mut(), &mut t) == 0
                && QueryPerformanceCounter(&mut now) != 0
                && QueryPerformanceFrequency(&mut second) != 0
        };
        let (period, last) = (t.value(Timing::PERIOD), t.value(Timing::LAST));
        // between 20 and 1000 pictures per second
        if !told || second <= 0 || !(second / 1000..=second / 20).contains(&period) {
            return None;
        }
        let time = |ticks: i64| Duration::from_secs_f64(ticks as f64 / second as f64);
        Some((time(period - (now - last).rem_euclid(period)), time(period)))
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// The windows of the calling thread, also hidden ones.
#[cfg(windows)]
fn own_windows() -> Vec<*mut std::ffi::c_void> {
    use std::ffi::c_void;
    #[link(name = "user32")]
    extern "system" {
        fn EnumThreadWindows(thread: u32, each: extern "system" fn(*mut c_void, *mut c_void) -> i32, with: *mut c_void) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThreadId() -> u32;
    }
    extern "system" fn collect(window: *mut c_void, all: *mut c_void) -> i32 {
        unsafe { &mut *all.cast::<Vec<*mut c_void>>() }.push(window);
        1
    }
    let mut all = Vec::new();
    unsafe { EnumThreadWindows(GetCurrentThreadId(), collect, (&raw mut all).cast()) };
    all
}

/// Moves this program's window into the part of its screen that is not covered by the taskbar, and makes it smaller if it
/// doesn't fit. Windows itself lets a new window reach below the lower edge of the screen.
pub fn keep_on_screen(title: &str) {
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        #[repr(C)]
        #[derive(Default)]
        struct MonitorInfo {
            size: u32,
            all: [i32; 4],
            free: [i32; 4],
            flags: u32,
        }
        #[link(name = "user32")]
        extern "system" {
            fn GetWindowTextW(window: *mut c_void, text: *mut u16, room: i32) -> i32;
            fn GetWindowRect(window: *mut c_void, rect: *mut [i32; 4]) -> i32;
            fn MonitorFromWindow(window: *mut c_void, or: u32) -> *mut c_void;
            fn GetMonitorInfoW(monitor: *mut c_void, info: *mut MonitorInfo) -> i32;
            fn SetWindowPos(window: *mut c_void, after: *mut c_void, x: i32, y: i32, width: i32, height: i32, flags: u32) -> i32;
        }
        const NEAREST: u32 = 2;
        const KEEP_ORDER_AND_FOCUS: u32 = 0x4 | 0x10;
        let name = |w: *mut c_void| {
            let mut text = [0u16; 64];
            let n = unsafe { GetWindowTextW(w, text.as_mut_ptr(), text.len() as i32) }.max(0) as usize;
            String::from_utf16_lossy(&text[..n])
        };
        let Some(w) = own_windows().into_iter().find(|w| name(*w) == title) else { return };
        let mut info = MonitorInfo { size: std::mem::size_of::<MonitorInfo>() as u32, ..Default::default() };
        let mut now = [0; 4];
        unsafe {
            if GetWindowRect(w, &mut now) == 0 || GetMonitorInfoW(MonitorFromWindow(w, NEAREST), &mut info) == 0 {
                return;
            }
            let [l, t, r, b] = fit(now, info.free);
            if [l, t, r, b] != now {
                SetWindowPos(w, std::ptr::null_mut(), l, t, r - l, b - t, KEEP_ORDER_AND_FOCUS);
            }
        }
    }
    #[cfg(not(windows))]
    let _ = title;
}

/// Hides the windows of the calling thread. What is still to be done at the end happens behind the scenes.
pub fn hide_windows() {
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        #[link(name = "user32")]
        extern "system" {
            fn IsWindowVisible(window: *mut c_void) -> i32;
            fn ShowWindow(window: *mut c_void, how: i32) -> i32;
        }
        const HIDE: i32 = 0;
        for w in own_windows() {
            unsafe {
                if IsWindowVisible(w) != 0 {
                    ShowWindow(w, HIDE);
                }
            }
        }
    }
}

/// Left, top, right and bottom of a window that has to stay within a part of the screen.
#[cfg_attr(not(windows), allow(dead_code))]
fn fit([l, t, r, b]: [i32; 4], free: [i32; 4]) -> [i32; 4] {
    let side = |from: i32, to: i32, lowest: i32, highest: i32| {
        let size = (to - from).min(highest - lowest);
        let from = from.min(highest - size).max(lowest);
        (from, from + size)
    };
    let ((l, r), (t, b)) = (side(l, r, free[0], free[2]), side(t, b, free[1], free[3]));
    [l, t, r, b]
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

/// True for a file on another computer, such as a network drive.
pub fn is_on_network(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use std::path::{Component, Prefix};
        #[link(name = "kernel32")]
        extern "system" {
            fn GetDriveTypeW(root: *const u16) -> u32;
        }
        const REMOTE: u32 = 4;
        let full = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let Some(Component::Prefix(p)) = full.components().next() else { return false };
        match p.kind() {
            Prefix::UNC(..) | Prefix::VerbatimUNC(..) => true,
            Prefix::Disk(_) | Prefix::VerbatimDisk(_) => {
                let root: Vec<u16> = p.as_os_str().encode_wide().chain("\\\0".encode_utf16()).collect();
                unsafe { GetDriveTypeW(root.as_ptr()) == REMOTE }
            }
            _ => false,
        }
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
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
    use super::*;
    #[test]
    fn values_are_plausible() {
        let t = super::local_time();
        assert!(t[0] >= 2024 && (1..=12).contains(&t[1]) && (1..=31).contains(&t[2]) && t[3] < 24);
        let (all, free) = super::memory();
        assert!(all >= free && free > 1 << 20);
        assert!(super::cores() >= std::thread::available_parallelism().map_or(1, |n| n.get()));
        super::give_way();
    }

    #[test]
    fn knows_what_is_on_another_computer() {
        assert!(!is_on_network(&std::env::temp_dir().join("a.laz")));
        assert_eq!(is_on_network(Path::new(r"\\server\share\a.laz")), cfg!(windows));
    }

    #[test]
    fn a_window_stays_on_the_screen() {
        // full HD with a taskbar of 48 pixels, and a second screen to the left of it
        let free = [0, 0, 1920, 1032];
        assert_eq!(fit([190, 183, 1646, 1102], free), [190, 113, 1646, 1032]);
        assert_eq!(fit([100, 100, 1000, 700], free), [100, 100, 1000, 700]);
        assert_eq!(fit([-300, -20, 2100, 1300], free), free);
        assert_eq!(fit([-900, 500, 100, 1500], [-1280, 0, 0, 984]), [-1000, 0, 0, 984]);
        keep_on_screen("a window that is not there");
    }

    #[test]
    fn the_refresh_of_the_screen_is_believable() {
        // a computer without a screen doesn't have to know it
        if let Some((next, period)) = next_refresh() {
            assert!(next <= period && period < Duration::from_millis(51) && period >= Duration::from_micros(990), "{next:?} {period:?}");
        }
    }
}
