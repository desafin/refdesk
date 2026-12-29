use super::*;
use std::sync::Arc;

use crate::action::dispatch;
use crate::action::scroll_tests::ScratchDir;
use crate::persist::fake::FakeDisk;
use crate::views::test_support::{Repaints, TIMEOUT, watch_repaints};
use fake::Log;
use refdesk_core::{TranslateRequest, TranslationCache};

fn hint() -> FailureHint {
    FailureHint {
        backend: TranslateBackendKind::Ollama,
        endpoint: "http://127.0.0.1:11434".into(),
        model: "translategemma:4b".into(),
        fallback_model: "translategemma-4b-it.Q4_K_M.gguf".into(),
        models_dir: "/home/u/.local/share/refdesk/models".into(),
    }
}

/// A state whose backends are fakes sharing `log`, set up like the app does at start.
fn state_with(log: &Arc<Log>, paths: Option<Paths>, ctx: &egui::Context) -> AppState {
    let mut state = AppState::new();
    state.translate = TranslateApp::new(fake::factory(log));
    state.paths = paths;
    if let Some(p) = &state.paths {
        state.prefs = Prefs::load(&p.prefs_file());
    }
    start(&mut state, ctx);
    state
}

/// Runs `tick` in a frame at time `t`.
fn tick_at(state: &mut AppState, ctx: &egui::Context, t: f64) {
    let input = egui::RawInput {
        time: Some(t),
        ..Default::default()
    };
    ctx.run_ui(input, |ui| tick(state, ui.ctx()))
        .drop_without_applying_deltas();
}

/// Ticks until `done` holds; the clock stays at `t` so no delay passes by accident.
fn tick_until(
    state: &mut AppState,
    ctx: &egui::Context,
    t: f64,
    what: &str,
    done: impl Fn(&AppState) -> bool,
) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        tick_at(state, ctx, t);
        if done(state) {
            return;
        }
        assert!(std::time::Instant::now() < deadline, "timed out: {what}");
        std::thread::yield_now();
    }
}

// ---- texts ----

#[test]
fn readiness_texts_name_the_cause_and_the_fix() {
    let h = hint();
    assert_eq!(readiness_text(&Readiness::Off, &h), None);
    assert_eq!(readiness_text(&Readiness::Ready, &h), None);
    let (text, why) = readiness_text(&Readiness::Loading, &h).unwrap();
    assert_eq!(text, tr("translate.loading_model"));
    assert_eq!(why, None);
    let failed = Readiness::Failed(TranslateError::Unreachable("x".into()));
    let (text, why) = readiness_text(&failed, &h).unwrap();
    assert_eq!(text, tr("translate.unavailable"));
    let why = why.unwrap();
    assert!(why.contains("http://127.0.0.1:11434"), "{why}");
    assert!(why.contains("Ollama"), "{why}");
}

#[test]
fn error_texts_carry_the_model_and_the_address() {
    let h = hint();
    let missing = error_text(&TranslateError::ModelMissing("m".into()), &h);
    assert!(
        missing.contains("ollama pull translategemma:4b"),
        "{missing}"
    );
    let unreachable = error_text(&TranslateError::Unreachable("x".into()), &h);
    assert!(
        unreachable.contains("http://127.0.0.1:11434"),
        "{unreachable}"
    );
    let openai = FailureHint {
        backend: TranslateBackendKind::OpenAi,
        endpoint: "http://127.0.0.1:8080".into(),
        ..h.clone()
    };
    let text = error_text(&TranslateError::Unreachable("x".into()), &openai);
    assert!(
        text.contains("http://127.0.0.1:8080") && !text.contains("Ollama"),
        "{text}"
    );
    let text = error_text(&TranslateError::ModelMissing("m".into()), &openai);
    assert!(
        text.contains("translategemma:4b") && !text.contains("ollama pull"),
        "{text}"
    );
    let http = error_text(
        &TranslateError::Http {
            status: 500,
            message: "boom".into(),
        },
        &h,
    );
    assert!(http.contains("500") && http.contains("boom"), "{http}");
    let protocol = error_text(&TranslateError::Protocol("cut".into()), &h);
    assert!(protocol.contains("cut"), "{protocol}");
    assert!(!error_text(&TranslateError::Cancelled, &h).is_empty());
}

