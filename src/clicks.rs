//! Clicks on Claude's notifications, which Windows takes to the wrong window.
//!
//! To Windows all Claudes are one app. After a click it starts that app with nothing said about whose
//! notification it was, and such a start always belongs to the Claude with the app's own data folder:
//! that one comes forward, or even starts just for this. So Perron looks which notification has gone
//! at that moment. It names its session, the session tells the profile, and that window is shown.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use std::{fs, thread};

use windows::UI::Notifications::ToastNotificationManager;
use windows::core::HSTRING;

use crate::config::{Config, Profile, env_dir};
use crate::lang::tr;
use crate::sessions::{self, Session};
use crate::{claude, links, t, win};

/// The app's name for its notifications, the same for every Claude.
const CLAUDE: &str = "Claude_pzs8sxrjxfjjc!Claude";
/// How often Perron looks whether notifications have changed. It asks for the time of one file.
const LOOK_EVERY: Duration = Duration::from_millis(500);
/// The start that a click causes comes within this time.
const SOON: Duration = Duration::from_secs(3);
/// A start older than this when the notification goes had another reason.
const JUST_BEFORE: Duration = Duration::from_millis(1500);

/// The notifications there are: the session and the tag of each.
type Shown = BTreeSet<(String, String)>;

/// Tells from one look to the next which notification may have been clicked.
#[derive(Default)]
struct Clicks {
    shown: Option<Shown>,
    gone: Option<(String, Instant)>,
}

impl Clicks {
    fn look(&mut self, shown: Shown, now: Instant) {
        let Some(before) = self.shown.replace(shown) else { return };
        let shown = self.shown.iter().flatten();
        let has_new = shown.clone().any(|one| !before.contains(one));
        let gone: BTreeSet<&String> = before.iter().filter(|one| !shown.clone().any(|s| s == *one)).map(|(session, _)| session).collect();
        // Several go when all are cleared away, and an old one goes when a new one needs its place.
        if let (1, false, Some(session)) = (gone.len(), has_new, gone.first()) {
            self.gone = Some(((*session).clone(), now));
        }
    }

    /// The session whose notification has gone a moment ago, and the greatest age of a start that
    /// belongs to it.
    fn candidate(&mut self, now: Instant) -> Option<(String, Duration)> {
        self.gone.take_if(|(_, at)| now.duration_since(*at) > SOON);
        self.gone.as_ref().map(|(session, at)| (session.clone(), now.duration_since(*at) + JUST_BEFORE))
    }
}

/// The session a notification speaks of, if the click has to go to another window than `main`'s.
fn misled<'a>(session: &str, sessions: &'a [Session], main: &str) -> Option<&'a Session> {
    let is_meant = |s: &&Session| s.id == session || s.remote_ids.iter().any(|id| id == session);
    let meant = || sessions.iter().filter(is_meant);
    if meant().any(|s| s.profile.as_deref() == Some(main)) {
        return None;
    }
    meant().max_by_key(|s| (s.is_reachable, s.last_active))
}

fn read() -> windows::core::Result<Shown> {
    let shown = ToastNotificationManager::History()?.GetHistoryWithId(&HSTRING::from(CLAUDE))?;
    let about = |toast: windows::UI::Notifications::ToastNotification| {
        let group = toast.Group().ok()?.to_string();
        Some((group.strip_prefix("session-")?.to_owned(), toast.Tag().ok()?.to_string()))
    };
    Ok(shown.into_iter().filter_map(about).collect())
}

/// When Windows' store of notifications was last written to.
fn written() -> Option<SystemTime> {
    let store: PathBuf = env_dir("LOCALAPPDATA").join(r"Microsoft\Windows\Notifications\wpndatabase.db-wal");
    fs::metadata(store).and_then(|meta| meta.modified()).ok()
}

/// Watches for such clicks for as long as Perron runs.
pub fn follow(config: Arc<Mutex<Config>>) {
    thread::spawn(move || {
        let mut clicks = Clicks::default();
        // Read now: the first reading takes a moment that would be felt after a click.
        let mut index = sessions::Index::default();
        index.refresh(&config.lock().expect("no panics while held").clone());
        let mut last = None;
        let mut handled = None;
        loop {
            let now = written();
            if now != last {
                last = now;
                if let Ok(shown) = read() {
                    clicks.look(shown, Instant::now());
                }
            }
            let Some((session, age)) = clicks.candidate(Instant::now()) else {
                thread::sleep(LOOK_EVERY);
                continue;
            };
            if let Some(start) = win::bare_start(age).filter(|start| Some(*start) != handled) {
                handled = Some(start);
                clicks.gone = None;
                let config = config.lock().expect("no panics while held").clone();
                lead(&config, &index.refresh(&config), &session, start);
            }
            thread::sleep(Duration::from_millis(100));
        }
    });
}

