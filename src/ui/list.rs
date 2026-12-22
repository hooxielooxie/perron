//! Recent sessions of every window, by day or by folder, and the search through them.

use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use chrono::{DateTime, Datelike, Local, TimeZone};
use eframe::egui::text::{LayoutJob, TextFormat, TextWrapping};
use eframe::egui::{
    self, Align, Color32, EventFilter, Key, Layout, Modifiers, Pos2, Rect, RichText, Role, Sense, Stroke, StrokeKind, Ui, Vec2,
    WidgetInfo, pos2, vec2,
};

use super::theme::{Palette, hex, icon, palette, plain, strong};
use super::widgets::{
    clickable, clip, focus_ring, glow, heading, icons, menu_note, menu_profile, menu_row, small_bullet,
};
use super::{App, ago, motion};
use crate::claude;
use crate::config::Grouping;
use crate::lang::{is_russian, tr};
use crate::live::Activity;
use crate::sessions::{self, Hit, Session};
use crate::t;

const ROW: f32 = 36.0;
const FOUND_ROW: f32 = 54.0;
/// Letters it takes before the conversations are searched too.
const ENOUGH_LETTERS: usize = 3;
/// The search through the conversations stops at this many: nobody reads through more.
const MOST_FOUND: usize = 50;

enum Row {
    Heading(String),
    Session(Session),
    /// The words are in the conversation itself.
    Found(Session, Hit),
    Note(&'static str),
}

impl Row {
    fn height(&self) -> f32 {
        if let Self::Found(..) = self { FOUND_ROW } else { ROW }
    }

