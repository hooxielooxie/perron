//! Reads a session without opening its window: the conversation as a quiet page to scroll,
//! search, copy, or go on with under another profile.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, TimeZone};
use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{
    self, Align, Color32, CursorIcon, FontId, Key, Layout, Modifiers, Rect, Response, RichText, Sense, Stroke, Ui, pos2, vec2,
};

use super::markdown::{self, Kind, Piece, Span};
use super::sheet::sheet;
use super::theme::{Palette, hex, icon, palette, plain, strong};
use super::widgets::{clickable, clip, focus_ring, icons, menu_profile, primary, small_bullet};
use super::{App, list, motion};
use crate::lang::tr;
use crate::sessions::{self, Page, Part, Session, Turn};
use crate::{claude, t};

const WIDTH: f32 = 720.0;
/// A long paste shows its beginning until it is opened.
const LONG: usize = 1200;

/// One thing on the page.
struct Block {
    /// Names the block; stays the same when earlier messages join the page.
    key: (u64, usize),
    body: Body,
    /// Its words as search compares them.
    folded: String,
}

enum Body {
    /// Time went by before the next message.
    Time(String),
    Person(String),
    Claude(Vec<Piece>),
    /// What Claude did between two messages: the names of the tools and what each was about.
    Tools(Vec<(String, String)>),
}

/// What the scroll position has to hold on to when the page changes.
enum Anchor {
    End,
    Block((u64, usize)),
    /// The block stays this far above the top edge while others appear over it.
    Keep((u64, usize), f32),
}

enum News {
    Page(PathBuf, std::io::Result<Page>),
    Missing,
    /// These words stand nowhere before the part on the page.
    Absent(String),
    Copied(std::io::Result<String>),
    Saved(std::io::Result<()>),
}

pub(super) struct Reader {
    session: Session,
    path: Option<PathBuf>,
    turns: Vec<Turn>,
    blocks: Vec<Block>,
    /// Where the part on the page starts in the transcript; 0 when it is all here.
    from: u64,
    is_loading: bool,
    problem: Option<String>,
    news: (Sender<News>, Receiver<News>),
    heights: HashMap<(u64, usize), f32>,
    width: f32,
    opened: HashSet<(u64, usize)>,
    anchor: Option<Anchor>,
    /// Where the next pass scrolls to.
    scroll_to: Option<f32>,
    /// How far the first message stood above the top edge when last drawn.
    above: f32,
    find: Find,
    /// What had the keyboard when the reader opened, and gets it back.
    return_to: Option<egui::Id>,
    /// The code block that was just copied.
    copied: Option<(egui::Id, Instant)>,
}

#[derive(Default)]
struct Find {
    is_open: bool,
    text: String,
    /// Words to mark while the field is closed, from the search that led here.
    words: Vec<String>,
    /// The found block shown now.
    current: usize,
    /// What is known not to stand before the part on the page.
    absent: Option<String>,
}

/// What was pressed this frame.
enum Act {
    Open,
    Continue(String),
    Copy,
    Save,
}

impl Reader {
    fn new(ctx: &egui::Context, session: &Session, place: Option<(u64, Vec<String>)>) -> Self {
        let (reach, words) = place.map_or((None, Vec::new()), |(at, words)| (Some(at), words));
        let reader = Self {
            session: session.clone(),
            path: None,
            turns: Vec::new(),
            blocks: Vec::new(),
            from: 0,
            is_loading: true,
            problem: None,
            news: channel(),
            heights: HashMap::new(),
            width: 0.0,
            opened: HashSet::new(),
            anchor: Some(reach.map_or(Anchor::End, |at| Anchor::Block((at, 0)))),
            scroll_to: None,
            above: 0.0,
            find: Find { words, ..Find::default() },
            return_to: ctx.memory(|memory| memory.focused()),
            copied: None,
        };
        let id = session.transcript_id.clone();
        reader.in_background(ctx, move || match id.and_then(|id| sessions::transcript_path(&id)) {
            Some(path) => {
                let page = sessions::read_page(&path, None, reach);
                News::Page(path, page)
            }
            None => News::Missing,
        });
        reader
    }

    fn in_background(&self, ctx: &egui::Context, work: impl FnOnce() -> News + Send + 'static) {
        let (tx, ctx) = (self.news.0.clone(), ctx.clone());
        thread::spawn(move || {
            let _ = tx.send(work());
            ctx.request_repaint();
        });
    }

    fn load_earlier(&mut self, ctx: &egui::Context) {
        let Some(path) = self.path.clone() else { return };
        self.is_loading = true;
        let end = self.from;
        self.in_background(ctx, move || {
            let page = sessions::read_page(&path, Some(end), None);
            News::Page(path, page)
        });
    }

