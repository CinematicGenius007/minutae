//! User replacements (DIC-21): "heard" → "phrase" pairs applied to speech
//! after ASR and before the shape, so "minutay" becomes "Minutae" and
//! "em dash" becomes "—".
//!
//! Matching rules:
//! - Whole words only, on Unicode (UAX #29) word boundaries, so "cat" never
//!   hits "concatenate". A possessive "'s" after a match is allowed.
//! - Case-insensitive. A multi-word "heard" matches across any run of
//!   whitespace ("new york" hits "New   York").
//! - Leftmost match wins; at one position the longest "heard" wins.
//! - Single pass: the text a replacement writes is never matched again.
//! - The phrase is written exactly as stored. A phrase made only of
//!   punctuation is spaced like punctuation: closing marks (",", ")") attach
//!   to the word before, opening marks ("(", "¿") to the word after, and
//!   anything else ("—", "/") keeps the spacing that was spoken.
//! - An app-scoped entry overrides a global one with the same "heard".

use std::collections::HashMap;

use unicode_segmentation::UnicodeSegmentation;
use uuid::Uuid;

/// One active replacement from the lexicon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replacement {
    pub id: Uuid,
    /// What the speech model writes, e.g. "em dash".
    pub heard: String,
    /// What the user wants instead, e.g. "—".
    pub phrase: String,
    /// True when the entry is limited to one app. It then overrides a global
    /// entry with the same `heard`.
    pub app_scoped: bool,
}

impl Replacement {
    pub fn new(heard: &str, phrase: &str) -> Self {
        Self {
            id: Uuid::new_v4(),
            heard: heard.into(),
            phrase: phrase.into(),
            app_scoped: false,
        }
    }

    pub fn scoped(heard: &str, phrase: &str) -> Self {
        Self {
            app_scoped: true,
            ..Self::new(heard, phrase)
        }
    }
}

/// The rewritten text and the entries that fired.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Replaced {
    pub text: String,
    /// Each entry that fired at least once, in the order it first fired.
    pub fired: Vec<Uuid>,
}

struct Rule<'a> {
    id: Uuid,
    /// Lowercased words of `heard`.
    words: Vec<Vec<char>>,
    /// For longest-first ordering.
    len: usize,
    phrase: &'a str,
    scoped: bool,
}

/// Applies `replacements` to `text`. See the module docs for the rules.
pub fn apply_replacements(text: &str, replacements: &[Replacement]) -> Replaced {
    let rules = resolve(replacements);
    if rules.is_empty() || text.is_empty() {
        return Replaced {
            text: text.to_owned(),
            fired: Vec::new(),
        };
    }
    let mut boundary = vec![false; text.len() + 1];
    for (at, _) in text.split_word_bound_indices() {
        boundary[at] = true;
    }
    boundary[text.len()] = true;

    let mut out = String::with_capacity(text.len());
    let mut fired: Vec<Uuid> = Vec::new();
    let mut copied = 0;
    let mut at = 0;
    while at < text.len() {
        let found = boundary[at]
            .then(|| {
                rules.iter().find_map(|rule| {
                    match_at(text, at, &rule.words)
                        .filter(|&end| is_end(text, end, &boundary))
                        .map(|end| (rule, end))
                })
            })
            .flatten();
        let Some((rule, end)) = found else {
            at += text[at..].chars().next().map_or(1, char::len_utf8);
            continue;
        };
        out.push_str(&text[copied..at]);
        let mut next = end;
        if is_punctuation(rule.phrase) {
            if rule.phrase.starts_with(is_closing) {
                out.truncate(out.trim_end_matches(is_inline_space).len());
            }
            if rule.phrase.ends_with(is_opening) {
                next = end
                    + (text[end..].len() - text[end..].trim_start_matches(is_inline_space).len());
            }
        }
        out.push_str(rule.phrase);
        if !fired.contains(&rule.id) {
            fired.push(rule.id);
        }
        copied = next;
        at = next;
    }
    out.push_str(&text[copied..]);
    Replaced { text: out, fired }
}

