//! Turns raw speech-to-text output into the text that gets typed.
//!
//! Ported from the Swift `LocalCleanup` / `DictionaryReplacer`, plus spoken
//! punctuation, repeat and false-start cleanup, and fuzzy vocabulary matching.
//! Every function here is pure. The pipeline works on whitespace-separated
//! tokens; a token that starts with `\n` is a line break produced by a spoken
//! "new line" / "new paragraph" command.
//!
//! Order: normalize → fillers → false starts → self-corrections → repeats →
//! spoken punctuation → vocabulary → finish (pronoun "I", sentence case, end
//! punctuation).
//! With `tidy = false` only normalize, spoken punctuation, vocabulary and
//! spacing run, so the text stays as close to the transcript as possible.

use crate::common_words::is_common_word;
use crate::shapes::{Capitals, LineBreaks, Shape, ShapePreset};

/// Hesitation sounds that are never meaningful in dictated text.
const FILLERS: &[&str] = &[
    "um", "umm", "ummm", "ummmm", "uh", "uhh", "uhhh", "uhhhh", "uhm", "uhmm", "erm",
];

/// Single words that people repeat on purpose ("very very", "no no").
const REPEAT_OK: &[&str] = &[
    "had", "that", "very", "really", "so", "no", "yes", "yeah", "bye", "ha", "haha", "knock",
];

/// A spoken command is literal text after one of these ("a comma", "the colon").
const DETERMINERS: &[&str] = &[
    "a", "an", "the", "this", "that", "each", "every", "one", "per", "of", "my", "your", "his",
    "her", "its", "our", "their", "no", "any", "another",
];

/// Words ending in "." that do not end a sentence.
const ABBREVIATIONS: &[&str] = &[
    "e.g", "i.e", "etc", "vs", "mr", "mrs", "ms", "dr", "st", "approx",
];

const FIRST_PERSON: &[(&str, &str)] = &[
    ("i", "I"),
    ("i'm", "I'm"),
    ("i'll", "I'll"),
    ("i've", "I've"),
    ("i'd", "I'd"),
];