    fn session(&self) -> Option<&Session> {
        match self {
            Self::Session(session) | Self::Found(session, _) => Some(session),
            Self::Heading(_) | Self::Note(_) => None,
        }
    }
}

struct Question {
    /// Comes back with every answer, so that late ones to an earlier question are told apart.
    number: u64,
    words: Vec<String>,
    sessions: Vec<Session>,
}

/// Looks through the conversations on a thread of its own, one question at a time.
#[derive(Default)]
pub(super) struct Finder {
    /// The thread's two ends, once something was asked.
    worker: Option<Worker>,
    number: u64,
    /// The words and the profile asked about last.
    asked: (Vec<String>, Option<String>),
    hits: Vec<(Session, Hit)>,
    is_busy: bool,
    /// The row or field that gets the keyboard back after a sheet has closed.
    pub(super) return_to: Option<egui::Id>,
}

impl Finder {
    /// Asks anew if the question has changed; an empty one stops the search.
    fn ask(&mut self, ctx: &egui::Context, words: Vec<String>, only: Option<&str>, sessions: impl Iterator<Item = Session>) {
        if let Some((_, answers)) = &self.worker {
            for (_, hit) in answers.try_iter().filter(|(number, _)| *number == self.number) {
                match hit {
                    Some(hit) => self.hits.push(hit),
                    None => self.is_busy = false,
                }
            }
        }
        let asked = (words, only.map(str::to_owned));
        if asked == self.asked {
            return;
        }
        self.asked = asked;
        self.number += 1;
        self.hits.clear();
        self.is_busy = !self.asked.0.is_empty();
        if self.worker.is_none() && !self.is_busy {
            return;
        }
        let (questions, _) = self.worker.get_or_insert_with(|| start_worker(ctx.clone()));
        let sessions = if self.is_busy { sessions.collect() } else { Vec::new() };
        let _ = questions.send(Question { number: self.number, words: self.asked.0.clone(), sessions });
    }
}

impl Finder {
    /// Drops a search that is still under way; the list asks again when it is next drawn.
    pub(super) fn stop(&mut self) {
        if let Some((questions, _)) = self.worker.as_ref().filter(|_| self.is_busy) {
            self.number += 1;
            self.asked = Default::default();
            self.hits.clear();
            self.is_busy = false;
            let _ = questions.send(Question { number: self.number, words: Vec::new(), sessions: Vec::new() });
        }
    }
}

type Worker = (Sender<Question>, Receiver<(u64, Option<(Session, Hit)>)>);

fn start_worker(ctx: egui::Context) -> Worker {
    let (ask, asked) = channel::<Question>();
    let (answer, answers) = channel();
    thread::spawn(move || {
        let mut texts = sessions::Texts::default();
        let mut next = asked.recv().ok();
        while let Some(mut question) = next.take() {
            // Someone still typing asks again within a moment.
            loop {
                match asked.recv_timeout(Duration::from_millis(180)) {
                    Ok(newer) => question = newer,
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
            let paths = if question.sessions.is_empty() { Default::default() } else { sessions::transcripts() };
            let mut found = 0;
            for session in question.sessions {
                next = asked.try_recv().ok();
                if next.is_some() || found == MOST_FOUND {
                    break;
                }
                let began = Instant::now();
                let path = session.transcript_id.as_ref().and_then(|id| paths.get(id));
                if let Some(hit) = path.and_then(|path| texts.search(path, &question.words)) {
                    found += 1;
                    let _ = answer.send((question.number, Some((session, hit))));
                    ctx.request_repaint();
                }
                // Leaves the disk and the processor to others about a third of the time.
                thread::sleep(began.elapsed() / 2);
            }
            if next.is_none() {
                let _ = answer.send((question.number, None));
                ctx.request_repaint();
                next = asked.recv().ok();
            }
        }
    });
    (ask, answers)
}

fn day(at: DateTime<Local>, now: DateTime<Local>) -> &'static str {
    match (now.date_naive() - at.date_naive()).num_days() {
        ..=0 => tr("Today", "Сегодня"),
        1 => tr("Yesterday", "Вчера"),
        2..7 => tr("Last 7 days", "Последние 7 дней"),
        _ => tr("Earlier", "Раньше"),
    }
}

fn date(at: DateTime<Local>) -> String {
    const MONTHS: [&str; 12] =
        ["янв", "фев", "мар", "апр", "мая", "июн", "июл", "авг", "сен", "окт", "ноя", "дек"];
    if is_russian() { format!("{} {}", at.day(), MONTHS[at.month0() as usize]) } else { at.format("%b %-d").to_string() }
}

/// A day and an hour, as short as it stays clear.
pub(super) fn moment(at: DateTime<Local>, now: DateTime<Local>) -> String {
    let hour = at.format("%H:%M");
    match (now.date_naive() - at.date_naive()).num_days() {
        ..=0 => t!("Today, {hour}", "Сегодня, {hour}"),
        1 => t!("Yesterday, {hour}", "Вчера, {hour}"),
        _ => format!("{}, {hour}", date(at)),
    }
}

/// The heading already says today or yesterday, so only what it leaves out.
fn clock(at: DateTime<Local>, now: DateTime<Local>) -> String {
    match (now.date_naive() - at.date_naive()).num_days() {
        ..=0 if (now - at).num_minutes() < 60 => ago(at),
        ..=1 => at.format("%H:%M").to_string(),
        _ => date(at),
    }
}

/// Puts the pinned sessions first and the rest under their days or folders.
fn arrange(sessions: Vec<Session>, pinned: &[String], by: Grouping, now: DateTime<Local>) -> Vec<Row> {
    let mut rows = Vec::with_capacity(sessions.len() + 5);
    let (top, rest): (Vec<Session>, Vec<Session>) = sessions.into_iter().partition(|s| pinned.contains(&s.id));
    if !top.is_empty() {
        rows.push(Row::Heading(tr("Pinned", "Закреплённые").into()));
        rows.extend(top.into_iter().map(Row::Session));
    }
    if by == Grouping::Folder {
        // The folder worked in last comes first: the sessions come in that order.
        let mut folders: Vec<(PathBuf, Vec<Session>)> = Vec::new();
        for session in rest {
            match folders.iter_mut().find(|(folder, _)| *folder == session.folder) {
                Some((_, sessions)) => sessions.push(session),
                None => folders.push((session.folder.clone(), vec![session])),
            }
        }
        for (folder, sessions) in folders {
            rows.push(Row::Heading(folder_name(&folder)));
            rows.extend(sessions.into_iter().map(Row::Session));
        }
        return rows;
    }
    let mut last = "";
    for session in rest {
        let name = Local.timestamp_millis_opt(session.last_active).single().map_or(tr("Earlier", "Раньше"), |at| day(at, now));
        if name != last {
            rows.push(Row::Heading(name.into()));
            last = name;
        }
        rows.push(Row::Session(session));
    }
    rows
}

fn folder_name(folder: &Path) -> String {
    let name = folder.file_name().unwrap_or(folder.as_os_str()).to_string_lossy();
    if name.is_empty() { tr("No folder", "Без папки").into() } else { name.into_owned() }
}

impl App {
    pub(super) fn session_list(&mut self, ui: &mut Ui) {
        let p = palette(ui);
        // The day headings bring their own space.
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.horizontal(|ui| {
            heading(ui, tr("Recent sessions", "Недавние сессии"));
            self.profile_filter(ui, &p);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.search(ui, &p);
                ui.add_space(6.0);
                if grouping(ui, &mut self.config.sessions_by, &p) {
                    self.save();
                }
            });
        });
        let only = self.only.as_deref();
        let fits = |s: &&Session| (only.is_none() || s.profile.as_deref() == only) && sessions::matches(s, &self.query);
        let hits: Vec<Session> = self.now.sessions.iter().filter(fits).take(300).cloned().collect();
        let words = sessions::words(&self.query);
        let is_deep = self.query.trim().chars().count() >= ENOUGH_LETTERS;
        let of_profile = self.now.sessions.iter().filter(|s| only.is_none() || s.profile.as_deref() == only).cloned();
        self.finder.ask(ui.ctx(), if is_deep { words } else { Vec::new() }, only, of_profile);
        if hits.is_empty() && !is_deep {
            let text = match (self.is_loaded, self.query.is_empty(), only) {
                (false, ..) => tr("Collecting the list…", "Собираю список…"),
                (_, true, None) => {
                    tr("Claude Code sessions from every window appear here", "Здесь появятся сессии Claude Code из всех окон")
                }
                (_, true, Some(_)) => tr("This profile has no sessions yet", "У этого профиля пока нет сессий"),
                (_, false, _) => tr("Nothing found", "Ничего не нашлось"),
            };
            ui.add_space(12.0);
            ui.label(RichText::new(text).color(p.dim));
            return;
        }
        let mut rows = arrange(hits, &self.config.pinned, self.config.sessions_by, Local::now());
        if is_deep {
            self.add_found(&mut rows);
        }
        self.rows(ui, &rows, &p);
    }

