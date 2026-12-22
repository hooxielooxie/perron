//! New versions of Perron: finding, checking and installing them.
//!
//! The system's own curl does the asking, so nothing is sent but the request itself. A file that
//! was downloaded runs only if it is exactly the one GitHub describes.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use std::{fs, io, thread};

use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::config::{perron_dir, write_json};
use crate::lang::tr;
use crate::{t, win};

pub const HOME_PAGE: &str = "https://github.com/hooxielooxie/perron";
const LATEST: &str = "https://api.github.com/repos/hooxielooxie/perron/releases/latest";
const HOURS_BETWEEN_LOOKS: i64 = 24;

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Another place to ask, so that a debug build can be tried out with a release that isn't real.
fn stand_in() -> Option<String> {
    #[cfg(debug_assertions)]
    if let Ok(address) = std::env::var("PERRON_UPDATE_URL") {
        return Some(address);
    }
    None
}

/// Debug builds go out to the network only when a person asks or a stand-in is named.
pub fn may_look_by_itself() -> bool {
    !cfg!(debug_assertions) || stand_in().is_some()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Release {
    pub version: String,
    /// What's new, on the web.
    pub page: String,
    /// The installer for this system, if the release has one that can be trusted.
    pub installer: Option<Installer>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Installer {
    pub url: String,
    pub size: u64,
    /// In small hex digits.
    pub sha256: String,
}

/// What the last look found, kept between runs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    pub looked_at: Option<DateTime<Local>>,
    pub release: Option<Release>,
}

impl Memory {
    fn path() -> PathBuf {
        perron_dir().join("updates.json")
    }

    pub fn load() -> Self {
        let mut memory: Self =
            fs::read(Self::path()).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
        // It may be the very version that runs now.
        memory.release = memory.release.filter(|release| is_newer(&release.version, current_version()));
        memory
    }

    pub fn save(&self) -> io::Result<()> {
        write_json(&Self::path(), self)
    }
}

/// Whether a day has passed. A look “in the future” means the clock was set back.
pub fn is_due(last: Option<DateTime<Local>>, now: DateTime<Local>) -> bool {
    last.is_none_or(|last| last > now || (now - last).num_hours() >= HOURS_BETWEEN_LOOKS)
}

/// Major, minor, patch, and whether it is a finished version rather than a trial one.
fn version_numbers(text: &str) -> Option<(u64, u64, u64, bool)> {
    let text = text.trim().trim_start_matches(['v', 'V']);
    // It becomes a part of a file's name, so nothing in it may lead to another folder.
    if !text.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+')) {
        return None;
    }
    let text = text.split_once('+').map_or(text, |(version, _)| version);
    let (numbers, is_final) = text.split_once('-').map_or((text, true), |(numbers, _)| (numbers, false));
    let mut parts = numbers.split('.').map(|part| part.parse().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??, is_final);
    parts.next().is_none().then_some(version)
}

pub fn is_newer(offered: &str, current: &str) -> bool {
    match (version_numbers(offered), version_numbers(current)) {
        (Some(offered), Some(current)) => offered > current,
        _ => false,
    }
}

fn installer_name(version: &str) -> Option<String> {
    cfg!(windows).then(|| format!("Perron-Setup-{version}-x64.exe"))
}

/// Reads GitHub's description of a release. Only files under `trusted` count as installers.
fn read_release(json: &Value, installer_name: impl Fn(&str) -> Option<String>, trusted: &str) -> Option<Release> {
    let version = json.get("tag_name")?.as_str()?.trim_start_matches(['v', 'V']).to_owned();
    version_numbers(&version)?;
    let wanted = installer_name(&version);
    let assets = json.get("assets").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    let installer = assets
        .iter()
        .find(|asset| wanted.is_some() && asset.get("name").and_then(Value::as_str) == wanted.as_deref())
        .and_then(|asset| {
            Some(Installer {
                url: asset.get("browser_download_url")?.as_str().filter(|url| url.starts_with(trusted))?.to_owned(),
                size: asset.get("size")?.as_u64()?,
                sha256: read_digest(asset.get("digest")?.as_str()?)?,
            })
        });
    // Built here rather than taken from the answer, so that it can only lead to Perron's page.
    let tag = json.get("tag_name")?.as_str()?;
    let page = format!("{HOME_PAGE}/releases/tag/{tag}");
    Some(Release { version, page, installer })
}