#[derive(Clone, Copy)]
enum Command {
    /// Attach this mark to the previous word.
    Mark(char),
    /// Like `Mark`, but only when it is the last thing said ("period" is a common word).
    MarkAtEnd(char),
    /// Insert a line break.
    Break(&'static str),
}

const COMMANDS: &[(&[&str], Command)] = &[
    (&["new", "paragraph"], Command::Break("\n\n")),
    (&["new", "line"], Command::Break("\n")),
    (&["newline"], Command::Break("\n")),
    (&["full", "stop"], Command::Mark('.')),
    (&["question", "mark"], Command::Mark('?')),
    (&["exclamation", "mark"], Command::Mark('!')),
    (&["exclamation", "point"], Command::Mark('!')),
    (&["semicolon"], Command::Mark(';')),
    (&["colon"], Command::Mark(':')),
    (&["comma"], Command::Mark(',')),
    (&["period"], Command::MarkAtEnd('.')),
];

/// Full pipeline. `tidy` mirrors `AppSettings::tidy_dictation`.
pub fn process(raw: &str, tidy: bool, vocabulary: &[String]) -> String {
    let shape = Shape {
        tidy,
        capitals: if tidy {
            Capitals::Sentence
        } else {
            Capitals::AsSaid
        },
        ..Shape::default()
    };
    process_prose(raw, &shape, vocabulary)
}

/// Apply the selected shape without side effects. The model flag has no
/// effect on the result.
pub fn process_with_shape(raw: &str, shape: &Shape, vocabulary: &[String]) -> String {
    if shape.preset.preserves_identifiers() {
        return process_literal(raw, shape);
    }
    process_prose(raw, shape, vocabulary)
}

fn process_prose(raw: &str, shape: &Shape, vocabulary: &[String]) -> String {
    let preserve_breaks = match shape.line_breaks {
        LineBreaks::SingleLine => false,
        // Legacy Tidy folds raw line breaks and leaves layout to spoken cues.
        LineBreaks::Spoken => shape.preset != ShapePreset::Tidy,
        _ => true,
    };
    let mut tokens = normalize(raw, preserve_breaks);
    if shape.tidy {
        tokens = remove_fillers(tokens);
        tokens = remove_false_starts(tokens);
        tokens = repair_self_corrections(tokens);
        tokens = collapse_repeats(tokens);
    }
    tokens = apply_spoken_punctuation(tokens, shape, false);
    if shape.tidy && shape.preset == ShapePreset::ChatMessage {
        remove_chat_intro(&mut tokens);
    }
    let omit_end_punctuation = match shape.line_breaks {
        LineBreaks::Email => lay_out_email(&mut tokens),
        LineBreaks::NotesAndLists => lay_out_list(&mut tokens),
        _ => false,
    };
    tokens = apply_vocabulary(tokens, vocabulary);
    if shape.capitals != Capitals::AsSaid {
        tokens = fix_first_person(tokens);
    }
    if shape.capitals == Capitals::Sentence {
        tokens = sentence_case(tokens);
    }
    if shape.tidy && !omit_end_punctuation {
        tokens = end_punctuation(tokens);
    }
    let text = finish_shape(join(&trim_breaks(tokens)), shape);
    if text.chars().any(char::is_alphanumeric) {
        text
    } else {
        String::new()
    }
}

fn process_literal(raw: &str, shape: &Shape) -> String {
    // Keep spacing, symbols, case and bracketed code intact in the presets.
    let normalized = raw.replace("\r\n", "\n");
    let text = if shape.spoken_punctuation || shape.line_breaks.honors_spoken_breaks() {
        let tokens = tokenize(&normalized, shape.line_breaks != LineBreaks::SingleLine);
        join(&trim_breaks(apply_spoken_punctuation(tokens, shape, true)))
    } else {
        normalized
    };
    finish_shape(text, shape)
}

pub(crate) fn is_line_ending(c: char) -> bool {
    matches!(
        c,
        '\n' | '\r' | '\x0b' | '\x0c' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

fn finish_shape(mut text: String, shape: &Shape) -> String {
    text.truncate(text.trim_end().len());
    if shape.line_breaks == LineBreaks::SingleLine && text.contains(is_line_ending) {
        text = text.replace(is_line_ending, " ");
    }
    if shape.drop_final_period
        && !shape.preset.preserves_identifiers()
        && !text.contains(is_line_ending)
    {
        let mark_end = text.trim_end_matches(is_closing_punctuation).len();
        let ending = &text[..mark_end];
        if ending.ends_with('.') && !ending.ends_with("..") {
            text.remove(mark_end - 1);
        }
    }
    text
}

/// Words in the final text, as shown in the HUD ("Inserted · 23 words").
pub fn word_count(text: &str) -> u32 {
    text.split_whitespace()
        .filter(|t| t.chars().any(char::is_alphanumeric))
        .count() as u32
}

// ---------------------------------------------------------------------------
// Tokens

fn is_break(token: &str) -> bool {
    token.starts_with('\n')
}

/// Splits a token into leading punctuation, the word, and trailing punctuation.
/// The word runs from the first to the last alphanumeric character, so inner
/// apostrophes and hyphens ("don't", "i.e") stay in it.
pub(crate) fn affixes(token: &str) -> (&str, &str, &str) {
    let Some(start) = token
        .char_indices()
        .find(|(_, c)| c.is_alphanumeric())
        .map(|(i, _)| i)
    else {
        return (token, "", "");
    };
    let end = token
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_alphanumeric())
        .map(|(i, c)| i + c.len_utf8())
        .unwrap_or(token.len());
    (&token[..start], &token[start..end], &token[end..])
}

fn key(token: &str) -> String {
    affixes(token).1.to_lowercase()
}

/// Lowercase alphanumerics only: "Swift-UI" and "swift ui" both become "swiftui".
pub(crate) fn squash(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn is_tight_punctuation(token: &str) -> bool {
    !token.is_empty() && token.chars().all(|c| ".,;:!?…".contains(c))
}

fn ends_sentence(token: &str) -> bool {
    affixes(token)
        .2
        .chars()
        .any(|c| matches!(c, '.' | '!' | '?' | '…'))
}

/// Straight apostrophes, no `[BLANK_AUDIO]`-style annotations, split on whitespace.
fn normalize(raw: &str, preserve_breaks: bool) -> Vec<String> {
    let mut text = raw.replace(['\u{2019}', '\u{2018}'], "'");
    while let (Some(open), Some(close)) = (text.find('['), text.find(']')) {
        if close < open {
            break;
        }
        text.replace_range(open..=close, " ");
    }
    tokenize(&text, preserve_breaks)
}

fn tokenize(text: &str, preserve_breaks: bool) -> Vec<String> {
    if !preserve_breaks {
        return text.split_whitespace().map(str::to_owned).collect();
    }
    let mut tokens = Vec::new();
    for (index, line) in text.replace("\r\n", "\n").split(is_line_ending).enumerate() {
        if index > 0 {
            tokens.push("\n".to_owned());
        }
        tokens.extend(line.split_whitespace().map(str::to_owned));
    }
    tokens
}

fn join(tokens: &[String]) -> String {
    let mut out = String::new();
    for token in tokens {
        if is_break(token) {
            while out.ends_with(' ') {
                out.pop();
            }
            out.push_str(token);
        } else if out.is_empty() || out.ends_with('\n') || is_tight_punctuation(token) {
            out.push_str(token);
        } else {
            out.push(' ');
            out.push_str(token);
        }
    }
    out
}

fn trim_breaks(mut tokens: Vec<String>) -> Vec<String> {
    while tokens.last().is_some_and(|t| is_break(t)) {
        tokens.pop();
    }
    let lead = tokens.iter().take_while(|t| is_break(t)).count();
    tokens.drain(..lead);
    tokens
}

fn strip_trailing_marks(token: &mut String) {
    while token.ends_with(|c: char| ".,;:!?".contains(c)) {
        token.pop();
    }
}

// ---------------------------------------------------------------------------
// Cleanup passes

/// Drops hesitation sounds, and "like" when it is set off by commas
/// ("it was, like, huge" / "Like, I think"). "I like it" is untouched.
fn remove_fillers(tokens: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(tokens.len());
    for token in tokens {
        let (_, core, trail) = affixes(&token);
        let word = core.to_lowercase();
        if FILLERS.contains(&word.as_str()) {
            // "so that's it um." keeps its full stop.
            if let Some(mark) = trail.chars().find(|c| matches!(c, '.' | '!' | '?'))
                && let Some(prev) = out.last_mut()
                && !is_break(prev)
            {
                strip_trailing_marks(prev);
                prev.push(mark);
            }
            continue;
        }
        if word == "like" && trail == "," {
            let at_start = out.last().is_none_or(|p| is_break(p) || ends_sentence(p));
            let after_comma = out.last().is_some_and(|p| p.ends_with(','));
            if at_start || after_comma {
                if after_comma && let Some(prev) = out.last_mut() {
                    prev.pop();
                }
                continue;
            }
        }
        out.push(token);
    }
    out
}

/// Drops a cut-off word: "go to the sto- store" → "go to the store".
///
/// Only when the speaker restarts it: the cut word must begin one of the
/// next three words ("sto- store", "I want-- I want"). A dash that sets off
/// an aside ("the plan— which we agreed —is fine") is not a restart, so
/// the word stays.
fn remove_false_starts(tokens: Vec<String>) -> Vec<String> {
    let restarted = |i: usize, t: &str| {
        let (_, core, trail) = affixes(t);
        if core.is_empty() || !(trail.ends_with('-') || trail.ends_with('\u{2014}')) {
            return false;
        }
        let cut = core.to_lowercase();
        tokens[i + 1..]
            .iter()
            .take_while(|t| !is_break(t))
            .take(3)
            .any(|next| key(next).starts_with(&cut))
    };
    let keep: Vec<bool> = tokens
        .iter()
        .enumerate()
        .map(|(i, t)| !restarted(i, t))
        .collect();
    tokens
        .into_iter()
        .zip(keep)
        .filter_map(|(t, keep)| keep.then_some(t))
        .collect()
}

/// Words that mark a spoken self-correction when set off by commas.
const CORRECTION_MARKERS: &[&[&str]] = &[
    &["no"],
    &["sorry"],
    &["actually"],
    &["wait"],
    &["i", "mean"],
];

/// Prepositions that anchor a repair: the replacement must start with the
/// same one as the phrase it corrects ("to Pune, no, to Delhi"). Determiners
/// are not enough ("the last book, no, the whole thing" is ambiguous), and
/// "for" is left out because "for real" / "for sure" follow "no," so often.
const CORRECTION_ANCHORS: &[&str] = &[
    "to", "in", "at", "on", "from", "with", "by", "into", "onto", "near", "via", "until", "before",
    "after", "under", "over", "between",
];

/// Fixed phrases that start with an anchor but are not a replacement:
/// "on Monday, no, in fact…".
const ANCHOR_IDIOMS: &[&[&str]] = &[
    &["in", "fact"],
    &["in", "general"],
    &["in", "short"],
    &["in", "case"],
    &["in", "any", "case"],
    &["at", "least"],
    &["at", "all"],
    &["at", "last"],
    &["at", "first"],
    &["by", "the", "way"],
    &["to", "be"],
    &["on", "second", "thought"],
    &["on", "the", "other", "hand"],
    &["after", "all"],
    &["over", "and", "over"],
];

/// Longest corrected phrase, anchor included: "to the new office".
const MAX_CORRECTED: usize = 4;

/// Repairs a spoken self-correction, and only the narrow, unambiguous shape:
/// `<anchor> a b, <marker>, <anchor> c d` → `<anchor> c d`, e.g.
/// "to Pune, sorry, no, to Delhi" → "to Delhi".
///
/// All of these must hold, otherwise the text is left as said:
/// - the marker ("no", "sorry", "actually", "wait", "I mean", at most two in
///   a row) is set off by commas on both sides;
/// - the word after the marker is a preposition from `CORRECTION_ANCHORS`;
/// - the same preposition starts the phrase just before the marker, at most
///   `MAX_CORRECTED` words back, with no punctuation inside that phrase;
/// - the replacement is not an idiom such as "in fact" or "to be honest".
///
/// "No, I don't think so", "I'm sorry for the delay", "I mean it" and
/// "in the last book, no, the whole thing" are untouched.
fn repair_self_corrections(mut tokens: Vec<String>) -> Vec<String> {
    let mut i = 0;
    while i < tokens.len() {
        match correction_at(&tokens, i) {
            Some((start, end)) => {
                tokens.drain(start..end);
                i = start + 1;
            }
            None => i += 1,
        }
    }
    tokens
}

/// If a marker starts at `at`, returns the span to delete: the corrected
/// phrase plus the markers, up to the replacement's anchor.
fn correction_at(tokens: &[String], at: usize) -> Option<(usize, usize)> {
    // The phrase before the marker ends with a comma.
    let before = tokens.get(at.checked_sub(1)?)?;
    if is_break(before) || affixes(before).2 != "," {
        return None;
    }
    // One or two markers, each closed by a comma.
    let mut end = at;
    for round in 0..2 {
        match marker_len(tokens, end) {
            Some(n) => end += n,
            None if round == 0 => return None,
            None => break,
        }
    }
    // The replacement starts with an anchor and has a word after it.
    let anchor = key(tokens.get(end)?);
    if !CORRECTION_ANCHORS.contains(&anchor.as_str()) || is_idiom(&tokens[end..]) {
        return None;
    }
    let next = tokens.get(end + 1)?;
    if is_break(next) || key(next).is_empty() {
        return None;
    }
    // The corrected phrase: same anchor, close by, no punctuation inside.
    let last = at - 1;
    let floor = at.saturating_sub(MAX_CORRECTED);
    for start in (floor..last).rev() {
        let t = &tokens[start];
        if is_break(t) || !affixes(t).2.is_empty() || !affixes(t).0.is_empty() {
            return None;
        }
        if key(t) == anchor {
            return Some((start, end));
        }
    }
    None
}

/// Length of a correction marker at `at` whose last word ends with a comma.
fn marker_len(tokens: &[String], at: usize) -> Option<usize> {
    CORRECTION_MARKERS.iter().find_map(|words| {
        let window = tokens.get(at..at + words.len())?;
        let (last, inner) = window.split_last()?;
        let fits = window.iter().zip(words.iter()).all(|(t, w)| key(t) == *w)
            && inner
                .iter()
                .all(|t| !is_break(t) && affixes(t).2.is_empty())
            && affixes(last).2 == ",";
        fits.then_some(words.len())
    })
}

fn is_idiom(tokens: &[String]) -> bool {
    ANCHOR_IDIOMS.iter().any(|idiom| {
        tokens.len() >= idiom.len() && tokens.iter().zip(idiom.iter()).all(|(t, w)| key(t) == *w)
    })
}

/// Collapses an immediate repeat of one to three words: "the the" → "the",
/// "I want I want to" → "I want to". A repeat after punctuation ("No, no")
/// is deliberate and stays.
fn collapse_repeats(mut tokens: Vec<String>) -> Vec<String> {
    let mut i = 0;
    while i < tokens.len() {
        let mut collapsed = false;
        for n in (1..=3).rev() {
            if i + 2 * n > tokens.len() {
                continue;
            }
            let (first, second) = (&tokens[i..i + n], &tokens[i + n..i + 2 * n]);
            if first.iter().chain(second).any(|t| is_break(t)) {
                continue;
            }
            if first.iter().any(|t| !affixes(t).2.is_empty()) {
                continue;
            }
            let same = first.iter().zip(second).all(|(a, b)| {
                let k = key(a);
                !k.is_empty() && k == key(b)
            });
            if !same || (n == 1 && REPEAT_OK.contains(&key(&first[0]).as_str())) {
                continue;
            }
            tokens.drain(i..i + n);
            collapsed = true;
            break;
        }
        if !collapsed {
            i += 1;
        }
    }
    tokens
}

fn match_command(
    tokens: &[String],
    at: usize,
    shape: &Shape,
    literal: bool,
) -> Option<(usize, Command)> {
    // Literal presets need an explicit cue so an identifier such as
    // "comma" is still a word, even with spoken punctuation enabled.
    if literal && !tokens.get(at)?.eq_ignore_ascii_case("insert") {
        return None;
    }
    let prefix = usize::from(literal);
    let start = at + prefix;
    COMMANDS.iter().find_map(|(words, command)| {
        let enabled = match command {
            Command::Break(_) => shape.line_breaks.honors_spoken_breaks(),
            _ => shape.spoken_punctuation,
        };
        if !enabled {
            return None;
        }
        let end = start + words.len();
        if end > tokens.len() {
            return None;
        }
        let window = &tokens[start..end];
        let hit = window.iter().zip(words.iter()).all(|(t, w)| {
            if literal {
                t.eq_ignore_ascii_case(w)
            } else {
                !is_break(t) && key(t) == *w
            }
        });
        // "new, line" is two separate words, not a command.
        let joined = window[..window.len() - 1]
            .iter()
            .all(|t| affixes(t).2.is_empty());
        (hit && joined).then_some((prefix + words.len(), *command))
    })
}

/// "hello comma world full stop" → "hello, world."; "new line" → line break.
fn apply_spoken_punctuation(tokens: Vec<String>, shape: &Shape, literal: bool) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(tokens.len());
    let mut i = 0;
    while i < tokens.len() {
        let after_determiner = out.last().is_some_and(|p| {
            !is_break(p) && affixes(p).2.is_empty() && DETERMINERS.contains(&key(p).as_str())
        });
        let found = if after_determiner {
            None
        } else {
            match_command(&tokens, i, shape, literal)
        };
        let Some((len, command)) = found else {
            out.push(tokens[i].clone());
            i += 1;
            continue;
        };
        let next = i + len;
        let at_end = next == tokens.len()
            || is_break(&tokens[next])
            || match_command(&tokens, next, shape, literal).is_some();
        match command {
            Command::Break(text) => out.push(text.to_owned()),
            Command::MarkAtEnd(_) if !at_end => {
                out.push(tokens[i].clone());
                i += 1;
                continue;
            }
            Command::Mark(mark) | Command::MarkAtEnd(mark) => {
                if let Some(prev) = out.last_mut().filter(|p| !is_break(p)) {
                    if !literal {
                        strip_trailing_marks(prev);
                    }
                    prev.push(mark);
                }
            }
        }
        i = next;
    }
    out
}

/// Only remove introductory "so" before a standalone "sounds good".
fn remove_chat_intro(tokens: &mut Vec<String>) {
    let [so, sounds, good, rest @ ..] = tokens.as_slice() else {
        return;
    };
    let acknowledged = good.eq_ignore_ascii_case("good,")
        || good.eq_ignore_ascii_case("good.")
        || (good.eq_ignore_ascii_case("good") && rest.first().is_none_or(|t| is_break(t)));
    if (so.eq_ignore_ascii_case("so") || so.eq_ignore_ascii_case("so,"))
        && sounds.eq_ignore_ascii_case("sounds")
        && acknowledged
    {
        tokens.remove(0);
    }
}

/// Space clearly delimited greetings and sign-offs using only existing words.
fn lay_out_email(tokens: &mut Vec<String>) -> bool {
    if tokens.first().is_some_and(|token| {
        let (lead, word, _) = affixes(token);
        lead.is_empty()
            && ["hi", "hello", "hey", "dear"].contains(&word.to_ascii_lowercase().as_str())
    }) && let Some(end) = tokens
        .iter()
        .take(6)
        .take_while(|t| !is_break(t))
        .position(|token| token.ends_with([',', ':']))
        && tokens.get(end + 1).is_some_and(|token| !is_break(token))
    {
        tokens.insert(end + 1, "\n\n".to_owned());
    }

    const SIGN_OFFS: &[&[&str]] = &[
        &["kind", "regards"],
        &["best", "regards"],
        &["thank", "you"],
        &["thanks"],
        &["regards"],
        &["sincerely"],
        &["cheers"],
        &["best"],
    ];
    let end = tokens
        .iter()
        .rposition(|token| !is_break(token))
        .map_or(0, |i| i + 1);
    for phrase in SIGN_OFFS {
        let Some(start) = end.checked_sub(phrase.len()) else {
            continue;
        };
        let Some(previous) = start.checked_sub(1).and_then(|i| tokens.get(i)) else {
            continue;
        };
        if (is_break(previous) || is_sentence_boundary(previous))
            && tokens[start..end].iter().zip(*phrase).all(|(t, w)| {
                let (lead, word, _) = affixes(t);
                lead.is_empty() && word.eq_ignore_ascii_case(w)
            })
        {
            if !is_break(previous) {
                tokens.insert(start, "\n\n".to_owned());
            }
            return true;
        }
    }
    false
}

fn lay_out_list(tokens: &mut Vec<String>) -> bool {
    let mut last_line_is_bullet = false;
    let end = tokens
        .iter()
        .rposition(|token| !is_break(token))
        .map_or(0, |i| i + 1);
    let last_break = tokens[..end].iter().rposition(|token| is_break(token));
    for index in (0..end.saturating_sub(2)).rev() {
        if (index == 0 || is_break(&tokens[index - 1]))
            && tokens[index].eq_ignore_ascii_case("bullet")
            && tokens[index + 1].eq_ignore_ascii_case("point")
            && !is_break(&tokens[index + 2])
        {
            last_line_is_bullet |= last_break.is_none_or(|last_break| index > last_break);
            tokens.splice(index..index + 2, ["•".to_owned()]);
        }
    }
    last_line_is_bullet
}

/// Character-level edit distance.
pub(crate) fn levenshtein(a: &[char], b: &[char]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (diagonal + usize::from(ca != cb))
                .min(row[j] + 1)
                .min(above + 1);
            diagonal = above;
        }
    }
    row[b.len()]
}

