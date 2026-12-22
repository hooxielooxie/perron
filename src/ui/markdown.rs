//! The little of Markdown that Claude's answers use, split into pieces the reader can draw.

#[derive(Debug, PartialEq)]
pub enum Piece {
    Heading(Vec<Span>),
    Text(Vec<Span>),
    /// A point of a list: how deep it stands, its mark and its words.
    Item(usize, String, Vec<Span>),
    Quote(Vec<Span>),
    Code(String),
    /// Aligned with spaces, for a monospace face.
    Table(String),
    Rule,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Plain,
    Strong,
    Slanted,
    Code,
}

#[derive(Debug, PartialEq)]
pub struct Span {
    pub kind: Kind,
    pub text: String,
}

impl Piece {
    /// The words as they are shown.
    pub fn words(&self) -> String {
        match self {
            Self::Heading(spans) | Self::Text(spans) | Self::Item(_, _, spans) | Self::Quote(spans) => {
                spans.iter().map(|span| span.text.as_str()).collect()
            }
            Self::Code(text) | Self::Table(text) => text.clone(),
            Self::Rule => String::new(),
        }
    }
}

/// The mark and the words of a list's point.
fn item(line: &str) -> Option<(String, &str)> {
    if let Some(rest) = ["- ", "* ", "+ "].iter().find_map(|mark| line.strip_prefix(mark)) {
        return Some(("•".into(), rest.trim_start()));
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    if !(1..=4).contains(&digits) {
        return None;
    }
    let rest = line[digits..].strip_prefix(". ").or_else(|| line[digits..].strip_prefix(") "))?;
    Some((format!("{}.", &line[..digits]), rest.trim_start()))
}

fn heading(line: &str) -> Option<&str> {
    let marks = line.bytes().take_while(|b| *b == b'#').count();
    (1..=6).contains(&marks).then(|| line[marks..].strip_prefix(' ')).flatten().map(str::trim)
}

fn is_rule(line: &str) -> bool {
    let line = line.trim();
    line.len() >= 3 && ['-', '*', '_'].iter().any(|mark| line.chars().all(|c| c == *mark))
}

pub fn split(text: &str) -> Vec<Piece> {
    enum Open {
        Nothing,
        Text(String),
        Item(usize, String, String),
        Quote(String),
        Table(Vec<String>),
    }
    fn close(open: &mut Open, out: &mut Vec<Piece>) {
        match std::mem::replace(open, Open::Nothing) {
            Open::Nothing => {}
            Open::Text(text) => out.push(Piece::Text(spans(&text))),
            Open::Item(depth, mark, text) => out.push(Piece::Item(depth, mark, spans(&text))),
            Open::Quote(text) => out.push(Piece::Quote(spans(&text))),
            Open::Table(rows) => out.push(Piece::Table(table(&rows))),
        }
    }
    let mut out = Vec::new();
    let mut open = Open::Nothing;
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let bare = line.trim_start();
        let indent = line.len() - bare.len();
        if let Some(fence) = ["```", "~~~"].into_iter().find(|fence| bare.starts_with(fence)) {
            close(&mut open, &mut out);
            let inside = lines.by_ref().take_while(|line| !line.trim_start().starts_with(fence));
            // A block inside a list is indented as a whole.
            let code: Vec<&str> = inside.map(|line| line.get(indent.min(line.len() - line.trim_start().len())..).unwrap_or(line)).collect();
            out.push(Piece::Code(code.join("\n")));
        } else if bare.trim().is_empty() {
            close(&mut open, &mut out);
        } else if is_rule(line) {
            close(&mut open, &mut out);
            out.push(Piece::Rule);
        } else if let Some(words) = heading(bare) {
            close(&mut open, &mut out);
            out.push(Piece::Heading(spans(words)));
        } else if let Some((mark, words)) = item(bare) {
            close(&mut open, &mut out);
            open = Open::Item((indent / 2).min(4), mark, words.to_owned());
        } else if bare.starts_with('|') {
            if let Open::Table(rows) = &mut open {
                rows.push(bare.to_owned());
            } else {
                close(&mut open, &mut out);
                open = Open::Table(vec![bare.to_owned()]);
            }
        } else if let Some(words) = bare.strip_prefix('>') {
            let words = words.trim();
            if let Open::Quote(text) = &mut open {
                *text += "\n";
                *text += words;
            } else {
                close(&mut open, &mut out);
                open = Open::Quote(words.to_owned());
            }
        } else {
            match &mut open {
                Open::Text(text) | Open::Item(_, _, text) | Open::Quote(text) => {
                    *text += "\n";
                    *text += bare;
                }
                Open::Nothing | Open::Table(_) => {
                    close(&mut open, &mut out);
                    open = Open::Text(bare.to_owned());
                }
            }
        }
    }
    close(&mut open, &mut out);
    out
}

/// Lines up the columns of a table.
fn table(rows: &[String]) -> String {
    let words = |cell: &str| spans(cell.trim()).into_iter().map(|span| span.text).collect::<String>();
    let is_ruler = |row: &&String| !row.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '));
    let cells: Vec<Vec<String>> =
        rows.iter().filter(is_ruler).map(|row| row.trim().trim_matches('|').split('|').map(words).collect()).collect();
    let columns = cells.iter().map(Vec::len).max().unwrap_or(0);
    let width = |i: usize| cells.iter().filter_map(|row| row.get(i)).map(|cell| cell.chars().count()).max().unwrap_or(0);
    let widths: Vec<usize> = (0..columns).map(width).collect();
    let line = |row: &Vec<String>| {
        let padded: Vec<String> = row.iter().zip(&widths).map(|(cell, width)| format!("{cell:<width$}")).collect();
        padded.join("   ").trim_end().to_owned()
    };
    cells.iter().map(line).collect::<Vec<_>>().join("\n")
}

