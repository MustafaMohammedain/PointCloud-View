//! How points are coloured: ramps, classes and returns.

use std::sync::Arc;

use eframe::egui::Color32;
use serde::{Deserialize, Serialize};

use crate::packed::PackedPoint;
use crate::renderer::PALETTE_LEN;

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    Rgb = 0,
    Elevation = 1,
    Intensity = 2,
    Class = 3,
    Returns = 4,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ramp {
    Turbo,
    Viridis,
    Spectral,
    Terrain,
    Plasma,
    Cividis,
    Grey,
}

impl Ramp {
    pub const ALL: [(Ramp, &'static str); 7] = [
        (Ramp::Turbo, "Turbo"),
        (Ramp::Viridis, "Viridis"),
        (Ramp::Spectral, "Spectral"),
        (Ramp::Terrain, "Terrain"),
        (Ramp::Plasma, "Plasma"),
        (Ramp::Cividis, "Cividis"),
        (Ramp::Grey, "Grey"),
    ];

    fn stops(self) -> [[f32; 3]; 5] {
        match self {
            Ramp::Turbo => [[0.18, 0.24, 0.72], [0.12, 0.68, 0.85], [0.24, 0.82, 0.42], [0.96, 0.84, 0.20], [0.88, 0.22, 0.16]],
            Ramp::Viridis => [[0.267, 0.005, 0.329], [0.230, 0.322, 0.546], [0.128, 0.566, 0.551], [0.369, 0.789, 0.383], [0.993, 0.906, 0.144]],
            Ramp::Spectral => [[0.20, 0.53, 0.74], [0.67, 0.87, 0.64], [1.00, 1.00, 0.75], [0.99, 0.68, 0.38], [0.84, 0.24, 0.31]],
            Ramp::Terrain => [[0.20, 0.35, 0.68], [0.24, 0.68, 0.42], [0.88, 0.84, 0.46], [0.58, 0.42, 0.28], [0.96, 0.96, 0.96]],
            Ramp::Plasma => [[0.050, 0.030, 0.528], [0.494, 0.012, 0.658], [0.798, 0.280, 0.470], [0.973, 0.581, 0.254], [0.940, 0.975, 0.131]],
            Ramp::Cividis => [[0.000, 0.135, 0.305], [0.255, 0.305, 0.420], [0.486, 0.482, 0.471], [0.737, 0.682, 0.424], [0.996, 0.910, 0.220]],
            Ramp::Grey => [[0.08; 3], [0.31; 3], [0.54; 3], [0.77; 3], [1.0; 3]],
        }
    }

    pub fn at(self, t: f32) -> Color32 {
        let v = t.clamp(0.0, 1.0) * 4.0;
        let i = (v as usize).min(3);
        let (a, b) = (self.stops()[i], self.stops()[i + 1]);
        let c = |k: usize| ((a[k] + (b[k] - a[k]) * (v - i as f32)) * 255.0).round() as u8;
        Color32::from_rgb(c(0), c(1), c(2))
    }
}

/// Names of the classes in the LAS 1.4 standard.
pub fn class_name(c: u8) -> String {
    let known = match c {
        0 => "Never classified",
        1 => "Unclassified",
        2 => "Ground",
        3 => "Low vegetation",
        4 => "Medium vegetation",
        5 => "High vegetation",
        6 => "Building",
        7 => "Low noise",
        8 => "Key point",
        9 => "Water",
        10 => "Rail",
        11 => "Road",
        12 => "Overlap",
        13 => "Wire, guard",
        14 => "Wire, conductor",
        15 => "Transmission tower",
        16 => "Wire connector",
        17 => "Bridge deck",
        18 => "High noise",
        19 => "Overhead structure",
        20 => "Ignored ground",
        21 => "Snow",
        22 => "Temporal exclusion",
        23..=63 => "Reserved",
        _ => "User-defined",
    };
    if c >= 23 { format!("{known} {c}") } else { known.to_string() }
}

pub fn class_colour(c: u8) -> Color32 {
    const KNOWN: [[u8; 3]; 23] = [
        [140, 145, 152],
        [173, 173, 178],
        [194, 143, 87],
        [150, 206, 92],
        [61, 173, 71],
        [31, 128, 56],
        [230, 87, 66],
        [245, 51, 214],
        [250, 220, 120],
        [51, 138, 240],
        [120, 92, 70],
        [104, 116, 130],
        [214, 196, 160],
        [255, 210, 70],
        [255, 170, 40],
        [92, 104, 210],
        [150, 160, 240],
        [200, 120, 200],
        [200, 30, 120],
        [80, 200, 200],
        [160, 120, 90],
        [240, 248, 255],
        [210, 160, 160],
    ];
    match KNOWN.get(c as usize) {
        Some(&[r, g, b]) => Color32::from_rgb(r, g, b),
        // evenly spread hues, far apart for neighbouring codes
        None => {
            let hue = (c as f32 * 0.618_034).fract();
            eframe::egui::ecolor::Hsva::new(hue, 0.62, 0.92, 1.0).into()
        }
    }
}

/// Single, first of several, in between, last of several.
pub const RETURNS: [(&str, Color32); 4] = [
    ("Single", Color32::from_rgb(196, 204, 212)),
    ("First", Color32::from_rgb(90, 200, 110)),
    ("In between", Color32::from_rgb(240, 182, 87)),
    ("Last", Color32::from_rgb(92, 150, 240)),
];

fn return_kind(p: PackedPoint) -> usize {
    match (p.return_number(), p.returns()) {
        (_, 0 | 1) => 0,
        (1, _) => 1,
        (n, all) if n >= all => 3,
        _ => 2,
    }
}

/// The colour settings of a view.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Colours {
    pub mode: Mode,
    pub ramp: Ramp,
    pub elevation: (f64, f64),
    pub intensity: (f64, f64),
    pub brightness: f32,
}

