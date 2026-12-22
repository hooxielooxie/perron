//! Connects Perron's mod to Claude Code: names the mod's folder in Claude Code's own settings, or
//! takes that name out again. Everything else in the file stays as it was.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{Map, Value};

use crate::config::{claude_dir, perron_dir};
use crate::lang::tr;

/// The variable that lists folders of mods, separated like those in `PATH`.
const FOLDERS: &str = "CLAUDE_CODE_PLUGIN_DIRS";
const PARTED_BY: char = if cfg!(windows) { ';' } else { ':' };

pub fn mod_dir() -> PathBuf {
    perron_dir().join("mod")
}

pub fn has_mod_files() -> bool {
    mod_dir().join(".claude-plugin").join("plugin.json").is_file()
}

/// Whether Claude Code loads the mod. An error says why its settings can't be read.
pub fn is_connected() -> io::Result<bool> {
    Ok(names_folder(&read(&settings_file())?.settings, &mod_dir()))
}

pub fn set_connected(on: bool) -> io::Result<()> {
    change_file(&settings_file(), &mod_dir(), on)
}

fn settings_file() -> PathBuf {
    claude_dir().join("settings.json")
}

struct SettingsFile {
    settings: Map<String, Value>,
    indent: String,
}

/// A missing or empty file means no settings yet; one that doesn't parse is an error.
fn read(file: &Path) -> io::Result<SettingsFile> {
    let text = match fs::read_to_string(file) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    if text.trim().is_empty() {
        return Ok(SettingsFile { settings: Map::new(), indent: "  ".into() });
    }
    let settings = serde_json::from_str(&text).map_err(|_| strange_file())?;
    Ok(SettingsFile { settings, indent: indent_of(&text) })
}

fn strange_file() -> io::Error {
    io::Error::other(tr(
        "Claude Code’s settings.json has a mistake in it, so Perron leaves it alone",
        "в settings.json Claude Code есть ошибка, поэтому Perron его не трогает",
    ))
}

fn change_file(file: &Path, folder: &Path, on: bool) -> io::Result<()> {
    let mut found = read(file)?;
    if names_folder(&found.settings, folder) == on {
        return Ok(());
    }
    change(&mut found.settings, folder, on)?;
    let mut bytes = Vec::new();
    let looks = serde_json::ser::PrettyFormatter::with_indent(found.indent.as_bytes());
    found.settings.serialize(&mut serde_json::Serializer::with_formatter(&mut bytes, looks))?;
    bytes.push(b'\n');
    // The file may be a link into a folder of dotfiles: what it points to is what changes.
    let file = fs::canonicalize(file).unwrap_or_else(|_| file.to_owned());
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    let temp = file.with_extension(format!("{}.tmp", std::process::id()));
    write_as_open_as(&file, &temp, &bytes)
        .and_then(|()| fs::rename(&temp, &file))
        .inspect_err(|_| drop(fs::remove_file(&temp)))
}

/// Writes `new` for the same people who may read `file` now: these settings can hold keys.
fn write_as_open_as(file: &Path, new: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut made = fs::File::create(new)?;
    if let Ok(old) = fs::metadata(file) {
        made.set_permissions(old.permissions())?;
    }
    made.write_all(bytes)
}

/// What the file's first indented line starts with.
fn indent_of(text: &str) -> String {
    let blank = |line: &str| line.chars().take_while(|c| matches!(c, ' ' | '\t')).collect::<String>();
    text.lines().map(blank).find(|start| !start.is_empty()).unwrap_or_else(|| "  ".into())
}

fn listed(settings: &Map<String, Value>) -> &str {
    settings.get("env").and_then(|env| env.get(FOLDERS)).and_then(Value::as_str).unwrap_or_default()
}

fn names_folder(settings: &Map<String, Value>, folder: &Path) -> bool {
    listed(settings).split(PARTED_BY).any(|part| is_same(part, folder))
}

/// Windows doesn't tell capitals from small letters in paths, nor `/` from `\`.
fn is_same(written: &str, folder: &Path) -> bool {
    let plain = |path: &str| {
        let path = path.trim().trim_end_matches(['/', '\\']);
        if cfg!(windows) { path.replace('/', "\\").to_lowercase() } else { path.to_owned() }
    };
    plain(written) == plain(&folder.to_string_lossy())
}

