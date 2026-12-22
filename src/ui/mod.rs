//! Perron's main window.

mod board;
pub mod chooser;
mod editor;
mod fuzzy;
#[cfg(windows)]
pub mod installer;
mod limits;
mod list;
mod markdown;
mod motion;
mod picker;
mod quick;
mod reader;
#[cfg(debug_assertions)]
mod script;
mod settings;
mod sheet;
pub mod theme;
mod welcome;
mod widgets;
mod windows;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local};
use eframe::egui::{self, Align, Layout, Ui, ViewportCommand, pos2, vec2};

use crate::claude::{self, Status};
use crate::config::{Config, Profile, State, home};
use crate::desktop::{Event, Hotkeys, OnlyOne, Outbox, Tray, tray};
use crate::frames::Frames;
use crate::health;
use crate::lang::tr;
use crate::live::{Activity, Live};
use crate::sessions::{self, Session};
use crate::workspaces::Names;
use crate::{cli, links, setup, t, win};
use editor::Dialog;
use theme::{Palette, palette};
use widgets::{button, heading};

/// Everything read from outside, gathered off the window's thread.
#[derive(Clone, Default, PartialEq)]
struct Snapshot {
    statuses: HashMap<String, Status>,
    sessions: Vec<Session>,
    /// Sessions in which Claude works or waits for an answer, by id.
    live: HashMap<String, Activity>,
    handles_links: bool,
    has_claude: bool,
    state: State,
    starts_with_windows: bool,
    /// Names of the workspaces, by id.
    workspaces: BTreeMap<String, String>,
}

fn handles_links() -> bool {
    // Lets a debug build be looked at in both states.
    #[cfg(debug_assertions)]
    if let Some(pretend) = std::env::var_os("PERRON_HANDLES_LINKS") {
        return pretend == "1";
    }
    links::is_handler()
}

struct Watcher {
    config: Arc<Mutex<Config>>,
    /// `true` while the window is visible; any message also means "look now".
    poke: Sender<bool>,
    news: Receiver<Snapshot>,
}

