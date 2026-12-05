import { Button, EmptyState, GroupLabel, Spinner, StatusDot, Tag, type StatusTone, TextField, cx, useToast } from "@minutae/ui";
import { type ReactNode, useState } from "react";
import { Link } from "wouter";
import { errorText, useQuery } from "../../../hooks";
import { api } from "../../../lib/api";
import type { DictationApp, LexiconEntry, LexiconInput, LexiconState } from "../../../lib/types";
import p from "../shared/page.module.css";
import v from "./vocabulary.module.css";

/** Two sightings promote a learned word. Keep in step with `PROMOTE_AFTER` in minutae-store. */
const PROMOTE_AT = 2;
/** Learned rows shown before "Show all learned words". */
const LEARNED_VISIBLE = 6;
const JUST_NOW_MS = 60_000;
const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/** "heard → written", with the heard half muted. The arrow is read as "written as". */
function Pair({ entry }: { entry: LexiconEntry }) {
  if (entry.kind !== "replacement" || !entry.heard) return <span className={v.phrase}>{entry.phrase}</span>;
  return (
    <span className={v.phrase}>
      <span className={v.heard}>{entry.heard}</span>
      <span aria-hidden className={v.arrow}>
        →
      </span>
      <span className="mn-sr-only"> written as </span>
      {entry.phrase}
    </span>
  );
}

const plain = (entry: LexiconEntry) => (entry.kind === "replacement" && entry.heard ? `${entry.heard} → ${entry.phrase}` : entry.phrase);

/** "today", or "on Dec 3". */
function when(iso: string | null, now: Date): string {
  if (!iso) return "earlier";
  const at = new Date(iso);
  const sameDay = at.getFullYear() === now.getFullYear() && at.getMonth() === now.getMonth() && at.getDate() === now.getDate();
  return sameDay ? "today" : `on ${MONTHS[at.getMonth()]} ${at.getDate()}`;
}

const isDropped = (entry: LexiconEntry) => entry.state === "muted" && entry.mutedReason === "reverted";

function sourceText(entry: LexiconEntry, now: Date): string {
  if (isDropped(entry)) return `You changed it back ${when(entry.stateChangedAt, now)}`;
  if (entry.source === "people") return `From People, named ${when(entry.createdAt, now)}`;
  const seen = when(entry.lastSeenAt ?? entry.createdAt, now);
  return entry.evidenceCount >= PROMOTE_AT ? `From ${entry.evidenceCount} edits, last ${seen}` : `From your edit ${seen}`;
}

function justChanged(entry: LexiconEntry, now: Date): boolean {
  return entry.state === "active" && !!entry.stateChangedAt && now.getTime() - Date.parse(entry.stateChangedAt) < JUST_NOW_MS;
}

function status(entry: LexiconEntry, now: Date): { tone: StatusTone; label: string } {
  if (entry.state === "pending") return { tone: "pending", label: `Pending · ${entry.evidenceCount} of ${PROMOTE_AT}` };
  if (entry.state === "active") {
    if (justChanged(entry, now)) return { tone: "ok", label: "Active · just now" };
    return { tone: "ok", label: entry.hits > 0 ? `Active · used ${entry.hits}×` : "Active · not used yet" };
  }
  if (isDropped(entry)) return { tone: "off", label: "Dropped" };
  return { tone: "off", label: entry.mutedReason === "unused" ? "Muted · 90 days" : "Muted · off" };
}

function counts(learned: LexiconEntry[]): string {
  const n = (test: (e: LexiconEntry) => boolean) => learned.filter(test).length;
  const parts = [
    [n((e) => e.state === "pending"), "pending"],
    [n((e) => e.state === "active"), "active"],
    [n((e) => e.state === "muted" && !isDropped(e)), "muted"],
    [n(isDropped), "dropped"],
  ] as const;
  const shown = parts.filter(([count]) => count > 0).map(([count, word]) => `${count} ${word}`);
  return shown.length > 0 ? shown.join(" · ") : "0 words";
}

/** The scope key the backend stores: trimmed, no ".exe", lower case. */
const scopeKey = (value: string) => value.trim().replace(/\.exe$/i, "").toLowerCase();

function scopeName(scope: string | null, apps: DictationApp[]): string {
  if (scope === null) return "all apps";
  const known = apps.find((app) => scopeKey(app.app.value) === scope);
  if (known) return `${known.displayName} only`;
  const tail = scope.split(/[./\\]/).filter(Boolean).pop() ?? scope;
  return `${tail.charAt(0).toUpperCase()}${tail.slice(1)} only`;
}

