//! The profiles, drawn as tracks: a sign-in comes in from the browser on one line and turns off
//! to the Claude that waits for it.

use std::f32::consts::{FRAC_PI_2, TAU};

use chrono::{DateTime, Local};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, Layout, Painter, Pos2, Rect, Response, RichText, Sense,
    Shape, Stroke, StrokeKind, Ui, UiBuilder, Vec2, pos2, vec2,
};

use super::editor::Dialog;
use super::settings::open_page;
use super::theme::{Palette, hex, palette, plain, strong};
use super::widgets::{self, BULLET, button, focus_ring, gauge, glow, icon_menu, icons, menu_note, menu_row, primary};
use super::{App, ago, motion};
use crate::claude::{self, Status};
use crate::config::{Profile, State};
use crate::desktop::MAX_KEYS;
use crate::health::{self, Trouble};
use crate::lang::tr;
use crate::live::Activity;
use crate::sessions::Session;
use crate::{limits, links, setup, t, workspaces};

/// A profile's row: its height, and where things stand in it, counted from its left edge.
const ROW: f32 = 72.0;
const RAIL_X: f32 = 22.0;
const BULLET_X: f32 = 58.0;
const TEXT_X: f32 = 88.0;
/// The radius of the bend where a track leaves the main line.
const TURN: f32 = 12.0;
/// The row that adds a profile.
const ADD_ROW: f32 = 48.0;
/// What the sessions below keep of the window's height, however many profiles there are.
const ROOM_FOR_SESSIONS: f32 = 190.0;

/// What the rails take to draw themselves, in seconds.
const DRAWING: f32 = 0.5;
/// Each row comes in this much after the one above it, and takes this long.
const ROW_DELAY: f32 = 0.035;
const ROW_COMING: f32 = 0.24;
/// The light that runs to a waiting profile: its run, and how often it starts.
const RUN: f32 = 1.2;
const RUN_EVERY: f64 = 2.8;
/// The light that brings an answer, and the ring that spreads from the badge it reaches.
const ARRIVAL: f32 = 0.6;
const RING: f32 = 0.6;
/// The length of a light's tail.
const TAIL: f32 = 56.0;

/// What moves on the board, besides what its controls do themselves.
#[derive(Default)]
pub(super) struct Moves {
    /// How long the board has been in sight, in seconds.
    age: f32,
    /// The profile an answer is on its way to, and for how long already.
    arrival: Option<(String, f32)>,
    held: Option<Held>,
}

/// A profile being dragged to another place.
#[derive(Clone)]
struct Held {
    id: String,
    /// Where it was taken hold of, below the top of its row.
    grip: f32,
    /// Its place before, among the profiles.
    from: usize,
}

/// How a profile's state is said and colored.
struct Line {
    text: String,
    dot: Option<Color32>,
    color: Color32,
}

impl App {
    pub(super) fn board(&mut self, ui: &mut Ui) {
        let height = (ui.available_height() - ROOM_FOR_SESSIONS).max(240.0);
        egui::ScrollArea::vertical().id_salt("board").max_height(height).show(ui, |ui| self.tracks(ui));
    }

