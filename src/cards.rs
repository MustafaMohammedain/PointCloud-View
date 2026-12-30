//! The tools at the left of the view: a rail of buttons, and beside it a card with the settings and results of the chosen
//! one. What a tool needs is where it was started.

use eframe::egui::{self, pos2, vec2, Align, Align2, Layout, Margin, Pos2, Rect, Sense, Ui};
use glam::DVec3;

use crate::app::{Shell, ToastAction};
use crate::icons::{self, Icon};
use crate::octree::Aabb;
use crate::panels::{short, value};
use crate::text;
use crate::theme::{medium, regular, stroke, Palette, MARK};
use crate::tools::{Measurement, Shape, Strip};
use crate::view3d::{floating, floating_size, measured};
use crate::widgets::{self, note, row, wide_row, Button, Kind, Scale};
use crate::world::{Compare, Tool, World};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Card {
    Measure,
    Profile,
    Notes,
    Slice,
    Clip,
    Front,
    Compare,
    Place,
}

const WIDTH: f32 = 316.0;

/// What a button of the rail does, or its key: it starts a tool and shows its card, and the same again ends it. What cuts
/// something away stays on while its card is closed.
pub fn press(shell: &mut Shell, world: &mut World, card: Card) {
    let open = shell.open == Some(card);
    match card {
        Card::Measure => choose(shell, world, if open { Tool::Navigate } else { Tool::Measure(shell.shape) }),
        Card::Profile => choose(shell, world, if open { Tool::Navigate } else { Tool::Profile }),
        Card::Notes => choose(shell, world, if shell.tool == Tool::Note { Tool::Navigate } else { Tool::Note }),
        Card::Place => {
            choose(shell, world, Tool::Navigate);
            shell.open = (!open).then_some(card);
            shell.focus_place = !open;
        }
        _ => {
            let on = !(open && is_on(world, card));
            set(world, card, on);
            // a drawing goes on while something is cut away
            shell.open = if on { Some(card) } else { card_of(shell.tool) };
        }
    }
}

/// Changes the tool, with its card.
pub fn choose(shell: &mut Shell, world: &mut World, tool: Tool) {
    shell.tool = tool;
    world.draft.clear();
    world.click = None;
    shell.open = card_of(tool);
    if let Tool::Measure(s) = tool {
        shell.shape = s;
    }
    // the values of a point belong to moving around
    if tool != Tool::Navigate {
        world.selected = None;
    }
}

fn card_of(tool: Tool) -> Option<Card> {
    match tool {
        Tool::Navigate => None,
        Tool::Measure(_) => Some(Card::Measure),
        Tool::Profile => Some(Card::Profile),
        Tool::Note => Some(Card::Notes),
    }
}

fn is_on(world: &World, card: Card) -> bool {
    match card {
        Card::Slice => world.slice.on,
        Card::Clip => world.clip.on,
        Card::Front => world.front.on,
        Card::Compare => world.compare.is_some(),
        _ => false,
    }
}

fn set(world: &mut World, card: Card, on: bool) {
    match card {
        Card::Slice => world.slice.on = on,
        Card::Clip => world.clip.on = on,
        Card::Front => world.front.on = on,
        Card::Compare => match world.layers.as_slice() {
            [a, b, ..] if on => {
                let c = Compare { left: a.id, right: b.id, at: 0.5 };
                world.compare.get_or_insert(c);
            }
            _ => world.compare = None,
        },
        _ => {}
    }
}

