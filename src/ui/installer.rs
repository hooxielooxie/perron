//! The small window that installs Perron, brings it up to date, or takes it off the computer.

use std::f32::consts::TAU;
use std::sync::mpsc::{Receiver, channel};
use std::thread;

use eframe::egui::{
    self, Align, Align2, Color32, Key, Layout, Pos2, Rect, Response, RichText, Sense, Stroke, TextureHandle, Ui,
    ViewportCommand, pos2, vec2,
};

use super::motion;
use super::theme::{self, Palette, icon, palette, strong};
use super::widgets::{button, icons, primary, switch};
use crate::config::{Config, perron_dir};
use crate::lang::tr;
use crate::setup::{self, Before, Options, Step};
use crate::{claude_code, t, win};

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// How the Perron already here compares with this file's.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Found {
    Nothing,
    Older([u16; 3]),
    Same,
    Newer([u16; 3]),
}

impl Found {
    fn compare(installed: Option<[u16; 3]>, own: [u16; 3]) -> Self {
        match installed {
            None => Self::Nothing,
            Some(there) if there < own => Self::Older(there),
            Some(there) if there > own => Self::Newer(there),
            Some(_) => Self::Same,
        }
    }
}

fn numbers(version: &str) -> [u16; 3] {
    let mut parts = version.split('.').map(|n| n.parse().unwrap_or(0));
    std::array::from_fn(|_| parts.next().unwrap_or(0))
}

fn spelled([major, minor, patch]: [u16; 3]) -> String {
    format!("{major}.{minor}.{patch}")
}

struct Install {
    found: Found,
    starts_with_windows: bool,
    on_desktop: bool,
}

struct Uninstall {
    and_data: bool,
    /// Names of the profiles whose sign-ins the data holds.
    profiles: Vec<String>,
    /// Claude Code still names the mod's folder: its settings couldn't be changed.
    is_mod_connected: bool,
}

enum Work {
    Install(Install),
    Uninstall(Uninstall),
}

/// What the window is for.
pub struct Task {
    work: Work,
    config: Config,
}

impl Task {
    pub fn install() -> Self {
        let config = Config::peek();
        let found = Found::compare(setup::installed_version(), numbers(VERSION));
        Self { work: Work::Install(Install { found, starts_with_windows: false, on_desktop: true }), config }
    }

    pub fn uninstall() -> Self {
        let config = Config::peek();
        let profiles = setup::profiles_inside(&config);
        Self { work: Work::Uninstall(Uninstall { and_data: false, profiles, is_mod_connected: false }), config }
    }

    pub fn title(&self) -> &'static str {
        match self.work {
            Work::Install(_) => tr("Perron setup", "Установка Perron"),
            Work::Uninstall(_) => tr("Remove Perron", "Удаление Perron"),
        }
    }
}

impl Work {
    fn steps(&self) -> &'static [Step] {
        match self {
            Self::Install(Install { found: Found::Nothing, .. }) => &[Step::Copy, Step::Register, Step::Shortcuts],
            Self::Install(_) => &[Step::Close, Step::Copy, Step::Register, Step::Shortcuts],
            Self::Uninstall(_) => &[Step::Close, Step::Unregister, Step::Shortcuts, Step::Files],
        }
    }

    /// The work itself, for a thread of its own.
    fn job(&self) -> Box<dyn FnOnce(&mut dyn FnMut(Step)) -> std::io::Result<Before> + Send> {
        match self {
            Self::Install(install) => {
                let is_first = install.found == Found::Nothing;
                let options = Options {
                    desktop_shortcut: is_first.then_some(install.on_desktop),
                    start_with_windows: is_first.then_some(install.starts_with_windows),
                };
                Box::new(move |tell| {
                    let before = setup::install(&options, tell)?;
                    if before == Before::Closed {
                        // It ran, so it runs again.
                        setup::start_installed(true)?;
                    }
                    Ok(before)
                })
            }
            Self::Uninstall(uninstall) => {
                let and_data = uninstall.and_data;
                Box::new(move |tell| setup::uninstall(and_data, tell).map(|()| Before::NoneRan))
            }
        }
    }
}

enum News {
    Step(Step),
    End(Result<Before, String>),
}

enum Stage {
    Asking,
    Working { step: Step, news: Receiver<News> },
    Done(Before),
    Failed { step: Step, why: String },
}

/// What a button asks for.
enum Wish {
    Start,
    OpenPerron,
    Close,
}