/// Similarity in 0..=1 for a near-miss spelling, or `None` when the two
/// should never be treated as the same word.
///
/// Conservative on purpose: both at least 5 characters, same first letter,
/// at most 2 edits, at least 80 % similar, and the heard word is not shorter
/// than the term (so "minute" never becomes "Minutae", but "minutiae" does).
pub(crate) fn fuzzy_score(heard: &str, term: &str) -> Option<f32> {
    let (h, t): (Vec<char>, Vec<char>) = (heard.chars().collect(), term.chars().collect());
    if h.len() < 5 || t.len() < 5 || h[0] != t[0] || h.len() < t.len() || h.len() > t.len() + 2 {
        return None;
    }
    let distance = levenshtein(&h, &t);
    let score = 1.0 - distance as f32 / h.len().max(t.len()) as f32;
    (distance <= 2 && score >= 0.8).then_some(score)
}

/// Rewrites words that match a vocabulary term, case-insensitively and across
/// spacing ("swift ui" → "SwiftUI"), or as a close misspelling ("minutiae" →
/// "Minutae"). Exact matches beat fuzzy ones; longer spans beat shorter ones.
///
/// Fuzzy matching is skipped when the heard words are ordinary English
/// ([`is_common_word`]): "prisms" stays "prisms" even with "Prisma" in the
/// vocabulary, while "kubernetis" still becomes "Kubernetes" (ASR-23).
fn apply_vocabulary(tokens: Vec<String>, vocabulary: &[String]) -> Vec<String> {
    let terms: Vec<(&str, String, usize)> = vocabulary
        .iter()
        .map(|t| t.trim())
        .filter(|t| !t.is_empty())
        .map(|t| (t, squash(t), t.split_whitespace().count()))
        .filter(|(_, squashed, _)| !squashed.is_empty())
        .collect();
    if terms.is_empty() {
        return tokens;
    }
    let max_window = terms
        .iter()
        .map(|(_, _, words)| words + 1)
        .max()
        .unwrap_or(1)
        .min(5);

    let mut out = Vec::with_capacity(tokens.len());
    let mut i = 0;
    while i < tokens.len() {
        let mut exact: Option<(usize, &str)> = None;
        let mut fuzzy: Option<(f32, usize, &str)> = None;
        for width in (1..=max_window).rev() {
            if i + width > tokens.len() {
                continue;
            }
            let window = &tokens[i..i + width];
            if window
                .iter()
                .any(|t| is_break(t) || affixes(t).1.is_empty())
            {
                continue;
            }
            // Never join words across a comma or full stop.
            if window[..width - 1].iter().any(|t| !affixes(t).2.is_empty()) {
                continue;
            }
            let heard: String = window
                .iter()
                .map(|t| squash(possessive_stem(affixes(t).1)))
                .collect();
            let real_words = is_common_word(&heard)
                || window
                    .iter()
                    .all(|t| is_common_word(possessive_stem(affixes(t).1)));
            for (term, squashed, words) in &terms {
                if heard == *squashed {
                    exact = exact.or(Some((width, *term)));
                } else if width <= words + 1
                    && !real_words
                    && let Some(score) = fuzzy_score(&heard, squashed)
                    && fuzzy.is_none_or(|(best, _, _)| score > best)
                {
                    fuzzy = Some((score, width, *term));
                }
            }
            if exact.is_some() {
                break;
            }
        }
        let Some((width, term)) = exact.or(fuzzy.map(|(_, w, t)| (w, t))) else {
            out.push(tokens[i].clone());
            i += 1;
            continue;
        };
        let (lead, _, _) = affixes(&tokens[i]);
        let (_, last_core, trail) = affixes(&tokens[i + width - 1]);
        let suffix = &last_core[possessive_stem(last_core).len()..];
        out.push(format!("{lead}{term}{suffix}{trail}"));
        i += width;
    }
    out
}

