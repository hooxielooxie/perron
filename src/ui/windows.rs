//! Claude's windows as windows: side by side, closed, and how much memory they take.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Align2, Color32, Layout, Pos2, Rect, Response, RichText, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2,
};

use super::sheet::sheet;
use super::theme::{Palette, hex, icon, palette, plain, strong};
use super::widgets::{button, clip, focus_ring, heading, icons, menu_note, menu_row, primary, switch};
use super::{App, motion};
use crate::config::{Config, Profile};
use crate::lang::tr;
use crate::win::{self, Area, Memory, Place, Process};
use crate::{claude, t};

/// How often memory is measured, in looks at the windows.
const LOOKS_PER_MEASURE: usize = 5;
const LOOK_EVERY: Duration = Duration::from_secs(2);
/// How long a Claude may take to close before Perron offers to end it.
const PATIENCE: Duration = Duration::from_secs(10);

/// What the background look found.
#[derive(Clone, Default, PartialEq)]
struct Seen {
    /// The window of each running Claude, in the profiles' order.
    windows: Vec<(String, isize)>,
    /// Those of them that are closed to the tray.
    in_tray: Vec<isize>,
    memory: HashMap<String, Memory>,
    /// The monitor Perron is on.
    screen: Area,
}

#[derive(Default)]
pub(super) struct Windows {
    news: Option<Receiver<Seen>>,
    seen: Seen,
    /// Where the windows were before they were put side by side.
    former: Vec<(isize, Place)>,
    leaving: Option<Leaving>,
}

/// A Claude on its way out.
struct Leaving {
    id: String,
    step: Step,
}

enum Step {
    /// The person has not confirmed yet.
    Asked,
    Waiting(Arc<Process>, Instant),
    /// It did not close when asked to.
    Stuck(Arc<Process>),
}

impl Windows {
    /// Whether a question lies over the window.
    pub(super) fn is_asking(&self) -> bool {
        self.leaving.as_ref().is_some_and(|leaving| !matches!(leaving.step, Step::Waiting(..)))
    }

    /// Where the window of a running Claude is, in words.
    pub(super) fn whereabouts(&self, id: &str) -> &'static str {
        let is_in_tray = self.seen.windows.iter().any(|(owner, hwnd)| owner == id && self.seen.in_tray.contains(hwnd));
        if is_in_tray { tr("Running in the tray", "Работает в трее") } else { tr("Window open", "Окно открыто") }
    }
}

