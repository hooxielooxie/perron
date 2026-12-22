//! What each session is doing now: Claude at work, or an answer that waits for the person.
//! Read from the end of the transcript, which Claude Code writes while it works.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::Value;

use crate::limits::{self, Point};
use crate::sessions::{self, Session};

/// A transcript that has been still for longer belongs to a session that was stopped halfway.
const STILL_AT_WORK: Duration = Duration::from_secs(15 * 60);
/// For how long a finished answer is worth pointing out.
const FRESH: Duration = Duration::from_secs(60 * 60);
/// Enough for the last messages, except for a giant tool result; the next message brings it back.
const TAIL: u64 = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    Working,
    /// Claude has answered or asks something.
    YourTurn,
}

struct Seen {
    path: PathBuf,
    len: u64,
    says: Option<Activity>,
    /// When a limit stopped it last, once that was passed on.
    refused_at: Option<i64>,
}

/// Remembers the files, so that only transcripts that have grown are read again.
#[derive(Default)]
pub struct Live {
    seen: HashMap<String, Seen>,
    refusals: Vec<(String, Point)>,
}

impl Live {
    /// The sessions with something going on, by id. Old sessions are not even looked at.
    pub fn look(&mut self, sessions: &[Session]) -> HashMap<String, Activity> {
        let now = SystemTime::now();
        // With room to spare: the app's own time of a session can lag behind the transcript.
        let since = now.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().saturating_sub(4 * FRESH);
        let recent = sessions.iter().filter(|s| s.last_active >= since.as_millis() as i64);
        recent
            .filter_map(|s| Some((s.id.clone(), self.look_at(s.transcript_id.as_deref()?, s.workspace.as_deref(), now)?)))
            .collect()
    }

    /// Limits that have stopped a session since this was last asked, with the workspace of each.
    pub fn take_refusals(&mut self) -> Vec<(String, Point)> {
        std::mem::take(&mut self.refusals)
    }

    fn look_at(&mut self, transcript: &str, workspace: Option<&str>, now: SystemTime) -> Option<Activity> {
        if !self.seen.contains_key(transcript) {
            let path = sessions::transcript_path(transcript)?;
            self.seen.insert(transcript.to_owned(), Seen { path, len: 0, says: None, refused_at: None });
        }
        let seen = self.seen.get_mut(transcript)?;
        let Ok(meta) = fs::metadata(&seen.path) else {
            self.seen.remove(transcript);
            return None;
        };
        if meta.len() != seen.len {
            seen.len = meta.len();
            let text = tail(&seen.path).unwrap_or_default();
            seen.says = last_word(&text).or(seen.says);
            if let (Some(workspace), Some(point)) = (workspace, last_refusal(&text))
                && seen.refused_at.replace(point.at) != Some(point.at)
            {
                self.refusals.push((workspace.to_owned(), point));
            }
        }
        let age = now.duration_since(meta.modified().ok()?).unwrap_or_default();
        seen.says.filter(|says| age < if *says == Activity::Working { STILL_AT_WORK } else { FRESH })
    }
}