/// "minutae's" → "minutae". The suffix is put back after the replacement.
fn possessive_stem(core: &str) -> &str {
    core.strip_suffix("'s")
        .or_else(|| core.strip_suffix("'S"))
        .unwrap_or(core)
}

// ---------------------------------------------------------------------------
// Finish

/// "i" → "I" (and i'm, i'll, i've, i'd). "i.e." is left alone.
fn fix_first_person(tokens: Vec<String>) -> Vec<String> {
    tokens
        .into_iter()
        .map(|token| {
            let (lead, core, trail) = affixes(&token);
            match FIRST_PERSON
                .iter()
                .find(|(from, _)| *from == core.to_lowercase())
            {
                Some((_, to)) => format!("{lead}{to}{trail}"),
                None => token,
            }
        })
        .collect()
}

/// Capitalises the first word of each sentence when that word is entirely
/// lowercase, so "iPhone" and "macOS" keep their spelling.
fn sentence_case(tokens: Vec<String>) -> Vec<String> {
    let mut start = true;
    tokens
        .into_iter()
        .map(|token| {
            if is_break(&token) {
                start = true;
                return token;
            }
            let (lead, core, trail) = affixes(&token);
            if core.is_empty() {
                return token;
            }
            let mut result = token.clone();
            if start && !core.chars().any(char::is_uppercase) {
                let mut chars = core.chars();
                if let Some(first) = chars.next().filter(|c| c.is_alphabetic()) {
                    result = format!("{lead}{}{}{trail}", first.to_uppercase(), chars.as_str());
                }
            }
            start = is_sentence_boundary(&token);
            result
        })
        .collect()
}

