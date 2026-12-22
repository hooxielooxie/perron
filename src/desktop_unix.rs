//! `desktop.rs` for macOS and Linux: the tray, the global keys and "only one Perron".

use std::fs::{self, File, TryLockError};
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui;
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

use crate::config::{Config, perron_dir};
use crate::lang::tr;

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

/// Held by the one Perron that runs. The file stays locked as long as this lives, and the system
/// lets go of it when the process ends.
pub struct OnlyOne(#[expect(dead_code, reason = "holding the file holds its lock")] Option<File>);

/// Where another process knocks to make the running Perron show itself, or leave.
fn door() -> PathBuf {
    perron_dir().join("show.sock")
}

/// What to say at the door to make Perron quit. A knock without a word asks for its window.
const QUIT: &[u8] = b"quit";

fn is_locked(lock: &File) -> bool {
    matches!(lock.try_lock(), Err(TryLockError::WouldBlock))
}

/// Whether Perron itself runs, in its window or in the tray.
pub fn is_running() -> bool {
    File::open(perron_dir().join("lock")).is_ok_and(|lock| is_locked(&lock))
}

/// Asks the running Perron to quit and waits for it. True when none runs any more.
pub fn ask_to_quit(patience: Duration) -> bool {
    let is_heard = UnixStream::connect(door()).and_then(|mut door| door.write_all(QUIT)).is_ok();
    let end = Instant::now() + patience;
    while is_heard && is_running() && Instant::now() < end {
        thread::sleep(Duration::from_millis(40));
    }
    !is_running()
}

/// What a visitor at the door wants.
fn wish(visitor: UnixStream) -> Event {
    let mut word = Vec::new();
    // One who neither speaks nor leaves must not keep the others waiting.
    let _ = visitor.set_read_timeout(Some(Duration::from_secs(1)));
    let _ = visitor.take(QUIT.len() as u64).read_to_end(&mut word);
    if word == QUIT { Event::Quit } else { Event::Show }
}

impl OnlyOne {
    /// `None` when another Perron already runs; with `show_other` that one is asked to show itself.
    pub fn claim(show_other: bool) -> Option<Self> {
        #[cfg(target_os = "macos")]
        links::receive();
        let _ = fs::create_dir_all(perron_dir());
        // Without a lock two Perrons may run, which is better than none.
        let Ok(file) = File::create(perron_dir().join("lock")) else { return Some(Self(None)) };
        if is_locked(&file) {
            if show_other {
                // To connect is to knock; there is nothing to say.
                let _ = UnixStream::connect(door());
            }
            return None;
        }
        Some(Self(Some(file)))
    }

    pub fn listen(&self, outbox: Outbox) {
        #[cfg(target_os = "macos")]
        links::receive();
        // Left by a Perron that was stopped; the lock says that none runs now.
        let _ = fs::remove_file(door());
        let Ok(listener) = UnixListener::bind(door()) else { return };
        thread::spawn(move || {
            for visitor in listener.incoming().flatten() {
                outbox.send(wish(visitor));
            }
        });
    }
}

/// The text of a profile's row in the tray's menu.
fn row_text(config: &Config, at: usize, note: Option<String>) -> String {
    let text = format!("{}  {}", at + 1, config.profiles[at].name);
    match note {
        Some(note) => format!("{text}   {note}"),
        None => text,
    }
}

#[cfg(target_os = "linux")]
pub use linux::{Tray, tray};
#[cfg(target_os = "macos")]
pub use mac::{Tray, tray};

/// The tray by the StatusNotifierItem protocol, which KDE, GNOME with an extension and most bars
/// speak. Where nobody does, there is no tray.
#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use ksni::blocking::{Handle, TrayMethods};
    use ksni::menu::{MenuItem, StandardItem};

    struct Item {
        rows: Vec<String>,
        icon: Vec<ksni::Icon>,
        outbox: Outbox,
    }

    impl ksni::Tray for Item {
        fn id(&self) -> String {
            "perron".into()
        }

        fn title(&self) -> String {
            "Perron".into()
        }

        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            self.icon.clone()
        }

        fn activate(&mut self, _x: i32, _y: i32) {
            self.outbox.send(Event::Show);
        }

        fn menu(&self) -> Vec<MenuItem<Self>> {
            let row = |text: &str, event: Event| -> MenuItem<Self> {
                // A single `_` would underline the letter after it.
                let label = text.replace('_', "__");
                StandardItem { label, activate: Box::new(move |item: &mut Self| item.outbox.send(event.clone())), ..Default::default() }.into()
            };
            let mut menu: Vec<_> = self.rows.iter().enumerate().map(|(i, text)| row(text, Event::Open(i))).collect();
            menu.push(MenuItem::Separator);
            menu.push(row(tr("Open all", "Открыть все"), Event::OpenAll));
            menu.push(row(tr("Show Perron", "Показать Perron"), Event::Show));
            menu.push(MenuItem::Separator);
            menu.push(row(tr("Quit Perron", "Выйти из Perron"), Event::Quit));
            menu
        }
    }

    pub struct Tray(Handle<Item>);

    impl Drop for Tray {
        fn drop(&mut self) {
            self.0.shutdown().wait();
        }
    }

    impl Tray {
        /// Writes a note after each profile's name, such as its limits.
        pub fn annotate(&self, config: &Config, note: impl Fn(&str) -> Option<String>) {
            let rows: Vec<_> = config.profiles.iter().enumerate().map(|(i, p)| row_text(config, i, note(&p.id))).collect();
            self.0.update(|item| item.rows = rows);
        }
    }

    pub fn tray(config: &Config, outbox: &Outbox) -> Option<Tray> {
        let image = eframe::icon_data::from_png_bytes(include_bytes!("../assets/tray.png")).ok()?;
        let mut data = image.rgba;
        // The protocol wants the alpha first.
        for pixel in data.chunks_exact_mut(4) {
            pixel.rotate_right(1);
        }
        let icon = ksni::Icon { width: image.width as i32, height: image.height as i32, data };
        let rows = (0..config.profiles.len()).map(|i| row_text(config, i, None)).collect();
        Item { rows, icon: vec![icon], outbox: outbox.clone() }.spawn().ok().map(Tray)
    }
}

