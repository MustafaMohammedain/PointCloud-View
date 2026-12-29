//! The card at the right: facts about the cloud, display options, findings, tools and statistics.

use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, Layout, Margin, Pos2, Rect, Sense, Ui};
use glam::DVec3;

use crate::app::{Shell, Tab, ToastAction};
use crate::cloud::{Cloud, Tool};
use crate::colour::{self, class_colour, class_name, Mode, Ramp};
use crate::findings::{CATEGORIES, SEVERITIES};
use crate::icons::Icon;
use crate::octree::Aabb;
use crate::settings::Backdrop;
use crate::text;
use crate::theme::{medium, regular, stroke, Palette};
use crate::view3d::{choose_tool, toggle_slice};
use crate::widgets::{self, divider, fact, heading, note, row, tag, wide_row, Button, Kind, Scale};

pub fn show(ui: &mut Ui, shell: &mut Shell, cloud: &mut Cloud) {
    let p = shell.p;
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::hover());
    ui.painter().hline(head.x_range(), head.bottom() - 0.5, stroke(1.0, p.border));
    let place = Rect::from_center_size(head.center(), vec2(head.width() - 24.0, 30.0));
    let tabs = [(Tab::Data, "Data"), (Tab::Display, "Display"), (Tab::Findings, "Findings"), (Tab::Tools, "Tools"), (Tab::Stats, "Stats")];
    widgets::segments(&mut ui.new_child(egui::UiBuilder::new().max_rect(place)), &p, &mut shell.tab, &tabs, place.width());
    egui::ScrollArea::vertical().id_salt(shell.tab as u8).auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        match shell.tab {
            Tab::Data => data(ui, shell, cloud),
            Tab::Display => display(ui, shell, cloud),
            Tab::Findings => findings(ui, shell, cloud),
            Tab::Tools => tools(ui, shell, cloud),
            Tab::Stats => stats(ui, shell, cloud),
        }
        ui.add_space(8.0);
    });
}

fn data(ui: &mut Ui, shell: &mut Shell, cloud: &mut Cloud) {
    let p = shell.p;
    let info = cloud.source.info().clone();
    let unit = cloud.unit();
    egui::Frame::NONE.inner_margin(Margin { left: 18, right: 14, top: 13, bottom: 10 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 7.0;
        ui.add(egui::Label::new(egui::RichText::new(&info.display_name).font(medium(15.0)).color(p.text)).truncate())
            .on_hover_text(info.location.to_string());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            tag(ui, &info.format_label, p.neutral);
            if info.location.is_url() {
                tag(ui, "streamed", p.neutral);
            }
        });
    });
    fact(ui, &p, "Points", &text::grouped(info.point_count));
    if info.thinned > 1 {
        fact(ui, &p, "Shown", &format!("1 of every {} points", info.thinned));
    }
    let s = info.bounds.size();
    let digits = if s.max_element() < 10.0 { 3 } else { 1 };
    fact(ui, &p, "Extent", &format!("{:.digits$} × {:.digits$} × {:.digits$} {unit}", s.x, s.y, s.z));
    fact(ui, &p, "Elevation", &format!("{:.digits$} to {:.digits$} {unit}", info.bounds.min.z, info.bounds.max.z));
    let (code, name) = match (&info.crs.epsg, &info.crs.name) {
        (Some(e), n) => (format!("EPSG:{e}"), n.clone().unwrap_or_default()),
        (None, Some(n)) => ("no EPSG code".to_string(), n.clone()),
        (None, None) => ("not given".to_string(), String::new()),
    };
    row(ui, &p, "Coordinate system", &name, |ui| {
        ui.add(egui::Label::new(egui::RichText::new(code).font(regular(12.8)).color(p.text)).selectable(true));
    });
    fact(ui, &p, "File size", &text::bytes(info.file_size));
    fact(ui, &p, "Opened in", &text::duration(cloud.opened_in.as_secs_f64()));
    for n in &info.notes {
        ui.add_space(4.0);
        note(ui, &p, n, true);
    }
    if info.thinned > 1 {
        ui.add_space(4.0);
        note(ui, &p, "The file has more points than fit into the free memory. As a COPC file it would open at once and in full.", true);
    }
    divider(ui, &p);

    if cloud.selected.is_some() {
        selected_point(ui, shell, cloud);
        divider(ui, &p);
    }
    if info.has_class {
        classes(ui, &p, cloud);
    }
}

