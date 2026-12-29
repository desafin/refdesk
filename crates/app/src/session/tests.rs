use super::*;
use crate::action::{Action, OpenHow, OpenTarget, dispatch};
use crate::views::test_support::{Repaints, watch_repaints};
use crate::windows::dock::SplitDir;
use refdesk_core::testutil::PdfBuilder;
use refdesk_core::{DefaultZoom, Location, ZoomMode};
use std::sync::atomic::{AtomicU32, Ordering};

/// A directory under the system temp directory, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "refdesk-wp41-{}-{}-{name}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create temp dir");
        TempDir(normalize_path(&path))
    }

    fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const NOW: i64 = 1_800_000_000;

fn pdf_bytes(pages: usize, label: &str) -> Vec<u8> {
    let mut builder = PdfBuilder::new();
    for i in 0..pages {
        let text = format!("{label} page {}", i + 1);
        builder = builder.page(200.0, 200.0, move |p| {
            p.text(20.0, 40.0, 12.0, &text);
        });
    }
    builder.build()
}

fn write_pdf(path: &Path, pages: usize, label: &str) {
    std::fs::write(path, pdf_bytes(pages, label)).expect("write pdf");
}

fn new_state() -> AppState {
    let mut state = AppState::new();
    state.memory.set_clock(Arc::new(|| NOW));
    state
}

fn open(state: &mut AppState, ctx: &egui::Context, path: &Path) -> TabId {
    dispatch(
        state,
        Action::OpenFiles(vec![OpenTarget {
            path: path.to_path_buf(),
            page: None,
        }]),
        ctx,
    );
    state.focus.expect("the opened tab has the focus")
}

fn pdf(state: &AppState, tab: TabId) -> &PdfTab {
    state.tabs.pdf(tab).expect("a pdf tab")
}

fn view_mut(state: &mut AppState, tab: TabId) -> &mut ViewState {
    match state.tabs.get_mut(tab) {
        Some(Tab::Pdf(p)) => &mut p.view,
        _ => panic!("not a pdf tab"),
    }
}

fn doc_of(state: &AppState, tab: TabId) -> DocumentHandle {
    state
        .docs
        .get(pdf(state, tab).doc)
        .expect("document")
        .clone()
}

/// Waits for `check` like `Repaints::wait_until`, running an empty frame before each check:
/// egui calls the repaint callback only for the first request after a frame, so without
/// frames a second worker's request would never arrive.
fn wait(ctx: &egui::Context, repaints: &Repaints, what: &str, mut check: impl FnMut() -> bool) {
    repaints.wait_until(what, || {
        ctx.run_ui(egui::RawInput::default(), |_| {})
            .drop_without_applying_deltas();
        check()
    });
}

fn wait_for_fingerprint(
    ctx: &egui::Context,
    state: &mut AppState,
    repaints: &Repaints,
    path: &Path,
) {
    wait(ctx, repaints, "the fingerprint", || {
        poll_fingerprints(state, ctx);
        state.memory.fingerprint_of(path).is_some()
    });
}

fn frame(ctx: &egui::Context, state: &mut AppState) -> Vec<Action> {
    let mut queue = Vec::new();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1000.0, 700.0),
        )),
        ..Default::default()
    };
    ctx.run_ui(input, |ui| {
        crate::windows::show_window(ui, state, 0, &mut queue)
    })
    .drop_without_applying_deltas();
    queue
}

// --- saving ------------------------------------------------------------------------------

/// Waits for the write in progress, with one look per repaint request, at time `now`.
fn wait_for_write(
    ctx: &egui::Context,
    repaints: &Repaints,
    saver: &mut Saver,
    state: &mut AppState,
    now: f64,
) {
    wait(ctx, repaints, "the save", || {
        saver.tick(state, ctx, now);
        !saver.save.is_writing()
    });
}

#[test]
fn the_saver_writes_after_the_delay_and_on_exit_and_the_files_read_back_equal() {
    let dir = TempDir::new("saver");
    let paths = Paths::under(&dir.0);
    let ctx = egui::Context::default();
    let repaints = watch_repaints(&ctx);
    let mut state = new_state();
    state.paths = Some(paths.clone());
    let mut saver = Saver::new(Some(to_session(&state)));

    assert_eq!(
        saver.tick(&mut state, &ctx, 0.0),
        SaveStep::Idle,
        "nothing changed"
    );
    assert!(!paths.session_file().exists());

    let file = dir.join("a.pdf");
    write_pdf(&file, 3, "a");
    let tab = open(&mut state, &ctx, &file);
    assert_eq!(
        saver.tick(&mut state, &ctx, 10.0),
        SaveStep::Wait(SAVE_DELAY)
    );
    assert_eq!(
        saver.tick(&mut state, &ctx, 11.0),
        SaveStep::Wait(Duration::from_secs(1))
    );
    view_mut(&mut state, tab).zoom = ZoomMode::Custom(1.5);
    assert_eq!(
        saver.tick(&mut state, &ctx, 11.5),
        SaveStep::Wait(SAVE_DELAY)
    );
    assert!(matches!(
        saver.tick(&mut state, &ctx, 13.4),
        SaveStep::Wait(_)
    ));
    assert!(!paths.session_file().exists(), "not before two seconds");
    assert_eq!(saver.tick(&mut state, &ctx, 13.5), SaveStep::Write);
    wait_for_write(&ctx, &repaints, &mut saver, &mut state, 13.6);
    assert!(paths.session_file().exists());
    assert!(paths.documents_file().exists());
    assert_eq!(Session::load(&paths.session_file()), to_session(&state));
    let db = DocStateDb::load(&paths.documents_file());
    let rec = db.lookup(&file, None).expect("a record");
    assert_eq!(rec.view.zoom, ZoomMode::Custom(1.5));
    assert_eq!(rec.last_opened, NOW);

    // Unchanged: nothing is written again.
    std::fs::remove_file(paths.session_file()).expect("remove");
    assert_eq!(saver.tick(&mut state, &ctx, 20.0), SaveStep::Idle);
    assert_eq!(saver.tick(&mut state, &ctx, 30.0), SaveStep::Idle);
    assert!(!paths.session_file().exists());

    // A finished fingerprint is a change to save (the record gets it).
    wait_for_fingerprint(&ctx, &mut state, &repaints, &file);
    assert!(matches!(
        saver.tick(&mut state, &ctx, 40.0),
        SaveStep::Wait(_)
    ));

    // On exit the change is written at once.
    view_mut(&mut state, tab).anchor = Location::new(2, 0.0, 10.0);
    assert!(saver.save_now(&mut state));
    let db = DocStateDb::load(&paths.documents_file());
    let rec = db.lookup(&file, None).expect("a record");
    assert_eq!(
        rec.fingerprint.as_deref(),
        state.memory.fingerprint_of(&file)
    );
    assert!(rec.fingerprint.is_some() && rec.size > 0);
    let saved = Session::load(&paths.session_file());
    assert_eq!(saved, to_session(&state));
    let SessionTab::Pdf { view, .. } = saved.tabs.values().next().expect("one tab") else {
        panic!("a pdf tab");
    };
    assert_eq!(view.anchor, Location::new(2, 0.0, 10.0));
    if std::env::var_os("REFDESK_PRINT_EXAMPLE").is_some() {
        for f in [paths.session_file(), paths.documents_file()] {
            println!(
                "--- {}\n{}",
                f.display(),
                std::fs::read_to_string(&f).unwrap_or_default()
            );
        }
    }
}

