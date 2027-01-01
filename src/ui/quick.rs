//! Quick search over everything: profiles, sessions, folders and commands.

use std::path::{Path, PathBuf};

use chrono::{Local, TimeZone};
use eframe::egui::{
    self, Align, Align2, Key, Layout, Modifiers, Rect, RichText, Role, Sense, Stroke, StrokeKind, TextFormat, Ui,
    ViewportCommand, WidgetInfo, pos2, text::LayoutJob, vec2,
};

use super::fuzzy::{self, Text};
use super::theme::{self, Palette, hex, icon, palette, plain, strong};
use super::widgets::{clickable, clip, focus_ring, icons, small_bullet};
use super::windows::close_label;
use super::{App, ago, motion, sheet};
use crate::config::{Theme, home};
use crate::lang::{self, Language, tr};
use crate::sessions::Session;
use crate::{claude, t, workspaces};

const WIDTH: f32 = 640.0;
const ROW: f32 = 36.0;
const HEADING: f32 = 28.0;
/// The line over the field that says whose actions are shown.
const ORIGIN: f32 = 24.0;
/// Rows that Page Up and Page Down go over.
const PAGE: isize = 8;
/// More hits than this in one group help nobody.
const MOST_IN_GROUP: usize = 30;

// More icons, by the same codes as `icons`.
const BACK: &str = "\u{e76b}";
const GO: &str = "\u{e76c}";
const ALL_WINDOWS: &str = "\u{e737}";
const ADD: &str = "\u{e710}";
const LIMITS: &str = "\u{e9d9}";
const THEME: &str = "\u{e793}";
const LANGUAGE: &str = "\u{e774}";
const QUIT: &str = "\u{e7e8}";

/// What stands under one heading, in the order used when nothing is typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Group {
    Profiles,
    Sessions,
    Folders,
    Commands,
    /// The second level: what can be done with one thing.
    Actions,
}

impl Group {
    fn name(self) -> &'static str {
        match self {
            Self::Profiles => tr("Profiles", "Профили"),
            Self::Sessions => tr("Sessions", "Сессии"),
            Self::Folders => tr("New session in a folder", "Новая сессия в папке"),
            Self::Commands => tr("Commands", "Команды"),
            Self::Actions => "",
        }
    }
}

/// What Enter does. A profile is meant by its id.
#[derive(Clone)]
enum Deed {
    Show(String),
    PickFolder(String),
    SignIn(String),
    Edit(String),
    LimitsOf(String),
    OpenSession(Session),
    Read(Session),
    Pin(String),
    NewSession(String, PathBuf),
    Terminal(String, PathBuf),
    ShowFolder(PathBuf),
    Close(String),
    OpenAll,
    SideBySide,
    PutBack,
    AddProfile,
    Settings,
    Limits,
    Theme(Theme),
    Language(Language),
    ShowLog,
    Quit,
}

impl Deed {
    /// Whether it goes on in Perron's own window, so that the window must stay.
    fn needs_window(&self) -> bool {
        matches!(
            self,
            // The folder picker would open behind other programs if Perron stepped back.
            Self::PickFolder(_)
                | Self::Edit(_)
                | Self::LimitsOf(_)
                | Self::Read(_)
                | Self::Pin(_)
                | Self::AddProfile
                | Self::Settings
                | Self::Limits
        )
    }
}

#[derive(Clone)]
enum Mark {
    /// The badge of the profile with this id.
    Badge(String),
    Glyph(&'static str),
}

struct Item {
    group: Group,
    mark: Mark,
    title: Text,
    /// Stands at the right, and is searched too.
    note: Text,
    /// Other words that find it; never shown.
    also: Text,
    /// The last thing at the right: when, or in what state.
    end: String,
    deed: Deed,
}

impl Item {
    fn new(group: Group, mark: Mark, title: impl Into<String>, deed: Deed) -> Self {
        let (title, note, also) = (Text::new(title), Text::default(), Text::default());
        Self { group, mark, title, note, also, end: String::new(), deed }
    }

    fn note(mut self, note: impl Into<String>) -> Self {
        self.note = Text::new(note);
        self
    }

    fn also(mut self, also: impl Into<String>) -> Self {
        self.also = Text::new(also);
        self
    }

    fn end(mut self, end: impl Into<String>) -> Self {
        self.end = end.into();
        self
    }