pub struct Installer {
    work: Work,
    stage: Stage,
    picture: Option<TextureHandle>,
    hwnd: Option<isize>,
    /// When the window showed its first frame.
    since: Option<f64>,
    #[cfg(debug_assertions)]
    script: Option<super::script::Script>,
}

impl Installer {
    pub fn new(cc: &eframe::CreationContext<'_>, task: Task) -> Self {
        theme::apply(&cc.egui_ctx, task.config.theme);
        let picture = eframe::icon_data::from_png_bytes(include_bytes!("../../assets/perron.png")).ok().map(|png| {
            let size = [png.width as usize, png.height as usize];
            let image = egui::ColorImage::from_rgba_unmultiplied(size, &png.rgba);
            cc.egui_ctx.load_texture("perron", image, egui::TextureOptions::LINEAR)
        });
        Self {
            work: task.work,
            stage: Stage::Asking,
            picture,
            hwnd: win::handle_of(cc),
            since: None,
            #[cfg(debug_assertions)]
            script: super::script::Script::load(&cc.egui_ctx),
        }
    }

    fn start(&mut self, ctx: &egui::Context) {
        let (tx, news) = channel();
        let (job, ctx) = (self.work.job(), ctx.clone());
        thread::spawn(move || {
            let mut tell = |step| {
                let _ = tx.send(News::Step(step));
                ctx.request_repaint();
            };
            let end = job(&mut tell).map_err(|e| e.to_string());
            let _ = tx.send(News::End(end));
            ctx.request_repaint();
        });
        self.stage = Stage::Working { step: self.work.steps()[0], news };
    }

    fn listen(&mut self) {
        while let Stage::Working { step, news } = &mut self.stage {
            match news.try_recv() {
                Ok(News::Step(next)) => *step = next,
                Ok(News::End(Ok(before))) => {
                    if let Work::Uninstall(uninstall) = &mut self.work {
                        uninstall.is_mod_connected = setup::is_mod_connected();
                    }
                    self.stage = Stage::Done(before);
                }
                Ok(News::End(Err(why))) => self.stage = Stage::Failed { step: *step, why },
                Err(_) => return,
            }
        }
    }

