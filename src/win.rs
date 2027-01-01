//! Safe wrappers over the few Win32 calls Perron needs.

use std::ffi::{OsStr, OsString};
use std::io;
use std::ops::Range;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::ptr;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::time::{Duration, Instant, SystemTime};

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM, POINT, RECT, WAIT_OBJECT_0};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_COLOR_DEFAULT, DWMWA_EXTENDED_FRAME_BOUNDS, DWMWA_TEXT_COLOR,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DwmGetWindowAttribute, DwmSetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{
    BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject,
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, ScreenToClient, SelectObject,
};
use windows_sys::Win32::Storage::Xps::PrintWindow;
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
#[cfg(debug_assertions)]
use windows_sys::Win32::System::Diagnostics::Debug::RaiseException;
use windows_sys::Win32::System::Diagnostics::Debug::{EXCEPTION_EXECUTE_HANDLER, EXCEPTION_POINTERS, SetUnhandledExceptionFilter};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX, PROCESS_MEMORY_COUNTERS_EX2,
};
use windows_sys::Win32::System::RestartManager::{
    CCH_RM_SESSION_KEY, RM_UNIQUE_PROCESS, RmEndSession, RmRegisterResources, RmShutdown, RmStartSession,
};
use windows_sys::Win32::System::Threading::{
    CreateProcessW, GetProcessTimes, OpenProcess, PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, QueryFullProcessImageNameW, STARTUPINFOW, TerminateProcess,
    WaitForSingleObject,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_MOUSE, SendInput};
use windows_sys::Win32::UI::Shell::{ASSOCF_IS_PROTOCOL, ASSOCSTR_PROGID, AssocQueryStringW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, EnumWindows, FindWindowExW, GW_OWNER, GetClassNameW, GetCursorPos,
    GetForegroundWindow, GetPropW, GetWindow, GetWindowPlacement, GetWindowRect, GetWindowTextLengthW, GetWindowThreadProcessId,
    HWND_MESSAGE, HWND_TOP, IsIconic, IsWindowVisible, PW_RENDERFULLCONTENT, SMTO_ABORTIFHUNG, SW_HIDE, SW_RESTORE,
    SW_SHOWMINIMIZED, SW_SHOWMINNOACTIVE, SW_SHOWNOACTIVATE, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOZORDER,
    SendMessageTimeoutW, SetForegroundWindow, SetWindowPlacement, SetWindowPos, ShowWindow, ShowWindowAsync, WINDOWPLACEMENT,
    WM_COPYDATA,
};

/// After this long a crash is no longer one of those that follow each other at the start.
const LONG_RUN: Duration = Duration::from_secs(60);

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;

/// Asks Windows to read the programs' icons again: it keeps showing the old one after an update.
pub fn refresh_icons() {
    use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
    // SAFETY: this event takes no items, so both pointers are null.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, std::ptr::null(), std::ptr::null()) };
}

/// Whether the system shows animations: its accessibility settings can turn them off.
pub fn shows_animations() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW};
    let mut is_shown = 1i32;
    // SAFETY: this question is answered with one 32-bit value, which outlives the call.
    let has_answer = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut is_shown).cast(), 0) };
    has_answer == 0 || is_shown != 0
}

pub fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(Some(0)).collect()
}

pub fn handle_of(window: &impl HasWindowHandle) -> Option<isize> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

/// Colors a window's title bar. Windows 10 ignores the colors and only takes dark or light.
pub fn paint_title_bar(hwnd: isize, fill: [u8; 4], text: [u8; 4], is_dark: bool) {
    let rgb = |c: [u8; 4]| u32::from_le_bytes([c[0], c[1], c[2], 0]);
    let values = [
        (DWMWA_USE_IMMERSIVE_DARK_MODE, u32::from(is_dark)),
        (DWMWA_CAPTION_COLOR, rgb(fill)),
        (DWMWA_TEXT_COLOR, rgb(text)),
    ];
    for (attribute, value) in values {
        // SAFETY: each of these attributes is read as one 32-bit value; a stale handle only fails.
        unsafe { DwmSetWindowAttribute(hwnd as HWND, attribute as u32, (&raw const value).cast(), 4) };
    }
}

/// Draws the frame of a window, also of another program, in a color; `None` gives Windows' own
/// frame back. Windows 10 has no such frame and ignores this.
pub fn paint_frame(hwnd: isize, color: Option<[u8; 3]>) {
    let value = color.map_or(DWMWA_COLOR_DEFAULT, |[r, g, b]| u32::from_le_bytes([r, g, b, 0]));
    // SAFETY: the attribute is read as one 32-bit value; a stale handle only fails.
    unsafe { DwmSetWindowAttribute(hwnd as HWND, DWMWA_BORDER_COLOR as u32, (&raw const value).cast(), 4) };
}

/// The process that runs Claude on `data_dir`, if any. Chromium keeps one hidden message window
/// per data folder, titled with the folder's path, so this tells the windows apart exactly.
pub fn pid_for_data_dir(data_dir: &Path) -> Option<u32> {
    message_window(data_dir).map(|(_, pid)| pid)
}

/// The class of the hidden window by which a Claude finds another that runs on its data folder.
pub const MESSAGE_WINDOW: [u16; 21] = fixed("Chrome_MessageWindow");
/// What only Perron's own window of that kind has, see `door.rs`.
pub const DOOR: [u16; 12] = fixed("Perron.Door");

