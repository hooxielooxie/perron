//! Settings of Perron itself: sections at the left, what they hold at the right. Every change
//! applies at once. New versions are found and installed from here too.

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use chrono::Local;
use eframe::egui::{
    self, Align, Align2, Color32, Key, Layout, Modifiers, Painter, Rect, Response, RichText, Role, Sense, Stroke, StrokeKind,
    Ui, UiBuilder, ViewportCommand, WidgetInfo, pos2, vec2,
};

use super::theme::{self, DARK, LIGHT, Palette, hex, icon, palette, plain, strong};
use super::widgets::{self, button, choice, focus_ring, heading, icons, menu_note, primary, switch};
use super::{App, ago, motion, sheet};
use crate::config::{Motion, Theme, perron_dir};
use crate::desktop::MAX_KEYS;
use crate::lang::{self, Language, tr};
use crate::update::{self, Memory, Release};
use crate::{claude_code, setup, t, win};

const COLUMN: f32 = 164.0;
const COLUMN_ROW: f32 = 34.0;

#[derive(Clone, Copy, PartialEq)]
enum Section {
    General,
    Appearance,
    Keys,
    Notifications,
    Claude,
    Profiles,
    About,
}

impl Section {
    const ALL: [Self; 7] =
        [Self::General, Self::Appearance, Self::Keys, Self::Notifications, Self::Claude, Self::Profiles, Self::About];

    fn name(self) -> &'static str {
        match self {
            Self::General => tr("General", "Общие"),
            Self::Appearance => tr("Appearance", "Вид"),
            Self::Keys => tr("Keys", "Клавиши"),
            Self::Notifications => tr("Notifications", "Уведомления"),
            Self::Claude => "Claude",
            Self::Profiles => tr("Profiles", "Профили"),
            Self::About => tr("About", "О программе"),
        }
    }

    fn glyph(self) -> &'static str {
        match self {
            Self::General => icons::SETTINGS,
            Self::Appearance => icons::LOOKS,
            Self::Keys => icons::KEYBOARD,
            Self::Notifications => icons::BELL,
            Self::Claude => icons::LINK,
            Self::Profiles => icons::PEOPLE,
            Self::About => icons::INFO,
        }
    }

    /// The section `by` rows further down, stopping at the ends.
    fn next(self, by: isize) -> Self {
        let at = Self::ALL.iter().position(|section| *section == self).unwrap_or(0);
        Self::ALL[at.saturating_add_signed(by).min(Self::ALL.len() - 1)]
    }
}

pub(super) struct Settings {
    section: Section,
    /// Whether Claude Code loads Perron's mod, or why that can't be told.
    is_mod_connected: Result<bool, String>,
}

impl App {
    pub(super) fn settings_button(&mut self, ui: &mut Ui) {
        if icon_button(ui, icons::SETTINGS, tr("Settings", "Настройки")).clicked() {
            self.open_settings();
        }
    }

    pub(super) fn open_settings(&mut self) {
        self.settings = Some(Settings { section: Section::General, is_mod_connected: mod_state() });
    }

