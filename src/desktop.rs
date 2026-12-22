//! Perron's presence outside its window: the tray, the global keys and "only one Perron".

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};
use std::{ptr, thread};

use eframe::egui;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{
    CreateEventW, EVENT_MODIFY_STATE, GetCurrentThreadId, INFINITE, OpenEventW, SetEvent, WaitForMultipleObjects,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, WM_APP,
    WM_HOTKEY,
};

use crate::config::Config;
use crate::lang::tr;
use crate::win;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Show,
    /// Bring up the quick search.
    Quick,
    OpenAll,
    Quit,
    /// The profile with this number, from 0.
    Open(usize),
}

/// Passes events to the window, waking it even while it is hidden.
#[derive(Clone)]
pub struct Outbox {
    pub tx: Sender<Event>,
    pub ctx: egui::Context,
}

impl Outbox {
    fn send(&self, event: Event) {
        let _ = self.tx.send(event);
        self.ctx.request_repaint();
    }
}

/// Held by the one Perron that runs.
pub struct OnlyOne {
    /// Events that other processes set: a second start of Perron, and an installer that needs this
    /// one to quit. 0 when missing.
    show: isize,
    quit: isize,
}

/// The name by which another process reaches the running Perron.
fn event_name(kind: &str) -> Vec<u16> {
    // A Perron with other settings is another Perron.
    let home = std::env::var("PERRON_HOME").unwrap_or_default().replace('\\', "/");
    win::wide(format!(r"Local\Perron.{kind}{home}"))
}

/// Sets an event of the running Perron; false when nobody has made it.
fn signal(kind: &str) -> bool {
    // SAFETY: the name is NUL-terminated and the handle is closed once.
    unsafe {
        let event = OpenEventW(EVENT_MODIFY_STATE, 0, event_name(kind).as_ptr());
        !event.is_null() && {
            SetEvent(event);
            CloseHandle(event);
            true
        }
    }
}

/// Whether Perron itself runs, in its window or in the tray.
pub fn is_running() -> bool {
    // SAFETY: as in `signal`. The event lives exactly as long as the process that made it.
    unsafe {
        let event = OpenEventW(EVENT_MODIFY_STATE, 0, event_name("Show").as_ptr());
        !event.is_null() && CloseHandle(event) != 0
    }
}

/// Asks the running Perron to quit and waits for it. True when none runs any more.
pub fn ask_to_quit(patience: Duration) -> bool {
    let is_heard = signal("Quit");
    let end = Instant::now() + patience;
    while is_heard && is_running() && Instant::now() < end {
        thread::sleep(Duration::from_millis(40));
    }
    !is_running()
}

impl OnlyOne {
    /// `None` when another Perron already runs; with `show_other` that one is asked to show itself.
    pub fn claim(show_other: bool) -> Option<Self> {
        let name = event_name("Show");
        // SAFETY: the names are NUL-terminated; the handles live as long as the process.
        unsafe {
            let event = CreateEventW(ptr::null(), 0, 0, name.as_ptr());
            if event.is_null() {
                return Some(Self { show: 0, quit: 0 });
            }
            if GetLastError() == ERROR_ALREADY_EXISTS {
                if show_other {
                    AllowSetForegroundWindow(ASFW_ANY);
                    SetEvent(event);
                }
                return None;
            }
            let quit = CreateEventW(ptr::null(), 0, 0, event_name("Quit").as_ptr());
            Some(Self { show: event as isize, quit: quit as isize })
        }
    }

    pub fn listen(&self, outbox: Outbox) {
        let events = [self.show, self.quit];
        if events.contains(&0) {
            return;
        }
        thread::spawn(move || {
            loop {
                // SAFETY: the events are never closed.
                match unsafe { WaitForMultipleObjects(2, events.as_ptr().cast(), 0, INFINITE) } - WAIT_OBJECT_0 {
                    0 => outbox.send(Event::Show),
                    1 => outbox.send(Event::Quit),
                    _ => return,
                }
            }
        });
    }
}

pub struct Tray {
    /// Removes itself from the taskbar when dropped.
    _icon: TrayIcon,
    /// One row per profile, in the profiles' order.
    rows: Vec<MenuItem>,
}

impl Tray {
    /// Writes a note after each profile's name, such as its limits. Changes the rows in place, so
    /// a menu that is open stays open.
    pub fn annotate(&self, config: &Config, note: impl Fn(&str) -> Option<String>) {
        for (row, (i, profile)) in self.rows.iter().zip(config.profiles.iter().enumerate()) {
            let mut text = format!("{}  {}", i + 1, profile.name.replace('&', "&&"));
            if let Some(note) = note(&profile.id) {
                text = format!("{text}   {note}");
            }
            if row.text() != text {
                row.set_text(text);
            }
        }
    }
}

