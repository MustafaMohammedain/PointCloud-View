//! The 3D view: moving the camera, the marks drawn over the points, and the controls floating above.

use std::time::Duration;

use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Key, PointerButton, Pos2, Rect, Sense, Shape as Paint, Stroke, StrokeKind, Ui};
use eframe::egui_wgpu;
use glam::{DVec2, DVec3};

use crate::app::Shell;
use crate::camera::{Preset, View};
use crate::cards::{self, Card};
use crate::colour::{class_name, Mode, LAYERS, RETURNS};
use crate::icons::{self, Icon};
use crate::octree::Aabb;
use crate::panels::{selected_point, trimmed};
use crate::renderer::Draw;
use crate::text;
use crate::theme::{self, medium, regular, stroke, Palette, FRAME, MARK};
use crate::tools::{Circle, Hit, Measurement, Shape};
use crate::widgets::{self, glass, Kind};
use crate::world::{Tool, World};

const PULSE: Duration = Duration::from_millis(480);
/// Zoom per point of scrolling. One notch of a mouse wheel is 40 points.
const WHEEL: f64 = 0.0045;
/// When only the view is shown, the controls go away after this many seconds without a movement of the mouse.
const CALM: f32 = 2.5;
const NOTE: Color32 = Color32::from_rgb(0x4C, 0xC9, 0xF0);

pub fn show(ui: &mut Ui, shell: &mut Shell, world: &mut World, rect: Rect) {
    let ppp = ui.ctx().pixels_per_point();
    // on whole pixels, so that nothing is blurred
    let snap = |v: Pos2| pos2((v.x * ppp).round() / ppp, (v.y * ppp).round() / ppp);
    let rect = Rect::from_min_max(snap(rect.min), snap(rect.max));
    let size = DVec2::new((rect.width() * ppp).round() as f64, (rect.height() * ppp).round() as f64);
    if size.min_element() < 8.0 {
        return;
    }
    let response = ui.interact(rect, ui.id().with("3d"), Sense::click_and_drag());
    let pixel = |p: Pos2| DVec2::new(((p.x - rect.left()) * ppp) as f64, ((p.y - rect.top()) * ppp) as f64);
    let hide_alone = shell.settings.hide_alone;

    move_camera(ui, world, &response, pixel, rect, hide_alone);
    let scene = world.frame(ui.ctx(), &shell.settings, &mut shell.tuner, &shell.colour_table, size, ppp as f64);
    ui.painter().add(egui_wgpu::Callback::new_paint_callback(rect, Draw::new(scene)));

    let dragging = response.dragged();
    let at = response.hover_pos().filter(|_| !dragging).map(pixel);
    world.update_hover(at, shell.settings.full_density && shell.tool != Tool::Navigate, hide_alone);
    if let Some(p) = response.interact_pointer_pos().map(pixel) {
        clicks(ui, shell, world, &response, p, ppp as f64);
    }
    if let Some(hit) = world.menu.clone() {
        response.context_menu(|ui| point_menu(ui, shell, world, &hit));
    }
    world.settle_click(ui.ctx(), shell);
    if at.is_some() && shell.tool != Tool::Navigate {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
    }

    let painter = ui.painter_at(rect);
    if let Some(view) = &world.view {
        let o = Overlay { painter: &painter, view, origin: rect.min, density: ppp as f64, p: &shell.p };
        marks(&o, world, shell.tool, true);
    }
    dividing_line(ui, &shell.p, world, rect);
    let calm = ui.input(|i| i.pointer.time_since_last_movement());
    if shell.only_view && calm > CALM && world.draft.is_empty() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::None);
        return;
    }
    if shell.only_view {
        ui.ctx().request_repaint_after(Duration::from_secs_f32((CALM - calm).max(0.0) + 0.05));
    }
    controls(ui, shell, world, rect);
}

fn clicks(ui: &Ui, shell: &mut Shell, world: &mut World, response: &egui::Response, at: DVec2, ppp: f64) {
    let near = |a: Option<DVec2>| a.is_some_and(|a| a.distance(at) < 7.0 * ppp);
    let line = matches!(shell.tool, Tool::Measure(s) if s.takes() == usize::MAX);
    if response.secondary_clicked() {
        if line && !world.draft.is_empty() {
            world.menu = None;
            return world.finish(ui.ctx(), shell);
        }
        world.menu = world.pick_at(at, shell.settings.hide_alone);
    }
    if response.double_clicked() {
        if shell.tool == Tool::Navigate {
            if let Some(hit) = world.pick_at(at, shell.settings.hide_alone) {
                world.look_at(hit.pos);
            }
            return;
        }
        if line && near(world.clicked_at) {
            return world.finish(ui.ctx(), shell);
        }
    }
    if response.clicked() {
        // the first corner again closes a polygon
        let first = world.draft.first().zip(world.view.as_ref()).and_then(|(p, v)| v.project(*p)).map(|p| p.0);
        if shell.tool == Tool::Measure(Shape::Area) && world.draft.len() > 2 && near(first) {
            return world.finish(ui.ctx(), shell);
        }
        if let Some(n) = note_at(world, at, ppp).filter(|_| shell.tool == Tool::Navigate) {
            world.note = Some(n);
            shell.open = Some(Card::Notes);
            return;
        }
        world.clicked_at = Some(at);
        world.start_click(at, shell.tool);
    }
}

