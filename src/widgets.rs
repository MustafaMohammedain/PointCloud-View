//! The controls of the window, drawn in one style.

use std::hash::Hash;
use std::ops::RangeInclusive;

use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, CornerRadius, CursorIcon, Layout, Margin, Pos2, Rect, Response, Sense, Shape,
    Stroke, StrokeKind, Ui, Vec2,
};

use crate::icons::{self, Icon};
use crate::theme::{medium, regular, stroke, Palette};

/// Height of the controls in rows.
pub const CONTROL: f32 = 28.0;

#[derive(Copy, Clone, PartialEq)]
pub enum Kind {
    Normal,
    Primary,
    Ghost,
    /// A ghost that turns red under the cursor.
    Danger,
}

/// Where a control is switched off, egui mixes its colours with the background.
fn button_colours(p: &Palette, kind: Kind, response: &Response, enabled: bool) -> (Color32, Color32) {
    let over = response.hovered() && enabled;
    match kind {
        Kind::Normal => (if over { p.raised_2 } else { p.raised }, p.text),
        Kind::Primary => (if over { p.red_hover } else { p.red }, Color32::WHITE),
        Kind::Ghost => (if over { p.hover } else { Color32::TRANSPARENT }, if over { p.text } else { p.muted }),
        Kind::Danger if over => p.negative,
        Kind::Danger => (Color32::TRANSPARENT, p.muted),
    }
}

fn focus_ring(ui: &Ui, p: &Palette, r: &Response, radius: f32) {
    if r.has_focus() {
        ui.painter().rect_stroke(r.rect.expand(2.0), radius + 2.0, stroke(1.5, p.accent), StrokeKind::Outside);
    }
}

pub struct Button<'a> {
    pub text: &'a str,
    pub icon: Option<Icon>,
    pub kind: Kind,
    pub height: f32,
    pub width: Option<f32>,
}

impl<'a> Button<'a> {
    pub fn new(text: &'a str) -> Self {
        Self { text, icon: None, kind: Kind::Normal, height: CONTROL, width: None }
    }
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }
    pub fn kind(mut self, kind: Kind) -> Self {
        self.kind = kind;
        self
    }
    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    fn sizes(&self) -> (f32, f32) {
        if self.height > 30.0 { (13.0, 14.0) } else { (12.3, 10.0) }
    }

    /// Width that the text and the icon need.
    fn wanted_width(&self, ui: &Ui) -> f32 {
        let (size, pad) = self.sizes();
        let text = if self.text.is_empty() { 0.0 } else { ui.painter().layout_no_wrap(self.text.to_string(), medium(size), Color32::PLACEHOLDER).size().x };
        text + self.icon.map_or(0.0, |_| 16.0 + 7.0) + 2.0 * pad
    }

    pub fn show(self, ui: &mut Ui, p: &Palette) -> Response {
        self.paint(ui, p, false)
    }

    /// With the text at the left, for a sign at the right.
    fn show_left(self, ui: &mut Ui, p: &Palette) -> Response {
        self.paint(ui, p, true)
    }

    fn paint(self, ui: &mut Ui, p: &Palette, left: bool) -> Response {
        let (size, pad) = self.sizes();
        let text = ui.painter().layout_no_wrap(self.text.to_string(), medium(size), Color32::PLACEHOLDER);
        let icon = self.icon.map_or(0.0, |_| 16.0 + 7.0);
        let width = self.width.unwrap_or(text.size().x + icon + 2.0 * pad);
        let (rect, response) = ui.allocate_exact_size(vec2(width, self.height), Sense::click());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), self.text));
        if ui.is_rect_visible(rect) {
            let (fill, colour) = button_colours(p, self.kind, &response, ui.is_enabled());
            let radius = if self.height > 30.0 { 10.0 } else { 9.0 };
            ui.painter().rect_filled(rect, radius, fill);
            let x = if left { rect.left() + pad } else { rect.center().x - (text.size().x + icon) * 0.5 };
            if let Some(i) = self.icon {
                icons::paint(ui.painter(), i, pos2(x + 8.0, rect.center().y), 16.0, colour);
            }
            let at = pos2(x + icon, rect.center().y - text.size().y * 0.5);
            ui.painter().galley(at, text, colour);
            focus_ring(ui, p, &response, radius);
        }
        response.on_hover_cursor(CursorIcon::PointingHand)
    }
}

/// A square button with only an icon. `on` marks it as active.
pub fn icon_button(ui: &mut Ui, p: &Palette, icon: Icon, size: f32, on: bool, tip: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, ui.is_enabled(), on, tip));
    if ui.is_rect_visible(rect) {
        let (mut fill, mut colour) = button_colours(p, Kind::Ghost, &response, ui.is_enabled());
        if on {
            (fill, colour) = (p.seg_on, p.text);
        }
        ui.painter().rect_filled(rect, size * 0.29, fill);
        icons::paint(ui.painter(), icon, rect.center(), (size * 0.52).round(), colour);
        focus_ring(ui, p, &response, size * 0.29);
    }
    response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip)
}

/// A small icon for actions inside a row.
pub fn row_icon(ui: &mut Ui, p: &Palette, icon: Icon, kind: Kind, tip: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), tip));
    let (fill, colour) = button_colours(p, kind, &response, ui.is_enabled());
    ui.painter().rect_filled(rect, 8.0, fill);
    icons::paint(ui.painter(), icon, rect.center(), 15.0, colour);
    focus_ring(ui, p, &response, 8.0);
    response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip)
}