#[test]
fn the_fallback_failure_points_to_the_model_download() {
    let missing = TranslateError::ModelMissing("m".into());
    assert_eq!(install_model_text(&missing), tr("translate.install_model"));
    assert!(
        tr("translate.install_model").contains(tr("cmd.view.translate_model_download")),
        "{}",
        tr("translate.install_model")
    );
    assert_eq!(install_model_text(&TranslateError::NotBuilt), "");
    let text = error_text(
        &TranslateError::Fallback {
            server: Box::new(TranslateError::Unreachable("refused".into())),
            local: Box::new(missing),
        },
        &hint(),
    );
    assert!(text.contains(tr("translate.install_model")), "{text}");
    assert!(
        !text.contains("{install}") && !text.contains(".ps1"),
        "{text}"
    );
    assert!(needs_model_download(
        &TranslateError::ModelMissing("m".into()),
        TranslateBackendKind::Embedded
    ));
    assert!(!needs_model_download(
        &TranslateError::ModelMissing("m".into()),
        TranslateBackendKind::Ollama
    ));
}

#[test]
fn embedded_error_texts_say_how_to_fix_them() {
    let h = FailureHint {
        backend: TranslateBackendKind::Embedded,
        endpoint: "/home/u/.local/share/refdesk/models".into(),
        model: "translategemma:4b".into(),
        fallback_model: "translategemma-4b-it.Q4_K_M.gguf".into(),
        models_dir: "/home/u/.local/share/refdesk/models".into(),
    };
    let missing = error_text(&TranslateError::ModelMissing("m".into()), &h);
    assert!(
        missing.contains("/home/u/.local/share/refdesk/models")
            && missing.contains(".gguf")
            && missing.contains(tr("cmd.view.translate_model_download"))
            && !missing.contains("ollama pull"),
        "{missing}"
    );
    let not_built = error_text(&TranslateError::NotBuilt, &h);
    assert!(
        not_built.contains("cargo build --features embedded-vulkan"),
        "{not_built}"
    );
    // The same text whatever the configured backend.
    assert_eq!(error_text(&TranslateError::NotBuilt, &hint()), not_built);
    let engine = error_text(&TranslateError::Engine("not a GGUF file".into()), &h);
    assert!(engine.contains("not a GGUF file"), "{engine}");
    assert_eq!(
        engine,
        tr("translate.err.engine").replace("{message}", "not a GGUF file")
    );
    let (text, why) = readiness_text(&Readiness::Failed(TranslateError::NotBuilt), &h).unwrap();
    assert_eq!(text, tr("translate.unavailable"));
    assert_eq!(why.as_deref(), Some(not_built.as_str()));
}

#[test]
fn the_embedded_tooltip_names_the_model_file_and_the_folder() {
    let log = Log::new();
    let mut t = TranslateApp::new(fake::factory(&log));
    let config = TranslateConfig {
        backend: TranslateBackendKind::Embedded,
        models_dir: Some("/m".into()),
        model: "tg.gguf".into(),
        ..TranslateConfig::default()
    };
    t.rebuild(&config, &Prefs::default());
    assert_eq!(t.hint().endpoint, "/m");
    let tip = button_tooltip(&t);
    assert!(tip.contains("tg.gguf") && tip.contains("/m"), "{tip}");
    assert!(!tip.contains("in-process"), "{tip}");
}

#[test]
fn the_button_tooltip_names_model_backend_and_address() {
    let t = TranslateApp::new(fake::factory(&Log::new()));
    let tip = button_tooltip(&t);
    assert!(tip.contains("translategemma:4b"), "{tip}");
    assert!(tip.contains("ollama"), "{tip}");
    assert!(tip.contains("http://127.0.0.1:11434"), "{tip}");
    assert_ne!(button_label(true), button_label(false));
}

// ---- the model menu ----

fn names(rows: &[ModelRow]) -> Vec<(String, bool)> {
    rows.iter()
        .filter_map(|r| match r {
            ModelRow::Model { name, checked } => Some((name.clone(), *checked)),
            _ => None,
        })
        .collect()
}

