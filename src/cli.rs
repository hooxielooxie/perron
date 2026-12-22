//! Commands for the mod and for scripts. Every answer is JSON on stdout.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local};
use serde_json::{Value, json};

use crate::config::{Config, Profile, State, claude_dir, home};
use crate::lang::{self, tr};
use crate::limits::Point;
use crate::workspaces::Names;
use crate::{claude, limits, links, sessions, setup, t};

type Answer = Result<Value, String>;

/// Runs a command; `None` when the arguments ask for the window instead.
pub fn run(args: &[String]) -> Option<i32> {
    let (command, rest) = args.split_first()?;
    let config = Config::load();
    let answer = match command.as_str() {
        "language" => Ok(json!({ "language": if lang::is_russian() { "ru" } else { "en" } })),
        "profiles" => Ok(profiles(&config)),
        "whoami" => whoami(&config, rest),
        "measured" => measured(&config, rest),
        "open" => open(&config, rest),
        "login" => login(&config, rest),
        "terminal" => terminal(&config, rest),
        "sessions" => list(&config, rest),
        "read" => read(&config, rest),
        "setup" => install(rest),
        "uninstall" => uninstall(rest),
        _ => return None,
    };
    let (value, code) = match answer {
        Ok(value) => (value, 0),
        Err(error) => (json!({ "error": error }), 1),
    };
    use std::io::Write;
    let _ = writeln!(std::io::stdout(), "{value}");
    Some(code)
}

/// `setup` installs or repairs. `setup --update` also starts Perron again.
fn install(args: &[String]) -> Answer {
    let options = setup::Options::usual();
    let left_running = setup::install(&options, &mut |_| ()).map_err(|e| e.to_string())?;
    if args.iter().any(|a| a == "--update") {
        setup::start_installed(false).map_err(|e| e.to_string())?;
    }
    Ok(json!({ "ok": true, "olderStillRuns": left_running == setup::Before::StillRuns }))
}

/// `uninstall --quiet`; with `--data` also the settings and the added profiles' sign-ins.
fn uninstall(args: &[String]) -> Answer {
    let and_data = args.iter().any(|a| a == "--data");
    setup::uninstall(and_data, &mut |_| ()).and_then(|()| setup::erase_program()).map_err(|e| e.to_string())?;
    Ok(json!({ "ok": true }))
}

fn option<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    let at = args.iter().position(|a| a == name)?;
    args.get(at + 1).map(String::as_str)
}

fn named<'a>(config: &'a Config, args: &[String]) -> Result<&'a Profile, String> {
    let asked = args.first().filter(|a| !a.starts_with("--")).ok_or(tr("No profile given", "Не указан профиль"))?;
    existing(config, asked)
}

fn existing<'a>(config: &'a Config, asked: &str) -> Result<&'a Profile, String> {
    config.find(asked).ok_or_else(|| {
        let known: Vec<String> =
            config.profiles.iter().enumerate().map(|(i, p)| format!("{} {}", i + 1, p.name)).collect();
        let known = known.join(", ");
        t!("No profile “{asked}”. There are: {known}", "Нет профиля «{asked}». Есть: {known}")
    })
}

fn brief(config: &Config, p: &Profile) -> Value {
    json!({ "id": p.id, "number": config.number(&p.id), "name": p.name, "color": p.color })
}

fn profiles(config: &Config) -> Value {
    let names = Names::complete(config);
    let statuses: HashMap<String, claude::Status> =
        config.profiles.iter().map(|p| (p.id.clone(), claude::status(p))).collect();
    let all: Vec<Value> = config
        .profiles
        .iter()
        .map(|p| {
            let s = &statuses[&p.id];
            let mut v = brief(config, p);
            v["workspace"] = json!(names.get(s.identity.org.as_deref()));
            v["running"] = s.is_running.into();
            v["signedIn"] = s.identity.account.is_some().into();
            v["fiveHours"] = json!(s.usage.and_then(|u| u.five_hours));
            v["week"] = json!(s.usage.and_then(|u| u.week));
            let outlook = s.usage.map(|u| u.outlook).unwrap_or_default();
            // Inferred, so each may be missing; paces are in percent an hour.
            for (name, level) in [("fiveHours", outlook.five_hours), ("week", outlook.week)] {
                v[format!("{name}Resets")] = json!(level.and_then(|l| l.resets).map(|r| local_time(r.about())));
                v[format!("{name}Pace")] = json!(level.and_then(|l| l.pace).map(|pace| (f64::from(pace) * 100.0).round() / 100.0));
            }
            v
        })
        .collect();
    json!({ "profiles": all, "mostRoom": limits::most_room(config, &statuses), "handlesLinks": links::is_handler() })
}

