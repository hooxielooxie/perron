//! The few controls Perron is made of.

use std::sync::Arc;

use eframe::egui::{
    self, Align2, Color32, CursorIcon, FontId, Painter, Popup, PopupCloseBehavior, Pos2, Rect, Response, RichText, Role,
    Sense, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2,
};

use super::theme::{Palette, icon, ink_on, palette, plain, sign, strong};

/// The radius of a profile's circle.
pub const BULLET: f32 = 15.0;

/// Codes for the font of [`icon`].
pub mod icons {
    pub const TERMINAL: &str = "\u{e756}";
    pub const MORE: &str = "\u{e712}";
    pub const SETTINGS: &str = "\u{e713}";
    pub const LOOKS: &str = "\u{e790}";
    pub const KEYBOARD: &str = "\u{e765}";
    pub const BELL: &str = "\u{ea8f}";
    pub const PEOPLE: &str = "\u{e716}";
    pub const INFO: &str = "\u{e946}";
    pub const CHECK: &str = "\u{e73e}";
    pub const WARNING: &str = "\u{e7ba}";
    pub const CLOSE: &str = "\u{e711}";
    pub const SEARCH: &str = "\u{e721}";
    pub const FOLDER: &str = "\u{e8b7}";
    pub const NEW_FOLDER: &str = "\u{e8f4}";
    pub const PERSON: &str = "\u{e77b}";
    pub const PIN: &str = "\u{e718}";
    pub const LINK: &str = "\u{e71b}";
    pub const LIST: &str = "\u{e8a5}";
    pub const EDIT: &str = "\u{e70f}";
    pub const UP: &str = "\u{e74a}";
    pub const DOWN: &str = "\u{e74b}";
    pub const REMOVE: &str = "\u{e738}";
    pub const UNPIN: &str = "\u{e77a}";
    pub const OPEN: &str = "\u{e8a7}";
    pub const READ: &str = "\u{e736}";
    pub const COPY: &str = "\u{e8c8}";
    pub const SAVE: &str = "\u{e74e}";
    pub const UNFOLD: &str = "\u{e76c}";
    pub const FOLD: &str = "\u{e70d}";
    pub const PREVIOUS: &str = "\u{e70e}";
    pub const SIDE_BY_SIDE: &str = "\u{e89a}";
    pub const RESTORE: &str = "\u{e7a7}";
}

fn name_it(response: &Response, name: &str) {
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
}

pub fn heading(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(strong(17.0)));
}

pub fn button(ui: &mut Ui, text: &str) -> Response {
    let p = palette(ui);
    pressable(ui, text, plain(14.0), p.text, p.raised, p.text)
}

/// A button of one `fill` that turns towards `lit` when pointed at, and further when pressed.
fn pressable(ui: &mut Ui, text: &str, font: FontId, ink: Color32, fill: Color32, lit: Color32) -> Response {
    let words = ui.painter().layout_no_wrap(text.to_owned(), font, ink);
    let size = (words.size() + 2.0 * ui.spacing().button_padding).max(vec2(96.0, 32.0));
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), text));
    let held = if response.is_pointer_button_down_on() { 0.06 } else { 0.0 };
    ui.painter().rect_filled(rect, 7, fill.lerp_to_gamma(lit, 0.09 * glow(ui, &response) + held));
    focus_ring(ui, rect, &response, &palette(ui));
    ui.painter().galley(rect.center() - words.size() / 2.0, words, ink);
    response
}

/// How strongly something is lit because it is pointed at or reached with the keyboard, 0 to 1.
pub fn glow(ui: &Ui, response: &Response) -> f32 {
    let is_lit = response.hovered() || response.has_focus() || response.is_pointer_button_down_on();
    ui.ctx().animate_bool(response.id.with("glow"), is_lit)
}

/// What the person should press now, if anything.
pub fn primary(ui: &mut Ui, text: &str) -> Response {
    let p = palette(ui);
    pressable(ui, text, strong(14.0), p.on_ink, p.ink, p.on_ink)
}

/// An icon that opens a menu. `name` is its tooltip and what a screen reader says. The menu stays
/// open while its switches are used; rows that do something close it themselves.
pub fn icon_menu<R>(ui: &mut Ui, glyph: &str, name: &str, content: impl FnOnce(&mut Ui) -> R) -> Response {
    let p = palette(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
    let is_open = Popup::is_id_open(ui.ctx(), Popup::default_response_id(&response));
    let lit = if is_open { 1.0 } else { glow(ui, &response) };
    ui.painter().rect_filled(rect, 7, p.raised.gamma_multiply(lit));
    focus_ring(ui, rect, &response, &p);
    let ink = p.dim.lerp_to_gamma(p.text, lit);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, glyph, icon(16.0), ink);
    Popup::menu(&response).close_behavior(PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        content(ui)
    });
    name_it(&response, name);
    response.on_hover_text(name)
}

