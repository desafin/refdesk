use super::*;
use std::sync::{Arc, Mutex};

use egui::accesskit::Role;
use refdesk_core::models::fake::{FakeFetch, FreeSpace, model_of, pattern};
use refdesk_core::{Prefs, TranslateBackendKind, TranslateConfig, TranslateError};

use crate::action::dispatch;
use crate::action::scroll_tests::ScratchDir;
use crate::commands::{self, MenuGroup};
use crate::overlays::translate::{self, Readiness, TranslateApp, fake};
use crate::panels::explorer::{FolderOpener, Opening};
use crate::task::Background;

const BYTES: usize = 2 * 1024 * 1024 + 77;

/// Records the addresses and folders it is asked to open.
#[derive(Default)]
struct Opener(Mutex<Vec<String>>);

impl FolderOpener for Opener {
    fn open_folder(&self, dir: &Path, ctx: &egui::Context) -> Opening {
        self.0.lock().expect("lock").push(dir.display().to_string());
        Background::spawn("test-open", ctx, || Ok(()))
    }
}

struct Setup {
    state: AppState,
    ctx: egui::Context,
    fetch: FakeFetch,
    log: Arc<fake::Log>,
    bytes: Vec<u8>,
    _dir: ScratchDir,
}

/// A state with paths under a scratch folder, fake translation backends, a fake download
/// model, server and free space. Nothing touches the home folder or the network.
fn setup(name: &str) -> Setup {
    let dir = ScratchDir::new(name);
    let ctx = egui::Context::default();
    let log = fake::Log::new();
    let mut state = AppState::new();
    state.paths = Some(dir.paths());
    state.translate = TranslateApp::new(fake::factory(&log));
    translate::start(&mut state, &ctx);
    let bytes = pattern(BYTES);
    let fetch = FakeFetch::new(bytes.clone());
    state.translate.download.model = model_of(&format!("{name}.gguf"), &bytes);
    state.translate.download.env = Some(fetch.env(FreeSpace::Plenty));
    Setup {
        state,
        ctx,
        fetch,
        log,
        bytes,
        _dir: dir,
    }
}

fn target(s: &Setup) -> PathBuf {
    models_dir(&s.state)
        .expect("models dir")
        .join(s.state.translate.download.model.files[0].name)
}

fn run(s: &mut Setup, action: DownloadAction) {
    dispatch(&mut s.state, Action::ModelDownload(action), &s.ctx);
}

/// Runs `tick` in frames until the download has ended and been taken.
fn tick_until_done(s: &mut Setup) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while s.state.translate.download.running() {
        let state = &mut s.state;
        s.ctx
            .run_ui(egui::RawInput::default(), |ui| tick(state, ui.ctx()))
            .drop_without_applying_deltas();
        assert!(
            std::time::Instant::now() < deadline,
            "the download did not end"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// Draws window 0 once (the dialog is drawn there) and returns the named nodes of the
/// accessibility tree, and the actions queued.
fn draw(s: &mut Setup) -> (Vec<(Role, String, bool)>, Vec<Action>) {
    s.ctx.enable_accesskit();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1200.0, 900.0),
        )),
        ..Default::default()
    };
    let mut queue = Vec::new();
    let state = &mut s.state;
    let output = s.ctx.run_ui(input, |ui| {
        crate::windows::show_window(ui, state, 0, &mut queue);
    });
    let update = output.platform_output.accesskit_update.clone();
    output.drop_without_applying_deltas();
    let named = update
        .map(|u| u.nodes)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(_, n)| {
            let name = n.label().or_else(|| n.value())?.to_owned();
            Some((n.role(), name, n.is_disabled()))
        })
        .collect();
    (named, queue)
}

fn has(nodes: &[(Role, String, bool)], role: Role, name: &str) -> bool {
    nodes.iter().any(|(r, n, _)| *r == role && n == name)
}

// ---- the command ---------------------------------------------------------------------