/// Drops empty entries, lets app-scoped entries override global ones with the
/// same heard words, and sorts longest first (stable, so input order breaks ties).
fn resolve(replacements: &[Replacement]) -> Vec<Rule<'_>> {
    let mut by_heard: HashMap<Vec<Vec<char>>, usize> = HashMap::new();
    let mut rules: Vec<Rule<'_>> = Vec::new();
    for entry in replacements {
        let words: Vec<Vec<char>> = entry.heard.split_whitespace().map(fold).collect();
        if words.is_empty() {
            continue;
        }
        let rule = Rule {
            id: entry.id,
            len: words.iter().map(Vec::len).sum::<usize>() + words.len() - 1,
            words: words.clone(),
            phrase: &entry.phrase,
            scoped: entry.app_scoped,
        };
        match by_heard.get(&words) {
            Some(&index) => {
                if rule.scoped && !rules[index].scoped {
                    rules[index] = rule;
                }
            }
            None => {
                by_heard.insert(words, rules.len());
                rules.push(rule);
            }
        }
    }
    rules.sort_by_key(|rule| std::cmp::Reverse(rule.len));
    rules
}

/// Lowercases one word, char by char, the same way the text is compared.
fn fold(word: &str) -> Vec<char> {
    word.chars().flat_map(fold_char).collect()
}

fn fold_char(c: char) -> impl Iterator<Item = char> {
    // Final sigma lowercases differently depending on position; treat both alike.
    c.to_lowercase().map(|c| if c == 'ς' { 'σ' } else { c })
}

/// The end of a match of `words` starting at `start`, if they match there.
fn match_at(text: &str, start: usize, words: &[Vec<char>]) -> Option<usize> {
    let mut chars = text[start..].char_indices().peekable();
    let mut end = start;
    for (index, word) in words.iter().enumerate() {
        if index > 0 {
            let mut gap = false;
            while let Some(&(_, c)) = chars.peek() {
                if !c.is_whitespace() {
                    break;
                }
                gap = true;
                chars.next();
            }
            if !gap {
                return None;
            }
        }
        let mut want = word.iter();
        let mut remaining = word.len();
        while remaining > 0 {
            let (offset, c) = chars.next()?;
            for lower in fold_char(c) {
                if want.next() != Some(&lower) {
                    return None;
                }
                remaining -= 1;
            }
            end = start + offset + c.len_utf8();
        }
    }
    Some(end)
}

/// A match may end on a word boundary, or just before a possessive "'s".
fn is_end(text: &str, end: usize, boundary: &[bool]) -> bool {
    boundary[end]
        || ["'s", "’s", "'S", "’S"].iter().any(|suffix| {
            text[end..].starts_with(suffix) && boundary.get(end + suffix.len()) == Some(&true)
        })
}

fn is_punctuation(phrase: &str) -> bool {
    !phrase.is_empty()
        && !phrase
            .chars()
            .any(|c| c.is_alphanumeric() || c.is_whitespace())
}

/// Marks that attach to the word before them.
fn is_closing(c: char) -> bool {
    matches!(
        c,
        '.' | ',' | ';' | ':' | '!' | '?' | '…' | ')' | ']' | '}' | '%' | '»' | '”' | '’'
    )
}

/// Marks that attach to the word after them.
fn is_opening(c: char) -> bool {
    matches!(c, '(' | '[' | '{' | '¿' | '¡' | '«' | '“')
}

