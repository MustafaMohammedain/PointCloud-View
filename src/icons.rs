//! Line icons on a field of 24 x 24, drawn as vectors so that they are sharp at any size.

use std::sync::OnceLock;

use eframe::egui::{pos2, vec2, Color32, Painter, Pos2, Shape};

use crate::theme::stroke;

macro_rules! icons {
    ($($name:ident = $path:literal,)*) => {
        #[derive(Copy, Clone, Debug, PartialEq, Eq)]
        pub enum Icon { $($name),* }
        const PATHS: &[&str] = &[$($path),*];
    };
}

// Several of these come from COPC Converter.
icons! {
    File = "M14 3.5H7a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8.5z M14 3.5v5h5M12 11.5v6M9 14.5h6",
    Folder = "M3 7.5V18a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2V9.5a2 2 0 0 0-2-2h-7L10 5H5a2 2 0 0 0-2 2.5z",
    Link = "M10 14.5a4 4 0 0 0 5.7 0l3.6-3.6a4 4 0 0 0-5.7-5.7l-1.6 1.6M14 9.500a4 4 0 0 0-5.700 0l-3.600 3.600a4 4 0 0 0 5.700 5.700l1.600-1.600",
    Camera = "M4 8.5a2 2 0 0 1 2-2h2l1.500-2.500h5L16 6.500h2a2 2 0 0 1 2 2V17a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2z M15.300 12.500a3.300 3.300 0 1 1-6.600 0a3.300 3.300 0 1 1 6.600 0z",
    Sun = "M16 12a4 4 0 1 1-8 0a4 4 0 1 1 8 0z M12 2.500v2M12 19.500v2M4.600 4.600 6 6M18 18l1.400 1.400M2.500 12h2M19.500 12h2M4.600 19.400 6 18M18 6l1.400-1.400",
    Moon = "M20 14.500A8 8 0 0 1 9.500 4a8 8 0 1 0 10.500 10.500z",
    Help = "M21 12a9 9 0 1 1-18 0a9 9 0 1 1 18 0z M9.600 9.300a2.500 2.500 0 0 1 4.800.9c0 1.700-2.400 2.200-2.400 3.800M12 17.200v.1",
    Close = "M6.500 6.500l11 11M17.500 6.500l-11 11",
    Trash = "M4.500 7h15M9.500 7V4.500h5V7M6.500 7l1 12.500h9l1-12.500",
    Copy = "M11 8.500h6a2.500 2.500 0 0 1 2.500 2.500v6a2.500 2.500 0 0 1-2.500 2.500h-6A2.500 2.500 0 0 1 8.500 17v-6A2.500 2.500 0 0 1 11 8.500z M15.500 5.500A2 2 0 0 0 13.500 4.500H7A2.500 2.500 0 0 0 4.500 7v6.500a2 2 0 0 0 1 2",
    Cube = "M12 3.500 19.500 7.700v8.600L12 20.500l-7.500-4.200V7.700z M4.500 7.700 12 12l7.500-4.300M12 12v8.500",
    Panel = "M6 4.500h12a2 2 0 0 1 2 2v11a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2v-11a2 2 0 0 1 2-2z M14.500 4.500v15",
    Orbit = "M21 12c0 2-4 3.600-9 3.600S3 14 3 12s4-3.600 9-3.600s9 1.600 9 3.600z M12 3c2 0 3.600 4 3.600 9s-1.600 9-3.600 9s-3.600-4-3.600-9s1.600-9 3.600-9z",
    Ruler = "M3.500 16.500 16.500 3.500l4 4L7.500 20.500z M7 13l2 2M10 10l2 2M13 7l2 2",
    Profile = "M3.500 4v16h17M6.500 16l3.500-6 3 3.500 3.500-7 4 5",
    Pin = "M12 21c-4-4.600-6.500-7.700-6.500-11a6.500 6.500 0 0 1 13 0c0 3.300-2.500 6.400-6.500 11z M14.300 10a2.300 2.300 0 1 1-4.600 0a2.300 2.300 0 1 1 4.600 0z",
    Clip = "M7.500 2.500v14h14M2.500 7.500h14v14",
    Slice = "M4 7l8-3.500L20 7l-8 3.500zM4 17l8 3.500 8-3.500M2.500 12h19",
    Plus = "M12 5.500v13M5.500 12h13",
    Minus = "M5.500 12h13",
    Eye = "M2.500 12s3.500-6.500 9.500-6.500 9.500 6.500 9.500 6.500-3.500 6.500-9.500 6.500S2.500 12 2.500 12z M15 12a3 3 0 1 1-6 0a3 3 0 1 1 6 0z",
    EyeOff = "M9.500 5.800A9 9 0 0 1 12 5.500c6 0 9.500 6.500 9.500 6.500a17 17 0 0 1-2.800 3.400M6.300 7.300A16 16 0 0 0 2.500 12s3.500 6.500 9.500 6.500a9 9 0 0 0 4.400-1.100M4 4l16 16",
    Target = "M12 4v3M12 17v3M4 12h3M17 12h3 M12.800 12a.8.8 0 1 1-1.600 0a.8.8 0 1 1 1.600 0z",
    Home = "M4 11l8-6.500 8 6.500M6.500 9.500V19h11V9.500M10 19v-5h4v5",
    FullScreen = "M14.500 9.500 20 4M15 4h5v5M9.500 14.500 4 20M4 15v5h5",
    SmallScreen = "M14 10l6-6M14 5v5h5M10 14l-6 6M5 14h5v5",
    Info = "M21 12a9 9 0 1 1-18 0a9 9 0 1 1 18 0z M12 11v5.500M12 7.500v.1",
    Layers = "M12 4l8.500 4.500L12 13 3.500 8.500z M4 12.500l8 4.200 8-4.200M4 16.300l8 4.200 8-4.200",
    Path = "M4.500 17.500l5-8 5.500 4.500 4.500-8.500",
    Area = "M5 8.500l8-4 6.500 6-3 8.500-9.500.5z",
    Circle = "M19.500 12a7.500 7.500 0 1 1-15 0a7.500 7.500 0 1 1 15 0z M4.500 12h15",
    Compare = "M12 3v18M9 6H4.500v12H9M15 6h4.500v12H15",
    Play = "M8 5.500l10.500 6.500L8 18.500z",
    Pause = "M8.500 5.500v13M15.500 5.500v13",
    Down = "M7 10l5 5 5-5",
    Up = "M7 14l5-5 5 5",
    Right = "M10 7l5 5-5 5",
    Back = "M10 6l-6 6 6 6M4.500 12H20",
    Front = "M5 4v16M9 12h11M16 8l4 4-4 4",
    Travel = "M4 19.500c7 0 4-7.500 8.500-7.500s2-7 7-7M16.500 2.500l3.500 2.500-3 3",
}

