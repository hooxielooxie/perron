//! What `win.rs` does, for macOS and Linux: finding Claude's processes, starting programs that
//! outlive Perron, and the system's typefaces.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};
use std::{env, fs, thread};

use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::process::CommandExt;

use raw_window_handle::HasWindowHandle;

use crate::config::{Profile, claude_dir, home, perron_dir};
use crate::t;

/// Neither system gives a window a number that other calls could use. 0 stands for Perron's own.
pub fn handle_of(_window: &impl HasWindowHandle) -> Option<isize> {
    Some(0)
}

/// Only Windows' title bars are painted by hand; here the system's follow its own theme.
pub fn paint_title_bar(_window: isize, _fill: [u8; 4], _text: [u8; 4], _is_dark: bool) {}

/// Another program's window can't be painted here, so the setting for it is not shown.
pub fn paint_frame(_window: isize, _color: Option<[u8; 3]>) {}

/// Whether the system shows animations: its accessibility settings can turn them off.
#[cfg(target_os = "macos")]
pub fn shows_animations() -> bool {
    !mac::reduces_motion()
}

/// Asked once, off the UI thread, as only another program can tell. Until it does, things move.
#[cfg(target_os = "linux")]
pub fn shows_animations() -> bool {
    use std::sync::Once;
    use std::sync::atomic::{AtomicBool, Ordering};
    static ASK: Once = Once::new();
    static ARE_SHOWN: AtomicBool = AtomicBool::new(true);
    ASK.call_once(|| {
        thread::spawn(|| {
            let answer = run_hidden(Command::new("gsettings").args(["get", "org.gnome.desktop.interface", "enable-animations"]));
            let is_off = answer.is_ok_and(|said| said.stdout.starts_with(b"false"));
            ARE_SHOWN.store(!is_off, Ordering::Relaxed);
        });
    });
    ARE_SHOWN.load(Ordering::Relaxed)
}

/// The process that runs Claude on `data_dir`, if any. Chromium marks a folder in use with the
/// link `SingletonLock`, which points at "computer-process".
pub fn pid_for_data_dir(data_dir: &Path) -> Option<u32> {
    let lock = data_dir.join("SingletonLock");
    let pid = pid_in_lock(&fs::read_link(&lock).ok()?.to_string_lossy())?;
    let made = lock.symlink_metadata().ok()?.modified().ok()?;
    // A Claude that crashed leaves its lock, and the number may since have gone to another
    // program, even to a Claude Code. Only the one that made the lock is older than it.
    let is_owner = started_at(&process(pid)?)? <= made + CLOCK_CORRECTION;
    (is_owner && program_of(pid)?.to_lowercase().contains("claude")).then_some(pid)
}

/// How much the computer's clock may have been set back or forth since the lock was made.
const CLOCK_CORRECTION: Duration = Duration::from_secs(60);

fn pid_in_lock(target: &str) -> Option<u32> {
    // The computer's name may have dashes of its own.
    target.rsplit_once('-')?.1.parse().ok().filter(|pid| *pid > 0)
}

/// What the system knows of a running process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Facts {
    parent: u32,
    /// When it started, in the system's own count. Together with the number it names one process.
    started: u64,
}