/// The buttons at the left edge of the view, and the open card. Returns how far down the buttons reach.
pub fn show(ui: &mut Ui, shell: &mut Shell, world: &mut World, inner: Rect) -> f32 {
    let p = shell.p;
    let several = world.layers.len() > 1;
    let count = if several { 9.0 } else { 8.0 };
    // smaller if the view is low; the scale is below
    let size = ((inner.height() - 90.0 - count * 2.0) / count).clamp(24.0, 36.0).floor();
    floating(ui, &p, "tools", inner.left_top(), Align2::LEFT_TOP, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        let line = |ui: &mut Ui| {
            let (r, _) = ui.allocate_exact_size(vec2(size, 5.0), Sense::hover());
            ui.painter().hline(r.left() + 7.0..=r.right() - 7.0, r.center().y, stroke(1.0, p.border));
        };
        let button = |ui: &mut Ui, shell: &Shell, icon: Icon, on: bool, dot: bool, card: Option<Card>, tip: &str| {
            let r = widgets::icon_button(ui, &p, icon, size, on, tip);
            if dot {
                // it holds something
                ui.painter().circle_filled(r.rect.right_top() + vec2(-7.0, 7.0), 2.6, MARK);
            }
            if card.is_some() && shell.open == card {
                // the card belongs to this button
                ui.painter().vline(r.rect.right() + 3.5, r.rect.y_range().shrink(6.0), stroke(2.0, p.accent));
            }
            r.clicked()
        };
        let mut pressed = None;
        let mut entry = |ui: &mut Ui, shell: &Shell, card: Card, icon: Icon, on: bool, dot: bool, tip: &str| {
            if button(ui, shell, icon, on, dot, Some(card), tip) {
                pressed = Some(card);
            }
        };
        let notes = world.layers.iter().any(|l| !l.notes.list.is_empty());
        let measuring = matches!(shell.tool, Tool::Measure(_));
        let rest = shell.tool == Tool::Navigate;
        let moving = widgets::icon_button(ui, &p, Icon::Orbit, size, rest, "Move around. Click a point for its values (V)").clicked();
        line(ui);
        entry(ui, shell, Card::Measure, Icon::Ruler, measuring, !world.measurements.is_empty(), "Measure (M)");
        entry(ui, shell, Card::Profile, Icon::Profile, shell.tool == Tool::Profile, world.profile.is_some(), "Profile (P)");
        entry(ui, shell, Card::Notes, Icon::Pin, shell.open == Some(Card::Notes), notes, "Notes (N adds one)");
        line(ui);
        entry(ui, shell, Card::Slice, Icon::Slice, world.slice.on, false, "Height slice (H)");
        entry(ui, shell, Card::Clip, Icon::Clip, world.clip.on, false, "Clipping box (C)");
        entry(ui, shell, Card::Front, Icon::Front, world.front.on, false, "Look through what is close (X)");
        if several {
            entry(ui, shell, Card::Compare, Icon::Compare, world.compare.is_some(), false, "Compare two datasets");
        }
        line(ui);
        entry(ui, shell, Card::Place, Icon::Target, false, false, "Go to coordinates (G)");
        if moving {
            choose(shell, world, Tool::Navigate);
        }
        match pressed {
            // to read those that are there; a button in the card adds another one
            Some(Card::Notes) if notes || shell.open == Some(Card::Notes) => {
                let open = shell.open == Some(Card::Notes);
                choose(shell, world, Tool::Navigate);
                shell.open = (!open).then_some(Card::Notes);
            }
            Some(c) => press(shell, world, c),
            None => {}
        }
    });
    let rail = floating_size(ui, "tools");
    if shell.open != Some(Card::Place) {
        world.place = None;
    }
    if let Some(c) = shell.open {
        if c == Card::Compare && !several {
            shell.open = None;
        } else {
            // beside the buttons for the camera, or below them in a narrow view
            let views = floating_size(ui, "views");
            let narrow = rail.x + WIDTH + views.x + 24.0 > inner.width();
            let down = if narrow { views.y + 8.0 } else { 0.0 };
            card(ui, shell, world, c, inner.left_top() + vec2(rail.x + 8.0, down), inner.height() - 46.0 - down);
        }
    }
    inner.top() + rail.y
}

fn card(ui: &mut Ui, shell: &mut Shell, world: &mut World, which: Card, at: Pos2, room: f32) {
    let p = shell.p;
    let id = ui.id().with(("card", which as u8));
    let size = ui.data(|d| d.get_temp(id)).unwrap_or(vec2(WIDTH, 120.0));
    ui.interact(Rect::from_min_size(at, size), id, Sense::click_and_drag());
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("card", which as u8)).max_rect(Rect::from_min_size(at, vec2(WIDTH, room))));
    let frame = egui::Frame::NONE.fill(p.card).stroke(stroke(1.0, p.border)).corner_radius(12);
    let mut close = false;
    let shown = frame.show(&mut child, |ui| {
        ui.set_width(WIDTH);
        ui.spacing_mut().item_spacing.y = 0.0;
        close = title(ui, &p, world, which);
        egui::ScrollArea::vertical().id_salt("content").max_height(room - 48.0).auto_shrink([false, true]).show(ui, |ui| {
            ui.set_width(WIDTH);
            match which {
                Card::Measure => measure(ui, shell, world),
                Card::Profile => profile(ui, shell, world),
                Card::Notes => notes(ui, shell, world),
                Card::Slice => slice(ui, &p, world),
                Card::Clip => clipping(ui, shell, world),
                Card::Front => front(ui, &p, world),
                Card::Compare => compare(ui, &p, world),
                Card::Place => place(ui, shell, world),
            }
            ui.add_space(6.0);
        });
    });
    let now = shown.response.rect.size();
    if now != size {
        ui.data_mut(|d| d.insert_temp(id, now));
        ui.ctx().request_repaint();
    }
    if close {
        if matches!(which, Card::Measure | Card::Profile | Card::Notes) {
            choose(shell, world, Tool::Navigate);
        }
        // back to the tool that is still in use
        shell.open = card_of(shell.tool);
    }
}

