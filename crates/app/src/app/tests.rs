#[test]
fn the_file_filter_offers_every_document_kind() {
    use refdesk_core::DocKind;
    use std::ffi::OsStr;
    for ext in super::DOCUMENT_EXTENSIONS {
        let name = format!("a.{ext}");
        assert!(DocKind::from_name(OsStr::new(&name)).is_some(), "{ext}");
    }
    for (name, kind) in [
        ("a.pdf", DocKind::Pdf),
        ("a.md", DocKind::Markdown),
        ("a.markdown", DocKind::Markdown),
    ] {
        assert_eq!(DocKind::from_name(OsStr::new(name)), Some(kind));
        let ext = name.split('.').next_back().unwrap_or_default();
        assert!(super::DOCUMENT_EXTENSIONS.contains(&ext));
        let upper = ext.to_ascii_uppercase();
        assert!(super::DOCUMENT_EXTENSIONS.contains(&upper.as_str()));
    }
    assert!(
        crate::i18n::TABLE
            .iter()
            .any(|(k, ko, en)| *k == "dialog.filter"
                && ko.contains("Markdown")
                && en.contains("Markdown"))
    );
}

use super::*;
use std::sync::mpsc;

use crate::action::scroll_tests::ScratchDir;
use crate::persist::fake::FakeDisk;
use crate::views::test_support::{Repaints, TIMEOUT, watch_repaints};

/// Draws every widget of every window for a few frames without a window; nothing may panic
/// and the widgets must not change the structure themselves.
#[test]
fn widgets_draw_for_start_page_and_pdf_tabs() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    for step in 0..2 {
        for _ in 0..3 {
            let mut queue = Vec::new();
            ctx.run_ui(egui::RawInput::default(), |ui| {
                windows::show_all(ui, &mut state, &mut queue);
            })
            .drop_without_applying_deltas();
            assert!(queue.is_empty(), "nothing was clicked");
        }
        if step == 0 {
            crate::action::dispatch(
                &mut state,
                Action::OpenFiles(vec![OpenTarget::parse(test_path!("/missing.pdf"))]),
                &ctx,
            );
            crate::action::dispatch(&mut state, Action::NewWindow, &ctx);
        }
    }
    assert_eq!(state.windows.len(), 2);
    assert!(
        state
            .main_window()
            .dock
            .tabs()
            .iter()
            .any(|t| state.tabs.pdf(*t).is_some())
    );
}

/// A start-up whose session shows `/refdesk-test/restored.pdf`.
fn startup_with_one_tab() -> Startup {
    let path = PathBuf::from(test_path!("/restored.pdf"));
    let mut startup = Startup::empty();
    startup.session.tabs.insert(
        "t0".into(),
        refdesk_core::SessionTab::Pdf {
            path: path.clone(),
            view: refdesk_core::ViewState::new(path),
            preview: false,
        },
    );
    startup.session.windows.push(refdesk_core::SessionWindow {
        main: true,
        layout: refdesk_core::LayoutNode::Tabs {
            tabs: vec!["t0".into()],
            active: 0,
        },
        ..Default::default()
    });
    startup
}

fn open_request(paths: &[&str]) -> IpcRequest {
    IpcRequest::Open {
        targets: paths.iter().map(|p| target(p, None)).collect(),
        find: None,
    }
}

fn pdf_paths(state: &AppState) -> Vec<PathBuf> {
    state
        .windows
        .iter()
        .flat_map(|w| w.dock.tabs())
        .filter_map(|t| state.tabs.pdf(t))
        .filter_map(|p| state.docs.get(p.doc))
        .map(|d| d.path().to_path_buf())
        .collect()
}

#[test]
fn command_line_files_are_added_after_the_restored_session() {
    let ctx = egui::Context::default();
    let (mut state, _saver) = initial_state(
        startup_with_one_tab(),
        open_request(&[test_path!("/new.pdf")]),
        &ctx,
    );
    assert_eq!(pdf_paths(&state).len(), 1, "restored before the files");
    dispatch_queued(&mut state, &ctx);
    assert_eq!(
        pdf_paths(&state),
        vec![
            PathBuf::from(test_path!("/restored.pdf")),
            PathBuf::from(test_path!("/new.pdf"))
        ]
    );
    let focused = state.focused_pdf().expect("focus").1.doc;
    assert_eq!(
        state.docs.get(focused).expect("doc").path(),
        std::path::Path::new(test_path!("/new.pdf"))
    );
}

