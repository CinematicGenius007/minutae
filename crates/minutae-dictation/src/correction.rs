//! Correction detector (DIC-22): compares the text Minutae inserted with the
//! text after the user edited it, and proposes lexicon entries for edits that
//! look like fixed misrecognitions ("kubernetis" → "Kubernetes",
//! "post hog" → "PostHog").
//!
//! Pure text in, candidates out: no platform code, no storage. The caller
//! records each candidate as a pending learned entry
//! (`Store::record_learned_candidate`), and promotion rules (DIC-23) decide
//! when it becomes active.
//!
//! The rules, in order:
//! 1. Word-level diff (longest common subsequence on letters and digits,
//!    ignoring case and punctuation, so punctuation-only edits are no change).
//! 2. Reject everything when more than half the original words changed: that
//!    is a rewrite, not a fix.
//! 3. Each run of changed words is one candidate, so multi-word names stay
//!    whole ("git hub actions" → "GitHub Actions"). Only 1–3 words on each
//!    side; pure insertions and deletions are ignored.
//! 4. Reject numbers, dates and times on either side.
//! 5. Reject when the heard text is ordinary English ([`is_common_word`]) or
//!    the new text is ordinary English in ordinary casing. This is also what
//!    rejects synonyms ("big" → "large") and homophones ("their" → "there").
//! 6. A case-only change counts only for unusual casing: inner capitals or a
//!    short acronym ("posthog" → "PostHog", "aws" → "AWS"), never a capital
//!    first letter.
//! 7. Require spelling similarity: `1 - edit distance / longer length` of the
//!    squashed forms must be at least [`MIN_SIMILARITY`].
//!
//! A candidate is a spelling when cleanup will fix the heard form from the
//! spelling alone (same letters, or a close fuzzy match); otherwise it is a
//! heard → phrase replacement.

use crate::common_words::is_common_word;
use crate::postprocess::{affixes, fuzzy_score, levenshtein, squash};

/// Lowest spelling similarity for a learned correction. Prior work started
/// at 0.65. On the measured set in the tests
/// (`similarity_threshold_separates_the_measured_set`) real misrecognitions
/// score 0.625 ("my sequel" → "MySQL") to 0.923, and name swaps score 0.0 to
/// 0.538 ("cooper netties" → "Kubernetes", which a spelling rule cannot fix
/// safely anyway). 0.6 keeps every misrecognition and drops every swap;
/// 0.65 would lose "my sequel" → "MySQL".
pub const MIN_SIMILARITY: f32 = 0.6;

/// Most words on either side of one correction.
pub const MAX_WORDS: usize = 3;

