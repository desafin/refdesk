use super::*;
use std::time::Instant;

use refdesk_core::testutil::PdfBuilder;
use refdesk_core::translate::{TranslateKind, segments, text_hash};
use refdesk_core::{Location, TranslateBackendKind, TranslateRequest};

use crate::action::scroll_tests::ScratchDir;
use crate::action::{OpenTarget, dispatch, dispatch_queued};
use crate::overlays::translate::fake::{self, Log};
use crate::overlays::translate::{self, TranslateApp};
use crate::state::TabId;
use crate::views::test_support::{Repaints, TIMEOUT, watch_repaints};

fn hint() -> FailureHint {
    FailureHint {
        backend: TranslateBackendKind::Ollama,
        endpoint: "http://127.0.0.1:11434".into(),
        model: "translategemma:4b".into(),
        fallback_model: "translategemma-4b-it.Q4_K_M.gguf".into(),
        models_dir: "/home/u/.local/share/refdesk/models".into(),
    }
}

// ---- power ----
// Reading the power supply moved to `refdesk_core::platform` (`power_supply_on_battery`),
// with its test.

#[test]
fn the_pause_in_effect() {
    assert_eq!(pause_reason(false, false, false), None);
    assert_eq!(pause_reason(true, false, false), Some(PauseReason::User));
    assert_eq!(pause_reason(true, true, false), Some(PauseReason::User));
    assert_eq!(pause_reason(false, true, false), Some(PauseReason::Battery));
    assert_eq!(pause_reason(false, true, true), None);
}

// ---- which document ----

fn paths(names: &[&str]) -> Vec<PathBuf> {
    names
        .iter()
        .map(|n| PathBuf::from(format!("/p/{n}")))
        .collect()
}

#[test]
fn documents_go_focused_then_open_then_the_rest() {
    let files = paths(&["a.pdf", "b.pdf", "c.pdf", "d.pdf"]);
    let open = paths(&["c.pdf", "b.pdf"]);
    let in_project = |d: &Path| d.starts_with("/p");
    let p = |n: &str| PathBuf::from(format!("/p/{n}"));
    // The focused document first.
    assert_eq!(
        pick_document(Some(&p("d.pdf")), None, &open, &files, in_project),
        Some(p("d.pdf"))
    );
    // A focused document outside the project is not a target: the open ones come next.
    assert_eq!(
        pick_document(Some(Path::new("/x/y.pdf")), None, &open, &files, in_project),
        Some(p("c.pdf"))
    );
    // Then the rest in explorer order.
    assert_eq!(
        pick_document(None, None, &[], &files, in_project),
        Some(p("a.pdf"))
    );
    // Finished documents are passed over.
    let not_done = |d: &Path| in_project(d) && d != p("c.pdf") && d != p("a.pdf");
    assert_eq!(
        pick_document(Some(&p("c.pdf")), None, &open, &files, not_done),
        Some(p("b.pdf"))
    );
    assert_eq!(
        pick_document(None, None, &[], &files, not_done),
        Some(p("b.pdf"))
    );
    assert_eq!(pick_document(None, None, &[], &files, |_| false), None);
}

#[test]
fn the_current_document_is_kept_within_its_rank() {
    let files = paths(&["a.pdf", "b.pdf", "c.pdf"]);
    let open = paths(&["a.pdf", "b.pdf"]);
    let p = |n: &str| PathBuf::from(format!("/p/{n}"));
    let all = |_: &Path| true;
    // An open document stays while no document has the focus.
    assert_eq!(
        pick_document(None, Some(&p("b.pdf")), &open, &files, all),
        Some(p("b.pdf"))
    );
    // A background document gives way to an open one.
    assert_eq!(
        pick_document(None, Some(&p("c.pdf")), &open, &files, all),
        Some(p("a.pdf"))
    );
    // And stays among the rest.
    assert_eq!(
        pick_document(None, Some(&p("c.pdf")), &[], &files, all),
        Some(p("c.pdf"))
    );
    // The focus always wins.
    assert_eq!(
        pick_document(Some(&p("a.pdf")), Some(&p("b.pdf")), &open, &files, all),
        Some(p("a.pdf"))
    );
}