/// An ASCII text as Windows wants it, with a NUL at its end.
const fn fixed<const N: usize>(text: &str) -> [u16; N] {
    let (from, mut to, mut i) = (text.as_bytes(), [0; N], 0);
    assert!(from.len() + 1 == N);
    while i < from.len() {
        to[i] = from[i] as u16;
        i += 1;
    }
    to
}

/// The windows at which a start of Claude on `data_dir` would arrive, the one it finds first before the others.
fn doors(data_dir: &Path) -> impl Iterator<Item = HWND> {
    let title = wide(data_dir);
    let next = move |after: HWND| {
        // SAFETY: both strings are NUL-terminated and outlive the call; a stale handle only makes it fail.
        let found = unsafe { FindWindowExW(HWND_MESSAGE, after, MESSAGE_WINDOW.as_ptr(), title.as_ptr()) };
        (!found.is_null()).then_some(found)
    };
    let first = next(ptr::null_mut());
    std::iter::successors(first, move |found| next(*found)).take(8)
}

/// Whether a start of Claude on `data_dir` would arrive at this window.
pub fn is_found_first(window: isize, data_dir: &Path) -> bool {
    doors(data_dir).next() == Some(window as HWND)
}

fn owner(window: HWND) -> Option<u32> {
    let mut pid = 0;
    // SAFETY: a stale handle only makes the call fail.
    unsafe { GetWindowThreadProcessId(window, &mut pid) };
    (pid != 0).then_some(pid)
}

fn message_window(data_dir: &Path) -> Option<(HWND, u32)> {
    // SAFETY: the name is NUL-terminated; a stale handle only makes the call fail.
    let is_claude = |window: &HWND| unsafe { GetPropW(*window, DOOR.as_ptr()) }.is_null();
    doors(data_dir).filter(is_claude).find_map(|window| Some((window, owner(window)?)))
}

/// Hands a command line to the Claude that runs on `data_dir`, and says whether it took it.
///
/// A second start of Claude does the same and ends, but only after it has loaded, which takes
/// seconds. The message is Chromium's own, from `process_singleton_win.cc`.
pub fn hand_over(data_dir: &Path, program: &Path, args: &[OsString], dir: &Path) -> bool {
    hand_on(data_dir, &handover(program, args, dir))
}

/// The same with a text that another start has handed over.
pub fn hand_on(data_dir: &Path, text: &[u16]) -> bool {
    message_window(data_dir).is_some_and(|(window, pid)| hand_to(window, pid, text))
}

/// Does what a start of Claude does, whoever stands at the door.
#[cfg(test)]
pub fn knock(data_dir: &Path, program: &Path, args: &[OsString], dir: &Path) -> bool {
    let door = doors(data_dir).next();
    door.is_some_and(|window| owner(window).is_some_and(|pid| hand_to(window, pid, &handover(program, args, dir))))
}

fn hand_to(window: HWND, pid: u32, text: &[u16]) -> bool {
    let data = COPYDATASTRUCT { dwData: 0, cbData: (text.len() * 2) as u32, lpData: text.as_ptr().cast_mut().cast() };
    let mut answer = 0;
    // SAFETY: `data` and the text it points to outlive the call, which waits for the answer.
    let is_sent = unsafe {
        // Without this Windows doesn't let that Claude come forward and only flashes its button.
        AllowSetForegroundWindow(pid);
        SendMessageTimeoutW(window, WM_COPYDATA, 0, (&raw const data) as LPARAM, SMTO_ABORTIFHUNG, 1500, &mut answer) != 0
    };
    is_sent && answer != 0
}

/// "START", the folder and the command line, each with a NUL after it.
fn handover(program: &Path, args: &[OsString], dir: &Path) -> Vec<u16> {
    let mut line = quoted(program.as_os_str());
    for arg in args {
        line.push(u16::from(b' '));
        line.extend(quoted(arg));
    }
    let mut text = wide("START");
    text.extend(wide(dir));
    text.extend(line);
    text.push(0);
    text
}

/// An argument in the form in which Windows programs take their command line apart.
fn quoted(arg: &OsStr) -> Vec<u16> {
    let (quote, slash) = (u16::from(b'"'), u16::from(b'\\'));
    let arg: Vec<u16> = arg.encode_wide().collect();
    if !arg.is_empty() && !arg.iter().any(|c| *c == quote || *c == u16::from(b' ') || *c == u16::from(b'\t')) {
        return arg;
    }
    let mut out = vec![quote];
    let mut slashes = 0;
    for c in arg {
        if c == quote {
            // Backslashes count as such only before a quotation mark, and are doubled there.
            out.extend(std::iter::repeat_n(slash, slashes + 1));
        }
        slashes = if c == slash { slashes + 1 } else { 0 };
        out.push(c);
    }
    out.extend(std::iter::repeat_n(slash, slashes));
    out.push(quote);
    out
}

#[derive(Clone, Copy, Debug)]
pub struct AppWindow {
    pub hwnd: isize,
    pub pid: u32,
}

/// Visible main windows of Chromium apps, the most recently used first.
pub fn app_windows() -> Vec<AppWindow> {
    main_windows().into_iter().filter(|(_, is_visible)| *is_visible).map(|(window, _)| window).collect()
}

