//! The 3D view: moving the camera, the marks drawn over the points, and the controls floating above.

use std::time::Duration;

use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Key, PointerButton, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui};
use eframe::egui_wgpu;
use glam::{DVec2, DVec3};

use crate::app::{Shell, Tab};
use crate::camera::{Preset, View};
use crate::cloud::{backdrop, Cloud, Tool};
use crate::colour::{self, Mode, RETURNS};
use crate::icons::Icon;
use crate::octree::Aabb;
use crate::renderer::Draw;
use crate::theme::{self, medium, regular, stroke, Palette, FRAME, MARK};
use crate::widgets::{self, glass, Kind};

const PULSE: Duration = Duration::from_millis(480);
/// Zoom per point of scrolling. One notch of a mouse wheel is 40 points.
const WHEEL: f64 = 0.0045;

pub fn show(ui: &mut Ui, shell: &mut Shell, cloud: &mut Cloud, rect: Rect) {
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

    move_camera(ui, cloud, &response, pixel, rect);
    let scene = cloud.frame(ui.ctx(), &shell.settings, backdrop(&shell.settings), &shell.colour_table, size, ppp as f64);
    ui.painter().add(egui_wgpu::Callback::new_paint_callback(rect, Draw::new(scene)));

    let dragging = response.dragged();
    let at = response.hover_pos().filter(|_| !dragging).map(pixel);
    cloud.update_hover(at, shell.settings.full_density && shell.tool != Tool::Navigate);
    if response.clicked() {
        if let Some(p) = response.interact_pointer_pos() {
            cloud.start_click(pixel(p), shell.tool);
        }
    }
    if response.double_clicked() && shell.tool == Tool::Navigate {
        if let Some(hit) = response.interact_pointer_pos().and_then(|p| cloud.pick_at(pixel(p))) {
            cloud.look_at(hit.pos);
        }
    }
    cloud.settle_click(ui.ctx(), shell);
    if at.is_some() && shell.tool != Tool::Navigate {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
    }

    let painter = ui.painter_at(rect);
    if let Some(view) = &cloud.view {
        let o = Overlay { painter: &painter, view, origin: rect.min, density: ppp as f64, p: &shell.p };
        marks(&o, cloud, shell.tool, true);
    }
    controls(ui, shell, cloud, rect);
}