#[test]
fn another_document_waits_for_the_page_in_progress() {
    let (a, b) = (Path::new("/p/a.pdf"), Path::new("/p/b.pdf"));
    assert_eq!(plan(None, false, Some(a)), Plan::Start(a.to_path_buf()));
    assert_eq!(plan(None, false, None), Plan::Keep);
    assert_eq!(plan(Some(a), false, Some(a)), Plan::Keep);
    assert_eq!(plan(Some(a), false, Some(b)), Plan::StopAfterPage);
    assert_eq!(plan(Some(a), false, None), Plan::StopAfterPage);
    // Already asked to stop: wait for it.
    assert_eq!(plan(Some(a), true, Some(b)), Plan::Keep);
}

// ---- the page being read ----

#[test]
fn the_page_is_told_half_a_second_after_scrolling_stopped() {
    let mut r = PageReporter::default();
    assert_eq!(r.step(10.0, Some(3)), None);
    assert_eq!(r.wait(10.0), Some(0.5));
    assert_eq!(r.step(10.3, Some(3)), None);
    assert_eq!(r.step(10.49, Some(3)), None);
    assert_eq!(r.step(10.5, Some(3)), Some(3));
    // Once.
    assert_eq!(r.step(11.0, Some(3)), None);
    assert_eq!(r.wait(11.0), None);
    // Scrolling on: every new page starts the wait again.
    assert_eq!(r.step(12.0, Some(4)), None);
    assert_eq!(r.step(12.3, Some(5)), None);
    assert_eq!(r.step(12.7, Some(5)), None);
    assert_eq!(r.step(12.8, Some(5)), Some(5));
    // Back to a page told before: told again.
    assert_eq!(r.step(13.0, Some(3)), None);
    assert_eq!(r.step(13.5, Some(3)), Some(3));
    assert_eq!(r.step(14.0, None), None);
}

// ---- texts ----

#[test]
fn the_indicator_texts() {
    assert_eq!(percent(412, 1100), Some(37));
    assert_eq!(percent(1100, 1100), Some(100));
    assert_eq!(percent(0, 0), None);
    assert_eq!(thousands(1100), "1,100");
    assert_eq!(thousands(999), "999");
    assert_eq!(thousands(1_234_567), "1,234,567");
    assert_eq!(
        duration_text(Duration::from_secs(20)),
        tr("pretranslate.eta_under_minute")
    );
    assert!(duration_text(Duration::from_secs(5 * 60)).contains('5'));
    let long = duration_text(Duration::from_secs(2 * 3600 + 5 * 60));
    assert!(long.contains('2') && long.contains('5'), "{long}");

    let running = label(&Shown::Running, Some(37));
    assert!(running.contains("37"), "{running}");
    assert_eq!(running, tr("pretranslate.label").replace("{}", "37"));
    assert!(label(&Shown::Paused, Some(37)).contains(tr("pretranslate.short_paused")));
    assert!(label(&Shown::Battery, Some(37)).contains(tr("pretranslate.short_battery")));
    assert_eq!(
        label(&Shown::Blocked("x".into()), Some(37)),
        tr("pretranslate.label_blocked")
    );
    assert_eq!(label(&Shown::Done, None), tr("pretranslate.label_done"));
    assert_eq!(
        label(&Shown::Preparing, None),
        tr("pretranslate.label_plain")
    );
    let name = accessible_name(&running, &Shown::Running);
    assert!(name.contains(tr("cmd.view.pretranslate")) && name.contains(&running));
}

