//! Opens the windows. When one can't open, on a computer without OpenGL 2.0 for example, a message
//! of the system says so. Otherwise a double click on Perron would seem to do nothing.
//!
//! On Windows there are two ways to draw, DirectX 12 and OpenGL, because a graphics driver may crash
//! in one of them: NVIDIA's OpenGL has been seen to end nearly every program at its first picture,
//! for minutes at a time. After a crash Perron starts again with the other way, and after several
//! in a row it does without the window.

use std::io::Write;
use std::panic;
#[cfg(windows)]
use std::sync::Arc;
use std::sync::OnceLock;
#[cfg(windows)]
use std::sync::atomic::AtomicU32;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(windows)]
use std::time::Duration;

use eframe::{CreationContext, Error, NativeOptions};
#[cfg(windows)]
use eframe::{Renderer, WgpuConfiguration, egui_wgpu::WgpuSetupCreateNew, wgpu};
use rfd::{MessageDialog, MessageDialogResult, MessageLevel};

use crate::config::{Config, State};
use crate::lang::tr;
#[cfg(windows)]
use crate::{setup, win};
use crate::{links, t};

/// What a window is for, which decides what is said in its place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Purpose {
    Perron,
    /// Perron started with the system, to wait in the tray.
    Tray,
    /// The question which Claude a sign-in is for.
    SignIn,
    #[cfg(windows)]
    Install,
    #[cfg(windows)]
    Uninstall,
}

/// Why there is no window.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Cause {
    /// Nothing to draw with.
    NoGraphics,
    #[cfg(windows)]
    DriverCrash,
    Other,
}

/// Whether the window has come as far as to have something to draw with.
static IS_OPEN: AtomicBool = AtomicBool::new(false);

/// What asks the question of a `SignIn` window without it.
static INSTEAD: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// Stands before the number of crashes in a row and the process that crashed last.
#[cfg(windows)]
const AFTER_CRASH: &str = "--after-crash";

/// After so many crashes in a row Perron goes on without its window.
#[cfg(windows)]
const TRIES: u32 = 3;

/// How often in a row a crash has ended Perron.
#[cfg(windows)]
static CRASHES: AtomicU32 = AtomicU32::new(0);

/// What draws the window.
#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    DirectX,
    OpenGl,
}

#[cfg(windows)]
impl Way {
    /// The two take turns: a driver that crashes in one of them usually manages the other.
    fn after(crashes: u32) -> Self {
        if crashes.is_multiple_of(2) { Self::DirectX } else { Self::OpenGl }
    }

    fn name(self) -> &'static str {
        match self {
            Self::DirectX => "DirectX 12",
            Self::OpenGl => "OpenGL",
        }
    }

    fn choose(self, options: &mut NativeOptions) {
        match self {
            Self::DirectX => {
                options.renderer = Renderer::Wgpu;
                options.wgpu_options = direct_x();
            }
            Self::OpenGl => options.renderer = Renderer::Glow,
        }
    }
}

#[cfg(windows)]
fn direct_x() -> WgpuConfiguration {
    let usual = WgpuSetupCreateNew::without_display_handle();
    let describe = usual.device_descriptor;
    let setup = WgpuSetupCreateNew {
        instance_descriptor: wgpu::InstanceDescriptor {
            backends: wgpu::Backends::DX12,
            flags: wgpu::InstanceFlags::empty(),
            ..usual.instance_descriptor
        },
        // Windows names the card of the main screen first. The fastest one of a laptop would only
        // take power.
        power_preference: wgpu::PowerPreference::None,
        device_descriptor: Arc::new(move |adapter| wgpu::DeviceDescriptor {
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..describe(adapter)
        }),
        display_handle: None,
        native_adapter_selector: None,
    };
    WgpuConfiguration { wgpu_setup: setup.into(), ..Default::default() }
}

/// Sets what is done if the question can't have its window.
pub fn otherwise(ask: impl Fn() + Send + Sync + 'static) {
    let _ = INSTEAD.set(Box::new(ask));
}