    fn tracks(&mut self, ui: &mut Ui) {
        let p = palette(ui);
        // Without Claude, or until Perron opens `claude://` links, sign-ins can't reach the right window.
        let is_connected = !self.is_loaded || self.is_ready();
        let entry = if is_connected { 46.0 } else { 68.0 };
        let entry = motion::glide(ui.ctx(), ui.scope_id().with("entry"), entry, entry, 0.2);
        let count = self.config.profiles.len();
        let rows = motion::glide(ui.ctx(), ui.scope_id().with("rows"), count as f32, count as f32, 0.2);
        self.moves.age = if motion::is_on(ui.ctx()) { self.moves.age + step(ui) } else { f32::INFINITY };
        if self.moves.age < DRAWING.max(ROW_DELAY * (count + 1) as f32 + ROW_COMING) {
            ui.ctx().request_repaint();
        }
        let size = vec2(ui.available_width(), entry + ROW * rows + ADD_ROW);
        let (panel, _) = ui.allocate_exact_size(size, Sense::hover());
        ui.painter().rect_filled(panel, 12, p.panel);
        let entry = Rect::from_min_size(panel.min, vec2(panel.width(), entry));
        if !is_connected {
            ui.painter().rect_filled(entry, CornerRadius { nw: 12, ne: 12, sw: 0, se: 0 }, p.alert_fill);
        }
        ui.painter().rect_stroke(panel, 12, Stroke::new(1.0, p.line), StrokeKind::Inside);

        self.move_held(ui, entry.bottom());
        let at = |place: f32| {
            Rect::from_min_size(pos2(panel.left(), entry.bottom() + ROW * place), vec2(panel.width(), ROW))
        };
        let places = self.config.profiles.iter().enumerate();
        let rows: Vec<Rect> = places
            .map(|(i, profile)| at(motion::glide(ui.ctx(), place_id(&profile.id), i as f32, i as f32, 0.2)))
            .collect();
        for i in 0..=count {
            ui.painter().hline(panel.left() + TEXT_X..=panel.right() - 1.0, at(i as f32).top(), Stroke::new(1.0, p.line));
        }
        self.rails(ui, entry, &rows, is_connected, &p);
        self.entry(ui, entry, is_connected, &p);
        // The one in hand lies on top of the others.
        let held = self.moves.held.as_ref().and_then(|held| self.config.profiles.iter().position(|q| q.id == held.id));
        for i in (0..count).filter(|i| Some(*i) != held).chain(held) {
            let id = self.config.profiles[i].id.clone();
            let come = self.come(i) * motion::appear(ui.ctx(), place_id(&id).with("come"), ROW_COMING);
            let row = rows[i].translate(vec2(0.0, 9.0 * (1.0 - come)));
            let ui = &mut ui.new_child(UiBuilder::new().id_salt(("track", id)).max_rect(row));
            ui.multiply_opacity(come);
            self.track(ui, row, i, &p);
            self.drop_target(ui, row, i, &p);
        }
        let come = self.come(count);
        let last = Rect::from_min_size(pos2(panel.left(), panel.bottom() - ADD_ROW), vec2(panel.width(), ADD_ROW));
        let ui = &mut ui.new_child(UiBuilder::new().id_salt("add").max_rect(last));
        ui.multiply_opacity(come);
        self.add_row(ui, last.translate(vec2(0.0, 9.0 * (1.0 - come))), &p);
    }

    /// How far the row at `place` has come in, 0 to 1.
    fn come(&self, place: usize) -> f32 {
        motion::ease_out((self.moves.age - ROW_DELAY * (place + 1) as f32) / ROW_COMING)
    }

    /// Keeps the row in hand under the pointer, moves the others out of its way, and lets it go.
    fn move_held(&mut self, ui: &Ui, first_top: f32) {
        let Some(held) = self.moves.held.clone() else { return };
        // Escape is used up here, or it would clear the search as well.
        let (pointer, is_down, is_undone) = ui.input_mut(|input| {
            let is_undone = input.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
            (input.pointer.latest_pos(), input.pointer.primary_down(), is_undone)
        });
        if is_undone || !is_down {
            self.moves.held = None;
            if is_undone {
                self.place(&held.id, held.from);
                // Something else may have saved the settings on the way, half-moved order and all.
                self.save();
            } else if self.config.number(&held.id) != held.from + 1 {
                self.profiles_changed();
            }
        } else if let Some(pointer) = pointer {
            let last = self.config.profiles.len() as f32 - 1.0;
            let place = ((pointer.y - held.grip - first_top) / ROW).clamp(0.0, last);
            motion::put(ui.ctx(), place_id(&held.id), place);
            self.place(&held.id, place.round() as usize);
        }
    }

    /// Moves a profile to a place, step by step, so that the others keep their order.
    fn place(&mut self, id: &str, to: usize) {
        while let Some(at) = self.config.profiles.iter().position(|q| q.id == id).filter(|at| *at != to) {
            self.config.shift(id, if at < to { 1 } else { -1 });
        }
    }

    /// Notices a sign-in answer that was delivered since `before`.
    pub(super) fn notice_answer(&mut self, before: &State) {
        let newest = self.now.state.answers.iter().max_by_key(|(_, answer)| answer.at);
        if let Some((id, _)) = newest.filter(|(id, answer)| before.answers.get(*id).is_none_or(|old| old.at < answer.at)) {
            self.moves.arrival = Some((id.clone(), 0.0));
        }
    }

    fn add_row(&mut self, ui: &mut Ui, row: Rect, p: &Palette) {
        let text = tr("Add a profile", "Добавить профиль");
        let response = widgets::clickable(ui.interact(row, ui.scope_id().with("add"), Sense::click()), text);
        let color = p.dim.lerp_to_gamma(p.text, glow(ui, &response));
        focus_ring(ui, highlight(row), &response, p);
        let center = pos2(row.left() + BULLET_X, row.center().y);
        ui.painter().circle_stroke(center, 11.0, Stroke::new(1.5, color));
        widgets::plus(ui.painter(), center, 5.0, color);
        let at = pos2(row.left() + TEXT_X, row.center().y);
        ui.painter().text(at, egui::Align2::LEFT_CENTER, text, plain(14.0), color);
        if response.clicked() && !self.is_menu_open {
            self.add_profile();
        }
    }