/// The note whose dot or title is at a place of the picture.
fn note_at(world: &World, at: DVec2, ppp: f64) -> Option<(u32, String)> {
    let view = world.view.as_ref().filter(|_| world.show_notes)?;
    let mut best: Option<(f64, u32, &str)> = None;
    for l in world.visible() {
        for n in &l.notes.list {
            let Some((dot, _)) = view.project(n.center()) else { continue };
            let title = view.project(n.label_place()).map(|(p, _)| p - DVec2::new(0.0, 17.0 * ppp)).filter(|_| !n.title.trim().is_empty());
            // about as wide as the letters
            let wide = (n.title.trim().chars().count().min(39) as f64 * 3.0 + 9.0) * ppp;
            let on_title = title.is_some_and(|t| (at.x - t.x).abs() < wide && (at.y - t.y).abs() < 11.0 * ppp);
            let far = if on_title { 0.0 } else { dot.distance(at) };
            if far < 11.0 * ppp && best.is_none_or(|b| far < b.0) {
                best = Some((far, l.id, &n.id));
            }
        }
    }
    best.map(|(_, layer, id)| (layer, id.to_string()))
}

fn move_camera(ui: &Ui, world: &mut World, response: &egui::Response, pixel: impl Fn(Pos2) -> DVec2, rect: Rect, hide_alone: bool) {
    let height = rect.height() as f64;
    if response.drag_started() {
        if let Some(p) = ui.input(|i| i.pointer.press_origin()) {
            let at = world.grip(pixel(p), hide_alone);
            world.camera.anchor(at);
            world.pivot = Some(at);
        }
    }
    if response.dragged() {
        let d = response.drag_delta();
        let d = DVec2::new(d.x as f64, d.y as f64);
        let shift = ui.input(|i| i.modifiers.shift);
        if d != DVec2::ZERO {
            if response.dragged_by(PointerButton::Primary) && !shift {
                world.camera.orbit(d, world.pivot.unwrap_or(world.camera.pose.target));
            } else {
                world.camera.pan(d, height);
            }
        }
    } else {
        world.pivot = None;
    }
    if let Some(p) = response.hover_pos() {
        let (scroll, pinch, new) = ui.input(|i| (i.smooth_scroll_delta.y as f64, i.zoom_delta() as f64, i.raw_scroll_delta != egui::Vec2::ZERO));
        let factor = (scroll * WHEEL).exp() * pinch;
        // the wheel runs on for a moment, which must not stop a flight that has just begun
        let leftover = world.camera.is_flying() && !new && pinch == 1.0;
        if (factor - 1.0).abs() > 1e-4 && !leftover {
            let at = world.grip(pixel(p), hide_alone);
            world.camera.zoom(factor, at);
        }
    }
    // keys move, unless a slider or a text has the focus
    if ui.memory(|m| m.focused().is_none()) && !ui.input(|i| i.modifiers.command || i.modifiers.alt) {
        let key = |k| ui.input(|i| i.key_down(k)) as u8 as f64;
        let d = DVec2::new(key(Key::ArrowLeft) - key(Key::ArrowRight), key(Key::ArrowUp) - key(Key::ArrowDown));
        let zoom = key(Key::PageUp) - key(Key::PageDown);
        let walk = DVec3::new(key(Key::D) - key(Key::A), key(Key::W) - key(Key::S), key(Key::E) - key(Key::Q));
        let step = ui.input(|i| i.stable_dt).min(0.05) as f64;
        let fast = if ui.input(|i| i.modifiers.shift) { 3.0 } else { 1.0 };
        if d != DVec2::ZERO {
            world.camera.pan(d * step * height * 0.6, height);
            ui.ctx().request_repaint();
        }
        if walk != DVec3::ZERO {
            world.camera.walk(walk * step * 0.7 * fast);
            ui.ctx().request_repaint();
        }
        if zoom != 0.0 {
            let at = world.camera.pose.target;
            world.camera.zoom((zoom * step * 1.6).exp(), at);
            ui.ctx().request_repaint();
        }
    }
}

/// Draws places of the world into a picture, on the screen or in a file.
pub struct Overlay<'a> {
    pub painter: &'a egui::Painter,
    pub view: &'a View,
    pub origin: Pos2,
    /// Pixels per point.
    pub density: f64,
    pub p: &'a Palette,
}