    /// Adds the sessions whose conversations have the words, unless they are listed already.
    fn add_found(&self, rows: &mut Vec<Row>) {
        let is_new = |session: &Session| !rows.iter().filter_map(Row::session).any(|s| s.id == session.id && s.profile == session.profile);
        let found: Vec<Row> = self.finder.hits.iter().filter(|(s, _)| is_new(s)).map(|(s, hit)| Row::Found(s.clone(), hit.clone())).collect();
        let note = match (self.finder.is_busy, rows.is_empty() && found.is_empty()) {
            (true, _) => Some(tr("Looking through the conversations…", "Ищу в разговорах…")),
            (false, true) => Some(tr(
                "Nothing found, neither in the titles nor in the conversations",
                "Ничего не нашлось ни в названиях, ни в разговорах",
            )),
            (false, false) => None,
        };
        if !found.is_empty() || self.finder.is_busy {
            rows.push(Row::Heading(tr("In conversations", "В разговорах").into()));
        }
        rows.extend(found);
        rows.extend(note.map(Row::Note));
    }

    fn rows(&mut self, ui: &mut Ui, rows: &[Row], p: &Palette) {
        // While the sheet is still going, nothing under it can hold the focus.
        if !self.is_covered() && ui.memory(|memory| memory.top_modal_layer().is_none()) && let Some(id) = self.finder.return_to.take() {
            ui.memory_mut(|memory| memory.request_focus(id));
        }
        let moved_to = self.row_keys(ui, rows);
        let total: f32 = rows.iter().map(Row::height).sum();
        egui::ScrollArea::vertical().auto_shrink(false).show_viewport(ui, |ui, view| {
            let (list, _) = ui.allocate_exact_size(vec2(ui.available_width(), total), Sense::hover());
            let mut top = 0.0;
            for (i, row) in rows.iter().enumerate() {
                let rect = Rect::from_min_size(list.min + vec2(0.0, top), vec2(list.width(), row.height()));
                top += row.height();
                if moved_to == Some(i) {
                    // Shows the heading above the first row of a group as well.
                    let margin = if i > 0 && rows[i - 1].session().is_none() { ROW } else { 0.0 };
                    ui.scroll_to_rect(Rect::from_min_max(rect.min - vec2(0.0, margin), rect.max), None);
                }
                let is_near = top >= view.top() && top - row.height() <= view.bottom();
                if !is_near && moved_to != Some(i) {
                    continue;
                }
                ui.scope(|ui| {
                    // The first screenful comes in from the top down, once.
                    if self.is_loaded && i < 12 {
                        ui.set_opacity(motion::appear(ui.ctx(), egui::Id::unique(("row", i)), 0.14 + 0.02 * i as f32));
                    }
                    match row {
                        Row::Heading(name) => {
                            heading_row(ui, rect, name, p);
                            name_line(ui, rect, i, name);
                        }
                        Row::Note(text) => {
                            ui.painter().text(rect.left_center() + vec2(10.0, 0.0), egui::Align2::LEFT_CENTER, text, plain(13.0), p.dim);
                            name_line(ui, rect, i, text);
                        }
                        Row::Session(session) => self.session_row(ui, rect, session, None, p),
                        Row::Found(session, hit) => self.session_row(ui, rect, session, Some(hit), p),
                    }
                });
            }
        });
    }

