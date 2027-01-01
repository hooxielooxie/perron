//! Where a `claude://` link goes.
//!
//! The system hands every such link to one program, whichever Claude it is meant for. The answer to
//! a sign-in carries a one-time code, so it may only reach the window that started that sign-in.
//! Each window notes the start in its own log; that note decides here. When it doesn't settle the
//! question, Perron asks: it never guesses a sign-in and never sends one to two windows.

use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::Path;

use chrono::{DateTime, Duration, Local, NaiveDateTime, TimeZone};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;

use crate::config::{Answer, Config, Profile, Seen, State, patiently, perron_dir};
use crate::lang::tr;
use crate::{claude, sessions, t, win};

/// How long the start of a sign-in counts. The app itself forgets it after 30 minutes, but its page
/// may be finished in the browser later, and that answer must not go to a window that started one since.
const SIGN_IN_LIFETIME: Duration = Duration::minutes(60);
/// How far ahead of the clock a start may look: the clock was set back since, or it is the hour
/// that comes twice in autumn, and the log doesn't say which of the two it means.
const CLOCK_SLACK: Duration = Duration::minutes(61);
/// How long pressing "Sign in" in Perron counts.
const INTENT_LIFETIME: Duration = Duration::minutes(15);
const MAX_LINK: usize = 16 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Method {
    Google,
    Sso,
    /// A link from an email: the app writes no start line for it.
    Email,
}

impl Method {
    pub fn label(self) -> &'static str {
        match self {
            Self::Google => "Google",
            Self::Sso => "SSO",
            Self::Email => tr("email", "письмо"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    SignIn(Method),
    /// It carries a one-time code to an address Perron doesn't know: maybe the sign-in of a new Claude.
    Code,
    /// The answer of another service that an open window turned to: a connector's sign-in in the
    /// browser, or a password manager.
    Service,
    /// A link to one Claude Code session.
    Session(String),
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub raw: String,
    pub kind: Kind,
}

impl Link {
    pub fn parse(raw: &str) -> Result<Self, &'static str> {
        let raw = raw.trim();
        if raw.len() > MAX_LINK {
            return Err(tr("the link is too long", "ссылка слишком длинная"));
        }
        if raw.chars().any(|c| c.is_control() || c.is_whitespace() || c == '"') {
            return Err(tr("the link has characters it must not have", "в ссылке есть недопустимые символы"));
        }
        let url = Url::parse(raw).map_err(|_| tr("this is not a link", "это не ссылка"))?;
        if url.scheme() != "claude" {
            return Err(tr("this is not a claude:// link", "это не ссылка claude://"));
        }
        Ok(Self { raw: raw.to_owned(), kind: kind_of(&url) })
    }

    /// The link without what follows `?` or `#`: that part holds the sign-in code.
    pub fn redacted(&self) -> &str {
        self.raw.split(['?', '#']).next().unwrap_or_default()
    }

    /// Tells this link from others. The code in it can't be read back from this.
    fn fingerprint(&self) -> String {
        Sha256::digest(&self.raw).iter().take(12).map(|byte| format!("{byte:02x}")).collect()
    }
}

fn kind_of(url: &Url) -> Kind {
    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    let first = url.path().trim_start_matches('/').split('/').next().unwrap_or_default();
    match (host.as_str(), first) {
        ("login", "google-auth") => return Kind::SignIn(Method::Google),
        ("login", _) => return Kind::SignIn(Method::Sso),
        ("claude.ai", "sso-callback") => return Kind::SignIn(Method::Sso),
        ("claude.ai", "magic-link" | "key-answer") => return Kind::SignIn(Method::Email),
        ("claude.ai", "mcp-auth-callback") | ("password-manager-finish", _) => return Kind::Service,
        _ => {}
    }
    if url.query_pairs().any(|(k, _)| k == "code") {
        return Kind::Code;
    }
    let in_query = url.query_pairs().find(|(k, _)| k == "session").map(|(_, v)| v.into_owned());
    url.path()
        .split('/')
        .map(str::to_owned)
        .chain(in_query)
        .find(|part| is_session_id(part))
        .map_or(Kind::Other, Kind::Session)
}

pub fn is_session_id(s: &str) -> bool {
    let id = s.strip_prefix("local_").unwrap_or(s);
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() }
        })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Start {
    pub at: DateTime<Local>,
    pub method: Method,
}

