//! A sheet: a panel over the dimmed window. Every overlay of Perron is one, so they look, open
//! and close alike.

use eframe::egui::{self, Color32, Stroke, Ui, vec2};

use super::motion;
use super::theme::{DARK, LIGHT};

/// How far below its place a sheet starts.
const RISE: f32 = 10.0;

pub struct Sheet<R> {
    pub inner: R,
    /// Escape was pressed or the dimmed part was clicked.
    pub should_close: bool,
}

pub fn sheet<R>(ctx: &egui::Context, name: &str, width: f32, content: impl FnOnce(&mut Ui) -> R) -> Sheet<R> {
    let shown = panel(ctx, name, width, content);
    let should_close = shown.should_close();
    Sheet { inner: shown.inner, should_close }
}

/// A sheet that leaves closing to its owner.
pub fn panel<R>(ctx: &egui::Context, name: &str, width: f32, content: impl FnOnce(&mut Ui) -> R) -> egui::ModalResponse<R> {
    let p = if ctx.global_style().visuals.dark_mode { DARK } else { LIGHT };
    let frame = egui::Frame::new()
        .fill(p.panel)
        .stroke(Stroke::new(1.0, p.line))
        .corner_radius(14)
        .inner_margin(20)
        .shadow(egui::Shadow { offset: [0, 12], blur: 40, spread: 0, color: Color32::from_black_alpha(90) });
    let width = width.min(ctx.content_rect().width() - 72.0);
    let id = egui::Id::unique(("sheet", name));
    let come = motion::appear(ctx, id.with("come"), 0.18);
    let area = egui::Modal::default_area(id)
        .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, RISE * (1.0 - come)))
        .fade_in(false);
    egui::Modal::new(id)
        .area(area)
        .frame(egui::Frame::NONE)
        .backdrop_color(Color32::from_black_alpha(if p.board.r() < 128 { 135 } else { 95 }).gamma_multiply(come))
        .show(ctx, |ui| {
            ui.multiply_opacity(come);
            let sheet = frame.show(ui, |ui| {
                ui.set_width(width);
                content(ui)
            });
            sheet.inner
        })
}