#[test]
fn where_a_document_is_read_is_written_at_exit_and_only_when_it_changed() {
    let dir = TempDir::new("exit");
    let paths = Paths::under(&dir.0);
    let ctx = egui::Context::default();
    let mut state = new_state();
    state.paths = Some(paths.clone());
    let mut saver = Saver::new(None);
    let file = dir.join("a.pdf");
    write_pdf(&file, 1, "a");
    open(&mut state, &ctx, &file);
    assert!(saver.save_now(&mut state));
    assert!(paths.session_file().exists() && paths.documents_file().exists());

    // Nothing changed since: the files are left alone.
    std::fs::remove_file(paths.session_file()).expect("remove");
    std::fs::remove_file(paths.documents_file()).expect("remove");
    assert!(saver.save_now(&mut state));
    assert!(!paths.session_file().exists() && !paths.documents_file().exists());

    // A change of the records alone is a change.
    record_folder(&mut state, &dir.0);
    assert!(saver.save_now(&mut state));
    let db = DocStateDb::load(&paths.documents_file());
    assert_eq!(db.recent_folders(9).len(), 1);
}

#[test]
fn nothing_is_saved_without_paths() {
    let ctx = egui::Context::default();
    let mut state = new_state();
    let mut saver = Saver::new(None);
    assert_eq!(saver.tick(&mut state, &ctx, 0.0), SaveStep::Idle);
    assert_eq!(saver.tick(&mut state, &ctx, 9.0), SaveStep::Idle);
    assert!(!saver.save_now(&mut state));
}

#[test]
fn a_damaged_session_file_starts_empty_and_leaves_a_bad_copy() {
    let dir = TempDir::new("damaged");
    let paths = Paths::under(&dir.0);
    std::fs::create_dir_all(&paths.state_dir).expect("mkdir");
    std::fs::write(paths.session_file(), b"{ this is not json").expect("write");
    let ctx = egui::Context::default();
    let startup = Startup::load(paths.clone(), Config::default(), true);
    let mut state = new_state();
    let _saver = start(&mut state, startup, &ctx);
    assert_eq!(state.windows.len(), 1);
    assert_eq!(state.tabs.len(), 1);
    assert!(matches!(
        state.focus.and_then(|t| state.tabs.get(t)),
        Some(Tab::Start)
    ));
    assert!(refdesk_core::store::bad_path(&paths.session_file()).exists());
}

// --- session round trip ------------------------------------------------------------------

fn first_split_mut(node: &mut refdesk_core::LayoutNode) -> Option<&mut f32> {
    match node {
        refdesk_core::LayoutNode::Split { fraction, .. } => Some(fraction),
        refdesk_core::LayoutNode::Tabs { .. } => None,
    }
}

#[test]
fn a_session_round_trips_windows_layouts_views_panels_and_focus() {
    let dir = TempDir::new("roundtrip");
    let ctx = egui::Context::default();
    let files: Vec<PathBuf> = ["a", "b", "c", "d"]
        .iter()
        .map(|n| {
            let p = dir.join(&format!("{n}.pdf"));
            write_pdf(&p, 6, n);
            p
        })
        .collect();
    let mut state = new_state();
    // Main window: [a, b] | [a (2)]; second window: [c, d].
    let a = open(&mut state, &ctx, &files[0]);
    let b = open(&mut state, &ctx, &files[1]);
    dispatch(
        &mut state,
        Action::SplitTab {
            tab: a,
            dir: SplitDir::Right,
        },
        &ctx,
    );
    let a2 = state.focus.expect("split view");
    let c = open(&mut state, &ctx, &files[2]);
    dispatch(&mut state, Action::DetachTab(c), &ctx);
    let d = open(&mut state, &ctx, &files[3]);
    assert_eq!(state.windows.len(), 2);
    assert_eq!(state.tabs.len(), 5);
    assert_eq!(state.docs.len(), 4);
    for (i, tab) in [a, b, a2, c, d].into_iter().enumerate() {
        let view = view_mut(&mut state, tab);
        view.anchor = Location::new(i as u32, 3.0, 10.0 * i as f32);
        view.zoom = ZoomMode::Custom(1.0 + 0.25 * i as f32);
    }
    state.windows[1].toc_open = true;
    state.windows[1].toc_width = 300.0;
    let second = state.windows[1].id;
    state.memory.set_initial_geometry(
        WindowId::MAIN,
        WindowGeom {
            size: (1500.0, 1000.0),
            maximized: true,
        },
    );
    state.memory.set_initial_geometry(
        second,
        WindowGeom {
            size: (900.0, 700.0),
            maximized: false,
        },
    );
    dispatch(&mut state, Action::FocusTab(d), &ctx);
    note_focus(&mut state);
    dispatch(&mut state, Action::FocusTab(b), &ctx);
    note_focus(&mut state);

    let mut session = to_session(&state);
    let fraction = first_split_mut(&mut session.windows[0].layout).expect("main is split");
    assert_eq!(*fraction, 0.5);
    *fraction = 0.3;
    // Through the file and back.
    let file = dir.join("session.json");
    session.save(&file).expect("save");
    let loaded = Session::load(&file);
    assert_eq!(loaded, session);

    let mut restored = new_state();
    restore(&mut restored, &loaded, &ctx);
    assert_eq!(to_session(&restored), loaded);
    assert_eq!(restored.windows.len(), 2);
    assert_eq!(restored.tabs.len(), 5);
    assert_eq!(restored.docs.len(), 4, "one document per file");
    assert_eq!(restored.windows[0].dock.pane_count(), 2);
    assert!(restored.windows[1].toc_open);
    assert_eq!(restored.windows[1].toc_width, 300.0);
    let focus = restored.focus.expect("focus");
    assert_eq!(doc_of(&restored, focus).path(), files[1].as_path());
    assert_eq!(
        pdf(&restored, focus).view.anchor,
        Location::new(1, 3.0, 10.0)
    );
    assert_eq!(restored.windows[0].dock.focused_tab(), Some(focus));
    // The second window's active tab is d, which was focused before b.
    let active = restored.windows[1].dock.focused_tab().expect("active");
    assert_eq!(doc_of(&restored, active).path(), files[3].as_path());
    assert_eq!(
        restored.memory.initial_geometry(restored.windows[1].id),
        Some(WindowGeom {
            size: (900.0, 700.0),
            maximized: false
        })
    );
    assert_eq!(main_geometry(&loaded).size, (1500.0, 1000.0));
    assert!(main_geometry(&loaded).maximized);
}

