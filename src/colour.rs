//! How points are coloured: ramps, classes and returns.

use std::sync::{Arc, OnceLock};

use eframe::egui::Color32;
use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::packed::PackedPoint;
use crate::renderer::PALETTE_LEN;
use crate::source::las::angle_of;

/// The numbers are those in `points.wgsl`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    Rgb = 0,
    Elevation = 1,
    Intensity = 2,
    Class = 3,
    Returns = 4,
    /// One colour for each open cloud.
    Layer = 5,
    /// Colour by height, brightness by intensity.
    Glow = 6,
    FlightLine = 7,
    ScanAngle = 8,
}

impl Mode {
    pub const ALL: [(Mode, &'static str); 9] = [
        (Mode::Rgb, "True colour"),
        (Mode::Elevation, "Height"),
        (Mode::Glow, "Height and intensity"),
        (Mode::Intensity, "Intensity"),
        (Mode::Class, "Class"),
        (Mode::Returns, "Return"),
        (Mode::FlightLine, "Flight line"),
        (Mode::ScanAngle, "Scan angle"),
        (Mode::Layer, "Dataset"),
    ];

    pub fn uses_ramp(self) -> bool {
        matches!(self, Mode::Elevation | Mode::Intensity | Mode::Glow | Mode::ScanAngle)
    }
}

/// Colour ramps. The first ones were made for this program, the others are well-known.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ramp {
    Aurora,
    Neon,
    Hologram,
    Sunset,
    Lava,
    IceAndFire,
    DeepSea,
    Prism,
    Dunes,
    Emerald,
    Thermal,
    Candy,
    Turbo,
    Viridis,
    Plasma,
    Cividis,
    Spectral,
    Terrain,
    Grey,
}