    fn wish(&mut self, wish: &Wish, ctx: &egui::Context) {
        match wish {
            Wish::Start => return self.start(ctx),
            Wish::OpenPerron => {
                if let Err(e) = setup::start_installed(false) {
                    self.stage = Stage::Failed { step: Step::Copy, why: e.to_string() };
                    return;
                }
            }
            Wish::Close => {}
        }
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    fn heading(&self) -> String {
        match (&self.work, &self.stage) {
            (Work::Install(_), Stage::Failed { .. }) => tr("Perron was not installed", "Perron не установлен").into(),
            (Work::Uninstall(_), Stage::Failed { .. }) => tr("Perron was not removed", "Perron не удалён").into(),
            (Work::Uninstall(_), Stage::Done(_)) => tr("Perron is removed", "Perron удалён").into(),
            (Work::Uninstall(_), _) => tr("Remove Perron", "Удалить Perron").into(),
            (Work::Install(_), Stage::Done(_)) => t!("Perron {VERSION} is ready", "Perron {VERSION} готов"),
            (Work::Install(install), _) => match install.found {
                Found::Nothing => format!("Perron {VERSION}"),
                Found::Older(there) => {
                    let there = spelled(there);
                    t!("Update {there} to {VERSION}", "Обновление {there} до {VERSION}")
                }
                Found::Same => t!("Perron {VERSION} is installed", "Perron {VERSION} установлен"),
                Found::Newer(there) => {
                    let there = spelled(there);
                    t!("Perron {there} is installed", "Perron {there} установлен")
                }
            },
        }
    }

    fn sentence(&self) -> String {
        let is_first = matches!(&self.work, Work::Install(Install { found: Found::Nothing, .. }));
        match (&self.work, &self.stage) {
            (_, Stage::Failed { step, .. }) => {
                let step = step.label();
                t!("It stopped at this step: {step}.", "Остановка на шаге: {step}.")
            }
            (Work::Uninstall(_), Stage::Done(_)) => tr(
                "Your Claude, its sign-in and its sessions are as they were.",
                "Ваш Claude, вход в него и сессии остались как были.",
            )
            .into(),
            (Work::Uninstall(_), _) => tr(
                "This removes the program, its shortcuts and its entries in Windows. Claude, its sign-in and your sessions stay.",
                "Будут удалены программа, её ярлыки и записи в Windows. Сам Claude, вход в него и ваши сессии останутся.",
            )
            .into(),
            (_, Stage::Done(Before::StillRuns)) => tr(
                "The older Perron still runs. Quit it from its icon near the clock, then open the new one.",
                "Старый Perron ещё работает. Закройте его через значок возле часов и откройте новый.",
            )
            .into(),
            (_, Stage::Done(_)) if is_first => {
                tr("You will find it in the Start menu.", "Его можно найти в меню «Пуск».").into()
            }
            (_, Stage::Done(_)) => {
                tr("Your profiles and settings are as they were.", "Профили и настройки остались как были.").into()
            }
            (Work::Install(install), _) => match install.found {
                Found::Nothing => tr(
                    "Several Claudes on one computer, each with its own window and sign-in.",
                    "Несколько Claude на одном компьютере, у каждого своё окно и свой вход.",
                ),
                Found::Older(_) => {
                    tr("Your profiles, sign-ins and settings stay.", "Профили, вход в них и настройки останутся.")
                }
                Found::Same => tr(
                    "If something is wrong with it, repair it. Your settings stay.",
                    "Если с ним что-то не так, поставьте его заново. Настройки останутся.",
                ),
                Found::Newer(_) => tr("It is newer than this file.", "Он новее, чем этот файл."),
            }
            .into(),
        }
    }

    /// What lies between the words and the buttons.
    fn middle(&mut self, ui: &mut Ui, p: &Palette) {
        match &self.stage {
            Stage::Asking => match &mut self.work {
                Work::Install(install) if install.found == Found::Nothing => panel(ui, p.panel, |ui| {
                    switch(ui, &mut install.starts_with_windows, tr("Start with Windows", "Запускать вместе с Windows"));
                    switch(ui, &mut install.on_desktop, tr("Shortcut on the desktop", "Ярлык на рабочем столе"));
                }),
                Work::Install(_) => {}
                Work::Uninstall(uninstall) => ask_about_data(ui, uninstall, p),
            },
            Stage::Working { step, .. } => {
                let steps = self.work.steps();
                let at = steps.iter().position(|s| s == step).unwrap_or(0);
                track(ui, at, steps.len(), p);
                ui.vertical_centered(|ui| ui.label(RichText::new(step.label()).color(p.dim)));
            }
            Stage::Done(_) => {
                let steps = self.work.steps().len();
                track(ui, steps, steps, p);
            }
            Stage::Failed { why, .. } => panel(ui, p.alert_fill, |ui| {
                ui.add_space(4.0);
                ui.label(RichText::new(why).color(p.alert));
                ui.add_space(4.0);
            }),
        }
    }

    fn buttons(&self, ui: &mut Ui) -> Option<Wish> {
        let open = tr("Open Perron", "Открыть Perron");
        // The filled button and, beside it, the other way out.
        let (first, second) = match (&self.stage, &self.work) {
            (Stage::Working { .. }, _) => return None,
            (Stage::Failed { .. }, _) => ((tr("Try again", "Попробовать снова"), Wish::Start), None),
            (Stage::Done(Before::StillRuns), _) | (Stage::Done(_), Work::Uninstall(_)) => {
                ((tr("Close", "Закрыть"), Wish::Close), None)
            }
            (Stage::Done(_), Work::Install(_)) => ((open, Wish::OpenPerron), None),
            (Stage::Asking, Work::Uninstall(_)) => (
                (tr("Remove", "Удалить"), Wish::Start),
                Some((tr("Keep it", "Оставить"), Wish::Close)),
            ),
            (Stage::Asking, Work::Install(install)) => match install.found {
                Found::Nothing => ((tr("Install", "Установить"), Wish::Start), None),
                Found::Older(_) => ((tr("Update", "Обновить"), Wish::Start), None),
                Found::Same => ((open, Wish::OpenPerron), Some((tr("Repair", "Поставить заново"), Wish::Start))),
                Found::Newer(_) => {
                    ((open, Wish::OpenPerron), Some((tr("Install this one", "Поставить этот"), Wish::Start)))
                }
            },
        };
        let is_enter = ui.ctx().memory(|m| m.focused().is_none()) && ui.input(|i| i.key_pressed(Key::Enter));
        let size = vec2(ui.available_width(), 40.0);
        ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
            let count = if second.is_some() { 2.0 } else { 1.0 };
            let width = (size.x - 8.0 * (count - 1.0)) / count;
            let wide = |ui: &mut Ui, add: fn(&mut Ui, &str) -> Response, text: &str| {
                ui.allocate_ui_with_layout(vec2(width, size.y), Layout::centered_and_justified(egui::Direction::LeftToRight), |ui| add(ui, text))
                    .inner
                    .clicked()
            };
            let is_first = wide(ui, primary, first.0) || is_enter;
            let is_second = second.as_ref().is_some_and(|(text, _)| wide(ui, button, text));
            if is_first { Some(first.1) } else { second.filter(|_| is_second).map(|(_, wish)| wish) }
        })
        .inner
    }

    fn small_print(&self) -> Option<String> {
        match (&self.work, &self.stage) {
            (Work::Install(install), Stage::Asking) if install.found == Found::Nothing => {
                let folder = perron_dir();
                let folder = folder.display();
                Some(t!("Goes to {folder}. Needs no administrator rights.", "Папка: {folder}. Права администратора не нужны."))
            }
            (Work::Uninstall(uninstall), Stage::Done(_)) if uninstall.is_mod_connected => {
                let file = claude_code::short_settings_path();
                Some(t!(
                    "Claude Code still looks for Perron’s mod. Take its folder out of CLAUDE_CODE_PLUGIN_DIRS in {file}.",
                    "Claude Code ещё ищет мод Perron. Уберите его папку из CLAUDE_CODE_PLUGIN_DIRS в {file}."
                ))
            }
            _ => None,
        }
    }

    /// How long the window has been there, in seconds; far along when nothing may move.
    fn age(&mut self, ctx: &egui::Context) -> f32 {
        let now = ctx.input(|i| i.time);
        let since = *self.since.get_or_insert(now);
        if motion::is_on(ctx) { (now - since) as f32 } else { f32::MAX }
    }
}