/// `None` when there is no such process, or it has ended and only waits to be cleared away.
#[cfg(target_os = "linux")]
fn process(pid: u32) -> Option<Facts> {
    facts_in(&fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
}

#[cfg(any(test, target_os = "linux"))]
fn facts_in(stat: &str) -> Option<Facts> {
    // The name in brackets may hold anything, brackets and spaces too.
    let fields: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
    if matches!(*fields.first()?, "Z" | "X") {
        return None;
    }
    Some(Facts { parent: fields.get(1)?.parse().ok()?, started: fields.get(19)?.parse().ok()? })
}

#[cfg(target_os = "linux")]
fn started_at(facts: &Facts) -> Option<SystemTime> {
    let stat = fs::read_to_string("/proc/stat").ok()?;
    let boot: u64 = stat.lines().find_map(|line| line.strip_prefix("btime "))?.trim().parse().ok()?;
    // SAFETY: a plain question about the system.
    let ticks = u64::try_from(unsafe { libc::sysconf(libc::_SC_CLK_TCK) }).ok().filter(|ticks| *ticks > 0)?;
    Some(SystemTime::UNIX_EPOCH + Duration::from_secs(boot + facts.started / ticks))
}

#[cfg(target_os = "macos")]
fn process(pid: u32) -> Option<Facts> {
    // SAFETY: the structure is plain numbers, for which zeros are fine, and its size is given.
    let (info, len) = unsafe {
        let mut info: libc::proc_bsdinfo = std::mem::zeroed();
        let size = size_of::<libc::proc_bsdinfo>() as i32;
        let len = libc::proc_pidinfo(i32::try_from(pid).ok()?, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size);
        (info, len)
    };
    let is_there = len as usize == size_of::<libc::proc_bsdinfo>() && info.pbi_status != libc::SZOMB;
    is_there.then(|| Facts { parent: info.pbi_ppid, started: info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec })
}

#[cfg(target_os = "macos")]
fn started_at(facts: &Facts) -> Option<SystemTime> {
    Some(SystemTime::UNIX_EPOCH + Duration::from_micros(facts.started))
}

/// The numbers of all processes.
#[cfg(target_os = "linux")]
fn all_processes() -> Vec<u32> {
    let Ok(entries) = fs::read_dir("/proc") else { return Vec::new() };
    entries.flatten().filter_map(|entry| entry.file_name().to_str()?.parse().ok()).collect()
}

#[cfg(target_os = "macos")]
fn all_processes() -> Vec<u32> {
    let mut pids = vec![0u32; 16 * 1024];
    // SAFETY: the buffer is as long as the call is told, in bytes.
    let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), (pids.len() * size_of::<u32>()) as i32) };
    pids.truncate(usize::try_from(count).unwrap_or(0));
    pids
}

/// `root` and all that came from it, up to the next of `roots`.
fn family(root: u32, roots: &[u32], parents: &[(u32, u32)]) -> Vec<u32> {
    let mut out = vec![root];
    let mut i = 0;
    while let Some(&parent) = out.get(i) {
        for (child, _) in parents.iter().filter(|(_, from)| *from == parent) {
            if !out.contains(child) && !roots.contains(child) {
                out.push(*child);
            }
        }
        i += 1;
    }
    out
}

/// Every process with the one that started it.
fn parents() -> Vec<(u32, u32)> {
    all_processes().into_iter().filter_map(|pid| Some((pid, process(pid)?.parent))).collect()
}

/// A running program, held by its number and the moment it started, so that a number which has
/// gone to another program is never mistaken for it.
pub struct Process {
    pid: u32,
    facts: Facts,
}

impl Process {
    pub fn open(pid: u32) -> Option<Self> {
        Some(Self { pid, facts: process(pid)? })
    }

    pub fn has_ended(&self) -> bool {
        process(self.pid).is_none_or(|now| now.started != self.facts.started)
    }

    /// Asks the program to quit, as the system does before it shuts down.
    pub fn ask_to_quit(&self) -> io::Result<()> {
        self.signal(libc::SIGTERM)
    }

    /// Ends the program at once; what it had not saved is lost.
    pub fn end(&self) -> io::Result<()> {
        self.signal(libc::SIGKILL)
    }

    fn signal(&self, signal: i32) -> io::Result<()> {
        if self.has_ended() {
            return Ok(());
        }
        // Below 1 a number would mean whole groups of processes.
        let pid = i32::try_from(self.pid).ok().filter(|pid| *pid > 0).ok_or(io::ErrorKind::InvalidInput)?;
        // SAFETY: the call takes two numbers and touches no memory.
        if unsafe { libc::kill(pid, signal) } == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    pub bytes: u64,
    pub processes: usize,
}

/// What each of these programs takes together with the processes it started.
pub fn memory_of(programs: &[u32]) -> Vec<Memory> {
    if programs.is_empty() {
        return Vec::new();
    }
    let parents = parents();
    let measure = |root: &u32| {
        let sizes: Vec<u64> = family(*root, programs, &parents).into_iter().filter_map(memory).collect();
        Memory { bytes: sizes.iter().sum(), processes: sizes.len() }
    };
    programs.iter().map(measure).collect()
}

/// Bytes of memory that only this process holds.
#[cfg(target_os = "linux")]
fn memory(pid: u32) -> Option<u64> {
    let text = fs::read_to_string(format!("/proc/{pid}/statm")).ok()?;
    let mut pages = text.split_whitespace().skip(1).map(|n| n.parse::<u64>().ok());
    let (resident, shared) = (pages.next()??, pages.next()??);
    // SAFETY: a plain question about the system.
    let page = u64::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).ok()?;
    Some(resident.saturating_sub(shared) * page)
}