#[test]
fn the_start_page_is_not_saved_and_an_empty_session_restores_nothing() {
    let ctx = egui::Context::default();
    let state = new_state();
    let session = to_session(&state);
    assert!(session.tabs.is_empty());
    assert_eq!(session.windows.len(), 1);
    let mut restored = new_state();
    restore(&mut restored, &session, &ctx);
    assert_eq!(restored.tabs.len(), 1);
    assert_eq!(restored.windows.len(), 1);
    let mut restored = new_state();
    restore(&mut restored, &Session::default(), &ctx);
    assert_eq!(restored.tabs.len(), 1);
}

fn one_tab_session(path: &Path, view: ViewState) -> Session {
    let mut session = Session::default();
    session.tabs.insert(
        "t0".into(),
        SessionTab::Pdf {
            path: path.to_path_buf(),
            view,
            preview: false,
        },
    );
    session.windows.push(SessionWindow {
        main: true,
        layout: refdesk_core::LayoutNode::Tabs {
            tabs: vec!["t0".into()],
            active: 0,
        },
        ..SessionWindow::default()
    });
    session
}

#[test]
fn a_missing_file_stays_a_failed_tab_and_try_again_opens_it_once_it_is_back() {
    let dir = TempDir::new("missing");
    let ctx = egui::Context::default();
    let repaints = watch_repaints(&ctx);
    let path = dir.join("later.pdf");
    let mut view = ViewState::new(path.clone());
    view.anchor = Location::new(2, 0.0, 30.0);
    let session = one_tab_session(&path, view.clone());
    let mut state = new_state();
    restore(&mut state, &session, &ctx);
    let tab = state.focus.expect("the restored tab");
    let doc = doc_of(&state, tab);
    wait(&ctx, &repaints, "the failure", || {
        matches!(doc.status(), DocStatus::Failed(_))
    });
    for _ in 0..2 {
        assert!(frame(&ctx, &mut state).is_empty(), "nothing was clicked");
    }
    // Saved again, the tab is still there with its place.
    let again = to_session(&state);
    assert_eq!(again, session);
    // Closing records nothing for a document that could not be opened.
    record_tab(&mut state, tab);
    assert!(state.doc_db.is_empty());

    write_pdf(&path, 4, "later");
    dispatch(&mut state, Action::RetryOpen(tab), &ctx);
    wait(&ctx, &repaints, "the document", || {
        doc.status() == DocStatus::Ready
    });
    assert_eq!(pdf(&state, tab).view.anchor, Location::new(2, 0.0, 30.0));
}

#[test]
fn a_session_with_a_comparison_tab_restores_it_and_saves_it_again() {
    let ctx = egui::Context::default();
    let mut session = one_tab_session(
        Path::new(test_path!("/a.pdf")),
        ViewState::new(PathBuf::from(test_path!("/a.pdf"))),
    );
    session.tabs.insert(
        "t1".into(),
        SessionTab::Diff {
            left: PathBuf::from(test_path!("/old.pdf")),
            right: PathBuf::from(test_path!("/new.pdf")),
        },
    );
    if let refdesk_core::LayoutNode::Tabs { tabs, .. } = &mut session.windows[0].layout {
        tabs.push("t1".into());
    }
    let mut state = new_state();
    restore(&mut state, &session, &ctx);
    // The PDF tab and the comparison tab, which opens its two documents.
    assert_eq!(state.tabs.len(), 2);
    assert_eq!(state.docs.len(), 3);
    let diff_tabs = state
        .tabs
        .iter()
        .filter(|(_, tab)| matches!(tab, Tab::Diff(_)))
        .count();
    assert_eq!(diff_tabs, 1);
    // Saved again, the comparison is still there with both paths.
    let saved = to_session(&state);
    assert!(saved.tabs.values().any(|tab| matches!(
        tab,
        SessionTab::Diff { left, right }
            if left.ends_with("old.pdf") && right.ends_with("new.pdf")
    )));
}

