//! Perron's look: quiet graphite or paper, the system's own typeface, and color only where it names
//! a profile. The numbers wear the face of German signs: Bahnschrift on Windows, DIN on macOS.

use std::collections::HashMap;
use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, Theme, Ui, Vec2, Visuals,
    epaint::text::FontTweak, epaint::text::VariationCoords,
};

use crate::{config, win};

#[derive(Clone, Copy)]
pub struct Palette {
    /// The window itself, title bar included.
    pub board: Color32,
    /// What lies on it: the profiles, menus.
    pub panel: Color32,
    /// Buttons and fields.
    pub raised: Color32,
    pub hover: Color32,
    pub line: Color32,
    /// Track that carries nothing now.
    pub rail: Color32,
    pub text: Color32,
    pub dim: Color32,
    /// The one filled button on the screen, and its text.
    pub ink: Color32,
    pub on_ink: Color32,
    pub alert: Color32,
    pub alert_fill: Color32,
    pub good: Color32,
    pub focus: Color32,
}

pub const LIGHT: Palette = Palette {
    board: Color32::from_rgb(0xf2, 0xf3, 0xf5),
    panel: Color32::from_rgb(0xff, 0xff, 0xff),
    raised: Color32::from_rgb(0xe9, 0xeb, 0xee),
    hover: Color32::from_rgb(0xe6, 0xe8, 0xec),
    line: Color32::from_rgb(0xe3, 0xe5, 0xe9),
    rail: Color32::from_rgb(0xc9, 0xce, 0xd4),
    text: Color32::from_rgb(0x17, 0x1a, 0x1e),
    dim: Color32::from_rgb(0x5b, 0x63, 0x6d),
    ink: Color32::from_rgb(0x1d, 0x21, 0x26),
    on_ink: Color32::from_rgb(0xff, 0xff, 0xff),
    alert: Color32::from_rgb(0x94, 0x4c, 0x00),
    alert_fill: Color32::from_rgb(0xff, 0xf5, 0xe4),
    good: Color32::from_rgb(0x1c, 0x8a, 0x55),
    focus: Color32::from_rgb(0x2b, 0x74, 0xb8),
};

pub const DARK: Palette = Palette {
    board: Color32::from_rgb(0x15, 0x17, 0x1a),
    panel: Color32::from_rgb(0x1d, 0x20, 0x24),
    raised: Color32::from_rgb(0x2b, 0x2f, 0x35),
    hover: Color32::from_rgb(0x25, 0x29, 0x2e),
    line: Color32::from_rgb(0x2b, 0x2f, 0x35),
    rail: Color32::from_rgb(0x45, 0x4b, 0x54),
    text: Color32::from_rgb(0xec, 0xee, 0xf1),
    dim: Color32::from_rgb(0x9a, 0xa2, 0xac),
    ink: Color32::from_rgb(0xec, 0xee, 0xf1),
    on_ink: Color32::from_rgb(0x17, 0x1a, 0x1e),
    alert: Color32::from_rgb(0xf2, 0xb7, 0x62),
    alert_fill: Color32::from_rgb(0x2a, 0x25, 0x1c),
    good: Color32::from_rgb(0x55, 0xc0, 0x8b),
    focus: Color32::from_rgb(0x6f, 0xae, 0xe6),
};

pub fn palette(ui: &Ui) -> Palette {
    if ui.visuals().dark_mode { DARK } else { LIGHT }
}

fn named(size: f32, family: &str) -> FontId {
    FontId::new(size, FontFamily::Name(family.into()))
}