/// Looks at the windows and their memory for as long as Perron can be seen.
fn watch(ctx: egui::Context, config: Arc<Mutex<Config>>, own: isize) -> Receiver<Seen> {
    let (tx, news) = channel();
    thread::spawn(move || {
        let mut last = Seen::default();
        for look in 0.. {
            if win::is_in_sight(own) {
                let profiles = config.lock().expect("no panics while held").profiles.clone();
                let now = look_around(&profiles, own, (look % LOOKS_PER_MEASURE != 0).then_some(&last.memory));
                if now != last {
                    last = now.clone();
                    if tx.send(now).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            }
            thread::sleep(LOOK_EVERY);
        }
    });
    news
}

/// `known` is the memory measured last, when it is too early to measure anew.
fn look_around(profiles: &[Profile], own: isize, known: Option<&HashMap<String, Memory>>) -> Seen {
    let screen = win::work_area(own).unwrap_or_default();
    #[cfg(debug_assertions)]
    if let Ok(ids) = std::env::var("PERRON_RUNNING") {
        return pretended(profiles, &ids, screen);
    }
    let running: Vec<(String, u32)> =
        profiles.iter().filter_map(|p| Some((p.id.clone(), win::pid_for_data_dir(&p.data_path())?))).collect();
    let shown = win::app_windows();
    let window = |pid: u32| shown.iter().find(|w| w.pid == pid).map(|w| w.hwnd);
    let hidden: HashMap<u32, isize> = running
        .iter()
        .filter(|(_, pid)| window(*pid).is_none())
        .filter_map(|(_, pid)| Some((*pid, win::tray_window(*pid)?)))
        .collect();
    let measure = || {
        let pids: Vec<u32> = running.iter().map(|(_, pid)| *pid).collect();
        running.iter().map(|(id, _)| id.clone()).zip(win::memory_of(&pids)).collect()
    };
    Seen {
        windows: running
            .iter()
            .filter_map(|(id, pid)| Some((id.clone(), window(*pid).or_else(|| hidden.get(pid).copied())?)))
            .collect(),
        in_tray: hidden.values().copied().collect(),
        memory: known.cloned().unwrap_or_else(measure),
        screen,
    }
}

/// Windows for a debug build to show with no Claude around.
#[cfg(debug_assertions)]
fn pretended(profiles: &[Profile], ids: &str, screen: Area) -> Seen {
    let open: Vec<&Profile> = profiles.iter().filter(|p| ids.split(',').any(|id| id == p.id)).collect();
    let memory = |i: usize| Memory { bytes: 1_480_000_000 - 310_000_000 * i as u64, processes: 11 - i };
    Seen {
        windows: open.iter().map(|p| (p.id.clone(), 0)).collect(),
        in_tray: Vec::new(),
        memory: open.iter().enumerate().map(|(i, p)| (p.id.clone(), memory(i))).collect(),
        screen,
    }
}

/// Places for `count` windows that fill `area` without overlap: columns side by side while they
/// are wide enough, one large with two beside it, or a grid. A tall screen gets the same, turned.
fn layout(count: usize, area: Area) -> Vec<Area> {
    if area.height > area.width {
        let turn = |a: Area| Area { left: a.top, top: a.left, width: a.height, height: a.width };
        return layout(count, turn(area)).into_iter().map(turn).collect();
    }
    let is_wide = area.width >= area.height * 2;
    // How many windows stand above each other in each column.
    let columns: Vec<usize> = match count {
        0 => return Vec::new(),
        1..=2 => vec![1; count],
        3 if is_wide => vec![1; 3],
        3 => vec![1, 2],
        _ => {
            let rows = (count as f32).sqrt().floor() as usize;
            let across = count.div_ceil(rows);
            // The rows are filled first, so the last columns may be shorter.
            (0..across).map(|c| (0..count).filter(|i| i % across == c).count()).collect()
        }
    };
    let part = |whole: i32, i: usize, n: usize| (whole as i64 * i as i64 / n as i64) as i32;
    let mut cells = Vec::with_capacity(count);
    for (c, rows) in columns.iter().enumerate() {
        let (left, right) = (part(area.width, c, columns.len()), part(area.width, c + 1, columns.len()));
        for r in 0..*rows {
            let (top, bottom) = (part(area.height, r, *rows), part(area.height, r + 1, *rows));
            let cell = Area { left: area.left + left, top: area.top + top, width: right - left, height: bottom - top };
            cells.push((r, c, cell));
        }
    }
    // Read like a page: along the rows, except beside one large window.
    if count > 3 {
        cells.sort_by_key(|(r, c, _)| (*r, *c));
    }
    cells.into_iter().map(|(_, _, cell)| cell).collect()
}

pub(super) fn close_label() -> &'static str {
    tr("Close this Claude", "Закрыть этот Claude")
}

impl App {
    /// The windows that "Side by side" is about: those of the Claudes that aren't left out.
    pub(super) fn windows_together(&self) -> Vec<(String, isize)> {
        self.windows.seen.windows.iter().filter(|(id, _)| !self.config.is_left_out(id)).cloned().collect()
    }

    pub(super) fn is_side_by_side(&self) -> bool {
        let Windows { seen, former, .. } = &self.windows;
        let is_placed = |hwnd: &isize| former.iter().any(|(placed, _)| placed == hwnd);
        let windows = self.windows_together();
        // One closed to the tray after that leaves the others where they are.
        let mut shown = windows.iter().map(|(_, hwnd)| hwnd).filter(|hwnd| !seen.in_tray.contains(hwnd));
        shown.clone().count() > 1 && shown.all(is_placed)
    }