/// Which profile a Claude Code session belongs to, from the program that runs it.
fn whoami(config: &Config, args: &[String]) -> Answer {
    let exe = PathBuf::from(option(args, "--exec").unwrap_or_default());
    let cli_dir = option(args, "--config-dir").filter(|d| !d.is_empty()).map_or_else(claude_dir, PathBuf::from);
    let found = profile_of(config, &exe, &cli_dir).ok_or(tr("This session was not started from a Perron profile", "Эта сессия запущена не из профиля Perron"))?;
    let mut v = brief(config, found);
    // A terminal has a sign-in of its own, maybe to another workspace than the window's.
    v["workspace"] = if is_under(&exe, &found.data_path()) {
        json!(Names::complete(config).get(claude::read_identity(&found.data_path()).org.as_deref()))
    } else {
        let name = claude::read_cli_account(&found.cli_state_file()).and_then(|cli| cli.org_name);
        // A personal workspace is named after its owner's email, which Perron shows nowhere.
        json!(name.filter(|name| !name.contains('@')))
    };
    Ok(v)
}

/// Notes the limits as a session was told them with its last answer.
fn measured(config: &Config, args: &[String]) -> Answer {
    let percent = |name| option(args, name).and_then(|v| v.parse::<f32>().ok()).filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 100.0));
    let end = |name| option(args, name).and_then(|v| DateTime::parse_from_rfc3339(v).ok()).map(|at| at.timestamp_millis());
    let point = Point {
        at: Local::now().timestamp_millis(),
        five_hours: percent("--five-hours"),
        week: percent("--week"),
        five_hours_end: end("--five-hours-end"),
        week_end: end("--week-end"),
    };
    if point.five_hours.is_none() && point.week.is_none() {
        return Err(tr("No limits given", "Лимиты не указаны").into());
    }
    let exe = PathBuf::from(option(args, "--exec").unwrap_or_default());
    let cli_dir = option(args, "--config-dir").filter(|d| !d.is_empty()).map_or_else(claude_dir, PathBuf::from);
    // A session in a window knows its workspace; the window may have moved on to another one.
    let named = option(args, "--workspace").filter(|id| !id.is_empty()).map(str::to_owned);
    let workspace = named.or_else(|| {
        let profile = profile_of(config, &exe, &cli_dir)?;
        if is_under(&exe, &profile.data_path()) {
            claude::read_identity(&profile.data_path()).org
        } else {
            claude::read_cli_account(&profile.cli_state_file())?.org
        }
    });
    let workspace = workspace.ok_or(tr("This session was not started from a Perron profile", "Эта сессия запущена не из профиля Perron"))?;
    limits::note(&workspace, point).map_err(|e| e.to_string())?;
    Ok(json!({ "ok": true }))
}

fn is_under(path: &Path, dir: &Path) -> bool {
    let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase().replace('\\', "/"));
    lower(path).starts_with(lower(dir))
}

fn profile_of<'a>(config: &'a Config, exe: &Path, cli_dir: &Path) -> Option<&'a Profile> {
    config.profiles.iter().find(|p| is_under(exe, &p.data_path())).or_else(|| {
        // Not a desktop window's own copy, so a terminal: its folder names the profile.
        config.profiles.iter().find(|p| is_under(cli_dir, &p.cli_dir) && is_under(&p.cli_dir, cli_dir))
    })
}

fn folder(args: &[String]) -> Result<Option<PathBuf>, String> {
    let Some(asked) = option(args, "--folder") else { return Ok(None) };
    let path = PathBuf::from(asked);
    if path.is_absolute() && path.is_dir() { Ok(Some(path)) } else { Err(t!("No folder {asked}", "Нет папки {asked}")) }
}

fn open(config: &Config, args: &[String]) -> Answer {
    let profile = named(config, args)?;
    match folder(args)? {
        Some(folder) => claude::open_folder(profile, &folder),
        None => claude::open(profile),
    }
    .map_err(|e| e.to_string())?;
    claude::tend(profile);
    Ok(brief(config, profile))
}

fn login(config: &Config, args: &[String]) -> Answer {
    let profile = named(config, args)?;
    begin_login(profile).map_err(|e| e.to_string())?;
    claude::tend(profile);
    let mut v = brief(config, profile);
    v["handlesLinks"] = links::is_handler().into();
    Ok(v)
}

/// Opens the window to sign in to, and notes that the next sign-in answer is expected there.
pub fn begin_login(profile: &Profile) -> std::io::Result<()> {
    let mut state = State::load();
    state.intent = Some((profile.id.clone(), Local::now()));
    state.save()?;
    claude::open(profile).inspect_err(|_| {
        // No window opened, so no answer will come for it.
        state.intent = None;
        let _ = state.save();
    })
}

fn terminal(config: &Config, args: &[String]) -> Answer {
    let profile = named(config, args)?;
    let folder = folder(args)?.unwrap_or_else(home);
    claude::open_terminal(profile, &folder).map_err(|e| e.to_string())?;
    Ok(brief(config, profile))
}