pub fn tray(config: &Config, outbox: &Outbox) -> Option<Tray> {
    let menu = Menu::new();
    let rows: Vec<MenuItem> =
        (0..config.profiles.len()).map(|i| MenuItem::with_id(format!("open-{i}"), "", true, None)).collect();
    for row in &rows {
        menu.append(row).ok()?;
    }
    menu.append(&PredefinedMenuItem::separator()).ok()?;
    menu.append(&MenuItem::with_id("all", tr("Open all", "Открыть все"), true, None)).ok()?;
    menu.append(&MenuItem::with_id("show", tr("Show Perron", "Показать Perron"), true, None)).ok()?;
    menu.append(&PredefinedMenuItem::separator()).ok()?;
    menu.append(&MenuItem::with_id("quit", tr("Quit Perron", "Выйти из Perron"), true, None)).ok()?;

    let to_menu = outbox.clone();
    MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
        let event = match e.id.0.as_str() {
            "all" => Event::OpenAll,
            "show" => Event::Show,
            "quit" => Event::Quit,
            other => match other.strip_prefix("open-").and_then(|n| n.parse().ok()) {
                Some(n) => Event::Open(n),
                None => return,
            },
        };
        to_menu.send(event);
    })));
    let to_icon = outbox.clone();
    TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
        if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
            to_icon.send(Event::Show);
        }
    }));

    let image = eframe::icon_data::from_png_bytes(include_bytes!("../assets/tray.png")).ok()?;
    let icon = tray_icon::Icon::from_rgba(image.rgba, image.width, image.height).ok()?;
    let icon = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip("Perron")
        .with_icon(icon)
        .build()
        .ok()?;
    let tray = Tray { _icon: icon, rows };
    tray.annotate(config, |_| None);
    Some(tray)
}

/// Asks the keys' thread to hold this many digits, 0 to let all go, and the summon key or not.
const SET_KEYS: u32 = WM_APP + 1;
/// The summon key's id; the digits have 0 to 8.
const SUMMON: i32 = 100;
/// Windows knows letters by their capital's code.
const SUMMON_LETTER: u32 = 'K' as u32;
/// The digits 1 to 9.
pub const MAX_KEYS: usize = 9;

/// Ctrl+Alt+1, 2, 3…, one key per profile, and Ctrl+Alt+K for the quick search, from anywhere.
pub struct Hotkeys {
    thread: Arc<AtomicU32>,
    /// How many of the profiles' keys another program already holds.
    pub refused: Arc<AtomicU8>,
    /// Another program already holds Ctrl+Alt+K.
    pub is_summon_refused: Arc<AtomicBool>,
}

impl Hotkeys {
    pub fn start(outbox: Outbox, profiles: usize, has_summon: bool) -> Self {
        let keys = Self { thread: Arc::default(), refused: Arc::default(), is_summon_refused: Arc::default() };
        let (thread_id, refused) = (keys.thread.clone(), keys.refused.clone());
        let is_summon_refused = keys.is_summon_refused.clone();
        let (ready, started) = mpsc::channel();
        thread::spawn(move || {
            // SAFETY: plain message-loop calls on this thread's own queue.
            unsafe {
                let mut msg: MSG = std::mem::zeroed();
                // The queue exists only after the first look at it; posts before that are lost.
                PeekMessageW(&mut msg, ptr::null_mut(), WM_APP, WM_APP, PM_NOREMOVE);
                thread_id.store(GetCurrentThreadId(), Ordering::Release);
                let _ = ready.send(());
                while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
                    match msg.message {
                        SET_KEYS => {
                            let digits = (0..MAX_KEYS as i32).map(|i| (i, '1' as u32 + i as u32, (i as usize) < msg.wParam));
                            let missed = digits.filter(|&(id, key, is_wanted)| !hold(id, key, is_wanted)).count();
                            refused.store(missed as u8, Ordering::Release);
                            is_summon_refused.store(!hold(SUMMON, SUMMON_LETTER, msg.lParam != 0), Ordering::Release);
                            outbox.ctx.request_repaint();
                        }
                        WM_HOTKEY if msg.wParam == SUMMON as usize => outbox.send(Event::Quick),
                        WM_HOTKEY => outbox.send(Event::Open(msg.wParam)),
                        _ => {}
                    }
                }
            }
        });
        let _ = started.recv();
        keys.set(profiles, has_summon);
        keys
    }

    /// Holds the keys of the first `profiles` profiles, and Ctrl+Alt+K if `has_summon`; lets
    /// the rest go.
    pub fn set(&self, profiles: usize, has_summon: bool) {
        let thread = self.thread.load(Ordering::Acquire);
        // SAFETY: a thread that has ended only makes the post fail.
        unsafe { PostThreadMessageW(thread, SET_KEYS, profiles.min(MAX_KEYS), isize::from(has_summon)) };
    }
}

/// Lets one of this thread's keys go and takes it again if it is wanted. `false`: another program has it.
fn hold(id: i32, key: u32, is_wanted: bool) -> bool {
    // SAFETY: with no window, the key belongs to the calling thread.
    unsafe {
        UnregisterHotKey(ptr::null_mut(), id);
        !is_wanted || RegisterHotKey(ptr::null_mut(), id, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, key) != 0
    }
}