    /// Buttons of the window's header, left of "Open all".
    pub(super) fn window_tools(&mut self, ui: &mut Ui) {
        // Only on Windows can Perron move the windows of another program.
        if !cfg!(windows) {
            return;
        }
        let count = self.windows_together().len();
        let is_placed = self.is_side_by_side();
        let (glyph, name) = if is_placed {
            (icons::RESTORE, tr("Put the windows back", "Вернуть окна на места"))
        } else {
            (icons::SIDE_BY_SIDE, tr("Side by side", "Окна рядом"))
        };
        let response = ui.add_enabled_ui(count > 1, |ui| icon_button(ui, glyph, name)).inner;
        if response.clicked() {
            if is_placed { self.put_windows_back() } else { self.put_side_by_side() }
        }
        if count < 2 {
            response.on_disabled_hover_text(tr("Side by side: needs two running Claudes", "Окна рядом: нужны два запущенных Claude"));
        } else if is_placed {
            response.on_hover_text(tr("Put the windows back where they were", "Вернуть окна туда, где они были"));
        } else {
            response.on_hover_ui(|ui| self.layout_preview(ui));
        }
    }

    /// A small screen on which the windows slide to their places.
    fn layout_preview(&self, ui: &mut Ui) {
        let p = palette(ui);
        ui.label(tr("Put the Claude windows side by side", "Расставить окна Claude рядом"));
        let screen = self.windows.seen.screen;
        if screen.width == 0 || screen.height == 0 {
            return;
        }
        let scale = (168.0 / screen.width as f32).min(110.0 / screen.height as f32);
        let (rect, _) = ui.allocate_exact_size(vec2(screen.width as f32, screen.height as f32) * scale, Sense::hover());
        ui.painter().rect_filled(rect, 4, p.board);
        let id = egui::Id::unique("layout preview");
        let arrived = motion::appear(ui.ctx(), id, 0.26);
        let windows = self.windows_together();
        let places = layout(windows.len(), Area { left: 0, top: 0, ..screen });
        for (i, ((owner, _), place)) in windows.iter().zip(places).enumerate() {
            let Some(profile) = self.config.get(owner) else { continue };
            let at = vec2(place.left as f32, place.top as f32) * scale;
            let size = vec2(place.width as f32, place.height as f32) * scale;
            let end = Rect::from_min_size(rect.min + at, size).shrink(1.5);
            let start = Rect::from_center_size(rect.center() + vec2(9.0, 6.0) * (i as f32 - 1.0), rect.size() * 0.5);
            let now = Rect::from_min_max(start.min.lerp(end.min, arrived), start.max.lerp(end.max, arrived));
            let color = hex(&profile.color);
            ui.painter().rect(now, 3, p.panel.lerp_to_gamma(color, 0.22), Stroke::new(1.0, color), StrokeKind::Inside);
            ui.painter().text(now.center(), Align2::CENTER_CENTER, self.config.badge(profile), super::theme::sign(13.0), p.text);
        }
    }

    pub(super) fn put_side_by_side(&mut self) {
        let Some(screen) = self.hwnd.and_then(win::work_area) else { return };
        let together = self.windows_together();
        let windows: Vec<isize> = together.iter().map(|(_, hwnd)| *hwnd).collect();
        // A window placed before keeps the place it had before that.
        self.windows.former.retain(|(hwnd, _)| windows.contains(hwnd));
        for hwnd in &windows {
            if !self.windows.former.iter().any(|(known, _)| known == hwnd)
                && let Some(place) = win::place_of(*hwnd)
            {
                self.windows.former.push((*hwnd, place));
            }
        }
        let in_tray: Vec<Profile> = together
            .iter()
            .filter(|(_, hwnd)| self.windows.seen.in_tray.contains(hwnd))
            .filter_map(|(id, _)| self.config.get(id).cloned())
            .collect();
        thread::spawn(move || {
            // Claude itself has to bring these back, or it goes on taking them for hidden.
            for profile in &in_tray {
                let _ = claude::open(profile);
            }
            for (hwnd, area) in windows.iter().zip(layout(windows.len(), screen)) {
                for _ in 0..80 {
                    if win::is_shown(*hwnd) {
                        break;
                    }
                    thread::sleep(Duration::from_millis(100));
                }
                if win::is_shown(*hwnd) {
                    win::fit(*hwnd, area);
                }
            }
            windows.iter().for_each(|hwnd| win::wake(*hwnd));
        });
    }

