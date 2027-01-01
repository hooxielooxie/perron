//! Stands at the door of the first Claude, so that a click on a notification doesn't wake it.
//!
//! A Claude that starts first looks for the hidden window of one that runs on the same data folder. If
//! there is one, it hands over its command line and ends before it has shown anything. Perron keeps such a
//! window for the app's own folder, where every start arrives that names no other. Windows gives the newest
//! window first, so this works while that Claude runs, too. What was no click is passed on to it.

use std::cell::RefCell;
use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, LocalFree, WPARAM};
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::CommandLineToArgvW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, HWND_MESSAGE, MSG, MWMO_INPUTAVAILABLE,
    MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW, QS_ALLINPUT, RegisterClassW, SMTO_NORMAL, SendMessageTimeoutW,
    SetPropW, WM_APP, WM_COPYDATA, WNDCLASSW,
};

use crate::config::{Config, Profile};
use crate::win;

/// Asks the window to go at once.
const LEAVE: u32 = WM_APP + 2;
/// How often Perron sees to it that it still stands first.
const LOOK_EVERY: Duration = Duration::from_millis(400);
/// For how long the door is free after Windows has started a Claude. It gets there within 3 seconds.
const WAY_IN: Duration = Duration::from_secs(30);

/// Perron's window at the door, 0 if there is none now.
static HERE: AtomicIsize = AtomicIsize::new(0);
/// Until when Perron stays away to let a Claude in.
static AWAY: Mutex<Option<Instant>> = Mutex::new(None);

thread_local! {
    /// Where the window's thread puts what it was handed.
    static KNOCKS: RefCell<Option<Sender<Knock>>> = const { RefCell::new(None) };
}

/// A start of Claude that came to the door, as it was handed over: "START", a folder and the command line.
pub struct Knock(Vec<u16>);

impl Knock {
    /// What the start was given.
    pub fn args(&self) -> Vec<OsString> {
        self.0.split(|c| *c == 0).nth(2).map(|line| own_args(take_apart(line))).unwrap_or_default()
    }

    /// Hands it on to the Claude that runs on this folder; false if none does, or it doesn't answer.
    pub fn pass_on(&self, data_dir: &Path) -> bool {
        win::hand_on(data_dir, &self.0)
    }
}

/// A command line as Windows programs take it apart, the program first.
fn take_apart(line: &[u16]) -> Vec<OsString> {
    if line.is_empty() {
        // Windows would give this very program's path instead.
        return Vec::new();
    }
    let line: Vec<u16> = line.iter().copied().chain(Some(0)).collect();
    let mut count = 0;
    // SAFETY: the line ends with a NUL. The list has `count` texts that end with one too, and is freed once.
    unsafe {
        let list = CommandLineToArgvW(line.as_ptr(), &mut count);
        if list.is_null() {
            return Vec::new();
        }
        let text = |at: *const u16| {
            let len = (0..).take_while(|i| *at.add(*i) != 0).count();
            OsString::from_wide(std::slice::from_raw_parts(at, len))
        };
        let out = (0..count as usize).map(|i| text(*list.add(i))).collect();
        LocalFree(list.cast());
        out
    }
}

/// Leaves out the program and the switches that every Claude adds to its own command line at the start.
/// Nothing but a link may stand beside a link.
fn own_args(all: Vec<OsString>) -> Vec<OsString> {
    const ADDED: [&str; 10] = [
        "--allow-file-access-from-files", "--log-level", "--site-per-process", "--ipc-connection-timeout", "--enable-features",
        "--disable-features", "--blink-settings", "--disable-blink-features", "--enable-blink-features", "--js-flags",
    ];
    let args: Vec<OsString> = all.into_iter().skip(1).collect();
    if let Some(end) = args.iter().position(|arg| arg == "--") {
        return args[end..].to_vec();
    }
    let is_added = |arg: &OsStr| arg.to_str().is_some_and(|arg| ADDED.contains(&arg.split('=').next().unwrap_or(arg)));
    args.into_iter().filter(|arg| !is_added(arg)).collect()
}