/// The window of a Claude that has closed it to the tray: it is still there, but hidden.
pub fn tray_window(pid: u32) -> Option<isize> {
    let own: Vec<(AppWindow, bool)> = main_windows().into_iter().filter(|(window, _)| window.pid == pid).collect();
    let is_shown = own.iter().any(|(_, is_visible)| *is_visible);
    own.first().filter(|_| !is_shown).map(|(window, _)| window.hwnd)
}

/// Main windows of Chromium apps, and whether each is visible.
fn main_windows() -> Vec<(AppWindow, bool)> {
    unsafe extern "system" fn visit(hwnd: HWND, out: LPARAM) -> i32 {
        // SAFETY: `out` is the Vec below, alive for the whole enumeration.
        let out = unsafe { &mut *(out as *mut Vec<(AppWindow, bool)>) };
        let mut class = [0u16; 64];
        let mut pid = 0;
        // SAFETY: Windows names this window; one that has closed since only makes the calls fail.
        let is_visible = unsafe {
            // The hidden windows that Claude keeps in store have no title.
            if !GetWindow(hwnd, GW_OWNER).is_null() || GetWindowTextLengthW(hwnd) == 0 {
                return 1;
            }
            let len = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32).max(0) as usize;
            if String::from_utf16_lossy(&class[..len]) != "Chrome_WidgetWin_1" {
                return 1;
            }
            GetWindowThreadProcessId(hwnd, &mut pid);
            IsWindowVisible(hwnd) != 0
        };
        out.push((AppWindow { hwnd: hwnd as isize, pid }, is_visible));
        1
    }
    let mut out: Vec<(AppWindow, bool)> = Vec::new();
    // SAFETY: the callback only runs during this call.
    unsafe { EnumWindows(Some(visit), &mut out as *mut _ as LPARAM) };
    out
}

pub fn bring_forward(hwnd: isize) -> bool {
    let hwnd = hwnd as HWND;
    // SAFETY: a stale handle only makes these calls fail.
    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        SetForegroundWindow(hwnd) != 0
    }
}

/// Takes a window off the screen without waiting for its program.
pub fn hide(hwnd: isize) {
    // SAFETY: a stale handle only makes the call fail.
    unsafe { ShowWindowAsync(hwnd as HWND, SW_HIDE) };
}

pub fn is_in_front(hwnd: isize) -> bool {
    // SAFETY: only a question.
    unsafe { GetForegroundWindow() == hwnd as HWND }
}