pub fn plain(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn strong(size: f32) -> FontId {
    named(size, "strong")
}

/// For the numbers and letters in the profiles' circles.
pub fn sign(size: f32) -> FontId {
    named(size, "sign")
}

/// Icons by their code in Segoe Fluent Icons; outside Windows a bundled font has the same codes.
pub fn icon(size: f32) -> FontId {
    named(size, "icon")
}

pub fn hex(color: &str) -> Color32 {
    Color32::from_hex(color).unwrap_or(LIGHT.focus)
}

/// Black or white, whichever reads better on `fill`.
pub fn ink_on(fill: Color32) -> Color32 {
    let light = 0.299 * f32::from(fill.r()) + 0.587 * f32::from(fill.g()) + 0.114 * f32::from(fill.b());
    if light > 150.0 { LIGHT.text } else { Color32::WHITE }
}

/// Paints the title bar like the window under it, so the two read as one sheet.
pub fn title_bar(hwnd: Option<isize>, p: &Palette) {
    if let Some(hwnd) = hwnd {
        win::paint_title_bar(hwnd, p.board.to_array(), p.dim.to_array(), p.board.r() < 128);
    }
}

fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let mut names = HashMap::new();
    for win::Face { family, bytes, axes, shift } in win::faces() {
        let coords = VariationCoords::new(axes.iter().map(|&(tag, value)| (tag, value)));
        let tweak = FontTweak { coords, y_offset_factor: shift, ..FontTweak::default() };
        fonts.font_data.insert(family.into(), Arc::new(FontData::from_static(bytes).tweak(tweak)));
        names.insert(family, family.to_owned());
    }
    let mut face = |name: &str| names.remove(name);
    let (text, strong, sign, icon, mono) = (face("text"), face("strong"), face("sign"), face("icon"), face("mono"));
    // Where there is no face for track signs, the bold one serves.
    let sign = sign.or_else(|| strong.clone());

    let base = fonts.families.entry(FontFamily::Proportional).or_default().clone();
    let mut family = |name: FontFamily, first: [Option<String>; 2]| {
        let all = first.into_iter().flatten().chain(base.iter().cloned()).collect();
        fonts.families.insert(name, all);
    };
    family(FontFamily::Name("strong".into()), [strong, text.clone()]);
    family(FontFamily::Name("sign".into()), [sign, text.clone()]);
    family(FontFamily::Name("icon".into()), [icon, text.clone()]);
    family(FontFamily::Proportional, [text, None]);
    if let Some(mono) = mono {
        fonts.families.entry(FontFamily::Monospace).or_default().insert(0, mono);
    }
    fonts
}

pub fn choose(ctx: &egui::Context, chosen: config::Theme) {
    ctx.set_theme(match chosen {
        config::Theme::System => egui::ThemePreference::System,
        config::Theme::Light => egui::ThemePreference::Light,
        config::Theme::Dark => egui::ThemePreference::Dark,
    });
}

pub fn apply(ctx: &egui::Context, chosen: config::Theme) {
    ctx.set_fonts(fonts());
    for (theme, p, mut v) in [(Theme::Light, LIGHT, Visuals::light()), (Theme::Dark, DARK, Visuals::dark())] {
        v.override_text_color = Some(p.text);
        v.panel_fill = p.board;
        v.window_fill = p.panel;
        v.window_stroke = Stroke::new(1.0, p.line);
        v.window_corner_radius = CornerRadius::same(10);
        v.menu_corner_radius = CornerRadius::same(10);
        v.popup_shadow = egui::Shadow {
            offset: [0, 8],
            blur: 24,
            spread: 0,
            color: Color32::from_black_alpha(if v.dark_mode { 110 } else { 38 }),
        };
        v.extreme_bg_color = p.raised;
        v.text_edit_bg_color = Some(p.raised);
        v.weak_text_color = Some(p.dim);
        v.selection.bg_fill = p.focus.gamma_multiply(0.45);
        v.selection.stroke = Stroke::new(1.5, p.focus);
        for (state, fill, edge) in [
            (&mut v.widgets.inactive, p.raised, Stroke::NONE),
            (&mut v.widgets.hovered, p.raised.lerp_to_gamma(p.text, 0.08), Stroke::NONE),
            // Also what a widget reached with Tab wears.
            (&mut v.widgets.active, p.raised.lerp_to_gamma(p.text, 0.14), Stroke::new(1.5, p.focus)),
            (&mut v.widgets.open, p.raised.lerp_to_gamma(p.text, 0.08), Stroke::NONE),
        ] {
            state.weak_bg_fill = fill;
            state.bg_fill = fill;
            state.bg_stroke = edge;
            state.fg_stroke = Stroke::new(1.0, p.text);
            state.corner_radius = CornerRadius::same(7);
            state.expansion = 0.0;
        }
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
        ctx.set_visuals_of(theme, v);
    }
    choose(ctx, chosen);
    ctx.all_styles_mut(|style| {
        use egui::TextStyle::{Body, Button, Heading, Small};
        for (kind, font) in
            [(Body, plain(14.0)), (Button, plain(14.0)), (Small, plain(12.5)), (Heading, strong(17.0))]
        {
            style.text_styles.insert(kind, font);
        }
        style.spacing.button_padding = Vec2::new(14.0, 6.0);
        style.spacing.item_spacing = Vec2::new(8.0, 6.0);
        style.spacing.interact_size.y = 32.0;
        style.spacing.menu_margin = egui::Margin::same(6);
        style.interaction.selectable_labels = false;
    });
}
