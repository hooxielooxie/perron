//! The plans' limits over time: what was used, how fast, and when a limit will be reached.
//!
//! The app notes only percentages, and stops doing even that when nobody has looked at its tray menu
//! for a while. So Perron keeps notes of its own beside them, from the mod and from sessions that a
//! limit has stopped; those also say when a window ends. Where nothing says it, the end is inferred
//! from the percentages, and left out if they don't tell.
//!
//! A window here is the time that a limit counts, five hours or a week, and not one on the screen.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;

use chrono::{DateTime, Datelike, Days, Local, TimeZone, Timelike};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::claude::Status;
use crate::config::{Config, Profile, perron_dir};
use crate::lang::tr;
use crate::t;

const MINUTE: i64 = 60_000;
pub const HOUR: i64 = 60 * MINUTE;
pub const DAY: i64 = 24 * HOUR;
/// Notes further apart than this have a hole between them: Claude was closed.
pub const GAP: i64 = 45 * MINUTE;

/// Perron's own notes about a workspace are cut to half when they grow beyond this many bytes.
const NOTES: u64 = 128 * 1024;

/// One measurement, in percent of each limit, and when each window ends if that was said.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Point {
    #[serde(rename = "t")]
    pub at: i64,
    #[serde(rename = "fh", default, skip_serializing_if = "Option::is_none")]
    pub five_hours: Option<f32>,
    #[serde(rename = "sd", default, skip_serializing_if = "Option::is_none")]
    pub week: Option<f32>,
    #[serde(rename = "fhEnds", default, skip_serializing_if = "Option::is_none")]
    pub five_hours_end: Option<i64>,
    #[serde(rename = "sdEnds", default, skip_serializing_if = "Option::is_none")]
    pub week_end: Option<i64>,
}

#[derive(Deserialize)]
struct UsageFile {
    samples: Vec<Value>,
}
#[derive(Deserialize)]
struct Sample {
    t: i64,
    org: String,
    u: Measured,
}
#[derive(Deserialize)]
struct Measured {
    fh: Option<f32>,
    sd: Option<f32>,
}

/// The measurements of one workspace up to `now`, oldest first. The computer's clock may have
/// been set back in between, so neither the order nor the dates are taken on trust.
pub fn history(bytes: &[u8], org: &str, now: i64) -> Vec<Point> {
    let Ok(file) = serde_json::from_slice::<UsageFile>(bytes) else { return Vec::new() };
    let percent = |v: Option<f32>| v.map(|v| v.clamp(0.0, 100.0));
    let mut points: Vec<Point> = file
        .samples
        .into_iter()
        // One that looks different doesn't hide the others.
        .filter_map(|sample| serde_json::from_value::<Sample>(sample).ok())
        .filter(|s| s.org == org && s.t <= now + 5 * MINUTE)
        .map(|s| Point { at: s.t, five_hours: percent(s.u.fh), week: percent(s.u.sd), ..Point::default() })
        .filter(|p| p.five_hours.is_some() || p.week.is_some())
        .collect();
    points.sort_by_key(|p| p.at);
    points.dedup_by_key(|p| p.at);
    points
}

/// The measurements of both sources, oldest first.
pub fn merged(mut points: Vec<Point>, noted: Vec<Point>, now: i64) -> Vec<Point> {
    points.extend(noted.into_iter().filter(|p| p.at <= now + 5 * MINUTE));
    points.sort_by_key(|p| p.at);
    points
}

/// Where Perron's own notes about a workspace are, a line of JSON for each measurement.
fn notes_file(org: &str) -> Option<PathBuf> {
    // The name comes from other programs' files and must not lead anywhere else.
    let is_id = !org.is_empty() && org.len() <= 64 && org.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    is_id.then(|| perron_dir().join("limits").join(format!("{org}.jsonl")))
}

fn read_notes(text: &str) -> Vec<Point> {
    // A line that a crash has cut short doesn't hide the others.
    text.lines().filter_map(|line| serde_json::from_str(line).ok()).collect()
}

/// What Perron itself has noted about a workspace.
pub fn noted(org: &str) -> Vec<Point> {
    let text = notes_file(org).and_then(|file| fs::read_to_string(file).ok());
    read_notes(&text.unwrap_or_default())
}

/// Adds a measurement to the notes, unless it is there already.
pub fn note(org: &str, point: Point) -> io::Result<()> {
    let file = notes_file(org).ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(file.parent().expect("a file in Perron's folder"))?;
    let mut text = fs::read_to_string(&file).unwrap_or_default();
    if read_notes(&text).contains(&point) {
        return Ok(());
    }
    if text.len() as u64 > NOTES {
        let half = text.len() - NOTES as usize / 2;
        let from = text.bytes().skip(half).position(|b| b == b'\n').map_or(text.len(), |at| half + at + 1);
        text.drain(..from);
        let short = file.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&short, &text).and_then(|()| fs::rename(&short, &file)).inspect_err(|_| drop(fs::remove_file(&short)))?;
    }
    // Several sessions may write at once; a short line appended in one piece stays whole.
    let line = serde_json::to_string(&point)? + "\n";
    fs::OpenOptions::new().create(true).append(true).open(file)?.write_all(line.as_bytes())
}