#[test]
fn the_state_follows_the_snapshot_and_the_pause() {
    let snap = |status| PretranslateSnapshot {
        status,
        ..PretranslateSnapshot::default()
    };
    let h = hint();
    let running = snap(PretranslateStatus::Running);
    assert_eq!(shown(Some(&running), None, false, &h), Shown::Running);
    assert_eq!(
        shown(Some(&running), Some(PauseReason::User), false, &h),
        Shown::Paused
    );
    assert_eq!(
        shown(Some(&running), Some(PauseReason::Battery), false, &h),
        Shown::Battery
    );
    assert_eq!(
        shown(
            Some(&snap(PretranslateStatus::WaitingForeground)),
            None,
            false,
            &h
        ),
        Shown::Foreground
    );
    let blocked = snap(PretranslateStatus::Blocked(TranslateError::Unreachable(
        "refused".into(),
    )));
    let Shown::Blocked(why) = shown(Some(&blocked), None, false, &h) else {
        panic!("blocked");
    };
    assert_eq!(
        why,
        error_text(&TranslateError::Unreachable("refused".into()), &h)
    );
    assert!(state_text(&Shown::Blocked(why.clone())).contains(&why));
    assert_eq!(shown(None, None, false, &h), Shown::Preparing);
    assert_eq!(shown(None, None, true, &h), Shown::Done);
    assert_eq!(
        shown(Some(&snap(PretranslateStatus::Finished)), None, true, &h),
        Shown::Done
    );
}

#[test]
fn the_hover_text_names_the_document_pages_speed_time_state_and_project() {
    let d = Details {
        doc: Some("spec.pdf".into()),
        pages: Some((412, 1100)),
        rate: Some(1.75),
        remaining: Some(Duration::from_secs(3600 + 600)),
        shown: Shown::Running,
        project: Some((2, 5)),
        paused: false,
    };
    let text = tooltip(&d);
    for part in ["spec.pdf", "412", "1,100", "1.8", "2", "5"] {
        assert!(text.contains(part), "{part} in {text}");
    }
    assert!(text.contains(&state_text(&Shown::Running)));
    assert!(text.ends_with(tr("pretranslate.tip_click_pause")));
    let paused = tooltip(&Details { paused: true, ..d });
    assert!(paused.ends_with(tr("pretranslate.tip_click_resume")));
}

// ---- the app ----

const SENTENCES: [&str; 3] = [
    "The process reports its state to the manager.",
    "It shall do so within one hundred milliseconds.",
    "Otherwise the watchdog restarts the process.",
];

/// A PDF of `pages` pages; every page has the three sentences, the first one naming the page
/// and the document so that every text differs.
fn write_pdf(path: &Path, name: &str, pages: usize) {
    let mut b = PdfBuilder::new();
    for i in 0..pages {
        b = b.page(612.0, 792.0, |p| {
            p.text(
                72.0,
                100.0,
                12.0,
                &format!("Page {i} of {name} starts here."),
            );
            for (k, s) in SENTENCES.iter().enumerate() {
                p.text(72.0, 140.0 + 40.0 * k as f32, 12.0, s);
            }
        });
    }
    std::fs::write(path, b.build()).unwrap();
}

struct H {
    ctx: egui::Context,
    repaints: Repaints,
    state: AppState,
    log: Arc<Log>,
    time: f64,
    dir: ScratchDir,
}