fn read_digest(digest: &str) -> Option<String> {
    let hex = digest.strip_prefix("sha256:")?.to_ascii_lowercase();
    (hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then_some(hex)
}

/// What an answer from GitHub means: a newer release, or none. An error says what went wrong.
fn read_answer(code: &str, body: &str, current: &str, trusted: &str) -> Result<Option<Release>, String> {
    let strange = || tr("GitHub gave an answer Perron doesn’t understand", "GitHub ответил непонятно").to_owned();
    match code {
        // Nothing has been released yet.
        "404" => Ok(None),
        "200" => {
            let json: Value = serde_json::from_str(body).map_err(|_| strange())?;
            let release = read_release(&json, installer_name, trusted).ok_or_else(strange)?;
            Ok(Some(release).filter(|release| is_newer(&release.version, current)))
        }
        "403" | "429" => Err(tr("GitHub is busy, try again in an hour", "GitHub занят, попробуйте через час").into()),
        _ => Err(t!("GitHub answered {code}", "GitHub ответил {code}")),
    }
}

fn curl() -> Command {
    let system = std::env::var_os("SystemRoot").map(|windows| PathBuf::from(windows).join(r"System32\curl.exe"));
    let mut curl = Command::new(system.filter(|path| path.is_file()).unwrap_or_else(|| "curl".into()));
    // `-q` first: the person's own curl settings don't count here.
    curl.args(["-q", "--silent", "--show-error", "--location", "--user-agent", "Perron", "--connect-timeout", "10"]);
    if stand_in().is_none() {
        curl.args(["--proto", "=https", "--proto-redir", "=https"]);
    }
    curl
}

fn run_curl(curl: &mut Command) -> Result<String, String> {
    let done = win::run_hidden(curl).map_err(|e| e.to_string())?;
    if done.status.success() {
        return Ok(String::from_utf8_lossy(&done.stdout).into_owned());
    }
    let why = String::from_utf8_lossy(&done.stderr).trim().trim_start_matches("curl: ").to_owned();
    Err(t!("no connection to GitHub: {why}", "нет связи с GitHub: {why}"))
}

/// Asks GitHub for the latest release. Takes as long as the network does.
pub fn look() -> Result<Option<Release>, String> {
    let address = stand_in().unwrap_or_else(|| LATEST.into());
    let answer = run_curl(curl().args(["--max-time", "20", "--write-out", "\n%{http_code}"]).arg(&address))?;
    let (body, code) = answer.rsplit_once('\n').unwrap_or(("", &answer));
    let trusted = match stand_in() {
        Some(address) => address.rsplit_once('/').map_or(String::new(), |(folder, _)| format!("{folder}/")),
        None => format!("{HOME_PAGE}/releases/download/"),
    };
    read_answer(code.trim(), body, current_version(), &trusted)
}

/// Whether a downloaded file is the one GitHub described.
fn is_genuine(bytes: &[u8], installer: &Installer) -> bool {
    let sum: String = Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect();
    bytes.len() as u64 == installer.size && sum == installer.sha256
}

/// Fetches the installer and checks it. `progress` hears how much has come, 0 to 1.
pub fn download(release: &Release, progress: impl Fn(f32)) -> Result<PathBuf, String> {
    let installer = release.installer.as_ref().ok_or(tr("the release has no installer", "в выпуске нет установщика"))?;
    let name = installer_name(&release.version).ok_or(tr("the release has no installer", "в выпуске нет установщика"))?;
    let folder = perron_dir().join("updates");
    // Installers of earlier updates are of no more use.
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    fetch_genuine(installer, &folder, &name, progress).inspect_err(|_| drop(fs::remove_dir_all(&folder)))
}

/// Puts the installer into `folder` under its `name` once it has proved to be the right one.
fn fetch_genuine(installer: &Installer, folder: &Path, name: &str, progress: impl Fn(f32)) -> Result<PathBuf, String> {
    let part = folder.join("download.part");
    fetch(installer, &part, progress)?;
    let bytes = fs::read(&part).map_err(|e| e.to_string())?;
    if !is_genuine(&bytes, installer) {
        return Err(tr("the downloaded file is not the one that was released, so it was deleted", "скачанный файл не совпал с выпущенным и удалён").into());
    }
    let file = folder.join(name);
    fs::rename(&part, &file).map_err(|e| e.to_string())?;
    Ok(file)
}

fn fetch(installer: &Installer, part: &Path, progress: impl Fn(f32)) -> Result<(), String> {
    let mut curl = curl();
    curl.args(["--fail", "--max-time", "900", "--max-filesize", &installer.size.to_string(), "--output"]).arg(part).arg(&installer.url);
    let fetching = thread::spawn(move || run_curl(&mut curl));
    while !fetching.is_finished() {
        let come = fs::metadata(part).map_or(0, |file| file.len());
        progress(come as f32 / installer.size.max(1) as f32);
        thread::sleep(Duration::from_millis(120));
    }
    fetching.join().map_err(|_| tr("the download stopped", "загрузка прервалась").to_owned())?.map(drop)
}

/// Starts the installer, which waits for Perron to end and opens the new one.
pub fn install(file: &Path) -> io::Result<()> {
    win::spawn_detached(file, &["setup".into(), "--update".into()], None).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUM_OF_HELLO: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
    const FILES: &str = "https://github.com/hooxielooxie/perron/releases/download/";

    fn answer(tag: &str, url: &str, digest: &str) -> Value {
        serde_json::json!({ "tag_name": tag, "html_url": "https://example.com/", "assets": [
            { "name": "Perron-0.4.0.dmg", "browser_download_url": format!("{FILES}v0.4.0/Perron-0.4.0.dmg"), "size": 9, "digest": "sha256:00" },
            { "name": "Perron-Setup-0.4.0-x64.exe", "browser_download_url": url, "size": 5, "digest": digest },
        ]})
    }

    fn read(json: &Value) -> Option<Release> {
        read_release(json, |version| Some(format!("Perron-Setup-{version}-x64.exe")), FILES)
    }

    #[test]
    fn versions_are_compared_by_their_numbers() {
        for (offered, current) in [("0.10.0", "0.9.9"), ("v1.0.0", "0.99.0"), ("0.3.1", "0.3.0"), ("0.4.0", "0.4.0-beta.1")] {
            assert!(is_newer(offered, current), "{offered} > {current}");
            assert!(!is_newer(current, offered), "{current} < {offered}");
        }
        for same_or_strange in ["0.3.0", "v0.3.0", "0.3.0+build", "0.3.0-rc.1", "latest", "0.4", "1.2.3.4", "", r"0.4.0-..\..\x", "0.4.0-a/b"] {
            assert!(!is_newer(same_or_strange, "0.3.0"), "{same_or_strange}");
        }
    }

    #[test]
    fn a_look_is_due_once_a_day() {
        let now = Local::now();
        assert!(is_due(None, now));
        assert!(!is_due(Some(now - chrono::Duration::hours(23)), now));
        assert!(is_due(Some(now - chrono::Duration::hours(24)), now));
        assert!(is_due(Some(now + chrono::Duration::hours(1)), now));
    }

    #[test]
    fn a_release_names_its_installer_and_its_page() {
        let url = format!("{FILES}v0.4.0/Perron-Setup-0.4.0-x64.exe");
        let release = read(&answer("v0.4.0", &url, &format!("sha256:{SUM_OF_HELLO}"))).unwrap();
        assert_eq!(release.version, "0.4.0");
        assert_eq!(release.page, "https://github.com/hooxielooxie/perron/releases/tag/v0.4.0");
        assert_eq!(release.installer, Some(Installer { url, size: 5, sha256: SUM_OF_HELLO.into() }));
    }

    #[test]
    fn an_installer_without_a_digest_or_from_elsewhere_does_not_count() {
        let url = format!("{FILES}v0.4.0/Perron-Setup-0.4.0-x64.exe");
        let digest = format!("sha256:{SUM_OF_HELLO}");
        for (url, digest) in [(url.as_str(), ""), (&url, "sha256:abc"), (&url, "md5:00"), ("https://example.com/a.exe", &digest)] {
            assert_eq!(read(&answer("v0.4.0", url, digest)).unwrap().installer, None, "{url} {digest}");
        }
        let mut unsigned = answer("v0.4.0", &url, "");
        unsigned["assets"][1]["digest"] = Value::Null;
        assert_eq!(read(&unsigned).unwrap().installer, None);
    }

    #[test]
    fn only_the_very_same_bytes_are_genuine() {
        let installer = |size, sum: &str| Installer { url: String::new(), size, sha256: sum.into() };
        assert!(is_genuine(b"hello", &installer(5, SUM_OF_HELLO)));
        assert!(!is_genuine(b"hello", &installer(6, SUM_OF_HELLO)));
        assert!(!is_genuine(b"hellp", &installer(5, SUM_OF_HELLO)));
        assert!(!is_genuine(b"hello", &installer(5, "")));
    }

    #[test]
    fn no_release_yet_is_no_error() {
        assert_eq!(read_answer("404", "{}", "0.3.0", FILES), Ok(None));
        assert_eq!(read_answer("200", &answer("v0.3.0", "", "").to_string(), "0.3.0", FILES), Ok(None));
        assert!(read_answer("200", &answer("v0.4.0", "", "").to_string(), "0.3.0", FILES).unwrap().is_some());
        for (code, body) in [("200", "<html>"), ("200", "{}"), ("403", "{}"), ("500", ""), ("000", "")] {
            assert!(read_answer(code, body, "0.3.0", FILES).is_err(), "{code} {body}");
        }
    }
}
