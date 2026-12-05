//! Controller behaviour with fakes and a paused tokio clock.

use std::{sync::Arc, time::Duration};

use minutae_core::HotkeyMode;
use minutae_dictation::{
    CopyReason, DictationConfig, DictationController, DictationDeps, DictationEvent,
    DictationState, HudFixAction, HudState, InsertOutcome, Replacement,
    fakes::{FakeAudio, FakeInserter, FakeSpeech, FakeSpellings},
    platform::identity::{AppIdentity, AppIdentityLookup, FakeAppIdentityLookup},
    shapes::ShapePreset,
};
use tokio::{runtime::Handle, sync::mpsc::UnboundedReceiver, time::sleep};

struct Rig {
    ctl: DictationController,
    rx: UnboundedReceiver<DictationEvent>,
    audio: Arc<FakeAudio>,
    stt: Arc<FakeSpeech>,
    ins: Arc<FakeInserter>,
    spellings: Arc<FakeSpellings>,
}

fn rig_with(stt: Arc<FakeSpeech>, outcome: InsertOutcome, config: DictationConfig) -> Rig {
    let ins = FakeInserter::new(outcome);
    rig_with_apps(stt, ins.clone(), config, ins)
}

fn rig_with_apps(
    stt: Arc<FakeSpeech>,
    ins: Arc<FakeInserter>,
    config: DictationConfig,
    apps: Arc<dyn AppIdentityLookup>,
) -> Rig {
    let audio = FakeAudio::one_second();
    let spellings = Arc::new(FakeSpellings::default());
    let deps = DictationDeps {
        audio: audio.clone(),
        stt: stt.clone(),
        spellings: spellings.clone(),
        inserter: ins.clone(),
        apps,
    };
    let (ctl, rx) = DictationController::new(deps, config, Handle::current());
    Rig {
        ctl,
        rx,
        audio,
        stt,
        ins,
        spellings,
    }
}