fn selected_point(ui: &mut Ui, shell: &mut Shell, cloud: &mut Cloud) {
    let p = shell.p;
    let unit = cloud.unit();
    let Some(s) = &cloud.selected else { return };
    let pos = s.details.as_ref().map_or(s.hit.pos, |d| d.pos);
    let (mut clear, mut look) = (false, false);
    heading(ui, &p, "Selected point", |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        clear = widgets::row_icon(ui, &p, Icon::Close, Kind::Ghost, "Clear (Esc)").clicked();
        if widgets::row_icon(ui, &p, Icon::Copy, Kind::Ghost, "Copy the coordinates").clicked() {
            ui.ctx().copy_text(format!("{:.3}, {:.3}, {:.3}", pos.x, pos.y, pos.z));
            shell.say("Coordinates copied");
        }
        look = widgets::row_icon(ui, &p, Icon::Target, Kind::Ghost, "Put it in the middle of the view").clicked();
    });
    let coordinate = |ui: &mut Ui, name: &str, v: f64| {
        row(ui, &p, name, "", |ui| {
            let text = egui::RichText::new(format!("{} {unit}", grouped_decimal(v, 3))).font(regular(12.9)).color(p.text);
            ui.add(egui::Label::new(text).selectable(true));
        });
    };
    coordinate(ui, "East", pos.x);
    coordinate(ui, "North", pos.y);
    coordinate(ui, "Elevation", pos.z);
    match &s.details {
        Some(d) => {
            if let Some(c) = d.class {
                fact(ui, &p, "Class", &format!("{} · {c}", class_name(c)));
            }
            if let Some(i) = d.intensity {
                fact(ui, &p, "Intensity", &trimmed(i, 4));
            }
            if let (Some(n), Some(all)) = (d.return_number, d.returns) {
                fact(ui, &p, "Return", &format!("{n} of {all}"));
            }
            if let Some(c) = d.rgb {
                row(ui, &p, "Colour", "", |ui| {
                    let wide = c.iter().any(|v| *v > 255);
                    let small = c.map(|v| if wide { (v >> 8) as u8 } else { v as u8 });
                    let (r, _) = ui.allocate_exact_size(vec2(22.0, 16.0), Sense::hover());
                    ui.painter().rect_filled(r, 5.0, Color32::from_rgb(small[0], small[1], small[2]));
                    ui.label(egui::RichText::new(format!("{}, {}, {}", c[0], c[1], c[2])).font(regular(12.8)).color(p.text));
                });
            }
            if let Some(t) = d.gps_time {
                fact(ui, &p, "GPS time", &trimmed(t, 6));
            }
            if let Some(v) = d.scan_angle {
                fact(ui, &p, "Scan angle", &format!("{}°", trimmed(v, 2)));
            }
            if let Some(v) = d.source_id {
                fact(ui, &p, "Point source", &v.to_string());
            }
            if let Some(v) = d.user_data.filter(|v| *v != 0) {
                fact(ui, &p, "User data", &v.to_string());
            }
        }
        None => note(ui, &p, "Reading its values…", false),
    }
    if clear {
        cloud.selected = None;
    } else if look {
        cloud.look_at(pos);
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
fn trimmed(v: f64, digits: usize) -> String {
    let t = format!("{v:.digits$}");
    if t.contains('.') { t.trim_end_matches('0').trim_end_matches('.').to_string() } else { t }
}

fn classes(ui: &mut Ui, p: &Palette, cloud: &mut Cloud) {
    let whole = cloud.source.info().classes.clone();
    let known: Vec<(u8, u64)> = match &whole {
        Some(c) => c.clone(),
        None => (0..=255u8).map(|c| (c, cloud.stream.classes[c as usize])).filter(|c| c.1 > 0).collect(),
    };
    let set_all = |cloud: &mut Cloud, on: bool| cloud.classes.classes = [if on { u32::MAX } else { 0 }; 8];
    heading(ui, p, "Classes", |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let small = |ui: &mut Ui, text: &str, tip: &str| Button::new(text).kind(Kind::Ghost).height(26.0).show(ui, p).on_hover_text(tip).clicked();
        if small(ui, "Ground", "Show only the ground (class 2)") {
            set_all(cloud, false);
            cloud.classes.set_class(2, true);
        }
        if small(ui, "None", "Hide all classes") {
            set_all(cloud, false);
        }
        if small(ui, "All", "Show all classes") {
            set_all(cloud, true);
        }
    });
    if known.is_empty() {
        note(ui, p, "Reading points…", false);
        return;
    }
    let total: u64 = known.iter().map(|c| c.1).sum();
    for (c, n) in known {
        let mut on = cloud.classes.class(c);
        // the share is right early on, while a count grows as nodes are read
        let share = n as f64 / total.max(1) as f64 * 100.0;
        let amount = match whole {
            Some(_) => text::count(n),
            None if share < 0.1 => "< 0.1 %".to_string(),
            None => format!("{share:.1} %"),
        };
        row(ui, p, &class_name(c), "", |ui| {
            if widgets::switch(ui, p, &mut on, &class_name(c)).changed() {
                cloud.classes.set_class(c, on);
            }
            ui.add_space(2.0);
            let (r, _) = ui.allocate_exact_size(vec2(9.0, 9.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 4.5, class_colour(c));
            ui.label(egui::RichText::new(amount).font(regular(11.8)).color(p.faint));
            ui.label(egui::RichText::new(c.to_string()).font(regular(11.8)).color(p.faint));
        });
    }
    if whole.is_none() {
        note(ui, p, "Shares of the points read so far.", false);
    }
}

fn display(ui: &mut Ui, shell: &mut Shell, cloud: &mut Cloud) {
    let p = shell.p;
    let info = cloud.source.info().clone();
    let unit = cloud.unit();
    heading(ui, &p, "Colour", |_| ());
    wide_row(ui, &p, |ui| {
        let mut modes: Vec<(Mode, &str)> = Vec::new();
        if info.has_rgb {
            modes.push((Mode::Rgb, "RGB"));
        }
        modes.push((Mode::Elevation, "Height"));
        if info.has_intensity {
            modes.push((Mode::Intensity, "Intensity"));
        }
        if info.has_class {
            modes.push((Mode::Class, "Class"));
        }
        if info.has_returns {
            modes.push((Mode::Returns, "Return"));
        }
        let width = ui.available_width();
        widgets::segments(ui, &p, &mut cloud.colours.mode, &modes, width);
    });
    if matches!(cloud.colours.mode, Mode::Elevation | Mode::Intensity) {
        row(ui, &p, "Colours", "", |ui| {
            if widgets::choice(ui, "ramp", &mut shell.settings.ramp, &Ramp::ALL, 132.0) {
                cloud.colours.ramp = shell.settings.ramp;
            }
            let (r, _) = ui.allocate_exact_size(vec2(56.0, 12.0), Sense::hover());
            for i in 0..28 {
                let x = r.left() + i as f32 * 2.0;
                ui.painter().rect_filled(Rect::from_min_size(pos2(x, r.top()), vec2(2.05, 12.0)), 0.0, shell.settings.ramp.at(i as f32 / 27.0));
            }
        });
        if cloud.colours.mode == Mode::Elevation {
            let (mut lo, mut hi) = cloud.colours.elevation;
            let own = !cloud.auto_elevation;
            let (changed, reset) = range_rows(ui, &p, &mut lo, &mut hi, cloud.heights(), unit, own);
            if changed {
                cloud.colours.elevation = (lo, hi);
                cloud.auto_elevation = false;
            }
            if let (true, Some(s)) = (reset, &cloud.spread) {
                cloud.colours.elevation = s.elevation;
                cloud.auto_elevation = true;
            }
        } else {
            let (f, o) = cloud.source.intensity_scale();
            let (lo, hi) = cloud.colours.intensity;
            let (mut a, mut b) = (lo * f + o, hi * f + o);
            let most = cloud.spread.as_ref().map_or(65_535.0, |s| (s.intensity.1 * 2.0).clamp(255.0, 65_535.0));
            let scale = Scale::new((o, most * f + o), (o, 65_535.0 * f + o));
            let (changed, reset) = range_rows(ui, &p, &mut a, &mut b, scale, "", !cloud.auto_intensity);
            if changed {
                cloud.colours.intensity = ((a - o) / f, (b - o) / f);
                cloud.auto_intensity = false;
            }
            if let (true, Some(s)) = (reset, &cloud.spread) {
                cloud.colours.intensity = s.intensity;
                cloud.auto_intensity = true;
            }
        }
    }
    row(ui, &p, "Brightness", "", |ui| {
        let mut v = cloud.colours.brightness as f64;
        value(ui, &p, &format!("{:.0} %", v * 100.0));
        if widgets::slider(ui, &p, &mut v, 0.4..=2.5, true, 130.0, "Brightness").changed() {
            cloud.colours.brightness = v as f32;
        }
    });
    divider(ui, &p);

    let s = &mut shell.settings;
    heading(ui, &p, "Points", |_| ());
    row(ui, &p, "Close the gaps", "Points get as large as the space around them", |ui| {
        widgets::switch(ui, &p, &mut s.adaptive, "Close the gaps");
    });
    row(ui, &p, "Size", "", |ui| {
        if s.adaptive {
            value(ui, &p, &format!("{:.0} %", s.fill * 100.0));
            widgets::slider(ui, &p, &mut s.fill, 0.3..=3.0, true, 130.0, "Size");
        } else {
            value(ui, &p, &format!("{:.1} px", s.size));
            widgets::slider(ui, &p, &mut s.size, 1.0..=12.0, true, 130.0, "Size");
        }
    });
    row(ui, &p, "Round", "", |ui| {
        widgets::switch(ui, &p, &mut s.round, "Round points");
    });
    row(ui, &p, "Depth shading", "Makes edges and shapes stand out", |ui| {
        widgets::switch(ui, &p, &mut s.shading, "Depth shading");
    });
    if s.shading {
        row(ui, &p, "Strength", "", |ui| {
            value(ui, &p, &format!("{:.0} %", s.shading_strength * 100.0));
            widgets::slider(ui, &p, &mut s.shading_strength, 0.1..=3.0, true, 130.0, "Strength");
        });
    }
    row(ui, &p, "Background", "", |ui| {
        widgets::segments(ui, &p, &mut s.backdrop, &[(Backdrop::Window, "Window"), (Backdrop::Black, "Black"), (Backdrop::White, "White")], 0.0);
    });
    divider(ui, &p);

    heading(ui, &p, "Detail", |_| ());
    row(ui, &p, "Points at once", "", |ui| {
        value(ui, &p, &format!("{:.*} M", if s.budget < 10.0 { 1 } else { 0 }, s.budget));
        widgets::slider(ui, &p, &mut s.budget, 0.5..=60.0, true, 120.0, "Points at once");
    });
    row(ui, &p, "Finest spacing", "", |ui| {
        value(ui, &p, &format!("{:.1} px", s.spacing));
        widgets::slider(ui, &p, &mut s.spacing, 0.5..=6.0, true, 120.0, "Finest spacing");
    });
    row(ui, &p, "Memory for points", "", |ui| {
        value(ui, &p, &format!("{:.1} GB", s.memory / 1024.0));
        widgets::slider(ui, &p, &mut s.memory, 256.0..=16_384.0, true, 120.0, "Memory for points");
    });
    row(ui, &p, "Smooth movement", "Draws fewer points while you move, if needed", |ui| {
        widgets::switch(ui, &p, &mut s.smooth, "Smooth movement");
    });
}

fn value(ui: &mut Ui, p: &Palette, text: &str) {
    let (r, _) = ui.allocate_exact_size(vec2(48.0, 20.0), Sense::hover());
    ui.painter().text(r.right_center(), Align2::RIGHT_CENTER, text, regular(12.3), p.text);
}

/// Slider and numbers for a range. Returns (changed, back to automatic).
fn range_rows(ui: &mut Ui, p: &Palette, lo: &mut f64, hi: &mut f64, scale: Scale, unit: &str, own: bool) -> (bool, bool) {
    let limits = scale.ends;
    let span = scale.shown.1 - scale.shown.0;
    let digits = if span < 1.0 { 4 } else if span < 20.0 { 2 } else { 1 };
    let (mut changed, mut reset) = (false, false);
    wide_row(ui, p, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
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

fn findings(ui: &mut Ui, shell: &mut Shell, cloud: &mut Cloud) {
    let p = shell.p;
    let count = cloud.project.findings.len();
    heading(ui, &p, "Findings", |ui| {
        let (icon, tip) = if cloud.show_findings { (Icon::Eye, "Hide them in the 3D view") } else { (Icon::EyeOff, "Show them in the 3D view") };
        if widgets::row_icon(ui, &p, icon, Kind::Ghost, tip).clicked() {
            cloud.show_findings = !cloud.show_findings;
        }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.add_space(-34.0);
            if count > 0 {
                ui.label(egui::RichText::new(count.to_string()).font(regular(12.3)).color(p.faint));
            }
        });
    });
    wide_row(ui, &p, |ui| {
        ui.horizontal(|ui| {
            let half = (ui.available_width() - 8.0) * 0.5;
            for (tool, icon, text) in [(Tool::Pin, Icon::Pin, "Add point"), (Tool::Box, Icon::BoxAdd, "Add box")] {
                let kind = if shell.tool == tool { Kind::Primary } else { Kind::Normal };
                if Button::new(text).icon(icon).kind(kind).height(32.0).width(half).show(ui, &p).clicked() {
                    choose_tool(shell, cloud, tool);
                }
            }
        });
    });

    if let Some(e) = cloud.project.error.clone() {
        save_problem(ui, shell, cloud, &e);
    }
    if count == 0 {
        note(ui, &p, "Mark damage and other places here. Choose Add point or Add box, then click on the cloud.", false);
    }
    let (mut go, mut remove) = (None, None);
    for f in &cloud.project.findings {
        let chosen = cloud.finding.as_deref() == Some(&f.id);
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::click());
        ui.painter().hline(rect.x_range(), rect.top(), stroke(1.0, p.rule));
        if chosen || response.hovered() {
            ui.painter().rect_filled(rect, 0.0, if chosen { p.accent_soft } else { p.hover });
        }
        ui.painter().circle_filled(pos2(rect.left() + 23.0, rect.center().y), 4.5, colour::severity(&f.severity));
        let title = if f.title.trim().is_empty() { f.category.clone() } else { f.title.clone() };
        let small = if f.title.trim().is_empty() { f.severity.clone() } else { format!("{} · {}", f.severity, f.category) };
        let room = rect.width() - 38.0 - 74.0;
        let put = |y: f32, text: String, font: egui::FontId, colour: Color32| {
            let mut job = egui::text::LayoutJob::simple_singleline(text, font, colour);
            job.wrap = egui::text::TextWrapping::truncate_at_width(room);
            let g = ui.fonts(|f| f.layout_job(job));
            ui.painter().galley(pos2(rect.left() + 38.0, y), g, colour);
        };
        put(rect.top() + 7.0, format!("{}  {title}", f.id), medium(12.8), p.text);
        put(rect.top() + 25.0, small, regular(11.3), p.faint);
        let place = Rect::from_min_max(pos2(rect.right() - 72.0, rect.top()), rect.max - vec2(10.0, 0.0));
        let mut actions = ui.new_child(egui::UiBuilder::new().max_rect(place).layout(Layout::right_to_left(Align::Center)));
        actions.spacing_mut().item_spacing.x = 2.0;
        if widgets::row_icon(&mut actions, &p, Icon::Trash, Kind::Danger, "Delete").clicked() {
            remove = Some(f.id.clone());
        }
        if widgets::row_icon(&mut actions, &p, Icon::Target, Kind::Ghost, "Fly there").clicked() {
            go = Some(f.id.clone());
        }
        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.clicked() {
            cloud.finding = Some(f.id.clone());
        }
        if response.double_clicked() {
            go = Some(f.id.clone());
        }
    }
    divider(ui, &p);
    if let Some(id) = remove {
        delete_finding(shell, cloud, &id);
    }
    if let Some(id) = go {
        cloud.finding = Some(id.clone());
        cloud.go_to(&id);
    }
    if let Some(id) = cloud.finding.clone() {
        finding(ui, shell, cloud, &id);
    }
    if count > 0 && cloud.project.error.is_none() {
        let state = if cloud.project.is_saved() { "Saved in" } else { "Saving in" };
        ui.add_space(6.0);
        note(ui, &p, &format!("{state} {}", cloud.project.file_name()), false);
    }
}