fn tail(path: &Path) -> std::io::Result<String> {
    let mut file = File::open(path)?;
    let from = file.metadata()?.len().saturating_sub(TAIL);
    file.seek(SeekFrom::Start(from))?;
    let mut bytes = Vec::new();
    file.take(TAIL).read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn last_refusal(text: &str) -> Option<Point> {
    let mut lines = text.lines().rev().filter(|line| line.contains(r#""quotaLimits""#));
    lines.find_map(|line| limits::refusal(&serde_json::from_str(line).ok()?))
}

/// Whose turn it is after the last message in this end of a transcript.
fn last_word(text: &str) -> Option<Activity> {
    text.lines().rev().find_map(|line| {
        // Most lines are the program's own notes; parsing them all would be wasted.
        if !line.contains(r#""role""#) {
            return None;
        }
        let entry: Value = serde_json::from_str(line).ok()?;
        if entry["isSidechain"] == true || entry["isMeta"] == true {
            return None;
        }
        let message = &entry["message"];
        match entry["type"].as_str()? {
            "user" => Some(if leaves_nothing_to_do(&message["content"]) { Activity::YourTurn } else { Activity::Working }),
            "assistant" if message["stop_reason"] == "tool_use" => {
                Some(if asks_the_person(&message["content"]) { Activity::YourTurn } else { Activity::Working })
            }
            "assistant" if message["stop_reason"].is_null() => Some(Activity::Working),
            "assistant" => Some(Activity::YourTurn),
            _ => None,
        }
    })
}

fn asks_the_person(content: &Value) -> bool {
    let calls = content.as_array().into_iter().flatten().filter(|part| part["type"] == "tool_use");
    calls.filter_map(|call| call["name"].as_str()).any(|name| matches!(name, "AskUserQuestion" | "ExitPlanMode"))
}

/// Pressing Escape leaves a note instead of an answer, and commands such as `/model` leave only
/// their own output.
fn leaves_nothing_to_do(content: &Value) -> bool {
    const NOTES: [&str; 3] = ["[Request interrupted by user", "<local-command-stdout>", "<local-command-stderr>"];
    let is_note = |text: &Value| text.as_str().is_some_and(|text| NOTES.iter().any(|note| text.starts_with(note)));
    is_note(content) || content.as_array().into_iter().flatten().any(|part| is_note(&part["text"]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(lines: &[&str]) -> Option<Activity> {
        last_word(&lines.join("\n"))
    }

    const ASKED: &str = r#"{"type":"user","message":{"role":"user","content":"Fix it"}}"#;
    const RUNS: &str = r#"{"type":"assistant","message":{"role":"assistant","stop_reason":"tool_use","content":[{"type":"tool_use","name":"Bash"}]}}"#;
    const DONE: &str = r#"{"type":"assistant","message":{"role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":"Done"}]}}"#;

    #[test]
    fn a_request_means_work_until_the_answer_ends() {
        assert_eq!(after(&[ASKED]), Some(Activity::Working));
        assert_eq!(after(&[ASKED, RUNS]), Some(Activity::Working));
        assert_eq!(after(&[ASKED, RUNS, DONE]), Some(Activity::YourTurn));
        assert_eq!(after(&[DONE, ASKED]), Some(Activity::Working));
        assert_eq!(after(&[]), None);
    }

    #[test]
    fn a_question_and_an_interruption_wait_for_the_person() {
        let question = RUNS.replace("Bash", "AskUserQuestion");
        assert_eq!(after(&[ASKED, &question]), Some(Activity::YourTurn));
        let stopped = r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user]"}]}}"#;
        assert_eq!(after(&[RUNS, stopped]), Some(Activity::YourTurn));
    }

    #[test]
    fn the_output_of_a_command_leaves_nothing_to_wait_for() {
        let command = r#"{"type":"user","message":{"role":"user","content":"<command-name>/model</command-name>"}}"#;
        let output = r#"{"type":"user","message":{"role":"user","content":"<local-command-stdout>Set</local-command-stdout>"}}"#;
        assert_eq!(after(&[DONE, command]), Some(Activity::Working));
        assert_eq!(after(&[DONE, command, output]), Some(Activity::YourTurn));
    }

    #[test]
    fn helpers_and_notes_do_not_count() {
        let helper = DONE.replace(r#""type":"assistant","#, r#""type":"assistant","isSidechain":true,"#);
        let note = r#"{"type":"last-prompt","lastPrompt":"\"role\""}"#;
        assert_eq!(after(&[RUNS, &helper, note, "cut in the mid"]), Some(Activity::Working));
    }

    #[test]
    fn a_long_quiet_transcript_says_nothing() {
        let file = std::env::temp_dir().join(format!("perron-live-{}.jsonl", std::process::id()));
        fs::write(&file, RUNS).unwrap();
        let mut live = Live::default();
        live.seen.insert("a".into(), Seen { path: file.clone(), len: 0, says: None, refused_at: None });
        let now = SystemTime::now();
        assert_eq!(live.look_at("a", None, now), Some(Activity::Working));
        assert_eq!(live.look_at("a", None, now + Duration::from_secs(16 * 60)), None);
        fs::write(&file, format!("{RUNS}\n{DONE}")).unwrap();
        assert_eq!(live.look_at("a", None, now + Duration::from_secs(16 * 60)), Some(Activity::YourTurn));
        fs::remove_file(file).unwrap();
    }

    #[test]
    fn a_limit_that_stopped_a_session_is_passed_on_once() {
        let file = std::env::temp_dir().join(format!("perron-refused-{}.jsonl", std::process::id()));
        let refused = r#"{"type":"assistant","timestamp":"2026-03-03T10:00:00Z","quotaLimits":{"status":"rejected","resetsAt":1772541000,"rateLimitType":"five_hour"},"message":{"role":"assistant","stop_reason":"stop_sequence","content":[]}}"#;
        fs::write(&file, format!("{ASKED}\n{refused}")).unwrap();
        let mut live = Live::default();
        live.seen.insert("a".into(), Seen { path: file.clone(), len: 0, says: None, refused_at: None });
        live.look_at("a", Some("work"), SystemTime::now());
        let told = live.take_refusals();
        assert!(matches!(&told[..], [(workspace, point)] if workspace == "work" && point.five_hours == Some(100.0)));
        // More is written after it, and the old line is still in sight.
        fs::write(&file, format!("{ASKED}\n{refused}\n{ASKED}")).unwrap();
        assert_eq!(live.look_at("a", Some("work"), SystemTime::now()), Some(Activity::Working));
        assert!(live.take_refusals().is_empty());
        fs::remove_file(file).unwrap();
    }
}