    /// Up and Down go from row to row, Space reads the one in focus. Returns the row the focus has
    /// moved to.
    fn row_keys(&mut self, ui: &mut Ui, rows: &[Row]) -> Option<usize> {
        if self.is_menu_open || self.is_covered() {
            return None;
        }
        let focused = ui.memory(|memory| memory.focused())?;
        let is_searching = focused == search_field();
        let now = rows.iter().position(|row| row.session().is_some_and(|s| row_id(s) == focused));
        if now.is_none() && !is_searching {
            return None;
        }
        let pressed = |key| ui.input_mut(|input| input.consume_key(Modifiers::NONE, key));
        if let Some(row) = now {
            // Otherwise the arrows would also move the focus by themselves.
            let filter = EventFilter { vertical_arrows: true, ..EventFilter::default() };
            ui.memory_mut(|memory| memory.set_focus_lock_filter(focused, filter));
            if pressed(Key::Space) {
                match &rows[row] {
                    Row::Found(session, hit) => self.read_hit(session, hit),
                    row => row.session().into_iter().for_each(|session| self.open_reader(session)),
                }
                return None;
            }
        }
        let is_row = |i: &usize| rows[*i].session().is_some();
        let next = if pressed(Key::ArrowDown) {
            (now.map_or(0, |i| i + 1)..rows.len()).find(is_row)?
        } else if now.is_some() && pressed(Key::ArrowUp) {
            let above = (0..now.unwrap_or(0)).rev().find(is_row);
            if above.is_none() {
                ui.memory_mut(|memory| memory.request_focus(search_field()));
            }
            above?
        } else {
            return None;
        };
        let id = row_id(rows[next].session()?);
        ui.memory_mut(|memory| memory.request_focus(id));
        Some(next)
    }

    fn read_hit(&mut self, session: &Session, hit: &Hit) {
        self.open_reader_at(session, Some((hit.offset, sessions::words(&self.query))));
    }

    fn search(&mut self, ui: &mut Ui, p: &Palette) {
        // The choice between days and folders stands to the left of it.
        let width = (ui.available_width() - 144.0).clamp(110.0, 230.0);
        let glass = RichText::new(icons::SEARCH).font(icon(13.0)).color(p.dim);
        let is_empty = self.query.is_empty();
        let field = egui::TextEdit::singleline(&mut self.query)
            .prefix(glass)
            .id(search_field())
            .hint_text(tr("Titles and conversations", "Названия и разговоры"))
            .margin(egui::Margin { left: 10, right: if is_empty { 10 } else { 30 }, top: 7, bottom: 7 })
            .desired_width(width);
        let field = ui.add(field).rect;
        if is_empty {
            return;
        }
        let corner = Rect::from_center_size(pos2(field.right() - 16.0, field.center().y), vec2(24.0, 24.0));
        let clear = tr("Clear the search", "Очистить поиск");
        let response = clickable(ui.interact(corner, ui.scope_id().with("clear"), Sense::click()), clear).on_hover_text(clear);
        focus_ring(ui, corner, &response, p);
        let ink = if response.hovered() { p.text } else { p.dim };
        ui.painter().text(corner.center(), egui::Align2::CENTER_CENTER, icons::CLOSE, icon(10.0), ink);
        if response.clicked() {
            self.query.clear();
            ui.memory_mut(|memory| memory.request_focus(search_field()));
        }
    }