fn is_sentence_boundary(token: &str) -> bool {
    let (_, core, trail) = affixes(token);
    let abbreviation =
        trail.starts_with('.') && ABBREVIATIONS.contains(&core.to_lowercase().as_str());
    ends_sentence(token) && !abbreviation
}

fn is_closing_punctuation(c: char) -> bool {
    "\"')]}\u{201D}\u{2019}".contains(c)
}

/// Ends the text with a full stop unless it already ends with a mark.
/// A dangling comma or semicolon becomes a full stop.
fn end_punctuation(mut tokens: Vec<String>) -> Vec<String> {
    let Some(last) = tokens.iter_mut().rev().find(|t| !is_break(t)) else {
        return tokens;
    };
    let (lead, core, trail) = affixes(last);
    if core.is_empty() {
        return tokens;
    }
    let closers: String = trail
        .chars()
        .rev()
        .take_while(|c| is_closing_punctuation(*c))
        .collect();
    let closers: String = closers.chars().rev().collect();
    let marks = &trail[..trail.len() - closers.len()];
    let mark = match marks.chars().last() {
        Some('.' | '!' | '?' | '…' | ':') => return tokens,
        Some(',' | ';') => format!("{}.", &marks[..marks.len() - 1]),
        _ => format!("{marks}."),
    };
    *last = format!("{lead}{core}{mark}{closers}");
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tidy(raw: &str) -> String {
        process(raw, true, &[])
    }

    fn vocab(raw: &str, terms: &[&str]) -> String {
        let terms: Vec<String> = terms.iter().map(|s| s.to_string()).collect();
        process(raw, true, &terms)
    }

    #[test]
    fn fillers() {
        let cases = [
            (
                "um so I think we should ship it",
                "So I think we should ship it.",
            ),
            (
                "Um, so I think, uh, we should ship it.",
                "So I think, we should ship it.",
            ),
            ("I was um going home", "I was going home."),
            ("that's it um.", "That's it."),
            ("it was, like, huge", "It was huge."),
            ("Like, I think so", "I think so."),
            ("I like pizza", "I like pizza."),
            ("things I like, such as tea", "Things I like, such as tea."),
            ("uhh umm", ""),
            ("drum and summary", "Drum and summary."),
        ];
        for (input, expected) in cases {
            assert_eq!(tidy(input), expected, "input: {input:?}");
        }
    }

    #[test]
    fn repeats_and_false_starts() {
        let cases = [
            ("the the cat sat", "The cat sat."),
            ("the the the cat", "The cat."),
            ("I want I want to go", "I want to go."),
            ("go to the sto- store", "Go to the store."),
            ("I want-- I want to go", "I want to go."),
            ("we need to to to fix this", "We need to fix this."),
            ("very very good", "Very very good."),
            ("I knew that that was wrong", "I knew that that was wrong."),
            ("No, no, that's fine", "No, no, that's fine."),
            ("ends with a dash-", "Ends with a dash-."),
        ];
        for (input, expected) in cases {
            assert_eq!(tidy(input), expected, "input: {input:?}");
        }
    }

    /// ASR-24. Self-corrections are repaired only in the narrow mirrored
    /// shape; every other use of the marker words is ordinary speech.
    #[test]
    fn self_corrections() {
        let repaired = [
            (
                "book a flight to Pune, sorry, no, to Delhi",
                "Book a flight to Delhi.",
            ),
            ("to Pune, sorry, no, to Delhi", "To Delhi."),
            (
                "the meeting is on Monday, no, on Tuesday",
                "The meeting is on Tuesday.",
            ),
            ("send it to John, I mean, to Sarah", "Send it to Sarah."),
            (
                "let's meet at the cafe, wait, at the library",
                "Let's meet at the library.",
            ),
            (
                "I'll be there at five, actually, at six",
                "I'll be there at six.",
            ),
            (
                "we fly from Pune, no, from Mumbai tomorrow",
                "We fly from Mumbai tomorrow.",
            ),
            (
                "put it in the red box, sorry, in the blue box",
                "Put it in the blue box.",
            ),
            (
                "move it to the old folder, no, to the new folder",
                "Move it to the new folder.",
            ),
            ("talk with Anna, wait, no, with Ravi", "Talk with Ravi."),
            ("go to the sto- store", "Go to the store."),
            ("I want-- I want to go", "I want to go."),
        ];
        let unchanged = [
            (
                "in the last book, no, the whole thing…",
                "In the last book, no, the whole thing…",
            ),
            (
                "in the last book— no, the whole thing",
                "In the last book— no, the whole thing.",
            ),
            ("No, I don't think so.", "No, I don't think so."),
            ("I'm sorry for the delay.", "I'm sorry for the delay."),
            ("I mean it.", "I mean it."),
            ("There is no way back.", "There is no way back."),
            (
                "Sorry, no, that's not right.",
                "Sorry, no, that's not right.",
            ),
            (
                "Actually, I think we should wait.",
                "Actually, I think we should wait.",
            ),
            ("Wait, what did you say?", "Wait, what did you say?"),
            (
                "I went to the store, no, I didn't buy anything.",
                "I went to the store, no, I didn't buy anything.",
            ),
            (
                "We went to Rome, no, we went to Paris.",
                "We went to Rome, no, we went to Paris.",
            ),
            (
                "Talk to Sam, no matter what.",
                "Talk to Sam, no matter what.",
            ),
            ("He said no, to be fair.", "He said no, to be fair."),
            (
                "It was on Monday, no, in fact it was Tuesday.",
                "It was on Monday, no, in fact it was Tuesday.",
            ),
            (
                "I did it for you, no, for real.",
                "I did it for you, no, for real.",
            ),
            (
                "Listen to me, no, listen to me!",
                "Listen to me, no, listen to me!",
            ),
            (
                "I'm at home, actually, at least for now.",
                "I'm at home, actually, at least for now.",
            ),
            (
                "I mean, to be honest, it works.",
                "I mean, to be honest, it works.",
            ),
            (
                "It's in the box, no, the bag.",
                "It's in the box, no, the bag.",
            ),
            (
                "Go to the big new shiny office, no, to home.",
                "Go to the big new shiny office, no, to home.",
            ),
            ("Is it on, no, it's off.", "Is it on, no, it's off."),
            ("I said no to them, sorry.", "I said no to them, sorry."),
            (
                "The plan— which we agreed on —is fine.",
                "The plan— which we agreed on —is fine.",
            ),
            ("It was huge— really big.", "It was huge— really big."),
        ];
        assert!(repaired.len() + unchanged.len() >= 25);
        for (input, expected) in repaired.iter().chain(unchanged.iter()) {
            assert_eq!(tidy(input), *expected, "input: {input:?}");
        }
        // Untidy dictation never rewrites the words.
        assert_eq!(
            process("to Pune, sorry, no, to Delhi", false, &[]),
            "to Pune, sorry, no, to Delhi"
        );
    }

    #[test]
    fn spoken_punctuation() {
        let cases = [
            ("hello comma world full stop", "Hello, world."),
            ("is it ready question mark", "Is it ready?"),
            ("wow exclamation point", "Wow!"),
            (
                "first line new line second line",
                "First line\nSecond line.",
            ),
            ("dear team new paragraph thanks", "Dear team\n\nThanks."),
            ("add a comma here", "Add a comma here."),
            ("the trial period ended", "The trial period ended."),
            ("that is all period", "That is all."),
            ("Hello, comma, world.", "Hello, world."),
            ("note colon buy milk", "Note: buy milk."),
            ("comma at start", "At start."),
            ("we said new, line twice", "We said new, line twice."),
        ];
        for (input, expected) in cases {
            assert_eq!(tidy(input), expected, "input: {input:?}");
        }
    }

    #[test]
    fn capitalisation_and_pronoun() {
        let cases = [
            ("i think i'm right", "I think I'm right."),
            ("use i.e. this one", "Use i.e. this one."),
            (
                "first. second? third! fourth",
                "First. Second? Third! Fourth.",
            ),
            ("iPhone is great", "iPhone is great."),
            ("see e.g. this case", "See e.g. this case."),
            ("macOS ships today", "macOS ships today."),
            ("  spaced   out  ", "Spaced out."),
            ("it ends with a comma,", "It ends with a comma."),
            ("he said \"hello\"", "He said \"hello.\""),
            ("[BLANK_AUDIO]", ""),
            ("ok [MUSIC] go", "Ok go."),
            ("it\u{2019}s fine", "It's fine."),
            ("42 is the answer", "42 is the answer."),
            ("", ""),
        ];
        for (input, expected) in cases {
            assert_eq!(tidy(input), expected, "input: {input:?}");
        }
    }

    #[test]
    fn vocabulary_correction() {
        let terms = [
            "Minutae",
            "SwiftUI",
            "Node.js",
            "Kubernetes",
            "GitHub Actions",
        ];
        let cases = [
            ("I use minutae daily", "I use Minutae daily."),
            ("built with swift ui.", "Built with SwiftUI."),
            (
                "built with Swift UI and node js",
                "Built with SwiftUI and Node.js.",
            ),
            ("open minutiae now", "Open Minutae now."),
            ("wait a minute please", "Wait a minute please."),
            ("deploy to kubernetis", "Deploy to Kubernetes."),
            ("runs in github actions", "Runs in GitHub Actions."),
            ("minutae's summary", "Minutae's summary."),
            ("swift, ui", "Swift, ui."),
        ];
        for (input, expected) in cases {
            assert_eq!(vocab(input, &terms), expected, "input: {input:?}");
        }
    }

    /// ASR-23: fuzzy matching must not turn real words into vocabulary names,
    /// while exact, spacing and misspelt-name matches keep working.
    #[test]
    fn vocabulary_leaves_real_words_alone() {
        let terms = [
            "Prisma",
            "Notion",
            "Postgres",
            "Slack",
            "PostHog",
            "Kubernetes",
            "Minutae",
            "GitHub",
        ];
        let cases = [
            // Real words near a term stay as spoken.
            ("look through the prism", "Look through the prism."),
            ("cut the prisms in half", "Cut the prisms in half."),
            ("that is one option", "That is one option."),
            ("pick any of the options", "Pick any of the options."),
            ("the whole nation watched", "The whole nation watched."),
            ("good postures matter", "Good postures matter."),
            ("a slick demo", "A slick demo."),
            ("the motions passed", "The motions passed."),
            ("post hogs at the fair", "Post hogs at the fair."),
            ("wait a minute please", "Wait a minute please."),
            // Exact and spacing matches still apply, even for real words.
            ("ask in slack", "Ask in Slack."),
            ("write it in notion", "Write it in Notion."),
            ("query prisma directly", "Query Prisma directly."),
            ("we track it in post hog", "We track it in PostHog."),
            ("open posthog's dashboard", "Open PostHog's dashboard."),
            // Misheard names that are not English words are still fixed.
            ("deploy to kubernetis", "Deploy to Kubernetes."),
            ("open minutiae now", "Open Minutae now."),
            ("run postgress locally", "Run Postgres locally."),
            ("push to githubb", "Push to GitHub."),
        ];
        for (input, expected) in cases {
            assert_eq!(vocab(input, &terms), expected, "input: {input:?}");
        }
    }

    #[test]
    fn untidy_keeps_transcript_shape() {
        let terms = vec!["SwiftUI".to_string()];
        assert_eq!(
            process("um the the swift ui comma ok", false, &terms),
            "um the the SwiftUI, ok"
        );
        assert_eq!(process("  hello   world ", false, &[]), "hello world");
    }

    #[test]
    fn counts_words() {
        assert_eq!(word_count("Hello, world. It's me — again!"), 5);
        assert_eq!(word_count(""), 0);
        assert_eq!(word_count("one\ntwo"), 2);
    }

    #[test]
    fn edit_distance() {
        let d = |a: &str, b: &str| {
            levenshtein(
                &a.chars().collect::<Vec<_>>(),
                &b.chars().collect::<Vec<_>>(),
            )
        };
        assert_eq!(d("kitten", "sitting"), 3);
        assert_eq!(d("", "abc"), 3);
        assert_eq!(d("same", "same"), 0);
        assert!(fuzzy_score("minute", "minutae").is_none());
        assert!(fuzzy_score("minutiae", "minutae").is_some());
    }
}
