//! Installing Perron for this user and taking it off again: its files, shortcuts, the `claude://`
//! registration and the entry in Windows' list of apps. Nothing here needs an administrator.

use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use std::{env, fs, io};

use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, KEY_SET_VALUE};

use crate::config::{Config, claude_dir, home, own_entries, perron_dir};
use crate::lang::tr;
use crate::{claude, desktop, win};

pub const PROG_ID: &str = "Perron.ClaudeLink";
const APPS_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Perron";
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

pub fn installed_exe() -> PathBuf {
    perron_dir().join(r"bin\perron.exe")
}

/// Whether this file is the one people download to install Perron, going by its name.
pub fn is_setup_file() -> bool {
    let Ok(exe) = env::current_exe() else { return false };
    let is_named_so = exe.file_stem().is_some_and(|name| name.to_string_lossy().to_lowercase().contains("setup"));
    is_named_so && !is_same_file(&exe, &installed_exe())
}

fn is_same_file(a: &Path, b: &Path) -> bool {
    matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

/// The version of the Perron that is installed, if one is.
pub fn installed_version() -> Option<[u16; 3]> {
    win::version_of(&installed_exe())
}

/// Starts the installed Perron, in the tray or with its window.
pub fn start_installed(is_hidden: bool) -> io::Result<()> {
    let args: &[_] = if is_hidden { &["--tray".into()] } else { &[] };
    win::spawn_detached(&installed_exe(), args, Some(&home())).map(drop)
}

/// The mod for Claude Code. It calls this exe, so both are installed together.
const MOD: [(&str, &str); 3] = [
    (r".claude-plugin\plugin.json", include_str!("../mod/.claude-plugin/plugin.json")),
    (r"hooks\hooks.json", include_str!("../mod/hooks/hooks.json")),
    (r"hooks\register.tsx", include_str!("../mod/hooks/register.tsx")),
];

fn install_mod() -> io::Result<()> {
    for (name, text) in MOD {
        let file = perron_dir().join("mod").join(name);
        fs::create_dir_all(file.parent().expect("a mod file has a folder"))?;
        fs::write(file, text)?;
    }
    Ok(())
}

/// The person's own part of the registry. A debug build can be sent to a key of its own, so that
/// trying things out never changes how this computer opens links.
pub fn hkcu() -> RegKey {
    let root = RegKey::predef(HKEY_CURRENT_USER);
    #[cfg(debug_assertions)]
    if let Some(key) = env::var_os("PERRON_REGISTRY") {
        return root.create_subkey(key).expect("a key of one's own can be made").0;
    }
    root
}

/// Tells Windows that Perron can open `claude://` links. Windows lets only the person pick it.
fn register(exe: &Path) -> io::Result<()> {
    let exe = exe.display();
    let set = |path: &str, name: &str, value: &str| hkcu().create_subkey(path)?.0.set_value(name, &value);
    let class = format!(r"Software\Classes\{PROG_ID}");
    set(&class, "", tr("Claude link (through Perron)", "Ссылка Claude (через Perron)"))?;
    set(&class, "URL Protocol", "")?;
    set(&class, "FriendlyTypeName", tr("Claude link", "Ссылка Claude"))?;
    set(&format!(r"{class}\DefaultIcon"), "", &format!("{exe},0"))?;
    set(&format!(r"{class}\shell\open\command"), "", &format!("\"{exe}\" --link \"%1\""))?;
    let app = r"Software\Perron\Capabilities";
    set(app, "ApplicationName", "Perron")?;
    set(app, "ApplicationDescription", tr("Gives Claude links to the window they are meant for", "Отдаёт ссылки Claude тому окну, которому они предназначены"))?;
    set(app, "ApplicationIcon", &format!("{exe},0"))?;
    set(&format!(r"{app}\URLAssociations"), "claude", PROG_ID)?;
    set(r"Software\RegisteredApplications", "Perron", app)
}

/// Puts Perron into the list of installed apps in Windows Settings.
fn list_among_apps(exe: &Path) -> io::Result<()> {
    let key = hkcu().create_subkey(APPS_KEY)?.0;
    let kilobytes = fs::metadata(exe)?.len() / 1024;
    let (shown, folder) = (exe.display(), exe.parent().unwrap_or(exe).display());
    for (name, value) in [
        ("DisplayName", "Perron".to_owned()),
        ("DisplayVersion", env!("CARGO_PKG_VERSION").to_owned()),
        ("Publisher", "Perron contributors".to_owned()),
        ("DisplayIcon", format!("{shown},0")),
        ("InstallLocation", folder.to_string()),
        ("UninstallString", format!("\"{shown}\" uninstall")),
        ("QuietUninstallString", format!("\"{shown}\" uninstall --quiet")),
        ("URLInfoAbout", "https://github.com/hooxielooxie/perron".to_owned()),
    ] {
        key.set_value(name, &value)?;
    }
    key.set_value("EstimatedSize", &u32::try_from(kilobytes).unwrap_or(u32::MAX))?;
    key.set_value("NoModify", &1u32)?;
    key.set_value("NoRepair", &1u32)
}

pub fn open_default_apps() -> io::Result<()> {
    Command::new("explorer.exe").arg("ms-settings:defaultapps?registeredAppUser=Perron").spawn().map(drop)
}

pub fn starts_with_windows() -> bool {
    hkcu().open_subkey(RUN_KEY).and_then(|k| k.get_value::<String, _>("Perron")).is_ok()
}

pub fn set_start_with_windows(on: bool) -> io::Result<()> {
    if on {
        let command = format!("\"{}\" --tray", installed_exe().display());
        return hkcu().create_subkey(RUN_KEY)?.0.set_value("Perron", &command);
    }
    gone(hkcu().open_subkey_with_flags(RUN_KEY, KEY_SET_VALUE).and_then(|key| key.delete_value("Perron")))
}

/// What isn't there needs no removing.
fn gone(removed: io::Result<()>) -> io::Result<()> {
    match removed {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

enum Shortcuts {
    /// `None` keeps the desktop as the person left it.
    Make { on_desktop: Option<bool> },
    Remove,
}

fn shortcuts(exe: &Path, what: &Shortcuts) -> io::Result<()> {
    // The Desktop may live in OneDrive; .NET knows where.
    let script = r#"
$ErrorActionPreference = 'Stop'
$shell = New-Object -ComObject WScript.Shell
foreach ($place in 'Programs', 'Desktop') {
  $folder = if ($env:PERRON_SHORTCUTS) { "$env:PERRON_SHORTCUTS\$place" } else { [Environment]::GetFolderPath($place) }
  if ($env:PERRON_SHORTCUTS) { New-Item -ItemType Directory -Force $folder | Out-Null }
  $file = Join-Path $folder 'Perron.lnk'
  if ($env:PERRON_REMOVE) { if (Test-Path $file) { Remove-Item $file -Confirm:$false }; continue }
  if ($place -eq 'Desktop') {
    if ($env:PERRON_DESKTOP -eq 'no') { continue }
    if ($env:PERRON_DESKTOP -eq 'keep' -and -not (Test-Path $file)) { continue }
  }
  $link = $shell.CreateShortcut($file)
  $link.TargetPath = $env:PERRON_EXE
  $link.WorkingDirectory = $env:USERPROFILE
  $link.IconLocation = "$env:PERRON_EXE,0"
  $link.Description = $env:PERRON_ABOUT
  $link.Save()
}"#;
    let mut cmd = Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script])
        .env("PERRON_EXE", exe)
        .env("PERRON_ABOUT", tr("Several Claudes, each with its own sign-in", "Несколько Claude, каждый со своим входом"));
    match what {
        Shortcuts::Remove => cmd.env("PERRON_REMOVE", "1"),
        Shortcuts::Make { on_desktop } => {
            cmd.env("PERRON_DESKTOP", on_desktop.map_or("keep", |on| if on { "yes" } else { "no" }))
        }
    };
    let done = win::run_hidden(&mut cmd)?;
    if done.status.success() {
        return Ok(());
    }
    Err(io::Error::other(String::from_utf8_lossy(&done.stderr).trim().to_owned()))
}

/// What the person can choose. `None` leaves things as they are.
pub struct Options {
    pub desktop_shortcut: Option<bool>,
    pub start_with_windows: Option<bool>,
}

impl Options {
    /// A first installation makes a shortcut on the desktop; a later one changes no choices.
    pub fn usual() -> Self {
        Self { desktop_shortcut: (!installed_exe().exists()).then_some(true), start_with_windows: None }
    }
}

/// The parts of installing and removing, as the window names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Close,
    Copy,
    Register,
    Shortcuts,
    Unregister,
    Files,
}