pub fn delete_finding(shell: &mut Shell, cloud: &mut Cloud, id: &str) {
    if let Some((at, f)) = cloud.project.remove(id) {
        let next = cloud.project.findings.get(at).or(cloud.project.findings.last());
        cloud.finding = next.map(|n| n.id.clone());
        shell.offer(format!("{} deleted", f.id), "Undo", ToastAction::RestoreFinding(at, Box::new(f)));
    }
}

/// Shown until the findings are stored somewhere.
fn save_problem(ui: &mut Ui, shell: &mut Shell, cloud: &mut Cloud, text: &str) {
    let p = shell.p;
    egui::Frame::NONE.fill(p.negative.0).corner_radius(9).inner_margin(Margin::same(11)).outer_margin(Margin { left: 18, right: 14, top: 4, bottom: 8 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.add(egui::Label::new(egui::RichText::new(text).font(regular(12.3)).color(p.negative.1)).wrap());
        ui.horizontal(|ui| {
            if Button::new("Keep in Documents").show(ui, &p).clicked() {
                let info = cloud.source.info().clone();
                cloud.project.move_to_documents(&info.location, &info.display_name);
                if cloud.project.error.is_none() {
                    shell.say(format!("Saved as {}", cloud.project.path.display()));
                }
            }
            if Button::new("Try again").kind(Kind::Ghost).show(ui, &p).clicked() {
                cloud.project.save_now();
            }
        });
    });
}