    /// Finds where the phrase last stands before the part on the page, and only then shows what lies
    /// between: a long conversation is not laid out in vain.
    fn look_back(&mut self, ctx: &egui::Context, phrase: String) {
        let Some(path) = self.path.clone() else { return };
        self.is_loading = true;
        let end = self.from;
        self.in_background(ctx, move || {
            let has_phrase = |turn: &Turn| lay_out(std::slice::from_ref(turn)).iter().any(|block| block.folded.contains(&phrase));
            match sessions::find_last(&path, end, has_phrase) {
                Ok(Some(at)) => {
                    let page = sessions::read_page(&path, Some(end), Some(at));
                    News::Page(path, page)
                }
                Ok(None) => News::Absent(phrase),
                Err(e) => News::Page(path, Err(e)),
            }
        });
    }

    fn add_page(&mut self, page: Page) {
        self.is_loading = false;
        self.from = page.from;
        self.turns.splice(0..0, page.turns);
        let first = self.blocks.iter().find(|b| !matches!(b.body, Body::Time(_))).map(|b| b.key);
        let known = self.found().len();
        self.blocks = lay_out(&self.turns);
        let found = self.found();
        if known > 0 {
            self.find.current += found.len().saturating_sub(known);
        } else if let Some(last) = found.last() {
            self.find.current = found.len() - 1;
            self.anchor = Some(Anchor::Block(self.blocks[*last].key));
        }
        if let (Some(first), None) = (first, &self.anchor) {
            self.anchor = Some(Anchor::Keep(first, self.above));
        }
        // The block at the seam may have grown.
        self.heights.clear();
    }

    /// The words to mark now.
    fn marks(&self) -> Vec<String> {
        if !self.find.is_open {
            return self.find.words.clone();
        }
        let phrase = sessions::fold(self.find.text.trim());
        if phrase.is_empty() { Vec::new() } else { vec![phrase] }
    }

    /// Blocks with the text of the find field in them.
    fn found(&self) -> Vec<usize> {
        let phrase = sessions::fold(self.find.text.trim());
        if !self.find.is_open || phrase.chars().count() < 2 {
            return Vec::new();
        }
        (0..self.blocks.len()).filter(|i| self.blocks[*i].folded.contains(&phrase)).collect()
    }