/** Words typed in the first field may carry the pair themselves: "k8s → Kubernetes". */
function parseInput(heard: string, writeAs: string): LexiconInput | null {
  let first = heard.trim();
  let second = writeAs.trim();
  if (!second) {
    const split = first.split(/\s*(?:→|->)\s*/);
    if (split.length === 2 && split[0] && split[1]) [first, second] = split as [string, string];
  }
  if (!first) return null;
  const base = { source: "user", state: "active", appScope: null } as const;
  return second
    ? { ...base, kind: "replacement", heard: first, phrase: second }
    : { ...base, kind: "spelling", heard: null, phrase: first };
}

export function VocabularySection() {
  const toast = useToast();
  const lex = useQuery(() => api.listLexicon(), []);
  const apps = useQuery(() => api.listDictationApps(), []);
  const [heard, setHeard] = useState("");
  const [writeAs, setWriteAs] = useState("");
  const [saving, setSaving] = useState(false);
  const [showAll, setShowAll] = useState(false);
  const now = new Date();

  const entries = lex.data ?? [];
  const spellings = entries.filter((e) => e.source === "user" && e.kind === "spelling");
  const replacements = entries.filter((e) => e.source === "user" && e.kind === "replacement");
  const activity = (e: LexiconEntry) => Date.parse(e.stateChangedAt ?? e.lastSeenAt ?? e.createdAt);
  const learned = entries.filter((e) => e.source !== "user").sort((a, b) => activity(b) - activity(a));
  const shownLearned = showAll ? learned : learned.slice(0, LEARNED_VISIBLE);
  const ready = !!lex.data && !lex.error;

  const run = async (change: () => Promise<void>) => {
    if (saving) return;
    setSaving(true);
    try {
      await change();
    } catch (error) {
      toast.show({ title: errorText(error) });
    } finally {
      setSaving(false);
    }
  };

  const merge = (entry: LexiconEntry) =>
    lex.setData((rows) => [...(rows ?? []).filter(({ id }) => id !== entry.id), entry]);
  const drop = (id: string) => lex.setData((rows) => rows?.filter((row) => row.id !== id));
  const setState = (entry: LexiconEntry, next: LexiconState) =>
    run(async () => merge(await api.setLexiconState(entry.id, next)));
  const remove = (entry: LexiconEntry) =>
    run(async () => {
      await api.deleteLexiconEntry(entry.id);
      drop(entry.id);
    });

  const add = () => {
    const input = parseInput(heard, writeAs);
    if (!input || !ready) return;
    const same = (e: LexiconEntry) => e.source === "user" && e.kind === input.kind && e.phrase.toLowerCase() === input.phrase.toLowerCase()
      && (e.heard ?? "").toLowerCase() === (input.heard ?? "").toLowerCase() && e.appScope === null;
    if (entries.some(same)) {
      setHeard("");
      setWriteAs("");
      return;
    }
    void run(async () => {
      merge(await api.upsertLexiconEntry(input));
      setHeard("");
      setWriteAs("");
    });
  };

  const pairing = heard.trim() !== "" || writeAs !== "";
  const canAdd = ready && !saving && parseInput(heard, writeAs) !== null;
  const learnedActions = (entry: LexiconEntry): ReactNode[] => {
    const label = plain(entry);
    const action = (name: string, onClick: () => void) => (
      <Button key={name} variant="quiet" aria-label={`${name} ${label}`} onClick={onClick} disabled={saving}>
        {name}
      </Button>
    );
    // A person's name comes back while a speaker still has it, so it is turned off, not removed.
    if (entry.source === "people") {
      return entry.state === "muted"
        ? [action("Turn on", () => void setState(entry, "active"))]
        : [action("Turn off", () => void setState(entry, "muted"))];
    }
    if (entry.state === "pending") return [action("Keep", () => void setState(entry, "active")), action("Remove", () => void remove(entry))];
    if (entry.state === "active") {
      return justChanged(entry, now) ? [action("Undo", () => void setState(entry, "pending"))] : [action("Remove", () => void remove(entry))];
    }
    if (isDropped(entry)) return [action("Restore", () => void setState(entry, "active"))];
    return [action("Turn on", () => void setState(entry, "active")), action("Remove", () => void remove(entry))];
  };

  return (
    <div className={v.page} data-ready={String(!lex.loading)}>
      <header className={v.header}>
        <nav aria-label="Breadcrumb" className={v.crumbs}>
          <Link href="/settings/dictation" className={v.crumbLink}>
            Dictation
          </Link>{" "}
          <span aria-hidden>›</span> <span aria-current="page">Vocabulary</span>
        </nav>
        <p className={v.lead}>Words Minutae should spell your way. Used for dictation and meeting transcripts.</p>
      </header>

      {lex.loading ? (
        <div className={p.loading} role="status" aria-live="polite">
          <Spinner /> Loading your words…
        </div>
      ) : lex.error || !lex.data ? (
        <div role="alert">
          <EmptyState
            title="Couldn't load your words."
            description={lex.error?.message}
            action={
              <Button variant="secondary" onClick={() => void lex.refetch()}>
                Try again
              </Button>
            }
          />
        </div>
      ) : (
        <>
          <section className={v.block} aria-labelledby="v-words">
            <GroupLabel as="h2" id="v-words" count={pairing ? "Type → to add a replacement" : "Names, products, jargon"}>
              Your words
            </GroupLabel>
            <form
              className={v.form}
              onSubmit={(e) => {
                e.preventDefault();
                add();
              }}
            >
              <TextField
                className={v.field}
                aria-label="Add a word"
                placeholder="Add a word, or heard → written"
                mono={pairing}
                value={heard}
                readOnly={saving}
                onChange={(e) => setHeard(e.currentTarget.value)}
                trailing={
                  pairing ? undefined : (
                    <Button type="submit" className={v.addInline} disabled={!canAdd}>
                      Add
                    </Button>
                  )
                }
              />
              {pairing ? (
                <>
                  <span aria-hidden className={v.formArrow}>
                    →
                  </span>
                  <TextField
                    className={v.field}
                    aria-label="Write as"
                    placeholder="Write as"
                    mono
                    value={writeAs}
                    readOnly={saving}
                    onChange={(e) => setWriteAs(e.currentTarget.value)}
                  />
                  <Button type="submit" variant="secondary" disabled={!canAdd}>
                    Add
                  </Button>
                </>
              ) : null}
            </form>
            {spellings.length > 0 ? (
              <ul className={v.tags} aria-label="Words it knows" aria-busy={saving}>
                {spellings.map((entry) => (
                  <li key={entry.id}>
                    <Tag onRemove={() => void remove(entry)}>{entry.phrase}</Tag>
                  </li>
                ))}
              </ul>
            ) : replacements.length === 0 ? (
              <p className={v.hint}>None yet. Add a teammate's name, a product, or a fix like k8s → Kubernetes.</p>
            ) : null}
          </section>

          {replacements.length > 0 ? (
            <section aria-labelledby="v-replacements">
              <GroupLabel as="h2" id="v-replacements" count="Whole words, any case">
                Replacements
              </GroupLabel>
              <ul className={v.rows} role="list">
                {replacements.map((entry) => (
                  <li key={entry.id} className={v.row}>
                    <Pair entry={entry} />
                    <span className={v.source}>Added by you · {scopeName(entry.appScope, apps.data ?? [])}</span>
                    <span className={v.status}>
                      <span className={v.used}>{entry.hits > 0 ? `used ${entry.hits}×` : "not used yet"}</span>
                    </span>
                    <span className={v.actions}>
                      <Button variant="quiet" aria-label={`Remove ${plain(entry)}`} onClick={() => void remove(entry)} disabled={saving}>
                        Remove
                      </Button>
                    </span>
                  </li>
                ))}
              </ul>
            </section>
          ) : null}

          <section aria-labelledby="v-learned">
            <GroupLabel as="h2" id="v-learned" count={counts(learned)}>
              Learned
            </GroupLabel>
            {learned.length === 0 ? (
              <div className={v.empty}>
                <h3 className={v.emptyTitle}>Nothing learned yet</h3>
                <p className={v.emptyBody}>
                  Fix a word in a past dictation and Minutae remembers it here. You can undo anything it learns.
                </p>
                <Link href="/dictate" className={v.textLink}>
                  Open Dictate history
                </Link>
              </div>
            ) : (
              <>
                <p className={v.explain}>
                  Learned from your fixes. Pending until you fix it twice or keep it. If you change a fix back, Minutae drops it.
                </p>
                <ul className={v.rows} role="list">
                  {shownLearned.map((entry) => {
                    const state = status(entry, now);
                    return (
                      <li key={entry.id} className={cx(v.row, isDropped(entry) && v.dropped, entry.state === "muted" && v.dim)}>
                        <Pair entry={entry} />
                        <span className={v.source}>{sourceText(entry, now)}</span>
                        <span className={v.status}>
                          <StatusDot tone={state.tone} variant="meta" label={state.label} />
                        </span>
                        <span className={v.actions}>{learnedActions(entry)}</span>
                      </li>
                    );
                  })}
                </ul>
                {learned.length > LEARNED_VISIBLE ? (
                  <Button variant="quiet" className={v.more} aria-expanded={showAll} onClick={() => setShowAll((open) => !open)}>
                    {showAll ? "Show fewer" : "Show all learned words"}
                  </Button>
                ) : null}
              </>
            )}
          </section>
        </>
      )}
    </div>
  );
}