impl Ramp {
    pub const OWN: [(Ramp, &'static str); 12] = [
        (Ramp::Aurora, "Aurora"),
        (Ramp::Neon, "Neon"),
        (Ramp::Hologram, "Hologram"),
        (Ramp::Sunset, "Sunset"),
        (Ramp::Lava, "Lava"),
        (Ramp::IceAndFire, "Ice and fire"),
        (Ramp::DeepSea, "Deep sea"),
        (Ramp::Prism, "Prism"),
        (Ramp::Dunes, "Dunes"),
        (Ramp::Emerald, "Emerald"),
        (Ramp::Thermal, "Thermal"),
        (Ramp::Candy, "Candy"),
    ];
    pub const CLASSIC: [(Ramp, &'static str); 7] = [
        (Ramp::Turbo, "Turbo"),
        (Ramp::Viridis, "Viridis"),
        (Ramp::Plasma, "Plasma"),
        (Ramp::Cividis, "Cividis"),
        (Ramp::Spectral, "Spectral"),
        (Ramp::Terrain, "Terrain"),
        (Ramp::Grey, "Grey"),
    ];

    /// Colours at equal distances. The lowest one is bright enough for a dark background.
    fn stops(self) -> &'static [u32] {
        match self {
            Ramp::Aurora => &[0x2B3A8C, 0x1F6FA8, 0x12A5A0, 0x2BD98A, 0xA6F59A, 0xF2F7C4, 0xE9A8E8, 0xB45CF0],
            Ramp::Neon => &[0x3A1FB8, 0x7A20F0, 0xD61FE0, 0xFF2E97, 0xFF6B4A, 0xFFC02E, 0xF9FF7A],
            Ramp::Hologram => &[0x0B4A5E, 0x0A7F96, 0x12B8CC, 0x43E8F0, 0xA9FBFF, 0xF4FFFF],
            Ramp::Sunset => &[0x3B2A78, 0x7A2F94, 0xC23A8A, 0xF0596B, 0xFF9150, 0xFFCB62, 0xFFF3B8],
            Ramp::Lava => &[0x4A0F1E, 0x8E1220, 0xD3271B, 0xFA5B14, 0xFF9C1A, 0xFFD84F, 0xFFFBD6],
            Ramp::IceAndFire => &[0xBDF6FF, 0x4CC9F5, 0x2A78D8, 0x3A3F78, 0x8E2A4E, 0xE0452F, 0xFF9A2E, 0xFFE98A],
            Ramp::DeepSea => &[0x1B2A6B, 0x1D4FA3, 0x1580C4, 0x1FB4D2, 0x5FE0D0, 0xB5F7DC, 0xF3FFF2],
            Ramp::Prism => &[0x5B5BF0, 0x2E9BF5, 0x16C8C0, 0x3BD968, 0xB5DC32, 0xFFC62E, 0xFF7E45, 0xF4508E, 0xC055F0],
            Ramp::Dunes => &[0x5A2E2A, 0x8C4630, 0xBE6A3A, 0xDD9550, 0xEDBE78, 0xF6DEA8, 0xFFF6DF],
            Ramp::Emerald => &[0x0E4B45, 0x0F7358, 0x1A9E62, 0x5CC65F, 0xABE05E, 0xE8F28A, 0xFFFFDC],
            Ramp::Thermal => &[0x2A1A6E, 0x6A1B9A, 0xB02A8A, 0xE4485A, 0xF97F2C, 0xFDBB2D, 0xFFF08A, 0xFFFFFF],
            Ramp::Candy => &[0x7F7BFF, 0x5CC3FF, 0x6BF0D8, 0xC9F7A5, 0xFFE59A, 0xFFB3A7, 0xFF8CC6],
            Ramp::Turbo => &[0x3B4CC0, 0x3B8BF5, 0x1FC9D8, 0x2FE58E, 0x9BF248, 0xE8D62F, 0xFB9A24, 0xEA4B12, 0xA81A08],
            Ramp::Viridis => &[0x440154, 0x46327E, 0x365C8D, 0x277F8E, 0x1FA187, 0x4AC16D, 0xA0DA39, 0xFDE725],
            Ramp::Plasma => &[0x0D0887, 0x5302A3, 0x8B0AA5, 0xB83289, 0xDB5C68, 0xF48849, 0xFEBD2A, 0xF0F921],
            Ramp::Cividis => &[0x00224E, 0x2A3F6D, 0x575D6D, 0x7D7C78, 0xA59C74, 0xD2C060, 0xFEE838],
            Ramp::Spectral => &[0x3288BD, 0x66C2A5, 0xABDDA4, 0xE6F598, 0xFFFFBF, 0xFEE08B, 0xFDAE61, 0xF46D43, 0xD53E4F],
            Ramp::Terrain => &[0x3359AD, 0x3DAD6B, 0xE0D675, 0x946B47, 0xF5F5F5],
            Ramp::Grey => &[0x2A2A2A, 0xFFFFFF],
        }
    }

    /// The whole ramp in 256 steps.
    pub fn colours(self) -> &'static [Color32; 256] {
        static ALL: OnceLock<Vec<[Color32; 256]>> = OnceLock::new();
        let all = ALL.get_or_init(|| {
            // in the order of the names above, which is that of the list
            Self::OWN.iter().chain(&Self::CLASSIC).map(|(r, _)| blended(r.stops())).collect()
        });
        &all[self as usize]
    }

    pub fn at(self, t: f32) -> Color32 {
        // a value that is no number ends up at the lower end
        self.colours()[(t.clamp(0.0, 1.0) * 255.0 + 0.5) as usize]
    }
}