impl Step {
    pub fn label(self) -> &'static str {
        match self {
            Self::Close => tr("Closing the running Perron", "Закрываем запущенный Perron"),
            Self::Copy => tr("Copying the program", "Копируем программу"),
            Self::Register => tr("Registering it with Windows", "Регистрируем в Windows"),
            Self::Shortcuts => tr("Making shortcuts", "Создаём ярлыки"),
            Self::Unregister => tr("Removing its entries from Windows", "Убираем записи из Windows"),
            Self::Files => tr("Deleting files", "Удаляем файлы"),
        }
    }
}

/// What became of the Perron that ran before the installation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Before {
    NoneRan,
    Closed,
    /// It didn't leave when asked, and runs on from its old file.
    StillRuns,
}

fn close_running() -> Before {
    if !desktop::is_running() {
        return Before::NoneRan;
    }
    if desktop::ask_to_quit(Duration::from_secs(5)) { Before::Closed } else { Before::StillRuns }
}

/// A name for the program that makes way, freed by deleting what an earlier update left there. One
/// that still runs from there keeps it.
fn free_old_name(exe: &Path) -> PathBuf {
    let name = |n: u32| exe.with_extension(if n == 1 { "old.exe".to_owned() } else { format!("old{n}.exe") });
    let is_free = |path: &PathBuf| fs::remove_file(path).is_ok() || !path.exists();
    (1..100).map(name).find(is_free).unwrap_or_else(|| name(1))
}