impl Overlay<'_> {
    fn point(&self, px: DVec2) -> Pos2 {
        self.origin + vec2((px.x / self.density) as f32, (px.y / self.density) as f32)
    }

    fn at(&self, p: DVec3) -> Option<Pos2> {
        let (px, _) = self.view.project(p)?;
        // far outside the picture, positions are too large for the painter
        (px.abs().max_element() < 1e5).then(|| self.point(px))
    }

    fn line(&self, a: DVec3, b: DVec3, stroke: Stroke) {
        let Some((a, b)) = self.view.project_line(a, b) else { return };
        if let Some((a, b)) = cut_to(a, b, self.view.size) {
            let ends = [self.point(a), self.point(b)];
            // a dark edge keeps the line visible on points of any colour
            self.painter.line_segment(ends, theme::stroke(stroke.width + 2.0, SHADE));
            self.painter.line_segment(ends, stroke);
        }
    }

    fn ring(&self, at: Pos2, radius: f32, width: f32, colour: Color32) {
        self.painter.circle_stroke(at, radius, theme::stroke(width + 2.2, SHADE));
        self.painter.circle_stroke(at, radius, theme::stroke(width, colour));
    }

    /// Lines from one point to the next.
    fn lines(&self, points: &[DVec3], closed: bool, stroke: Stroke) {
        points.windows(2).for_each(|w| self.line(w[0], w[1], stroke));
        if let (true, Some(a), Some(b)) = (closed && points.len() > 2, points.last(), points.first()) {
            self.line(*a, *b, stroke);
        }
    }

    /// A polygon with a transparent fill.
    fn area(&self, points: &[DVec3], colour: Color32) {
        let on: Option<Vec<Pos2>> = points.iter().map(|p| self.at(*p)).collect();
        if let Some(on) = on.filter(|p| p.len() > 2) {
            for t in triangles(&on) {
                let mut mesh = egui::Mesh::default();
                t.iter().for_each(|&i| mesh.colored_vertex(on[i], colour.gamma_multiply(0.2)));
                mesh.add_triangle(0, 1, 2);
                self.painter.add(Paint::mesh(mesh));
            }
        }
        self.lines(points, true, stroke(2.0, colour));
    }

    fn circle(&self, c: &Circle, stroke: Stroke) {
        const PARTS: usize = 72;
        let at = |i: usize| {
            let (sin, cos) = (i as f64 / PARTS as f64 * std::f64::consts::TAU).sin_cos();
            c.center + (c.axes.0 * cos + c.axes.1 * sin) * c.radius
        };
        let ring: Vec<DVec3> = (0..=PARTS).map(at).collect();
        self.lines(&ring, false, stroke);
    }

    fn outline(&self, p: &[DVec3; 8], stroke: Stroke) {
        for (a, b) in [(0, 1), (1, 2), (2, 3), (3, 0), (4, 5), (5, 6), (6, 7), (7, 4), (0, 4), (1, 5), (2, 6), (3, 7)] {
            self.line(p[a], p[b], stroke);
        }
    }

    fn dot(&self, p: DVec3, radius: f32, colour: Color32) {
        if let Some(at) = self.at(p) {
            self.painter.circle(at, radius, colour, stroke(1.5, Color32::WHITE));
        }
    }

    fn label(&self, at: Pos2, text: &str, font: FontId, fill: Color32, edge: Color32) {
        let t = self.painter.layout_no_wrap(text.to_string(), font, Color32::WHITE);
        let rect = Rect::from_center_size(at, t.size() + vec2(14.0, 5.0));
        self.painter.rect(rect, rect.height() * 0.5, fill, stroke(1.2, edge), StrokeKind::Inside);
        self.painter.galley(rect.center() - t.size() * 0.5, t, Color32::WHITE);
    }
}

/// Divides a polygon into triangles by cutting off its ears. Where its sides cross, some of it stays empty.
fn triangles(p: &[Pos2]) -> Vec<[usize; 3]> {
    let cross = |a: Pos2, b: Pos2, c: Pos2| (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    let turn: f32 = (0..p.len()).map(|i| cross(Pos2::ZERO, p[i], p[(i + 1) % p.len()])).sum();
    let mut left: Vec<usize> = (0..p.len()).collect();
    if turn < 0.0 {
        left.reverse();
    }
    let mut out = Vec::new();
    while left.len() > 2 {
        let n = left.len();
        let ear = (0..n).find(|&i| {
            let (a, b, c) = (left[(i + n - 1) % n], left[i], left[(i + 1) % n]);
            let inside = |q: usize| cross(p[a], p[b], p[q]) >= 0.0 && cross(p[b], p[c], p[q]) >= 0.0 && cross(p[c], p[a], p[q]) >= 0.0;
            cross(p[a], p[b], p[c]) > 0.0 && !left.iter().any(|&q| q != a && q != b && q != c && inside(q))
        });
        let Some(i) = ear else { break };
        out.push([left[(i + n - 1) % n], left[i], left[(i + 1) % n]]);
        left.remove(i);
    }
    out
}

/// The part of a line inside the picture (with a margin), by Liang and Barsky.
fn cut_to(a: DVec2, b: DVec2, size: DVec2) -> Option<(DVec2, DVec2)> {
    let (lo, hi) = (DVec2::splat(-50.0), size + 50.0);
    let d = b - a;
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (p, q) in [(-d.x, a.x - lo.x), (d.x, hi.x - a.x), (-d.y, a.y - lo.y), (d.y, hi.y - a.y)] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else if p < 0.0 {
            t0 = t0.max(q / p);
        } else {
            t1 = t1.min(q / p);
        }
    }
    (t0 <= t1).then(|| (a + d * t0, a + d * t1))
}

const LABEL: Color32 = Color32::from_rgb(20, 29, 36);
const SHADE: Color32 = Color32::from_rgba_premultiplied(5, 9, 12, 140);

fn corners(b: &Aabb) -> [DVec3; 8] {
    let (l, h) = (b.min, b.max);
    let ring = [(l.x, l.y), (h.x, l.y), (h.x, h.y), (l.x, h.y)];
    std::array::from_fn(|i| DVec3::new(ring[i % 4].0, ring[i % 4].1, if i < 4 { l.z } else { h.z }))
}