/// The colours between some given ones, mixed the way the eye sees them (OKLab by Björn Ottosson). Mixed as plain
/// numbers, two strong colours have a grey one between them.
fn blended(stops: &[u32]) -> [Color32; 256] {
    let linear = |v: u32| {
        let v = v as f32 / 255.0;
        if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    let lab = |c: u32| {
        let [r, g, b] = [linear(c >> 16 & 255), linear(c >> 8 & 255), linear(c & 255)];
        let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
        let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
        let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
        Vec3::new(
            0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
            1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
            0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
        )
    };
    let code = |v: f32| {
        let v = if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
        (v.clamp(0.0, 1.0) * 255.0).round() as u8
    };
    let rgb = |c: Vec3| {
        let l = (c.x + 0.396_337_78 * c.y + 0.215_803_76 * c.z).powi(3);
        let m = (c.x - 0.105_561_346 * c.y - 0.063_854_17 * c.z).powi(3);
        let s = (c.x - 0.089_484_18 * c.y - 1.291_485_5 * c.z).powi(3);
        Color32::from_rgb(
            code(4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s),
            code(-1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s),
            code(-0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s),
        )
    };
    let points: Vec<Vec3> = stops.iter().map(|&c| lab(c)).collect();
    std::array::from_fn(|i| {
        let v = i as f32 / 255.0 * (points.len() - 1) as f32;
        let k = (v as usize).min(points.len() - 2);
        rgb(points[k].lerp(points[k + 1], v - k as f32))
    })
}

/// One colour for each of the open clouds. After these they start again.
pub const LAYERS: [Color32; 16] = {
    const fn c(v: u32) -> Color32 {
        Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
    }
    [
        c(0x4CC9F0), c(0xFF8A3D), c(0x7CE38B), c(0xF15BB5), c(0xF9D65C), c(0x9B7BFF), c(0xFF5C5C), c(0x2EC4B6),
        c(0xC8E06B), c(0x5B8DEF), c(0xFFB3C1), c(0xB07D62), c(0x00E5A8), c(0xD17BFF), c(0xE0E4E8), c(0xFFC09F),
    ]
};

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

/// The same as `hue` in `points.wgsl`: far apart for neighbouring numbers.
fn line_colour(n: u8) -> Color32 {
    let h = (n as f32 * 0.618_034).fract();
    let k = |shift: f32| (((h + shift).fract() * 6.0 - 3.0).abs() - 1.0).clamp(0.0, 1.0);
    let c = |shift| ((0.42 + (0.98 - 0.42) * k(shift)) * 255.0) as u8;
    Color32::from_rgb(c(1.0), c(0.6667), c(0.3333))
}

/// The colour settings of a view.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Colours {
    pub mode: Mode,
    pub ramp: Ramp,
    pub reverse: bool,
    /// Number of even steps in the ramp, 0 for a smooth one.
    pub steps: u32,
    /// How often the ramp goes up and down again over the range of heights.
    pub repeat: f64,
    pub elevation: (f64, f64),
    pub intensity: (f64, f64),
    /// In degrees.
    pub angle: (f64, f64),
    pub brightness: f32,
}

impl Colours {
    /// Colour table for the graphics card.
    pub fn table(ramp: Ramp, reverse: bool, steps: u32) -> Arc<[u32]> {
        let ramp = (0..256).map(|i| Self::shade(ramp, reverse, steps, i as f32 / 255.0));
        let classes = (0..=255u8).map(class_colour);
        let all: Vec<u32> =
            ramp.chain(classes).chain(RETURNS.iter().map(|r| r.1)).chain(LAYERS).map(|c| u32::from_le_bytes(c.to_array())).collect();
        debug_assert_eq!(all.len(), PALETTE_LEN);
        all.into()
    }

    /// Colour of a ramp at `t` from 0 to 1.
    pub fn shade(ramp: Ramp, reverse: bool, steps: u32, t: f32) -> Color32 {
        let t = t.clamp(0.0, 1.0);
        let t = if reverse { 1.0 - t } else { t };
        // the first and the last step have the colours of the ends
        ramp.at(if steps > 1 { (t * steps as f32).floor().min(steps as f32 - 1.0) / (steps - 1) as f32 } else { t })
    }

    fn ramp_at(&self, t: f32) -> Color32 {
        Self::shade(self.ramp, self.reverse, self.steps, t)
    }

    /// The ramp for a legend, as often repeated as in the view if that is wanted.
    pub fn shown(&self, t: f32, repeat: bool) -> Color32 {
        self.ramp_at(if repeat { self.repeated(t) } else { t })
    }

    /// Up and down again, see `points.wgsl`.
    fn repeated(&self, t: f32) -> f32 {
        if self.repeat <= 1.0 {
            return t;
        }
        let x = t.clamp(0.0, 1.0) * self.repeat as f32;
        let (n, part) = (x.floor(), x.fract());
        if n as u32 % 2 == 1 { 1.0 - part } else { part }
    }

