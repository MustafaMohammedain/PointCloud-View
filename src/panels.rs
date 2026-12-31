//! The panel at the right: what is seen. The open clouds, their colours, and how they are drawn.

use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, Layout, Margin, Pos2, Rect, Sense, Ui};

use crate::app::{open_menu, Shell, Wish};
use crate::colour::{class_colour, class_name, Colours, Mode, Ramp, LAYERS};
use crate::icons::{self, Icon};
use crate::layer::Layer;
use crate::settings::{Backdrop, Detail};
use crate::text;
use crate::theme::{medium, regular, stroke, Palette};
use crate::tuner::Kind as Machine;
use crate::widgets::{self, divider, fact, fold, heading, note, row, wide_row, Button, Kind, Scale};
use crate::world::{Status, World};

pub fn show(ui: &mut Ui, shell: &mut Shell, world: &mut World) {
    let p = shell.p;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add_space(4.0);
        data(ui, shell, world);
        divider(ui, &p);
        colour(ui, shell, world);
        divider(ui, &p);
        look(ui, shell, world);
        divider(ui, &p);
        if classes(ui, shell, world) {
            divider(ui, &p);
        }
        detail(ui, shell, world);
        divider(ui, &p);
        advanced(ui, shell, world);
        ui.add_space(8.0);
    });
}

// ---------------------------------------------------------------------- data

/// A line of text that ends with … where there is no more room.
pub fn short(ui: &Ui, text: impl Into<String>, font: egui::FontId, colour: Color32, room: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.into(), font, colour);
    job.wrap = egui::text::TextWrapping::truncate_at_width(room.max(10.0));
    ui.fonts(|f| f.layout_job(job))
}

/// What a click in the list of clouds asks for.
enum Order {
    Remove,
    GoTo,
    /// Show or hide it.
    Turn,
    /// Show it and nothing else, or everything again.
    Alone,
}

fn data(ui: &mut Ui, shell: &mut Shell, world: &mut World) {
    /// From this number on, a cloud has only one line.
    const COMPACT: usize = 5;
    /// Lines of the list. More are scrolled.
    const LINES: usize = 9;
    let p = shell.p;
    let count = world.layers.len();
    heading(ui, &p, if count > 1 { "Datasets" } else { "Dataset" }, |ui| {
        if let Some(i) = open_menu(ui, &p, Button::new("Add").icon(Icon::Plus), "Show another cloud together with this one") {
            shell.wishes.push(Wish::Ask(i, false));
        }
        if count >= COMPACT {
            let any = world.layers.iter().any(|l| l.visible);
            let (icon, tip) = if any { (Icon::Eye, "Hide all") } else { (Icon::EyeOff, "Show all") };
            if widgets::row_icon(ui, &p, icon, Kind::Ghost, tip).clicked() {
                world.layers.iter_mut().for_each(|l| l.visible = !any);
                world.changed_clouds();
            }
        }
    });
    let mut order = None;
    let compact = count >= COMPACT;
    let mut list = |ui: &mut Ui| {
        for l in &mut world.layers {
            if let Some(o) = dataset(ui, &p, l, count > 1, compact) {
                order = Some((l.id, o));
            }
        }
    };
    if count > LINES {
        egui::ScrollArea::vertical().id_salt("datasets").max_height(LINES as f32 * 30.0 + 14.0).auto_shrink([false, true]).show(ui, list);
    } else {
        list(ui);
    }
    let Some((id, order)) = order else { return };
    match order {
        Order::Remove => shell.wishes.push(Wish::Remove(id)),
        Order::GoTo => world.go_to_layer(id),
        Order::Turn => {
            if let Some(l) = world.layer_mut(id) {
                l.visible = !l.visible;
            }
            world.changed_clouds();
        }
        Order::Alone => {
            let already = world.layers.iter().all(|l| l.visible == (l.id == id));
            world.layers.iter_mut().for_each(|l| l.visible = already || l.id == id);
            world.changed_clouds();
        }
    }
}