/// Texts longer than this are not diffed (the diff is quadratic).
const MAX_TEXT_WORDS: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CorrectionKind {
    /// Teach the spelling: vocabulary for the decoder and cleanup.
    Spelling,
    /// Replace `heard` with `phrase` after transcription.
    Replacement,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorrectionCandidate {
    pub kind: CorrectionKind,
    /// The text the user wanted, e.g. "PostHog".
    pub phrase: String,
    /// Lowercase heard text; only for replacements.
    pub heard: Option<String>,
}

/// Candidate lexicon entries from one edit of inserted text.
pub fn detect_corrections(original: &str, edited: &str) -> Vec<CorrectionCandidate> {
    let (before, after) = (words(original), words(edited));
    if before.is_empty()
        || after.is_empty()
        || before.len() > MAX_TEXT_WORDS
        || after.len() > MAX_TEXT_WORDS
    {
        return Vec::new();
    }
    let ops = align(&before, &after);
    let matched = ops
        .iter()
        .filter(|op| matches!(op, Op::Same | Op::Case))
        .count();
    let changed = (before.len() - matched).max(after.len() - matched);
    if changed * 2 > before.len() {
        return Vec::new();
    }

    let mut out: Vec<CorrectionCandidate> = Vec::new();
    for group in groups(&ops, &after) {
        if let Some(candidate) = judge(
            &before[group.before.0..group.before.1],
            &after[group.after.0..group.after.1],
        ) && !out.contains(&candidate)
        {
            out.push(candidate);
        }
    }
    out
}

/// Learned phrases the user changed back in one edit (DIC-23).
///
/// `learned` holds the phrases of learned entries that could have written
/// `original`. A phrase counts as changed back when a run of changed words
/// in the original contains it and the edit puts other words in its place
/// ("ship PostHog" → "ship post hog"). Deleting the words outright is not a
/// revert, and neither is a rewrite of more than half the text. Matching
/// ignores punctuation; a capitals-only change counts ("PostHog" →
/// "Posthog"), because the entry exists to set those capitals.
pub fn detect_reverts<'a>(original: &str, edited: &str, learned: &'a [String]) -> Vec<&'a str> {
    let (before, after) = (words(original), words(edited));
    if learned.is_empty()
        || before.is_empty()
        || after.is_empty()
        || before.len() > MAX_TEXT_WORDS
        || after.len() > MAX_TEXT_WORDS
    {
        return Vec::new();
    }
    let ops = align(&before, &after);
    let matched = ops
        .iter()
        .filter(|op| matches!(op, Op::Same | Op::Case))
        .count();
    if (before.len() - matched).max(after.len() - matched) * 2 > before.len() {
        return Vec::new();
    }
    // Touching runs join, so a learned name split across a respelt word and
    // a lowercased one ("GitHub Actions" → "git hub actions") is one run.
    let mut merged: Vec<Group> = Vec::new();
    for g in groups(&ops, &after) {
        match merged.last_mut() {
            Some(last) if last.before.1 == g.before.0 && last.after.1 == g.after.0 => {
                last.before.1 = g.before.1;
                last.after.1 = g.after.1;
            }
            _ => merged.push(g),
        }
    }
    let runs: Vec<(Vec<&str>, Vec<&str>)> = merged
        .into_iter()
        .filter(|g| g.before.0 < g.before.1 && g.after.0 < g.after.1)
        .map(|g| {
            (
                texts(&before[g.before.0..g.before.1]),
                texts(&after[g.after.0..g.after.1]),
            )
        })
        .collect();
    let mut out: Vec<&str> = Vec::new();
    for phrase in learned {
        let wanted: Vec<String> = words(phrase).into_iter().map(|w| w.text).collect();
        if wanted.is_empty() || out.contains(&phrase.as_str()) {
            continue;
        }
        let exact = |ws: &[&str]| {
            ws.windows(wanted.len())
                .any(|window| window.iter().zip(&wanted).all(|(a, b)| *a == b.as_str()))
        };
        if runs.iter().any(|(was, now)| exact(was) && !exact(now)) {
            out.push(phrase);
        }
    }
    out
}

/// What one saved edit of a dictation teaches (DIC-24).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EditLessons {
    /// Fixes to record as learned sightings.
    pub candidates: Vec<CorrectionCandidate>,
    /// Learned phrases the edit changed back.
    pub reverted: Vec<String>,
}

/// Everything saving `edited` over `previous` teaches the lexicon: new
/// candidates, and which of `learned` (phrases of pending or active learned
/// entries that apply to this dictation) the user changed back. Pure: the
/// editor previews it while typing, and the save command records it.
pub fn lessons_from_edit(previous: &str, edited: &str, learned: &[String]) -> EditLessons {
    if previous == edited {
        return EditLessons::default();
    }
    EditLessons {
        candidates: detect_corrections(previous, edited),
        reverted: detect_reverts(previous, edited, learned)
            .into_iter()
            .map(str::to_owned)
            .collect(),
    }
}

/// Short label for a candidate in the UI: "post hog → PostHog" for a
/// replacement, "PostHog" for a spelling.
pub fn candidate_label(candidate: &CorrectionCandidate) -> String {
    match &candidate.heard {
        Some(heard) => format!("{heard} \u{2192} {}", candidate.phrase),
        None => candidate.phrase.clone(),
    }
}

fn texts(words: &[Word]) -> Vec<&str> {
    words.iter().map(|w| w.text.as_str()).collect()
}

struct Word {
    /// The word without surrounding punctuation or a possessive "'s".
    text: String,
    /// Lowercase letters and digits of the whole word, for alignment.
    key: String,
    /// First word of a line or after a sentence-ending mark.
    sentence_start: bool,
}