/// What a measurement says: its main value, and more about it by name.
pub fn measured(m: &Measurement, unit: &str) -> (String, Vec<(&'static str, String)>) {
    let size = |v: f64| {
        let t = format!("{v:.2}");
        let (whole, rest) = t.split_once('.').unwrap_or((&t, ""));
        let whole = text::grouped(whole.parse().unwrap_or(0));
        if v >= 100_000.0 { whole } else { format!("{whole}.{}", if v >= 1000.0 { &rest[..1] } else { rest }) }
    };
    let metres = |v: f64| format!("{v:.3} {unit}");
    match m.shape {
        Shape::Distance => (
            metres(m.length()),
            vec![("Across", metres(m.horizontal())), ("Up", format!("{:+.3} {unit}", m.dz())), ("Slope", format!("{:.1}°", m.slope()))],
        ),
        Shape::Path => (
            metres(m.length()),
            vec![("On the map", metres(m.horizontal())), ("Up", format!("{:+.3} {unit}", m.dz())), ("Points", m.points.len().to_string())],
        ),
        Shape::Area => {
            let a = m.area();
            let fields = if unit == "m" && a >= 10_000.0 { format!(" ({:.2} ha)", a / 10_000.0) } else { String::new() };
            (
                format!("{} {unit}²{fields}", size(a)),
                vec![("On its own plane", format!("{} {unit}²", size(m.own_area()))), ("Around", format!("{:.2} {unit}", m.around()))],
            )
        }
        Shape::Circle => match m.circle() {
            Some(c) => (
                format!("Ø {}", metres(c.radius * 2.0)),
                vec![("Radius", metres(c.radius)), ("Around", metres(c.radius * std::f64::consts::TAU)), ("Centre Z", metres(c.center.z))],
            ),
            None => ("In a line".into(), Vec::new()),
        },
    }
}

fn draw_measurement(o: &Overlay, m: &Measurement, unit: &str, chosen: bool) {
    let width = if chosen { 2.8 } else { 2.0 };
    let mut place = None;
    match m.shape {
        Shape::Distance | Shape::Path => {
            o.lines(&m.points, false, stroke(width, MARK));
            // in the middle of the line
            let half = m.length() * 0.5;
            let mut left = half;
            for w in m.points.windows(2) {
                let d = w[0].distance(w[1]);
                if d >= left && d > 0.0 {
                    place = o.at(w[0].lerp(w[1], left / d));
                    break;
                }
                left -= d;
            }
        }
        Shape::Area => {
            o.area(&m.points, MARK);
            place = o.at(m.center()).map(|p| p + vec2(0.0, 14.0));
        }
        Shape::Circle => {
            if let Some(c) = m.circle() {
                o.circle(&c, stroke(width, MARK));
                o.dot(c.center, 2.5, MARK);
                place = o.at(c.center);
            }
        }
    }
    m.points.iter().for_each(|q| o.dot(*q, 3.5, MARK));
    if let Some(at) = place {
        o.label(at - vec2(0.0, 14.0), &measured(m, unit).0, regular(11.6), LABEL, MARK);
    }
}

/// Everything that is marked in the scene. `live` adds what only makes sense under a cursor.
pub fn marks(o: &Overlay, world: &World, tool: Tool, live: bool) {
    let red = o.p.red;
    let unit = world.unit();
    if world.clip.on {
        let colour = if world.clip.inverted { o.p.negative.1 } else { FRAME };
        o.outline(&corners(&world.clip.area), stroke(1.4, colour));
    }
    if world.slice.on && live {
        let b = world.bounds();
        // where something is cut off
        for z in [world.slice.low, world.slice.high].into_iter().filter(|z| *z > b.min.z && *z < b.max.z) {
            let c = corners(&Aabb::new(b.min.with_z(z), b.max.with_z(z)));
            (0..4).for_each(|i| o.line(c[i], c[(i + 1) % 4], stroke(1.0, FRAME.gamma_multiply(0.7))));
        }
    }

    if let Some(profile) = &world.profile {
        let s = &profile.strip;
        o.lines(&s.line, false, stroke(2.2, red));
        s.edges().iter().for_each(|e| o.line(e[0], e[1], stroke(1.0, red.gamma_multiply(0.7))));
        s.line.iter().for_each(|q| o.dot(*q, 4.0, red));
        if let (Some(at), true) = (world.profile_view.marked, live) {
            o.dot(at, 6.0, MARK);
        }
    }

    // the chosen one on top
    let (above, below): (Vec<_>, Vec<_>) = world.measurements.iter().partition(|m| live && world.measured == Some(m.id));
    below.iter().for_each(|m| draw_measurement(o, m, unit, false));
    above.iter().for_each(|m| draw_measurement(o, m, unit, true));

    if world.show_notes {
        for l in world.visible() {
            for n in &l.notes.list {
                let chosen = live && world.note.as_ref().is_some_and(|(i, id)| *i == l.id && *id == n.id);
                match n.corners() {
                    Some(c) => o.outline(&c, stroke(if chosen { 2.6 } else { 1.6 }, NOTE)),
                    None => o.dot(n.center(), if chosen { 6.5 } else { 5.0 }, NOTE),
                }
                let title = n.title.trim();
                if let (Some(at), false) = (o.at(n.label_place()), title.is_empty()) {
                    let short: String = if title.chars().count() > 40 { title.chars().take(38).chain("…".chars()).collect() } else { title.into() };
                    o.label(at + vec2(0.0, -17.0), &short, medium(11.0), if chosen { red } else { LABEL }, NOTE);
                }
            }
        }
    }

    if let Some(s) = &world.selected {
        let place = s.details.as_ref().map_or(s.hit.pos, |d| d.pos);
        o.dot(place, 5.0, MARK);
        if let Some(at) = o.at(place) {
            o.ring(at, 9.0, 1.6, MARK);
        }
    }

    if let Some((q, at)) = world.place.and_then(|q| Some((q, o.at(q)?))) {
        o.ring(at, 9.0, 1.8, MARK);
        for d in [vec2(1.0, 0.0), vec2(-1.0, 0.0), vec2(0.0, 1.0), vec2(0.0, -1.0)] {
            o.painter.line_segment([at + d * 5.0, at + d * 15.0], stroke(1.8, MARK));
        }
        o.label(at + vec2(0.0, 27.0), &format!("{:.2}  {:.2}", q.x, q.y), medium(11.0), LABEL, MARK);
    }

    if !live {
        return;
    }
    draft(o, world, tool, unit);
    if let (Some(h), true) = (&world.hover, tool != Tool::Navigate) {
        if let Some(at) = o.at(h.pos) {
            o.ring(at, 7.0, 1.8, MARK);
            o.painter.circle(at, 1.8, MARK, stroke(1.0, SHADE));
        }
    }
    if let Some(at) = world.pivot.and_then(|p| o.at(p)) {
        o.painter.circle(at, 3.0, Color32::WHITE, stroke(1.0, LABEL));
        o.painter.circle_stroke(at, 10.0, stroke(1.2, Color32::from_white_alpha(130)));
    }
    if let Some((place, start)) = world.pulse {
        let t = start.elapsed().as_secs_f32() / PULSE.as_secs_f32();
        if let (Some(at), true) = (o.at(place), t < 1.0) {
            o.painter.circle_stroke(at, 6.0 + t * 24.0, stroke(2.0, MARK.gamma_multiply(1.0 - t)));
            o.painter.ctx().request_repaint();
        }
    }
    if let Some(c) = &world.click {
        // the point is still being read
        let at = o.point(c.pixel);
        let turn = o.painter.ctx().input(|i| i.time) as f32 * 7.0;
        let arc: Vec<Pos2> = (0..14).map(|i| turn + i as f32 * 0.28).map(|a| at + vec2(a.cos(), a.sin()) * 12.0).collect();
        o.painter.add(Paint::line(arc, stroke(2.2, MARK)));
        o.painter.ctx().request_repaint();
    }
}

/// What is being drawn, up to the point under the cursor.
fn draft(o: &Overlay, world: &World, tool: Tool, unit: &str) {
    let mut points = world.draft.clone();
    if points.is_empty() {
        return;
    }
    let hover = world.hover.as_ref().map(|h| h.pos).filter(|p| points.last() != Some(p));
    points.extend(hover);
    match tool {
        Tool::Measure(shape) => {
            let m = Measurement::new(0, shape, points);
            match shape {
                Shape::Area if m.points.len() > 2 => o.area(&m.points, MARK),
                Shape::Circle => match m.circle() {
                    Some(c) => o.circle(&c, stroke(1.8, MARK)),
                    None => o.lines(&m.points, false, stroke(1.2, MARK.gamma_multiply(0.7))),
                },
                _ => o.lines(&m.points, false, stroke(1.8, MARK)),
            }
            if let (Some(at), true) = (hover.and_then(|h| o.at(h)), m.points.len() >= shape.needs()) {
                o.label(at + vec2(0.0, -24.0), &measured(&m, unit).0, regular(11.6), LABEL, MARK);
            }
            world.draft.iter().for_each(|q| o.dot(*q, 4.5, MARK));
        }
        _ => {
            o.lines(&points, false, stroke(1.8, o.p.red));
            world.draft.iter().for_each(|q| o.dot(*q, 4.5, o.p.red));
        }
    }
}

/// The line between two compared clouds, which can be dragged.
fn dividing_line(ui: &mut Ui, p: &Palette, world: &mut World, rect: Rect) {
    let names = world.compare.map(|c| [c.left, c.right].map(|id| world.layer(id).map_or(String::new(), |l| l.name().to_string())));
    let (Some(c), Some(names)) = (&mut world.compare, names) else { return };
    let x = rect.left() + rect.width() * c.at as f32;
    let place = Rect::from_center_size(pos2(x, rect.center().y), vec2(14.0, rect.height()));
    let r = ui.interact(place, ui.id().with("dividing line"), Sense::drag());
    if let (true, Some(q)) = (r.dragged(), r.interact_pointer_pos()) {
        c.at = (((q.x - rect.left()) / rect.width()) as f64).clamp(0.02, 0.98);
    }
    let active = r.hovered() || r.dragged();
    r.on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
    let painter = ui.painter_at(rect);
    painter.vline(x, rect.y_range(), stroke(4.0, SHADE));
    painter.vline(x, rect.y_range(), stroke(1.8, Color32::WHITE));
    let knob = pos2(x, rect.center().y);
    painter.circle(knob, if active { 17.0 } else { 15.0 }, p.card, stroke(1.8, Color32::WHITE));
    icons::paint(&painter, Icon::Right, knob + vec2(6.0, 0.0), 15.0, p.text);
    for (dx, dy) in [(-4.0, -4.0), (-4.0, 4.0)] {
        painter.line_segment([knob + vec2(-8.5, 0.0), knob + vec2(-8.5 - dx, dy)], stroke(1.4, p.text));
    }
    for (name, side) in names.iter().zip([Align2::RIGHT_TOP, Align2::LEFT_TOP]) {
        let left = side == Align2::RIGHT_TOP;
        let mut short: String = name.chars().take(32).collect();
        if short.len() < name.len() {
            short.push('…');
        }
        let t = painter.layout_no_wrap(short, medium(11.6), Color32::WHITE);
        let size = t.size() + vec2(16.0, 8.0);
        let at = pos2(if left { x - 10.0 - size.x } else { x + 10.0 }, rect.top() + 62.0);
        painter.rect_filled(Rect::from_min_size(at, size), 9.0, LABEL.gamma_multiply(0.92));
        painter.galley(at + vec2(8.0, 4.0), t, Color32::WHITE);
    }
}

/// Size of floating controls, as they were in the last picture.
pub fn floating_size(ui: &Ui, name: &str) -> egui::Vec2 {
    ui.data(|d| d.get_temp(ui.id().with(("floating", name)))).unwrap_or(vec2(40.0, 40.0))
}

/// A frame that floats over the points. Clicks on it don't reach the cloud below.
pub fn floating<R>(ui: &mut Ui, p: &Palette, name: &str, at: Pos2, corner: Align2, add: impl FnOnce(&mut Ui) -> R) -> R {
    let id = ui.id().with(("floating", name));
    let size = floating_size(ui, name);
    let place = corner.anchor_size(at, size);
    ui.interact(place, id, Sense::click_and_drag());
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(name).max_rect(Rect::from_min_size(place.min, vec2(900.0, 900.0))));
    let shown = glass(p).show(&mut child, add);
    let now = shown.response.rect.size();
    if now != size {
        // the place follows from the size, which is only known now
        ui.data_mut(|d| d.insert_temp(id, now));
        ui.ctx().request_repaint();
    }
    shown.inner
}