    fn page(&mut self, ui: &mut Ui, height: f32, p: &Palette) {
        if let Some(problem) = &self.problem {
            ui.allocate_ui(vec2(ui.available_width(), height), |ui| {
                ui.set_min_height(height);
                ui.add_space(24.0);
                ui.label(RichText::new(problem).color(p.dim));
            });
            return;
        }
        if self.blocks.is_empty() {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
            if self.is_loading {
                skeleton(ui, rect, p);
            } else {
                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, tr("No messages here yet", "Здесь пока нет сообщений"), plain(14.0), p.dim);
            }
            return;
        }
        let marks = self.marks();
        let mut tops = Vec::with_capacity(self.blocks.len());
        let mut area = egui::ScrollArea::vertical().id_salt("conversation").auto_shrink(false).max_height(height);
        if let Some(offset) = self.scroll_to.take() {
            area = area.vertical_scroll_offset(offset);
        }
        let shown = area.show_viewport(ui, |ui, view| {
            ui.set_width(ui.available_width() - 12.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.style_mut().interaction.selectable_labels = true;
            if self.width != ui.available_width() {
                self.width = ui.available_width();
                self.heights.clear();
            }
            let start = ui.cursor().top();
            if self.from > 0 {
                let (rect, _) = ui.allocate_exact_size(vec2(self.width, 32.0), Sense::hover());
                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, tr("Loading earlier messages…", "Загружаю сообщения раньше…"), plain(12.5), p.dim);
            }
            for block in &self.blocks {
                let top = ui.cursor().top() - start;
                tops.push(top);
                // Only what is in sight is drawn, once every height is known.
                if let Some(height) = self.heights.get(&block.key)
                    && (top + height < view.top() - 100.0 || top > view.bottom() + 100.0)
                {
                    ui.allocate_space(vec2(self.width, *height));
                    continue;
                }
                ui.push_id(block.key, |ui| draw(ui, block, &marks, &mut self.opened, &mut self.copied, p));
                self.heights.insert(block.key, ui.cursor().top() - start - top);
            }
        });
        let top_of = |key: &(u64, usize)| self.blocks.iter().zip(&tops).find(|(b, _)| b.key >= *key && !matches!(b.body, Body::Time(_))).map(|(_, top)| *top);
        let offset = shown.state.clamped_offset().y;
        let last = (shown.content_size.y - shown.inner_rect.height()).max(0.0);
        if let Some(anchor) = self.anchor.take() {
            let target = match anchor {
                Anchor::End => last,
                Anchor::Block(key) => top_of(&key).map_or(last, |top| top - height * 0.25),
                Anchor::Keep(key, above) => top_of(&key).map_or(offset, |top| top + above),
            };
            self.scroll_to = Some(target.clamp(0.0, last));
            ui.ctx().request_discard("the conversation moves to its place");
        } else if self.from > 0 && !self.is_loading && offset < 400.0 {
            self.load_earlier(ui.ctx());
        }
        let first = self.blocks.iter().zip(&tops).find(|(b, _)| !matches!(b.body, Body::Time(_))).map_or(0.0, |(_, top)| *top);
        self.above = offset - first;
    }

    fn find_bar(&mut self, ui: &mut Ui, p: &Palette) {
        ui.horizontal(|ui| {
            let field = egui::TextEdit::singleline(&mut self.find.text)
                .prefix(RichText::new(icons::SEARCH).font(icon(12.0)).color(p.dim))
                .id(find_field())
                .hint_text(tr("Find in the conversation", "Найти в разговоре"))
                .margin(vec2(10.0, 6.0))
                .desired_width(ui.available_width() - 220.0);
            let response = ui.add(field);
            let found = self.found();
            let mut step = 0;
            if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                step = if ui.input(|i| i.modifiers.shift) { 1 } else { -1 };
                response.request_focus();
            }
            // Reading starts at the end, so the search goes back from there.
            if tool(ui, icons::PREVIOUS, tr("Previous (Enter)", "Предыдущее (Enter)"), p).clicked() {
                step = -1;
            }
            if tool(ui, icons::FOLD, tr("Next (Shift+Enter)", "Следующее (Shift+Enter)"), p).clicked() {
                step = 1;
            }
            let count = found.len();
            if response.changed() {
                self.find.current = count.saturating_sub(1);
            } else if step != 0 && count > 0 {
                self.find.current = (self.find.current.min(count - 1) + count).saturating_add_signed(step) % count;
            }
            if (response.changed() || step != 0) && let Some(i) = found.get(self.find.current) {
                self.anchor = Some(Anchor::Block(self.blocks[*i].key));
            }
            let phrase = sessions::fold(self.find.text.trim());
            if phrase.chars().count() >= 2 {
                let is_absent = self.from == 0 || self.find.absent.as_ref().is_some_and(|absent| phrase.contains(absent));
                let n = self.find.current + 1;
                let text = match count {
                    0 if !is_absent => tr("Looking further back…", "Ищу дальше…").to_owned(),
                    0 => tr("Nothing found", "Ничего не нашлось").to_owned(),
                    _ => t!("{n} of {count}", "{n} из {count}"),
                };
                ui.label(RichText::new(text).small().color(p.dim));
                if count == 0 && !is_absent && !self.is_loading {
                    self.look_back(ui.ctx(), phrase);
                }
            }
        });
    }

    /// Copying and saving take the whole conversation, not just the part on the page.
    fn export(&self, ctx: &egui::Context, act: &Act) {
        let Some(path) = self.path.clone() else { return };
        let title = self.session.title.clone();
        let is_saving = matches!(act, Act::Save);
        self.in_background(ctx, move || {
            let text = sessions::read_all(&path).map(|turns| to_markdown(&title, &turns));
            if !is_saving {
                return News::Copied(text);
            }
            let picked = rfd::FileDialog::new()
                .set_title(tr("Save the conversation", "Сохранить разговор"))
                .set_file_name(file_name(&title))
                .add_filter("Markdown", &["md"])
                .save_file();
            match picked {
                Some(file) => News::Saved(text.and_then(|text| std::fs::write(file, text))),
                // Closed without a choice: there is nothing to say.
                None => News::Missing,
            }
        });
    }
}

fn find_field() -> egui::Id {
    egui::Id::unique("reader-find")
}

impl App {
    pub(super) fn open_reader(&mut self, session: &Session) {
        self.open_reader_at(session, None);
    }

    /// Opens a session at a turn, with the words that led there marked.
    pub(super) fn open_reader_at(&mut self, session: &Session, place: Option<(u64, Vec<String>)>) {
        let ctx = self.outbox.ctx.clone();
        self.reader = Some(Reader::new(&ctx, session, place));
        ctx.request_repaint();
    }