fn finding(ui: &mut Ui, shell: &mut Shell, cloud: &mut Cloud, id: &str) {
    let p = shell.p;
    let unit = cloud.unit();
    let here = crate::cloud::saved_view(&cloud.camera);
    let mut changed = false;
    let (mut go, mut keep, mut forget) = (false, false, false);
    let Some(f) = cloud.project.findings.iter_mut().find(|f| f.id == id) else {
        cloud.finding = None;
        return;
    };
    let is_box = f.box_size().is_some();
    heading(ui, &p, &f.id, |ui| {
        ui.add_space(2.0);
        ui.label(egui::RichText::new(if is_box { "Box" } else { "Point" }).font(regular(12.3)).color(p.faint));
    });
    row(ui, &p, "Category", "", |ui| {
        let own = !CATEGORIES.contains(&f.category.as_str());
        egui::ComboBox::from_id_salt("category").selected_text(&f.category).width(188.0).truncate().show_ui(ui, |ui| {
            if own {
                // from another program
                let c = f.category.clone();
                ui.selectable_value(&mut f.category, c.clone(), c);
            }
            for c in CATEGORIES {
                changed |= ui.selectable_value(&mut f.category, c.to_string(), c).changed();
            }
        });
    });
    wide_row(ui, &p, |ui| {
        let now = SEVERITIES.iter().position(|s| *s == f.severity).unwrap_or(usize::MAX);
        let mut chosen = now;
        let all: Vec<(usize, &str)> = SEVERITIES.iter().copied().enumerate().collect();
        let width = ui.available_width();
        if widgets::segments(ui, &p, &mut chosen, &all, width) {
            f.severity = SEVERITIES[chosen].to_string();
            changed = true;
        }
    });
    wide_row(ui, &p, |ui| {
        ui.spacing_mut().item_spacing.y = 7.0;
        let width = ui.available_width();
        let r = widgets::text_field(ui, &p, &mut f.title, "Title", width);
        if std::mem::take(&mut shell.focus_title) {
            r.request_focus();
            r.scroll_to_me(Some(Align::Center));
        }
        changed |= r.changed();
        let hint = egui::RichText::new("Notes").font(regular(12.8)).color(p.faint);
        let notes = egui::TextEdit::multiline(&mut f.description).hint_text(hint).desired_rows(4).desired_width(width - 18.0).margin(Margin::symmetric(9, 7));
        changed |= ui.add(notes.font(regular(12.8))).changed();
    });
    for (i, name) in ["East", "North", "Elevation"].into_iter().enumerate() {
        row(ui, &p, name, "", |ui| {
            changed |= widgets::number(ui, &mut f.position[i], -1e9..=1e9, 0.01, 3, unit, 138.0).changed();
        });
    }
    if let (true, Some(size)) = (is_box, &mut f.size) {
        for (i, name) in ["Length", "Width", "Height"].into_iter().enumerate() {
            row(ui, &p, name, "", |ui| {
                changed |= widgets::number(ui, &mut size[i], 0.01..=100_000.0, 0.05, 2, unit, 138.0).changed();
            });
        }
        row(ui, &p, "Direction", "Clockwise from north", |ui| {
            if widgets::number(ui, &mut f.bearing, -720.0..=720.0, 0.5, 1, "°", 138.0).changed() {
                f.bearing = f.bearing.rem_euclid(360.0);
                changed = true;
            }
        });
    }
    let has_view = f.view.is_some();
    let same = f.view.as_ref() == Some(&here);
    let (word, small) = if has_view { ("Own view", "Fly there shows it") } else { ("View", "Keep the one you see now for Fly there") };
    row(ui, &p, word, small, |ui| {
        if has_view {
            forget = widgets::row_icon(ui, &p, Icon::Close, Kind::Ghost, "Forget this view").clicked();
        }
        ui.add_enabled_ui(!same, |ui| {
            keep = Button::new(if has_view { "Replace" } else { "Keep view" }).show(ui, &p).clicked();
        });
    });
    wide_row(ui, &p, |ui| {
        let width = ui.available_width();
        go = Button::new("Fly there").icon(Icon::Target).width(width).height(32.0).show(ui, &p).clicked();
    });
    if forget {
        f.view = None;
        changed = true;
    }
    if changed {
        f.updated = crate::findings::now();
        cloud.project.touch();
    }
    if keep {
        cloud.keep_view(id);
    }
    if go {
        cloud.go_to(id);
    }
}