fn panel(ui: &mut Ui, fill: Color32, content: impl FnOnce(&mut Ui)) {
    egui::Frame::new().fill(fill).corner_radius(12).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 2.0;
        content(ui);
    });
}

fn ask_about_data(ui: &mut Ui, uninstall: &mut Uninstall, p: &Palette) {
    panel(ui, p.panel, |ui| {
        switch(ui, &mut uninstall.and_data, tr("Also delete Perron’s settings and data", "Удалить также настройки и данные Perron"));
        let text = if !uninstall.and_data {
            tr(
                "Profiles and their sign-ins stay in Perron’s folder in case you come back.",
                "Профили и вход в них останутся в папке Perron на случай, если вы вернётесь.",
            )
            .to_owned()
        } else if uninstall.profiles.is_empty() {
            tr(
                "The sign-ins of the terminals opened from Perron are deleted too.",
                "Вход в терминалах, открытых из Perron, тоже будет удалён.",
            )
            .to_owned()
        } else {
            let names = uninstall.profiles.join(", ");
            t!(
                "The added Claude windows lose their data and sign-ins: {names}. So do the terminals opened from Perron.",
                "Добавленные окна Claude потеряют данные и вход: {names}. Терминалы, открытые из Perron, тоже."
            )
        };
        let color = if uninstall.and_data { p.alert } else { p.dim };
        egui::Frame::new().inner_margin(egui::Margin { left: 10, right: 10, top: 0, bottom: 6 }).show(ui, |ui| {
            ui.label(RichText::new(text).small().color(color));
        });
    });
}

/// The way of the work: a stop for each step. `at` counts the steps behind; the light runs on
/// from there, and at the end the last stop turns into a check.
fn track(ui: &mut Ui, at: usize, steps: usize, p: &Palette) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
    let ctx = ui.ctx().clone();
    let (left, right, y) = (rect.left() + 24.0, rect.right() - 24.0, rect.center().y);
    let place = |step: f32| pos2(egui::lerp(left..=right, step / steps as f32), y);
    let is_done = at >= steps;
    let target = at.min(steps) as f32;
    let reached = if motion::is_on(&ctx) {
        ctx.animate_value_with_time(egui::Id::unique("setup-track"), target, 0.22)
    } else {
        target
    };
    let painter = ui.painter();
    painter.line_segment([place(0.0), place(steps as f32)], Stroke::new(4.0, p.rail));
    let ink = if is_done { p.good } else { p.text };
    painter.line_segment([place(0.0), place(reached)], Stroke::new(4.0, ink));
    for stop in 0..=steps {
        let is_behind = reached + 0.01 >= stop as f32;
        painter.circle(place(stop as f32), 6.0, p.board, Stroke::new(3.0, if is_behind { ink } else { p.rail }));
    }
    if is_done {
        let pop = motion::appear(&ctx, egui::Id::unique("setup-check"), 0.26);
        painter.circle_filled(place(steps as f32), 15.0 * pop, p.good);
        let glyph = p.board.gamma_multiply(pop);
        painter.text(place(steps as f32), Align2::CENTER_CENTER, icons::CHECK, icon(14.0), glyph);
    } else if motion::is_on(&ctx) {
        let run = (ctx.input(|i| i.time) as f32 / 0.9).fract();
        for tail in 0..14 {
            let behind = run - tail as f32 * 0.022;
            if behind > 0.0 {
                let strength = (1.0 - tail as f32 / 14.0) * (1.0 - run.powi(6));
                painter.circle_filled(place(reached + behind), 3.4, p.good.gamma_multiply(strength));
            }
        }
        ctx.request_repaint();
    }
}