    pub(super) fn show_reader(&mut self, ctx: &egui::Context) {
        let Some(mut reader) = self.reader.take() else { return };
        self.reader_news(ctx, &mut reader);
        if ctx.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::F)) {
            reader.find.is_open = true;
            ctx.memory_mut(|memory| memory.request_focus(find_field()));
        }
        if reader.find.is_open && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape)) {
            reader.find = Find::default();
        }
        let shown = sheet(ctx, "reader", WIDTH, |ui| {
            let p = palette(ui);
            // The window's edge, the sheet's own margins, and the line of buttons.
            let bottom = ctx.content_rect().height() - 72.0 - 40.0;
            let start = ui.cursor().top();
            self.reader_header(ui, &mut reader, &p);
            if reader.find.is_open {
                ui.add_space(4.0);
                reader.find_bar(ui, &p);
            }
            ui.add_space(4.0);
            let height = (bottom - (ui.cursor().top() - start) - 52.0).max(80.0);
            reader.page(ui, height, &p);
            ui.add_space(12.0);
            self.reader_buttons(ui, &reader, &p)
        });
        match &shown.inner {
            Some(Act::Open) => self.open_session(&reader.session),
            Some(Act::Continue(id)) => {
                if let (Some(profile), Some(transcript)) = (self.config.get(id).cloned(), &reader.session.transcript_id) {
                    self.check(claude::resume_in_terminal(&profile, &reader.session.folder, transcript));
                }
            }
            Some(act) => reader.export(ctx, act),
            None => {}
        }
        if !shown.should_close && !matches!(shown.inner, Some(Act::Open | Act::Continue(_))) {
            self.reader = Some(reader);
        } else {
            self.finder.return_to = reader.return_to;
            ctx.request_repaint();
        }
    }

    fn reader_news(&mut self, ctx: &egui::Context, reader: &mut Reader) {
        while let Ok(news) = reader.news.1.try_recv() {
            match news {
                News::Page(path, Ok(page)) => {
                    reader.path = Some(path);
                    reader.add_page(page);
                }
                News::Page(_, Err(e)) => reader.problem = Some(t!("Could not read it: {e}", "Не удалось прочитать: {e}")),
                News::Missing if reader.path.is_none() => {
                    let text = tr("This session’s record is not on this computer", "Записи этой сессии нет на этом компьютере");
                    reader.problem = Some(text.into());
                }
                News::Missing => {}
                News::Absent(phrase) => {
                    reader.is_loading = false;
                    reader.find.absent = Some(phrase);
                }
                News::Copied(Ok(text)) => {
                    ctx.copy_text(text);
                    self.say(tr("The conversation is copied", "Разговор скопирован"), false);
                }
                News::Saved(Ok(())) => self.say(tr("The conversation is saved", "Разговор сохранён"), false),
                News::Copied(Err(e)) | News::Saved(Err(e)) => self.say(t!("Could not do it: {e}", "Не получилось: {e}"), true),
            }
        }
    }

    fn reader_header(&self, ui: &mut Ui, reader: &mut Reader, p: &Palette) {
        let session = &reader.session;
        let profile = session.profile.as_deref().and_then(|id| self.config.get(id));
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
        let mut left = line.left();
        if let Some(profile) = profile {
            small_bullet(ui.painter(), pos2(left + 10.0, line.top() + 13.0), &self.config.badge(profile), hex(&profile.color), p);
            left += 30.0;
        }
        let title = clip(ui, &session.title, strong(17.0), p.text, line.right() - 80.0 - left);
        ui.painter().galley(pos2(left, line.top() + 13.0 - title.size().y / 2.0), title, p.text);
        let when = Local.timestamp_millis_opt(session.last_active).single().map(super::ago);
        let folder = (!session.folder.as_os_str().is_empty()).then(|| super::quick::short_path(&session.folder));
        let about: Vec<String> = profile.map(|p| p.name.clone()).into_iter().chain(when).chain(folder).collect();
        let about = clip(ui, &about.join(" · "), plain(12.5), p.dim, line.right() - left);
        ui.painter().galley(pos2(left, line.top() + 28.0), about, p.dim);
        let name = &session.title;
        ui.interact(line, ui.scope_id().with("title"), Sense::hover())
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, t!("Reading “{name}”", "Чтение: «{name}»")));
        let corner = Rect::from_min_max(pos2(line.right() - 72.0, line.top() - 3.0), pos2(line.right(), line.top() + 29.0));
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(corner).layout(Layout::right_to_left(Align::Center)));
        if tool(&mut ui, icons::SEARCH, tr("Find in the conversation (Ctrl+F)", "Найти в разговоре (Ctrl+F)"), p).clicked() {
            reader.find = Find { is_open: !reader.find.is_open, ..Find::default() };
            ui.memory_mut(|memory| memory.request_focus(find_field()));
        }
    }

    fn reader_buttons(&self, ui: &mut Ui, reader: &Reader, p: &Palette) -> Option<Act> {
        let mut act = None;
        ui.horizontal(|ui| {
            if tool(ui, icons::COPY, tr("Copy as Markdown", "Скопировать как Markdown"), p).clicked() {
                act = Some(Act::Copy);
            }
            if tool(ui, icons::SAVE, tr("Save as Markdown…", "Сохранить как Markdown…"), p).clicked() {
                act = Some(Act::Save);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if reader.session.profile.is_some() && primary(ui, tr("Open in Claude", "Открыть в Claude")).clicked() {
                    act = Some(Act::Open);
                }
                let own = reader.session.profile.as_deref();
                let others: Vec<_> = self.config.profiles.iter().filter(|p| Some(p.id.as_str()) != own).collect();
                if others.is_empty() || reader.path.is_none() || !reader.session.folder.is_dir() {
                    return;
                }
                let hint = tr(
                    "Opens another profile’s terminal with a copy of this session, for when this profile has reached its limit",
                    "Откроет терминал другого профиля с копией этой сессии: пригодится, когда лимит этого профиля исчерпан",
                );
                let button = super::widgets::button(ui, tr("Continue in…", "Продолжить в…")).on_hover_text(hint);
                egui::Popup::menu(&button).show(|ui| {
                    ui.set_width(230.0);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    for profile in others {
                        if menu_profile(ui, &self.config.badge(profile), hex(&profile.color), &profile.name).clicked() {
                            act = Some(Act::Continue(profile.id.clone()));
                        }
                    }
                });
            });
        });
        act
    }
}