#[test]
fn the_menu_checks_the_model_in_use_and_ends_with_the_fixed_rows() {
    let list = ModelList::Loaded(vec!["a".into(), "b".into()]);
    let rows = model_menu_rows(&list, "b", true, false);
    assert_eq!(names(&rows), [("a".into(), false), ("b".into(), true)]);
    let n = rows.len();
    assert_eq!(rows[n - 3], ModelRow::Separator);
    assert_eq!(rows[n - 2], ModelRow::UseConfig { enabled: true });
    assert_eq!(rows[n - 1], ModelRow::Refresh);
    // Without a picked model there is nothing to go back to.
    let rows = model_menu_rows(&list, "b", false, false);
    assert!(rows.contains(&ModelRow::UseConfig { enabled: false }));
    assert_eq!(model_row_text("b", true), "✓ b");
    assert!(model_row_text("a", false).ends_with(" a"));
}

#[test]
fn a_model_the_server_does_not_list_is_one_more_row() {
    let list = ModelList::Loaded(vec!["a".into()]);
    let rows = model_menu_rows(&list, "from-config", false, false);
    assert_eq!(
        names(&rows),
        [("a".into(), false), ("from-config".into(), true)]
    );
    let empty = model_menu_rows(&ModelList::Loaded(vec![]), "m", false, false);
    assert_eq!(empty[0], ModelRow::Empty);
    assert_eq!(names(&empty), [("m".into(), true)]);
}