/// One of several choices, side by side. `width` of 0 fits the texts, otherwise the choices share it.
pub fn segments<T: PartialEq + Copy>(ui: &mut Ui, p: &Palette, value: &mut T, choices: &[(T, &str)], width: f32) -> bool {
    let small = 3.0;
    let texts: Vec<_> =
        choices.iter().map(|(_, t)| ui.painter().layout_no_wrap(t.to_string(), medium(12.0), Color32::PLACEHOLDER)).collect();
    let own: Vec<f32> = texts.iter().map(|t| t.size().x + 20.0).collect();
    let sum: f32 = own.iter().sum();
    let extra = if width > 0.0 { (width - 2.0 * small - sum) / choices.len() as f32 } else { 0.0 };
    let total = sum + extra * choices.len() as f32 + 2.0 * small;
    let (rect, _) = ui.allocate_exact_size(vec2(total, 30.0), Sense::hover());
    ui.painter().rect_filled(rect, 10.0, p.raised);
    let mut x = rect.left() + small;
    let mut changed = false;
    for (((choice, name), text), own) in choices.iter().zip(texts).zip(own) {
        let part = Rect::from_min_size(pos2(x, rect.top() + small), vec2(own + extra, 24.0));
        x += own + extra;
        let on = *value == *choice;
        let r = ui.interact(part, ui.id().with(("segment", *name, rect.left() as i32, rect.top() as i32)), Sense::click());
        r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, on, *name));
        if on {
            ui.painter().rect_filled(part, 8.0, p.seg_on);
        }
        let colour = if on || r.hovered() { p.text } else { p.muted };
        ui.painter().galley(part.center() - text.size() * 0.5, text, colour);
        if r.on_hover_cursor(CursorIcon::PointingHand).clicked() && !on {
            *value = *choice;
            changed = true;
        }
    }
    changed
}

/// One of many choices, in as many lines as they need.
pub fn chips<T: PartialEq + Copy>(ui: &mut Ui, p: &Palette, value: &mut T, choices: &[(T, &str)]) -> bool {
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(5.0, 5.0);
        for (choice, name) in choices {
            let on = *value == *choice;
            let text = ui.painter().layout_no_wrap(name.to_string(), medium(12.0), Color32::PLACEHOLDER);
            let (rect, r) = ui.allocate_exact_size(vec2(text.size().x + 20.0, 27.0), Sense::click());
            r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, on, *name));
            let (fill, colour) = if on { (p.accent, p.on_accent) } else { (if r.hovered() { p.raised_2 } else { p.raised }, p.text_2) };
            ui.painter().rect_filled(rect, 9.0, fill);
            ui.painter().galley(rect.center() - text.size() * 0.5, text, colour);
            focus_ring(ui, p, &r, 9.0);
            if r.on_hover_cursor(CursorIcon::PointingHand).clicked() && !on {
                *value = *choice;
                changed = true;
            }
        }
    });
    changed
}

/// A button that opens a list. Returns the entry that was chosen.
pub fn menu(ui: &mut Ui, p: &Palette, button: Button, tip: &str, entries: &[(Icon, &str, &str)]) -> Option<usize> {
    let id = ui.id().with(("menu", button.text));
    let (kind, height) = (button.kind, button.height);
    let wide = Button { width: Some(button.wanted_width(ui) + 16.0), ..button };
    let open = ui.memory(|m| m.is_popup_open(id));
    let r = wide.show_left(ui, p);
    let colour = button_colours(p, kind, &r, ui.is_enabled()).1;
    icons::paint(ui.painter(), Icon::Down, pos2(r.rect.right() - if height > 30.0 { 17.0 } else { 14.0 }, r.rect.center().y + 0.5), 13.0, colour);
    let r = if open { r } else { r.on_hover_text(tip) };
    if r.clicked() {
        ui.memory_mut(|m| m.toggle_popup(id));
    }
    let mut chosen = None;
    egui::popup_below_widget(ui, id, &r, egui::PopupCloseBehavior::CloseOnClick, |ui| {
        ui.set_min_width(248.0);
        ui.spacing_mut().item_spacing.y = 1.0;
        for (i, (icon, name, small)) in entries.iter().enumerate() {
            if menu_entry(ui, p, *icon, name, small) {
                chosen = Some(i);
            }
        }
    });
    chosen
}

/// One line of a menu, with something in small print at its right.
pub fn menu_entry(ui: &mut Ui, p: &Palette, icon: Icon, name: &str, small: &str) -> bool {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name));
    if r.hovered() || r.has_focus() {
        ui.painter().rect_filled(rect, 8.0, p.hover);
    }
    icons::paint(ui.painter(), icon, pos2(rect.left() + 17.0, rect.center().y), 16.0, p.muted);
    let mut job = egui::text::LayoutJob::simple_singleline(name.to_string(), regular(12.8), p.text);
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 44.0);
    let text = ui.fonts(|f| f.layout_job(job));
    ui.painter().galley(pos2(rect.left() + 34.0, rect.center().y - text.size().y * 0.5), text, p.text);
    ui.painter().text(pos2(rect.right() - 9.0, rect.center().y), Align2::RIGHT_CENTER, small, regular(11.4), p.faint);
    r.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