/// A small button with an icon alone.
fn tool(ui: &mut Ui, glyph: &str, name: &str, p: &Palette) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
    let response = clickable(response, name).on_hover_text(name);
    if response.hovered() {
        ui.painter().rect_filled(rect, 7, p.raised);
    }
    focus_ring(ui, rect, &response, p);
    let color = if response.hovered() { p.text } else { p.dim };
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, glyph, icon(15.0), color);
    response
}

/// Pale lines where the words will be.
fn skeleton(ui: &Ui, rect: Rect, p: &Palette) {
    let time = ui.input(|input| input.time) as f32;
    let breath = if motion::is_on(ui.ctx()) {
        ui.ctx().request_repaint();
        0.5 + 0.3 * (time * 4.0).sin()
    } else {
        0.6
    };
    let color = p.panel.lerp_to_gamma(p.raised, breath);
    let mut top = rect.top() + 12.0;
    for (i, width) in [0.62, 0.94, 0.88, 0.41, 0.70, 0.96, 0.55].into_iter().cycle().enumerate() {
        let height = if i % 4 == 0 { 40.0 } else { 14.0 };
        if top + height > rect.bottom() {
            break;
        }
        ui.painter().rect_filled(Rect::from_min_size(pos2(rect.left(), top), vec2(rect.width() * width, height)), 6, color);
        top += height + if i % 4 == 3 { 28.0 } else { 14.0 };
    }
}

/// Turns the messages into blocks: times between distant ones, tool calls in a row as one.
fn lay_out(turns: &[Turn]) -> Vec<Block> {
    let now = Local::now();
    let mut blocks: Vec<Block> = Vec::new();
    let mut last: Option<DateTime<Local>> = None;
    for turn in turns {
        if let Some(at) = turn.at {
            let is_apart = last.is_none_or(|last| (at - last).num_minutes() >= 30 || at.date_naive() != last.date_naive());
            if is_apart {
                let key = (turn.offset, usize::MAX);
                blocks.push(Block { key, body: Body::Time(list::moment(at, now)), folded: String::new() });
            }
            last = Some(at);
        }
        for (i, part) in turn.parts.iter().enumerate() {
            let key = (turn.offset, i);
            match part {
                Part::Text(text) => {
                    let (body, words) = if turn.is_person {
                        (Body::Person(text.clone()), text.clone())
                    } else {
                        let pieces = markdown::split(text);
                        let words = pieces.iter().map(Piece::words).collect::<Vec<_>>().join("\n");
                        (Body::Claude(pieces), words)
                    };
                    blocks.push(Block { key, body, folded: sessions::fold(&words) });
                }
                Part::Tool { name, about } => {
                    let folded = sessions::fold(about) + "\n";
                    let call = (name.clone(), about.clone());
                    // The last call names the block: earlier ones may still join it.
                    if let Some(Block { key: old, body: Body::Tools(calls), folded: words }) = blocks.last_mut() {
                        *old = key;
                        calls.push(call);
                        *words += &folded;
                    } else {
                        blocks.push(Block { key, body: Body::Tools(vec![call]), folded });
                    }
                }
            }
        }
    }
    blocks
}