    fn has_actions(&self) -> bool {
        self.group != Group::Actions && matches!(self.deed, Deed::Show(_) | Deed::OpenSession(_) | Deed::NewSession(..))
    }
}

/// An item that is shown, and which of its characters were typed.
#[derive(Clone, Debug, PartialEq)]
struct Hit {
    item: usize,
    in_title: Vec<usize>,
    in_note: Vec<usize>,
}

/// The items that hold every word of the query, group by group, the group with the best one first.
fn search(items: &[Item], query: &str) -> Vec<Hit> {
    /// Words found outside the title count less.
    const BESIDE_TITLE: i32 = -8;
    let words = fuzzy::words(query);
    let mut found: Vec<(i32, Hit)> = Vec::new();
    'items: for (i, item) in items.iter().enumerate() {
        let mut score = match item.group {
            Group::Profiles => 6,
            Group::Commands => 3,
            // Of two that fit alike, the later one: sessions and folders stand newest first.
            _ => -(i as i32 / 10).min(6),
        };
        let mut hit = Hit { item: i, in_title: Vec::new(), in_note: Vec::new() };
        for word in &words {
            let in_title = fuzzy::find(word, &item.title);
            let in_note = fuzzy::find(word, &item.note);
            let in_also = fuzzy::find(word, &item.also);
            let of = |fit: &Option<fuzzy::Fit>, less: i32| fit.as_ref().map(|fit| fit.score + less);
            let (title, note, also) = (of(&in_title, 0), of(&in_note, BESIDE_TITLE), of(&in_also, BESIDE_TITLE));
            let Some(best) = title.max(note).max(also) else { continue 'items };
            score += best;
            if title == Some(best) {
                hit.in_title.extend(in_title.into_iter().flat_map(|fit| fit.at));
            } else if note == Some(best) {
                hit.in_note.extend(in_note.into_iter().flat_map(|fit| fit.at));
            }
        }
        found.push((score, hit));
    }
    let group_of = |hit: &Hit| items[hit.item].group;
    let best_in = |group: Group| found.iter().filter(|(_, hit)| group_of(hit) == group).map(|(score, _)| *score).max();
    let mut groups: Vec<(Option<i32>, Group)> = [Group::Profiles, Group::Sessions, Group::Folders, Group::Commands, Group::Actions]
        .into_iter()
        .map(|group| (best_in(group), group))
        .collect();
    groups.sort_by_key(|(best, group)| (std::cmp::Reverse(*best), *group));
    found.sort_by_key(|(score, _)| -score);
    let of_group = |(_, group): (Option<i32>, Group)| {
        found.iter().filter(move |(_, hit)| group_of(hit) == group).take(MOST_IN_GROUP).map(|(_, hit)| hit.clone())
    };
    groups.into_iter().flat_map(of_group).collect()
}

/// What is there before anything is typed: the profiles, the latest sessions, a few commands.
fn first_look(items: &[Item]) -> Vec<Hit> {
    let mut sessions = 0;
    let is_shown = |item: &Item| match item.group {
        Group::Profiles | Group::Actions => true,
        Group::Sessions => {
            sessions += 1;
            sessions <= 5
        }
        Group::Folders => false,
        Group::Commands => matches!(item.deed, Deed::OpenAll | Deed::SideBySide | Deed::PutBack | Deed::AddProfile | Deed::Limits | Deed::Settings),
    };
    let shown: Vec<bool> = items.iter().map(is_shown).collect();
    let hit = |item| Hit { item, in_title: Vec::new(), in_note: Vec::new() };
    shown.iter().enumerate().filter(|(_, is_shown)| **is_shown).map(|(item, _)| hit(item)).collect()
}

/// Where the first level stood when the second was opened, and whose actions the second shows.
struct Origin {
    query: String,
    selected: usize,
    item: Item,
}

/// Whether the sessions are read, how many there are, how many profiles, and how many Claude
/// windows stand open, side by side or not.
type Sources = (bool, usize, usize, usize, bool);

pub(super) struct Quick {
    query: String,
    items: Vec<Item>,
    hits: Vec<Hit>,
    selected: usize,
    /// Set while the actions of one thing are shown.
    origin: Option<Origin>,
    /// How much was known when the items were collected.
    seen: Sources,
    /// The window was hidden before and goes back there.
    pub(super) is_visit: bool,
    /// The keys have moved the selection, so the list has to show it.
    should_scroll: bool,
    /// The list has changed: the highlight jumps instead of sliding.
    is_fresh: bool,
}

impl Quick {
    fn look(&mut self) {
        self.hits = if self.query.trim().is_empty() { first_look(&self.items) } else { search(&self.items, &self.query) };
        self.selected = self.selected.min(self.hits.len().saturating_sub(1));
        self.is_fresh = true;
    }

    fn current(&self) -> Option<&Item> {
        self.hits.get(self.selected).map(|hit| &self.items[hit.item])
    }

    fn select(&mut self, to: usize) {
        self.selected = to.min(self.hits.len().saturating_sub(1));
        self.should_scroll = true;
    }

    /// Up from the first goes to the last and down from the last to the first.
    fn step(&mut self, by: isize) {
        let count = self.hits.len() as isize;
        if count > 0 {
            self.select((self.selected as isize + by).rem_euclid(count) as usize);
        }
    }

    /// Takes the keys that move around before the field sees them.
    fn keys(&mut self, ctx: &egui::Context) -> Option<Act> {
        let pressed = |key| ctx.input_mut(|input| input.consume_key(Modifiers::NONE, key));
        for (key, by) in [(Key::ArrowDown, 1), (Key::ArrowUp, -1)] {
            if pressed(key) {
                self.step(by);
            }
        }
        for (key, to) in [
            (Key::PageDown, self.selected.saturating_add_signed(PAGE)),
            (Key::PageUp, self.selected.saturating_add_signed(-PAGE)),
            (Key::Home, 0),
            (Key::End, usize::MAX),
        ] {
            if pressed(key) {
                self.select(to);
            }
        }
        if ctx.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::K)) {
            return Some(Act::Close);
        }
        let is_empty = self.query.is_empty();
        if self.origin.is_some() && is_empty && (pressed(Key::Backspace) || pressed(Key::ArrowLeft)) {
            return Some(Act::Back);
        }
        if self.current().is_some_and(Item::has_actions) {
            let is_at_end = is_empty || cursor(ctx) == Some(self.query.chars().count());
            if pressed(Key::Tab) || is_at_end && pressed(Key::ArrowRight) {
                return Some(Act::Into(self.selected));
            }
        }
        pressed(Key::Tab);
        pressed(Key::Enter).then_some(Act::Run(self.selected))
    }

    fn enter(&mut self, at: usize, actions: Vec<Item>) {
        let Some(item) = self.hits.get(at).map(|hit| hit.item) else { return };
        let item = self.items.swap_remove(item);
        self.origin = Some(Origin { query: std::mem::take(&mut self.query), selected: at, item });
        self.items = actions;
        self.selected = 0;
        self.look();
    }
}