    pub(super) fn show_settings(&mut self, ctx: &egui::Context) {
        let Some(mut settings) = self.settings.take() else { return };
        let height = (ctx.content_rect().height() - 112.0).clamp(280.0, 440.0);
        let shown = sheet::sheet(ctx, "settings", 640.0, |ui| {
            let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
            let column = Rect::from_min_size(all.min, vec2(COLUMN, height));
            let page = Rect::from_min_max(pos2(column.right() + 18.0, all.top()), all.max);
            let line = Stroke::new(1.0, palette(ui).line);
            ui.painter().vline(column.right() + 8.0, all.y_range(), line);
            section_column(&mut ui.new_child(UiBuilder::new().max_rect(column)), &mut settings.section);
            let mut ui = ui.new_child(UiBuilder::new().max_rect(page));
            let is_closed = close_corner(&mut ui, page);
            let come = motion::appear(ui.ctx(), page_id(), 0.16);
            ui.set_opacity(come);
            egui::ScrollArea::vertical().id_salt(settings.section.name()).auto_shrink(false).show(&mut ui, |ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                page_title(ui, settings.section.name());
                self.section(ui, &mut settings);
            });
            is_closed
        });
        if !shown.should_close && !shown.inner {
            self.settings = Some(settings);
        }
    }

    fn section(&mut self, ui: &mut Ui, settings: &mut Settings) {
        match settings.section {
            Section::General => self.general(ui),
            Section::Appearance => self.appearance(ui),
            Section::Keys => self.keys(ui),
            Section::Notifications => self.notifications(ui),
            Section::Claude => self.claude_links_and_mod(ui, settings),
            Section::Profiles => self.profiles_and_data(ui),
            Section::About => self.about(ui),
        }
    }

    fn general(&mut self, ui: &mut Ui) {
        let mut autostart = self.now.starts_with_windows;
        // The switch stays as it was when the system refuses.
        if switch(ui, &mut autostart, start_label()) && self.check(setup::set_start_with_windows(autostart)) {
            self.now.starts_with_windows = autostart;
        }
        explain(ui, tr("Perron waits in the tray and opens no window.", "Perron ждёт в трее и не открывает окно."));
        if switch(ui, &mut self.config.close_to_tray, tr("Closing keeps Perron in the tray", "Крестик сворачивает в трей")) {
            self.save();
        }
        let about = tr(
            "Keys and notifications go on working. To quit, use the tray menu.",
            "Клавиши и уведомления продолжают работать. Выйти можно из меню в трее.",
        );
        explain(ui, about);
        if switch(ui, &mut self.config.open_all_on_start, tr("Open every Claude at the start", "При запуске открывать все Claude")) {
            self.save();
        }
        explain(ui, tr("One after another, each in its own window.", "По очереди, каждый в своём окне."));
        ui.add_space(6.0);
        let languages =
            [(Language::System, tr("System", "Как в системе")), (Language::En, "English"), (Language::Ru, "Русский")];
        if choice(ui, tr("Language", "Язык"), &mut self.config.language, &languages) {
            lang::apply(self.config.language);
            self.rebuild_tray();
            self.save();
        }
    }

    fn appearance(&mut self, ui: &mut Ui) {
        let p = palette(ui);
        menu_note(ui, tr("Theme", "Тема"), p.dim);
        if self.theme_cards(ui, &p) {
            theme::choose(ui.ctx(), self.config.theme);
            self.save();
        }
        ui.add_space(8.0);
        let motions = [
            (Motion::System, tr("System", "Как в системе")),
            (Motion::Full, tr("Full", "Всё")),
            (Motion::Off, tr("None", "Ничего")),
        ];
        if choice(ui, tr("What moves", "Что движется"), &mut self.config.motion, &motions) {
            self.save();
        }
        let about = if cfg!(windows) {
            tr(
                "“System” follows Windows’ “Animation effects” setting.",
                "«Как в системе» следует настройке Windows «Эффекты анимации».",
            )
        } else {
            tr("“System” follows the system’s setting for animation.", "«Как в системе» следует системной настройке анимации.")
        };
        menu_note(ui, about, p.dim);
        // Only Windows lets a program color the frames of another one.
        if cfg!(windows) {
            ui.add_space(4.0);
            let frames = tr("Frame Claude’s windows in their profile’s color", "Рамка в цвет профиля вокруг окон Claude");
            if switch(ui, &mut self.config.color_frames, frames) {
                self.save();
            }
            explain(ui, tr("Tells windows that look alike apart. Needs Windows 11.", "Помогает различать похожие окна. Нужна Windows 11."));
        }
    }

    /// The window in miniature, with the person's own profiles, in each theme.
    fn theme_cards(&mut self, ui: &mut Ui, p: &Palette) -> bool {
        let colors: Vec<Color32> = self.config.profiles.iter().take(3).map(|profile| hex(&profile.color)).collect();
        let themes = [
            (Theme::System, tr("System", "Как в системе")),
            (Theme::Light, tr("Light", "Светлая")),
            (Theme::Dark, tr("Dark", "Тёмная")),
        ];
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 120.0), Sense::hover());
        let row = row.shrink2(vec2(10.0, 0.0));
        let width = (row.width() - 20.0) / 3.0;
        let before = self.config.theme;
        for (i, (theme, name)) in themes.into_iter().enumerate() {
            let card = Rect::from_min_size(row.min + vec2((width + 10.0) * i as f32, 0.0), vec2(width, row.height()));
            let response = ui.interact(card, ui.scope_id().with(("theme", i)), Sense::click());
            let is_chosen = before == theme;
            response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, is_chosen, name));
            let picture = Rect::from_min_size(card.min, vec2(width, 92.0));
            let painter = ui.painter();
            match theme {
                Theme::Light => miniature(painter, picture, &LIGHT, &colors),
                Theme::Dark => miniature(painter, picture, &DARK, &colors),
                Theme::System => {
                    let (left, right) = picture.split_left_right_at_fraction(0.5);
                    miniature(&painter.with_clip_rect(painter.clip_rect().intersect(left)), picture, &LIGHT, &colors);
                    miniature(&painter.with_clip_rect(painter.clip_rect().intersect(right)), picture, &DARK, &colors);
                }
            }
            let edge = if is_chosen { Stroke::new(2.0, p.text) } else { Stroke::new(1.0, p.rail) };
            painter.rect_stroke(picture, 8, edge, StrokeKind::Inside);
            focus_ring(ui, picture.expand(3.0), &response, p);
            let ink = if is_chosen || response.hovered() { p.text } else { p.dim };
            painter.text(pos2(card.center().x, card.bottom() - 12.0), Align2::CENTER_CENTER, name, plain(13.0), ink);
            if response.clicked() {
                self.config.theme = theme;
            }
        }
        self.config.theme != before
    }

    fn keys(&mut self, ui: &mut Ui) {
        let p = palette(ui);
        menu_note(ui, tr("From any program", "Из любой программы"), p.dim);
        let last = self.config.profiles.len().min(MAX_KEYS);
        let digits = if last > 1 {
            t!("Ctrl+Alt+1…{last} open the profiles", "Ctrl+Alt+1…{last} открывают профили")
        } else {
            tr("Ctrl+Alt+1 opens the profile", "Ctrl+Alt+1 открывает профиль").to_owned()
        };
        let mut has_changed = switch(ui, &mut self.config.hotkeys, &digits);
        if self.config.hotkeys && self.hotkeys.refused.load(Ordering::Acquire) > 0 {
            let taken = tr("Another program holds some of these keys, so they don’t work here.", "Часть этих клавиш занята другой программой и здесь не сработает.");
            menu_note(ui, taken, p.alert);
        }
        has_changed |= switch(
            ui,
            &mut self.config.summon_key,
            tr("Ctrl+Alt+K opens the quick search", "Ctrl+Alt+K открывает быстрый поиск"),
        );
        if self.config.summon_key && self.hotkeys.is_summon_refused.load(Ordering::Acquire) {
            let taken = tr("Another program holds this key, so it doesn’t work here.", "Это сочетание занято другой программой и здесь не сработает.");
            menu_note(ui, taken, p.alert);
        }
        if has_changed {
            self.set_hotkeys();
            self.save();
        }
        ui.add_space(8.0);
        menu_note(ui, tr("In Perron’s window", "В окне Perron"), p.dim);
        let list = [
            ("Ctrl+K", tr("Search profiles, sessions and commands", "Искать профили, сессии и команды")),
            ("Ctrl+F", tr("Search the list of sessions", "Искать в списке сессий")),
            ("Ctrl+N", tr("Add a profile", "Добавить профиль")),
            ("Ctrl+,", tr("Settings", "Настройки")),
            ("Tab", tr("Go to the next control", "Перейти к следующей кнопке")),
            ("Esc", tr("Close what is open, clear the search", "Закрыть открытое, очистить поиск")),
        ];
        for (keys, about) in list {
            key_line(ui, keys, about, &p);
        }
    }

    fn notifications(&mut self, ui: &mut Ui) {
        if switch(ui, &mut self.config.notify_limits, tr("Limits", "Лимиты")) {
            self.save();
        }
        let about = tr(
            "A notification when a profile has nearly used up its 5-hour or weekly limit, and when it can work again.",
            "Уведомление, когда у профиля почти закончился пятичасовой или недельный лимит и когда можно продолжать.",
        );
        explain(ui, about);
    }

    fn claude_links_and_mod(&mut self, ui: &mut Ui, settings: &mut Settings) {
        let p = palette(ui);
        let is_handler = self.now.handles_links;
        let state = if is_handler {
            Fact::good(tr("Sign-in links come to Perron", "Ссылки для входа приходят в Perron"))
        } else {
            Fact::alert(tr("Sign-in links don’t come to Perron", "Ссылки для входа не приходят в Perron"))
        };
        let about = tr(
            "The browser ends a sign-in with a claude:// link. Perron gives it to the window that asked for it.",
            "Браузер завершает вход ссылкой claude://. Perron отдаёт её тому окну, которое её ждёт.",
        );
        let action = if is_handler { tr("Change", "Изменить") } else { tr("Choose Perron", "Выбрать Perron") };
        if state.about(about).show(ui, Some(action), !is_handler, &p) {
            self.check(setup::open_default_apps());
        }
        ui.add_space(8.0);
        let about = tr(
            "Type /perron in Claude Code to switch between your Claudes and to read what the others did.",
            "Команда /perron в Claude Code переключает между вашими Claude и показывает, что делали другие.",
        );
        match settings.is_mod_connected.clone() {
            Ok(is_on) => {
                let state = if is_on {
                    Fact::good(tr("The mod for Claude Code is connected", "Мод для Claude Code подключён"))
                } else {
                    Fact::plain(tr("The mod for Claude Code is not connected", "Мод для Claude Code не подключён"))
                };
                let action = if is_on { tr("Disconnect", "Отключить") } else { tr("Connect", "Подключить") };
                if state.about(about).show(ui, Some(action), false, &p) {
                    self.connect_mod(!is_on);
                    settings.is_mod_connected = mod_state();
                }
                let file = claude_code::short_settings_path();
                let note = t!(
                    "This changes one line in {file}. Sessions that are already open notice it after a restart.",
                    "Меняется одна строка в {file}. Уже открытые сессии увидят это после перезапуска."
                );
                menu_note(ui, note, p.dim);
            }
            Err(why) => {
                Fact::alert(tr("The mod can’t be connected", "Мод нельзя подключить")).about(&why).show(ui, None, false, &p);
            }
        }
    }

    fn connect_mod(&mut self, on: bool) {
        if on && !claude_code::has_mod_files() {
            let why = tr("Install Perron first: the mod comes with it", "Сначала установите Perron: мод ставится вместе с ним");
            self.say(why, true);
            return;
        }
        if self.check(claude_code::set_connected(on)) {
            let done = if on {
                tr("Connected. New sessions know /perron.", "Подключено. Новые сессии знают /perron.")
            } else {
                tr("Disconnected", "Отключено")
            };
            self.say(done, false);
        }
    }

    fn profiles_and_data(&mut self, ui: &mut Ui) {
        let p = palette(ui);
        menu_note(ui, tr("Removed profiles", "Убранные профили"), p.dim);
        if self.config.removed.is_empty() {
            let none = tr(
                "None. A profile you remove waits here with its sign-in and sessions.",
                "Таких нет. Убранный профиль ждёт здесь вместе со входом и сессиями.",
            );
            Fact::plain(none).show(ui, None, false, &p);
        }
        for profile in self.config.removed.clone() {
            let fact = Fact { dot: Some(hex(&profile.color)), ..Fact::plain(&profile.name) };
            if fact.show(ui, Some(tr("Bring back", "Вернуть")), false, &p) {
                self.config.restore(&profile.id);
                self.profiles_changed();
            }
        }
        ui.add_space(8.0);
        menu_note(ui, tr("Data", "Данные"), p.dim);
        let about = tr(
            "Settings, profiles and their sign-ins. Everything stays on this computer.",
            "Настройки, профили и вход в них. Всё остаётся на этом компьютере.",
        );
        if Fact::plain(tr("Perron’s folder", "Папка Perron")).about(about).show(ui, Some(tr("Open", "Открыть")), false, &p) {
            self.show_folder(&perron_dir());
        }
    }

    fn about(&mut self, ui: &mut Ui) {
        let p = palette(ui);
        let version = update::current_version();
        self.update_row(ui, &t!("Perron {version}", "Perron {version}"), &p);
        if switch(ui, &mut self.config.check_updates, tr("Look for new versions once a day", "Раз в день искать новые версии")) {
            self.save();
        }
        explain(ui, tr("Perron asks GitHub and sends nothing about you.", "Perron спрашивает GitHub и ничего о вас не передаёт."));
        ui.add_space(6.0);
        for (glyph, name, page) in [
            (icons::OPEN, tr("Perron on GitHub", "Perron на GitHub"), ""),
            (icons::EDIT, tr("Report a problem", "Сообщить о проблеме"), "/issues"),
            (icons::READ, tr("License", "Лицензия"), "/blob/main/LICENSE"),
        ] {
            if widgets::menu_row(ui, glyph, name).clicked() {
                open_page(ui.ctx(), &format!("{}{page}", update::HOME_PAGE));
            }
        }
        if widgets::menu_row(ui, icons::LIST, tr("Log of delivered links", "Журнал доставки ссылок")).clicked() {
            self.show_log();
        }
        ui.add_space(4.0);
        let independent = tr(
            "Perron is made independently of Anthropic. Claude is Anthropic’s trademark.",
            "Perron сделан независимо от Anthropic. Claude — товарный знак Anthropic.",
        );
        menu_note(ui, independent, p.dim);
    }

    pub(super) fn show_log(&mut self) {
        let log = perron_dir().join("links.log");
        if log.is_file() {
            let shown = win::show_file(&log);
            self.check(shown);
        } else {
            self.say(tr("The log is empty: no link has come to Perron yet", "Журнал пуст: ссылок в Perron ещё не было"), true);
        }
    }

    fn update_row(&mut self, ui: &mut Ui, version: &str, p: &Palette) {
        let is_offered = self.updates.memory.release.is_some();
        let about = self.updates.about();
        let action = match self.updates.stage {
            Stage::Looking | Stage::Fetching(_) => None,
            _ if is_offered => Some(tr("Update", "Обновить")),
            _ => Some(tr("Check now", "Проверить")),
        };
        if Fact::plain(version).about(&about).show(ui, action, is_offered, p) {
            if is_offered { self.update_now(ui.ctx()) } else { self.look_for_update(ui.ctx()) }
        }
        if let Stage::Fetching(done) = self.updates.stage {
            let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 8.0), Sense::hover());
            progress_bar(ui, Rect::from_center_size(line.center(), vec2(line.width() - 20.0, 4.0)), done, p);
        }
    }
}