/// One spark of the icon. Places and sizes are shares of the icon's side, as in `make_icon.py`.
struct Spark {
    at: (f32, f32),
    radius: f32,
    rays: usize,
    width: f32,
    turn: f32,
    color: Color32,
}

const ROOT: Spark =
    Spark { at: (0.268, 0.5), radius: 0.188, rays: 12, width: 0.042, turn: 9.0, color: Color32::from_rgb(238, 117, 83) };
const TIPS: [Spark; 3] = [
    Spark { at: (0.735, 0.225), radius: 0.133, rays: 10, width: 0.033, turn: -8.0, color: Color32::from_rgb(250, 184, 59) },
    Spark { at: (0.778, 0.5), radius: 0.133, rays: 10, width: 0.033, turn: 14.0, color: Color32::from_rgb(58, 201, 180) },
    Spark { at: (0.735, 0.775), radius: 0.133, rays: 10, width: 0.033, turn: 4.0, color: Color32::from_rgb(166, 125, 246) },
];
/// The ground the sparks lie on.
const SHEET: Color32 = Color32::from_rgb(30, 33, 44);
/// Seconds until the drawn picture has become the real icon.
const DRAWN: f32 = 1.05;

/// The icon draws itself: the root spark, the tracks out of it, the three they lead to.
fn draw_icon(ui: &Ui, rect: Rect, picture: Option<&TextureHandle>, age: f32) {
    let painter = ui.painter();
    // How far the part that takes `length` seconds from `start` has come, eased.
    let part = |start: f32, length: f32| 1.0 - (1.0 - ((age - start) / length).clamp(0.0, 1.0)).powi(3);
    let place = |(x, y): (f32, f32)| rect.min + rect.size() * vec2(x, y);
    let stroke = |painter: &egui::Painter, from: Pos2, to: Pos2, width: f32, color: Color32| {
        painter.line_segment([from, to], Stroke::new(width, color));
        painter.circle_filled(from, width / 2.0, color);
        painter.circle_filled(to, width / 2.0, color);
    };
    let spark = |spark: &Spark, grown: f32| {
        for ray in 0..spark.rays {
            let angle = TAU * ray as f32 / spark.rays as f32 - TAU / 4.0 + (spark.turn - 40.0 * (1.0 - grown)).to_radians();
            let length = spark.radius * if ray % 2 == 0 { 0.96 } else { 0.83 } - spark.width / 2.0;
            let center = place(spark.at);
            let tip = center + vec2(angle.cos(), angle.sin()) * length * grown * rect.width();
            stroke(painter, center, tip, spark.width * grown * rect.width(), spark.color);
        }
    };
    let fade = if picture.is_some() { part(DRAWN - 0.3, 0.3) } else { 0.0 };
    if fade < 1.0 {
        let shown = part(0.0, 0.2);
        painter.rect_filled(rect.shrink(rect.width() * 0.02), rect.width() * 0.22, SHEET.gamma_multiply(shown));
        spark(&ROOT, part(0.05, 0.35));
        for (i, tip) in TIPS.iter().enumerate() {
            let delay = i as f32 * 0.07;
            let path = track_between(&ROOT, tip);
            let reach = part(0.25 + delay, 0.3) * (path.len() - 1) as f32;
            for pair in path.windows(2).take(reach as usize) {
                stroke(painter, place(pair[0]), place(pair[1]), 0.044 * rect.width(), tip.color);
            }
            spark(tip, part(0.42 + delay, 0.3));
        }
    }
    if let Some(picture) = picture {
        let whole = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        painter.image(picture.id(), rect, whole, Color32::WHITE.gamma_multiply(fade));
    }
    if age < DRAWN {
        ui.ctx().request_repaint();
    }
}