#[cfg(target_os = "macos")]
fn memory(pid: u32) -> Option<u64> {
    // SAFETY: the structure is plain numbers and is the one that this kind of question fills.
    unsafe {
        let mut usage: libc::rusage_info_v4 = std::mem::zeroed();
        let answer = libc::proc_pid_rusage(i32::try_from(pid).ok()?, libc::RUSAGE_INFO_V4, (&raw mut usage).cast());
        (answer == 0).then_some(usage.ri_phys_footprint)
    }
}

/// A part of the screen, in its pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

/// Where a window was. Neither system tells it to another program, so there is never one, and
/// the button that puts windows side by side is not shown.
#[derive(Clone)]
pub enum Place {}

pub fn work_area(_window: isize) -> Option<Area> {
    None
}

pub fn place_of(_window: isize) -> Option<Place> {
    None
}

pub fn put_back(_window: isize, place: &Place) {
    match *place {}
}

pub fn fit(_window: isize, _area: Area) -> bool {
    false
}

/// Only on Windows does Claude's window come back from the tray empty.
pub fn wake(_window: isize) {}

pub fn tray_window(_pid: u32) -> Option<isize> {
    None
}

pub fn is_shown(_window: isize) -> bool {
    true
}

/// Nobody tells whether Perron's window is hidden or covered, so it counts as seen.
pub fn is_in_sight(_window: isize) -> bool {
    true
}

/// Nobody tells where the mouse is while it drags a file; see `App::drag_point`.
pub fn pointer_in(_window: isize) -> Option<(i32, i32)> {
    None
}

/// What a running process was started as; `None` when there is no such process.
#[cfg(target_os = "linux")]
fn program_of(pid: u32) -> Option<String> {
    let line = fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    Some(String::from_utf8_lossy(&line).into_owned())
}

#[cfg(target_os = "macos")]
fn program_of(pid: u32) -> Option<String> {
    let mut path = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: the buffer is as long as the call is told.
    let len = unsafe { libc::proc_pidpath(pid as i32, path.as_mut_ptr().cast(), path.len() as u32) };
    (len > 0).then(|| String::from_utf8_lossy(&path[..len as usize]).into_owned())
}

/// A Claude that can be brought forward. `hwnd` is its process here: neither system lets a
/// program handle another one's windows.
#[derive(Clone, Copy, Debug)]
pub struct AppWindow {
    pub hwnd: isize,
    pub pid: u32,
}

/// The running Claudes, the one in front first.
#[cfg(target_os = "macos")]
pub fn app_windows() -> Vec<AppWindow> {
    let mut apps = mac::running_claudes();
    apps.sort_by_key(|(_, is_active)| !is_active);
    apps.into_iter().map(|(pid, _)| AppWindow { hwnd: pid as isize, pid }).collect()
}

/// Linux has no common way to ask: Wayland tells no program about another one's windows.
#[cfg(target_os = "linux")]
pub fn app_windows() -> Vec<AppWindow> {
    Vec::new()
}

/// Always `false`: the window itself may be closed, so Claude is also started once more, which
/// makes the running one show it.
pub fn bring_forward(_pid: isize) -> bool {
    #[cfg(target_os = "macos")]
    mac::activate(_pid as i32);
    false
}

/// The program that opens `scheme://` links: the name of its .desktop file.
#[cfg(target_os = "linux")]
pub fn link_handler(scheme: &str) -> Option<String> {
    let config = crate::config::config_dir();
    let data = crate::config::data_home().join("applications");
    // Read here rather than asked of xdg-mime, a script too slow to run every two seconds.
    [config, data].iter().find_map(|dir| default_app(&fs::read_to_string(dir.join("mimeapps.list")).ok()?, scheme))
}

