//! Profiles and settings, kept in `~/.perron`.
//!
//! Not in AppData: Windows gives processes inside the Claude app package a private copy of new
//! AppData files, so Perron and the mod would each see their own.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::{fs, io};

use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};

use crate::lang::{self, Language, tr};
use crate::links::Method;

pub fn home() -> PathBuf {
    let (name, fallback) = if cfg!(windows) { ("USERPROFILE", r"C:\") } else { ("HOME", "/") };
    std::env::var_os(name).map_or_else(|| fallback.into(), PathBuf::from)
}

/// Where programs keep their settings.
#[cfg(unix)]
pub fn config_dir() -> PathBuf {
    if cfg!(target_os = "macos") {
        return home().join("Library/Application Support");
    }
    std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| home().join(".config"), PathBuf::from)
}

/// Where a person's own programs, icons and fonts are.
#[cfg(target_os = "linux")]
pub fn data_home() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME").map_or_else(|| home().join(".local/share"), PathBuf::from)
}

pub fn perron_dir() -> PathBuf {
    std::env::var_os("PERRON_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".perron"))
}

/// Whether Perron makes something of this name in its folder. The program in `bin` is not meant.
fn is_own_name(name: &str) -> bool {
    const NAMES: [&str; 17] = [
        "config.json", "config.broken.json", "state.json", "workspaces.json", "links.log", "links.old.log",
        "told-limits.json", "updates.json", "updates", "perron.png", "lock", "show.sock", "mod", "terminals", "windows",
        "limits", "starts.log",
    ];
    // A crash can leave a file half written: `state.1234.tmp`, see `write_json`.
    let is_unfinished = |rest: &str| rest.split_once('.').is_some_and(|(stem, _)| NAMES.contains(&format!("{stem}.json").as_str()));
    NAMES.contains(&name) || name.strip_suffix(".tmp").is_some_and(is_unfinished)
}

/// What Perron has made in its folder besides the program: all that goes when it is removed with
/// its data. `PERRON_HOME` may name a folder with other things in it, and those stay.
pub fn own_entries(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = fs::read_dir(dir)?.collect::<io::Result<Vec<_>>>()?;
    Ok(entries.iter().filter(|e| e.file_name().to_str().is_some_and(is_own_name)).map(fs::DirEntry::path).collect())
}

/// Claude Code's shared folder: history, skills and settings.
pub fn claude_dir() -> PathBuf {
    home().join(".claude")
}

#[cfg(windows)]
pub fn env_dir(name: &str) -> PathBuf {
    std::env::var_os(name).map(PathBuf::from).unwrap_or_default()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    /// `#rrggbb`, the color of the profile's circle and track.
    pub color: String,
    /// One or two letters to show in the circle; `None` shows the profile's number.
    #[serde(default)]
    pub badge: Option<String>,
    /// The desktop app's data folder; `None` is the app's own.
    pub data_dir: Option<PathBuf>,
    /// `CLAUDE_CONFIG_DIR` of this profile's terminal.
    pub cli_dir: PathBuf,
    /// The account and workspace this profile is meant for, learned at its first sign-in.
    #[serde(default)]
    pub account: Option<String>,
    #[serde(default)]
    pub org: Option<String>,
}

impl Profile {
    /// Where the desktop app keeps this profile's data.
    pub fn data_path(&self) -> PathBuf {
        if let Some(dir) = &self.data_dir {
            return dir.clone();
        }
        // The app may have moved its own folder; take the one it wrote to last.
        #[cfg(unix)]
        let candidates = [config_dir().join("Claude")];
        #[cfg(windows)]
        let candidates = [
            env_dir("APPDATA").join("Claude"),
            env_dir("LOCALAPPDATA").join("Claude-Data"),
            env_dir("LOCALAPPDATA")
                .join(r"Packages\Claude_pzs8sxrjxfjjc\LocalCache\Roaming\Claude"),
        ];
        let written = |dir: &PathBuf| fs::metadata(dir.join("config.json")).and_then(|m| m.modified()).ok();
        candidates
            .iter()
            .filter_map(|dir| written(dir).map(|at| (at, dir)))
            .max_by_key(|(at, _)| *at)
            .map_or_else(|| candidates[0].clone(), |(_, dir)| dir.clone())
    }

    pub fn log_dir(&self) -> PathBuf {
        match &self.data_dir {
            Some(dir) => dir.join("logs"),
            #[cfg(windows)]
            None => env_dir("LOCALAPPDATA").join(r"Claude\Logs"),
            #[cfg(target_os = "macos")]
            None => home().join("Library/Logs/Claude"),
            #[cfg(target_os = "linux")]
            None => config_dir().join("Claude/logs"),
        }
    }

    /// The file where the terminal Claude notes which account it is signed in to.
    pub fn cli_state_file(&self) -> PathBuf {
        if self.cli_dir == claude_dir() { home().join(".claude.json") } else { self.cli_dir.join(".claude.json") }
    }
}

/// Colors a profile can be given with one click. A new profile gets the first one still free.
pub const COLORS: [&str; 8] =
    ["#f5b800", "#12a594", "#8e5bd0", "#e5673a", "#2f7de1", "#d64b7f", "#5a9e2f", "#6b7c8c"];

/// The longest name a profile can have, in characters.
pub const MAX_NAME: usize = 40;
pub const MAX_BADGE: usize = 2;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

/// What the headings of the session list are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Grouping {
    #[default]
    Day,
    Folder,
}