/// The part of the way from the root to a tip that keeps clear of both.
fn track_between(root: &Spark, tip: &Spark) -> Vec<(f32, f32)> {
    let ((x0, y0), (x3, y3)) = (root.at, tip.at);
    let side = if (y3 - y0).abs() < 0.01 { 0.0 } else { (y3 - y0).signum() };
    let points = [(x0, y0), (x0 + 0.28, y0 + 0.12 * side), (x0 + 0.2, y3), (x3, y3)];
    let on_curve = |step: usize| {
        let t = step as f32 / 60.0;
        let u = 1.0 - t;
        let weights = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
        points.iter().zip(weights).fold((0.0, 0.0), |(x, y), (point, w)| (x + point.0 * w, y + point.1 * w))
    };
    let is_clear = |(x, y): &(f32, f32)| {
        [root, tip].iter().all(|s| (x - s.at.0).hypot(y - s.at.1) > s.radius + 0.056)
    };
    (0..=60).map(on_curve).filter(is_clear).collect()
}

impl eframe::App for Installer {
    #[cfg(debug_assertions)]
    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        if let Some(script) = &mut self.script {
            script.play(ctx, input, !matches!(self.stage, Stage::Working { .. }));
        }
    }

    #[cfg(debug_assertions)]
    fn output_hook(&mut self, _: &egui::Context, output: &mut egui::FullOutput) {
        if let Some(script) = &mut self.script {
            script.see(output);
        }
    }

    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.listen();
        let is_working = matches!(self.stage, Stage::Working { .. });
        if is_working && ctx.input(|i| i.viewport().close_requested()) {
            // Half an installation is worse than a second's wait.
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        }
        if !is_working && ctx.input(|i| i.key_pressed(Key::Escape)) {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let p = palette(ui);
        if self.since.is_none() {
            theme::title_bar(self.hwnd, &p);
        }
        let age = self.age(ui.ctx());
        let margin = egui::Margin { left: 36, right: 36, top: 20, bottom: 20 };
        egui::CentralPanel::default().frame(egui::Frame::new().fill(p.board).inner_margin(margin)).show(ui, |ui| {
            ui.vertical_centered(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(132.0, 132.0), Sense::hover());
                draw_icon(ui, rect, self.picture.as_ref(), age);
                ui.add_space(18.0);
                ui.label(RichText::new(self.heading()).font(strong(22.0)));
                ui.add_space(2.0);
                ui.label(RichText::new(self.sentence()).color(p.dim));
            });
            // Each part keeps its place, however many lines the words above it take.
            let all = ui.max_rect();
            let middle = Rect::from_min_max(pos2(all.left(), all.top() + 258.0), all.max);
            ui.scope_builder(egui::UiBuilder::new().max_rect(middle), |ui| self.middle(ui, &p));
            let bottom = Rect::from_min_max(pos2(all.left(), all.bottom() - 88.0), all.max);
            let wish = ui
                .scope_builder(egui::UiBuilder::new().max_rect(bottom), |ui| {
                    let wish = self.buttons(ui);
                    if let Some(text) = self.small_print() {
                        ui.add_space(4.0);
                        ui.vertical_centered(|ui| ui.label(RichText::new(text).small().color(p.dim)));
                    }
                    wish
                })
                .inner;
            if let Some(wish) = wish {
                self.wish(&wish, ui.ctx());
            }
        });
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        if matches!((&self.work, &self.stage), (Work::Uninstall(_), Stage::Done(_))) {
            // A running program can't delete its own file, so that happens right after it has ended.
            let _ = setup::erase_program();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_compared_as_numbers() {
        assert_eq!(numbers("0.10.2"), [0, 10, 2]);
        assert_eq!(Found::compare(None, [0, 3, 0]), Found::Nothing);
        assert_eq!(Found::compare(Some([0, 9, 9]), [0, 10, 0]), Found::Older([0, 9, 9]));
        assert_eq!(Found::compare(Some([0, 3, 0]), [0, 3, 0]), Found::Same);
        assert_eq!(Found::compare(Some([1, 0, 0]), [0, 3, 0]), Found::Newer([1, 0, 0]));
    }

    #[test]
    fn tracks_run_from_the_root_to_every_tip() {
        for tip in &TIPS {
            let path = track_between(&ROOT, tip);
            assert!(path.len() > 3 && path.first().unwrap().0 < path.last().unwrap().0);
        }
    }
}
