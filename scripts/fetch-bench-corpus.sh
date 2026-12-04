#!/usr/bin/env bash
# Builds a small speech-to-text bench corpus for crates/minutae-bench.
#
#   scripts/fetch-bench-corpus.sh <out-dir> [N]
#
# Writes, under <out-dir> (which must be outside this repository):
#   librispeech/<utt-id>.wav   N LibriSpeech test-clean utterances, 16 kHz mono 16-bit
#   negatives/*.wav            synthetic clips with no speech (empty references)
#   manifest.jsonl             one {"id","audio","reference","tags"} line per clip
#   downloads/                 the LibriSpeech archive (kept so reruns skip the download)
#
# Needs: curl, tar, ffmpeg. Utterances are picked round-robin over chapters
# (first utterance of every chapter, then the second, ...) so a small N still
# covers many speakers. The selection is deterministic.
set -euo pipefail

usage() { echo "usage: $0 <out-dir> [N=100]" >&2; exit 2; }
[ $# -ge 1 ] || usage
N="${2:-100}"
case "$N" in '' | *[!0-9]*) usage ;; esac

for tool in curl tar ffmpeg; do
  command -v "$tool" >/dev/null || { echo "missing: $tool" >&2; exit 1; }
done

mkdir -p "$1"
OUT="$(cd "$1" && pwd -P)"
REPO="$(cd "$(dirname "$0")/.." && pwd -P)"
case "$OUT/" in
  "$REPO"/*) rmdir "$OUT" 2>/dev/null || true; echo "refusing to write the corpus inside the repository ($REPO); pick another directory" >&2; exit 1 ;;
esac

echo "Licences:"
echo "  LibriSpeech test-clean: CC BY 4.0 (https://www.openslr.org/12). Attribution: Panayotov et al., ICASSP 2015."
echo "  Synthetic negatives: generated locally by ffmpeg in this script; no third-party content."
echo

ARCHIVE="$OUT/downloads/test-clean.tar.gz"
mkdir -p "$OUT/downloads" "$OUT/librispeech" "$OUT/negatives"
if [ ! -f "$OUT/downloads/.test-clean.done" ]; then
  echo "Downloading LibriSpeech test-clean (~346 MB) ..."
  ok=0
  for url in https://www.openslr.org/resources/12/test-clean.tar.gz \
             https://us.openslr.org/resources/12/test-clean.tar.gz \
             https://openslr.elda.org/resources/12/test-clean.tar.gz; do
    if curl -fL --retry 3 -C - -o "$ARCHIVE" "$url"; then ok=1; break; fi
  done
  [ "$ok" = 1 ] || { echo "download failed" >&2; exit 1; }
  echo "Extracting ..."
  tar -xzf "$ARCHIVE" -C "$OUT/downloads"
  touch "$OUT/downloads/.test-clean.done"
fi
SRC="$OUT/downloads/LibriSpeech/test-clean"
[ -d "$SRC" ] || { echo "missing $SRC; delete $OUT/downloads and retry" >&2; exit 1; }

json_escape() { sed -e 's/\\/\\\\/g' -e 's/"/\\"/g'; }

MANIFEST="$OUT/manifest.jsonl"
: > "$MANIFEST.tmp"

# "<rank-in-chapter> <chapter-file> <utt-id> <transcript>" sorted by rank, then chapter.
# Written to a file first: `head` on a pipe would SIGPIPE the producers under pipefail.
ORDER="$OUT/downloads/order.tsv"
find "$SRC" -name '*.trans.txt' | LC_ALL=C sort | while read -r f; do
  awk -v f="$f" '{ printf "%06d\t%s\t%s\n", NR, f, $0 }' "$f"
done | LC_ALL=C sort -t "$(printf '\t')" -k1,1 -k2,2 > "$ORDER"
head -n "$N" "$ORDER" | cut -f3 | while read -r id text; do
  spk="${id%%-*}"
  rest="${id#*-}"
  chap="${rest%%-*}"
  flac="$SRC/$spk/$chap/$id.flac"
  wav="$OUT/librispeech/$id.wav"
  if [ ! -f "$wav" ]; then
    ffmpeg -nostdin -loglevel error -y -i "$flac" -ac 1 -ar 16000 -c:a pcm_s16le "$wav"
  fi
  ref="$(printf '%s' "$text" | json_escape)"
  printf '{"id":"ls-%s","audio":"librispeech/%s.wav","reference":"%s","tags":["librispeech","test-clean","speaker:%s"]}\n' \
    "$id" "$id" "$ref" "$spk" >> "$MANIFEST.tmp"
done

# Synthetic negatives: no speech, so any words the engine prints are insertions.
neg() { # <id> <seconds> <lavfi source> <tag>
  local wav="$OUT/negatives/$1.wav"
  ffmpeg -nostdin -loglevel error -y -f lavfi -i "$3" -t "$2" -ac 1 -ar 16000 -c:a pcm_s16le "$wav"
  printf '{"id":"neg-%s","audio":"negatives/%s.wav","reference":"","tags":["silence","synthetic","negative:%s"]}\n' \
    "$1" "$1" "$4" >> "$MANIFEST.tmp"
}
neg digital-silence-1s  1  "anullsrc=r=16000:cl=mono" digital-silence
neg digital-silence-5s  5  "anullsrc=r=16000:cl=mono" digital-silence
neg digital-silence-30s 30 "anullsrc=r=16000:cl=mono" digital-silence
neg room-tone-10s       10 "anoisesrc=r=16000:color=brown:amplitude=0.004:seed=1,lowpass=f=300" room-tone
neg room-tone-30s       30 "anoisesrc=r=16000:color=brown:amplitude=0.004:seed=2,lowpass=f=300" room-tone
neg white-noise-3s      3  "anoisesrc=r=16000:color=white:amplitude=0.05:seed=3" white-noise
neg pink-noise-3s       3  "anoisesrc=r=16000:color=pink:amplitude=0.05:seed=4" pink-noise
neg pink-noise-8s       8  "anoisesrc=r=16000:color=pink:amplitude=0.02:seed=5" pink-noise

mv "$MANIFEST.tmp" "$MANIFEST"
echo
echo "Wrote $(wc -l < "$MANIFEST" | tr -d ' ') clips to $MANIFEST"