/// What a row of tool calls did, in one line: “Edited redirect.ts · ran 3 commands”.
fn summary(calls: &[(String, String)]) -> String {
    #[derive(PartialEq, Clone, Copy)]
    enum Did {
        Edit,
        Read,
        Run,
        Search,
        Web,
        Agent,
        Other,
    }
    let did = |name: &str| match name {
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => Did::Edit,
        "Read" => Did::Read,
        "Bash" | "PowerShell" => Did::Run,
        "Grep" | "Glob" | "LS" => Did::Search,
        "WebFetch" | "WebSearch" => Did::Web,
        "Task" | "Agent" => Did::Agent,
        _ => Did::Other,
    };
    let mut order: Vec<Did> = Vec::new();
    for (name, _) in calls {
        if !order.contains(&did(name)) {
            order.push(did(name));
        }
    }
    let phrase = |kind: Did| {
        let mut about: Vec<&str> = calls.iter().filter(|(name, _)| did(name) == kind).map(|(_, about)| about.as_str()).collect();
        let times = about.len();
        about.sort_unstable();
        about.dedup();
        // The same file changed twice is one file.
        let n = about.len();
        let file = about.first().and_then(|path| path.rsplit(['/', '\\']).next()).filter(|name| n == 1 && !name.is_empty());
        match (kind, file) {
            (Did::Edit, Some(file)) => t!("edited {file}", "правка {file}"),
            (Did::Edit, None) => t!("edited {n} files", "правка файлов: {n}"),
            (Did::Read, Some(file)) => t!("read {file}", "чтение {file}"),
            (Did::Read, None) => t!("read {n} files", "чтение файлов: {n}"),
            (Did::Run, _) if times == 1 => tr("ran a command", "одна команда").into(),
            (Did::Run, _) => t!("ran {times} commands", "команд: {times}"),
            (Did::Search, _) => tr("searched the files", "поиск по файлам").into(),
            (Did::Web, _) => tr("looked on the web", "поиск в интернете").into(),
            (Did::Agent, _) if times == 1 => tr("asked a helper", "один помощник").into(),
            (Did::Agent, _) => t!("asked {times} helpers", "помощников: {times}"),
            (Did::Other, _) if times == 1 => tr("used a tool", "один инструмент").into(),
            (Did::Other, _) => t!("used {times} tools", "инструментов: {times}"),
        }
    };
    let line = order.into_iter().map(phrase).collect::<Vec<_>>().join(" · ");
    let mut letters = line.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

fn to_markdown(title: &str, turns: &[Turn]) -> String {
    let mut out = format!("# {title}\n");
    let mut speaker = None;
    for block in lay_out(turns) {
        let turn = turns.binary_search_by_key(&block.key.0, |turn| turn.offset).ok().map(|i| &turns[i]);
        let is_person = matches!(block.body, Body::Person(_));
        if !matches!(block.body, Body::Time(_)) && speaker != Some(is_person) {
            speaker = Some(is_person);
            out += if is_person { tr("\n## You\n", "\n## Вы\n") } else { "\n## Claude\n" };
        }
        let text = match block.body {
            Body::Time(time) => format!("*{time}*"),
            Body::Person(text) => text,
            Body::Tools(calls) => format!("> {}", summary(&calls)),
            // As it was written, not as it is shown.
            Body::Claude(_) => match turn.and_then(|turn| turn.parts.get(block.key.1)) {
                Some(Part::Text(text)) => text.clone(),
                _ => continue,
            },
        };
        out += &format!("\n{text}\n");
    }
    out
}

/// A file name that Windows accepts.
fn file_name(title: &str) -> String {
    let name: String = title.chars().filter(|c| !c.is_control() && !r#"<>:"/\|?*"#.contains(*c)).take(80).collect();
    let name = name.trim().trim_end_matches('.');
    format!("{}.md", if name.is_empty() { "Claude" } else { name })
}

/// Lays out spans in one flow, with the marked words on a colored ground.
fn job(spans: &[Span], size: f32, ink: Color32, marks: &[String], p: &Palette) -> LayoutJob {
    let text: String = spans.iter().map(|span| span.text.as_str()).collect();
    let marked = sessions::find_words(&text, marks);
    let mut job = LayoutJob::default();
    let mut start = 0;
    for span in spans {
        let range = start..start + span.text.len();
        start = range.end;
        let mut format = TextFormat::simple(plain(size), ink);
        format.line_height = Some(size * 1.5);
        match span.kind {
            Kind::Plain => {}
            Kind::Strong => format.font_id = strong(size),
            Kind::Slanted => format.italics = true,
            Kind::Code => {
                format.font_id = FontId::monospace(size - 1.0);
                format.background = p.raised;
            }
        }
        append(&mut job, &text, range, &format, &marked, p);
    }
    job
}

fn append(job: &mut LayoutJob, text: &str, range: Range<usize>, format: &TextFormat, marked: &[Range<usize>], p: &Palette) {
    let mut at = range.start;
    let inside = marked.iter().filter(|mark| mark.end > range.start && mark.start < range.end);
    for mark in inside {
        let (from, to) = (mark.start.max(range.start), mark.end.min(range.end));
        job.append(&text[at..from], 0.0, format.clone());
        let found = TextFormat { background: p.focus.gamma_multiply(0.4), ..format.clone() };
        job.append(&text[from..to], 0.0, found);
        at = to;
    }
    job.append(&text[at..range.end], 0.0, format.clone());
}

fn plain_job(text: &str, font: FontId, ink: Color32, marks: &[String], p: &Palette) -> LayoutJob {
    let mut job = LayoutJob::default();
    let mut format = TextFormat::simple(font.clone(), ink);
    format.line_height = Some(font.size * 1.45);
    append(&mut job, text, 0..text.len(), &format, &sessions::find_words(text, marks), p);
    job
}

fn draw(
    ui: &mut Ui,
    block: &Block,
    marks: &[String],
    opened: &mut HashSet<(u64, usize)>,
    copied: &mut Option<(egui::Id, Instant)>,
    p: &Palette,
) {
    let is_open = opened.contains(&block.key);
    let mut should_turn = false;
    match &block.body {
        Body::Time(time) => {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, time, plain(12.0), p.dim);
        }
        Body::Person(text) => {
            ui.add_space(6.0);
            let cut = text.char_indices().nth(LONG).map(|(at, _)| at).filter(|_| !is_open && marks.is_empty());
            egui::Frame::new().fill(p.raised).corner_radius(12).inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let shown = cut.map_or(text.as_str(), |at| &text[..at]);
                ui.add(egui::Label::new(plain_job(shown, plain(14.0), p.text, marks, p)).wrap());
                if cut.is_some() {
                    ui.add_space(4.0);
                    let more = ui.add(egui::Label::new(RichText::new(tr("Show all", "Показать целиком")).small().strong()).selectable(false).sense(Sense::click()));
                    should_turn = clickable(more, tr("Show all", "Показать целиком")).clicked();
                }
            });
            ui.add_space(14.0);
        }
        Body::Claude(pieces) => {
            for (i, piece) in pieces.iter().enumerate() {
                ui.push_id(i, |ui| draw_piece(ui, piece, marks, copied, p));
            }
            ui.add_space(6.0);
        }
        Body::Tools(calls) => should_turn = draw_tools(ui, calls, is_open, marks, p),
    }
    if should_turn && !opened.remove(&block.key) {
        opened.insert(block.key);
    }
}