#[test]
fn a_command_line_file_already_in_the_session_only_gets_the_focus() {
    let ctx = egui::Context::default();
    let mut startup = startup_with_one_tab();
    startup.session.tabs.insert(
        "t1".into(),
        refdesk_core::SessionTab::Pdf {
            path: PathBuf::from(test_path!("/other.pdf")),
            view: refdesk_core::ViewState::new(PathBuf::from(test_path!("/other.pdf"))),
            preview: false,
        },
    );
    if let refdesk_core::LayoutNode::Tabs { tabs, .. } = &mut startup.session.windows[0].layout {
        tabs.push("t1".into());
    }
    let (mut state, _saver) =
        initial_state(startup, open_request(&[test_path!("/other.pdf")]), &ctx);
    let restored = pdf_paths(&state);
    let focused_before = state.focus;
    dispatch_queued(&mut state, &ctx);
    assert_eq!(pdf_paths(&state), restored, "no new tab");
    assert_ne!(state.focus, focused_before);
    let focused = state.focused_pdf().expect("focus").1.doc;
    assert_eq!(
        state.docs.get(focused).expect("doc").path(),
        std::path::Path::new(test_path!("/other.pdf"))
    );
}

#[test]
fn no_restore_starts_with_only_the_command_line_files() {
    let ctx = egui::Context::default();
    let mut startup = startup_with_one_tab();
    startup.restore = false;
    let (mut state, _saver) = initial_state(startup, open_request(&[test_path!("/new.pdf")]), &ctx);
    dispatch_queued(&mut state, &ctx);
    assert_eq!(
        pdf_paths(&state),
        vec![PathBuf::from(test_path!("/new.pdf"))]
    );
}

/// A dialog of the tests: open until the sender gives the answer, or is dropped (then its
/// thread ends without one).
fn dialog<T: Send + 'static>(ctx: &egui::Context) -> (mpsc::Sender<T>, Option<Background<T>>) {
    let (answer, wait) = mpsc::channel();
    let task = Background::spawn("test-dialog", ctx, move || {
        wait.recv().expect("an answer (a panic on purpose)")
    });
    (answer, Some(task))
}

/// Runs a frame per repaint request until `poll` finds the dialog closed.
fn until_closed<T>(
    ctx: &egui::Context,
    repaints: &Repaints,
    dialog: &mut Option<T>,
    mut poll: impl FnMut(&mut Option<T>),
) {
    repaints.wait_until("the end of the dialog", || {
        ctx.run_ui(egui::RawInput::default(), |_| {})
            .drop_without_applying_deltas();
        poll(dialog);
        dialog.is_none()
    });
}

#[test]
fn a_finished_dialog_becomes_an_open_files_action() {
    let ctx = egui::Context::default();
    let repaints = watch_repaints(&ctx);
    let (answer, mut open) = dialog(&ctx);
    let mut actions = Vec::new();

    // Nothing yet: still waiting, nothing queued.
    poll_file_dialog(&mut open, &mut actions);
    assert!(open.is_some() && actions.is_empty());

    answer
        .send(vec![PathBuf::from(test_path!("/a.pdf"))])
        .expect("the dialog is open");
    until_closed(&ctx, &repaints, &mut open, |d| {
        poll_file_dialog(d, &mut actions);
    });
    assert_eq!(
        actions,
        vec![Action::OpenFiles(vec![OpenTarget {
            path: PathBuf::from(test_path!("/a.pdf")),
            page: None
        }])]
    );
}

