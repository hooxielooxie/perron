//! Finds a few typed letters in a text: word starts and letters in a row count most. Also reads
//! what was typed with the wrong keyboard layout on.

/// A text ready to be searched.
#[derive(Clone, Default)]
pub struct Text {
    pub shown: String,
    /// One small letter for each character of `shown`.
    letters: Vec<char>,
    /// Whether a word starts at the character.
    starts: Vec<bool>,
}

impl Text {
    pub fn new(shown: impl Into<String>) -> Self {
        let shown = shown.into();
        let mut before = ' ';
        let starts = shown
            .chars()
            .map(|c| {
                let is_start = c.is_alphanumeric() && (!before.is_alphanumeric() || before.is_lowercase() && c.is_uppercase());
                before = c;
                is_start
            })
            .collect();
        Self { letters: shown.chars().map(fold).collect(), shown, starts }
    }
}

/// Where the typed letters stand in the text, by character, and how well they fit.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fit {
    pub score: i32,
    pub at: Vec<usize>,
}

// What a typed letter adds to the score, by where it stands in the text.
const FIRST: i32 = 10;
const FIRST_INSIDE_A_WORD: i32 = -2;
const IN_A_ROW: i32 = 8;
const NEXT_WORD: i32 = -2;
const SKIPPED: i32 = -4;
const FROM_THE_BEGINNING: i32 = 4;
const WHOLE_WORD: i32 = 3;
/// Letters scattered all over a text score less than this each and are no match.
const LEAST_PER_LETTER: i32 = 3;
/// The letters can't be read so. Far enough from the smallest number that points can be added.
const NONE: i32 = i32::MIN / 2;

/// The words of a query, each as it was typed and as it reads in the other layout.
pub fn words(query: &str) -> Vec<[Vec<char>; 2]> {
    query
        .split_whitespace()
        .map(|word| {
            let small: Vec<char> = word.chars().map(small).collect();
            [small.iter().copied().map(fold).collect(), small.iter().map(|c| fold(other_key(*c))).collect()]
        })
        .collect()
}

/// The best way to read `word` out of `text`, in either layout.
pub fn find(word: &[Vec<char>; 2], text: &Text) -> Option<Fit> {
    /// What was really typed goes before what might have been meant.
    const OTHER_LAYOUT: i32 = -6;
    let [typed, meant] = word;
    let as_typed = place(typed, text);
    let as_meant = place(meant, text).map(|fit| Fit { score: fit.score + OTHER_LAYOUT, ..fit });
    as_typed.into_iter().chain(as_meant).max_by_key(|fit| fit.score)
}

fn place(word: &[char], text: &Text) -> Option<Fit> {
    let mut rest = text.letters.iter();
    if word.is_empty() || !word.iter().all(|c| rest.any(|l| l == c)) {
        return None;
    }
    let count = text.letters.len();
    // For each typed letter: the best score with it at each place, and where the one before it stands.
    let mut steps: Vec<Vec<(i32, usize)>> = Vec::with_capacity(word.len());
    for (i, letter) in word.iter().enumerate() {
        let mut row = vec![(NONE, 0); count];
        // A letter inside a word may only follow one of the same word: the rest is chance.
        let (mut best_before, mut best_in_word) = ((NONE, 0), (NONE, 0));
        for at in 0..count {
            if text.starts[at] {
                best_in_word = (NONE, 0);
            }
            if i > 0 && at > 0 {
                let before = (steps[i - 1][at - 1].0, at - 1);
                best_before = if before.0 > best_before.0 { before } else { best_before };
                if !text.starts[at] && before.0 > best_in_word.0 {
                    best_in_word = before;
                }
            }
            if text.letters[at] != *letter {
                continue;
            }
            let is_start = text.starts[at];
            row[at] = if i == 0 {
                let beginning = if at == 0 { FROM_THE_BEGINNING } else { 0 };
                (beginning + if is_start { FIRST } else { FIRST_INSIDE_A_WORD }, 0)
            } else {
                let apart = if is_start { (best_before.0 + NEXT_WORD, best_before.1) } else { (best_in_word.0 + SKIPPED, best_in_word.1) };
                let in_a_row = at.checked_sub(1).map_or((NONE, 0), |before| (steps[i - 1][before].0 + IN_A_ROW, before));
                if in_a_row.0 >= apart.0 { in_a_row } else { apart }
            };
        }
        steps.push(row);
    }

    let ends_a_word = |at: usize| text.letters.get(at + 1).is_none_or(|next| !next.is_alphanumeric());
    let score_at = |at: usize| steps[word.len() - 1][at].0 + if ends_a_word(at) { WHOLE_WORD } else { 0 };
    // Of equals, the one nearest to the beginning.
    let last = (0..count).rev().max_by_key(|at| score_at(*at))?;
    let score = score_at(last);
    if score < LEAST_PER_LETTER * word.len() as i32 {
        return None;
    }
    let mut at = vec![last; word.len()];
    for i in (1..word.len()).rev() {
        at[i - 1] = steps[i][at[i]].1;
    }
    Some(Fit { score, at })
}

