//! The question Perron asks when an answer from the browser could belong to more than one window.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, channel};
use std::{io, thread};

use chrono::{DateTime, Local};
use eframe::egui::{self, Color32, CornerRadius, RichText, Sense, Stroke, StrokeKind, Ui, ViewportCommand, pos2, vec2};

use super::theme::{self, Palette, hex, icon, palette, plain, strong};
use super::widgets::{bullet, button, clickable, clip, focus_ring, icons};
use crate::claude::{self, Identity};
use crate::config::{Config, Profile, State};
use crate::links::{self, Facts, Kind, Link, Why};
use crate::lang::tr;
use crate::workspaces::Names;
use crate::{no_window, t, win};

/// The height of one answer; the window is made as tall as its answers need.
pub const ROW: f32 = 64.0;

pub struct Chooser {
    link: Link,
    config: Config,
    /// The profiles to pick from, the likeliest first.
    offered: Vec<(Profile, Facts)>,
    /// The profile whose "Sign in" was pressed in Perron, and when.
    pressed: Option<(String, DateTime<Local>)>,
    /// The profile whose window was in front last.
    in_front: Option<String>,
    names: Names,
    error: Option<String>,
    /// The profile that is getting the answer. Windows can hold that back for as long as it updates Claude.
    under_way: Option<(Profile, Receiver<io::Result<()>>)>,
    /// The profile that got the answer, for the one who opened this window.
    picked: Rc<Cell<Option<Profile>>>,
    #[cfg(debug_assertions)]
    script: Option<super::script::Script>,
}

/// Asks the question with plain messages of the system, one for each profile, where Perron's own
/// window can't open.
pub fn ask_without_window(link: &Link, config: &Config, offered: &[String]) {
    let names = Names::load();
    for profile in offered.iter().filter_map(|id| config.get_any(id)) {
        let workspace = claude::read_identity(&profile.data_path()).org;
        let name = &profile.name;
        let who = match names.get(workspace.as_deref()) {
            Some(workspace) => t!("“{name}” ({workspace})", "«{name}» ({workspace})"),
            None => t!("“{name}”", "«{name}»"),
        };
        let question = t!(
            "The browser has brought an answer for Claude, and Perron can’t tell which window it is for. Its own window can’t open here, so it asks this way.\n\nIs the answer for {who}?\n\nNo asks about the next profile, Cancel gives the answer to none.",
            "Браузер прислал ответ для Claude, и неясно, какому окну он предназначен. Своё окно Perron сейчас открыть не может, поэтому спрашивает так.\n\nЭтот ответ для {who}?\n\n«Нет» спросит о следующем профиле, «Отмена» не отдаст ответ никому."
        );
        match no_window::yes_or_no(&question) {
            Some(true) => {
                match links::deliver(link, profile, &Why::ChosenByHand) {
                    Ok(()) => claude::tend(profile),
                    Err(e) => no_window::tell(rfd::MessageLevel::Error, &t!("Could not do it: {e}", "Не получилось: {e}")),
                }
                return;
            }
            Some(false) => {}
            None => break,
        }
    }
    note_none(link);
}

fn note_none(link: &Link) {
    let link = link.redacted();
    links::journal(&t!("given to none  {link}", "никому не отдано  {link}"));
}