/// The icon in macOS' menu bar.
#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{TrayIcon, TrayIconBuilder};

    pub struct Tray {
        /// Removes itself from the menu bar when dropped.
        _icon: TrayIcon,
        /// One row per profile, in the profiles' order.
        rows: Vec<MenuItem>,
    }

    impl Tray {
        /// Writes a note after each profile's name, such as its limits. Changes the rows in place,
        /// so a menu that is open stays open.
        pub fn annotate(&self, config: &Config, note: impl Fn(&str) -> Option<String>) {
            for (row, (i, profile)) in self.rows.iter().zip(config.profiles.iter().enumerate()) {
                let text = row_text(config, i, note(&profile.id)).replace('&', "&&");
                if row.text() != text {
                    row.set_text(text);
                }
            }
        }
    }

    pub fn tray(config: &Config, outbox: &Outbox) -> Option<Tray> {
        let menu = Menu::new();
        let row = |id: &str, text: &str| MenuItem::with_id(id, text, true, None);
        let rows: Vec<MenuItem> = (0..config.profiles.len()).map(|i| row(&format!("open-{i}"), "")).collect();
        for row in &rows {
            menu.append(row).ok()?;
        }
        menu.append(&PredefinedMenuItem::separator()).ok()?;
        menu.append(&row("all", tr("Open all", "Открыть все"))).ok()?;
        menu.append(&row("show", tr("Show Perron", "Показать Perron"))).ok()?;
        menu.append(&PredefinedMenuItem::separator()).ok()?;
        menu.append(&row("quit", tr("Quit Perron", "Выйти из Perron"))).ok()?;

        let outbox = outbox.clone();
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
            outbox.send(event);
        })));

        let image = eframe::icon_data::from_png_bytes(include_bytes!("../assets/tray.png")).ok()?;
        let icon = tray_icon::Icon::from_rgba(image.rgba, image.width, image.height).ok()?;
        let icon = TrayIconBuilder::new().with_menu(Box::new(menu)).with_tooltip("Perron").with_icon(icon).build().ok()?;
        let tray = Tray { _icon: icon, rows };
        tray.annotate(config, |_| None);
        Some(tray)
    }
}

/// `claude://` links on macOS. They come as an Apple event to the running Perron rather than as
/// an argument to a new one, so Perron starts that new one itself.
#[cfg(target_os = "macos")]
mod links {
    use std::cell::RefCell;

    use objc2::rc::Retained;
    use objc2::runtime::NSObject;
    use objc2::{AnyThread, define_class, msg_send, sel};
    use objc2_foundation::{NSAppleEventDescriptor, NSAppleEventManager};

    use crate::win::{self, mac};