/// The measurement in a transcript's line that says a limit has stopped the session.
pub fn refusal(entry: &Value) -> Option<Point> {
    let quota = &entry["quotaLimits"];
    if quota["status"] != "rejected" {
        return None;
    }
    let at = DateTime::parse_from_rfc3339(entry["timestamp"].as_str()?).ok()?.timestamp_millis();
    let (full, end) = (Some(100.0), quota["resetsAt"].as_i64().map(|seconds| seconds * 1000));
    match quota["rateLimitType"].as_str()? {
        "five_hour" => Some(Point { at, five_hours: full, five_hours_end: end, ..Point::default() }),
        "seven_day" => Some(Point { at, week: full, week_end: end, ..Point::default() }),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Limit {
    FiveHours,
    Week,
}

impl Limit {
    fn length(self) -> i64 {
        match self {
            Self::FiveHours => 5 * HOUR,
            Self::Week => 7 * DAY,
        }
    }

    /// The widest guess at a window's end that is still worth telling.
    fn tolerance(self) -> i64 {
        match self {
            Self::FiveHours => HOUR,
            Self::Week => DAY,
        }
    }
}

/// When a window ends: somewhere between two moments.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reset {
    pub earliest: i64,
    pub latest: i64,
}

impl Reset {
    pub fn about(self) -> i64 {
        self.earliest + (self.latest - self.earliest) / 2
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Forecast {
    Unknown,
    Reached,
    /// At this pace the limit is reached at this moment.
    FullAt(i64),
    /// At this pace the window ends first.
    Lasts,
}

/// How one limit stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Level {
    /// Percent used; `None` once the measured window is over.
    pub used: Option<f32>,
    /// The first measurement of the current window.
    pub since: i64,
    pub resets: Option<Reset>,
    /// Percent an hour: over the last two hours of use, or over the whole week.
    pub pace: Option<f32>,
    pub forecast: Forecast,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Outlook {
    pub five_hours: Option<Level>,
    pub week: Option<Level>,
}

impl Outlook {
    pub fn of(points: &[Point], now: i64) -> Self {
        let series = |value: fn(&Point) -> Option<f32>| -> Vec<(i64, f32)> {
            points.iter().filter_map(|p| Some((p.at, value(p)?))).collect()
        };
        let end = |value: fn(&Point) -> Option<i64>| points.iter().rev().find_map(|p| Some((p.at, value(p)?)));
        Self {
            five_hours: level(&series(|p| p.five_hours), end(|p| p.five_hours_end), Limit::FiveHours, now),
            week: level(&series(|p| p.week), end(|p| p.week_end), Limit::Week, now),
        }
    }

    pub fn get(&self, limit: Limit) -> Option<&Level> {
        match limit {
            Limit::FiveHours => self.five_hours.as_ref(),
            Limit::Week => self.week.as_ref(),
        }
    }

    /// Percent left before the nearer limit. A window that is over leaves all of it.
    fn room(&self) -> f32 {
        let left = |level: Option<Level>| 100.0 - level.and_then(|l| l.used).unwrap_or(0.0);
        left(self.five_hours).min(left(self.week))
    }
}

/// Whether the second of two measurements belongs to a newer window than the first. A point or
/// two less can be rounding.
fn is_drop(before: f32, after: f32) -> bool {
    after <= before - 5.0 || (after < 0.5 && before >= 1.0)
}

/// `said` is the last end of a window that was told, and when.
fn level(values: &[(i64, f32)], said: Option<(i64, i64)>, limit: Limit, now: i64) -> Option<Level> {
    let &(last_at, last) = values.last()?;
    let length = limit.length();
    let mut since = values[0].0;
    // Between which moments the current window began, once that was seen.
    let mut start: Option<(i64, i64)> = None;
    for pair in values.windows(2) {
        let ((t0, v0), (t1, v1)) = (pair[0], pair[1]);
        let is_past_end = t1 - t0 >= length || start.is_some_and(|(_, latest)| t1 >= latest + length);
        if is_drop(v0, v1) || (is_past_end && t1 - t0 > GAP) {
            since = t1;
            // A limit freed before its time says nothing about when the new window began.
            let old_end = start.map(|(earliest, _)| earliest + length).filter(|end| *end <= t1);
            let began = (t0.max(t1 - length).max(old_end.unwrap_or(t0)), t1);
            // The five hours don't run before the first use.
            let is_unused = limit == Limit::FiveHours && v1 < 0.5;
            start = (!is_unused).then_some(began);
        } else if is_past_end {
            // Nothing happened where the end was expected, so the guess was wrong.
            start = None;
        } else if limit == Limit::FiveHours && v0 < 0.5 && v1 >= 0.5 {
            since = t1;
            start = Some((t0, t1));
        }
    }
    let end = said.filter(|(at, _)| *at >= since).map(|(_, end)| end);
    // What was measured after that end belongs to the next window, however alike the figures are.
    if let Some((next, _)) = end.and_then(|end| values.iter().find(|(at, _)| *at >= end)) {
        since = *next;
        start = None;
    }
    let end = end.filter(|end| last_at < *end);
    let is_over = match end {
        Some(end) => now >= end,
        None => now - last_at >= length || start.is_some_and(|(_, latest)| now >= latest + length),
    };
    if is_over {
        return Some(Level { used: None, since, resets: None, pace: None, forecast: Forecast::Unknown });
    }
    let guess = start
        .filter(|(earliest, latest)| latest - earliest <= limit.tolerance())
        .map(|(earliest, latest)| Reset { earliest: earliest + length, latest: latest + length });
    let resets = end.map(|end| Reset { earliest: end, latest: end }).or(guess);
    let pace = match limit {
        Limit::FiveHours => recent_pace(values, now),
        Limit::Week => week_pace(values, since, resets, now),
    };
    let forecast = match pace {
        _ if last >= 99.5 => Forecast::Reached,
        None => Forecast::Unknown,
        Some(pace) => {
            let full_at = last_at + ((100.0 - last) / pace * HOUR as f32) as i64;
            let ends_by = resets.map_or(since + length, Reset::about);
            if full_at < ends_by { Forecast::FullAt(full_at) } else { Forecast::Lasts }
        }
    };
    Some(Level { used: Some(last), since, resets, pace, forecast })
}

/// The pace of the last two hours without a hole or a reset, if Claude is being used now.
fn recent_pace(values: &[(i64, f32)], now: i64) -> Option<f32> {
    let &(last_at, last) = values.last()?;
    if now - last_at > GAP {
        return None;
    }
    let mut first = values.len() - 1;
    let mut last_use = None;
    let mut i = first;
    while i > 0 {
        let ((t0, v0), (t1, v1)) = (values[i - 1], values[i]);
        if t1 - t0 > GAP || is_drop(v0, v1) || last_at - t0 > 2 * HOUR {
            break;
        }
        i -= 1;
        if v1 > v0 {
            // Idle time before the first use doesn't slow the pace.
            first = i;
            last_use.get_or_insert(t1);
        }
    }
    let (first_at, before) = values[first];
    let (hours, rise) = ((last_at - first_at) as f32 / HOUR as f32, last - before);
    let is_in_use = last_use.is_some_and(|at| last_at - at <= GAP);
    (is_in_use && hours >= 0.4 && rise >= 2.0).then_some(rise / hours)
}

/// The pace of the week so far, nights and days off included: days ahead have those too.
fn week_pace(values: &[(i64, f32)], since: i64, resets: Option<Reset>, now: i64) -> Option<f32> {
    let &(last_at, last) = values.last()?;
    let (start, before) = match resets {
        Some(reset) => (reset.about() - Limit::Week.length(), 0.0),
        None => *values.iter().find(|(at, _)| *at >= since)?,
    };
    let rise = last - before;
    let is_enough = last_at - start >= DAY && now - last_at <= DAY / 2 && rise >= 2.0;
    is_enough.then(|| rise / ((last_at - start) as f32 / HOUR as f32))
}

/// The profiles whose limits are known, the one with the most room first.
pub fn by_room<'a>(config: &'a Config, statuses: &HashMap<String, Status>) -> Vec<&'a str> {
    let mut known: Vec<(&str, f32)> = config
        .profiles
        .iter()
        .filter_map(|p| {
            Some((p.id.as_str(), statuses.get(&p.id)?.usage?.outlook.room()))
        })
        .collect();
    known.sort_by(|(_, a), (_, b)| b.total_cmp(a));
    known.into_iter().map(|(id, _)| id).collect()
}

/// The profile to go to now. Nothing to say about a single one, nor when every one is used up.
pub fn most_room<'a>(config: &'a Config, statuses: &HashMap<String, Status>) -> Option<&'a str> {
    let known = by_room(config, statuses);
    let best = *known.first().filter(|_| known.len() > 1)?;
    let room = statuses.get(best)?.usage?.outlook.room();
    (room > 5.0).then_some(best)
}