/// Name of a card, with a switch for what stays on without it. Returns whether to close it.
fn title(ui: &mut Ui, p: &Palette, world: &mut World, which: Card) -> bool {
    let (icon, name) = match which {
        Card::Measure => (Icon::Ruler, "Measure"),
        Card::Profile => (Icon::Profile, "Profile"),
        Card::Notes => (Icon::Pin, "Notes"),
        Card::Slice => (Icon::Slice, "Height slice"),
        Card::Clip => (Icon::Clip, "Clipping box"),
        Card::Front => (Icon::Front, "Look through"),
        Card::Compare => (Icon::Compare, "Compare"),
        Card::Place => (Icon::Target, "Go to a place"),
    };
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::hover());
    icons::paint(ui.painter(), icon, pos2(rect.left() + 24.0, rect.center().y), 17.0, p.muted);
    ui.painter().text(pos2(rect.left() + 42.0, rect.center().y), Align2::LEFT_CENTER, name, medium(13.6), p.text);
    let mut right = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(9.0, 0.0))).layout(Layout::right_to_left(Align::Center)));
    let stays = matches!(which, Card::Slice | Card::Clip | Card::Front | Card::Compare);
    let close = widgets::row_icon(&mut right, p, Icon::Close, Kind::Ghost, if stays { "Close this card. The setting stays" } else { "Done (Esc)" }).clicked();
    if stays {
        let mut on = is_on(world, which);
        if widgets::switch(&mut right, p, &mut on, name).changed() {
            set(world, which, on);
        }
    }
    close
}

/// What to do next, beside a dot in the colour of the marks.
fn hint(ui: &mut Ui, p: &Palette, text: &str) {
    egui::Frame::NONE.inner_margin(Margin { left: 18, right: 14, top: 7, bottom: 8 }).show(ui, |ui| {
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(8.0, 16.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 3.5, MARK);
            ui.add(egui::Label::new(egui::RichText::new(text).font(regular(12.6)).color(p.text)).wrap());
        });
    });
}

// ---------------------------------------------------------------------- measuring

const SHAPE_ICONS: [Icon; 4] = [Icon::Ruler, Icon::Path, Icon::Area, Icon::Circle];

fn measure(ui: &mut Ui, shell: &mut Shell, world: &mut World) {
    let p = shell.p;
    let Tool::Measure(now) = shell.tool else { return };
    wide_row(ui, &p, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let width = ((ui.available_width() - 18.0) / 4.0).floor();
            for ((shape, name), icon) in Shape::ALL.into_iter().zip(SHAPE_ICONS) {
                if widgets::tile(ui, &p, vec2(width, 50.0), icon, name, now == shape).clicked() && now != shape {
                    shell.tool = Tool::Measure(shape);
                    shell.shape = shape;
                    // points that were chosen already are of use if there may be as many
                    world.draft.truncate(shape.takes().saturating_sub(1));
                }
            }
        });
    });
    let n = world.draft.len();
    hint(ui, &p, match (now, n) {
        (Shape::Circle, 0..=2) => ["Click a point on the pipe or tank", "Another one, farther around", "And a third one"][n],
        (_, 0) => "Click the first point",
        (Shape::Distance, _) => "Click the second point",
        (s, _) if n < s.needs() => "Click the next point",
        _ => "Click the next point. Double-click, right-click or Enter ends it, Backspace takes the last one back",
    });
    results(ui, shell, world);
}