/// A heading that folds away what belongs to it.
pub fn fold(ui: &mut Ui, p: &Palette, title: &str, open: &mut bool) {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::CollapsingHeader, true, *open, title));
    if r.hovered() {
        ui.painter().rect_filled(rect, 0.0, p.hover);
    }
    ui.painter().text(pos2(rect.left() + 18.0, rect.center().y + 1.0), Align2::LEFT_CENTER, title, medium(14.0), p.text);
    icons::paint(ui.painter(), if *open { Icon::Down } else { Icon::Right }, pos2(rect.right() - 24.0, rect.center().y + 1.0), 16.0, p.muted);
    focus_ring(ui, p, &r, 4.0);
    if r.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        *open = !*open;
    }
}

/// A choice with an icon above its name.
pub fn tile(ui: &mut Ui, p: &Palette, size: Vec2, icon: Icon, name: &str, on: bool) -> Response {
    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, on, name));
    let (fill, colour) = if on { (p.accent, p.on_accent) } else { (if r.hovered() { p.raised_2 } else { p.raised }, p.text_2) };
    ui.painter().rect_filled(rect, 9.0, fill);
    icons::paint(ui.painter(), icon, rect.center() - vec2(0.0, 8.0), 17.0, colour);
    ui.painter().text(rect.center() + vec2(0.0, 13.0), Align2::CENTER_CENTER, name, medium(11.0), colour);
    focus_ring(ui, p, &r, 9.0);
    r.on_hover_cursor(CursorIcon::PointingHand)
}

/// A picture of a colour ramp with its name, to choose it.
pub fn ramp_tile(ui: &mut Ui, p: &Palette, size: Vec2, colour: impl Fn(f32) -> Color32, name: &str, on: bool) -> Response {
    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, on, name));
    if !ui.is_rect_visible(rect) {
        return r;
    }
    let bar = Rect::from_min_max(rect.min + vec2(3.0, 3.0), pos2(rect.right() - 3.0, rect.bottom() - 17.0));
    ramp_bar(ui.painter(), bar, colour);
    round_corners(ui.painter(), bar, 5.0, p.card, Stroke::NONE);
    if on {
        ui.painter().rect_stroke(bar.expand(2.5), 7.0, stroke(1.8, p.accent), StrokeKind::Inside);
    } else if r.hovered() {
        ui.painter().rect_stroke(bar.expand(2.5), 7.0, stroke(1.2, p.control), StrokeKind::Inside);
    }
    let (font, colour) = if on { (medium(11.0), p.text) } else { (regular(11.0), p.muted) };
    ui.painter().text(pos2(rect.center().x, rect.bottom() - 7.5), Align2::CENTER_CENTER, name, font, colour);
    r.on_hover_cursor(CursorIcon::PointingHand)
}

/// The colours of a ramp from left to right, in one smooth strip.
pub fn ramp_bar(painter: &egui::Painter, rect: Rect, colour: impl Fn(f32) -> Color32) {
    const PARTS: u32 = 64;
    let mut mesh = egui::Mesh::default();
    for i in 0..=PARTS {
        let t = i as f32 / PARTS as f32;
        let x = rect.left() + rect.width() * t;
        mesh.colored_vertex(pos2(x, rect.top()), colour(t));
        mesh.colored_vertex(pos2(x, rect.bottom()), colour(t));
        if i > 0 {
            let k = i * 2;
            mesh.add_triangle(k - 2, k - 1, k);
            mesh.add_triangle(k - 1, k, k + 1);
        }
    }
    painter.add(Shape::mesh(mesh));
}

pub fn switch(ui: &mut Ui, p: &Palette, on: &mut bool, name: &str) -> Response {
    let (rect, mut response) = ui.allocate_exact_size(vec2(34.0, 20.0), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *on, name));
    let t = ui.ctx().animate_bool_responsive(response.id, *on);
    let (off, active) = (p.control, p.accent);
    ui.painter().rect_filled(rect, 10.0, off.lerp_to_gamma(active, t));
    let knob = Color32::WHITE.lerp_to_gamma(p.on_accent, t);
    ui.painter().circle_filled(pos2(rect.left() + 10.0 + 14.0 * t, rect.center().y), 7.0, knob);
    focus_ring(ui, p, &response, 10.0);
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// Heading of a group of rows, with room for actions at the right.
pub fn heading(ui: &mut Ui, p: &Palette, title: &str, right: impl FnOnce(&mut Ui)) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    ui.painter().text(pos2(rect.left() + 18.0, rect.center().y + 2.0), Align2::LEFT_CENTER, title, medium(14.0), p.text);
    let place = Rect::from_min_max(pos2(rect.left() + 120.0, rect.top() + 4.0), pos2(rect.right() - 12.0, rect.bottom()));
    // a child of its own, so that it doesn't move what follows
    right(&mut ui.new_child(egui::UiBuilder::new().max_rect(place).layout(Layout::right_to_left(Align::Center))));
}

fn hairline(ui: &Ui, p: &Palette, y: f32) {
    let r = ui.max_rect();
    ui.painter().hline(r.left()..=r.right(), y, stroke(1.0, p.rule));
}

/// The end of a group of rows.
pub fn divider(ui: &mut Ui, p: &Palette) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 9.0), Sense::hover());
    ui.painter().hline(rect.left()..=rect.right(), rect.bottom() - 0.5, stroke(1.0, p.border));
}