fn tools(ui: &mut Ui, shell: &mut Shell, cloud: &mut Cloud) {
    let p = shell.p;
    let unit = cloud.unit();
    measurements(ui, shell, cloud);
    divider(ui, &p);

    let bounds = cloud.source.info().bounds;
    let mut on = cloud.slice.on;
    heading(ui, &p, "Height slice", |ui| {
        if widgets::switch(ui, &p, &mut on, "Height slice").changed() {
            toggle_slice(cloud);
        }
    });
    if cloud.slice.on {
        let whole = cloud.slice.low <= bounds.min.z && cloud.slice.high >= bounds.max.z;
        let scale = cloud.heights();
        let (_, reset) = range_rows(ui, &p, &mut cloud.slice.low, &mut cloud.slice.high, scale, unit, !whole);
        if reset {
            (cloud.slice.low, cloud.slice.high) = (bounds.min.z, bounds.max.z);
        }
    } else {
        note(ui, &p, "Shows only the points between two elevations (Z).", false);
    }
    divider(ui, &p);

    clipping(ui, shell, cloud, bounds);
    divider(ui, &p);

    heading(ui, &p, "Profile", |ui| {
        if cloud.profile.is_some() && widgets::row_icon(ui, &p, Icon::Trash, Kind::Danger, "Remove the profile").clicked() {
            cloud.clear_profile();
        }
    });
    row(ui, &p, "Width of the strip", "", |ui| {
        widgets::number(ui, &mut cloud.strip_width, 0.02..=500.0, 0.05, 2, unit, 100.0);
    });
    wide_row(ui, &p, |ui| {
        let width = ui.available_width();
        ui.horizontal(|ui| {
            let has = cloud.profile.is_some();
            let each = if has { (width - 8.0) * 0.5 } else { width };
            let kind = if shell.tool == Tool::Profile { Kind::Primary } else { Kind::Normal };
            if Button::new(if has { "New profile" } else { "Choose two points" }).icon(Icon::Profile).kind(kind).width(each).height(32.0).show(ui, &p).clicked() {
                choose_tool(shell, cloud, Tool::Profile);
            }
            if has {
                let open = cloud.profile_view.open;
                if Button::new(if open { "Hide chart" } else { "Show chart" }).width(each).height(32.0).show(ui, &p).clicked() {
                    cloud.profile_view.open = !open;
                }
            }
        });
    });
    divider(ui, &p);
    heading(ui, &p, "Accuracy", |_| ());
    row(ui, &p, "Pick at full density", "Reads the finest points under the cursor first, also when you are far away", |ui| {
        widgets::switch(ui, &p, &mut shell.settings.full_density, "Pick at full density");
    });
}