fn controls(ui: &mut Ui, shell: &mut Shell, world: &mut World, rect: Rect) {
    let p = shell.p;
    let unit = world.unit();
    let inner = rect.shrink(12.0);

    // what is done, at the left
    let low = cards::show(ui, shell, world, inner);

    // how it is looked at, at the right
    let mut only_view = false;
    floating(ui, &p, "views", inner.right_top(), Align2::RIGHT_TOP, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let button = |ui: &mut Ui, text: &str, tip: &str| widgets::Button::new(text).kind(Kind::Ghost).show(ui, &p).on_hover_text(tip).clicked();
            if button(ui, "Fit", "Show everything (F)") {
                world.fit();
            }
            if button(ui, "Plan", "From above, north is up (1)") {
                world.look(Preset::Plan);
            }
            if button(ui, "Front", "From the south (2)") {
                world.look(Preset::Front);
            }
            if button(ui, "Side", "From the east (3)") {
                world.look(Preset::Side);
            }
            if widgets::icon_button(ui, &p, Icon::Cube, 28.0, world.camera.parallel, "Parallel view: the same scale everywhere (O)").clicked() {
                toggle_parallel(world);
            }
            let (icon, tip) = if shell.only_view { (Icon::SmallScreen, "Back to the window (Space)") } else { (Icon::FullScreen, "Only the view, on the whole screen (Space)") };
            only_view = widgets::icon_button(ui, &p, icon, 28.0, false, tip).clicked();
        });
    });
    if only_view {
        shell.toggle_only_view(ui.ctx());
    }
    if world.selected.is_some() {
        floating(ui, &p, "point", inner.right_top() + vec2(0.0, 44.0), Align2::RIGHT_TOP, |ui| {
            ui.set_width(256.0);
            selected_point(ui, shell, world);
        });
    }
    let compass = Rect::from_center_size(inner.right_bottom() - vec2(20.0, 20.0), vec2(40.0, 40.0));
    let r = ui.interact(compass, ui.id().with("compass"), Sense::click());
    widgets::compass(ui.painter(), &p, compass.center(), world.camera.pose.yaw, r.hovered());
    if r.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Turn north up. Click again for the view from above.").clicked() {
        let turned = (world.camera.pose.yaw + std::f64::consts::FRAC_PI_2).sin().abs() > 1e-3;
        if turned {
            world.camera.north_up();
        } else {
            world.look(Preset::Plan);
        }
    }
    if world.is_out_of_sight() {
        floating(ui, &p, "out of sight", inner.center(), Align2::CENTER_CENTER, |ui| {
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.label(egui::RichText::new("The cloud is not in the picture.").font(regular(12.6)).color(p.text));
                ui.add_space(4.0);
                if widgets::Button::new("Show it").show(ui, &p).on_hover_text("Show everything (F)").clicked() {
                    world.fit();
                }
            });
        });
    }
    floating(ui, &p, "zoom", inner.right_bottom() - vec2(0.0, 50.0), Align2::RIGHT_BOTTOM, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        if widgets::icon_button(ui, &p, Icon::Plus, 32.0, false, "Closer").clicked() {
            world.camera.zoom_step(1.6);
        }
        if widgets::icon_button(ui, &p, Icon::Minus, 32.0, false, "Farther").clicked() {
            world.camera.zoom_step(1.0 / 1.6);
        }
    });
    flight_control(ui, &p, world, inner);

    let upp = world.camera.metres_per_point(rect.height() as f64);
    // beside the tools if they reach down to it
    let left = if low > inner.bottom() - 42.0 { inner.left() + floating_size(ui, "tools").x + 8.0 } else { inner.left() };
    let end = widgets::scale_bar(ui.painter(), &p, pos2(left, inner.bottom()), upp, world.camera.parallel && world.camera.is_plan(), unit);
    legend(ui.painter(), &p, world, pos2(end + 8.0, inner.bottom()));
}