/// A ruled row: text on the left, a control on the right.
pub fn row<R>(ui: &mut Ui, p: &Palette, label: &str, small: &str, control: impl FnOnce(&mut Ui) -> R) -> R {
    hairline(ui, p, ui.cursor().top());
    egui::Frame::NONE
        .inner_margin(Margin { left: 18, right: 14, top: 5, bottom: 5 })
        .show(ui, |ui| {
            let size = vec2(ui.available_width(), 30.0);
            ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
                ui.set_min_size(size);
                let r = control(ui);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        let lines = if small.is_empty() { 1.0f32 } else { 2.0 };
                        ui.add_space(((30.0 - 16.5 * lines) * 0.5).max(0.0));
                        ui.add(egui::Label::new(egui::RichText::new(label).font(regular(12.8)).color(p.text_2)).truncate());
                        if !small.is_empty() {
                            ui.add(egui::Label::new(egui::RichText::new(small).font(regular(11.2)).color(p.faint)).wrap());
                        }
                    });
                });
                r
            })
            .inner
        })
        .inner
}

/// A row that is all control.
pub fn wide_row<R>(ui: &mut Ui, p: &Palette, add: impl FnOnce(&mut Ui) -> R) -> R {
    hairline(ui, p, ui.cursor().top());
    egui::Frame::NONE
        .inner_margin(Margin { left: 18, right: 14, top: 8, bottom: 9 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// A row with a name and a value that can be read and copied, but not changed.
pub fn fact(ui: &mut Ui, p: &Palette, label: &str, value: &str) {
    row(ui, p, label, "", |ui| {
        ui.add(egui::Label::new(egui::RichText::new(value).font(regular(12.8)).color(p.text)).selectable(true).truncate());
    });
}

pub fn note(ui: &mut Ui, p: &Palette, text: &str, warning: bool) {
    egui::Frame::NONE.inner_margin(Margin { left: 18, right: 14, top: 3, bottom: 7 }).show(ui, |ui| {
        let colour = if warning { p.warning.1 } else { p.faint };
        ui.add(egui::Label::new(egui::RichText::new(text).font(regular(11.8)).color(colour)).wrap());
    });
}

pub fn key_cap(ui: &mut Ui, p: &Palette, key: &str) {
    let t = ui.painter().layout_no_wrap(key.to_string(), medium(11.0), p.text_2);
    let (rect, _) = ui.allocate_exact_size(vec2((t.size().x + 10.0).max(22.0), 20.0), Sense::hover());
    ui.painter().rect_filled(rect, 6.0, p.press);
    ui.painter().galley(rect.center() - t.size() * 0.5, t, p.text_2);
}

/// Progress from 0 to 1, or a moving part if it is not known.
pub fn progress(ui: &mut Ui, p: &Palette, share: Option<f32>, width: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 6.0), Sense::hover());
    ui.painter().rect_filled(rect, 3.0, p.track);
    let part = match share {
        Some(s) => Rect::from_min_size(rect.min, vec2((rect.width() * s.clamp(0.0, 1.0)).max(6.0), 6.0)),
        None => {
            let t = (ui.input(|i| i.time) * 0.6).fract() as f32;
            let left = rect.left() + rect.width() * (t * 1.3 - 0.3);
            Rect::from_min_size(pos2(left, rect.top()), vec2(rect.width() * 0.3, 6.0)).intersect(rect)
        }
    };
    ui.painter().rect_filled(part, 3.0, p.red);
}

const KNOB: f32 = 7.0;

fn track(ui: &Ui, p: &Palette, rect: Rect, from: f32, to: f32) {
    let y = rect.center().y;
    let bar = |a: f32, b: f32, c: Color32| ui.painter().rect_filled(Rect::from_min_max(pos2(a, y - 2.0), pos2(b, y + 2.0)), 2.0, c);
    bar(rect.left(), rect.right(), p.track);
    bar(from, to, p.control);
}

fn knob(ui: &Ui, p: &Palette, at: Pos2, active: bool) {
    if active {
        ui.painter().circle_filled(at, KNOB + 4.0, p.press);
    }
    ui.painter().circle_filled(at, KNOB, p.accent);
}

/// A slider. With `log`, equal steps are equal factors.
pub fn slider(ui: &mut Ui, p: &Palette, value: &mut f64, range: RangeInclusive<f64>, log: bool, width: f32, name: &str) -> Response {
    let (lo, hi) = (*range.start(), *range.end());
    let (rect, mut response) = ui.allocate_exact_size(vec2(width, 22.0), Sense::click_and_drag());
    let line = rect.shrink2(vec2(KNOB, 0.0));
    let share = |v: f64| if log { (v / lo).ln() / (hi / lo).ln() } else { (v - lo) / (hi - lo) }.clamp(0.0, 1.0);
    let at = |t: f64| if log { lo * (hi / lo).powf(t) } else { lo + (hi - lo) * t };
    if let Some(pos) = response.interact_pointer_pos() {
        let t = ((pos.x - line.left()) / line.width()).clamp(0.0, 1.0) as f64;
        *value = at(t);
        response.mark_changed();
    }
    if response.has_focus() {
        let step = ui.input(|i| i.num_presses(egui::Key::ArrowRight) as f64 - i.num_presses(egui::Key::ArrowLeft) as f64);
        if step != 0.0 {
            *value = at((share(*value) + step * 0.02).clamp(0.0, 1.0));
            response.mark_changed();
        }
    }
    response.widget_info(|| egui::WidgetInfo::slider(ui.is_enabled(), *value, name));
    let x = line.left() + line.width() * share(*value) as f32;
    track(ui, p, rect, rect.left(), x);
    knob(ui, p, pos2(x, rect.center().y), response.hovered() || response.dragged() || response.has_focus());
    response
}

/// Which part of a slider with two ends is being dragged.
#[derive(Copy, Clone, PartialEq)]
enum Grip {
    Low,
    High,
    Both,
}

/// The part of a scale that a slider shows, and what its ends stand for: a few points far away don't make the slider
/// coarse, and at the end of the line they are included.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Scale {
    pub shown: (f64, f64),
    pub ends: (f64, f64),
}

