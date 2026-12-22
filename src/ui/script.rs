//! Plays a written script of clicks and keys and takes pictures, so that the real window can be
//! tested and looked at with nobody at the mouse. Debug builds only; `tools/look.py` runs it.
//!
//! `PERRON_SCRIPT` names a file with one step a line. Places are in points, from the top left of
//! the window's content; names are what a screen reader says:
//!
//! `loaded` · `wait 300` · `press Settings` · `press More#1` · `hover Show` · `click 10,20` ·
//! `right 10,20` · `right-press Name` · `move 10,20` · `drag 10,20 30,40` · `hold 10,20` · `up` ·
//! `scroll -120` · `type words` · `key Ctrl+K` · `drag-file C:/folder 10,20` · `drop C:/folder 10,20` ·
//! `names` · `restless` · `shot C:/out.png` · `quit`

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use eframe::egui::{self, Event, Key, Modifiers, MouseWheelUnit, PointerButton, Pos2, Rect, TouchPhase, ViewportCommand};
use eframe::icon_data::IconDataExt;

pub struct Script {
    steps: VecDeque<String>,
    not_before: Instant,
    /// Everything with a name in the last frame, and where it is.
    names: Vec<(String, Rect)>,
    pointer: Pos2,
    is_shooting: Arc<AtomicBool>,
    /// The file held over the window by the mouse.
    dragged: Option<PathBuf>,
    /// When the step in hand was first tried.
    tried_since: Option<Instant>,
}

