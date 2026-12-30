//! The animation on the start page: a laser plane sweeps over loose points, which settle into the mark of PointCloud View.
//! It is the "LiDAR Scan" of `assets/logo-animation.html` with the same points and times, drawn by the window itself.

use std::sync::OnceLock;

use eframe::egui::{pos2, vec2, Align2, Color32, Mesh, Painter, Pos2, Rect, Shape, Stroke, Vec2};

use crate::theme::{medium, semibold, stroke, Palette};

/// Seconds until everything is in its place.
pub const LENGTH: f32 = 4.4;

const RED: Color32 = Color32::from_rgb(0xFA, 0x12, 0x28);
const MIDDLE: Pos2 = pos2(32.0, 32.0);
const OUTER: [Pos2; 6] = [pos2(32.0, 6.2), pos2(54.34, 19.1), pos2(54.34, 44.9), pos2(32.0, 57.8), pos2(9.66, 44.9), pos2(9.66, 19.1)];
/// Corners of the cube: top, upper right, lower right, bottom, lower left, upper left.
const RING: [Pos2; 6] = [pos2(32.0, 19.8), pos2(42.57, 25.9), pos2(42.57, 38.1), pos2(32.0, 44.2), pos2(21.43, 38.1), pos2(21.43, 25.9)];
/// Places of the seven points with their size and opacity.
const POINTS: [(Pos2, f32, f32); 7] = [
    (RING[0], 2.95, 0.68),
    (RING[1], 3.15, 0.86),
    (RING[5], 3.15, 0.86),
    (RING[2], 3.05, 0.80),
    (RING[4], 3.05, 0.80),
    (RING[3], 3.30, 1.0),
    (MIDDLE, 3.85, 1.0),
];

struct Loose {
    from: Pos2,
    to: Pos2,
    size: f32,
    red: bool,
    /// Stays bright until its point of the mark is there.
    anchor: bool,
    swirl: f32,
    delay: f32,
    /// Where the laser reaches it.
    reached: f32,
}

fn loose() -> &'static [Loose] {
    static ALL: OnceLock<Vec<Loose>> = OnceLock::new();
    ALL.get_or_init(|| {
        // the generator of the web page, in 32 bits
        let mut state = 20_261_228u32;
        let mut random = move || {
            state = state.wrapping_add(0x6D2B_79F5);
            let mut t = (state ^ state >> 15).wrapping_mul(1 | state);
            t = t.wrapping_add((t ^ t >> 7).wrapping_mul(61 | t)) ^ t;
            (t ^ t >> 14) as f64 / 4_294_967_296.0
        };
        (0..220)
            .map(|i| {
                let theta = random() * std::f64::consts::TAU;
                let phi = (2.0 * random() - 1.0).acos();
                let away = 8.0 + random().powf(0.65) * 28.0;
                let x = 32.0 + phi.sin() * theta.cos() * away * 1.18;
                let y = 32.0 + phi.cos() * away * 0.92 + phi.sin() * theta.sin() * away * 0.25;
                let red = random() < if i < 56 { 0.85 } else { 0.48 };
                let size = 0.42 + random() * 0.95;
                let swirl = (random() - 0.5) * 16.0;
                let delay = random() * 0.28;
                random();
                Loose {
                    from: pos2(x as f32, y as f32),
                    to: POINTS[i % 7].0,
                    size: size as f32,
                    red,
                    anchor: i < 49,
                    swirl: swirl as f32,
                    delay: delay as f32,
                    reached: ((x - 32.0) * 0.72 + (y - 32.0) * 0.69) as f32,
                }
            })
            .collect()
    })
}

/// How far t is on the way from a to b.
fn part(t: f32, a: f32, b: f32) -> f32 {
    ((t - a) / (b - a)).clamp(0.0, 1.0)
}

fn slow_end(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

fn slow_both(t: f32) -> f32 {
    if t < 0.5 { 4.0 * t * t * t } else { 1.0 - (2.0 - 2.0 * t).powi(3) / 2.0 }
}

fn slower_end(t: f32) -> f32 {
    if t >= 1.0 { 1.0 } else { 1.0 - 2f32.powf(-10.0 * t) }
}

/// Goes a little too far and comes back.
fn beyond(t: f32, by: f32) -> f32 {
    if t <= 0.0 { 0.0 } else if t >= 1.0 { 1.0 } else { 1.0 + (by + 1.0) * (t - 1.0).powi(3) + by * (t - 1.0).powi(2) }
}

fn faded(c: Color32, share: f32) -> Color32 {
    c.gamma_multiply(share.clamp(0.0, 1.0))
}

/// The field of 64 x 64 on which the mark is drawn.
struct Field<'a> {
    painter: &'a Painter,
    corner: Pos2,
    scale: f32,
}