#[cfg(any(test, target_os = "linux"))]
fn default_app(mimeapps: &str, scheme: &str) -> Option<String> {
    let kind = format!("x-scheme-handler/{scheme}");
    let defaults = mimeapps.lines().map(str::trim).skip_while(|line| *line != "[Default Applications]").skip(1);
    defaults
        .take_while(|line| !line.starts_with('['))
        .filter_map(|line| line.split_once('='))
        .find(|(name, _)| name.trim() == kind)
        .and_then(|(_, apps)| apps.split(';').next())
        .map(|app| app.trim().to_owned())
}

/// The program that opens `scheme://` links: its bundle identifier.
#[cfg(target_os = "macos")]
pub fn link_handler(scheme: &str) -> Option<String> {
    mac::link_handler(scheme)
}

/// Variables a Claude hands to its children, sign-in included. A Claude started from another
/// Claude's session must not inherit them: it would act as that account.
pub fn is_claude_variable(name: &OsStr) -> bool {
    let name = name.to_string_lossy().to_ascii_uppercase();
    name.starts_with("CLAUDE") || name.starts_with("ANTHROPIC")
}

/// Starts a program that outlives Perron, without this process's Claude variables.
pub fn spawn_detached(program: &Path, args: &[OsString], dir: Option<&Path>) -> io::Result<()> {
    let mut cmd = Command::new(program);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    for (name, _) in env::vars_os().filter(|(name, _)| is_claude_variable(name)) {
        cmd.env_remove(name);
    }
    if let Some(dir) = dir {
        cmd.current_dir(dir);
    }
    // A group of its own: Ctrl+C in the terminal that runs Perron doesn't reach it.
    let mut child = cmd.process_group(0).spawn()?;
    // Someone has to take note of its end, or it stays in the process table.
    thread::spawn(move || child.wait());
    Ok(())
}

/// Runs a helper and waits for it.
pub fn run_hidden(cmd: &mut Command) -> io::Result<std::process::Output> {
    cmd.stdin(Stdio::null()).output()
}

/// Makes `link` lead to the folder `target`.
pub fn link_folder(link: &Path, target: &Path) -> io::Result<()> {
    symlink(target, link)
}

/// Shows a folder or a text in the program the person has for it.
pub fn show_file(path: &Path) -> io::Result<()> {
    let opener = if cfg!(target_os = "macos") { "/usr/bin/open" } else { "xdg-open" };
    spawn_detached(Path::new(opener), &[path.into()], None)
}

/// The full path of a command, if the person has it. A program started from the desktop may get a
/// shorter PATH than a terminal does, so the usual places are looked through as well.
fn find_command(name: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH").unwrap_or_default();
    let usual = [home().join(".local/bin"), "/usr/local/bin".into(), "/usr/bin".into(), "/snap/bin".into()];
    env::split_paths(&path).chain(usual).map(|dir| dir.join(name)).find(|file| file.is_file())
}

/// Claude Desktop itself: a command on Linux, an app on macOS.
#[cfg(target_os = "linux")]
fn desktop_program() -> Option<PathBuf> {
    find_command("claude-desktop")
}

#[cfg(target_os = "macos")]
fn desktop_program() -> Option<PathBuf> {
    let places = [PathBuf::from("/Applications/Claude.app"), home().join("Applications/Claude.app")];
    places.into_iter().find(|app| app.is_dir())
}

pub fn has_desktop() -> bool {
    desktop_program().is_some()
}

fn no_claude() -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, crate::claude::not_installed())
}

/// Starts Claude Desktop with the arguments its Windows version takes: `--user-data-dir=…` and,
/// after `--`, a link.
#[cfg(target_os = "linux")]
pub fn start_desktop(args: &[OsString]) -> io::Result<()> {
    let program = desktop_program().ok_or_else(no_claude)?;
    spawn_detached(&program, args, Some(&home()))
}

