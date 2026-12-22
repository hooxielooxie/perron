//! `setup.rs` for macOS and Linux: Perron's files, its place among the programs and the
//! `claude://` registration.

use std::path::{Path, PathBuf};
use std::time::Duration;
use std::{env, fs, io};

use std::os::unix::fs::PermissionsExt;

use crate::config::{Config, home, own_entries, perron_dir};
use crate::lang::tr;
use crate::{claude, desktop, win};

/// Perron's name among the programs that open links.
#[cfg(target_os = "linux")]
pub const PROG_ID: &str = "perron.desktop";
#[cfg(target_os = "macos")]
pub const PROG_ID: &str = "app.perron.Perron";

#[cfg(target_os = "linux")]
use linux as system;
#[cfg(target_os = "macos")]
use mac as system;

pub use system::open_default_apps;
use system::{installed_exe, own_place};

/// The mod for Claude Code. It calls this program, so both are installed together.
const MOD: [(&str, &str); 3] = [
    (".claude-plugin/plugin.json", include_str!("../mod/.claude-plugin/plugin.json")),
    ("hooks/hooks.json", include_str!("../mod/hooks/hooks.json")),
    ("hooks/register.tsx", include_str!("../mod/hooks/register.tsx")),
];

fn write(file: &Path, content: impl AsRef<[u8]>) -> io::Result<()> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    fs::write(file, content)
}

fn remove(file: &Path) -> io::Result<()> {
    match fs::remove_file(file) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Puts this program at `exe`. A new file takes the old one's name, as a running program can't be
/// written over.
fn copy_program(exe: &Path) -> io::Result<()> {
    let current = env::current_exe()?;
    if exe.exists() && fs::canonicalize(exe)? == fs::canonicalize(&current)? {
        return Ok(());
    }
    let new = exe.with_extension("new");
    write(&new, fs::read(&current)?)?;
    fs::set_permissions(&new, fs::Permissions::from_mode(0o755))?;
    fs::rename(&new, exe)
}

/// Whether Perron starts when the person signs in to the computer. The name is the one `setup.rs` has.
pub fn starts_with_windows() -> bool {
    system::autostart_file().exists()
}

pub fn set_start_with_windows(on: bool) -> io::Result<()> {
    let file = system::autostart_file();
    if !on {
        return remove(&file);
    }
    // One that runs from an image or an unpacked archive has no copy yet that could be started.
    if !program().exists() {
        make_ready(&mut |_| ())?;
    }
    write(&file, system::autostart_text())
}

/// The program that the system starts: the one that runs, if it has a lasting place of its own,
/// as a package gives it; else the copy that `install` makes.
fn program() -> PathBuf {
    own_place().unwrap_or_else(installed_exe)
}

/// Starts the installed Perron, in the tray or with its window.
pub fn start_installed(is_hidden: bool) -> io::Result<()> {
    let args: &[_] = if is_hidden { &["--tray".into()] } else { &[] };
    win::spawn_detached(&program(), args, Some(&home()))
}

/// What the person can choose about an installation: here nothing, as only Windows has a window
/// that asks.
pub struct Options;

impl Options {
    pub fn usual() -> Self {
        Self
    }
}

/// The parts of installing and removing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Close,
    Copy,
    Register,
    Unregister,
    Files,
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

/// Installs this program, or puts it over an older one. `tell` hears of each step as it begins.
pub fn install(_options: &Options, tell: &mut dyn FnMut(Step)) -> io::Result<Before> {
    tell(Step::Close);
    let before = close_running();
    make_ready(tell)?;
    Ok(before)
}

/// Everything of an installation that a running Perron can do itself.
fn make_ready(tell: &mut dyn FnMut(Step)) -> io::Result<()> {
    tell(Step::Copy);
    if own_place().is_none() {
        copy_program(&installed_exe())?;
    }
    for (name, text) in MOD {
        write(&perron_dir().join("mod").join(name), text)?;
    }
    // Writes the first settings, and names what follows in their language.
    Config::load();
    tell(Step::Register);
    system::register()
}

/// Takes back everything `install` put into the system. Claude's own data always stays; Perron's
/// settings and the added profiles' data go only `and_data`. The program itself goes last, with
/// [`erase_program`].
pub fn uninstall(and_data: bool, tell: &mut dyn FnMut(Step)) -> io::Result<()> {
    if and_data {
        let config = Config::peek();
        let is_inside = |p: &&crate::config::Profile| p.data_dir.as_ref().is_some_and(|dir| dir.starts_with(perron_dir()));
        let inside = config.profiles.iter().chain(&config.removed).filter(is_inside);
        let open: Vec<&str> = inside.filter(|p| claude::status(p).is_running).map(|p| p.name.as_str()).collect();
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
        return Err(io::Error::other(tr("Perron still runs. Quit it first", "Perron ещё работает. Сначала закройте его")));
    }
    tell(Step::Unregister);
    set_start_with_windows(false)?;
    system::unregister()?;
    tell(Step::Files);
    // Its settings may be out of reach, and that is no reason to keep Perron.
    let _ = crate::claude_code::set_connected(false);
    remove_tree(&perron_dir().join("mod"))?;
    if and_data { remove_data(&perron_dir()) } else { Ok(()) }
}

/// Deletes a file or a whole folder. A link is deleted itself, never what it points to: the
/// terminals' folders hold links into the person's own `~/.claude`.
fn remove_tree(path: &Path) -> io::Result<()> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        // The standard library's own removal follows no links.
        Ok(about) if about.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
    }
}