pub fn menu_note(ui: &mut Ui, text: impl Into<String>, color: Color32) {
    egui::Frame::new().inner_margin(egui::Margin::symmetric(10, 5)).show(ui, |ui| {
        // Menus justify what they hold, which would tear the words of a longer note apart.
        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.label(RichText::new(text).small().color(color));
        });
    });
}

pub fn menu_row(ui: &mut Ui, glyph: &str, text: &str) -> Response {
    let dim = palette(ui).dim;
    marked_row(ui, text, |painter, at| {
        painter.text(at, Align2::CENTER_CENTER, glyph, icon(14.0), dim);
    })
}

/// A menu row about a profile, with the profile's badge in front.
pub fn menu_profile(ui: &mut Ui, badge: &str, color: Color32, text: &str) -> Response {
    let p = palette(ui);
    marked_row(ui, text, |painter, at| small_bullet(painter, at, badge, color, &p))
}

fn marked_row(ui: &mut Ui, text: &str, mark: impl FnOnce(&Painter, Pos2)) -> Response {
    let p = palette(ui);
    let (rect, response) = menu_line(ui, &p);
    name_it(&response, text);
    let middle = rect.center().y;
    mark(ui.painter(), pos2(rect.left() + 18.0, middle));
    let words = clip(ui, text, plain(14.0), p.text, rect.width() - 46.0);
    ui.painter().galley(pos2(rect.left() + 36.0, middle - words.size().y / 2.0), words, p.text);
    response
}

/// A setting with a switch at its right. Returns whether it was flipped.
pub fn switch(ui: &mut Ui, is_on: &mut bool, text: &str) -> bool {
    let p = palette(ui);
    let (rect, response) = menu_line(ui, &p);
    if response.clicked() {
        *is_on = !*is_on;
    }
    response.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, *is_on, text));
    let middle = rect.center().y;
    ui.painter().text(pos2(rect.left() + 10.0, middle), Align2::LEFT_CENTER, text, plain(14.0), p.text);
    let slot = Rect::from_center_size(pos2(rect.right() - 28.0, middle), vec2(34.0, 18.0));
    let on = ui.ctx().animate_bool(response.id, *is_on);
    ui.painter().rect_filled(slot, 9, p.rail.lerp_to_gamma(p.good, on));
    let knob = pos2(egui::lerp(slot.left() + 9.0..=slot.right() - 9.0, on), middle);
    ui.painter().circle_filled(knob, 6.5, Color32::WHITE);
    response.clicked()
}

/// A setting with a few values, all in sight. Returns whether another one was picked.
pub fn choice<T: Copy + PartialEq>(ui: &mut Ui, name: &str, value: &mut T, options: &[(T, &str)]) -> bool {
    let dim = palette(ui).dim;
    menu_note(ui, name, dim);
    let (slot, _) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
    segments(ui, Rect::from_min_max(slot.min + vec2(10.0, 0.0), slot.max - vec2(10.0, 8.0)), name, value, options)
}

/// The values of a [`choice`] alone, side by side in `slot`.
pub fn segments<T: Copy + PartialEq>(ui: &mut Ui, slot: Rect, name: &str, value: &mut T, options: &[(T, &str)]) -> bool {
    let p = palette(ui);
    ui.painter().rect_filled(slot, 7, p.raised);
    let width = slot.width() / options.len() as f32;
    let before = *value;
    for (i, (option, text)) in options.iter().enumerate() {
        let part = Rect::from_min_size(slot.min + vec2(width * i as f32, 0.0), vec2(width, slot.height()));
        let response = ui.interact(part, ui.scope_id().with((name, i)), Sense::click());
        let is_chosen = *option == before;
        response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, is_chosen, *text));
        if is_chosen {
            ui.painter().rect(part.shrink(2.0), 6, p.panel, Stroke::new(1.0, p.rail), StrokeKind::Inside);
        }
        focus_ring(ui, part, &response, &p);
        let color = if is_chosen || response.hovered() { p.text } else { p.dim };
        ui.painter().text(part.center(), Align2::CENTER_CENTER, text, plain(13.0), color);
        if response.clicked() {
            *value = *option;
        }
    }
    *value != before
}