#[derive(Copy, Clone)]
enum Entry {
    Look,
    Values,
    Measure,
    Profile,
    Note,
    Clip,
    Slice,
    HideClass,
    Copy,
}

/// What can be done with the point under a right click.
fn point_menu(ui: &mut Ui, shell: &mut Shell, world: &mut World, hit: &Hit) {
    let p = shell.p;
    let at = hit.tidy();
    ui.set_min_width(244.0);
    ui.set_max_width(244.0);
    ui.spacing_mut().item_spacing.y = 1.0;
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    ui.painter().text(r.left_center() + vec2(9.0, 0.0), Align2::LEFT_CENTER, format!("{:.2}  {:.2}  {:.2}", at.x, at.y, at.z), regular(11.6), p.muted);
    let class = hit.point.class();
    let has_class = world.layer(hit.layer).is_some_and(|l| l.source.info().has_class) && world.classes.class(class);

    let line = |ui: &mut Ui| {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 7.0), Sense::hover());
        ui.painter().hline(r.x_range(), r.center().y, stroke(1.0, p.border));
    };
    let mut chosen = None;
    let mut entry = |ui: &mut Ui, what: Entry, icon: Icon, name: &str, other_way: &str| {
        if widgets::menu_entry(ui, &p, icon, name, other_way) {
            chosen = Some(what);
        }
    };
    entry(ui, Entry::Look, Icon::Target, "Put it in the middle", "Double-click");
    entry(ui, Entry::Values, Icon::Info, "Show its values", "Click");
    line(ui);
    entry(ui, Entry::Measure, Icon::Ruler, "Measure from here", "");
    entry(ui, Entry::Profile, Icon::Profile, "Profile from here", "");
    entry(ui, Entry::Note, Icon::Pin, "Add a note here", "");
    line(ui);
    entry(ui, Entry::Clip, Icon::Clip, "Clip around it", "");
    entry(ui, Entry::Slice, Icon::Slice, "Slice at this height", "");
    if has_class {
        entry(ui, Entry::HideClass, Icon::EyeOff, &format!("Hide class: {}", class_name(class)), "");
    }
    line(ui);
    entry(ui, Entry::Copy, Icon::Copy, "Copy the coordinates", "");

    let Some(chosen) = chosen else { return };
    match chosen {
        Entry::Look => world.look_at(at),
        Entry::Values => world.select(ui.ctx(), hit.clone()),
        Entry::Measure => {
            let shape = if shell.shape == Shape::Circle { Shape::Distance } else { shell.shape };
            cards::choose(shell, world, Tool::Measure(shape));
            world.draft.push(at);
        }
        Entry::Profile => {
            cards::choose(shell, world, Tool::Profile);
            world.draft.push(at);
        }
        Entry::Note => world.add_note(shell, hit.layer, at),
        Entry::Clip => {
            let half = cards::clip_size(world);
            cards::clip_around(world, at, half);
            shell.open = Some(Card::Clip);
        }
        Entry::Slice => {
            world.slice_at(at.z);
            shell.open = Some(Card::Slice);
        }
        Entry::HideClass => {
            world.classes.set_class(class, false);
            shell.classes = true;
            shell.settings.panel = true;
        }
        Entry::Copy => {
            ui.ctx().copy_text(format!("{:.3}, {:.3}, {:.3}", at.x, at.y, at.z));
            shell.say("Coordinates copied");
        }
    }
    ui.close_menu();
}