/// Where the search for a new version, or its download, is now.
enum Stage {
    Idle,
    Looking,
    /// How much of the installer has come, 0 to 1.
    Fetching(f32),
    Failed(String),
}

enum News {
    Looked(Result<Option<Release>, String>),
    Came(f32),
    Fetched(Result<PathBuf, String>),
}

pub(super) struct Updates {
    memory: Memory,
    stage: Stage,
    inbox: (Sender<News>, Receiver<News>),
    /// When to think again about looking by itself.
    next_look: Instant,
    /// The strip was closed; it comes back with the next start.
    is_strip_closed: bool,
}

impl Updates {
    pub(super) fn new() -> Self {
        Self {
            memory: Memory::load(),
            stage: Stage::Idle,
            inbox: channel(),
            next_look: Instant::now(),
            is_strip_closed: false,
        }
    }

    fn is_busy(&self) -> bool {
        matches!(self.stage, Stage::Looking | Stage::Fetching(_))
    }

    /// The state in words.
    fn about(&self) -> String {
        match (&self.stage, &self.memory.release) {
            (Stage::Looking, _) => tr("Looking for a new version…", "Ищу новую версию…").into(),
            (Stage::Failed(why), _) => why.clone(),
            (Stage::Fetching(done), Some(release)) => {
                let (version, percent) = (&release.version, (done * 100.0).round());
                t!("Downloading {version}, {percent}%", "Скачивается {version}, {percent}%")
            }
            (_, Some(release)) => {
                let version = &release.version;
                t!("Perron {version} is out", "Вышел Perron {version}")
            }
            (_, None) => match self.memory.looked_at {
                Some(at) => {
                    let at = ago(at);
                    t!("You have the latest version. Checked {at}.", "У вас последняя версия. Проверено {at}.")
                }
                None => tr("Not checked for new versions yet", "Новых версий ещё не искали").into(),
            },
        }
    }
}