/// The last sign-in of this kind that a window's log says it started. One of another kind after it
/// doesn't undo it: both pages may still be open in the browser.
pub fn last_start(log: &str, method: Method) -> Option<Start> {
    log.lines().rev().find_map(|line| {
        let (head, path) = line.split_once("[Auth] Using system browser for: ")?;
        let at = NaiveDateTime::parse_from_str(head.get(..19)?, "%Y-%m-%d %H:%M:%S").ok()?;
        let started = if path.trim() == "/login/app-google-auth" { Method::Google } else { Method::Sso };
        let at = Local.from_local_datetime(&at).latest()?;
        (started == method).then_some(Start { at, method })
    })
}

/// What is known about one profile's sign-in.
#[derive(Clone, Debug)]
pub struct Facts {
    pub id: String,
    /// The last sign-in of the link's kind that the window's log tells of.
    pub start: Option<Start>,
    pub answer: Option<Answer>,
    pub is_open: bool,
    /// Its Claude is open and may be asking for a sign-in. One by email no log tells of.
    pub could_ask: bool,
    /// Its log could be read. If not, it may have started a sign-in that isn't known.
    pub has_log: bool,
}

impl Facts {
    /// Whether the log says that this window waits for an answer of this kind.
    pub fn waits(&self, method: Method, now: DateTime<Local>) -> bool {
        let Some(start) = self.start.as_ref().filter(|start| start.method == method) else { return false };
        // A person may have picked the wrong window: it has its answer only once it is signed in.
        let is_answered = self.answer.as_ref().is_some_and(|a| a.at >= start.at && !(a.by_hand && self.could_ask));
        !is_answered && (-CLOCK_SLACK..SIGN_IN_LIFETIME).contains(&(now - start.at))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    /// The only window with a sign-in still waiting for its answer.
    Started,
    /// None wrote a start, "Sign in" was pressed for this one, and no other could have asked.
    Asked,
    /// Nobody else could have asked: there is no other profile, or no other window is open.
    OnlyOne,
    /// The same answer again, to the window that got it.
    Repeat,
    OwnsSession,
    LastUsed,
    ChosenByHand,
}

impl Why {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Started => tr("this window started it", "это окно начало вход"),
            Self::Asked => tr("the “Sign in” button was pressed", "нажата кнопка «Войти»"),
            Self::OnlyOne => tr("there is no other window", "другого окна нет"),
            Self::Repeat => tr("the same answer again", "повтор того же ответа"),
            Self::OwnsSession => tr("the session lives in this window", "сессия живёт в этом окне"),
            Self::LastUsed => tr("the last active window", "последнее активное окно"),
            Self::ChosenByHand => tr("picked by hand", "выбрано вручную"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Deliver(String, Why),
    /// The profiles to offer, the likeliest first.
    Ask(Vec<String>),
}

/// The ids of these profiles, in their order, but with some of them first.
fn starting_with(facts: &[&Facts], is_first: impl Fn(&Facts) -> bool) -> Vec<String> {
    let (first, rest): (Vec<&Facts>, Vec<&Facts>) = facts.iter().partition(|f| is_first(f));
    first.iter().chain(&rest).map(|f| f.id.clone()).collect()
}

/// Offers every profile: nothing tells which one the answer is for. A single one needs no question.
fn ask_about_all(facts: &[Facts]) -> Verdict {
    match facts {
        [only] => Verdict::Deliver(only.id.clone(), Why::OnlyOne),
        all => Verdict::Ask(starting_with(&all.iter().collect::<Vec<_>>(), |f| f.could_ask)),
    }
}

/// Whom another service answers. No log tells who turned to it, but that window is still open.
fn decide_service(facts: &[Facts], in_front: Option<&str>) -> Verdict {
    let open: Vec<&Facts> = facts.iter().filter(|f| f.is_open).collect();
    match open.as_slice() {
        [] => ask_about_all(facts),
        [only] => Verdict::Deliver(only.id.clone(), Why::OnlyOne),
        several => Verdict::Ask(starting_with(several, |f| in_front == Some(f.id.as_str()))),
    }
}

/// The press of "Sign in" that still counts.
pub fn pressed(intent: Option<&(String, DateTime<Local>)>, now: DateTime<Local>) -> Option<&str> {
    let (id, at) = intent?;
    (Duration::zero()..INTENT_LIFETIME).contains(&(now - *at)).then_some(id)
}

pub fn decide_sign_in(
    method: Method,
    now: DateTime<Local>,
    facts: &[Facts],
    intent: Option<&(String, DateTime<Local>)>,
) -> Verdict {
    let asked = pressed(intent, now).filter(|id| facts.iter().any(|f| f.id == *id));
    let is_asked = |f: &Facts| asked == Some(f.id.as_str());
    let (fits, why): (Vec<&Facts>, Why) = if facts.iter().any(|f| f.waits(method, now)) {
        // A window whose log can't be read may have started one just as well.
        (facts.iter().filter(|f| f.waits(method, now) || f.could_ask && !f.has_log).collect(), Why::Started)
    } else if asked.is_some() {
        // No log tells of an email, so it may be for any window that asks for a sign-in.
        (facts.iter().filter(|f| is_asked(f) || f.could_ask).collect(), Why::Asked)
    } else {
        return ask_about_all(facts);
    };
    match fits.as_slice() {
        [only] => Verdict::Deliver(only.id.clone(), why),
        // The button tells what a person meant to do, not which page was finished first.
        several => Verdict::Ask(starting_with(several, is_asked)),
    }
}

/// What to do with a link that came before. A browser page can hand it over again ("Open Claude"
/// pressed twice, or in an old tab), and by then another window may be waiting for its own.
fn when_repeated(link: &Link, seen: &[Seen], facts: &[Facts]) -> Option<Verdict> {
    let print = link.fingerprint();
    let went_to = &seen.iter().find(|s| s.link == print)?.to;
    let same = went_to.as_ref().filter(|id| facts.iter().any(|f| f.id == **id));
    // A pick by hand is asked about again: that is how a wrong one is made good.
    Some(same.map_or_else(|| ask_about_all(facts), |id| Verdict::Deliver(id.clone(), Why::Repeat)))
}

pub fn read_tail(path: &Path, max: u64) -> io::Result<String> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(max)))?;
    let mut bytes = Vec::new();
    file.take(max).read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// `method` is the link's; `None` when Perron doesn't know its kind.