    /// One session. With a `hit` it also shows the line with the words, and a click reads there.
    fn session_row(&mut self, ui: &mut Ui, rect: Rect, session: &Session, hit: Option<&Hit>, p: &Palette) {
        let Some(profile) = session.profile.as_deref().and_then(|id| self.config.get(id)).cloned() else { return };
        let response = ui.interact(rect, row_id(session), Sense::click());
        let (name, folder) = (&profile.name, session.folder.display());
        let activity = self.now.live.get(&session.id).copied();
        let state = match activity {
            Some(Activity::Working) => tr("Claude is working here now\n", "Claude сейчас работает здесь\n"),
            Some(Activity::YourTurn) => tr("Claude has answered\n", "Claude ответил\n"),
            None => "",
        };
        let hint = if hit.is_some() {
            t!("Read here\n{folder}\nRight-click for more", "Прочитать здесь\n{folder}\nПравая кнопка мыши: другие действия")
        } else {
            t!(
                "{state}Open in “{name}”\n{folder}\nSpace reads it here, right-click for more",
                "{state}Открыть в «{name}»\n{folder}\nПробел: прочитать здесь, правая кнопка мыши: другие действия"
            )
        };
        let response = clickable(response, &session.title).on_hover_text(hint);
        response.context_menu(|ui| self.session_menu(ui, session));
        let lit = if response.context_menu_opened() { 1.0 } else { glow(ui, &response) };
        ui.painter().rect_filled(rect, 8, p.hover.gamma_multiply(lit));
        focus_ring(ui, rect, &response, p);

        let middle = if hit.is_some() { rect.top() + 18.0 } else { rect.center().y };
        let badge = self.config.badge(&profile);
        let (bullet, color) = (pos2(rect.left() + 20.0, middle), hex(&profile.color));
        small_bullet(ui.painter(), bullet, &badge, color, p);
        if activity == Some(Activity::Working) {
            working_ring(ui, bullet, color);
        }
        let folder_x = rect.right() - (rect.width() * 0.33).min(260.0);
        let title_x = rect.left() + 40.0;
        let title = clip(ui, &session.title, plain(14.0), p.text, folder_x - title_x - 20.0);
        ui.painter().galley(pos2(title_x, middle - title.size().y / 2.0), title, p.text);
        let when = Local.timestamp_millis_opt(session.last_active).single();
        // Under the name of a folder, or among the found, nothing else says which day it was.
        let is_by_day = self.config.sessions_by == Grouping::Day && hit.is_none();
        let (when, ink) = match activity {
            Some(Activity::Working) => (tr("working", "работает").to_owned(), p.text),
            _ => (when.map(|at| if is_by_day { clock(at, Local::now()) } else { ago(at) }).unwrap_or_default(), p.dim),
        };
        let when = clip(ui, &when, plain(12.5), ink, 100.0);
        let when_x = rect.right() - 12.0 - when.size().x;
        if activity == Some(Activity::YourTurn) {
            ui.painter().circle_filled(pos2(when_x - 9.0, middle + 0.5), 3.0, color);
        }
        let is_under_folder = self.config.sessions_by == Grouping::Folder && hit.is_none() && !self.config.pinned.contains(&session.id);
        let folder = if is_under_folder { String::new() } else { folder_name(&session.folder) };
        let folder = clip(ui, &folder, plain(12.5), p.dim, when_x.min(rect.right() - 80.0) - folder_x - 20.0);
        ui.painter().galley(pos2(folder_x, middle - folder.size().y / 2.0), folder, p.dim);
        ui.painter().galley(pos2(when_x, middle - when.size().y / 2.0), when, ink);

        if let Some(hit) = hit {
            let line = marked_line(&hit.context, &self.finder.asked.0, rect.right() - 12.0 - title_x, p);
            ui.painter().galley(pos2(title_x, rect.top() + 28.0), ui.painter().layout_job(line), p.dim);
        }
        if !response.clicked() || self.is_menu_open || self.is_covered() {
            return;
        }
        match hit {
            Some(hit) => self.read_hit(session, hit),
            None => self.open_session(session),
        }
    }

    pub(super) fn open_session(&mut self, session: &Session) {
        let Some(profile) = session.profile.as_deref().and_then(|id| self.config.get(id)).cloned() else { return };
        // Claude Desktop's own address of a Claude Code session.
        let link = format!("claude://claude.ai/epitaxy/{}", session.id);
        self.check_opened(&profile, claude::go_to(&profile, &link));
    }

