//! Names of the workspaces the windows are signed in to.
//!
//! The app keeps only a workspace's id in its settings. The name is in the page's own storage:
//! IndexedDB, a LevelDB folder with values packed by Snappy. Perron reads from it the names of the
//! ids it asks about and nothing else, and remembers them, so a change of that format costs only
//! the names of new workspaces.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::claude;
use crate::config::{Config, perron_dir, write_json};

type Known = BTreeMap<String, String>;

#[derive(Default)]
pub struct Names {
    known: Known,
    looked: Option<Instant>,
}

impl Names {
    pub fn load() -> Self {
        let known = fs::read(path()).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
        Self { known, looked: None }
    }

    pub fn known(&self) -> &Known {
        &self.known
    }

    pub fn get(&self, org: Option<&str>) -> Option<&str> {
        shown(&self.known, org)
    }

    /// For a single answer: looks only when a name is missing.
    pub fn complete(config: &Config) -> Self {
        let mut names = Self::load();
        if names.lacks(&in_use(config)) {
            names.refresh(config);
        }
        names
    }

    fn lacks(&self, wanted: &BTreeSet<String>) -> bool {
        wanted.iter().any(|org| !self.known.contains_key(org))
    }

    /// Looks for the names of the workspaces in use: once per run, to notice a rename, and then
    /// only while one is missing.
    pub fn refresh(&mut self, config: &Config) {
        let wanted = in_use(config);
        if self.looked.is_some_and(|at| !self.lacks(&wanted) || at.elapsed() < Duration::from_secs(60)) {
            return;
        }
        self.looked = Some(Instant::now());
        let mut found = Known::new();
        for profile in &config.profiles {
            if let Some(cli) = claude::read_cli_account(&profile.cli_state_file())
                && let (Some(org), Some(name)) = (cli.org, cli.org_name)
            {
                found.insert(org, name);
            }
            found.append(&mut names_in(&profile.data_path(), &wanted));
        }
        found.retain(|org, _| wanted.contains(org));
        // A personal workspace is named after its owner's email: no name to show, and no text to keep.
        for name in found.values_mut().filter(|name| name.contains('@')) {
            name.clear();
        }
        let before = self.known.clone();
        self.known.append(&mut found);
        if self.known != before {
            let _ = write_json(&path(), &self.known);
        }
    }
}

pub fn shown<'a>(known: &'a Known, org: Option<&str>) -> Option<&'a str> {
    known.get(org?).map(String::as_str).filter(|name| !name.is_empty())
}

fn in_use(config: &Config) -> BTreeSet<String> {
    config.profiles.iter().filter_map(|p| claude::read_identity(&p.data_path()).org).collect()
}

fn path() -> PathBuf {
    perron_dir().join("workspaces.json")
}

fn names_in(data_dir: &Path, wanted: &BTreeSet<String>) -> Known {
    let storage = data_dir.join("IndexedDB");
    let mut found = Known::new();
    let mut look = |value: &[u8]| {
        for org in wanted {
            if let Some(name) = name_of(value, org) {
                found.insert(org.clone(), name);
            }
        }
    };
    // From the oldest to the newest, so that a new name replaces the old one.
    for file in files(&storage.join("https_claude.ai_0.indexeddb.leveldb"), "ldb") {
        table_values(&fs::read(file).unwrap_or_default(), &mut |value| look(&unpack(value)));
    }
    for file in files(&storage.join("https_claude.ai_0.indexeddb.blob"), "") {
        look(&unpack(&fs::read(file).unwrap_or_default()));
    }
    for file in files(&storage.join("https_claude.ai_0.indexeddb.leveldb"), "log") {
        for record in log_records(&fs::read(file).unwrap_or_default()) {
            batch_values(&record, &mut |value| look(&unpack(value)));
        }
    }
    found
}

/// Files with this extension in `dir` and below, the oldest first. Big ones hold no names.
fn files(dir: &Path, extension: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut dirs = vec![dir.to_owned()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let (path, Ok(meta)) = (entry.path(), entry.metadata()) else { continue };
            if meta.is_dir() {
                dirs.push(path);
            } else if path.extension().unwrap_or_default() == extension && meta.len() < 32 << 20 {
                out.push((meta.modified().ok(), path));
            }
        }
    }
    out.sort();
    out.into_iter().map(|(_, path)| path).collect()
}