#[test]
fn the_command_is_in_the_translation_model_menu_and_hidden_without_the_engine() {
    let command = commands::command(commands::MODEL_DOWNLOAD_COMMAND).expect("command");
    assert_eq!(command.menu, MenuGroup::View);
    assert_eq!(command.name_key, "cmd.view.translate_model_download");
    let state = AppState::new();
    assert!((command.enabled)(&state));
    assert_eq!(
        command.run(&state),
        Some(Action::ModelDownload(DownloadAction::Show))
    );
    assert!(!commands::hidden_in(commands::MODEL_DOWNLOAD_COMMAND, true));
    assert!(commands::hidden_in(commands::MODEL_DOWNLOAD_COMMAND, false));
    assert!(!commands::hidden_in("view.translate_mode", false));
    assert_eq!(
        commands::hidden(commands::MODEL_DOWNLOAD_COMMAND),
        !EmbeddedBackend::built()
    );
    // The last row of "Translation Model ▸", after a separator, with the engine only.
    let list = translate::ModelList::Loaded(vec!["a".into()]);
    let rows = translate::model_menu_rows(&list, "a", false, true);
    let n = rows.len();
    assert_eq!(rows[n - 2], translate::ModelRow::Separator);
    assert_eq!(rows[n - 1], translate::ModelRow::Download);
    let rows = translate::model_menu_rows(&list, "a", false, false);
    assert!(!rows.contains(&translate::ModelRow::Download));
    // The palette lists it where it is offered.
    let items = crate::overlays::palette::command_items(
        &state,
        crate::i18n::Lang::En,
        "Download a Model",
        &[],
    );
    assert_eq!(
        items
            .iter()
            .any(|i| i.command.id == commands::MODEL_DOWNLOAD_COMMAND),
        offered()
    );
}

// ---- texts ---------------------------------------------------------------------------

#[test]
fn sizes_and_progress_read_as_people_write_them() {
    assert_eq!(size_text(2_489_909_760), "2.5 GB");
    assert_eq!(size_text(850_000_000), "850 MB");
    assert_eq!(size_text(12_300), "12 KB");
    assert_eq!(size_text(12), "12 B");
    let running = DownloadSnapshot {
        state: DownloadState::Running,
        done: 921_266_611,
        total: 2_489_909_760,
    };
    assert_eq!(
        progress_text(&running),
        tr("download.status.running")
            .replace("{percent}", "37")
            .replace("{done}", "0.9")
            .replace("{total}", "2.5 GB")
    );
    let verifying = DownloadSnapshot {
        state: DownloadState::Verifying,
        ..running.clone()
    };
    assert_eq!(progress_text(&verifying), tr("download.status.verifying"));
}

#[test]
fn failure_texts_say_whether_a_new_try_continues() {
    // Whether a part is left decides, not the kind of failure.
    let network = failure_text(&DownloadError::Network("reset".into()), true);
    assert!(network.contains("reset"), "{network}");
    assert!(network.contains(tr("download.again_resumes")), "{network}");
    let nothing = failure_text(&DownloadError::Network("reset".into()), false);
    assert!(!nothing.contains(tr("download.again_resumes")), "{nothing}");
    let http = failure_text(&DownloadError::Http(503), true);
    assert!(http.contains("503") && http.contains(tr("download.again_resumes")));
    let hash = failure_text(&DownloadError::WrongHash, false);
    assert!(!hash.contains(tr("download.again_resumes")), "{hash}");
    assert!(failure_text(&DownloadError::BadResume(206), true).contains("206"));
    assert_eq!(
        failure_text(&DownloadError::Cancelled, false),
        tr("download.stopped")
    );
    assert_eq!(
        failure_text(&DownloadError::Cancelled, true),
        format!(
            "{} {}",
            tr("download.stopped"),
            tr("download.again_resumes")
        )
    );
    assert_eq!(
        failure_text(&DownloadError::Busy, true),
        tr("download.busy")
    );
    let space = failure_text(
        &DownloadError::NoSpace {
            need: 2_600_000_000,
            free: 1_000_000_000,
        },
        false,
    );
    assert!(
        space.contains("2.6 GB") && space.contains("1.0 GB"),
        "{space}"
    );
}

// ---- the dialog ----------------------------------------------------------------------

