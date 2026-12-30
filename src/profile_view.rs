//! The chart of a profile below the 3D view.

use eframe::egui::{self, pos2, vec2, Align2, Color32, ColorImage, Pos2, Rect, Sense, StrokeKind, TextureHandle, TextureOptions, Ui};
use glam::DVec3;

use crate::app::Shell;
use crate::colour::Colours;
use crate::icons::Icon;
use crate::text;
use crate::theme::{medium, regular, stroke, Palette, MARK};
use crate::tools::ProfilePoint;
use crate::widgets::{self, digits_for, round_step, Kind};
use crate::world::{backdrop, World};

#[derive(Default)]
pub struct ProfileView {
    pub open: bool,
    /// Height and length have the same scale.
    pub proportional: bool,
    /// The point under the cursor in the chart.
    pub marked: Option<DVec3>,
    drawn: Option<Chart>,
}

impl ProfileView {
    pub fn close(&mut self) {
        *self = Self { proportional: self.proportional, ..Default::default() };
    }
}

/// The points as a picture. It is only made again when something changes.
struct Chart {
    made_of: Key,
    texture: TextureHandle,
    /// For every pixel the point that was drawn there.
    points: Vec<u32>,
    axes: Axes,
}

#[derive(Copy, Clone, PartialEq)]
struct Key {
    version: u64,
    size: [usize; 2],
    colours: Colours,
    proportional: bool,
    width: f64,
}

/// What the edges of the chart stand for.
#[derive(Copy, Clone, PartialEq, Debug)]
struct Axes {
    along: (f64, f64),
    height: (f64, f64),
}

impl Axes {
    fn new(length: f64, z: (f64, f64), size: egui::Vec2, proportional: bool) -> Self {
        let span = (z.1 - z.0).max(length * 1e-4).max(1e-3);
        let middle = (z.0 + z.1) * 0.5;
        if !proportional {
            return Self { along: (0.0, length), height: (middle - span * 0.54, middle + span * 0.54) };
        }
        // the tighter side decides
        let scale = (length / size.x as f64).max(span * 1.08 / size.y as f64);
        let (w, h) = (scale * size.x as f64, scale * size.y as f64);
        Self { along: ((length - w) * 0.5, (length + w) * 0.5), height: (middle - h * 0.5, middle + h * 0.5) }
    }

    /// Shares of the chart, from the left and from the top.
    fn place(&self, along: f64, z: f64) -> (f64, f64) {
        ((along - self.along.0) / (self.along.1 - self.along.0), (self.height.1 - z) / (self.height.1 - self.height.0))
    }
}

/// `clouds` tells for each cloud whether it has colours, and its number.
fn draw(points: &[ProfilePoint], axes: &Axes, size: [usize; 2], colours: &Colours, clouds: &[(bool, u32)], dot: i32) -> (ColorImage, Vec<u32>) {
    let [w, h] = size;
    let mut image = ColorImage::new(size, Color32::TRANSPARENT);
    let mut owner = vec![u32::MAX; w * h];
    // coarse points come first in the list and lie under the finer ones
    for (i, p) in points.iter().enumerate() {
        let (x, y) = axes.place(p.along as f64, p.pos.z);
        let (x, y) = ((x * w as f64) as i32, (y * h as f64) as i32);
        let (has_rgb, slot) = clouds[p.from as usize];
        let colour = colours.of(p.point, p.pos.z, has_rgb, slot);
        for dy in 0..dot {
            for dx in 0..dot {
                let (x, y) = (x + dx - dot / 2, y + dy - dot / 2);
                if x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h {
                    let at = y as usize * w + x as usize;
                    image.pixels[at] = colour;
                    owner[at] = i as u32;
                }
            }
        }
    }
    (image, owner)
}