impl App {
    /// Called on every frame, hidden or not; starts the daily look for a new version.
    pub(super) fn update_tick(&mut self, ctx: &egui::Context) {
        while let Ok(news) = self.updates.inbox.1.try_recv() {
            self.hear(news, ctx);
        }
        if !self.config.check_updates || !update::may_look_by_itself() || self.updates.is_busy() {
            return;
        }
        if self.updates.next_look <= Instant::now() {
            // A look that failed is tried again within the hour.
            self.updates.next_look = Instant::now() + Duration::from_secs(3600);
            if update::is_due(self.updates.memory.looked_at, Local::now()) {
                self.look_for_update(ctx);
            }
        }
        ctx.request_repaint_after(self.updates.next_look.saturating_duration_since(Instant::now()));
    }

    fn hear(&mut self, news: News, ctx: &egui::Context) {
        let updates = &mut self.updates;
        updates.stage = Stage::Idle;
        match news {
            News::Looked(Ok(release)) => {
                updates.memory = Memory { looked_at: Some(Local::now()), release };
                // Without the file Perron only looks sooner than it has to.
                let _ = updates.memory.save();
            }
            News::Came(done) => updates.stage = Stage::Fetching(done),
            News::Looked(Err(why)) | News::Fetched(Err(why)) => updates.stage = Stage::Failed(capitalized(&why)),
            News::Fetched(Ok(file)) => {
                if self.check(update::install(&file)) {
                    self.is_quitting = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
        }
    }

    fn look_for_update(&mut self, ctx: &egui::Context) {
        self.updates.stage = Stage::Looking;
        let (tx, ctx) = (self.updates.inbox.0.clone(), ctx.clone());
        thread::spawn(move || {
            let _ = tx.send(News::Looked(update::look()));
            ctx.request_repaint();
        });
    }

    /// Fetches and starts the installer, or opens the release's page where there is none.
    fn update_now(&mut self, ctx: &egui::Context) {
        let Some(release) = self.updates.memory.release.clone() else { return };
        if release.installer.is_none() {
            return open_page(ctx, &release.page);
        }
        self.updates.stage = Stage::Fetching(0.0);
        let (tx, ctx) = (self.updates.inbox.0.clone(), ctx.clone());
        thread::spawn(move || {
            let done = update::download(&release, |done| {
                let _ = tx.send(News::Came(done));
                ctx.request_repaint();
            });
            let _ = tx.send(News::Fetched(done));
            ctx.request_repaint();
        });
    }

    /// Under the window's header while a newer version waits.
    pub(super) fn update_strip(&mut self, ui: &mut Ui) {
        let Some(release) = self.updates.memory.release.clone().filter(|_| !self.updates.is_strip_closed) else { return };
        let p = palette(ui);
        let frame = egui::Frame::new().fill(p.panel).stroke(Stroke::new(1.0, p.line)).corner_radius(8);
        let shown = frame.inner_margin(egui::Margin { left: 14, right: 6, top: 5, bottom: 5 }).show(ui, |ui| {
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
                if !self.updates.is_busy() {
                    if icon_button(ui, icons::CLOSE, tr("Not now", "Не сейчас")).clicked() {
                        self.updates.is_strip_closed = true;
                    }
                    if button(ui, tr("Update", "Обновить")).clicked() {
                        self.update_now(ui.ctx());
                    }
                    if button(ui, tr("What’s new", "Что нового")).clicked() {
                        open_page(ui.ctx(), &release.page);
                    }
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(egui::Label::new(self.updates.about()).truncate());
                });
            });
        });
        if let Stage::Fetching(done) = self.updates.stage {
            let all = shown.response.rect;
            let line = Rect::from_min_max(pos2(all.left() + 14.0, all.bottom() - 7.0), pos2(all.right() - 14.0, all.bottom() - 4.0));
            progress_bar(ui, line, done, &p);
        }
    }
}