impl Field<'_> {
    fn at(&self, p: Pos2) -> Pos2 {
        self.corner + p.to_vec2() * self.scale
    }

    fn dot(&self, p: Pos2, radius: f32, colour: Color32) {
        self.painter.circle_filled(self.at(p), radius * self.scale, colour);
    }

    /// A line with round ends.
    fn line(&self, points: &[Pos2], width: f32, colour: Color32) {
        let on: Vec<Pos2> = points.iter().map(|p| self.at(*p)).collect();
        for p in &on {
            self.painter.circle_filled(*p, width * self.scale * 0.5, colour);
        }
        self.painter.add(Shape::line(on, stroke(width * self.scale, colour)));
    }

    /// The first part of a line around the cube.
    fn rim(&self, share: f32, width: f32, colour: Color32) {
        let way = share * 6.0;
        let full = (way as usize).min(6);
        let mut points: Vec<Pos2> = (0..=full).map(|i| RING[i % 6]).collect();
        if full < 6 {
            points.push(RING[full].lerp(RING[(full + 1) % 6], way.fract()));
        }
        self.line(&points, width, colour);
    }

    /// Light around a place that fades away.
    fn glow(&self, p: Pos2, radius: f32, colour: Color32) {
        const PARTS: u32 = 28;
        let mut mesh = Mesh::default();
        mesh.colored_vertex(self.at(p), colour);
        for i in 0..=PARTS {
            let a = i as f32 / PARTS as f32 * std::f32::consts::TAU;
            mesh.colored_vertex(self.at(p + Vec2::angled(a) * radius), Color32::TRANSPARENT);
            if i > 0 {
                mesh.add_triangle(0, i, i + 1);
            }
        }
        self.painter.add(Shape::mesh(mesh));
    }
}

/// The mark `t` seconds after the start, on a ground of one colour. From `LENGTH` on, it stays as it is.
fn mark(painter: &Painter, area: Rect, t: f32, dark: bool, ground: Color32) {
    let side = area.width().min(area.height());
    let f = Field { painter, corner: area.center() - Vec2::splat(side * 0.5), scale: side / 64.0 };
    let silver = if dark { Color32::from_rgb(0xB6, 0xC0, 0xCB) } else { Color32::from_rgb(0x7D, 0x8A, 0x98) };

    // the laser plane, and the points on their way
    let sweep = part(t, 0.05, 1.38);
    let laser = -34.0 + 68.0 * slow_both(sweep);
    let bright = if sweep > 0.0 && sweep < 1.0 { (sweep * std::f32::consts::PI).sin() } else { 0.0 };
    let there = 1.0 - slow_both(part(t, 1.95, 2.55));
    if there > 0.005 {
        for l in loose() {
            let appear = slow_end(part(t, 0.0, 0.35 + l.delay * 0.5));
            let way = slower_end(part(t, 0.90 + l.delay, 1.98 + l.delay * 0.42));
            let swirl = (way * std::f32::consts::PI).sin() * l.swirl * 0.35;
            let off = l.reached - laser;
            let hit = if bright > 0.0 { (-off * off / 52.0).exp() } else { 0.0 };
            let own = if l.anchor { 0.92 } else { 0.62 };
            let share = appear * there * (own * (0.45 + 0.55 * way) + hit * 0.55);
            let size = l.size * (1.0 + hit * 0.65) * if l.anchor { 1.15 } else { 0.95 };
            f.dot(l.from.lerp(l.to, way) + vec2(-0.5, 0.25) * swirl, size, faded(if l.red { RED } else { silver }, share));
        }
    }
    if bright > 0.01 {
        let (sin, cos) = (-0.75f32).sin_cos();
        let turned = |x: f32, y: f32| MIDDLE + vec2(x * cos - y * sin, x * sin + y * cos);
        let mut mesh = Mesh::default();
        for (i, (y, share)) in [(-14.0, 0.0), (0.0, 0.28), (14.0, 0.0)].into_iter().enumerate() {
            for x in [-38.0, 38.0] {
                mesh.colored_vertex(f.at(turned(x, laser + y)), faded(RED, share * bright));
            }
            if i > 0 {
                let k = i as u32 * 2;
                mesh.add_triangle(k - 2, k - 1, k);
                mesh.add_triangle(k - 1, k, k + 1);
            }
        }
        painter.add(Shape::mesh(mesh));
        f.line(&[turned(-36.0, laser), turned(36.0, laser)], 1.15, faded(RED, 0.72 * bright));
        f.line(&[turned(-36.0, laser - 1.2), turned(36.0, laser - 1.2)], 0.55, faded(silver, 0.55 * bright));
    }

    // the cage
    let axes = slow_end(part(t, 2.05, 2.68));
    if axes > 0.0 {
        for i in [0, 4, 2] {
            f.line(&[MIDDLE, MIDDLE.lerp(OUTER[i], axes)], 2.0, faded(silver, 0.24));
        }
    }
    for (i, corner) in OUTER.iter().enumerate() {
        let start = i as f32 * 0.055;
        let b = part(t, 2.08 + start, 2.68 + start);
        if b > 0.0 {
            let out = (*corner - MIDDLE) * (0.26 * (1.0 - beyond(b, 1.35)));
            let arm = |to: Pos2| corner.lerp(to, 0.29) + out;
            // mixed with the ground and not transparent, which would show where the parts of the line lie on each other
            let colour = ground.lerp_to_gamma(silver, (b * 2.2).min(1.0));
            f.line(&[arm(OUTER[(i + 5) % 6]), *corner + out, arm(OUTER[(i + 1) % 6])], 4.4, colour);
        }
    }

    // the cube
    let faces = [([RING[0], RING[1], MIDDLE, RING[5]], 0.30, 1.72), ([RING[5], MIDDLE, RING[3], RING[4]], 0.18, 1.88), ([RING[1], RING[2], RING[3], MIDDLE], 0.09, 2.02)];
    for (corners, share, start) in faces {
        let a = share * slow_end(part(t, start, start + 0.46));
        if a > 0.001 {
            painter.add(Shape::convex_polygon(corners.map(|c| f.at(c)).to_vec(), faded(RED, a), Stroke::NONE));
        }
    }
    let rim = slow_both(part(t, 1.82, 2.45));
    if rim > 0.0 {
        f.rim(rim, 2.0, faded(RED, 0.45));
    }
    let edges = slow_end(part(t, 1.92, 2.52));
    if edges > 0.0 {
        for i in [5, 1, 3] {
            f.line(&[MIDDLE, MIDDLE.lerp(RING[i], edges)], 2.3, faded(RED, 0.58));
        }
    }
    for (i, (p, size, share)) in POINTS.into_iter().enumerate() {
        let i = i as f32;
        let v = part(t, 1.50 + i * 0.05, 1.98 + i * 0.05);
        if v > 0.0 {
            let halo = (part(t, 1.65 + i * 0.04, 2.45) * std::f32::consts::PI).sin() * 0.9;
            if halo > 0.01 {
                f.glow(p, size * 3.1, faded(RED, 0.52 * halo));
            }
            f.dot(p, size * beyond(v, 1.9), faded(RED, share * (v * 2.4).min(1.0)));
        }
    }
    let ring = part(t, 3.15, 4.18);
    if ring > 0.0 && ring < 1.0 {
        let radius = 3.85 + (22.5 - 3.85) * slow_end(ring);
        let line = stroke((1.6 - 1.1 * ring) * f.scale, faded(RED, (1.0 - ring).powi(2) * 0.42));
        painter.circle_stroke(f.at(MIDDLE), radius * f.scale, line);
    }
}