/// Puts this very program at `exe`.
fn replace(exe: &Path) -> io::Result<()> {
    let (new, old) = (exe.with_extension("new.exe"), free_old_name(exe));
    // Copies the content alone: the mark "came from the internet" would make Windows question
    // every start of a program the person has already agreed to.
    io::copy(&mut fs::File::open(env::current_exe()?)?, &mut fs::File::create(&new)?)?;
    if exe.exists() {
        // A running exe can't be overwritten, but it can be renamed.
        fs::rename(exe, &old)?;
    }
    if let Err(e) = fs::rename(&new, exe) {
        let _ = fs::rename(&old, exe);
        return Err(e);
    }
    // Stays until the next time if it still runs.
    let _ = fs::remove_file(&old);
    Ok(())
}

/// Installs this program, or puts it over an older one. `tell` hears of each step as it begins.
pub fn install(options: &Options, tell: &mut dyn FnMut(Step)) -> io::Result<Before> {
    let exe = installed_exe();
    let mut before = Before::NoneRan;
    if !is_same_file(&env::current_exe()?, &exe) {
        tell(Step::Close);
        before = close_running();
        tell(Step::Copy);
        fs::create_dir_all(exe.parent().expect("bin has a parent"))?;
        replace(&exe)?;
    }
    install_mod()?;
    // Writes the first settings, and names what follows in their language.
    Config::load();
    tell(Step::Register);
    register(&exe)?;
    list_among_apps(&exe)?;
    if let Some(on) = options.start_with_windows {
        set_start_with_windows(on)?;
    }
    tell(Step::Shortcuts);
    shortcuts(&exe, &Shortcuts::Make { on_desktop: options.desktop_shortcut })?;
    win::refresh_icons();
    Ok(before)
}

/// Whether Claude Code is set to load Perron's mod, which goes together with the program.
pub fn is_mod_connected() -> bool {
    let plain = |text: String| text.to_lowercase().replace(r"\\", "/").replace('\\', "/");
    let folder = plain(perron_dir().join("mod").display().to_string());
    fs::read_to_string(claude_dir().join("settings.json")).is_ok_and(|text| plain(text).contains(&folder))
}

/// Names of the profiles whose Claude keeps its data in Perron's folder, sign-in included.
pub fn profiles_inside(config: &Config) -> Vec<String> {
    inside(config).map(|p| p.name.clone()).collect()
}

fn inside(config: &Config) -> impl Iterator<Item = &crate::config::Profile> {
    let is_inside = |p: &&crate::config::Profile| p.data_dir.as_ref().is_some_and(|dir| dir.starts_with(perron_dir()));
    config.profiles.iter().chain(&config.removed).filter(is_inside)
}