    pub(super) fn put_windows_back(&mut self) {
        let former = std::mem::take(&mut self.windows.former);
        thread::spawn(move || {
            // One closed to the tray in the meantime stays there.
            for (hwnd, place) in former.iter().filter(|(hwnd, _)| win::is_shown(*hwnd)) {
                win::put_back(*hwnd, place);
            }
        });
    }

    /// Rows of a profile's menu. Returns whether one was pressed.
    pub(super) fn window_rows(&mut self, ui: &mut Ui, profile: &Profile) -> bool {
        let p = palette(ui);
        let id = profile.id.as_str();
        ui.separator();
        let mut is_done = false;
        if self.is_running(id) && menu_row(ui, icons::CLOSE, close_label()).clicked() {
            self.close_claude(id);
            is_done = true;
        }
        let mut opens = self.config.opens_on_start(id);
        if switch(ui, &mut opens, tr("Open with Perron", "Открывать вместе с Perron")) {
            self.config.set_open_on_start(id, opens);
            self.save();
        }
        if self.config.profiles.len() > 1 {
            let mut is_out = self.config.is_left_out(id);
            if switch(ui, &mut is_out, tr("Don’t open with the others", "Не открывать вместе с остальными")) {
                self.config.set_left_out(id, is_out);
                self.save();
            }
        }
        if let Some(memory) = self.windows.seen.memory.get(id) {
            menu_note(ui, memory_text(*memory), p.dim);
        }
        ui.separator();
        is_done
    }

    /// Adds what a profile's Claude takes to the tooltip of its row.
    pub(super) fn with_memory(&self, row: Response, profile: &Profile) -> Response {
        match self.windows.seen.memory.get(&profile.id) {
            Some(memory) => row.on_hover_text(memory_text(*memory)),
            None => row,
        }
    }

    /// Opens the profiles that are to open with Perron.
    pub(super) fn open_at_start(&mut self) {
        let config = &self.config;
        self.queue = config.profiles.iter().map(|p| p.id.clone()).filter(|id| config.opens_on_start(id)).collect();
    }

    /// Called on every frame, hidden or not.
    pub(super) fn windows_tick(&mut self, ctx: &egui::Context) {
        if self.windows.news.is_none()
            && let Some(own) = self.hwnd
        {
            self.windows.news = Some(watch(ctx.clone(), self.watcher.config.clone(), own));
        }
        while let Some(seen) = self.windows.news.as_ref().and_then(|news| news.try_recv().ok()) {
            self.windows.seen = seen;
        }
        let Some(leaving) = &mut self.windows.leaving else { return };
        let process = match &leaving.step {
            Step::Asked => return,
            Step::Waiting(process, _) | Step::Stuck(process) => process.clone(),
        };
        if process.has_ended() {
            let id = std::mem::take(&mut leaving.id);
            self.windows.leaving = None;
            self.has_quit(&id);
            return;
        }
        if let Step::Waiting(_, since) = leaving.step
            && since.elapsed() > PATIENCE
        {
            leaving.step = Step::Stuck(process);
        }
        ctx.request_repaint_after(Duration::from_millis(250));
    }

    fn has_quit(&mut self, id: &str) {
        // The next look at the windows would tell the same a moment later.
        if let Some(status) = self.now.statuses.get_mut(id) {
            status.is_running = false;
        }
        self.windows.seen.windows.retain(|(owner, _)| owner != id);
        self.windows.seen.memory.remove(id);
        if let Some(name) = self.config.get(id).map(|p| p.name.clone()) {
            let _ = self.watcher.poke.send(!self.is_hidden);
            self.say(t!("“{name}” is closed", "«{name}» закрыт"), false);
        }
    }

