//! Dictations (Paper 04).

use chrono::{DateTime, Utc};
use minutae_core::{Dictation, DictationId};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::{Result, Store, StoreError, from_ms, ms, now_ms, parse_uuid};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DictationStats {
    pub count: u32,
    pub words: u64,
    pub duration_ms: u64,
}

const COLS: &str = "id, created_at, text, raw_text, target_app, word_count, duration_ms, inserted, app_identity, shape, original_text, edited_at, taught";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Dictation> {
    Ok(Dictation {
        id: parse_uuid(&r.get::<_, String>(0)?)?,
        created_at: from_ms(r.get(1)?),
        text: r.get(2)?,
        raw_text: r.get(3)?,
        target_app: r.get(4)?,
        word_count: r.get(5)?,
        duration_ms: r.get(6)?,
        inserted: r.get(7)?,
        app_identity: json_column(r, 8)?,
        shape: json_column(r, 9)?,
        original_text: r.get(10)?,
        edited_at: r.get::<_, Option<i64>>(11)?.map(from_ms),
        taught: json_column(r, 12)?.unwrap_or_default(),
    })
}

fn json_column<T: serde::de::DeserializeOwned>(
    r: &rusqlite::Row<'_>,
    index: usize,
) -> rusqlite::Result<Option<T>> {
    r.get::<_, Option<String>>(index)?
        .map(|value| {
            serde_json::from_str(&value).map_err(|e| {
                rusqlite::Error::FromSqlConversionFailure(
                    index,
                    rusqlite::types::Type::Text,
                    Box::new(e),
                )
            })
        })
        .transpose()
}

pub(crate) fn write_dictation(c: &rusqlite::Connection, d: &Dictation) -> Result<()> {
    c.execute(
        &format!(
            "INSERT INTO dictations ({COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)"
        ),
        params![
            d.id.to_string(),
            ms(d.created_at),
            d.text,
            d.raw_text,
            d.target_app,
            d.word_count,
            d.duration_ms,
            d.inserted,
            d.app_identity
                .as_ref()
                .map(serde_json::to_string)
                .transpose()?,
            d.shape.as_ref().map(serde_json::to_string).transpose()?,
            d.original_text,
            d.edited_at.map(ms),
            (!d.taught.is_empty())
                .then(|| serde_json::to_string(&d.taught))
                .transpose()?,
        ],
    )?;
    Ok(())
}

impl Store {
    pub fn insert_dictation(&self, d: &Dictation) -> Result<()> {
        self.write(|c| write_dictation(c, d))
    }

    pub fn get_dictation(&self, id: DictationId) -> Result<Option<Dictation>> {
        self.read(|c| {
            Ok(c.query_row(
                &format!("SELECT {COLS} FROM dictations WHERE id = ?1"),
                [id.to_string()],
                row,
            )
            .optional()?)
        })
    }

    /// Replaces a dictation's text with the user's edit (DIC-24) and returns
    /// the text it had before, with the saved row. The first edit stores the
    /// inserted text as `original_text`; later edits keep it. Saving the same
    /// text changes nothing. Empty text is refused: delete the dictation
    /// instead.
    pub fn edit_dictation_text(&self, id: DictationId, text: &str) -> Result<(String, Dictation)> {
        if text.trim().is_empty() {
            return Err(StoreError::Invalid(
                "A dictation can't be empty. Delete it instead.".into(),
            ));
        }
        self.transaction(|tx| {
            let key = id.to_string();
            let current = tx
                .query_row(
                    &format!("SELECT {COLS} FROM dictations WHERE id = ?1"),
                    [&key],
                    row,
                )
                .optional()?
                .ok_or_else(|| StoreError::NotFound(key.clone()))?;
            if current.text == text {
                return Ok((current.text.clone(), current));
            }
            tx.execute(
                "UPDATE dictations
                 SET text = ?2, word_count = ?3, edited_at = ?4,
                     original_text = coalesce(original_text, text)
                 WHERE id = ?1",
                params![key, text, text.split_whitespace().count() as u32, now_ms()],
            )?;
            let saved = tx.query_row(
                &format!("SELECT {COLS} FROM dictations WHERE id = ?1"),
                [&key],
                row,
            )?;
            Ok((current.text, saved))
        })
    }

    /// Replaces the labels of what edits taught the lexicon (DIC-24). Labels
    /// accumulate across edits; the caller passes the full list.
    pub fn set_dictation_taught(&self, id: DictationId, taught: &[String]) -> Result<()> {
        self.write(|c| {
            let json = (!taught.is_empty())
                .then(|| serde_json::to_string(taught))
                .transpose()?;
            c.execute(
                "UPDATE dictations SET taught = ?2 WHERE id = ?1",
                params![id.to_string(), json],
            )?;
            Ok(())
        })
    }

    /// Newest first.
    pub fn list_dictations(&self, limit: u32, offset: u32) -> Result<Vec<Dictation>> {
        self.read(|c| {
            let mut stmt = c.prepare_cached(&format!(
                "SELECT {COLS} FROM dictations ORDER BY created_at DESC LIMIT ?1 OFFSET ?2"
            ))?;
            let rows = stmt.query_map(params![limit, offset], row)?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
    }

    /// App metadata only, without loading transcripts. Old rows carry display names only.
    pub fn dictation_apps(&self) -> Result<Vec<minutae_core::dictation::AppIdentity>> {
        self.read(|c| {
            let mut stmt = c.prepare_cached(
                "SELECT app_identity, CASE WHEN app_identity IS NULL THEN target_app END AS legacy_name
                 FROM dictations WHERE app_identity IS NOT NULL OR target_app IS NOT NULL
                 GROUP BY app_identity, legacy_name ORDER BY MAX(created_at) DESC"
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(json_column(r, 0)?.unwrap_or(minutae_core::dictation::AppIdentity {
                    display_name: r.get(1)?,
                    ..Default::default()
                }))
            })?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// IDs eligible for history cleanup, without loading their transcripts.
    pub fn dictation_ids_before(&self, cutoff: Option<DateTime<Utc>>) -> Result<Vec<DictationId>> {
        self.read(|c| {
            let mut stmt =
                c.prepare_cached("SELECT id FROM dictations WHERE ?1 IS NULL OR created_at < ?1")?;
            let rows = stmt.query_map([cutoff.map(ms)], |r| parse_uuid(&r.get::<_, String>(0)?))?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
    }

    pub fn delete_dictation(&self, id: DictationId) -> Result<bool> {
        self.write(|c| Ok(c.execute("DELETE FROM dictations WHERE id = ?1", [id.to_string()])? > 0))
    }

    /// Totals since `since` (e.g. "this week" on the Dictate page).
    pub fn dictation_stats(&self, since: DateTime<Utc>) -> Result<DictationStats> {
        self.read(|c| {
            Ok(c.query_row(
                "SELECT count(*), COALESCE(SUM(word_count), 0), COALESCE(SUM(duration_ms), 0) FROM dictations WHERE created_at >= ?1",
                [ms(since)],
                |r| Ok(DictationStats { count: r.get(0)?, words: r.get::<_, i64>(1)? as u64, duration_ms: r.get::<_, i64>(2)? as u64 }),
            )?)
        })
    }
}