// The same in words, for the window and the notifications.

fn local(at: i64) -> DateTime<Local> {
    Local.timestamp_millis_opt(at).single().unwrap_or_default()
}

fn day_name(at: DateTime<Local>) -> &'static str {
    let days = [
        ("on Monday", "в понедельник"),
        ("on Tuesday", "во вторник"),
        ("on Wednesday", "в среду"),
        ("on Thursday", "в четверг"),
        ("on Friday", "в пятницу"),
        ("on Saturday", "в субботу"),
        ("on Sunday", "в воскресенье"),
    ];
    let (en, ru) = days[at.weekday().num_days_from_monday() as usize];
    tr(en, ru)
}

/// "about 16:40", "tomorrow about 09:00", "on Tuesday about 14:30". The further off, the rounder.
fn about(at: i64, now: i64) -> String {
    let step = if at - now < 6 * HOUR { 5 * MINUTE } else { 30 * MINUTE };
    let round = (at + step / 2) / step * step;
    // Rounding must not name a time that has passed.
    let at = local(if round <= now { (now / step + 1) * step } else { round });
    let time = format!("{:02}:{:02}", at.hour(), at.minute());
    let time = t!("about {time}", "около {time}");
    match day(at, now) {
        Some(day) => format!("{day} {time}"),
        None => time,
    }
}

/// Which day it is, seen from `now`; nothing for today.
fn day(at: DateTime<Local>, now: i64) -> Option<&'static str> {
    let today = local(now).date_naive();
    match at.date_naive() {
        day if day <= today => None,
        day if Some(day) == today.checked_add_days(Days::new(1)) => Some(tr("tomorrow", "завтра")),
        day if Some(day) >= today.checked_add_days(Days::new(7)) => Some(tr("in a week", "через неделю")),
        _ => Some(day_name(at)),
    }
}