    /// The profile that got the last sign-in.
    fn last_signed_in(&self) -> Option<usize> {
        let (id, _) = self.now.state.answers.iter().max_by_key(|(_, answer)| answer.at)?;
        self.config.profiles.iter().position(|q| q.id == *id)
    }

    fn rails(&mut self, ui: &Ui, entry: Rect, rows: &[Rect], is_connected: bool, p: &Palette) {
        let (painter, ctx) = (ui.painter(), ui.ctx());
        let x = entry.left() + RAIL_X;
        // Unconnected, the line starts short of the entry: nothing comes through.
        let top = if is_connected { entry.center().y + 5.0 } else { entry.bottom() + 8.0 };
        let end = entry.left() + BULLET_X - BULLET - 3.0;
        let tracks: Vec<Vec<Pos2>> = rows.iter().map(|row| branch(x, top, row.center().y, end)).collect();
        let longest = tracks.iter().map(|track| motion::length(track)).fold(0.0, f32::max);
        let drawn = longest * motion::ease_out(self.moves.age / DRAWING);
        for track in &tracks {
            let track = motion::part(track, 0.0, drawn);
            if is_connected {
                painter.add(Shape::line(track, Stroke::new(2.5, p.rail)));
            } else {
                painter.extend(Shape::dashed_line(&track, Stroke::new(2.0, p.rail), 4.0, 4.0));
            }
        }
        let source = pos2(x, entry.center().y);
        painter.circle_stroke(source, 5.0, Stroke::new(2.5, if is_connected { p.good } else { p.alert }));
        if !is_connected {
            return;
        }

        let is_moving = motion::is_on(ctx);
        let waiting = self.config.profiles.iter().position(|q| self.awaits_sign_in(q));
        let lit = waiting.or_else(|| self.last_signed_in());
        let arrival = self.moves.arrival.take().filter(|_| is_moving);
        let arrival = arrival.and_then(|(id, age)| Some((self.config.profiles.iter().position(|q| q.id == id)?, age + step(ui))));
        for (i, track) in tracks.iter().enumerate() {
            let color = hex(&self.config.profiles[i].color);
            let id = place_id(&self.config.profiles[i].id).with("lit");
            if let Some((_, age)) = arrival.filter(|(to, _)| *to == i) {
                // What was lit before fades, and the light leaves the line lit behind it.
                let before = motion::glide(ctx, id, 0.0, 0.0, 0.3);
                painter.add(Shape::line(track.clone(), Stroke::new(2.5, color.gamma_multiply(before))));
                let head = (motion::length(track) + TAIL) * motion::ease_both(age / ARRIVAL);
                painter.add(Shape::line(motion::part(track, 0.0, head), Stroke::new(2.5, color)));
                train(painter, track, head, color, p);
                if age >= ARRIVAL {
                    motion::put(ctx, id, 1.0);
                }
                let ring = (age - ARRIVAL * 0.75) / RING;
                if (0.0..1.0).contains(&ring) {
                    let center = pos2(entry.left() + BULLET_X, rows[i].center().y);
                    let faded = color.gamma_multiply(0.7 * (1.0 - ring));
                    painter.circle_stroke(center, BULLET + 9.0 * motion::ease_out(ring), Stroke::new(2.0, faded));
                }
                continue;
            }
            let how_lit = match (lit == Some(i), waiting == Some(i) && is_moving) {
                (false, _) => 0.0,
                // Pale, so that the light on it is seen.
                (true, true) => 0.4,
                (true, false) => 1.0,
            };
            let shown = motion::glide(ctx, id, how_lit, how_lit, 0.3);
            if shown > 0.0 {
                let track = motion::part(track, 0.0, drawn);
                painter.add(Shape::line(track, Stroke::new(2.5, color.gamma_multiply(shown))));
            }
        }
        if let Some(i) = waiting.filter(|_| is_moving && arrival.is_none() && self.moves.age > DRAWING) {
            let since = ui.input(|input| input.time) % RUN_EVERY;
            let head = motion::length(&tracks[i]) + TAIL;
            if since < f64::from(RUN) {
                let head = head * motion::ease_both(since as f32 / RUN);
                train(painter, &tracks[i], head, hex(&self.config.profiles[i].color), p);
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after_secs((RUN_EVERY - since) as f32);
            }
        }
        if let Some((i, age)) = arrival.filter(|(_, age)| *age < ARRIVAL * 0.75 + RING) {
            self.moves.arrival = Some((self.config.profiles[i].id.clone(), age));
            ctx.request_repaint();
        }
    }