#[test]
fn a_restored_comparison_starts_with_the_margins_of_the_last_one() {
    let dir = TempDir::new("diff-margins");
    let paths = Paths::under(&dir.0);
    let margins = refdesk_core::diff::Margins {
        top: 0.06,
        bottom: 0.05,
        ..Default::default()
    };
    refdesk_core::Prefs {
        diff_margins: margins,
        ..Default::default()
    }
    .save(&paths.prefs_file())
    .expect("save prefs");
    let mut session = one_tab_session(
        Path::new(test_path!("/a.pdf")),
        ViewState::new(PathBuf::from(test_path!("/a.pdf"))),
    );
    session.tabs.insert(
        "t1".into(),
        SessionTab::Diff {
            left: PathBuf::from(test_path!("/old.pdf")),
            right: PathBuf::from(test_path!("/new.pdf")),
        },
    );
    if let refdesk_core::LayoutNode::Tabs { tabs, .. } = &mut session.windows[0].layout {
        tabs.push("t1".into());
    }
    session.save(&paths.session_file()).expect("save session");
    let ctx = egui::Context::default();
    let mut state = new_state();
    let _saver = start(
        &mut state,
        Startup::load(paths, Config::default(), true),
        &ctx,
    );
    let restored: Vec<_> = state
        .tabs
        .iter()
        .filter_map(|(_, tab)| match tab {
            Tab::Diff(d) => Some((d.options.margins, d.margins.shown())),
            _ => None,
        })
        .collect();
    assert_eq!(restored, vec![(margins, margins)]);
}

// --- start-up ----------------------------------------------------------------------------

#[test]
fn restore_is_skipped_with_no_restore_or_when_the_setting_is_off() {
    let dir = TempDir::new("no-restore");
    let paths = Paths::under(&dir.0);
    let session = one_tab_session(
        Path::new(test_path!("/a.pdf")),
        ViewState::new(PathBuf::from(test_path!("/a.pdf"))),
    );
    session.save(&paths.session_file()).expect("save");
    let ctx = egui::Context::default();
    let pdf_tabs = |config: Config, restore: bool| {
        let mut state = new_state();
        let _saver = start(
            &mut state,
            Startup::load(paths.clone(), config, restore),
            &ctx,
        );
        state
            .tabs
            .iter()
            .filter(|(_, t)| matches!(t, Tab::Pdf(_)))
            .count()
    };
    assert_eq!(pdf_tabs(Config::default(), true), 1);
    assert_eq!(pdf_tabs(Config::default(), false), 0, "--no-restore");
    let off = Config {
        restore_session: false,
        ..Config::default()
    };
    assert_eq!(pdf_tabs(off, true), 0, "restore_session = false");
    assert!(!should_restore(
        true,
        &Config {
            restore_session: false,
            ..Config::default()
        }
    ));
    assert!(should_restore(true, &Config::default()));
}

#[test]
fn window_sizes_from_a_file_are_made_usable() {
    assert_eq!(sane_size((800.0, 600.0)), [800.0, 600.0]);
    assert_eq!(
        sane_size((10.0, 10.0)),
        [MIN_WINDOW_SIZE.0, MIN_WINDOW_SIZE.1]
    );
    let default = WindowGeom::default().size;
    assert_eq!(sane_size((f32::NAN, f32::INFINITY)), [default.0, default.1]);
    assert_eq!(sane_size((1e9, 1e9)), [MAX_WINDOW_SIZE, MAX_WINDOW_SIZE]);
}

#[test]
fn a_window_too_big_for_the_screen_shrinks_and_is_centred() {
    let area = |x: f32, y: f32, w: f32, h: f32| {
        Some(egui::Rect::from_min_size(
            egui::pos2(x, y),
            egui::vec2(w, h),
        ))
    };
    // Linux: no area, nothing changes.
    assert_eq!(
        fit_on_screen([1280.0, 800.0], None),
        ([1280.0, 800.0], None)
    );
    // A big screen keeps the size and the system's place.
    assert_eq!(
        fit_on_screen([1280.0, 800.0], area(0.0, 0.0, 1920.0, 1032.0)),
        ([1280.0, 800.0], None)
    );
    // 1920 x 1080 at 150 %, the task bar below: 1280 x 688 points.
    assert_eq!(
        fit_on_screen([1280.0, 800.0], area(0.0, 0.0, 1280.0, 688.0)),
        ([1264.0, 649.0], Some(egui::pos2(0.0, 0.0)))
    );
    // Only the height is too big: the width stays and the window is centred across.
    assert_eq!(
        fit_on_screen([1100.0, 800.0], area(0.0, 0.0, 1366.0, 728.0)),
        ([1100.0, 689.0], Some(egui::pos2(125.0, 0.0)))
    );
    // A task bar on the left moves the area.
    assert_eq!(
        fit_on_screen([1280.0, 800.0], area(48.0, 0.0, 1232.0, 720.0)),
        ([1216.0, 681.0], Some(egui::pos2(48.0, 0.0)))
    );
    // A screen smaller than the smallest window: the smallest window, at the area's corner.
    assert_eq!(
        fit_on_screen([1280.0, 800.0], area(10.0, 20.0, 300.0, 200.0)),
        (
            [MIN_WINDOW_SIZE.0, MIN_WINDOW_SIZE.1],
            Some(egui::pos2(10.0, 20.0))
        )
    );
}

// --- per-document memory -----------------------------------------------------------------

#[test]
fn closing_and_opening_again_returns_to_the_place_zoom_and_history() {
    let dir = TempDir::new("reopen");
    let ctx = egui::Context::default();
    let file = dir.join("a.pdf");
    write_pdf(&file, 6, "a");
    let mut state = new_state();
    let tab = open(&mut state, &ctx, &file);
    for page in [2, 4] {
        dispatch(
            &mut state,
            Action::Navigate {
                tab,
                to: Location::new(page, 0.0, 50.0),
                how: OpenHow::Here,
            },
            &ctx,
        );
    }
    dispatch(
        &mut state,
        Action::SetZoom {
            tab,
            zoom: ZoomMode::Custom(1.75),
        },
        &ctx,
    );
    let before = pdf(&state, tab).view.clone();
    assert_eq!(before.history.len(), 3);
    dispatch(&mut state, Action::CloseTab(tab), &ctx);
    assert_eq!(state.docs.len(), 0);
    let rec = state.doc_db.lookup(&file, None).expect("recorded on close");
    assert_eq!(rec.view, before);

    let again = open(&mut state, &ctx, &file);
    let view = &pdf(&state, again).view;
    assert_eq!(view, &before);
    assert!(
        view.history.can_back(),
        "Back still leads to the earlier places"
    );
    assert!(
        !state.memory.is_waiting(again),
        "found by path, nothing to wait for"
    );
}