/// A stretch of an icon, and whether it is closed.
type Line = (Vec<Pos2>, bool);

fn lines(icon: Icon) -> &'static [Line] {
    static ALL: OnceLock<Vec<Vec<Line>>> = OnceLock::new();
    &ALL.get_or_init(|| PATHS.iter().map(|p| flatten(p)).collect())[icon as usize]
}

pub fn paint(painter: &Painter, icon: Icon, center: Pos2, size: f32, colour: Color32) {
    let scale = size / 24.0;
    let width = (1.8 * scale).max(1.1);
    let line = stroke(width, colour);
    let at = |p: &Pos2| center + (*p - pos2(12.0, 12.0)) * scale;
    for (points, closed) in lines(icon) {
        let points: Vec<Pos2> = points.iter().map(at).collect();
        if *closed {
            painter.add(Shape::closed_line(points, line));
            continue;
        }
        // round ends
        for end in [points.first(), points.last()].into_iter().flatten() {
            painter.circle_filled(*end, width * 0.5, colour);
        }
        painter.add(Shape::line(points, line));
    }
}

/// Turns the path language of SVG into straight pieces.
fn flatten(path: &str) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    let mut now: Vec<Pos2> = Vec::new();
    let mut numbers = Numbers { rest: path };
    let (mut at, mut start, mut control) = (Pos2::ZERO, Pos2::ZERO, None::<Pos2>);
    let mut command = 'M';
    let finish = |now: &mut Vec<Pos2>, out: &mut Vec<Line>, closed| {
        if now.len() > 1 {
            // the start again, up to rounding, would leave a spike
            if closed && now[0].distance(now[now.len() - 1]) < 0.05 {
                now.pop();
            }
            out.push((std::mem::take(now), closed));
        }
        now.clear();
    };
    while let Some(next) = numbers.command(command) {
        command = next;
        let relative = command.is_ascii_lowercase();
        let base = if relative { at.to_vec2() } else { vec2(0.0, 0.0) };
        let point = |n: &mut Numbers| Some(pos2(n.next()?, n.next()?) + base);
        let mut step = || -> Option<()> {
            match command.to_ascii_uppercase() {
                'M' => {
                    finish(&mut now, &mut out, false);
                    at = point(&mut numbers)?;
                    start = at;
                    now.push(at);
                    command = if relative { 'l' } else { 'L' };
                    control = None;
                }
                'L' | 'H' | 'V' => {
                    at = match command.to_ascii_uppercase() {
                        'H' => pos2(numbers.next()? + base.x, at.y),
                        'V' => pos2(at.x, numbers.next()? + base.y),
                        _ => point(&mut numbers)?,
                    };
                    now.push(at);
                    control = None;
                }
                'C' | 'S' => {
                    let a = if command.eq_ignore_ascii_case(&'C') { point(&mut numbers)? } else { control.map_or(at, |c| at + (at - c)) };
                    let (b, end) = (point(&mut numbers)?, point(&mut numbers)?);
                    for i in 1..=10 {
                        let t = i as f32 / 10.0;
                        let u = 1.0 - t;
                        let p = at.to_vec2() * u * u * u + a.to_vec2() * 3.0 * u * u * t + b.to_vec2() * 3.0 * u * t * t + end.to_vec2() * t * t * t;
                        now.push(p.to_pos2());
                    }
                    control = Some(b);
                    at = end;
                }
                'A' => {
                    let (rx, ry, _turn) = (numbers.next()?, numbers.next()?, numbers.next()?);
                    let (large, sweep) = (numbers.flag()?, numbers.flag()?);
                    let end = point(&mut numbers)?;
                    arc(at, end, rx.max(ry), large, sweep, &mut now);
                    at = end;
                    control = None;
                }
                _ => {
                    finish(&mut now, &mut out, true);
                    at = start;
                    now.push(at);
                    control = None;
                }
            }
            Some(())
        };
        if step().is_none() {
            break;
        }
    }
    finish(&mut now, &mut out, false);
    out
}