    fn entry(&mut self, ui: &mut Ui, entry: Rect, is_connected: bool, p: &Palette) {
        let inner = Rect::from_min_max(pos2(entry.left() + 44.0, entry.top()), entry.max - vec2(14.0, 0.0));
        let ui = &mut ui.new_child(UiBuilder::new().max_rect(inner).layout(Layout::right_to_left(Align::Center)));
        if !is_connected {
            return self.obstacle(ui, p);
        }
        let last = self.now.state.answers.iter().max_by_key(|(_, answer)| answer.at);
        let last = last.and_then(|(id, answer)| Some((self.config.get(id)?.name.clone(), ago(answer.at))));
        if let Some((name, when)) = last {
            let text = t!("Last sign-in: {name}, {when}", "Последний вход: {name}, {when}");
            ui.label(RichText::new(text).small().color(p.dim));
            ui.add_space(8.0);
        }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            let (text, color) = match &self.now.state.failure {
                Some(failure) => (failure.as_str(), p.alert),
                None if !self.is_loaded => (tr("Looking for open windows…", "Смотрю, какие окна открыты…"), p.dim),
                None => (tr("Sign-ins come through Perron", "Вход идёт через Perron"), p.dim),
            };
            ui.add(egui::Label::new(RichText::new(text).small().color(color)).truncate());
        });
    }

    /// Whether a sign-in can go all the way: there is a Claude, and its links come to Perron.
    fn is_ready(&self) -> bool {
        self.now.has_claude && self.now.handles_links
    }

    /// What keeps sign-ins from working, and the button that helps.
    fn obstacle(&mut self, ui: &mut Ui, p: &Palette) {
        let (title, how) = if self.lacks_claude() {
            if primary(ui, tr("Download Claude", "Скачать Claude")).clicked() {
                open_page(ui.ctx(), claude::DOWNLOAD_PAGE);
            }
            let how = tr(
                "Perron opens its windows, and will notice when it is there",
                "Perron открывает его окна и сам заметит, когда он появится",
            );
            (claude::not_installed(), how)
        } else {
            if primary(ui, tr("Choose Perron", "Выбрать Perron")).clicked() {
                self.check(setup::open_default_apps());
            }
            let how = if cfg!(windows) {
                tr("Choose Perron for CLAUDE in Windows Settings, once", "Один раз выберите Perron для CLAUDE в настройках Windows")
            } else {
                tr("Let Perron open claude:// links", "Пусть ссылки claude:// открывает Perron")
            };
            (tr("Sign-ins go past Perron", "Вход идёт мимо Perron"), how)
        };
        ui.add_space(8.0);
        two_lines(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(title).font(strong(14.0))).truncate());
            ui.add(egui::Label::new(RichText::new(how).small().color(p.dim)).truncate());
        });
    }

    fn track(&mut self, ui: &mut Ui, row: Rect, i: usize, p: &Palette) {
        let profile = self.config.profiles[i].clone();
        let status = self.now.statuses.get(&profile.id).cloned();
        let trouble = health::trouble(&profile.id, &self.config, &self.now.statuses);
        let is_open = status.as_ref().is_some_and(|s| s.is_running);
        let middle = row.center().y;

        // The whole row leads to the window; the buttons drawn after it lie on top and win.
        let about = if is_open { tr("Show the window", "Показать окно") } else { tr("Open the window", "Открыть окно") };
        let whole = ui.interact(row.with_min_x(row.left() + BULLET_X - BULLET), ui.scope_id().with("open"), Sense::click());
        let whole = self.with_memory(widgets::clickable(whole, &format!("{}: {about}", profile.name)), &profile);
        let center = pos2(row.left() + BULLET_X, middle);
        let grip = self.grip(ui, &profile, i, center, row);
        self.lift(ui, &profile, row, p);
        let back = highlight(row);
        // Half as strong as elsewhere, so that the buttons still stand out on it.
        ui.painter().rect_filled(back, 8, p.hover.gamma_multiply(0.5 * glow(ui, &whole)));
        focus_ring(ui, back, &whole, p);
        if (whole.clicked() || grip.is_some_and(|grip| grip.clicked())) && !self.is_menu_open {
            self.open(&profile.id);
        }
        let color = hex(&profile.color);
        let filled = ui.ctx().animate_bool(ui.scope_id().with("filled"), is_open);
        let is_starting = !is_open && self.starting.contains_key(&profile.id) && motion::is_on(ui.ctx());
        let ring = if is_starting { color.lerp_to_gamma(p.panel, 0.65) } else { color };
        widgets::filling_bullet(ui, center, &self.config.badge(&profile), ring, filled, p);
        if is_starting {
            let turn = ui.input(|input| (input.time / 1.4).fract()) as f32 * TAU;
            let arc = (0..=20).map(|n| center + (BULLET - 1.0) * Vec2::angled(turn + 1.9 * n as f32 / 20.0));
            ui.painter().add(Shape::line(arc.collect(), Stroke::new(2.0, color)));
            ui.ctx().request_repaint();
        }

        // Tab goes through the parts of a row in the order they are made, so they are made from left to right.
        let controls = Rect::from_min_max(pos2(row.right() - 198.0, row.top()), row.max - vec2(14.0, 0.0));
        let mut words_end = controls.left() - 12.0;
        if let Some(usage) = status.as_ref().and_then(|s| s.usage) {
            let shown: Vec<(&str, u8)> = [(tr("5 h", "5 ч"), usage.five_hours), (tr("week", "неделя"), usage.week)]
                .into_iter()
                .filter_map(|(name, percent)| Some((name, percent?)))
                .collect();
            // Figures from long ago must not look like those of now.
            let is_old = usage.is_old(Local::now());
            let height = 18.0 * shown.len() as f32 + if is_old { 16.0 } else { 0.0 };
            // They grow once the row can be seen.
            let grown = if self.come(i) > 0.6 { 1.0 } else { 0.0 };
            let area = Rect::from_min_size(pos2(words_end - 152.0, middle - height / 2.0), vec2(140.0, height));
            let mut gauges = ui.new_child(UiBuilder::new().max_rect(area));
            if is_old {
                let at = pos2(area.right(), area.bottom() - 7.0);
                ui.painter().text(at, Align2::RIGHT_CENTER, measured_at(usage.at), plain(11.5), p.dim);
                gauges.set_opacity(0.5);
            }
            for (n, (name, percent)) in shown.iter().enumerate() {
                let at = Rect::from_min_size(area.min + vec2(0.0, 18.0 * n as f32), vec2(area.width(), 18.0));
                let shown = motion::glide(ui.ctx(), ui.scope_id().with(("gauge", n)), 0.0, f32::from(*percent) * grown, 0.6);
                gauge(&gauges, at, name, shown.round() as u8, p);
            }
            let said: Vec<String> = shown.iter().map(|(name, percent)| format!("{name}: {percent}%")).collect();
            let hover = ui.interact(area, ui.scope_id().with(("usage", i)), Sense::click());
            let hover = widgets::clickable(hover, &said.join(", "));
            focus_ring(ui, area.expand2(vec2(8.0, 4.0)), &hover, p);
            if hover.clicked() {
                self.open_limits(Some(&profile.id));
            }
            let when = ago(usage.at);
            let mut about = t!("Used of the plan’s limits, measured {when}", "Израсходовано из лимитов тарифа, измерено {when}");
            if let Some(forecast) = limits::headline(&usage.outlook, Local::now().timestamp_millis()) {
                about = format!("{about}\n{forecast}");
            }
            hover.on_hover_text(about);
            words_end = area.left() - 16.0;
        }
        self.row_button(&mut slot(ui, "button", controls.with_max_x(controls.right() - 76.0)), &profile, trouble.as_ref(), is_open);
        self.terminal_menu(&mut slot(ui, "terminal", controls.with_max_x(controls.right() - 36.0)), &profile, status.as_ref(), p);
        self.track_menu(&mut slot(ui, "more", controls), &profile, p);

        let org = status.as_ref().and_then(|s| s.identity.org.as_deref());
        let line = self.describe(&profile, status.as_ref(), trouble.as_ref(), p);
        let words = Rect::from_min_max(pos2(row.left() + TEXT_X, row.top()), pos2(words_end, row.bottom()));
        let ui = &mut ui.new_child(UiBuilder::new().max_rect(words).layout(Layout::left_to_right(Align::Center)));
        two_lines(ui, |ui| {
            ui.spacing_mut().interact_size.y = 0.0;
            ui.horizontal(|ui| {
                ui.add(egui::Label::new(RichText::new(&profile.name).font(strong(16.0))).truncate());
                if let Some(name) = workspaces::shown(&self.now.workspaces, org) {
                    let name = egui::Label::new(RichText::new(name).color(p.dim)).truncate();
                    let about = tr("The workspace open in this window now", "Воркспейс, который сейчас открыт в этом окне");
                    ui.add(name).on_hover_text(about);
                }
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 7.0;
                if let Some(dot) = line.dot {
                    // As tall as the text, so that the row centers both.
                    let (at, _) = ui.allocate_exact_size(vec2(7.0, 18.0), Sense::hover());
                    ui.painter().circle_filled(at.center(), 3.5, dot);
                }
                ui.add(egui::Label::new(RichText::new(line.text).size(13.0).color(line.color)).truncate());
            });
        });
    }

    /// What the person most likely wants to do with the profile now.
    fn row_button(&mut self, ui: &mut Ui, profile: &Profile, trouble: Option<&Trouble>, is_open: bool) {
        if trouble.is_some_and(Trouble::needs_login) {
            let sign_in = tr("Sign in", "Войти");
            // Until sign-ins can work, what stands in their way comes first and has the one filled button.
            let pressed = if self.is_ready() { primary(ui, sign_in) } else { button(ui, sign_in) };
            if pressed.clicked() {
                self.log_in(&profile.id);
            }
        } else if button(ui, if is_open { tr("Show", "Показать") } else { tr("Open", "Открыть") }).clicked() {
            self.open(&profile.id);
        }
    }

    /// The profile's circle can be dragged to change the order. The menu does the same for the
    /// keyboard, so this needs no name of its own.
    fn grip(&mut self, ui: &Ui, profile: &Profile, i: usize, center: Pos2, row: Rect) -> Option<Response> {
        if self.config.profiles.len() < 2 {
            return None;
        }
        let area = Rect::from_center_size(center, Vec2::splat(2.0 * BULLET + 4.0));
        let grip = ui.interact(area, ui.scope_id().with("grip"), Sense::CLICK | Sense::DRAG);
        if let (true, Some(from)) = (grip.drag_started(), ui.input(|input| input.pointer.press_origin())) {
            self.moves.held = Some(Held { id: profile.id.clone(), grip: from.y - row.top(), from: i });
        }
        let grip = grip.on_hover_and_drag_cursor(CursorIcon::Grab);
        Some(if self.moves.held.is_some() {
            grip.on_hover_and_drag_cursor(CursorIcon::Grabbing)
        } else {
            grip.on_hover_text(tr("Drag to change the order", "Перетащите, чтобы изменить порядок"))
        })
    }

    /// The row in hand lies above the others.
    fn lift(&self, ui: &Ui, profile: &Profile, row: Rect, p: &Palette) {
        let is_held = self.moves.held.as_ref().is_some_and(|held| held.id == profile.id);
        let lift = ui.ctx().animate_bool(ui.scope_id().with("lift"), is_held);
        if lift == 0.0 {
            return;
        }
        let card = row.with_min_x(row.left() + BULLET_X - BULLET - 6.0).shrink2(vec2(6.0, 4.0));
        // Light paper is lifted by its shadow, dark by its own light.
        let (dark, fill) = if ui.visuals().dark_mode { (120, p.hover) } else { (45, p.panel) };
        let shade = Color32::from_black_alpha(dark).gamma_multiply(lift);
        let shadow = egui::Shadow { offset: [0, 5], blur: 18, spread: 0, color: shade };
        ui.painter().add(shadow.as_shape(card, 10));
        let (fill, edge) = (fill.gamma_multiply(lift), Stroke::new(1.0, p.line.gamma_multiply(lift)));
        ui.painter().rect(card, 10, fill, edge, StrokeKind::Inside);
    }

    /// What Claude is busy with in this profile's window, if with anything.
    pub(super) fn at_work(&self, profile: &Profile) -> Option<String> {
        let is_busy = |s: &&Session| {
            s.profile.as_ref() == Some(&profile.id) && self.now.live.get(&s.id) == Some(&Activity::Working)
        };
        let mut busy = self.now.sessions.iter().filter(is_busy);
        let title = &busy.next()?.title;
        Some(match busy.count() {
            0 => t!("Working: {title}", "Работает: {title}"),
            more => {
                let all = more + 1;
                t!("Sessions at work: {all}", "Сессий в работе: {all}")
            }
        })
    }

    /// Whether “Sign in” was pressed for this profile and still counts.
    fn awaits_sign_in(&self, profile: &Profile) -> bool {
        links::pressed(self.now.state.intent.as_ref(), Local::now()) == Some(&profile.id)
    }

    fn describe(&self, profile: &Profile, status: Option<&Status>, trouble: Option<&Trouble>, p: &Palette) -> Line {
        let calm = |text: &str| Line { text: text.into(), dot: None, color: p.dim };
        let alert = |text: String| Line { text, dot: Some(p.alert), color: p.alert };
        let Some(status) = status else { return calm("") };
        if self.awaits_sign_in(profile) && trouble.is_some_and(Trouble::needs_login) {
            return Line { color: p.text, ..calm(tr(
                "Sign in there: the answer will come back here",
                "Войдите в открытом окне, ответ вернётся сюда",
            )) };
        }
        match trouble {
            Some(Trouble::SignedOut) => Line { dot: Some(p.rail), ..calm(tr("Not signed in yet", "Вход ещё не выполнен")) },
            Some(Trouble::OtherAccount) => alert(tr("Signed in to another account", "Здесь вошли в другой аккаунт").into()),
            Some(Trouble::SameWorkspaceAs(other)) => {
                alert(t!(
                    "Same workspace as “{other}”: switch it in the window",
                    "Тот же воркспейс, что в «{other}»: переключите его в окне"
                ))
            }
            Some(Trouble::OtherWorkspace) => alert(tr("Another workspace is open now", "Сейчас открыт другой воркспейс").into()),
            None if status.is_running => {
                let work = self.at_work(profile);
                Line { dot: Some(p.good), ..calm(work.as_deref().unwrap_or_else(|| self.windows.whereabouts(&profile.id))) }
            }
            None if self.starts.is_held_back(&profile.id) => {
                Line { dot: Some(p.rail), ..calm(tr("Windows is updating Claude…", "Windows обновляет Claude…")) }
            }
            None if self.starting.contains_key(&profile.id) => {
                Line { dot: Some(p.rail), ..calm(tr("Starting…", "Запускается…")) }
            }
            None => Line { dot: Some(p.rail), ..calm(tr("Window closed", "Окно закрыто")) },
        }
    }

    fn terminal_menu(&mut self, ui: &mut Ui, profile: &Profile, status: Option<&Status>, p: &Palette) {
        icon_menu(ui, icons::TERMINAL, tr("Terminal", "Терминал"), |ui| {
            ui.set_width(270.0);
            let who = match status.and_then(|s| s.cli.as_ref()) {
                Some(cli) => match &cli.org_name {
                    // A personal workspace is named after its owner's email address, which isn't shown.
                    Some(name) if !name.contains('@') => t!("Terminal sign-in: {name}", "Вход в терминале: {name}"),
                    _ => tr("The terminal is signed in", "Вход в терминале выполнен").into(),
                },
                None => tr(
                    "The terminal will ask you to sign in the first time",
                    "Терминал попросит войти при первом запуске",
                )
                .into(),
            };
            menu_note(ui, who, p.dim);
            for folder in self.recent_folders() {
                let name = folder.file_name().unwrap_or(folder.as_os_str()).to_string_lossy().into_owned();
                let row = menu_row(ui, icons::FOLDER, &name);
                if row.on_hover_text(folder.display().to_string()).clicked() {
                    self.terminal(&profile.id, &folder);
                    ui.close();
                }
            }
            ui.separator();
            if menu_row(ui, icons::NEW_FOLDER, tr("Another folder…", "Другая папка…")).clicked() {
                self.pick_folder(&profile.id, ui.ctx());
                ui.close();
            }
        });
    }

    fn track_menu(&mut self, ui: &mut Ui, profile: &Profile, p: &Palette) {
        let id = profile.id.as_str();
        icon_menu(ui, icons::MORE, tr("More", "Ещё"), |ui| {
            ui.set_width(290.0);
            let mut is_done = false;
            if menu_row(ui, icons::EDIT, tr("Name, color, badge…", "Название, цвет, значок…")).clicked() {
                self.edit_profile(id);
                is_done = true;
            }
            if menu_row(ui, icons::PERSON, tr("Sign in again or switch account", "Войти заново или сменить аккаунт")).clicked() {
                self.log_in(id);
                is_done = true;
            }
            let seen = self.now.statuses.get(id).map(|s| s.identity.clone()).unwrap_or_default();
            let is_other = seen.account.is_some() && (seen.account != profile.account || seen.org != profile.org);
            let keep = tr("Keep this workspace here", "Закрепить здесь этот воркспейс");
            if is_other && menu_row(ui, icons::PIN, keep).clicked() {
                if let Some(profile) = self.config.profiles.iter_mut().find(|q| q.id == id) {
                    (profile.account, profile.org) = (seen.account, seen.org);
                }
                self.save();
                is_done = true;
            }
            ui.separator();
            let (number, count) = (self.config.number(id), self.config.profiles.len());
            if number > 1 && menu_row(ui, icons::UP, tr("Move up", "Поднять выше")).clicked() {
                self.config.shift(id, -1);
                self.profiles_changed();
                is_done = true;
            }
            if number < count && menu_row(ui, icons::DOWN, tr("Move down", "Опустить ниже")).clicked() {
                self.config.shift(id, 1);
                self.profiles_changed();
                is_done = true;
            }
            is_done |= self.window_rows(ui, profile);
            if menu_row(ui, icons::FOLDER, tr("Show the data folder", "Показать папку с данными")).clicked() {
                self.show_folder(&profile.data_path());
                is_done = true;
            }
            if count > 1 && menu_row(ui, icons::REMOVE, tr("Remove from Perron…", "Убрать из Perron…")).clicked() {
                self.dialog = Some(Dialog::Remove(id.to_owned()));
                is_done = true;
            }
            if self.config.hotkeys && number <= MAX_KEYS {
                menu_note(ui, t!("Ctrl+Alt+{number} opens this window", "Ctrl+Alt+{number} открывает это окно"), p.dim);
            }
            if is_done {
                ui.close();
            }
        });
    }
}