impl Scale {
    pub fn new(shown: (f64, f64), ends: (f64, f64)) -> Self {
        let shown = (shown.0.max(ends.0), shown.1.min(ends.1));
        Self { shown: if shown.1 > shown.0 { shown } else { (ends.0, ends.1.max(ends.0 + 1e-6)) }, ends }
    }

    fn span(&self) -> f64 {
        (self.shown.1 - self.shown.0).max(1e-12)
    }

    fn share(&self, v: f64) -> f64 {
        ((v - self.shown.0) / self.span()).clamp(0.0, 1.0)
    }

    fn at(&self, t: f64) -> f64 {
        if t <= 0.0 { self.ends.0 } else if t >= 1.0 { self.ends.1 } else { self.shown.0 + t * self.span() }
    }
}

/// A drag of a range: what is held, where on the line it was taken, and where the ends were then.
#[derive(Copy, Clone)]
struct Drag {
    grip: Grip,
    from: f64,
    ends: (f64, f64),
}

impl Drag {
    /// Takes the range (a, b) at t, on the way to `now`. Between the ends all of it is moved, unless that leaves no
    /// room to do so. Where both ends meet, the way tells which one is meant.
    fn start(t: f64, now: f64, (a, b): (f64, f64), reach: f64) -> Self {
        let near_a = if b - a < reach && now != t { now < t } else { (t - a).abs() < (t - b).abs() || t < a };
        let grip = if t > a + reach && t < b - reach && b - a < 0.98 {
            Grip::Both
        } else if near_a {
            Grip::Low
        } else {
            Grip::High
        };
        // an end that is taken from farther away comes to the pointer
        let ends = match grip {
            Grip::Low if (t - a).abs() > reach => (t, b),
            Grip::High if (t - b).abs() > reach => (a, t),
            _ => (a, b),
        };
        Self { grip, from: t, ends }
    }

    fn at(&self, t: f64) -> (f64, f64) {
        let ((a, b), d) = (self.ends, t - self.from);
        match self.grip {
            Grip::Low => ((a + d).clamp(0.0, b), b),
            Grip::High => (a, (b + d).clamp(a, 1.0)),
            Grip::Both => {
                let d = d.clamp(-a, 1.0 - b);
                (a + d, b + d)
            }
        }
    }
}

/// Moves the ends of a range by dragging along a line. `share` tells where on the line a place is.
fn drag_range(ui: &Ui, r: &Response, share: impl Fn(Pos2) -> f64, lo: &mut f64, hi: &mut f64, scale: Scale, reach: f64) -> bool {
    let id = r.id.with("drag");
    let Some(now) = r.interact_pointer_pos() else { return false };
    let ends = (scale.share(*lo), scale.share(*hi));
    let drag = if r.drag_started() || r.clicked() {
        // a fast pointer has already left the end that it took
        let from = ui.input(|i| i.pointer.press_origin()).unwrap_or(now);
        let drag = Drag::start(share(from).clamp(0.0, 1.0), share(now), ends, reach);
        ui.data_mut(|d| d.insert_temp(id, drag));
        drag
    } else if r.dragged() {
        let Some(drag) = ui.data(|d| d.get_temp::<Drag>(id)) else { return false };
        drag
    } else {
        return false;
    };
    let (a, b) = drag.at(share(now).clamp(0.0, 1.0));
    // the end that stays where it is keeps its exact value
    let old = (*lo, *hi);
    if drag.grip != Grip::High {
        *lo = scale.at(a);
    }
    if drag.grip != Grip::Low {
        *hi = scale.at(b);
    }
    old != (*lo, *hi)
}

pub fn range_slider(ui: &mut Ui, p: &Palette, lo: &mut f64, hi: &mut f64, scale: Scale, width: f32) -> Response {
    let (rect, mut response) = ui.allocate_exact_size(vec2(width, 22.0), Sense::click_and_drag());
    let line = rect.shrink2(vec2(KNOB, 0.0));
    let share = |q: Pos2| ((q.x - line.left()) / line.width()) as f64;
    if drag_range(ui, &response, share, lo, hi, scale, ((KNOB + 1.0) / line.width()) as f64) {
        response.mark_changed();
    }
    let x = |v: f64| line.left() + line.width() * scale.share(v) as f32;
    track(ui, p, rect, x(*lo), x(*hi));
    let active = response.hovered() || response.dragged();
    knob(ui, p, pos2(x(*lo), rect.center().y), active);
    knob(ui, p, pos2(x(*hi), rect.center().y), active);
    response
}

