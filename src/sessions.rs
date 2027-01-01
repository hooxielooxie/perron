//! Claude Code sessions of every profile: finding them and reading what was said.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::claude;
use crate::config::{Config, claude_dir};
use crate::lang::tr;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Session {
    /// The desktop app's id (`local_…`), or the transcript's for a terminal session.
    pub id: String,
    /// `None` for a terminal session: terminals share one history.
    pub profile: Option<String>,
    pub title: String,
    pub folder: PathBuf,
    /// Milliseconds since 1970.
    pub last_active: i64,
    pub archived: bool,
    #[serde(skip)]
    pub transcript_id: Option<String>,
    /// The id of the workspace whose limits it uses, if only one can be meant.
    #[serde(skip)]
    pub workspace: Option<String>,
    /// The ids it goes by when it is used from another device. Claude's notifications name these too.
    #[serde(skip)]
    pub remote_ids: Vec<String>,
    /// In the account and workspace the window is signed in to now.
    pub is_reachable: bool,
}

impl Session {
    /// Claude Desktop's own address of a Claude Code session.
    pub fn link(&self) -> String {
        format!("claude://claude.ai/epitaxy/{}", self.id)
    }
}

/// The few fields Perron needs from the app's session file.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    session_id: String,
    cli_session_id: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    origin_cwd: Option<PathBuf>,
    #[serde(default)]
    cwd: Option<PathBuf>,
    #[serde(default)]
    last_activity_at: i64,
    #[serde(default)]
    is_archived: bool,
    /// A list of ids. Read loosely: a session must not be missing because of these.
    #[serde(default)]
    bridge_session_ids: Value,
}

impl Record {
    fn remote_ids(&self) -> Vec<String> {
        self.bridge_session_ids.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect()
    }
}

/// Session files are large and rarely change, so each is parsed once per change.
#[derive(Default)]
pub struct Index {
    files: HashMap<PathBuf, (SystemTime, Option<Record>)>,
}

fn subdirs(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .collect()
}

impl Index {
    /// Every session in the desktop windows, the most recent first.
    pub fn refresh(&mut self, config: &Config) -> Vec<Session> {
        let mut best: HashMap<(String, String), Session> = HashMap::new();
        let mut seen = HashSet::new();
        // The workspaces that have a record of each conversation.
        let mut homes: HashMap<String, HashSet<String>> = HashMap::new();
        for profile in &config.profiles {
            let data = profile.data_path();
            let now = claude::read_identity(&data);
            for account in subdirs(&data.join("claude-code-sessions")) {
                for org in subdirs(&account) {
                    let is_reachable = account.file_name().and_then(|n| n.to_str()) == now.account.as_deref()
                        && org.file_name().and_then(|n| n.to_str()) == now.org.as_deref();
                    for entry in fs::read_dir(&org).into_iter().flatten().flatten() {
                        let path = entry.path();
                        let name = entry.file_name();
                        let name = name.to_string_lossy();
                        if !name.starts_with("local_") || !name.ends_with(".json") {
                            continue;
                        }
                        let Ok(modified) = entry.metadata().and_then(|m| m.modified()) else { continue };
                        seen.insert(path.clone());
                        let cached = self.files.get(&path).filter(|(at, _)| *at == modified);
                        let record = match cached {
                            Some((_, record)) => record.clone(),
                            None => {
                                let record = fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Record>(&b).ok());
                                self.files.insert(path, (modified, record.clone()));
                                record
                            }
                        };
                        let Some(r) = record else { continue };
                        let remote_ids = r.remote_ids();
                        let workspace = org.file_name().and_then(|n| n.to_str()).map(str::to_owned);
                        if let (Some(transcript), Some(workspace)) = (&r.cli_session_id, &workspace) {
                            homes.entry(transcript.clone()).or_default().insert(workspace.clone());
                        }
                        let session = Session {
                            id: r.session_id,
                            profile: Some(profile.id.clone()),
                            title: r.title.filter(|t| !t.trim().is_empty()).unwrap_or_else(|| tr("Untitled", "Без названия").into()),
                            folder: r.origin_cwd.or(r.cwd).unwrap_or_default(),
                            last_active: r.last_activity_at,
                            archived: r.is_archived,
                            transcript_id: r.cli_session_id,
                            workspace,
                            remote_ids,
                            is_reachable,
                        };
                        // One window can hold a session under several workspaces.
                        let key = (profile.id.clone(), session.id.clone());
                        let rank = |s: &Session| (s.is_reachable, s.last_active);
                        if best.get(&key).is_none_or(|old| rank(&session) > rank(old)) {
                            best.insert(key, session);
                        }
                    }
                }
            }
        }
        self.files.retain(|path, _| seen.contains(path));
        let mut all: Vec<Session> = best.into_values().collect();
        for session in &mut all {
            let is_shared = session.transcript_id.as_ref().and_then(|id| homes.get(id)).is_some_and(|homes| homes.len() > 1);
            session.workspace.take_if(|_| is_shared);
        }
        all.sort_by(|a, b| b.last_active.cmp(&a.last_active).then_with(|| a.id.cmp(&b.id)));
        all
    }
}