fn small(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// Letters that people type for one another become one.
fn fold(c: char) -> char {
    match small(c) {
        'ё' => 'е',
        c => c,
    }
}

/// What the same key types in the other layout, Russian or QWERTY.
fn other_key(c: char) -> char {
    const LATIN: &str = "qwertyuiop[]asdfghjkl;'zxcvbnm,.`";
    const RUSSIAN: &str = "йцукенгшщзхъфывапролджэячсмитьбюё";
    let across = |from: &str, to: &str| from.chars().zip(to.chars()).find(|(key, _)| *key == c).map(|(_, other)| other);
    across(LATIN, RUSSIAN).or_else(|| across(RUSSIAN, LATIN)).unwrap_or(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fit(query: &str, text: &str) -> Option<Fit> {
        find(&words(query)[0], &Text::new(text))
    }

    fn score(query: &str, text: &str) -> i32 {
        fit(query, text).map_or(NONE, |fit| fit.score)
    }

    #[test]
    fn the_start_of_a_word_beats_its_middle() {
        assert!(score("log", "Show the log") > score("log", "Catalog of parts"));
        assert!(score("set", "Settings") > score("set", "Reset the page"));
    }

    #[test]
    fn letters_in_a_row_beat_letters_apart() {
        assert!(score("lim", "Limits") > score("lim", "Look into maps"));
    }

    #[test]
    fn first_letters_of_words_find_a_title() {
        assert_eq!(fit("flr", "Fix the login redirect").map(|fit| fit.at), Some(vec![0, 8, 14]));
        assert_eq!(fit("ps", "PageSpeed").map(|fit| fit.at), Some(vec![0, 4]));
    }

    #[test]
    fn a_missed_letter_is_forgiven_but_scattered_ones_are_not() {
        assert!(fit("stngs", "Settings").is_some());
        assert_eq!(fit("tnr", "Fix the login redirect"), None);
        assert_eq!(fit("x", "Fix the login redirect"), None);
    }

    #[test]
    fn russian_is_searched_in_any_case_and_with_or_without_yo() {
        assert!(fit("ЕЩЕ", "Показать ещё").is_some());
        assert!(fit("тёмн", "Тема: темная").is_some());
    }

    #[test]
    fn the_wrong_layout_finds_the_same() {
        assert_eq!(fit("ыуеештпы", "Settings").map(|fit| fit.at.len()), Some(8));
        assert_eq!(fit("yfcnhjqrb", "Настройки").map(|fit| fit.at.len()), Some(9));
        assert!(score("settings", "Settings") > score("ыуеештпы", "Settings"));
    }

    #[test]
    fn marks_stand_on_characters_not_bytes() {
        assert_eq!(fit("вход", "Починить вход").map(|fit| fit.at), Some(vec![9, 10, 11, 12]));
    }
}