/// Part of a circle between two points.
fn arc(from: Pos2, to: Pos2, radius: f32, large: bool, sweep: bool, out: &mut Vec<Pos2>) {
    let half = (to - from) * 0.5;
    let r = radius.max(half.length());
    let height = (r * r - half.length_sq()).max(0.0).sqrt();
    let side = if large == sweep { -1.0 } else { 1.0 };
    let across = vec2(-half.y, half.x).normalized();
    let center = from + half + across * height * side;
    let (a, b) = ((from - center).angle(), (to - center).angle());
    let mut turn = b - a;
    if sweep && turn < 0.0 {
        turn += std::f32::consts::TAU;
    } else if !sweep && turn > 0.0 {
        turn -= std::f32::consts::TAU;
    }
    let steps = (turn.abs() / 0.25).ceil().max(2.0) as usize;
    out.extend((1..=steps).map(|i| {
        let angle = a + turn * i as f32 / steps as f32;
        center + vec2(angle.cos(), angle.sin()) * r
    }));
}

struct Numbers<'a> {
    rest: &'a str,
}

impl Numbers<'_> {
    fn skip(&mut self) {
        self.rest = self.rest.trim_start_matches([' ', ',']);
    }

    /// The next command, or the last one again if numbers follow.
    fn command(&mut self, last: char) -> Option<char> {
        self.skip();
        let c = self.rest.chars().next()?;
        if c.is_ascii_alphabetic() {
            self.rest = &self.rest[1..];
            return Some(c);
        }
        Some(last)
    }

    fn next(&mut self) -> Option<f32> {
        self.skip();
        let mut dot = false;
        let end = self
            .rest
            .char_indices()
            .find(|&(i, c)| match c {
                '-' => i > 0,
                '.' => std::mem::replace(&mut dot, true),
                _ => !c.is_ascii_digit(),
            })
            .map_or(self.rest.len(), |(i, _)| i);
        let (number, rest) = self.rest.split_at(end);
        self.rest = rest;
        number.parse().ok()
    }

    /// 0 or 1, which need no gap to what follows.
    fn flag(&mut self) -> Option<bool> {
        self.skip();
        let c = self.rest.chars().next()?;
        self.rest = &self.rest[1..];
        Some(c == '1')
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_icons_stay_on_their_field() {
        for (i, p) in PATHS.iter().enumerate() {
            let l = flatten(p);
            assert!(!l.is_empty(), "{i}");
            for q in l.iter().flat_map(|l| &l.0) {
                assert!((1.0..=23.0).contains(&q.x) && (1.0..=23.0).contains(&q.y), "icon {i} {p}: {q:?}");
            }
        }
    }

    #[test]
    fn a_circle_of_two_arcs_is_round() {
        let l = flatten("M16 12a4 4 0 1 1-8 0a4 4 0 1 1 8 0z");
        assert!(l.len() == 1 && l[0].1);
        assert!(l[0].0.iter().all(|p| ((*p - pos2(12.0, 12.0)).length() - 4.0).abs() < 1e-3));
    }
}