pub fn show(ui: &mut Ui, shell: &mut Shell, world: &mut World) {
    let p = shell.p;
    let unit = world.unit();
    let colours = world.colours;
    let Some(profile) = &world.profile else { return };
    let strip = profile.strip.clone();
    let clouds: Vec<(bool, u32)> = profile.clouds.iter().map(|c| (c.source.info().has_rgb, c.slot)).collect();
    let length = strip.length();
    let state = profile.state();
    let (count, done, cut, error) = (state.points.len(), state.done, state.cut, state.error.clone());
    let z = state.points.iter().fold((f64::MAX, f64::MIN), |(a, b), q| (a.min(q.pos.z), b.max(q.pos.z)));
    drop(state);

    let mut clear = false;
    let mut hide = false;
    ui.horizontal(|ui| {
        ui.set_height(34.0);
        ui.add_space(8.0);
        ui.label(egui::RichText::new("Profile").font(medium(14.0)).color(p.text));
        ui.add_space(6.0);
        // as many facts as there is room for beside the controls
        let mut room = ui.available_width() - 345.0;
        let facts = [
            format!("{length:.2} {unit} long"),
            format!("{} points{}", text::count(count as u64), if cut { " (thinned)" } else { "" }),
            format!("{:+.2} {unit} from start to end", strip.line.last().zip(strip.line.first()).map_or(0.0, |(b, a)| b.z - a.z)),
        ];
        for text in facts {
            let text = ui.painter().layout_no_wrap(text, regular(12.3), p.muted);
            room -= text.size().x + ui.spacing().item_spacing.x;
            if room < 0.0 {
                break;
            }
            ui.label(text);
        }
        if !done {
            ui.add(egui::Spinner::new().size(14.0).color(p.muted));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            hide = widgets::row_icon(ui, &p, Icon::Close, Kind::Ghost, "Hide the chart").clicked();
            clear = widgets::row_icon(ui, &p, Icon::Trash, Kind::Danger, "Remove the profile").clicked();
            ui.add_space(6.0);
            widgets::switch(ui, &p, &mut world.profile_view.proportional, "True proportions");
            ui.label(egui::RichText::new("True proportions").font(regular(12.3)).color(p.text_2));
            ui.add_space(8.0);
            widgets::number(ui, &mut world.strip_width, 0.02..=500.0, 0.05, 2, unit, 76.0);
            ui.label(egui::RichText::new("Width").font(regular(12.3)).color(p.text_2));
        });
    });

    let (area, response) = ui.allocate_exact_size(ui.available_size(), Sense::click());
    let plot = Rect::from_min_max(area.min + vec2(62.0, 4.0), area.max - vec2(14.0, 24.0));
    if plot.width() < 60.0 || plot.height() < 30.0 {
        return;
    }
    let painter = ui.painter_at(area);
    painter.rect_filled(plot, 6.0, backdrop(&shell.settings).0);
    world.profile_view.marked = None;
    let mut go = None;
    if count == 0 {
        let text = match &error {
            Some(e) => format!("The profile could not be read: {e}"),
            None if done => "There are no visible points in this strip. Make it wider, or check the filters.".to_string(),
            None => "Reading points…".to_string(),
        };
        painter.text(plot.center(), Align2::CENTER_CENTER, text, regular(13.0), p.muted);
    } else if let Some(profile) = &world.profile {
        let ppp = ui.ctx().pixels_per_point();
        let size = [(plot.width() * ppp).round() as usize, (plot.height() * ppp).round() as usize];
        let view = &mut world.profile_view;
        let state = profile.state();
        let key = Key { version: state.version, size, colours, proportional: view.proportional, width: strip.width };
        if view.drawn.as_ref().is_none_or(|d| d.made_of != key) {
            let axes = Axes::new(length, z, plot.size(), view.proportional);
            // fewer points get larger dots
            let crowded = count as f32 / (size[0] * size[1]) as f32;
            let dot = ((if crowded > 0.25 { 1.0 } else if crowded > 0.02 { 2.0 } else { 3.0 }) * ppp).round() as i32;
            let (image, points) = draw(&state.points, &axes, size, &colours, &clouds, dot);
            let texture = ui.ctx().load_texture("profile", image, TextureOptions::NEAREST);
            view.drawn = Some(Chart { made_of: key, texture, points, axes });
        }
        if let Some(d) = &view.drawn {
            grid(&painter, &p, plot, &d.axes, unit);
            painter.image(d.texture.id(), plot, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
            // where a flight along the same line is
            if let Some(f) = world.flight.as_ref().filter(|f| f.is_along(&strip.line)) {
                let x = plot.left() + d.axes.place(f.along, 0.0).0 as f32 * plot.width();
                painter.vline(x, plot.y_range(), stroke(1.6, p.red));
            }
            if let Some(at) = response.hover_pos().filter(|q| plot.contains(*q)) {
                if let Some(found) = nearest(d, plot, at, ppp).and_then(|i| state.points.get(i as usize)) {
                    view.marked = Some(found.pos);
                    go = response.clicked().then_some((found.along as f64, found.pos));
                    let (x, y) = d.axes.place(found.along as f64, found.pos.z);
                    let spot = plot.min + vec2(x as f32 * plot.width(), y as f32 * plot.height());
                    painter.vline(spot.x, plot.y_range(), stroke(1.0, MARK.gamma_multiply(0.6)));
                    painter.hline(plot.x_range(), spot.y, stroke(1.0, MARK.gamma_multiply(0.6)));
                    painter.circle(spot, 4.0, MARK, stroke(1.5, Color32::WHITE));
                    let text = format!("{:.2} {unit}   Z {:.3} {unit}", found.along, found.pos.z);
                    let t = painter.layout_no_wrap(text, regular(12.1), Color32::WHITE);
                    let left = if spot.x + t.size().x + 30.0 > plot.right() { spot.x - t.size().x - 26.0 } else { spot.x + 10.0 };
                    let top = (spot.y - 30.0).max(plot.top() + 4.0);
                    let place = Rect::from_min_size(pos2(left, top), t.size() + vec2(16.0, 7.0));
                    painter.rect(place, 8.0, Color32::from_rgb(20, 29, 36), stroke(1.0, MARK), StrokeKind::Inside);
                    painter.galley(place.min + vec2(8.0, 3.5), t, Color32::WHITE);
                    ui.ctx().request_repaint();
                }
            }
        }
    }
    painter.rect_stroke(plot, 6.0, stroke(1.0, p.border), StrokeKind::Inside);
    if let Some((along, place)) = go {
        match world.flight.as_mut().filter(|f| f.is_along(&strip.line)) {
            Some(f) => f.along = along,
            None => world.look_at(place),
        }
    }
    if clear {
        world.clear_profile();
    } else if hide {
        world.profile_view.open = false;
    }
}

