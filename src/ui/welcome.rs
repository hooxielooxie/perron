//! The guide of the first run: which Claudes there are, how sign-ins find their window, and
//! signing in to each. A light travels along its track as the steps go by.

use eframe::egui::{
    self, Align, Align2, Color32, Layout, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};

use super::settings::{icon_button, key_caps, open_page};
use super::theme::{Palette, hex, icon, palette, plain, sign, strong};
use super::widgets::{self, button, icons, primary};
use super::{App, motion, sheet};
use crate::config::{COLORS, Looks, MAX_NAME};
use crate::lang::tr;
use crate::{claude, health, setup, t};

/// More would not fit on the smallest window; the rest can be added later.
const MOST_DRAFTS: usize = 5;

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Profiles,
    Links,
    SignIns,
}

impl Step {
    const ALL: [Self; 3] = [Self::Profiles, Self::Links, Self::SignIns];

    fn name(self) -> &'static str {
        match self {
            Self::Profiles => tr("Your Claudes", "Ваши Claude"),
            Self::Links => tr("Links", "Ссылки"),
            Self::SignIns => tr("Sign-ins", "Вход"),
        }
    }
}

/// A profile as it is being named.
struct Draft {
    /// `None` until the profile is really made, when the step is left.
    id: Option<String>,
    looks: Looks,
}

pub(super) struct Welcome {
    step: Step,
    drafts: Vec<Draft>,
}

/// What the buttons said in this frame.
enum Reply {
    None,
    Go(Step),
    Close,
}

impl App {
    pub(super) fn show_welcome(&mut self, ctx: &egui::Context) {
        if self.config.is_welcomed {
            return;
        }
        let mut welcome = self.welcome.take().unwrap_or_else(|| self.begin_welcome());
        let shown = sheet::sheet(ctx, "welcome", 560.0, |ui| {
            let p = palette(ui);
            ui.spacing_mut().item_spacing.y = 8.0;
            track(ui, welcome.step, &p);
            ui.add_space(6.0);
            ui.set_min_height((ui.ctx().content_rect().height() - 190.0).clamp(200.0, 300.0));
            ui.set_opacity(motion::appear(ui.ctx(), step_id(), 0.22));
            match welcome.step {
                Step::Profiles => self.name_them(ui, &mut welcome.drafts, &p),
                Step::Links => self.choose_links(ui, &p),
                Step::SignIns if self.lacks_claude() => ask_for_claude(ui, &p),
                Step::SignIns => self.sign_in_to_each(ui, &p),
            }
        });
        // A click beside the guide must not throw away the names typed so far; Escape does close it.
        let is_escaped = shown.should_close && !ctx.input(|input| input.pointer.any_click());
        match shown.inner {
            Reply::Go(step) => {
                if welcome.step == Step::Profiles {
                    self.make_profiles(&mut welcome.drafts);
                }
                welcome.step = step;
                motion::forget(ctx, step_id());
                self.welcome = Some(welcome);
            }
            Reply::None if !is_escaped => self.welcome = Some(welcome),
            Reply::None | Reply::Close => {
                // The guide won't come back, so what was typed in it is kept.
                if welcome.step == Step::Profiles {
                    self.make_profiles(&mut welcome.drafts);
                }
                self.config.is_welcomed = true;
                self.save();
            }
        }
    }

    fn begin_welcome(&self) -> Welcome {
        let drafts = self.config.profiles.iter().map(|profile| Draft {
            id: Some(profile.id.clone()),
            looks: Looks {
                name: profile.name.clone(),
                color: profile.color.clone(),
                badge: profile.badge.clone().unwrap_or_default(),
            },
        });
        Welcome { step: Step::Profiles, drafts: drafts.collect() }
    }

    fn make_profiles(&mut self, drafts: &mut [Draft]) {
        for draft in drafts {
            match &draft.id {
                Some(id) => self.config.dress(id, &draft.looks),
                None => draft.id = Some(self.config.add(&draft.looks)),
            }
        }
        self.profiles_changed();
    }