/// Windows lets a program bring a window forward only after a click or key in that program. An empty
/// movement of the mouse sent by it counts as one; the mouse stays where it is.
pub fn count_as_last_input() {
    let nothing = INPUT { r#type: INPUT_MOUSE, ..Default::default() };
    // SAFETY: one entry, whose size is given.
    unsafe { SendInput(1, &nothing, size_of::<INPUT>() as i32) };
}

/// Lets the program started next bring its window forward, as this one may after a click in it.
pub fn let_come_forward() {
    // SAFETY: only a permission, which Windows takes back with the next key or click.
    unsafe { AllowSetForegroundWindow(ASFW_ANY) };
}

/// The program registered to open `scheme://` links, as a ProgID.
pub fn link_handler(scheme: &str) -> Option<String> {
    let scheme = wide(scheme);
    let mut buf = [0u16; 260];
    let mut len = buf.len() as u32;
    // SAFETY: `len` holds the buffer's size in characters.
    let hr = unsafe {
        AssocQueryStringW(
            ASSOCF_IS_PROTOCOL as _,
            ASSOCSTR_PROGID,
            scheme.as_ptr(),
            ptr::null(),
            buf.as_mut_ptr(),
            &mut len,
        )
    };
    (hr >= 0 && len > 1).then(|| String::from_utf16_lossy(&buf[..len as usize - 1]))
}

/// Variables a Claude hands to its children, sign-in included. A Claude started from another
/// Claude's session must not inherit them: it would act as that account.
pub fn is_claude_variable(name: &OsStr) -> bool {
    let name = name.to_string_lossy().to_ascii_uppercase();
    name.starts_with("CLAUDE") || name.starts_with("ANTHROPIC")
}

/// Starts a program that outlives Perron, without this process's Claude variables.
pub fn spawn_detached(program: &Path, args: &[OsString], dir: Option<&Path>) -> io::Result<Child> {
    let build = |flags: u32| {
        let mut cmd = Command::new(program);
        cmd.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        for (name, _) in std::env::vars_os().filter(|(name, _)| is_claude_variable(name)) {
            cmd.env_remove(name);
        }
        if let Some(dir) = dir {
            cmd.current_dir(dir);
        }
        cmd.creation_flags(flags);
        cmd
    };
    // Leave the caller's job when it allows that, so closing the caller doesn't close Claude.
    build(CREATE_BREAKAWAY_FROM_JOB).spawn().or_else(|_| build(0).spawn())
}

/// The version a program file carries: its first three numbers.
pub fn version_of(exe: &Path) -> Option<[u16; 3]> {
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW,
    };
    let (name, root) = (wide(exe), wide(r"\"));
    // SAFETY: the buffer has the size Windows asked for, and `found` points into it.
    unsafe {
        let size = GetFileVersionInfoSizeW(name.as_ptr(), ptr::null_mut());
        let mut block = vec![0u8; size as usize];
        if size == 0 || GetFileVersionInfoW(name.as_ptr(), 0, size, block.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let (mut found, mut len) = (ptr::null_mut(), 0);
        if VerQueryValueW(block.as_ptr().cast(), root.as_ptr(), &mut found, &mut len) == 0
            || (len as usize) < size_of::<VS_FIXEDFILEINFO>()
        {
            return None;
        }
        let info = found.cast::<VS_FIXEDFILEINFO>().read_unaligned();
        let (high, low) = (info.dwProductVersionMS, info.dwProductVersionLS);
        Some([(high >> 16) as u16, high as u16, (low >> 16) as u16])
    }
}

/// Runs a command line of `cmd` with no window and doesn't wait. It outlives this process.
pub fn leave_behind(script: &str, dir: &Path, variables: &[(&str, &Path)]) -> io::Result<()> {
    let start = |flags: u32| {
        let mut cmd = Command::new("cmd");
        cmd.args(["/d", "/s", "/c"]).raw_arg(format!("\"{script}\"")).envs(variables.iter().copied()).current_dir(dir);
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).creation_flags(flags | CREATE_NO_WINDOW);
        cmd.spawn()
    };
    start(CREATE_BREAKAWAY_FROM_JOB).or_else(|_| start(0)).map(drop)
}

/// Runs a console helper with no window and waits for it.
pub fn run_hidden(cmd: &mut Command) -> io::Result<std::process::Output> {
    cmd.creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null()).output()
}

/// A part of the screen, in its pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

impl From<RECT> for Area {
    fn from(r: RECT) -> Self {
        Self { left: r.left, top: r.top, width: r.right - r.left, height: r.bottom - r.top }
    }
}

/// The monitor a window is on, without its taskbar.
pub fn work_area(hwnd: isize) -> Option<Area> {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    // SAFETY: `info` says its own size; a stale handle gives the nearest monitor.
    let is_known = unsafe { GetMonitorInfoW(MonitorFromWindow(hwnd as HWND, MONITOR_DEFAULTTONEAREST), &mut info) } != 0;
    is_known.then(|| info.rcWork.into())
}

/// Whether the window is on the screen or minimized, not closed to the tray.
pub fn is_shown(hwnd: isize) -> bool {
    // SAFETY: a stale handle only makes the call fail.
    unsafe { IsWindowVisible(hwnd as HWND) != 0 }
}

/// Whether a person can see the window: shown and not minimised.
pub fn is_in_sight(hwnd: isize) -> bool {
    // SAFETY: a stale handle only makes these calls fail.
    unsafe { IsWindowVisible(hwnd as HWND) != 0 && IsIconic(hwnd as HWND) == 0 }
}

/// Where a window was, to put it back there: minimised, maximised, snapped to a side or free.
#[derive(Clone)]
pub struct Place {
    placement: WINDOWPLACEMENT,
    outer: Area,
    /// Closed to the tray.
    is_hidden: bool,
}

fn outer_area(hwnd: HWND) -> Option<Area> {
    let mut rect = RECT::default();
    // SAFETY: a stale handle only makes the call fail.
    (unsafe { GetWindowRect(hwnd, &mut rect) } != 0).then(|| rect.into())
}

/// The window as the eye sees it, without the borders Windows keeps invisible.
fn visible_area(hwnd: HWND) -> Option<Area> {
    let mut rect = RECT::default();
    // SAFETY: this attribute is one RECT, and its size is given.
    let hr = unsafe {
        DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS as u32, (&raw mut rect).cast(), size_of::<RECT>() as u32)
    };
    (hr >= 0).then(|| rect.into())
}

fn move_to(hwnd: HWND, to: Area, order: u32) -> bool {
    // SAFETY: a stale handle only makes the call fail.
    unsafe { SetWindowPos(hwnd, HWND_TOP, to.left, to.top, to.width, to.height, SWP_NOACTIVATE | order) != 0 }
}

pub fn place_of(hwnd: isize) -> Option<Place> {
    let hwnd = hwnd as HWND;
    let mut placement = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    // SAFETY: `placement` says its own size.
    let is_known = unsafe { GetWindowPlacement(hwnd, &mut placement) } != 0;
    // SAFETY: a stale handle only makes the call fail.
    let is_hidden = unsafe { IsWindowVisible(hwnd) } == 0;
    Some(Place { placement, outer: outer_area(hwnd).filter(|_| is_known)?, is_hidden })
}

/// Puts a window where it was. Waits for the window's program, so call it off the UI thread.
pub fn put_back(hwnd: isize, place: &Place) {
    let hwnd = hwnd as HWND;
    if place.is_hidden {
        // Closing it would send it to the tray again, but quits a Claude that is told not to stay there.
        // SAFETY: a stale handle only makes the call fail.
        unsafe { ShowWindow(hwnd, SW_SHOWMINNOACTIVE) };
        return;
    }
    let mut placement = place.placement;
    let shown = placement.showCmd;
    // The same states, but without taking the keyboard.
    placement.showCmd = match shown as i32 {
        SW_SHOWMINIMIZED => SW_SHOWMINNOACTIVE as _,
        SW_SHOWNORMAL => SW_SHOWNOACTIVATE as _,
        _ => shown,
    };
    // SAFETY: `placement` came from Windows; a stale handle only makes the call fail.
    unsafe { SetWindowPlacement(hwnd, &placement) };
    // A window snapped to a side stands elsewhere than its placement says.
    if shown as i32 == SW_SHOWNORMAL {
        move_to(hwnd, place.outer, SWP_NOZORDER);
    }
}

