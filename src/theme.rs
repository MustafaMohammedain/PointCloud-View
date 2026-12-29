//! Colours, fonts and the basic style: neutral greys, flat cards with hairline rules, colour only for state. The same
//! look as COPC Converter.

use std::sync::Arc;

use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Stroke, TextStyle};
use serde::{Deserialize, Serialize};

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    Dark,
    Light,
}

#[derive(Copy, Clone, Debug)]
pub struct Palette {
    pub dark: bool,
    pub ground: Color32,
    /// Cards.
    pub card: Color32,
    /// Controls floating over the points.
    pub glass: Color32,
    pub raised: Color32,
    pub raised_2: Color32,
    pub seg_on: Color32,
    pub control: Color32,
    pub hover: Color32,
    pub press: Color32,
    pub border: Color32,
    pub rule: Color32,
    pub track: Color32,
    pub text: Color32,
    pub text_2: Color32,
    pub muted: Color32,
    pub faint: Color32,
    /// What is active.
    pub accent: Color32,
    pub on_accent: Color32,
    pub accent_soft: Color32,
    pub red: Color32,
    pub red_hover: Color32,
    pub positive: (Color32, Color32),
    pub negative: (Color32, Color32),
    pub warning: (Color32, Color32),
    pub neutral: (Color32, Color32),
    pub scrim: Color32,
}

const fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// A transparent colour that looks the same as in a web page. egui's own function gives lighter ones.
pub fn rgba(v: u32, alpha: f32) -> Color32 {
    rgb(v).gamma_multiply(alpha)
}

/// A line of this width.
pub fn stroke(width: f32, colour: Color32) -> Stroke {
    Stroke { width, color: colour }
}

/// Marks that people put into the cloud, on any background.
pub const MARK: Color32 = rgb(0xF0B657);
/// Boundaries of the clipping box and of strips.
pub const FRAME: Color32 = rgb(0xB6C0CB);

impl Theme {
    pub fn palette(self) -> Palette {
        match self {
            Theme::Dark => Palette {
                dark: true,
                ground: rgb(0x0A1318),
                card: rgb(0x111B21),
                glass: rgba(0x121C22, 0.93),
                raised: rgb(0x22313B),
                raised_2: rgb(0x2B3C47),
                seg_on: rgb(0x3A4D59),
                control: rgb(0x6A808C),
                hover: rgba(0xFFFFFF, 0.05),
                press: rgba(0xFFFFFF, 0.09),
                border: rgb(0x293237),
                rule: rgb(0x212A30),
                track: rgb(0x2A343A),
                text: rgb(0xEDF2F5),
                text_2: rgb(0xC6D0D6),
                muted: rgb(0x9AAAB3),
                faint: rgb(0x8A9AA3),
                accent: rgb(0xEDF2F5),
                on_accent: rgb(0x0E1B24),
                accent_soft: rgba(0xB6C0CB, 0.14),
                red: rgb(0xD42029),
                red_hover: rgb(0xE0333C),
                positive: (rgb(0x183229), rgb(0x63CF94)),
                negative: (rgb(0x35211F), rgb(0xFF8F85)),
                warning: (rgb(0x302A1C), rgb(0xF0B657)),
                neutral: (rgba(0xB6C0CB, 0.13), rgb(0xC6D0D6)),
                scrim: rgba(0x050A0D, 0.62),
            },
            Theme::Light => Palette {
                dark: false,
                ground: rgb(0xE6EBEE),
                card: rgb(0xFCFDFD),
                glass: rgba(0xFBFCFC, 0.95),
                raised: rgb(0xE9EDF0),
                raised_2: rgb(0xDDE4E8),
                seg_on: rgb(0xFFFFFF),
                control: rgb(0x7C8993),
                hover: rgba(0x0E1B24, 0.05),
                press: rgba(0x0E1B24, 0.085),
                border: rgb(0xD6DDE2),
                rule: rgb(0xE8ECEF),
                track: rgb(0xDDE4E8),
                text: rgb(0x0E1B24),
                text_2: rgb(0x344550),
                muted: rgb(0x56636C),
                faint: rgb(0x5E6B74),
                accent: rgb(0x0E1B24),
                on_accent: rgb(0xFFFFFF),
                accent_soft: rgb(0xE6ECF0),
                red: rgb(0xD42029),
                red_hover: rgb(0xBB1C24),
                positive: (rgb(0xE4F1E8), rgb(0x1D7543)),
                negative: (rgb(0xFBE7E5), rgb(0xB42318)),
                warning: (rgb(0xF8EEDC), rgb(0x8A5300)),
                neutral: (rgb(0xE9EDF0), rgb(0x344550)),
                scrim: rgba(0x0E1B24, 0.34),
            },
        }
    }

    pub fn other(self) -> Self {
        match self {
            Theme::Dark => Theme::Light,
            Theme::Light => Theme::Dark,
        }
    }
}