/// Finds `uuid: "<org>", name: "…"` in a value the page stored (V8's serialization).
fn name_of(value: &[u8], org: &str) -> Option<String> {
    let mark = [b"\"\x04uuid\"\x24", org.as_bytes(), b"\"\x04name"].concat();
    let at = value.windows(mark.len()).rposition(|w| w == mark)? + mark.len();
    let rest = &value[at..];
    let mut i = 1;
    // Two-byte text is aligned with a zero byte in front.
    if rest.first() == Some(&0) {
        i += 1;
    }
    let kind = *rest.get(i - 1)?;
    let size = varint(rest, &mut i)?;
    let text = rest.get(i..i.checked_add(size)?)?;
    let name = match kind {
        b'"' => text.iter().map(|&b| char::from(b)).collect(),
        b'c' => {
            let units: Vec<u16> = text.as_chunks().0.iter().map(|p| u16::from_le_bytes(*p)).collect();
            String::from_utf16(&units).ok()?
        }
        _ => return None,
    };
    let is_name = !name.trim().is_empty() && name.chars().count() <= 120 && !name.chars().any(char::is_control);
    is_name.then_some(name)
}

/// Undoes the page storage's own compression, if this value has it.
fn unpack(value: &[u8]) -> Vec<u8> {
    // What the browser puts in front of a value that it has compressed.
    const PACKED: [u8; 3] = [0xff, 0x11, 0x02];
    let start = value.windows(3).take(24).position(|w| w == PACKED);
    start.and_then(|at| unsnap(&value[at + 3..])).unwrap_or_else(|| value.to_vec())
}

fn unsnap(packed: &[u8]) -> Option<Vec<u8>> {
    // The size comes from the file: refuse one that makes no sense before reserving it.
    let size = snap::raw::decompress_len(packed).ok()?;
    (size < 64 << 20).then(|| snap::raw::Decoder::new().decompress_vec(packed).ok()).flatten()
}

fn varint(bytes: &[u8], at: &mut usize) -> Option<usize> {
    let mut value = 0u64;
    for shift in (0..64).step_by(7) {
        let byte = *bytes.get(*at)?;
        *at += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte < 0x80 {
            return usize::try_from(value).ok();
        }
    }
    None
}

fn sized<'a>(bytes: &'a [u8], at: &mut usize) -> Option<&'a [u8]> {
    let size = varint(bytes, at)?;
    let part = bytes.get(*at..at.checked_add(size)?)?;
    *at += size;
    Some(part)
}

/// LevelDB's log: 32 KB blocks of pieces, a record being one piece or first, middle… and last.
fn log_records(log: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut open = Vec::new();
    for block in log.chunks(32 * 1024) {
        let mut rest = block;
        while let [_, _, _, _, low, high, kind @ 1..=4, tail @ ..] = rest {
            let Some((piece, next)) = tail.split_at_checked(usize::from(u16::from_le_bytes([*low, *high]))) else { break };
            rest = next;
            if matches!(kind, 1 | 2) {
                open.clear();
            }
            open.extend_from_slice(piece);
            if matches!(kind, 1 | 4) {
                out.push(std::mem::take(&mut open));
            }
        }
    }
    out
}

/// One log record is a batch of writes: 12 bytes of header, then keys with values and deletions.
fn batch_values(batch: &[u8], look: &mut dyn FnMut(&[u8])) -> Option<()> {
    let mut at = 12;
    while let Some(kind) = batch.get(at) {
        at += 1;
        sized(batch, &mut at)?;
        if *kind == 1 {
            look(sized(batch, &mut at)?);
        }
    }
    Some(())
}

/// LevelDB's table: a footer points to the index, the index to blocks of keys and values.
fn table_values(table: &[u8], look: &mut dyn FnMut(&[u8])) -> Option<()> {
    let footer = table.get(table.len().checked_sub(48)?..)?;
    let mut at = 0;
    varint(footer, &mut at)?;
    varint(footer, &mut at)?;
    let index = block(table, footer, &mut at)?;
    block_values(&index, &mut |place| {
        if let Some(data) = block(table, place, &mut 0) {
            block_values(&data, look);
        }
    })
}

fn block(table: &[u8], place: &[u8], at: &mut usize) -> Option<Vec<u8>> {
    let start = varint(place, at)?;
    let end = start.checked_add(varint(place, at)?)?;
    let data = table.get(start..end)?;
    if *table.get(end)? == 1 { unsnap(data) } else { Some(data.to_vec()) }
}