    /// One badge per profile; pressing it leaves only that profile's sessions, pressing it again
    /// brings back all.
    fn profile_filter(&mut self, ui: &mut Ui, p: &Palette) {
        if self.config.profiles.len() < 2 {
            return;
        }
        ui.add_space(6.0);
        ui.spacing_mut().item_spacing.x = 2.0;
        for profile in &self.config.profiles {
            let (rect, response) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
            let name = &profile.name;
            let is_only = self.only.as_ref() == Some(&profile.id);
            let hint = if is_only {
                tr("Show all sessions", "Показать все сессии").to_owned()
            } else {
                t!("Only sessions of “{name}”", "Только сессии «{name}»")
            };
            let response = clickable(response, &hint).on_hover_text(&hint);
            let color = hex(&profile.color);
            // Beside a chosen profile the others step back.
            let shown = if self.only.is_none() || is_only { color } else { p.board.lerp_to_gamma(color, 0.35) };
            small_bullet(ui.painter(), rect.center(), &self.config.badge(profile), shown, p);
            if is_only || response.hovered() || response.has_focus() {
                ui.painter().circle_stroke(rect.center(), 11.5, egui::Stroke::new(1.5, color));
            }
            if response.clicked() {
                self.only = (!is_only).then(|| profile.id.clone());
            }
        }
    }

    fn session_menu(&mut self, ui: &mut Ui, session: &Session) {
        let p = palette(ui);
        ui.set_width(270.0);
        ui.spacing_mut().item_spacing.y = 1.0;
        if menu_row(ui, icons::OPEN, tr("Open", "Открыть")).clicked() {
            self.open_session(session);
        }
        if menu_row(ui, icons::READ, tr("Read here", "Прочитать здесь")).clicked() {
            self.open_reader(session);
        }
        let is_pinned = self.config.pinned.contains(&session.id);
        let (glyph, text) = if is_pinned {
            (icons::UNPIN, tr("Unpin", "Открепить"))
        } else {
            (icons::PIN, tr("Pin to the top", "Закрепить вверху"))
        };
        if menu_row(ui, glyph, text).clicked() {
            self.config.toggle_pin(&session.id);
            self.save();
        }
        // The folder may be gone, or on a drive that isn't there now.
        if !session.folder.is_dir() {
            return;
        }
        if menu_row(ui, icons::FOLDER, tr("Show the folder", "Показать папку")).clicked() {
            self.show_folder(&session.folder);
        }
        let own = session.profile.clone().unwrap_or_default();
        if menu_row(ui, icons::TERMINAL, tr("Terminal in this folder", "Терминал в этой папке")).clicked() {
            self.terminal(&own, &session.folder);
        }
        ui.separator();
        menu_note(ui, tr("New session in this folder", "Новая сессия в этой папке"), p.dim);
        for profile in self.config.profiles.clone() {
            let row = menu_profile(ui, &self.config.badge(&profile), hex(&profile.color), &profile.name);
            if row.clicked() {
                self.check_opened(&profile, claude::open_folder(&profile, &session.folder));
            }
        }
    }
}

pub(super) fn search_field() -> egui::Id {
    egui::Id::unique("search")
}

fn row_id(session: &Session) -> egui::Id {
    egui::Id::unique(("session", &session.profile, &session.id))
}

/// Lets a screen reader say a painted line.
fn name_line(ui: &Ui, rect: Rect, i: usize, text: &str) {
    ui.interact(rect, ui.scope_id().with(("line", i)), Sense::hover()).widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
}

/// By day or by folder. Returns whether the other one was picked.
fn grouping(ui: &mut Ui, by: &mut Grouping, p: &Palette) -> bool {
    let before = *by;
    let options = [(Grouping::Day, tr("Days", "Дни")), (Grouping::Folder, tr("Folders", "Папки"))];
    let widths = [52.0, 66.0];
    let (slot, _) = ui.allocate_exact_size(vec2(widths.iter().sum(), 30.0), Sense::hover());
    ui.painter().rect_filled(slot, 7, p.raised);
    let mut left = slot.left();
    for ((option, text), width) in options.into_iter().zip(widths) {
        let part = Rect::from_min_size(pos2(left, slot.top()), vec2(width, slot.height()));
        left += width;
        let is_chosen = option == before;
        let response = ui.interact(part, ui.scope_id().with(("grouping", text)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, is_chosen, text));
        if is_chosen {
            ui.painter().rect(part.shrink(2.0), 6, p.panel, Stroke::new(1.0, p.rail), StrokeKind::Inside);
        }
        focus_ring(ui, part, &response, p);
        let ink = if is_chosen || response.hovered() { p.text } else { p.dim };
        ui.painter().text(part.center(), egui::Align2::CENTER_CENTER, text, plain(12.5), ink);
        if response.clicked() {
            *by = option;
        }
    }
    *by != before
}