fn move_camera(ui: &Ui, cloud: &mut Cloud, response: &egui::Response, pixel: impl Fn(Pos2) -> DVec2, rect: Rect) {
    let height = rect.height() as f64;
    // without a point under the cursor, the place at the depth of the camera's target
    let place = |cloud: &Cloud, p: Pos2| -> DVec3 {
        let px = pixel(p);
        if let Some(h) = cloud.pick_at(px) {
            return h.pos;
        }
        let Some(view) = &cloud.view else { return cloud.camera.pose.target };
        let (start, ray) = view.ray(px);
        start + ray * view.depth(cloud.camera.pose.target)
    };
    if response.drag_started() {
        if let Some(p) = ui.input(|i| i.pointer.press_origin()) {
            let at = place(cloud, p);
            cloud.camera.anchor(at);
            cloud.pivot = Some(at);
        }
    }
    if response.dragged() {
        let d = response.drag_delta();
        let d = DVec2::new(d.x as f64, d.y as f64);
        let shift = ui.input(|i| i.modifiers.shift);
        if d != DVec2::ZERO {
            if response.dragged_by(PointerButton::Primary) && !shift {
                cloud.camera.orbit(d, cloud.pivot.unwrap_or(cloud.camera.pose.target));
            } else {
                cloud.camera.pan(d, height);
            }
        }
    } else {
        cloud.pivot = None;
    }
    if let Some(p) = response.hover_pos() {
        let (scroll, pinch, new) = ui.input(|i| (i.smooth_scroll_delta.y as f64, i.zoom_delta() as f64, i.raw_scroll_delta != egui::Vec2::ZERO));
        let factor = (scroll * WHEEL).exp() * pinch;
        // the wheel runs on for a moment, which must not stop a flight that has just begun
        let leftover = cloud.camera.is_flying() && !new && pinch == 1.0;
        if (factor - 1.0).abs() > 1e-4 && !leftover {
            let at = place(cloud, p);
            cloud.camera.zoom(factor, at);
        }
    }
    // arrow keys move, unless a slider or a text has the focus
    if ui.memory(|m| m.focused().is_none()) {
        let key = |k| ui.input(|i| i.key_down(k)) as u8 as f64;
        let d = DVec2::new(key(Key::ArrowLeft) - key(Key::ArrowRight), key(Key::ArrowUp) - key(Key::ArrowDown));
        let zoom = key(Key::PageUp) - key(Key::PageDown);
        let step = ui.input(|i| i.stable_dt).min(0.05) as f64;
        if d != DVec2::ZERO {
            cloud.camera.pan(d * step * height * 0.6, height);
            ui.ctx().request_repaint();
        }
        if zoom != 0.0 {
            let at = cloud.camera.pose.target;
            cloud.camera.zoom((zoom * step * 1.6).exp(), at);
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

/// Everything that is marked in the cloud. `live` adds what only makes sense under a cursor.
pub fn marks(o: &Overlay, cloud: &Cloud, tool: Tool, live: bool) {
    let red = o.p.red;
    if cloud.clip.on {
        let colour = if cloud.clip.inverted { o.p.negative.1 } else { FRAME };
        o.outline(&corners(&cloud.clip.area), stroke(1.4, colour));
    }
    if cloud.slice.on && live {
        let b = cloud.source.info().bounds;
        for z in [cloud.slice.low, cloud.slice.high] {
            let c = corners(&Aabb::new(b.min.with_z(z), b.max.with_z(z)));
            (0..4).for_each(|i| o.line(c[i], c[(i + 1) % 4], stroke(1.0, FRAME.gamma_multiply(0.7))));
        }
    }

    if let Some(profile) = &cloud.profile {
        let s = &profile.strip;
        let side = (s.across() * s.width * 0.5).extend(0.0);
        o.line(s.a, s.b, stroke(2.2, red));
        for d in [side, -side] {
            o.line(s.a + d, s.b + d, stroke(1.0, red.gamma_multiply(0.7)));
        }
        o.line(s.a + side, s.a - side, stroke(1.0, red.gamma_multiply(0.7)));
        o.line(s.b + side, s.b - side, stroke(1.0, red.gamma_multiply(0.7)));
        o.dot(s.a, 4.0, red);
        o.dot(s.b, 4.0, red);
        if let (Some(at), true) = (cloud.profile_view.marked, live) {
            o.dot(at, 6.0, MARK);
        }
    }

    for m in &cloud.measurements {
        o.line(m.a, m.b, stroke(2.0, MARK));
        o.dot(m.a, 3.5, MARK);
        o.dot(m.b, 3.5, MARK);
        if let Some((a, b)) = o.view.project_line(m.a, m.b).and_then(|(a, b)| cut_to(a, b, o.view.size)) {
            let text = format!("{:.3} {}", m.length(), cloud.unit());
            o.label(o.point((a + b) * 0.5) - vec2(0.0, 14.0), &text, regular(11.6), LABEL, MARK);
        }
    }

    if cloud.show_findings {
        for f in &cloud.project.findings {
            let chosen = live && cloud.finding.as_deref() == Some(&f.id);
            let colour = colour::severity(&f.severity);
            match f.corners() {
                Some(c) => o.outline(&c, stroke(if chosen { 2.6 } else { 1.6 }, colour)),
                None => o.dot(f.center(), if chosen { 6.5 } else { 5.0 }, colour),
            }
            if let Some(at) = o.at(f.label_place()) {
                o.label(at + vec2(0.0, -17.0), &f.id, medium(11.0), if chosen { red } else { LABEL }, colour);
            }
        }
    }

    if let Some(s) = &cloud.selected {
        let place = s.details.as_ref().map_or(s.hit.pos, |d| d.pos);
        o.dot(place, 5.0, MARK);
        if let Some(at) = o.at(place) {
            o.ring(at, 9.0, 1.6, MARK);
        }
    }

    if !live {
        return;
    }
    if let (Some(a), Some(h)) = (cloud.first, &cloud.hover) {
        let colour = if tool == Tool::Measure { MARK } else { red };
        o.line(a, h.pos, stroke(1.8, colour));
        if tool == Tool::Measure {
            if let Some(at) = o.at(h.pos) {
                let text = format!("{:.3} {}", a.distance(h.pos), cloud.unit());
                o.label(at + vec2(0.0, -24.0), &text, regular(11.6), LABEL, colour);
            }
        }
    }
    if let Some(a) = cloud.first {
        o.dot(a, 4.5, if tool == Tool::Measure { MARK } else { red });
    }
    if let (Some(h), true) = (&cloud.hover, tool != Tool::Navigate) {
        if let Some(at) = o.at(h.pos) {
            o.ring(at, 7.0, 1.8, MARK);
            o.painter.circle(at, 1.8, MARK, stroke(1.0, SHADE));
        }
    }
    if let Some(at) = cloud.pivot.and_then(|p| o.at(p)) {
        o.painter.circle(at, 3.0, Color32::WHITE, stroke(1.0, LABEL));
        o.painter.circle_stroke(at, 10.0, stroke(1.2, Color32::from_white_alpha(130)));
    }
    if let Some((place, start)) = cloud.pulse {
        let t = start.elapsed().as_secs_f32() / PULSE.as_secs_f32();
        if let (Some(at), true) = (o.at(place), t < 1.0) {
            o.painter.circle_stroke(at, 6.0 + t * 24.0, stroke(2.0, MARK.gamma_multiply(1.0 - t)));
            o.painter.ctx().request_repaint();
        }
    }
    if let Some(c) = &cloud.click {
        // the point is still being read
        let at = o.point(c.pixel);
        let turn = o.painter.ctx().input(|i| i.time) as f32 * 7.0;
        let arc: Vec<Pos2> = (0..14).map(|i| turn + i as f32 * 0.28).map(|a| at + vec2(a.cos(), a.sin()) * 12.0).collect();
        o.painter.add(Shape::line(arc, stroke(2.2, MARK)));
        o.painter.ctx().request_repaint();
    }
}

/// Size of floating controls, as they were in the last picture.
fn floating_size(ui: &Ui, name: &str) -> egui::Vec2 {
    ui.data(|d| d.get_temp(ui.id().with(("floating", name)))).unwrap_or(vec2(40.0, 40.0))
}

/// A frame that floats over the points. Clicks on it don't reach the cloud below.
fn floating<R>(ui: &mut Ui, p: &Palette, name: &str, at: Pos2, corner: Align2, add: impl FnOnce(&mut Ui) -> R) -> R {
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

fn controls(ui: &mut Ui, shell: &mut Shell, cloud: &mut Cloud, rect: Rect) {
    let p = shell.p;
    let unit = cloud.unit();
    let inner = rect.shrink(12.0);

    floating(ui, &p, "views", inner.left_top(), Align2::LEFT_TOP, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let mut button = |text: &str, tip: &str| {
                widgets::Button::new(text).kind(Kind::Ghost).show(ui, &p).on_hover_text(tip).clicked()
            };
            if button("Fit", "Show the whole cloud (F)") {
                cloud.fit();
            }
            if button("Plan", "From above, north is up (1)") {
                cloud.look(Preset::Plan);
            }
            if button("Front", "From the south (2)") {
                cloud.look(Preset::Front);
            }
            if button("Side", "From the east (3)") {
                cloud.look(Preset::Side);
            }
            let r = widgets::icon_button(ui, &p, Icon::Cube, 28.0, cloud.camera.parallel, "Parallel view: the same scale everywhere (O)");
            if r.clicked() {
                toggle_parallel(cloud);
            }
        });
    });

    if shell.tool != Tool::Navigate {
        let text = match (shell.tool, cloud.first.is_some()) {
            (Tool::Inspect, _) => "Click a point to see its values",
            (Tool::Pin, _) => "Click the place of the finding",
            (Tool::Measure, false) => "Click the first point",
            (Tool::Measure, true) => "Click the second point",
            (Tool::Profile, false) => "Click where the profile starts",
            (Tool::Profile, true) => "Click where the profile ends",
            (Tool::Box, false) => "Click where the damaged section starts",
            (Tool::Box, true) => "Click where the section ends",
            (Tool::Navigate, _) => "",
        };
        // beside the views if there is room, otherwise below them
        let (at, corner) = if inner.width() > 720.0 { (inner.center_top(), Align2::CENTER_TOP) } else { (inner.left_top() + vec2(0.0, 44.0), Align2::LEFT_TOP) };
        floating(ui, &p, "hint", at, corner, |ui| {
            ui.horizontal(|ui| {
                ui.add_space(6.0);
                ui.set_min_height(28.0);
                ui.label(egui::RichText::new(text).font(regular(12.8)).color(p.text));
                widgets::key_cap(ui, &p, "Esc");
                ui.add_space(4.0);
            });
        });
    }

    // between the views at the top and the scale at the bottom, smaller if the view is low
    let button = ((inner.height() - 2.0 * 48.0 - 45.0) / 8.0).clamp(24.0, 36.0).floor();
    let height = floating_size(ui, "tools").y;
    let top = (inner.center().y + 3.0 - height * 0.5).max(inner.top() + 46.0);
    floating(ui, &p, "tools", pos2(inner.left(), top), Align2::LEFT_TOP, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        let tools: [&[(Tool, Icon, &str)]; 3] = [
            &[(Tool::Navigate, Icon::Orbit, "Navigate (V)")],
            &[
                (Tool::Inspect, Icon::Point, "Values of a point (P)"),
                (Tool::Measure, Icon::Ruler, "Measure a distance (D)"),
                (Tool::Profile, Icon::Profile, "Profile between two points (H)"),
            ],
            &[(Tool::Pin, Icon::Pin, "Add a point finding (A)"), (Tool::Box, Icon::BoxAdd, "Add a box finding (B)")],
        ];
        let line = |ui: &mut Ui| {
            let (r, _) = ui.allocate_exact_size(vec2(button, 5.0), Sense::hover());
            ui.painter().hline(r.left() + 7.0..=r.right() - 7.0, r.center().y, stroke(1.0, p.border));
        };
        for group in tools {
            for (tool, icon, tip) in group {
                if widgets::icon_button(ui, &p, *icon, button, shell.tool == *tool, tip).clicked() {
                    choose_tool(shell, cloud, *tool);
                }
            }
            line(ui);
        }
        if widgets::icon_button(ui, &p, Icon::Clip, button, cloud.clip.on, "Clipping box (C)").clicked() {
            toggle_clip(shell, cloud);
        }
        if widgets::icon_button(ui, &p, Icon::Slice, button, cloud.slice.on, "Height slice (Z)").clicked() {
            toggle_slice(cloud);
        }
    });

    // zoom and north, at the bottom right
    let compass = Rect::from_center_size(inner.right_bottom() - vec2(20.0, 20.0), vec2(40.0, 40.0));
    let r = ui.interact(compass, ui.id().with("compass"), Sense::click());
    widgets::compass(ui.painter(), &p, compass.center(), cloud.camera.pose.yaw, r.hovered());
    if r.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Turn north up. Click again for the view from above.").clicked() {
        let turned = (cloud.camera.pose.yaw + std::f64::consts::FRAC_PI_2).sin().abs() > 1e-3;
        if turned {
            cloud.camera.north_up();
        } else {
            cloud.look(Preset::Plan);
        }
    }
    floating(ui, &p, "zoom", inner.right_bottom() - vec2(0.0, 50.0), Align2::RIGHT_BOTTOM, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        if widgets::icon_button(ui, &p, Icon::Plus, 32.0, false, "Closer").clicked() {
            cloud.camera.zoom_step(1.6);
        }
        if widgets::icon_button(ui, &p, Icon::Minus, 32.0, false, "Farther").clicked() {
            cloud.camera.zoom_step(1.0 / 1.6);
        }
        if widgets::icon_button(ui, &p, Icon::Fit, 32.0, false, "Whole cloud (F)").clicked() {
            cloud.fit();
        }
    });

    if cloud.slice.on {
        let top = inner.right_top();
        slice_control(ui, &p, cloud, top, (inner.height() - 190.0).clamp(150.0, 420.0));
    }

    let upp = cloud.camera.metres_per_point(rect.height() as f64);
    // beside the tools if they reach down to it
    let left = if top + height > inner.bottom() - 42.0 { inner.left() + floating_size(ui, "tools").x + 8.0 } else { inner.left() };
    let end = widgets::scale_bar(ui.painter(), &p, pos2(left, inner.bottom()), upp, cloud.camera.parallel && cloud.camera.is_plan(), unit);
    legend(ui.painter(), &p, cloud, pos2(end + 8.0, inner.bottom()));
}

