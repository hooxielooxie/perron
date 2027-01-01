//! The Claude windows and terminals themselves: which run, who is signed in, how to start one.

use std::ffi::OsString;
use std::path::Path;
#[cfg(windows)]
use std::path::PathBuf;
use std::time::Duration;
use std::{fs, io, thread};

use chrono::{DateTime, Local, TimeZone};
use serde_json::Value;

use crate::config::{Config, Profile, claude_dir};
#[cfg(windows)]
use crate::config::{env_dir, home};
use crate::lang::tr;
use crate::limits::{self, Forecast, Outlook, Point};
use crate::{t, win};
#[cfg(unix)]
use win::{has_desktop, show_terminal, start_desktop, terminal_script};

/// Where people get Claude Desktop.
pub const DOWNLOAD_PAGE: &str = "https://claude.ai/download";

/// Where a terminal's script passes its own arguments on to Claude.
const ARGUMENTS: &str = if cfg!(windows) { "%*" } else { r#""$@""# };

/// The app's own start command. Its folder changes with every update; this path doesn't.
#[cfg(windows)]
fn desktop_command() -> PathBuf {
    env_dir("LOCALAPPDATA").join(r"Microsoft\WindowsApps\claude-desktop.exe")
}

/// Whether Claude Desktop is on this computer.
pub fn is_installed() -> bool {
    // Lets a debug build be looked at in both states.
    #[cfg(debug_assertions)]
    if let Some(pretend) = std::env::var("PERRON_HAS_CLAUDE").ok().filter(|pretend| !pretend.is_empty()) {
        return pretend == "1";
    }
    has_desktop()
}

#[cfg(windows)]
fn has_desktop() -> bool {
    // The command is an app alias: `exists` can't follow it, so ask for the entry itself.
    desktop_command().symlink_metadata().is_ok()
}

pub fn not_installed() -> &'static str {
    tr("Claude Desktop is not installed", "Claude Desktop не установлен")
}

/// The switch that opens this profile's window rather than the app's default one.
fn window_args(profile: &Profile) -> Vec<OsString> {
    profile
        .data_dir
        .iter()
        .map(|dir| {
            let mut arg = OsString::from("--user-data-dir=");
            arg.push(dir);
            arg
        })
        .collect()
}

#[cfg(windows)]
fn start_desktop(args: &[OsString]) -> io::Result<()> {
    if !has_desktop() {
        return Err(io::Error::new(io::ErrorKind::NotFound, not_installed()));
    }
    let is_first = !args.iter().any(|arg| arg.to_string_lossy().starts_with("--user-data-dir="));
    let _way = is_first.then(crate::door::step_aside);
    win::let_come_forward();
    win::spawn_detached(&desktop_command(), args, Some(&home())).map(drop)
}

/// Starts the first Claude with the arguments of a start that Perron has taken at its door.
#[cfg(windows)]
pub fn let_in(args: &[OsString]) -> io::Result<()> {
    start_desktop(args)
}

/// Gives these arguments to the profile's Claude, if it runs, and says whether it took them.
#[cfg(windows)]
fn hand_over(profile: &Profile, args: &[OsString]) -> bool {
    win::hand_over(&profile.data_path(), &desktop_command(), args, &home())
}

/// Here a second start is quick, or the system itself hands links over.
#[cfg(unix)]
fn hand_over(_: &Profile, _: &[OsString]) -> bool {
    false
}

/// The profile's window, if it is on the screen or minimized.
pub fn window_of(profile: &Profile) -> Option<isize> {
    let pid = win::pid_for_data_dir(&profile.data_path())?;
    win::app_windows().into_iter().find(|w| w.pid == pid).map(|w| w.hwnd)
}

/// Shows the profile's window, starting Claude if it isn't running. `tend` belongs after it.
pub fn open(profile: &Profile) -> io::Result<()> {
    if window_of(profile).is_some_and(win::bring_forward) {
        return Ok(());
    }
    // Closed, or hidden in the tray: a start asks the running one to show itself.
    let args = window_args(profile);
    if hand_over(profile, &args) { Ok(()) } else { start_desktop(&args) }
}