fn measurements(ui: &mut Ui, shell: &mut Shell, cloud: &mut Cloud) {
    let p = shell.p;
    let unit = cloud.unit();
    heading(ui, &p, "Measurements", |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        if cloud.measurements.is_empty() {
            return;
        }
        if widgets::row_icon(ui, &p, Icon::Trash, Kind::Danger, "Remove all").clicked() {
            let all = std::mem::take(&mut cloud.measurements);
            let what = format!("{} measurement{} removed", all.len(), text::s(all.len()));
            shell.offer(what, "Undo", ToastAction::RestoreMeasurements(all));
            return;
        }
        if widgets::row_icon(ui, &p, Icon::Copy, Kind::Ghost, "Copy all as a table").clicked() {
            let mut t = String::from("No\tFrom E\tFrom N\tFrom Z\tTo E\tTo N\tTo Z\tLength\tHorizontal\tHeight difference\tSlope (degrees)\n");
            for m in &cloud.measurements {
                t += &format!(
                    "{}\t{:.3}\t{:.3}\t{:.3}\t{:.3}\t{:.3}\t{:.3}\t{:.3}\t{:.3}\t{:.3}\t{:.2}\n",
                    m.id, m.a.x, m.a.y, m.a.z, m.b.x, m.b.y, m.b.z, m.length(), m.horizontal(), m.dz(), m.slope()
                );
            }
            ui.ctx().copy_text(t);
            shell.say("Measurements copied. They can be pasted into a spreadsheet.");
        }
    });
    let mut remove = None;
    let mut look = None;
    for (i, m) in cloud.measurements.iter().enumerate() {
        let small = format!("{:.3} {unit} across, {:+.3} {unit} up, {:.1}°", m.horizontal(), m.dz(), m.slope());
        row(ui, &p, &format!("{}.  {:.3} {unit}", m.id, m.length()), &small, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if widgets::row_icon(ui, &p, Icon::Close, Kind::Danger, "Remove").clicked() {
                remove = Some(i);
            }
            if widgets::row_icon(ui, &p, Icon::Target, Kind::Ghost, "Put it in the middle of the view").clicked() {
                look = Some((m.a + m.b) * 0.5);
            }
        });
    }
    if let Some(at) = look {
        cloud.look_at(at);
    }
    if let Some(i) = remove {
        cloud.measurements.remove(i);
    }
    wide_row(ui, &p, |ui| {
        let width = ui.available_width();
        let kind = if shell.tool == Tool::Measure { Kind::Primary } else { Kind::Normal };
        if Button::new("Measure a distance").icon(Icon::Ruler).kind(kind).width(width).height(32.0).show(ui, &p).clicked() {
            choose_tool(shell, cloud, Tool::Measure);
        }
    });
}