/// Upright slider with two handles and a histogram behind it, for the height slice.
pub fn height_slider(ui: &mut Ui, p: &Palette, rect: Rect, lo: &mut f64, hi: &mut f64, scale: Scale, counts: &[f32]) -> Response {
    let mut response = ui.interact(rect, ui.id().with("height slider"), Sense::click_and_drag());
    let line = rect.shrink2(vec2(0.0, 9.0));
    let share = |q: Pos2| ((line.bottom() - q.y) / line.height()) as f64;
    if drag_range(ui, &response, share, lo, hi, scale, (8.0 / line.height()) as f64) {
        response.mark_changed();
    }
    let y = |v: f64| line.bottom() - line.height() * scale.share(v) as f32;
    let (top, bottom) = (y(*hi), y(*lo));
    let painter = ui.painter();
    let step = line.height() / counts.len().max(1) as f32;
    for (i, c) in counts.iter().enumerate() {
        let b = line.bottom() - i as f32 * step;
        let middle = b - step * 0.5;
        let colour = if middle >= top && middle <= bottom { p.muted } else { p.track };
        let w = (c * (rect.width() - 6.0)).max(if *c > 0.0 { 1.5 } else { 0.0 });
        painter.rect_filled(Rect::from_min_max(pos2(rect.left(), b - step), pos2(rect.left() + w, b - step * 0.12)), 0.0, colour);
    }
    let active = response.hovered() || response.dragged();
    for edge in [top, bottom] {
        painter.hline(rect.left()..=rect.right(), edge, stroke(1.5, p.accent));
        let grip = Rect::from_center_size(pos2(rect.right() - 9.0, edge), vec2(22.0, 10.0));
        painter.rect_filled(grip, 5.0, p.accent);
        if active {
            painter.rect_stroke(grip, 5.0, stroke(3.0, p.press), StrokeKind::Outside);
        }
        painter.hline(grip.center().x - 5.0..=grip.center().x + 5.0, edge, stroke(1.2, p.on_accent));
    }
    response.on_hover_cursor(CursorIcon::ResizeVertical)
}

/// A number that can be dragged or typed.
pub fn number(ui: &mut Ui, value: &mut f64, range: RangeInclusive<f64>, speed: f64, digits: usize, unit: &str, width: f32) -> Response {
    let suffix = if unit.is_empty() { String::new() } else { format!(" {unit}") };
    ui.add_sized(
        [width, CONTROL],
        egui::DragValue::new(value).range(range).speed(speed).fixed_decimals(digits).suffix(suffix).update_while_editing(false),
    )
}

pub fn text_field(ui: &mut Ui, p: &Palette, text: &mut String, hint: &str, width: f32) -> Response {
    let hint = egui::RichText::new(hint).font(regular(12.8)).color(p.faint);
    let field = egui::TextEdit::singleline(text).hint_text(hint).desired_width(width - 18.0);
    ui.add(field.margin(Margin::symmetric(9, 6)).font(regular(12.8)))
}

pub fn choice<T: PartialEq + Copy>(ui: &mut Ui, salt: impl Hash, value: &mut T, all: &[(T, &str)], width: f32) -> bool {
    let now = all.iter().find(|(v, _)| v == value).map_or("", |(_, n)| *n);
    let mut changed = false;
    let chevron = |ui: &Ui, rect: Rect, v: &egui::style::WidgetVisuals, _: bool, _: egui::AboveOrBelow| {
        icons::paint(ui.painter(), Icon::Down, rect.center() + vec2(0.0, 1.0), 14.0, v.fg_stroke.color);
    };
    egui::ComboBox::from_id_salt(salt).selected_text(now).width(width).icon(chevron).show_ui(ui, |ui| {
        for (v, n) in all {
            changed |= ui.selectable_value(value, *v, *n).changed();
        }
    });
    changed
}

/// A frame for controls that float over the points.
pub fn glass(p: &Palette) -> egui::Frame {
    egui::Frame::NONE.fill(p.glass).stroke(stroke(1.0, p.border)).corner_radius(CornerRadius::same(12)).inner_margin(Margin::same(4))
}

/// Paints the corners of a square area in the colour around it, which makes it look rounded.
pub fn round_corners(painter: &egui::Painter, rect: Rect, radius: f32, around: Color32, border: Stroke) {
    for (corner, sx, sy, from) in [
        (rect.left_top(), 1.0, 1.0, std::f32::consts::PI),
        (rect.right_top(), -1.0, 1.0, 1.5 * std::f32::consts::PI),
        (rect.right_bottom(), -1.0, -1.0, 0.0),
        (rect.left_bottom(), 1.0, -1.0, 0.5 * std::f32::consts::PI),
    ] {
        let center = corner + vec2(sx, sy) * radius;
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(corner, around);
        const STEPS: u32 = 12;
        for i in 0..=STEPS {
            let a = from + i as f32 / STEPS as f32 * std::f32::consts::FRAC_PI_2;
            mesh.colored_vertex(center + vec2(a.cos(), a.sin()) * radius, around);
            if i > 0 {
                mesh.add_triangle(0, i, i + 1);
            }
        }
        painter.add(Shape::mesh(mesh));
    }
    painter.rect_stroke(rect, radius, border, StrokeKind::Inside);
}