pub fn facts_for(profile: &Profile, state: &State, method: Option<Method>) -> Facts {
    // `main1.log` is the previous file: the log may have been rotated in mid sign-in.
    let logs = ["main.log", "main1.log"].map(|name| {
        let path = profile.log_dir().join(name);
        patiently(|| read_tail(&path, 2 * 1024 * 1024))
    });
    let is_shut = |log: &io::Result<String>| log.as_ref().is_err_and(|e| e.kind() != ErrorKind::NotFound);
    let is_open = claude::is_running(profile);
    Facts {
        id: profile.id.clone(),
        start: method.and_then(|method| logs.iter().flatten().find_map(|text| last_start(text, method))),
        answer: state.answers.get(&profile.id).cloned(),
        is_open,
        could_ask: is_open && claude::may_ask_to_sign_in(profile),
        has_log: logs.iter().any(Result::is_ok) && !logs.iter().any(is_shut),
    }
}

/// Every profile an answer may be for. One taken off the list may still have its window open, or a
/// sign-in on the way.
fn everyone(config: &Config, state: &State, method: Option<Method>, now: DateTime<Local>) -> Vec<Facts> {
    let removed = config.removed.iter().filter_map(|p| {
        let facts = facts_for(p, state, method);
        (facts.is_open || method.is_some_and(|method| facts.waits(method, now))).then_some(facts)
    });
    config.profiles.iter().map(|p| facts_for(p, state, method)).chain(removed).collect()
}

pub fn decide(link: &Link, config: &Config, state: &State) -> Verdict {
    let now = Local::now();
    match &link.kind {
        Kind::SignIn(method) => {
            let facts = everyone(config, state, Some(*method), now);
            when_repeated(link, &state.seen, &facts)
                .unwrap_or_else(|| decide_sign_in(*method, now, &facts, state.intent.as_ref()))
        }
        Kind::Code => {
            let facts = everyone(config, state, None, now);
            when_repeated(link, &state.seen, &facts).unwrap_or_else(|| ask_about_all(&facts))
        }
        Kind::Service => {
            let facts = everyone(config, state, None, now);
            when_repeated(link, &state.seen, &facts)
                .unwrap_or_else(|| decide_service(&facts, claude::last_used(config).as_deref()))
        }
        Kind::Session(id) => match sessions::owner(config, id) {
            Some(owner) => Verdict::Deliver(owner, Why::OwnsSession),
            None => last_used(config),
        },
        Kind::Other => last_used(config),
    }
}