fn clipping(ui: &mut Ui, shell: &mut Shell, cloud: &mut Cloud, bounds: Aabb) {
    let p = shell.p;
    let unit = cloud.unit();
    heading(ui, &p, "Clipping box", |ui| {
        widgets::switch(ui, &p, &mut cloud.clip.on, "Clipping box");
    });
    if !cloud.clip.on {
        note(ui, &p, "Shows only the points inside a box (C).", false);
        return;
    }
    let heights = cloud.heights();
    let area = &mut cloud.clip.area;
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
        widgets::switch(ui, &p, &mut cloud.clip.inverted, "Show what is outside");
    });
    wide_row(ui, &p, |ui| {
        ui.horizontal(|ui| {
            if Button::new("Whole cloud").show(ui, &p).clicked() {
                cloud.clip.area = bounds;
            }
            let place = cloud.selected.as_ref().map(|s| s.hit.pos).or(cloud.hover.as_ref().map(|h| h.pos)).unwrap_or(cloud.camera.pose.target);
            let half = (cloud.camera.pose.distance * 0.25).max(0.5);
            let tip = format!("A box of {:.0} {unit} around the selected point, or around the middle of the view", half * 2.0);
            if Button::new("Around the view").show(ui, &p).on_hover_text(tip).clicked() {
                let b = Aabb::new(place - DVec3::splat(half), place + DVec3::splat(half));
                let within = Aabb::new(b.min.max(bounds.min), b.max.min(bounds.max));
                if within.is_valid() {
                    cloud.clip.area = within;
                } else {
                    shell.say("That place is outside the cloud.");
                }
            }
        });
    });
}