/// What the person has chosen to do, by its place in the list.
enum Act {
    Run(usize),
    /// Open the second level.
    Into(usize),
    Back,
    Close,
}

fn field() -> egui::Id {
    egui::Id::unique("quick")
}

/// The place of the text cursor, in characters.
fn cursor(ctx: &egui::Context) -> Option<usize> {
    let range = egui::TextEdit::load_state(ctx, field())?.cursor.char_range()?;
    Some(range.primary.index.into())
}

fn put_cursor_at_end(ctx: &egui::Context, text: &str) {
    let end = egui::text::CCursor::new(text.chars().count());
    let mut state = egui::TextEdit::load_state(ctx, field()).unwrap_or_default();
    state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
    state.store(ctx, field());
}

fn folder_name(folder: &Path) -> String {
    folder.file_name().unwrap_or(folder.as_os_str()).to_string_lossy().into_owned()
}

/// A folder's path with `~` for the person's own folder, which every other path shares.
pub fn short_path(folder: &Path) -> String {
    match folder.strip_prefix(home()) {
        // Joining nothing would leave a separator after the `~`.
        Ok(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Ok(rest) => Path::new("~").join(rest).display().to_string(),
        Err(_) => folder.display().to_string(),
    }
}

/// A command found by its name in either language, whichever of them Perron speaks.
fn command(glyph: &'static str, en: &'static str, ru: &'static str, deed: Deed) -> Item {
    Item::new(Group::Commands, Mark::Glyph(glyph), tr(en, ru), deed).also(if lang::is_russian() { en } else { ru })
}

fn commands(windows: usize, is_side_by_side: bool) -> Vec<Item> {
    let mut commands = vec![
        command(ALL_WINDOWS, "Open all windows", "Открыть все окна", Deed::OpenAll),
        command(ADD, "Add a profile", "Добавить профиль", Deed::AddProfile),
        command(LIMITS, "Limits", "Лимиты", Deed::Limits),
        command(icons::SETTINGS, "Settings", "Настройки", Deed::Settings),
        command(THEME, "Theme: light", "Тема: светлая", Deed::Theme(Theme::Light)),
        command(THEME, "Theme: dark", "Тема: тёмная", Deed::Theme(Theme::Dark)),
        command(THEME, "Theme: like the system", "Тема: как в системе", Deed::Theme(Theme::System)),
        command(LANGUAGE, "Language: English", "Язык: английский (English)", Deed::Language(Language::En)),
        command(LANGUAGE, "Language: Russian (Русский)", "Язык: русский", Deed::Language(Language::Ru)),
        command(LANGUAGE, "Language: like the system", "Язык: как в системе", Deed::Language(Language::System)),
        command(icons::LIST, "Show the log of delivered links", "Показать журнал доставки ссылок", Deed::ShowLog),
        command(QUIT, "Quit Perron", "Выйти из Perron", Deed::Quit),
    ];
    if is_side_by_side {
        commands.insert(1, command(icons::RESTORE, "Put the windows back", "Вернуть окна на места", Deed::PutBack));
    } else if windows > 1 {
        commands.insert(1, command(icons::SIDE_BY_SIDE, "Side by side", "Окна рядом", Deed::SideBySide));
    }
    commands
}

impl App {
    pub(super) fn open_quick(&mut self) {
        self.open_quick_as(false);
    }

    /// The key that works in any program: brings the window up for the search alone, and puts it
    /// away when pressed again.
    pub(super) fn summon_quick(&mut self, ctx: &egui::Context) {
        if self.quick.is_some() && !self.is_hidden && ctx.input(|input| input.focused) {
            self.close_quick(ctx);
            return;
        }
        // Asked again from another program, a visit is still a visit.
        let is_visit = self.is_hidden || self.quick.as_ref().is_some_and(|quick| quick.is_visit);
        self.show_window(ctx);
        self.open_quick_as(is_visit);
    }

    fn open_quick_as(&mut self, is_visit: bool) {
        // A form, the guide or a question may hold something unfinished; the three sheets below never do.
        if self.dialog.is_some() || !self.config.is_welcomed || self.windows.is_asking() {
            return;
        }
        (self.reader, self.limits, self.settings) = (None, None, None);
        let mut quick = Quick {
            query: String::new(),
            items: self.quick_items(),
            hits: Vec::new(),
            selected: 0,
            origin: None,
            seen: self.quick_sources(),
            is_visit,
            should_scroll: true,
            is_fresh: true,
        };
        quick.look();
        self.quick = Some(quick);
    }

    fn close_quick(&mut self, ctx: &egui::Context) {
        if self.quick.take().is_some_and(|quick| quick.is_visit) {
            self.hide_window(ctx);
        }
    }

    pub(super) fn show_quick(&mut self, ctx: &egui::Context) {
        let Some(mut quick) = self.quick.take() else { return };
        if quick.origin.is_none() && quick.seen != self.quick_sources() {
            quick.seen = self.quick_sources();
            quick.items = self.quick_items();
            quick.look();
        }
        if quick.is_fresh {
            // A menu left open would lie over the sheet.
            egui::Popup::close_all(ctx);
        }
        let by_key = quick.keys(ctx);
        let shown = sheet::sheet(ctx, "quick", WIDTH, |ui| self.quick_content(ui, &mut quick));
        let act = if shown.should_close { Some(Act::Close) } else { by_key.or(shown.inner) };
        // This frame still shows the list as it was before.
        let has_moved_on = act.is_some();
        match act {
            None => {}
            Some(Act::Close) => {
                self.quick = Some(quick);
                self.close_quick(ctx);
                return;
            }
            Some(Act::Back) => {
                if let Some(origin) = quick.origin.take() {
                    (quick.items, quick.seen) = (self.quick_items(), self.quick_sources());
                    (quick.query, quick.selected) = (origin.query, origin.selected);
                    quick.look();
                    quick.should_scroll = true;
                    put_cursor_at_end(ctx, &quick.query);
                }
            }
            Some(Act::Into(at)) => {
                let actions = quick.hits.get(at).map(|hit| self.quick_actions(&quick.items[hit.item]));
                if let Some(actions) = actions.filter(|actions| !actions.is_empty()) {
                    quick.enter(at, actions);
                }
            }
            Some(Act::Run(at)) => {
                let deed = quick.hits.get(at).map(|hit| quick.items[hit.item].deed.clone());
                if let Some(deed) = deed {
                    // Its row says at once that it is done, so the search stays.
                    let should_stay = matches!(deed, Deed::Pin(_));
                    if !should_stay {
                        self.toast = None;
                    }
                    let needs_window = deed.needs_window();
                    self.run_deed(ctx, deed);
                    if !should_stay {
                        let has_failed = self.toast.as_ref().is_some_and(|toast| toast.is_error);
                        if quick.is_visit && !needs_window && !has_failed {
                            self.hide_window(ctx);
                        }
                        return;
                    }
                    if let Some(origin) = &quick.origin {
                        quick.items = self.quick_actions(&origin.item);
                        quick.look();
                    }
                }
            }
        }
        if has_moved_on {
            ctx.request_repaint();
        }
        self.quick = Some(quick);
    }

    /// Tells when the items have to be collected anew.
    fn quick_sources(&self) -> Sources {
        let windows = self.windows_together().len();
        (self.is_loaded, self.now.sessions.len(), self.config.profiles.len(), windows, self.is_side_by_side())
    }

    fn quick_items(&self) -> Vec<Item> {
        let mut items: Vec<Item> = Vec::with_capacity(self.now.sessions.len() * 2 + 20);
        for profile in &self.config.profiles {
            let status = self.now.statuses.get(&profile.id);
            let org = status.and_then(|s| s.identity.org.as_deref());
            let state = match status {
                Some(status) if status.is_running => self.windows.whereabouts(&profile.id),
                Some(_) => tr("Window closed", "Окно закрыто"),
                None => "",
            };
            let workspace = workspaces::shown(&self.now.workspaces, org).filter(|name| *name != profile.name);
            let item = Item::new(Group::Profiles, Mark::Badge(profile.id.clone()), &profile.name, Deed::Show(profile.id.clone()))
                .note(workspace.unwrap_or_default())
                .also(self.config.number(&profile.id).to_string())
                .end(state);
            items.push(item);
        }
        let name_of = |id: &str| self.config.get(id).map(|profile| profile.name.as_str()).unwrap_or_default();
        let mut folders: Vec<(&PathBuf, &str)> = Vec::new();
        for session in &self.now.sessions {
            let Some(profile) = session.profile.as_deref().filter(|id| self.config.get(id).is_some()) else { continue };
            let when = Local.timestamp_millis_opt(session.last_active).single().map(ago).unwrap_or_default();
            let deed = Deed::OpenSession(session.clone());
            let item = Item::new(Group::Sessions, Mark::Badge(profile.to_owned()), &session.title, deed);
            items.push(item.note(folder_name(&session.folder)).also(name_of(profile)).end(when));
            // Claude makes such folders itself, for sessions started without one.
            let is_scratch = session.folder.to_string_lossy().contains("scratch-workspaces");
            if !is_scratch && session.folder.file_name().is_some() && !folders.iter().any(|(folder, _)| **folder == session.folder) {
                folders.push((&session.folder, profile));
            }
        }
        for (folder, profile) in folders {
            // The newest session there tells whose folder it is.
            let deed = Deed::NewSession(profile.to_owned(), folder.clone());
            let place = folder.parent().map(short_path).unwrap_or_default();
            let item = Item::new(Group::Folders, Mark::Glyph(icons::FOLDER), folder_name(folder), deed);
            items.push(item.note(place).also(name_of(profile)));
        }
        items.extend(commands(self.windows_together().len(), self.is_side_by_side()));
        items
    }

    /// What can be done with a thing besides what Enter does, Enter's first.
    fn quick_actions(&self, item: &Item) -> Vec<Item> {
        let action = |glyph, title: String, deed| Item::new(Group::Actions, Mark::Glyph(glyph), title, deed);
        let name = |id: &str| self.config.get(id).map(|profile| profile.name.clone()).unwrap_or_default();
        let new_session = |profile: &str, folder: &Path| {
            let of = name(profile);
            let title = t!("New session in “{of}”", "Новая сессия в «{of}»");
            Item::new(Group::Actions, Mark::Badge(profile.to_owned()), title, Deed::NewSession(profile.to_owned(), folder.to_owned()))
        };
        let terminal = |profile: &str, folder: &Path| {
            let of = name(profile);
            let title = t!("Terminal in “{of}”", "Терминал в «{of}»");
            action(icons::TERMINAL, title, Deed::Terminal(profile.to_owned(), folder.to_owned())).note(folder_name(folder))
        };
        let show_folder =
            |folder: &Path| action(icons::FOLDER, tr("Show the folder", "Показать папку").into(), Deed::ShowFolder(folder.to_owned()));
        let others = |own: &str, folder: &Path| -> Vec<Item> {
            self.config.profiles.iter().filter(|p| p.id != own).map(|p| new_session(&p.id, folder)).collect()
        };
        match &item.deed {
            Deed::Show(id) => {
                let is_running = self.is_running(id);
                let show = if is_running { tr("Show the window", "Показать окно") } else { tr("Open the window", "Открыть окно") };
                let mut actions = vec![action(icons::OPEN, show.into(), Deed::Show(id.clone()))];
                let last = self.config.last_folder.clone().filter(|folder| folder.is_dir()).unwrap_or_else(home);
                actions.push(action(icons::TERMINAL, tr("New terminal", "Новый терминал").into(), Deed::Terminal(id.clone(), last.clone())).note(folder_name(&last)));
                let other = tr("New terminal in another folder…", "Новый терминал в другой папке…");
                actions.push(action(icons::NEW_FOLDER, other.into(), Deed::PickFolder(id.clone())));
                actions.push(action(LIMITS, tr("Limits", "Лимиты").into(), Deed::LimitsOf(id.clone())));
                let sign_in = tr("Sign in again or switch account", "Войти заново или сменить аккаунт");
                actions.push(action(icons::PERSON, sign_in.into(), Deed::SignIn(id.clone())));
                let edit = tr("Name, color, badge…", "Название, цвет, значок…");
                actions.push(action(icons::EDIT, edit.into(), Deed::Edit(id.clone())));
                if is_running {
                    actions.push(action(icons::CLOSE, close_label().into(), Deed::Close(id.clone())));
                }
                actions
            }
            Deed::OpenSession(session) => {
                let own = session.profile.as_deref().unwrap_or_default();
                let of = name(own);
                let mut actions = vec![
                    action(icons::OPEN, t!("Open in “{of}”", "Открыть в «{of}»"), Deed::OpenSession(session.clone())),
                    action(icons::READ, tr("Read here", "Прочитать здесь").into(), Deed::Read(session.clone())),
                ];
                let has_folder = session.folder.is_dir();
                if has_folder {
                    actions.push(terminal(own, &session.folder));
                    actions.push(show_folder(&session.folder));
                }
                let (glyph, pin) = if self.config.pinned.contains(&session.id) {
                    (icons::UNPIN, tr("Unpin", "Открепить"))
                } else {
                    (icons::PIN, tr("Pin to the top", "Закрепить вверху"))
                };
                actions.push(action(glyph, pin.into(), Deed::Pin(session.id.clone())));
                if has_folder {
                    actions.push(new_session(own, &session.folder));
                    actions.extend(others(own, &session.folder));
                }
                actions
            }
            Deed::NewSession(own, folder) => {
                let mut actions = vec![new_session(own, folder), terminal(own, folder), show_folder(folder)];
                actions.extend(others(own, folder));
                actions
            }
            _ => Vec::new(),
        }
    }

    fn run_deed(&mut self, ctx: &egui::Context, deed: Deed) {
        if let Deed::NewSession(_, folder) | Deed::Terminal(_, folder) | Deed::ShowFolder(folder) = &deed
            && !folder.is_dir()
        {
            self.say(tr("This folder is not there now", "Этой папки сейчас нет на месте"), true);
            return;
        }
        match deed {
            Deed::Show(id) => self.open(&id),
            Deed::PickFolder(id) => self.pick_folder(&id, ctx),
            Deed::SignIn(id) => self.log_in(&id),
            Deed::Edit(id) => self.edit_profile(&id),
            Deed::LimitsOf(id) => self.open_limits(Some(&id)),
            Deed::OpenSession(session) => self.open_session(&session),
            Deed::Read(session) => self.open_reader(&session),
            Deed::Pin(id) => {
                self.config.toggle_pin(&id);
                self.save();
            }
            Deed::NewSession(id, folder) => {
                if let Some(profile) = self.config.get(&id).cloned() {
                    self.reach(&profile, move |profile| claude::open_folder(profile, &folder));
                }
            }
            Deed::Terminal(id, folder) => self.terminal(&id, &folder),
            Deed::ShowFolder(folder) => self.show_folder(&folder),
            Deed::Close(id) => self.close_claude(&id),
            Deed::OpenAll => self.open_all(),
            Deed::SideBySide => self.put_side_by_side(),
            Deed::PutBack => self.put_windows_back(),
            Deed::AddProfile => self.add_profile(),
            Deed::Settings => self.open_settings(),
            Deed::Limits => self.open_limits(None),
            Deed::Theme(theme) => {
                self.config.theme = theme;
                theme::choose(ctx, theme);
                self.save();
            }
            Deed::Language(language) => {
                self.config.language = language;
                lang::apply(language);
                self.rebuild_tray();
                self.save();
            }
            Deed::ShowLog => self.show_log(),
            Deed::Quit => {
                self.is_quitting = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }

    fn quick_content(&mut self, ui: &mut Ui, quick: &mut Quick) -> Option<Act> {
        let p = palette(ui);
        ui.spacing_mut().item_spacing.y = 10.0;
        let wants_back = quick.origin.as_ref().is_some_and(|origin| self.quick_origin(ui, &origin.item, &p));
        let hint = match quick.origin {
            Some(_) => tr("What to do with it", "Что с этим сделать"),
            None => tr("Profile, session, folder or command", "Профиль, сессия, папка или команда"),
        };
        let edit = egui::TextEdit::singleline(&mut quick.query)
            .prefix(RichText::new(icons::SEARCH).font(icon(15.0)).color(p.dim))
            .id(field())
            .hint_text(hint)
            .font(plain(16.0))
            .margin(vec2(12.0, 9.0))
            .lock_focus(true)
            .desired_width(f32::INFINITY);
        let typed = ui.add(edit);
        if !typed.has_focus() {
            typed.request_focus();
        }
        if typed.changed() {
            quick.selected = 0;
            quick.look();
            quick.should_scroll = true;
        }
        // Always as tall, so that nothing jumps while the list changes; the line about whose
        // actions these are takes its place from the list.
        let taken = if quick.origin.is_some() { ORIGIN + ui.spacing().item_spacing.y } else { 0.0 };
        let height = (ui.ctx().content_rect().height() - 190.0).clamp(ROW * 5.0, 420.0) - taken;
        let area = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), height));
        let act = ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| self.quick_list(ui, quick, &p)).inner;
        ui.advance_cursor_after_rect(area);
        quick_footer(ui, quick, &p);
        if wants_back { Some(Act::Back) } else { act }
    }

    /// Whose actions these are; pressed, it leads back. Returns whether it was.
    fn quick_origin(&self, ui: &mut Ui, item: &Item, p: &Palette) -> bool {
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ORIGIN), Sense::click());
        let response = clickable(response, tr("Back", "Назад"));
        let middle = rect.center().y;
        let color = if response.hovered() { p.text } else { p.dim };
        ui.painter().text(pos2(rect.left() + 8.0, middle), Align2::CENTER_CENTER, BACK, icon(11.0), color);
        self.quick_mark(ui, pos2(rect.left() + 34.0, middle), &item.mark, p);
        let title = clip(ui, &item.title.shown, strong(14.0), p.text, rect.width() - 56.0);
        ui.painter().galley(pos2(rect.left() + 54.0, middle - title.size().y / 2.0), title, p.text);
        response.clicked()
    }

    fn quick_mark(&self, ui: &Ui, center: egui::Pos2, mark: &Mark, p: &Palette) {
        match mark {
            Mark::Badge(id) => {
                if let Some(profile) = self.config.get(id) {
                    small_bullet(ui.painter(), center, &self.config.badge(profile), hex(&profile.color), p);
                }
            }
            Mark::Glyph(glyph) => {
                ui.painter().text(center, Align2::CENTER_CENTER, glyph, icon(14.0), p.dim);
            }
        }
    }

    fn quick_list(&self, ui: &mut Ui, quick: &mut Quick, p: &Palette) -> Option<Act> {
        if quick.hits.is_empty() {
            ui.add_space(12.0);
            ui.label(RichText::new(tr("Nothing found", "Ничего не нашлось")).color(p.dim));
            return None;
        }
        // Each level scrolls for itself.
        let area = egui::ScrollArea::vertical().id_salt(("quick", quick.origin.is_some())).auto_shrink(false);
        area.show(ui, |ui| self.quick_rows(ui, quick, p)).inner
    }

    fn quick_rows(&self, ui: &mut Ui, quick: &mut Quick, p: &Palette) -> Option<Act> {
        let width = ui.available_width();
        let mut tops = Vec::with_capacity(quick.hits.len());
        let (mut y, mut last) = (0.0, None);
        for hit in &quick.hits {
            let group = quick.items[hit.item].group;
            if last != Some(group) && group != Group::Actions {
                y += HEADING;
            }
            last = Some(group);
            tops.push(y);
            y += ROW;
        }
        let (all, _) = ui.allocate_exact_size(vec2(width, y), Sense::hover());
        let row = |top: f32| Rect::from_min_size(all.min + vec2(0.0, top), vec2(width, ROW));

        let slide = if motion::is_on(ui.ctx()) && !std::mem::take(&mut quick.is_fresh) { 0.12 } else { 0.0 };
        let top = ui.ctx().animate_value_with_time(egui::Id::unique("quick highlight"), tops[quick.selected], slide);
        ui.painter().rect_filled(row(top), 8, p.raised);
        if std::mem::take(&mut quick.should_scroll) {
            // The heading over the first row comes along.
            let target = row(tops[quick.selected]);
            let target = if quick.selected == 0 { target.with_min_y(all.top()) } else { target };
            let how = if motion::is_on(ui.ctx()) { ui.style().scroll_animation } else { egui::style::ScrollAnimation::none() };
            ui.scroll_to_rect_animation(target, None, how);
        }

        let has_pointer_moved = ui.input(|input| input.pointer.delta() != egui::Vec2::ZERO);
        let mut act = None;
        let mut last = None;
        for i in 0..quick.hits.len() {
            let rect = row(tops[i]);
            let item = &quick.items[quick.hits[i].item];
            if last != Some(item.group) && item.group != Group::Actions {
                let at = pos2(rect.left() + 10.0, rect.top() - 11.0);
                ui.painter().text(at, Align2::LEFT_CENTER, item.group.name(), strong(12.5), p.dim);
            }
            last = Some(item.group);
            if !ui.is_rect_visible(rect) {
                continue;
            }
            let is_selected = i == quick.selected;
            let response = ui.interact(rect, field().with(i), Sense::click());
            response.widget_info(|| WidgetInfo::selected(Role::ListBoxOption, true, is_selected, &item.title.shown));
            if response.clicked() {
                act = Some(Act::Run(i));
            } else if response.secondary_clicked() && item.has_actions() {
                act = Some(Act::Into(i));
            }
            if is_selected {
                // The keys stay with the field; a screen reader follows the selection.
                ui.ctx().accesskit_node_builder(field(), |node| node.set_active_descendant(response.id.accesskit_id()));
            }
            self.quick_row(ui, rect, item, &quick.hits[i], !quick.query.trim().is_empty(), p);
            if is_selected && item.has_actions() && go(ui, rect, p) {
                act = Some(Act::Into(i));
            }
            // A list that moves under a pointer at rest must not take the selection along.
            if has_pointer_moved && response.contains_pointer() {
                quick.selected = i;
            }
        }
        act
    }

    fn quick_row(&self, ui: &Ui, rect: Rect, item: &Item, hit: &Hit, is_search: bool, p: &Palette) {
        let middle = rect.center().y;
        self.quick_mark(ui, pos2(rect.left() + 20.0, middle), &item.mark, p);
        let mut right = rect.right() - if item.has_actions() { 34.0 } else { 12.0 };
        if !item.end.is_empty() {
            let end = clip(ui, &item.end, plain(12.5), p.dim, 120.0);
            let at = pos2(right - end.size().x, middle - end.size().y / 2.0);
            right = at.x.min(right - 84.0) - 16.0;
            ui.painter().galley(at, end, p.dim);
        }
        let left = rect.left() + 40.0;
        let title = marked(ui, &item.title.shown, &hit.in_title, 14.0, p.text, is_search, p, (right - left) * 0.78);
        let note_room = right - left - title.size().x - 20.0;
        ui.painter().galley(pos2(left, middle - title.size().y / 2.0), title, p.text);
        if !item.note.shown.is_empty() && note_room > 40.0 {
            let note = marked(ui, &item.note.shown, &hit.in_note, 12.5, p.dim, false, p, note_room.min(260.0));
            ui.painter().galley(pos2(right - note.size().x, middle - note.size().y / 2.0), note, p.dim);
        }
    }

    /// Stands in the window's header and opens the quick search.
    pub(super) fn quick_button(&mut self, ui: &mut Ui) {
        const WITH_KEY: f32 = 212.0;
        const WITH_WORD: f32 = 104.0;
        const ICON: f32 = 32.0;
        let p = palette(ui);
        let name = tr("Search or run", "Поиск и команды");
        let key = ui.ctx().format_shortcut(&egui::KeyboardShortcut::new(Modifiers::COMMAND, Key::K));
        // The heading and its space stay clear.
        let room = ui.available_width() - 12.0;
        let width = [WITH_KEY, WITH_WORD].into_iter().find(|width| *width <= room).unwrap_or(ICON);
        let (rect, response) = ui.allocate_exact_size(vec2(width, 32.0), Sense::click());
        let response = clickable(response, name);
        let lift = ui.ctx().animate_bool(response.id, response.hovered());
        ui.painter().rect(rect, 7, p.panel.lerp_to_gamma(p.hover, lift), Stroke::new(1.0, p.line), StrokeKind::Inside);
        focus_ring(ui, rect, &response, &p);
        let middle = rect.center().y;
        ui.painter().text(pos2(rect.left() + 16.0, middle), Align2::CENTER_CENTER, icons::SEARCH, icon(13.0), p.dim);
        if width > ICON {
            let (words, end) = if width == WITH_KEY {
                (name, key_cap(ui, &key, pos2(rect.right() - 8.0, middle), &p).left())
            } else {
                (tr("Search", "Поиск"), rect.right())
            };
            let words = clip(ui, words, plain(13.0), p.dim, end - rect.left() - 36.0);
            ui.painter().galley(pos2(rect.left() + 30.0, middle - words.size().y / 2.0), words, p.dim);
        }
        let response = if width < WITH_KEY { response.on_hover_text(format!("{name} ({key})")) } else { response };
        if response.clicked() && !self.is_menu_open {
            self.open_quick();
        }
    }
}