fn results(ui: &mut Ui, shell: &mut Shell, world: &mut World) {
    let p = shell.p;
    let unit = world.unit();
    if world.measurements.is_empty() {
        return;
    }
    let (mut remove, mut look, mut along, mut fly, mut choose) = (None, None, None, None, None);
    for (i, m) in world.measurements.iter().enumerate().rev() {
        let (value, facts) = measured(m, unit);
        let icon = SHAPE_ICONS[Shape::ALL.iter().position(|s| s.0 == m.shape).unwrap_or(0)];
        let line = matches!(m.shape, Shape::Path | Shape::Distance);
        let chosen = world.measured == Some(m.id);
        let height = if chosen { 76.0 } else { 36.0 };
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
        ui.painter().hline(rect.x_range(), rect.top(), stroke(1.0, p.rule));
        if chosen || response.hovered() {
            ui.painter().rect_filled(rect.shrink2(vec2(1.0, 0.0)), 0.0, if chosen { p.accent_soft } else { p.hover });
        }
        let head = Rect::from_min_size(rect.min, vec2(rect.width(), 36.0));
        icons::paint(ui.painter(), icon, pos2(rect.left() + 24.0, head.center().y), 15.0, if chosen { p.text } else { p.muted });
        let mut actions = ui.new_child(egui::UiBuilder::new().id_salt(m.id).max_rect(head.shrink2(vec2(9.0, 0.0))).layout(Layout::right_to_left(Align::Center)));
        actions.spacing_mut().item_spacing.x = 0.0;
        if widgets::row_icon(&mut actions, &p, Icon::Close, Kind::Danger, "Remove").clicked() {
            remove = Some(i);
        }
        if line {
            if widgets::row_icon(&mut actions, &p, Icon::Travel, Kind::Ghost, "Fly along it").clicked() {
                fly = Some(i);
            }
            if widgets::row_icon(&mut actions, &p, Icon::Profile, Kind::Ghost, "Profile along it").clicked() {
                along = Some(i);
            }
        }
        if chosen && widgets::row_icon(&mut actions, &p, Icon::Target, Kind::Ghost, "Show it").clicked() {
            look = Some(i);
        }
        let text = short(ui, value, medium(12.8), p.text, actions.min_rect().left() - rect.left() - 46.0);
        ui.painter().galley(pos2(rect.left() + 42.0, head.center().y - text.size().y * 0.5), text, p.text);
        if chosen {
            // more about it, side by side
            let width = (rect.width() - 42.0 - 12.0) / facts.len().max(1) as f32;
            for (k, (name, v)) in facts.iter().enumerate() {
                let at = pos2(rect.left() + 42.0 + k as f32 * width, rect.top() + 35.0);
                ui.painter().text(at, Align2::LEFT_TOP, name, regular(11.0), p.faint);
                let v = short(ui, v.clone(), regular(12.0), p.text_2, width - 4.0);
                ui.painter().galley(at + vec2(0.0, 14.0), v, p.text_2);
            }
        }
        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.double_clicked() {
            look = Some(i);
        } else if response.clicked() {
            choose = Some((!chosen).then_some(m.id));
        }
    }
    wide_row(ui, &p, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if Button::new("Copy as a table").icon(Icon::Copy).show(ui, &p).on_hover_text("For a spreadsheet, with all coordinates").clicked() {
                ui.ctx().copy_text(as_table(&world.measurements));
                shell.say("Measurements copied. They can be pasted into a spreadsheet.");
            }
            if Button::new("Remove all").kind(Kind::Ghost).show(ui, &p).clicked() {
                let all = std::mem::take(&mut world.measurements);
                let what = format!("{} measurement{} removed", all.len(), text::s(all.len()));
                shell.offer(what, "Undo", ToastAction::RestoreMeasurements(all));
            }
        });
    });
    if let Some(i) = look {
        let mut b = Aabb::empty();
        world.measurements[i].points.iter().for_each(|q| b.include(*q));
        let room = b.max_extent().max(0.5) * 0.25;
        world.show_box(Aabb::new(b.min - room, b.max + room));
    }
    if let Some(i) = along {
        let line = world.measurements[i].points.clone();
        world.start_profile(ui.ctx(), Strip { line, width: world.strip_width });
        world.profile_view.open = true;
    }
    if let Some(i) = fly {
        world.fly_along(world.measurements[i].points.clone());
    }
    if let Some(i) = remove {
        world.measurements.remove(i);
    }
    if let Some(c) = choose {
        world.measured = c;
    }
}

/// All measurements for a spreadsheet.
fn as_table(all: &[Measurement]) -> String {
    let mut t = String::from("No\tKind\tLength\tHorizontal\tHeight difference\tSlope (degrees)\tArea on the map\tArea\tDiameter\tPoints (E N Z)\n");
    for m in all {
        let name = Shape::ALL.iter().find(|s| s.0 == m.shape).map_or("", |s| s.1);
        let number = |v: Option<f64>| v.map_or(String::new(), |v| format!("{v:.3}"));
        let line = matches!(m.shape, Shape::Distance | Shape::Path);
        let area = m.shape == Shape::Area;
        let points: Vec<String> = m.points.iter().map(|q| format!("{:.3} {:.3} {:.3}", q.x, q.y, q.z)).collect();
        t += &format!(
            "{}\t{name}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            m.id,
            number(if area { Some(m.around()) } else { line.then(|| m.length()) }),
            number(line.then(|| m.horizontal())),
            number(line.then(|| m.dz())),
            number(line.then(|| m.slope())),
            number(area.then(|| m.area())),
            number(area.then(|| m.own_area())),
            number(m.circle().filter(|_| m.shape == Shape::Circle).map(|c| c.radius * 2.0)),
            points.join("; "),
        );
    }
    t
}

// ---------------------------------------------------------------------- cutting