/// The Claude with the app's own data folder, which gets every start that says nothing else.
pub fn first(config: &Config) -> Option<&Profile> {
    config.profiles.iter().chain(&config.removed).find(|p| p.data_dir.is_none())
}

/// Stands at the door for as long as Perron runs and there is more than one Claude.
pub fn keep(config: Arc<Mutex<Config>>) -> Receiver<Knock> {
    let (tx, knocks) = channel();
    thread::spawn(move || {
        KNOCKS.set(Some(tx));
        if !register() {
            return;
        }
        let (mut at, mut looked): (Option<PathBuf>, Option<Instant>) = (None, None);
        loop {
            // SAFETY: a plain message loop for this thread's own window.
            unsafe {
                let mut msg: MSG = std::mem::zeroed();
                while PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    DispatchMessageW(&msg);
                }
                MsgWaitForMultipleObjectsEx(0, ptr::null(), LOOK_EVERY.as_millis() as u32, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            }
            if looked.is_none_or(|looked| looked.elapsed() >= LOOK_EVERY) {
                looked = Some(Instant::now());
                let config = config.lock().expect("no panics while held").clone();
                let wanted = first(&config).filter(|_| config.profiles.len() > 1).map(Profile::data_path);
                stand(wanted, &mut at);
            }
        }
    });
    knocks
}

fn register() -> bool {
    // SAFETY: the class's name and procedure live as long as the program.
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(hear),
            hInstance: GetModuleHandleW(ptr::null()),
            lpszClassName: win::MESSAGE_WINDOW.as_ptr(),
            ..Default::default()
        };
        RegisterClassW(&class) != 0
    }
}

/// Makes, renews or removes the window. Runs on the window's thread.
fn stand(wanted: Option<PathBuf>, at: &mut Option<PathBuf>) {
    let mut away = AWAY.lock().expect("no panics while held");
    // Once a Claude is in, Perron can stand before it again.
    let is_in = || wanted.as_deref().is_some_and(|dir| win::pid_for_data_dir(dir).is_some());
    if away.is_some_and(|until| Instant::now() >= until || is_in()) {
        *away = None;
    }
    let here = HERE.load(Ordering::Acquire);
    let wanted = wanted.filter(|_| away.is_none());
    let is_right = here != 0 && *at == wanted && wanted.as_deref().is_some_and(|dir| win::is_found_first(here, dir));
    if is_right || (here == 0 && wanted.is_none()) {
        return;
    }
    // SAFETY: this thread made the window; the texts outlive the calls.
    unsafe {
        if here != 0 {
            DestroyWindow(here as HWND);
        }
        let made = wanted.as_deref().map_or(ptr::null_mut(), |dir| {
            let title = win::wide(dir);
            CreateWindowExW(
                0, win::MESSAGE_WINDOW.as_ptr(), title.as_ptr(), 0, 0, 0, 0, 0, HWND_MESSAGE, ptr::null_mut(),
                GetModuleHandleW(ptr::null()), ptr::null(),
            )
        });
        if !made.is_null() {
            // Tells every Perron that this is no Claude.
            SetPropW(made, win::DOOR.as_ptr(), ptr::dangling_mut());
        }
        HERE.store(made as isize, Ordering::Release);
    }
    *at = wanted;
}

unsafe extern "system" fn hear(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        WM_COPYDATA => {
            // SAFETY: Windows has copied the data into this process for the time of this call.
            let text = unsafe {
                let data = &*(l as *const COPYDATASTRUCT);
                let bytes = if data.lpData.is_null() { &[] } else { std::slice::from_raw_parts(data.lpData.cast::<u8>(), data.cbData as usize) };
                bytes.as_chunks().0.iter().map(|pair| u16::from_le_bytes(*pair)).collect::<Vec<u16>>()
            };
            let is_start = text.starts_with(&win::wide("START"));
            // "Yes" lets the start end. If nobody listens any more it must go on by itself.
            let is_taken = is_start && KNOCKS.with_borrow(|to| to.as_ref().is_some_and(|to| to.send(Knock(text)).is_ok()));
            LRESULT::from(is_taken)
        }
        LEAVE => {
            HERE.store(0, Ordering::Release);
            // SAFETY: a window's own thread may destroy it.
            unsafe { DestroyWindow(window) };
            1
        }
        // SAFETY: passes on what Windows has given.
        _ => unsafe { DefWindowProcW(window, message, w, l) },
    }
}