impl Colours {
    /// Colour table for the graphics card.
    pub fn table(ramp: Ramp) -> Arc<[u32]> {
        let ramp = (0..256).map(|i| ramp.at(i as f32 / 255.0));
        let classes = (0..=255u8).map(class_colour);
        let all: Vec<u32> = ramp.chain(classes).chain(RETURNS.iter().map(|r| r.1)).map(|c| u32::from_le_bytes(c.to_array())).collect();
        debug_assert_eq!(all.len(), PALETTE_LEN);
        all.into()
    }

    /// The same colour as in the 3D view, for the profile.
    pub fn of(&self, p: PackedPoint, z: f64, has_rgb: bool) -> Color32 {
        let share = |v: f64, (lo, hi): (f64, f64)| ((v - lo) / (hi - lo).max(1e-9)) as f32;
        let c = match self.mode {
            Mode::Elevation => self.ramp.at(share(z, self.elevation)),
            Mode::Intensity => self.ramp.at(share(p.intensity() as f64, self.intensity)),
            Mode::Class => class_colour(p.class()),
            Mode::Returns => RETURNS[return_kind(p)].1,
            Mode::Rgb if has_rgb => {
                let [r, g, b] = p.rgb();
                Color32::from_rgb(r, g, b)
            }
            Mode::Rgb => Color32::from_gray((share(p.intensity() as f64, self.intensity).clamp(0.05, 1.0) * 255.0) as u8),
        };
        let bright = |v: u8| (v as f32 * self.brightness).min(255.0) as u8;
        Color32::from_rgb(bright(c.r()), bright(c.g()), bright(c.b()))
    }
}

pub fn severity(s: &str) -> Color32 {
    match s {
        "Low" => Color32::from_rgb(0x3F, 0xCF, 0x8E),
        "High" => Color32::from_rgb(0xFF, 0x8A, 0x3D),
        "Critical" => Color32::from_rgb(0xFF, 0x5C, 0x5C),
        _ => Color32::from_rgb(0xF3, 0xB6, 0x5B),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packed::Attrs;

    #[test]
    fn returns_are_told_apart() {
        let kind = |return_number, returns| return_kind(PackedPoint::new([0; 3], Attrs { return_number, returns, ..Default::default() }));
        assert_eq!([kind(0, 0), kind(1, 1), kind(1, 3), kind(2, 3), kind(3, 3)], [0, 0, 1, 2, 3]);
        assert_eq!(Colours::table(Ramp::Turbo).len(), PALETTE_LEN);
    }
}