/// Start, stop and speed of a flight along a line.
fn flight_control(ui: &mut Ui, p: &Palette, world: &mut World, inner: Rect) {
    let unit = world.unit();
    let Some(f) = &mut world.flight else { return };
    let mut end = false;
    floating(ui, p, "flight", inner.center_bottom(), Align2::CENTER_BOTTOM, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let (icon, tip) = if f.playing { (Icon::Pause, "Stop here") } else { (Icon::Play, "Go on") };
            if widgets::icon_button(ui, p, icon, 32.0, false, tip).clicked() {
                f.play();
            }
            let mut along = f.along;
            if widgets::slider(ui, p, &mut along, 0.0..=f.length, false, 230.0, "Place on the line").changed() {
                f.along = along;
            }
            let digits = if f.length < 100.0 { 1 } else { 0 };
            ui.label(egui::RichText::new(format!("{:.digits$} of {:.digits$} {unit}", f.along, f.length)).font(regular(12.0)).color(p.text_2));
            let speed = f.speed;
            widgets::number(ui, &mut f.speed, 0.05..=500.0, speed.max(0.5) * 0.02, 1, &format!("{unit}/s"), 82.0).on_hover_text("Speed");
            end = widgets::row_icon(ui, p, Icon::Close, Kind::Ghost, "End the flight (Esc)").clicked();
        });
    });
    if end {
        world.flight = None;
    }
}