impl Chooser {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        link: Link,
        config: Config,
        offered: &[String],
        picked: Rc<Cell<Option<Profile>>>,
    ) -> Self {
        theme::apply(&cc.egui_ctx, config.theme);
        let p = if cc.egui_ctx.global_style().visuals.dark_mode { theme::DARK } else { theme::LIGHT };
        theme::title_bar(win::handle_of(cc), &p);
        let state = State::load();
        let method = if let Kind::SignIn(method) = link.kind { Some(method) } else { None };
        let offered = offered
            .iter()
            .filter_map(|id| config.get_any(id))
            .map(|profile| (profile.clone(), links::facts_for(profile, &state, method)))
            .collect();
        Self {
            in_front: claude::last_used(&config),
            link,
            config,
            offered,
            pressed: state.intent,
            picked,
            names: Names::load(),
            error: None,
            under_way: None,
            #[cfg(debug_assertions)]
            script: super::script::Script::load(&cc.egui_ctx),
        }
    }

    /// Why the answer may be for this window; `None` when nothing speaks for it.
    fn reason(&self, facts: &Facts, who: &Identity) -> Option<String> {
        if self.link.kind == Kind::Service {
            let is_in_front = self.in_front.as_ref() == Some(&facts.id);
            let note = if is_in_front { tr("You used this window last", "В этом окне вы работали последним") } else { tr("Open", "Окно открыто") };
            return facts.is_open.then(|| note.into());
        }
        let now = Local::now();
        let minutes = |at: DateTime<Local>| (now - at).num_minutes().max(0);
        if let Some(start) = facts.start.as_ref().filter(|start| facts.waits(start.method, now)) {
            return Some(match minutes(start.at) {
                0 => tr("Started signing in less than a minute ago", "Вход начат меньше минуты назад").into(),
                minutes => t!("Started signing in {minutes} min ago", "Вход начат {minutes} мин назад"),
            });
        }
        if let Some((_, at)) = self.pressed.as_ref().filter(|_| links::pressed(self.pressed.as_ref(), now) == Some(&facts.id)) {
            return Some(match minutes(*at) {
                0 => tr("“Sign in” was pressed less than a minute ago", "Кнопка «Войти» нажата меньше минуты назад").into(),
                minutes => t!("“Sign in” was pressed {minutes} min ago", "Кнопка «Войти» нажата {minutes} мин назад"),
            });
        }
        facts.could_ask.then(|| match who.account {
            None => tr("Open, and nobody is signed in", "Окно открыто, вход не выполнен").into(),
            Some(_) => tr("Open, and may be asking for a new sign-in", "Окно открыто и может просить войти заново").into(),
        })
    }

    /// Draws one answer; true when it was picked.
    fn row(&self, ui: &mut Ui, (profile, facts): &(Profile, Facts), corners: CornerRadius, p: &Palette) -> bool {
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
        let response = clickable(response, &profile.name);
        if response.hovered() {
            ui.painter().rect_filled(rect, corners, p.hover);
        }
        focus_ring(ui, rect.shrink(3.0), &response, p);
        let identity = claude::read_identity(&profile.data_path());
        let reason = self.reason(facts, &identity);
        let middle = rect.center().y;
        bullet(ui, pos2(rect.left() + 32.0, middle), &self.config.badge(profile), hex(&profile.color), reason.is_some(), p);
        let painter = ui.painter();
        let x = rect.left() + 62.0;
        let name = painter.text(pos2(x, middle - 10.0), egui::Align2::LEFT_CENTER, &profile.name, strong(15.0), p.text);
        if let Some(workspace) = self.names.get(identity.org.as_deref()) {
            let at = pos2(name.right() + 8.0, name.center().y);
            let workspace = clip(ui, workspace, plain(13.0), p.dim, rect.right() - 40.0 - at.x);
            painter.galley(at - vec2(0.0, workspace.size().y / 2.0), workspace, p.dim);
        }
        let note = reason.unwrap_or_else(|| match self.link.kind {
            Kind::Service => tr("Window closed", "Окно закрыто").into(),
            // Claude writes nothing about a sign-in by email, so there may be one all the same.
            _ => tr("No sign-in seen here", "Вход не замечен").into(),
        });
        painter.text(pos2(x, middle + 10.0), egui::Align2::LEFT_CENTER, note, plain(12.5), p.dim);
        let arrow = pos2(rect.right() - 22.0, middle);
        painter.text(arrow, egui::Align2::CENTER_CENTER, icons::UNFOLD, icon(12.0), p.dim);
        response.clicked()
    }
}