/// Whether things move on the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Motion {
    /// As the system is set: "show animations" in its accessibility settings.
    #[default]
    System,
    Full,
    Off,
}

/// What a person can change about a profile.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Looks {
    pub name: String,
    pub color: String,
    pub badge: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// In the order they are shown; the place in it is the profile's number.
    pub profiles: Vec<Profile>,
    /// Profiles taken off the list. Their folders and sign-ins stay on the disk, so any of them
    /// can come back.
    pub removed: Vec<Profile>,
    /// Ids of the sessions kept at the top of the list.
    pub pinned: Vec<String>,
    pub sessions_by: Grouping,
    pub language: Language,
    pub theme: Theme,
    pub hotkeys: bool,
    pub close_to_tray: bool,
    /// Every Claude opens with Perron, those added later too.
    pub open_all_on_start: bool,
    /// Ids of the profiles that open with Perron when not all do.
    pub open_on_start: Vec<String>,
    /// Ids of the profiles that "Open all" and "Side by side" leave alone.
    pub left_out: Vec<String>,
    /// The folder the last terminal was opened in.
    pub last_folder: Option<PathBuf>,
    /// Ctrl+Alt+K brings up the quick search from any program.
    pub summon_key: bool,
    pub motion: Motion,
    /// System notifications about the plans' limits.
    pub notify_limits: bool,
    /// Looks for a new version once a day.
    pub check_updates: bool,
    /// A frame in the profile's color around each Claude window.
    pub color_frames: bool,
    /// The first-run guide was finished or skipped.
    pub is_welcomed: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            profiles: Vec::new(),
            removed: Vec::new(),
            pinned: Vec::new(),
            sessions_by: Grouping::Day,
            language: Language::System,
            theme: Theme::System,
            hotkeys: true,
            close_to_tray: true,
            open_all_on_start: false,
            open_on_start: Vec::new(),
            left_out: Vec::new(),
            last_folder: None,
            summon_key: true,
            motion: Motion::System,
            notify_limits: true,
            check_updates: true,
            color_frames: false,
            // Only `first_run` asks for the guide: a file that doesn't mention it is not from a first start.
            is_welcomed: true,
        }
    }
}

/// There is a `config.json` that Perron couldn't read, and the profiles in it must not be lost.
static IS_UNREAD: AtomicBool = AtomicBool::new(false);

impl Config {
    /// One profile: the Claude that is already on this computer.
    pub(crate) fn first_run() -> Self {
        let main = Profile {
            id: "main".into(),
            name: tr("Main", "Основной").into(),
            color: COLORS[0].into(),
            badge: None,
            data_dir: None,
            cli_dir: perron_dir().join("terminals").join("main"),
            account: None,
            org: None,
        };
        Self { profiles: vec![main], is_welcomed: false, ..Self::default() }
    }

