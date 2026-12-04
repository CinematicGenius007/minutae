//! Text normalisation and edit-distance metrics (WER, CER).
//!
//! Corpus WER is `sum(word edits) / sum(reference words)` over clips whose
//! normalised reference is not empty. Clips with an empty reference (silence,
//! noise) have no WER; they are scored by the silent-clip insertion rate instead.

use unicode_normalization::UnicodeNormalization;

/// How text is compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Norm {
    /// NFC, lowercase, every non-alphanumeric character becomes a space.
    #[default]
    Standard,
    /// NFC only: case and punctuation count as errors.
    Raw,
}

/// Normalises `text` and returns its words.
pub fn words(text: &str, norm: Norm) -> Vec<String> {
    let nfc: String = text.nfc().collect();
    match norm {
        Norm::Raw => nfc.split_whitespace().map(str::to_string).collect(),
        Norm::Standard => {
            let mapped: String = nfc
                .chars()
                .flat_map(char::to_lowercase)
                .map(|c| if c.is_alphanumeric() { c } else { ' ' })
                .collect();
            mapped.split_whitespace().map(str::to_string).collect()
        }
    }
}

/// The normalised text as one string: words joined by single spaces.
pub fn normalized(text: &str, norm: Norm) -> String {
    words(text, norm).join(" ")
}

/// Levenshtein distance (substitutions + deletions + insertions), two-row DP.
pub fn edit_distance<T: PartialEq>(reference: &[T], hypothesis: &[T]) -> usize {
    if reference.is_empty() {
        return hypothesis.len();
    }
    if hypothesis.is_empty() {
        return reference.len();
    }
    let mut prev: Vec<usize> = (0..=hypothesis.len()).collect();
    let mut cur = vec![0; hypothesis.len() + 1];
    for (i, r) in reference.iter().enumerate() {
        cur[0] = i + 1;
        for (j, h) in hypothesis.iter().enumerate() {
            let sub = prev[j] + usize::from(r != h);
            cur[j + 1] = sub.min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[hypothesis.len()]
}

/// Error counts for one clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ClipErrors {
    pub ref_words: usize,
    pub word_errors: usize,
    pub ref_chars: usize,
    pub char_errors: usize,
    /// Words in the normalised hypothesis.
    pub hyp_words: usize,
}

impl ClipErrors {
    pub fn score(reference: &str, hypothesis: &str, norm: Norm) -> Self {
        let r = words(reference, norm);
        let h = words(hypothesis, norm);
        let rc: Vec<char> = r.join(" ").chars().collect();
        let hc: Vec<char> = h.join(" ").chars().collect();
        Self {
            ref_words: r.len(),
            word_errors: edit_distance(&r, &h),
            ref_chars: rc.len(),
            char_errors: edit_distance(&rc, &hc),
            hyp_words: h.len(),
        }
    }

    /// Reference is empty after normalisation (silence / noise clip).
    pub fn is_silent(&self) -> bool {
        self.ref_words == 0
    }

    /// Per-clip WER; `None` for an empty reference.
    pub fn wer(&self) -> Option<f64> {
        (self.ref_words > 0).then(|| self.word_errors as f64 / self.ref_words as f64)
    }
}

/// Corpus WER over clips with a non-empty reference; `None` if there are none.
pub fn corpus_wer<'a>(clips: impl IntoIterator<Item = &'a ClipErrors>) -> Option<f64> {
    let (e, n) = clips
        .into_iter()
        .filter(|c| !c.is_silent())
        .fold((0usize, 0usize), |(e, n), c| {
            (e + c.word_errors, n + c.ref_words)
        });
    (n > 0).then(|| e as f64 / n as f64)
}

/// Corpus CER over clips with a non-empty reference; `None` if there are none.
pub fn corpus_cer<'a>(clips: impl IntoIterator<Item = &'a ClipErrors>) -> Option<f64> {
    let (e, n) = clips
        .into_iter()
        .filter(|c| !c.is_silent())
        .fold((0usize, 0usize), |(e, n), c| {
            (e + c.char_errors, n + c.ref_chars)
        });
    (n > 0).then(|| e as f64 / n as f64)
}

/// Share of silent clips (empty reference) where the engine produced any words.
/// Returns `(inserted, silent_clips)`.
pub fn silent_insertions<'a>(clips: impl IntoIterator<Item = &'a ClipErrors>) -> (usize, usize) {
    clips
        .into_iter()
        .filter(|c| c.is_silent())
        .fold((0, 0), |(i, n), c| {
            (i + usize::from(c.hyp_words > 0), n + 1)
        })
}

/// Counts occurrences of `name` in the reference (case-insensitive, whole
/// words) and how many of them the hypothesis spells exactly (same case and
/// spelling, whole words). Returns `(hits, occurrences)`.
pub fn name_hits(reference: &str, hypothesis: &str, name: &str) -> (usize, usize) {
    let target = words(name, Norm::Standard);
    if target.is_empty() {
        return (0, 0);
    }
    let occurrences = count_seq(&words(reference, Norm::Standard), &target);
    if occurrences == 0 {
        return (0, 0);
    }
    // Exact spelling: compare raw tokens with punctuation trimmed from the ends.
    let exact: Vec<String> = name.split_whitespace().map(str::to_string).collect();
    let hyp: Vec<String> = hypothesis
        .nfc()
        .collect::<String>()
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_string())
        .collect();
    (count_seq(&hyp, &exact).min(occurrences), occurrences)
}