#[test]
fn a_cancelled_dialog_queues_nothing() {
    let ctx = egui::Context::default();
    let repaints = watch_repaints(&ctx);
    let (answer, mut open) = dialog(&ctx);
    let mut actions = Vec::new();
    answer.send(Vec::new()).expect("the dialog is open");
    until_closed(&ctx, &repaints, &mut open, |d| {
        poll_file_dialog(d, &mut actions);
    });
    assert!(actions.is_empty());
}

#[test]
fn a_dead_dialog_thread_clears_the_dialog() {
    let ctx = egui::Context::default();
    let repaints = watch_repaints(&ctx);
    let (answer, mut open) = dialog::<Vec<PathBuf>>(&ctx);
    drop(answer);
    let mut actions = Vec::new();
    until_closed(&ctx, &repaints, &mut open, |d| {
        poll_file_dialog(d, &mut actions);
    });
    assert!(actions.is_empty());
}

fn line_speed(ctx: &egui::Context) -> f32 {
    ctx.options(|o| o.input_options.line_scroll_speed)
}

fn startup_at(dir: &crate::action::scroll_tests::ScratchDir) -> Startup {
    let mut startup = Startup::empty();
    startup.paths = Some(dir.paths());
    startup
}

#[test]
fn the_scroll_speed_starts_at_the_default_and_follows_the_config_file() {
    let ctx = egui::Context::default();
    let (state, _saver) = initial_state(Startup::empty(), open_request(&[]), &ctx);
    assert_eq!(state.scroll_speed(), 2.5);
    assert_eq!(line_speed(&ctx), 100.0);

    let ctx = egui::Context::default();
    let mut startup = Startup::empty();
    startup.config.scroll_speed = 4.0;
    let (state, _saver) = initial_state(startup, open_request(&[]), &ctx);
    assert_eq!(state.scroll_speed(), 4.0);
    assert_eq!(line_speed(&ctx), 160.0);
}

#[test]
fn a_changed_scroll_speed_is_there_again_after_a_restart() {
    let dir = crate::action::scroll_tests::ScratchDir::new("restart");
    let ctx = egui::Context::default();
    let (mut state, _saver) = initial_state(startup_at(&dir), open_request(&[]), &ctx);
    crate::action::dispatch(&mut state, Action::SetScrollSpeed(Some(3.0)), &ctx);
    drop(state);

    // A new process: a new egui context and a new state over the same files.
    let ctx = egui::Context::default();
    assert_eq!(line_speed(&ctx), 40.0, "egui starts with its own default");
    let (state, _saver) = initial_state(startup_at(&dir), open_request(&[]), &ctx);
    assert_eq!(state.scroll_speed(), 3.0);
    assert_eq!(line_speed(&ctx), 120.0);
}

#[test]
fn a_changed_theme_and_page_colours_are_there_again_after_a_restart() {
    let dir = crate::action::scroll_tests::ScratchDir::new("restart-theme");
    let ctx = egui::Context::default();
    let (mut state, _saver) = initial_state(startup_at(&dir), open_request(&[]), &ctx);
    crate::action::dispatch(&mut state, Action::SetTheme(Theme::Light), &ctx);
    let pref = refdesk_core::PageColorsPref::Dark;
    crate::action::dispatch(&mut state, Action::SetPageColors(pref), &ctx);
    drop(state);

    let ctx = egui::Context::default();
    let mut startup = startup_at(&dir);
    startup.config.theme = Theme::Dark;
    let (mut state, _saver) = initial_state(startup, open_request(&[]), &ctx);
    assert_eq!(
        theme::theme(&state),
        Theme::Light,
        "prefs.json wins over config.toml"
    );
    assert_eq!(
        ctx.options(|o| o.theme_preference),
        egui::ThemePreference::Light
    );
    assert_eq!(theme::page_colors_pref(&state), pref);
    theme::sync_page_colors(&mut state, &ctx);
    assert_eq!(state.textures.page_colors(), refdesk_core::PageColors::Dark);
}