pub fn matches(session: &Session, query: &str) -> bool {
    let haystack = fold(&format!("{} {} {}", session.title, session.folder.display(), session.id));
    words(query).iter().all(|word| haystack.contains(word))
}

/// Text as search compares it: in small letters, ё as е.
pub fn fold(text: &str) -> String {
    text.to_lowercase().replace('ё', "е")
}

/// The words of a query, ready to compare.
pub fn words(query: &str) -> Vec<String> {
    fold(query).split_whitespace().map(str::to_owned).collect()
}

/// Where the folded `words` stand in `text`, in order and without overlaps.
pub fn find_words(text: &str, words: &[String]) -> Vec<Range<usize>> {
    let mut folded = String::with_capacity(text.len());
    // For every byte of the folded text, the letter of the original it comes from.
    let mut origin = Vec::with_capacity(text.len());
    for (at, letter) in text.char_indices() {
        for low in letter.to_lowercase() {
            folded.push(if low == 'ё' { 'е' } else { low });
            origin.resize(folded.len(), at);
        }
    }
    let mut found: Vec<Range<usize>> = Vec::new();
    for word in words.iter().filter(|w| !w.is_empty()) {
        for (at, _) in folded.match_indices(word.as_str()) {
            let last = origin[at + word.len() - 1];
            found.push(origin[at]..last + text[last..].chars().next().map_or(0, char::len_utf8));
        }
    }
    found.sort_by_key(|range| (range.start, range.end));
    let mut apart: Vec<Range<usize>> = Vec::with_capacity(found.len());
    for range in found {
        match apart.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => apart.push(range),
        }
    }
    apart
}

/// The profile whose window has this session: signed in to its workspace, then the most recent.
pub fn owner(config: &Config, id: &str) -> Option<String> {
    let all = Index::default().refresh(config);
    let mine = |s: &&Session| s.id == id || s.transcript_id.as_deref() == Some(id);
    all.iter().filter(mine).max_by_key(|s| (s.is_reachable, s.last_active))?.profile.clone()
}

fn projects() -> PathBuf {
    claude_dir().join("projects")
}

/// Sessions started in a terminal in the last month. The desktop app doesn't list these.
pub fn terminal_sessions(known: &[Session]) -> Vec<Session> {
    let month_ago = SystemTime::now() - std::time::Duration::from_secs(30 * 24 * 3600);
    let known: HashSet<&str> = known.iter().filter_map(|s| s.transcript_id.as_deref()).collect();
    let mut out = Vec::new();
    for dir in subdirs(&projects()) {
        for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let Some(id) = path.file_stem().and_then(|s| s.to_str()) else { continue };
            if path.extension().is_none_or(|e| e != "jsonl") || known.contains(id) {
                continue;
            }
            let Ok(modified) = entry.metadata().and_then(|m| m.modified()) else { continue };
            if modified < month_ago {
                continue;
            }
            let Some((title, folder)) = terminal_heading(&path) else { continue };
            let last_active = modified.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
            out.push(Session {
                id: id.to_owned(),
                profile: None,
                title,
                folder,
                last_active,
                archived: false,
                transcript_id: Some(id.to_owned()),
                workspace: None,
                remote_ids: Vec::new(),
                is_reachable: true,
            });
        }
    }
    out
}

