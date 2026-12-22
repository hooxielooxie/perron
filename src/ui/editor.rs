//! The dialogs about one profile: its name, color and badge, and taking it off the list.

use eframe::egui::{
    self, Align, Color32, Key, Layout, Modifiers, Rect, RichText, Sense, Stroke, StrokeKind, Ui, vec2,
};

use super::App;
use super::picker::Picker;
use super::theme::{Palette, hex, palette, strong};
use super::widgets::{self, button, primary};
use crate::config::{COLORS, Looks, MAX_BADGE, MAX_NAME};
use crate::lang::tr;
use crate::t;

pub(super) enum Dialog {
    Edit(Draft),
    /// Asks before taking the profile with this id off the list.
    Remove(String),
}

/// What the form holds until it is saved.
pub(super) struct Draft {
    /// The profile being changed; `None` for a new one.
    id: Option<String>,
    looks: Looks,
    picker: Picker,
    /// Not drawn yet: the first frame puts the cursor into the name.
    is_new: bool,
}

impl Draft {
    fn new(id: Option<String>, looks: Looks) -> Self {
        Self { id, picker: Picker::at(&looks.color), looks, is_new: true }
    }
}

/// What a dialog's buttons said in this frame.
#[derive(Clone, Copy, PartialEq)]
enum Reply {
    None,
    Cancel,
    Accept,
}

impl App {
    pub(super) fn add_profile(&mut self) {
        let looks = Looks { color: self.config.free_color().into(), ..Looks::default() };
        self.dialog = Some(Dialog::Edit(Draft::new(None, looks)));
    }

    pub(super) fn edit_profile(&mut self, id: &str) {
        let Some(profile) = self.config.get(id) else { return };
        let looks = Looks {
            name: profile.name.clone(),
            color: profile.color.clone(),
            badge: profile.badge.clone().unwrap_or_default(),
        };
        self.dialog = Some(Dialog::Edit(Draft::new(Some(id.to_owned()), looks)));
    }

    pub(super) fn show_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.dialog.take() else { return };
        let reply = match &mut dialog {
            Dialog::Edit(draft) => self.edit_form(ctx, draft),
            Dialog::Remove(id) => self.removal_question(ctx, id),
        };
        match (reply, dialog) {
            (Reply::None, dialog) => self.dialog = Some(dialog),
            (Reply::Cancel, _) => {}
            (Reply::Accept, Dialog::Edit(draft)) => match draft.id {
                Some(id) => {
                    self.config.dress(&id, &draft.looks);
                    self.profiles_changed();
                }
                None => {
                    let id = self.config.add(&draft.looks);
                    self.profiles_changed();
                    self.log_in(&id);
                }
            },
            (Reply::Accept, Dialog::Remove(id)) => {
                if self.config.remove(&id) {
                    self.profiles_changed();
                    self.say(tr("Removed. Settings can bring it back.", "Профиль убран. Вернуть его можно в настройках."), false);
                }
            }
        }
    }

    fn edit_form(&self, ctx: &egui::Context, draft: &mut Draft) -> Reply {
        let is_added = draft.id.is_none();
        let number = draft.id.as_deref().map_or(self.config.profiles.len() + 1, |id| self.config.number(id));
        let title = if is_added { tr("New profile", "Новый профиль") } else { tr("Profile", "Профиль") };
        modal(ctx, title, |ui, p| {
            ui.horizontal(|ui| {
                let (at, _) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::hover());
                let badge = draft.looks.badge.trim();
                let badge = if badge.is_empty() { number.to_string() } else { badge.to_owned() };
                widgets::bullet(ui, at.center(), &badge, hex(&draft.looks.color), true, p);
                let name = egui::TextEdit::singleline(&mut draft.looks.name)
                    .hint_text(tr("Name, such as Studio", "Название, например «Студия»"))
                    .char_limit(MAX_NAME)
                    .margin(vec2(10.0, 8.0))
                    .desired_width(f32::INFINITY);
                let field = ui.add(name);
                if std::mem::take(&mut draft.is_new) {
                    field.request_focus();
                }
            });

            caption(ui, tr("Color", "Цвет"), p);
            color_row(ui, &mut draft.looks.color, &mut draft.picker, p);

            caption(ui, tr("Badge", "Значок"), p);
            ui.horizontal(|ui| {
                let badge = egui::TextEdit::singleline(&mut draft.looks.badge)
                    .hint_text(number.to_string())
                    .char_limit(MAX_BADGE)
                    .align(egui::Align2::CENTER_CENTER)
                    .margin(vec2(8.0, 8.0))
                    .desired_width(44.0);
                ui.add(badge);
                let about = tr("One or two letters instead of the number", "Одна-две буквы вместо номера");
                ui.label(RichText::new(about).small().color(p.dim));
            });
            if is_added {
                ui.add_space(4.0);
                let about = tr(
                    "The profile gets a Claude window, a sign-in and a terminal of its own.",
                    "У профиля будут своё окно Claude, свой вход и свой терминал.",
                );
                ui.label(RichText::new(about).small().color(p.dim));
            }
            let accept = if is_added { tr("Add and sign in", "Добавить и войти") } else { tr("Save", "Сохранить") };
            replies(ui, accept)
        })
    }

    fn removal_question(&self, ctx: &egui::Context, id: &str) -> Reply {
        let Some(profile) = self.config.get(id) else { return Reply::Cancel };
        let name = &profile.name;
        modal(ctx, &t!("Remove “{name}” from Perron?", "Убрать «{name}» из Perron?"), |ui, p| {
            let kept = tr(
                "Its sign-in and sessions stay on this computer. Settings can bring the profile back.",
                "Вход и сессии останутся на компьютере. Вернуть профиль можно в настройках.",
            );
            ui.label(RichText::new(kept).color(p.dim));
            if self.is_running(id) {
                let open = tr(
                    "Its window stays open. Close it yourself when you no longer need it.",
                    "Его окно останется открытым. Закройте его сами, когда оно станет не нужно.",
                );
                ui.label(RichText::new(open).color(p.dim));
            }
            replies(ui, tr("Remove", "Убрать"))
        })
    }
}