fn slice_control(ui: &mut Ui, p: &Palette, cloud: &mut Cloud, at: Pos2, height: f32) {
    let scale = cloud.heights();
    let all = scale.ends;
    let span = (scale.shown.1 - scale.shown.0).max(1e-3);
    let unit = cloud.unit();
    let counts = cloud.spread.as_ref().map(|s| s.heights.clone()).unwrap_or_default();
    let s = &mut cloud.slice;
    let mut close = false;
    floating(ui, p, "slice", at, Align2::RIGHT_TOP, |ui| {
        ui.spacing_mut().item_spacing.y = 5.0;
        ui.set_width(96.0);
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            let title = egui::Label::new(egui::RichText::new("Height").font(medium(12.0)).color(p.text_2)).selectable(false);
            ui.add(title).on_hover_text("Drag the ends of the slice, or the part between them to move it.\nDouble-click for all heights.");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                close = widgets::row_icon(ui, p, Icon::Close, Kind::Ghost, "Show all heights (Z)").clicked();
            });
        });
        let speed = span / 600.0;
        let digits = if span < 20.0 { 2 } else { 1 };
        widgets::number(ui, &mut s.high, s.low..=all.1, speed, digits, unit, 96.0);
        let (place, _) = ui.allocate_exact_size(vec2(96.0, height - 110.0), Sense::hover());
        let r = widgets::height_slider(ui, p, place.shrink2(vec2(6.0, 0.0)), &mut s.low, &mut s.high, scale, &counts);
        if r.double_clicked() {
            (s.low, s.high) = all;
        }
        widgets::number(ui, &mut s.low, all.0..=s.high, speed, digits, unit, 96.0);
    });
    if close {
        s.on = false;
    }
}