/// One of the open clouds.
fn dataset(ui: &mut Ui, p: &Palette, l: &mut Layer, several: bool, compact: bool) -> Option<Order> {
    let mut order = None;
    let height = if compact { 30.0 } else { 48.0 };
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    // for many clouds, the same words would stand there again and again
    let remarks = l.unfolded || !compact;
    let more = l.unfolded || remarks && (!l.source.info().notes.is_empty() || l.source.info().thinned > 1);
    if !more && !ui.is_rect_visible(rect) {
        // one of a thousand
        return None;
    }
    ui.painter().hline(rect.x_range(), rect.top(), stroke(1.0, p.rule));
    let over = ui.rect_contains_pointer(rect);
    if l.unfolded || over {
        ui.painter().rect_filled(rect, 0.0, p.hover);
    }
    let info = l.source.info().clone();
    // in a long list the buttons only show where the pointer is
    let mut end = rect.right() - 16.0;
    if !compact || over || l.unfolded {
        let place = Rect::from_min_max(rect.min + vec2(10.0, 0.0), rect.max - vec2(10.0, 0.0));
        let mut right = ui.new_child(egui::UiBuilder::new().id_salt(l.id).max_rect(place).layout(Layout::right_to_left(Align::Center)));
        right.spacing_mut().item_spacing.x = 1.0;
        if widgets::row_icon(&mut right, p, Icon::Close, Kind::Danger, if several { "Take it out of the scene" } else { "Close it" }).clicked() {
            order = Some(Order::Remove);
        }
        if widgets::row_icon(&mut right, p, Icon::Target, Kind::Ghost, "Show all of it").clicked() {
            order = Some(Order::GoTo);
        }
        if widgets::row_icon(&mut right, p, Icon::Info, if l.unfolded { Kind::Normal } else { Kind::Ghost }, "Facts about it").clicked() {
            l.unfolded = !l.unfolded;
        }
        end = right.min_rect().left() - 6.0;
    } else {
        let r = ui.painter().text(pos2(end, rect.center().y), Align2::RIGHT_CENTER, text::count(info.point_count), regular(11.3), p.faint);
        end = r.left() - 8.0;
    }
    let mut x = rect.left() + 18.0;
    let line = if compact { rect.center().y } else { rect.top() + 16.0 };
    if several {
        let at = Rect::from_center_size(pos2(rect.left() + 23.0, rect.center().y), vec2(26.0, 26.0));
        let mut left = ui.new_child(egui::UiBuilder::new().id_salt((l.id, "eye")).max_rect(at));
        let (icon, tip) = if l.visible { (Icon::Eye, "Hide it. With Alt: show only this one.") } else { (Icon::EyeOff, "Show it. With Alt: show only this one.") };
        if widgets::row_icon(&mut left, p, icon, Kind::Ghost, tip).clicked() {
            order = Some(if ui.input(|i| i.modifiers.alt) { Order::Alone } else { Order::Turn });
        }
        ui.painter().circle_filled(pos2(rect.left() + 45.0, line), 4.0, LAYERS[l.slot as usize % LAYERS.len()]);
        x = rect.left() + 54.0;
    }
    let colour = if l.visible { p.text } else { p.faint };
    let name = short(ui, &info.display_name, medium(12.8), colour, end - x);
    ui.painter().galley(pos2(x, line - name.size().y * 0.5), name, colour);
    if !compact {
        let format = info.format_label.split(" · ").next().unwrap_or_default();
        let small = format!("{} points · {format}{}", text::count(info.point_count), if info.location.is_url() { " · from the web" } else { "" });
        let small = short(ui, small, regular(11.3), p.faint, end - x);
        ui.painter().galley(pos2(x, rect.top() + 25.0), small, p.faint);
    }
    if response.on_hover_text(info.location.to_string()).double_clicked() {
        order = Some(Order::GoTo);
    }
    for n in info.notes.iter().filter(|_| remarks) {
        note(ui, p, n, true);
    }
    if remarks && info.thinned > 1 {
        note(ui, p, "The file has more points than fit into the free memory. As a COPC file it would open at once and in full.", true);
    }
    if l.unfolded {
        facts(ui, p, l);
    }
    order
}

fn facts(ui: &mut Ui, p: &Palette, l: &Layer) {
    let info = l.source.info();
    let unit = info.crs.unit.label();
    if info.thinned > 1 {
        fact(ui, p, "Shown", &format!("1 of every {} points", info.thinned));
    }
    let s = info.bounds.size();
    let digits = if s.max_element() < 10.0 { 3 } else { 1 };
    fact(ui, p, "Extent", &format!("{:.digits$} × {:.digits$} × {:.digits$} {unit}", s.x, s.y, s.z));
    fact(ui, p, "Elevation", &format!("{:.digits$} to {:.digits$} {unit}", info.bounds.min.z, info.bounds.max.z));
    let t = l.typical() * (info.thinned as f64).sqrt();
    if t.is_finite() && t > 0.0 {
        let per = 1.0 / (t * t);
        let per = if per >= 10.0 { text::grouped(per.round() as u64) } else { format!("{per:.1}") };
        row(ui, p, "Density", "Where most of the points are", |ui| {
            let text = format!("≈ {per} per {unit}², {:.*} {unit} apart", widgets::digits_for(t).min(4) + 1, t);
            ui.add(egui::Label::new(egui::RichText::new(text).font(regular(12.8)).color(p.text)).selectable(true));
        });
    }
    let (code, name) = match (&info.crs.epsg, &info.crs.name) {
        (Some(e), n) => (format!("EPSG:{e}"), n.clone().unwrap_or_default()),
        (None, Some(n)) => ("no EPSG code".to_string(), n.clone()),
        (None, None) => ("not given".to_string(), String::new()),
    };
    row(ui, p, "Coordinate system", &name, |ui| {
        ui.add(egui::Label::new(egui::RichText::new(code).font(regular(12.8)).color(p.text)).selectable(true));
    });
    fact(ui, p, "Format", &info.format_label);
    fact(ui, p, "File size", &text::bytes(info.file_size));
    fact(ui, p, "Opened in", &text::duration(l.opened_in.as_secs_f64()));
    if info.location.is_url() {
        fact(ui, p, "Read from the server", &text::bytes(l.source.bytes_read()));
    }
    ui.add_space(6.0);
}