fn link_args(profile: &Profile, link: &str) -> Vec<OsString> {
    let mut args = window_args(profile);
    args.push("--".into());
    args.push(link.into());
    args
}

/// Opens a link in the profile's window the way the system does it, with a start of Claude. A
/// sign-in's answer goes this way: it must arrive even if a new Claude no longer knows the quick one.
pub fn open_link(profile: &Profile, link: &str) -> io::Result<()> {
    // Windows lets only the program that was clicked in bring a window forward, so not Claude.
    window_of(profile).map(win::bring_forward);
    start_desktop(&link_args(profile, link))
}

/// Opens a link to a place in Claude, such as a session, at once if the profile's Claude runs.
/// `tend` belongs after it.
pub fn go_to(profile: &Profile, link: &str) -> io::Result<()> {
    window_of(profile).map(win::bring_forward);
    if hand_over(profile, &link_args(profile, link)) { Ok(()) } else { open_link(profile, link) }
}

/// Notes which processes of Claude there still are while Windows doesn't start another: an update waits
/// for all of them to end, so one of these may be what holds it up.
pub fn note_stuck_start() {
    #[cfg(windows)]
    {
        use std::io::Write;
        let left: Vec<String> = win::claude_processes()
            .into_iter()
            .map(|p| format!("{} (from {}, runs for {} s)", p.pid, p.parent, p.age.as_secs()))
            .collect();
        let left = if left.is_empty() { "none".to_owned() } else { left.join(", ") };
        let path = crate::config::perron_dir().join("starts.log");
        if let Ok(mut log) = fs::OpenOptions::new().create(true).append(true).open(path) {
            let now = Local::now().format("%Y-%m-%d %H:%M:%S");
            let _ = writeln!(log, "{now}  Windows holds Claude back; its processes still there: {left}");
        }
    }
}

/// Sees to it that a window just opened comes forward and shows something. Waits for Claude, so
/// call it off the UI thread. One that starts anew needs no help.
pub fn tend(profile: &Profile) {
    if !cfg!(windows) || !is_running(profile) {
        return;
    }
    for i in 0..80 {
        if let Some(window) = window_of(profile) {
            if i > 0 {
                win::bring_forward(window);
            }
            return win::wake(window);
        }
        thread::sleep(Duration::from_millis(100));
    }
}

/// Opens a new Claude Code session in `folder`, in the profile's window.
pub fn open_folder(profile: &Profile, folder: &Path) -> io::Result<()> {
    let mut link = url::Url::parse("claude://code/new").expect("a fixed link");
    link.query_pairs_mut().append_pair("folder", &folder.to_string_lossy());
    go_to(profile, link.as_str())
}

/// The profile whose window was in front most recently.
pub fn last_used(config: &Config) -> Option<String> {
    let pids: Vec<(u32, &str)> = config
        .profiles
        .iter()
        .filter_map(|p| Some((win::pid_for_data_dir(&p.data_path())?, p.id.as_str())))
        .collect();
    win::app_windows()
        .iter()
        .find_map(|w| pids.iter().find(|(pid, _)| *pid == w.pid))
        .or(pids.first())
        .map(|(_, id)| (*id).to_owned())
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Identity {
    pub account: Option<String>,
    pub org: Option<String>,
    /// Claude would like a new sign-in for one of its tokens. The window works on with the others,
    /// so nobody has to do anything, but it may ask for a sign-in while someone is signed in.
    pub wants_new_sign_in: bool,
}

/// Who a window is signed in as. Takes only the ids, and of the stored tokens only whether there are any.
pub fn read_identity(data_dir: &Path) -> Identity {
    let Some(json) = read_json(&data_dir.join("config.json")) else { return Identity::default() };
    let filled = |key: &str| json.get(key).is_some_and(|v| !v.is_null() && v.as_str() != Some(""));
    if !filled("oauth:tokenCacheV2") && !filled("oauth:tokenCache") {
        return Identity::default();
    }
    let text = |key: &str| json.get(key).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned);
    Identity {
        account: text("lastKnownAccountUuid"),
        org: text("lastActiveOrgUuid"),
        wants_new_sign_in: filled("oauth:staleSessionLatch"),
    }
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

#[derive(Clone, Debug, PartialEq)]
pub struct CliAccount {
    pub account: String,
    pub org: Option<String>,
    pub org_name: Option<String>,
}

pub fn read_cli_account(state_file: &Path) -> Option<CliAccount> {
    let json = read_json(state_file)?;
    let signed_in = json.get("oauthAccount")?;
    let text = |key: &str| signed_in.get(key).and_then(Value::as_str).map(str::to_owned);
    Some(CliAccount { account: text("accountUuid")?, org: text("organizationUuid"), org_name: text("organizationName") })
}

/// Percent of the plan's limits used, as last measured.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Usage {
    pub five_hours: Option<u8>,
    pub week: Option<u8>,
    pub at: DateTime<Local>,
    /// What the measurements before it tell about what comes next.
    pub outlook: Outlook,
}

