#!/usr/bin/env python3
"""Rebuilds common-words.txt from SCOWL (http://wordlist.aspell.net/).

Usage: python3 build-common-words.py path/to/scowl-2020.12.07 > common-words.txt

Takes the lowercase entries of SCOWL's english-words and american-words lists
up to size 35 (the "small" dictionary, about 39 000 words with inflections)
and keeps only the words that `is_common_word` in src/common_words.rs cannot
already derive by stripping a regular suffix ("prisms" -> "prism",
"stopped" -> "stop"). The stemming rules below must match STEMS and
`undouble` in that file, so every SCOWL word is still recognised.
"""

import glob
import os
import re
import sys

LEVEL = 35
STEMS = [
    ("ies", "y"), ("ier", "y"), ("iest", "y"), ("ily", "y"),
    ("es", ""), ("s", ""), ("ed", ""), ("ed", "e"), ("ing", ""), ("ing", "e"),
    ("er", ""), ("er", "e"), ("est", ""), ("est", "e"), ("ly", ""),
]
UNDOUBLE = ("ed", "ing", "er", "est")
DEPTH = 3
MIN_STEM = 3


def stems(word):
    for suffix, replacement in STEMS:
        if word.endswith(suffix) and len(word) - len(suffix) >= MIN_STEM:
            yield word[: -len(suffix)] + replacement
    for suffix in UNDOUBLE:
        if word.endswith(suffix):
            base = word[: -len(suffix)]
            if len(base) >= MIN_STEM + 1 and base[-1] == base[-2]:
                yield base[:-1]


def known(word, kept, depth=DEPTH):
    if word in kept:
        return True
    return depth > 0 and any(known(stem, kept, depth - 1) for stem in stems(word))


def main(root):
    words = set()
    for path in glob.glob(os.path.join(root, "final", "*-words.*")):
        name = os.path.basename(path)
        prefix, level = name.rsplit(".", 1)
        if prefix not in ("english-words", "american-words") or int(level) > LEVEL:
            continue
        with open(path, encoding="latin-1") as f:
            words.update(w.strip() for w in f if re.fullmatch(r"[a-z]+", w.strip()))
    kept = set()
    for word in sorted(words, key=lambda w: (len(w), w)):
        if not known(word, kept):
            kept.add(word)
    assert all(known(word, kept) for word in words)
    print("# Common English words for Minutae dictation (see common_words.rs).")
    print("# Derived from SCOWL 2020.12.07, english-words + american-words, size <= 35,")
    print("# by data/build-common-words.py. Copyright 2000-2018 Kevin Atkinson and others;")
    print("# permissive licence (no fee, keep the notice): see data/SCOWL-LICENSE.txt.")
    for word in sorted(kept):
        print(word)


if __name__ == "__main__":
    main(sys.argv[1])