fn profile(ui: &mut Ui, shell: &mut Shell, world: &mut World) {
    let p = shell.p;
    let unit = world.unit();
    hint(ui, &p, if world.draft.is_empty() { "Click where the profile starts" } else { "Click where it ends" });
    row(ui, &p, "Width of the strip", "", |ui| {
        widgets::number(ui, &mut world.strip_width, 0.02..=500.0, 0.05, 2, unit, 100.0);
    });
    if world.profile.is_some() {
        let mut clear = false;
        wide_row(ui, &p, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let open = world.profile_view.open;
                if Button::new(if open { "Hide chart" } else { "Show chart" }).show(ui, &p).clicked() {
                    world.profile_view.open = !open;
                }
                clear = Button::new("Remove profile").kind(Kind::Ghost).show(ui, &p).clicked();
            });
        });
        if clear {
            world.clear_profile();
        }
    }
    note(ui, &p, "A path that you have measured can have a profile too, also around bends.", false);
}

/// A slider with the points at every height, and the numbers beside it.
fn slice(ui: &mut Ui, p: &Palette, world: &mut World) {
    let scale = world.heights();
    let all = scale.ends;
    let span = (scale.shown.1 - scale.shown.0).max(1e-3);
    let unit = world.unit();
    let counts = world.spread.as_ref().map(|s| s.heights.clone()).unwrap_or_default();
    let s = &mut world.slice;
    let before = (s.low, s.high);
    let digits = if span < 20.0 { 2 } else { 1 };
    wide_row(ui, p, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            let (place, _) = ui.allocate_exact_size(vec2(132.0, 232.0), Sense::hover());
            if widgets::height_slider(ui, p, place, &mut s.low, &mut s.high, scale, &counts).on_hover_text("Drag an end, or the part between them.\nDouble-click for all heights.").double_clicked() {
                (s.low, s.high) = all;
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 5.0;
                let speed = span / 600.0;
                let label = |ui: &mut Ui, t: &str| ui.label(egui::RichText::new(t).font(regular(11.8)).color(p.muted));
                label(ui, "Up to");
                widgets::number(ui, &mut s.high, s.low..=all.1, speed, digits, unit, 118.0);
                label(ui, "From");
                widgets::number(ui, &mut s.low, all.0..=s.high, speed, digits, unit, 118.0);
                label(ui, "Thickness");
                let mut thick = s.high - s.low;
                if widgets::number(ui, &mut thick, 0.01..=all.1 - all.0 + 0.01, speed * 0.4, 2, unit, 118.0).changed() {
                    s.high = (s.low + thick).min(all.1);
                    s.low = (s.high - thick).max(all.0);
                }
                ui.add_space(3.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    // from floor to floor
                    let step = s.high - s.low;
                    if Button::new("").icon(Icon::Up).width(56.0).show(ui, p).on_hover_text("The slice above, just as thick").clicked() {
                        s.high = (s.high + step).min(all.1.max(s.high));
                        s.low = s.high - step;
                    }
                    if Button::new("").icon(Icon::Down).width(56.0).show(ui, p).on_hover_text("The slice below, just as thick").clicked() {
                        s.low = (s.low - step).max(all.0.min(s.low));
                        s.high = s.low + step;
                    }
                });
            });
        });
    });
    if before != (s.low, s.high) {
        s.on = true;
    }
}

fn clipping(ui: &mut Ui, shell: &mut Shell, world: &mut World) {
    let p = shell.p;
    let unit = world.unit();
    let bounds = world.bounds();
    let heights = world.heights();
    let area = &mut world.clip.area;
    for (axis, name) in ["East", "North", "Elevation"].into_iter().enumerate() {
        let limits = (bounds.min[axis], bounds.max[axis].max(bounds.min[axis] + 1e-3));
        let scale = if axis == 2 { heights } else { Scale::new(limits, limits) };
        let (mut lo, mut hi) = (area.min[axis], area.max[axis]);
        wide_row(ui, &p, |ui| {
            ui.spacing_mut().item_spacing.y = 5.0;
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(name).font(regular(12.8)).color(p.text_2));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let speed = (scale.shown.1 - scale.shown.0) / 1500.0;
                    widgets::number(ui, &mut hi, lo..=limits.1, speed, 2, "", 98.0);
                    widgets::number(ui, &mut lo, limits.0..=hi, speed, 2, "", 98.0);
                });
            });
            let width = ui.available_width();
            widgets::range_slider(ui, &p, &mut lo, &mut hi, scale, width);
        });
        (area.min[axis], area.max[axis]) = (lo, hi);
    }
    row(ui, &p, "Show what is outside", "", |ui| {
        widgets::switch(ui, &p, &mut world.clip.inverted, "Show what is outside");
    });
    wide_row(ui, &p, |ui| {
        ui.horizontal(|ui| {
            if Button::new("Everything").show(ui, &p).clicked() {
                world.clip.area = bounds;
            }
            let place = world.selected.as_ref().map(|s| s.hit.pos).or(world.hover.as_ref().map(|h| h.pos)).unwrap_or(world.camera.pose.target);
            let half = clip_size(world);
            let tip = format!("A box of {:.0} {unit} around the selected point, or around the middle of the view", half * 2.0);
            if Button::new("Around the view").show(ui, &p).on_hover_text(tip).clicked() && !clip_around(world, place, half) {
                shell.say("That place is outside the data.");
            }
        });
    });
}