/// Shows a window so that what is seen of it fills `area`. Waits for the window's program, so
/// call it off the UI thread.
pub fn fit(hwnd: isize, area: Area) -> bool {
    let Some(mut place) = place_of(hwnd) else { return false };
    let hwnd = hwnd as HWND;
    place.placement.showCmd = SW_SHOWNOACTIVATE as _;
    // SAFETY: as in `put_back`.
    unsafe { SetWindowPlacement(hwnd, &place.placement) };
    // The first move may take the window to a monitor of another scale, which changes its borders.
    for _ in 0..3 {
        let (Some(outer), Some(seen)) = (outer_area(hwnd), visible_area(hwnd)) else { return false };
        if seen == area {
            return true;
        }
        let to = Area {
            left: area.left + outer.left - seen.left,
            top: area.top + outer.top - seen.top,
            width: area.width + outer.width - seen.width,
            height: area.height + outer.height - seen.height,
        };
        if !move_to(hwnd, to, 0) {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    true
}

/// Makes a window that shows nothing draw itself. Claude may leave one empty when it brings it
/// back from the tray, and then only minimizing helps. Takes a moment, so call it off the UI thread.
pub fn wake(hwnd: isize) {
    for _ in 0..6 {
        if !is_in_sight(hwnd) || !is_blank(hwnd as HWND) {
            return;
        }
        // It may only be late.
        std::thread::sleep(Duration::from_millis(150));
    }
    let Some(place) = place_of(hwnd) else { return };
    // SAFETY: a stale handle only makes these calls fail.
    let is_in_front = unsafe {
        let is_in_front = GetForegroundWindow() == hwnd as HWND;
        ShowWindow(hwnd as HWND, SW_SHOWMINNOACTIVE);
        is_in_front
    };
    std::thread::sleep(Duration::from_millis(250));
    put_back(hwnd, &place);
    if is_in_front {
        bring_forward(hwnd);
    }
}

/// Whether all of a window's content has one color. Its picture stays in memory for this only.
fn is_blank(hwnd: HWND) -> bool {
    // Around the content are the borders and the buttons of the title bar.
    const EDGE: usize = 20;
    const TOP: usize = 60;
    let Some(Area { width, height, .. }) = outer_area(hwnd).filter(|a| a.width > 200 && a.height > 200) else { return false };
    let header = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: width,
        // Negative: the first row is the top one.
        biHeight: -height,
        biPlanes: 1,
        biBitCount: 32,
        ..Default::default()
    };
    let info = BITMAPINFO { bmiHeader: header, ..Default::default() };
    let (width, height) = (width as usize, height as usize);
    // SAFETY: Windows makes the picture with `width` x `height` pixels of 32 bits, and it is read
    // before it is deleted. Whatever could not be made is null, which the calls accept.
    unsafe {
        let canvas = CreateCompatibleDC(ptr::null_mut());
        let mut pixels = ptr::null_mut();
        let picture = CreateDIBSection(canvas, &info, DIB_RGB_COLORS, &mut pixels, ptr::null_mut(), 0);
        let mut is_blank = false;
        if !picture.is_null() && !pixels.is_null() {
            let former = SelectObject(canvas, picture);
            if PrintWindow(hwnd, canvas, PW_RENDERFULLCONTENT) != 0 {
                let pixels = std::slice::from_raw_parts(pixels.cast::<u32>(), width * height);
                let color = |x: usize, y: usize| pixels[y * width + x] & 0x00ff_ffff;
                let first = color(EDGE, TOP);
                is_blank = (TOP..height - EDGE).step_by(5).all(|y| (EDGE..width - EDGE).step_by(5).all(|x| color(x, y) == first));
            }
            SelectObject(canvas, former);
        }
        DeleteObject(picture);
        DeleteDC(canvas);
        is_blank
    }
}

/// The mouse over a window's content, in its pixels. Works while a file is dragged, when the
/// window itself gets no word of the mouse.
pub fn pointer_in(hwnd: isize) -> Option<(i32, i32)> {
    let mut at = POINT::default();
    // SAFETY: a stale handle only makes the second call fail.
    (unsafe { GetCursorPos(&mut at) != 0 && ScreenToClient(hwnd as HWND, &mut at) != 0 }).then_some((at.x, at.y))
}

/// A running program. While it is held, its number can't go to another one.
pub struct Process {
    handle: isize,
    pid: u32,
}

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: the handle is this struct's own.
        unsafe { CloseHandle(self.handle as HANDLE) };
    }
}

impl Process {
    fn with(pid: u32, rights: u32) -> Option<Self> {
        // SAFETY: a missing process or right gives null.
        let handle = unsafe { OpenProcess(rights, 0, pid) };
        (!handle.is_null()).then_some(Self { handle: handle as isize, pid })
    }

    pub fn open(pid: u32) -> Option<Self> {
        Self::with(pid, PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE | PROCESS_TERMINATE)
    }

    pub fn has_ended(&self) -> bool {
        self.ends_within(Duration::ZERO)
    }