/// The classes of all clouds, to show and hide them. False if there is nothing to choose from.
fn classes(ui: &mut Ui, shell: &mut Shell, world: &mut World) -> bool {
    let p = &shell.p;
    if !world.layers.iter().any(|l| l.source.info().has_class) {
        return false;
    }
    // counts are exact if every format gives them
    let exact = world.visible().all(|l| l.source.info().classes.is_some() || !l.source.info().has_class);
    let mut counts = [0u64; 256];
    for l in world.visible() {
        match &l.source.info().classes {
            Some(all) => all.iter().for_each(|&(c, n)| counts[c as usize] += n),
            None => {
                // what was read so far stands for all of it
                let read: u64 = l.stream.classes.iter().sum();
                let factor = l.source.info().point_count as f64 / read.max(1) as f64;
                (0..256).for_each(|c| counts[c] += (l.stream.classes[c] as f64 * factor) as u64);
            }
        }
    }
    let known: Vec<(u8, u64)> = (0..=255u8).map(|c| (c, counts[c as usize])).filter(|c| c.1 > 0).collect();
    let hidden = world.classes.classes != [u32::MAX; 8];
    if known.len() < 2 && !hidden {
        return false;
    }
    fold(ui, p, if hidden { "Classes  ·  some hidden" } else { "Classes" }, &mut shell.classes);
    if !shell.classes {
        return true;
    }
    let set_all = |world: &mut World, on: bool| world.classes.classes = [if on { u32::MAX } else { 0 }; 8];
    wide_row(ui, p, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let small = |ui: &mut Ui, text: &str, tip: &str| Button::new(text).height(26.0).show(ui, p).on_hover_text(tip).clicked();
            if small(ui, "All", "Show all classes") {
                set_all(world, true);
            }
            if small(ui, "None", "Hide all classes") {
                set_all(world, false);
            }
            if small(ui, "Only ground", "Show only class 2") {
                set_all(world, false);
                world.classes.set_class(2, true);
            }
        });
    });
    let total: u64 = known.iter().map(|c| c.1).sum();
    for (c, n) in known {
        let mut on = world.classes.class(c);
        // the share is right early on, while a count grows as nodes are read
        let share = n as f64 / total.max(1) as f64 * 100.0;
        let amount = match exact {
            true => text::count(n),
            false if share < 0.1 => "< 0.1 %".to_string(),
            false => format!("{share:.1} %"),
        };
        row(ui, p, &class_name(c), "", |ui| {
            if widgets::switch(ui, p, &mut on, &class_name(c)).changed() {
                world.classes.set_class(c, on);
            }
            ui.add_space(2.0);
            let (r, _) = ui.allocate_exact_size(vec2(9.0, 9.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 4.5, class_colour(c));
            ui.label(egui::RichText::new(amount).font(regular(11.8)).color(p.faint));
            ui.label(egui::RichText::new(c.to_string()).font(regular(11.8)).color(p.faint));
        });
    }
    if !exact {
        note(ui, p, "Shares of the points read so far.", false);
    }
    true
}

// ---------------------------------------------------------------------- display

/// Slider with its value, and a switch in front of it that turns the whole thing on.
fn strength(ui: &mut Ui, p: &Palette, name: &str, small: &str, on: &mut bool, value: &mut f64, range: std::ops::RangeInclusive<f64>) {
    row(ui, p, name, small, |ui| {
        widgets::switch(ui, p, on, name);
        if *on {
            ui.add_space(2.0);
            widgets::slider(ui, p, value, range, true, 82.0, name).on_hover_text(format!("{:.0} %", *value * 100.0));
        }
    });
}