/// Takes what a crash has added to the arguments, and gives the driver time to recover.
#[cfg(windows)]
pub fn note_crashes(args: &mut Vec<String>) {
    let Some(at) = args.iter().position(|arg| arg == AFTER_CRASH) else { return };
    let said = args.split_off(at);
    let number = |i: usize| said.get(i).and_then(|n| n.parse::<u32>().ok());
    let crashes = number(1).unwrap_or(1);
    CRASHES.store(crashes, Ordering::Relaxed);
    if let Some(crashed) = number(2).and_then(win::Process::open) {
        // Until then it still counts as the running Perron.
        crashed.ends_within(Duration::from_secs(5));
    }
    Config::peek();
    let way = Way::after(crashes).name();
    links::journal(&t!(
        "Perron ended unexpectedly, most likely because of the graphics driver; start {crashes} after that, with {way}",
        "Perron неожиданно завершился, скорее всего из-за драйвера видеокарты; запуск {crashes} после этого, через {way}"
    ));
    std::thread::sleep(pause(crashes, args.iter().any(|arg| arg == "--tray")));
}

/// How long to wait after so many crashes. Nobody waits for Perron in the tray, so it can wait
/// until a game or a film is done.
#[cfg(windows)]
fn pause(crashes: u32, is_tray: bool) -> Duration {
    match crashes {
        1 => Duration::from_millis(300),
        n if is_tray => Duration::from_secs(u64::from(n - 1) * 30),
        _ => Duration::from_millis(1200),
    }
}

/// Shows a window until it is closed, or says why it can't.
pub fn run<A: eframe::App>(
    purpose: Purpose,
    title: &str,
    #[cfg_attr(unix, allow(unused_mut))] mut options: NativeOptions,
    create: impl FnOnce(&CreationContext<'_>) -> A,
) {
    #[cfg(windows)]
    match CRASHES.load(Ordering::Relaxed) {
        crashes if crashes >= TRIES && purpose != Purpose::Tray => {
            give_up(purpose, Cause::DriverCrash, &t!("{crashes} crashes in a row", "сбоев подряд: {crashes}"));
        }
        crashes => Way::after(crashes).choose(&mut options),
    }
    // eframe panics where the graphics driver offers nothing to draw on. A release ends with the
    // first panic, so the hook is the last one who can speak.
    let usual = panic::take_hook();
    panic::set_hook(Box::new(move |panic| {
        usual(panic);
        let why = panic.payload_as_str().unwrap_or("?");
        #[cfg(windows)]
        start_over(why, panic.location().is_some_and(|at| is_drawing(at.file())));
        if !IS_OPEN.load(Ordering::Relaxed) {
            give_up(purpose, Cause::NoGraphics, why);
        }
    }));
    let opened = |cc: &CreationContext<'_>| {
        IS_OPEN.store(true, Ordering::Relaxed);
        forget_telling();
        // Not before: the driver has loaded now, and may have wanted to hear of crashes itself.
        #[cfg(windows)]
        let _ = win::start_again_after_crash(AFTER_CRASH, CRASHES.load(Ordering::Relaxed));
        // Lets a debug build be tried with a driver that crashes so many times.
        #[cfg(all(windows, debug_assertions))]
        if std::env::var("PERRON_CRASHES").is_ok_and(|n| n.parse().is_ok_and(|n: u32| n > CRASHES.load(Ordering::Relaxed))) {
            win::crash();
        }
        create(cc)
    };
    let Err(e) = open(title, options, opened) else { return };
    if IS_OPEN.load(Ordering::Relaxed) {
        links::journal(&t!("the window closed by itself: {e}", "окно закрылось само: {e}"));
        std::process::exit(1);
    }
    #[cfg(windows)]
    start_over(&e.to_string(), true);
    let is_graphics = match e {
        Error::OpenGL(_) | Error::Glutin(_) | Error::NoGlutinConfigs(..) => true,
        #[cfg(windows)]
        Error::Wgpu(_) => true,
        _ => false,
    };
    give_up(purpose, if is_graphics { Cause::NoGraphics } else { Cause::Other }, &e.to_string())
}

/// Goes on in a new process, with the other way to draw, if this one's can't begin or has broken off.
/// Returns if there is nothing left to try or drawing isn't to blame.
#[cfg(windows)]
fn start_over(why: &str, is_drawing: bool) {
    let crashes = CRASHES.load(Ordering::Relaxed);
    if IS_OPEN.load(Ordering::Relaxed) {
        if !is_drawing {
            return;
        }
    } else if crashes + 1 >= TRIES || win::start_again_after_crash(AFTER_CRASH, crashes).is_err() {
        return;
    }
    Config::peek();
    let way = Way::after(crashes).name();
    links::journal(&t!("{way} does not work here: {why}", "{way} здесь не работает: {why}"));
    win::start_again();
    std::process::exit(1)
}