    /// Closes a profile's Claude for good. The cross of its window would only hide it in the tray, and
    /// the next “Side by side” would bring it back. Asks first only if that would stop some work.
    pub(super) fn close_claude(&mut self, id: &str) {
        let Some(profile) = self.config.get(id) else { return };
        let is_at_work = self.at_work(profile).is_some();
        let leaving = Leaving { id: id.to_owned(), step: Step::Asked };
        if is_at_work { self.windows.leaving = Some(leaving) } else { self.quit_claude(leaving) }
    }

    fn quit_claude(&mut self, mut leaving: Leaving) {
        let Some(profile) = self.config.get(&leaving.id) else { return };
        let name = profile.name.clone();
        let Some(process) = win::pid_for_data_dir(&profile.data_path()).and_then(Process::open).map(Arc::new) else {
            return self.say(t!("“{name}” is not running", "«{name}» уже не запущен"), false);
        };
        let asked = process.clone();
        // Only whether it ends matters, and `windows_tick` sees that.
        thread::spawn(move || drop(asked.ask_to_quit()));
        leaving.step = Step::Waiting(process, Instant::now());
        self.windows.leaving = Some(leaving);
        self.say(t!("Closing “{name}”…", "«{name}» закрывается…"), false);
    }

    /// Asks before a Claude at work is closed, and when one doesn't close.
    pub(super) fn show_leaving(&mut self, ctx: &egui::Context) {
        if !self.windows.is_asking() {
            return;
        }
        let Some(leaving) = self.windows.leaving.take() else { return };
        let Some(name) = self.config.get(&leaving.id).map(|p| p.name.clone()) else { return };
        let is_stuck = matches!(leaving.step, Step::Stuck(_));
        let title = if is_stuck {
            t!("“{name}” has not closed yet", "«{name}» ещё не закрылся")
        } else {
            t!("Close “{name}”?", "Закрыть «{name}»?")
        };
        let about = if is_stuck {
            tr(
                "It may be waiting for an answer in its window. Ending it now loses what it has not saved.",
                "Возможно, он ждёт ответа в своём окне. Если завершить его сейчас, пропадёт то, что он не сохранил.",
            )
        } else {
            tr(
                "Claude is working in it now, and that work will stop. Its sign-in and history stay.",
                "Сейчас в нём работает Claude, и эта работа остановится. Вход и история останутся.",
            )
        };
        let (accept, cancel) = if is_stuck {
            (tr("End it now", "Завершить сейчас"), tr("Leave it", "Оставить"))
        } else {
            (tr("Close", "Закрыть"), tr("Cancel", "Отмена"))
        };
        let shown = sheet(ctx, "leaving", 380.0, |ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            heading(ui, &title);
            ui.label(RichText::new(about).color(palette(ui).dim));
            ui.add_space(6.0);
            let place = vec2(ui.available_width(), 32.0);
            ui.allocate_ui_with_layout(place, Layout::right_to_left(Align::Center), |ui| {
                (primary(ui, accept).clicked(), button(ui, cancel).clicked())
            })
            .inner
        });
        let is_accepted = shown.inner.0 || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)) && !shown.inner.1;
        match (is_accepted, &leaving.step) {
            (true, Step::Stuck(process)) => {
                let ended = process.end();
                if self.check(ended) {
                    self.windows.leaving = Some(leaving);
                }
            }
            (true, _) => self.quit_claude(leaving),
            _ if shown.inner.1 || shown.should_close => {}
            _ => self.windows.leaving = Some(leaving),
        }
    }

    /// While a folder is dragged over Perron, each profile's row shows that it can take it.
    pub(super) fn drop_target(&mut self, ui: &mut Ui, row: Rect, i: usize, p: &Palette) {
        let (hovered, dropped) = ui.input(|input| {
            let hovered = input.raw.hovered_files.first().and_then(|file| file.path.clone());
            (hovered, input.raw.dropped_files.first().map(|file| file.path().to_owned()))
        });
        let Some(folder) = dropped.as_deref().or(hovered.as_deref()).and_then(folder_of) else { return };
        if self.is_covered() {
            return;
        }
        let is_over = self.drag_point(ui.ctx()).is_some_and(|at| row.contains(at) && ui.clip_rect().contains(at));
        let profile = self.config.profiles[i].clone();
        if dropped.is_some() {
            if is_over {
                self.start_session(&profile, &folder);
            }
            return;
        }
        // Windows sends nothing while the mouse drags a file, so look again soon.
        ui.ctx().request_repaint_after(Duration::from_millis(16));
        let color = hex(&profile.color);
        let place = row.with_min_x(row.left() + 78.0).shrink2(vec2(6.0, 6.0));
        let lit = ui.ctx().animate_value_with_time(ui.scope_id().with(("drop", i)), f32::from(u8::from(is_over)), 0.12);
        ui.painter().rect_filled(place, 8, p.panel.lerp_to_gamma(color, 0.18 * lit));
        dashed_box(ui, place.shrink(1.0), if is_over { color } else { color.gamma_multiply(0.7) }, is_over);
        let left = place.left() + 14.0;
        let name = clip(ui, &profile.name, strong(16.0), p.text, place.width() - 28.0);
        ui.painter().galley(pos2(left, place.center().y - 21.0), name, p.text);
        let about = match folder.file_name() {
            Some(folder) if is_over => {
                let folder = folder.to_string_lossy();
                t!("New session in “{folder}”", "Новая сессия в «{folder}»")
            }
            _ => tr("New session here", "Новая сессия здесь").to_owned(),
        };
        let ink = if is_over { p.text } else { p.dim };
        let about = clip(ui, &about, plain(13.0), ink, place.width() - 28.0);
        ui.painter().galley(pos2(left, place.center().y + 1.0), about, ink);
    }

    fn start_session(&mut self, profile: &Profile, folder: &Path) {
        if !self.check(claude::open_folder(profile, folder)) {
            return;
        }
        if !self.is_running(&profile.id) {
            self.starting.insert(profile.id.clone(), Instant::now());
        }
        let (name, folder) = (&profile.name, folder.file_name().unwrap_or(folder.as_os_str()).to_string_lossy());
        self.say(t!("New session in “{folder}” with “{name}”", "Новая сессия в «{folder}», профиль «{name}»"), false);
    }

    /// Where the mouse is while it drags a file.
    fn drag_point(&self, ctx: &egui::Context) -> Option<Pos2> {
        #[cfg(debug_assertions)]
        if let Some(script) = &self.script {
            return Some(script.pointer());
        }
        let (x, y) = win::pointer_in(self.hwnd?)?;
        Some(pos2(x as f32, y as f32) / ctx.pixels_per_point())
    }
}

