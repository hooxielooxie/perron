//! The limits of one profile or of all: history, pace and when there will be room again.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, channel};
use std::{fs, thread};

use chrono::{DateTime, Days, Local, TimeZone, Timelike};
use eframe::egui::{
    self, Align, Align2, Color32, CursorIcon, Layout, Mesh, Painter, Pos2, Rect, Response, RichText, Role, Sense, Shape,
    Stroke, StrokeKind, Ui, UiBuilder, WidgetInfo, pos2, vec2,
};

use super::sheet::sheet;
use super::theme::{Palette, hex, palette, plain, strong};
use super::widgets::{self, button, gauge, heading, segments};
use super::{App, ago, motion};
use crate::config::{perron_dir, write_json};
use crate::lang::tr;
use crate::limits::{self, DAY, GAP, HOUR, Level, Point, Told};
use crate::{claude, notify, t};

const WIDTH: f32 = 640.0;
const ROW: f32 = 58.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Span {
    Day,
    Week,
    Fortnight,
}

impl Span {
    fn length(self) -> i64 {
        match self {
            Self::Day => DAY,
            Self::Week => 7 * DAY,
            Self::Fortnight => 14 * DAY,
        }
    }
}

type Histories = HashMap<String, Vec<Point>>;

pub(super) struct Limits {
    /// The profile shown; `None` lists them all.
    profile: Option<String>,
    span: Span,
    histories: Histories,
    /// The histories on their way from the disk.
    loading: Option<Receiver<Histories>>,
}

impl App {
    /// `None` shows every profile.
    pub(super) fn open_limits(&mut self, profile: Option<&str>) {
        self.limits = Some(Limits {
            profile: profile.map(str::to_owned),
            span: Span::Day,
            histories: Histories::new(),
            loading: Some(self.load_histories()),
        });
    }

    fn load_histories(&self) -> Receiver<Histories> {
        let (tx, rx) = channel();
        let ctx = self.outbox.ctx.clone();
        let wanted: Vec<_> = self
            .config
            .profiles
            .iter()
            .filter_map(|p| Some((p.id.clone(), p.data_path(), self.now.statuses.get(&p.id)?.identity.org.clone()?)))
            .collect();
        thread::spawn(move || {
            let now = Local::now();
            let read = wanted.into_iter().map(|(id, dir, org)| (id, claude::usage_history(&dir, &org, now)));
            // Fails only when the sheet was closed meanwhile.
            let _ = tx.send(read.collect());
            ctx.request_repaint();
        });
        rx
    }

