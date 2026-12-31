//! The About window: version, copyright, licence, the people whose work is in the program, and new versions.

use eframe::egui::{self, vec2, Align, Layout, Margin, Sense, Ui};

use crate::settings::Settings;
use crate::text;
use crate::theme::{medium, regular, semibold, stroke, Palette};
use crate::update::{self, State, Updater};
use crate::widgets::{self, Button, Kind};

pub const COPYRIGHT: &str = "© 2026 Mustafa Mohammedain";
const LICENCE: &str = "This is free software under the GNU General Public License, version 3 or later. You may use it, share it and change it. It comes without any warranty.";

/// What, by whom, and what for. The full list with all licences is in THIRD_PARTY_NOTICES.md.
const CREDITS: [(&str, &str, &str); 6] = [
    ("egui, eframe", "Emil Ernerfeldt and contributors", "Window and controls"),
    ("wgpu", "The gfx-rs developers", "Drawing with the graphics card"),
    ("laz", "Thomas Montaigu", "Reading LAZ and COPC"),
    ("brotli", "Daniel Reiter Horn, The Brotli Authors", "Reading Potree"),
    ("Outfit", "The Outfit Project Authors", "Typeface"),
    ("rayon, glam, serde and others", "Their authors", "Listed under Notices"),
];

/// What was clicked.
pub enum Act {
    Look,
    Install,
    Restart,
    Page(String),
    Close,
}

pub fn show(ui: &mut Ui, p: &Palette, updater: &Updater, settings: &mut Settings) -> Option<Act> {
    let mut act = None;
    let label = |ui: &mut Ui, t: &str, font, colour| ui.add(egui::Label::new(egui::RichText::new(t).font(font).color(colour)).wrap());
    ui.horizontal(|ui| {
        let (mark, _) = ui.allocate_exact_size(vec2(58.0, 58.0), Sense::hover());
        widgets::brand_mark(ui.painter(), mark.center(), 28.0, p.dark);
        ui.add_space(6.0);
        ui.vertical(|ui| {
            ui.add_space(6.0);
            ui.spacing_mut().item_spacing.y = 3.0;
            label(ui, crate::app::NAME, semibold(21.0), p.text);
            label(ui, &format!("Version {}   {COPYRIGHT}", env!("CARGO_PKG_VERSION")), regular(13.0), p.text_2);
        });
    });
    ui.add_space(12.0);

    egui::Frame::NONE.stroke(stroke(1.0, p.border)).corner_radius(12).inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        updates(ui, p, updater, &mut act);
        // the window keeps its size when a progress bar comes and goes
        if !matches!(updater.state, State::Asking | State::Loading(..)) {
            ui.allocate_space(vec2(1.0, 6.0));
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            widgets::switch(ui, p, &mut settings.look_for_updates, "Look for updates once a day");
            ui.add_space(4.0);
            label(ui, "Look for updates once a day", regular(12.8), p.text_2);
        });
    });
    ui.add_space(12.0);

    label(ui, LICENCE, regular(13.0), p.text_2);
    ui.add_space(12.0);
    label(ui, "Made with", medium(13.0), p.text);
    ui.add_space(3.0);
    ui.spacing_mut().interact_size.y = 17.0;
    egui::Grid::new("credits").num_columns(3).spacing([18.0, 4.0]).show(ui, |ui| {
        for (what, who, purpose) in CREDITS {
            ui.label(egui::RichText::new(what).font(medium(12.5)).color(p.text_2));
            ui.label(egui::RichText::new(who).font(regular(12.5)).color(p.text_2));
            ui.label(egui::RichText::new(purpose).font(regular(12.5)).color(p.muted));
            ui.end_row();
        }
    });
    ui.add_space(14.0);

    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
        if Button::new("Close").height(34.0).show(ui, p).clicked() {
            act = Some(Act::Close);
        }
        ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let pages = [("GitHub", ""), ("Report a problem", "/issues"), ("License", "/blob/main/LICENSE"), ("Notices", "/blob/main/THIRD_PARTY_NOTICES.md")];
            for (name, page) in pages {
                let url = format!("{}{page}", update::PAGE);
                if Button::new(name).kind(Kind::Ghost).height(34.0).show(ui, p).on_hover_text(&url).clicked() {
                    act = Some(Act::Page(url));
                }
            }
        });
    });
    act
}

/// One line about new versions, with what can be done about it.
fn updates(ui: &mut Ui, p: &Palette, updater: &Updater, act: &mut Option<Act>) {
    const HEIGHT: f32 = 34.0;
    let mut line = |ui: &mut Ui, title: &str, small: &str, buttons: &[(&str, Kind, fn() -> Act)]| {
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 38.0), Layout::right_to_left(Align::Center), |ui| {
            for (name, kind, what) in buttons {
                if Button::new(name).kind(*kind).height(HEIGHT).show(ui, p).clicked() {
                    *act = Some(what());
                }
            }
            ui.add_space(8.0);
            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(egui::RichText::new(title).font(medium(13.5)).color(p.text));
                ui.add(egui::Label::new(egui::RichText::new(small).font(regular(12.0)).color(p.muted)).wrap());
            });
        });
    };
    let page = || Act::Page(update::RELEASES.into());
    match &updater.state {
        State::Idle => line(ui, "Updates", "Asks GitHub for the latest version. Your clouds stay on your computer.", &[("Check for updates", Kind::Normal, || Act::Look)]),
        State::Asking => {
            line(ui, "Updates", "Asking GitHub …", &[]);
            widgets::progress(ui, p, None, ui.available_width());
            ui.ctx().request_repaint();
        }
        State::Newest => line(ui, "You have the latest version", "Nothing newer has been published on GitHub.", &[("Check again", Kind::Normal, || Act::Look)]),
        State::Found(r) => {
            let title = format!("Version {} is available", r.name());
            match r.bytes() {
                Some(b) => line(ui, &title, &format!("The download has {}. It takes the place of this version.", text::bytes(b)), &[("Update now", Kind::Primary, || Act::Install), ("What is new", Kind::Ghost, page)]),
                None => line(ui, &title, "It can be downloaded from GitHub.", &[("Open the page", Kind::Primary, page)]),
            }
        }
        State::Loading(r, seen) => {
            let part = update::share(r, seen);
            let small = if part < 1.0 { format!("{:.0} % of {}", part * 100.0, text::bytes(r.bytes().unwrap_or(0))) } else { "Checking and installing …".into() };
            line(ui, &format!("Downloading version {}", r.name()), &small, &[]);
            widgets::progress(ui, p, Some(part), ui.available_width());
            ui.ctx().request_repaint();
        }
        State::Ready(r) => line(ui, &format!("Version {} is installed", r.name()), "It runs from the next start on. The open clouds come back.", &[("Restart now", Kind::Primary, || Act::Restart)]),
        State::Failed(why) => line(ui, "That didn't work", why, &[("Try again", Kind::Normal, || Act::Look), ("Open the page", Kind::Ghost, page)]),
    }
}