    fn name_them(&self, ui: &mut Ui, drafts: &mut Vec<Draft>, p: &Palette) -> Reply {
        let about = tr(
            "Give each account or workspace a name and a color. Every one gets its own window, sign-in and terminal.",
            "Дайте каждому аккаунту или воркспейсу имя и цвет. У каждого будут своё окно, свой вход и свой терминал.",
        );
        title(ui, tr("Which Claudes do you use?", "Какими Claude вы пользуетесь?"), about, p);
        let mut gone = None;
        for (i, draft) in drafts.iter_mut().enumerate() {
            if draft_row(ui, i, draft, p) {
                gone = Some(i);
            }
        }
        if let Some(i) = gone {
            drafts.remove(i);
        }
        if drafts.len() < MOST_DRAFTS {
            suggestions(ui, drafts);
        }
        footer(ui, |ui| {
            let next = primary(ui, tr("Continue", "Дальше")).clicked();
            if next { Reply::Go(Step::Links) } else { skip_guide(ui) }
        })
    }

    fn choose_links(&mut self, ui: &mut Ui, p: &Palette) -> Reply {
        let system = if cfg!(windows) { "Windows" } else { tr("the system", "система") };
        let about = t!(
            "The browser ends every sign-in with a claude:// link, and {system} hands it to a single program. If that is Perron, the link goes to the window that asked for it. Otherwise it may sign in the wrong Claude.",
            "Браузер завершает каждый вход ссылкой claude://, а {system} отдаёт её одной программе. Если это Perron, ссылка попадёт в то окно, которое её ждёт. Иначе войти может не тот Claude."
        );
        title(ui, tr("Sign-ins to the right window", "Вход в нужное окно"), &about, p);
        let is_done = self.now.handles_links;
        let state = if is_done {
            tr("Done: sign-in links come to Perron", "Готово: ссылки для входа приходят в Perron")
        } else if cfg!(target_os = "macos") {
            tr("macOS will ask whether Perron may open claude:// links", "macOS спросит, можно ли Perron открывать ссылки claude://")
        } else if cfg!(target_os = "linux") {
            tr("Perron is not yet the program that opens claude:// links", "Ссылки claude:// пока открывает не Perron")
        } else {
            tr("In the settings that open, pick Perron for CLAUDE", "В открывшихся настройках выберите Perron для CLAUDE")
        };
        task_row(ui, is_done, state, p);
        footer(ui, |ui| {
            if is_done {
                if primary(ui, tr("Continue", "Дальше")).clicked() {
                    return Reply::Go(Step::SignIns);
                }
            } else {
                let choose = if cfg!(windows) {
                    tr("Open Windows’ settings", "Открыть настройки Windows")
                } else {
                    tr("Choose Perron", "Выбрать Perron")
                };
                if primary(ui, choose).clicked() {
                    self.check(setup::open_default_apps());
                }
                if button(ui, tr("Later", "Позже")).clicked() {
                    return Reply::Go(Step::SignIns);
                }
            }
            back(ui, Step::Profiles)
        })
    }