impl H {
    /// A project folder with these documents (name, pages); nothing opened yet.
    fn new(name: &str, docs: &[(&str, usize)]) -> H {
        let dir = ScratchDir::new(name);
        let root = dir.0.join("project");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join(project::PROJECT_FILE), "").unwrap();
        for (doc, pages) in docs {
            write_pdf(&root.join(doc), doc, *pages);
        }
        H::with_dir(dir, Log::new())
    }

    fn with_dir(dir: ScratchDir, log: Arc<Log>) -> H {
        let ctx = egui::Context::default();
        let repaints = watch_repaints(&ctx);
        let mut state = AppState::new();
        state.translate = TranslateApp::new(fake::factory(&log));
        translate::start(&mut state, &ctx);
        state.pretranslate.options.save_interval = Duration::ZERO;
        H {
            ctx,
            repaints,
            state,
            log,
            time: 1.0,
            dir,
        }
    }

    fn root(&self) -> PathBuf {
        normalize_path(&self.dir.0.join("project"))
    }

    fn data(&self) -> PathBuf {
        project::data_dir(&self.root())
    }

    fn doc(&self, name: &str) -> PathBuf {
        self.root().join(name)
    }

    fn act(&mut self, action: Action) {
        dispatch(&mut self.state, action, &self.ctx);
    }

    fn frame_at(&mut self, at: f64) {
        self.time = at;
        let input = egui::RawInput {
            time: Some(at),
            ..Default::default()
        };
        let state = &mut self.state;
        let output = self.ctx.run_ui(input, |ui| {
            translate::tick(state, ui.ctx());
            tick(state, ui.ctx());
        });
        output.drop_without_applying_deltas();
        dispatch_queued(&mut self.state, &self.ctx);
    }

    /// Frames at the same time until `check` holds; the clock does not move.
    fn until(&mut self, what: &str, mut check: impl FnMut(&H) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            self.frame_at(self.time);
            if check(self) {
                return;
            }
            self.repaints.wait_one(what, deadline);
        }
    }

    /// Opens the project as the workspace and waits for its scan.
    fn open_project(&mut self) {
        let root = self.root();
        self.act(Action::OpenFolder(root));
        self.until("the scan", |h| {
            h.state
                .workspace
                .as_ref()
                .is_some_and(|w| w.scan.index().is_some())
                && h.state.pretranslate.has_project()
        });
    }

    fn open_tab(&mut self, name: &str) -> TabId {
        let target = OpenTarget {
            path: self.doc(name),
            page: None,
        };
        self.act(Action::OpenFiles(vec![target]));
        self.state.focus.expect("a tab")
    }

    fn passages(&self) -> Vec<String> {
        self.log
            .requests()
            .into_iter()
            .filter(|(_, r)| r.kind == TranslateKind::Passage)
            .map(|(_, r)| r.text)
            .collect()
    }

    /// Answers the held request and the `n - 1` after it; the ones after those are held.
    fn answer(&self, n: usize) {
        self.log.set(|i| {
            for _ in 0..n {
                i.feed.push_back(fake::Feed::Piece("번역".into()));
                i.feed.push_back(fake::Feed::End);
            }
        });
    }

    /// Answers the request held by the fake and stops holding the next ones.
    fn release(&self) {
        self.log.set(|i| {
            i.manual = false;
            i.feed.push_back(fake::Feed::Piece("번역".into()));
            i.feed.push_back(fake::Feed::End);
        });
    }

    fn current(&self) -> Option<PathBuf> {
        self.state.pretranslate.current_doc().map(Path::to_path_buf)
    }

    fn status(&self) -> Option<PretranslateStatus> {
        self.state.pretranslate.snapshot().map(|s| s.status.clone())
    }

    fn pages_done(&self, name: &str) -> u32 {
        self.state
            .pretranslate
            .store_of(&self.doc(name))
            .map_or(0, |s| s.read().unwrap().pages_done())
    }
}

fn settings_on_disk(h: &H) -> PretranslateSettings {
    PretranslateSettings::load(&h.data())
}

#[test]
fn background_translation_needs_a_project() {
    let dir = ScratchDir::new("pre-noproject");
    let folder = dir.0.join("plain");
    std::fs::create_dir_all(&folder).unwrap();
    write_pdf(&folder.join("a.pdf"), "a", 1);
    let mut h = H::with_dir(dir, Log::new());
    let command = crate::commands::command("view.pretranslate").expect("command");
    assert!(!(command.enabled)(&h.state));
    h.act(Action::OpenFolder(normalize_path(&folder)));
    h.until("the scan", |h| {
        h.state
            .workspace
            .as_ref()
            .is_some_and(|w| w.scan.index().is_some())
    });
    assert!(!(command.enabled)(&h.state));
    h.act(Action::TogglePretranslate);
    assert!(!h.state.pretranslate.settings.enabled);
    assert!(!project::data_dir(&folder).exists());
    // The folder becomes a project: noticed within five seconds.
    std::fs::write(folder.join(project::PROJECT_FILE), "").unwrap();
    h.frame_at(3.0);
    h.frame_at(6.5);
    assert!((command.enabled)(&h.state));
    assert!(
        crate::commands::command("view.pretranslate_clear").is_some_and(|c| (c.enabled)(&h.state))
    );
}

