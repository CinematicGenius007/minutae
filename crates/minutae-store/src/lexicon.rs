use chrono::{DateTime, Utc};
use minutae_core::dictation::executable_stem;
use rusqlite::{Row, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Result, Store, StoreError, enum_from, enum_str, from_ms, now_ms, parse_uuid};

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
}

const COLUMNS: &str = "id, phrase, kind, heard, source, state, evidence_count, hits, last_used_at, created_at, app_scope";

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
    })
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
                    "INSERT INTO lexicon (id, phrase, kind, heard, source, state, evidence_count, created_at, app_scope)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                     ON CONFLICT(kind, phrase, coalesce(heard, ''), coalesce(app_scope, ''))
                     DO UPDATE SET source = excluded.source, state = excluded.state,
                         evidence_count = excluded.evidence_count
                     RETURNING {COLUMNS}"
                ),
                params![
                    Uuid::new_v4().to_string(), phrase, enum_str(&input.kind), heard,
                    enum_str(&input.source), enum_str(&input.state), input.evidence_count,
                    now_ms(), scope,
                ],
                entry,
            )?)
        })
    }

    /// Records one sighting of a correction learned from a user's edit
    /// (DIC-22). A new entry starts as `source = learned, state = pending`
    /// with one piece of evidence. A repeat adds one to `evidence_count` and
    /// keeps the entry's source, state and usage, so a user's own entry or a
    /// muted one is never turned back into a pending learned entry.
    pub fn record_learned_candidate(
        &self,
        kind: LexiconKind,
        phrase: &str,
        heard: Option<&str>,
        app_scope: Option<&str>,
    ) -> Result<LexiconEntry> {
        let (phrase, heard, scope) = validate(kind, phrase, heard, app_scope)?;
        self.write(|c| {
            Ok(c.query_row(
                &format!(
                    "INSERT INTO lexicon (id, phrase, kind, heard, source, state, evidence_count, created_at, app_scope)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, ?7, ?8)
                     ON CONFLICT(kind, phrase, coalesce(heard, ''), coalesce(app_scope, ''))
                     DO UPDATE SET evidence_count = lexicon.evidence_count + 1
                     RETURNING {COLUMNS}"
                ),
                params![
                    Uuid::new_v4().to_string(), phrase, enum_str(&kind), heard,
                    enum_str(&LexiconSource::Learned), enum_str(&LexiconState::Pending),
                    now_ms(), scope,
                ],
                entry,
            )?)
        })
    }

    pub fn set_lexicon_state(&self, id: Uuid, state: LexiconState) -> Result<LexiconEntry> {
        self.write(|c| {
            c.query_row(
                &format!("UPDATE lexicon SET state = ?2 WHERE id = ?1 RETURNING {COLUMNS}"),
                params![id.to_string(), enum_str(&state)],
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
        assert!(store.active_spellings(None).unwrap().is_empty());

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