#[cfg(target_os = "macos")]
pub fn start_desktop(args: &[OsString]) -> io::Result<()> {
    let app = desktop_program().ok_or_else(no_claude)?;
    let (switches, link) = match args.iter().position(|arg| arg == "--") {
        Some(at) => (&args[..at], args.get(at + 1)),
        None => (args, None),
    };
    if let Some(link) = link {
        let own = crate::config::config_dir().join("Claude");
        let data_dir = switches.iter().find_map(|arg| arg.to_str()?.strip_prefix("--user-data-dir="));
        // A running Claude takes links as an event only; sent to its process, it reaches the
        // right window, whichever others are open.
        if let Some(pid) = pid_for_data_dir(data_dir.map_or(&own, Path::new)) {
            mac::activate(pid as i32);
            return mac::send_link(pid as i32, &link.to_string_lossy());
        }
    }
    // `-n`: another one, even if a Claude runs already.
    let mut all: Vec<OsString> = vec!["-n".into(), "-a".into(), app.into()];
    all.extend(link.cloned());
    if !switches.is_empty() {
        all.push("--args".into());
        all.extend_from_slice(switches);
    }
    spawn_detached(Path::new("/usr/bin/open"), &all, Some(&home()))
}

/// Text as one word for `sh`.
fn quoted(text: impl AsRef<OsStr>) -> String {
    format!("'{}'", text.as_ref().to_string_lossy().replace('\'', r"'\''"))
}

/// The script a terminal runs, but for the folder. It sets everything itself: a terminal that is
/// already open starts it in a process that never sees Perron's variables.
pub fn terminal_script(profile: &Profile) -> String {
    let mut lines = Vec::new();
    // Whatever Claude variables the terminal was started with belong to some other sign-in.
    // Two patterns, as the `sed` of macOS knows no "or" within one.
    let names = r"-e 's/^\(CLAUDE[A-Za-z0-9_]*\)=.*/\1/p' -e 's/^\(ANTHROPIC[A-Za-z0-9_]*\)=.*/\1/p'";
    lines.push(format!("for name in $(env | sed -n {names}); do unset \"$name\"; done"));
    lines.push(r#"PATH="$PATH:$HOME/.local/bin:/usr/local/bin:/opt/homebrew/bin""#.into());
    lines.push(format!(r"printf '\033]0;%s\007' {}", quoted(&profile.name)));
    if profile.cli_dir == claude_dir() {
        lines.push(r#"claude "$@""#.into());
    } else {
        lines.push(format!("export CLAUDE_CONFIG_DIR={}", quoted(&profile.cli_dir)));
        lines.push(format!("claude --settings {} \"$@\"", quoted(claude_dir().join("settings.json"))));
    }
    // The terminal stays open after Claude, as a plain shell.
    lines.push(r#"exec "${SHELL:-/bin/sh}""#.into());
    lines.join("\n") + "\n"
}

/// Opens a terminal window with Claude Code signed in as this profile.
pub fn show_terminal(_profile: &Profile, folder: &Path, script_name: &str, text: &str) -> io::Result<()> {
    let scripts = perron_dir().join("terminals");
    fs::create_dir_all(&scripts)?;
    // `.command` is what macOS opens in Terminal.
    let ending = if cfg!(target_os = "macos") { "command" } else { "sh" };
    let script = scripts.join(format!("{script_name}.{ending}"));
    fs::write(&script, format!("#!/bin/sh\ncd {} || exit 1\n{text}", quoted(folder)))?;
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700))?;
    if cfg!(target_os = "macos") {
        return show_file(&script);
    }
    let terminals: [(&str, &[&str]); 7] = [
        ("xdg-terminal-exec", &[]),
        ("gnome-terminal", &["--"]),
        ("ptyxis", &["--"]),
        ("konsole", &["-e"]),
        ("xfce4-terminal", &["-x"]),
        ("x-terminal-emulator", &["-e"]),
        ("xterm", &["-e"]),
    ];
    let found = terminals.iter().find_map(|(name, before)| Some((find_command(name)?, before)));
    let (program, before) = found.ok_or_else(|| {
        let script = script.display();
        let why = t!("no terminal was found; run {script} in yours", "терминал не найден; запустите {script} в своём");
        io::Error::new(io::ErrorKind::NotFound, why)
    })?;
    let mut args: Vec<OsString> = before.iter().map(OsString::from).collect();
    args.push(script.into());
    spawn_detached(&program, &args, Some(folder))
}

/// One typeface of the window; see `theme::fonts`.
pub struct Face {
    pub family: &'static str,
    pub bytes: &'static [u8],
    pub axes: &'static [(&'static [u8; 4], f32)],
    /// Moves the letters down by this part of their size, to center them in buttons and circles.
    pub shift: f32,
}