#[test]
fn switching_on_remembers_it_and_translates_the_focused_document() {
    let mut h = H::new("pre-on", &[("a.pdf", 2)]);
    h.open_project();
    h.open_tab("a.pdf");
    h.act(Action::TogglePretranslate);
    assert!(settings_on_disk(&h).enabled);
    // The model is loaded as for translation mode.
    h.log.wait("warm-up", |i| i.warm_ups.len() == 1);
    h.until("both pages", |h| h.pages_done("a.pdf") == 2);
    let passages = h.passages();
    assert!(passages.iter().any(|t| t == "Page 0 of a.pdf starts here."));
    assert!(passages.iter().any(|t| t == SENTENCES[0]));
    // A repeated sentence is sent once.
    assert_eq!(passages.iter().filter(|t| *t == SENTENCES[1]).count(), 1);
    h.until("finished", |h| h.current().is_none());
    // Off: no job, remembered off.
    h.act(Action::TogglePretranslate);
    assert!(!settings_on_disk(&h).enabled);
    assert!(h.current().is_none());
}

#[test]
fn a_new_start_goes_on_ten_seconds_later() {
    let mut h = H::new("pre-resume", &[("a.pdf", 1)]);
    PretranslateSettings {
        enabled: true,
        paused: false,
    }
    .save(&h.data())
    .unwrap();
    h.open_project();
    assert!(h.state.pretranslate.settings.enabled);
    let opened_at = h.time;
    h.frame_at(opened_at + 9.9);
    assert!(h.current().is_none());
    assert!(h.log.requests().is_empty());
    h.frame_at(opened_at + RESUME_DELAY + 0.1);
    h.until("translated", |h| {
        h.passages().iter().any(|t| t == SENTENCES[0])
    });
    // A document that was not open: opened in the background.
    assert!(h.state.tabs.iter().all(|(_, t)| !matches!(t, Tab::Pdf(_))));
}

#[test]
fn a_focus_on_another_document_takes_the_job_there_after_the_page() {
    let mut h = H::new("pre-focus", &[("a.pdf", 3), ("b.pdf", 3)]);
    h.open_project();
    let tab_a = h.open_tab("a.pdf");
    let tab_b = h.open_tab("b.pdf");
    h.act(Action::FocusTab(tab_a));
    h.log.set(|i| i.manual = true);
    h.act(Action::TogglePretranslate);
    h.until("the first segment", |h| !h.passages().is_empty());
    assert_eq!(h.current(), Some(h.doc("a.pdf")));
    h.act(Action::FocusTab(tab_b));
    h.frame_at(h.time);
    // Still on a.pdf: its page goes on.
    assert_eq!(h.current(), Some(h.doc("a.pdf")));
    // The page in progress is answered (its sentences and its first line) and the first
    // request on b.pdf is held, so that the job stays on b.pdf until a frame sees it there.
    // With every request answered it could finish b.pdf and go back to a.pdf between two
    // frames on a busy machine (WP-108).
    h.answer(SENTENCES.len() + 1);
    h.until("on b.pdf", |h| {
        h.current() == Some(h.doc("b.pdf")) && h.passages().iter().any(|t| t.contains("b.pdf"))
    });
    assert_eq!(h.pages_done("a.pdf"), 1);
    let passages = h.passages();
    let first_b = passages.iter().position(|t| t.contains("b.pdf"));
    let last_a = passages.iter().rposition(|t| t.contains("a.pdf"));
    assert!(
        first_b.is_some_and(|b| last_a.is_none_or(|a| a < b)),
        "{passages:?}"
    );
}