fn reset_time(reset: Reset, now: i64) -> String {
    if reset.latest - reset.earliest <= HOUR {
        return about(reset.about().max(now), now);
    }
    let (first, last) = (local(reset.earliest.max(now)), local(reset.latest.max(now)));
    let day = |at| day(at, now);
    match (day(first), day(last)) {
        (None, None) => tr("later today", "сегодня").to_owned(),
        (Some(first), Some(last)) if first == last => first.to_owned(),
        _ if last.date_naive() >= local(now + 7 * DAY).date_naive() => tr("in a week", "через неделю").to_owned(),
        (first, last) => {
            let today = tr("today", "сегодня");
            let (first, last) = (first.unwrap_or(today), last.unwrap_or(today));
            t!("{first} or {last}", "{first} или {last}")
        }
    }
}

/// What to expect of a limit, in a sentence; empty when nothing is known.
pub fn sentence(level: &Level, now: i64) -> String {
    let resets = level.resets.map(|reset| reset_time(reset, now));
    match (level.forecast, resets) {
        _ if level.used.is_none() => tr("Free again since the last reset", "После сброса снова свободен").into(),
        (Forecast::Reached, Some(when)) => t!("Reached; frees up {when}", "Исчерпан, освободится {when}"),
        (Forecast::Reached, None) => tr("Reached", "Исчерпан").into(),
        (Forecast::FullAt(at), _) if at <= now => {
            tr("At this pace it is about to be reached", "При таком темпе вот-вот закончится").into()
        }
        (Forecast::FullAt(at), Some(when)) => {
            let full = about(at, now);
            t!("At this pace it is reached {full}; frees up {when}", "При таком темпе закончится {full}, освободится {when}")
        }
        (Forecast::FullAt(at), None) => {
            let full = about(at, now);
            t!("At this pace it is reached {full}, unless it resets sooner", "При таком темпе закончится {full}, если раньше не сбросится")
        }
        (Forecast::Lasts, Some(when)) => {
            t!("At this pace it lasts until its reset {when}", "При таком темпе хватит до сброса {when}")
        }
        (Forecast::Lasts, None) => tr("At this pace it lasts until its reset", "При таком темпе хватит до сброса").into(),
        (Forecast::Unknown, Some(when)) => t!("Frees up {when}", "Освободится {when}"),
        (Forecast::Unknown, None) if level.used.is_some_and(|used| used < 0.5) => tr("Nothing used yet", "Пока ничего не израсходовано").into(),
        (Forecast::Unknown, None) => String::new(),
    }
}

/// [`headline`] in a few words, for a list.
pub fn brief(outlook: &Outlook, now: i64) -> String {
    let levels = [
        (outlook.five_hours, tr("5 hours", "5 часов"), tr("The 5 hours", "Пяти часов")),
        (outlook.week, tr("Week", "Неделя"), tr("The week", "Недели")),
    ];
    let when = |level: &Level| level.resets.map(|reset| reset_time(reset, now));
    for (level, name, _) in levels {
        match level.map(|level| (level.forecast, when(&level))) {
            Some((Forecast::Reached, Some(when))) => return t!("{name}: reached, frees up {when}", "{name}: исчерпано, освободится {when}"),
            Some((Forecast::Reached, None)) => return t!("{name}: reached", "{name}: исчерпано"),
            Some((Forecast::FullAt(at), _)) => {
                let at = about(at.max(now), now);
                return t!("{name}: runs out {at}", "{name}: закончится {at}");
            }
            _ => {}
        }
    }
    for (level, name, subject) in levels {
        match level.map(|level| (level.forecast, when(&level))) {
            Some((Forecast::Lasts, _)) => return t!("{subject} will last until the reset", "{subject} хватит до сброса"),
            Some((_, Some(when))) => return t!("{name}: frees up {when}", "{name}: освободится {when}"),
            _ => {}
        }
    }
    String::new()
}

/// The one thing about both limits most worth knowing, for a tooltip.
pub fn headline(outlook: &Outlook, now: i64) -> Option<String> {
    let is_pressing = |level: &Level| matches!(level.forecast, Forecast::Reached | Forecast::FullAt(_));
    let named = [
        (outlook.five_hours.as_ref(), tr("5 hours", "5 часов")),
        (outlook.week.as_ref(), tr("Week", "Неделя")),
    ];
    let said = named.into_iter().filter_map(|(level, name)| level.map(|level| (level, name, sentence(level, now))));
    let said: Vec<_> = said.filter(|(level, _, text)| level.used.is_some() && !text.is_empty()).collect();
    let (_, name, text) = said.iter().find(|(level, ..)| is_pressing(level)).or(said.first())?;
    Some(format!("{name}: {text}"))
}

// What is worth a notification.

/// What was already told about one limit.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Mark {
    /// The highest step passed in this window.
    step: u8,
    /// The measurement it was told at.
    at: i64,
    /// When the window is over for sure, if that is known.
    ends: Option<i64>,
}

/// What was already told, by workspace and limit. Kept in a file, so a restart doesn't repeat it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Told {
    marks: BTreeMap<String, Mark>,
    /// The first look since the start. What was measured before it is no news.
    #[serde(skip)]
    since: Option<i64>,
}

