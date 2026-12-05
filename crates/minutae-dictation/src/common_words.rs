//! A bundled list of common English words, used to keep dictation from
//! "fixing" real words into vocabulary names ("prisms" must not become
//! "Prisma") and to keep the correction detector from learning ordinary
//! edits ("big" → "large").
//!
//! Source: SCOWL 2020.12.07 (<http://wordlist.aspell.net/>), lowercase
//! english-words + american-words up to size 35 (about 39 000 words with
//! inflections). Copyright 2000-2018 Kevin Atkinson and others, under a
//! permissive notice-only licence; the full notice is in
//! `data/SCOWL-LICENSE.txt` and must ship with the list. The file is built by
//! `data/build-common-words.py`, which drops every word that [`is_common_word`]
//! can derive from a shorter one by stripping a regular suffix, so the
//! embedded list holds about 15 900 words.

use std::collections::HashSet;
use std::sync::LazyLock;

static WORDS: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    include_str!("../data/common-words.txt")
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect()
});

/// Must match `STEMS` in `data/build-common-words.py`.
const STEMS: &[(&str, &str)] = &[
    ("ies", "y"),
    ("ier", "y"),
    ("iest", "y"),
    ("ily", "y"),
    ("es", ""),
    ("s", ""),
    ("ed", ""),
    ("ed", "e"),
    ("ing", ""),
    ("ing", "e"),
    ("er", ""),
    ("er", "e"),
    ("est", ""),
    ("est", "e"),
    ("ly", ""),
];
/// Suffixes after which a doubled final consonant is undone ("stopped").
const UNDOUBLE: &[&str] = &["ed", "ing", "er", "est"];
const DEPTH: u8 = 3;
const MIN_STEM: usize = 3;

/// True when `word` is a common English word, ignoring case and a trailing
/// possessive. Contractions ("don't", "couldn't") count as common. Words with
/// digits or other non-letters never do.
pub fn is_common_word(word: &str) -> bool {
    let lower = word.trim().to_lowercase();
    let lower = lower
        .strip_suffix("'s")
        .or_else(|| lower.strip_suffix("\u{2019}s"))
        .unwrap_or(&lower);
    if let Some((head, tail)) = lower.split_once(['\'', '\u{2019}']) {
        return !head.is_empty()
            && head
                .chars()
                .chain(tail.chars())
                .all(|c| c.is_ascii_lowercase())
            && ["t", "re", "ve", "ll", "d", "m", "s"].contains(&tail);
    }
    if lower.is_empty() || !lower.chars().all(|c| c.is_ascii_lowercase()) {
        return false;
    }
    known(lower, DEPTH)
}

fn known(word: &str, depth: u8) -> bool {
    if WORDS.contains(word) {
        return true;
    }
    if depth == 0 {
        return false;
    }
    let mut buffer = String::new();
    for (suffix, replacement) in STEMS {
        if let Some(stem) = word.strip_suffix(suffix)
            && stem.len() >= MIN_STEM
        {
            buffer.clear();
            buffer.push_str(stem);
            buffer.push_str(replacement);
            if known(&buffer, depth - 1) {
                return true;
            }
        }
    }
    UNDOUBLE.iter().any(|suffix| {
        word.strip_suffix(suffix).is_some_and(|base| {
            let bytes = base.as_bytes();
            bytes.len() > MIN_STEM
                && bytes[bytes.len() - 1] == bytes[bytes.len() - 2]
                && known(&base[..base.len() - 1], depth - 1)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_loads_and_stays_small() {
        assert!((10_000..20_000).contains(&WORDS.len()), "{}", WORDS.len());
    }

    #[test]
    fn recognises_base_words_and_inflections() {
        for word in [
            "prism",
            "prisms",
            "option",
            "options",
            "nation",
            "postures",
            "slick",
            "notion",
            "big",
            "large",
            "stopped",
            "stopping",
            "studies",
            "happiest",
            "quickly",
            "baked",
            "running",
            "Option",
            "NATION",
            "minute",
            "nation's",
            "don't",
            "couldn\u{2019}t",
        ] {
            assert!(is_common_word(word), "{word}");
        }
    }

    #[test]
    fn names_and_jargon_are_not_common() {
        for word in [
            "kubernetis",
            "kubernetes",
            "posthog",
            "minutae",
            "minutiae",
            "prisma",
            "supabase",
            "ollama",
            "github",
            "macos",
            "",
            "42",
            "r2d2",
        ] {
            assert!(!is_common_word(word), "{word}");
        }
    }
}