/// One line of a conversation with the searched words brighter than the rest.
fn marked_line(text: &str, words: &[String], width: f32, p: &Palette) -> LayoutJob {
    let mut job = LayoutJob { wrap: TextWrapping::truncate_at_width(width.max(0.0)), ..LayoutJob::default() };
    let mut at = 0;
    for range in sessions::find_words(text, words) {
        job.append(&text[at..range.start], 0.0, TextFormat::simple(plain(12.5), p.dim));
        job.append(&text[range.clone()], 0.0, TextFormat::simple(strong(12.5), p.text));
        at = range.end;
    }
    job.append(&text[at..], 0.0, TextFormat::simple(plain(12.5), p.dim));
    job
}

fn heading_row(ui: &Ui, rect: Rect, name: &str, p: &Palette) {
    let at = pos2(rect.left() + 10.0, rect.bottom() - 13.0);
    ui.painter().text(at, egui::Align2::LEFT_CENTER, name, strong(12.5), p.dim);
}

/// Turns round the badge of a session in which Claude is at work. It rests while another program
/// is in front: nobody needs a moving mark in the corner of the eye.
fn working_ring(ui: &Ui, center: Pos2, color: Color32) {
    let ctx = ui.ctx();
    let is_moving = motion::is_on(ctx) && ctx.input(|input| input.focused);
    let turn = if is_moving { (ctx.input(|input| input.time) / 1.8).fract() as f32 * TAU } else { -FRAC_PI_2 };
    let arc = (0..=20).map(|i| center + 12.0 * Vec2::angled(turn + 1.4 * PI * i as f32 / 20.0)).collect();
    ui.painter().line(arc, Stroke::new(1.5, color));
    if is_moving {
        ctx.request_repaint_after(Duration::from_millis(40));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sessions_stand_under_their_day() {
        let now = Local.with_ymd_and_hms(2026, 12, 22, 10, 0, 0).unwrap();
        let at = |d, h, m| Local.with_ymd_and_hms(2026, 12, d, h, m, 0).unwrap();
        assert_eq!(day(at(22, 0, 5), now), "Today");
        assert_eq!(day(at(21, 23, 59), now), "Yesterday");
        assert_eq!(day(at(16, 9, 0), now), "Last 7 days");
        assert_eq!(day(at(15, 9, 0), now), "Earlier");
        assert_eq!(clock(at(22, 7, 5), now), "07:05");
        assert_eq!(clock(at(21, 23, 59), now), "23:59");
        assert_eq!(clock(at(1, 9, 0), now), "Dec 1");
    }

    fn shown<'a>(rows: &'a [Row]) -> Vec<&'a str> {
        let name = |row: &'a Row| match row {
            Row::Heading(name) => name.as_str(),
            Row::Session(session) | Row::Found(session, _) => session.id.as_str(),
            Row::Note(text) => *text,
        };
        rows.iter().map(name).collect()
    }

    #[test]
    fn pinned_sessions_stay_on_top() {
        let now = Local.with_ymd_and_hms(2026, 12, 22, 10, 0, 0).unwrap();
        let session = |id: &str, days_ago: i64| Session {
            id: id.into(),
            profile: None,
            title: id.into(),
            folder: Default::default(),
            last_active: (now - chrono::Duration::days(days_ago)).timestamp_millis(),
            archived: false,
            transcript_id: None,
            workspace: None,
            is_reachable: true,
        };
        let rows = arrange(vec![session("a", 0), session("b", 1), session("c", 30)], &["c".into()], Grouping::Day, now);
        assert_eq!(shown(&rows), ["Pinned", "c", "Today", "a", "Yesterday", "b"]);
        let in_folder = |id: &str, days_ago: i64, folder: &str| Session { folder: folder.into(), ..session(id, days_ago) };
        let mixed = vec![in_folder("a", 0, "x/one"), in_folder("b", 1, "x/two"), in_folder("c", 9, "x/one")];
        assert_eq!(shown(&arrange(mixed, &[], Grouping::Folder, now)), ["one", "a", "c", "two", "b"]);
    }
}