fn nearest(d: &Chart, plot: Rect, at: Pos2, ppp: f32) -> Option<u32> {
    let [w, h] = d.made_of.size.map(|v| v as i32);
    let (cx, cy) = (((at.x - plot.left()) * ppp) as i32, ((at.y - plot.top()) * ppp) as i32);
    let reach = (14.0 * ppp) as i32;
    let mut best = None;
    for y in (cy - reach).max(0)..(cy + reach).min(h) {
        for x in (cx - reach).max(0)..(cx + reach).min(w) {
            let i = d.points[(y * w + x) as usize];
            let far = (x - cx).pow(2) + (y - cy).pow(2);
            if i != u32::MAX && best.is_none_or(|(f, _)| far < f) {
                best = Some((far, i));
            }
        }
    }
    best.map(|b| b.1)
}

fn grid(painter: &egui::Painter, p: &Palette, plot: Rect, axes: &Axes, unit: &str) {
    let line = stroke(1.0, p.border.gamma_multiply(0.7));
    let steps = |(lo, hi): (f64, f64), room: f32, apart: f32| {
        let step = round_step((hi - lo) / (room / apart).max(1.0) as f64);
        let first = (lo / step).ceil() as i64;
        (step, (first..first + 200).map(move |i| i as f64 * step).take_while(move |v| *v <= hi))
    };
    let (step, values) = steps(axes.height, plot.height(), 34.0);
    let digits = digits_for(step);
    for v in values {
        let y = plot.top() + axes.place(0.0, v).1 as f32 * plot.height();
        painter.hline(plot.x_range(), y, line);
        painter.text(pos2(plot.left() - 7.0, y), Align2::RIGHT_CENTER, format!("{v:.digits$}"), regular(11.4), p.muted);
    }
    let (step, values) = steps(axes.along, plot.width(), 90.0);
    let digits = digits_for(step);
    for v in values {
        let x = plot.left() + axes.place(v, 0.0).0 as f32 * plot.width();
        painter.vline(x, plot.y_range(), line);
        let text = painter.layout_no_wrap(format!("{v:.digits$} {unit}"), regular(11.4), p.muted);
        // the last one stays inside the card
        let left = (x - text.size().x * 0.5).min(plot.right() + 10.0 - text.size().x);
        painter.galley(pos2(left, plot.bottom() + 5.0), text, p.muted);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn true_proportions_have_one_scale() {
        let size = vec2(800.0, 200.0);
        for (length, z) in [(100.0, (10.0, 12.0)), (10.0, (0.0, 50.0))] {
            let a = Axes::new(length, z, size, true);
            let (sx, sy) = ((a.along.1 - a.along.0) / 800.0, (a.height.1 - a.height.0) / 200.0);
            assert!((sx - sy).abs() < 1e-9);
            assert!(a.along.0 <= 1e-9 && a.along.1 >= length - 1e-9 && a.height.0 < z.0 && a.height.1 > z.1, "{a:?}");
        }
        let a = Axes::new(100.0, (10.0, 12.0), size, false);
        assert_eq!(a.along, (0.0, 100.0));
        // a flat profile still has a height
        let a = Axes::new(100.0, (10.0, 10.0), size, false);
        assert!(a.height.1 > a.height.0);
    }
}