fn capitalized(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or(String::new(), |first| first.to_uppercase().chain(letters).collect())
}

fn start_label() -> &'static str {
    if cfg!(windows) { tr("Start with Windows", "Запускать вместе с Windows") } else { tr("Start with the computer", "Запускать вместе с компьютером") }
}

fn mod_state() -> Result<bool, String> {
    claude_code::is_connected().map_err(|e| capitalized(&e.to_string()))
}

pub(super) fn open_page(ctx: &egui::Context, page: &str) {
    ctx.open_url(egui::OpenUrl::new_tab(page));
}

fn page_id() -> egui::Id {
    egui::Id::unique("settings page")
}

/// An icon to press. `name` is its tooltip and what a screen reader says.
pub(super) fn icon_button(ui: &mut Ui, glyph: &str, name: &str) -> Response {
    let p = palette(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
    let lit = widgets::glow(ui, &response);
    ui.painter().rect_filled(rect, 7, p.raised.gamma_multiply(lit));
    focus_ring(ui, rect, &response, &p);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, glyph, icon(16.0), p.dim.lerp_to_gamma(p.text, lit));
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    response.on_hover_text(name)
}

fn close_corner(ui: &mut Ui, page: Rect) -> bool {
    let corner = Rect::from_min_size(pos2(page.right() - 32.0, page.top() - 4.0), vec2(32.0, 32.0));
    icon_button(&mut ui.new_child(UiBuilder::new().max_rect(corner)), icons::CLOSE, tr("Close", "Закрыть")).clicked()
}