/// Keeps the door free while it is held, and for a moment after that.
pub struct Free;

/// Steps aside for a Claude that is about to be started. In other processes than the one that stands there
/// this does nothing; their starts are passed on.
pub fn step_aside() -> Free {
    *AWAY.lock().expect("no panics while held") = Some(Instant::now() + Duration::from_secs(3600));
    let here = HERE.load(Ordering::Acquire);
    if here != 0 {
        // SAFETY: a stale handle only makes the call fail.
        unsafe { SendMessageTimeoutW(here as HWND, LEAVE, 0, 0, SMTO_NORMAL, 2000, ptr::null_mut()) };
    }
    Free
}

impl Drop for Free {
    fn drop(&mut self) {
        *AWAY.lock().expect("no panics while held") = Some(Instant::now() + WAY_IN);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn knock(line: &str) -> Knock {
        Knock(format!("START\0C:\\some where\0{line}\0/xP/EG8i\0").encode_utf16().collect())
    }

    #[test]
    fn a_start_keeps_its_own_arguments_only() {
        let bare = r#""C:\Program Files\WindowsApps\Claude_1\app\Claude.exe" --log-level=3 --site-per-process --enable-features=A,B:c/8"#;
        assert!(knock(bare).args().is_empty());
        assert_eq!(knock(&format!("{bare} --startup")).args(), ["--startup"]);
        assert_eq!(knock(&format!("{bare} --reopened-after-update=1 \"C:\\a b.txt\"")).args(), ["--reopened-after-update=1", r"C:\a b.txt"]);
        // Claude refuses a link that comes with anything else.
        assert_eq!(knock(&format!("{bare} --startup -- claude://claude.ai/new")).args(), ["--", "claude://claude.ai/new"]);
    }

    #[test]
    fn strange_data_has_no_arguments() {
        for strange in ["", "START", "START\0", "START\0folder", "START\0folder\0"] {
            assert!(Knock(strange.encode_utf16().collect()).args().is_empty(), "{strange:?}");
        }
    }

    /// The whole way: a start finds the door, hands over, and Perron itself doesn't take the door for a Claude.
    #[test]
    fn a_start_arrives_at_the_door() {
        let dir = std::env::temp_dir().join(format!("perron-door-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (tx, knocks) = channel();
        let to = dir.clone();
        let (quit, has_quit) = channel::<()>();
        let keeper = thread::spawn(move || {
            KNOCKS.set(Some(tx));
            assert!(register());
            let mut at = None;
            stand(Some(to.clone()), &mut at);
            while has_quit.try_recv().is_err() {
                // SAFETY: as in `keep`.
                unsafe {
                    let mut msg: MSG = std::mem::zeroed();
                    while PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                        DispatchMessageW(&msg);
                    }
                }
                thread::sleep(Duration::from_millis(5));
            }
            stand(None, &mut at);
        });
        let start = Instant::now();
        while HERE.load(Ordering::Acquire) == 0 && start.elapsed() < Duration::from_secs(5) {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(win::is_found_first(HERE.load(Ordering::Acquire), &dir));
        assert_eq!(win::pid_for_data_dir(&dir), None, "the door is no Claude");
        assert!(win::knock(&dir, Path::new(r"C:\claude.exe"), &["--startup".into()], Path::new(r"C:\")));
        assert_eq!(knocks.recv_timeout(Duration::from_secs(2)).unwrap().args(), ["--startup"]);
        // With Perron out of the way nobody answers, so a Claude would go in.
        drop(step_aside());
        assert!(!win::knock(&dir, Path::new(r"C:\claude.exe"), &[], Path::new(r"C:\")));
        quit.send(()).unwrap();
        keeper.join().unwrap();
        *AWAY.lock().unwrap() = None;
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