impl eframe::App for Chooser {
    #[cfg(debug_assertions)]
    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        if let Some(script) = &mut self.script {
            script.play(ctx, input, true);
        }
    }

    #[cfg(debug_assertions)]
    fn output_hook(&mut self, _: &egui::Context, output: &mut egui::FullOutput) {
        if let Some(script) = &mut self.script {
            script.see(output);
        }
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let p = palette(ui);
        let mut chosen = None;
        let margin = egui::Margin { left: 20, right: 20, top: 8, bottom: 20 };
        egui::CentralPanel::default().frame(egui::Frame::new().fill(p.board).inner_margin(margin)).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            let (question, why) = match self.link.kind {
                Kind::Service => (
                    tr("Which Claude is this answer for?", "Какому Claude этот ответ?"),
                    tr(
                        "Another service has answered Claude, such as a connector. Pick the window you connected it in.",
                        "Другой сервис, например коннектор, прислал ответ для Claude. Выберите окно, в котором вы его подключали.",
                    ),
                ),
                _ => (
                    tr("Which Claude is signing in?", "В какой Claude вы входите?"),
                    tr(
                        "Perron can’t tell which window this answer is for. Pick the one you were signing in to.",
                        "Неясно, какому окну предназначен этот ответ. Выберите то, в которое вы входили.",
                    ),
                ),
            };
            ui.label(RichText::new(question).font(strong(20.0)));
            ui.label(RichText::new(why).color(p.dim));
            ui.add_space(12.0);

            let size = vec2(ui.available_width(), ROW * self.offered.len() as f32);
            let panel = egui::Rect::from_min_size(ui.cursor().min, size);
            ui.painter().rect_filled(panel, 12, p.panel);
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (i, one) in self.offered.iter().enumerate() {
                    let top = if i == 0 { 12 } else { 0 };
                    let bottom = if i + 1 == self.offered.len() { 12 } else { 0 };
                    let corners = CornerRadius { nw: top, ne: top, sw: bottom, se: bottom };
                    if self.row(ui, one, corners, &p) {
                        chosen = Some(one.0.clone());
                    }
                    if i > 0 {
                        let y = panel.top() + ROW * i as f32;
                        ui.painter().hline(panel.left() + 62.0..=panel.right() - 1.0, y, Stroke::new(1.0, p.line));
                    }
                }
            });
            ui.painter().rect_stroke(panel, 12, Stroke::new(1.0, p.line), StrokeKind::Inside);
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if self.under_way.is_some() {
                    ui.label(RichText::new(tr("Opening Claude…", "Claude открывается…")).small().color(p.dim));
                    return;
                }
                if button(ui, tr("Give it to none", "Не отдавать никому")).clicked() {
                    note_none(&self.link);
                    ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                }
                if let Some(error) = &self.error {
                    ui.add(egui::Label::new(RichText::new(error).small().color(p.alert)).truncate());
                }
            });
        });
        if let Some(profile) = chosen.filter(|_| self.under_way.is_none()) {
            let (tx, rx) = channel();
            let (link, to, ctx) = (self.link.clone(), profile.clone(), ui.ctx().clone());
            thread::spawn(move || {
                let _ = tx.send(links::deliver(&link, &to, &Why::ChosenByHand));
                ctx.request_repaint();
            });
            self.under_way = Some((profile, rx));
        }
        if let Some(done) = self.under_way.as_ref().and_then(|(_, done)| done.try_recv().ok()) {
            let profile = self.under_way.take().map(|(profile, _)| profile);
            match done {
                Ok(()) => {
                    self.picked.set(profile);
                    ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                }
                Err(e) => self.error = Some(t!("Could not do it: {e}", "Не получилось: {e}")),
            }
        }
    }

    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        Color32::TRANSPARENT.to_normalized_gamma_f32()
    }
}