#[test]
fn a_damaged_prefs_file_starts_with_the_config_speed_and_keeps_a_bad_copy() {
    let dir = crate::action::scroll_tests::ScratchDir::new("damaged");
    let prefs_file = dir.paths().prefs_file();
    std::fs::create_dir_all(prefs_file.parent().expect("parent")).expect("mkdir");
    std::fs::write(&prefs_file, b"{ not json").expect("write");
    let ctx = egui::Context::default();
    let (state, _saver) = initial_state(startup_at(&dir), open_request(&[]), &ctx);
    assert_eq!(state.scroll_speed(), 2.5);
    assert!(refdesk_core::store::bad_path(&prefs_file).exists());
}

fn target(path: &str, page: Option<u32>) -> OpenTarget {
    OpenTarget {
        path: PathBuf::from(path),
        page,
    }
}

#[test]
fn an_open_request_becomes_open_files() {
    let targets = vec![
        target(test_path!("/a.pdf"), Some(4)),
        target("/b.pdf", None),
    ];
    assert_eq!(
        actions_for_request(IpcRequest::Open {
            targets: targets.clone(),
            find: None,
        }),
        vec![Action::OpenFiles(targets)]
    );
}

/// A fresh folder under the temporary directory with an empty `inside.pdf`.
fn temp_folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("refdesk-wp71-app-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    std::fs::write(dir.join("inside.pdf"), b"").expect("write file");
    dir
}