    fn sign_in_to_each(&mut self, ui: &mut Ui, p: &Palette) -> Reply {
        let about = tr(
            "Each opens its own window and the browser. Sign in there with the account you want in that window.",
            "Для каждого откроются своё окно и браузер. Войдите там в тот аккаунт, который нужен в этом окне.",
        );
        title(ui, tr("Sign in to each", "Войдите в каждый"), about, p);
        let mut asked = None;
        let height = (ui.ctx().content_rect().height() - 376.0).max(96.0);
        egui::ScrollArea::vertical().max_height(height).show(ui, |ui| {
            for profile in &self.config.profiles {
                let trouble = health::trouble(&profile.id, &self.config, &self.now.statuses);
                let needs_login = trouble.is_some_and(|trouble| trouble.needs_login());
                let state = if !self.is_loaded {
                    (String::new(), p.dim)
                } else if !needs_login {
                    (tr("Signed in", "Вход выполнен").to_owned(), p.good)
                } else if self.is_running(&profile.id) || self.starting.contains_key(&profile.id) {
                    (tr("Waiting for the sign-in", "Ждёт входа").to_owned(), p.dim)
                } else {
                    (tr("Not signed in", "Вход не выполнен").to_owned(), p.dim)
                };
                let badge = self.config.badge(profile);
                if sign_in_row(ui, &badge, hex(&profile.color), &profile.name, state, needs_login, p) {
                    asked = Some(profile.id.clone());
                }
            }
        });
        if let Some(id) = asked {
            self.log_in(&id);
        }
        ui.add_space(4.0);
        ui.label(RichText::new(tr("Three keys worth knowing", "Три полезных сочетания")).small().color(p.dim));
        for (keys, about) in [
            ("Ctrl+Alt+1", tr("opens the first Claude from any program", "открывает первый Claude из любой программы")),
            ("Ctrl+Alt+K", tr("finds a session or a profile from anywhere", "находит сессию или профиль откуда угодно")),
            ("Ctrl+K", tr("does the same in Perron’s window", "делает то же в окне Perron")),
        ] {
            let (row, response) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
            let spoken = format!("{keys} {about}");
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &spoken));
            let end = key_caps(ui.painter(), row.left_center(), keys, p);
            ui.painter().text(pos2(end + 6.0, row.center().y), Align2::LEFT_CENTER, about, plain(13.0), p.text);
        }
        footer(ui, |ui| {
            if primary(ui, tr("Done", "Готово")).clicked() { Reply::Close } else { back(ui, Step::Links) }
        })
    }
}

/// The last step on a computer without Claude Desktop. It turns into the sign-ins once Claude is there.
fn ask_for_claude(ui: &mut Ui, p: &Palette) -> Reply {
    let about = tr(
        "Every profile is a window of the Claude Desktop app, and this computer does not have the app yet. Install it and come back: Perron will notice, and you can sign in here.",
        "Каждый профиль открывает окно приложения Claude Desktop, а его на этом компьютере ещё нет. Установите его и вернитесь: Perron сам это заметит, и здесь можно будет войти.",
    );
    title(ui, tr("First, Claude itself", "Сначала сам Claude"), about, p);
    task_row(ui, false, claude::not_installed(), p);
    footer(ui, |ui| {
        if primary(ui, tr("Download Claude", "Скачать Claude")).clicked() {
            open_page(ui.ctx(), claude::DOWNLOAD_PAGE);
        }
        if button(ui, tr("Later", "Позже")).clicked() { Reply::Close } else { back(ui, Step::Links) }
    })
}

/// Something to do outside Perron, with a check once it is done.
fn task_row(ui: &mut Ui, is_done: bool, text: &str, p: &Palette) {
    let (row, response) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
    ui.painter().rect_filled(row, 10, p.raised);
    let turned = if motion::is_on(ui.ctx()) {
        ui.ctx().animate_bool_with_time(egui::Id::unique("welcome task"), is_done, 0.24)
    } else {
        f32::from(u8::from(is_done))
    };
    let sign_at = pos2(row.left() + 30.0, row.center().y);
    ui.painter().circle_stroke(sign_at, 12.0, Stroke::new(2.0, p.rail));
    ui.painter().circle_filled(sign_at, 13.0 * turned, p.good);
    ui.painter().text(sign_at, Align2::CENTER_CENTER, icons::CHECK, icon(14.0), p.panel.gamma_multiply(turned));
    ui.painter().text(pos2(row.left() + 56.0, row.center().y), Align2::LEFT_CENTER, text, plain(14.0), p.text);
}

fn step_id() -> egui::Id {
    egui::Id::unique("welcome step")
}

fn title(ui: &mut Ui, text: &str, about: &str, p: &Palette) {
    ui.label(RichText::new(text).font(strong(17.0)));
    ui.label(RichText::new(about).color(p.dim));
    ui.add_space(4.0);
}