impl Watcher {
    fn start(ctx: egui::Context, config: &Config) -> Self {
        let config = Arc::new(Mutex::new(config.clone()));
        let (poke, poked) = channel();
        let (tx, news) = channel();
        let shared = config.clone();
        thread::spawn(move || {
            let mut index = sessions::Index::default();
            let mut names = Names::load();
            let mut frames = Frames::default();
            let mut live = Live::default();
            let mut last = None;
            let mut is_visible = true;
            loop {
                let config = shared.lock().expect("no panics while held").clone();
                names.refresh(&config);
                frames.follow(&config);
                let sessions: Vec<Session> =
                    index.refresh(&config).into_iter().filter(|s| !s.archived && s.is_reachable).collect();
                let activity = live.look(&sessions);
                for (workspace, point) in live.take_refusals() {
                    // Without the note the app's own figures are shown, as before.
                    let _ = crate::limits::note(&workspace, point);
                }
                let now = Snapshot {
                    statuses: config.profiles.iter().map(|p| (p.id.clone(), claude::status(p))).collect(),
                    live: activity,
                    sessions,
                    handles_links: handles_links(),
                    has_claude: claude::is_installed(),
                    state: State::load(),
                    starts_with_windows: setup::starts_with_windows(),
                    workspaces: names.known().clone(),
                };
                if last.as_ref() != Some(&now) {
                    last = Some(now.clone());
                    if tx.send(now).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
                match poked.recv_timeout(Duration::from_secs(if is_visible { 2 } else { 60 })) {
                    Ok(visible) => is_visible = visible,
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                }
            }
        });
        Self { config, poke, news }
    }
}

struct Toast {
    text: String,
    is_error: bool,
    since: Instant,
    until: Instant,
}

/// What a toast takes to come, and to go.
const TOAST_SLIDE: Duration = Duration::from_millis(200);

pub struct App {
    config: Config,
    now: Snapshot,
    is_loaded: bool,
    watcher: Watcher,
    events: Receiver<Event>,
    hotkeys: Hotkeys,
    tray: Option<Tray>,
    outbox: Outbox,
    query: String,
    /// The profile whose sessions alone are listed, if one was picked.
    only: Option<String>,
    dialog: Option<Dialog>,
    quick: Option<quick::Quick>,
    reader: Option<reader::Reader>,
    finder: list::Finder,
    limits: Option<limits::Limits>,
    /// What the notifications about limits have already told; `None` until the first snapshot.
    told_limits: Option<crate::limits::Told>,
    settings: Option<settings::Settings>,
    welcome: Option<welcome::Welcome>,
    updates: settings::Updates,
    windows: windows::Windows,
    /// A menu was open when this frame began, so a click beside it only closes the menu.
    is_menu_open: bool,
    toast: Option<Toast>,
    moves: board::Moves,
    /// Profiles whose Claude was started from here and is not up yet, and since when.
    starting: HashMap<String, Instant>,
    /// Profiles still to open, one after another: two cold starts at once slow each other down.
    queue: VecDeque<String>,
    /// Where the system's folder dialog, on a thread of its own, leaves the profile's id and the folder.
    folder_picked: (Sender<(String, PathBuf)>, Receiver<(String, PathBuf)>),
    is_quitting: bool,
    is_hidden: bool,
    /// Started hidden and not shown yet: the window still waits outside the screen.
    is_off_screen: bool,
    hwnd: Option<isize>,
    /// Whether the title bar was last painted dark.
    title_bar: Option<bool>,
    #[cfg(debug_assertions)]
    script: Option<script::Script>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, only_one: &OnlyOne, starts_hidden: bool) -> Self {
        let config = Config::load();
        theme::apply(&cc.egui_ctx, config.theme);
        let (tx, events) = channel();
        let outbox = Outbox { tx, ctx: cc.egui_ctx.clone() };
        only_one.listen(outbox.clone());
        let mut app = Self {
            watcher: Watcher::start(cc.egui_ctx.clone(), &config),
            hotkeys: Hotkeys::start(outbox.clone(), if config.hotkeys { config.profiles.len() } else { 0 }, config.summon_key),
            tray: tray(&config, &outbox),
            now: Snapshot::default(),
            is_loaded: false,
            events,
            outbox,
            query: String::new(),
            only: None,
            dialog: None,
            quick: None,
            reader: None,
            finder: list::Finder::default(),
            limits: None,
            told_limits: None,
            settings: None,
            welcome: None,
            updates: settings::Updates::new(),
            windows: windows::Windows::default(),
            is_menu_open: false,
            toast: None,
            moves: board::Moves::default(),
            starting: HashMap::new(),
            queue: VecDeque::new(),
            folder_picked: channel(),
            is_quitting: false,
            is_hidden: starts_hidden,
            is_off_screen: starts_hidden,
            hwnd: win::handle_of(cc),
            title_bar: None,
            #[cfg(debug_assertions)]
            script: script::Script::load(&cc.egui_ctx),
            config,
        };
        app.open_at_start();
        app
    }

    fn say(&mut self, text: impl Into<String>, is_error: bool) {
        let since = Instant::now();
        let until = since + Duration::from_secs(if is_error { 9 } else { 4 });
        self.toast = Some(Toast { text: text.into(), is_error, since, until });
    }

    fn check(&mut self, done: std::io::Result<()>) -> bool {
        if let Err(e) = &done {
            self.say(t!("Could not do it: {e}", "Не получилось: {e}"), true);
        }
        let _ = self.watcher.poke.send(!self.is_hidden);
        done.is_ok()
    }

    /// The same after something was opened in a profile's window, which may need a hand to appear.
    fn check_opened(&mut self, profile: &Profile, done: std::io::Result<()>) -> bool {
        if done.is_ok() {
            let profile = profile.clone();
            thread::spawn(move || claude::tend(&profile));
        }
        self.check(done)
    }

    fn save(&mut self) {
        *self.watcher.config.lock().expect("no panics while held") = self.config.clone();
        let saved = self.config.save();
        self.check(saved);
    }

    /// After profiles were added, renamed, moved or removed: the tray and the keys follow.
    fn profiles_changed(&mut self) {
        if self.only.as_deref().is_some_and(|id| self.config.get(id).is_none()) {
            self.only = None;
        }
        self.set_hotkeys();
        self.rebuild_tray();
        self.save();
    }