/// The arrow at the end of a row: what Tab does, for the mouse.
fn go(ui: &Ui, row: Rect, p: &Palette) -> bool {
    let rect = Rect::from_center_size(pos2(row.right() - 18.0, row.center().y), vec2(28.0, 28.0));
    let response = clickable(ui.interact(rect, field().with("go"), Sense::click()), tr("Actions", "Действия"));
    let color = if response.hovered() { p.text } else { p.dim };
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, GO, icon(10.0), color);
    response.clicked()
}

/// One line of text in which the typed letters stand out.
#[expect(clippy::too_many_arguments)]
fn marked(
    ui: &Ui, text: &str, at: &[usize], size: f32, color: egui::Color32, is_search: bool, p: &Palette, width: f32,
) -> std::sync::Arc<egui::Galley> {
    let rest = if is_search { color.lerp_to_gamma(p.dim, 0.7) } else { color };
    let mut job = LayoutJob::default();
    let mut part = String::new();
    let mut is_typed = false;
    let mut add = |part: &mut String, is_typed: bool| {
        let format = if is_typed { TextFormat::simple(strong(size), p.text) } else { TextFormat::simple(plain(size), rest) };
        job.append(&std::mem::take(part), 0.0, format);
    };
    for (i, c) in text.chars().enumerate() {
        if at.contains(&i) != is_typed {
            add(&mut part, is_typed);
            is_typed = !is_typed;
        }
        part.push(c);
    }
    add(&mut part, is_typed);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    ui.painter().layout_job(job)
}