const REGULAR: &[(&[u8; 4], f32)] = &[(b"wght", 400.0)];
const SEMIBOLD: &[(&[u8; 4], f32)] = &[(b"wght", 600.0)];

/// The system's own typeface in two weights, and the bundled icons.
pub fn faces() -> Vec<Face> {
    let mut faces = system_faces();
    faces.push(Face { family: "icon", bytes: include_bytes!("../assets/icons.ttf"), axes: &[], shift: 0.0 });
    faces
}

/// Fonts live as long as the program; leaking lets two weights share one copy.
fn read_font(path: &Path) -> Option<&'static [u8]> {
    fs::read(path).ok().map(|bytes| &*bytes.leak())
}

#[cfg(target_os = "macos")]
fn system_faces() -> Vec<Face> {
    let mut faces = Vec::new();
    if let Some(bytes) = read_font(Path::new("/System/Library/Fonts/SFNS.ttf")) {
        faces.push(Face { family: "text", bytes, axes: REGULAR, shift: 0.0 });
        faces.push(Face { family: "strong", bytes, axes: SEMIBOLD, shift: 0.0 });
    }
    // The typeface of German road signs, as Bahnschrift is on Windows.
    if let Some(bytes) = read_font(Path::new("/System/Library/Fonts/Supplemental/DIN Alternate Bold.ttf")) {
        faces.push(Face { family: "sign", bytes, axes: &[], shift: 0.0 });
    }
    faces
}

/// Files of the usual desktop typefaces, best first: regular, then semibold. The same name twice
/// is one file that holds every weight.
#[cfg(target_os = "linux")]
const DESKTOP_FONTS: [(&str, &str); 11] = [
    ("InterVariable.ttf", "InterVariable.ttf"),
    ("Inter[opsz,wght].ttf", "Inter[opsz,wght].ttf"),
    ("Inter-Regular.ttf", "Inter-SemiBold.ttf"),
    ("Inter-Regular.otf", "Inter-SemiBold.otf"),
    ("AdwaitaSans-Regular.ttf", "AdwaitaSans-Regular.ttf"),
    ("Cantarell-VF.otf", "Cantarell-VF.otf"),
    ("UbuntuSans[wdth,wght].ttf", "UbuntuSans[wdth,wght].ttf"),
    ("Ubuntu[wdth,wght].ttf", "Ubuntu[wdth,wght].ttf"),
    ("NotoSans[wdth,wght].ttf", "NotoSans[wdth,wght].ttf"),
    ("NotoSans-Regular.ttf", "NotoSans-Bold.ttf"),
    ("DejaVuSans.ttf", "DejaVuSans-Bold.ttf"),
];

#[cfg(target_os = "linux")]
fn system_faces() -> Vec<Face> {
    let mut files = std::collections::HashMap::new();
    let own = crate::config::data_home().join("fonts");
    for root in [Path::new("/usr/share/fonts"), Path::new("/usr/local/share/fonts"), &own] {
        collect_fonts(root, 6, &mut files);
    }
    let Some((regular, strong)) = DESKTOP_FONTS.iter().find_map(|(a, b)| files.get(*a).zip(files.get(*b))) else {
        return Vec::new();
    };
    let Some(text) = read_font(regular) else { return Vec::new() };
    let bold = if regular == strong { Some(text) } else { read_font(strong) };
    let mut faces = vec![Face { family: "text", bytes: text, axes: REGULAR, shift: 0.0 }];
    faces.extend(bold.map(|bytes| Face { family: "strong", bytes, axes: SEMIBOLD, shift: 0.0 }));
    faces
}

/// Notes where the wanted fonts under `dir` are.
#[cfg(target_os = "linux")]
fn collect_fonts(dir: &Path, depth: u8, files: &mut std::collections::HashMap<String, PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if depth > 0 {
                collect_fonts(&path, depth - 1, files);
            }
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if DESKTOP_FONTS.iter().any(|(a, b)| *a == name || *b == name) {
            files.entry(name).or_insert(path);
        }
    }
}

