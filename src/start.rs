//! The start page: the name of the program, the ways to open something, and the scenes opened last.

use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, Layout, Pos2, Rect, Sense, StrokeKind, TextureHandle, TextureOptions, Ui};

use crate::about::COPYRIGHT;
use crate::app::{Shell, Wish};
use crate::icons::{self, Icon};
use crate::preview;
use crate::scan;
use crate::settings::Scene;
use crate::theme::{medium, regular, rgba, stroke, Palette};
use crate::widgets::{self, Button, Kind};

/// Seconds that the finished logo stays before the next scan.
const PAUSE: f32 = 14.0;
const CARD: egui::Vec2 = vec2(216.0, 168.0);
const GAP: f32 = 14.0;

pub struct StartPage {
    started: Instant,
    scan: Instant,
    /// Pictures of scenes. `None` for one that has none.
    pictures: HashMap<Scene, Option<TextureHandle>>,
    news: (Sender<Scene>, Receiver<Scene>),
}

impl StartPage {
    pub fn new() -> Self {
        Self { started: Instant::now(), scan: Instant::now(), pictures: HashMap::new(), news: channel() }
    }

    /// Starts the animation once more.
    pub fn again(&mut self) {
        self.scan = Instant::now();
    }

    /// For those who have made a new picture of a scene.
    pub fn changed(&self) -> Sender<Scene> {
        self.news.0.clone()
    }