/// Half the size of a new clipping box that suits the view.
pub fn clip_size(world: &World) -> f64 {
    (world.camera.pose.distance * 0.25).max(0.5)
}

/// Puts the clipping box around a place. False if there is no data.
pub fn clip_around(world: &mut World, place: DVec3, half: f64) -> bool {
    let bounds = world.bounds();
    let within = Aabb::new((place - half).max(bounds.min), (place + half).min(bounds.max));
    if within.is_valid() {
        world.clip.area = within;
        world.clip.on = true;
    }
    within.is_valid()
}

fn front(ui: &mut Ui, p: &Palette, world: &mut World) {
    row(ui, p, "Leave out", "The first part of the way", |ui| {
        value(ui, p, &format!("{:.0} %", world.front.share * 100.0));
        if widgets::slider(ui, p, &mut world.front.share, 0.05..=1.2, false, 104.0, "Leave out").changed() {
            world.front.on = true;
        }
    });
    note(ui, p, "Hides what is between you and the place that you look at: a wall, a roof or trees.", false);
}

fn compare(ui: &mut Ui, p: &Palette, world: &mut World) {
    let names: Vec<(u32, String)> = world.layers.iter().map(|l| (l.id, l.name().to_string())).collect();
    let Some(c) = &mut world.compare else { return };
    let all: Vec<(u32, &str)> = names.iter().map(|(i, n)| (*i, n.as_str())).collect();
    let side = |ui: &mut Ui, name: &str, mine: &mut u32, other: &mut u32| {
        row(ui, p, name, "", |ui| {
            let before = *mine;
            if widgets::choice(ui, name, mine, &all, 190.0) && *mine == *other {
                *other = before;
            }
        });
    };
    side(ui, "Left", &mut c.left, &mut c.right);
    side(ui, "Right", &mut c.right, &mut c.left);
    note(ui, p, "Drag the line in the view. Other datasets are shown on both sides.", false);
}

fn place(ui: &mut Ui, shell: &mut Shell, world: &mut World) {
    let p = shell.p;
    wide_row(ui, &p, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let width = ui.available_width() - 52.0;
            let field = widgets::text_field(ui, &p, &mut shell.place, "East North, Elevation if known", width);
            if std::mem::take(&mut shell.focus_place) {
                field.request_focus();
            }
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let go = Button::new("Go").width(44.0).height(30.0).show(ui, &p).clicked();
            if enter || go {
                go_to_place(shell, world);
            }
        });
    });
    note(ui, &p, "In the coordinate system of the cloud. Copied text can be pasted as it is.", false);
}

/// Reads two or three numbers from a text, as they are copied from other programs.
fn coordinates(text: &str) -> Option<(f64, f64, Option<f64>)> {
    // a comma is a decimal sign only if something else separates the numbers
    let spaced = text.split([';', '\t', ' ']).filter(|t| !t.trim_matches(',').is_empty()).count() > 1;
    let decimal = spaced && !text.contains('.') && !text.contains(", ");
    let clean: String = if decimal { text.replace(',', ".") } else { text.replace(',', " ") };
    let numbers: Vec<f64> = clean
        .split([' ', ';', '\t', '\n', '/'])
        .filter_map(|t| t.trim_matches(|c: char| c.is_alphabetic() || c == ':' || c == '=' || c == '°').parse().ok())
        .filter(|v: &f64| v.is_finite())
        .collect();
    match numbers[..] {
        [x, y] => Some((x, y, None)),
        [x, y, z, ..] => Some((x, y, Some(z))),
        _ => None,
    }
}

fn go_to_place(shell: &mut Shell, world: &mut World) {
    let Some((x, y, z)) = coordinates(&shell.place) else {
        return shell.say("Write the coordinates as two or three numbers, for example 446843.74 2472234.23");
    };
    let b = world.bounds();
    let room = b.size().max_element();
    if x < b.min.x - room || x > b.max.x + room || y < b.min.y - room || y > b.max.y + room {
        return shell.say("This place is far outside the data. The coordinates have to be in the coordinate system of the cloud.");
    }
    world.go_to_place(x, y, z);
}

// ---------------------------------------------------------------------- notes