/// Takes the person from the Claude that Windows has started to the one they meant.
fn lead(config: &Config, sessions: &[Session], session: &str, start: u32) {
    let Some(main) = config.profiles.iter().chain(&config.removed).find(|p| p.data_dir.is_none()) else { return };
    let Some(session) = misled(session, sessions, &main.id) else { return };
    let Some(owner) = session.profile.as_deref().and_then(|id| config.get(id)) else { return };
    // One that ran before only gets word of the start, whose process then ends.
    let is_new = win::pid_for_data_dir(&main.data_path()).is_none_or(|pid| pid == start);
    win::count_as_last_input();
    let link = session.link();
    let outcome = match claude::go_to(owner, &link) {
        Ok(()) => tr("click on a notification", "нажатие на уведомление").to_owned(),
        Err(e) => t!("click on a notification, not delivered: {e}", "нажатие на уведомление, не доставлено: {e}"),
    };
    links::journal(&format!("{outcome} → {}  {link}", owner.name));
    stand_back(main, owner, is_new);
    claude::tend(owner);
}

/// Waits for the wrong window, which needs a moment to come, and puts the right one before it. If it
/// was opened by this click only, it is closed again.
fn stand_back(main: &Profile, owner: &Profile, is_new: bool) {
    let end = Instant::now() + Duration::from_secs(if is_new { 20 } else { 5 });
    while Instant::now() < end {
        if claude::window_of(main).is_some_and(|window| is_new || win::is_in_front(window)) {
            win::count_as_last_input();
            claude::window_of(owner).map(win::bring_forward);
            if is_new && let Some(process) = win::pid_for_data_dir(&main.data_path()).and_then(win::Process::open) {
                // Left open, it would sooner or later update Claude, which closes all the others.
                thread::spawn(move || process.ask_to_quit());
            }
            return;
        }
        thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(all: &[(&str, &str)]) -> Shown {
        all.iter().map(|(session, tag)| ((*session).to_owned(), (*tag).to_owned())).collect()
    }

    fn after(looks: &[&[(&str, &str)]]) -> Clicks {
        let mut clicks = Clicks::default();
        looks.iter().for_each(|look| clicks.look(shown(look), Instant::now()));
        clicks
    }

    #[test]
    fn a_notification_that_has_gone_may_have_been_clicked() {
        let now = Instant::now();
        let mut clicks = after(&[&[("a", "idle"), ("b", "idle")], &[("b", "idle")]]);
        let (session, age) = clicks.candidate(now).unwrap();
        assert_eq!((session.as_str(), age), ("a", JUST_BEFORE));
        // The longer it is gone, the older its start may be by now.
        let (_, later) = clicks.candidate(now + Duration::from_secs(2)).unwrap();
        assert!(later > Duration::from_secs(3) && later <= JUST_BEFORE + Duration::from_secs(2), "{later:?}");
        assert_eq!(clicks.candidate(now + SOON + Duration::from_secs(1)), None);
        // One session can have two.
        assert!(after(&[&[("a", "idle"), ("a", "ask")], &[("a", "idle")]]).candidate(now).is_some());
    }

    #[test]
    fn others_go_without_a_click() {
        let now = Instant::now();
        // What was there when Perron started, one that only came, one that stayed.
        assert_eq!(after(&[&[("a", "idle")]]).candidate(now), None);
        assert_eq!(after(&[&[], &[("a", "idle")]]).candidate(now), None);
        assert_eq!(after(&[&[("a", "idle")], &[("a", "idle")]]).candidate(now), None);
        // All cleared away, and an old one that made room.
        assert_eq!(after(&[&[("a", "idle"), ("b", "idle")], &[]]).candidate(now), None);
        assert_eq!(after(&[&[("a", "idle")], &[("b", "idle")]]).candidate(now), None);
    }

    #[test]
    fn the_session_tells_whose_notification_it_was() {
        let session = |id: &str, profile: &str, is_reachable, remote: &[&str]| Session {
            id: id.into(),
            profile: Some(profile.into()),
            title: String::new(),
            folder: PathBuf::new(),
            last_active: 0,
            archived: false,
            transcript_id: None,
            workspace: None,
            remote_ids: remote.iter().map(|id| (*id).to_owned()).collect(),
            is_reachable,
        };
        let all = [
            session("local_1", "main", true, &[]),
            session("local_2", "work", false, &[]),
            session("local_2", "studio", true, &["session_7"]),
        ];
        let owner = |id: &str| misled(id, &all, "main").and_then(|s| s.profile.as_deref());
        assert_eq!(owner("local_2"), Some("studio"));
        assert_eq!(owner("session_7"), Some("studio"));
        // Windows has done right, or nobody knows.
        assert_eq!(owner("local_1"), None);
        assert_eq!(owner("local_3"), None);
    }
}