fn page_title(ui: &mut Ui, text: &str) {
    let margin = egui::Margin { left: 10, right: 40, top: 0, bottom: 8 };
    egui::Frame::new().inner_margin(margin).show(ui, |ui| heading(ui, text));
}

/// What the switch above means, where its name alone is not enough.
fn explain(ui: &mut Ui, text: &str) {
    ui.add_space(-8.0);
    menu_note(ui, text, palette(ui).dim);
    ui.add_space(5.0);
}

/// The list of sections. Up and Down go through it; Tab goes from the chosen one to its content.
fn section_column(ui: &mut Ui, chosen: &mut Section) {
    let p = palette(ui);
    ui.spacing_mut().item_spacing.y = 2.0;
    let margin = egui::Margin { left: 10, right: 0, top: 0, bottom: 8 };
    egui::Frame::new().inner_margin(margin).show(ui, |ui| heading(ui, tr("Settings", "Настройки")));

    let id = |section: Section| egui::Id::unique(("settings section", section as usize));
    let before = *chosen;
    let has_focus = ui.memory(|memory| memory.has_focus(id(before)));
    if has_focus {
        let arrows = egui::EventFilter { vertical_arrows: true, ..Default::default() };
        ui.memory_mut(|memory| memory.set_focus_lock_filter(id(before), arrows));
    }
    if has_focus || ui.memory(|memory| memory.focused().is_none()) {
        for (key, by) in [(Key::ArrowUp, -1), (Key::ArrowDown, 1)] {
            if ui.input_mut(|input| input.consume_key(Modifiers::NONE, key)) {
                *chosen = chosen.next(by);
            }
        }
    }

    let top = ui.cursor().top();
    let target = *chosen as usize as f32;
    let place = if motion::is_on(ui.ctx()) {
        ui.ctx().animate_value_with_time(egui::Id::unique("settings section place"), target, 0.14)
    } else {
        target
    };
    let mark = pos2(ui.max_rect().left(), top + place * (COLUMN_ROW + 2.0));
    ui.painter().rect_filled(Rect::from_min_size(mark, vec2(ui.available_width(), COLUMN_ROW)), 8, p.raised);

    for section in Section::ALL {
        let is_chosen = section == *chosen;
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), COLUMN_ROW), Sense::hover());
        // Tab stops only at the chosen section, so that one more Tab leads into its content.
        let sense = if is_chosen { Sense::click() } else { Sense::CLICK };
        let response = ui.interact(rect, id(section), sense).on_hover_cursor(egui::CursorIcon::PointingHand);
        response.widget_info(|| WidgetInfo::selected(Role::Tab, true, is_chosen, section.name()));
        let ink = if is_chosen || response.hovered() { p.text } else { p.dim };
        let middle = rect.center().y;
        ui.painter().text(pos2(rect.left() + 20.0, middle), Align2::CENTER_CENTER, section.glyph(), icon(15.0), ink);
        let font = if is_chosen { strong(14.0) } else { plain(14.0) };
        ui.painter().text(pos2(rect.left() + 38.0, middle), Align2::LEFT_CENTER, section.name(), font, ink);
        focus_ring(ui, rect, &response, &p);
        if response.clicked() {
            *chosen = section;
        }
    }
    if *chosen != before {
        motion::forget(ui.ctx(), page_id());
        if has_focus {
            ui.memory_mut(|memory| memory.request_focus(id(*chosen)));
        }
    }
}