fn colour(ui: &mut Ui, shell: &mut Shell, world: &mut World) {
    let p = shell.p;
    let unit = world.unit();
    heading(ui, &p, "Colour by", |_| ());
    let modes = world.modes();
    wide_row(ui, &p, |ui| {
        widgets::chips(ui, &p, &mut world.colours.mode, &modes);
    });
    let mode = world.colours.mode;
    if mode.uses_ramp() {
        ramps(ui, shell);
    }
    if matches!(mode, Mode::Elevation | Mode::Glow) {
        let (mut lo, mut hi) = world.colours.elevation;
        let own = !world.auto_elevation;
        let (changed, reset) = range_rows(ui, &p, "Heights", &mut lo, &mut hi, world.heights(), unit, own);
        if changed {
            world.colours.elevation = (lo, hi);
            world.auto_elevation = false;
        }
        if let (true, Some(s)) = (reset, &world.spread) {
            world.colours.elevation = s.elevation;
            world.auto_elevation = true;
        }
    }
    if matches!(mode, Mode::Intensity | Mode::Glow) {
        let (f, o) = world.layers.first().map_or((1.0, 0.0), |l| l.source.intensity_scale());
        let (lo, hi) = world.colours.intensity;
        let (mut a, mut b) = (lo * f + o, hi * f + o);
        let most = world.spread.as_ref().map_or(65_535.0, |s| (s.intensity.1 * 2.0).clamp(255.0, 65_535.0));
        let scale = Scale::new((o, most * f + o), (o, 65_535.0 * f + o));
        let (changed, reset) = range_rows(ui, &p, "Intensities", &mut a, &mut b, scale, "", !world.auto_intensity);
        if changed {
            world.colours.intensity = ((a - o) / f, (b - o) / f);
            world.auto_intensity = false;
        }
        if let (true, Some(s)) = (reset, &world.spread) {
            world.colours.intensity = s.intensity;
            world.auto_intensity = true;
        }
    }
    if mode.uses_ramp() {
        more_colour(ui, shell, world);
    }
}

/// What is needed now and then: another direction, steps, repetition.
fn more_colour(ui: &mut Ui, shell: &mut Shell, world: &mut World) {
    let p = shell.p;
    row(ui, &p, "More options", "", |ui| {
        let (icon, tip) = if shell.more_colour { (Icon::Down, "Fold them away") } else { (Icon::Right, "Reversed, even steps, repeated") };
        if widgets::row_icon(ui, &p, icon, Kind::Ghost, tip).clicked() {
            shell.more_colour = !shell.more_colour;
        }
    });
    if !shell.more_colour {
        return;
    }
    let s = &mut shell.settings;
    row(ui, &p, "Reversed", "", |ui| {
        widgets::switch(ui, &p, &mut s.reverse, "Reversed");
    });
    row(ui, &p, "Even steps", "", |ui| {
        let mut n = s.steps.max(2) as f64;
        value(ui, &p, &if s.steps < 3 { "off".to_string() } else { s.steps.to_string() });
        if widgets::slider(ui, &p, &mut n, 2.0..=32.0, true, 110.0, "Even steps").changed() {
            s.steps = if n < 2.5 { 0 } else { n.round() as u32 };
        }
    });
    if matches!(world.colours.mode, Mode::Elevation | Mode::Glow) {
        row(ui, &p, "Repeat", "Shows small differences in height", |ui| {
            let r = &mut world.colours.repeat;
            value(ui, &p, &if *r < 1.5 { "off".to_string() } else { format!("{r:.0} ×") });
            if widgets::slider(ui, &p, r, 1.0..=60.0, true, 110.0, "Repeat").changed() {
                *r = r.round();
            }
        });
    }
}

fn look(ui: &mut Ui, shell: &mut Shell, world: &mut World) {
    let p = shell.p;
    let unit = world.unit();
    let s = &mut shell.settings;
    heading(ui, &p, "Look", |_| ());
    strength(ui, &p, "Depth shading", "Makes edges stand out", &mut s.shading, &mut s.shading_strength, 0.1..=3.0);
    strength(ui, &p, "Relief light", "Shows the shape of the ground", &mut s.relief, &mut s.relief_strength, 0.1..=1.0);
    row(ui, &p, "Contour lines", &world.contours(s).map_or(String::new(), |v| format!("Every {} {unit}", trimmed(v, 3))), |ui| {
        widgets::switch(ui, &p, &mut s.contours, "Contour lines");
        if s.contours {
            const EVERY: [(f64, &str); 10] = [
                (0.0, "Auto"), (0.1, "0.1"), (0.25, "0.25"), (0.5, "0.5"), (1.0, "1"), (2.0, "2"), (5.0, "5"), (10.0, "10"), (20.0, "20"), (50.0, "50"),
            ];
            ui.add_space(2.0);
            widgets::choice(ui, "interval", &mut s.contour_interval, &EVERY, 64.0);
        }
    });
    row(ui, &p, "Point size", "", |ui| {
        if s.adaptive {
            value(ui, &p, &format!("{:.0} %", s.fill * 100.0));
            let r = widgets::slider(ui, &p, &mut s.fill, 0.3..=3.0, true, 122.0, "Point size");
            if r.on_hover_text("Smaller points show more shape, and at 100 % they touch each other. Double-click for 50 %.").double_clicked() {
                s.fill = 0.5;
            }
        } else {
            value(ui, &p, &format!("{:.1} px", s.size));
            widgets::slider(ui, &p, &mut s.size, 1.0..=12.0, true, 122.0, "Point size");
        }
    });
    row(ui, &p, "Hide lonely points", "Dust, birds and noise far from any surface", |ui| {
        widgets::switch(ui, &p, &mut s.hide_alone, "Hide lonely points");
    });
    row(ui, &p, "Background", "", |ui| {
        const ALL: [(Backdrop, &str); 5] =
            [(Backdrop::Studio, "Studio"), (Backdrop::Sky, "Sky"), (Backdrop::Window, "Plain"), (Backdrop::Black, "Black"), (Backdrop::White, "White")];
        widgets::choice(ui, "background", &mut s.backdrop, &ALL, 104.0);
    });
}