    fn set_hotkeys(&self) {
        self.hotkeys.set(if self.config.hotkeys { self.config.profiles.len() } else { 0 }, self.config.summon_key);
    }

    fn show_folder(&mut self, folder: &Path) {
        let shown = win::show_file(folder);
        self.check(shown);
    }

    /// Claude Desktop has to be installed first. Not claimed before the first look.
    fn lacks_claude(&self) -> bool {
        self.is_loaded && !self.now.has_claude
    }

    fn is_running(&self, id: &str) -> bool {
        self.now.statuses.get(id).is_some_and(|s| s.is_running)
    }

    fn open(&mut self, id: &str) {
        let Some(profile) = self.config.get(id).cloned() else { return };
        if self.check_opened(&profile, claude::open(&profile)) && !self.is_running(id) {
            self.starting.insert(id.to_owned(), Instant::now());
        }
    }

    fn open_all(&mut self) {
        self.queue = self.config.together().map(|p| p.id.clone()).collect();
        if self.queue.is_empty() {
            self.say(tr("Every profile is set not to open with the others", "Для всех профилей выбрано не открывать их вместе"), false);
        }
    }

    fn log_in(&mut self, id: &str) {
        let Some(profile) = self.config.get(id).cloned() else { return };
        if self.check_opened(&profile, cli::begin_login(&profile)) && !self.is_running(id) {
            self.starting.insert(id.to_owned(), Instant::now());
        }
    }

    fn terminal(&mut self, id: &str, folder: &Path) {
        let Some(profile) = self.config.get(id).cloned() else { return };
        if self.check(claude::open_terminal(&profile, folder)) {
            self.config.last_folder = Some(folder.to_owned());
            self.save();
        }
    }

    fn pick_folder(&self, id: &str, ctx: &egui::Context) {
        let (tx, ctx, id) = (self.folder_picked.0.clone(), ctx.clone(), id.to_owned());
        let start = self.config.last_folder.clone().unwrap_or_else(home);
        thread::spawn(move || {
            let picked = rfd::FileDialog::new().set_title(tr("Folder for Claude Code", "Папка для Claude Code")).set_directory(start).pick_folder();
            if let Some(folder) = picked {
                let _ = tx.send((id, folder));
                ctx.request_repaint();
            }
        });
    }

    fn recent_folders(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = Vec::new();
        let recent = self.now.sessions.iter().map(|s| &s.folder);
        for folder in self.config.last_folder.iter().chain(recent) {
            // Claude makes such folders itself, for sessions started without one.
            let is_scratch = folder.to_string_lossy().contains("scratch-workspaces");
            if !out.contains(folder) && !is_scratch && folder.is_dir() {
                out.push(folder.clone());
            }
            if out.len() == 7 {
                break;
            }
        }
        out
    }