/// Spaces and tabs, but not line breaks: punctuation never joins lines.
fn is_inline_space(c: char) -> bool {
    c.is_whitespace() && !crate::postprocess::is_line_ending(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str, pairs: &[(&str, &str)]) -> String {
        let rules: Vec<_> = pairs.iter().map(|(h, p)| Replacement::new(h, p)).collect();
        apply_replacements(text, &rules).text
    }

    /// (name, pairs, input, expected)
    type Case = (
        &'static str,
        &'static [(&'static str, &'static str)],
        &'static str,
        &'static str,
    );

    #[test]
    fn table() {
        #[rustfmt::skip]
        let cases: &[Case] = &[
            ("simple", &[("minutay", "Minutae")], "i use minutay daily", "i use Minutae daily"),
            ("case-insensitive input", &[("minutay", "Minutae")], "MINUTAY rocks", "Minutae rocks"),
            ("case-insensitive heard", &[("MinUtay", "Minutae")], "minutay", "Minutae"),
            ("phrase kept exactly", &[("post hog", "PostHog")], "Post Hog is up", "PostHog is up"),
            ("no substring hit", &[("cat", "dog")], "concatenate", "concatenate"),
            ("no prefix hit", &[("cat", "dog")], "catalog cat", "catalog dog"),
            ("no suffix hit", &[("cat", "dog")], "bobcat", "bobcat"),
            ("trailing punctuation", &[("cat", "dog")], "a cat, a cat.", "a dog, a dog."),
            ("leading punctuation", &[("cat", "dog")], "(cat)", "(dog)"),
            ("hyphen is a boundary", &[("mail", "post")], "e-mail me", "e-post me"),
            ("apostrophe word is whole", &[("don", "Don")], "don't", "don't"),
            ("possessive allowed", &[("minutay", "Minutae")], "minutay's notes", "Minutae's notes"),
            ("curly possessive", &[("minutay", "Minutae")], "minutay’s notes", "Minutae’s notes"),
            ("number is whole", &[("3", "three")], "3.5 and 3", "3.5 and three"),
            ("multi-word", &[("new york", "NYC")], "in new york today", "in NYC today"),
            ("multi-word any whitespace", &[("new york", "NYC")], "new \t  york", "NYC"),
            ("multi-word across newline", &[("new york", "NYC")], "new\nyork", "NYC"),
            ("multi-word needs a gap", &[("new york", "NYC")], "newyork", "newyork"),
            ("multi-word partial", &[("new york", "NYC")], "new yorker", "new yorker"),
            ("longest first", &[("new", "old"), ("new york city", "NYC")], "new york city is new", "NYC is old"),
            ("longest first regardless of order", &[("new york city", "NYC"), ("new", "old")], "new york city", "NYC"),
            ("leftmost wins", &[("york city", "YC"), ("new york", "NY")], "new york city", "NY city"),
            ("no chaining", &[("a", "b"), ("b", "c")], "a b", "b c"),
            ("no rematch of output", &[("cat", "cat cat")], "cat", "cat cat"),
            ("non-overlapping repeats", &[("la la", "song")], "la la la", "song la"),
            ("every occurrence", &[("teh", "the")], "teh cat and teh dog", "the cat and the dog"),
            ("em dash keeps spacing", &[("em dash", "—")], "wait em dash really", "wait — really"),
            ("comma attaches left", &[("komma", ",")], "hello komma there", "hello, there"),
            ("close paren attaches left", &[("close paren", ")")], "hi close paren ok", "hi) ok"),
            ("open paren attaches right", &[("open paren", "(")], "say open paren hi", "say (hi"),
            ("parens both", &[("open paren", "("), ("close paren", ")")], "say open paren hi close paren ok", "say (hi) ok"),
            ("punctuation at start", &[("open paren", "(")], "open paren hi", "(hi"),
            ("punctuation keeps line break", &[("komma", ",")], "hello\nkomma there", "hello\n, there"),
            ("slash keeps spacing", &[("slash", "/")], "and slash or", "and / or"),
            ("unicode word", &[("café", "Café Nero")], "meet at CAFÉ now", "meet at Café Nero now"),
            ("unicode no substring", &[("über", "uber")], "überall", "überall"),
            ("greek final sigma", &[("οδος", "Road")], "ΟΔΟΣ one", "Road one"),
            ("cjk neighbour", &[("tokyo", "東京")], "tokyo 駅", "東京 駅"),
            ("emoji neighbour", &[("tada", "🎉")], "done tada!", "done 🎉!"),
            ("empty heard ignored", &[("  ", "x")], "a  b", "a  b"),
            ("no rules", &[], "untouched", "untouched"),
            ("empty text", &[("a", "b")], "", ""),
            ("heard with punctuation", &[("dot net", ".NET")], "built on dot net", "built on .NET"),
        ];
        assert!(cases.len() >= 30);
        for (name, pairs, input, expected) in cases {
            assert_eq!(run(input, pairs), *expected, "case: {name}");
        }
    }

    #[test]
    fn app_scoped_entry_overrides_global() {
        let global = Replacement::new("minutay", "Minutae");
        let scoped = Replacement::scoped("Minutay", "`minutae`");
        for rules in [
            vec![global.clone(), scoped.clone()],
            vec![scoped.clone(), global.clone()],
        ] {
            let out = apply_replacements("minutay ships", &rules);
            assert_eq!(out.text, "`minutae` ships");
            assert_eq!(out.fired, vec![scoped.id]);
        }
        // Different heard words do not override each other.
        let other = Replacement::scoped("minutai", "M");
        let out = apply_replacements("minutay minutai", &[global.clone(), other.clone()]);
        assert_eq!(out.text, "Minutae M");
        assert_eq!(out.fired, vec![global.id, other.id]);
    }

    #[test]
    fn fired_lists_each_entry_once_in_order() {
        let a = Replacement::new("teh", "the");
        let b = Replacement::new("adn", "and");
        let unused = Replacement::new("zzz", "z");
        let out = apply_replacements("adn teh adn teh", &[a.clone(), unused, b.clone()]);
        assert_eq!(out.text, "and the and the");
        assert_eq!(out.fired, vec![b.id, a.id]);
        assert!(apply_replacements("nothing", &[a]).fired.is_empty());
    }
}
