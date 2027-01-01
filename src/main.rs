#![windows_subsystem = "windows"]
//! Perron: several Claudes on one computer, each with its own sign-in.

mod claude;
mod claude_code;
mod cli;
#[cfg(windows)]
mod clicks;
mod config;
#[cfg_attr(unix, path = "desktop_unix.rs")]
mod desktop;
#[cfg(windows)]
mod door;
mod frames;
mod health;
mod lang;
mod limits;
mod links;
mod live;
mod no_window;
#[cfg_attr(unix, path = "notify_unix.rs")]
mod notify;
mod sessions;
#[cfg_attr(unix, path = "setup_unix.rs")]
mod setup;
mod ui;
mod update;
#[cfg_attr(unix, path = "unix.rs")]
mod win;
mod workspaces;

use std::cell::Cell;
use std::rc::Rc;

use eframe::egui::{Pos2, Vec2, ViewportBuilder};
use no_window::Purpose;

fn main() {
    #[cfg_attr(unix, allow(unused_mut))]
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(windows)]
    no_window::note_crashes(&mut args);
    match args.first().map(String::as_str) {
        Some("--link") => handle_link(args.get(1).map_or("", String::as_str)),
        // Perron's desktop entry on Linux passes the link bare.
        Some(raw) if raw.starts_with("claude:") => handle_link(raw),
        #[cfg(windows)]
        None if setup::is_setup_file() => installer_window(Purpose::Install, ui::installer::Task::install()),
        #[cfg(windows)]
        Some("uninstall") if !args.iter().any(|a| a == "--quiet") => {
            installer_window(Purpose::Uninstall, ui::installer::Task::uninstall());
        }
        None | Some("--tray") => main_window(!args.is_empty()),
        Some(_) => match cli::run(&args) {
            Some(code) => std::process::exit(code),
            None => main_window(false),
        },
    }
}

fn options(size: Vec2, min: Vec2) -> eframe::NativeOptions {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/perron.png")).unwrap_or_default();
    let viewport = ViewportBuilder::default()
        .with_inner_size(size)
        .with_min_inner_size(min)
        .with_icon(icon)
        .with_app_id("Perron");
    #[cfg(debug_assertions)]
    if std::env::var_os("PERRON_SCRIPT").is_some() {
        return beside_the_screen(viewport);
    }
    eframe::NativeOptions { viewport, centered: true, ..Default::default() }
}

/// Where a scripted window stands: composed and painted, but in nobody's way.
#[cfg(debug_assertions)]
fn beside_the_screen(viewport: ViewportBuilder) -> eframe::NativeOptions {
    let mut viewport = viewport.with_position(Pos2::new(-6000.0, 0.0)).with_active(false).with_taskbar(false);
    let size = std::env::var("PERRON_SIZE").ok();
    let size = size.as_deref().and_then(|s| s.split_once('x')).and_then(|(w, h)| Some(Vec2::new(w.parse().ok()?, h.parse().ok()?)));
    if let Some(size) = size {
        viewport = viewport.with_inner_size(size).with_min_inner_size(size);
    }
    eframe::NativeOptions { viewport, ..Default::default() }
}

fn main_window(is_hidden: bool) {
    let Some(only_one) = desktop::OnlyOne::claim(!is_hidden) else { return };
    let mut options = options(Vec2::new(800.0, 760.0), Vec2::new(680.0, 480.0));
    if is_hidden {
        // eframe always shows the first frame, so let nobody see it; the app then hides the window.
        options.viewport = options.viewport.with_position(Pos2::new(-32000.0, -32000.0)).with_active(false);
        options.centered = false;
    }
    let purpose = if is_hidden { Purpose::Tray } else { Purpose::Perron };
    no_window::run(purpose, "Perron", options, |cc| ui::App::new(cc, &only_one, is_hidden));
}

/// The window that installs Perron, or takes it off the computer.
#[cfg(windows)]
fn installer_window(purpose: Purpose, task: ui::installer::Task) {
    let size = Vec2::new(460.0, 560.0);
    let mut options = options(size, size);
    options.viewport = options.viewport.with_resizable(false).with_maximize_button(false);
    no_window::run(purpose, task.title(), options, |cc| ui::installer::Installer::new(cc, task));
}

/// What the system runs for a `claude://` link.
fn handle_link(raw: &str) {
    let config = config::Config::load();
    let link = match links::Link::parse(raw) {
        Ok(link) => link,
        Err(why) => {
            return links::journal(&t!("link refused: {why}", "ссылка отклонена: {why}"));
        }
    };
    let offered = match links::decide(&link, &config, &config::State::load()) {
        links::Verdict::Deliver(id, why) => {
            if let Some(profile) = config.get_any(&id) {
                // `deliver` has written any failure to the journal and for Perron's window.
                if links::deliver(&link, profile, &why).is_ok() {
                    claude::tend(profile);
                }
            }
            return;
        }
        links::Verdict::Ask(offered) => offered,
    };
    links::note_question(&link);
    let (same, offers) = ((link.clone(), config.clone()), offered.clone());
    no_window::otherwise(move || ui::chooser::ask_without_window(&same.0, &same.1, &offers));
    let size = Vec2::new(440.0, 164.0 + ui::chooser::ROW * offered.len() as f32);
    let mut options = options(size, size);
    options.viewport = options.viewport.with_always_on_top().with_resizable(false);
    let title = lang::tr("Perron: sign-in", "Perron: вход");
    let picked = Rc::new(Cell::new(None));
    let told = picked.clone();
    no_window::run(Purpose::SignIn, title, options, |cc| ui::chooser::Chooser::new(cc, link, config, &offered, told));
    if let Some(profile) = picked.take() {
        claude::tend(&profile);
    }
}
