//! Bounded, allowlisted read projections for external clients. No file paths or voiceprints.
use crate::{Result, Store, StoreError, fts_and_query, search_tokens};
use rusqlite::types::Value as SqlValue;
use serde_json::{Value, json};

/// Each text field is capped at this many Unicode characters in SQL, before allocation.
pub const TEXT_CHARS: usize = 4096;

impl Store {
    fn export_rows(&self, sql: &str, args: Vec<SqlValue>) -> Result<Vec<Value>> {
        self.read(|c| {
            let mut stmt = c.prepare_cached(sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(args), |r| {
                let s: String = r.get(0)?;
                crate::json_col(&s)
            })?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
    }

    /// Stable newest-first metadata page. Dates are UTC Unix milliseconds, inclusive.
    pub fn export_meetings(
        &self,
        query: Option<&str>,
        since: Option<i64>,
        until: Option<i64>,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<Value>> {
        self.export_rows(
            "SELECT json_object('id',id,'title',substr(title,1,4096),'date',started_at,
             'duration_ms',CASE WHEN ended_at IS NOT NULL THEN max(0,ended_at-started_at) END)
             FROM meetings WHERE (?1 IS NULL OR instr(title_lc,?1)>0)
             AND (?2 IS NULL OR started_at>=?2) AND (?3 IS NULL OR started_at<=?3)
             ORDER BY started_at DESC,id LIMIT ?4 OFFSET ?5",
            vec![
                query.map(|s| s.to_lowercase()).into(),
                since.into(),
                until.into(),
                limit.into(),
                offset.into(),
            ],
        )
    }

    /// Meeting detail records: metadata, people, summary chunks, action items.
    /// Chunked markdown and paged records keep even very large meetings recoverable.
    pub fn export_meeting(&self, id: &str, limit: u32, offset: u32) -> Result<Vec<Value>> {
        let exists = self.read(|c| {
            Ok(c.query_row(
                "SELECT EXISTS(SELECT 1 FROM meetings WHERE id=?1)",
                [id],
                |r| r.get::<_, bool>(0),
            )?)
        })?;
        if !exists {
            return Err(StoreError::NotFound("meeting".into()));
        }
        self.export_rows(
            "WITH RECURSIVE chunks(n,text) AS (
                SELECT 0,markdown FROM summaries WHERE meeting_id=?1
                UNION ALL SELECT n+1,text FROM chunks WHERE (n+1)*4096<length(text)
             ), records(section,position,value) AS (
                SELECT 0,0,json_object('kind','meeting','id',id,'title',substr(title,1,4096),'date',started_at,
                  'duration_ms',CASE WHEN ended_at IS NOT NULL THEN max(0,ended_at-started_at) END) FROM meetings WHERE id=?1
                UNION ALL SELECT 1,row_number() OVER (ORDER BY label,id),json_object('kind','person','id',id,'label',substr(label,1,256),'name',substr(COALESCE(display_name,label),1,256)) FROM speakers WHERE meeting_id=?1
                UNION ALL SELECT 2,n,json_object('kind','summary','chunk',n,'markdown',substr(text,n*4096+1,4096)) FROM chunks
                UNION ALL SELECT 3,position,json_object('kind','action_item','id',id,'text',substr(text,1,4096),'owner',substr(owner,1,256),'due',substr(due,1,256),'done',json(CASE WHEN done THEN 'true' ELSE 'false' END)) FROM action_items WHERE meeting_id=?1
             ) SELECT value FROM records ORDER BY section,position LIMIT ?2 OFFSET ?3",
            vec![id.to_owned().into(), limit.into(), offset.into()])
    }

    /// Transcript page in timeline order; speaker accepts an id, label, or display name.
    pub fn export_transcript(
        &self,
        id: &str,
        from: Option<i64>,
        to: Option<i64>,
        speaker: Option<&str>,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<Value>> {
        self.export_rows(
            "SELECT json_object('id',s.id,'start_ms',start_ms,'end_ms',end_ms,'text',substr(text,1,4096),
              'text_truncated',json(CASE WHEN length(text)>4096 THEN 'true' ELSE 'false' END),
              'speaker_id',speaker_id,'speaker',substr(COALESCE(sp.display_name,sp.label),1,256))
             FROM segments s LEFT JOIN speakers sp ON sp.id=s.speaker_id
             WHERE s.meeting_id=?1 AND (?2 IS NULL OR end_ms>=?2) AND (?3 IS NULL OR start_ms<=?3)
             AND (?4 IS NULL OR sp.id=?4 OR sp.label=?4 OR sp.display_name=?4)
             ORDER BY start_ms,s.id LIMIT ?5 OFFSET ?6",
            vec![id.to_owned().into(), from.into(), to.into(), speaker.map(str::to_owned).into(), limit.into(), offset.into()])
    }

    /// Transcript FTS5 snippets only: never includes dictations, regardless of settings.
    pub fn export_search(&self, query: &str, limit: u32, offset: u32) -> Result<Vec<Value>> {
        let Some(fts) = fts_and_query(&search_tokens(query)) else {
            return Ok(vec![]);
        };
        self.export_rows(
            "SELECT json_object('meeting_id',s.meeting_id,'title',substr(m.title,1,256),'timestamp_ms',s.start_ms,
               'snippet',substr(snippet(segments_fts,0,'','','…',24),1,4096))
             FROM segments_fts JOIN segments s ON s.id=segments_fts.rowid JOIN meetings m ON m.id=s.meeting_id
             WHERE segments_fts MATCH ?1 ORDER BY bm25(segments_fts),m.started_at DESC,s.id LIMIT ?2 OFFSET ?3",
            vec![fts.into(),limit.into(),offset.into()])
    }

    pub fn export_dictations(&self, limit: u32, offset: u32) -> Result<Vec<Value>> {
        self.export_rows(
            "SELECT json_object('id',id,'date',created_at,'text',substr(text,1,4096),
             'text_truncated',json(CASE WHEN length(text)>4096 THEN 'true' ELSE 'false' END),'duration_ms',duration_ms)
             FROM dictations ORDER BY created_at DESC,id LIMIT ?1 OFFSET ?2",vec![limit.into(),offset.into()])
    }
}

/// Page records under both a row limit and a serialized JSON byte budget.
/// Cursor is an opaque-to-clients decimal row offset. Concurrent edits can shift offsets.
pub fn page(rows: Vec<Value>, offset: u32, limit: usize) -> Result<Value> {
    let mut items = Vec::new();
    let mut bytes = 0;
    let total = rows.len();
    for row in rows.into_iter().take(limit) {
        let size = row.to_string().len();
        if size > 47 * 1024 {
            return Err(StoreError::Invalid(
                "Record exceeds response size limit".into(),
            ));
        }
        if bytes + size > 47 * 1024 {
            break;
        }
        bytes += size;
        items.push(row);
    }
    let next = (items.len() < total).then(|| (offset + items.len() as u32).to_string());
    Ok(json!({"items":items,"next_cursor":next,"text_character_limit":TEXT_CHARS}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_budget_accounts_for_json_escaping_and_always_progresses() {
        let rows = (0..100)
            .map(|_| json!({"text": "\u{1}".repeat(4096)}))
            .collect();
        let value = page(rows, 0, 100).unwrap();
        assert!(value.to_string().len() < 48 * 1024);
        assert!(!value["items"].as_array().unwrap().is_empty());
        assert!(
            value["next_cursor"]
                .as_str()
                .unwrap()
                .parse::<u32>()
                .unwrap()
                > 0
        );
        assert!(page(vec![json!({"text": "x".repeat(100_000)})], 0, 1).is_err());
    }
}