/// A key as it looks on a keyboard. `right` is the middle of its right edge.
fn key_cap(ui: &Ui, key: &str, right: egui::Pos2, p: &Palette) -> Rect {
    let text = clip(ui, key, plain(11.5), p.dim, 120.0);
    let size = vec2((text.size().x + 10.0).max(20.0), 19.0);
    let rect = Rect::from_min_size(pos2(right.x - size.x, right.y - size.y / 2.0), size);
    ui.painter().rect(rect, 4, p.raised, Stroke::new(1.0, p.rail.gamma_multiply(0.6)), StrokeKind::Inside);
    ui.painter().galley(rect.center() - text.size() / 2.0, text, p.dim);
    rect
}

/// The keys that work now.
fn quick_footer(ui: &mut Ui, quick: &Quick, p: &Palette) {
    let current = quick.current();
    let mut keys: Vec<(&str, &str)> = Vec::new();
    if let Some(item) = current {
        keys.push(("↑ ↓", tr("choose", "выбор")));
        keys.push(("Enter", verb(&item.deed)));
        if item.has_actions() {
            keys.push(("Tab", tr("actions", "действия")));
        }
    }
    if quick.origin.is_some() && quick.query.is_empty() {
        keys.push(("←", tr("back", "назад")));
    }
    keys.push(("Esc", tr("close", "закрыть")));
    let layout = Layout::left_to_right(Align::Center);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 20.0), layout, |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for (key, does) in keys {
            let width = clip(ui, key, plain(11.5), p.dim, 120.0).size().x + 10.0;
            let (rect, _) = ui.allocate_exact_size(vec2(width.max(20.0), 19.0), Sense::hover());
            key_cap(ui, key, rect.right_center(), p);
            ui.label(RichText::new(does).small().color(p.dim));
            ui.add_space(8.0);
        }
    });
}