/// PointCloud View's mark: an open cage around a red cube of points.
pub fn brand_mark(painter: &egui::Painter, center: Pos2, radius: f32, dark: bool) {
    let s = radius / 27.0;
    let pt = |x: f32, y: f32| center + vec2(x - 32.0, y - 32.0) * s;
    let silver = if dark { Color32::from_rgb(0xB6, 0xC0, 0xCB) } else { Color32::from_rgb(0x7D, 0x8A, 0x98) };
    let red = Color32::from_rgb(0xFA, 0x12, 0x28);
    let fade = |c: Color32, a: u8| Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a);
    let corner = |i: usize, r: f32| {
        let a = (-90.0 + 60.0 * i as f32).to_radians();
        pt(32.0 + r * a.cos(), 32.0 + r * a.sin())
    };
    let c = pt(32.0, 32.0);
    let cage: [Pos2; 6] = std::array::from_fn(|i| corner(i, 25.8));
    let back = stroke((2.0 * s).max(0.8), fade(silver, 61));
    for i in [0, 4, 2] {
        painter.line_segment([c, cage[i]], back);
    }
    let width = (4.4 * s).max(1.5);
    for i in 0..6 {
        let arm = |to: Pos2| cage[i] + (to - cage[i]) * 0.29;
        let (a, b) = (arm(cage[(i + 5) % 6]), arm(cage[(i + 1) % 6]));
        painter.line_segment([a, cage[i]], stroke(width, silver));
        painter.line_segment([cage[i], b], stroke(width, silver));
        for end in [a, b, cage[i]] {
            painter.circle_filled(end, width * 0.5, silver);
        }
    }
    let v: [Pos2; 6] = std::array::from_fn(|i| corner(i, 12.2));
    for (face, alpha) in [([v[0], v[1], c, v[5]], 77), ([v[5], c, v[3], v[4]], 46), ([v[1], v[2], v[3], c], 23)] {
        painter.add(Shape::convex_polygon(face.to_vec(), fade(red, alpha), Stroke::NONE));
    }
    for i in 0..6 {
        painter.line_segment([v[i], v[(i + 1) % 6]], stroke((2.0 * s).max(0.8), fade(red, 115)));
    }
    for i in [5, 1, 3] {
        painter.line_segment([v[i], c], stroke((2.3 * s).max(0.9), fade(red, 148)));
    }
    for (at, r, alpha) in [(v[0], 2.95, 173), (v[1], 3.15, 219), (v[5], 3.15, 219), (v[2], 3.05, 204), (v[4], 3.05, 204), (v[3], 3.3, 255), (c, 3.85, 255)] {
        painter.circle_filled(at, (r * s).max(1.2), fade(red, alpha));
    }
}

/// Rounds to 1, 2 or 5 times a power of ten.
pub fn round_step(v: f64) -> f64 {
    if !(v.is_finite() && v > 0.0) {
        return 0.0;
    }
    let base = 10f64.powf(v.log10().floor());
    let first = v / base;
    base * if first < 1.5 { 1.0 } else if first < 3.5 { 2.0 } else if first < 7.5 { 5.0 } else { 10.0 }
}

/// Digits after the point that a step of this size needs.
pub fn digits_for(step: f64) -> usize {
    if step > 0.0 { (-(step * 1.0001).log10().floor()).clamp(0.0, 6.0) as usize } else { 0 }
}

/// Scale bar with four parts. `exact` is false for views where the scale changes with the depth.
/// Returns where it ends.
pub fn scale_bar(painter: &egui::Painter, p: &Palette, left_bottom: Pos2, units_per_point: f64, exact: bool, unit: &str) -> f32 {
    let step = round_step(units_per_point * 130.0);
    if step <= 0.0 {
        return left_bottom.x;
    }
    let width = (step / units_per_point) as f32;
    let rect = Rect::from_min_max(left_bottom - vec2(0.0, 36.0), left_bottom + vec2(width + 24.0, 0.0));
    painter.rect(rect, 10.0, p.glass, stroke(1.0, p.border), StrokeKind::Inside);
    let bar = Rect::from_min_size(pos2(rect.left() + 12.0, rect.bottom() - 13.0), vec2(width, 5.0));
    for i in 0..4 {
        let part = Rect::from_min_size(bar.min + vec2(width * 0.25 * i as f32, 0.0), vec2(width * 0.25, 5.0));
        painter.rect_filled(part, 0.0, if i % 2 == 0 { p.text } else { p.raised });
    }
    painter.rect_stroke(bar, 0.0, stroke(1.0, p.text), StrokeKind::Inside);
    let digits = digits_for(step);
    let text = format!("{}{step:.digits$} {unit}", if exact { "" } else { "≈ " });
    painter.text(pos2(rect.center().x, rect.top() + 12.0), Align2::CENTER_CENTER, text, regular(11.6), p.text);
    rect.right()
}