/// Notes that a person is asked about this link, whatever comes of it: from then on it goes nowhere
/// without a question.
pub fn note_question(link: &Link) {
    let mut state = State::load();
    state.note_link(link.fingerprint(), None);
    let _ = state.save();
}

/// Notes where the link goes if it comes again. One picked by hand is asked about again.
fn note_receiver(state: &mut State, link: &Link, id: &str, why: &Why) {
    if !matches!(why, Why::Repeat | Why::ChosenByHand) {
        state.note_link(link.fingerprint(), Some(id.to_owned()));
    }
}

/// Notes that a window got the answer to its sign-in.
fn note_answer(state: &mut State, link: &Link, method: Method, id: &str, why: &Why) {
    // The same one again says nothing about the answer the window waits for now.
    if *why == Why::Repeat {
        return;
    }
    state.answers.insert(id.to_owned(), Answer { at: Local::now(), method, by_hand: *why == Why::ChosenByHand });
    note_receiver(state, link, id, why);
    // A press for another window still waits for that one's answer.
    if state.intent.as_ref().is_some_and(|(asked, _)| asked == id) {
        state.intent = None;
    }
}

fn last_used(config: &Config) -> Verdict {
    let id = claude::last_used(config).unwrap_or_else(|| config.profiles[0].id.clone());
    Verdict::Deliver(id, Why::LastUsed)
}

/// Hands the link to one profile's window, starting it if needed.
pub fn deliver(link: &Link, profile: &Profile, why: &Why) -> std::io::Result<()> {
    let sent = match link.kind {
        Kind::Session(_) => claude::go_to(profile, &link.raw),
        _ => claude::open_link(profile, &link.raw),
    };
    let mut state = State::load();
    let what = match &link.kind {
        Kind::SignIn(method) => {
            // A window that got nothing still waits.
            if sent.is_ok() {
                note_answer(&mut state, link, *method, &profile.id, why);
            }
            let method = method.label();
            t!("sign-in ({method})", "вход ({method})")
        }
        Kind::Code | Kind::Service => {
            if sent.is_ok() {
                note_receiver(&mut state, link, &profile.id, why);
            }
            let is_service = link.kind == Kind::Service;
            if is_service { tr("a service’s answer", "ответ сервиса") } else { tr("unknown answer", "неизвестный ответ") }.to_owned()
        }
        Kind::Session(_) => tr("session", "сессия").to_owned(),
        Kind::Other => tr("link", "ссылка").to_owned(),
    };
    let outcome = match &sent {
        Ok(()) => format!("{what} → {} ({})", profile.name, why.label()),
        Err(e) => {
            let name = &profile.name;
            t!("{what} did not reach “{name}”: {e}", "{what}: не доставлено в «{name}»: {e}")
        }
    };
    state.failure = sent.is_err().then(|| outcome.clone());
    let _ = state.save();
    journal(&format!("{outcome}  {}", link.redacted()));
    sent
}

/// Never receives a full link: see [`Link::redacted`].
pub fn journal(line: &str) {
    let path = perron_dir().join("links.log");
    if fs::metadata(&path).is_ok_and(|m| m.len() > 512 * 1024) {
        let _ = fs::rename(&path, path.with_extension("old.log"));
    }
    let _ = fs::create_dir_all(perron_dir());
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(file, "{}  {line}", Local::now().format("%Y-%m-%d %H:%M:%S"));
    }
}