/// Adds the folder to those Claude Code loads mods from, or takes it out.
fn change(settings: &mut Map<String, Value>, folder: &Path, on: bool) -> io::Result<()> {
    if !on && !names_folder(settings, folder) {
        return Ok(());
    }
    let is_strange = match settings.get("env") {
        None => false,
        Some(Value::Object(env)) => env.get(FOLDERS).is_some_and(|folders| !folders.is_string()),
        Some(_) => true,
    };
    if is_strange {
        return Err(strange_file());
    }
    let mut parts: Vec<String> =
        listed(settings).split(PARTED_BY).filter(|part| !part.is_empty() && !is_same(part, folder)).map(str::to_owned).collect();
    if on {
        parts.push(folder.to_string_lossy().into_owned());
    }
    let env = settings.entry("env").or_insert_with(|| Value::Object(Map::new()));
    let Value::Object(env) = env else { return Err(strange_file()) };
    if parts.is_empty() {
        // `remove` would put the last entry in the gap; this one keeps the order.
        env.shift_remove(FOLDERS);
    } else {
        env.insert(FOLDERS.into(), parts.join(&PARTED_BY.to_string()).into());
    }
    if env.is_empty() {
        settings.shift_remove("env");
    }
    Ok(())
}

/// The path as people read it, with `~` for their own folder.
pub fn short_settings_path() -> String {
    ["~", ".claude", "settings.json"].join(std::path::MAIN_SEPARATOR_STR)
}

#[cfg(test)]
mod tests {
    use std::env;

    use super::*;

    const FULL: &str = r#"{
    "zebra": 1,
    "env": {
        "SECOND": "2",
        "FIRST": "1"
    },
    "apples": [1.0, {"b": null, "a": true}],
    "hooks": {}
}"#;

    fn folder() -> PathBuf {
        PathBuf::from(if cfg!(windows) { r"C:\Home\.perron\mod" } else { "/home/me/.perron/mod" })
    }

    fn parsed(text: &str) -> Map<String, Value> {
        serde_json::from_str(text).unwrap()
    }

    fn text(settings: &Map<String, Value>) -> String {
        serde_json::to_string(settings).unwrap()
    }

    fn scratch_file(name: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!("perron-settings-{}-{name}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir.join("settings.json")
    }

    #[test]
    fn connecting_and_disconnecting_leaves_everything_as_it_was() {
        for before in ["{}", FULL, r#"{"z":{},"a":[]}"#] {
            let mut settings = parsed(before);
            change(&mut settings, &folder(), true).unwrap();
            assert!(names_folder(&settings, &folder()));
            change(&mut settings, &folder(), false).unwrap();
            assert_eq!(text(&settings), text(&parsed(before)));
        }
    }

    #[test]
    fn folders_of_other_mods_stay_in_their_order() {
        let others = ["one", "two"].join(&PARTED_BY.to_string());
        let mut settings = parsed(&format!(r#"{{"env":{{"{FOLDERS}":"{others}","B":"b"}}}}"#));
        change(&mut settings, &folder(), true).unwrap();
        assert_eq!(listed(&settings), format!("{others}{PARTED_BY}{}", folder().display()));
        change(&mut settings, &folder(), true).unwrap();
        assert_eq!(listed(&settings).matches("mod").count(), 1);
        change(&mut settings, &folder(), false).unwrap();
        assert_eq!(listed(&settings), others);
    }

    #[test]
    fn a_folder_written_another_way_is_the_same_folder() {
        let folder = folder();
        assert!(is_same(&format!("{}{}", folder.display(), std::path::MAIN_SEPARATOR), &folder));
        assert!(!is_same(&format!("{}s", folder.display()), &folder));
        #[cfg(windows)]
        assert!(is_same("c:/home/.PERRON/mod", &folder));
    }

    #[test]
    fn settings_of_an_unknown_shape_are_refused() {
        for strange in [r#"{"env":[]}"#.to_owned(), format!(r#"{{"env":{{"{FOLDERS}":["a"]}}}}"#)] {
            let mut settings = parsed(&strange);
            assert!(change(&mut settings, &folder(), true).is_err());
            assert_eq!(text(&settings), text(&parsed(&strange)));
        }
    }

    #[test]
    fn the_mod_has_the_version_of_the_program() {
        let about = parsed(include_str!("../mod/.claude-plugin/plugin.json"));
        assert_eq!(about["version"], env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn a_file_that_does_not_parse_is_never_overwritten() {
        let file = scratch_file("broken");
        fs::write(&file, "{ \"env\": oops").unwrap();
        assert!(change_file(&file, &folder(), true).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "{ \"env\": oops");
        fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_only_its_owner_may_read_stays_so() {
        use std::os::unix::fs::PermissionsExt;
        let file = scratch_file("private");
        fs::write(&file, "{}").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        change_file(&file, &folder(), true).unwrap();
        assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_file_keeps_its_indent_and_a_missing_one_is_made() {
        let file = scratch_file("indent");
        fs::write(&file, FULL).unwrap();
        change_file(&file, &folder(), true).unwrap();
        assert!(fs::read_to_string(&file).unwrap().starts_with("{\n    \"zebra\": 1,\n    \"env\": {\n        \"SECOND\""));
        fs::remove_file(&file).unwrap();
        change_file(&file, &folder(), true).unwrap();
        assert!(names_folder(&read(&file).unwrap().settings, &folder()));
        assert_eq!(fs::read_dir(file.parent().unwrap()).unwrap().count(), 1);
        fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }
}