/// Every measurement of this workspace's limits: those the app keeps for about two weeks, and Perron's own.
pub fn usage_history(data_dir: &Path, org: &str, now: DateTime<Local>) -> Vec<Point> {
    let bytes = fs::read(data_dir.join("plan-usage-history.json")).unwrap_or_default();
    let now = now.timestamp_millis();
    limits::merged(limits::history(&bytes, org, now), limits::noted(org), now)
}

fn usage_from(history: &[Point], now: DateTime<Local>) -> Option<Usage> {
    let outlook = Outlook::of(history, now.timestamp_millis());
    // A limit whose time is over has no number: the last one described what has been reset.
    let percent = |level: Option<limits::Level>| level?.used.map(|v| v.round() as u8);
    let (five_hours, week) = (percent(outlook.five_hours), percent(outlook.week));
    let at = Local.timestamp_millis_opt(history.last()?.at).single()?;
    (five_hours.is_some() || week.is_some()).then_some(Usage { five_hours, week, at, outlook })
}

impl Usage {
    /// Whether the figures may have changed since. One used up stays so until its known end.
    pub fn is_old(&self, now: DateTime<Local>) -> bool {
        let levels = [self.outlook.five_hours, self.outlook.week];
        let is_settled = levels.into_iter().flatten().any(|l| l.forecast == Forecast::Reached && l.resets.is_some());
        !is_settled && (now - self.at).num_milliseconds() > limits::GAP
    }
}

pub fn is_running(profile: &Profile) -> bool {
    win::pid_for_data_dir(&profile.data_path()).is_some() || pretends_to_run(&profile.id)
}

/// Whether the profile's window may be asking for a sign-in while it is open.
pub fn may_ask_to_sign_in(profile: &Profile) -> bool {
    let identity = read_identity(&profile.data_path());
    identity.account.is_none() || identity.wants_new_sign_in
}

/// Everything a profile's card shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    pub is_running: bool,
    pub identity: Identity,
    pub usage: Option<Usage>,
    pub cli: Option<CliAccount>,
}

pub fn status(profile: &Profile) -> Status {
    let data = profile.data_path();
    let identity = read_identity(&data);
    let now = Local::now();
    Status {
        is_running: is_running(profile),
        usage: identity.org.as_deref().and_then(|org| usage_from(&usage_history(&data, org, now), now)),
        cli: read_cli_account(&profile.cli_state_file()),
        identity,
    }
}

/// Lets a debug build show windows as open with no Claude around.
fn pretends_to_run(_id: &str) -> bool {
    #[cfg(debug_assertions)]
    if let Ok(ids) = std::env::var("PERRON_RUNNING") {
        return ids.split(',').any(|id| id == _id);
    }
    false
}

/// Makes the profile's terminal folder. Sign-ins stay apart; history and skills are shared, so
/// one Claude can still read what another one did.
fn prepare_cli_dir(profile: &Profile) -> io::Result<()> {
    if profile.cli_dir == claude_dir() {
        return Ok(());
    }
    fs::create_dir_all(&profile.cli_dir)?;
    for name in ["projects", "skills"] {
        let shared = claude_dir().join(name);
        let link = profile.cli_dir.join(name);
        if !shared.is_dir() || link.symlink_metadata().is_ok() {
            continue;
        }
        win::link_folder(&link, &shared).map_err(|_| io::Error::other(t!("could not link the folder {name}", "не удалось связать папку {name}")))?;
    }
    Ok(())
}