fn stats(ui: &mut Ui, shell: &mut Shell, cloud: &mut Cloud) {
    let p = shell.p;
    let speed = &shell.speed;
    egui::Frame::NONE.inner_margin(Margin { left: 18, right: 14, top: 14, bottom: 12 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let half = ui.available_width() * 0.5;
            let mut figure = |value: String, name: &str| {
                let (r, _) = ui.allocate_exact_size(vec2(half - 8.0, 50.0), Sense::hover());
                ui.painter().text(r.left_top(), Align2::LEFT_TOP, value, crate::theme::light(28.0), p.text);
                ui.painter().text(r.left_bottom(), Align2::LEFT_BOTTOM, name, regular(11.8), p.muted);
            };
            figure(speed.rate().map_or("–".into(), |r| format!("{r:.0}")), "pictures per second");
            figure(text::count(cloud.drawn_points as u64), "points in view");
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
    divider(ui, &p);
    heading(ui, &p, "Points", |_| ());
    let (waiting, busy) = cloud.stream.pending();
    fact(ui, &p, "Nodes in view", &format!("{} of {}", text::grouped(cloud.selection.nodes.len() as u64), text::grouped(cloud.source.tree().len() as u64)));
    fact(ui, &p, "Being read", &text::grouped((waiting + busy) as u64));
    fact(ui, &p, "In memory", &format!("{} in {} node{}", text::bytes(cloud.stream.bytes() as u64), text::grouped(cloud.stream.len() as u64), text::s(cloud.stream.len())));
    if cloud.source.info().location.is_url() {
        fact(ui, &p, "Read from the server", &text::bytes(cloud.source.downloaded()));
    }
    if cloud.selection.cut {
        fact(ui, &p, "Detail", "limited by “Points at once”");
    }
    if cloud.stream.lost() > 0 {
        fact(ui, &p, "Unreadable nodes", &text::grouped(cloud.stream.lost() as u64));
    }
    fact(ui, &p, "Detail while moving", &format!("{:.0} %", cloud.quality() * 100.0));
    divider(ui, &p);
    heading(ui, &p, "Graphics", |_| ());
    fact(ui, &p, "Card", &shell.card.0);
    fact(ui, &p, "Interface", &shell.card.1);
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