/// The first prompt and folder of a terminal session; `None` for sessions programs started.
fn terminal_heading(path: &Path) -> Option<(String, PathBuf)> {
    let head = BufReader::new(File::open(path).ok()?.take(256 * 1024));
    head.lines().map_while(Result::ok).filter(|line| line.contains(r#""entrypoint":"cli""#)).find_map(|line| {
        let entry: Value = serde_json::from_str(&line).ok()?;
        if entry["entrypoint"] != "cli" || entry["type"] != "user" || entry["isMeta"] == true {
            return None;
        }
        let text = message_text(&entry["message"]["content"], false);
        let title = text.lines().find(|l| !l.trim().is_empty() && !l.starts_with('<'))?;
        Some((clip(title.trim(), 80), PathBuf::from(entry["cwd"].as_str().unwrap_or_default())))
    })
}

fn clip(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text.to_owned(),
    }
}

/// The words of a message, plus one line per tool call when `with_tools`.
fn message_text(content: &Value, with_tools: bool) -> String {
    if let Some(text) = content.as_str() {
        return text.to_owned();
    }
    let parts = content.as_array().into_iter().flatten().filter_map(|part| match part["type"].as_str()? {
        "text" => part["text"].as_str().map(str::to_owned),
        "tool_use" if with_tools => {
            Some(format!("[{}: {}]", part["name"].as_str().unwrap_or("tool"), tool_about(part)))
        }
        _ => None,
    });
    parts.collect::<Vec<_>>().join("\n")
}

/// What a tool call is about, in one short line.
fn tool_about(call: &Value) -> String {
    let input = &call["input"];
    let about = ["description", "file_path", "command", "pattern", "prompt", "query"].iter().find_map(|key| input[key].as_str());
    clip(about.unwrap_or_default(), 120)
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Message {
    pub from: &'static str,
    pub at: String,
    pub text: String,
}

fn parse_message(line: &str, max_chars: usize) -> Option<Message> {
    let entry: Value = serde_json::from_str(line).ok()?;
    let from = match entry["type"].as_str()? {
        "user" => "user",
        "assistant" => "assistant",
        _ => return None,
    };
    if entry["isMeta"] == true || entry["isSidechain"] == true {
        return None;
    }
    let text = message_text(&entry["message"]["content"], true);
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let at = entry["timestamp"].as_str().unwrap_or_default().to_owned();
    Some(Message { from, at, text: clip(text, max_chars) })
}

/// The last `count` messages of a transcript. Reads from the end: transcripts can be very large.
pub fn read_last(path: &Path, count: usize, max_chars: usize) -> std::io::Result<Vec<Message>> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    let mut window = 2 * 1024 * 1024;
    loop {
        let from = len.saturating_sub(window);
        file.seek(SeekFrom::Start(from))?;
        let mut bytes = Vec::new();
        (&mut file).take(window).read_to_end(&mut bytes)?;
        let text = String::from_utf8_lossy(&bytes);
        // The first line is cut in the middle unless the window starts the file.
        let lines = text.lines().skip(usize::from(from > 0));
        let mut messages: Vec<Message> = lines.filter_map(|l| parse_message(l, max_chars)).collect();
        if messages.len() >= count || from == 0 || window >= 128 * 1024 * 1024 {
            let extra = messages.len().saturating_sub(count);
            messages.drain(..extra);
            return Ok(messages);
        }
        window *= 4;
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Text(String),
    Tool { name: String, about: String },
}

/// One entry of a conversation, for reading on the screen.
#[derive(Clone, Debug, PartialEq)]
pub struct Turn {
    /// Where its line starts in the transcript; names the turn.
    pub offset: u64,
    pub is_person: bool,
    pub at: Option<DateTime<Local>>,
    pub parts: Vec<Part>,
}

/// A stretch of a conversation.
#[derive(Debug, Default)]
pub struct Page {
    pub turns: Vec<Turn>,
    /// Where the stretch starts; 0 when there is nothing before it.
    pub from: u64,
}

/// What the person typed, without the notes programs put into their messages.
fn typed(text: &str) -> Option<String> {
    let between = |text: &str, tag: &str| {
        let start = text.find(&format!("<{tag}>"))? + tag.len() + 2;
        let end = text[start..].find(&format!("</{tag}>"))? + start;
        Some(text[start..end].trim().to_owned())
    };
    if let Some(command) = between(text, "command-name") {
        let args = between(text, "command-args").unwrap_or_default();
        return Some(format!("{command} {args}").trim().to_owned());
    }
    let mut rest = text.to_owned();
    for tag in ["system-reminder", "local-command-stdout", "local-command-stderr", "local-command-caveat", "task-notification"] {
        let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
        while let Some(start) = rest.find(&open) {
            let end = rest[start..].find(&close).map_or(rest.len(), |at| start + at + close.len());
            rest.replace_range(start..end, "");
        }
    }
    let rest = rest.trim();
    (!rest.is_empty()).then(|| rest.to_owned())
}

fn parse_turn(line: &[u8], offset: u64) -> Option<Turn> {
    let entry: Value = serde_json::from_slice(line).ok()?;
    let is_person = match entry["type"].as_str()? {
        "user" => true,
        "assistant" => false,
        _ => return None,
    };
    if ["isMeta", "isSidechain", "isCompactSummary"].iter().any(|key| entry[key] == true) {
        return None;
    }
    let words = |text: &str| {
        let text = if is_person { typed(text)? } else { text.trim().to_owned() };
        (!text.is_empty()).then(|| Part::Text(clip(&text, 40_000)))
    };
    let content = &entry["message"]["content"];
    let parts: Vec<Part> = match content.as_str() {
        Some(text) => words(text).into_iter().collect(),
        None => content
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|part| match part["type"].as_str()? {
                "text" => words(part["text"].as_str()?),
                "tool_use" => Some(Part::Tool { name: part["name"].as_str().unwrap_or("tool").to_owned(), about: tool_about(part) }),
                _ => None,
            })
            .collect(),
    };
    let at = entry["timestamp"].as_str().and_then(|at| DateTime::parse_from_rfc3339(at).ok()).map(|at| at.with_timezone(&Local));
    (!parts.is_empty()).then_some(Turn { offset, is_person, at, parts })
}