fn list(config: &Config, args: &[String]) -> Answer {
    let query = option(args, "--query").unwrap_or_default();
    let only = option(args, "--profile").filter(|asked| !asked.trim().is_empty());
    let only = only.map(|asked| existing(config, asked)).transpose()?.map(|p| p.id.as_str());
    let limit = option(args, "--limit").and_then(|n| n.parse().ok()).unwrap_or(30);
    let mut all = sessions::Index::default().refresh(config);
    if only.is_none() {
        let terminal = sessions::terminal_sessions(&all);
        all.extend(terminal);
        all.sort_by_key(|s| std::cmp::Reverse(s.last_active));
    }
    let hits: Vec<Value> = all
        .iter()
        .filter(|s| only.is_none() || s.profile.as_deref() == only)
        .filter(|s| sessions::matches(s, query))
        .take(limit)
        .map(|s| {
            json!({
                "id": s.id,
                "title": s.title,
                "profile": s.profile.as_deref().and_then(|id| config.get(id)).map_or(tr("terminal", "терминал"), |p| &p.name),
                "folder": s.folder,
                "lastActive": local_time(s.last_active),
                "archived": s.archived,
            })
        })
        .collect();
    Ok(json!({ "sessions": hits }))
}

fn local_time(ms: i64) -> String {
    use chrono::TimeZone;
    Local.timestamp_millis_opt(ms).single().map_or_else(String::new, |t| t.format("%Y-%m-%d %H:%M").to_string())
}

fn read(config: &Config, args: &[String]) -> Answer {
    /// Letters of one message. A longer one is cut, as the answer goes to a model.
    const MAX_CHARS: usize = 4000;
    let id = args.first().ok_or(tr("No session given", "Не указана сессия"))?;
    let count = option(args, "--last").and_then(|n| n.parse().ok()).unwrap_or(30).clamp(1, 400);
    let all = sessions::Index::default().refresh(config);
    let known = all.iter().find(|s| &s.id == id || s.transcript_id.as_ref() == Some(id));
    let transcript = known.and_then(|s| s.transcript_id.as_deref()).unwrap_or(id);
    let path = sessions::transcript_path(transcript)
        .ok_or_else(|| t!("Session {id} has no record on this computer", "Записи сессии {id} нет на этом компьютере"))?;
    let messages = sessions::read_last(&path, count, MAX_CHARS).map_err(|e| e.to_string())?;
    Ok(json!({
        "id": id,
        "title": known.map(|s| s.title.as_str()),
        "profile": known.and_then(|s| s.profile.as_deref()).and_then(|id| config.get(id)).map(|p| p.name.as_str()),
        "folder": known.map(|s| &s.folder),
        "transcript": path,
        "messages": messages,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Config {
        let profile = |id: &str, data: &str, cli: &str| Profile {
            id: id.into(),
            name: id.into(),
            color: "#000000".into(),
            badge: None,
            data_dir: Some(data.into()),
            cli_dir: cli.into(),
            account: None,
            org: None,
        };
        Config {
            profiles: vec![
                profile("a", r"C:\U\.perron\windows\a", r"C:\U\.claude"),
                profile("b", r"C:\U\.perron\windows\ab", r"C:\U\.perron\terminals\b"),
            ],
            ..Config::default()
        }
    }

    #[test]
    fn a_session_knows_its_profile() {
        let config = config();
        let who = |exe: &str, dir: &str| profile_of(&config, Path::new(exe), Path::new(dir)).map(|p| p.id.as_str());
        let shared = r"C:\U\.claude";
        assert_eq!(who(r"c:\u\.Perron\Windows\A\claude-code\1\claude.exe", shared), Some("a"));
        assert_eq!(who(r"C:\U\.perron\windows\ab\claude-code\1\claude.exe", shared), Some("b"));
        assert_eq!(who(r"C:\U\.local\bin\claude.exe", r"C:/U/.perron/terminals/b"), Some("b"));
        assert_eq!(who(r"C:\U\.local\bin\claude.exe", shared), Some("a"));
        assert_eq!(who(r"C:\U\.local\bin\claude.exe", r"C:\U\other"), None);
    }

    #[test]
    fn sessions_of_an_unknown_profile_are_an_error_and_not_everybodys() {
        let args = ["--profile", "nobody"].map(String::from);
        assert!(list(&config(), &args).unwrap_err().contains("“nobody”"));
    }

    #[test]
    fn options_are_read_by_name() {
        let args: Vec<String> = ["2", "--folder", r"D:\x"].map(String::from).to_vec();
        assert_eq!(option(&args, "--folder"), Some(r"D:\x"));
        assert_eq!(option(&args, "--last"), None);
        assert_eq!(option(&args[..2], "--folder"), None);
    }
}