    /// Waits for the end, this long at most.
    pub fn ends_within(&self, time: Duration) -> bool {
        // SAFETY: the handle is open for waiting.
        unsafe { WaitForSingleObject(self.handle as HANDLE, time.as_millis() as u32) == WAIT_OBJECT_0 }
    }

    /// Asks the program to quit the way an update of Windows does, never by force. Waits until it
    /// has, half a minute at most, so call it off the UI thread.
    pub fn ask_to_quit(&self) -> io::Result<()> {
        let ok = |code: u32| if code == 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(code as i32)) };
        let asked = RM_UNIQUE_PROCESS { dwProcessId: self.pid, ProcessStartTime: self.started().unwrap_or_default() };
        let mut session = 0;
        let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
        // SAFETY: `key` has the room the call asks for; `asked` is one entry and outlives the calls.
        unsafe {
            ok(RmStartSession(&mut session, 0, key.as_mut_ptr()))?;
            let done = ok(RmRegisterResources(session, 0, ptr::null(), 1, &asked, 0, ptr::null()))
                .and_then(|()| ok(RmShutdown(session, 0, None)));
            RmEndSession(session);
            done
        }
    }

    /// Ends the program at once; what it had not saved is lost.
    pub fn end(&self) -> io::Result<()> {
        // SAFETY: the handle is open for ending the process.
        if unsafe { TerminateProcess(self.handle as HANDLE, 1) } == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }

    /// Where its program is.
    fn path(&self) -> Option<String> {
        let mut path = [0u16; 1024];
        let mut len = path.len() as u32;
        // SAFETY: `len` holds the buffer's size in characters.
        let is_known = unsafe { QueryFullProcessImageNameW(self.handle as HANDLE, 0, path.as_mut_ptr(), &mut len) } != 0;
        is_known.then(|| String::from_utf16_lossy(&path[..len as usize]))
    }

    fn started(&self) -> Option<FILETIME> {
        let [mut created, mut ended, mut kernel, mut user] = [FILETIME::default(); 4];
        // SAFETY: the handle allows this and the four places are valid.
        let is_known = unsafe {
            GetProcessTimes(self.handle as HANDLE, &mut created, &mut ended, &mut kernel, &mut user) != 0
        };
        is_known.then_some(created)
    }

    /// Bytes of memory that only this process holds.
    fn memory(&self) -> Option<u64> {
        let mut now = PROCESS_MEMORY_COUNTERS_EX2 { cb: size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32, ..Default::default() };
        // SAFETY: both structures say their size; the longer one begins like the shorter.
        unsafe {
            if K32GetProcessMemoryInfo(self.handle as HANDLE, (&raw mut now).cast(), now.cb) != 0 {
                return Some(now.PrivateWorkingSetSize as u64);
            }
            // Windows before 10 22H2 counts only what is promised to the process.
            now.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
            (K32GetProcessMemoryInfo(self.handle as HANDLE, (&raw mut now).cast(), now.cb) != 0).then_some(now.PrivateUsage as u64)
        }
    }
}

/// A time of Windows as one number, for comparing: tenths of microseconds since 1601.
fn moment(time: FILETIME) -> u64 {
    u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)
}

/// How long ago a [`moment`] was.
fn age(moment: u64) -> Duration {
    const UNIX_EPOCH: Duration = Duration::from_secs(11_644_473_600);
    let now = UNIX_EPOCH + SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
    now.saturating_sub(Duration::from_micros(moment / 10))
}

/// A process of Claude Desktop, as against one of Claude Code, whose program has the same name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClaudeProcess {
    pub pid: u32,
    pub parent: u32,
    pub age: Duration,
}

pub fn claude_processes() -> Vec<ClaudeProcess> {
    look_for_claude().0
}

/// Claude Desktop's processes, and those of Perron.
fn look_for_claude() -> (Vec<ClaudeProcess>, Vec<u32>) {
    let (mut claudes, mut perrons) = (Vec::new(), vec![std::process::id()]);
    each_process(|entry| {
        let end = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(entry.szExeFile.len());
        let (name, pid) = (String::from_utf16_lossy(&entry.szExeFile[..end]), entry.th32ProcessID);
        if name.eq_ignore_ascii_case("perron.exe") {
            perrons.push(pid);
        } else if name.eq_ignore_ascii_case("claude.exe")
            && let Some(process) = Process::with(pid, PROCESS_QUERY_LIMITED_INFORMATION)
            && process.path().is_some_and(|path| path.contains(r"\WindowsApps\Claude_"))
            && let Some(started) = process.started()
        {
            claudes.push(ClaudeProcess { pid, parent: entry.th32ParentProcessID, age: age(moment(started)) });
        }
    });
    (claudes, perrons)
}

/// The Claude of this age that Windows itself has started, and not a Claude or Perron.
pub fn bare_start(age: Range<Duration>) -> Option<u32> {
    let (claudes, perrons) = look_for_claude();
    youngest_bare(&claudes, &perrons, &age)
}

fn youngest_bare(claudes: &[ClaudeProcess], perrons: &[u32], age: &Range<Duration>) -> Option<u32> {
    let is_bare = |p: &&ClaudeProcess| !perrons.contains(&p.parent) && !claudes.iter().any(|other| other.pid == p.parent);
    claudes.iter().filter(|p| age.contains(&p.age)).filter(is_bare).min_by_key(|p| p.age).map(|p| p.pid)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    pub bytes: u64,
    pub processes: usize,
}