    pub fn path() -> PathBuf {
        perron_dir().join("config.json")
    }

    /// The saved settings, or the first ones when there are none. Also switches Perron to their
    /// language, since everything Perron does starts with this.
    pub fn load() -> Self {
        // Problems with the file itself are told in the system's language.
        lang::apply(Language::System);
        let config = Self::read();
        lang::apply(config.language);
        config
    }

    /// [`Config::load`] for the installer's windows, which leave no trace before they are told to:
    /// writes nothing, and has no profiles when nothing is saved.
    pub fn peek() -> Self {
        let saved = fs::read_to_string(Self::path()).ok().and_then(|text| serde_json::from_str::<Self>(&text).ok());
        let config = saved.unwrap_or_default();
        lang::apply(config.language);
        config
    }

    /// A file that doesn't parse is set aside, never overwritten.
    fn read() -> Self {
        let path = Self::path();
        match read_patiently(&path) {
            Ok(text) => match serde_json::from_str::<Self>(&text) {
                Ok(config) if !config.profiles.is_empty() => return config,
                _ => IS_UNREAD.store(true, Ordering::Relaxed),
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            // Not text, or shut to Perron.
            Err(_) => IS_UNREAD.store(true, Ordering::Relaxed),
        }
        let mut config = Self::first_run();
        config.adopt_existing_terminal_sign_in();
        let _ = config.save();
        config
    }

    /// A file that couldn't be read is set aside first. While that fails too, nothing is saved.
    pub fn save(&self) -> io::Result<()> {
        let path = Self::path();
        if IS_UNREAD.load(Ordering::Relaxed) {
            fs::rename(&path, path.with_extension("broken.json"))?;
            IS_UNREAD.store(false, Ordering::Relaxed);
        }
        write_json(&path, self)
    }

    /// `~/.claude` may already hold a terminal sign-in: the profile of that workspace keeps it.
    fn adopt_existing_terminal_sign_in(&mut self) {
        let Some(cli) = crate::claude::read_cli_account(&home().join(".claude.json")) else { return };
        let owner = self.profiles.iter_mut().find(|p| {
            let seen = crate::claude::read_identity(&p.data_path());
            seen.account.as_deref() == Some(cli.account.as_str()) && seen.org == cli.org
        });
        if let Some(owner) = owner {
            owner.cli_dir = claude_dir();
        }
    }

    pub fn get(&self, id: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    /// A profile whether it is on the list or was taken off it: its window may still be open.
    pub fn get_any(&self, id: &str) -> Option<&Profile> {
        self.profiles.iter().chain(&self.removed).find(|p| p.id == id)
    }

    /// A profile by its number, id or the start of its name.
    pub fn find(&self, asked: &str) -> Option<&Profile> {
        let asked = asked.trim().to_lowercase();
        if asked.is_empty() {
            return None;
        }
        if let Ok(n) = asked.parse::<usize>() {
            return self.profiles.get(n.checked_sub(1)?);
        }
        self.get(&asked).or_else(|| {
            let mut hits = self.profiles.iter().filter(|p| p.name.to_lowercase().starts_with(&asked));
            hits.next().filter(|_| hits.next().is_none())
        })
    }

    pub fn number(&self, id: &str) -> usize {
        self.profiles.iter().position(|p| p.id == id).map_or(0, |i| i + 1)
    }

    /// What stands in the profile's circle. A removed profile has no number, only a name.
    pub fn badge(&self, profile: &Profile) -> String {
        let shown = || match self.number(&profile.id) {
            0 => profile.name.chars().take(1).flat_map(char::to_uppercase).collect(),
            number => number.to_string(),
        };
        profile.badge.clone().unwrap_or_else(shown)
    }

    /// The first color no profile has yet.
    pub fn free_color(&self) -> &'static str {
        let is_free = |color: &&&str| !self.profiles.iter().any(|p| p.color == **color);
        COLORS.iter().find(is_free).unwrap_or(&COLORS[self.profiles.len() % COLORS.len()])
    }

    /// Adds a profile with new, empty folders and returns its id.
    pub fn add(&mut self, looks: &Looks) -> String {
        let windows = perron_dir().join("windows");
        // A folder left by an earlier profile holds that profile's sign-in, so its id is skipped too.
        let is_taken = |id: &String| {
            self.profiles.iter().chain(&self.removed).any(|p| p.id == *id) || windows.join(id).exists()
        };
        let id = (1..).map(|n| format!("claude-{n}")).find(|id| !is_taken(id)).expect("the numbers never end");
        self.profiles.push(Profile {
            id: id.clone(),
            name: String::new(),
            color: String::new(),
            badge: None,
            data_dir: Some(windows.join(&id)),
            cli_dir: perron_dir().join("terminals").join(&id),
            account: None,
            org: None,
        });
        self.dress(&id, looks);
        id
    }

    /// Gives a profile its name, color and badge. An empty name becomes "Claude" and the number.
    pub fn dress(&mut self, id: &str, looks: &Looks) {
        let number = self.number(id);
        let Some(profile) = self.profiles.iter_mut().find(|p| p.id == id) else { return };
        let name: String = looks.name.trim().chars().take(MAX_NAME).collect();
        profile.name = if name.is_empty() { format!("Claude {number}") } else { name };
        profile.color = looks.color.clone();
        let badge: String = looks.badge.trim().chars().take(MAX_BADGE).collect();
        profile.badge = (!badge.is_empty()).then_some(badge);
    }

    /// Takes a profile off the list. Nothing on the disk changes. The last one stays: without
    /// profiles Perron has nowhere to send a link.
    pub fn remove(&mut self, id: &str) -> bool {
        let Some(i) = self.profiles.iter().position(|p| p.id == id) else { return false };
        if self.profiles.len() == 1 {
            return false;
        }
        let profile = self.profiles.remove(i);
        self.removed.push(profile);
        true
    }

    /// Puts a removed profile back, at the end of the list.
    pub fn restore(&mut self, id: &str) {
        if let Some(i) = self.removed.iter().position(|p| p.id == id) {
            let profile = self.removed.remove(i);
            self.profiles.push(profile);
        }
    }

    /// Moves a profile up (`-1`) or down (`1`) the list, which also changes its number.
    pub fn shift(&mut self, id: &str, by: isize) {
        let Some(from) = self.profiles.iter().position(|p| p.id == id) else { return };
        if let Some(to) = from.checked_add_signed(by).filter(|to| *to < self.profiles.len()) {
            self.profiles.swap(from, to);
        }
    }

    pub fn opens_on_start(&self, id: &str) -> bool {
        self.open_on_start.iter().any(|open| open == id) || self.open_all_on_start && !self.is_left_out(id)
    }

    pub fn set_open_on_start(&mut self, id: &str, should_open: bool) {
        if std::mem::take(&mut self.open_all_on_start) {
            self.open_on_start = self.together().map(|p| p.id.clone()).collect();
        }
        self.open_on_start.retain(|open| open != id);
        if should_open {
            self.open_on_start.push(id.to_owned());
        }
    }

    pub fn is_left_out(&self, id: &str) -> bool {
        self.left_out.iter().any(|out| out == id)
    }

    /// The profiles that open together and stand side by side.
    pub fn together(&self) -> impl Iterator<Item = &Profile> {
        self.profiles.iter().filter(|p| !self.is_left_out(&p.id))
    }

    /// One left out doesn't open with Perron either, unless that is chosen for it afterwards.
    pub fn set_left_out(&mut self, id: &str, is_out: bool) {
        self.left_out.retain(|out| out != id);
        if is_out {
            self.left_out.push(id.to_owned());
            self.open_on_start.retain(|open| open != id);
        }
    }

    pub fn toggle_pin(&mut self, session: &str) {
        match self.pinned.iter().position(|id| id == session) {
            Some(i) => drop(self.pinned.remove(i)),
            None => self.pinned.push(session.to_owned()),
        }
    }
}

/// A sign-in answer Perron delivered.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub at: DateTime<Local>,
    pub method: Method,
    /// A person picked the window, so it may be the wrong one.
    #[serde(default)]
    pub by_hand: bool,
}