/// A dropped file stands for the folder it is in.
fn folder_of(path: &Path) -> Option<PathBuf> {
    if path.is_dir() { Some(path.to_owned()) } else { path.parent().filter(|folder| folder.is_dir()).map(Path::to_owned) }
}

fn memory_text(memory: Memory) -> String {
    let size = size_text(memory.bytes);
    let count = memory.processes;
    let ru = match (count % 10, count % 100) {
        (1, n) if n != 11 => "процесс",
        (2..=4, n) if !(12..=14).contains(&n) => "процесса",
        _ => "процессов",
    };
    let en = if count == 1 { "process" } else { "processes" };
    if crate::lang::is_russian() { format!("Память: {size}, {count} {ru}") } else { format!("Memory: {size}, {count} {en}") }
}

fn size_text(bytes: u64) -> String {
    let mb = bytes as f64 / 1024.0 / 1024.0;
    if mb < 1000.0 {
        let mb = mb.round();
        return t!("{mb} MB", "{mb} МБ");
    }
    let gb = format!("{:.1}", mb / 1024.0);
    let ru = gb.replace('.', ",");
    if crate::lang::is_russian() { format!("{ru} ГБ") } else { format!("{gb} GB") }
}

fn icon_button(ui: &mut Ui, glyph: &str, name: &str) -> Response {
    let p = palette(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), name));
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 7, p.hover);
    }
    focus_ring(ui, rect, &response, &p);
    let color = if response.hovered() { p.text } else { p.dim };
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, glyph, icon(16.0), color);
    response
}

