//! Small pictures of the scenes that were opened last, for the start page. How a scene was left is kept beside its picture,
//! see `resume.rs`.

use std::io::Cursor;
use std::path::PathBuf;

use eframe::egui::ColorImage;

use crate::source::location::Location;
use crate::system;

/// Twice as large as they are shown, for fine screens.
pub const SIZE: [usize; 2] = [432, 243];

fn folder() -> PathBuf {
    system::settings_folder().join("previews")
}

/// One name for each set of clouds, whatever their order.
fn name(scene: &[Location], ending: &str) -> String {
    let mut all: Vec<String> = scene.iter().map(|l| l.to_string().to_lowercase()).collect();
    all.sort();
    let hash = all.join("\n").bytes().fold(0xCBF2_9CE4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01B3));
    format!("{hash:016x}.{ending}")
}

pub fn file(scene: &[Location], ending: &str) -> PathBuf {
    folder().join(name(scene, ending))
}

/// Cuts the middle out of a picture in the shape of `SIZE` and makes it that small.
fn reduce(size: [usize; 2], rgba: &[u8]) -> Vec<u8> {
    let [w, h] = size;
    let share = (w as f64 / SIZE[0] as f64).min(h as f64 / SIZE[1] as f64);
    let (left, top) = ((w as f64 - share * SIZE[0] as f64) * 0.5, (h as f64 - share * SIZE[1] as f64) * 0.5);
    let edge = |start: f64, i: usize, end: usize| ((start + share * i as f64) as usize).min(end - 1);
    let mut out = Vec::with_capacity(SIZE[0] * SIZE[1] * 3);
    for y in 0..SIZE[1] {
        let (y0, y1) = (edge(top, y, h), edge(top, y + 1, h));
        for x in 0..SIZE[0] {
            let (x0, x1) = (edge(left, x, w), edge(left, x + 1, w));
            let mut sum = [0u32; 3];
            let mut n = 0;
            for yy in y0..=y1.max(y0 + 1) - 1 {
                for xx in x0..=x1.max(x0 + 1) - 1 {
                    let at = (yy * w + xx) * 4;
                    (0..3).for_each(|c| sum[c] += rgba[at + c] as u32);
                    n += 1;
                }
            }
            out.extend(sum.map(|s| (s / n) as u8));
        }
    }
    out
}

/// Keeps a picture of a scene. It takes a moment, so this belongs into a thread of its own.
pub fn store(scene: &[Location], size: [u32; 2], rgba: &[u8]) {
    let size = size.map(|v| v as usize);
    if size[0] < 32 || size[1] < 32 || rgba.len() < size[0] * size[1] * 4 {
        return;
    }
    let small = reduce(size, rgba);
    let Some(picture) = image::RgbImage::from_raw(SIZE[0] as u32, SIZE[1] as u32, small) else { return };
    let mut data = Cursor::new(Vec::new());
    if picture.write_to(&mut data, image::ImageFormat::Png).is_ok() && std::fs::create_dir_all(folder()).is_ok() {
        // not worth a message if it fails
        let _ = system::write_safely(&file(scene, "png"), data.get_ref());
    }
}

pub fn load(scene: &[Location]) -> Option<ColorImage> {
    let data = std::fs::read(file(scene, "png")).ok()?;
    let picture = image::load_from_memory_with_format(&data, image::ImageFormat::Png).ok()?.to_rgb8();
    let size = [picture.width() as usize, picture.height() as usize];
    (size == SIZE).then(|| ColorImage::from_rgb(size, picture.as_raw()))
}

/// Removes what belongs to scenes that are no longer listed.
pub fn tidy(scenes: &[Vec<Location>]) {
    let used: Vec<String> = scenes.iter().map(|s| name(s, "")).collect();
    for f in std::fs::read_dir(folder()).into_iter().flatten().flatten() {
        let own = f.file_name().to_string_lossy().to_string();
        // only what this program has written
        let ours = own.len() > 17 && own.as_bytes()[16] == b'.' && own[..16].bytes().all(|b| b.is_ascii_hexdigit()) && matches!(&own[17..], "png" | "json");
        if ours && !used.iter().any(|u| own.starts_with(u)) {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_cut_and_reduced() {
        // red in the middle, blue at both sides, which don't fit
        let size = [1000usize, 243];
        let rgba: Vec<u8> = (0..size[0] * size[1])
            .flat_map(|i| if (284..716).contains(&(i % size[0])) { [200, 10, 20, 255] } else { [0, 0, 255, 255] })
            .collect();
        let out = reduce(size, &rgba);
        assert_eq!(out.len(), SIZE[0] * SIZE[1] * 3);
        assert!(out.chunks(3).all(|c| c == [200, 10, 20]));
        // larger and smaller ones
        for size in [[2560usize, 1368], [100, 90]] {
            let out = reduce(size, &vec![77; size[0] * size[1] * 4]);
            assert!(out.iter().all(|v| *v == 77) && out.len() == SIZE[0] * SIZE[1] * 3);
        }
    }

    #[test]
    fn the_order_of_the_clouds_does_not_matter() {
        let l = |t: &str| Location::parse(t);
        let name = |scene: &[Location]| name(scene, "png");
        assert_eq!(name(&[l("/a.laz"), l("/b.laz")]), name(&[l("/b.laz"), l("/a.laz")]));
        assert_ne!(name(&[l("/a.laz")]), name(&[l("/b.laz")]));
        assert_eq!(name(&[l("/a.laz")]).len(), 20);
    }
}