fn block_values(block: &[u8], look: &mut dyn FnMut(&[u8])) -> Option<()> {
    let restarts = u32::from_le_bytes(block.last_chunk::<4>()?.to_owned()) as usize;
    let entries = block.get(..block.len().checked_sub(4 + restarts.checked_mul(4)?)?)?;
    let mut at = 0;
    while at < entries.len() {
        varint(entries, &mut at)?;
        let key = varint(entries, &mut at)?;
        let value = varint(entries, &mut at)?;
        at = at.checked_add(key)?;
        look(entries.get(at..at.checked_add(value)?)?);
        at += value;
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORG: &str = "01234567-89ab-4def-8123-456789abcdef";

    fn stored(name: &[u8]) -> Vec<u8> {
        [b"o\"\x04uuid\"\x24", ORG.as_bytes(), b"\"\x04name", name, b"\"\x08settingso"].concat()
    }

    /// As the page packs it, behind the version bytes the browser puts in front.
    fn packed(value: &[u8]) -> Vec<u8> {
        [&[7, 0xff, 0x11, 0x02][..], &snap::raw::Encoder::new().compress_vec(value).unwrap()].concat()
    }

    fn put(out: &mut Vec<u8>, mut n: usize) {
        while n >= 0x80 {
            out.push(n as u8 | 0x80);
            n >>= 7;
        }
        out.push(n as u8);
    }

    fn log_of(value: &[u8]) -> Vec<u8> {
        let mut batch = vec![0; 12];
        batch.extend([0, 1, b'x', 1, 1, b'k']);
        put(&mut batch, value.len());
        batch.extend(value);
        let mut out = Vec::new();
        let pieces: Vec<&[u8]> = batch.chunks(32 * 1024 - 7).collect();
        for (i, piece) in pieces.iter().enumerate() {
            let kind = match (i, i + 1 == pieces.len()) {
                (0, true) => 1,
                (0, false) => 2,
                (_, false) => 3,
                (_, true) => 4,
            };
            out.extend([0; 4]);
            out.extend((piece.len() as u16).to_le_bytes());
            out.push(kind);
            out.extend(*piece);
        }
        out
    }

    fn table_of(value: &[u8]) -> Vec<u8> {
        let block = |value: &[u8]| {
            let mut out = vec![0, 1];
            put(&mut out, value.len());
            out.push(b'k');
            out.extend(value);
            out.extend([0, 0, 0, 0, 1, 0, 0, 0]);
            out
        };
        let data = snap::raw::Encoder::new().compress_vec(&block(value)).unwrap();
        let mut place = vec![0];
        put(&mut place, data.len());
        let index = block(&place);
        let mut footer = vec![0, 0];
        put(&mut footer, data.len() + 5);
        put(&mut footer, index.len());
        footer.resize(48, 0);
        [data, vec![1, 0, 0, 0, 0], index, vec![0; 5], footer].concat()
    }

    fn found_in(records: Vec<Vec<u8>>) -> Option<String> {
        let mut name = None;
        for record in records {
            batch_values(&record, &mut |v| name = name_of(&unpack(v), ORG));
        }
        name
    }

    #[test]
    fn a_name_is_found_in_every_kind_of_file() {
        let value = stored(b"\"\x08Workshop");
        assert_eq!(found_in(log_records(&log_of(&packed(&value)))).as_deref(), Some("Workshop"));
        // Too long for one block, and hard to compress.
        let noise: Vec<u8> = (0..90_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        let long = packed(&[&noise[..], &value].concat());
        assert_eq!(found_in(log_records(&log_of(&long))).as_deref(), Some("Workshop"));
        let mut name = None;
        table_values(&table_of(&packed(&value)), &mut |v| name = name_of(&unpack(v), ORG));
        assert_eq!(name.as_deref(), Some("Workshop"));
    }

    #[test]
    fn a_name_may_be_in_any_language() {
        let text: Vec<u8> = "Отдел".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let wide = |front: &[u8]| stored(&[front, &[b'c', text.len() as u8], &text].concat());
        assert_eq!(name_of(&wide(&[]), ORG).as_deref(), Some("Отдел"));
        assert_eq!(name_of(&wide(&[0]), ORG).as_deref(), Some("Отдел"));
        assert_eq!(name_of(&wide(&[]), "fedcba98-7654-4210-8fed-cba987654321"), None);
    }

    #[test]
    fn broken_files_are_harmless() {
        let whole = [log_of(&packed(&stored(b"\"\x08Workshop"))), table_of(&stored(b"\"\x08Workshop"))];
        for file in whole {
            for cut in 0..file.len() {
                for bytes in [&file[..cut], &file[cut..]] {
                    found_in(log_records(bytes));
                    table_values(bytes, &mut |v| drop(name_of(&unpack(v), ORG)));
                }
            }
        }
    }
}