/// What the colours mean.
pub fn legend(painter: &egui::Painter, p: &Palette, world: &World, left_bottom: Pos2) {
    let c = &world.colours;
    let frame = |w: f32| {
        let r = Rect::from_min_max(left_bottom - vec2(0.0, 36.0), left_bottom + vec2(w, 0.0));
        painter.rect(r, 10.0, p.glass, stroke(1.0, p.border), StrokeKind::Inside);
        r
    };
    let list = |entries: Vec<(String, Color32)>| {
        let texts: Vec<_> = entries.iter().map(|(n, _)| painter.layout_no_wrap(n.clone(), regular(11.8), p.text)).collect();
        let r = frame(texts.iter().map(|t| t.size().x + 26.0).sum::<f32>() + 14.0);
        let mut x = r.left() + 14.0;
        for (t, (_, colour)) in texts.into_iter().zip(entries) {
            painter.circle_filled(pos2(x + 4.0, r.center().y), 4.5, colour);
            let w = t.size();
            painter.galley(pos2(x + 13.0, r.center().y - w.y * 0.5), t, p.text);
            x += w.x + 26.0;
        }
    };
    match c.mode {
        Mode::Elevation | Mode::Glow | Mode::Intensity | Mode::ScanAngle => {
            let r = frame(224.0);
            let bar = Rect::from_min_size(r.left_bottom() + vec2(12.0, -13.0), vec2(200.0, 5.0));
            // a ramp that is repeated more often than this can't be seen here
            let repeat = matches!(c.mode, Mode::Elevation | Mode::Glow) && c.repeat <= 12.0;
            widgets::ramp_bar(painter, bar, |t| c.shown(t, repeat));
            let (lo, hi, unit) = match c.mode {
                Mode::Intensity => {
                    let ((lo, hi), d) = (c.intensity, world.layers.first().map_or((1.0, 0.0), |l| l.source.intensity_scale()));
                    (lo * d.0 + d.1, hi * d.0 + d.1, String::new())
                }
                Mode::ScanAngle => (c.angle.0, c.angle.1, "°".into()),
                _ => (c.elevation.0, c.elevation.1, format!(" {}", world.unit())),
            };
            let digits = widgets::digits_for((hi - lo) / 200.0).min(3);
            let y = r.top() + 12.0;
            painter.text(pos2(bar.left(), y), Align2::LEFT_CENTER, format!("{}{unit}", trimmed_to(lo, digits)), regular(11.6), p.text);
            painter.text(pos2(bar.right(), y), Align2::RIGHT_CENTER, format!("{}{unit}", trimmed_to(hi, digits)), regular(11.6), p.text);
        }
        Mode::Returns => list(RETURNS.iter().map(|(n, c)| (n.to_string(), *c)).collect()),
        Mode::Layer => {
            // as many as there is room for
            let short = |n: &str| if n.chars().count() > 22 { n.chars().take(20).chain("…".chars()).collect() } else { n.to_string() };
            list(world.visible().take(4).map(|l| (short(l.name()), LAYERS[l.slot as usize % LAYERS.len()])).collect());
        }
        Mode::Rgb | Mode::Class | Mode::FlightLine => {}
    }
}

/// Both ends of a legend have the same digits, without a decimal point that says nothing.
fn trimmed_to(v: f64, digits: usize) -> String {
    if digits == 0 { trimmed(v.round(), 0) } else { format!("{v:.digits$}") }
}

pub fn toggle_parallel(world: &mut World) {
    world.camera.parallel = !world.camera.parallel;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polygons_are_filled() {
        // an L: six corners, four triangles, and nothing in its hollow
        let p = [(0.0, 0.0), (4.0, 0.0), (4.0, 1.0), (1.0, 1.0), (1.0, 3.0), (0.0, 3.0)].map(|(x, y)| pos2(x, y));
        for p in [p.to_vec(), p.iter().rev().copied().collect()] {
            let t = triangles(&p);
            let size = |t: &[usize; 3]| ((p[t[1]] - p[t[0]]).x * (p[t[2]] - p[t[0]]).y - (p[t[1]] - p[t[0]]).y * (p[t[2]] - p[t[0]]).x).abs() * 0.5;
            assert_eq!(t.len(), 4);
            assert!((t.iter().map(size).sum::<f32>() - 6.0).abs() < 1e-5);
        }
        assert!(triangles(&[Pos2::ZERO, pos2(1.0, 0.0), pos2(2.0, 0.0)]).is_empty());
    }

    #[test]
    fn measurements_tell_what_matters() {
        let m = |shape, points: Vec<DVec3>| measured(&Measurement::new(1, shape, points), "m");
        assert_eq!(m(Shape::Distance, vec![DVec3::ZERO, DVec3::new(3.0, 0.0, 4.0)]).0, "5.000 m");
        let (a, b) = m(Shape::Area, vec![DVec3::ZERO, DVec3::X * 200.0, DVec3::new(200.0, 100.0, 0.0), DVec3::Y * 100.0]);
        assert_eq!((a.as_str(), b[1].1.as_str()), ("20,000.0 m² (2.00 ha)", "600.00 m"));
        assert_eq!(m(Shape::Circle, vec![DVec3::X, DVec3::Y, -DVec3::X]).0, "Ø 2.000 m");
    }

    #[test]
    fn lines_are_cut_to_the_picture() {
        let size = DVec2::new(100.0, 80.0);
        let (a, b) = cut_to(DVec2::new(-1e7, 40.0), DVec2::new(1e7, 40.0), size).unwrap();
        assert!((a.x + 50.0).abs() < 1e-3 && (b.x - 150.0).abs() < 1e-3);
        assert!(cut_to(DVec2::new(-1e3, -200.0), DVec2::new(1e3, -200.0), size).is_none());
        let inside = (DVec2::new(1.0, 2.0), DVec2::new(3.0, 4.0));
        assert_eq!(cut_to(inside.0, inside.1, size), Some(inside));
    }
}