const LIGHT: &str = "light";
const MEDIUM: &str = "medium";
const SEMIBOLD: &str = "semibold";

/// Large figures.
pub fn light(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(LIGHT.into()))
}

pub fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(MEDIUM.into()))
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

pub fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let mut add = |name: &str, data: &'static [u8]| {
        fonts.font_data.insert(name.into(), Arc::new(FontData::from_static(data)));
    };
    add("outfit-light", include_bytes!("../assets/fonts/Outfit-Light.ttf"));
    add("outfit", include_bytes!("../assets/fonts/Outfit-Regular.ttf"));
    add("outfit-medium", include_bytes!("../assets/fonts/Outfit-Medium.ttf"));
    add("outfit-semibold", include_bytes!("../assets/fonts/Outfit-SemiBold.ttf"));
    // Names of files can have any letters. Windows has them all in its own font.
    let mut others: Vec<String> = Vec::new();
    let system = std::env::var_os("WINDIR").map(|w| std::path::PathBuf::from(w).join("Fonts").join("segoeui.ttf"));
    if let Some(data) = system.and_then(|p| std::fs::read(p).ok()).filter(|d| d.starts_with(&[0, 1, 0, 0])) {
        fonts.font_data.insert("system".into(), Arc::new(FontData::from_owned(data)));
        others.push("system".into());
    }
    others.extend(fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
    let mut family = |family: FontFamily, first: &str| {
        let names = [first.to_string()].into_iter().chain(others.iter().cloned()).collect();
        fonts.families.insert(family, names);
    };
    family(FontFamily::Name(LIGHT.into()), "outfit-light");
    family(FontFamily::Proportional, "outfit");
    family(FontFamily::Name(MEDIUM.into()), "outfit-medium");
    family(FontFamily::Name(SEMIBOLD.into()), "outfit-semibold");
    family(FontFamily::Monospace, "outfit");
    fonts
}

fn visuals(p: &Palette) -> egui::Visuals {
    let mut v = if p.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.override_text_color = Some(p.text);
    v.panel_fill = p.ground;
    v.window_fill = p.card;
    v.window_stroke = stroke(1.0, p.border);
    v.window_corner_radius = CornerRadius::same(16);
    v.menu_corner_radius = CornerRadius::same(11);
    v.window_shadow = egui::Shadow { offset: [0, 14], blur: 40, spread: 0, color: Color32::from_black_alpha(if p.dark { 110 } else { 46 }) };
    v.popup_shadow = egui::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(if p.dark { 90 } else { 36 }) };
    v.extreme_bg_color = p.raised;
    v.faint_bg_color = p.hover;
    v.selection.bg_fill = if p.dark { p.seg_on } else { p.raised_2 };
    v.selection.stroke = stroke(1.0, p.text);
    v.hyperlink_color = p.text;
    v.interact_cursor = None;
    let radius = CornerRadius::same(9);
    let state = |fill: Color32, text: Color32| egui::style::WidgetVisuals {
        bg_fill: fill,
        weak_bg_fill: fill,
        bg_stroke: Stroke::NONE,
        corner_radius: radius,
        fg_stroke: stroke(1.5, text),
        expansion: 0.0,
    };
    v.widgets.noninteractive = egui::style::WidgetVisuals { bg_stroke: stroke(1.0, p.rule), ..state(p.card, p.text_2) };
    v.widgets.inactive = state(p.raised, p.text);
    v.widgets.hovered = state(p.raised_2, p.text);
    v.widgets.active = state(p.raised_2, p.text);
    v.widgets.open = state(p.raised_2, p.text);
    v
}

pub fn apply(ctx: &egui::Context, theme: Theme) {
    // both, so that a change of the Windows theme doesn't matter
    ctx.set_visuals_of(egui::Theme::Dark, visuals(&Theme::Dark.palette()));
    ctx.set_visuals_of(egui::Theme::Light, visuals(&Theme::Light.palette()));
    ctx.set_theme(match theme {
        Theme::Dark => egui::Theme::Dark,
        Theme::Light => egui::Theme::Light,
    });
    ctx.all_styles_mut(|s| {
        s.text_styles = [
            (TextStyle::Small, regular(11.3)),
            (TextStyle::Body, regular(13.0)),
            (TextStyle::Button, medium(12.6)),
            (TextStyle::Monospace, regular(12.3)),
            (TextStyle::Heading, medium(19.0)),
        ]
        .into();
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(9.0, 5.0);
        s.spacing.interact_size = egui::vec2(34.0, 28.0);
        s.spacing.menu_margin = Margin::same(6);
        s.spacing.scroll = egui::style::ScrollStyle { bar_width: 6.0, floating_allocated_width: 0.0, ..egui::style::ScrollStyle::floating() };
        s.interaction.selectable_labels = false;
        s.interaction.tooltip_delay = 0.35;
        s.animation_time = 0.12;
    });
}