/// The script a terminal tab runs. It sets the profile's folder itself, because Windows Terminal
/// may open the tab in a process that never sees Perron's variables.
#[cfg(windows)]
fn terminal_script(profile: &Profile) -> String {
    let mut lines = vec!["@echo off".to_owned(), "chcp 65001 >nul".to_owned()];
    // Whatever Claude variables the terminal was started with belong to some other sign-in.
    lines.push(r#"for /f "delims==" %%v in ('set CLAUDE 2^>nul') do set "%%v=""#.to_owned());
    lines.push(r#"for /f "delims==" %%v in ('set ANTHROPIC 2^>nul') do set "%%v=""#.to_owned());
    // Within quotes only the percent sign means something to a script.
    let quoted = |path: &Path| path.display().to_string().replace('%', "%%");
    if profile.cli_dir == claude_dir() {
        lines.push("claude %*".to_owned());
    } else {
        lines.push(format!("set \"CLAUDE_CONFIG_DIR={}\"", quoted(&profile.cli_dir)));
        lines.push(format!("claude --settings \"{}\" %*", quoted(&claude_dir().join("settings.json"))));
    }
    lines.join("\r\n") + "\r\n"
}

/// [`terminal_script`] that goes on with a recorded session, in a copy of it.
fn resume_script(profile: &Profile, transcript_id: &str) -> io::Result<String> {
    // The id becomes part of a command, so nothing but a bare id may pass.
    if transcript_id.starts_with("local_") || !crate::links::is_session_id(transcript_id) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, tr("this is not a session’s id", "это не идентификатор сессии")));
    }
    Ok(terminal_script(profile).replace(ARGUMENTS, &format!("--resume {transcript_id} --fork-session")))
}

/// Opens a terminal tab with Claude Code signed in as this profile.
pub fn open_terminal(profile: &Profile, folder: &Path) -> io::Result<()> {
    run_in_terminal(profile, folder, &profile.id, &terminal_script(profile))
}

/// Goes on with a session as this profile, whichever profile it was started in.
pub fn resume_in_terminal(profile: &Profile, folder: &Path, transcript_id: &str) -> io::Result<()> {
    let script = resume_script(profile, transcript_id)?;
    run_in_terminal(profile, folder, &format!("{}-resume", profile.id), &script)
}

fn run_in_terminal(profile: &Profile, folder: &Path, script_name: &str, text: &str) -> io::Result<()> {
    if !folder.is_dir() {
        let folder = folder.display();
        return Err(io::Error::new(io::ErrorKind::NotFound, t!("no folder {folder}", "нет папки {folder}")));
    }
    prepare_cli_dir(profile)?;
    show_terminal(profile, folder, script_name, text)
}