/// Something that is so, with a word on what it means and maybe a button to change it.
struct Fact<'a> {
    dot: Option<Color32>,
    mark: Option<(&'static str, bool)>,
    text: &'a str,
    about: &'a str,
}

impl<'a> Fact<'a> {
    fn plain(text: &'a str) -> Self {
        Self { dot: None, mark: None, text, about: "" }
    }

    fn good(text: &'a str) -> Self {
        Self { mark: Some((icons::CHECK, true)), ..Self::plain(text) }
    }

    fn alert(text: &'a str) -> Self {
        Self { mark: Some((icons::WARNING, false)), ..Self::plain(text) }
    }

    fn about(self, about: &'a str) -> Self {
        Self { about, ..self }
    }

    /// Returns whether the button was pressed.
    fn show(self, ui: &mut Ui, action: Option<&str>, is_primary: bool, p: &Palette) -> bool {
        egui::Frame::new().inner_margin(egui::Margin::symmetric(10, 5)).show(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let has_sign = self.mark.is_some() || self.dot.is_some();
                if has_sign {
                    let (slot, _) = ui.allocate_exact_size(vec2(16.0, 20.0), Sense::hover());
                    if let Some(color) = self.dot {
                        ui.painter().circle_filled(slot.center(), 5.5, color);
                    }
                    if let Some((glyph, is_good)) = self.mark {
                        let ink = if is_good { p.good } else { p.alert };
                        ui.painter().text(slot.center(), Align2::CENTER_CENTER, glyph, icon(15.0), ink);
                    }
                }
                let room = if action.is_some() { 150.0 } else { 0.0 };
                let width = ui.available_width() - room;
                ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.label(self.text);
                    if !self.about.is_empty() {
                        ui.label(RichText::new(self.about).small().color(p.dim));
                    }
                });
                let Some(action) = action else { return false };
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    if is_primary { primary(ui, action) } else { button(ui, action) }.clicked()
                })
                .inner
            })
            .inner
        })
        .inner
    }
}