/// What each of these programs takes together with the processes it started.
pub fn memory_of(programs: &[u32]) -> Vec<Memory> {
    let all = parents();
    let started = |pid| Process::with(pid, PROCESS_QUERY_LIMITED_INFORMATION)?.started().map(moment);
    let taken = |pid| Process::with(pid, PROCESS_QUERY_LIMITED_INFORMATION)?.memory();
    programs
        .iter()
        .map(|root| {
            let sizes: Vec<u64> = family(*root, programs, &all, started).into_iter().filter_map(taken).collect();
            Memory { bytes: sizes.iter().sum(), processes: sizes.len() }
        })
        .collect()
}

/// Every process with the one that started it.
fn parents() -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    each_process(|entry| out.push((entry.th32ProcessID, entry.th32ParentProcessID)));
    out
}

fn each_process(mut visit: impl FnMut(&PROCESSENTRY32W)) {
    let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    // SAFETY: `entry` says its own size; the snapshot is closed after the last use.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return;
        }
        let mut has_next = Process32FirstW(snapshot, &mut entry) != 0;
        while has_next {
            visit(&entry);
            has_next = Process32NextW(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
}

/// `root` and all that came from it, up to the next of `roots`. Windows gives an ended parent's
/// number to new processes, so a "child" older than its parent is none.
fn family(root: u32, roots: &[u32], parents: &[(u32, u32)], started: impl Fn(u32) -> Option<u64>) -> Vec<u32> {
    let mut out = vec![root];
    let mut i = 0;
    while let Some(&parent) = out.get(i) {
        let since = started(parent);
        for (child, _) in parents.iter().filter(|(_, from)| *from == parent) {
            if !out.contains(child) && !roots.contains(child) && started(*child) >= since {
                out.push(*child);
            }
        }
        i += 1;
    }
    out
}

/// What to start if this program crashes.
struct Rescue {
    line: Vec<u16>,
    /// Where in `line` the number of crashes stands, one digit.
    count: usize,
    since: Instant,
}

static RESCUE: AtomicPtr<Rescue> = AtomicPtr::new(ptr::null_mut());

/// If this program crashes, starts it again with the same arguments, `mark`, the number of crashes
/// in a row and the number of this process. `crashes` is how many there were before.
pub fn start_again_after_crash(mark: &str, crashes: u32) -> io::Result<()> {
    let mut line = quoted(std::env::current_exe()?.as_os_str());
    for arg in std::env::args_os().skip(1).take_while(|arg| arg != mark) {
        line.push(u16::from(b' '));
        line.extend(quoted(&arg));
    }
    line.extend(format!(" {mark} ").encode_utf16());
    let count = line.len();
    line.extend(wide(format!("{} {}", (crashes + 1).min(9), std::process::id())));
    let rescue = Box::new(Rescue { line, count, since: Instant::now() });
    RESCUE.store(Box::into_raw(rescue), Ordering::Release);
    // SAFETY: `crashed` lives as long as the program.
    unsafe { SetUnhandledExceptionFilter(Some(crashed)) };
    Ok(())
}

/// Runs in a program that is already broken, so everything it needs was made beforehand.
unsafe extern "system" fn crashed(_: *const EXCEPTION_POINTERS) -> i32 {
    start_again();
    EXCEPTION_EXECUTE_HANDLER
}

/// Starts this program again as [`start_again_after_crash`] has prepared it. The caller then ends.
pub fn start_again() {
    // Taken away first: a crash in here must not come back.
    let rescue = RESCUE.swap(ptr::null_mut(), Ordering::AcqRel);
    // SAFETY: the pointer is null or comes from the box above, and nobody else has it any more.
    if let Some(rescue) = unsafe { rescue.as_mut() } {
        if rescue.since.elapsed() > LONG_RUN {
            rescue.line[rescue.count] = u16::from(b'1');
        }
        let start = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..Default::default() };
        let mut started = PROCESS_INFORMATION::default();
        // SAFETY: `line` ends with a NUL and may be written to; the rest may be null.
        unsafe {
            CreateProcessW(
                ptr::null(), rescue.line.as_mut_ptr(), ptr::null(), ptr::null(), 0, 0, ptr::null(), ptr::null(), &start, &mut started,
            );
        }
    }
}

/// Crashes, for trying out what comes after.
#[cfg(debug_assertions)]
pub fn crash() {
    // SAFETY: ends the program unless somebody handles it, as is meant here.
    unsafe { RaiseException(0xC000_0005_u32 as _, 0, 0, ptr::null()) };
}

/// Makes `link` lead to the folder `target`: a junction, which needs no administrator.
pub fn link_folder(link: &Path, target: &Path) -> io::Result<()> {
    let made = run_hidden(Command::new("cmd").args(["/d", "/c", "mklink", "/J"]).arg(link).arg(target))?;
    if made.status.success() { Ok(()) } else { Err(io::Error::other("mklink")) }
}

/// Shows a folder in Explorer, or a text in Notepad.
pub fn show_file(path: &Path) -> io::Result<()> {
    let program = if path.is_dir() { "explorer.exe" } else { "notepad.exe" };
    Command::new(program).arg(path).spawn().map(drop)
}