fn notes(ui: &mut Ui, shell: &mut Shell, world: &mut World) {
    let p = shell.p;
    let count: usize = world.layers.iter().map(|l| l.notes.list.len()).sum();
    if shell.tool == Tool::Note {
        hint(ui, &p, "Click the place of the note");
    } else {
        wide_row(ui, &p, |ui| {
            ui.horizontal(|ui| {
                if Button::new("Add a note").icon(Icon::Plus).show(ui, &p).clicked() {
                    shell.tool = Tool::Note;
                }
                if count > 0 {
                    let (icon, tip) = if world.show_notes { (Icon::Eye, "Hide them in the view") } else { (Icon::EyeOff, "Show them in the view") };
                    if widgets::row_icon(ui, &p, icon, Kind::Ghost, tip).clicked() {
                        world.show_notes = !world.show_notes;
                    }
                }
            });
        });
    }
    if count == 0 {
        note(ui, &p, "Notes are kept beside the file of the cloud.", false);
    }
    let problems: Vec<(u32, String)> = world.layers.iter().filter_map(|l| Some((l.id, l.notes.error.clone()?))).collect();
    for (id, text) in problems {
        save_problem(ui, shell, world, id, &text);
    }
    let (mut go, mut remove, mut open) = (None, None, None);
    let several = world.layers.len() > 1;
    for l in &world.layers {
        for n in &l.notes.list {
            let chosen = world.note.as_ref().is_some_and(|(i, id)| *i == l.id && *id == n.id);
            let small = if several { l.name() } else { n.description.lines().next().unwrap_or_default() };
            let height = if small.is_empty() { 36.0 } else { 46.0 };
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
            ui.painter().hline(rect.x_range(), rect.top(), stroke(1.0, p.rule));
            if chosen || response.hovered() {
                ui.painter().rect_filled(rect.shrink2(vec2(1.0, 0.0)), 0.0, if chosen { p.accent_soft } else { p.hover });
            }
            icons::paint(ui.painter(), Icon::Pin, pos2(rect.left() + 25.0, rect.center().y), 16.0, if chosen { p.text } else { p.muted });
            let room = rect.width() - 42.0 - 74.0;
            let title = if n.title.trim().is_empty() { "Without a title".to_string() } else { n.title.clone() };
            let title = short(ui, title, medium(12.8), if n.title.trim().is_empty() { p.muted } else { p.text }, room);
            let y = if small.is_empty() { rect.center().y - title.size().y * 0.5 } else { rect.top() + 6.0 };
            ui.painter().galley(pos2(rect.left() + 42.0, y), title, p.text);
            let small = short(ui, small, regular(11.3), p.faint, room);
            ui.painter().galley(pos2(rect.left() + 42.0, rect.top() + 24.0), small, p.faint);
            let place = Rect::from_min_max(pos2(rect.right() - 72.0, rect.top()), rect.max - vec2(10.0, 0.0));
            let mut actions = ui.new_child(egui::UiBuilder::new().max_rect(place).layout(Layout::right_to_left(Align::Center)));
            actions.spacing_mut().item_spacing.x = 2.0;
            let key = (l.id, n.id.clone());
            if widgets::row_icon(&mut actions, &p, Icon::Trash, Kind::Danger, "Delete").clicked() {
                remove = Some(key.clone());
            }
            if widgets::row_icon(&mut actions, &p, Icon::Target, Kind::Ghost, "Fly there").clicked() {
                go = Some(key.clone());
            }
            let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
            if response.double_clicked() {
                go = Some(key);
            } else if response.clicked() {
                open = Some((!chosen).then_some(key));
            }
        }
    }
    if let Some(o) = open {
        world.note = o;
    }
    if let Some((layer, id)) = remove {
        delete_note(shell, world, layer, &id);
    }
    if let Some((layer, id)) = go {
        world.go_to_note(layer, &id);
        world.note = Some((layer, id));
    }
    if let Some((layer, id)) = world.note.clone() {
        edit_note(ui, shell, world, layer, &id);
    }
}

pub fn delete_note(shell: &mut Shell, world: &mut World, layer: u32, id: &str) {
    let Some(l) = world.layer_mut(layer) else { return };
    if let Some((at, n)) = l.notes.remove(id) {
        let what = if n.title.trim().is_empty() { "Note deleted".to_string() } else { format!("“{}” deleted", n.title.trim()) };
        world.note = None;
        shell.offer(what, "Undo", ToastAction::RestoreNote(layer, at, Box::new(n)));
    }
}

/// Shown until the notes are stored somewhere.
fn save_problem(ui: &mut Ui, shell: &mut Shell, world: &mut World, layer: u32, text: &str) {
    let p = shell.p;
    let Some(l) = world.layer_mut(layer) else { return };
    egui::Frame::NONE.fill(p.negative.0).corner_radius(9).inner_margin(Margin::same(11)).outer_margin(Margin { left: 18, right: 14, top: 4, bottom: 8 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.add(egui::Label::new(egui::RichText::new(text).font(regular(12.3)).color(p.negative.1)).wrap());
        ui.horizontal(|ui| {
            if Button::new("Keep in Documents").show(ui, &p).clicked() {
                let info = l.source.info().clone();
                l.notes.move_to_documents(&info.location, &info.display_name);
                if l.notes.error.is_none() {
                    shell.say(format!("Saved as {}", l.notes.path.display()));
                }
            }
            if Button::new("Try again").kind(Kind::Ghost).show(ui, &p).clicked() {
                l.notes.save_now();
            }
        });
    });
}