fn progress_bar(ui: &Ui, rect: Rect, done: f32, p: &Palette) {
    ui.painter().rect_filled(rect, 2, p.raised);
    let come = Rect::from_min_size(rect.min, vec2(rect.width() * done.clamp(0.0, 1.0), rect.height()));
    ui.painter().rect_filled(come, 2, p.text);
}

/// Keys drawn as keys, and what they do.
fn key_line(ui: &mut Ui, keys: &str, about: &str, p: &Palette) {
    let (row, response) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{keys}: {about}")));
    key_caps(ui.painter(), pos2(row.left() + 10.0, row.center().y), keys, p);
    ui.painter().text(pos2(row.left() + 104.0, row.center().y), Align2::LEFT_CENTER, about, plain(14.0), p.text);
}

/// Draws keys such as `Ctrl+K` from `at` on, and returns where they end.
pub(super) fn key_caps(painter: &Painter, at: egui::Pos2, keys: &str, p: &Palette) -> f32 {
    let mut x = at.x;
    for key in keys.split('+') {
        let words = painter.layout_no_wrap(key.to_owned(), plain(12.0), p.text);
        let cap = Rect::from_min_size(pos2(x, at.y - 10.5), vec2((words.size().x + 12.0).max(21.0), 21.0));
        painter.rect(cap, 5, p.raised, Stroke::new(1.0, p.rail), StrokeKind::Inside);
        painter.galley(cap.center() - words.size() / 2.0, words, p.text);
        x = cap.right() + 4.0;
    }
    x
}

/// Perron's window, small: the tracks in the profiles' colors and a few sessions.
fn miniature(painter: &Painter, rect: Rect, p: &Palette, colors: &[Color32]) {
    let bar = |x: f32, y: f32, width: f32, color: Color32| {
        painter.rect_filled(Rect::from_min_size(rect.min + vec2(x, y), vec2(width, 3.0)), 1, color);
    };
    painter.rect_filled(rect, 8, p.board);
    bar(8.0, 8.0, 24.0, p.text);
    let step = 13.0;
    let panel = Rect::from_min_size(rect.min + vec2(8.0, 17.0), vec2(rect.width() - 16.0, step * 3.0 + 5.0));
    painter.rect_filled(panel, 4, p.panel);
    painter.rect_stroke(panel, 4, Stroke::new(1.0, p.line), StrokeKind::Inside);
    let rail = Stroke::new(1.0, p.rail);
    for (i, color) in colors.iter().enumerate() {
        let y = panel.top() + 9.0 + step * i as f32;
        painter.line_segment([pos2(panel.left() + 7.0, panel.top() + 3.0), pos2(panel.left() + 7.0, y)], rail);
        painter.line_segment([pos2(panel.left() + 7.0, y), pos2(panel.left() + 16.0, y)], rail);
        painter.circle_filled(pos2(panel.left() + 18.0, y), 4.0, *color);
        bar(36.0, y - rect.top() - 1.5, [30.0, 38.0, 25.0][i % 3], p.dim);
    }
    for i in 0..3 {
        bar(12.0, 67.0 + 8.0 * i as f32, [62.0, 48.0, 70.0][i], p.rail);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_stop_at_the_ends_of_the_column() {
        assert!(Section::General.next(-1) == Section::General);
        assert!(Section::General.next(1) == Section::Appearance);
        assert!(Section::About.next(1) == Section::About);
    }
}