/// The turns in about `size` bytes of a transcript before `end`, whole lines only.
fn turns_before(file: &mut File, end: u64, size: u64) -> io::Result<Page> {
    let mut from = end.saturating_sub(size);
    file.seek(SeekFrom::Start(from))?;
    let mut bytes = Vec::new();
    file.take(end - from).read_to_end(&mut bytes)?;
    let mut lines = bytes.as_slice();
    if from > 0 {
        let Some(cut) = lines.iter().position(|b| *b == b'\n') else { return Ok(Page { turns: Vec::new(), from: end }) };
        lines = &lines[cut + 1..];
        from += cut as u64 + 1;
    }
    let mut offset = from;
    let mut turns = Vec::new();
    for line in lines.split(|b| *b == b'\n') {
        turns.extend(parse_turn(line, offset));
        offset += line.len() as u64 + 1;
    }
    Ok(Page { turns, from })
}

/// The part of a conversation that ends at `end` (its last part without one). It reaches back at
/// least to `reach`, where given. Only as much of the file is read as that takes.
pub fn read_page(path: &Path, end: Option<u64>, reach: Option<u64>) -> io::Result<Page> {
    const ENOUGH: usize = 40;
    const MOST: u64 = 64 * 1024 * 1024;
    let mut file = File::open(path)?;
    let end = match end {
        Some(end) => end,
        None => file.metadata()?.len(),
    };
    let mut size = 512 * 1024;
    loop {
        let mut page = turns_before(&mut file, end, size)?;
        let has_reached = reach.is_none_or(|at| page.from <= at);
        if page.from == 0 || (page.turns.len() >= ENOUGH && has_reached) || size >= MOST {
            // One line longer than all this holds no words worth going on for.
            if page.from == end {
                page.from = 0;
            }
            return Ok(page);
        }
        size *= 4;
    }
}

/// Goes through a whole conversation, however long, line by line.
pub fn read_all(path: &Path) -> io::Result<Vec<Turn>> {
    let mut file = BufReader::new(File::open(path)?);
    let (mut turns, mut line, mut offset) = (Vec::new(), Vec::new(), 0);
    while file.read_until(b'\n', &mut line)? > 0 {
        turns.extend(parse_turn(&line, offset));
        offset += line.len() as u64;
        line.clear();
    }
    Ok(turns)
}