#[cfg(windows)]
#[test]
fn on_windows_one_file_by_any_spelling_or_a_long_path_is_one_document_saved_plainly() {
    let dir = TempDir::new("win-paths");
    let ctx = egui::Context::default();
    let repaints = watch_repaints(&ctx);
    // A path longer than 260 characters (PORT-5).
    let mut deep = dir.0.clone();
    for i in 0..5 {
        deep.push(format!("{i}-{}", "d".repeat(50)));
    }
    std::fs::create_dir_all(&deep).expect("folders");
    let file = deep.join("Long.pdf");
    assert!(file.as_os_str().len() > 260);
    write_pdf(&file, 3, "long");
    let mut state = new_state();
    // Opened in the `\\?\` form ...
    let verbatim = std::fs::canonicalize(&file).expect("canonical");
    assert!(verbatim.to_string_lossy().starts_with(r"\\?\"));
    let tab = open(&mut state, &ctx, &verbatim);
    let doc = doc_of(&state, tab);
    wait(&ctx, &repaints, "the document", || {
        doc.status() == DocStatus::Ready
    });
    // ... it is known by its ordinary path.
    let plain = doc.path().to_path_buf();
    assert!(
        !plain.to_string_lossy().starts_with(r"\\?\"),
        "{}",
        plain.display()
    );
    assert_eq!(plain, normalize_path(&file));
    // Another case and `/` open the same document.
    let other = PathBuf::from(file.to_string_lossy().replace('\\', "/").to_lowercase());
    let again = open(&mut state, &ctx, &other);
    assert_eq!(pdf(&state, again).doc, pdf(&state, tab).doc);
    assert_eq!(state.docs.len(), 1);
    // The record, the recent list and the session keep the ordinary path.
    record_open_documents(&mut state);
    assert_eq!(state.doc_db.len(), 1);
    assert_eq!(recent_document_paths(&state), vec![plain.clone()]);
    let session = to_session(&state);
    let saved: Vec<PathBuf> = session
        .tabs
        .values()
        .filter_map(|t| match t {
            SessionTab::Pdf { path, .. } => Some(path.clone()),
            _ => None,
        })
        .collect();
    assert!(!saved.is_empty());
    assert!(saved.iter().all(|p| *p == plain), "{saved:?}");
    // Restored from it, the document opens again.
    let mut restored = new_state();
    restore(&mut restored, &session, &ctx);
    let tab = restored.focus.expect("the restored tab");
    let doc = doc_of(&restored, tab);
    wait(&ctx, &repaints, "the restored document", || {
        doc.status() == DocStatus::Ready
    });
}

#[test]
fn a_page_request_jumps_from_the_remembered_place() {
    let ctx = egui::Context::default();
    let path = normalize_path(Path::new(test_path!("/remembered.pdf")));
    let mut view = ViewState::new(path.clone());
    view.anchor = Location::new(5, 0.0, 0.0);
    view.zoom = ZoomMode::Custom(2.0);
    let mut state = new_state();
    state.doc_db.record(DocRecord {
        path: path.clone(),
        fingerprint: None,
        size: 0,
        mtime: 0,
        last_opened: 1,
        view,
        toc_collapsed: Vec::new(),
    });
    dispatch(
        &mut state,
        Action::OpenFiles(vec![OpenTarget {
            path: path.clone(),
            page: Some(1),
        }]),
        &ctx,
    );
    let tab = state.focus.expect("tab");
    let view = &pdf(&state, tab).view;
    assert_eq!(view.anchor.page, 1);
    assert_eq!(view.zoom, ZoomMode::Custom(2.0));
    assert!(view.history.can_back());
}

#[test]
fn a_moved_file_gets_its_place_once_the_fingerprint_is_known() {
    let dir = TempDir::new("moved");
    let ctx = egui::Context::default();
    let repaints = watch_repaints(&ctx);
    let old = dir.join("old.pdf");
    write_pdf(&old, 6, "moved");
    let mut state = new_state();
    let tab = open(&mut state, &ctx, &old);
    wait_for_fingerprint(&ctx, &mut state, &repaints, &old);
    dispatch(
        &mut state,
        Action::Navigate {
            tab,
            to: Location::new(3, 0.0, 40.0),
            how: OpenHow::Here,
        },
        &ctx,
    );
    view_mut(&mut state, tab).zoom = ZoomMode::Custom(2.0);
    toc_paths(&mut state, tab, vec![vec!["Chapter".to_owned()]]);
    dispatch(&mut state, Action::CloseTab(tab), &ctx);
    assert!(
        state
            .doc_db
            .lookup(&old, None)
            .and_then(|r| r.fingerprint.clone())
            .is_some()
    );

    std::fs::create_dir_all(dir.join("elsewhere")).expect("mkdir");
    let new = dir.join("elsewhere/renamed.pdf");
    std::fs::rename(&old, &new).expect("move");
    let tab = open(&mut state, &ctx, &new);
    assert_eq!(pdf(&state, tab).view.anchor.page, 0, "not known by path");
    assert!(state.memory.is_waiting(tab));
    wait(&ctx, &repaints, "the remembered place", || {
        poll_fingerprints(&mut state, &ctx);
        !state.memory.is_waiting(tab)
    });
    let view = &pdf(&state, tab).view;
    assert_eq!(view.anchor, Location::new(3, 0.0, 40.0));
    assert_eq!(view.zoom, ZoomMode::Custom(2.0));
    assert_eq!(view.history.current().doc, new, "history follows the file");
    assert!(view.history.can_back());
    // The record under the new path keeps the folded contents.
    dispatch(&mut state, Action::CloseTab(tab), &ctx);
    let rec = state.doc_db.lookup(&new, None).expect("recorded");
    assert_eq!(rec.path, new);
    assert_eq!(rec.toc_collapsed, vec![vec!["Chapter".to_owned()]]);
}

fn toc_paths(state: &mut AppState, tab: TabId, paths: Vec<Vec<String>>) {
    if let Some(Tab::Pdf(p)) = state.tabs.get_mut(tab) {
        p.toc.set_collapsed_paths(paths);
    }
}

#[test]
fn a_moved_file_keeps_the_readers_scroll_when_it_moved_first() {
    let dir = TempDir::new("moved-scrolled");
    let ctx = egui::Context::default();
    let repaints = watch_repaints(&ctx);
    let old = dir.join("old.pdf");
    write_pdf(&old, 6, "scrolled");
    let mut state = new_state();
    let tab = open(&mut state, &ctx, &old);
    wait_for_fingerprint(&ctx, &mut state, &repaints, &old);
    view_mut(&mut state, tab).anchor = Location::new(4, 0.0, 0.0);
    dispatch(&mut state, Action::CloseTab(tab), &ctx);

    let new = dir.join("new-name.pdf");
    std::fs::rename(&old, &new).expect("move");
    let tab = open(&mut state, &ctx, &new);
    // The reader scrolls before the fingerprint is in.
    view_mut(&mut state, tab).anchor = Location::new(1, 0.0, 120.0);
    wait(&ctx, &repaints, "the fingerprint", || {
        poll_fingerprints(&mut state, &ctx);
        !state.memory.is_waiting(tab)
    });
    assert_eq!(pdf(&state, tab).view.anchor, Location::new(1, 0.0, 120.0));
}

#[test]
fn a_new_version_at_the_same_path_keeps_the_place_within_its_pages() {
    let dir = TempDir::new("new-version");
    let ctx = egui::Context::default();
    let repaints = watch_repaints(&ctx);
    let file = dir.join("spec.pdf");
    write_pdf(&file, 10, "v1");
    let mut state = new_state();
    let tab = open(&mut state, &ctx, &file);
    view_mut(&mut state, tab).anchor = Location::new(8, 0.0, 20.0);
    dispatch(&mut state, Action::CloseTab(tab), &ctx);

    write_pdf(&file, 3, "version two, different text");
    let tab = open(&mut state, &ctx, &file);
    assert_eq!(pdf(&state, tab).view.anchor, Location::new(8, 0.0, 20.0));
    let doc = doc_of(&state, tab);
    wait(&ctx, &repaints, "the document info", || {
        doc.info().is_some()
    });
    for _ in 0..3 {
        frame(&ctx, &mut state);
    }
    let page = pdf(&state, tab).view.anchor.page;
    assert!((1..3).contains(&page), "page {page} is inside the 3 pages");
}

#[test]
fn fitting_a_view_moves_only_places_past_the_end() {
    let mut view = ViewState::new(PathBuf::from("/a.pdf"));
    view.anchor = Location::new(8, 5.0, 20.0);
    fit_view_to_document(&mut view, 10);
    assert_eq!(view.anchor, Location::new(8, 5.0, 20.0));
    fit_view_to_document(&mut view, 3);
    assert_eq!(view.anchor, Location::new(2, 0.0, 0.0));
    // A document without pages leaves the place alone.
    view.anchor = Location::new(4, 0.0, 0.0);
    fit_view_to_document(&mut view, 0);
    assert_eq!(view.anchor.page, 4);
}

#[test]
fn matching_size_and_time_reuse_the_recorded_fingerprint() {
    let dir = TempDir::new("reuse");
    let ctx = egui::Context::default();
    let repaints = watch_repaints(&ctx);
    let file = dir.join("a.pdf");
    write_pdf(&file, 2, "reuse");
    let stamp = refdesk_core::stamp(&file).expect("stamp");
    let fake = "0123456789abcdef0123456789abcdef";
    let record = |size: u64| DocRecord {
        path: file.clone(),
        fingerprint: Some(fake.to_owned()),
        size,
        mtime: stamp.mtime,
        last_opened: 1,
        view: ViewState::new(file.clone()),
        toc_collapsed: Vec::new(),
    };
    let mut state = new_state();
    state.doc_db.record(record(stamp.size));
    open(&mut state, &ctx, &file);
    wait_for_fingerprint(&ctx, &mut state, &repaints, &file);
    assert_eq!(
        state.memory.fingerprint_of(&file),
        Some(fake),
        "not read again"
    );

    // A different size means the file changed: it is hashed.
    let mut state = new_state();
    state.doc_db.record(record(stamp.size + 1));
    open(&mut state, &ctx, &file);
    wait_for_fingerprint(&ctx, &mut state, &repaints, &file);
    let real = fingerprint_file(&file).expect("hash");
    assert_eq!(state.memory.fingerprint_of(&file), Some(real.as_str()));
}

#[test]
fn untouched_allows_layout_nudges_but_not_scrolling_zoom_or_jumps() {
    let start = ViewState::new(PathBuf::from("/a.pdf"));
    let mut nudged = start.clone();
    nudged.anchor = Location::new(0, -12.0, 3.0);
    assert!(untouched(&start, &nudged));
    let mut scrolled = start.clone();
    scrolled.anchor.y = 200.0;
    assert!(!untouched(&start, &scrolled));
    let mut paged = start.clone();
    paged.anchor.page = 1;
    assert!(!untouched(&start, &paged));
    let mut zoomed = start.clone();
    zoomed.zoom = ZoomMode::Custom(1.2);
    assert!(!untouched(&start, &zoomed));
    let mut jumped = start.clone();
    jumped.history.jump(
        Place {
            doc: PathBuf::from("/a.pdf"),
            loc: Location::new(0, 0.0, 0.0),
        },
        Place {
            doc: PathBuf::from("/a.pdf"),
            loc: Location::new(0, 0.0, 10.0),
        },
    );
    // A jump to the same spot adds nothing; to another page it does.
    jumped.history.jump(
        Place {
            doc: PathBuf::from("/a.pdf"),
            loc: Location::new(0, 0.0, 0.0),
        },
        Place {
            doc: PathBuf::from("/a.pdf"),
            loc: Location::new(3, 0.0, 0.0),
        },
    );
    assert!(!untouched(&start, &jumped));
}

#[test]
fn rebasing_a_history_moves_every_place_and_keeps_the_position() {
    let old = PathBuf::from("/old/a.pdf");
    let new = PathBuf::from("/new/b.pdf");
    let at = |page| Place {
        doc: old.clone(),
        loc: Location::new(page, 0.0, 0.0),
    };
    let mut history = History::new(at(0));
    history.jump(at(0), at(3));
    history.jump(at(3), at(7));
    let _ = history.back(at(7));
    let moved = rebase_history(&history, &new);
    assert_eq!(moved.len(), 3);
    assert_eq!(moved.current().doc, new);
    assert_eq!(moved.current().loc.page, 3);
    assert!(moved.can_back() && moved.can_forward());
    // Already pointing at the document: unchanged.
    assert_eq!(rebase_history(&history, &old), history);
}

#[test]
fn the_most_recently_focused_tab_is_recorded_for_its_document() {
    let dir = TempDir::new("shared");
    let ctx = egui::Context::default();
    let path = dir.join("shared.pdf");
    write_pdf(&path, 5, "shared");
    let path = path.as_path();
    let mut state = new_state();
    let first = open(&mut state, &ctx, path);
    view_mut(&mut state, first).anchor = Location::new(1, 0.0, 0.0);
    note_focus(&mut state);
    dispatch(&mut state, Action::DuplicateTab(first), &ctx);
    let second = state.focus.expect("copy");
    view_mut(&mut state, second).anchor = Location::new(3, 0.0, 0.0);
    note_focus(&mut state);
    dispatch(&mut state, Action::FocusTab(first), &ctx);
    record_open_documents(&mut state);
    let recorded = |state: &AppState| {
        state
            .doc_db
            .lookup(&normalize_path(path), None)
            .expect("record")
            .view
            .anchor
            .page
    };
    assert_eq!(recorded(&state), 1);
    dispatch(&mut state, Action::FocusTab(second), &ctx);
    record_open_documents(&mut state);
    assert_eq!(recorded(&state), 3);
}

#[test]
fn the_default_zoom_applies_to_new_documents_only() {
    let ctx = egui::Context::default();
    let mut state = new_state();
    state.config.default_zoom = DefaultZoom::Percent(150.0);
    let tab = open(&mut state, &ctx, Path::new(test_path!("/new.pdf")));
    assert_eq!(pdf(&state, tab).view.zoom, ZoomMode::Custom(1.5));

    let known = normalize_path(Path::new(test_path!("/known.pdf")));
    let mut view = ViewState::new(known.clone());
    view.zoom = ZoomMode::FitPage;
    state.doc_db.record(DocRecord {
        path: known.clone(),
        fingerprint: None,
        size: 0,
        mtime: 0,
        last_opened: 1,
        view,
        toc_collapsed: Vec::new(),
    });
    let tab = open(&mut state, &ctx, &known);
    assert_eq!(pdf(&state, tab).view.zoom, ZoomMode::FitPage);
}

// --- recent documents --------------------------------------------------------------------

fn record_at(state: &mut AppState, path: &Path, last_opened: i64) {
    state.doc_db.record(DocRecord {
        path: path.to_path_buf(),
        fingerprint: None,
        size: 0,
        mtime: 0,
        last_opened,
        view: ViewState::new(path.to_path_buf()),
        toc_collapsed: Vec::new(),
    });
}

#[test]
fn recent_documents_are_newest_first_at_most_twenty_and_mark_missing_files() {
    let dir = TempDir::new("recent");
    let mut state = new_state();
    for i in 0..25 {
        let path = dir.join(&format!("doc{i:02}.pdf"));
        if i % 2 == 0 {
            std::fs::write(&path, b"x").expect("write");
        }
        record_at(&mut state, &path, 1000 + i);
    }
    let entries = recent_entries(&mut state);
    assert_eq!(entries.len(), RECENT_COUNT);
    let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names[0], "doc24.pdf");
    assert_eq!(names[19], "doc05.pdf");
    for entry in entries.iter() {
        let n: i64 = entry.name[3..5].parse().expect("number");
        assert_eq!(entry.exists, n % 2 == 0, "{}", entry.name);
        assert_eq!(entry.last_opened, 1000 + n);
        assert_eq!(entry.folder, dir.0.display().to_string());
    }
    let paths = recent_document_paths(&state);
    assert_eq!(
        paths,
        entries.iter().map(|e| e.path.clone()).collect::<Vec<_>>()
    );
    // Built once; a new record makes a new list.
    assert!(Arc::ptr_eq(&entries, &recent_entries(&mut state)));
    let newest = dir.join("newest.pdf");
    record_at(&mut state, &newest, 5000);
    state.memory.recent = None;
    assert_eq!(recent_entries(&mut state)[0].path, newest);
}

#[test]
fn the_start_page_draws_the_recent_documents_without_panicking() {
    let dir = TempDir::new("start-page");
    let ctx = egui::Context::default();
    let mut state = new_state();
    let present = dir.join("present.pdf");
    std::fs::write(&present, b"x").expect("write");
    record_at(&mut state, &present, NOW - 3600);
    record_at(&mut state, &dir.join("gone.pdf"), NOW - 86400 * 3);
    for _ in 0..3 {
        assert!(frame(&ctx, &mut state).is_empty(), "nothing was clicked");
    }
    let page = start_page(&mut state);
    assert_eq!(page.recent.len(), 2);
    assert!(page.recent[0].exists && !page.recent[1].exists);
    assert_eq!(page.now, NOW);
    // Only commands the table has are listed, with their shortcut.
    assert!(page.shortcuts.len() <= START_PAGE_COMMANDS.len());
    let open = crate::commands::command("file.open").expect("file.open");
    assert!(
        page.shortcuts
            .iter()
            .any(|(name, _)| name == tr(open.name_key))
    );
}

#[test]
fn clicking_a_recent_document_opens_it() {
    use egui_kittest::kittest::Queryable;
    let page = StartPage {
        recent: Arc::new(vec![
            RecentEntry::new(Path::new(test_path!("/dir/first.pdf")), NOW - 60, true),
            RecentEntry::new(Path::new(test_path!("/second.pdf")), NOW - 600, false),
        ]),
        shortcuts: vec![("Open".to_owned(), "Ctrl+O".to_owned())],
        now: NOW,
        ..StartPage::default()
    };
    let mut harness = egui_kittest::Harness::new_ui_state(
        |ui, queue: &mut Vec<Action>| {
            crate::views::start_page::show(ui, &page, queue);
        },
        Vec::new(),
    );
    harness.run();
    harness.get_by_label("second.pdf").click();
    harness.run();
    assert_eq!(
        harness.state(),
        &vec![Action::OpenFiles(vec![OpenTarget {
            path: PathBuf::from(test_path!("/second.pdf")),
            page: None,
        }])]
    );
}

// --- the workspace and the sidebar (WP-71) -------------------------------------------

fn empty_file(path: &Path) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create folders");
    }
    std::fs::write(path, b"").expect("write file");
}