fn edit_note(ui: &mut Ui, shell: &mut Shell, world: &mut World, layer: u32, id: &str) {
    let p = shell.p;
    let here = crate::world::saved_view(&world.camera);
    let (mut changed, mut keep, mut forget) = (false, false, false);
    let Some(notes) = world.layer_mut(layer).map(|l| &mut l.notes) else { return };
    let (saved, file) = (notes.is_saved(), notes.file_name());
    let Some(n) = notes.list.iter_mut().find(|n| n.id == id) else {
        world.note = None;
        return;
    };
    wide_row(ui, &p, |ui| {
        ui.spacing_mut().item_spacing.y = 7.0;
        let width = ui.available_width();
        let r = widgets::text_field(ui, &p, &mut n.title, "Title", width);
        if std::mem::take(&mut shell.focus_title) {
            r.request_focus();
            r.scroll_to_me(Some(Align::Center));
        }
        changed |= r.changed();
        let hint = egui::RichText::new("Text").font(regular(12.8)).color(p.faint);
        let text = egui::TextEdit::multiline(&mut n.description).hint_text(hint).desired_rows(3).desired_width(width - 18.0).margin(Margin::symmetric(9, 7));
        changed |= ui.add(text.font(regular(12.8))).changed();
        ui.horizontal(|ui| {
            let [x, y, z] = n.position;
            let place = format!("{x:.2}  {y:.2}  {z:.2}");
            ui.add(egui::Label::new(egui::RichText::new(place).font(regular(11.8)).color(p.muted)).selectable(true));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if n.view.is_some() && widgets::row_icon(ui, &p, Icon::Close, Kind::Ghost, "Forget the kept view").clicked() {
                    forget = true;
                }
                let same = n.view.as_ref() == Some(&here);
                let (text, tip) = if n.view.is_some() { ("Replace view", "Fly there shows the kept view. Keep the present one instead") } else { ("Keep view", "Fly there will show what you see now") };
                keep = ui.add_enabled_ui(!same, |ui| Button::new(text).height(26.0).show(ui, &p).on_hover_text(tip).clicked()).inner;
            });
        });
        ui.label(egui::RichText::new(format!("{} {file}", if saved { "Saved in" } else { "Saving in" })).font(regular(11.3)).color(p.faint));
    });
    if forget {
        n.view = None;
        changed = true;
    }
    if changed {
        n.updated = crate::notes::now();
        notes.touch();
    }
    if keep {
        world.keep_view(layer, id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coordinates_are_read_as_they_are_copied() {
        let place = |x, y| Some((x, y, None));
        assert_eq!(coordinates("446843.744 2472234.228"), place(446843.744, 2472234.228));
        assert_eq!(coordinates("446843.744, 2472234.228"), place(446843.744, 2472234.228));
        assert_eq!(coordinates("446843.744,2472234.228,165.1"), Some((446843.744, 2472234.228, Some(165.1))));
        assert_eq!(coordinates("446843,744 2472234,228"), place(446843.744, 2472234.228));
        assert_eq!(coordinates("446843,744; 2472234,228; 165,1"), Some((446843.744, 2472234.228, Some(165.1))));
        assert_eq!(coordinates("E: 446843.7 N: 2472234.2 Z: 165"), Some((446843.7, 2472234.2, Some(165.0))));
        assert_eq!(coordinates("446843.7\t2472234.2"), place(446843.7, 2472234.2));
        assert_eq!(coordinates("446843"), None);
        assert_eq!(coordinates("nothing here"), None);
    }

    #[test]
    fn measurements_become_a_table() {
        let m = |shape, points: &[(f64, f64, f64)]| Measurement::new(1, shape, points.iter().map(|p| DVec3::new(p.0, p.1, p.2)).collect());
        let all = [
            m(Shape::Distance, &[(0.0, 0.0, 0.0), (3.0, 0.0, 4.0)]),
            m(Shape::Area, &[(0.0, 0.0, 0.0), (3.0, 0.0, 0.0), (3.0, 4.0, 0.0)]),
            m(Shape::Circle, &[(1.0, 0.0, 0.0), (0.0, 1.0, 0.0), (-1.0, 0.0, 0.0)]),
        ];
        let t = as_table(&all);
        let lines: Vec<Vec<&str>> = t.lines().map(|l| l.split('\t').collect()).collect();
        assert!(lines.iter().all(|l| l.len() == 10));
        assert_eq!(lines[1][2..6], ["5.000", "3.000", "4.000", "53.130"]);
        assert_eq!((lines[2][2], lines[2][6], lines[3][8]), ("12.000", "6.000", "2.000"));
    }
}