/// Needle that points north. `yaw` is that of the camera.
pub fn compass(painter: &egui::Painter, p: &Palette, center: Pos2, yaw: f64, hovered: bool) {
    painter.circle(center, 19.0, if hovered { p.raised } else { p.glass }, stroke(1.0, p.border));
    let (sin, cos) = (yaw + std::f64::consts::FRAC_PI_2).sin_cos();
    let at = |x: f32, y: f32| center + vec2(x * cos as f32 - y * sin as f32, x * sin as f32 + y * cos as f32);
    let half = |tip: f32, c: Color32| {
        painter.add(Shape::convex_polygon(vec![at(0.0, tip), at(4.4, 0.0), at(-4.4, 0.0)], c, Stroke::NONE));
    };
    half(-15.0, Color32::from_rgb(0xFA, 0x12, 0x28));
    half(15.0, p.control);
    painter.text(at(0.0, -7.0), Align2::CENTER_CENTER, "N", medium(8.0), Color32::WHITE);
}

/// Drifting hills of points behind the start page.
pub fn dot_field(painter: &egui::Painter, rect: Rect, time: f32, colour: Color32) {
    let (w, h) = (rect.width(), rect.height());
    if w < 10.0 || h < 10.0 {
        return;
    }
    let painter = painter.with_clip_rect(rect);
    let (horizon, camera) = (h * 0.38, 1.45f32);
    let wave = |x: f32, d: f32| {
        0.55 * ((0.62 * x + 0.42 * d - 0.5 * time).sin()
            + 0.58 * (0.33 * x - 0.68 * d + 0.3 * time).sin()
            + 0.27 * (1.25 * x + 0.22 * d + 0.7 * time).cos())
    };
    let mut rows = Vec::new();
    let (mut last, mut d) = (f32::INFINITY, 1.6f32);
    while d <= 13.5 {
        let y = horizon + camera * h / d;
        if last - y < 3.0 {
            break;
        }
        rows.push(d);
        last = y;
        d += 0.24;
    }
    // squares: a tenth of the triangles of circles, and at this size they look the same
    let mut mesh = egui::Mesh::default();
    for (k, &distance) in rows.iter().enumerate() {
        let scale = h / distance;
        let fade = (1.0 - k as f32 / rows.len() as f32).powf(0.6);
        let count = (w * 0.53 / scale / 0.06) as i32;
        let r = (0.0036 * scale).clamp(0.7, 1.9);
        for i in -count..=count {
            let x = i as f32 * 0.06;
            let height = wave(x, distance);
            let y = horizon + (camera - height) * scale;
            let shade = (0.75 - 10.0 * (wave(x, distance + 0.05) - height)).clamp(0.32, 1.0);
            let alpha = fade * shade * 0.5 * ((y - horizon * 0.78) / (h * 0.25)).clamp(0.0, 1.0);
            if alpha > 0.03 && y < h + 4.0 {
                let at = pos2(rect.center().x + x * scale, rect.top() + y);
                mesh.add_colored_rect(Rect::from_center_size(at, Vec2::splat(r * 1.8)), colour.gamma_multiply(alpha));
            }
        }
    }
    painter.add(Shape::mesh(mesh));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ends_of_a_scale_include_everything() {
        let s = Scale::new((110.0, 130.0), (60.0, 330.0));
        assert_eq!((s.at(0.0), s.at(0.5), s.at(1.0)), (60.0, 120.0, 330.0));
        assert_eq!((s.share(60.0), s.share(125.0), s.share(330.0)), (0.0, 0.75, 1.0));
        // a flat cloud
        let s = Scale::new((5.0, 5.0), (5.0, 5.0));
        assert!(s.span() > 0.0 && s.share(5.0) == 0.0);
    }

    #[test]
    fn a_range_is_dragged_by_what_was_taken() {
        // an end, even if the pointer is far away when the drag is noticed
        let d = Drag::start(0.01, 0.31, (0.0, 0.6), 0.03);
        assert!(d.grip == Grip::Low && d.at(0.01) == (0.0, 0.6));
        assert_eq!(d.at(0.31), (0.3, 0.6));
        assert_eq!(d.at(0.9), (0.6, 0.6));
        assert!(Drag::start(0.61, 0.5, (0.0, 0.6), 0.03).grip == Grip::High);
        // the part between them, as far as there is room
        let d = Drag::start(0.375, 0.4, (0.25, 0.5), 0.03);
        assert!(d.grip == Grip::Both && d.at(0.5) == (0.375, 0.625));
        assert_eq!((d.at(1.0), d.at(0.0)), ((0.75, 1.0), (0.0, 0.25)));
        // from outside the nearer end comes along
        assert_eq!(Drag::start(0.9, 0.9, (0.25, 0.5), 0.03).at(0.9), (0.25, 0.9));
        // all of it is shown: nothing to move, so an end is taken
        assert!(Drag::start(0.4, 0.5, (0.0, 1.0), 0.03).grip == Grip::Low);
        // both ends at the end of the line can be pulled apart again
        assert!(Drag::start(1.0, 0.9, (1.0, 1.0), 0.03).grip == Grip::Low);
        assert!(Drag::start(0.0, 0.1, (0.0, 0.0), 0.03).grip == Grip::High);
    }

    #[test]
    fn steps_are_round_and_have_enough_digits() {
        for (v, step, digits) in [(13.0, 10.0, 0), (24.0, 20.0, 0), (48.0, 50.0, 0), (85.0, 100.0, 0), (0.42, 0.5, 1), (0.018, 0.02, 2)] {
            assert!((round_step(v) - step).abs() < 1e-9, "{v}");
            assert_eq!(digits_for(step), digits, "{v}");
        }
        assert_eq!(round_step(0.0), 0.0);
    }
}