/// What the colours mean.
pub fn legend(painter: &egui::Painter, p: &Palette, cloud: &Cloud, left_bottom: Pos2) {
    let c = &cloud.colours;
    let frame = |w: f32| {
        let r = Rect::from_min_max(left_bottom - vec2(0.0, 36.0), left_bottom + vec2(w, 0.0));
        painter.rect(r, 10.0, p.glass, stroke(1.0, p.border), StrokeKind::Inside);
        r
    };
    match c.mode {
        Mode::Elevation | Mode::Intensity => {
            let r = frame(224.0);
            let bar = Rect::from_min_size(r.left_bottom() + vec2(12.0, -13.0), vec2(200.0, 5.0));
            for i in 0..100 {
                let x = bar.left() + i as f32 * 2.0;
                painter.rect_filled(Rect::from_min_size(pos2(x, bar.top()), vec2(2.05, 5.0)), 0.0, c.ramp.at(i as f32 / 99.0));
            }
            let (lo, hi, unit) = if c.mode == Mode::Elevation {
                (c.elevation.0, c.elevation.1, format!(" {}", cloud.unit()))
            } else {
                let ((lo, hi), d) = (c.intensity, cloud.source.intensity_scale());
                (lo * d.0 + d.1, hi * d.0 + d.1, String::new())
            };
            let digits = widgets::digits_for((hi - lo) / 200.0).min(3);
            let y = r.top() + 12.0;
            painter.text(pos2(bar.left(), y), Align2::LEFT_CENTER, format!("{lo:.digits$}{unit}"), regular(11.6), p.text);
            painter.text(pos2(bar.right(), y), Align2::RIGHT_CENTER, format!("{hi:.digits$}{unit}"), regular(11.6), p.text);
        }
        Mode::Returns => {
            let texts: Vec<_> = RETURNS.iter().map(|(n, _)| painter.layout_no_wrap(n.to_string(), regular(11.8), p.text)).collect();
            let r = frame(texts.iter().map(|t| t.size().x + 26.0).sum::<f32>() + 14.0);
            let mut x = r.left() + 14.0;
            for (t, (_, colour)) in texts.into_iter().zip(RETURNS) {
                painter.circle_filled(pos2(x + 4.0, r.center().y), 4.5, colour);
                let w = t.size();
                painter.galley(pos2(x + 13.0, r.center().y - w.y * 0.5), t, p.text);
                x += w.x + 26.0;
            }
        }
        Mode::Rgb | Mode::Class => {}
    }
}

pub fn choose_tool(shell: &mut Shell, cloud: &mut Cloud, tool: Tool) {
    // the same button again goes back to moving around
    shell.tool = if shell.tool == tool { Tool::Navigate } else { tool };
    cloud.first = None;
    cloud.click = None;
}

pub fn toggle_parallel(cloud: &mut Cloud) {
    cloud.camera.parallel = !cloud.camera.parallel;
}

pub fn toggle_clip(shell: &mut Shell, cloud: &mut Cloud) {
    cloud.clip.on = !cloud.clip.on;
    if cloud.clip.on {
        shell.show(Tab::Tools);
    }
}

pub fn toggle_slice(cloud: &mut Cloud) {
    cloud.slice.on = !cloud.slice.on;
}

#[cfg(test)]
mod tests {
    use super::*;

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