    fn header(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            heading(ui, tr("Profiles", "Профили"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.settings_button(ui);
                if self.config.together().count() > 1 && button(ui, tr("Open all", "Открыть все")).clicked() {
                    self.open_all();
                }
                self.window_tools(ui);
                self.quick_button(ui);
            });
        });
    }

    /// Whether something lies over the window, so that keys belong to it.
    fn is_covered(&self) -> bool {
        self.dialog.is_some()
            || self.quick.is_some()
            || self.reader.is_some()
            || self.limits.is_some()
            || self.settings.is_some()
            || self.welcome.is_some()
            || self.windows.is_asking()
    }

    /// Ctrl+N adds a profile, Ctrl+K opens the quick search and Ctrl+, the settings. Ctrl+F goes to
    /// the search among the sessions, and Escape clears that search.
    fn shortcuts(&mut self, ctx: &egui::Context) {
        let ctrl = |key| ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, key));
        if ctrl(egui::Key::N) {
            self.add_profile();
        }
        if ctrl(egui::Key::K) {
            self.open_quick();
        }
        if ctrl(egui::Key::Comma) {
            self.open_settings();
        }
        if ctrl(egui::Key::F) {
            ctx.memory_mut(|memory| memory.request_focus(list::search_field()));
        }
        let is_escape = ctx.input(|input| input.key_pressed(egui::Key::Escape));
        if is_escape && !self.is_menu_open {
            self.query.clear();
        }
    }

    fn rebuild_tray(&mut self) {
        // The old icon has to go first, or both show for a moment.
        self.tray = None;
        self.tray = tray(&self.config, &self.outbox);
        self.annotate_tray();
    }

    /// Shows each profile's limits in the tray menu.
    fn annotate_tray(&self) {
        let Some(tray) = &self.tray else { return };
        tray.annotate(&self.config, |id| {
            let usage = self.now.statuses.get(id)?.usage?;
            let hours = usage.five_hours.map(|n| t!("5 h {n}%", "5 ч {n}%"));
            let week = usage.week.map(|n| t!("week {n}%", "неделя {n}%"));
            Some(hours.into_iter().chain(week).collect::<Vec<_>>().join(" · "))
        });
    }

    fn show_toast(&self, ctx: &egui::Context, p: &Palette) {
        let Some(toast) = &self.toast else { return };
        let (here, left) = (toast.since.elapsed(), toast.until.saturating_duration_since(Instant::now()));
        let come = if motion::is_on(ctx) { here.min(left).div_duration_f32(TOAST_SLIDE).min(1.0) } else { 1.0 };
        ctx.request_repaint_after(if come < 1.0 { Duration::ZERO } else { left.saturating_sub(TOAST_SLIDE) });
        let come = motion::ease_out(come);

        let window = ctx.content_rect();
        let (edge, mark) = (vec2(14.0, 11.0), 26.0);
        let wrap = (window.width() - 40.0 - 2.0 * edge.x - mark).min(520.0);
        let words = ctx.fonts_mut(|fonts| fonts.layout(toast.text.clone(), theme::plain(14.0), p.on_ink, wrap));
        let size = words.size() + 2.0 * edge + vec2(mark, 0.0);
        let bottom = window.bottom() - 20.0 + 14.0 * (1.0 - come);
        egui::Area::new(egui::Id::unique("toast"))
            // Above the sheets, which come forward when they are clicked.
            .order(egui::Order::Tooltip)
            .fixed_pos(pos2(window.center().x - size.x / 2.0, bottom - size.y))
            .constrain(false)
            .fade_in(false)
            .interactable(false)
            .show(ctx, |ui| {
                ui.multiply_opacity(come);
                let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
                response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &toast.text));
                let shadow = egui::Shadow { offset: [0, 6], blur: 20, spread: 0, color: egui::Color32::from_black_alpha(70) };
                ui.painter().add(shadow.as_shape(rect, 10));
                ui.painter().rect_filled(rect, 10, p.ink);
                let first_line = rect.top() + edge.y + words.rows.first().map_or(9.0, |row| row.height() / 2.0);
                // The toast is as light as the window is dark, so its marks are the other theme's.
                let other = if ui.visuals().dark_mode { theme::LIGHT } else { theme::DARK };
                let mark_at = pos2(rect.left() + edge.x + 8.0, first_line);
                widgets::verdict(ui.painter(), mark_at, if toast.is_error { other.alert } else { other.good }, p.ink, toast.is_error);
                ui.painter().galley(rect.min + edge + vec2(mark, 0.0), words, p.on_ink);
            });
    }

    fn show_window(&mut self, ctx: &egui::Context) {
        self.is_hidden = false;
        if let Some(quick) = &mut self.quick {
            quick.is_visit = false;
        }
        if std::mem::take(&mut self.is_off_screen) {
            let center = ViewportCommand::center_on_screen(ctx);
            ctx.send_viewport_cmd(center.unwrap_or(ViewportCommand::OuterPosition(pos2(100.0, 100.0))));
        }
        ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
        let _ = self.watcher.poke.send(true);
    }

    fn hide_window(&mut self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        self.is_hidden = true;
        self.quick = None;
        self.finder.stop();
        let _ = self.watcher.poke.send(false);
    }

    /// Starts the next profile that waits, once the one before it is up or has had 6 seconds. What is
    /// not up after 30 seconds no longer counts as starting.
    fn work_the_queue(&mut self, ctx: &egui::Context) {
        self.starting.retain(|id, since| {
            let is_up = self.now.statuses.get(id).is_some_and(|s| s.is_running);
            !is_up && since.elapsed() < Duration::from_secs(30)
        });
        let is_busy = self.starting.values().any(|since| since.elapsed() < Duration::from_secs(6));
        if !self.is_loaded || self.queue.is_empty() {
            return;
        }
        if is_busy {
            ctx.request_repaint_after(Duration::from_millis(500));
            return;
        }
        if let Some(id) = self.queue.pop_front() {
            self.open(&id);
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }
}