/// Takes the marks out of a line of text and says how each part of it looks.
pub fn spans(text: &str) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    let mut plain = String::new();
    let mut rest = text;
    let mut before = ' ';
    while let Some(letter) = rest.chars().next() {
        if let Some((kind, inside, length)) = marked(rest, before) {
            push(&mut out, Kind::Plain, &std::mem::take(&mut plain));
            match kind {
                Kind::Code => push(&mut out, Kind::Code, inside),
                // Code inside bold text stays code.
                _ => spans(inside).into_iter().for_each(|span| {
                    push(&mut out, if span.kind == Kind::Plain { kind } else { span.kind }, &span.text);
                }),
            }
            rest = &rest[length..];
            before = '*';
            continue;
        }
        let is_escape = letter == '\\' && rest[1..].starts_with(|c: char| c.is_ascii_punctuation());
        if is_escape {
            rest = &rest[1..];
        }
        let Some(shown) = rest.chars().next() else { break };
        plain.push(shown);
        before = shown;
        rest = &rest[shown.len_utf8()..];
    }
    push(&mut out, Kind::Plain, &plain);
    out
}

fn push(out: &mut Vec<Span>, kind: Kind, text: &str) {
    match out.last_mut() {
        _ if text.is_empty() => {}
        Some(last) if last.kind == kind => last.text += text,
        _ => out.push(Span { kind, text: text.to_owned() }),
    }
}

/// What is marked at the very start of `text`: how, the words inside, and how long it all is.
fn marked(text: &str, before: char) -> Option<(Kind, &str, usize)> {
    if let Some(after) = text.strip_prefix('[') {
        let middle = after.find("](").filter(|at| !after[..*at].contains(['\n', '[']))?;
        let end = after[middle..].find(')')?;
        return Some((Kind::Plain, &after[..middle], 1 + middle + end + 1));
    }
    for (mark, kind) in [("``", Kind::Code), ("`", Kind::Code), ("**", Kind::Strong), ("__", Kind::Strong), ("*", Kind::Slanted), ("_", Kind::Slanted)] {
        let Some(after) = text.strip_prefix(mark) else { continue };
        let end = after.find(mark).filter(|end| *end > 0)?;
        let inside = &after[..end];
        let length = mark.len() * 2 + end;
        if kind != Kind::Code {
            // `2 * 3 * 4` and `snake_case_name` are no marks.
            let is_open = !inside.starts_with(char::is_whitespace) && !inside.ends_with(char::is_whitespace);
            let is_apart = !before.is_alphanumeric() && !text[length..].starts_with(char::is_alphanumeric);
            if !is_open || (!is_apart && mark != "**") || inside.contains("\n\n") {
                return None;
            }
        }
        return Some((kind, if kind == Kind::Code { inside.trim_matches('`') } else { inside }, length));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(words: &str) -> Vec<Span> {
        vec![Span { kind: Kind::Plain, text: words.into() }]
    }

    #[test]
    fn an_answer_falls_into_pieces() {
        let answer = "# Plan\nFirst\nsecond\n\n- one\n  - two\n1. three\nmore\n\n---\n> said\n```rust\nfn a() {}\n\n  b\n```\nend";
        assert_eq!(
            split(answer),
            [
                Piece::Heading(text("Plan")),
                Piece::Text(text("First\nsecond")),
                Piece::Item(0, "•".into(), text("one")),
                Piece::Item(1, "•".into(), text("two")),
                Piece::Item(0, "1.".into(), text("three\nmore")),
                Piece::Rule,
                Piece::Quote(text("said")),
                Piece::Code("fn a() {}\n\n  b".into()),
                Piece::Text(text("end")),
            ]
        );
    }

    #[test]
    fn code_that_was_cut_off_is_still_code() {
        assert_eq!(split("```\nя"), [Piece::Code("я".into())]);
        assert_eq!(split("  ```\n  a\n b\n  ```"), [Piece::Code("a\nb".into())]);
    }

    #[test]
    fn columns_stand_under_each_other() {
        assert_eq!(split("| a | b |\n|---|:-:|\n| `long` | c |"), [Piece::Table("a      b\nlong   c".into())]);
    }

    #[test]
    fn marks_become_looks() {
        let shown = |line: &str| spans(line).into_iter().map(|s| (s.kind, s.text)).collect::<Vec<_>>();
        assert_eq!(
            shown("Run `a_b` **now, `x`** or *never*"),
            [
                (Kind::Plain, "Run ".into()),
                (Kind::Code, "a_b".into()),
                (Kind::Plain, " ".into()),
                (Kind::Strong, "now, ".into()),
                (Kind::Code, "x".into()),
                (Kind::Plain, " or ".into()),
                (Kind::Slanted, "never".into()),
            ]
        );
        for same in ["2 * 3 * 4", "snake_case_name", "a ** b", "`open", "[x] done", "конец\\"] {
            assert_eq!(shown(same), [(Kind::Plain, same.to_owned())], "{same}");
        }
        assert_eq!(shown(r"\*a\* [the page](http://x/y)"), [(Kind::Plain, "*a* the page".into())]);
    }
}