#[test]
fn the_dialog_shows_the_model_its_links_and_the_consent() {
    let mut s = setup("dialog");
    s.state.translate.download.model = models::default_model();
    run(&mut s, DownloadAction::Show);
    assert!(s.state.translate.download.open);
    let (nodes, _) = draw(&mut s);
    assert!(has(&nodes, Role::Link, "Gemma Terms of Use"), "{nodes:?}");
    assert!(
        has(
            &nodes,
            Role::Link,
            "https://huggingface.co/mradermacher/translategemma-4b-it-GGUF"
        ),
        "{nodes:?}"
    );
    assert!(
        nodes
            .iter()
            .any(|(_, n, _)| n.contains("TranslateGemma 4B (Q4_K_M)")),
        "{nodes:?}"
    );
    assert!(
        nodes
            .iter()
            .any(|(_, n, _)| n == tr("download.third_party")),
        "{nodes:?}"
    );
    let agree = nodes
        .iter()
        .find(|(r, n, _)| *r == Role::Button && n == tr("download.agree"))
        .expect("the consent button");
    assert!(!agree.2, "enabled");
    assert!(has(&nodes, Role::Button, tr("download.cancel")));

    // The links go to the browser through the Help menu's launcher.
    let opener = Arc::new(Opener::default());
    s.state.help.opener = Arc::clone(&opener) as Arc<dyn FolderOpener>;
    run(
        &mut s,
        DownloadAction::OpenLink(models::default_model().license_url),
    );
    assert_eq!(
        *opener.0.lock().expect("lock"),
        ["https://ai.google.dev/gemma/terms"]
    );

    run(&mut s, DownloadAction::Close);
    assert!(!s.state.translate.download.open);
    let (nodes, _) = draw(&mut s);
    assert!(!has(&nodes, Role::Link, "Gemma Terms of Use"));
}

#[test]
fn without_room_the_dialog_says_so_and_does_not_offer_to_start() {
    let mut s = setup("room");
    s.state.translate.download.env = Some(s.fetch.env(FreeSpace::None));
    run(&mut s, DownloadAction::Show);
    match dialog_kind(&s.state.translate.download) {
        DialogKind::Offer {
            no_space: Some((need, 0)),
            can_start: false,
            resume: None,
        } => assert_eq!(need, BYTES as u64 + models::SPACE_MARGIN),
        other => panic!("{other:?}"),
    }
    let (nodes, _) = draw(&mut s);
    let agree = nodes
        .iter()
        .find(|(r, n, _)| *r == Role::Button && n == tr("download.agree"))
        .expect("the consent button");
    assert!(agree.2, "disabled");
}