/// Whether a panic at this place comes from the libraries that draw, for example because the
/// graphics card was reset.
#[cfg(windows)]
fn is_drawing(file: &str) -> bool {
    ["wgpu", "eframe", "egui_glow", "egui-glow", "glutin"].iter().any(|library| file.contains(library))
}

fn open<A: eframe::App>(title: &str, options: NativeOptions, create: impl FnOnce(&CreationContext<'_>) -> A) -> eframe::Result {
    // Lets a debug build be tried as on a computer without OpenGL 2.0.
    #[cfg(debug_assertions)]
    match std::env::var("PERRON_NO_WINDOW").as_deref() {
        Ok("panic") => panic!("no configuration to draw with"),
        Ok(_) => return Err(Error::OpenGL("no OpenGL 2.0".to_owned().into())),
        Err(_) => {}
    }
    eframe::run_native(title, options, Box::new(|cc| Ok(Box::new(create(cc)))))
}

/// Writes down why there is no window, does without it or tells the person, and ends the program.
fn give_up(purpose: Purpose, cause: Cause, why: &str) -> ! {
    // Usually the window reads the settings, and the language with them.
    Config::peek();
    links::journal(&t!("the window did not open: {why}", "окно не открылось: {why}"));
    #[cfg(windows)]
    if purpose == Purpose::Uninstall {
        uninstall_by_asking();
        std::process::exit(0);
    }
    if let Some(ask) = INSTEAD.get().filter(|_| purpose == Purpose::SignIn) {
        ask();
        std::process::exit(0);
    }
    if purpose != Purpose::Tray || is_first_telling() {
        tell(MessageLevel::Error, &explanation(cause, why));
    }
    std::process::exit(1)
}

fn explanation(cause: Cause, why: &str) -> String {
    let what = match cause {
        #[cfg(windows)]
        Cause::NoGraphics => tr(
            "Perron can’t open its window. It needs DirectX 12 or a graphics driver with OpenGL 2.0 or later, and there is neither here.\n\nInstall the driver from the maker of the graphics card, then start Perron again.",
            "Perron не может открыть своё окно. Ему нужен DirectX 12 или драйвер видеокарты с OpenGL 2.0 или новее, а здесь нет ни того, ни другого.\n\nУстановите драйвер с сайта производителя видеокарты и запустите Perron снова.",
        ),
        #[cfg(not(windows))]
        Cause::NoGraphics => tr(
            "Perron can’t open its window. It needs a graphics driver with OpenGL 2.0 or later, and there is none here.\n\nInstall the driver from the maker of the graphics card, then start Perron again. If this is a remote desktop, start Perron at the computer itself.",
            "Perron не может открыть своё окно. Ему нужен драйвер видеокарты с OpenGL 2.0 или новее, а здесь его нет.\n\nУстановите драйвер с сайта производителя видеокарты и запустите Perron снова. Если это удалённый рабочий стол, запустите Perron прямо на том компьютере.",
        ),
        #[cfg(windows)]
        Cause::DriverCrash => tr(
            "Perron can’t open its window: the driver of the graphics card has failed several times in a row.\n\nTry again in a few minutes. If that doesn’t help, restart the computer or install a newer driver.",
            "Perron не может открыть своё окно: драйвер видеокарты дал сбой несколько раз подряд.\n\nПопробуйте ещё раз через несколько минут. Если не поможет, перезагрузите компьютер или установите более новый драйвер.",
        ),
        Cause::Other => tr("Perron can’t open its window.", "Perron не может открыть своё окно."),
    };
    t!("{what}\n\nDetails: {why}", "{what}\n\nПодробности: {why}")
}

/// Whether Perron in the tray may say it: once, or every start of the computer would bring the message.
fn is_first_telling() -> bool {
    let mut state = State::load();
    !std::mem::replace(&mut state.is_told_no_window, true) && state.save().is_ok()
}

/// The window opens again, so the next trouble with it is news.
fn forget_telling() {
    let mut state = State::load();
    if std::mem::take(&mut state.is_told_no_window) {
        let _ = state.save();
    }
}

/// Perron can be taken off the computer even where its window can't open.
#[cfg(windows)]
fn uninstall_by_asking() {
    let question = tr(
        "Remove Perron from this computer?\n\nThis removes the program, its shortcuts and its entries in Windows. Claude itself, its sign-in and your sessions stay. Perron’s settings and the added profiles stay in its folder in case you come back.",
        "Удалить Perron с этого компьютера?\n\nБудут удалены программа, её ярлыки и записи в Windows. Сам Claude, вход в него и ваши сессии останутся. Настройки Perron и добавленные профили останутся в его папке на случай, если вы вернётесь.",
    );
    if !ask(question) {
        return;
    }
    match setup::uninstall(false, &mut |_| ()) {
        Ok(()) => {
            tell(MessageLevel::Info, tr("Perron is removed.", "Perron удалён."));
            // Last, because the program can be deleted only after it has ended.
            let _ = setup::erase_program();
        }
        Err(e) => tell(MessageLevel::Error, &t!("Perron was not removed: {e}", "Perron не удалён: {e}")),
    }
}

pub fn tell(level: MessageLevel, text: &str) {
    // Whoever started Perron in a terminal reads it there, even without a desktop.
    let _ = writeln!(std::io::stderr(), "{text}");
    show(MessageDialog::new().set_level(level), text);
}

#[cfg(windows)]
fn ask(question: &str) -> bool {
    let dialog = MessageDialog::new().set_level(MessageLevel::Warning).set_buttons(rfd::MessageButtons::YesNo);
    show(dialog, question) == MessageDialogResult::Yes
}

/// `None` when the person wants neither.
pub fn yes_or_no(question: &str) -> Option<bool> {
    let dialog = MessageDialog::new().set_level(MessageLevel::Info).set_buttons(rfd::MessageButtons::YesNoCancel);
    match show(dialog, question) {
        MessageDialogResult::Yes => Some(true),
        MessageDialogResult::No => Some(false),
        _ => None,
    }
}

/// A scripted run bothers nobody: the text goes to its log, and a question is answered with no.
fn show(dialog: MessageDialog, text: &str) -> MessageDialogResult {
    #[cfg(debug_assertions)]
    if let Some(script) = std::env::var_os("PERRON_SCRIPT") {
        let log = std::path::Path::new(&script).with_extension("log");
        if let Ok(mut log) = std::fs::OpenOptions::new().create(true).append(true).open(log) {
            let _ = writeln!(log, "message: {text}");
        }
        return MessageDialogResult::No;
    }
    let dialog = dialog.set_title("Perron").set_description(text);
    // A panic may come from the middle of the window's own work. On a thread of its own the message
    // wakes nothing of it. macOS shows messages on the first thread only.
    #[cfg(windows)]
    return std::thread::spawn(|| dialog.show()).join().unwrap_or(MessageDialogResult::Cancel);
    #[cfg(not(windows))]
    dialog.show()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_driver_is_blamed_only_for_graphics() {
        assert!(explanation(Cause::NoGraphics, "x").contains("OpenGL 2.0"));
        let other = explanation(Cause::Other, "no display");
        assert!(!other.contains("OpenGL") && other.contains("no display"));
    }

    #[cfg(windows)]
    #[test]
    fn a_crash_changes_the_way_to_draw() {
        assert_eq!([0, 1, 2].map(Way::after), [Way::DirectX, Way::OpenGl, Way::DirectX]);
    }

    #[cfg(windows)]
    #[test]
    fn only_a_panic_in_drawing_starts_perron_again() {
        assert!(is_drawing(r"C:\Users\me\.cargo\registry\src\index\wgpu-30.0.2\src\backend\wgpu_core.rs"));
        assert!(!is_drawing(r"src\ui\list.rs") && !is_drawing("/rustc/abc/library/core/src/option.rs"));
    }

    #[cfg(windows)]
    #[test]
    fn only_perron_in_the_tray_waits_long() {
        assert_eq!(pause(1, true), pause(1, false));
        assert!((2..=9).all(|n| pause(n, false) < Duration::from_secs(2) && pause(n, true) >= Duration::from_secs(30)));
    }
}