fn detail(ui: &mut Ui, shell: &mut Shell, world: &mut World) {
    let p = shell.p;
    heading(ui, &p, "Detail", |_| ());
    wide_row(ui, &p, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        let width = ui.available_width();
        let s = &mut shell.settings;
        let before = s.detail;
        widgets::segments(ui, &p, &mut s.detail, &[(Detail::Auto, "Automatic"), (Detail::Highest, "Highest"), (Detail::Own, "My own")], width);
        if s.detail == Detail::Own && before != Detail::Own {
            // start from what was chosen so far
            let a = world.amount;
            (s.budget, s.spacing, s.memory) = ((a.points as f64 / 1e6).round().max(1.0), a.spacing.max(0.3), a.memory as f64 / 1048576.0);
            shell.advanced = true;
        }
        let text = explain(shell, world);
        ui.add(egui::Label::new(egui::RichText::new(text).font(regular(11.8)).color(p.faint)).wrap());
    });
}

/// What the chosen detail means on this computer.
fn explain(shell: &Shell, world: &World) -> String {
    let a = world.amount;
    let machine = &shell.tuner.machine;
    let card = match machine.kind {
        Machine::Card => format!("{} of {}", text::bytes(a.memory as u64), machine.card.map_or("the card's memory".into(), |c| format!("{} on the card", text::bytes(c)))),
        _ => format!("{} of {} memory", text::bytes(a.memory as u64), text::bytes(machine.memory)),
    };
    let points = text::count(a.points as u64);
    match shell.settings.detail {
        Detail::Own => format!("Your numbers are under Advanced: up to {points} points, one every {:.1} px, {card}.", a.spacing),
        _ if a.spacing <= crate::tuner::ALL => format!("This data is small enough to draw all of its points. Set aside for them: {card}."),
        d => {
            let aim = match d {
                Detail::Highest => format!("A point every {:.1} px, finer than the screen", a.spacing),
                _ if a.spacing <= 1.0 => "A point for every pixel".to_string(),
                _ => format!("A point every {:.1} px", a.spacing),
            };
            format!("{aim}, up to {points} at once. Set aside for them: {card}. Chosen for this computer, the size of the data and where it comes from.")
        }
    }
}

fn ramps(ui: &mut Ui, shell: &mut Shell) {
    let p = shell.p;
    // the classic ones are folded away, unless one of them is in use
    let classic = Ramp::CLASSIC.iter().any(|r| r.0 == shell.settings.ramp);
    let open = shell.classic || classic;
    let s = &mut shell.settings;
    let (reverse, steps) = (s.reverse, s.steps);
    let mut tiles = |ui: &mut Ui, all: &[(Ramp, &str)]| {
        const COLUMNS: usize = 4;
        let gap = 4.0;
        let width = ((ui.available_width() - gap * (COLUMNS - 1) as f32) / COLUMNS as f32).floor();
        ui.spacing_mut().item_spacing = vec2(gap, 3.0);
        for line in all.chunks(COLUMNS) {
            ui.horizontal(|ui| {
                for (ramp, name) in line {
                    let shade = |t: f32| Colours::shade(*ramp, reverse, steps, t);
                    if widgets::ramp_tile(ui, &p, vec2(width, 40.0), shade, name, s.ramp == *ramp).clicked() {
                        s.ramp = *ramp;
                    }
                }
            });
        }
    };
    let mut toggle = false;
    wide_row(ui, &p, |ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        tiles(ui, &Ramp::OWN);
        ui.add_space(3.0);
        let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::click());
        let colour = if response.hovered() { p.text } else { p.muted };
        let end = ui.painter().text(r.left_center() + vec2(3.0, 0.0), Align2::LEFT_CENTER, "Classic", regular(11.6), colour).right();
        icons::paint(ui.painter(), if open { Icon::Down } else { Icon::Right }, pos2(end + 10.0, r.center().y + 0.5), 12.0, colour);
        toggle = response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
        if open {
            tiles(ui, &Ramp::CLASSIC);
        }
    });
    if toggle {
        shell.classic = !shell.classic;
    }
}