/// Where the last turn that `is_wanted` starts, of those before `end`.
pub fn find_last(path: &Path, end: u64, is_wanted: impl Fn(&Turn) -> bool) -> io::Result<Option<u64>> {
    let mut file = BufReader::new(File::open(path)?.take(end));
    let (mut found, mut line, mut offset) = (None, Vec::new(), 0);
    while file.read_until(b'\n', &mut line)? > 0 {
        if parse_turn(&line, offset).is_some_and(|turn| is_wanted(&turn)) {
            found = Some(offset);
        }
        offset += line.len() as u64;
        line.clear();
    }
    Ok(found)
}

/// A place in a conversation where the searched words are.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    /// The turn's offset in the transcript.
    pub offset: u64,
    /// The line around the words.
    pub context: String,
}

/// The conversations' words, kept while their files don't change.
#[derive(Default)]
pub struct Texts {
    files: HashMap<PathBuf, (SystemTime, Vec<(u64, String)>)>,
    size: usize,
}

impl Texts {
    /// Looks for all the folded `words` in the last megabytes of a transcript.
    pub fn search(&mut self, path: &Path, words: &[String]) -> Option<Hit> {
        const WINDOW: u64 = 4 * 1024 * 1024;
        const KEPT: usize = 64 * 1024 * 1024;
        let modified = fs::metadata(path).and_then(|m| m.modified()).ok()?;
        if self.files.get(path).is_none_or(|(at, _)| *at != modified) {
            let mut file = File::open(path).ok()?;
            let end = file.metadata().ok()?.len();
            let page = turns_before(&mut file, end, WINDOW).ok()?;
            let texts: Vec<(u64, String)> = page
                .turns
                .into_iter()
                .flat_map(|turn| turn.parts.into_iter().map(move |part| (turn.offset, part)))
                .filter_map(|(offset, part)| match part {
                    Part::Text(text) => Some((offset, text)),
                    Part::Tool { .. } => None,
                })
                .collect();
            if self.size > KEPT {
                self.files.clear();
                self.size = 0;
            }
            let size = |texts: &[(u64, String)]| texts.iter().map(|(_, text)| text.len()).sum::<usize>();
            self.size += size(&texts);
            if let Some((_, old)) = self.files.insert(path.to_owned(), (modified, texts)) {
                self.size -= size(&old);
            }
        }
        best_hit(&self.files.get(path)?.1, words)
    }
}

/// The latest message with the most of the words, if the conversation has all of them.
fn best_hit(texts: &[(u64, String)], words: &[String]) -> Option<Hit> {
    let mut is_seen = vec![false; words.len()];
    let mut best: Option<(usize, &(u64, String))> = None;
    for message in texts.iter().rev() {
        let folded = fold(&message.1);
        let mut count = 0;
        for (word, is_seen) in words.iter().zip(&mut is_seen) {
            if folded.contains(word) {
                *is_seen = true;
                count += 1;
            }
        }
        if count > best.map_or(0, |(most, _)| most) {
            best = Some((count, message));
        }
        if count == words.len() {
            break;
        }
    }
    let (_, (offset, text)) = best.filter(|_| is_seen.iter().all(|seen| *seen))?;
    Some(Hit { offset: *offset, context: context(text, words) })
}

/// The line where the words first stand, from a little before them.
fn context(text: &str, words: &[String]) -> String {
    let first = find_words(text, words).first().map_or(0, |range| range.start);
    let line = text[..first].rfind('\n').map_or(0, |at| at + 1);
    let before = &text[line..first];
    let far = before.char_indices().rev().nth(48).map(|(at, _)| at);
    // Starts at a whole word.
    let start = far.map(|at| before[at..].find(' ').map_or(first, |space| line + at + space + 1));
    let rest = text[start.unwrap_or(line)..].lines().next().unwrap_or_default().trim();
    format!("{}{}", if start.is_some() { "…" } else { "" }, clip(rest, 200))
}

/// Every transcript on this computer, by its id.
pub fn transcripts() -> HashMap<String, PathBuf> {
    let files = subdirs(&projects()).into_iter().flat_map(|dir| fs::read_dir(dir).into_iter().flatten().flatten());
    files
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e == "jsonl"))
        .filter_map(|path| Some((path.file_stem()?.to_str()?.to_owned(), path)))
        .collect()
}