impl Script {
    pub fn load(ctx: &egui::Context) -> Option<Self> {
        let text = std::fs::read_to_string(std::env::var_os("PERRON_SCRIPT")?).ok()?;
        ctx.enable_accesskit();
        // For sharp pictures: every point becomes this many pixels.
        if let Some(scale) = std::env::var("PERRON_SCALE").ok().and_then(|scale| scale.parse().ok()) {
            ctx.set_zoom_factor(scale);
        }
        // Frames must come even when nothing on the screen asks for them.
        let waker = ctx.clone();
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_millis(8));
                waker.request_repaint();
            }
        });
        Some(Self {
            steps: text.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned).collect(),
            not_before: Instant::now(),
            names: Vec::new(),
            pointer: Pos2::ZERO,
            is_shooting: Arc::default(),
            dragged: None,
            tried_since: None,
        })
    }

    pub fn see(&mut self, output: &egui::FullOutput) {
        let Some(tree) = &output.platform_output.accesskit_update else { return };
        self.names = tree
            .nodes
            .iter()
            .filter_map(|(_, node)| {
                let (name, at) = (node.label().or(node.value())?, node.bounds()?);
                let rect = Rect::from_min_max(egui::pos2(at.x0 as f32, at.y0 as f32), egui::pos2(at.x1 as f32, at.y1 as f32));
                Some((name.to_owned(), rect))
            })
            .collect();
        // From the top down and from the left: `More#1` is the second one a person sees.
        self.names.sort_by(|(_, a), (_, b)| a.top().total_cmp(&b.top()).then(a.left().total_cmp(&b.left())));
    }

    /// Adds the next step's events to this frame's input.
    pub fn play(&mut self, ctx: &egui::Context, input: &mut egui::RawInput, is_loaded: bool) {
        input.focused = true;
        input.hovered_files.extend(self.dragged.iter().map(|path| egui::HoveredFile { path: Some(path.clone()), ..Default::default() }));
        if self.is_shooting.load(Ordering::Acquire) || Instant::now() < self.not_before {
            return;
        }
        let Some(step) = self.steps.pop_front() else { return };
        let (verb, rest) = step.split_once(' ').unwrap_or((&step, ""));
        let mut pause = 40;
        match verb {
            "loaded" if !is_loaded => {
                self.steps.push_front(step);
                pause = 20;
            }
            "loaded" => {}
            "wait" => pause = rest.parse().unwrap_or(300),
            "press" | "hover" | "right-press" => match self.find(rest) {
                Some(rect) => {
                    self.tried_since = None;
                    let (verb, at) = (if verb == "right-press" { "right" } else { verb }, rect.center());
                    let verb = verb.replace("press", "click").replace("hover", "move");
                    self.steps.push_front(format!("{verb} {},{}", at.x, at.y));
                }
                // It may still be on its way in.
                None if self.tried_since.get_or_insert_with(Instant::now).elapsed() < Duration::from_secs(3) => {
                    self.steps.push_front(step);
                }
                None => {
                    self.tried_since = None;
                    say(&format!("no {rest:?}"));
                }
            },
            "move" => self.move_to(point(rest), input),
            "click" | "right" => {
                let button = if verb == "right" { "right-up" } else { "up" };
                self.move_to(point(rest), input);
                self.steps.push_front(format!("{button} {rest}"));
                self.button(verb == "right", true, input);
            }
            "hold" => {
                self.move_to(point(rest), input);
                self.button(false, true, input);
            }
            "up" | "right-up" => self.button(verb == "right-up", false, input),
            "drag" => {
                let (from, to) = rest.split_once(' ').unwrap_or((rest, rest));
                self.move_to(point(from), input);
                self.button(false, true, input);
                let (a, b) = (point(from), point(to));
                self.steps.push_front(format!("up {to}"));
                for i in (1..=8).rev() {
                    let at = a.lerp(b, i as f32 / 8.0);
                    self.steps.push_front(format!("move {},{}", at.x, at.y));
                }
            }
            "scroll" => input.events.push(Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta: egui::vec2(0.0, rest.parse().unwrap_or(0.0)),
                phase: TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: Modifiers::NONE,
            }),
            "type" => input.events.push(Event::Text(rest.to_owned())),
            "key" => key(rest, input),
            "drag-file" | "drop" => {
                let (path, at) = rest.rsplit_once(' ').unwrap_or((rest, "0,0"));
                self.pointer = point(at);
                self.dragged = (verb == "drag-file").then(|| path.into());
                if verb == "drop" {
                    input.hovered_files.clear();
                    input.dropped_files.push(Arc::new(Dropped(path.into())));
                }
            }
            "names" => {
                for (name, rect) in &self.names {
                    say(&format!("{name:?} {:.0},{:.0} {:.0}x{:.0}", rect.left(), rect.top(), rect.width(), rect.height()));
                }
            }
            "restless" => {
                // Who asked for the frame before this one, besides this script.
                for cause in ctx.repaint_causes().iter().filter(|cause| !cause.file.ends_with("script.rs")) {
                    say(&format!("frame asked for by {}:{} {}", cause.file, cause.line, cause.reason));
                }
            }
            "shot" => self.shoot(ctx, rest),
            "quit" => std::process::exit(0),
            _ => say(&format!("unknown step {step:?}")),
        }
        self.not_before = Instant::now() + Duration::from_millis(pause);
    }

    /// `Name` or `Name#1`, the second thing with that name.
    fn find(&self, asked: &str) -> Option<Rect> {
        let (name, n) = match asked.rsplit_once('#') {
            Some((name, n)) if n.parse::<usize>().is_ok() => (name, n.parse().unwrap_or(0)),
            _ => (asked, 0),
        };
        self.names.iter().filter(|(shown, _)| shown == name).map(|(_, rect)| *rect).nth(n)
    }

    /// Where the script's mouse is, for code that would ask the system about the real one.
    pub fn pointer(&self) -> Pos2 {
        self.pointer
    }

    fn move_to(&mut self, at: Pos2, input: &mut egui::RawInput) {
        self.pointer = at;
        input.events.push(Event::PointerMoved(at));
    }

    fn button(&self, is_right: bool, pressed: bool, input: &mut egui::RawInput) {
        let button = if is_right { PointerButton::Secondary } else { PointerButton::Primary };
        input.events.push(Event::PointerButton { pos: self.pointer, button, pressed, modifiers: Modifiers::NONE });
    }

    fn shoot(&self, ctx: &egui::Context, path: &str) {
        let (path, is_shooting) = (path.to_owned(), self.is_shooting.clone());
        is_shooting.store(true, Ordering::Release);
        ctx.send_viewport_cmd(ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |image| {
            let picture = egui::IconData {
                rgba: image.pixels().iter().flat_map(|p| p.to_array()).collect(),
                width: image.resolution()[0] as u32,
                height: image.resolution()[1] as u32,
            };
            let saved = picture.to_png_bytes().and_then(|png| std::fs::write(&path, png).map_err(|e| e.to_string()));
            say(&format!("shot {path}: {saved:?}"));
            is_shooting.store(false, Ordering::Release);
        })));
    }
}

/// A file let go over the window.
#[derive(Debug)]
struct Dropped(PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

/// Tells the one who runs the script something: a window has no console to write to.
fn say(line: &str) {
    let Some(script) = std::env::var_os("PERRON_SCRIPT") else { return };
    let log = std::path::Path::new(&script).with_extension("log");
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(log) {
        let _ = std::io::Write::write_all(&mut file, format!("{line}\n").as_bytes());
    }
}

fn point(text: &str) -> Pos2 {
    let (x, y) = text.split_once(',').unwrap_or(("0", "0"));
    egui::pos2(x.trim().parse().unwrap_or(0.0), y.trim().parse().unwrap_or(0.0))
}

/// Presses and releases a key such as `Escape`, `Ctrl+K` or `Shift+Tab`.
fn key(name: &str, input: &mut egui::RawInput) {
    let (mut modifiers, mut last) = (Modifiers::NONE, name);
    while let Some((held, rest)) = last.split_once('+').filter(|(_, rest)| !rest.is_empty()) {
        modifiers |= match held {
            "Ctrl" => Modifiers::COMMAND | Modifiers::CTRL,
            "Shift" => Modifiers::SHIFT,
            _ => Modifiers::ALT,
        };
        last = rest;
    }
    let Some(key) = Key::from_name(last) else { return say(&format!("unknown key {name:?}")) };
    for pressed in [true, false] {
        input.events.push(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
    }
}