/// A sign-in link that came before.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Seen {
    /// Tells the link apart from others without holding its code.
    pub link: String,
    /// The profile it goes to again; `None` when a person was asked.
    pub to: Option<String>,
}

/// How many links are remembered: far more than anyone has old tabs of.
const MAX_SEEN: usize = 100;

/// What the link handler remembers between runs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    #[serde(default)]
    pub answers: BTreeMap<String, Answer>,
    /// The latest links, the newest last.
    #[serde(default)]
    pub seen: Vec<Seen>,
    /// The profile whose "Sign in" was pressed in Perron, and when.
    #[serde(default)]
    pub intent: Option<(String, DateTime<Local>)>,
    /// What went wrong with the last link, until one arrives.
    #[serde(default)]
    pub failure: Option<String>,
    /// Perron in the tray has already said that its window can't open.
    #[serde(default)]
    pub is_told_no_window: bool,
}

impl State {
    fn path() -> PathBuf {
        perron_dir().join("state.json")
    }

    pub fn load() -> Self {
        read_patiently(&Self::path())
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> io::Result<()> {
        write_json(&Self::path(), self)
    }

    /// Remembers where a link goes if it comes again.
    pub fn note_link(&mut self, link: String, to: Option<String>) {
        self.seen.retain(|seen| seen.link != link);
        self.seen.push(Seen { link, to });
        self.seen.drain(..self.seen.len().saturating_sub(MAX_SEEN));
    }
}

fn read_patiently(path: &Path) -> io::Result<String> {
    patiently(|| fs::read_to_string(path))
}

/// Reads a file that another program may be replacing, or a virus scanner holding, right now.
pub fn patiently<T>(read: impl Fn() -> io::Result<T>) -> io::Result<T> {
    for _ in 0..20 {
        match read() {
            Err(e) if !matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::InvalidData) => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            other => return other,
        }
    }
    read()
}