    /// The same colour as in the 3D view, for the profile. `slot` is the number of the cloud.
    pub fn of(&self, p: PackedPoint, z: f64, has_rgb: bool, slot: u32) -> Color32 {
        const UNKNOWN: Color32 = Color32::from_gray(140);
        let share = |v: f64, (lo, hi): (f64, f64)| ((v - lo) / (hi - lo).max(1e-9)) as f32;
        let intensity = share(p.intensity() as f64, self.intensity).clamp(0.0, 1.0);
        let height = || self.ramp_at(self.repeated(share(z, self.elevation)));
        let mut light = self.brightness;
        let c = match self.mode {
            Mode::Elevation => height(),
            Mode::Glow => {
                light *= 0.3 + 0.95 * intensity.sqrt();
                height()
            }
            Mode::Intensity => self.ramp_at(intensity),
            Mode::Class => class_colour(p.class()),
            Mode::Returns => RETURNS[return_kind(p)].1,
            Mode::Layer => LAYERS[slot as usize % LAYERS.len()],
            Mode::FlightLine if !has_rgb => line_colour(p.rgb()[0]),
            Mode::ScanAngle if !has_rgb => self.ramp_at(share(angle_of(p.rgb()[1] as f64), self.angle)),
            Mode::FlightLine | Mode::ScanAngle => UNKNOWN,
            Mode::Rgb if has_rgb => {
                let [r, g, b] = p.rgb();
                Color32::from_rgb(r, g, b)
            }
            Mode::Rgb => Color32::from_gray((intensity.max(0.05) * 255.0) as u8),
        };
        let bright = |v: u8| (v as f32 * light).min(255.0) as u8;
        Color32::from_rgb(bright(c.r()), bright(c.g()), bright(c.b()))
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
        assert_eq!(Colours::table(Ramp::Turbo, false, 0).len(), PALETTE_LEN);
    }

    #[test]
    fn ramps_have_the_colours_they_are_made_of() {
        for (r, name) in Ramp::OWN.iter().chain(&Ramp::CLASSIC) {
            let near = |a: Color32, b: u32| {
                let b = [b >> 16 & 255, b >> 8 & 255, b & 255];
                (0..3).all(|i| (a.to_array()[i] as i32 - b[i] as i32).abs() <= 1)
            };
            let stops = r.stops();
            assert!(near(r.at(0.0), stops[0]) && near(r.at(1.0), stops[stops.len() - 1]), "{name}: {:?}", r.at(0.0));
            assert!(near(Colours::shade(*r, true, 0, 0.0), stops[stops.len() - 1]), "{name}");
            // no jumps
            let all = r.colours();
            let jump = |w: &[Color32]| (0..3).map(|i| (w[0].to_array()[i] as i32 - w[1].to_array()[i] as i32).abs()).max().unwrap();
            assert!(all.windows(2).all(|w| jump(w) < 16), "{name}: {}", all.windows(2).map(jump).max().unwrap());
        }
        let five: std::collections::HashSet<_> = (0..256).map(|i| Colours::shade(Ramp::Neon, false, 5, i as f32 / 255.0)).collect();
        assert_eq!(five.len(), 5);
        assert_eq!(Ramp::Turbo.at(f32::NAN), Ramp::Turbo.at(0.0));
    }

    #[test]
    fn a_repeated_ramp_goes_up_and_down() {
        let c = Colours { mode: Mode::Elevation, ramp: Ramp::Grey, reverse: false, steps: 0, repeat: 4.0, elevation: (0.0, 8.0), intensity: (0.0, 1.0), angle: (0.0, 1.0), brightness: 1.0 };
        let at = |t: f32| (c.repeated(t) * 100.0).round();
        assert_eq!([at(0.0), at(0.125), at(0.25), at(0.375), at(0.5), at(0.625)], [0.0, 50.0, 100.0, 50.0, 0.0, 50.0]);
    }
}