/// The time of day, for figures of the last night too, or the day.
fn measured_at(at: DateTime<Local>) -> String {
    let is_recent = (Local::now() - at).num_hours() < 20;
    if is_recent { at.format(tr("at %H:%M", "в %H:%M")).to_string() } else { ago(at) }
}

/// A part of a row, against the right edge of `area`.
fn slot(ui: &mut Ui, name: &str, area: Rect) -> Ui {
    ui.new_child(UiBuilder::new().id_salt(name).max_rect(area).layout(Layout::right_to_left(Align::Center)))
}

/// Two lines of text, together in the middle of the space `ui` has.
fn two_lines(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    let space = ui.available_rect_before_wrap();
    let area = Rect::from_center_size(space.center(), vec2(space.width(), 40.0));
    let ui = &mut ui.new_child(UiBuilder::new().max_rect(area).layout(Layout::top_down(Align::Min)));
    ui.spacing_mut().item_spacing.y = 2.0;
    content(ui);
}

/// What of a row lights up: its words and buttons, without the rails.
fn highlight(row: Rect) -> Rect {
    row.with_min_x(row.left() + TEXT_X - 16.0).shrink2(vec2(6.0, 6.0))
}

/// Names what moves about a profile, wherever its row stands.
fn place_id(profile: &str) -> egui::Id {
    egui::Id::unique(("place", profile))
}