fn count_seq(haystack: &[String], needle: &[String]) -> usize {
    if needle.is_empty() || haystack.len() < needle.len() {
        return 0;
    }
    haystack
        .windows(needle.len())
        .filter(|w| *w == needle)
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalisation() {
        assert_eq!(
            normalized("Hello, World! It's   fine.", Norm::Standard),
            "hello world it s fine"
        );
        assert_eq!(normalized("Hello, World!", Norm::Raw), "Hello, World!");
        // NFC: "e" + combining acute == precomposed "é".
        assert_eq!(
            normalized("Cafe\u{301}", Norm::Standard),
            normalized("Café", Norm::Standard)
        );
        assert!(words("  ...  ", Norm::Standard).is_empty());
    }

    #[test]
    fn edit_distance_known_cases() {
        let w = |s: &str| words(s, Norm::Standard);
        assert_eq!(edit_distance(&w("the cat sat"), &w("the cat sat")), 0);
        assert_eq!(edit_distance(&w("the cat sat"), &w("the bat sat")), 1);
        assert_eq!(edit_distance(&w("the cat sat"), &w("the cat")), 1);
        assert_eq!(edit_distance(&w("the cat sat"), &w("the cat sat down")), 1);
        assert_eq!(edit_distance(&w("a b c d"), &w("x a c d e")), 3);
        let c = |s: &str| s.chars().collect::<Vec<_>>();
        assert_eq!(edit_distance(&c("kitten"), &c("sitting")), 3);
        assert_eq!(edit_distance::<char>(&[], &c("abc")), 3);
        assert_eq!(edit_distance::<char>(&c("abc"), &[]), 3);
    }

    #[test]
    fn clip_and_corpus_wer() {
        let a = ClipErrors::score(
            "The cat sat on the mat.",
            "the cat sat on a mat",
            Norm::Standard,
        );
        assert_eq!((a.ref_words, a.word_errors), (6, 1));
        let b = ClipErrors::score("hello world", "hello", Norm::Standard);
        assert_eq!((b.ref_words, b.word_errors), (2, 1));
        // 2 errors / 8 words.
        assert!((corpus_wer([&a, &b]).unwrap() - 0.25).abs() < 1e-12);
        // Case and punctuation count only in raw mode.
        let raw = ClipErrors::score("Hello, world.", "hello world", Norm::Raw);
        assert_eq!(raw.word_errors, 2);
        let std = ClipErrors::score("Hello, world.", "hello world", Norm::Standard);
        assert_eq!(std.word_errors, 0);
        assert_eq!(std.char_errors, 0);
    }

    #[test]
    fn cer_counts_characters() {
        let c = ClipErrors::score("abc", "abd", Norm::Standard);
        assert_eq!((c.ref_chars, c.char_errors), (3, 1));
        assert!((corpus_cer([&c]).unwrap() - 1.0 / 3.0).abs() < 1e-12);
    }

    #[test]
    fn empty_reference_has_no_wer() {
        let s = ClipErrors::score("", "thank you", Norm::Standard);
        assert!(s.is_silent());
        assert_eq!(s.wer(), None);
        assert_eq!(s.hyp_words, 2);
        let quiet = ClipErrors::score("", "", Norm::Standard);
        // All-silence corpus: WER and CER are null, not 0 or NaN.
        assert_eq!(corpus_wer([&s, &quiet]), None);
        assert_eq!(corpus_cer([&s, &quiet]), None);
        assert_eq!(silent_insertions([&s, &quiet]), (1, 2));
        // Silent clips do not change corpus WER of speech clips.
        let speech = ClipErrors::score("one two", "one two", Norm::Standard);
        assert_eq!(corpus_wer([&s, &speech]), Some(0.0));
    }

    #[test]
    fn punctuation_only_hypothesis_is_not_an_insertion() {
        let s = ClipErrors::score("", " ... ", Norm::Standard);
        assert_eq!(silent_insertions([&s]), (0, 1));
    }

    #[test]
    fn names_exact_match() {
        assert_eq!(
            name_hits("I met Priya today", "I met Priya today.", "Priya"),
            (1, 1)
        );
        assert_eq!(
            name_hits("I met PRIYA today", "i met priya today", "Priya"),
            (0, 1)
        );
        assert_eq!(
            name_hits("I met Priya today", "I met Pria today", "Priya"),
            (0, 1)
        );
        assert_eq!(name_hits("nothing here", "Priya", "Priya"), (0, 0));
        assert_eq!(
            name_hits(
                "ship Claude Code and claude code",
                "Claude Code, Claude Code!",
                "Claude Code"
            ),
            (2, 2)
        );
    }
}
