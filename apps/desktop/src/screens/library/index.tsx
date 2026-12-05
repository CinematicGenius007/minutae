import {
  Button,
  EmptyState,
  FilterChip,
  GroupLabel,
  Spinner,
  cx,
  formatClock,
  formatDuration,
  formatRelativeDate,
  localPhrase,
  usePlatform,
} from "@minutae/ui";
import { type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import { useLocation, useSearch } from "wouter";
import { api } from "../../lib/api";
import type { Answer, Dictation, MeetingListItem, SearchHit, SearchKind } from "../../lib/types";
import { errorText, FOCUS_SEARCH_EVENT, useDebounced, useLoad } from "../../hooks";
import p from "../settings/shared/page.module.css";
import s from "./library.module.css";

const FILTERS: { kind: SearchKind; label: string }[] = [
  { kind: "all", label: "All" },
  { kind: "meetings", label: "Meetings" },
  { kind: "dictations", label: "Dictations" },
  { kind: "actionItems", label: "Action items" },
];

const KIND_LABEL: Record<SearchHit["kind"], string> = {
  meeting: "Meeting",
  dictation: "Dictation",
  actionItem: "Action item",
  summary: "Summary",
};

type AskState =
  | { status: "idle" }
  | { status: "asking"; question: string }
  | { status: "done"; question: string; answer: Answer }
  | { status: "error"; question: string; message: string };

type SearchState =
  | { status: "idle" }
  | { status: "searching"; hits: SearchHit[] | null }
  | { status: "done"; hits: SearchHit[] }
  | { status: "error"; message: string };


/** Renders a snippet with its highlight ranges in ink semibold. */
function Highlighted({ text, ranges }: { text: string; ranges: [number, number][] }) {
  const parts: ReactNode[] = [];
  let at = 0;
  const sorted = [...ranges].filter(([a, b]) => b > a).sort((a, b) => a[0] - b[0]);
  for (const [a, b] of sorted) {
    const start = Math.max(a, at);
    const end = Math.min(b, text.length);
    if (start >= end) continue;
    if (start > at) parts.push(text.slice(at, start));
    parts.push(
      <mark key={start} className={s.mark}>
        {text.slice(start, end)}
      </mark>,
    );
    at = end;
  }
  if (at < text.length) parts.push(text.slice(at));
  return <>{parts}</>;
}

/** "11:02" today, else "Wed 11:02" / "20 Nov 11:02". */
function whenLabel(iso: string): string {
  const d = new Date(iso);
  const rel = formatRelativeDate(d);
  return /^\d/.test(rel) && rel.includes(":") ? rel : `${rel} ${formatClock(d)}`;
}

function hitWhen(h: SearchHit): string {
  if (h.atMs != null && h.kind !== "dictation") return formatDuration(h.atMs);
  return whenLabel(h.date);
}

/** How many recent rows the Library shows before anything is typed. */
const RECENT_LIMIT = 20;

/** One row in the recents list: a meeting or a dictation, newest first. */
interface Recent {
  key: string;
  kind: "meeting" | "dictation";
  id: string;
  title: string;
  /** Meeting takeaway or the dictated text; null when there is nothing to show yet. */
  text: string | null;
  at: string;
}

type Settled<T> = { ok: true; value: T } | { ok: false; error: string };
const settle = <T,>(p: Promise<T>): Promise<Settled<T>> =>
  p.then((value) => ({ ok: true as const, value })).catch((e) => ({ ok: false as const, error: errorText(e) }));

function meetingRecent(m: MeetingListItem): Recent {
  return { key: `m-${m.id}`, kind: "meeting", id: m.id, title: m.title, text: m.takeaway, at: m.startedAt };
}

function dictationRecent(d: Dictation): Recent {
  return {
    key: `d-${d.id}`,
    kind: "dictation",
    id: d.id,
    title: d.targetApp ? `Dictation in ${d.targetApp}` : "Dictation",
    text: d.text.trim() || null,
    at: d.createdAt,
  };
}

function isOnDevice(provider: string): boolean {
  return /ollama|on[- ]device|local|on this|whisper/i.test(provider);
}

export default function LibraryScreen() {
  const platform = usePlatform();
  const [, navigate] = useLocation();
  // Route params live inside the hash (#/library?q=…&focus=1), never in location.search.
  const routeSearch = useSearch();
  const inputRef = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState("");
  const [kind, setKind] = useState<SearchKind>("all");
  const [search, setSearch] = useState<SearchState>({ status: "idle" });
  const [ask, setAsk] = useState<AskState>({ status: "idle" });
  const [retry, setRetry] = useState(0);
  const debounced = useDebounced(query.trim(), 180);

  // Meetings and dictations feed the header counts and the recents list. Each call settles on
  // its own, so a broken dictation history still lets the Meetings chip show recent meetings.
  const [library, reloadLibrary] = useLoad(async () => {
    const [meetings, dictations] = await Promise.all([
      settle(api.listMeetings(1000).then((groups) => groups.flatMap((g) => g.items))),
      settle(api.listDictations(1000)),
    ]);
    return { meetings, dictations };
  });

  // Autofocus when opened with ?focus=1 (⌘K from anywhere); ?q= prefills.
  useEffect(() => {
    const params = new URLSearchParams(routeSearch);
    const q = params.get("q");
    if (q) setQuery(q);
    if (params.get("focus") === "1") inputRef.current?.focus();
  }, [routeSearch]);
  useEffect(() => {
    const onFocus = (e: Event) => {
      const q = (e as CustomEvent<{ query?: string }>).detail?.query;
      if (q) setQuery(q);
      inputRef.current?.focus();
      inputRef.current?.select();
    };
    window.addEventListener(FOCUS_SEARCH_EVENT, onFocus);
    return () => window.removeEventListener(FOCUS_SEARCH_EVENT, onFocus);
  }, []);

  // Typing searches (debounced).
  useEffect(() => {
    if (!debounced) {
      setSearch({ status: "idle" });
      return;
    }
    let live = true;
    setSearch((prev) => ({ status: "searching", hits: prev.status === "done" ? prev.hits : null }));
    api
      .search(debounced, kind)
      .then((hits) => live && setSearch({ status: "done", hits }))
      .catch((e) => live && setSearch({ status: "error", message: errorText(e) }));
    return () => {
      live = false;
    };
  }, [debounced, kind, retry]);

  // Only the latest question may land: each ask (and each edit of the question) bumps the
  // sequence, and an answer for an older sequence is dropped.
  const askSeq = useRef(0);
  const askedFor = useRef<string | null>(null);
  const runAsk = (question: string) => {
    const q = question.trim();
    if (!q) return;
    const mine = ++askSeq.current;
    askedFor.current = q;
    setAsk({ status: "asking", question: q });
    api
      .ask(q)
      .then((answer) => mine === askSeq.current && setAsk({ status: "done", question: q, answer }))
      .catch((e) => mine === askSeq.current && setAsk({ status: "error", question: q, message: errorText(e) }));
  };

  // A new question (edited text) hides the stale answer and cancels one still in flight.
  useEffect(() => {
    if (askedFor.current === null || askedFor.current === query.trim()) return;
    askSeq.current++;
    askedFor.current = null;
    setAsk({ status: "idle" });
  }, [query]);

  const open = (h: SearchHit) => {
    if (h.meetingId) navigate(`/meetings/${h.meetingId}`);
    else if (h.dictationId) navigate("/dictate");
  };

  const hits = search.status === "done" ? search.hits : search.status === "searching" ? search.hits : null;
  const sources = ask.status === "done" && ask.answer.sources.length > 0 && !hits?.length ? ask.answer.sources : hits;
  const showAnswer = ask.status !== "idle";

  // Header counts (best effort; hidden if either call fails).
  const overline = useMemo(() => {
    const local = `all ${localPhrase(platform)}`;
    const meetings = library.data?.meetings;
    const dictations = library.data?.dictations;
    if (!meetings?.ok || !dictations?.ok) return local;
    const m = meetings.value.length;
    const d = dictations.value.length;
    return `${m.toLocaleString()} ${m === 1 ? "meeting" : "meetings"} · ${d.toLocaleString()} ${d === 1 ? "dictation" : "dictations"} · ${local}`;
  }, [library.data, platform]);

  // Before anything is typed: the newest meetings and dictations for the selected chip.
  const recents = useMemo((): { status: "loading" } | { status: "error"; message: string } | { status: "ready"; rows: Recent[]; total: number } => {
    if (!library.data) return { status: "loading" };
    const { meetings, dictations } = library.data;
    const wantMeetings = kind === "all" || kind === "meetings";
    const wantDictations = kind === "all" || kind === "dictations";
    const failed = (wantMeetings && !meetings.ok && meetings.error) || (wantDictations && !dictations.ok && dictations.error);
    if (failed) return { status: "error", message: failed };
    const rows = [
      ...(wantMeetings && meetings.ok ? meetings.value.map(meetingRecent) : []),
      ...(wantDictations && dictations.ok ? dictations.value.map(dictationRecent) : []),
    ].sort((a, b) => Date.parse(b.at) - Date.parse(a.at));
    const total = (meetings.ok ? meetings.value.length : 0) + (dictations.ok ? dictations.value.length : 0);
    return { status: "ready", rows: rows.slice(0, RECENT_LIMIT), total };
  }, [library.data, kind]);

  const openRecent = (r: Recent) => navigate(r.kind === "meeting" ? `/meetings/${r.id}` : "/dictate");

  return (
    <section
      className={cx(p.page, p.noToolbar)}
      aria-labelledby="library-title"
      data-screen="library"
      data-ready={String(library.status !== "loading" && debounced === query.trim() && search.status !== "searching" && ask.status !== "asking")}
    >
      <div className={cx(p.inner, s.stack)}>
        <header className={s.header}>
          <div className={s.overline}>{overline}</div>
          <h1 id="library-title" className={s.title}>
            Library
          </h1>
        </header>

        <form
          className={s.field}
          role="search"
          onSubmit={(e) => {
            e.preventDefault();
            runAsk(query);
          }}
        >
          <svg className={s.fieldIcon} width="20" height="20" viewBox="0 0 24 24" aria-hidden>
            <circle cx="11" cy="11" r="7" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" />
            <path d="M20 20l-4-4" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" />
          </svg>
          <input
            ref={inputRef}
            className={s.input}
            type="search"
            value={query}
            onChange={(e) => setQuery(e.currentTarget.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape" && query) {
                e.preventDefault();
                setQuery("");
              }
            }}
            placeholder="Search or ask anything you've said or heard"
            aria-label="Search or ask"
            aria-describedby="library-hint"
            autoComplete="off"
            spellCheck={false}
          />
          <span id="library-hint" className={s.hint}>
            ⏎ to ask
          </span>
        </form>

        <div className={s.filters} role="group" aria-label="Filter results">
          {FILTERS.map((f) => (
            <FilterChip key={f.kind} selected={kind === f.kind} onClick={() => setKind(f.kind)}>
              {f.label}
            </FilterChip>
          ))}
        </div>

        {!query.trim() && !showAnswer ? (
          <RecentList
            recents={recents}
            kind={kind}
            onOpen={openRecent}
            onRetry={() => void reloadLibrary()}
          />
        ) : (
          <div className={cx(s.results, !showAnswer && s.resultsSingle)}>
            {showAnswer ? (
              <section className={s.answer} aria-live="polite" aria-busy={ask.status === "asking"}>
                <h2 className={p.label}>Answer</h2>
                {ask.status === "asking" ? (
                  <p className={s.asking}>
                    <Spinner /> Reading your library {localPhrase(platform)}…
                  </p>
                ) : ask.status === "error" ? (
                  <div className={s.answerError}>
                    <p className={s.errorText}>Couldn't answer that. {ask.message}</p>
                    <Button variant="quiet" onClick={() => runAsk(ask.question)}>
                      Try again
                    </Button>
                  </div>
                ) : ask.status === "done" ? (
                  <>
                    <p className={s.answerText}>{ask.answer.text}</p>
                    <p className={p.capsMeta}>
                      From {ask.answer.sources.length} {ask.answer.sources.length === 1 ? "source" : "sources"} ·{" "}
                      {isOnDevice(ask.answer.provider) ? "answered on-device" : `answered via ${ask.answer.provider}`}
                    </p>
                  </>
                ) : null}
              </section>
            ) : null}

            <section className={s.sources} aria-labelledby="sources-label" aria-busy={search.status === "searching"}>
              <GroupLabel id="sources-label" as="h2" count={sources ? sources.length : undefined}>
                Sources
              </GroupLabel>
              {search.status === "error" ? (
                <EmptyState
                  title="Search isn't working right now."
                  description={search.message}
                  action={
                    <Button variant="secondary" onClick={() => setRetry((n) => n + 1)}>
                      Try again
                    </Button>
                  }
                />
              ) : sources === null || sources === undefined ? (
                <div className={p.loading}>
                  <Spinner /> Searching…
                </div>
              ) : sources.length === 0 ? (
                <EmptyState
                  title={`Nothing matches “${query.trim()}”.`}
                  description={kind === "all" ? "Try fewer words, or press ⏎ to ask it as a question." : "Try All, or press ⏎ to ask it as a question."}
                />
              ) : (
                <ul>
                  {sources.map((h, i) => (
                    <li key={`${h.kind}-${h.meetingId ?? h.dictationId}-${i}`}>
                      <button type="button" className={s.hit} onClick={() => open(h)}>
                        <span className={s.hitHead}>
                          <span className={s.hitTitle}>{h.title}</span>
                          <span className={s.hitMeta}>
                            {KIND_LABEL[h.kind]} · {hitWhen(h)}
                          </span>
                        </span>
                        <span className={s.snippet}>
                          “<Highlighted text={h.snippet} ranges={h.highlights} />”
                        </span>
                      </button>
                    </li>
                  ))}
                </ul>
              )}
            </section>
          </div>
        )}
      </div>
    </section>
  );
}