fn workspace_index(state: &AppState) -> Option<Arc<refdesk_core::WorkspaceIndex>> {
    state.workspace.as_ref().and_then(|w| w.scan.index())
}

#[test]
fn the_workspace_its_open_folders_and_the_sidebar_round_trip() {
    let dir = TempDir::new("workspace");
    let ws = dir.join("ws");
    empty_file(&ws.join("specs/net/tcp.pdf"));
    empty_file(&ws.join("guides/a.pdf"));
    empty_file(&ws.join("top.pdf"));
    let ctx = egui::Context::default();
    let repaints = watch_repaints(&ctx);
    let mut state = new_state();
    dispatch(&mut state, Action::OpenFolder(ws.clone()), &ctx);
    wait(&ctx, &repaints, "the scan", || {
        workspace_index(&state).is_some()
    });
    let index = workspace_index(&state).expect("index");
    state.windows[0].explorer.prepare(&index, None);
    for folder in ["specs", "specs/net"] {
        let idx = index.find(Path::new(folder)).expect("folder");
        state.windows[0].explorer.toggle(idx);
    }
    dispatch(&mut state, Action::NewWindow, &ctx);
    {
        let w = &mut state.windows[0];
        w.toc_open = true;
        w.toc_width = 320.0;
        w.explorer_open = false;
        w.outline_open = true;
        w.sidebar_split = 0.3;
        let w = &mut state.windows[1];
        w.toc_open = true;
        w.explorer_open = true;
        w.outline_open = false;
        w.sidebar_split = 0.7;
    }
    // A tab, so that the second window is saved.
    let pdf_path = dir.join("doc.pdf");
    write_pdf(&pdf_path, 1, "doc");
    open(&mut state, &ctx, &pdf_path);

    let session = to_session(&state);
    let saved = session.workspace.clone().expect("the workspace is saved");
    assert_eq!(saved.root, normalize_path(&ws));
    assert_eq!(
        saved.expanded,
        [PathBuf::from("specs"), PathBuf::from("specs/net")]
    );
    let paths = Paths::under(&dir.join("state"));
    session.save(&paths.session_file()).expect("save");
    let loaded = Session::load(&paths.session_file());
    assert_eq!(loaded, session);

    let mut restored = new_state();
    restore(&mut restored, &loaded, &ctx);
    assert_eq!(
        restored.workspace.as_ref().expect("reopened").root,
        normalize_path(&ws)
    );
    let w = &restored.windows[0];
    assert_eq!(
        (
            w.toc_open,
            w.toc_width,
            w.explorer_open,
            w.outline_open,
            w.sidebar_split
        ),
        (true, 320.0, false, true, 0.3)
    );
    wait(&ctx, &repaints, "the scan of the restored folder", || {
        workspace_index(&restored).is_some()
    });
    let index = workspace_index(&restored).expect("index");
    // Every window gets the folding of the saved explorer.
    for window in &mut restored.windows {
        window.explorer.prepare(&index, None);
        assert_eq!(window.explorer.expanded_paths(), saved.expanded);
    }
    let w = restored.windows.get(1).expect("the second window");
    assert_eq!(
        (w.explorer_open, w.outline_open, w.sidebar_split),
        (true, false, 0.7)
    );
    // Saving the restored state gives the same workspace.
    assert_eq!(to_session(&restored).workspace, Some(saved));
}