#[test]
fn a_folder_in_an_open_request_opens_as_the_workspace_before_the_files() {
    let dir = temp_folder("request");
    let file = dir.join("inside.pdf");
    let request = IpcRequest::Open {
        targets: vec![
            OpenTarget {
                path: file.clone(),
                page: Some(2),
            },
            OpenTarget {
                path: dir.clone(),
                page: None,
            },
        ],
        find: None,
    };
    assert_eq!(
        actions_for_request(request),
        vec![
            Action::OpenFolder(dir.clone()),
            Action::OpenFiles(vec![OpenTarget {
                path: file,
                page: Some(2)
            }])
        ]
    );
    // A folder alone.
    assert_eq!(
        actions_for_request(IpcRequest::Open {
            targets: vec![OpenTarget {
                path: dir.clone(),
                page: None
            }],
            find: None,
        }),
        vec![Action::OpenFolder(dir.clone())]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_folder_sent_by_another_instance_opens_as_the_workspace() {
    let dir = temp_folder("remote");
    let (tx, rx) = mpsc::channel();
    let mut actions = Vec::new();
    tx.send(IpcRequest::Open {
        targets: vec![OpenTarget {
            path: dir.clone(),
            page: None,
        }],
        find: None,
    })
    .expect("receiver alive");
    assert!(poll_remote_requests(&rx, &mut actions));
    assert_eq!(actions, vec![Action::OpenFolder(dir.clone())]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_folder_on_the_command_line_is_open_after_start() {
    let dir = temp_folder("cli");
    let ctx = egui::Context::default();
    let (mut state, _saver) = initial_state(
        Startup::empty(),
        IpcRequest::Open {
            targets: vec![OpenTarget {
                path: dir.clone(),
                page: None,
            }],
            find: None,
        },
        &ctx,
    );
    dispatch_queued(&mut state, &ctx);
    let ws = state
        .workspace
        .as_ref()
        .expect("the folder is the workspace");
    assert_eq!(ws.root, crate::state::normalize_path(&dir));
    assert!(state.main_window().toc_open && state.main_window().explorer_open);
    drop(state);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_finished_folder_dialog_becomes_an_open_folder_action() {
    let ctx = egui::Context::default();
    let repaints = watch_repaints(&ctx);
    let (answer, mut open) = dialog(&ctx);
    let mut actions = Vec::new();
    poll_folder_dialog(&mut open, &mut actions);
    assert!(open.is_some() && actions.is_empty());
    answer
        .send(Some(PathBuf::from(test_path!("/folder"))))
        .expect("the dialog is open");
    until_closed(&ctx, &repaints, &mut open, |d| {
        poll_folder_dialog(d, &mut actions);
    });
    assert_eq!(
        actions,
        vec![Action::OpenFolder(PathBuf::from(test_path!("/folder")))]
    );
    // Cancelled, and a dead thread.
    let (answer, mut open) = dialog(&ctx);
    answer.send(None).expect("the dialog is open");
    until_closed(&ctx, &repaints, &mut open, |d| {
        poll_folder_dialog(d, &mut actions);
    });
    assert_eq!(actions.len(), 1);
    let (answer, mut open) = dialog::<Option<PathBuf>>(&ctx);
    drop(answer);
    until_closed(&ctx, &repaints, &mut open, |d| {
        poll_folder_dialog(d, &mut actions);
    });
    assert_eq!(actions.len(), 1);
}

#[test]
fn an_empty_open_request_queues_nothing() {
    assert!(
        actions_for_request(IpcRequest::Open {
            targets: vec![],
            find: None
        })
        .is_empty()
    );
}

#[test]
fn a_find_text_is_searched_after_the_files_and_folders_open() {
    let dir = temp_folder("find");
    let file = OpenTarget {
        path: dir.join("inside.pdf"),
        page: None,
    };
    let folder = OpenTarget {
        path: dir.clone(),
        page: None,
    };
    let request = IpcRequest::Open {
        targets: vec![file.clone(), folder],
        find: Some("hello".into()),
    };
    assert_eq!(
        actions_for_request(request),
        vec![
            Action::OpenFolder(dir.clone()),
            Action::OpenFiles(vec![file]),
            Action::GlobalSearchFor("hello".into()),
        ]
    );
    // Alone it searches what is open; an empty text searches nothing.
    assert_eq!(
        actions_for_request(IpcRequest::Open {
            targets: vec![],
            find: Some("hello".into()),
        }),
        vec![Action::GlobalSearchFor("hello".into())]
    );
    assert!(
        actions_for_request(IpcRequest::Open {
            targets: vec![],
            find: Some(" ".into()),
        })
        .is_empty()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_find_text_from_another_instance_shows_the_search_view_and_searches() {
    let ctx = egui::Context::default();
    let (tx, rx) = mpsc::channel();
    let (mut state, _saver) = initial_state(
        Startup::empty(),
        IpcRequest::Open {
            targets: vec![],
            find: None,
        },
        &ctx,
    );
    tx.send(IpcRequest::Open {
        targets: vec![],
        find: Some("needle".into()),
    })
    .expect("receiver alive");
    assert!(poll_remote_requests(&rx, &mut state.actions));
    dispatch_queued(&mut state, &ctx);
    assert_eq!(state.global_search.query.text, "needle");
    assert!(state.main_window().toc_open);
    assert_eq!(
        state.main_window().sidebar_view,
        crate::panels::sidebar::SidebarView::Search
    );
}

#[test]
fn a_diff_request_becomes_start_diff() {
    assert_eq!(
        actions_for_request(IpcRequest::Diff {
            left: PathBuf::from("/old.pdf"),
            right: PathBuf::from("/new.pdf"),
        }),
        vec![Action::StartDiff {
            left: PathBuf::from("/old.pdf"),
            right: PathBuf::from("/new.pdf"),
        }]
    );
}

#[test]
fn an_install_model_request_from_another_instance_opens_the_download_dialog() {
    assert_eq!(
        actions_for_request(IpcRequest::InstallModel),
        vec![Action::ModelDownload(DownloadAction::Show)]
    );
    // Over a real socket, as `refdesk --install-model` sends it to the running instance.
    let dir = temp_folder("install-model");
    #[cfg(unix)]
    let socket = dir.join("r.sock");
    #[cfg(windows)]
    let socket = PathBuf::from(format!(
        r"\\.\pipe\refdesk-test-app-{}-install-model",
        std::process::id()
    ));
    let (tx, rx) = mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    let _listener = refdesk_core::ipc::listen(&socket, move |request| {
        let _ = tx.lock().expect("lock").send(request);
    })
    .expect("listen");
    assert!(refdesk_core::ipc::send(&socket, &IpcRequest::InstallModel).expect("send"));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    state.paths = Some(refdesk_core::Paths::under(&dir));
    loop {
        if poll_remote_requests(&rx, &mut state.actions) {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "no request came");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    dispatch_queued(&mut state, &ctx);
    assert!(state.translate.download.open);
    assert_eq!(
        state.translate.download.facts.dir,
        Some(refdesk_core::Paths::under(&dir).models_dir())
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn remote_requests_are_drained_in_order_and_report_that_the_window_is_wanted() {
    let (tx, rx) = mpsc::channel();
    let mut actions = Vec::new();

    // Nothing sent: nothing happens and the window is left alone.
    assert!(!poll_remote_requests(&rx, &mut actions));
    assert!(actions.is_empty());

    tx.send(IpcRequest::Open {
        targets: vec![target("/a.pdf", None)],
        find: None,
    })
    .expect("receiver alive");
    tx.send(IpcRequest::Diff {
        left: PathBuf::from("/b.pdf"),
        right: PathBuf::from("/c.pdf"),
    })
    .expect("receiver alive");
    assert!(poll_remote_requests(&rx, &mut actions));
    assert_eq!(
        actions,
        vec![
            Action::OpenFiles(vec![target("/a.pdf", None)]),
            Action::StartDiff {
                left: PathBuf::from("/b.pdf"),
                right: PathBuf::from("/c.pdf"),
            },
        ]
    );
    assert!(
        !poll_remote_requests(&rx, &mut actions),
        "channel was emptied"
    );

    // An empty open request queues nothing but still asks for the window.
    let mut actions = Vec::new();
    tx.send(IpcRequest::Open {
        targets: vec![],
        find: None,
    })
    .expect("receiver alive");
    assert!(poll_remote_requests(&rx, &mut actions));
    assert!(actions.is_empty());
}

#[test]
fn a_closed_remote_channel_is_not_a_request() {
    let (tx, rx) = mpsc::channel::<IpcRequest>();
    drop(tx);
    let mut actions = Vec::new();
    assert!(!poll_remote_requests(&rx, &mut actions));
    assert!(actions.is_empty());
}

#[test]
fn bringing_the_window_to_the_front_sends_focus_and_attention_commands() {
    let ctx = egui::Context::default();
    let output = ctx.run_ui(egui::RawInput::default(), |_ui| bring_to_front(&ctx));
    let commands: Vec<_> = output
        .viewport_output
        .values()
        .flat_map(|v| v.commands.iter().cloned())
        .collect();
    output.drop_without_applying_deltas();
    assert!(commands.contains(&egui::ViewportCommand::Focus));
    assert!(commands.iter().any(|c| matches!(
        c,
        egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational)
    )));
}

// --- saving, through the whole app -------------------------------------------------------

/// The app without a window. All three stores with a delayed save write to one [`FakeDisk`].
struct AppRig {
    ctx: egui::Context,
    repaints: Repaints,
    app: RefdeskApp,
    disk: std::sync::Arc<FakeDisk>,
    time: f64,
}

impl AppRig {
    fn new(dir: &ScratchDir) -> AppRig {
        let ctx = egui::Context::default();
        let repaints = watch_repaints(&ctx);
        let (state, saver) = initial_state(startup_at(dir), open_request(&[]), &ctx);
        let (_remote, requests) = mpsc::channel();
        let disk = FakeDisk::new();
        let mut app = RefdeskApp {
            state,
            dialog: None,
            folder_dialog: None,
            remote: requests,
            _listener: None,
            saver,
        };
        app.saver.save.set_write(disk.write_fn());
        app.state.marks.saver.set_write(disk.write_fn());
        app.state.translate.saver.set_write(disk.write_fn());
        let mut rig = AppRig {
            ctx,
            repaints,
            app,
            disk,
            time: 1.0,
        };
        rig.until("the translation cache read", |app| {
            app.state.translate.cache_loaded()
        });
        rig
    }

    /// One frame of the app, `later` seconds after the last.
    fn frame(&mut self, later: f64) {
        self.time += later;
        let input = egui::RawInput {
            time: Some(self.time),
            ..Default::default()
        };
        let mut frame = eframe::Frame::_new_kittest();
        self.ctx
            .run_ui(input, |ui| {
                let ctx = ui.ctx().clone();
                eframe::App::logic(&mut self.app, &ctx, &mut frame);
                eframe::App::ui(&mut self.app, ui, &mut frame);
            })
            .drop_without_applying_deltas();
    }

    /// Runs frames, one per repaint request, until `check` holds. The clock stands still.
    fn until(&mut self, what: &str, check: impl Fn(&RefdeskApp) -> bool) {
        let deadline = std::time::Instant::now() + TIMEOUT;
        loop {
            self.frame(0.0);
            if check(&self.app) {
                return;
            }
            self.repaints.wait_one(what, deadline);
        }
    }

    fn until_written(&mut self) {
        self.until("the writes", |app| {
            !app.saver.save.is_writing()
                && !app.state.marks.saver.is_writing()
                && !app.state.translate.saver.is_writing()
        });
    }

    /// Changes something in each store: a window, a bookmark, a translation.
    fn change_everything(&mut self) {
        self.app.state.actions.push(Action::NewWindow);
        let marks = &mut self.app.state.marks;
        marks
            .store
            .doc_mut(std::path::Path::new(test_path!("/a.pdf")), None, 0)
            .add_bookmark("here", refdesk_core::Location::new(0, 0.0, 0.0), 0);
        marks.version += 1;
        self.app.state.translate.cache.lock().unwrap().insert(
            "m",
            &refdesk_core::TranslateRequest::passage("a"),
            "A".into(),
        );
    }
}

#[test]
fn what_could_not_be_written_is_written_when_the_app_ends() {
    let dir = ScratchDir::new("exit-after-failures");
    let mut rig = AppRig::new(&dir);
    rig.disk.fail(u32::MAX);
    rig.change_everything();
    rig.frame(0.0);
    rig.frame(0.0);
    rig.frame(6.0);
    rig.until_written();
    let paths = dir.paths();
    let files = [
        paths.session_file(),
        paths.documents_file(),
        paths.annotations_file(),
        paths.translations_file(),
    ];
    for file in &files {
        assert!(!file.exists(), "{}", file.display());
        assert!(
            rig.disk.begun().iter().any(|(f, _)| f == file),
            "a write of {} was tried",
            file.display()
        );
    }

    rig.disk.fail(0);
    eframe::App::on_exit(&mut rig.app);
    let session = refdesk_core::Session::load(&files[0]);
    assert_eq!(session, session::to_session(&rig.app.state));
    assert_eq!(session.windows.len(), 2);
    assert!(files[1].exists());
    let marks = refdesk_core::Annotations::load(&files[2]);
    assert_eq!(marks.docs().len(), 1);
    assert_eq!(refdesk_core::TranslationCache::load(&files[3]).len(), 1);
}

#[test]
fn frames_go_on_while_the_disk_does_not_answer() {
    let dir = ScratchDir::new("held-session");
    let mut rig = AppRig::new(&dir);
    rig.disk.hold();
    rig.change_everything();
    rig.frame(0.0);
    rig.frame(0.0);
    rig.frame(6.0);
    assert!(rig.app.saver.save.is_writing());
    // A write on the UI thread would stop here until the fake disk gives up.
    for n in 0..5 {
        rig.app.state.actions.push(Action::NewWindow);
        rig.frame(3.0);
        assert_eq!(rig.app.state.windows.len(), 3 + n, "actions are applied");
    }
    let session_file = dir.paths().session_file();
    assert!(!session_file.exists());
    assert_eq!(rig.app.saver.save.writes, 1);

    rig.disk.release();
    rig.until_written();
    assert_eq!(
        refdesk_core::Session::load(&session_file).windows.len(),
        2,
        "as it was when the write began"
    );
    rig.frame(2.0);
    rig.until_written();
    assert_eq!(
        refdesk_core::Session::load(&session_file).windows.len(),
        7,
        "what changed meanwhile"
    );
    for thread in rig.disk.threads() {
        let name = thread.unwrap_or_default();
        assert!(
            name.starts_with("refdesk-") && name.ends_with("-save"),
            "{name}"
        );
    }
}