pub fn write_json(path: &Path, value: &impl Serialize) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&temp, serde_json::to_vec_pretty(value)?)
        .and_then(|()| fs::rename(&temp, path))
        .inspect_err(|_| drop(fs::remove_file(&temp)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn three() -> Config {
        let mut config = Config::first_run();
        for name in ["Work One", "Work Two"] {
            let color = config.free_color().into();
            config.add(&Looks { name: name.into(), color, badge: String::new() });
        }
        config
    }

    fn names(config: &Config) -> Vec<&str> {
        config.profiles.iter().map(|p| p.name.as_str()).collect()
    }

    #[test]
    fn only_what_perron_made_counts_as_its_own() {
        for name in ["config.json", "windows", "links.old.log", "state.1234.tmp", "told-limits.7.tmp"] {
            assert!(is_own_name(name), "{name}");
        }
        for name in ["bin", "report.docx", "photos", "notes.1.tmp", "state.json.bak", ""] {
            assert!(!is_own_name(name), "{name}");
        }
    }

    #[test]
    fn profiles_are_found_by_number_id_and_name() {
        let config = three();
        assert_eq!(config.find("2").unwrap().name, "Work One");
        assert_eq!(config.find("MAIN").unwrap().id, "main");
        assert_eq!(config.find("work t").unwrap().name, "Work Two");
        assert!(config.find("Work").is_none(), "two profiles match, so neither is taken");
        assert!(config.find("0").is_none());
        assert!(config.find("9").is_none());
        assert!(config.find(" ").is_none());
    }

    #[test]
    fn every_profile_has_its_own_folders_and_color() {
        let config = three();
        for (i, a) in config.profiles.iter().enumerate() {
            for b in &config.profiles[i + 1..] {
                assert_ne!(a.id, b.id);
                assert_ne!(a.data_path(), b.data_path());
                assert_ne!(a.cli_dir, b.cli_dir);
                assert_ne!(a.log_dir(), b.log_dir());
                assert_ne!(a.color, b.color);
            }
        }
    }

    #[test]
    fn a_removed_profile_keeps_its_folder_to_itself() {
        let mut config = three();
        let gone = config.profiles[1].clone();
        assert!(config.remove(&gone.id));
        let new = config.add(&Looks::default());
        assert_ne!(new, gone.id, "a new profile must not open the old one's sign-in");
        assert_eq!(config.badge(&gone), "W", "it has no number any more");
        assert_eq!(names(&config), ["Main", "Work Two", "Claude 3"]);
        config.restore(&gone.id);
        assert_eq!(config.profiles.last(), Some(&gone));
        assert!(config.removed.is_empty());
    }

    #[test]
    fn the_last_profile_stays() {
        let mut config = Config::first_run();
        assert!(!config.remove("main"));
        assert_eq!(config.profiles.len(), 1);
    }

    #[test]
    fn profiles_change_places_within_the_list() {
        let mut config = three();
        config.shift("main", -1);
        config.shift("main", 1);
        assert_eq!(names(&config), ["Work One", "Main", "Work Two"]);
        assert_eq!(config.number("main"), 2);
    }

    #[test]
    fn names_and_badges_are_tidied() {
        let mut config = Config::first_run();
        config.dress("main", &Looks { name: "  Home ".into(), color: "#010203".into(), badge: " abc".into() });
        let main = config.profiles[0].clone();
        assert_eq!((main.name.as_str(), config.badge(&main).as_str()), ("Home", "ab"));
        config.dress("main", &Looks { name: " ".into(), ..Looks::default() });
        let main = config.profiles[0].clone();
        assert_eq!((main.name.as_str(), config.badge(&main).as_str()), ("Claude 1", "1"));
    }

    #[test]
    fn leaving_one_out_of_all_keeps_the_others_opening() {
        let mut config: Config = serde_json::from_str(r#"{"open_all_on_start":true}"#).unwrap();
        config.profiles = three().profiles;
        assert!(config.profiles.iter().all(|p| config.opens_on_start(&p.id)));
        config.set_open_on_start("main", false);
        assert!(!config.open_all_on_start && !config.opens_on_start("main"));
        assert_eq!(config.open_on_start.len(), 2);
        config.set_open_on_start("main", true);
        config.set_open_on_start("main", true);
        assert_eq!(config.open_on_start.len(), 3);
    }

    #[test]
    fn one_left_out_opens_only_when_asked_for() {
        let mut config: Config = serde_json::from_str(r#"{"open_all_on_start":true}"#).unwrap();
        config.profiles = three().profiles;
        config.set_left_out("main", true);
        config.set_left_out("main", true);
        assert_eq!(config.left_out, ["main"]);
        assert!(config.together().count() == 2 && config.together().all(|p| p.id != "main"));
        assert!(!config.opens_on_start("main") && config.opens_on_start(&config.profiles[1].id));
        // Its own switch still opens it with Perron, and the others go on doing so.
        config.set_open_on_start("main", true);
        assert!(config.profiles.iter().all(|p| config.opens_on_start(&p.id)));
        assert!(config.is_left_out("main"));
        config.set_left_out("main", false);
        assert_eq!(config.together().count(), 3);
    }

    #[test]
    fn a_file_that_cannot_be_replaced_leaves_nothing_beside_it() {
        let dir = std::env::temp_dir().join(format!("perron-write-{}", std::process::id()));
        // No file takes the place of a folder that has something in it.
        let path = dir.join("config.json");
        fs::create_dir_all(path.join("x")).unwrap();
        assert!(write_json(&path, &1).is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn settings_of_an_older_perron_still_load() {
        let old = r##"{"profiles":[{"id":"a","name":"A","color":"#fff","data_dir":null,"cli_dir":"c"}],"hotkeys":false}"##;
        let config: Config = serde_json::from_str(old).unwrap();
        assert_eq!((config.profiles.len(), config.hotkeys, config.close_to_tray), (1, false, true));
    }
}