/// A dashed outline with round corners; `is_solid` closes the gaps.
fn dashed_box(ui: &Ui, rect: Rect, color: Color32, is_solid: bool) {
    let stroke = Stroke::new(1.5, color);
    if is_solid {
        ui.painter().rect_stroke(rect, 8, stroke, StrokeKind::Middle);
        return;
    }
    let mut outline = Vec::new();
    egui::epaint::tessellator::path::rounded_rectangle(&mut outline, egui::epaint::RoundedRect::new(rect, 8.0));
    outline.extend(outline.first().copied());
    ui.painter().extend(Shape::dashed_line(&outline, stroke, 5.0, 4.0));
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Area = Area { left: -1920, top: 40, width: 1919, height: 1041 };

    fn size(area: Area) -> i64 {
        i64::from(area.width) * i64::from(area.height)
    }

    fn overlap(a: Area, b: Area) -> bool {
        a.left < b.left + b.width && b.left < a.left + a.width && a.top < b.top + b.height && b.top < a.top + a.height
    }

    #[test]
    fn windows_fill_the_screen_and_never_overlap() {
        let tall = Area { width: SCREEN.height, height: SCREEN.width, ..SCREEN };
        let wide = Area { width: 3440, height: 1400, ..SCREEN };
        for screen in [SCREEN, tall, wide] {
            for count in 1..=12 {
                let places = layout(count, screen);
                assert_eq!(places.len(), count);
                assert_eq!(places.iter().map(|p| size(*p)).sum::<i64>(), size(screen), "{count} on {screen:?}");
                for (i, a) in places.iter().enumerate() {
                    assert!(places[i + 1..].iter().all(|b| !overlap(*a, *b)), "{count} on {screen:?}");
                }
            }
        }
        assert!(layout(0, SCREEN).is_empty());
    }

    #[test]
    fn three_windows_are_thirds_only_on_a_wide_screen() {
        let screen = Area { left: 0, top: 0, width: 1800, height: 1000 };
        let cell = |left, top, width, height| Area { left, top, width, height };
        assert_eq!(layout(3, screen), [cell(0, 0, 900, 1000), cell(900, 0, 900, 500), cell(900, 500, 900, 500)]);
        let wide = Area { width: 2400, ..screen };
        assert_eq!(layout(3, wide), [cell(0, 0, 800, 1000), cell(800, 0, 800, 1000), cell(1600, 0, 800, 1000)]);
    }

    #[test]
    fn a_grid_reads_along_its_rows_and_a_tall_screen_stacks() {
        let screen = Area { left: 0, top: 0, width: 1600, height: 900 };
        let corners: Vec<(i32, i32)> = layout(4, screen).iter().map(|a| (a.left, a.top)).collect();
        assert_eq!(corners, [(0, 0), (800, 0), (0, 450), (800, 450)]);
        let tall = Area { width: 900, height: 1600, ..screen };
        let halves: Vec<i32> = layout(2, tall).iter().map(|a| a.top).collect();
        assert_eq!(halves, [0, 800]);
    }

    #[test]
    fn memory_is_said_in_round_numbers() {
        assert_eq!(memory_text(Memory { bytes: 1_503_238_554, processes: 9 }), "Memory: 1.4 GB, 9 processes");
        assert_eq!(memory_text(Memory { bytes: 209_715_200, processes: 1 }), "Memory: 200 MB, 1 process");
    }
}