/// The few AppKit calls Perron needs.
#[cfg(target_os = "macos")]
pub mod mac {
    use std::io;

    use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication, NSWorkspace};
    use objc2_foundation::{NSAppleEventDescriptor, NSAppleEventSendOptions, NSBundle, NSString, NSURL};

    /// The event that carries a link, and the place of the link in it: 'GURL' and '----'.
    pub const GET_URL: u32 = u32::from_be_bytes(*b"GURL");
    pub const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");

    const CLAUDE: &str = "com.anthropic.claudefordesktop";

    /// Each running Claude's process, and whether it is in front.
    pub fn running_claudes() -> Vec<(u32, bool)> {
        let apps = NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(CLAUDE));
        apps.iter().map(|app| (app.processIdentifier() as u32, app.isActive())).collect()
    }

    pub fn activate(pid: i32) {
        if let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) {
            app.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows);
        }
    }

    pub fn reduces_motion() -> bool {
        NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
    }

    pub fn link_handler(scheme: &str) -> Option<String> {
        let link = NSURL::URLWithString(&NSString::from_str(&format!("{scheme}://")))?;
        let app = NSWorkspace::sharedWorkspace().URLForApplicationToOpenURL(&link)?;
        Some(NSBundle::bundleWithURL(&app)?.bundleIdentifier()?.to_string())
    }

    /// Hands a link to one process. macOS itself would pick any of the running Claudes.
    pub fn send_link(pid: i32, link: &str) -> io::Result<()> {
        let target = NSAppleEventDescriptor::descriptorWithProcessIdentifier(pid);
        // -1 and 0: any return number, no transaction.
        let event = NSAppleEventDescriptor::appleEventWithEventClass_eventID_targetDescriptor_returnID_transactionID(
            GET_URL, GET_URL, Some(&target), -1, 0,
        );
        let link = NSAppleEventDescriptor::descriptorWithString(&NSString::from_str(link));
        event.setParamDescriptor_forKeyword(&link, DIRECT_OBJECT);
        event
            .sendEventWithOptions_timeout_error(NSAppleEventSendOptions::NoReply, 10.0)
            .map(drop)
            .map_err(|e| io::Error::other(e.localizedDescription().to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lock_names_its_process() {
        assert_eq!(pid_in_lock("my-computer-4711"), Some(4711));
        assert_eq!(pid_in_lock("computer"), None);
        assert_eq!(pid_in_lock("computer-0"), None);
    }

    #[test]
    fn a_lock_left_by_a_crash_does_not_count() {
        let dir = env::temp_dir().join(format!("perron-lock-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        symlink("computer-2147483600", dir.join("SingletonLock")).unwrap();
        assert_eq!(pid_for_data_dir(&dir), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    /// A running program that looks like a Claude: its command line has the word in it.
    #[cfg(target_os = "linux")]
    fn stand_in(_dir: &Path) -> std::process::Child {
        let child = Command::new("sh").args(["-c", "sleep 30; exit", "claude"]).spawn().unwrap();
        // For a moment after the start the system still shows the command line of the program that
        // started it, and then an empty one.
        for _ in 0..1000 {
            if program_of(child.id()).is_some_and(|line| line.starts_with("sh\0")) {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        child
    }

    /// The same where a process is known by its file: this very program once more, under that name.
    #[cfg(target_os = "macos")]
    fn stand_in(dir: &Path) -> std::process::Child {
        let program = dir.join("claude");
        fs::copy(env::current_exe().unwrap(), &program).unwrap();
        let only = ["--ignored", "--exact", "win::tests::only_waits"];
        Command::new(program).args(only).stdout(Stdio::null()).spawn().unwrap()
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "it is what the stand-in for a Claude does"]
    fn only_waits() {
        thread::sleep(Duration::from_secs(30));
    }

    #[test]
    fn a_lock_older_than_its_process_is_someone_elses() {
        let dir = env::temp_dir().join(format!("perron-claude-lock-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut other = stand_in(&dir);
        let lock = dir.join("SingletonLock");
        symlink(format!("computer-{}", other.id()), &lock).unwrap();
        let own = pid_for_data_dir(&dir);
        fs::remove_file(&lock).unwrap();
        symlink(format!("computer-{}", other.id()), &lock).unwrap();
        let made = Command::new("touch").args(["-h", "-t", "202001010000"]).arg(&lock).status().unwrap();
        let old = pid_for_data_dir(&dir);
        let pid = other.id();
        other.kill().unwrap();
        other.wait().unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert!(made.success());
        assert_eq!((own, old), (Some(pid), None));
    }

    #[test]
    fn a_program_quits_when_asked_and_only_that_one() {
        let start = || Command::new("sleep").arg("30").spawn().unwrap();
        let (mut one, mut two) = (start(), start());
        let process = Process::open(one.id()).unwrap();
        assert!(!process.has_ended());
        process.ask_to_quit().unwrap();
        one.wait().unwrap();
        assert!(process.has_ended());
        let other = Process::open(two.id()).unwrap();
        assert!(!other.has_ended());
        // The same number at another moment is another program.
        let stranger = Process { pid: two.id(), facts: Facts { started: 1, ..other.facts } };
        stranger.end().unwrap();
        assert!(stranger.has_ended() && !other.has_ended());
        other.end().unwrap();
        two.wait().unwrap();
    }

    #[test]
    fn this_very_process_takes_some_memory() {
        let mine = memory_of(&[std::process::id()])[0];
        assert!(mine.bytes > 100_000 && mine.processes >= 1, "{mine:?}");
    }

    #[test]
    fn a_process_name_may_hold_brackets() {
        let rest = "S 7 1 1 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 4242 99";
        assert_eq!(facts_in(&format!("12 (a) b (c)) {rest}")), Some(Facts { parent: 7, started: 4242 }));
        assert_eq!(facts_in("12 (a) Z 7 1"), None);
        assert_eq!(facts_in(""), None);
    }

    #[test]
    fn a_family_is_all_that_came_from_one_process() {
        let parents = [(1, 0), (2, 1), (3, 2), (4, 1), (5, 4), (6, 5), (7, 0)];
        assert_eq!(family(1, &[1, 5], &parents), [1, 2, 4, 3]);
        assert_eq!(family(5, &[1, 5], &parents), [5, 6]);
    }

    #[test]
    fn a_terminal_forgets_the_sign_in_it_was_started_with() {
        let profile = Profile {
            id: "x".into(), name: "it's".into(), color: "#000000".into(), badge: None, data_dir: None,
            cli_dir: "/p/work b".into(), account: None, org: None,
        };
        let script = terminal_script(&profile);
        let before_claude = script.split("PATH=").next().unwrap();
        let said = Command::new("sh").arg("-c").arg(format!("{before_claude} env"))
            .env("CLAUDE_CODE_OAUTH_TOKEN", "a").env("ANTHROPIC_API_KEY", "b").env("MY_CLAUDE", "c").output().unwrap();
        let said = String::from_utf8_lossy(&said.stdout).into_owned();
        assert!(said.contains("MY_CLAUDE=c") && !said.contains("OAUTH_TOKEN") && !said.contains("ANTHROPIC"), "{said}");
        assert!(script.contains("export CLAUDE_CONFIG_DIR='/p/work b'"));
    }

    #[test]
    fn the_link_handler_is_read_from_the_defaults_only() {
        let text = "[Added Associations]\nx-scheme-handler/claude=other.desktop;\n\n\
                    [Default Applications]\ntext/html=web.desktop\nx-scheme-handler/claude = perron.desktop;b.desktop\n[X]\n";
        assert_eq!(default_app(text, "claude").as_deref(), Some("perron.desktop"));
        assert_eq!(default_app(text, "mailto"), None);
        assert_eq!(default_app("", "claude"), None);
    }

    #[test]
    fn quotes_in_a_name_stay_text() {
        let said = Command::new("sh").arg("-c").arg(format!("printf %s {}", quoted("it's $HOME"))).output().unwrap();
        assert_eq!(said.stdout, b"it's $HOME");
    }

    #[test]
    fn sign_in_variables_are_recognised() {
        assert!(is_claude_variable(OsStr::new("CLAUDE_CODE_OAUTH_TOKEN")));
        assert!(is_claude_variable(OsStr::new("ANTHROPIC_API_KEY")));
        assert!(!is_claude_variable(OsStr::new("MY_CLAUDE")));
    }
}