/// The buttons at the bottom of a step, from the right.
fn footer(ui: &mut Ui, buttons: impl FnOnce(&mut Ui) -> Reply) -> Reply {
    ui.add_space((ui.min_rect().top() + ui.min_size().y - ui.cursor().top() - 32.0).max(8.0));
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), buttons).inner
}

fn skip_guide(ui: &mut Ui) -> Reply {
    if quiet(ui, tr("Skip the guide", "Пропустить")) { Reply::Close } else { Reply::None }
}

fn back(ui: &mut Ui, step: Step) -> Reply {
    if quiet(ui, tr("Back", "Назад")) { Reply::Go(step) } else { Reply::None }
}

/// A button without a face, at the left of the footer.
fn quiet(ui: &mut Ui, text: &str) -> bool {
    let p = palette(ui);
    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
        ui.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
        ui.add(egui::Button::new(RichText::new(text).color(p.dim))).clicked()
    })
    .inner
}

/// Three stops on one line. The light stands at the present step; the line behind it is done.
fn track(ui: &mut Ui, step: Step, p: &Palette) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
    let (number, count, name) = (step as usize + 1, Step::ALL.len(), step.name());
    let spoken = t!("Step {number} of {count}: {name}", "Шаг {number} из {count}: {name}");
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &spoken));
    let target = step as usize as f32;
    let place = if motion::is_on(ui.ctx()) {
        ui.ctx().animate_value_with_time(egui::Id::unique("welcome light"), target, 0.26)
    } else {
        target
    };
    let y = rect.top() + 14.0;
    let (left, right) = (rect.left() + 60.0, rect.right() - 60.0);
    let x = |stop: f32| egui::lerp(left..=right, stop / (count - 1) as f32);
    let painter = ui.painter();
    painter.line_segment([pos2(left, y), pos2(right, y)], Stroke::new(3.0, p.rail));
    painter.line_segment([pos2(left, y), pos2(x(place), y)], Stroke::new(3.0, p.good));
    for stop in Step::ALL {
        let at = pos2(x(stop as usize as f32), y);
        let is_passed = place > stop as usize as f32 + 0.5;
        let is_reached = place > stop as usize as f32 - 0.02;
        if is_passed {
            painter.circle_filled(at, 11.0, p.good);
            painter.text(at, Align2::CENTER_CENTER, icons::CHECK, icon(12.0), p.panel);
        } else {
            painter.circle(at, 11.0, p.panel, Stroke::new(2.0, if is_reached { p.good } else { p.rail }));
            let ink = if is_reached { p.text } else { p.dim };
            painter.text(at, Align2::CENTER_CENTER, stop as usize + 1, sign(13.0), ink);
        }
        let (font, ink) = if stop == step { (strong(12.5), p.text) } else { (plain(12.5), p.dim) };
        painter.text(pos2(at.x, rect.bottom()), Align2::CENTER_BOTTOM, stop.name(), font, ink);
    }
    let is_between = (place - place.round()).abs() > 0.02;
    if is_between {
        painter.circle_filled(pos2(x(place), y), 9.0, p.good.gamma_multiply(0.3));
        painter.circle_filled(pos2(x(place), y), 5.0, p.text);
    }
}