    pub(super) fn show_limits(&mut self, ctx: &egui::Context) {
        let Some(mut shown) = self.limits.take() else { return };
        if let Some(read) = shown.loading.as_ref().and_then(|loading| loading.try_recv().ok()) {
            if shown.histories.is_empty() {
                motion::forget(ctx, sweep_id());
            }
            shown.histories = read;
            shown.loading = None;
        }
        // The profile may have been removed while the sheet was open.
        shown.profile = shown.profile.filter(|id| self.config.get(id).is_some());
        let done = sheet(ctx, "limits", WIDTH, |ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            let should_close = self.limits_header(ui, &mut shown);
            match shown.profile.clone() {
                Some(id) => self.one_profile(ui, &mut shown, &id),
                None => self.every_profile(ui, &mut shown),
            }
            should_close
        });
        if !done.inner && !done.should_close {
            self.limits = Some(shown);
        }
    }

    /// The badges to switch by. Returns whether the sheet was closed.
    fn limits_header(&self, ui: &mut Ui, shown: &mut Limits) -> bool {
        let p = palette(ui);
        ui.horizontal(|ui| {
            heading(ui, tr("Limits", "Лимиты"));
            ui.add_space(8.0);
            ui.spacing_mut().item_spacing.x = 4.0;
            let before = shown.profile.clone();
            let all = tr("All", "Все");
            let words = ui.painter().layout_no_wrap(all.to_owned(), plain(13.0), p.text);
            let (rect, response) = ui.allocate_exact_size(vec2(words.size().x + 20.0, 28.0), Sense::click());
            tab(ui, rect, &response, all, before.is_none(), &p);
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, all, plain(13.0), p.text);
            if response.clicked() {
                shown.profile = None;
            }
            for profile in &self.config.profiles {
                let (rect, response) = ui.allocate_exact_size(vec2(32.0, 28.0), Sense::click());
                tab(ui, rect, &response, &profile.name, before.as_ref() == Some(&profile.id), &p);
                widgets::small_bullet(ui.painter(), rect.center(), &self.config.badge(profile), hex(&profile.color), &p);
                if response.on_hover_text(&profile.name).clicked() {
                    shown.profile = Some(profile.id.clone());
                }
            }
            if shown.profile != before {
                motion::forget(ui.ctx(), sweep_id());
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| button(ui, tr("Done", "Готово")).clicked()).inner
        })
        .inner
    }

    fn one_profile(&self, ui: &mut Ui, shown: &mut Limits, id: &str) {
        let p = palette(ui);
        let Some(profile) = self.config.get(id) else { return };
        let color = hex(&profile.color);
        let now = Local::now().timestamp_millis();
        let usage = self.now.statuses.get(id).and_then(|s| s.usage);
        ui.horizontal(|ui| {
            ui.add(egui::Label::new(RichText::new(&profile.name).font(strong(16.0))).truncate());
            if let Some(usage) = usage {
                let when = ago(usage.at);
                ui.label(RichText::new(t!("measured {when}", "измерено {when}")).small().color(p.dim));
            }
            if limits::most_room(&self.config, &self.now.statuses) == Some(id) {
                ui.label(RichText::new(tr("Most room now", "Больше всего запаса")).small().color(p.good));
            }
        });
        let outlook = usage.map(|u| u.outlook).unwrap_or_default();
        ui.columns(2, |ui| {
            big_number(&mut ui[0], tr("5 hours", "5 часов"), outlook.five_hours, now, &p);
            big_number(&mut ui[1], tr("Week", "Неделя"), outlook.week, now, &p);
        });

        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
        legend(ui.painter(), bar, color, &p);
        let slot = Rect::from_min_max(pos2(bar.right() - 300.0, bar.top()), bar.max);
        let spans = [
            (Span::Day, tr("24 hours", "24 часа")),
            (Span::Week, tr("7 days", "7 дней")),
            (Span::Fortnight, tr("14 days", "14 дней")),
        ];
        if segments(ui, slot, tr("Period", "Период"), &mut shown.span, &spans) {
            motion::forget(ui.ctx(), sweep_id());
        }

        let height = (ui.ctx().content_rect().height() - 330.0).clamp(130.0, 230.0);
        let (area, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let from = now - shown.span.length();
        let points = shown.histories.get(id).map_or(&[][..], Vec::as_slice);
        let points = &points[points.partition_point(|q| q.at < from)..];
        if points.is_empty() {
            let text = if shown.loading.is_some() {
                tr("Reading the measurements…", "Читаю измерения…")
            } else {
                tr("No measurements in this time. Claude makes them while its window is open.", "За это время измерений нет. Claude делает их, пока открыто его окно.")
            };
            ui.painter().text(area.center(), Align2::CENTER_CENTER, text, plain(13.0), p.dim);
            return;
        }
        chart(ui, area, &response, points, (from, now), shown.span, color, &p);
    }

    fn every_profile(&self, ui: &mut Ui, shown: &mut Limits) {
        let p = palette(ui);
        let now = Local::now().timestamp_millis();
        let mut order = limits::by_room(&self.config, &self.now.statuses);
        let best = limits::most_room(&self.config, &self.now.statuses);
        let rest: Vec<&str> = self.config.profiles.iter().map(|q| q.id.as_str()).filter(|id| !order.contains(id)).collect();
        order.extend(rest);
        let height = ui.ctx().content_rect().height() - 180.0;
        egui::ScrollArea::vertical().id_salt("limits").max_height(height).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for id in order {
                let (row, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
                let points = shown.histories.get(id).map_or(&[][..], Vec::as_slice);
                self.profile_row(ui, row, &response, id, points, best == Some(id), now, &p);
                if response.clicked() {
                    shown.profile = Some(id.to_owned());
                    motion::forget(ui.ctx(), sweep_id());
                }
            }
        });
        ui.label(RichText::new(tr("The small charts show the 5-hour limit over the last 24 hours", "На маленьких графиках пятичасовой лимит за последние сутки")).small().color(p.dim));
    }

    #[expect(clippy::too_many_arguments)]
    fn profile_row(&self, ui: &Ui, row: Rect, response: &Response, id: &str, points: &[Point], is_best: bool, now: i64, p: &Palette) {
        let Some(profile) = self.config.get(id) else { return };
        let usage = self.now.statuses.get(id).and_then(|s| s.usage);
        let color = hex(&profile.color);
        if response.hovered() || response.has_focus() {
            ui.painter().rect_filled(row, 8, p.hover);
        }
        widgets::focus_ring(ui, row, response, p);
        let middle = row.center().y;
        widgets::bullet(ui, pos2(row.left() + 26.0, middle), &self.config.badge(profile), color, self.is_running(id), p);

        let gauges = Rect::from_min_max(pos2(row.right() - 160.0, middle - 18.0), pos2(row.right() - 12.0, middle + 18.0));
        let spark = Rect::from_min_max(pos2(gauges.left() - 128.0, middle - 15.0), pos2(gauges.left() - 18.0, middle + 15.0));
        let known = [(tr("5 h", "5 ч"), usage.and_then(|u| u.five_hours)), (tr("week", "неделя"), usage.and_then(|u| u.week))];
        let mut said = Vec::new();
        for (n, (name, percent)) in known.into_iter().filter_map(|(name, percent)| Some((name, percent?))).enumerate() {
            let at = Rect::from_min_size(gauges.min + vec2(0.0, 18.0 * n as f32), vec2(gauges.width(), 18.0));
            gauge(ui, at, name, percent, p);
            said.push(format!("{name}: {percent}%"));
        }
        let from = now - DAY;
        let points = &points[points.partition_point(|q| q.at < from)..];
        if !points.is_empty() {
            let place = place_in(spark, (from, now));
            ui.painter().hline(spark.x_range(), spark.bottom(), Stroke::new(1.0, p.line));
            let painter = ui.painter().with_clip_rect(swept(ui.ctx(), spark));
            five_hours_area(&painter, points, &place, spark.bottom(), color, 1.2);
        }

        let left = row.left() + 56.0;
        let width = spark.left() - 16.0 - left;
        let name = widgets::clip(ui, &profile.name, strong(15.0), p.text, width);
        let (text, ink) = match usage {
            _ if is_best => (tr("Most room now", "Больше всего запаса").to_owned(), p.good),
            Some(usage) => (limits::brief(&usage.outlook, now), p.dim),
            None => (tr("Not measured lately", "Давно не измерялся").to_owned(), p.dim),
        };
        ui.painter().galley(pos2(left, middle - 20.0), name, p.text);
        let line = widgets::clip(ui, &text, plain(12.5), ink, width);
        ui.painter().galley(pos2(left, middle + 2.0), line, ink);
        let label = [vec![profile.name.clone()], said, vec![text]].concat().join(", ");
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
        response.clone().on_hover_cursor(CursorIcon::PointingHand);
    }

    /// Called with every new snapshot.
    pub(super) fn limits_changed(&mut self) {
        if let Some(mut shown) = self.limits.take() {
            shown.loading = Some(self.load_histories());
            self.limits = Some(shown);
        }
        let file = perron_dir().join("told-limits.json");
        let before = self.told_limits.take();
        let is_first = before.is_none();
        let saved = || fs::read(&file).ok().and_then(|bytes| serde_json::from_slice::<Told>(&bytes).ok());
        let before = before.or_else(saved).unwrap_or_default();
        let mut told = before.clone();
        let now = Local::now().timestamp_millis();
        let best = limits::most_room(&self.config, &self.now.statuses);
        for (workspace, (profile, status)) in limits::watched(&self.config, &self.now.statuses) {
            let outlook = status.usage.as_ref().map(|usage| (&usage.outlook, usage.at.timestamp_millis()));
            let news = told.update(&workspace, outlook, now);
            // What was so before Perron started is no news.
            if is_first || !self.config.notify_limits {
                continue;
            }
            let other = best.filter(|id| *id != profile.id).and_then(|id| self.config.get(id));
            for one in news {
                let (title, text) = limits::announce(one, &profile.name, outlook.map(|(o, _)| o), other.map(|q| q.name.as_str()), now);
                notify::show(&title, &text);
            }
        }
        if told != before {
            // Unsaved, it costs at most a repeated notification after a restart.
            let _ = write_json(&file, &told);
        }
        self.told_limits = Some(told);
    }
}