    pub fn show(&mut self, ui: &mut Ui, shell: &mut Shell, rect: Rect, recent: &[Scene], open: Option<Scene>, busy: bool) {
        let p = shell.p;
        while let Ok(s) = self.news.1.try_recv() {
            self.pictures.remove(&s);
        }
        let dots = if p.dark { Color32::from_rgb(0xB6, 0xC0, 0xCB) } else { p.control };
        widgets::dot_field(ui.painter(), rect, self.started.elapsed().as_secs_f32(), dots);
        // something is coming, and a card tells how far it is
        if busy {
            return;
        }
        let mut t = self.scan.elapsed().as_secs_f32();
        if t > scan::LENGTH + PAUSE {
            self.scan = Instant::now();
            t = 0.0;
        }
        // calm once the logo is there, and only while somebody can see it
        if ui.input(|i| i.focused) {
            let next = if t < scan::LENGTH { 14 } else { 40 };
            ui.ctx().request_repaint_after(Duration::from_millis(next));
        }

        let columns = (((rect.width() - 60.0 + GAP) / (CARD.x + GAP)) as usize).clamp(1, 6);
        let scenes: Vec<(usize, &Scene)> = recent.iter().enumerate().filter(|(_, s)| open.as_ref() != Some(s)).collect();
        // as many rows as fit below the logo and the buttons
        let logo = (rect.height() * 0.24).clamp(110.0, 190.0);
        let top = logo + 34.0 + 22.0 + 46.0;
        let rows = (((rect.height() - top - 84.0) / (CARD.y + GAP)) as usize).clamp(1, 2);
        let shown = scenes.len().min(columns * rows);
        let list = if shown > 0 { 40.0 + (shown.div_ceil(columns)) as f32 * (CARD.y + GAP) } else { 0.0 };
        let height = top + list;
        let mut y = (rect.center().y - height * 0.5).max(rect.top() + 14.0);

        let place = Rect::from_min_size(pos2(rect.left() + 20.0, y), vec2(rect.width() - 40.0, logo));
        scan::logo(ui.painter(), place, t, &p);
        let drawn = Rect::from_center_size(place.center(), vec2(logo * 3.8, logo)).intersect(place);
        if ui.interact(drawn, ui.id().with("logo"), Sense::click()).clicked() {
            self.again();
        }
        // the open scene has a card in the corner, or a button if the window is too small for that
        let corner = Rect::from_min_size(rect.min + vec2(14.0, 14.0), vec2(330.0, 74.0));
        let beside = open.is_some() && !corner.expand(8.0).intersects(drawn);
        let button = open.is_some() && !beside;
        y += logo + 22.0;

        let line = |ui: &mut Ui, name: &str, y: f32, add: &mut dyn FnMut(&mut Ui)| {
            // in the middle, with the width that it had in the last picture
            let id = ui.id().with(("start line", name));
            let width = ui.data(|d| d.get_temp(id)).unwrap_or(330.0f32);
            let at = Rect::from_min_size(pos2(rect.center().x - width * 0.5, y), vec2(width + 400.0, 38.0));
            let mut child = ui.new_child(egui::UiBuilder::new().id_salt(name).max_rect(at).layout(Layout::left_to_right(Align::Min)));
            child.spacing_mut().item_spacing.x = 8.0;
            add(&mut child);
            let now = child.min_rect().width();
            if (now - width).abs() > 0.5 {
                ui.data_mut(|d| d.insert_temp(id, now));
                ui.ctx().request_repaint();
            }
        };
        line(ui, "ways", y, &mut |ui| {
            let ways = [
                (Icon::File, "Open files", Kind::Primary, "COPC, LAS, LAZ, VPC, E57, PLY, PCD, PTS, PTX, XYZ, TXT, CSV. Several at once are shown together. (Ctrl+O)"),
                (Icon::Folder, "Folder", Kind::Normal, "A Potree 2.0 cloud, or a folder with tiles that belong together"),
                (Icon::Link, "Link", Kind::Normal, "A COPC file, a VPC file or a Potree cloud on a web server (Ctrl+L)"),
            ];
            if button && Button::new("Back").icon(Icon::Back).kind(Kind::Primary).height(36.0).show(ui, &p).on_hover_text("To the scene that is open (Esc)").clicked() {
                shell.wishes.push(Wish::Back);
            }
            for (i, (icon, name, kind, tip)) in ways.into_iter().enumerate() {
                let kind = if button { Kind::Normal } else { kind };
                if Button::new(name).icon(icon).kind(kind).height(36.0).show(ui, &p).on_hover_text(tip).clicked() {
                    shell.wishes.push(Wish::Ask(i, true));
                }
            }
        });
        y += 46.0;
        ui.painter().text(pos2(rect.center().x, y + 6.0), Align2::CENTER_CENTER, "Or drop files and folders anywhere on this window", regular(12.0), p.faint);
        y += 34.0;

        if shown > 0 {
            let per_row = shown.min(columns);
            let left = rect.center().x - (per_row as f32 * (CARD.x + GAP) - GAP) * 0.5;
            ui.painter().text(pos2(left + 2.0, y + 8.0), Align2::LEFT_CENTER, "Opened last", medium(13.0), p.text_2);
            y += 28.0;
            for (k, (i, scene)) in scenes.into_iter().take(shown).enumerate() {
                let at = pos2(left + (k % columns) as f32 * (CARD.x + GAP), y + (k / columns) as f32 * (CARD.y + GAP));
                if at.y + CARD.y > rect.bottom() - 30.0 {
                    break;
                }
                self.card(ui, shell, i, scene, at);
            }
        }
        if let Some(s) = open.filter(|_| beside) {
            self.back(ui, shell, corner, &s);
        }

        let foot = format!("Version {}   {COPYRIGHT}", env!("CARGO_PKG_VERSION"));
        let foot = |colour| ui.painter().layout_no_wrap(foot.clone(), regular(11.8), colour);
        let place = Rect::from_center_size(rect.center_bottom() - vec2(0.0, 17.0), foot(p.faint).size() + vec2(16.0, 8.0));
        let r = ui.interact(place, ui.id().with("about"), Sense::click());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "About"));
        let g = foot(if r.hovered() { p.text_2 } else { p.faint });
        ui.painter().rect_filled(place, 8.0, p.card);
        ui.painter().galley(place.center() - g.size() * 0.5, g, p.faint);
        if r.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("About PointCloud View, and updates").clicked() {
            shell.wishes.push(Wish::About);
        }
    }

    fn picture(&mut self, ui: &Ui, scene: &Scene) -> Option<TextureHandle> {
        let load = || preview::load(scene).map(|c| ui.ctx().load_texture("preview", c, TextureOptions::LINEAR));
        self.pictures.entry(scene.clone()).or_insert_with(load).clone()
    }

    /// One of the scenes opened last.
    fn card(&mut self, ui: &mut Ui, shell: &mut Shell, index: usize, scene: &Scene, at: Pos2) {
        let p = shell.p;
        let rect = Rect::from_min_size(at, CARD);
        let id = ui.id().with(("scene", index));
        let r = ui.interact(rect, id, Sense::click());
        let Some(first) = scene.first() else { return };
        let name = if scene.len() > 1 { format!("{} and {} more", first.name(), scene.len() - 1) } else { first.name() };
        r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &name));
        // the button in the corner takes the pointer away from the card
        let over = ui.rect_contains_pointer(rect);
        ui.painter().rect(rect, 12.0, p.glass, stroke(1.0, if over { p.control } else { p.border }), StrokeKind::Inside);
        let picture = Rect::from_min_size(rect.min + vec2(5.0, 5.0), vec2(CARD.x - 10.0, (CARD.x - 10.0) * 9.0 / 16.0));
        match self.picture(ui, scene) {
            Some(t) => {
                ui.painter().add(egui::Shape::Rect(egui::epaint::RectShape::filled(picture, 8.0, Color32::WHITE).with_texture(t.id(), Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)))));
            }
            None => {
                ui.painter().rect_filled(picture, 8.0, p.raised);
                widgets::brand_mark(ui.painter(), picture.center(), 22.0, p.dark);
            }
        }
        let small = |ui: &Ui, text: String, font, colour, y: f32| {
            let mut job = egui::text::LayoutJob::simple_singleline(text, font, colour);
            job.wrap = egui::text::TextWrapping::truncate_at_width(CARD.x - 24.0);
            let g = ui.fonts(|f| f.layout_job(job));
            ui.painter().galley(pos2(rect.left() + 12.0, y), g, colour);
        };
        small(ui, name, medium(12.4), p.text, picture.bottom() + 7.0);
        small(ui, first.folder().to_string(), regular(11.0), p.faint, picture.bottom() + 24.0);
        let several = scene.len() > 1 || first.name().to_ascii_lowercase().ends_with(".vpc");
        if first.is_url() || several {
            let badge = Rect::from_min_size(picture.min + vec2(6.0, 6.0), vec2(24.0, 24.0));
            ui.painter().rect_filled(badge, 7.0, rgba(0x0A1318, 0.72));
            icons::paint(ui.painter(), if several { Icon::Layers } else { Icon::Link }, badge.center(), 14.0, Color32::WHITE);
        }
        let paths: Vec<String> = scene.iter().take(8).map(|l| l.to_string()).collect();
        let r = r.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(format!("{}\n\nComes back as you left it", paths.join("\n")));
        if over {
            let corner = Rect::from_min_size(pos2(picture.right() - 32.0, picture.top() + 4.0), vec2(28.0, 28.0));
            ui.painter().rect_filled(corner, 9.0, rgba(0x0A1318, 0.72));
            let x = ui.interact(corner, id.with("forget"), Sense::click()).on_hover_text("Take it off this list. The file stays.");
            icons::paint(ui.painter(), Icon::Close, corner.center(), 14.0, if x.hovered() { Color32::WHITE } else { Color32::from_gray(200) });
            if x.clicked() {
                shell.wishes.push(Wish::Forget(index));
                return;
            }
        }
        if r.clicked() {
            shell.wishes.push(Wish::Open(scene.clone()));
        }
    }

    /// The way back to the scene that is still open.
    fn back(&mut self, ui: &mut Ui, shell: &mut Shell, place: Rect, scene: &Scene) {
        let p: Palette = shell.p;
        let Some(first) = scene.first() else { return };
        ui.interact(place, ui.id().with("open scene"), Sense::click());
        ui.painter().rect(place, 12.0, p.card, stroke(1.0, p.border), StrokeKind::Inside);
        let picture = Rect::from_min_size(place.min + vec2(6.0, 6.0), vec2(110.0, 62.0));
        match self.picture(ui, scene) {
            Some(t) => {
                ui.painter().add(egui::Shape::Rect(egui::epaint::RectShape::filled(picture, 8.0, Color32::WHITE).with_texture(t.id(), Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)))));
            }
            None => {
                ui.painter().rect_filled(picture, 8.0, p.raised);
                widgets::brand_mark(ui.painter(), picture.center(), 16.0, p.dark);
            }
        }
        let inner = Rect::from_min_max(pos2(picture.right() + 10.0, place.top() + 9.0), place.max - vec2(8.0, 6.0));
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(inner));
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        let name = if scene.len() > 1 { format!("{} and {} more", first.name(), scene.len() - 1) } else { first.name() };
        ui.add(egui::Label::new(egui::RichText::new(name).font(medium(12.6)).color(p.text)).truncate());
        ui.horizontal(|ui| {
            if Button::new("Back").icon(Icon::Back).kind(Kind::Primary).show(ui, &p).on_hover_text("Go on where you were (Esc)").clicked() {
                shell.wishes.push(Wish::Back);
            }
            if Button::new("Close").kind(Kind::Ghost).show(ui, &p).clicked() {
                shell.wishes.push(Wish::CloseScene);
            }
        });
    }
}