fn advanced(ui: &mut Ui, shell: &mut Shell, world: &mut World) {
    let p = shell.p;
    fold(ui, &p, "Advanced", &mut shell.advanced);
    if !shell.advanced {
        return;
    }
    let (most_points, most_memory) = (shell.tuner.machine.most_points(), shell.tuner.machine.most_memory());
    let s = &mut shell.settings;
    if s.detail == Detail::Own {
        row(ui, &p, "Points at once", "", |ui| {
            value(ui, &p, &format!("{:.*} M", if s.budget < 10.0 { 1 } else { 0 }, s.budget));
            widgets::slider(ui, &p, &mut s.budget, 0.5..=most_points, true, 110.0, "Points at once");
        });
        row(ui, &p, "Finest spacing", "", |ui| {
            value(ui, &p, &format!("{:.1} px", s.spacing));
            widgets::slider(ui, &p, &mut s.spacing, 0.3..=6.0, true, 110.0, "Finest spacing");
        });
        row(ui, &p, "Memory for points", "", |ui| {
            value(ui, &p, &format!("{:.1} GB", s.memory / 1024.0));
            widgets::slider(ui, &p, &mut s.memory, 256.0..=most_memory, true, 110.0, "Memory for points");
        });
    }
    row(ui, &p, "Smooth movement", "Fewer points while you move, if needed", |ui| {
        widgets::switch(ui, &p, &mut s.smooth, "Smooth movement");
    });
    row(ui, &p, "Fit size to spacing", "Off: all points have the same size", |ui| {
        widgets::switch(ui, &p, &mut s.adaptive, "Fit size to spacing");
    });
    if s.adaptive {
        row(ui, &p, "Close small gaps", "Fills holes between points of a surface", |ui| {
            widgets::switch(ui, &p, &mut s.close_gaps, "Close small gaps");
        });
    }
    row(ui, &p, "Round points", "", |ui| {
        widgets::switch(ui, &p, &mut s.round, "Round points");
    });
    row(ui, &p, "Brightness", "", |ui| {
        let mut v = world.colours.brightness as f64;
        value(ui, &p, &format!("{:.0} %", v * 100.0));
        if widgets::slider(ui, &p, &mut v, 0.4..=2.5, true, 110.0, "Brightness").changed() {
            world.colours.brightness = v as f32;
        }
    });
    row(ui, &p, "Pick at full density", "Reads the finest points under the cursor first", |ui| {
        widgets::switch(ui, &p, &mut s.full_density, "Pick at full density");
    });
    row(ui, &p, "Suggest COPC", "When a file has to be read completely", |ui| {
        widgets::switch(ui, &p, &mut s.suggest_copc, "Suggest COPC");
    });
    divider(ui, &p);
    fold(ui, &p, "Statistics", &mut shell.statistics);
    if shell.statistics {
        stats(ui, shell, world);
    }
}

pub fn value(ui: &mut Ui, p: &Palette, text: &str) {
    let (r, _) = ui.allocate_exact_size(vec2(48.0, 20.0), Sense::hover());
    ui.painter().text(r.right_center(), Align2::RIGHT_CENTER, text, regular(12.3), p.text);
}

/// Slider and numbers for a range. Returns (changed, back to automatic).
#[allow(clippy::too_many_arguments)]
pub fn range_rows(ui: &mut Ui, p: &Palette, name: &str, lo: &mut f64, hi: &mut f64, scale: Scale, unit: &str, own: bool) -> (bool, bool) {
    let limits = scale.ends;
    let span = scale.shown.1 - scale.shown.0;
    let digits = if span < 1.0 { 4 } else if span < 20.0 { 2 } else { 1 };
    let (mut changed, mut reset) = (false, false);
    wide_row(ui, p, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        if !name.is_empty() {
            ui.label(egui::RichText::new(name).font(regular(12.8)).color(p.text_2));
        }
        let width = ui.available_width();
        changed |= widgets::range_slider(ui, p, lo, hi, scale, width).changed();
        ui.horizontal(|ui| {
            changed |= widgets::number(ui, lo, limits.0..=*hi, span / 500.0, digits, unit, 100.0).changed();
            ui.label(egui::RichText::new("to").font(regular(12.3)).color(p.faint));
            changed |= widgets::number(ui, hi, *lo..=limits.1, span / 500.0, digits, unit, 100.0).changed();
            if own {
                reset = Button::new("Auto").kind(Kind::Ghost).show(ui, p).on_hover_text("Fit to the data again").clicked();
            }
        });
    });
    (changed, reset)
}

