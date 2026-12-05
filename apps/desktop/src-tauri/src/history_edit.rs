//! Editing a past dictation teaches the lexicon (DIC-24).
//!
//! The editor previews what a save would teach while the user types, then
//! saves the text and records each fix as a learned sighting
//! (`Store::record_learned_candidate`, DIC-23 promotes it at two) or drops a
//! learned fix the user changed back (`Store::drop_reverted_learned`). The
//! diffing is pure (`minutae_dictation::lessons_from_edit`); this module only
//! joins it to the store, so tests run on an in-memory store.
//!
//! Learning is best effort: once the text is saved, a failed lexicon write is
//! logged and skipped, never reported as a failed save.

use minutae_core::{Dictation, DictationId, dictation::executable_stem};
use minutae_dictation::{CorrectionCandidate, CorrectionKind, candidate_label, lessons_from_edit};
use minutae_store::{
    LexiconEntry, LexiconFilters, LexiconKind, LexiconSource, LexiconState, Store, StoreError,
};

use crate::dto;

/// Same scope the live dictation path uses to look up spellings.
fn app_scope(d: &Dictation) -> Option<&str> {
    let app = d.app_identity.as_ref()?;
    app.macos_bundle_id
        .as_deref()
        .or(app.windows_executable.as_deref())
}

fn same_scope(entry: &LexiconEntry, scope: Option<&str>) -> bool {
    match (&entry.app_scope, scope) {
        (None, _) => true,
        (Some(a), Some(b)) => a.eq_ignore_ascii_case(executable_stem(b.trim())),
        (Some(_), None) => false,
    }
}

fn kind(candidate: &CorrectionCandidate) -> LexiconKind {
    match candidate.kind {
        CorrectionKind::Spelling => LexiconKind::Spelling,
        CorrectionKind::Replacement => LexiconKind::Replacement,
    }
}

/// Whether recording `candidate` would teach anything. A word the user typed
/// themselves, or one they turned off or changed back, is never changed by
/// learning, so saying "teaches it" for it would be wrong.
fn teaches(existing: &[LexiconEntry], candidate: &CorrectionCandidate) -> bool {
    !existing.iter().any(|entry| {
        entry.app_scope.is_none()
            && entry.kind == kind(candidate)
            && entry.phrase == candidate.phrase
            && entry.heard == candidate.heard
            && (entry.source != LexiconSource::Learned || entry.state == LexiconState::Muted)
    })
}

fn learned_phrases(existing: &[LexiconEntry], scope: Option<&str>) -> Vec<String> {
    let mut phrases: Vec<String> = Vec::new();
    for entry in existing {
        if entry.source == LexiconSource::Learned
            && entry.state != LexiconState::Muted
            && same_scope(entry, scope)
            && !phrases.contains(&entry.phrase)
        {
            phrases.push(entry.phrase.clone());
        }
    }
    phrases
}

fn label(candidate: &CorrectionCandidate) -> dto::LearnedLabel {
    dto::LearnedLabel {
        kind: kind(candidate),
        label: candidate_label(candidate),
    }
}

fn find(store: &Store, id: DictationId) -> Result<Dictation, StoreError> {
    store
        .get_dictation(id)?
        .ok_or_else(|| StoreError::NotFound(id.to_string()))
}

/// What saving `text` over the dictation would teach. Writes nothing.
pub fn preview(
    store: &Store,
    id: DictationId,
    text: &str,
) -> Result<dto::DictationEditPreview, StoreError> {
    let current = find(store, id)?;
    if text.trim().is_empty() {
        return Ok(dto::DictationEditPreview::default());
    }
    let existing = store.list_lexicon(&LexiconFilters::default())?;
    let phrases = learned_phrases(&existing, app_scope(&current));
    let lessons = lessons_from_edit(&current.text, text, &phrases);
    Ok(dto::DictationEditPreview {
        teaches: lessons
            .candidates
            .iter()
            .filter(|c| teaches(&existing, c))
            .map(label)
            .collect(),
    })
}