/// The time since the last frame. The first frames take long, and nothing should jump over them.
fn step(ui: &Ui) -> f32 {
    ui.input(|input| input.stable_dt).min(0.034)
}

/// A light on a track, `head` points from its start, with a soft tail behind.
fn train(painter: &Painter, track: &[Pos2], head: f32, color: Color32, p: &Palette) {
    // Pale lines that all end at the light add up to a tail without seams.
    const LAYERS: usize = 14;
    for n in 1..=LAYERS {
        let part = motion::part(track, head - TAIL * n as f32 / LAYERS as f32, head);
        painter.add(Shape::line(part, Stroke::new(3.0, color.gamma_multiply(0.16))));
    }
    if let Some(at) = motion::part(track, head - 0.5, head).last().filter(|_| head < motion::length(track)) {
        painter.circle_filled(*at, 8.0, color.gamma_multiply(0.16));
        painter.circle_filled(*at, 5.0, color.gamma_multiply(0.3));
        let is_dark = p.board.r() < 128;
        painter.circle_filled(*at, 2.8, color.lerp_to_gamma(p.text, if is_dark { 0.7 } else { 0.2 }));
    }
}

/// Down the main line, round the bend, up to the track's number.
fn branch(x: f32, top: f32, y: f32, end: f32) -> Vec<Pos2> {
    let bend = (0..=10).map(|i| {
        let angle = FRAC_PI_2 * i as f32 / 10.0;
        pos2(x + TURN * (1.0 - angle.cos()), y - TURN * (1.0 - angle.sin()))
    });
    std::iter::once(pos2(x, top)).chain(bend).chain([pos2(end, y)]).collect()
}