/// Every workspace to watch, by a name of its own, and the profile that stands for it. Of two
/// windows with one sign-in the one measured last counts; two accounts in one workspace have
/// limits of their own.
pub fn watched<'a>(config: &'a Config, statuses: &'a HashMap<String, Status>) -> BTreeMap<String, (&'a Profile, &'a Status)> {
    let mut all: BTreeMap<String, (&Profile, &Status)> = BTreeMap::new();
    for profile in &config.profiles {
        let Some(status) = statuses.get(&profile.id) else { continue };
        let Some(org) = &status.identity.org else { continue };
        let key = format!("{} {org}", status.identity.account.as_deref().unwrap_or_default());
        let measured = |status: &Status| status.usage.map(|usage| usage.at);
        if all.get(&key).is_none_or(|(_, other)| measured(status) > measured(other)) {
            all.insert(key, (profile, status));
        }
    }
    all
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum News {
    /// The limit passed 80 or 95 percent.
    High(Limit, u8),
    /// A limit that had been almost used up is free again.
    Freed(Limit),
}

impl Told {
    /// Notes how a workspace stands and says what is new about it. `outlook` is `None` when the
    /// app has no fresh numbers.
    pub fn update(&mut self, org: &str, outlook: Option<(&Outlook, i64)>, now: i64) -> Vec<News> {
        let since = *self.since.get_or_insert(now);
        let mut news = Vec::new();
        for (limit, name) in [(Limit::FiveHours, "five-hours"), (Limit::Week, "week")] {
            let key = format!("{org} {name}");
            let mark = self.marks.get(&key).copied();
            let level = outlook.and_then(|(outlook, at)| Some((outlook.get(limit)?, at)));
            let is_over = match level {
                Some((level, _)) => level.used.is_none() || mark.is_some_and(|m| m.at < level.since),
                None => mark.and_then(|m| m.ends).is_some_and(|ends| now >= ends),
            };
            if is_over {
                self.marks.remove(&key);
            }
            let used = level.and_then(|(level, _)| level.used).unwrap_or(0.0);
            let step = [95, 80].into_iter().find(|step| used >= f32::from(*step)).unwrap_or(0);
            if is_over && step == 0 && mark.is_some_and(|m| m.step == 95) {
                news.push(News::Freed(limit));
            }
            let told = mark.filter(|_| !is_over).map_or(0, |m| m.step);
            let Some((level, at)) = level.filter(|_| step.max(told) > 0) else { continue };
            if step > told && at >= since {
                news.push(News::High(limit, used.round() as u8));
            }
            let ends = level.resets.map(|reset| reset.latest);
            self.marks.insert(key, Mark { step: step.max(told), at, ends });
        }
        news
    }
}