/// One profile's name and color. Returns whether it was taken away.
fn draft_row(ui: &mut Ui, i: usize, draft: &mut Draft, p: &Palette) -> bool {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let (slot, _) = ui.allocate_exact_size(vec2(36.0, 34.0), Sense::hover());
        widgets::bullet(ui, slot.center(), &(i + 1).to_string(), hex(&draft.looks.color), true, p);
        let name = egui::TextEdit::singleline(&mut draft.looks.name)
            .id(egui::Id::unique(("welcome name", i)))
            .hint_text(tr("Name", "Название"))
            .char_limit(MAX_NAME)
            .margin(vec2(10.0, 7.0))
            .desired_width(ui.available_width() - 8.0 * 27.0 - 60.0);
        ui.add(name);
        ui.add_space(8.0);
        for color in COLORS {
            let (rect, response) = ui.allocate_exact_size(vec2(23.0, 30.0), Sense::click());
            let response = widgets::clickable(response, color_name(color));
            let is_chosen = draft.looks.color == color;
            ui.painter().circle_filled(rect.center(), if is_chosen { 6.5 } else { 8.5 }, hex(color));
            if is_chosen {
                ui.painter().circle_stroke(rect.center(), 10.0, Stroke::new(1.5, p.text));
            }
            if response.has_focus() {
                ui.painter().rect_stroke(rect, 6, Stroke::new(1.5, p.focus), StrokeKind::Inside);
            }
            if response.clicked() {
                draft.looks.color = color.into();
            }
        }
        // The first Claude is the one already on this computer.
        i > 0 && draft.id.is_none() && icon_button(ui, icons::CLOSE, tr("Remove", "Убрать")).clicked()
    })
    .inner
}

/// Names most people need, each a click away.
fn suggestions(ui: &mut Ui, drafts: &mut Vec<Draft>) {
    ui.horizontal(|ui| {
        ui.add_space(40.0);
        let work = tr("Work", "Работа");
        let personal = tr("Personal", "Личный");
        for (label, name) in [(personal, personal), (work, work), (tr("Another", "Ещё один"), "")] {
            if !name.is_empty() && drafts.iter().any(|draft| draft.looks.name == name) {
                continue;
            }
            if ui.button(format!("+  {label}")).clicked() {
                let color = free_color(drafts);
                drafts.push(Draft { id: None, looks: Looks { name: name.into(), color, badge: String::new() } });
                let field = egui::Id::unique(("welcome name", drafts.len() - 1));
                if name.is_empty() {
                    ui.memory_mut(|memory| memory.request_focus(field));
                }
            }
        }
    });
}

/// What a screen reader calls one of the ready colors.
pub(super) fn color_name(color: &str) -> &str {
    let names = [
        tr("Yellow", "Жёлтый"),
        tr("Teal", "Бирюзовый"),
        tr("Purple", "Фиолетовый"),
        tr("Orange", "Оранжевый"),
        tr("Blue", "Синий"),
        tr("Pink", "Розовый"),
        tr("Green", "Зелёный"),
        tr("Gray", "Серый"),
    ];
    COLORS.iter().position(|ready| *ready == color).map_or(color, |i| names[i])
}

fn free_color(drafts: &[Draft]) -> String {
    let is_free = |color: &&&str| !drafts.iter().any(|draft| draft.looks.color == **color);
    COLORS.iter().find(is_free).unwrap_or(&COLORS[0]).to_string()
}

/// Returns whether its button was pressed.
fn sign_in_row(ui: &mut Ui, badge: &str, color: Color32, name: &str, state: (String, Color32), needs_login: bool, p: &Palette) -> bool {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    widgets::small_bullet(ui.painter(), pos2(row.left() + 14.0, row.center().y), badge, color, p);
    let words = widgets::clip(ui, name, plain(14.0), p.text, 190.0);
    ui.painter().galley(pos2(row.left() + 36.0, row.center().y - words.size().y / 2.0), words, p.text);
    ui.painter().text(pos2(row.left() + 240.0, row.center().y), Align2::LEFT_CENTER, &state.0, plain(13.0), state.1);
    if !needs_login {
        return false;
    }
    let place = Rect::from_min_max(pos2(row.right() - 110.0, row.top() + 2.0), row.max - vec2(0.0, 2.0));
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(place).layout(Layout::right_to_left(Align::Center)));
    button(&mut ui, tr("Sign in", "Войти")).clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_new_draft_gets_a_color_of_its_own() {
        let mut drafts = Vec::new();
        for _ in 0..MOST_DRAFTS {
            let color = free_color(&drafts);
            assert!(drafts.iter().all(|draft: &Draft| draft.looks.color != color));
            drafts.push(Draft { id: None, looks: Looks { color, ..Looks::default() } });
        }
    }
}