fn draw_tools(ui: &mut Ui, calls: &[(String, String)], is_open: bool, marks: &[String], p: &Palette) -> bool {
    let line = summary(calls);
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
    let response = clickable(response, &line);
    let ink = if response.hovered() { p.text } else { p.dim };
    focus_ring(ui, rect, &response, p);
    let glyph = if is_open { icons::FOLD } else { icons::UNFOLD };
    ui.painter().text(pos2(rect.left() + 6.0, rect.center().y), egui::Align2::CENTER_CENTER, glyph, icon(9.0), ink);
    let words = clip(ui, &line, plain(12.5), ink, rect.width() - 20.0);
    ui.painter().galley(pos2(rect.left() + 18.0, rect.center().y - words.size().y / 2.0), words, ink);
    if is_open {
        for (name, about) in calls {
            ui.horizontal_top(|ui| {
                ui.add_space(18.0);
                // The tools of a connected server have long names; the last part says what they do.
                let name = name.rsplit("__").next().unwrap_or(name);
                let text = format!("{name}  {}", about.lines().next().unwrap_or_default());
                ui.add(egui::Label::new(plain_job(&text, FontId::monospace(12.0), p.dim, marks, p)).wrap());
            });
        }
        ui.add_space(4.0);
    }
    ui.add_space(6.0);
    response.clicked()
}

fn draw_piece(ui: &mut Ui, piece: &Piece, marks: &[String], copied: &mut Option<(egui::Id, Instant)>, p: &Palette) {
    let label = |ui: &mut Ui, job| ui.add(egui::Label::new(job).wrap());
    match piece {
        Piece::Heading(spans) => {
            ui.add_space(8.0);
            let bold: Vec<Span> = spans
                .iter()
                .map(|s| Span { kind: if s.kind == Kind::Plain { Kind::Strong } else { s.kind }, text: s.text.clone() })
                .collect();
            label(ui, job(&bold, 15.5, p.text, marks, p));
            ui.add_space(6.0);
        }
        Piece::Text(spans) => {
            label(ui, job(spans, 14.0, p.text, marks, p));
            ui.add_space(10.0);
        }
        Piece::Item(depth, mark, spans) => {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_space(4.0 + *depth as f32 * 18.0);
                let (rect, _) = ui.allocate_exact_size(vec2(if mark == "•" { 16.0 } else { 24.0 }, 21.0), Sense::hover());
                ui.painter().text(rect.left_center(), egui::Align2::LEFT_CENTER, mark, plain(14.0), p.dim);
                label(ui, job(spans, 14.0, p.text, marks, p));
            });
            ui.add_space(4.0);
        }
        Piece::Quote(spans) => {
            let shown = egui::Frame::new().inner_margin(egui::Margin { left: 14, right: 0, top: 2, bottom: 2 }).show(ui, |ui| {
                label(ui, job(spans, 14.0, p.dim, marks, p));
            });
            let rect = shown.response.rect;
            ui.painter().line_segment([rect.left_top() + vec2(3.0, 0.0), rect.left_bottom() + vec2(3.0, 0.0)], Stroke::new(2.0, p.rail));
            ui.add_space(10.0);
        }
        Piece::Code(text) | Piece::Table(text) => {
            let frame = egui::Frame::new().fill(p.board).stroke(Stroke::new(1.0, p.line)).corner_radius(8).inner_margin(egui::Margin::symmetric(12, 9));
            let shown = frame.show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::ScrollArea::horizontal().auto_shrink([false, true]).show(ui, |ui| {
                    ui.add(egui::Label::new(plain_job(text, FontId::monospace(12.5), p.text, marks, p)).extend());
                });
            });
            copy_button(ui, shown.response.rect, text, copied, p);
            ui.add_space(12.0);
        }
        Piece::Rule => {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 17.0), Sense::hover());
            ui.painter().hline(rect.x_range(), rect.center().y, Stroke::new(1.0, p.line));
        }
    }
}