#[test]
fn the_page_being_read_reaches_the_job_after_half_a_second() {
    let mut h = H::new("pre-page", &[("a.pdf", 6)]);
    h.open_project();
    let tab = h.open_tab("a.pdf");
    h.log.set(|i| i.manual = true);
    h.act(Action::TogglePretranslate);
    h.until("the job", |h| !h.passages().is_empty());
    let order = h.state.pretranslate.order().expect("order");
    let t = h.time;
    if let Some(Tab::Pdf(pdf)) = h.state.tabs.get_mut(tab) {
        pdf.view.anchor = Location {
            page: 4,
            x: 0.0,
            y: 0.0,
        };
    }
    h.frame_at(t + 1.0);
    h.frame_at(t + 1.3);
    assert_eq!(order.current(), 0);
    h.frame_at(t + 1.5);
    assert_eq!(order.current(), 4);
    h.release();
    h.until("page 4 done", |h| {
        h.state
            .pretranslate
            .store_of(&h.doc("a.pdf"))
            .is_some_and(|s| s.read().unwrap().page_done(4))
    });
    // Page 0 (in progress), then the page being read.
    let pages: Vec<u32> = h
        .passages()
        .iter()
        .filter(|t| t.starts_with("Page "))
        .map(|t| t[5..6].parse().unwrap())
        .collect();
    assert_eq!(&pages[..2], [0, 4]);
}

#[test]
fn the_users_own_translation_comes_first() {
    let mut h = H::new("pre-busy", &[("a.pdf", 2)]);
    h.open_project();
    let tab = h.open_tab("a.pdf");
    h.until("text", |h| {
        let pdf = h.state.tabs.pdf(tab).unwrap();
        h.state.docs.get(pdf.doc).unwrap().page_text(0).is_some()
    });
    // A selection translated once; its answer is held back.
    let n = h
        .state
        .docs
        .get(h.state.tabs.pdf(tab).unwrap().doc)
        .unwrap()
        .page_text(0)
        .unwrap()
        .chars
        .len() as u32;
    if let Some(Tab::Pdf(pdf)) = h.state.tabs.get_mut(tab) {
        pdf.ui.selection.set_for_test(refdesk_core::Selection {
            anchor: refdesk_core::TextPos { page: 0, ch: 0 },
            focus: refdesk_core::TextPos { page: 0, ch: n },
        });
    }
    h.log.set(|i| i.manual = true);
    h.act(Action::TranslateSelection(tab));
    h.log.wait("the popup's request", |i| i.requests.len() == 1);
    h.act(Action::TogglePretranslate);
    h.until("waiting", |h| {
        h.status() == Some(PretranslateStatus::WaitingForeground)
    });
    assert_eq!(h.log.requests().len(), 1, "only the popup asked");
    // The popup goes: the job goes on.
    if let Some(Tab::Pdf(pdf)) = h.state.tabs.get_mut(tab) {
        pdf.ui.translate.close();
    }
    h.log.set(|i| i.manual = false);
    h.until("translated ahead", |h| h.pages_done("a.pdf") == 2);
    assert!(h.log.requests().len() > 1);

    // While the model loads, the job waits too.
    let mut h = H::new("pre-loading", &[("a.pdf", 1)]);
    h.open_project();
    h.open_tab("a.pdf");
    h.log.set(|i| i.warm_hold = true);
    h.act(Action::TogglePretranslate);
    h.until("waiting", |h| {
        h.status() == Some(PretranslateStatus::WaitingForeground)
    });
    assert!(h.log.requests().is_empty());
    h.log.set(|i| i.warm_hold = false);
    h.until("translated ahead", |h| h.pages_done("a.pdf") == 1);
}

#[test]
fn a_click_pauses_and_resumes() {
    let mut h = H::new("pre-pause", &[("a.pdf", 3)]);
    h.open_project();
    h.open_tab("a.pdf");
    h.log.set(|i| i.manual = true);
    h.act(Action::TogglePretranslate);
    h.until("the job", |h| !h.passages().is_empty());
    h.act(Action::TogglePretranslatePause);
    assert!(settings_on_disk(&h).paused);
    // The frame of the click gives the pause to the job, before the held request is answered:
    // the job is let go only then, or it could finish the document before a frame pauses it
    // on a busy machine (WP-108).
    h.frame_at(h.time);
    h.release();
    h.until("paused", |h| h.status() == Some(PretranslateStatus::Paused));
    let asked = h.log.requests().len();
    h.act(Action::TogglePretranslatePause);
    assert!(!settings_on_disk(&h).paused);
    h.until("finished", |h| h.pages_done("a.pdf") == 3);
    assert!(h.log.requests().len() > asked);
}