    define_class!(
        // SAFETY: NSObject asks nothing of its subclasses, and this one has no `Drop`.
        #[unsafe(super(NSObject))]
        #[name = "PerronLinks"]
        struct Links;

        impl Links {
            // SAFETY: this is the signature NSAppleEventManager calls handlers with.
            #[unsafe(method(handle:reply:))]
            fn handle(&self, event: &NSAppleEventDescriptor, _reply: &NSAppleEventDescriptor) {
                let link = event.paramDescriptorForKeyword(mac::DIRECT_OBJECT).and_then(|link| link.stringValue());
                let (Some(link), Ok(exe)) = (link, std::env::current_exe()) else { return };
                let _ = win::spawn_detached(&exe, &["--link".into(), link.to_string().into()], None);
            }
        }
    );

    thread_local! {
        /// The event manager doesn't keep its handlers alive.
        static HANDLER: RefCell<Option<Retained<Links>>> = const { RefCell::new(None) };
    }

    /// Asks for the links. Called before the window's event loop starts and once more after:
    /// AppKit puts its own handler in place in between.
    pub fn receive() {
        HANDLER.with_borrow_mut(|handler| {
            let handler = handler.get_or_insert_with(|| {
                // SAFETY: `init` of NSObject on a freshly allocated object.
                unsafe { msg_send![Links::alloc(), init] }
            });
            // SAFETY: the handler has this method with these arguments and lives as long as the thread.
            unsafe {
                NSAppleEventManager::sharedAppleEventManager().setEventHandler_andSelector_forEventClass_andEventID(
                    handler,
                    sel!(handle:reply:),
                    mac::GET_URL,
                    mac::GET_URL,
                );
            }
        });
    }
}

const DIGITS: [Code; 9] = [
    Code::Digit1, Code::Digit2, Code::Digit3, Code::Digit4, Code::Digit5, Code::Digit6, Code::Digit7, Code::Digit8,
    Code::Digit9,
];
/// The digits 1 to 9.
pub const MAX_KEYS: usize = DIGITS.len();

/// Ctrl+Alt+1, 2, 3…, one key per profile, and Ctrl+Alt+K for the quick search, from anywhere.
/// Wayland has no such keys: there all of them count as refused.
pub struct Hotkeys {
    manager: Option<GlobalHotKeyManager>,
    held: Mutex<Vec<HotKey>>,
    /// How many of the profiles' keys Perron could not get.
    pub refused: Arc<AtomicU8>,
    /// Perron could not get Ctrl+Alt+K.
    pub is_summon_refused: Arc<AtomicBool>,
}

const SUMMON: Code = Code::KeyK;

fn key(code: Code) -> HotKey {
    HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), code)
}

impl Hotkeys {
    pub fn start(outbox: Outbox, profiles: usize, has_summon: bool) -> Self {
        let is_wayland = cfg!(target_os = "linux") && std::env::var_os("WAYLAND_DISPLAY").is_some_and(|name| !name.is_empty());
        let manager = if is_wayland { None } else { GlobalHotKeyManager::new().ok() };
        GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
            if e.state() != HotKeyState::Pressed {
                return;
            }
            if e.id() == key(SUMMON).id() {
                outbox.send(Event::Quick);
            } else if let Some(i) = DIGITS.iter().position(|digit| key(*digit).id() == e.id()) {
                outbox.send(Event::Open(i));
            }
        }));
        let keys = Self { manager, held: Mutex::default(), refused: Arc::default(), is_summon_refused: Arc::default() };
        keys.set(profiles, has_summon);
        keys
    }

    /// Holds the keys of the first `profiles` profiles, and Ctrl+Alt+K if `has_summon`; lets the
    /// rest go.
    pub fn set(&self, profiles: usize, has_summon: bool) {
        let mut held = self.held.lock().expect("no panics while held");
        if let Some(manager) = &self.manager {
            for key in held.drain(..) {
                let _ = manager.unregister(key);
            }
        }
        // `false`: another program has it, or there are no such keys here.
        let mut hold = |code: Code| {
            let is_got = self.manager.as_ref().is_some_and(|manager| manager.register(key(code)).is_ok());
            if is_got {
                held.push(key(code));
            }
            is_got
        };
        let missed = DIGITS.iter().take(profiles).filter(|digit| !hold(**digit)).count();
        self.refused.store(missed as u8, Ordering::Release);
        self.is_summon_refused.store(has_summon && !hold(SUMMON), Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_knock_shows_perron_and_a_word_makes_it_leave() {
        let wish_of = |word: &[u8]| {
            let (mut visitor, door) = UnixStream::pair().unwrap();
            visitor.write_all(word).unwrap();
            drop(visitor);
            wish(door)
        };
        assert_eq!(wish_of(b""), Event::Show);
        assert_eq!(wish_of(b"quit"), Event::Quit);
        assert_eq!(wish_of(b"what"), Event::Show);
    }
}