#[test]
fn accepting_downloads_on_a_thread_and_ends_with_a_notice_and_the_model_list() {
    let mut s = setup("accept");
    run(&mut s, DownloadAction::Show);
    s.fetch.set(|f| {
        f.hold = true;
        f.hold_after = 1_000_000;
    });
    let lists_before = s.log.get(|i| i.list_calls);
    run(&mut s, DownloadAction::Start);
    assert!(s.state.translate.download.running());
    s.fetch.wait("the first bytes", |f| f.served >= 1_000_000);
    // The dialog shows the progress; the status bar too, with "Stop".
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    // Progress comes every 1% or 0.1 s, so it may stop short of the held byte.
    while s
        .state
        .translate
        .download
        .progress()
        .is_some_and(|p| p.state != DownloadState::Running || p.done == 0)
    {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(matches!(
        dialog_kind(&s.state.translate.download),
        DialogKind::Running(_)
    ));
    let progress = progress_text(&s.state.translate.download.progress().expect("running"));
    assert!(progress.contains('%'), "{progress}");
    let (nodes, _) = draw(&mut s);
    assert!(has(&nodes, Role::Button, tr("download.stop")), "{nodes:?}");
    assert!(
        nodes.iter().any(|(_, n, _)| *n == progress),
        "{progress} in {nodes:?}"
    );
    // Closed, it goes on.
    run(&mut s, DownloadAction::Close);
    s.fetch.set(|f| f.hold = false);
    tick_until_done(&mut s);
    assert_eq!(std::fs::read(target(&s)).expect("model"), s.bytes);
    assert_eq!(
        s.state.status_notice.as_ref().map(|n| n.text.as_str()),
        Some(tr("download.done"))
    );
    assert!(matches!(
        s.state.translate.download.facts.installed,
        Installed::Present(_)
    ));
    s.log
        .wait("the model list again", |i| i.list_calls > lists_before);
    // Opened again: "Downloaded" — it was downloaded here.
    run(&mut s, DownloadAction::Show);
    assert_eq!(
        dialog_kind(&s.state.translate.download),
        DialogKind::Present
    );
    let (nodes, _) = draw(&mut s);
    assert!(has(&nodes, Role::Button, tr("download.open_folder")));
    assert!(
        nodes.iter().any(|(_, n, _)| n == tr("download.finished")),
        "{nodes:?}"
    );
    assert!(!nodes.iter().any(|(_, n, _)| n == tr("download.present")));
    // Closed and opened again: "Already downloaded".
    run(&mut s, DownloadAction::Close);
    run(&mut s, DownloadAction::Show);
    let (nodes, _) = draw(&mut s);
    assert!(
        nodes.iter().any(|(_, n, _)| n == tr("download.present")),
        "{nodes:?}"
    );
}

#[test]
fn stop_keeps_what_came_and_the_next_download_continues() {
    let mut s = setup("stop");
    s.fetch.set(|f| {
        f.hold = true;
        f.hold_after = 700_000;
    });
    run(&mut s, DownloadAction::Start);
    s.fetch.wait("the first bytes", |f| f.served >= 700_000);
    run(&mut s, DownloadAction::Show);
    run(&mut s, DownloadAction::Stop);
    // The thread still waits for the network: "Stopping…", and "Stop" is off.
    assert!(s.state.translate.download.stopping);
    let (nodes, _) = draw(&mut s);
    let stops: Vec<_> = nodes
        .iter()
        .filter(|(r, n, _)| *r == Role::Button && n == tr("download.stop"))
        .collect();
    assert!(
        !stops.is_empty() && stops.iter().all(|(_, _, off)| *off),
        "{nodes:?}"
    );
    assert!(
        nodes
            .iter()
            .any(|(_, n, _)| n.contains(tr("download.status.stopping"))),
        "{nodes:?}"
    );
    s.fetch.set(|f| f.hold = false);
    tick_until_done(&mut s);
    assert!(!s.state.translate.download.stopping);
    assert_eq!(
        s.state.status_notice.as_ref().map(|n| n.text.as_str()),
        Some(
            format!(
                "{} {}",
                tr("download.stopped"),
                tr("download.again_resumes")
            )
            .as_str()
        )
    );
    assert_eq!(
        s.state.translate.download.last_error,
        Some(DownloadError::Cancelled)
    );
    let kept = match s.state.translate.download.facts.installed {
        Installed::Partial { bytes } => bytes,
        ref other => panic!("{other:?}"),
    };
    assert!(kept >= 700_000);
    assert!(matches!(
        dialog_kind(&s.state.translate.download),
        DialogKind::Offer {
            resume: Some(_),
            can_start: true,
            ..
        }
    ));
    run(&mut s, DownloadAction::Start);
    tick_until_done(&mut s);
    assert_eq!(s.fetch.requests()[1].1, kept);
    assert_eq!(std::fs::read(target(&s)).expect("model"), s.bytes);
    assert_eq!(s.state.translate.download.last_error, None);
}

#[test]
fn a_model_already_there_is_told_and_not_downloaded() {
    let mut s = setup("there");
    let path = target(&s);
    std::fs::create_dir_all(path.parent().expect("dir")).expect("mkdir");
    std::fs::write(&path, &s.bytes).expect("write");
    run(&mut s, DownloadAction::Show);
    assert_eq!(
        dialog_kind(&s.state.translate.download),
        DialogKind::Present
    );
    let (nodes, _) = draw(&mut s);
    assert!(
        nodes.iter().any(|(_, n, _)| n == tr("download.present")),
        "{nodes:?}"
    );
    assert!(!has(&nodes, Role::Button, tr("download.agree")));
    // Started anyway (two windows raced): nothing is fetched.
    run(&mut s, DownloadAction::Start);
    tick_until_done(&mut s);
    assert!(s.fetch.requests().is_empty());
    assert_eq!(
        s.state.status_notice.as_ref().map(|n| n.text.as_str()),
        Some(tr("download.present"))
    );
    // Another file of the name is left alone, and the dialog says so.
    std::fs::write(&path, b"mine").expect("write");
    run(&mut s, DownloadAction::Show);
    assert_eq!(
        dialog_kind(&s.state.translate.download),
        DialogKind::Unverified(path.clone())
    );
}

#[test]
fn a_downloaded_model_is_loaded_again_when_translation_waited_for_it() {
    let mut s = setup("reload");
    s.state.config.translate = TranslateConfig {
        backend: TranslateBackendKind::Embedded,
        ..TranslateConfig::default()
    };
    s.log
        .set(|i| i.warm_error = Some(TranslateError::ModelMissing("m".into())));
    translate::start(&mut s.state, &s.ctx);
    dispatch(&mut s.state, Action::ToggleTranslateMode, &s.ctx);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !matches!(s.state.translate.readiness, Readiness::Failed(_)) {
        let state = &mut s.state;
        s.ctx
            .run_ui(egui::RawInput::default(), |ui| {
                translate::tick(state, ui.ctx())
            })
            .drop_without_applying_deltas();
        assert!(std::time::Instant::now() < deadline);
    }
    let generation = s.state.translate.generation;
    s.log.set(|i| i.warm_error = None);
    run(&mut s, DownloadAction::Start);
    tick_until_done(&mut s);
    assert!(s.state.translate.generation > generation, "rebuilt");
    assert_eq!(s.state.translate.readiness, Readiness::Loading);
    s.log.wait("the second warm-up", |i| i.warm_ups.len() == 2);
    assert_eq!(Prefs::default().translate_model, None);
}

#[test]
fn a_ready_model_is_left_alone_by_a_download() {
    let mut s = setup("ready");
    dispatch(&mut s.state, Action::ToggleTranslateMode, &s.ctx);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while s.state.translate.readiness != Readiness::Ready {
        let state = &mut s.state;
        s.ctx
            .run_ui(egui::RawInput::default(), |ui| {
                translate::tick(state, ui.ctx())
            })
            .drop_without_applying_deltas();
        assert!(std::time::Instant::now() < deadline);
    }
    let generation = s.state.translate.generation;
    run(&mut s, DownloadAction::Start);
    tick_until_done(&mut s);
    assert_eq!(s.state.translate.generation, generation);
    assert_eq!(s.state.translate.readiness, Readiness::Ready);
}

#[test]
fn the_popup_offers_the_download_when_the_local_model_is_missing() {
    use crate::overlays::translate_popup::{PartState, offers_download};
    let hint = |backend| translate::FailureHint {
        backend,
        endpoint: "/m".into(),
        model: "m".into(),
        fallback_model: "f.gguf".into(),
        models_dir: "/m".into(),
    };
    let missing = PartState::Failed(TranslateError::ModelMissing("m".into()));
    assert_eq!(
        offers_download(&missing, &hint(TranslateBackendKind::Embedded)),
        offered()
    );
    assert!(!offers_download(
        &missing,
        &hint(TranslateBackendKind::Ollama)
    ));
    let fallback = PartState::Failed(TranslateError::Fallback {
        server: Box::new(TranslateError::Unreachable("x".into())),
        local: Box::new(TranslateError::ModelMissing("f.gguf".into())),
    });
    assert_eq!(
        offers_download(&fallback, &hint(TranslateBackendKind::Ollama)),
        offered()
    );
    let unreachable = PartState::Failed(TranslateError::Unreachable("x".into()));
    assert!(!offers_download(
        &unreachable,
        &hint(TranslateBackendKind::Ollama)
    ));
    assert!(!offers_download(
        &PartState::Running,
        &hint(TranslateBackendKind::Embedded)
    ));
}