fn tab(ui: &Ui, rect: Rect, response: &Response, name: &str, is_chosen: bool, p: &Palette) {
    response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, is_chosen, name));
    if is_chosen {
        ui.painter().rect_filled(rect, 7, p.raised);
    } else if response.hovered() {
        ui.painter().rect_filled(rect, 7, p.hover);
    }
    widgets::focus_ring(ui, rect, response, p);
}

/// How much of a limit is used, large, with what to expect under it.
fn big_number(ui: &mut Ui, name: &str, level: Option<Level>, now: i64, p: &Palette) {
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.label(RichText::new(name).small().color(p.dim));
    let used = level.and_then(|l| l.used);
    let number = match (level, used) {
        (_, Some(used)) => format!("{used:.0}%"),
        // The period is over, and nothing was measured since.
        (Some(_), None) => "0%".to_owned(),
        (None, None) => "—".to_owned(),
    };
    let ink = if used.is_some_and(|used| used >= 80.0) { p.alert } else { p.text };
    ui.label(RichText::new(number).font(strong(34.0)).color(ink));
    let sentence = level.map(|level| limits::sentence(&level, now)).filter(|text| !text.is_empty());
    let sentence = sentence.unwrap_or_else(|| match level {
        Some(_) => tr("When it frees up isn’t known yet", "Когда освободится, пока неизвестно").into(),
        None => tr("Not measured lately", "Давно не измерялся").into(),
    });
    // Two lines always, so that the chart doesn't jump from one profile to another.
    let (space, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    let ui = &mut ui.new_child(UiBuilder::new().max_rect(space).layout(Layout::top_down(Align::Min)));
    ui.label(RichText::new(sentence).size(13.0).color(p.dim));
}

fn legend(painter: &Painter, bar: Rect, color: Color32, p: &Palette) {
    let mut x = bar.left();
    let middle = bar.center().y;
    for (name, is_area) in [(tr("5 hours", "5 часов"), true), (tr("Week", "Неделя"), false)] {
        if is_area {
            let mark = Rect::from_center_size(pos2(x + 7.0, middle), vec2(14.0, 10.0));
            painter.rect(mark, 2, color.gamma_multiply(0.28), Stroke::new(1.5, color), StrokeKind::Inside);
        } else {
            painter.hline(x..=x + 14.0, middle, Stroke::new(1.5, p.text));
        }
        let words = painter.text(pos2(x + 20.0, middle), Align2::LEFT_CENTER, name, plain(12.5), p.dim);
        x = words.right() + 18.0;
    }
}

fn sweep_id() -> egui::Id {
    egui::Id::unique("limits sweep")
}

/// The part of a chart that is already drawn: it comes in from the left.
fn swept(ctx: &egui::Context, area: Rect) -> Rect {
    let come = motion::appear(ctx, sweep_id(), 0.26);
    let mut part = area.expand(4.0);
    part.set_width(part.width() * come);
    part
}

/// Where a moment and a percentage lie in a chart.
fn place_in(area: Rect, (from, to): (i64, i64)) -> impl Fn(i64, f32) -> Pos2 {
    move |at, percent| {
        let along = (at - from) as f32 / (to - from) as f32;
        pos2(area.left() + along * area.width(), area.bottom() - area.height() * percent / 100.0)
    }
}

/// The measured stretches: a hole between measurements parts them.
fn stretches(points: &[Point], value: fn(&Point) -> Option<f32>) -> Vec<Vec<(i64, f32)>> {
    let mut all: Vec<Vec<(i64, f32)>> = Vec::new();
    for (at, percent) in points.iter().filter_map(|q| Some((q.at, value(q)?))) {
        match all.last_mut() {
            Some(last) if last.last().is_some_and(|(before, _)| at - before <= GAP) => last.push((at, percent)),
            _ => all.push(vec![(at, percent)]),
        }
    }
    all
}

fn line(painter: &Painter, dots: Vec<Pos2>, stroke: Stroke) {
    match dots[..] {
        // One measurement between two holes.
        [only] => painter.circle_filled(only, stroke.width, stroke.color),
        _ => painter.add(Shape::line(dots, stroke)),
    };
}

fn five_hours_area(painter: &Painter, points: &[Point], place: &impl Fn(i64, f32) -> Pos2, bottom: f32, color: Color32, width: f32) {
    for part in stretches(points, |q| q.five_hours) {
        let dots: Vec<Pos2> = part.iter().map(|(at, percent)| place(*at, *percent)).collect();
        let mut fill = Mesh::default();
        for dot in &dots {
            fill.colored_vertex(*dot, color.gamma_multiply(0.28));
            fill.colored_vertex(pos2(dot.x, bottom), color.gamma_multiply(0.28));
        }
        for i in 0..dots.len().saturating_sub(1) as u32 {
            fill.add_triangle(2 * i, 2 * i + 1, 2 * i + 2);
            fill.add_triangle(2 * i + 1, 2 * i + 2, 2 * i + 3);
        }
        painter.add(fill);
        line(painter, dots, Stroke::new(width, color));
    }
}

#[expect(clippy::too_many_arguments)]
fn chart(ui: &Ui, area: Rect, response: &Response, points: &[Point], time: (i64, i64), span: Span, color: Color32, p: &Palette) {
    let plot = Rect::from_min_max(area.min + vec2(40.0, 10.0), area.max - vec2(8.0, 22.0));
    let place = place_in(plot, time);
    let painter = ui.painter();
    for percent in [0.0, 50.0, 100.0_f32] {
        let y = place(time.0, percent).y;
        painter.text(pos2(plot.left() - 8.0, y), Align2::RIGHT_CENTER, format!("{percent}%"), plain(11.5), p.dim);
        if percent < 100.0 {
            painter.hline(plot.x_range(), y, Stroke::new(1.0, p.line));
        } else {
            let ends = [pos2(plot.left(), y), pos2(plot.right(), y)];
            painter.extend(Shape::dashed_line(&ends, Stroke::new(1.0, p.alert), 4.0, 4.0));
        }
    }
    for (at, name) in marks(time, span) {
        let x = place(at, 0.0).x;
        if at > time.0 {
            painter.vline(x, plot.y_range(), Stroke::new(1.0, p.line));
        }
        let words = painter.layout_no_wrap(name, plain(11.5), p.dim);
        // Hours stand under their mark, days in the middle of the day.
        let middle = if span == Span::Day { x } else { x + plot.width() * DAY as f32 / span.length() as f32 / 2.0 };
        let left = middle - words.size().x / 2.0;
        if left >= plot.left() - 12.0 && left + words.size().x <= area.right() {
            painter.galley(pos2(left, plot.bottom() + 6.0), words, p.dim);
        }
    }

    let drawn = painter.with_clip_rect(swept(ui.ctx(), plot).intersect(painter.clip_rect()));
    five_hours_area(&drawn, points, &place, plot.bottom(), color, 1.5);
    for part in stretches(points, |q| q.week) {
        line(&drawn, part.iter().map(|(at, percent)| place(*at, *percent)).collect(), Stroke::new(1.5, p.text));
    }

    let highest = points.iter().filter_map(|q| q.five_hours).fold(0.0, f32::max);
    let about = t!("Chart of the limits; the highest 5-hour level is {highest:.0}%", "График лимитов; высший уровень за 5 часов {highest:.0}%");
    response.widget_info(|| WidgetInfo::labeled(Role::Image, true, &about));
    if let Some(pointer) = response.hover_pos().filter(|at| plot.x_range().contains(at.x)) {
        crosshair(painter, plot, points, &place, pointer, color, p);
    }
}

/// Names the measurement nearest to the pointer.
fn crosshair(painter: &Painter, plot: Rect, points: &[Point], place: &impl Fn(i64, f32) -> Pos2, pointer: Pos2, color: Color32, p: &Palette) {
    let distance = |q: &Point| (place(q.at, 0.0).x - pointer.x).abs();
    let Some(near) = points.iter().min_by(|a, b| distance(a).total_cmp(&distance(b))).filter(|q| distance(q) < 12.0) else { return };
    let x = place(near.at, 0.0).x;
    painter.vline(x, plot.y_range(), Stroke::new(1.0, p.dim));
    let mut said = vec![moment(near.at).format(tr("%b %-d, %H:%M", "%d.%m, %H:%M")).to_string()];
    for (value, ink, name) in [(near.five_hours, color, tr("5 h", "5 ч")), (near.week, p.text, tr("week", "неделя"))] {
        if let Some(value) = value {
            painter.circle(place(near.at, value), 4.0, ink, Stroke::new(1.5, p.panel));
            said.push(format!("{name} {value:.0}%"));
        }
    }
    let words = painter.layout_no_wrap(said.join("   "), plain(12.5), p.text);
    let size = words.size() + vec2(18.0, 10.0);
    // Beside the line, on the side with more space.
    let left = if x + 10.0 + size.x > plot.right() { x - 10.0 - size.x } else { x + 10.0 };
    let label = Rect::from_min_size(pos2(left, plot.top() + 6.0), size);
    painter.rect(label, 7, p.raised, Stroke::new(1.0, p.rail), StrokeKind::Inside);
    painter.galley(label.min + vec2(9.0, 5.0), words, p.text);
}

fn moment(at: i64) -> DateTime<Local> {
    Local.timestamp_millis_opt(at).single().unwrap_or_default()
}

/// Every fourth hour of a day, or every midnight, with what to write there.
fn marks((from, to): (i64, i64), span: Span) -> Vec<(i64, String)> {
    if span == Span::Day {
        let first = from - from.rem_euclid(HOUR) + HOUR;
        let hours = (first..to).step_by(HOUR as usize).map(|at| (at, moment(at)));
        return hours.filter(|(_, at)| at.hour() % 4 == 0).map(|(at, time)| (at, time.format("%H:%M").to_string())).collect();
    }
    let first = moment(from).date_naive();
    (0..=span.length() / DAY)
        .filter_map(|n| {
            let day = first.checked_add_days(Days::new(n as u64))?;
            let at = Local.from_local_datetime(&day.and_hms_opt(0, 0, 0)?).earliest()?.timestamp_millis();
            let name = if span == Span::Week { tr("%b %-d", "%d.%m") } else { "%-d" };
            (at <= to).then(|| (at, day.format(name).to_string()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hole_parts_the_line() {
        let at = |minutes: i64| Point { at: minutes * 60_000, five_hours: Some(1.0), ..Point::default() };
        let parts = stretches(&[at(0), at(15), at(120), at(135)], |q| q.five_hours);
        assert_eq!(parts.iter().map(Vec::len).collect::<Vec<_>>(), [2, 2]);
        assert!(stretches(&[at(0)], |q| q.week).is_empty());
    }
}