pub fn transcript_path(transcript_id: &str) -> Option<PathBuf> {
    if !crate::links::is_session_id(transcript_id) {
        return None;
    }
    let file = format!("{transcript_id}.jsonl");
    subdirs(&projects())
        .into_iter()
        .map(|dir| dir.join(&file))
        .filter(|path| path.is_file())
        .max_by_key(|path| fs::metadata(path).and_then(|m| m.modified()).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strange_remote_ids_do_not_hide_a_session() {
        let ids = |more: &str| {
            let record: Record = serde_json::from_str(&format!(r#"{{"sessionId":"local_1"{more}}}"#)).unwrap();
            record.remote_ids()
        };
        assert_eq!(ids(r#","bridgeSessionIds":["session_1","session_2"]"#), ["session_1", "session_2"]);
        for strange in ["", r#","bridgeSessionIds":null"#, r#","bridgeSessionIds":{"a":1}"#, r#","bridgeSessionIds":[7]"#] {
            assert!(ids(strange).is_empty(), "{strange}");
        }
    }

    #[test]
    fn messages_keep_words_and_tool_calls_only() {
        let user = r#"{"type":"user","timestamp":"t1","message":{"content":"Привет"}}"#;
        assert_eq!(parse_message(user, 100), Some(Message { from: "user", at: "t1".into(), text: "Привет".into() }));
        let call = r#"{"type":"assistant","timestamp":"t2","message":{"content":[{"type":"thinking","thinking":"hm"},{"type":"text","text":"Смотрю"},{"type":"tool_use","name":"Read","input":{"file_path":"a.rs"}}]}}"#;
        assert_eq!(parse_message(call, 100).unwrap().text, "Смотрю\n[Read: a.rs]");
        for skipped in [
            r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"x"}]}}"#,
            r#"{"type":"user","isMeta":true,"message":{"content":"x"}}"#,
            r#"{"type":"summary","summary":"x"}"#,
            "not json",
        ] {
            assert_eq!(parse_message(skipped, 100), None, "{skipped}");
        }
    }

    #[test]
    fn clipping_counts_letters_not_bytes() {
        assert_eq!(clip("Привет, мир", 6), "Привет…");
        assert_eq!(clip("Привет", 6), "Привет");
    }

    #[test]
    fn only_the_last_messages_are_read() {
        let path = std::env::temp_dir().join(format!("perron-read-{}.jsonl", std::process::id()));
        let line = |i: usize| format!(r#"{{"type":"user","timestamp":"{i}","message":{{"content":"{i}{}"}}}}"#, "x".repeat(3000));
        let text: Vec<String> = (0..1500).map(line).collect();
        fs::write(&path, text.join("\n")).unwrap();
        let last = read_last(&path, 3, 10).unwrap();
        assert_eq!(last.iter().map(|m| m.at.as_str()).collect::<Vec<_>>(), ["1497", "1498", "1499"]);
        assert_eq!(read_last(&path, 1400, 10).unwrap().len(), 1400);
        assert_eq!(read_last(&path, 5000, 10).unwrap().len(), 1500);
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_conversation_is_read_page_by_page() {
        let path = std::env::temp_dir().join(format!("perron-page-{}.jsonl", std::process::id()));
        let line = |i: usize| format!(r#"{{"type":"user","message":{{"content":"{i} {}"}}}}"#, "я".repeat(8000));
        let text: Vec<String> = (0..100).map(line).collect();
        fs::write(&path, text.join("\n") + "\n").unwrap();
        let number = |turn: &Turn| match &turn.parts[0] {
            Part::Text(text) => text.split(' ').next().unwrap().parse::<usize>().unwrap(),
            Part::Tool { .. } => unreachable!(),
        };
        let mut seen = Vec::new();
        let mut end = None;
        loop {
            let page = read_page(&path, end, None).unwrap();
            seen.splice(0..0, page.turns.iter().map(number));
            if page.from == 0 {
                break;
            }
            end = Some(page.from);
        }
        assert_eq!(seen, (0..100).collect::<Vec<_>>());
        let whole = read_all(&path).unwrap();
        assert_eq!(whole.len(), 100);
        let far = read_page(&path, None, Some(whole[3].offset)).unwrap();
        assert!(far.turns.contains(&whole[3]));
        let starts = |turn: &Turn| number(turn) % 10 == 3;
        assert_eq!(find_last(&path, whole[50].offset, starts).unwrap(), Some(whole[43].offset));
        assert_eq!(find_last(&path, whole[3].offset, starts).unwrap(), None);
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn only_what_the_person_typed_is_theirs() {
        assert_eq!(typed("<system-reminder>x</system-reminder>\nHello").as_deref(), Some("Hello"));
        assert_eq!(typed("<system-reminder>cut"), None);
        assert_eq!(typed("<command-name>/review</command-name><command-args>12</command-args>").as_deref(), Some("/review 12"));
        assert_eq!(typed("a < b").as_deref(), Some("a < b"));
    }

    #[test]
    fn words_are_found_in_any_case() {
        let text = "Ёлка и ГИРЛЯНДА, ёлка";
        let found: Vec<&str> = find_words(text, &words("елка гирлянда")).into_iter().map(|r| &text[r]).collect();
        assert_eq!(found, ["Ёлка", "ГИРЛЯНДА", "ёлка"]);
        assert_eq!(find_words("aaa", &words("aa a")), [0..3]);
        assert_eq!(find_words("İx", &words("x")), [2..3]);
    }

    #[test]
    fn a_hit_needs_every_word_somewhere_in_the_conversation() {
        let long = "Сначала было много всяких слов и ещё немного, а потом наконец нашлась нужная ссылка в отчёте\nend";
        let texts = vec![(1, "report first".to_owned()), (2, long.to_owned()), (3, "nothing".to_owned())];
        let hit = best_hit(&texts, &words("ссылка")).unwrap();
        assert_eq!((hit.offset, hit.context.as_str()), (2, "…и ещё немного, а потом наконец нашлась нужная ссылка в отчёте"));
        assert_eq!(best_hit(&texts, &words("ссылка report")).unwrap().offset, 2);
        assert!(best_hit(&texts, &words("ссылка missing")).is_none());
    }

    #[test]
    fn a_conversation_that_grows_is_counted_once() {
        let path = std::env::temp_dir().join(format!("perron-texts-{}.jsonl", std::process::id()));
        let line = r#"{"type":"user","message":{"content":"hello"}}"#;
        let mut texts = Texts::default();
        for count in 1..=3 {
            fs::write(&path, vec![line; count].join("\n")).unwrap();
            // Two writes within one tick of the clock would look like none.
            texts.files.values_mut().for_each(|(modified, _)| *modified = SystemTime::UNIX_EPOCH);
            assert!(texts.search(&path, &words("hello")).is_some());
            assert_eq!(texts.size, count * "hello".len());
        }
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_transcript_id_cannot_name_another_file() {
        assert!(transcript_path(r"..\..\secret").is_none());
        assert!(transcript_path("*").is_none());
    }

    #[test]
    fn a_session_on_record_in_two_workspaces_counts_for_neither() {
        let data = std::env::temp_dir().join(format!("perron-homes-{}", std::process::id()));
        let record = |workspace: &str, id: &str| {
            let dir = data.join("claude-code-sessions/account").join(workspace);
            fs::create_dir_all(&dir).unwrap();
            let text = format!(r#"{{"sessionId":"local_{id}","cliSessionId":"{id}","lastActivityAt":1}}"#);
            fs::write(dir.join(format!("local_{id}.json")), text).unwrap();
        };
        record("one", "a");
        record("one", "b");
        record("two", "b");
        let mut config = Config::first_run();
        config.profiles.truncate(1);
        config.profiles[0].data_dir = Some(data.clone());
        let all = Index::default().refresh(&config);
        let workspace = |id: &str| all.iter().find(|s| s.transcript_id.as_deref() == Some(id)).unwrap().workspace.clone();
        assert_eq!((workspace("a"), workspace("b")), (Some("one".into()), None));
        fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn search_needs_every_word() {
        let s = Session {
            id: "local_x".into(),
            profile: None,
            title: "Сад: план посадки".into(),
            folder: r"C:\a\Garden".into(),
            last_active: 0,
            archived: false,
            transcript_id: None,
            workspace: None,
            remote_ids: Vec::new(),
            is_reachable: true,
        };
        assert!(matches(&s, "САД garden"));
        assert!(!matches(&s, "сад огород"));
        assert!(matches(&s, ""));
    }
}