fn stats(ui: &mut Ui, shell: &mut Shell, world: &mut World) {
    let p = shell.p;
    let speed = &shell.speed;
    egui::Frame::NONE.inner_margin(Margin { left: 18, right: 14, top: 8, bottom: 12 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let half = ui.available_width() * 0.5;
            let mut figure = |value: String, name: &str| {
                let (r, _) = ui.allocate_exact_size(vec2(half - 8.0, 50.0), Sense::hover());
                ui.painter().text(r.left_top(), Align2::LEFT_TOP, value, crate::theme::light(28.0), p.text);
                ui.painter().text(r.left_bottom(), Align2::LEFT_BOTTOM, name, regular(11.8), p.muted);
            };
            figure(speed.rate().map_or("–".into(), |r| format!("{r:.0}")), "pictures per second");
            figure(text::count(world.drawn_points() as u64), "points in view");
        });
        ui.add_space(12.0);
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 64.0), Sense::hover());
        chart(ui, &p, r, speed.history());
        ui.add_space(5.0);
        let text = if speed.rate().is_some() { "Time per picture while something moves" } else { "Move the view to measure the speed. At rest nothing is drawn again." };
        let r = ui.label(egui::RichText::new(text).font(regular(11.3)).color(p.faint)).rect;
        if let (Some(_), Some(ms)) = (speed.rate(), speed.history().last()) {
            ui.painter().text(pos2(ui.max_rect().right(), r.center().y), Align2::RIGHT_CENTER, format!("{ms:.0} ms"), regular(11.3), p.muted);
        }
    });
    let sum = |f: &dyn Fn(&Layer) -> usize| world.layers.iter().map(f).sum::<usize>();
    let nodes = sum(&|l| l.selection.nodes.len());
    let all = sum(&|l| l.source.tree().len());
    fact(ui, &p, "Nodes in view", &format!("{} of {}", text::grouped(nodes as u64), text::grouped(all as u64)));
    let kept = sum(&|l| l.stream.len());
    fact(ui, &p, "In memory", &format!("{} in {} node{}", text::bytes(sum(&|l| l.stream.bytes()) as u64), text::grouped(kept as u64), text::s(kept)));
    let lost = sum(&|l| l.stream.lost());
    if lost > 0 {
        fact(ui, &p, "Unreadable nodes", &text::grouped(lost as u64));
    }
    if let Some((nodes, bytes)) = shell.loading.rate() {
        row(ui, &p, "Loading", "Per second, the last time that nodes were missing", |ui| {
            let much = if bytes >= 1.0 { format!(", {}", text::bytes(bytes as u64)) } else { String::new() };
            ui.label(egui::RichText::new(format!("{} nodes{much}", text::grouped(nodes.round() as u64))).font(regular(12.8)).color(p.text));
        });
    }
    let pace = shell.tuner.pace();
    if shell.tuner.measured > 0 {
        row(ui, &p, "Card's speed", "Time for a million small and large points", |ui| {
            ui.label(egui::RichText::new(format!("{:.2} and {:.1} ms", pace.dots, pace.discs)).font(regular(12.8)).color(p.text));
        });
    }
    fact(ui, &p, "Card", &shell.graphics.0);
    fact(ui, &p, "Interface", &shell.graphics.1);
}

fn chart(ui: &Ui, p: &Palette, rect: Rect, values: &[f32]) {
    ui.painter().rect_filled(rect, 8.0, p.raised);
    if values.len() < 2 {
        return;
    }
    let most = values.iter().copied().fold(34.0f32, f32::max) * 1.1;
    let at = |i: usize, v: f32| -> Pos2 {
        let x = rect.left() + rect.width() * i as f32 / (values.len() - 1) as f32;
        pos2(x, rect.bottom() - (v / most).min(1.0) * (rect.height() - 8.0) - 3.0)
    };
    // 60 pictures per second
    let y = at(0, 16.7).y;
    ui.painter().extend(egui::Shape::dashed_line(&[pos2(rect.left() + 6.0, y), pos2(rect.right() - 6.0, y)], stroke(1.0, p.control), 3.0, 4.0));
    let points: Vec<Pos2> = values.iter().enumerate().map(|(i, v)| at(i, *v)).collect();
    ui.painter().add(egui::Shape::line(points, stroke(1.6, p.accent)));
}

// ---------------------------------------------------------------------- the selected point