/// Whether `dir` can be Perron's own folder, and not one of the system or the whole home folder.
fn is_own_folder(dir: &Path) -> bool {
    dir.is_absolute() && dir.parent().is_some_and(|parent| parent.parent().is_some()) && !home().starts_with(dir)
}

/// Deletes what Perron has made in its folder but for the program.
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

/// Deletes the copy that `install` made; here even a running program can be. One from a package
/// goes with its package.
pub fn erase_program() -> io::Result<()> {
    system::erase()?;
    // These go only when nothing else is in them.
    let _ = fs::remove_dir(perron_dir().join("bin"));
    let _ = fs::remove_dir(perron_dir());
    Ok(())
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::process::Command;

    use crate::config::{config_dir, data_home};

    pub fn installed_exe() -> PathBuf {
        perron_dir().join("bin/perron")
    }

    /// This program, if it came with a package that already told the desktop about it.
    pub fn own_place() -> Option<PathBuf> {
        let shares = env::var("XDG_DATA_DIRS").ok().filter(|dirs| !dirs.is_empty());
        let shares = shares.unwrap_or_else(|| "/usr/local/share:/usr/share".into());
        let exe = env::current_exe().ok()?;
        is_packaged(&exe, &shares).then_some(exe)
    }

    /// Whether `exe` lies beside one of the `shares`, and that one holds Perron's own entry.
    pub(super) fn is_packaged(exe: &Path, shares: &str) -> bool {
        let Some(share) = exe.parent().and_then(Path::parent).map(|prefix| prefix.join("share")) else { return false };
        env::split_paths(shares).any(|dir| dir == share) && share.join("applications").join(PROG_ID).is_file()
    }

    pub fn erase() -> io::Result<()> {
        remove(&installed_exe())
    }

    fn desktop_file() -> PathBuf {
        data_home().join("applications").join(PROG_ID)
    }

    fn icon_file() -> PathBuf {
        data_home().join("icons/hicolor/256x256/apps/perron.png")
    }

    /// A path as one argument of a .desktop file's `Exec` line.
    pub(super) fn exec_word(path: &Path) -> String {
        let mut word = String::from("\"");
        for c in path.to_string_lossy().chars() {
            match c {
                '"' | '`' | '$' => word.extend(['\\', '\\', c]),
                '\\' => word.push_str(r"\\\\"),
                '%' => word.push_str("%%"),
                _ => word.push(c),
            }
        }
        word + "\""
    }

    fn entry(exec: &str, more: &str) -> String {
        let about = tr("Several Claudes, each with its own sign-in", "Несколько Claude, каждый со своим входом");
        format!(
            "[Desktop Entry]\nType=Application\nName=Perron\nComment={about}\nExec={exec}\nIcon=perron\n\
             Terminal=false\nCategories=Utility;\nStartupWMClass=Perron\n{more}"
        )
    }

    pub fn register() -> io::Result<()> {
        if let Some(exe) = own_place() {
            // The package's entry serves; one of an earlier copy would hide it.
            unregister()?;
            // The mod looks for Perron here on every system.
            remove(&installed_exe())?;
            fs::create_dir_all(perron_dir().join("bin"))?;
            return win::link_folder(&installed_exe(), &exe);
        }
        write(&icon_file(), include_bytes!("../assets/perron.png"))?;
        let exec = format!("{} %u", exec_word(&installed_exe()));
        write(&desktop_file(), entry(&exec, "MimeType=x-scheme-handler/claude;\n"))?;
        refresh();
        Ok(())
    }

    pub fn unregister() -> io::Result<()> {
        remove(&desktop_file())?;
        remove(&icon_file())?;
        refresh();
        Ok(())
    }

    /// Tells the desktop about the change. Not every one has this helper, nor needs it.
    fn refresh() {
        let _ = win::run_hidden(Command::new("update-desktop-database").arg(data_home().join("applications")));
    }

    /// Makes Perron the one that opens `claude://` links.
    pub fn open_default_apps() -> io::Result<()> {
        super::make_ready(&mut |_| ())?;
        let done = win::run_hidden(Command::new("xdg-mime").args(["default", PROG_ID, "x-scheme-handler/claude"]));
        match done {
            Ok(done) if done.status.success() => Ok(()),
            Ok(done) => Err(io::Error::other(String::from_utf8_lossy(&done.stderr).trim().to_owned())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                Err(io::Error::new(e.kind(), tr("xdg-mime is missing (package xdg-utils)", "нет xdg-mime (пакет xdg-utils)")))
            }
            Err(e) => Err(e),
        }
    }

    pub fn autostart_file() -> PathBuf {
        config_dir().join("autostart").join(PROG_ID)
    }

    pub fn autostart_text() -> String {
        entry(&format!("{} --tray", exec_word(&program())), "")
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use std::process::Command;

    use objc2_foundation::NSString;

    fn bundle() -> PathBuf {
        home().join("Applications/Perron.app")
    }

    pub fn installed_exe() -> PathBuf {
        bundle().join("Contents/MacOS/perron")
    }

    /// This program, if it is in a bundle that stays: not on a disk image, nor in the passing copy
    /// macOS runs a fresh download from.
    pub fn own_place() -> Option<PathBuf> {
        let exe = env::current_exe().ok()?;
        let is_bundled = exe.parent().is_some_and(|dir| dir.ends_with("Contents/MacOS"));
        let is_passing = exe.starts_with("/Volumes") || exe.to_string_lossy().contains("/AppTranslocation/");
        (is_bundled && !is_passing).then_some(exe)
    }

    /// Only the bundle where `install` makes one; one that runs from elsewhere is the person's to remove.
    pub fn erase() -> io::Result<()> {
        if own_place().is_some_and(|exe| exe != installed_exe()) { Ok(()) } else { remove_tree(&bundle()) }
    }

    /// A link to the program at the place where the mod looks for it on every system.
    fn command() -> PathBuf {
        perron_dir().join("bin/perron")
    }

    const INFO: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>PROG_ID</string>
  <key>CFBundleName</key><string>Perron</string>
  <key>CFBundleExecutable</key><string>perron</string>
  <key>CFBundleIconFile</key><string>perron</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>VERSION</string>
  <key>CFBundleVersion</key><string>VERSION</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>CFBundleURLTypes</key><array><dict>
    <key>CFBundleURLName</key><string>Claude</string>
    <key>CFBundleURLSchemes</key><array><string>claude</string></array>
  </dict></array>
</dict></plist>
"#;

    /// A macOS icon file that holds one picture of 1024 pixels.
    fn icon(png: &[u8]) -> Vec<u8> {
        let size = |len: usize| (len as u32).to_be_bytes();
        [b"icns".as_slice(), &size(png.len() + 16), b"ic10", &size(png.len() + 8), png].concat()
    }

    pub fn register() -> io::Result<()> {
        let program = program();
        let bundle = program.ancestors().nth(3).unwrap_or(&program);
        if own_place().is_none() {
            write_about()?;
        }
        remove(&command())?;
        fs::create_dir_all(perron_dir().join("bin"))?;
        win::link_folder(&command(), &program)?;
        // Makes macOS look at the bundle now rather than when it is first opened.
        let tool = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";
        let _ = win::run_hidden(Command::new(tool).arg("-f").arg(bundle));
        Ok(())
    }

    /// The parts of Perron's own bundle beside the program.
    fn write_about() -> io::Result<()> {
        let info = INFO.replace("PROG_ID", PROG_ID).replace("VERSION", env!("CARGO_PKG_VERSION"));
        write(&bundle().join("Contents/Info.plist"), info)?;
        write(&bundle().join("Contents/Resources/perron.icns"), icon(include_bytes!("../assets/perron-1024.png")))?;
        Ok(())
    }

    pub fn unregister() -> io::Result<()> {
        remove(&command())
    }

    #[link(name = "CoreServices", kind = "framework")]
    unsafe extern "C" {
        /// NSString stands for CFString in every call.
        fn LSSetDefaultHandlerForURLScheme(scheme: *const NSString, bundle_id: *const NSString) -> i32;
    }

    /// Makes Perron the one that opens `claude://` links; macOS asks the person to agree.
    pub fn open_default_apps() -> io::Result<()> {
        super::make_ready(&mut |_| ())?;
        let (scheme, id) = (NSString::from_str("claude"), NSString::from_str(PROG_ID));
        // SAFETY: both strings live through the call, which only reads them.
        match unsafe { LSSetDefaultHandlerForURLScheme(&*scheme, &*id) } {
            0 => Ok(()),
            code => Err(io::Error::other(format!("LaunchServices {code}"))),
        }
    }

    pub fn autostart_file() -> PathBuf {
        home().join("Library/LaunchAgents").join(format!("{PROG_ID}.plist"))
    }

    pub fn autostart_text() -> String {
        let exe = program().to_string_lossy().replace('&', "&amp;").replace('<', "&lt;");
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>{PROG_ID}</string>
  <key>ProgramArguments</key><array><string>{exe}</string><string>--tray</string></array>
  <key>RunAtLoad</key><true/>
</dict></plist>
"#
        )
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_one_word_of_an_exec_line() {
        assert_eq!(linux::exec_word(Path::new("/home/a b/100%/perron")), r#""/home/a b/100%%/perron""#);
        assert_eq!(linux::exec_word(Path::new("/a$b")), r#""/a\\$b""#);
    }

    #[test]
    fn only_a_program_with_its_entry_where_the_desktop_looks_is_a_packages_own() {
        let prefix = env::temp_dir().join(format!("perron-prefix-{}", std::process::id()));
        let (exe, share) = (prefix.join("bin/perron"), prefix.join("share"));
        let shares = format!("/usr/share:{}", share.display());
        assert!(!linux::is_packaged(&exe, &shares));
        write(&share.join("applications/perron.desktop"), "").unwrap();
        assert!(linux::is_packaged(&exe, &shares));
        assert!(!linux::is_packaged(&exe, "/usr/share"));
        fs::remove_dir_all(prefix).unwrap();
    }

    #[test]
    fn removing_a_folder_leaves_what_its_links_lead_to() {
        let dir = env::temp_dir().join(format!("perron-links-{}", std::process::id()));
        write(&dir.join("theirs/kept"), "x").unwrap();
        fs::create_dir_all(dir.join("own")).unwrap();
        win::link_folder(&dir.join("own/link"), &dir.join("theirs")).unwrap();
        remove_tree(&dir.join("own")).unwrap();
        assert!(!dir.join("own").exists() && dir.join("theirs/kept").exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
