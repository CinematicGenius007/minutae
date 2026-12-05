use chrono::{DateTime, Duration, Utc};
use minutae_core::dictation::executable_stem;
use rusqlite::{Row, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Result, Store, StoreError, enum_from, enum_str, from_ms, ms, now_ms, parse_uuid};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LexiconKind {
    Spelling,
    Replacement,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LexiconSource {
    User,
    Learned,
    People,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LexiconState {
    Pending,
    Active,
    Muted,
}

/// Why an entry is muted. Learned entries mute on their own; the reason
/// tells the UI which words and action to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MutedReason {
    /// Not used for [`MUTE_UNUSED_AFTER_DAYS`]. A new sighting turns it back on.
    Unused,
    /// The user changed the fix back. It stays off until they restore it.
    Reverted,
    /// The user turned it off.
    User,
}

/// Sightings that turn a pending learned entry on. One accept also does.
pub const PROMOTE_AFTER: u32 = 2;

/// Active learned entries not used for this long are muted.
pub const MUTE_UNUSED_AFTER_DAYS: i64 = 90;

/// Most learned entries kept. Past this, the least useful ones are deleted.
pub const LEARNED_CAP: u32 = 300;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LexiconFilters {
    pub kind: Option<LexiconKind>,
    pub source: Option<LexiconSource>,
    pub state: Option<LexiconState>,
    /// When supplied, include global entries and entries for this app.
    pub app_scope: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LexiconInput {
    pub phrase: String,
    pub kind: LexiconKind,
    pub heard: Option<String>,
    pub source: LexiconSource,
    pub state: LexiconState,
    #[serde(default)]
    pub evidence_count: u32,
    pub app_scope: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexiconEntry {
    pub id: Uuid,
    pub phrase: String,
    pub kind: LexiconKind,
    pub heard: Option<String>,
    pub source: LexiconSource,
    pub state: LexiconState,
    pub evidence_count: u32,
    pub hits: u32,
    pub last_used_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub app_scope: Option<String>,
    /// The latest edit that taught this entry.
    pub last_seen_at: Option<DateTime<Utc>>,
    /// When the state last changed; the 90-day unused clock starts here.
    pub state_changed_at: Option<DateTime<Utc>>,
    pub muted_reason: Option<MutedReason>,
}

const COLUMNS: &str = "id, phrase, kind, heard, source, state, evidence_count, hits, last_used_at, created_at, app_scope, last_seen_at, state_changed_at, muted_reason";

fn entry(row: &Row<'_>) -> rusqlite::Result<LexiconEntry> {
    Ok(LexiconEntry {
        id: parse_uuid(&row.get::<_, String>(0)?)?,
        phrase: row.get(1)?,
        kind: enum_from(&row.get::<_, String>(2)?)?,
        heard: row.get(3)?,
        source: enum_from(&row.get::<_, String>(4)?)?,
        state: enum_from(&row.get::<_, String>(5)?)?,
        evidence_count: row.get(6)?,
        hits: row.get(7)?,
        last_used_at: row.get::<_, Option<i64>>(8)?.map(from_ms),
        created_at: from_ms(row.get(9)?),
        app_scope: row.get(10)?,
        last_seen_at: row.get::<_, Option<i64>>(11)?.map(from_ms),
        state_changed_at: row.get::<_, Option<i64>>(12)?.map(from_ms),
        muted_reason: row
            .get::<_, Option<String>>(13)?
            .map(|reason| enum_from(&reason))
            .transpose()?,
    })
}

/// SQL for the reason that goes with a new state: muted by the user, or none.
const REASON_FOR_STATE: &str = "CASE WHEN excluded.state = 'muted' THEN 'user' END";

/// Deletes learned entries past [`LEARNED_CAP`], never `keep`. Goes first:
/// muted (unused or by the user), then pending, then entries dropped because
/// the user changed them back (they stop us relearning a fix the user
/// rejected), then active. Inside each, the least recently useful.
fn enforce_cap(c: &rusqlite::Connection, keep: &str) -> rusqlite::Result<usize> {
    c.execute(
        "DELETE FROM lexicon WHERE id IN (
             SELECT id FROM lexicon
             WHERE source = 'learned' AND id != ?1
             ORDER BY CASE
                     WHEN state = 'muted' AND muted_reason != 'reverted' THEN 0
                     WHEN state = 'pending' THEN 1
                     WHEN state = 'muted' THEN 2
                     ELSE 3 END,
                 max(coalesce(last_used_at, 0), coalesce(last_seen_at, 0),
                     coalesce(state_changed_at, created_at)),
                 rowid
             LIMIT max(0, (SELECT count(*) FROM lexicon WHERE source = 'learned') - ?2))",
        params![keep, LEARNED_CAP],
    )
}

fn scope_key(scope: &str) -> String {
    executable_stem(scope.trim()).to_ascii_lowercase()
}

/// Trims the identity fields and checks they fit the entry's kind.
fn validate<'a>(
    kind: LexiconKind,
    phrase: &'a str,
    heard: Option<&'a str>,
    app_scope: Option<&str>,
) -> Result<(&'a str, Option<&'a str>, Option<String>)> {
    let phrase = phrase.trim();
    let heard = heard.map(str::trim);
    let scope = app_scope.map(scope_key);
    if phrase.is_empty() {
        return Err(StoreError::Invalid("Enter a lexicon phrase.".into()));
    }
    match (kind, heard) {
        (LexiconKind::Spelling, None) => {}
        (LexiconKind::Replacement, Some(text)) if !text.is_empty() => {}
        (LexiconKind::Spelling, Some(_)) => {
            return Err(StoreError::Invalid(
                "Only replacements have a heard phrase.".into(),
            ));
        }
        (LexiconKind::Replacement, _) => {
            return Err(StoreError::Invalid("Enter the phrase to replace.".into()));
        }
    }
    if scope.as_deref() == Some("") {
        return Err(StoreError::Invalid(
            "Enter an app identifier or omit the app scope.".into(),
        ));
    }
    Ok((phrase, heard, scope))
}

impl Store {
    pub fn list_lexicon(&self, filters: &LexiconFilters) -> Result<Vec<LexiconEntry>> {
        self.query_lexicon(filters, filters.app_scope.is_some())
    }

    fn query_lexicon(
        &self,
        filters: &LexiconFilters,
        limit_to_scope: bool,
    ) -> Result<Vec<LexiconEntry>> {
        self.read(|c| {
            let mut stmt = c.prepare_cached(&format!(
                "SELECT {COLUMNS} FROM lexicon
                 WHERE (?1 IS NULL OR kind = ?1)
                   AND (?2 IS NULL OR source = ?2)
                   AND (?3 IS NULL OR state = ?3)
                   AND (NOT ?4 OR app_scope IS NULL OR app_scope = ?5)
                 ORDER BY rowid"
            ))?;
            let args = params![
                filters.kind.as_ref().map(enum_str),
                filters.source.as_ref().map(enum_str),
                filters.state.as_ref().map(enum_str),
                limit_to_scope,
                filters.app_scope.as_deref().map(scope_key),
            ];
            Ok(stmt
                .query_map(args, entry)?
                .collect::<rusqlite::Result<_>>()?)
        })
    }

    /// Upsert by (kind, phrase, heard, app_scope), preserving ID and usage history.
    pub fn upsert_lexicon_entry(&self, input: &LexiconInput) -> Result<LexiconEntry> {
        let (phrase, heard, scope) = validate(
            input.kind,
            &input.phrase,
            input.heard.as_deref(),
            input.app_scope.as_deref(),
        )?;
        self.write(|c| {
            Ok(c.query_row(
                &format!(
                    "INSERT INTO lexicon (id, phrase, kind, heard, source, state, evidence_count,
                         created_at, app_scope, last_seen_at, state_changed_at, muted_reason)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?8, ?8,
                         CASE WHEN ?6 = 'muted' THEN 'user' END)
                     ON CONFLICT(kind, phrase, coalesce(heard, ''), coalesce(app_scope, ''))
                     DO UPDATE SET source = excluded.source, state = excluded.state,
                         evidence_count = excluded.evidence_count,
                         state_changed_at = CASE WHEN lexicon.state = excluded.state
                             THEN lexicon.state_changed_at ELSE excluded.state_changed_at END,
                         muted_reason = CASE WHEN lexicon.state = excluded.state
                             THEN lexicon.muted_reason ELSE {REASON_FOR_STATE} END
                     RETURNING {COLUMNS}"
                ),
                params![
                    Uuid::new_v4().to_string(),
                    phrase,
                    enum_str(&input.kind),
                    heard,
                    enum_str(&input.source),
                    enum_str(&input.state),
                    input.evidence_count,
                    now_ms(),
                    scope,
                ],
                entry,
            )?)
        })
    }

    /// Records one sighting of a correction learned from a user's edit
    /// (DIC-22, DIC-23). A new entry starts as `source = learned, state =
    /// pending` with one piece of evidence. A repeat adds one to
    /// `evidence_count` and:
    /// - turns a pending learned entry on at [`PROMOTE_AFTER`] sightings;
    /// - turns a learned entry muted for being unused back on;
    /// - leaves everything else alone, so a user's own entry, one the user
    ///   turned off, or one dropped because the user changed it back is never
    ///   turned on by learning.
    ///
    /// Past [`LEARNED_CAP`] learned entries, the least useful are deleted.
    pub fn record_learned_candidate(
        &self,
        kind: LexiconKind,
        phrase: &str,
        heard: Option<&str>,
        app_scope: Option<&str>,
    ) -> Result<LexiconEntry> {
        let (phrase, heard, scope) = validate(kind, phrase, heard, app_scope)?;
        self.transaction(|tx| {
            let saved = tx.query_row(
                &format!(
                    "INSERT INTO lexicon (id, phrase, kind, heard, source, state, evidence_count,
                         created_at, app_scope, last_seen_at, state_changed_at)
                     VALUES (?1, ?2, ?3, ?4, 'learned', 'pending', 1, ?5, ?6, ?5, ?5)
                     ON CONFLICT(kind, phrase, coalesce(heard, ''), coalesce(app_scope, ''))
                     DO UPDATE SET
                         evidence_count = lexicon.evidence_count + 1,
                         last_seen_at = excluded.last_seen_at,
                         state = CASE WHEN {wakes} THEN 'active' ELSE lexicon.state END,
                         state_changed_at = CASE WHEN {wakes}
                             THEN excluded.last_seen_at ELSE lexicon.state_changed_at END,
                         muted_reason = CASE WHEN {wakes} THEN NULL ELSE lexicon.muted_reason END
                     RETURNING {COLUMNS}",
                    wakes = format!(
                        "(lexicon.source = 'learned' AND (
                             (lexicon.state = 'pending' AND lexicon.evidence_count + 1 >= {PROMOTE_AFTER})
                          OR (lexicon.state = 'muted' AND lexicon.muted_reason = 'unused')))"
                    ),
                ),
                params![
                    Uuid::new_v4().to_string(), phrase, enum_str(&kind), heard, now_ms(), scope,
                ],
                entry,
            )?;
            enforce_cap(tx, &saved.id.to_string())?;
            Ok(saved)
        })
    }

    /// The user changed a learned fix back (DIC-23): every pending or active
    /// learned entry that writes `phrase`, globally or for this app, is muted
    /// as reverted. Returns the entries it dropped. User and people entries
    /// are never touched.
    pub fn drop_reverted_learned(
        &self,
        phrase: &str,
        app_scope: Option<&str>,
    ) -> Result<Vec<LexiconEntry>> {
        let phrase = phrase.trim();
        if phrase.is_empty() {
            return Ok(Vec::new());
        }
        let scope = app_scope.map(scope_key);
        self.write(|c| {
            let mut stmt = c.prepare_cached(&format!(
                "UPDATE lexicon SET state = 'muted', muted_reason = 'reverted', state_changed_at = ?3
                 WHERE source = 'learned' AND state IN ('pending', 'active') AND phrase = ?1
                   AND (app_scope IS NULL OR app_scope = ?2)
                 RETURNING {COLUMNS}"
            ))?;
            Ok(stmt
                .query_map(params![phrase, scope, now_ms()], entry)?
                .collect::<rusqlite::Result<_>>()?)
        })
    }

    /// Keeps one spelling entry per person name (DIC-27): every name the user
    /// gave a meeting speaker or a voice profile. A missing name is added as
    /// `source = people, state = active`; a name no speaker or profile uses
    /// any more loses its people entry. An entry the user already has for the
    /// same word (typed, learned, or muted) is left alone, so this never
    /// turns a word back on. Returns `(added, removed)`.
    pub fn sync_people_names(&self) -> Result<(usize, usize)> {
        self.transaction(|tx| {
            let mut names: Vec<String> = Vec::new();
            {
                let mut stmt = tx.prepare(
                    "SELECT display_name FROM speakers WHERE display_name IS NOT NULL
                     UNION SELECT name FROM speaker_profiles",
                )?;
                for name in stmt.query_map([], |r| r.get::<_, String>(0))? {
                    let name = name?;
                    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
                    if name.chars().count() >= 2 && !names.contains(&name) {
                        names.push(name);
                    }
                }
            }
            let now = now_ms();
            let mut added = 0;
            for name in &names {
                added += tx.execute(
                    "INSERT INTO lexicon (id, phrase, kind, heard, source, state, evidence_count,
                         created_at, app_scope, last_seen_at, state_changed_at, muted_reason)
                     VALUES (?1, ?2, 'spelling', NULL, 'people', 'active', 0, ?3, NULL, ?3, ?3, NULL)
                     ON CONFLICT(kind, phrase, coalesce(heard, ''), coalesce(app_scope, ''))
                     DO NOTHING",
                    params![Uuid::new_v4().to_string(), name, now],
                )?;
            }
            let stale: Vec<(String, String)> = {
                let mut stmt = tx.prepare(
                    "SELECT id, phrase FROM lexicon WHERE source = 'people' AND kind = 'spelling'",
                )?;
                stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<rusqlite::Result<Vec<_>>>()?
            };
            let mut removed = 0;
            for (id, phrase) in stale {
                if !names.contains(&phrase) {
                    removed += tx.execute("DELETE FROM lexicon WHERE id = ?1", [id])?;
                }
            }
            Ok((added, removed))
        })
    }

    /// Mutes active learned entries that have not been used, taught again or
    /// turned on for [`MUTE_UNUSED_AFTER_DAYS`] before `now`. Returns how many.
    pub fn mute_unused_learned(&self, now: DateTime<Utc>) -> Result<usize> {
        let cutoff = ms(now - Duration::days(MUTE_UNUSED_AFTER_DAYS));
        self.write(|c| {
            Ok(c.execute(
                "UPDATE lexicon SET state = 'muted', muted_reason = 'unused', state_changed_at = ?2
                 WHERE source = 'learned' AND state = 'active'
                   AND max(coalesce(last_used_at, 0), coalesce(last_seen_at, 0),
                           coalesce(state_changed_at, created_at)) < ?1",
                params![cutoff, ms(now)],
            )?)
        })
    }

    pub fn set_lexicon_state(&self, id: Uuid, state: LexiconState) -> Result<LexiconEntry> {
        self.write(|c| {
            c.query_row(
                &format!(
                    "UPDATE lexicon SET state = ?2,
                         state_changed_at = CASE WHEN state = ?2 THEN state_changed_at ELSE ?3 END,
                         muted_reason = CASE WHEN state = ?2 THEN muted_reason
                             WHEN ?2 = 'muted' THEN 'user' END
                     WHERE id = ?1 RETURNING {COLUMNS}"
                ),
                params![id.to_string(), enum_str(&state), now_ms()],
                entry,
            )
            .map_err(|error| match error {
                rusqlite::Error::QueryReturnedNoRows => StoreError::NotFound(id.to_string()),
                other => other.into(),
            })
        })
    }

    pub fn delete_lexicon_entry(&self, id: Uuid) -> Result<()> {
        self.write(|c| {
            c.execute("DELETE FROM lexicon WHERE id = ?1", [id.to_string()])?;
            Ok(())
        })
    }

    pub fn record_hit(&self, id: Uuid) -> Result<()> {
        self.write(|c| {
            c.execute(
                "UPDATE lexicon SET hits = hits + 1, last_used_at = ?2 WHERE id = ?1",
                params![id.to_string(), now_ms()],
            )?;
            Ok(())
        })
    }

    fn active_entries(
        &self,
        kind: LexiconKind,
        app_scope: Option<&str>,
    ) -> Result<Vec<LexiconEntry>> {
        self.query_lexicon(
            &LexiconFilters {
                kind: Some(kind),
                state: Some(LexiconState::Active),
                app_scope: app_scope.map(str::to_owned),
                ..Default::default()
            },
            true,
        )
    }

    pub fn active_spellings(&self, app_scope: Option<&str>) -> Result<Vec<String>> {
        Ok(self
            .active_entries(LexiconKind::Spelling, app_scope)?
            .into_iter()
            .map(|entry| entry.phrase)
            .collect())
    }

    pub fn active_replacements(&self, app_scope: Option<&str>) -> Result<Vec<LexiconEntry>> {
        self.active_entries(LexiconKind::Replacement, app_scope)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spelling(phrase: &str) -> LexiconInput {
        LexiconInput {
            phrase: phrase.into(),
            kind: LexiconKind::Spelling,
            heard: None,
            source: LexiconSource::User,
            state: LexiconState::Active,
            evidence_count: 0,
            app_scope: None,
        }
    }

    #[test]
    fn upgrades_legacy_settings_on_disk_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("minutae-v4.db");
        {
            let mut conn = rusqlite::Connection::open(&path).unwrap();
            crate::schema::migrate_to(&mut conn, 7).unwrap();
            conn.execute(
                "INSERT INTO settings (id, json, updated_at) VALUES (1, ?1, 0)",
                [r#"{"appearance":"dark","vocabulary":["SwiftUI","Minutae","SwiftUI","  "]}"#],
            )
            .unwrap();
        }

        let store = Store::open(&path).unwrap();
        let migrated = store.list_lexicon(&LexiconFilters::default()).unwrap();
        assert_eq!(migrated.len(), 2);
        assert!(
            migrated
                .iter()
                .all(|entry| entry.kind == LexiconKind::Spelling
                    && entry.source == LexiconSource::User
                    && entry.state == LexiconState::Active
                    && entry.heard.is_none()
                    && entry.app_scope.is_none())
        );
        assert_eq!(
            store.active_spellings(None).unwrap(),
            ["SwiftUI", "Minutae"]
        );
        store.delete_lexicon_entry(migrated[0].id).unwrap();
        drop(store);

        let store = Store::open(path).unwrap();
        assert_eq!(store.active_spellings(None).unwrap(), ["Minutae"]);
        let settings = store.get_settings().unwrap();
        #[allow(deprecated)]
        let legacy_words = &settings.vocabulary;
        assert_eq!(legacy_words.len(), 4);
        assert_eq!(settings.appearance, minutae_core::Appearance::Dark);
        store.set_settings(&settings).unwrap();
        let json: String = store
            .read(|c| Ok(c.query_row("SELECT json FROM settings WHERE id = 1", [], |r| r.get(0))?))
            .unwrap();
        assert!(
            !serde_json::from_str::<serde_json::Value>(&json)
                .unwrap()
                .as_object()
                .unwrap()
                .contains_key("vocabulary")
        );
    }

    #[test]
    fn uniqueness_covers_nullable_keys_and_keeps_usage() {
        let store = Store::open_in_memory().unwrap();
        let global = spelling("Minutae");
        let first = store.upsert_lexicon_entry(&global).unwrap();
        store.record_hit(first.id).unwrap();
        let second = store.upsert_lexicon_entry(&global).unwrap();
        assert_eq!(first.id, second.id);
        assert_eq!(first.created_at, second.created_at);
        assert_eq!(second.hits, 1);
        assert!(second.last_used_at.is_some());

        let scoped = LexiconInput {
            app_scope: Some("notepad.exe".into()),
            ..global.clone()
        };
        let scoped_id = store.upsert_lexicon_entry(&scoped).unwrap().id;
        assert_ne!(scoped_id, first.id);
        assert_eq!(store.upsert_lexicon_entry(&scoped).unwrap().id, scoped_id);

        let mut replacement = LexiconInput {
            kind: LexiconKind::Replacement,
            heard: Some("minutiae".into()),
            ..global
        };
        let replacement_id = store.upsert_lexicon_entry(&replacement).unwrap().id;
        assert_eq!(
            store.upsert_lexicon_entry(&replacement).unwrap().id,
            replacement_id
        );
        replacement.heard = Some("minutay".into());
        assert_ne!(
            store.upsert_lexicon_entry(&replacement).unwrap().id,
            replacement_id
        );
        assert_eq!(
            store
                .list_lexicon(&LexiconFilters::default())
                .unwrap()
                .len(),
            4
        );
    }

    #[test]
    fn learned_candidates_start_pending_and_count_evidence() {
        let store = Store::open_in_memory().unwrap();
        let first = store
            .record_learned_candidate(LexiconKind::Spelling, " PostHog ", None, None)
            .unwrap();
        assert_eq!(first.phrase, "PostHog");
        assert_eq!(first.source, LexiconSource::Learned);
        assert_eq!(first.state, LexiconState::Pending);
        assert_eq!(first.evidence_count, 1);

        let again = store
            .record_learned_candidate(LexiconKind::Spelling, "PostHog", None, None)
            .unwrap();
        assert_eq!(again.id, first.id);
        assert_eq!(again.created_at, first.created_at);
        assert_eq!(again.evidence_count, 2);
        // The second sighting turns it on (DIC-23).
        assert_eq!(again.state, LexiconState::Active);
        assert_eq!(store.active_spellings(None).unwrap(), ["PostHog"]);

        // Replacements are keyed by heard form and app scope too.
        let replacement = store
            .record_learned_candidate(
                LexiconKind::Replacement,
                "Ollama",
                Some("olama"),
                Some("Notepad.exe"),
            )
            .unwrap();
        assert_eq!(replacement.heard.as_deref(), Some("olama"));
        assert_eq!(replacement.app_scope.as_deref(), Some("notepad"));
        let elsewhere = store
            .record_learned_candidate(LexiconKind::Replacement, "Ollama", Some("olama"), None)
            .unwrap();
        assert_ne!(elsewhere.id, replacement.id);
        assert_eq!(
            store
                .record_learned_candidate(
                    LexiconKind::Replacement,
                    "Ollama",
                    Some("olama"),
                    Some("notepad")
                )
                .unwrap()
                .evidence_count,
            2
        );

        // A user's own entry keeps its source and state; muted stays muted.
        let user = store.upsert_lexicon_entry(&spelling("Kubernetes")).unwrap();
        let seen = store
            .record_learned_candidate(LexiconKind::Spelling, "Kubernetes", None, None)
            .unwrap();
        assert_eq!(seen.id, user.id);
        assert_eq!(seen.source, LexiconSource::User);
        assert_eq!(seen.state, LexiconState::Active);
        assert_eq!(seen.evidence_count, 1);
        store
            .set_lexicon_state(first.id, LexiconState::Muted)
            .unwrap();
        let muted = store
            .record_learned_candidate(LexiconKind::Spelling, "PostHog", None, None)
            .unwrap();
        assert_eq!(muted.state, LexiconState::Muted);
        assert_eq!(muted.evidence_count, 3);

        assert!(matches!(
            store.record_learned_candidate(
                LexiconKind::Spelling,
                "PostHog",
                Some("post hog"),
                None
            ),
            Err(StoreError::Invalid(_))
        ));
        assert!(matches!(
            store.record_learned_candidate(LexiconKind::Replacement, "Ollama", None, None),
            Err(StoreError::Invalid(_))
        ));
        assert!(matches!(
            store.record_learned_candidate(LexiconKind::Spelling, "  ", None, None),
            Err(StoreError::Invalid(_))
        ));
    }

    #[test]
    fn learned_entries_promote_after_two_sightings_or_one_accept() {
        let store = Store::open_in_memory().unwrap();
        let first = store
            .record_learned_candidate(LexiconKind::Spelling, "PostHog", None, None)
            .unwrap();
        assert_eq!(first.state, LexiconState::Pending);
        assert_eq!(first.last_seen_at, first.state_changed_at);
        assert!(first.muted_reason.is_none());

        let second = store
            .record_learned_candidate(LexiconKind::Spelling, "PostHog", None, None)
            .unwrap();
        assert_eq!(second.state, LexiconState::Active);
        assert_eq!(second.evidence_count, PROMOTE_AFTER);
        assert_eq!(store.active_spellings(None).unwrap(), ["PostHog"]);
        let third = store
            .record_learned_candidate(LexiconKind::Spelling, "PostHog", None, None)
            .unwrap();
        assert_eq!(third.state, LexiconState::Active);
        assert_eq!(third.state_changed_at, second.state_changed_at);

        // One accept turns a pending entry on; undo puts it back.
        let tauri = store
            .record_learned_candidate(LexiconKind::Replacement, "Tauri", Some("tory"), None)
            .unwrap();
        let accepted = store
            .set_lexicon_state(tauri.id, LexiconState::Active)
            .unwrap();
        assert_eq!(accepted.state, LexiconState::Active);
        assert!(accepted.state_changed_at >= tauri.state_changed_at);
        let undone = store
            .set_lexicon_state(tauri.id, LexiconState::Pending)
            .unwrap();
        assert_eq!(undone.state, LexiconState::Pending);
        assert_eq!(undone.evidence_count, 1);

        // Turned off by the user: stays off however often it is seen.
        let off = store
            .set_lexicon_state(tauri.id, LexiconState::Muted)
            .unwrap();
        assert_eq!(off.muted_reason, Some(MutedReason::User));
        let seen = store
            .record_learned_candidate(LexiconKind::Replacement, "Tauri", Some("tory"), None)
            .unwrap();
        assert_eq!(seen.state, LexiconState::Muted);
        assert_eq!(seen.muted_reason, Some(MutedReason::User));
        assert!(seen.last_seen_at >= off.last_seen_at);
        let on = store
            .set_lexicon_state(tauri.id, LexiconState::Active)
            .unwrap();
        assert!(on.muted_reason.is_none());
    }

    #[test]
    fn changing_a_fix_back_drops_only_learned_entries() {
        let store = Store::open_in_memory().unwrap();
        let kube = store
            .record_learned_candidate(LexiconKind::Replacement, "Kube", Some("cube"), None)
            .unwrap();
        store
            .record_learned_candidate(LexiconKind::Replacement, "Kube", Some("cube"), None)
            .unwrap();
        let scoped = store
            .record_learned_candidate(LexiconKind::Spelling, "Kube", None, Some("slack"))
            .unwrap();
        let elsewhere = store
            .record_learned_candidate(LexiconKind::Spelling, "Kube", None, Some("notes"))
            .unwrap();
        let user = store.upsert_lexicon_entry(&spelling("Kube")).unwrap();

        let dropped = store
            .drop_reverted_learned(" Kube ", Some("Slack"))
            .unwrap();
        let ids: Vec<_> = dropped.iter().map(|entry| entry.id).collect();
        assert_eq!(ids, [kube.id, scoped.id]);
        assert!(
            dropped
                .iter()
                .all(|entry| entry.state == LexiconState::Muted
                    && entry.muted_reason == Some(MutedReason::Reverted))
        );
        let rows = store.list_lexicon(&LexiconFilters::default()).unwrap();
        let state = |id| rows.iter().find(|entry| entry.id == id).unwrap().state;
        assert_eq!(state(elsewhere.id), LexiconState::Pending);
        assert_eq!(state(user.id), LexiconState::Active);

        // Seeing the fix again does not bring back a fix the user rejected.
        let again = store
            .record_learned_candidate(LexiconKind::Replacement, "Kube", Some("cube"), None)
            .unwrap();
        assert_eq!(again.state, LexiconState::Muted);
        assert_eq!(again.muted_reason, Some(MutedReason::Reverted));
        // Restore turns it on and clears the reason.
        let restored = store
            .set_lexicon_state(kube.id, LexiconState::Active)
            .unwrap();
        assert!(restored.muted_reason.is_none());
        assert!(store.drop_reverted_learned("  ", None).unwrap().is_empty());
    }

    #[test]
    fn unused_learned_entries_mute_after_ninety_days_and_wake_when_seen() {
        let store = Store::open_in_memory().unwrap();
        let learned = store
            .upsert_lexicon_entry(&LexiconInput {
                source: LexiconSource::Learned,
                evidence_count: 2,
                ..spelling("Grafana")
            })
            .unwrap();
        let used = store
            .upsert_lexicon_entry(&LexiconInput {
                source: LexiconSource::Learned,
                ..spelling("GraphQL")
            })
            .unwrap();
        store.upsert_lexicon_entry(&spelling("SwiftUI")).unwrap();
        let pending = store
            .record_learned_candidate(LexiconKind::Spelling, "PostHog", None, None)
            .unwrap();

        let now = Utc::now();
        assert_eq!(store.mute_unused_learned(now).unwrap(), 0);
        let later = now + Duration::days(MUTE_UNUSED_AFTER_DAYS) + Duration::minutes(1);
        // A use inside the window keeps an entry on.
        store
            .write(|c| {
                c.execute(
                    "UPDATE lexicon SET last_used_at = ?2 WHERE id = ?1",
                    params![used.id.to_string(), ms(later - Duration::days(1))],
                )?;
                Ok(())
            })
            .unwrap();
        assert_eq!(store.mute_unused_learned(later).unwrap(), 1);
        let rows = store.list_lexicon(&LexiconFilters::default()).unwrap();
        let row = |id| rows.iter().find(|entry| entry.id == id).unwrap().clone();
        assert_eq!(row(learned.id).state, LexiconState::Muted);
        assert_eq!(row(learned.id).muted_reason, Some(MutedReason::Unused));
        assert_eq!(row(used.id).state, LexiconState::Active);
        assert_eq!(row(pending.id).state, LexiconState::Pending);
        assert_eq!(
            store.active_spellings(None).unwrap(),
            ["GraphQL", "SwiftUI"]
        );

        let woken = store
            .record_learned_candidate(LexiconKind::Spelling, "Grafana", None, None)
            .unwrap();
        assert_eq!(woken.state, LexiconState::Active);
        assert!(woken.muted_reason.is_none());
        assert_eq!(woken.evidence_count, 3);
    }

    #[test]
    fn learned_entries_are_capped_least_useful_first() {
        let store = Store::open_in_memory().unwrap();
        let user = store.upsert_lexicon_entry(&spelling("SwiftUI")).unwrap();
        let mut ids = Vec::new();
        for n in 0..LEARNED_CAP {
            ids.push(
                store
                    .record_learned_candidate(
                        LexiconKind::Spelling,
                        &format!("Word{n}"),
                        None,
                        None,
                    )
                    .unwrap()
                    .id,
            );
        }
        // An active entry, a rejected one and a muted one compete with pending ones.
        store
            .set_lexicon_state(ids[0], LexiconState::Active)
            .unwrap();
        store.drop_reverted_learned("Word1", None).unwrap();
        store
            .set_lexicon_state(ids[2], LexiconState::Muted)
            .unwrap();

        let newest = store
            .record_learned_candidate(LexiconKind::Spelling, "Newest", None, None)
            .unwrap();
        let rows = store.list_lexicon(&LexiconFilters::default()).unwrap();
        let has = |id| rows.iter().any(|entry| entry.id == id);
        let learned = rows
            .iter()
            .filter(|entry| entry.source == LexiconSource::Learned)
            .count();
        assert_eq!(learned, LEARNED_CAP as usize);
        assert!(has(user.id) && has(newest.id) && has(ids[0]) && has(ids[1]));
        assert!(!has(ids[2]), "the user-muted entry goes first");

        let next = store
            .record_learned_candidate(LexiconKind::Spelling, "Next", None, None)
            .unwrap();
        let rows = store.list_lexicon(&LexiconFilters::default()).unwrap();
        let has = |id| rows.iter().any(|entry| entry.id == id);
        assert!(has(next.id) && has(ids[0]) && has(ids[1]));
        assert!(!has(ids[3]), "then the oldest pending entry");
    }

    #[test]
    fn active_entries_follow_state_and_app_scope() {
        let store = Store::open_in_memory().unwrap();
        store.upsert_lexicon_entry(&spelling("SwiftUI")).unwrap();
        let scoped = store
            .upsert_lexicon_entry(&LexiconInput {
                app_scope: Some("com.apple.Notes".into()),
                source: LexiconSource::Learned,
                state: LexiconState::Pending,
                evidence_count: 2,
                ..spelling("CoreAudio")
            })
            .unwrap();
        let replacement = store
            .upsert_lexicon_entry(&LexiconInput {
                kind: LexiconKind::Replacement,
                heard: Some("em dash".into()),
                app_scope: Some("Notepad.EXE".into()),
                ..spelling("—")
            })
            .unwrap();

        assert_eq!(
            store.active_spellings(Some("com.apple.Notes")).unwrap(),
            ["SwiftUI"]
        );
        let active = store
            .set_lexicon_state(scoped.id, LexiconState::Active)
            .unwrap();
        assert_eq!(active.evidence_count, 2);
        assert_eq!(
            store.active_spellings(Some("com.apple.Notes")).unwrap(),
            ["SwiftUI", "CoreAudio"]
        );
        assert_eq!(
            store.active_spellings(Some("com.apple.TextEdit")).unwrap(),
            ["SwiftUI"]
        );
        assert_eq!(store.active_spellings(None).unwrap(), ["SwiftUI"]);
        assert!(store.active_replacements(None).unwrap().is_empty());
        assert_eq!(
            store.active_replacements(Some("notepad")).unwrap(),
            [replacement]
        );
        assert_eq!(
            store
                .list_lexicon(&LexiconFilters {
                    kind: Some(LexiconKind::Spelling),
                    source: Some(LexiconSource::Learned),
                    state: Some(LexiconState::Active),
                    app_scope: Some("com.apple.notes".into()),
                })
                .unwrap(),
            [active]
        );
        assert_eq!(
            store
                .set_lexicon_state(scoped.id, LexiconState::Muted)
                .unwrap()
                .state,
            LexiconState::Muted
        );
        assert_eq!(
            store.active_spellings(Some("com.apple.Notes")).unwrap(),
            ["SwiftUI"]
        );
        store.delete_lexicon_entry(scoped.id).unwrap();
        assert!(matches!(
            store.set_lexicon_state(scoped.id, LexiconState::Active),
            Err(StoreError::NotFound(_))
        ));
    }
}