/// Whether the system gives `claude://` links to Perron.
pub fn is_handler() -> bool {
    win::link_handler("claude").as_deref() == Some(crate::setup::PROG_ID)
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: &str = "local_01234567-89ab-4def-8123-456789abcdef";

    fn at(clock: &str) -> DateTime<Local> {
        let t = NaiveDateTime::parse_from_str(&format!("2026-12-22 {clock}"), "%Y-%m-%d %H:%M:%S");
        Local.from_local_datetime(&t.unwrap()).unwrap()
    }

    fn facts(id: &str, start: Option<(&str, Method)>, answer: Option<(&str, Method)>) -> Facts {
        Facts {
            id: id.into(),
            start: start.map(|(t, method)| Start { at: at(t), method }),
            answer: answer.map(|(t, method)| Answer { at: at(t), method, by_hand: false }),
            is_open: false,
            could_ask: false,
            has_log: true,
        }
    }

    /// The same window, open and with the sign-in page in it.
    fn signed_out(facts: Facts) -> Facts {
        Facts { is_open: true, could_ask: true, ..facts }
    }

    fn open(id: &str) -> Facts {
        Facts { is_open: true, ..facts(id, None, None) }
    }

    fn ask(ids: &[&str]) -> Verdict {
        Verdict::Ask(ids.iter().map(|id| (*id).to_owned()).collect())
    }

    fn gets(id: &str, why: Why) -> Verdict {
        Verdict::Deliver(id.into(), why)
    }

    fn kind(raw: &str) -> Kind {
        Link::parse(raw).unwrap().kind
    }

    #[test]
    fn links_are_told_apart() {
        assert_eq!(kind("claude://login/google-auth?code=x&hop_nonce=y"), Kind::SignIn(Method::Google));
        assert_eq!(kind("claude://claude.ai/sso-callback?code=x&state=y"), Kind::SignIn(Method::Sso));
        assert_eq!(kind("claude://claude.ai/magic-link#abc:def"), Kind::SignIn(Method::Email));
        assert_eq!(kind(&format!("claude://claude.ai/epitaxy/{S}")), Kind::Session(S.into()));
        assert_eq!(kind(&format!("claude://code/continue?session={S}")), Kind::Session(S.into()));
        assert_eq!(kind("claude://code/new?folder=C%3A%5Ca"), Kind::Other);
        assert_eq!(kind("claude://claude.ai/mcp-auth-callback/sdk?code=x&state=y"), Kind::Service);
        assert_eq!(kind("claude://password-manager-finish?id=x&box=y"), Kind::Service);
    }

    #[test]
    fn another_service_answers_the_window_that_is_open() {
        let closed = |id| facts(id, None, None);
        let one = [closed("personal"), open("work-a"), closed("work-b")];
        assert_eq!(decide_service(&one, None), gets("work-a", Why::OnlyOne));
        let two = [open("personal"), closed("work-a"), open("work-b")];
        assert_eq!(decide_service(&two, Some("work-b")), ask(&["work-b", "personal"]), "the last used is first");
        assert_eq!(decide_service(&[closed("personal"), closed("work-a")], None), ask(&["personal", "work-a"]));
    }

    #[test]
    fn a_single_profile_is_never_asked_about() {
        let only = [facts("personal", None, None)];
        assert_eq!(decide_sign_in(Method::Email, at("12:00:00"), &only, None), gets("personal", Why::OnlyOne));
        assert_eq!(decide_service(&only, None), gets("personal", Why::OnlyOne));
    }

    #[test]
    fn a_session_named_in_a_sign_in_answer_does_not_change_its_kind() {
        let raw = format!("claude://claude.ai/sso-callback?session={S}&code=x");
        assert_eq!(kind(&raw), Kind::SignIn(Method::Sso));
    }

    #[test]
    fn foreign_and_malformed_links_are_refused() {
        for raw in ["https://claude.ai/x", "claude-cli://x", "nonsense", "claude://a\" --user-data-dir=x", "claude://a b", "claude://a\nb"] {
            assert!(Link::parse(raw).is_err(), "{raw}");
        }
        assert!(Link::parse(&format!("claude://a/{}", "x".repeat(MAX_LINK))).is_err());
    }

    #[test]
    fn the_code_never_reaches_the_journal() {
        for raw in ["claude://claude.ai/sso-callback?code=SECRET", "claude://claude.ai/magic-link#SECRET:x"] {
            assert!(!Link::parse(raw).unwrap().redacted().contains("SECRET"));
        }
    }

    #[test]
    fn the_last_start_is_found_among_other_lines() {
        let log = "2026-11-30 11:19:34 [info] [Auth] Using system browser for: /sso/authorize\n\
                   2026-11-30 11:20:00 [info] something else\n\
                   2026-11-30 11:22:42 [info] [Auth] Using system browser for: /login/app-google-auth\r\n\
                   2026-11-30 11:23:00 [info] something else: claude:// links\n";
        let start = |method| last_start(log, method).map(|start| start.at.format("%H:%M:%S").to_string());
        assert_eq!(start(Method::Google).as_deref(), Some("11:22:42"));
        assert_eq!(start(Method::Sso).as_deref(), Some("11:19:34"), "a later one by Google doesn't undo it");
        assert_eq!(start(Method::Email), None);
        assert!(last_start("no sign-in here", Method::Sso).is_none());
        assert!(last_start("[Auth] Using system browser for: /sso/authorize", Method::Sso).is_none());
    }

    #[test]
    fn the_answer_goes_to_the_window_that_started() {
        let all = [
            facts("personal", None, None),
            facts("work-a", Some(("12:00:00", Method::Sso)), None),
            facts("work-b", None, None),
        ];
        let verdict = decide_sign_in(Method::Sso, at("12:00:20"), &all, None);
        assert_eq!(verdict, Verdict::Deliver("work-a".into(), Why::Started));
    }

    #[test]
    fn two_sign_ins_at_once_with_different_methods_do_not_mix() {
        let all = [
            facts("personal", Some(("12:00:10", Method::Google)), None),
            facts("work-a", Some(("12:00:00", Method::Sso)), None),
        ];
        let now = at("12:00:30");
        assert_eq!(decide_sign_in(Method::Sso, now, &all, None), Verdict::Deliver("work-a".into(), Why::Started));
        assert_eq!(decide_sign_in(Method::Google, now, &all, None), Verdict::Deliver("personal".into(), Why::Started));
    }

    #[test]
    fn two_workspaces_signing_in_at_once_are_never_guessed() {
        let all = [
            facts("work-a", Some(("12:00:00", Method::Sso)), None),
            facts("work-b", Some(("12:00:10", Method::Sso)), None),
        ];
        let now = at("12:00:30");
        assert_eq!(
            decide_sign_in(Method::Sso, now, &all, None),
            Verdict::Ask(vec!["work-a".into(), "work-b".into()])
        );
        // Pressed one after another, but the pages may be finished in any order.
        let pressed = ("work-b".to_owned(), at("11:59:50"));
        assert_eq!(decide_sign_in(Method::Sso, now, &all, Some(&pressed)), ask(&["work-b", "work-a"]));
    }

    #[test]
    fn signing_in_one_after_another_needs_no_question() {
        let all = [
            facts("work-a", Some(("12:00:00", Method::Sso)), Some(("12:00:25", Method::Sso))),
            facts("work-b", Some(("12:01:00", Method::Sso)), None),
        ];
        assert_eq!(
            decide_sign_in(Method::Sso, at("12:01:20"), &all, None),
            Verdict::Deliver("work-b".into(), Why::Started)
        );
    }

    #[test]
    fn the_log_outranks_the_button() {
        let all = [facts("work-a", Some(("12:00:00", Method::Sso)), None), facts("work-b", None, None)];
        let pressed = ("work-b".to_owned(), at("11:59:00"));
        assert_eq!(
            decide_sign_in(Method::Sso, at("12:00:20"), &all, Some(&pressed)),
            Verdict::Deliver("work-a".into(), Why::Started)
        );
    }

    #[test]
    fn an_old_start_no_longer_counts() {
        let all = [facts("work-a", Some(("11:00:00", Method::Sso)), None), facts("work-b", None, None)];
        assert_eq!(decide_sign_in(Method::Sso, at("12:00:00"), &all, None), ask(&["work-a", "work-b"]));
    }

    #[test]
    fn an_answer_nobody_waits_for_is_asked_about() {
        let all = [facts("personal", None, None), signed_out(facts("work-a", None, None))];
        let now = at("12:00:00");
        assert_eq!(decide_sign_in(Method::Email, now, &all, None), ask(&["work-a", "personal"]), "who could have asked is first");
        let stale = ("personal".to_owned(), at("11:00:00"));
        assert_eq!(decide_sign_in(Method::Email, now, &all, Some(&stale)), ask(&["work-a", "personal"]));
        let gone = ("not-there".to_owned(), at("11:55:00"));
        assert_eq!(decide_sign_in(Method::Email, now, &all, Some(&gone)), ask(&["work-a", "personal"]));
    }

    #[test]
    fn the_button_settles_an_email_when_no_other_window_could_have_asked() {
        // The others are closed or signed in: neither shows the sign-in page.
        let all = [facts("personal", None, None), signed_out(facts("work-a", None, None)), facts("work-b", None, None)];
        let pressed = ("work-a".to_owned(), at("11:55:00"));
        assert_eq!(decide_sign_in(Method::Email, at("12:00:00"), &all, Some(&pressed)), gets("work-a", Why::Asked));
    }

    #[test]
    fn the_button_settles_nothing_while_another_window_is_signed_out() {
        let nothing = |id| facts(id, None, None);
        let all = [signed_out(nothing("personal")), nothing("work-a"), signed_out(nothing("work-b"))];
        let pressed = ("work-b".to_owned(), at("11:59:00"));
        for method in [Method::Email, Method::Google, Method::Sso] {
            assert_eq!(decide_sign_in(method, at("12:00:00"), &all, Some(&pressed)), ask(&["work-b", "personal"]));
        }
    }

    #[test]
    fn a_signed_out_window_whose_log_is_silent_raises_no_question() {
        let started = signed_out(facts("work-a", Some(("12:00:00", Method::Sso)), None));
        let all = [started, signed_out(facts("work-b", None, None))];
        assert_eq!(decide_sign_in(Method::Sso, at("12:00:20"), &all, None), gets("work-a", Why::Started));
    }

    #[test]
    fn a_window_without_a_log_may_have_started_one_too() {
        let abandoned = signed_out(facts("work-a", Some(("12:00:00", Method::Sso)), None));
        let unheard = Facts { has_log: false, ..signed_out(facts("work-b", None, None)) };
        let all = [abandoned.clone(), unheard.clone()];
        assert_eq!(decide_sign_in(Method::Sso, at("12:05:00"), &all, None), ask(&["work-a", "work-b"]));
        let signed_in = Facts { could_ask: false, ..unheard };
        assert_eq!(decide_sign_in(Method::Sso, at("12:05:00"), &[abandoned, signed_in], None), gets("work-a", Why::Started));
    }

    #[test]
    fn a_page_finished_late_does_not_answer_the_window_that_started_since() {
        let started = |id, clock| facts(id, Some((clock, Method::Sso)), None);
        let all = [started("work-a", "12:00:00"), started("work-b", "12:35:00")];
        assert_eq!(decide_sign_in(Method::Sso, at("12:36:00"), &all, None), ask(&["work-a", "work-b"]));
    }

    #[test]
    fn a_clock_set_back_hides_no_start() {
        // The second one started at 12:10 by a clock that has since been put back.
        let started = |id, clock| facts(id, Some((clock, Method::Sso)), None);
        let all = [started("work-a", "12:00:00"), started("work-b", "12:10:00")];
        assert_eq!(decide_sign_in(Method::Sso, at("12:09:00"), &all, None), ask(&["work-a", "work-b"]));
    }

    #[test]
    fn a_pick_by_hand_counts_once_the_window_is_signed_in() {
        let by_hand = Some(Answer { at: at("12:00:30"), method: Method::Sso, by_hand: true });
        let picked = Facts { answer: by_hand, ..signed_out(facts("work-a", Some(("12:00:00", Method::Sso)), None)) };
        let other = signed_out(facts("work-b", Some(("12:00:10", Method::Sso)), None));
        let now = at("12:01:00");
        assert_eq!(decide_sign_in(Method::Sso, now, &[picked.clone(), other.clone()], None), ask(&["work-a", "work-b"]));
        let picked = Facts { could_ask: false, ..picked };
        assert_eq!(decide_sign_in(Method::Sso, now, &[picked, other], None), gets("work-b", Why::Started));
    }

    #[test]
    fn a_link_that_comes_again_goes_nowhere_else() {
        let all = [facts("work-a", None, None), signed_out(facts("work-b", Some(("12:00:35", Method::Sso)), None))];
        let link = |code: &str| Link::parse(&format!("claude://claude.ai/sso-callback?code={code}")).unwrap();
        let mut state = State::default();
        assert_eq!(when_repeated(&link("ONE"), &state.seen, &all), None);
        for code in ["ONE", "TWO"] {
            note_answer(&mut state, &link(code), Method::Sso, "work-a", &Why::Started);
        }
        assert_eq!(when_repeated(&link("ONE"), &state.seen, &all), Some(gets("work-a", Why::Repeat)), "from an old tab");
        assert_eq!(when_repeated(&link("OTHER"), &state.seen, &all), None, "it belongs to the window that waits");
        let others = [all[1].clone(), facts("work-c", None, None)];
        assert_eq!(when_repeated(&link("ONE"), &state.seen, &others), Some(ask(&["work-b", "work-c"])), "its window is gone");
        // A person was asked: that link is never decided about, whichever window waits by now.
        state.note_link(link("THREE").fingerprint(), None);
        note_answer(&mut state, &link("THREE"), Method::Sso, "work-a", &Why::ChosenByHand);
        assert_eq!(when_repeated(&link("THREE"), &state.seen, &all), Some(ask(&["work-b", "work-a"])));
        assert!(!serde_json::to_string(&state).unwrap().contains("ONE"), "the code itself is not kept");
    }

    #[test]
    fn a_repeated_answer_does_not_end_the_wait_for_the_next() {
        let link = Link::parse("claude://claude.ai/sso-callback?code=OLD").unwrap();
        let mut state = State { intent: Some(("work-b".into(), Local::now())), ..State::default() };
        note_answer(&mut state, &link, Method::Sso, "work-a", &Why::Started);
        assert!(state.intent.is_some(), "the press was for another window");
        let before = state.clone();
        note_answer(&mut state, &link, Method::Sso, "work-b", &Why::Repeat);
        assert_eq!(state, before);
        note_answer(&mut state, &link, Method::Email, "work-b", &Why::Asked);
        assert_eq!(state.intent, None);
    }

    #[test]
    fn a_code_at_an_unknown_address_is_never_given_to_the_last_window() {
        assert_eq!(kind("claude://claude.ai/new-callback?code=x&state=y"), Kind::Code);
        assert_eq!(kind(&format!("claude://claude.ai/new-callback?code=x&session={S}")), Kind::Code);
        let config = Config { profiles: vec![profile("nobody-1"), profile("nobody-2")], ..Config::default() };
        let link = Link::parse("claude://claude.ai/new-callback?code=x&state=y").unwrap();
        assert_eq!(decide(&link, &config, &State::default()), ask(&["nobody-1", "nobody-2"]));
    }

    fn profile(id: &str) -> Profile {
        let dir = std::env::temp_dir().join(format!("perron-sign-ins-{}", std::process::id())).join(id);
        Profile {
            id: id.into(),
            name: id.into(),
            color: "#000000".into(),
            badge: None,
            data_dir: Some(dir.clone()),
            cli_dir: dir,
            account: None,
            org: None,
        }
    }

    #[test]
    fn a_removed_profile_still_gets_what_it_started() {
        let (listed, removed) = (profile("listed"), profile("removed"));
        let config = Config { profiles: vec![listed.clone()], removed: vec![removed.clone()], ..Config::default() };
        let started = |p: &Profile, name: &str, minutes: i64| {
            let at = (Local::now() - Duration::minutes(minutes)).format("%Y-%m-%d %H:%M:%S");
            let line = format!("{at} [info] [Auth] Using system browser for: /sso/authorize\n");
            fs::create_dir_all(p.log_dir()).unwrap();
            fs::write(p.log_dir().join(name), line).unwrap();
        };
        let link = Link::parse("claude://claude.ai/sso-callback?code=x").unwrap();
        let alone = gets("listed", Why::OnlyOne);
        assert_eq!(decide(&link, &config, &State::default()), alone, "a closed one that started nothing is left out");
        // In `main1.log`: the file was changed for a new one just after the start.
        started(&removed, "main1.log", 1);
        fs::write(removed.log_dir().join("main.log"), "a new file\n").unwrap();
        assert_eq!(decide(&link, &config, &State::default()), gets("removed", Why::Started));
        started(&listed, "main.log", 10);
        assert_eq!(decide(&link, &config, &State::default()), ask(&["listed", "removed"]));
        fs::remove_dir_all(removed.data_path()).unwrap();
        fs::remove_dir_all(listed.data_path()).unwrap();
    }

    #[test]
    fn a_log_that_cannot_be_read_is_not_taken_for_an_empty_one() {
        let shut = profile("shut");
        assert!(!facts_for(&shut, &State::default(), None).has_log, "there is none");
        fs::create_dir_all(shut.log_dir()).unwrap();
        fs::write(shut.log_dir().join("main1.log"), "the previous file\n").unwrap();
        assert!(facts_for(&shut, &State::default(), None).has_log);
        // A folder in its place can't be read by anybody.
        fs::create_dir(shut.log_dir().join("main.log")).unwrap();
        assert!(!facts_for(&shut, &State::default(), None).has_log);
        fs::remove_dir_all(shut.data_path()).unwrap();
    }
}