/// The title and the text of a notification.
pub fn announce(news: News, name: &str, outlook: Option<&Outlook>, other: Option<&str>, now: i64) -> (String, String) {
    let (title, limit) = match news {
        News::High(limit @ Limit::FiveHours, n) => {
            (t!("{name}: {n}% of the 5-hour limit used", "{name}: израсходовано {n}% пятичасового лимита"), limit)
        }
        News::High(limit @ Limit::Week, n) => {
            (t!("{name}: {n}% of the weekly limit used", "{name}: израсходовано {n}% недельного лимита"), limit)
        }
        News::Freed(limit @ Limit::FiveHours) => {
            (t!("{name}: the 5-hour limit is free again", "{name}: пятичасовой лимит снова свободен"), limit)
        }
        News::Freed(limit @ Limit::Week) => {
            (t!("{name}: the weekly limit is free again", "{name}: недельный лимит снова свободен"), limit)
        }
    };
    let mut lines = Vec::new();
    if let News::High(..) = news {
        let resets = outlook.and_then(|o| o.get(limit)).and_then(|level| level.resets);
        if let Some(when) = resets.map(|reset| reset_time(reset, now)) {
            lines.push(t!("Frees up {when}.", "Освободится {when}."));
        }
        if let Some(other) = other {
            lines.push(t!("“{other}” has the most room now.", "Больше всего запаса сейчас в «{other}»."));
        }
    }
    (title, lines.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    const Q: i64 = 15 * MINUTE;
    /// Far from zero, so that nothing depends on the epoch.
    const T: i64 = 1_800_000_000_000;

    /// Quarter-hour measurements of the five hours.
    fn quarters(from: i64, values: &[f32]) -> Vec<(i64, f32)> {
        values.iter().enumerate().map(|(i, v)| (from + i as i64 * Q, *v)).collect()
    }

    fn five(values: &[(i64, f32)], now: i64) -> Level {
        level(values, None, Limit::FiveHours, now).unwrap()
    }

    #[test]
    fn history_keeps_one_workspace_in_order() {
        let file = br#"{"version":2,"samples":[
            {"t":3000,"org":"a","u":{"fh":7,"sd":2}},{"t":1000,"org":"a","u":{"fh":5}},{"t":1000,"org":"a","u":{"fh":5}},
            {"t":2000,"org":"b","u":{"fh":90}},{"t":2500,"org":"a","u":{}},{"t":999999999,"org":"a","u":{"fh":50}}]}"#;
        let points = history(file, "a", 4000);
        assert_eq!(points.iter().map(|p| p.at).collect::<Vec<_>>(), [1000, 3000]);
        assert_eq!((points[1].five_hours, points[1].week), (Some(7.0), Some(2.0)));
    }

    #[test]
    fn empty_and_broken_files_say_nothing() {
        for bytes in [&b""[..], b"{", br#"{"samples":[]}"#] {
            assert!(history(bytes, "a", T).is_empty());
        }
        assert_eq!(Outlook::of(&[], T), Outlook::default());
    }

    #[test]
    fn five_hours_run_from_the_first_use() {
        let values = quarters(T, &[60.0, 0.0, 0.0, 4.0, 8.0]);
        let level = five(&values, T + 5 * Q);
        let reset = level.resets.unwrap();
        assert_eq!((reset.earliest, reset.latest), (T + 2 * Q + 5 * HOUR, T + 3 * Q + 5 * HOUR));
        assert_eq!(level.since, T + 3 * Q);
    }

    #[test]
    fn a_window_never_seen_to_begin_has_no_reset_time() {
        assert_eq!(five(&quarters(T, &[40.0, 41.0, 41.0]), T + 3 * Q).resets, None);
        // Nor has one that began somewhere in a long hole.
        let values = [(T, 60.0), (T + 4 * HOUR, 10.0)];
        assert_eq!(five(&values, T + 4 * HOUR).resets, None);
    }

    #[test]
    fn a_small_step_back_is_not_a_reset() {
        assert_eq!(five(&quarters(T, &[40.0, 42.0, 41.0, 43.0]), T + 3 * Q).since, T);
    }

    #[test]
    fn a_window_is_over_when_its_time_has_passed() {
        let values = quarters(T, &[0.0, 50.0, 96.0]);
        assert_eq!(five(&values, T + 5 * HOUR).used, Some(96.0));
        assert_eq!(five(&values, T + Q + 5 * HOUR).used, None);
    }

    #[test]
    fn the_pace_tells_when_the_limit_is_reached() {
        // 8 percent a quarter hour, 60 to go.
        let values = quarters(T, &[0.0, 8.0, 16.0, 24.0, 32.0, 40.0]);
        let level = five(&values, T + 5 * Q);
        assert_eq!(level.pace, Some(32.0));
        assert_eq!(level.forecast, Forecast::FullAt(T + 5 * Q + 60 * HOUR / 32));
        // A slow one ends first.
        let values = quarters(T, &[0.0, 1.0, 2.0, 3.0, 4.0]);
        assert_eq!(five(&values, T + 4 * Q).forecast, Forecast::Lasts);
    }

    #[test]
    fn no_pace_without_use_now() {
        let idle = quarters(T, &[0.0, 20.0, 40.0, 40.0, 40.0, 40.0, 40.0]);
        assert_eq!(five(&idle, T + 6 * Q).pace, None);
        let old = quarters(T, &[0.0, 20.0, 40.0]);
        assert_eq!(five(&old, T + 2 * HOUR).pace, None);
        // One measurement after a hole is no pace either.
        assert_eq!(five(&[(T, 10.0), (T + 2 * HOUR, 40.0)], T + 2 * HOUR).pace, None);
    }

    #[test]
    fn idle_time_before_the_first_use_does_not_slow_the_pace() {
        let values = quarters(T, &[0.0, 0.0, 0.0, 10.0, 20.0]);
        assert_eq!(five(&values, T + 4 * Q).pace, Some(40.0));
    }

    #[test]
    fn a_full_limit_is_reached() {
        assert_eq!(five(&quarters(T, &[90.0, 100.0]), T + Q).forecast, Forecast::Reached);
    }

    #[test]
    fn a_reset_starts_the_week_anew() {
        let mut values = vec![(T - Q, 70.0), (T, 0.0)];
        values.extend((1..=48).map(|h| (T + h * HOUR, h as f32)));
        let now = T + 48 * HOUR;
        let week = level(&values, None, Limit::Week, now).unwrap();
        assert_eq!(week.resets.unwrap().latest, T + 7 * DAY);
        assert_eq!(week.since, T);
        // A percent an hour is full after a hundred hours of the 168.
        let Forecast::FullAt(at) = week.forecast else { panic!("{:?}", week.forecast) };
        assert!((at - (T + 100 * HOUR)).abs() < HOUR);
        let slow: Vec<_> = values.iter().map(|(at, v)| (*at, if *at < T { *v } else { v / 4.0 })).collect();
        assert_eq!(level(&slow, None, Limit::Week, now).unwrap().forecast, Forecast::Lasts);
    }

    #[test]
    fn a_wrong_guess_at_the_end_is_dropped() {
        let mut values = vec![(T - Q, 50.0), (T, 40.0)];
        values.extend((1..=21).map(|i| (T + i * Q, 40.0 + i as f32)));
        let level = five(&values, T + 21 * Q);
        assert_eq!((level.used, level.resets), (Some(61.0), None));
    }

    #[test]
    fn a_told_end_is_better_than_a_guess() {
        let values = quarters(T, &[60.0, 70.0]);
        let end = T + 2 * HOUR;
        let at = |now| level(&values, Some((T + Q, end)), Limit::FiveHours, now).unwrap();
        assert_eq!((at(T + Q).used, at(T + Q).resets), (Some(70.0), Some(Reset { earliest: end, latest: end })));
        assert_eq!((at(end - 1).used, at(end).used), (Some(70.0), None));
        // Measured after it: a window of its own, though the figure hardly differs.
        let next = [values.clone(), vec![(end + Q, 69.0)]].concat();
        let level = level(&next, Some((T + Q, end)), Limit::FiveHours, end + Q).unwrap();
        assert_eq!((level.used, level.since, level.resets), (Some(69.0), end + Q, None));
    }

    #[test]
    fn an_end_told_before_an_early_reset_no_longer_counts() {
        let values = quarters(T, &[60.0, 90.0, 0.0, 3.0]);
        let level = level(&values, Some((T + Q, T + HOUR)), Limit::FiveHours, T + 3 * Q).unwrap();
        assert_eq!(level.used, Some(3.0));
        assert_eq!(level.resets.unwrap().latest, T + 3 * Q + 5 * HOUR);
    }

    #[test]
    fn a_session_stopped_by_a_limit_tells_of_it() {
        let line = r#"{"timestamp":"2026-03-03T10:00:00.500Z","error":"rate_limit","quotaLimits":{"status":"rejected","resetsAt":1772541000,"rateLimitType":"five_hour"}}"#;
        let point = refusal(&serde_json::from_str(line).unwrap()).unwrap();
        assert_eq!((point.five_hours, point.week, point.five_hours_end), (Some(100.0), None, Some(1_772_541_000_000)));
        let outlook = Outlook::of(&[point], point.at + HOUR);
        assert_eq!(outlook.five_hours.unwrap().forecast, Forecast::Reached);
        for other in [line.replace("five_hour", "seven_day_opus"), line.replace("rejected", "allowed"), "{}".into()] {
            assert_eq!(refusal(&serde_json::from_str(&other).unwrap()), None, "{other}");
        }
    }

    #[test]
    fn notes_are_read_line_by_line_and_joined_with_the_apps() {
        let notes = [Point { at: T + Q, five_hours: Some(46.5), five_hours_end: Some(T + HOUR), ..Point::default() }];
        let line = serde_json::to_string(&notes[0]).unwrap();
        assert_eq!(read_notes(&format!("{line}\n{{\"t\":5,\"f")), notes);
        let app = vec![Point { at: T + 2 * Q, five_hours: Some(50.0), ..Point::default() }];
        let all = merged(app, notes.to_vec(), T + HOUR);
        assert_eq!(all.iter().map(|p| p.at).collect::<Vec<_>>(), [T + Q, T + 2 * Q]);
        for bad in ["", "../config", r"a\b", "a.b"] {
            assert_eq!(notes_file(bad), None, "{bad}");
        }
    }

    fn outlook(used: f32, since: i64) -> Outlook {
        let resets = Some(Reset { earliest: since + 5 * HOUR, latest: since + 5 * HOUR });
        let level = Level { used: Some(used), since, resets, pace: None, forecast: Forecast::Unknown };
        Outlook { five_hours: Some(level), week: None }
    }

    #[test]
    fn each_step_is_told_once_a_window() {
        let mut told = Told::default();
        let mut tell = |used: f32, since: i64, at: i64| told.update("a", Some((&outlook(used, since), at)), at);
        assert!(tell(70.0, T, T + Q).is_empty());
        assert_eq!(tell(82.0, T, T + 2 * Q), [News::High(Limit::FiveHours, 82)]);
        assert!(tell(90.0, T, T + 3 * Q).is_empty());
        assert!(tell(79.0, T, T + 4 * Q).is_empty());
        assert!(tell(81.0, T, T + 5 * Q).is_empty());
        assert_eq!(tell(96.0, T, T + 6 * Q), [News::High(Limit::FiveHours, 96)]);
        assert!(tell(100.0, T, T + 7 * Q).is_empty());
        let next = T + 6 * HOUR;
        assert_eq!(tell(3.0, next, next), [News::Freed(Limit::FiveHours)]);
        assert!(tell(4.0, next, next + Q).is_empty());
        assert_eq!(tell(97.0, next, next + 2 * Q), [News::High(Limit::FiveHours, 97)]);
    }

    #[test]
    fn a_limit_frees_up_while_claude_is_closed() {
        let mut told = Told::default();
        told.update("a", Some((&outlook(97.0, T), T + Q)), T + Q);
        let mut later: Told = serde_json::from_str(&serde_json::to_string(&told).unwrap()).unwrap();
        // A file that can't be read for a moment changes nothing.
        assert!(later.update("a", None, T + 2 * Q).is_empty());
        assert_eq!(later.update("a", None, T + 5 * HOUR), [News::Freed(Limit::FiveHours)]);
        assert!(later.update("a", None, T + 6 * HOUR).is_empty());
    }

    #[test]
    fn another_workspace_has_its_own_steps() {
        let mut told = Told::default();
        assert_eq!(told.update("a", Some((&outlook(97.0, T), T)), T).len(), 1);
        assert!(told.update("b", Some((&outlook(10.0, T + Q), T + Q)), T + Q).is_empty());
        assert!(told.update("a", Some((&outlook(97.0, T), T)), T + 2 * Q).is_empty());
    }

    #[test]
    fn the_nearer_trouble_is_named_first() {
        let calm = Level { forecast: Forecast::Lasts, ..outlook(10.0, T).five_hours.unwrap() };
        let pressing = Level { forecast: Forecast::Reached, resets: None, ..calm };
        let both = Outlook { five_hours: Some(calm), week: Some(pressing) };
        assert_eq!(brief(&both, T), "Week: reached");
        assert_eq!(headline(&both, T).unwrap(), "Week: Reached");
        let both = Outlook { five_hours: Some(calm), week: None };
        assert_eq!(brief(&both, T), "The 5 hours will last until the reset");
        assert_eq!(brief(&Outlook::default(), T), "");
    }

    #[test]
    fn words_name_the_day_when_it_is_not_today() {
        let noon = Local.with_ymd_and_hms(2026, 3, 3, 12, 0, 0).unwrap().timestamp_millis();
        assert_eq!(about(noon + 4 * HOUR + 38 * MINUTE, noon), "about 16:40");
        assert_eq!(about(noon + DAY + 7 * MINUTE, noon), "tomorrow about 12:00");
        assert_eq!(about(noon + 3 * DAY, noon), "on Friday about 12:00");
        let wide = Reset { earliest: noon + 2 * DAY, latest: noon + 2 * DAY + 8 * HOUR };
        assert_eq!(reset_time(wide, noon), "on Thursday");
    }

    #[test]
    fn a_time_to_come_is_never_named_as_a_past_one() {
        let noon = Local.with_ymd_and_hms(2026, 3, 3, 12, 1, 30).unwrap().timestamp_millis();
        assert_eq!(about(noon + MINUTE / 2, noon), "about 12:05");
        let late = Reset { earliest: noon - 20 * MINUTE, latest: noon + MINUTE };
        assert_eq!(reset_time(late, noon), "about 12:05");
    }

    #[test]
    fn a_reset_before_its_time_in_a_hole_has_no_exact_time() {
        // Begun at T, freed early somewhere in the three hours before the last measurement.
        let values = [(T - Q, 0.0), (T, 30.0), (T + Q, 60.0), (T + Q + 3 * HOUR, 10.0)];
        assert_eq!(five(&values, T + Q + 3 * HOUR).resets, None);
    }

    #[test]
    fn one_strange_measurement_does_not_hide_the_others() {
        let file = br#"{"samples":[{"t":1000,"org":null,"u":{"fh":5}},{"t":2000,"org":"a","u":null},7,
            {"t":2500,"org":"a","u":{"fh":"x"}},{"t":3000,"org":"a","u":{"fh":7}}]}"#;
        assert_eq!(history(file, "a", 4000).len(), 1);
    }

    #[test]
    fn a_day_that_is_not_certain_is_not_named_alone() {
        let noon = Local.with_ymd_and_hms(2026, 3, 3, 12, 0, 0).unwrap().timestamp_millis();
        let wide = Reset { earliest: noon + 2 * DAY, latest: noon + 3 * DAY };
        assert_eq!(reset_time(wide, noon), "on Thursday or on Friday");
        let near = Reset { earliest: noon + 2 * HOUR, latest: noon + 20 * HOUR };
        assert_eq!(reset_time(near, noon), "today or tomorrow");
        let past = Reset { earliest: noon - 10 * HOUR, latest: noon + 2 * HOUR };
        assert_eq!(reset_time(past, noon), "later today");
        let far = Reset { earliest: noon + 6 * DAY, latest: noon + 7 * DAY };
        assert_eq!(reset_time(far, noon), "in a week");
    }

    #[test]
    fn what_was_so_before_the_watch_began_is_no_news() {
        let mut told = Told::default();
        // The file could not be read at first.
        assert!(told.update("a", None, T).is_empty());
        assert!(told.update("a", Some((&outlook(97.0, T - HOUR), T - Q)), T + 1).is_empty());
        assert!(told.update("a", Some((&outlook(98.0, T - HOUR), T + Q)), T + Q).is_empty());
        assert_eq!(told.update("b", Some((&outlook(82.0, T), T + Q)), T + Q), [News::High(Limit::FiveHours, 82)]);
    }

    #[test]
    fn two_windows_of_one_sign_in_are_watched_as_one() {
        let profile = |id: &str| Profile {
            id: id.into(),
            name: id.into(),
            color: "#000000".into(),
            badge: None,
            data_dir: None,
            cli_dir: "c".into(),
            account: None,
            org: None,
        };
        let config = Config { profiles: ["old", "new", "other"].map(profile).to_vec(), ..Config::default() };
        let status = |account: &str, at: i64| Status {
            is_running: false,
            identity: crate::claude::Identity {
                account: Some(account.into()),
                org: Some("org".into()),
                wants_new_sign_in: false,
            },
            usage: Some(crate::claude::Usage { five_hours: Some(97), week: None, at: local(at), outlook: outlook(97.0, at) }),
            cli: None,
        };
        let statuses = [("old", status("a", T)), ("new", status("a", T + Q)), ("other", status("b", T))];
        let statuses = statuses.map(|(id, status)| (id.to_owned(), status)).into();
        let ids: Vec<&str> = watched(&config, &statuses).values().map(|(profile, _)| profile.id.as_str()).collect();
        assert_eq!(ids, ["new", "other"]);
    }

    #[test]
    fn nothing_used_is_said_so() {
        let idle = five(&quarters(T, &[0.0; 40]), T + 40 * Q);
        assert_eq!(sentence(&idle, T + 40 * Q), "Nothing used yet");
    }
}