/// Deletes a file or a whole folder. A link is deleted itself, never what it points to: the
/// terminals' folders hold links into the person's own `~\.claude`.
fn remove_tree(path: &Path) -> io::Result<()> {
    const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    let about = match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        other => other?,
    };
    let has = |attribute| about.file_attributes() & attribute != 0;
    if !has(FILE_ATTRIBUTE_DIRECTORY) {
        let mut permissions = about.permissions();
        if permissions.readonly() {
            #[allow(clippy::permissions_set_readonly_false, reason = "on Windows it is only an attribute")]
            permissions.set_readonly(false);
            fs::set_permissions(path, permissions)?;
        }
        return fs::remove_file(path);
    }
    if !has(FILE_ATTRIBUTE_REPARSE_POINT) {
        for entry in fs::read_dir(path)? {
            remove_tree(&entry?.path())?;
        }
    }
    // Takes away an empty folder or a link, and refuses anything that still holds files.
    fs::remove_dir(path)
}

/// Whether `dir` can be Perron's own folder: `C:\\`, for one, has a `windows` that isn't Perron's.
fn is_own_folder(dir: &Path) -> bool {
    dir.is_absolute() && dir.parent().is_some_and(|parent| parent.parent().is_some()) && !home().starts_with(dir)
}

/// Takes back everything `install` put into Windows. Claude's own data always stays; Perron's
/// settings and the added profiles' data go only `and_data`. The program itself goes last, with
/// [`erase_program`].
pub fn uninstall(and_data: bool, tell: &mut dyn FnMut(Step)) -> io::Result<()> {
    if and_data {
        let config = Config::peek();
        let mut open: Vec<String> = inside(&config).filter(|p| claude::status(p).is_running).map(|p| p.name.clone()).collect();
        if open.is_empty() {
            open = open_folders(&perron_dir().join("windows"));
        }
        if !open.is_empty() {
            let open = open.join(", ");
            return Err(io::Error::other(crate::t!(
                "First close the Claude windows whose data is to be deleted: {open}",
                "Сначала закройте окна Claude, данные которых нужно удалить: {open}"
            )));
        }
    }
    tell(Step::Close);
    if close_running() == Before::StillRuns {
        return Err(io::Error::other(tr("Perron still runs. Quit it from its icon near the clock", "Perron ещё работает. Закройте его через значок возле часов")));
    }
    tell(Step::Unregister);
    set_start_with_windows(false)?;
    gone(hkcu().delete_subkey_all(format!(r"Software\Classes\{PROG_ID}")))?;
    gone(hkcu().delete_subkey_all(r"Software\Perron"))?;
    gone(hkcu().delete_subkey_all(format!(r"Software\Classes\AppUserModelId\{}", crate::notify::APP_ID)))?;
    let registered = hkcu().open_subkey_with_flags(r"Software\RegisteredApplications", KEY_SET_VALUE);
    gone(registered.and_then(|key| key.delete_value("Perron")))?;
    tell(Step::Shortcuts);
    shortcuts(&installed_exe(), &Shortcuts::Remove)?;
    tell(Step::Files);
    // Its settings may be out of reach, and that is no reason to keep Perron.
    let _ = crate::claude_code::set_connected(false);
    remove_tree(&perron_dir().join("mod"))?;
    if and_data {
        remove_data(&perron_dir())?;
    }
    // Until here a second try can start from the list of apps.
    gone(hkcu().delete_subkey_all(APPS_KEY))?;
    win::refresh_icons();
    Ok(())
}

/// Data folders some Claude runs on, whatever the settings say: they may be lost or unreadable.
fn open_folders(windows: &Path) -> Vec<String> {
    let folders = fs::read_dir(windows).into_iter().flatten().flatten();
    let is_open = |folder: &fs::DirEntry| win::pid_for_data_dir(&folder.path()).is_some();
    folders.filter(is_open).map(|folder| folder.file_name().to_string_lossy().into_owned()).collect()
}

/// Deletes what Perron has made in its folder but for the program, which may be the one that runs now.
fn remove_data(dir: &Path) -> io::Result<()> {
    if !is_own_folder(dir) {
        let dir = dir.display();
        return Err(io::Error::other(crate::t!(
            "{dir} may hold more than Perron’s data. Delete that by hand",
            "В {dir} могут быть не только данные Perron. Удалите их вручную"
        )));
    }
    own_entries(dir)?.iter().try_for_each(|path| remove_tree(path))
}

