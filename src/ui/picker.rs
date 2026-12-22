//! A small color picker: a shade square, a hue strip and a field for the color's code.

use eframe::egui::{
    self, Color32, CornerRadius, Mesh, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, ecolor::Hsva, pos2, vec2,
};

use super::theme::{Palette, palette};
use super::widgets;
use crate::lang::tr;

const WIDTH: f32 = 208.0;

/// Where the picker stands. Kept beside the color itself, because black and gray have no hue to
/// read back.
pub(super) struct Picker {
    hsva: Hsva,
    code: String,
}

impl Picker {
    pub fn at(color: &str) -> Self {
        Self { hsva: Hsva::from(super::theme::hex(color)), code: color.to_owned() }
    }

    /// Draws the picker and changes `color`, a `#rrggbb` code, when another one is picked.
    pub fn show(&mut self, ui: &mut Ui, color: &mut String) {
        if color_code(self.hsva) != *color {
            *self = Self::at(color);
        }
        let p = palette(ui);
        ui.set_width(WIDTH);
        ui.spacing_mut().item_spacing.y = 10.0;
        let mut is_moved = self.shades(ui, &p);
        is_moved |= self.hues(ui, &p);
        if is_moved {
            *color = color_code(self.hsva);
            self.code.clone_from(color);
        }
        let field = egui::TextEdit::singleline(&mut self.code)
            .hint_text("#rrggbb")
            .char_limit(7)
            .margin(vec2(10.0, 7.0))
            .desired_width(f32::INFINITY);
        if ui.add(field).changed()
            && let Some(typed) = parse(&self.code)
        {
            self.hsva = Hsva::from(typed);
            *color = color_code(self.hsva);
        }
    }

    /// From white to the full hue across, and down to black.
    fn shades(&mut self, ui: &mut Ui, p: &Palette) -> bool {
        const STEPS: usize = 16;
        let (rect, response) = ui.allocate_exact_size(vec2(WIDTH, 132.0), Sense::click_and_drag());
        let response = widgets::clickable(response, tr("Shade", "Оттенок"));
        let is_moved = match response.interact_pointer_pos() {
            Some(at) => {
                self.hsva.s = ((at.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
                self.hsva.v = 1.0 - ((at.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
                true
            }
            None => false,
        };
        let mut mesh = Mesh::default();
        for row in 0..=STEPS {
            for column in 0..=STEPS {
                let (s, down) = (column as f32 / STEPS as f32, row as f32 / STEPS as f32);
                let at = rect.min + vec2(s * rect.width(), down * rect.height());
                mesh.colored_vertex(at, Hsva::new(self.hsva.h, s, 1.0 - down, 1.0).into());
                if row > 0 && column > 0 {
                    let i = (row * (STEPS + 1) + column) as u32;
                    let above = i - (STEPS as u32 + 1);
                    mesh.add_triangle(i, i - 1, above - 1);
                    mesh.add_triangle(i, above - 1, above);
                }
            }
        }
        ui.painter().add(Shape::mesh(mesh));
        round_corners(ui, rect, p);
        let knob = pos2(
            rect.left() + self.hsva.s * rect.width(),
            rect.top() + (1.0 - self.hsva.v) * rect.height(),
        );
        draw_knob(ui, knob, self.hsva.into());
        is_moved
    }

    fn hues(&mut self, ui: &mut Ui, p: &Palette) -> bool {
        const STEPS: u32 = 24;
        let (rect, response) = ui.allocate_exact_size(vec2(WIDTH, 16.0), Sense::click_and_drag());
        let response = widgets::clickable(response, tr("Hue", "Тон"));
        let is_moved = match response.interact_pointer_pos() {
            Some(at) => {
                // The far right end is the same red as the left one; stop just short of it.
                self.hsva.h = ((at.x - rect.left()) / rect.width()).clamp(0.0, 0.999);
                true
            }
            None => false,
        };
        let mut mesh = Mesh::default();
        for i in 0..=STEPS {
            let h = i as f32 / STEPS as f32;
            let x = rect.left() + h * rect.width();
            let color = Hsva::new(h, 1.0, 1.0, 1.0).into();
            mesh.colored_vertex(pos2(x, rect.top()), color);
            mesh.colored_vertex(pos2(x, rect.bottom()), color);
            if i > 0 {
                mesh.add_triangle(2 * i - 2, 2 * i - 1, 2 * i);
                mesh.add_triangle(2 * i - 1, 2 * i, 2 * i + 1);
            }
        }
        ui.painter().add(Shape::mesh(mesh));
        round_corners(ui, rect, p);
        let knob = pos2(rect.left() + self.hsva.h * rect.width(), rect.center().y);
        draw_knob(ui, knob, Hsva::new(self.hsva.h, 1.0, 1.0, 1.0).into());
        is_moved
    }
}

/// Meshes have square corners; a frame in the panel's color rounds them off.
fn round_corners(ui: &Ui, rect: Rect, p: &Palette) {
    let frame = rect.expand(3.0);
    ui.painter().rect_stroke(frame, CornerRadius::same(9), Stroke::new(3.0, p.panel), StrokeKind::Inside);
    ui.painter().rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0, p.line), StrokeKind::Inside);
}

fn draw_knob(ui: &Ui, at: Pos2, color: Color32) {
    ui.painter().circle(at, 7.5, color, Stroke::new(2.0, Color32::WHITE));
    ui.painter().circle_stroke(at, 8.5, Stroke::new(1.0, Color32::from_black_alpha(90)));
}

fn color_code(color: Hsva) -> String {
    let c = Color32::from(color);
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

/// Reads `#rrggbb`, with or without the `#`.
fn parse(code: &str) -> Option<Color32> {
    let digits = code.trim().trim_start_matches('#');
    let is_full = digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit());
    is_full.then(|| Color32::from_hex(&format!("#{digits}")).ok()).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::COLORS;

    #[test]
    fn a_color_survives_the_picker() {
        for color in COLORS.iter().chain(&["#000000", "#ffffff", "#010203"]) {
            assert_eq!(color_code(Picker::at(color).hsva), **color);
        }
    }

    #[test]
    fn only_whole_codes_are_read() {
        assert_eq!(parse("1E90FF"), Some(Color32::from_rgb(0x1e, 0x90, 0xff)));
        assert_eq!(parse(" #1e90ff "), parse("1E90FF"));
        for bad in ["", "#", "#1e9", "#1e90fg", "красный"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }
}