/// A dialog in the middle of the window. Escape cancels it and Enter accepts; a click beside it
/// does nothing, so that a slip of the mouse doesn't throw away what was typed.
fn modal(ctx: &egui::Context, title: &str, content: impl FnOnce(&mut Ui, &Palette) -> Reply) -> Reply {
    let shown = super::sheet::panel(ctx, "dialog", 372.0, |ui| {
        ui.spacing_mut().item_spacing.y = 10.0;
        ui.label(RichText::new(title).font(strong(17.0)));
        let p = palette(ui);
        content(ui, &p)
    });
    if shown.inner != Reply::None || !shown.is_top_modal || shown.any_popup_open {
        return shown.inner;
    }
    ctx.input_mut(|input| {
        if input.consume_key(Modifiers::NONE, Key::Escape) {
            Reply::Cancel
        } else if input.consume_key(Modifiers::NONE, Key::Enter) {
            Reply::Accept
        } else {
            Reply::None
        }
    })
}

fn caption(ui: &mut Ui, text: &str, p: &Palette) {
    ui.add_space(2.0);
    ui.label(RichText::new(text).small().color(p.dim));
}

fn replies(ui: &mut Ui, accept: &str) -> Reply {
    ui.add_space(6.0);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
        let accepted = primary(ui, accept).clicked();
        let cancelled = button(ui, tr("Cancel", "Отмена")).clicked();
        match (accepted, cancelled) {
            (true, _) => Reply::Accept,
            (_, true) => Reply::Cancel,
            _ => Reply::None,
        }
    })
    .inner
}

/// The ready colors, and a last circle that opens a picker for any other.
fn color_row(ui: &mut Ui, color: &mut String, picker: &mut Picker, p: &Palette) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        for ready in COLORS {
            let (rect, response) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::click());
            let response = widgets::clickable(response, super::welcome::color_name(ready));
            swatch(ui, rect, hex(ready), color == ready, response.has_focus(), p);
            if response.clicked() {
                *color = ready.into();
            }
        }
        let is_own = !COLORS.contains(&color.as_str());
        let (rect, response) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::click());
        let response = widgets::clickable(response, tr("Another color", "Другой цвет"));
        if is_own {
            swatch(ui, rect, hex(color), true, response.has_focus(), p);
        } else {
            ui.painter().circle_stroke(rect.center(), 11.0, Stroke::new(1.5, p.rail));
            widgets::plus(ui.painter(), rect.center(), 5.0, p.dim);
        }
        let response = response.on_hover_text(tr("Another color", "Другой цвет"));
        egui::Popup::menu(&response).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            egui::Frame::new().inner_margin(8).show(ui, |ui| picker.show(ui, color));
        });
    });
}

fn swatch(ui: &Ui, rect: Rect, color: Color32, is_chosen: bool, is_focused: bool, p: &Palette) {
    ui.painter().circle_filled(rect.center(), if is_chosen { 9.0 } else { 12.0 }, color);
    if is_chosen {
        ui.painter().circle_stroke(rect.center(), 13.0, Stroke::new(2.0, p.text));
    } else if is_focused {
        ui.painter().rect_stroke(rect, 15, Stroke::new(1.5, p.focus), StrokeKind::Inside);
    }
}