fn menu_line(ui: &mut Ui, p: &Palette) -> (Rect, Response) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    ui.painter().rect_filled(rect, 6, p.raised.gamma_multiply(glow(ui, &response)));
    (rect, response)
}

/// A profile's badge in its color: filled while its window is open, a ring while it is not.
pub fn bullet(ui: &Ui, center: Pos2, badge: &str, color: Color32, is_open: bool, p: &Palette) {
    filling_bullet(ui, center, badge, color, if is_open { 1.0 } else { 0.0 }, p);
}

/// The same between the two: `filled` goes from 0 to 1 while the window comes up.
pub fn filling_bullet(ui: &Ui, center: Pos2, badge: &str, color: Color32, filled: f32, p: &Palette) {
    let painter = ui.painter();
    painter.circle(center, BULLET - 1.0, p.panel, Stroke::new(2.0, color));
    if filled > 0.0 {
        painter.circle_filled(center, BULLET * filled, color);
    }
    let ink = p.text.lerp_to_gamma(ink_on(color), filled);
    let size = if badge.chars().count() > 1 { 13.5 } else { 17.0 };
    painter.text(center, Align2::CENTER_CENTER, badge, sign(size), ink);
}

/// The same badge, small and pale, for lists.
pub fn small_bullet(painter: &Painter, center: Pos2, badge: &str, color: Color32, p: &Palette) {
    painter.circle_filled(center, 9.5, p.board.lerp_to_gamma(color, 0.26));
    let size = if badge.chars().count() > 1 { 9.5 } else { 12.0 };
    painter.text(center, Align2::CENTER_CENTER, badge, sign(size), color.lerp_to_gamma(p.text, 0.55));
}

/// How something went: a check, or an exclamation mark, in a small disc.
pub fn verdict(painter: &Painter, center: Pos2, disc: Color32, ink: Color32, is_error: bool) {
    painter.circle_filled(center, 8.0, disc);
    let stroke = Stroke::new(1.6, ink);
    if is_error {
        painter.line_segment([center - vec2(0.0, 4.0), center + vec2(0.0, 0.8)], stroke);
        painter.circle_filled(center + vec2(0.0, 3.6), 1.0, ink);
    } else {
        let check = [vec2(-3.4, 0.2), vec2(-1.0, 2.7), vec2(3.5, -2.5)];
        painter.add(egui::Shape::line(check.map(|at| center + at).to_vec(), stroke));
    }
}

pub fn plus(painter: &Painter, center: Pos2, arm: f32, color: Color32) {
    let stroke = Stroke::new(1.5, color);
    painter.line_segment([center - vec2(arm, 0.0), center + vec2(arm, 0.0)], stroke);
    painter.line_segment([center - vec2(0.0, arm), center + vec2(0.0, arm)], stroke);
}

/// How much of a limit is used: name, bar, percent.
pub fn gauge(ui: &Ui, rect: Rect, name: &str, percent: u8, p: &Palette) {
    let painter = ui.painter();
    let middle = rect.center().y;
    let is_high = percent >= 80;
    painter.text(pos2(rect.left(), middle), Align2::LEFT_CENTER, name, plain(12.0), p.dim);
    let ink = if is_high { p.alert } else { p.text };
    painter.text(pos2(rect.right(), middle), Align2::RIGHT_CENTER, format!("{percent}%"), plain(12.0), ink);
    let bar = Rect::from_min_max(pos2(rect.left() + 48.0, middle - 2.0), pos2(rect.right() - 36.0, middle + 2.0));
    painter.rect_filled(bar, 2, p.raised);
    let width = bar.width() * f32::from(percent.min(100)) / 100.0;
    let fill = if is_high { p.alert } else { p.dim };
    painter.rect_filled(Rect::from_min_size(bar.min, vec2(width, bar.height())), 2, fill);
}

pub fn focus_ring(ui: &Ui, rect: Rect, response: &Response, p: &Palette) {
    if response.has_focus() {
        ui.painter().rect_stroke(rect, 8, Stroke::new(1.5, p.focus), StrokeKind::Inside);
    }
}

pub fn clickable(response: Response, name: &str) -> Response {
    name_it(&response, name);
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// One line of text, cut with an ellipsis at `width`.
pub fn clip(ui: &Ui, text: &str, font: FontId, color: Color32, width: f32) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    ui.painter().layout_job(job)
}