/// One typeface of the window; see `theme::fonts`.
pub struct Face {
    pub family: &'static str,
    pub bytes: &'static [u8],
    pub axes: &'static [(&'static [u8; 4], f32)],
    /// Moves the letters down by this part of their size, to center them in buttons and circles.
    pub shift: f32,
}

/// Segoe in two weights, Bahnschrift for the numbers and Windows' own icons, as far as this
/// Windows has them.
pub fn faces() -> Vec<Face> {
    let windows = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    // Fonts live as long as the program; leaking lets two weights share one copy.
    let read = |name: &str| -> Option<&'static [u8]> {
        std::fs::read(format!(r"{windows}\Fonts\{name}")).ok().map(|bytes| &*bytes.leak())
    };
    // Segoe sits low on its line and Bahnschrift high.
    let low = -0.075;
    let segoe = read("SegUIVar.ttf");
    let (regular, semibold): (&'static [_], &'static [_]) = match segoe {
        Some(_) => (&[(b"wght", 400.0)], &[(b"wght", 600.0), (b"opsz", 16.0)]),
        None => (&[], &[]),
    };
    let bold: &[_] = &[(b"wght", 700.0)];
    let faces = [
        ("text", segoe.or_else(|| read("segoeui.ttf")), regular, low),
        ("strong", segoe.or_else(|| read("seguisb.ttf")), semibold, low),
        ("sign", read("bahnschrift.ttf"), bold, 0.09),
        ("icon", read("SegoeIcons.ttf").or_else(|| read("segmdl2.ttf")), &[], 0.0),
        ("mono", read("consola.ttf"), &[], 0.1),
    ];
    let known = faces.into_iter().filter_map(|(family, bytes, axes, shift)| Some(Face { family, bytes: bytes?, axes, shift }));
    known.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_start_is_told_in_chromium_s_form() {
        let args = [r"--user-data-dir=C:\my data\", "--", "claude://claude.ai/epitaxy/local_1"].map(OsString::from);
        let text = String::from_utf16(&handover(Path::new(r"C:\bin\claude.exe"), &args, Path::new(r"C:\home"))).unwrap();
        let line = r#"C:\bin\claude.exe "--user-data-dir=C:\my data\\" -- claude://claude.ai/epitaxy/local_1"#;
        assert_eq!(text, format!("START\0C:\\home\0{line}\0"));
    }

    #[test]
    fn arguments_are_quoted_as_windows_reads_them() {
        let written = |arg: &str| String::from_utf16(&quoted(OsStr::new(arg))).unwrap();
        assert_eq!(written(r"C:\plain\"), r"C:\plain\");
        assert_eq!(written(""), "\"\"");
        assert_eq!(written(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(written(r#"a\"b"#), r#""a\\\"b""#);
    }

    #[test]
    fn a_family_is_all_that_came_from_one_process() {
        // 9 carries the number of an ended parent; 5 is another Claude, started from the first.
        let parents = [(1, 0), (2, 1), (3, 2), (4, 1), (5, 4), (6, 5), (9, 1), (7, 0)];
        let started = |pid| Some(if pid == 9 { 0 } else { u64::from(pid) });
        assert_eq!(family(1, &[1, 5], &parents, started), [1, 2, 4, 3]);
        assert_eq!(family(5, &[1, 5], &parents, started), [5, 6]);
    }

    #[test]
    fn a_bare_start_comes_from_neither_claude_nor_perron() {
        let process = |pid, parent, seconds| ClaudeProcess { pid, parent, age: Duration::from_secs(seconds) };
        // 10 is an old window with a young page process, 20 was opened by Perron, 30 by Windows.
        let mut all = vec![process(10, 1, 900), process(11, 10, 1), process(20, 5, 1)];
        let bare = |all: &[ClaudeProcess]| youngest_bare(all, &[5], &(Duration::from_secs(1)..Duration::from_secs(4)));
        assert_eq!(bare(&all), None);
        // Too young: it may still be answered at the door.
        all.push(process(31, 1, 0));
        assert_eq!(bare(&all), None);
        all.push(process(30, 1, 2));
        assert_eq!(bare(&all), Some(30));
    }

    #[test]
    fn a_process_knows_its_program_and_its_age() {
        let mine = Process::open(std::process::id()).unwrap();
        assert!(mine.path().unwrap().ends_with(".exe"));
        assert!(age(moment(mine.started().unwrap())) < Duration::from_secs(600));
    }

    #[test]
    fn this_very_process_takes_some_memory() {
        let mine = memory_of(&[std::process::id()])[0];
        assert!(mine.bytes > 100_000 && mine.processes >= 1, "{mine:?}");
        assert!(!Process::open(std::process::id()).unwrap().has_ended());
    }

    #[test]
    fn sign_in_variables_are_recognised() {
        for name in ["CLAUDE_CODE_OAUTH_TOKEN", "ANTHROPIC_API_KEY", "ClaudeCode", "CLAUDE_CONFIG_DIR"] {
            assert!(is_claude_variable(OsStr::new(name)), "{name}");
        }
        for name in ["PATH", "MY_CLAUDE", "APPDATA"] {
            assert!(!is_claude_variable(OsStr::new(name)), "{name}");
        }
    }
}