fn words(text: &str) -> Vec<Word> {
    let text = text.replace(['\u{2019}', '\u{2018}'], "'");
    let mut out = Vec::new();
    for line in text.lines() {
        let mut start = true;
        for token in line.split_whitespace() {
            let (_, core, trail) = affixes(token);
            let key = squash(core);
            if key.is_empty() {
                start |= ends_sentence(token);
                continue;
            }
            let text = core
                .strip_suffix("'s")
                .or_else(|| core.strip_suffix("'S"))
                .unwrap_or(core);
            out.push(Word {
                text: text.to_owned(),
                key,
                sentence_start: start,
            });
            start = ends_sentence(trail);
        }
    }
    out
}

fn ends_sentence(trail: &str) -> bool {
    trail
        .trim_end_matches(['"', '\'', ')', ']', '\u{201D}'])
        .ends_with(['.', '!', '?', '…'])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    /// Same word, same letters and case.
    Same,
    /// Same word, different capitals.
    Case,
    /// Only in the original.
    Delete,
    /// Only in the edit.
    Insert,
}

/// Longest common subsequence on `key`, walked front to back.
fn align(before: &[Word], after: &[Word]) -> Vec<Op> {
    let (n, m) = (before.len(), after.len());
    let mut lcs = vec![0u16; (n + 1) * (m + 1)];
    let at = |i: usize, j: usize| i * (m + 1) + j;
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[at(i, j)] = if before[i].key == after[j].key {
                lcs[at(i + 1, j + 1)] + 1
            } else {
                lcs[at(i + 1, j)].max(lcs[at(i, j + 1)])
            };
        }
    }
    let (mut i, mut j, mut ops) = (0, 0, Vec::with_capacity(n + m));
    while i < n || j < m {
        if i < n && j < m && before[i].key == after[j].key {
            let same = letters(&before[i].text).eq(letters(&after[j].text));
            ops.push(if same { Op::Same } else { Op::Case });
            i += 1;
            j += 1;
        } else if j == m || (i < n && lcs[at(i + 1, j)] >= lcs[at(i, j + 1)]) {
            ops.push(Op::Delete);
            i += 1;
        } else {
            ops.push(Op::Insert);
            j += 1;
        }
    }
    ops
}

fn letters(text: &str) -> impl Iterator<Item = char> + '_ {
    text.chars().filter(|c| c.is_alphanumeric())
}

/// Word ranges `[start, end)` in the original and the edit.
struct Group {
    before: (usize, usize),
    after: (usize, usize),
}

/// Runs of changed words. A capitalisation change joins its neighbours only
/// when it looks like part of a name (capital first letter, not at a
/// sentence start); otherwise it stands alone, so "the" → "The" at the start
/// of a sentence never glues onto the next word's fix.
fn groups(ops: &[Op], after: &[Word]) -> Vec<Group> {
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    let mut open: Option<Group> = None;
    for op in ops {
        let (di, dj) = match op {
            Op::Same | Op::Case => (1, 1),
            Op::Delete => (1, 0),
            Op::Insert => (0, 1),
        };
        let joins = match op {
            Op::Same => None,
            Op::Delete | Op::Insert => Some(true),
            Op::Case => Some(
                !after[j].sentence_start
                    && after[j].text.chars().next().is_some_and(char::is_uppercase),
            ),
        };
        match joins {
            Some(true) => {
                let group = open.get_or_insert(Group {
                    before: (i, i),
                    after: (j, j),
                });
                group.before.1 = i + di;
                group.after.1 = j + dj;
            }
            Some(false) => {
                out.extend(open.take());
                out.push(Group {
                    before: (i, i + 1),
                    after: (j, j + 1),
                });
            }
            None => out.extend(open.take()),
        }
        i += di;
        j += dj;
    }
    out.extend(open);
    out
}