const SEARCH_HINT = "Type to find what was said. Press ⏎ to ask a question in plain words; the answer cites its sources.";

const EMPTY_FOR_KIND: Record<Exclude<SearchKind, "all" | "actionItems">, string> = {
  meetings: "No meetings yet.",
  dictations: "No dictations yet.",
};

/** What the Library shows before anything is typed. */
function RecentList({
  recents,
  kind,
  onOpen,
  onRetry,
}: {
  recents: { status: "loading" } | { status: "error"; message: string } | { status: "ready"; rows: Recent[]; total: number };
  kind: SearchKind;
  onOpen: (r: Recent) => void;
  onRetry: () => void;
}) {
  // Action items have no "recent" list of their own; searching is the way in.
  if (kind === "actionItems") {
    return <EmptyState title="Search your action items." description="Type to find a task, an owner or a due date. Press ⏎ to ask about them." />;
  }
  if (recents.status === "ready" && recents.total === 0) {
    return <EmptyState title="Search every meeting and dictation." description={SEARCH_HINT} />;
  }
  if (recents.status === "ready" && recents.rows.length === 0) {
    return <EmptyState title={EMPTY_FOR_KIND[kind === "meetings" ? "meetings" : "dictations"]} description="Try All, or type to search." />;
  }
  return (
    <section className={s.sources} aria-labelledby="recent-label" aria-busy={recents.status === "loading"}>
      <GroupLabel id="recent-label" as="h2" count={recents.status === "ready" ? recents.rows.length : undefined}>
        Recent
      </GroupLabel>
      {recents.status === "loading" ? (
        <div className={p.loading} role="status" aria-live="polite">
          <Spinner /> Loading recent items…
        </div>
      ) : recents.status === "error" ? (
        <div role="alert">
          <EmptyState
            title="Couldn't load your recent items."
            description={recents.message}
            action={
              <Button variant="secondary" onClick={onRetry}>
                Try again
              </Button>
            }
          />
        </div>
      ) : (
        <ul>
          {recents.rows.map((r) => (
            <li key={r.key}>
              <button type="button" className={s.hit} onClick={() => onOpen(r)}>
                <span className={s.hitHead}>
                  <span className={s.hitTitle}>{r.title}</span>
                  <span className={s.hitMeta}>
                    {KIND_LABEL[r.kind]} · {whenLabel(r.at)}
                  </span>
                </span>
                {r.text ? <span className={cx(s.snippet, s.clamp)}>{r.text}</span> : null}
              </button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