/// Saves the edit, then learns from it.
pub fn save(
    store: &Store,
    id: DictationId,
    text: &str,
) -> Result<dto::DictationEditResult, StoreError> {
    let (previous, mut saved) = store.edit_dictation_text(id, text)?;
    let mut learned: Vec<dto::LexiconEntry> = Vec::new();
    let mut dropped: Vec<dto::LexiconEntry> = Vec::new();
    if previous != saved.text {
        let scope = app_scope(&saved).map(str::to_owned);
        let existing = store
            .list_lexicon(&LexiconFilters::default())
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "reading the lexicon for a dictation edit failed");
                Vec::new()
            });
        let phrases = learned_phrases(&existing, scope.as_deref());
        let lessons = lessons_from_edit(&previous, &saved.text, &phrases);

        let mut labels: Vec<String> = Vec::new();
        for candidate in &lessons.candidates {
            // History edits teach globally: the user fixed a word, not an app.
            match store.record_learned_candidate(
                kind(candidate),
                &candidate.phrase,
                candidate.heard.as_deref(),
                None,
            ) {
                Ok(entry) => {
                    if teaches(&existing, candidate) && entry.state != LexiconState::Muted {
                        labels.push(candidate_label(candidate));
                    }
                    learned.push(entry.into());
                }
                Err(error) => tracing::warn!(%error, "learning from a dictation edit failed"),
            }
        }
        for phrase in &lessons.reverted {
            match store.drop_reverted_learned(phrase, scope.as_deref()) {
                Ok(entries) => dropped.extend(entries.into_iter().map(Into::into)),
                Err(error) => tracing::warn!(%error, "dropping a reverted fix failed"),
            }
        }
        let mut taught = saved.taught.clone();
        for label in labels {
            if !taught.contains(&label) {
                taught.push(label);
            }
        }
        if taught != saved.taught {
            match store.set_dictation_taught(id, &taught) {
                Ok(()) => saved.taught = taught,
                Err(error) => tracing::warn!(%error, "saving what an edit taught failed"),
            }
        }
    }
    Ok(dto::DictationEditResult {
        dictation: dto::Dictation::from(&saved),
        learned,
        dropped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use minutae_store::MutedReason;

    fn dictation(store: &Store, text: &str, bundle: Option<&str>) -> DictationId {
        let id = uuid::Uuid::new_v4();
        store
            .insert_dictation(&Dictation {
                id,
                created_at: Utc::now(),
                text: text.into(),
                raw_text: text.into(),
                target_app: None,
                app_identity: bundle.map(|id| minutae_core::dictation::AppIdentity {
                    macos_bundle_id: Some(id.into()),
                    ..Default::default()
                }),
                shape: None,
                word_count: text.split_whitespace().count() as u32,
                duration_ms: 1,
                inserted: true,
                original_text: None,
                edited_at: None,
                taught: Vec::new(),
            })
            .unwrap();
        id
    }

    const HEARD: &str = "Deploy on versal tonight";
    const FIXED: &str = "Deploy on Vercel tonight";

    #[test]
    fn an_edit_teaches_a_pending_entry_and_a_second_one_promotes_it() {
        let store = Store::open_in_memory().unwrap();
        let first = dictation(&store, HEARD, Some("com.tinyspeck.slackmacgap"));
        let second = dictation(&store, HEARD, None);

        let preview = preview(&store, first, FIXED).unwrap();
        assert_eq!(preview.teaches.len(), 1);
        assert_eq!(preview.teaches[0].label, "versal \u{2192} Vercel");
        assert!(
            store
                .list_lexicon(&LexiconFilters::default())
                .unwrap()
                .is_empty(),
            "a preview writes nothing"
        );

        let saved = save(&store, first, FIXED).unwrap();
        assert_eq!(saved.dictation.text, FIXED);
        assert_eq!(saved.dictation.original_text.as_deref(), Some(HEARD));
        assert_eq!(saved.dictation.taught, ["versal \u{2192} Vercel"]);
        assert!(saved.dictation.edited_at.is_some());
        assert_eq!(saved.learned.len(), 1);
        assert_eq!(saved.learned[0].state, LexiconState::Pending);
        assert_eq!(saved.learned[0].app_scope, None);
        assert_eq!(saved.learned[0].evidence_count, 1);
        assert!(saved.dropped.is_empty());

        let saved = save(&store, second, FIXED).unwrap();
        assert_eq!(saved.learned[0].state, LexiconState::Active);
        assert_eq!(saved.learned[0].evidence_count, 2);
        // The stored row carries the note, too.
        let stored = store.get_dictation(second).unwrap().unwrap();
        assert_eq!(stored.taught, ["versal \u{2192} Vercel"]);
    }

    #[test]
    fn changing_a_learned_fix_back_drops_it() {
        let store = Store::open_in_memory().unwrap();
        let text = "ship the PostHog funnel today";
        let heard = "ship the post hog funnel today";
        for _ in 0..2 {
            let id = dictation(&store, heard, None);
            save(&store, id, text).unwrap();
        }
        let learned = store.list_lexicon(&LexiconFilters::default()).unwrap();
        assert_eq!(learned.len(), 1);
        assert_eq!(learned[0].state, LexiconState::Active);

        let id = dictation(&store, text, None);
        let preview = preview(&store, id, heard).unwrap();
        assert!(preview.teaches.is_empty());
        let saved = save(&store, id, heard).unwrap();
        assert!(saved.learned.is_empty());
        assert_eq!(saved.dropped.len(), 1);
        assert_eq!(saved.dropped[0].phrase, "PostHog");
        assert_eq!(saved.dropped[0].state, LexiconState::Muted);
        assert_eq!(saved.dropped[0].muted_reason, Some(MutedReason::Reverted));
        assert!(saved.dictation.taught.is_empty());
    }

    #[test]
    fn words_the_user_owns_are_not_taught_and_empty_or_same_text_changes_nothing() {
        let store = Store::open_in_memory().unwrap();
        store
            .upsert_lexicon_entry(&minutae_store::LexiconInput {
                phrase: "Vercel".into(),
                kind: LexiconKind::Replacement,
                heard: Some("versal".into()),
                source: LexiconSource::User,
                state: LexiconState::Active,
                evidence_count: 0,
                app_scope: None,
            })
            .unwrap();
        let id = dictation(&store, HEARD, None);
        assert!(preview(&store, id, FIXED).unwrap().teaches.is_empty());
        assert!(matches!(
            save(&store, id, "  "),
            Err(StoreError::Invalid(_))
        ));
        assert!(preview(&store, id, "").unwrap().teaches.is_empty());

        let same = save(&store, id, HEARD).unwrap();
        assert_eq!(same.dictation.original_text, None);
        assert!(same.learned.is_empty());

        let saved = save(&store, id, FIXED).unwrap();
        assert!(saved.dictation.taught.is_empty());
        assert!(matches!(
            save(&store, uuid::Uuid::new_v4(), FIXED),
            Err(StoreError::NotFound(_))
        ));
    }
}