/// Deletes the installed program a moment after this process ends, since a running one can't
/// delete itself, and its folders if they are empty then.
pub fn erase_program() -> io::Result<()> {
    let clean = |path: PathBuf| PathBuf::from(path.to_string_lossy().replace('/', r"\"));
    let (dir, bin) = (clean(perron_dir()), clean(perron_dir().join("bin")));
    // Waits a second. `timeout` would refuse to run without a console.
    let wait = "ping -n 2 127.0.0.1 >nul";
    let sweep = r#"del /f /q "%PERRON_BIN%\perron.exe" "%PERRON_BIN%\perron.old*.exe" "%PERRON_BIN%\perron.new.exe" 2>nul"#;
    let folders = r#"rd "%PERRON_BIN%" 2>nul & rd "%PERRON_DIR%" 2>nul"#;
    let script = format!(r#"for /l %i in (1,1,20) do @({sweep} & if exist "%PERRON_BIN%\perron.exe" ({wait}) else ({folders} & exit))"#);
    win::leave_behind(&script, &env::temp_dir(), &[("PERRON_BIN", &bin), ("PERRON_DIR", &dir)])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!("perron-{name}-{}", std::process::id()));
        let _ = remove_tree(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn junction(link: &Path, target: &Path) {
        let made = win::run_hidden(Command::new("cmd").args(["/d", "/c", "mklink", "/J"]).arg(link).arg(target)).unwrap();
        assert!(made.status.success());
    }

    #[test]
    fn deleting_a_folder_spares_what_its_links_point_to() {
        let root = folder("links");
        let (own, theirs) = (root.join("own"), root.join("theirs"));
        fs::create_dir_all(theirs.join("deep")).unwrap();
        fs::write(theirs.join("deep/session.jsonl"), "kept").unwrap();
        fs::create_dir_all(own.join("terminals/work")).unwrap();
        fs::write(own.join("terminals/work/.claude.json"), "gone").unwrap();
        junction(&own.join(r"terminals\work\projects"), &theirs);
        assert!(own.join("terminals/work/projects/deep/session.jsonl").exists());

        remove_tree(&own).unwrap();
        assert!(!own.exists());
        assert_eq!(fs::read_to_string(theirs.join("deep/session.jsonl")).unwrap(), "kept");

        // The same when the very folder to delete is a link.
        junction(&own, &theirs);
        remove_tree(&own).unwrap();
        assert!(!own.exists() && theirs.join("deep/session.jsonl").exists());
        remove_tree(&root).unwrap();
    }

    #[test]
    fn read_only_files_go_too_and_nothing_is_no_error() {
        let root = folder("read-only");
        let file = root.join("pack");
        fs::write(&file, "x").unwrap();
        let mut permissions = fs::metadata(&file).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&file, permissions).unwrap();
        remove_tree(&root).unwrap();
        remove_tree(&root).unwrap();
    }

    #[test]
    fn the_data_goes_and_the_program_waits() {
        let root = folder("data");
        for file in ["config.json", "windows/claude-1/config.json", "bin/perron.exe", "photos/cat.jpg"] {
            fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
            fs::write(root.join(file), "x").unwrap();
        }
        remove_data(&root).unwrap();
        let mut left: Vec<_> = fs::read_dir(&root).unwrap().map(|e| e.unwrap().file_name()).collect();
        left.sort();
        assert_eq!(left, ["bin", "photos"], "what isn't Perron's stays");
        remove_tree(&root).unwrap();
    }

    #[test]
    fn an_older_program_that_still_runs_does_not_stop_the_next_update() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = folder("old-names");
        let exe = root.join("perron.exe");
        assert_eq!(free_old_name(&exe), root.join("perron.old.exe"));
        fs::write(root.join("perron.old.exe"), "x").unwrap();
        // Held as Windows holds a running program: it can be read, not deleted.
        let running = fs::OpenOptions::new().read(true).share_mode(1).open(root.join("perron.old.exe")).unwrap();
        assert_eq!(free_old_name(&exe), root.join("perron.old2.exe"));
        drop(running);
        assert_eq!(free_old_name(&exe), root.join("perron.old.exe"));
        remove_tree(&root).unwrap();
    }

    #[test]
    fn only_a_folder_of_its_own_is_emptied() {
        assert!(is_own_folder(&home().join(".perron")));
        assert!(!is_own_folder(&home()));
        assert!(!is_own_folder(home().parent().unwrap()));
        assert!(!is_own_folder(Path::new(r"C:\")));
        assert!(!is_own_folder(Path::new("perron")));
    }
}