/// The corner of a code block that copies it.
fn copy_button(ui: &Ui, code: Rect, text: &str, copied: &mut Option<(egui::Id, Instant)>, p: &Palette) {
    let rect = Rect::from_min_size(pos2(code.right() - 33.0, code.top() + 5.0), vec2(28.0, 26.0));
    let id = ui.scope_id().with("copy");
    let response = ui.interact(rect, id, Sense::click());
    let is_done = copied.is_some_and(|(what, at)| what == id && at.elapsed() < Duration::from_millis(1500));
    let name = if is_done { tr("Copied", "Скопировано") } else { tr("Copy the code", "Скопировать код") };
    let response = clickable(response, name).on_hover_text(name).on_hover_cursor(CursorIcon::PointingHand);
    ui.painter().rect_filled(rect, 6, if response.hovered() { p.raised } else { p.board });
    focus_ring(ui, rect, &response, p);
    let (glyph, ink) = if is_done { (icons::CHECK, p.good) } else { (icons::COPY, p.dim) };
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, glyph, icon(13.0), ink);
    if response.clicked() {
        ui.ctx().copy_text(text.to_owned());
        *copied = Some((id, Instant::now()));
        ui.ctx().request_repaint_after(Duration::from_millis(1550));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str, about: &str) -> (String, String) {
        (name.into(), about.into())
    }

    fn turn(offset: u64, is_person: bool, parts: Vec<Part>) -> Turn {
        let at = Local.with_ymd_and_hms(2026, 12, 22, 10, offset as u32, 0).single();
        Turn { offset, is_person, at, parts }
    }

    #[test]
    fn tool_calls_fold_into_one_line() {
        assert_eq!(summary(&[call("Edit", "src/auth/redirect.ts"), call("Bash", "a"), call("Bash", "b"), call("Bash", "b")]), "Edited redirect.ts · ran 3 commands");
        assert_eq!(summary(&[call("Read", r"C:\a\one.rs"), call("Read", r"C:\a\two.rs"), call("Grep", "x")]), "Read 2 files · searched the files");
        assert_eq!(summary(&[call("Edit", "a.rs"), call("Write", "a.rs"), call("mcp__x__do", "")]), "Edited a.rs · used a tool");
    }

    #[test]
    fn calls_in_a_row_are_one_block() {
        let tool = |name: &str| Part::Tool { name: name.into(), about: "a.rs".into() };
        let text = |text: &str| Part::Text(text.into());
        let turns = [
            turn(0, true, vec![text("Hi")]),
            turn(1, false, vec![text("Look"), tool("Read")]),
            turn(2, false, vec![tool("Edit")]),
            turn(40, false, vec![text("**Done**")]),
        ];
        let blocks = lay_out(&turns);
        let keys: Vec<_> = blocks.iter().map(|b| b.key).collect();
        assert_eq!(keys, [(0, usize::MAX), (0, 0), (1, 0), (2, 0), (40, usize::MAX), (40, 0)]);
        assert_eq!(blocks[5].folded, "done");
        let text = to_markdown("Title", &turns);
        assert!(text.starts_with("# Title\n\n*"), "{text}");
        assert!(text.contains("\n## You\n\nHi\n\n## Claude\n\nLook\n\n> Read a.rs · edited a.rs\n"), "{text}");
        assert!(text.ends_with("\n**Done**\n"));
    }

    #[test]
    fn a_title_becomes_a_file_name() {
        assert_eq!(file_name("Fix: a/b?"), "Fix ab.md");
        assert_eq!(file_name("???"), "Claude.md");
    }
}