#[test]
fn a_workspace_folder_that_is_gone_is_skipped_and_the_tabs_still_restore() {
    let mut session = one_tab_session(
        Path::new(test_path!("/wp71-tab.pdf")),
        ViewState::new(PathBuf::from(test_path!("/wp71-tab.pdf"))),
    );
    session.workspace = Some(SessionWorkspace {
        root: PathBuf::from(test_path!("/wp71-gone-folder")),
        expanded: vec![PathBuf::from("a")],
    });
    let ctx = egui::Context::default();
    let mut state = new_state();
    restore(&mut state, &session, &ctx);
    assert!(state.workspace.is_none());
    assert!(
        state.focused_pdf().is_some(),
        "the tab is restored as usual"
    );
    assert_eq!(to_session(&state).workspace, None);
}

#[test]
fn no_restore_starts_without_the_workspace() {
    let dir = TempDir::new("ws-no-restore");
    let ws = dir.join("ws");
    empty_file(&ws.join("a.pdf"));
    let paths = Paths::under(&dir.join("state"));
    let session = Session {
        workspace: Some(SessionWorkspace {
            root: ws.clone(),
            expanded: Vec::new(),
        }),
        ..Session::default()
    };
    session.save(&paths.session_file()).expect("save");
    let ctx = egui::Context::default();
    let with = |restore: bool| {
        let mut state = new_state();
        let _saver = start(
            &mut state,
            Startup::load(paths.clone(), Config::default(), restore),
            &ctx,
        );
        state.workspace.map(|w| w.root)
    };
    assert_eq!(with(true), Some(normalize_path(&ws)));
    assert_eq!(with(false), None, "--no-restore");
}

#[test]
fn the_start_page_lists_the_recent_folders_and_opens_one() {
    use egui_kittest::kittest::Queryable;
    let mut state = new_state();
    record_folder(&mut state, Path::new(test_path!("/older/specs")));
    record_folder(&mut state, Path::new(test_path!("/newer/guides")));
    let page = start_page(&mut state);
    assert_eq!(
        page.recent_folders,
        [
            PathBuf::from(test_path!("/newer/guides")),
            PathBuf::from(test_path!("/older/specs"))
        ]
    );
    assert!(
        page.shortcuts
            .iter()
            .any(|(name, _)| name == tr("cmd.file.open_folder"))
    );
    let mut harness = egui_kittest::Harness::new_ui_state(
        |ui, queue: &mut Vec<Action>| {
            crate::views::start_page::show(ui, &page, queue);
        },
        Vec::new(),
    );
    harness.run();
    harness.get_by_label("specs").click();
    harness.run();
    harness.get_by_label(tr("start.open_folder_button")).click();
    harness.run();
    assert_eq!(
        harness.state(),
        &vec![
            Action::OpenFolder(PathBuf::from(test_path!("/older/specs"))),
            Action::OpenFolderDialog
        ]
    );
}