impl eframe::App for App {
    #[cfg(debug_assertions)]
    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        if let Some(script) = &mut self.script {
            script.play(ctx, input, self.is_loaded);
        }
    }

    #[cfg(debug_assertions)]
    fn output_hook(&mut self, _: &egui::Context, output: &mut egui::FullOutput) {
        if let Some(script) = &mut self.script {
            script.see(output);
        }
    }

    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        // eframe shows the window by itself after the first frame, so a hidden start hides it again.
        if self.is_hidden && self.is_off_screen && ctx.cumulative_frame_nr() < 3 {
            ctx.send_viewport_cmd(ViewportCommand::Visible(false));
            ctx.request_repaint();
        }
        while let Ok(now) = self.watcher.news.try_recv() {
            let before = std::mem::replace(&mut self.now, now);
            if std::mem::replace(&mut self.is_loaded, true) {
                self.notice_answer(&before.state);
            }
            if health::learn(&mut self.config, &self.now.statuses) {
                self.save();
            }
            self.annotate_tray();
            self.limits_changed();
        }
        self.update_tick(ctx);
        self.windows_tick(ctx);
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::Show => self.show_window(ctx),
                Event::Quick => self.summon_quick(ctx),
                Event::OpenAll => self.open_all(),
                Event::Open(n) => {
                    if let Some(id) = self.config.profiles.get(n).map(|p| p.id.clone()) {
                        self.open(&id);
                    }
                }
                Event::Quit => {
                    self.is_quitting = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
        }
        while let Ok((id, folder)) = self.folder_picked.1.try_recv() {
            self.terminal(&id, &folder);
        }
        self.work_the_queue(ctx);
        if self.toast.as_ref().is_some_and(|t| t.until <= Instant::now()) {
            self.toast = None;
        } else if let Some(toast) = &self.toast {
            ctx.request_repaint_after(toast.until - Instant::now());
        }
        let asked_to_close = ctx.input(|i| i.viewport().close_requested());
        if asked_to_close && !self.is_quitting && self.config.close_to_tray && self.tray.is_some() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.hide_window(ctx);
        }
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.is_menu_open = egui::Popup::is_any_open(ui.ctx());
        motion::set(ui.ctx(), self.config.motion);
        let p = palette(ui);
        let is_dark = ui.visuals().dark_mode;
        if self.title_bar != Some(is_dark) {
            self.title_bar = Some(is_dark);
            theme::title_bar(self.hwnd, &p);
        }
        let board = egui::Frame::new().fill(p.board).inner_margin(egui::Margin { left: 20, right: 20, top: 10, bottom: 0 });
        egui::CentralPanel::default().frame(board).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 12.0;
            self.header(ui);
            self.update_strip(ui);
            self.board(ui);
            ui.add_space(8.0);
            self.session_list(ui);
        });
        if !self.is_covered() {
            self.shortcuts(ui.ctx());
        }
        self.show_reader(ui.ctx());
        self.show_limits(ui.ctx());
        self.show_settings(ui.ctx());
        self.show_welcome(ui.ctx());
        self.show_dialog(ui.ctx());
        self.show_leaving(ui.ctx());
        self.show_quick(ui.ctx());
        self.show_toast(ui.ctx(), &p);
    }
}

fn ago(at: DateTime<Local>) -> String {
    let now = Local::now();
    match (now - at).num_minutes() {
        ..1 => tr("just now", "только что").into(),
        m @ 1..60 => t!("{m} min ago", "{m} мин назад"),
        _ if at.date_naive() == now.date_naive() => at.format(tr("at %H:%M", "в %H:%M")).to_string(),
        _ if Some(at.date_naive()) == now.date_naive().pred_opt() => tr("yesterday", "вчера").into(),
        _ => at.format(tr("on %b %-d", "%d.%m")).to_string(),
    }
}