/// The values of the selected point, on a card that floats over the view.
pub fn selected_point(ui: &mut Ui, shell: &mut Shell, world: &mut World) {
    let p = shell.p;
    let unit = world.unit();
    let several = world.layers.len() > 1;
    let Some(s) = &world.selected else { return };
    let name = world.layer(s.hit.layer).filter(|_| several).map(|l| l.name().to_string());
    let pos = s.details.as_ref().map_or(s.hit.pos, |d| d.pos);
    let (mut clear, mut look) = (false, false);
    ui.spacing_mut().item_spacing = vec2(8.0, 3.0);
    ui.horizontal(|ui| {
        ui.add_space(6.0);
        ui.label(egui::RichText::new("Point").font(medium(13.0)).color(p.text));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            clear = widgets::row_icon(ui, &p, Icon::Close, Kind::Ghost, "Close (Esc)").clicked();
            if widgets::row_icon(ui, &p, Icon::Copy, Kind::Ghost, "Copy the coordinates").clicked() {
                ui.ctx().copy_text(format!("{:.3}, {:.3}, {:.3}", pos.x, pos.y, pos.z));
                shell.say("Coordinates copied");
            }
            look = widgets::row_icon(ui, &p, Icon::Target, Kind::Ghost, "Put it in the middle of the view").clicked();
        });
    });
    let line = |ui: &mut Ui, name: &str, value: String, colour: Option<Color32>| {
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            let (r, _) = ui.allocate_exact_size(vec2(70.0, 18.0), Sense::hover());
            ui.painter().text(r.left_center(), Align2::LEFT_CENTER, name, regular(12.0), p.muted);
            if let Some(c) = colour {
                let (r, _) = ui.allocate_exact_size(vec2(18.0, 12.0), Sense::hover());
                ui.painter().rect_filled(r, 4.0, c);
            }
            ui.add(egui::Label::new(egui::RichText::new(value).font(regular(12.4)).color(p.text)).selectable(true).truncate());
        });
    };
    line(ui, "East", format!("{} {unit}", grouped_decimal(pos.x, 3)), None);
    line(ui, "North", format!("{} {unit}", grouped_decimal(pos.y, 3)), None);
    line(ui, "Elevation", format!("{} {unit}", grouped_decimal(pos.z, 3)), None);
    match &s.details {
        Some(d) => {
            if let Some(c) = d.class {
                line(ui, "Class", format!("{} · {c}", class_name(c)), None);
            }
            if let Some(i) = d.intensity {
                line(ui, "Intensity", trimmed(i, 4), None);
            }
            if let (Some(n), Some(all)) = (d.return_number, d.returns) {
                line(ui, "Return", format!("{n} of {all}"), None);
            }
            if let Some(c) = d.rgb {
                let wide = c.iter().any(|v| *v > 255);
                let small = c.map(|v| if wide { (v >> 8) as u8 } else { v as u8 });
                line(ui, "Colour", format!("{}, {}, {}", c[0], c[1], c[2]), Some(Color32::from_rgb(small[0], small[1], small[2])));
            }
            if let Some(t) = d.gps_time {
                line(ui, "GPS time", trimmed(t, 6), None);
            }
            if let Some(v) = d.scan_angle {
                line(ui, "Scan angle", format!("{}°", trimmed(v, 2)), None);
            }
            if let Some(v) = d.source_id {
                line(ui, "Flight line", v.to_string(), None);
            }
            if let Some(v) = d.user_data.filter(|v| *v != 0) {
                line(ui, "User data", v.to_string(), None);
            }
        }
        None => line(ui, "", "Reading its values…".into(), None),
    }
    if let Some(n) = name {
        line(ui, "Dataset", n, None);
    }
    ui.add_space(4.0);
    if clear {
        world.selected = None;
    } else if look {
        world.look_at(pos);
    }
}

/// 2 458 150.123 with thin gaps: long coordinates are hard to read otherwise.
fn grouped_decimal(v: f64, digits: usize) -> String {
    let t = format!("{:.digits$}", v.abs());
    let (whole, rest) = t.split_once('.').unwrap_or((&t, ""));
    let whole = text::grouped(whole.parse().unwrap_or(0));
    format!("{}{whole}{}{rest}", if v < 0.0 { "−" } else { "" }, if rest.is_empty() { "" } else { "." })
}

/// A number without zeros at its end.
pub fn trimmed(v: f64, digits: usize) -> String {
    let t = format!("{v:.digits$}");
    if t.contains('.') { t.trim_end_matches('0').trim_end_matches('.').to_string() } else { t }
}

/// How complete the picture is, in one or two words and with an explanation.
pub fn status(world: &World) -> (&'static str, String) {
    match world.status {
        Status::Full => ("Full detail", "There is a point for every pixel, or the data has no more".into()),
        Status::Loading => {
            let (mut there, mut all) = (0, 0);
            for l in world.visible() {
                all += l.selection.nodes.len();
                there += l.selection.nodes.iter().filter(|k| l.stream.peek(k).is_some() || !l.has_points(k)).count();
            }
            ("Loading", format!("{:.0} %", there as f64 / all.max(1) as f64 * 100.0))
        }
        Status::Moving => ("Simplified", "Fewer points while you move. The rest comes when the view stands still".into()),
        Status::Limited => ("Simplified", "The limit for the number of points is reached. The finest points are left out".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_easy_to_read() {
        assert_eq!(grouped_decimal(2_458_150.1234, 3), "2,458,150.123");
        assert_eq!(grouped_decimal(-12.5, 1), "−12.5");
        assert_eq!((trimmed(12.500, 3), trimmed(120.0, 2), trimmed(7.0, 0)), ("12.5".into(), "120".into(), "7".into()));
    }
}