#[cfg(windows)]
fn show_terminal(profile: &Profile, folder: &Path, script_name: &str, text: &str) -> io::Result<()> {
    let scripts = crate::config::perron_dir().join("terminals");
    fs::create_dir_all(&scripts)?;
    let script = scripts.join(format!("{script_name}.cmd"));
    fs::write(&script, text)?;

    // `;` separates commands on wt's command line. In a path it can be escaped; a title does without it.
    let tab: Vec<OsString> = vec![
        "-w".into(),
        "0".into(),
        "new-tab".into(),
        "--title".into(),
        profile.name.replace(';', ",").into(),
        "--suppressApplicationTitle".into(),
        "--tabColor".into(),
        profile.color.clone().into(),
        "-d".into(),
        folder.to_string_lossy().replace(';', r"\;").into(),
        "cmd".into(),
        "/k".into(),
        // Without it cmd takes the quotes off a path with parentheses, and then finds no such file.
        "call".into(),
        script.clone().into(),
    ];
    let terminal = env_dir("LOCALAPPDATA").join(r"Microsoft\WindowsApps\wt.exe");
    if terminal.symlink_metadata().is_ok() {
        return win::spawn_detached(&terminal, &tab, Some(folder)).map(drop);
    }
    let console: Vec<OsString> = ["/c", "start", "", "cmd", "/k", "call"].map(OsString::from).into_iter().chain([script.into()]).collect();
    win::spawn_detached(Path::new("cmd.exe"), &console, Some(folder)).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::path::PathBuf;

    fn profile(data_dir: Option<&str>, cli_dir: PathBuf) -> Profile {
        Profile {
            id: "x".into(),
            name: "X".into(),
            color: "#000000".into(),
            badge: None,
            data_dir: data_dir.map(PathBuf::from),
            cli_dir,
            account: None,
            org: None,
        }
    }

    #[test]
    fn only_extra_windows_name_their_folder() {
        assert!(window_args(&profile(None, "c".into())).is_empty());
        assert_eq!(window_args(&profile(Some(r"C:\a b"), "c".into())), [OsString::from(r"--user-data-dir=C:\a b")]);
    }

    #[cfg(windows)]
    #[test]
    fn a_terminal_keeps_its_sign_in_apart() {
        let own = terminal_script(&profile(None, r"C:\p\work-b".into()));
        assert!(own.contains(r#"set "CLAUDE_CONFIG_DIR=C:\p\work-b""#));
        assert!(own.find("set ANTHROPIC").unwrap() < own.find("CLAUDE_CONFIG_DIR").unwrap());
        assert!(!terminal_script(&profile(None, claude_dir())).contains("CLAUDE_CONFIG_DIR"));
        let odd = terminal_script(&profile(None, r"C:\a b\R&D ^ 100%TEMP%".into()));
        assert!(odd.contains(r#"set "CLAUDE_CONFIG_DIR=C:\a b\R&D ^ 100%%TEMP%%""#), "{odd}");
    }

    #[test]
    fn a_session_goes_on_in_a_copy_under_another_sign_in() {
        let work = profile(None, r"C:\p\work-b".into());
        let id = "01234567-89ab-4def-8123-456789abcdef";
        let script = resume_script(&work, id).unwrap();
        assert!(script.contains(&format!("--resume {id} --fork-session{}", if cfg!(windows) { "\r\n" } else { "\n" })), "{script}");
        assert!(script.contains("CLAUDE_CONFIG_DIR=") && script.contains(r"C:\p\work-b"));
        assert!(!script.contains(ARGUMENTS));
        for bad in ["", "x & calc", "local_01234567-89ab-4def-8123-456789abcdef"] {
            assert!(resume_script(&work, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn usage_is_of_the_open_workspace_and_fresh() {
        let hour = 3_600_000;
        let file = format!(
            r#"{{"version":2,"samples":[{{"t":{},"org":"a","u":{{"fh":64,"sd":52}}}},{{"t":{},"org":"b","u":{{}}}}]}}"#,
            100 * hour,
            100 * hour
        );
        let at = |h: i64| Local.timestamp_millis_opt(h * hour).unwrap();
        let usage = |org: &str, now| usage_from(&limits::history(file.as_bytes(), org, i64::MAX / 2), now);
        let fresh = usage("a", at(101)).unwrap();
        assert_eq!((fresh.five_hours, fresh.week), (Some(64), Some(52)));
        let later = usage("a", at(110)).unwrap();
        assert_eq!((later.five_hours, later.week), (None, Some(52)));
        assert!(usage("a", at(400)).is_none());
        assert!(usage("b", at(101)).is_none());
        assert!(usage("c", at(101)).is_none());
    }

    #[test]
    fn identity_needs_a_stored_sign_in() {
        let dir = std::env::temp_dir().join(format!("perron-id-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let write = |text: &str| fs::write(dir.join("config.json"), text).unwrap();
        write(r#"{"lastKnownAccountUuid":"acc","lastActiveOrgUuid":"org"}"#);
        assert_eq!(read_identity(&dir), Identity::default());
        write(r#"{"lastKnownAccountUuid":"acc","lastActiveOrgUuid":"org","oauth:tokenCacheV2":"x","oauth:staleSessionLatch":"y"}"#);
        let seen = read_identity(&dir);
        assert_eq!(seen, Identity { account: Some("acc".into()), org: Some("org".into()), wants_new_sign_in: true });
        fs::remove_dir_all(&dir).unwrap();
    }
}