fn judge(heard: &[Word], said: &[Word]) -> Option<CorrectionCandidate> {
    if heard.is_empty() || said.is_empty() || heard.len() > MAX_WORDS || said.len() > MAX_WORDS {
        return None;
    }
    if heard.iter().chain(said).any(|w| is_number_or_date(&w.text)) {
        return None;
    }
    let heard_key: String = heard.iter().map(|w| squash(&w.text)).collect();
    let said_key: String = said.iter().map(|w| squash(&w.text)).collect();
    if said_key.chars().count() < 2 {
        return None;
    }

    // Ordinary English on the heard side is never learned. Several ordinary
    // words are allowed only when the edit joins or splits them into a name
    // ("post hog" → "PostHog", "type script" → "TypeScript"), not for
    // "very important" → "VERY IMPORTANT" or "any more" → "anymore".
    let unusual = said.iter().any(|w| unusual_casing(&w.text));
    let name_like =
        unusual || (!said[0].sentence_start && said[0].text.starts_with(char::is_uppercase));
    let heard_common = if let [word] = heard {
        is_common_word(&word.text)
    } else {
        let all_common = heard.iter().all(|w| is_common_word(&w.text));
        (is_common_word(&heard_key) && !unusual)
            || (all_common && heard.len() == said.len())
            || (all_common && heard_key == said_key && !name_like)
    };
    let said_plain =
        !unusual && (is_common_word(&said_key) || said.iter().all(|w| is_common_word(&w.text)));
    if heard_common || said_plain {
        return None;
    }

    let case_only = heard.len() == said.len()
        && heard
            .iter()
            .zip(said)
            .all(|(h, s)| h.text.to_lowercase() == s.text.to_lowercase());
    if case_only && !unusual {
        return None;
    }
    if similarity(&heard_key, &said_key) < MIN_SIMILARITY {
        return None;
    }

    let phrase = said
        .iter()
        .map(|w| w.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    if heard_key == said_key || fuzzy_score(&heard_key, &said_key).is_some() {
        return Some(CorrectionCandidate {
            kind: CorrectionKind::Spelling,
            phrase,
            heard: None,
        });
    }
    let heard_text = heard
        .iter()
        .map(|w| w.text.to_lowercase())
        .collect::<Vec<_>>()
        .join(" ");
    Some(CorrectionCandidate {
        kind: CorrectionKind::Replacement,
        phrase,
        heard: Some(heard_text),
    })
}

/// `1 - edit distance / longer length`, on squashed text.
pub fn similarity(a: &str, b: &str) -> f32 {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let longest = a.len().max(b.len());
    if longest == 0 {
        return 1.0;
    }
    1.0 - levenshtein(&a, &b) as f32 / longest as f32
}

/// Inner capitals ("PostHog", "iPhone", "macOS") or a short all-caps acronym
/// ("AWS", "PDF"). A capital first letter alone is ordinary casing.
fn unusual_casing(word: &str) -> bool {
    let letters: Vec<char> = word.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.len() >= 2 && letters.iter().all(|c| c.is_uppercase()) {
        return letters.len() <= 6;
    }
    letters.iter().skip(1).any(|c| c.is_uppercase())
}

fn is_number_or_date(word: &str) -> bool {
    const WORDS: &[&str] = &[
        "zero",
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
        "twenty",
        "thirty",
        "forty",
        "fifty",
        "sixty",
        "seventy",
        "eighty",
        "ninety",
        "hundred",
        "thousand",
        "million",
        "billion",
        "trillion",
        "first",
        "second",
        "third",
        "fourth",
        "fifth",
        "sixth",
        "seventh",
        "eighth",
        "ninth",
        "tenth",
        "eleventh",
        "twelfth",
        "thirteenth",
        "twentieth",
        "thirtieth",
        "hundredth",
        "half",
        "quarter",
        "dozen",
        "percent",
        "dollar",
        "dollars",
        "cent",
        "cents",
        "euro",
        "euros",
        "pound",
        "pounds",
        "january",
        "february",
        "march",
        "april",
        "may",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
        "jan",
        "feb",
        "mar",
        "apr",
        "jun",
        "jul",
        "aug",
        "sep",
        "sept",
        "oct",
        "nov",
        "dec",
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
        "mon",
        "tue",
        "tues",
        "wed",
        "thu",
        "thur",
        "thurs",
        "fri",
        "sat",
        "sun",
        "today",
        "tomorrow",
        "yesterday",
        "tonight",
        "noon",
        "midnight",
        "am",
        "pm",
        "oclock",
        "o'clock",
    ];
    word.chars().any(|c| c.is_ascii_digit())
        || WORDS.contains(&word.to_lowercase().as_str())
        || word
            .to_lowercase()
            .split('-')
            .all(|part| WORDS.contains(&part))
}

#[cfg(test)]
mod tests;