#[test]
fn while_loading_or_after_a_failure_the_menu_says_so() {
    for list in [ModelList::NotLoaded, ModelList::Loading] {
        let rows = model_menu_rows(&list, "m", false, false);
        assert_eq!(rows[0], ModelRow::Loading);
        assert_eq!(names(&rows), [("m".into(), true)]);
    }
    let rows = model_menu_rows(
        &ModelList::Failed(TranslateError::Unreachable("http://x: refused".into())),
        "m",
        false,
        false,
    );
    match &rows[0] {
        ModelRow::Failed(text) => assert!(text.contains("refused"), "{text}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(rows.last(), Some(&ModelRow::Refresh));
}

// ---- the mode ----

#[test]
fn switching_the_mode_on_loads_the_model_and_tells_when_it_is_ready() {
    let log = Log::new();
    log.set(|i| i.warm_hold = true);
    let ctx = egui::Context::default();
    let mut state = state_with(&log, None, &ctx);
    assert!(!state.translate.mode);
    assert_eq!(state.translate.readiness, Readiness::Off);
    dispatch(&mut state, Action::ToggleTranslateMode, &ctx);
    assert!(state.translate.mode);
    assert_eq!(state.translate.readiness, Readiness::Loading);
    log.wait("the warm-up", |i| i.warm_ups == ["translategemma:4b"]);
    tick_at(&mut state, &ctx, 1.0);
    assert_eq!(state.translate.readiness, Readiness::Loading);
    log.set(|i| i.warm_hold = false);
    tick_until(&mut state, &ctx, 1.0, "ready", |s| {
        s.translate.readiness == Readiness::Ready
    });
    let notice = state.status_notice.as_ref().unwrap();
    assert_eq!(notice.text, tr("status.translate_on"));
}

#[test]
fn a_failed_warm_up_is_kept_with_its_reason_and_retried_on_request() {
    let log = Log::new();
    log.set(|i| i.warm_error = Some(TranslateError::ModelMissing("m".into())));
    let ctx = egui::Context::default();
    let mut state = state_with(&log, None, &ctx);
    dispatch(&mut state, Action::ToggleTranslateMode, &ctx);
    tick_until(&mut state, &ctx, 1.0, "failed", |s| {
        matches!(s.translate.readiness, Readiness::Failed(_))
    });
    assert_eq!(
        state.translate.readiness,
        Readiness::Failed(TranslateError::ModelMissing("m".into()))
    );
    // The server came back: a request tries again.
    log.set(|i| i.warm_error = None);
    dispatch(&mut state, Action::RetryTranslateWarmUp, &ctx);
    assert_eq!(state.translate.readiness, Readiness::Loading);
    tick_until(&mut state, &ctx, 1.0, "ready", |s| {
        s.translate.readiness == Readiness::Ready
    });
    assert_eq!(log.get(|i| i.warm_ups.len()), 2);
}

#[test]
fn the_mode_is_saved_and_comes_back_after_a_restart_with_a_warm_up() {
    let dir = ScratchDir::new("translate-mode");
    let ctx = egui::Context::default();
    let log = Log::new();
    let mut state = state_with(&log, Some(dir.paths()), &ctx);
    dispatch(&mut state, Action::ToggleTranslateMode, &ctx);
    let saved = Prefs::load(&dir.paths().prefs_file());
    assert_eq!(saved.translate_mode, Some(true));
    drop(state);

    let log2 = Log::new();
    let state = state_with(&log2, Some(dir.paths()), &ctx);
    assert!(state.translate.mode);
    assert_eq!(state.translate.readiness, Readiness::Loading);
    log2.wait("the warm-up after the restart", |i| i.warm_ups.len() == 1);
}

#[test]
fn switching_off_releases_the_model() {
    let log = Log::new();
    let ctx = egui::Context::default();
    let mut state = state_with(&log, None, &ctx);
    dispatch(&mut state, Action::ToggleTranslateMode, &ctx);
    assert!(log.get(|i| i.releases.is_empty()));
    dispatch(&mut state, Action::ToggleTranslateMode, &ctx);
    assert_eq!(log.get(|i| i.releases.clone()), ["translategemma:4b"]);
}

#[test]
fn choosing_another_model_releases_the_previous_one() {
    let log = Log::new();
    let ctx = egui::Context::default();
    let mut state = state_with(&log, None, &ctx);
    dispatch(&mut state, Action::ToggleTranslateMode, &ctx);
    dispatch(
        &mut state,
        Action::SetTranslateModel(Some("qwen2.5:7b".into())),
        &ctx,
    );
    assert_eq!(log.get(|i| i.releases.clone()), ["translategemma:4b"]);
    dispatch(&mut state, Action::SetTranslateModel(None), &ctx);
    assert_eq!(
        log.get(|i| i.releases.clone()),
        ["translategemma:4b", "qwen2.5:7b"]
    );
}

#[test]
fn switching_off_drops_the_warm_up_and_works_without_a_place_to_save() {
    let log = Log::new();
    log.set(|i| i.warm_hold = true);
    let ctx = egui::Context::default();
    let mut state = state_with(&log, None, &ctx);
    dispatch(&mut state, Action::ToggleTranslateMode, &ctx);
    dispatch(&mut state, Action::ToggleTranslateMode, &ctx);
    assert!(!state.translate.mode);
    assert_eq!(state.translate.readiness, Readiness::Off);
    assert!(state.translate.warm_up.is_none());
    assert_eq!(
        state.status_notice.as_ref().map(|n| n.text.as_str()),
        Some(tr("status.translate_off"))
    );
}

// ---- the model list ----

#[test]
fn the_model_list_is_fetched_on_a_thread() {
    let log = Log::new();
    log.set(|i| i.models_hold = true);
    let ctx = egui::Context::default();
    let mut state = state_with(&log, None, &ctx);
    assert_eq!(state.translate.models(), &ModelList::NotLoaded);
    dispatch(&mut state, Action::RefreshTranslateModels, &ctx);
    assert_eq!(state.translate.models(), &ModelList::Loading);
    tick_at(&mut state, &ctx, 1.0);
    assert_eq!(state.translate.models(), &ModelList::Loading);
    log.set(|i| i.models_hold = false);
    tick_until(&mut state, &ctx, 1.0, "the list", |s| {
        matches!(s.translate.models(), ModelList::Loaded(_))
    });
    assert_eq!(
        state.translate.models(),
        &ModelList::Loaded(vec!["translategemma:4b".into(), "qwen2.5:7b".into()])
    );

    log.set(|i| i.models = Err(TranslateError::Unreachable("x".into())));
    dispatch(&mut state, Action::RefreshTranslateModels, &ctx);
    tick_until(&mut state, &ctx, 1.0, "the failure", |s| {
        matches!(s.translate.models(), ModelList::Failed(_))
    });
}

#[test]
fn switching_the_mode_on_fetches_the_model_list() {
    let log = Log::new();
    let ctx = egui::Context::default();
    let mut state = state_with(&log, None, &ctx);
    dispatch(&mut state, Action::ToggleTranslateMode, &ctx);
    tick_until(&mut state, &ctx, 1.0, "the list", |s| {
        matches!(s.translate.models(), ModelList::Loaded(_))
    });
}

// ---- choosing a model ----

#[test]
fn choosing_a_model_saves_it_rebuilds_the_backend_and_loads_it_again() {
    let dir = ScratchDir::new("translate-model");
    let ctx = egui::Context::default();
    let log = Log::new();
    let mut state = state_with(&log, Some(dir.paths()), &ctx);
    dispatch(&mut state, Action::ToggleTranslateMode, &ctx);
    log.wait("first warm-up", |i| i.warm_ups.len() == 1);
    let generation = state.translate.generation;

    dispatch(
        &mut state,
        Action::SetTranslateModel(Some("qwen2.5:7b".into())),
        &ctx,
    );
    assert_eq!(state.translate.settings.model, "qwen2.5:7b");
    assert_eq!(state.translate.backend.identity(), "qwen2.5:7b|ko");
    assert!(state.translate.generation > generation);
    assert_eq!(state.translate.readiness, Readiness::Loading);
    log.wait("the new model's warm-up", |i| {
        i.warm_ups == ["translategemma:4b", "qwen2.5:7b"]
    });
    assert_eq!(
        Prefs::load(&dir.paths().prefs_file())
            .translate_model
            .as_deref(),
        Some("qwen2.5:7b")
    );
    assert_eq!(
        state.status_notice.as_ref().map(|n| n.text.clone()),
        Some(tr("status.translate_model").replace("{}", "qwen2.5:7b"))
    );
    drop(state);

    // A restart keeps it.
    let log2 = Log::new();
    let mut state = state_with(&log2, Some(dir.paths()), &ctx);
    assert_eq!(state.translate.backend.identity(), "qwen2.5:7b|ko");

    // Going back to the settings file's model.
    dispatch(&mut state, Action::SetTranslateModel(None), &ctx);
    assert_eq!(state.translate.settings.model, "translategemma:4b");
    assert_eq!(Prefs::load(&dir.paths().prefs_file()).translate_model, None);
}

#[test]
fn the_cache_of_another_model_is_not_used() {
    let ctx = egui::Context::default();
    let log = Log::new();
    let mut state = state_with(&log, None, &ctx);
    let req = TranslateRequest::passage("The watchdog.");
    let old = state.translate.backend.identity();
    state
        .translate
        .cache
        .lock()
        .unwrap()
        .insert(&old, &req, "감시자.".into());
    dispatch(
        &mut state,
        Action::SetTranslateModel(Some("qwen2.5:7b".into())),
        &ctx,
    );
    let new = state.translate.backend.identity();
    assert_ne!(old, new);
    let mut cache = state.translate.cache.lock().unwrap();
    assert_eq!(cache.get(&new, &req), None);
    assert_eq!(cache.get(&old, &req), Some("감시자."));
}

// ---- the command table ----

#[test]
fn the_two_commands_have_their_keys_and_menus_and_need_a_selection() {
    use crate::commands::{self, MenuGroup};
    use egui::{Key, KeyboardShortcut, Modifiers};
    let mode = commands::command("view.translate_mode").expect("mode command");
    assert_eq!(
        mode.shortcut,
        Some(KeyboardShortcut::new(Modifiers::NONE, Key::F2))
    );
    assert_eq!(mode.menu, MenuGroup::View);
    assert!(commands::in_menu(MenuGroup::View).any(|c| c.id == "view.translate_mode"));
    let sel = commands::command("edit.translate_selection").expect("selection command");
    assert_eq!(
        sel.shortcut,
        Some(KeyboardShortcut::new(Modifiers::SHIFT, Key::F2))
    );
    assert!(commands::in_menu(MenuGroup::Edit).any(|c| c.id == "edit.translate_selection"));
    // No other command uses the keys (the table test checks all pairs; these by name).
    for c in commands::COMMANDS {
        if c.id != mode.id && c.id != sel.id {
            assert!(
                c.all_shortcuts()
                    .all(|s| s != mode.shortcut.unwrap() && s != sel.shortcut.unwrap()),
                "{}",
                c.id
            );
        }
    }
    let state = AppState::new();
    assert!((mode.enabled)(&state));
    assert!(!(sel.enabled)(&state), "nothing selected");
    assert!(
        commands::SELECTION_MENU
            .iter()
            .any(|e| e.name_key == "cmd.edit.translate"
                && e.command_id == Some("edit.translate_selection"))
    );
}

/// A thread that ends without an answer must not leave "Loading…" in the menu for ever.
#[test]
fn a_model_list_whose_thread_stops_is_a_failure() {
    let ctx = egui::Context::default();
    let repaints = watch_repaints(&ctx);
    let mut state = AppState::new();
    state.translate = TranslateApp::new(fake::factory(&Log::new()));
    state.translate.models = ModelList::Loading;
    state.translate.models_job = Some(ModelsJob {
        cancel: Arc::default(),
        task: Background::spawn("test-models", &ctx, || panic!("on purpose (a test)")),
    });
    repaints.wait_until("the failure", || {
        tick_at(&mut state, &ctx, 1.0);
        matches!(state.translate.models(), ModelList::Failed(_))
    });
}

// ---- saving the cache ----

/// The thread that reads the file asks for the frame that takes the cache: nothing else does
/// when the app has just started and waits for the user.
#[test]
fn the_cache_read_at_start_wakes_the_app() {
    let dir = ScratchDir::new("translate-wake");
    let ctx = egui::Context::default();
    let repaints = watch_repaints(&ctx);
    // Past the frames egui asks for at the start.
    for _ in 0..10 {
        ctx.run_ui(egui::RawInput::default(), |_| {})
            .drop_without_applying_deltas();
    }
    let mut state = state_with(&Log::new(), Some(dir.paths()), &ctx);
    assert!(!state.translate.cache_loaded(), "taken in a frame");
    let deadline = std::time::Instant::now() + TIMEOUT;
    repaints.wait_one("the end of the read", deadline);
    tick_at(&mut state, &ctx, 0.0);
    assert!(state.translate.cache_loaded());
}

#[test]
fn the_cache_is_saved_five_seconds_after_it_changed() {
    let dir = ScratchDir::new("translate-cache");
    let ctx = egui::Context::default();
    let log = Log::new();
    let mut state = state_with(&log, Some(dir.paths()), &ctx);
    tick_until(&mut state, &ctx, 0.0, "the cache read", |s| {
        s.translate.cache_loaded()
    });
    let file = dir.paths().translations_file();
    let identity = state.translate.backend.identity();
    state.translate.cache.lock().unwrap().insert(
        &identity,
        &TranslateRequest::passage("a"),
        "A".into(),
    );
    tick_at(&mut state, &ctx, 10.0);
    tick_at(&mut state, &ctx, 14.9);
    assert!(!file.exists(), "not before five seconds");
    tick_at(&mut state, &ctx, 15.0);
    // The file is written on a thread; until that ended the cache is not saved.
    tick_until(&mut state, &ctx, 15.0, "the file written", |s| {
        !s.translate.cache.lock().unwrap().dirty()
    });
    let mut back = TranslationCache::load(&file);
    assert_eq!(
        back.get(&identity, &TranslateRequest::passage("a")),
        Some("A")
    );
}

#[test]
fn a_change_not_saved_yet_is_saved_at_exit_and_read_back_at_start() {
    let dir = ScratchDir::new("translate-exit");
    let ctx = egui::Context::default();
    let log = Log::new();
    let mut state = state_with(&log, Some(dir.paths()), &ctx);
    tick_until(&mut state, &ctx, 0.0, "the cache read", |s| {
        s.translate.cache_loaded()
    });
    let identity = state.translate.backend.identity();
    let req = TranslateRequest::word("bank", "The river bank.");
    state
        .translate
        .cache
        .lock()
        .unwrap()
        .insert(&identity, &req, "강둑".into());
    tick_at(&mut state, &ctx, 1.0);
    assert!(!dir.paths().translations_file().exists());
    save_now(&mut state);
    assert!(dir.paths().translations_file().exists());
    drop(state);

    let mut state = state_with(&Log::new(), Some(dir.paths()), &ctx);
    tick_until(&mut state, &ctx, 0.0, "the cache read", |s| {
        s.translate.cache_loaded()
    });
    assert_eq!(
        state.translate.cache.lock().unwrap().get(&identity, &req),
        Some("강둑")
    );
}

/// A state whose cache writes go to a [`FakeDisk`], with one translation not saved yet, seen by
/// a tick at 10 s.
fn unsaved_cache(dir: &ScratchDir, ctx: &egui::Context) -> (AppState, Arc<FakeDisk>) {
    let mut state = state_with(&Log::new(), Some(dir.paths()), ctx);
    tick_until(&mut state, ctx, 0.0, "the cache read", |s| {
        s.translate.cache_loaded()
    });
    let disk = FakeDisk::new();
    state.translate.saver.set_write(disk.write_fn());
    remember(&state, "a");
    tick_at(&mut state, ctx, 10.0);
    (state, disk)
}

/// Puts a translation of `text` into the cache.
fn remember(state: &AppState, text: &str) {
    let identity = state.translate.backend.identity();
    state.translate.cache.lock().unwrap().insert(
        &identity,
        &TranslateRequest::passage(text),
        text.to_uppercase(),
    );
}

/// Ticks at `t` until the write in progress has ended, one frame per repaint request.
fn until_written(state: &mut AppState, ctx: &egui::Context, repaints: &Repaints, t: f64) {
    repaints.wait_until("the write of the cache", || {
        tick_at(state, ctx, t);
        !state.translate.saver.is_writing()
    });
}

#[test]
fn a_cache_whose_write_failed_is_written_again() {
    let dir = ScratchDir::new("translate-retry");
    let ctx = egui::Context::default();
    let repaints = watch_repaints(&ctx);
    let (mut state, disk) = unsaved_cache(&dir, &ctx);
    let file = dir.paths().translations_file();
    disk.fail(1);
    tick_at(&mut state, &ctx, 15.0);
    assert!(
        state.translate.cache.lock().unwrap().dirty(),
        "starting a write does not make the cache saved"
    );
    until_written(&mut state, &ctx, &repaints, 15.0);
    assert!(!file.exists());
    assert!(state.translate.cache.lock().unwrap().dirty());
    tick_at(&mut state, &ctx, 19.9);
    assert_eq!(disk.begun().len(), 1, "not before another five seconds");
    tick_at(&mut state, &ctx, 20.0);
    until_written(&mut state, &ctx, &repaints, 20.0);
    assert_eq!(TranslationCache::load(&file).len(), 1);
    assert!(!state.translate.cache.lock().unwrap().dirty());
}

#[test]
fn a_cache_whose_write_failed_is_written_at_exit() {
    let dir = ScratchDir::new("translate-retry-exit");
    let ctx = egui::Context::default();
    let repaints = watch_repaints(&ctx);
    let (mut state, disk) = unsaved_cache(&dir, &ctx);
    disk.fail(1);
    tick_at(&mut state, &ctx, 15.0);
    until_written(&mut state, &ctx, &repaints, 15.0);
    let file = dir.paths().translations_file();
    assert!(!file.exists());
    save_now(&mut state);
    assert_eq!(TranslationCache::load(&file).len(), 1);
}

#[test]
fn a_translation_made_during_a_write_goes_out_with_the_next_one() {
    let dir = ScratchDir::new("translate-during");
    let ctx = egui::Context::default();
    let repaints = watch_repaints(&ctx);
    let (mut state, disk) = unsaved_cache(&dir, &ctx);
    let file = dir.paths().translations_file();
    disk.hold();
    tick_at(&mut state, &ctx, 15.0);
    remember(&state, "b");
    for t in [16.0, 22.0, 30.0] {
        tick_at(&mut state, &ctx, t);
    }
    assert_eq!(state.translate.saver.writes, 1, "one write at a time");
    disk.release();
    until_written(&mut state, &ctx, &repaints, 30.0);
    assert_eq!(TranslationCache::load(&file).len(), 1);
    assert!(state.translate.cache.lock().unwrap().dirty());
    tick_at(&mut state, &ctx, 35.0);
    until_written(&mut state, &ctx, &repaints, 35.0);
    assert_eq!(TranslationCache::load(&file).len(), 2);
    assert_eq!(disk.most_active(), 1);
}

#[test]
fn without_a_save_path_the_cache_is_not_written() {
    let ctx = egui::Context::default();
    let mut state = state_with(&Log::new(), None, &ctx);
    let disk = FakeDisk::new();
    state.translate.saver.set_write(disk.write_fn());
    remember(&state, "a");
    for t in [1.0, 10.0, 20.0] {
        tick_at(&mut state, &ctx, t);
    }
    save_now(&mut state);
    assert_eq!(state.translate.saver.writes, 0);
    assert!(disk.begun().is_empty());
}