fn rig(text: &str) -> Rig {
    rig_with(
        FakeSpeech::new(text),
        InsertOutcome::Inserted,
        DictationConfig::default(),
    )
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

impl Rig {
    /// Lets spawned tasks run, then returns every event emitted so far.
    async fn drain(&mut self) -> Vec<DictationEvent> {
        sleep(ms(1)).await;
        let mut out = vec![];
        while let Ok(e) = self.rx.try_recv() {
            if e != DictationEvent::StartSound {
                out.push(e);
            }
        }
        out
    }

    async fn huds(&mut self) -> Vec<HudState> {
        self.drain()
            .await
            .into_iter()
            .filter_map(|e| match e {
                DictationEvent::Hud(h) => Some(h),
                _ => None,
            })
            .collect()
    }
}

fn listening(hands_free: bool, hotkey_held: bool) -> HudState {
    HudState::Listening {
        level: 0.0,
        hands_free,
        hotkey_held,
        app: Some("Notes".into()),
        shape: ShapePreset::Tidy,
    }
}

#[tokio::test(start_paused = true)]
async fn hold_records_transcribes_and_inserts() {
    let mut r = rig("um so i think we should ship it");
    r.ctl.key_down();
    assert_eq!(r.ctl.state(), DictationState::Listening);
    sleep(ms(1000)).await;
    r.ctl.key_up();
    let events = r.drain().await;

    let huds: Vec<_> = events
        .iter()
        .filter_map(|e| {
            if let DictationEvent::Hud(h) = e {
                Some(h.clone())
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        huds,
        vec![
            listening(false, true),
            HudState::Processing,
            HudState::Inserted {
                words: 7,
                undo_available: false,
                result_id: None
            }
        ]
    );

    let finished = events
        .iter()
        .find_map(|e| {
            if let DictationEvent::Finished(f) = e {
                Some(f)
            } else {
                None
            }
        })
        .unwrap();
    assert_eq!(finished.dictation.text, "So I think we should ship it.");
    assert_eq!(
        finished.dictation.raw_text,
        "um so i think we should ship it"
    );
    assert_eq!(finished.dictation.target_app.as_deref(), Some("Notes"));
    assert_eq!(finished.dictation.word_count, 7);
    assert_eq!(finished.dictation.duration_ms, 1000);
    assert!(finished.dictation.inserted);
    assert!(finished.audio.is_none());

    assert_eq!(r.ins.texts(), vec!["So I think we should ship it."]);
    assert_eq!((r.audio.starts(), r.audio.stops()), (1, 1));
    assert_eq!(r.ctl.state(), DictationState::Idle);
}

#[tokio::test(start_paused = true)]
async fn short_tap_is_cancelled() {
    let mut r = rig("hello");
    r.ctl.key_down();
    sleep(ms(100)).await;
    r.ctl.key_up();
    assert_eq!(
        r.ctl.state(),
        DictationState::Listening,
        "waits for a possible second tap"
    );
    sleep(ms(400)).await;
    assert_eq!(
        r.huds().await,
        vec![
            listening(false, true),
            listening(false, false),
            HudState::Idle
        ]
    );
    assert_eq!(r.ctl.state(), DictationState::Idle);
    assert_eq!(r.stt.calls(), 0);
    assert!(r.ins.texts().is_empty());
    assert_eq!(r.audio.stops(), 1, "microphone closed");
}

#[tokio::test(start_paused = true)]
async fn double_tap_enters_hands_free_until_next_press() {
    let mut r = rig("hands free text");
    r.ctl.key_down();
    sleep(ms(100)).await;
    r.ctl.key_up();
    sleep(ms(100)).await;
    r.ctl.key_down();
    r.ctl.key_up();
    sleep(ms(3000)).await;
    assert_eq!(r.ctl.state(), DictationState::Listening);
    assert_eq!(
        r.huds().await,
        vec![
            listening(false, true),
            listening(false, false),
            listening(true, true),
            listening(true, false)
        ]
    );

    r.ctl.key_down();
    r.ctl.key_up();
    assert_eq!(
        r.huds().await,
        vec![
            HudState::Processing,
            HudState::Inserted {
                words: 3,
                undo_available: false,
                result_id: None
            }
        ]
    );
    assert_eq!(r.ins.texts(), vec!["Hands free text."]);
}

#[tokio::test(start_paused = true)]
async fn hold_ignores_key_repeat() {
    let mut r = rig("repeat");
    r.ctl.key_down();
    sleep(ms(300)).await;
    r.ctl.key_down();
    r.ctl.key_down();
    sleep(ms(300)).await;
    r.ctl.key_up();
    assert_eq!(
        r.huds().await,
        vec![
            listening(false, true),
            HudState::Processing,
            HudState::Inserted {
                words: 1,
                undo_available: false,
                result_id: None
            }
        ]
    );
    assert_eq!(r.audio.starts(), 1);
}

#[tokio::test(start_paused = true)]
async fn toggle_mode_press_starts_and_press_stops() {
    let config = DictationConfig {
        mode: HotkeyMode::Toggle,
        ..Default::default()
    };
    let mut r = rig_with(FakeSpeech::new("toggled"), InsertOutcome::Inserted, config);
    r.ctl.key_down();
    r.ctl.key_up();
    sleep(ms(2000)).await;
    assert_eq!(r.ctl.state(), DictationState::Listening);
    r.ctl.key_down();
    r.ctl.key_up();
    assert_eq!(
        r.huds().await,
        vec![
            listening(false, true),
            listening(false, false),
            HudState::Processing,
            HudState::Inserted {
                words: 1,
                undo_available: false,
                result_id: None
            }
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn toggle_mode_very_short_session_cancels() {
    let config = DictationConfig {
        mode: HotkeyMode::Toggle,
        ..Default::default()
    };
    let mut r = rig_with(FakeSpeech::new("x"), InsertOutcome::Inserted, config);
    r.ctl.key_down();
    sleep(ms(100)).await;
    r.ctl.key_down();
    assert_eq!(r.huds().await, vec![listening(false, true), HudState::Idle]);
    assert_eq!(r.stt.calls(), 0);
}

#[tokio::test(start_paused = true)]
async fn max_length_stops_and_inserts() {
    let config = DictationConfig {
        max_duration: Duration::from_secs(5),
        ..Default::default()
    };
    let mut r = rig_with(FakeSpeech::new("long one"), InsertOutcome::Inserted, config);
    r.ctl.key_down();
    sleep(ms(5100)).await;
    assert_eq!(r.ctl.state(), DictationState::Idle);
    r.ctl.key_up(); // the eventual release does nothing
    assert_eq!(
        r.huds().await,
        vec![
            listening(false, true),
            HudState::Processing,
            HudState::Inserted {
                words: 2,
                undo_available: false,
                result_id: None
            }
        ]
    );
    assert_eq!(r.ins.texts().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn presses_while_busy_are_ignored() {
    let mut r = rig_with(
        FakeSpeech::with_delay("slow", ms(2000)),
        InsertOutcome::Inserted,
        Default::default(),
    );
    r.ctl.key_down();
    sleep(ms(500)).await;
    r.ctl.key_up();
    sleep(ms(100)).await;
    assert_eq!(r.ctl.state(), DictationState::Processing);
    r.ctl.key_down();
    r.ctl.key_up();
    assert_eq!(r.audio.starts(), 1);
    sleep(ms(2500)).await;
    assert_eq!(
        r.huds().await,
        vec![
            listening(false, true),
            HudState::Processing,
            HudState::Inserted {
                words: 1,
                undo_available: false,
                result_id: None
            }
        ]
    );
    assert_eq!(r.ctl.state(), DictationState::Idle);
}

#[tokio::test(start_paused = true)]
async fn transcription_error_then_recovers() {
    let mut r = rig_with(
        FakeSpeech::failing("model missing"),
        InsertOutcome::Inserted,
        Default::default(),
    );
    r.ctl.key_down();
    sleep(ms(500)).await;
    r.ctl.key_up();
    let huds = r.huds().await;
    assert_eq!(
        huds.last(),
        Some(&HudState::Error {
            message: "Couldn't transcribe: model missing".into(),
            fix_action: HudFixAction::TranscriptionSettings
        })
    );
    assert_eq!(r.ctl.state(), DictationState::Error);
    assert!(r.ins.texts().is_empty());

    r.ctl.key_down();
    assert_eq!(r.ctl.state(), DictationState::Listening);
    assert_eq!(r.huds().await, vec![listening(false, true)]);
}

#[tokio::test(start_paused = true)]
async fn copied_outcome_reaches_hud_and_record() {
    let mut r = rig_with(
        FakeSpeech::new("hello there"),
        InsertOutcome::Copied(CopyReason::NoTextField),
        Default::default(),
    );
    r.ctl.key_down();
    sleep(ms(500)).await;
    r.ctl.key_up();
    let events = r.drain().await;
    assert!(events.contains(&DictationEvent::Hud(HudState::Copied {
        words: 2,
        reason: CopyReason::NoTextField
    })));
    let finished = events
        .iter()
        .find_map(|e| {
            if let DictationEvent::Finished(f) = e {
                Some(f)
            } else {
                None
            }
        })
        .unwrap();
    assert!(!finished.dictation.inserted);
    assert_eq!(
        finished.outcome,
        InsertOutcome::Copied(CopyReason::NoTextField)
    );
    assert_eq!(r.ctl.state(), DictationState::Idle);
}

#[tokio::test(start_paused = true)]
async fn switching_apps_while_transcribing_copies_instead_of_pasting() {
    let mut r = rig("ship it");
    r.ctl.key_down(); // in Notes
    sleep(ms(500)).await;
    r.ins.set_app(Some("Terminal"));
    r.ctl.key_up();
    let events = r.drain().await;
    assert!(events.contains(&DictationEvent::Hud(HudState::Copied {
        words: 2,
        reason: CopyReason::FocusChanged
    })));
    assert!(
        r.ins.texts().is_empty(),
        "nothing may be pasted into Terminal"
    );
    assert_eq!(r.ins.copied_texts().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn insertion_failure_is_an_error() {
    let mut r = rig_with(
        FakeSpeech::new("secret"),
        InsertOutcome::Failed("Won't type into a password field".into()),
        Default::default(),
    );
    r.ctl.key_down();
    sleep(ms(500)).await;
    r.ctl.key_up();
    let huds = r.huds().await;
    assert_eq!(
        huds.last(),
        Some(&HudState::Error {
            message: "Won't type into a password field".into(),
            fix_action: HudFixAction::DictationSettings
        })
    );
    assert_eq!(r.ctl.state(), DictationState::Error);
}

#[tokio::test(start_paused = true)]
async fn silence_is_not_inserted() {
    let mut r = rig("um uh [BLANK_AUDIO]");
    r.ctl.key_down();
    sleep(ms(500)).await;
    r.ctl.key_up();
    let huds = r.huds().await;
    assert_eq!(
        huds.last(),
        Some(&HudState::Error {
            message: "No speech detected".into(),
            fix_action: HudFixAction::Retry
        })
    );
    assert!(r.ins.texts().is_empty());
}

#[tokio::test(start_paused = true)]
async fn cancel_while_listening_and_while_processing() {
    let mut r = rig_with(
        FakeSpeech::with_delay("never typed", ms(1000)),
        InsertOutcome::Inserted,
        Default::default(),
    );
    r.ctl.key_down();
    sleep(ms(500)).await;
    r.ctl.cancel();
    assert_eq!(r.huds().await, vec![listening(false, true), HudState::Idle]);

    r.ctl.key_down();
    sleep(ms(500)).await;
    r.ctl.key_up();
    sleep(ms(100)).await;
    r.ctl.cancel();
    sleep(ms(2000)).await;
    let events = r.drain().await;
    assert_eq!(
        events,
        vec![
            DictationEvent::Hud(listening(false, true)),
            DictationEvent::Hud(HudState::Processing),
            DictationEvent::Hud(HudState::Idle)
        ]
    );
    assert!(r.ins.texts().is_empty());
    assert_eq!(r.ctl.state(), DictationState::Idle);
}

#[tokio::test(start_paused = true)]
async fn escape_while_inserting_does_not_paste_or_save() {
    let mut r = rig("never typed");
    *r.ins.insert_delay.lock().unwrap() = ms(500);
    r.ctl.key_down();
    sleep(ms(400)).await;
    r.ctl.key_up();
    sleep(ms(100)).await;
    assert_eq!(r.ctl.state(), DictationState::Inserting);
    assert!(r.ctl.request_cancel());
    r.ctl.finish_cancel();
    sleep(ms(500)).await;
    assert_eq!(
        r.drain().await,
        vec![
            DictationEvent::Hud(listening(false, true)),
            DictationEvent::Hud(HudState::Processing),
            DictationEvent::Hud(HudState::Idle)
        ]
    );
    assert!(r.ins.texts().is_empty());
    assert_eq!(r.ctl.state(), DictationState::Idle);
}

#[tokio::test(start_paused = true)]
async fn forwards_mic_level_while_listening() {
    let mut r = rig("level");
    r.ctl.key_down();
    sleep(ms(10)).await;
    r.audio.set_level(0.5);
    sleep(ms(10)).await;
    r.audio.set_level(2.0);
    let huds = r.huds().await;
    assert_eq!(
        huds,
        vec![
            listening(false, true),
            HudState::Listening {
                level: 0.5,
                hands_free: false,
                hotkey_held: true,
                app: Some("Notes".into()),
                shape: ShapePreset::Tidy,
            },
            HudState::Listening {
                level: 1.0,
                hands_free: false,
                hotkey_held: true,
                app: Some("Notes".into()),
                shape: ShapePreset::Tidy,
            }
        ]
    );
    r.ctl.cancel();
    r.audio.set_level(0.3);
    assert_eq!(
        r.huds().await,
        vec![HudState::Idle],
        "no levels after listening ends"
    );
}

#[tokio::test(start_paused = true)]
async fn microphone_failure_is_reported() {
    let mut r = rig("x");
    *r.audio.fail_start.lock().unwrap() = true;
    r.ctl.key_down();
    assert_eq!(r.ctl.state(), DictationState::Error);
    assert_eq!(
        r.huds().await,
        vec![HudState::Error {
            message: "Microphone unavailable: no input device".into(),
            fix_action: HudFixAction::MicrophoneSettings
        }]
    );
}

#[tokio::test(start_paused = true)]
async fn active_spellings_feed_asr_and_fuzzy_cleanup() {
    let config = DictationConfig {
        keep_audio: true,
        ..Default::default()
    };
    let mut r = rig_with_apps(
        FakeSpeech::new("built in swift ui"),
        FakeInserter::new(InsertOutcome::Inserted),
        config,
        Arc::new(FakeAppIdentityLookup(Some(AppIdentity {
            macos_bundle_id: Some("com.apple.Notes".into()),
            ..Default::default()
        }))),
    );
    r.spellings.words.lock().unwrap().push("SwiftUI".into());
    r.ctl.key_down();
    sleep(ms(400)).await;
    r.ctl.key_up();
    let events = r.drain().await;
    let finished = events
        .iter()
        .find_map(|e| {
            if let DictationEvent::Finished(f) = e {
                Some(f)
            } else {
                None
            }
        })
        .unwrap();
    assert_eq!(finished.dictation.text, "Built in SwiftUI.");
    assert_eq!(
        *r.spellings.requested_scopes.lock().unwrap(),
        vec![Some("com.apple.Notes".into())]
    );
    assert_eq!(finished.audio.as_ref().map(Vec::len), Some(16_000));
    assert_eq!(
        r.stt.calls.lock().unwrap()[0],
        (16_000, vec!["SwiftUI".to_string()])
    );
}

fn finished(events: &[DictationEvent]) -> &minutae_dictation::FinishedDictation {
    events
        .iter()
        .find_map(|e| match e {
            DictationEvent::Finished(f) => Some(&**f),
            _ => None,
        })
        .expect("a finished dictation")
}

#[tokio::test(start_paused = true)]
async fn replacements_run_after_asr_and_before_the_shape_then_count_hits() {
    let mut r = rig_with_apps(
        FakeSpeech::new("um yeah minutay ships em dash today"),
        FakeInserter::new(InsertOutcome::Inserted),
        DictationConfig::default(),
        Arc::new(FakeAppIdentityLookup(Some(AppIdentity {
            macos_bundle_id: Some("com.apple.Notes".into()),
            ..Default::default()
        }))),
    );
    let yes = Replacement::new("um yeah", "yes");
    let name = Replacement::new("minutay", "Minutae");
    let dash = Replacement::new("em dash", "—");
    let unused = Replacement::new("posthog", "PostHog");
    *r.spellings.replacements.lock().unwrap() =
        vec![dash.clone(), unused, name.clone(), yes.clone()];
    r.ctl.key_down();
    sleep(ms(400)).await;
    r.ctl.key_up();
    let events = r.drain().await;
    let done = finished(&events);
    // "um yeah" still matched, so the tidy shape had not dropped the filler yet;
    // "yes" is capitalised and the sentence closed, so the shape ran afterwards.
    assert_eq!(done.dictation.text, "Yes Minutae ships — today.");
    assert_eq!(
        done.dictation.raw_text,
        "um yeah minutay ships em dash today"
    );
    assert_eq!(r.ins.texts(), vec!["Yes Minutae ships — today."]);
    assert_eq!(
        *r.spellings.replacement_scopes.lock().unwrap(),
        vec![Some("com.apple.Notes".into())]
    );
    assert_eq!(
        *r.spellings.hits.lock().unwrap(),
        vec![yes.id, name.id, dash.id]
    );
}

#[tokio::test(start_paused = true)]
async fn failing_to_record_hits_never_fails_the_dictation() {
    let mut r = rig("minutay works");
    let name = Replacement::new("minutay", "Minutae");
    r.spellings.replacements.lock().unwrap().push(name.clone());
    r.spellings
        .fail_hits
        .store(true, std::sync::atomic::Ordering::Relaxed);
    r.ctl.key_down();
    sleep(ms(400)).await;
    r.ctl.key_up();
    let events = r.drain().await;
    assert_eq!(finished(&events).dictation.text, "Minutae works.");
    assert_eq!(*r.spellings.hits.lock().unwrap(), vec![name.id]);
    assert_eq!(r.ctl.state(), DictationState::Idle);
}

#[tokio::test(start_paused = true)]
async fn no_hits_are_recorded_when_nothing_fired_or_nothing_was_delivered() {
    let mut r = rig("nothing to replace");
    r.spellings
        .replacements
        .lock()
        .unwrap()
        .push(Replacement::new("minutay", "Minutae"));
    r.ctl.key_down();
    sleep(ms(400)).await;
    r.ctl.key_up();
    r.drain().await;
    assert!(r.spellings.hits.lock().unwrap().is_empty());

    let mut r = rig_with(
        FakeSpeech::new("minutay"),
        InsertOutcome::Failed("no accessibility".into()),
        DictationConfig::default(),
    );
    r.spellings
        .replacements
        .lock()
        .unwrap()
        .push(Replacement::new("minutay", "Minutae"));
    r.ctl.key_down();
    sleep(ms(400)).await;
    r.ctl.key_up();
    r.drain().await;
    assert!(r.spellings.hits.lock().unwrap().is_empty());
}

#[test]
fn hud_state_wire_format() {
    let json = serde_json::to_value(HudState::Listening {
        level: 0.5,
        hands_free: true,
        hotkey_held: false,
        app: None,
        shape: ShapePreset::Email,
    })
    .unwrap();
    assert_eq!(
        json,
        serde_json::json!({"state": "listening", "level": 0.5, "handsFree": true, "app": null, "shape": "email"})
    );
    let json = serde_json::to_value(HudState::Copied {
        words: 3,
        reason: CopyReason::Wayland,
    })
    .unwrap();
    assert_eq!(
        json,
        serde_json::json!({"state": "copied", "words": 3, "reason": "wayland"})
    );
    let json = serde_json::to_value(InsertOutcome::Failed("x".into())).unwrap();
    assert_eq!(json, serde_json::json!({"kind": "failed", "detail": "x"}));
}

#[tokio::test(start_paused = true)]
async fn app_rule_is_selected_then_a_quick_shape_can_override_it_for_this_session() {
    use minutae_dictation::shapes::{AppMatcher, AppRule};
    let mut r = rig_with(
        FakeSpeech::new("um so sounds good period"),
        InsertOutcome::Inserted,
        DictationConfig {
            app_rules: vec![AppRule {
                app: AppMatcher::DisplayName("Notes".into()),
                shape: ShapePreset::Email.shape(),
            }],
            ..Default::default()
        },
    );
    assert!(!r.ctl.switch_shape(ShapePreset::ChatMessage));
    r.ctl.key_down();
    assert!(
        matches!(r.huds().await.as_slice(), [HudState::Listening { app: Some(name), shape: ShapePreset::Email, .. }] if name == "Notes")
    );
    assert!(r.ctl.switch_shape(ShapePreset::ChatMessage));
    assert!(matches!(
        r.huds().await.as_slice(),
        [HudState::Listening {
            shape: ShapePreset::ChatMessage,
            ..
        }]
    ));
    sleep(ms(500)).await;
    r.ctl.key_up();
    assert!(!r.ctl.switch_shape(ShapePreset::Email));
    let result = r
        .drain()
        .await
        .into_iter()
        .find_map(|event| match event {
            DictationEvent::Finished(result) => Some(result),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        result.dictation.shape,
        Some(ShapePreset::ChatMessage.shape())
    );
    assert_eq!(
        result
            .dictation
            .app_identity
            .unwrap()
            .display_name
            .as_deref(),
        Some("Notes")
    );
    assert_eq!(result.dictation.text, "sounds good");
    r.ctl.key_down();
    assert!(matches!(
        r.huds().await.as_slice(),
        [HudState::Listening {
            shape: ShapePreset::Email,
            ..
        }]
    ));
}

#[tokio::test(start_paused = true)]
async fn undo_requires_the_current_result_and_foreground_target() {
    let mut r = rig("hello");
    *r.ins.undo_enabled.lock().unwrap() = true;
    for switched in [true, false] {
        r.ins.set_app(Some("Notes"));
        r.ctl.key_down();
        sleep(ms(500)).await;
        r.ctl.key_up();
        let id = r
            .huds()
            .await
            .into_iter()
            .find_map(|hud| match hud {
                HudState::Inserted {
                    result_id,
                    undo_available: true,
                    ..
                } => result_id,
                _ => None,
            })
            .unwrap();
        assert!(!r.ctl.undo_visible_insertion(uuid::Uuid::new_v4()));
        if switched {
            r.ins.set_app(Some("Other"));
        }
        assert_eq!(r.ctl.undo_visible_insertion(id), !switched);
        assert!(!r.ctl.undo_visible_insertion(id));
    }
    assert_eq!(*r.ins.undo_calls.lock().unwrap(), 1);
}

#[tokio::test]
async fn start_cue_is_optional_and_only_emitted_after_capture_starts() {
    let settings: minutae_core::AppSettings = serde_json::from_str("{}").unwrap();
    assert!(!DictationConfig::from_settings(&settings).start_sound);
    for enabled in [false, true] {
        let mut r = rig_with(
            FakeSpeech::new("hello"),
            InsertOutcome::Inserted,
            DictationConfig {
                start_sound: enabled,
                ..Default::default()
            },
        );
        r.ctl.key_down();
        assert!(matches!(
            r.rx.try_recv().unwrap(),
            DictationEvent::Hud(HudState::Listening { .. })
        ));
        assert_eq!(
            r.rx.try_recv().ok(),
            enabled.then_some(DictationEvent::StartSound)
        );
        r.ctl.cancel();
    }
}

#[test]
fn legacy_default_processing_keeps_spoken_punctuation_when_tidy_is_off() {
    let old: minutae_core::AppSettings =
        serde_json::from_str(r#"{"tidyDictation":false}"#).unwrap();
    let raw = "um i like swift ui comma new line next line period";
    let vocabulary = vec!["SwiftUI".to_owned()];
    assert_eq!(
        minutae_dictation::postprocess::process_with_shape(
            raw,
            &old.default_dictation_shape(),
            &vocabulary
        ),
        minutae_dictation::postprocess::process(raw, false, &vocabulary)
    );
}

#[tokio::test(start_paused = true)]
async fn cold_key_down_requests_model_without_waiting_for_asr() {
    let r = rig("hello");
    assert_eq!(*r.stt.prepares.lock().unwrap(), 0);
    r.ctl.key_down();
    assert_eq!(*r.stt.prepares.lock().unwrap(), 1);
    assert_eq!(r.audio.starts(), 1);
    assert_eq!(r.stt.calls(), 0);
    assert_eq!(r.ctl.state(), DictationState::Listening);
    r.ctl.cancel();
}

#[tokio::test(start_paused = true)]
async fn microphone_failure_keeps_recognized_text_and_reports_lost_audio() {
    let mut r = rig("keep this prefix");
    r.ctl.key_down();
    let message = "Microphone stopped sending sound after 0:03; kept what was heard";
    *r.audio.notice.lock().unwrap() = Some(message.into());
    r.audio
        .failed
        .store(true, std::sync::atomic::Ordering::Relaxed);
    r.audio.set_level(0.0);
    // Receive the terminal persistence event instead of sleeping before assertions.
    let mut last_hud = None;
    loop {
        match r.rx.recv().await.unwrap() {
            DictationEvent::Finished(_) => break,
            DictationEvent::Hud(hud) => last_hud = Some(hud),
            _ => {}
        }
    }
    assert_eq!(*r.ins.inserted.lock().unwrap(), ["Keep this prefix."]);
    assert_eq!(r.audio.stops(), 1);
    assert_eq!(r.ctl.state(), DictationState::Error);
    assert_eq!(
        last_hud,
        Some(HudState::Error {
            message: message.into(),
            fix_action: HudFixAction::MicrophoneSettings
        })
    );
}

#[tokio::test(start_paused = true)]
async fn silent_from_start_reports_microphone_failure_instead_of_no_speech() {
    let mut r = rig("");
    r.ctl.key_down();
    let message = "Microphone stopped sending sound after 0:00; kept what was heard";
    *r.audio.notice.lock().unwrap() = Some(message.into());
    r.audio
        .failed
        .store(true, std::sync::atomic::Ordering::Relaxed);
    r.audio.set_level(0.0);
    loop {
        if let DictationEvent::Hud(HudState::Error {
            message: actual,
            fix_action,
        }) = r.rx.recv().await.unwrap()
        {
            assert_eq!(actual, message);
            assert_eq!(fix_action, HudFixAction::MicrophoneSettings);
            break;
        }
    }
    assert_eq!(r.audio.stops(), 1);
    assert!(r.ins.inserted.lock().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn finish_stops_a_held_dictation_and_types_it_once() {
    let mut r = rig("hello");
    r.ctl.finish(); // idle: nothing happens
    assert_eq!(r.audio.stops(), 0);
    r.ctl.key_down();
    r.ctl.finish();
    loop {
        if let DictationEvent::Finished(_) = r.rx.recv().await.unwrap() {
            break;
        }
    }
    r.ctl.key_up(); // late release must not start or stop anything
    assert_eq!(r.audio.stops(), 1);
    assert_eq!(*r.ins.inserted.lock().unwrap(), ["Hello."]);
}