#[test]
fn battery_power_pauses_unless_allowed() {
    let mut h = H::new("pre-battery", &[("a.pdf", 3)]);
    h.open_project();
    h.open_tab("a.pdf");
    h.log.set(|i| i.manual = true);
    h.act(Action::TogglePretranslate);
    h.until("the job", |h| !h.passages().is_empty());
    h.state
        .pretranslate
        .on_battery
        .store(true, Ordering::Relaxed);
    // A frame gives the pause to the job before it is let go (see `a_click_pauses_and_resumes`).
    h.frame_at(h.time);
    h.release();
    h.until("paused", |h| h.status() == Some(PretranslateStatus::Paused));
    let snap = h.state.pretranslate.snapshot();
    let pause = h.state.pretranslate.pause(false);
    assert_eq!(
        shown(snap.as_deref(), pause, false, &hint()),
        Shown::Battery
    );
    // Plugged in again.
    h.state
        .pretranslate
        .on_battery
        .store(false, Ordering::Relaxed);
    h.until("finished", |h| h.pages_done("a.pdf") == 3);

    // Allowed on battery: no pause.
    let mut h = H::new("pre-battery-ok", &[("a.pdf", 2)]);
    h.state.config.translate.pretranslate_on_battery = true;
    h.state
        .pretranslate
        .on_battery
        .store(true, Ordering::Relaxed);
    h.open_project();
    h.open_tab("a.pdf");
    h.act(Action::TogglePretranslate);
    h.until("finished", |h| h.pages_done("a.pdf") == 2);
}

#[test]
fn another_model_starts_over_in_its_own_file_and_clearing_removes_them() {
    let mut h = H::new("pre-model", &[("a.pdf", 1)]);
    h.open_project();
    h.open_tab("a.pdf");
    h.act(Action::TogglePretranslate);
    h.until("written", |h| list(&h.data()).len() == 1);
    let first = list(&h.data());
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].identity, "translategemma:4b|ko");
    h.act(Action::SetTranslateModel(Some("qwen2.5:7b".into())));
    // Translation mode is off, but the new model is loaded for background translation.
    h.log.wait("the new model's warm-up", |i| {
        i.warm_ups.last().map(String::as_str) == Some("qwen2.5:7b")
    });
    h.until("translated again", |h| {
        list(&h.data())
            .iter()
            .any(|s| s.identity == "qwen2.5:7b|ko" && s.pages_done == 1)
    });
    // The first model's file is still there.
    assert_eq!(list(&h.data()).len(), 2);
    assert!(h.passages().len() >= 2 * 4);
    assert!(
        h.log
            .requests()
            .iter()
            .any(|(m, r)| m == "qwen2.5:7b" && r.text == SENTENCES[2])
    );

    // Clearing asks first.
    h.act(Action::TogglePretranslate);
    h.act(Action::ClearPretranslations { confirmed: false });
    assert!(h.state.pretranslate.confirm_clear);
    assert_eq!(list(&h.data()).len(), 2);
    h.act(Action::CancelClearPretranslations);
    assert!(!h.state.pretranslate.confirm_clear);
    h.act(Action::ClearPretranslations { confirmed: true });
    h.until("cleared", |h| {
        h.state.pretranslate.clearing.is_none() && list(&h.data()).is_empty()
    });
    // The settings stay.
    assert!(PretranslateSettings::path(&h.data()).exists());
}