/// The mark with the name beside it, in the middle of the area.
pub fn logo(painter: &Painter, area: Rect, t: f32, p: &Palette) {
    let unit = (area.width() / 10.2).min(area.height() / 2.3);
    let (side, title) = (unit * 2.2, unit * 0.92);
    let name = painter.layout_no_wrap("PointCloud View".into(), semibold(title), Color32::PLACEHOLDER);
    let gap = unit * 0.42;
    let left = area.center().x - (side + gap + name.size().x) * 0.5;
    mark(painter, Rect::from_min_size(pos2(left, area.center().y - side * 0.5), Vec2::splat(side)), t, p.dark, p.card);

    let come = slow_end(part(t, 2.48, 3.12));
    if come <= 0.005 {
        return;
    }
    let x = left + side + gap;
    let width = name.size().x;
    let base = area.center().y + title * 0.12;
    painter.galley(pos2(x + 18.0 * (1.0 - come), base - name.size().y * 0.79), name, faded(p.text, come));
    let tick = slow_end(part(t, 2.75, 3.22));
    painter.rect_filled(Rect::from_min_size(pos2(x + 1.0, base + title * 0.27), vec2((title * 1.55).min(width) * tick, (title * 0.05).max(1.8))), 1.0, faded(RED, 0.88));
    let more = slow_end(part(t, 2.86, 3.38));
    let small = if p.dark { Color32::from_rgb(0xFF, 0x8A, 0x8F) } else { Color32::from_rgb(0xB9, 0x1C, 0x24) };
    painter.text(pos2(x + 1.0, base + title * 0.74), Align2::LEFT_BOTTOM, "COPC  ·  POTREE  ·  LAS  ·  LAZ  ·  E57  ·  PLY  ·  PCD", medium((title * 0.235).max(9.0)), faded(small, more * 0.92));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_the_points_of_the_web_page() {
        let all = loose();
        assert_eq!(all.len(), 220);
        // the first and the last one as a browser works them out from the page
        let same = |l: &Loose, x: f32, y: f32, size: f32, swirl: f32, delay: f32, red: bool| {
            let far = [l.from.x - x, l.from.y - y, l.size - size, l.swirl - swirl, l.delay - delay].map(f32::abs);
            far.iter().all(|d| *d < 1e-4) && l.red == red
        };
        assert!(same(&all[0], 18.944498, 26.374711, 0.851233, -5.012435, 0.076822, true));
        assert!(same(&all[219], 22.384141, 36.793972, 0.495448, 7.553321, 0.120962, false));
    }

    #[test]
    fn everything_ends_in_its_place() {
        assert_eq!((beyond(0.0, 1.35), beyond(1.0, 1.35), slower_end(1.0)), (0.0, 1.0, 1.0));
        assert!(beyond(0.8, 1.9) > 1.0);
        assert_eq!((slow_both(0.5), slow_end(1.0), part(3.0, 1.0, 2.0)), (0.5, 1.0, 1.0));
    }
}