fn verb(deed: &Deed) -> &'static str {
    match deed {
        Deed::Show(_) | Deed::OpenSession(_) => tr("open", "открыть"),
        Deed::NewSession(..) => tr("new session", "новая сессия"),
        _ => tr("run", "выполнить"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(group: Group, title: &str, note: &str) -> Item {
        Item::new(group, Mark::Glyph(""), title, Deed::Quit).note(note)
    }

    fn titles<'a>(items: &'a [Item], query: &str) -> Vec<&'a str> {
        search(items, query).iter().map(|hit| items[hit.item].title.shown.as_str()).collect()
    }

    #[test]
    fn every_word_has_to_be_found_somewhere() {
        let items = [
            item(Group::Sessions, "Fix the login redirect", "website"),
            item(Group::Sessions, "Fix the footer", "shop"),
        ];
        assert_eq!(titles(&items, "fix web"), ["Fix the login redirect"]);
        assert_eq!(titles(&items, "redirect fix"), ["Fix the login redirect"]);
        assert!(titles(&items, "fix bananas").is_empty());
    }

    #[test]
    fn the_group_with_the_best_hit_comes_first() {
        let items = [
            item(Group::Profiles, "Studio", ""),
            item(Group::Sessions, "Limits of the free plan", "studio"),
            item(Group::Commands, "Limits", ""),
        ];
        assert_eq!(titles(&items, "studio"), ["Studio", "Limits of the free plan"]);
        assert_eq!(titles(&items, "limits"), ["Limits", "Limits of the free plan"]);
    }

    #[test]
    fn a_title_goes_before_a_folder_of_the_same_name() {
        let items = [item(Group::Sessions, "Other work", "website"), item(Group::Sessions, "Website colors", "shop")];
        assert_eq!(titles(&items, "website"), ["Website colors", "Other work"]);
    }

    #[test]
    fn a_folder_that_starts_so_beats_letters_gathered_from_a_title() {
        let items = [item(Group::Sessions, "Port the shader to WGSL", "shaders"), item(Group::Sessions, "Fix the footer", "storefront")];
        assert_eq!(titles(&items, "sto"), ["Fix the footer", "Port the shader to WGSL"]);
    }

    #[test]
    fn commands_answer_to_both_languages() {
        let all = commands(0, false);
        assert_eq!(titles(&all, "настройки"), ["Settings"]);
        assert_eq!(titles(&all, "yfcnhjqrb"), ["Settings"]);
        assert_eq!(titles(&all, "settings"), ["Settings"]);
    }

    #[test]
    fn the_own_folder_is_written_as_a_tilde() {
        assert_eq!(short_path(&home()), "~");
        assert_eq!(short_path(&home().join("code")), Path::new("~").join("code").display().to_string());
    }

    #[test]
    fn windows_are_arranged_only_when_there_are_two() {
        assert!(titles(&commands(1, false), "side by side").is_empty());
        assert_eq!(titles(&commands(2, false), "side by side"), ["Side by side"]);
        assert_eq!(titles(&commands(2, true), "windows back"), ["Put the windows back"]);
    }

    #[test]
    fn the_first_look_is_short() {
        let mut items: Vec<Item> = (0..9).map(|n| item(Group::Sessions, &n.to_string(), "")).collect();
        items.push(item(Group::Folders, "website", ""));
        items.extend(commands(1, false));
        let shown = first_look(&items);
        assert_eq!(shown.iter().filter(|hit| items[hit.item].group == Group::Sessions).count(), 5);
        assert_eq!(shown.len(), 5 + 4);
    }

    #[test]
    fn a_few_hundred_items_are_searched_in_no_time() {
        let items: Vec<Item> =
            (0..800).map(|n| item(Group::Sessions, &format!("Fix the login redirect number {n} on every page"), "website")).collect();
        let start = std::time::Instant::now();
        assert_eq!(search(&items, "fix login page").len(), MOST_IN_GROUP);
        assert!(start.elapsed().as_millis() < 400, "{:?}", start.elapsed());
    }
}