/// The count of the finished documents asks for the frame that shows it: after the last document
/// nothing else does.
#[test]
fn the_count_of_finished_documents_wakes_the_app() {
    let mut h = H::new("pre-count", &[("a.pdf", 1)]);
    // Without a workspace no scan or watcher asks for frames.
    h.state.pretranslate.project = Some(Project {
        root: h.root(),
        data: h.data(),
    });
    // Past the frames egui asks for at the start.
    for _ in 0..10 {
        h.frame_at(h.time);
    }
    refresh_progress(&mut h.state, &h.ctx);
    assert_eq!(h.state.pretranslate.progress, None);
    h.repaints.wait_one("the count", Instant::now() + TIMEOUT);
    h.frame_at(h.time);
    assert_eq!(h.state.pretranslate.progress, Some((0, 0)));
}

#[test]
fn translation_mode_off_keeps_the_model_while_background_translation_is_on() {
    let mut h = H::new("pre-release", &[("a.pdf", 1)]);
    h.open_project();
    h.open_tab("a.pdf");
    h.act(Action::ToggleTranslateMode);
    h.act(Action::TogglePretranslate);
    h.act(Action::ToggleTranslateMode);
    assert!(h.log.get(|i| i.releases.is_empty()));
    h.until("translated", |h| h.pages_done("a.pdf") == 1);
    // Both off: the model goes.
    h.act(Action::TogglePretranslate);
    assert_eq!(h.log.get(|i| i.releases.len()), 1);
    assert_eq!(h.state.translate.readiness, Readiness::Off);
}

#[test]
fn the_status_bar_shows_the_progress_and_a_click_pauses() {
    let mut h = H::new("pre-status", &[("a.pdf", 2)]);
    h.open_project();
    h.open_tab("a.pdf");
    h.act(Action::TogglePretranslate);
    h.until("translated", |h| h.pages_done("a.pdf") == 2);
    h.ctx.enable_accesskit();
    let input = egui::RawInput {
        time: Some(h.time),
        ..Default::default()
    };
    let mut queue = Vec::new();
    let state = &mut h.state;
    let output = h.ctx.run_ui(input, |ui| {
        crate::panels::status_bar::show(ui, state, state.focus, &mut queue);
    });
    let names: Vec<String> = output
        .platform_output
        .accesskit_update
        .clone()
        .map(|u| u.nodes)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(_, n)| n.label().map(str::to_owned))
        .collect();
    output.drop_without_applying_deltas();
    assert!(
        names
            .iter()
            .any(|n| n.starts_with(tr("cmd.view.pretranslate"))),
        "{names:?}"
    );
}

#[test]
fn the_new_commands_follow_translation_mode_in_the_view_menu() {
    let view: Vec<&str> = crate::commands::in_menu(crate::commands::MenuGroup::View)
        .map(|c| c.id)
        .collect();
    let at = view
        .iter()
        .position(|id| *id == "view.translate_mode")
        .unwrap();
    assert_eq!(view[at + 1], "view.pretranslate");
    assert_eq!(view[at + 2], "view.pretranslate_clear");
    for id in ["view.pretranslate", "view.pretranslate_clear"] {
        let c = crate::commands::command(id).unwrap();
        assert!(c.shortcut.is_none());
        assert_ne!(tr(c.name_key), "???");
    }
}

#[test]
fn the_stores_a_popup_reads_are_those_of_the_open_documents() {
    let mut h = H::new("pre-lookup", &[("a.pdf", 1)]);
    h.open_project();
    let tab = h.open_tab("a.pdf");
    h.act(Action::TogglePretranslate);
    h.until("translated", |h| h.pages_done("a.pdf") == 1);
    let doc = h
        .state
        .docs
        .get(h.state.tabs.pdf(tab).unwrap().doc)
        .unwrap()
        .clone();
    let pre = h.state.pretranslate.lookup().resolve(doc.path());
    let (_, store) = pre.doc.expect("a store for the open document");
    let text = doc.page_text(0).unwrap();
    let seg = segments(&text)
        .into_iter()
        .find(|s| s.text == SENTENCES[0])
        .unwrap();
    let st = store.read().unwrap();
    assert_eq!(
        st.get(0, seg.chars.clone(), text_hash(&seg.text)),
        Some(fake::answer(&TranslateRequest::passage(SENTENCES[0])).as_str())
    );
    assert_eq!(st.identity(), "translategemma:4b|ko");
}
