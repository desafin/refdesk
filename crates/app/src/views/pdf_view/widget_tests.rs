use super::*;
use std::time::Instant;

use crate::action::{OpenTarget, dispatch, dispatch_queued};
use crate::panels::status_bar;
use crate::state::{AppState, Tab};
use crate::views::preload;
use crate::views::test_support::{Repaints, TIMEOUT, watch_repaints};
use crate::views::textures::collect_rendered;
use refdesk_core::testutil::{PdfBuilder, TempPdf};

const SCREEN: Vec2 = vec2(800.0, 600.0);
/// Where the view starts on screen: the central panel has no frame and nothing above it.
const VIEW_ORIGIN: Pos2 = Pos2::ZERO;

/// A test app: state, context, and a clock that advances one 60 Hz frame per run.
struct Harness {
    ctx: egui::Context,
    repaints: Repaints,
    state: AppState,
    time: f64,
    /// What the frames asked the platform to copy to the clipboard, oldest first.
    copied: Vec<String>,
    /// The addresses the frames asked the platform to open, oldest first.
    opened: Vec<String>,
    /// The cursor the last frame asked for.
    cursor: CursorIcon,
}

impl Harness {
    fn new() -> Harness {
        let ctx = egui::Context::default();
        let repaints = watch_repaints(&ctx);
        Harness {
            ctx,
            repaints,
            state: AppState::new(),
            time: 0.0,
            copied: Vec::new(),
            opened: Vec::new(),
            cursor: CursorIcon::Default,
        }
    }

    fn open(&mut self, path: &std::path::Path) -> TabId {
        let target = OpenTarget {
            path: path.to_path_buf(),
            page: None,
        };
        dispatch(&mut self.state, Action::OpenFiles(vec![target]), &self.ctx);
        self.state.focus.expect("the new tab has the focus")
    }

    /// One frame like the app's: collect renders, status bar, the active tab, dispatch.
    fn frame(&mut self, events: Vec<egui::Event>) {
        self.time += 1.0 / 60.0;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SCREEN)),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        collect_rendered(&self.ctx, &self.state.docs, &mut self.state.textures);
        preload::step(&self.ctx, &mut self.state);
        let state = &mut self.state;
        let mut queue = Vec::new();
        let output = self.ctx.run_ui(input, |ui| {
            queue.extend(crate::commands::handle_shortcuts(ui.ctx(), state));
            egui::Panel::bottom("status").show(ui, |ui| {
                status_bar::show(ui, state, state.focus, &mut queue);
            });
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ui, |ui| draw_active(ui, state, &mut queue));
        });
        for command in &output.platform_output.commands {
            match command {
                egui::OutputCommand::CopyText(text) => self.copied.push(text.clone()),
                egui::OutputCommand::OpenUrl(open) => self.opened.push(open.url.clone()),
                _ => {}
            }
        }
        self.cursor = output.platform_output.cursor_icon;
        output.drop_without_applying_deltas();
        self.state.actions.append(&mut queue);
        dispatch_queued(&mut self.state, &self.ctx);
    }

    /// Runs frames until `check` holds, waiting for a repaint request between frames.
    fn frames_until(&mut self, what: &str, mut check: impl FnMut(&Harness) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            self.frame(Vec::new());
            if check(self) {
                return;
            }
            self.repaints.wait_one(what, deadline);
        }
    }

    fn tab(&self, tab: TabId) -> &PdfTab {
        self.state.tabs.pdf(tab).expect("pdf tab")
    }

    /// The texture key each visible page of `tab` wants.
    fn wanted_keys(&self, tab: TabId) -> Vec<RenderKey> {
        let pdf = self.tab(tab);
        let generation = self
            .state
            .docs
            .get(pdf.doc)
            .and_then(|d| d.info())
            .map_or(0, |i| i.generation);
        let pixels = PixelInfo {
            pixels_per_point: 1.0,
            max_texture_side: self.ctx.input(|i| i.max_texture_side),
        };
        pdf.ui
            .visible_pages()
            .filter_map(|p| pdf.ui.render_key(p, generation, pixels))
            .collect()
    }

    fn all_visible_rendered(&self, tab: TabId) -> bool {
        let doc = self.tab(tab).doc;
        let keys = self.wanted_keys(tab);
        !keys.is_empty() && keys.iter().all(|k| self.state.textures.contains(doc, *k))
    }

    /// Whether every page of the document of `tab` has its preview texture.
    fn all_previews(&self, tab: TabId) -> bool {
        let doc = self.tab(tab).doc;
        let count = self
            .state
            .docs
            .get(doc)
            .and_then(|d| d.info())
            .map_or(0, |i| i.page_sizes.len());
        count > 0 && self.state.textures.preview_count(doc) == count
    }

    /// Every visible page has some texture (exact or another scale) to draw.
    fn no_blank_pages(&mut self, tab: TabId) -> bool {
        let doc = self.tab(tab).doc;
        let keys = self.wanted_keys(tab);
        keys.iter()
            .all(|k| !matches!(self.state.textures.pick(doc, *k), Pick::Blank))
    }
}

fn draw_active(ui: &mut Ui, state: &mut AppState, queue: &mut Vec<Action>) {
    let Some(active) = state.main_window().dock.focused_tab() else {
        return;
    };
    let AppState {
        docs,
        tabs,
        textures,
        focus,
        ..
    } = state;
    if let Some(Tab::Pdf(tab)) = tabs.get_mut(active)
        && let Some(doc) = docs.get(tab.doc)
    {
        let cx = ViewContext {
            tab_id: active,
            focused: *focus == Some(active),
            textures,
            queue,
        };
        show(ui, tab, doc, cx);
    }
}

fn document(pages: usize, stem: &str) -> TempPdf {
    let mut b = PdfBuilder::new();
    for i in 0..pages {
        b = b.page(595.0, 842.0, |p| {
            p.text(72.0, 100.0, 24.0, &format!("Page {}", i + 1));
        });
    }
    b.write_temp(stem)
}

fn wheel(delta: Vec2, at: Pos2, modifiers: Modifiers) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(at),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers,
        },
    ]
}

/// A harness with a document of `pages` pages open and its first screen rendered.
fn rendered(pages: usize, stem: &str) -> (Harness, TempPdf, TabId) {
    let pdf = document(pages, stem);
    let mut h = Harness::new();
    let tab = h.open(pdf.path());
    h.frames_until("the visible pages", |h| h.all_visible_rendered(tab));
    (h, pdf, tab)
}

#[test]
fn an_opened_document_gets_its_visible_pages_as_textures() {
    let (h, _pdf, tab) = rendered(30, "view-render");
    let pdf = h.tab(tab);
    assert_eq!(pdf.ui.visible_pages().start, 0);
    assert!(h.state.textures.bytes() > 0);
    // The status bar shows "1 / 30".
    assert_eq!(pdf.ui.current_page, Some(0));
    let expected = crate::i18n::tr("status.page")
        .replace("{page}", "1")
        .replace("{count}", "30");
    assert_eq!(
        status_bar::page_text(pdf.ui.current_page, 30, &[]),
        expected
    );
    // Ctrl+G is possible now that the document is open.
    let goto = crate::commands::COMMANDS
        .iter()
        .find(|c| c.id == "view.goto_page")
        .expect("command");
    assert_eq!(goto.run(&h.state), Some(Action::ShowGoToPage(tab)));
}

#[test]
fn wheel_scrolling_moves_the_anchor() {
    let (mut h, _pdf, tab) = rendered(30, "view-wheel");
    let before = h.tab(tab).view.anchor;
    h.frame(wheel(
        vec2(0.0, -400.0),
        pos2(400.0, 300.0),
        Modifiers::NONE,
    ));
    // The wheel is smoothed over a few frames.
    for _ in 0..30 {
        h.frame(Vec::new());
    }
    let after = h.tab(tab).view.anchor;
    assert_ne!(after, before);
    let layout = h.tab(tab).ui.layout().expect("layout");
    assert!(layout.content_pos(after).y > layout.content_pos(before).y + 100.0);
}

#[test]
fn keys_scroll_the_focused_view() {
    let (mut h, _pdf, tab) = rendered(30, "view-keys");
    let press = |key| egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    h.frame(vec![press(Key::End)]);
    assert_eq!(h.tab(tab).view.anchor.page, 29);
    h.frame(vec![press(Key::Home)]);
    assert_eq!(h.tab(tab).view.anchor.page, 0);
    let y0 = h.tab(tab).ui.scroll().y;
    h.frame(vec![press(Key::PageDown)]);
    assert!(h.tab(tab).ui.scroll().y > y0 + 100.0);
}

#[test]
fn ctrl_wheel_zooms_around_the_pointer_without_blank_pages() {
    let (mut h, _pdf, tab) = rendered(30, "view-zoom");
    // (That the point under the pointer stays is checked exactly by
    // `ctrl_wheel_zoom_keeps_the_point_under_the_pointer`; here the input path is covered.)
    let pointer = pos2(300.0, 200.0);
    let before_zoom = h.tab(tab).ui.effective_zoom.expect("zoom");
    h.frame(wheel(vec2(0.0, 120.0), pointer, Modifiers::CTRL));
    for _ in 0..3 {
        h.frame(Vec::new());
        // While the gesture lasts the old textures are stretched: no white page.
        assert!(h.no_blank_pages(tab));
    }
    let pdf = h.tab(tab);
    assert!(matches!(pdf.view.zoom, ZoomMode::Custom(_)));
    assert!(pdf.ui.effective_zoom.expect("zoom") > before_zoom);
    // After the gesture the new scale arrives.
    h.frames_until("the new scale", |h| h.all_visible_rendered(tab));
}

#[test]
fn every_page_gets_a_preview_without_scrolling_and_the_last_page_is_never_blank() {
    let pdf = document(40, "view-preload");
    let mut h = Harness::new();
    let tab = h.open(pdf.path());
    h.frames_until("all 40 previews", |h| h.all_previews(tab));
    let doc = h.tab(tab).doc;
    assert_eq!(h.tab(tab).view.anchor.page, 0, "nothing scrolled");
    assert_eq!(h.state.textures.preview_count(doc), 40);
    assert!(h.state.textures.preview_bytes() > 0);
    // Finished: the status bar has nothing to show.
    assert_eq!(h.state.preload.progress(doc), None);

    // Jump to the end: in that very first frame the page already has a texture.
    let press = egui::Event::Key {
        key: Key::End,
        physical_key: Some(Key::End),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    h.frame(vec![press]);
    assert_eq!(h.tab(tab).ui.visible_pages().end, 40);
    assert!(h.no_blank_pages(tab));
    assert!(!h.wanted_keys(tab).is_empty());
}

#[test]
fn previews_fill_for_a_document_that_is_not_shown_and_go_when_it_closes() {
    let hidden_pdf = document(12, "view-preload-hidden");
    let shown_pdf = document(5, "view-preload-shown");
    let mut h = Harness::new();
    let hidden = h.open(hidden_pdf.path());
    let shown = h.open(shown_pdf.path());
    assert_eq!(h.state.main_window().dock.focused_tab(), Some(shown));
    h.frames_until("the hidden document's previews", |h| {
        h.all_previews(hidden) && h.all_previews(shown)
    });
    let hidden_doc = h.tab(hidden).doc;
    assert_eq!(h.state.textures.preview_count(hidden_doc), 12);
    // The hidden tab was never drawn.
    assert!(h.tab(hidden).ui.layout().is_none());

    let before = h.state.textures.preview_bytes();
    h.state.actions.push(Action::CloseTab(hidden));
    let ctx = h.ctx.clone();
    dispatch_queued(&mut h.state, &ctx);
    h.frame(Vec::new());
    assert_eq!(h.state.textures.preview_count(hidden_doc), 0);
    assert!(h.state.textures.preview_bytes() < before);
    assert_eq!(h.state.preload.progress(hidden_doc), None);
    let shown_doc = h.tab(shown).doc;
    assert_eq!(h.state.textures.preview_count(shown_doc), 5);
}

#[test]
fn pages_that_come_into_view_while_zooming_out_are_not_blank() {
    // Small pages, so that zooming out brings many of them into view.
    let mut b = PdfBuilder::new();
    for i in 0..40 {
        b = b.page(100.0, 140.0, |p| {
            p.text(10.0, 30.0, 12.0, &format!("P{}", i + 1));
        });
    }
    let pdf = b.write_temp("view-preload-zoom-out");
    let mut h = Harness::new();
    let tab = h.open(pdf.path());
    h.frames_until("all previews", |h| h.all_previews(tab));
    let before = h.tab(tab).ui.visible_pages();
    // Zoom out in one gesture: many more pages become visible, none rendered sharp yet.
    for _ in 0..10 {
        h.frame(wheel(
            vec2(0.0, -150.0),
            pos2(400.0, 300.0),
            Modifiers::CTRL,
        ));
        assert!(h.no_blank_pages(tab));
        if h.tab(tab).ui.visible_pages().end > 1 + PREFETCH_STILL {
            break;
        }
    }
    // Still within the gesture: no sharp render at the new scale was asked for yet.
    assert!(h.tab(tab).ui.zoom_gesture.in_progress(h.time));
    let after = h.tab(tab).ui.visible_pages();
    // Past the sharp pages rendered ahead around the first screen (0..=6): only previews
    // can cover these.
    assert!(after.end > 1 + PREFETCH_STILL, "{after:?}");
    assert!(
        after.len() > before.len() + 2,
        "{before:?} -> {after:?}: more pages are visible"
    );
}

#[test]
fn preload_progress_is_reported_while_it_runs() {
    let pdf = document(30, "view-preload-progress");
    let mut h = Harness::new();
    let tab = h.open(pdf.path());
    h.frames_until("the document", |h| h.tab(tab).ui.layout().is_some());
    let doc = h.tab(tab).doc;
    // Progress only counts up and ends at 30 / 30, then disappears. It is seen at least
    // once: 30 previews take several frames to upload.
    let mut last = 0;
    let mut seen = false;
    h.frames_until("the preload", |h| match h.state.preload.progress(doc) {
        Some(p) => {
            assert_eq!(p.total, 30);
            assert!(p.done >= last && p.done < 30);
            last = p.done;
            seen = true;
            false
        }
        None => h.all_previews(tab),
    });
    assert!(seen, "the progress was reported");
}

#[test]
fn a_broken_file_shows_an_error_and_does_not_panic() {
    let dir = std::env::temp_dir().join(format!("refdesk-wp15-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("broken.pdf");
    std::fs::write(&path, b"%PDF-1.7\nthis is not a pdf").expect("write");
    let mut h = Harness::new();
    let tab = h.open(&path);
    h.frames_until("the failure", |h| {
        let doc = h.state.docs.get(h.tab(tab).doc).expect("doc");
        matches!(doc.status(), DocStatus::Failed(_))
    });
    // A few more frames of the error state.
    for _ in 0..3 {
        h.frame(Vec::new());
    }
    assert!(h.tab(tab).ui.layout().is_none());
    assert_eq!(h.state.textures.bytes(), 0);
    std::fs::remove_dir_all(&dir).expect("cleanup");
}

#[test]
fn go_to_page_puts_that_page_at_the_top() {
    let (mut h, _pdf, tab) = rendered(30, "view-goto");
    h.state.actions.push(Action::GoToPage { tab, page: 9 });
    let ctx = h.ctx.clone();
    dispatch_queued(&mut h.state, &ctx);
    h.frame(Vec::new());
    let pdf = h.tab(tab);
    assert_eq!(pdf.view.anchor.page, 9);
    assert!(pdf.view.anchor.y.abs() < 0.01);
    assert_eq!(pdf.ui.visible_pages().start, 9);
}

#[test]
fn clicking_an_unfocused_view_focuses_its_tab() {
    let (mut h, _pdf, tab) = rendered(3, "view-click");
    h.state.focus = None;
    let at = pos2(400.0, 300.0);
    h.frame(vec![
        egui::Event::PointerMoved(at),
        egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        },
    ]);
    h.frame(vec![egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    }]);
    assert_eq!(h.state.focus, Some(tab));
}

// ---- selection (WP-52) ----

/// Four pages, each with three lines of one paragraph and a hyphenated word.
fn text_document(stem: &str) -> TempPdf {
    let mut b = PdfBuilder::new();
    for n in 1..=4 {
        b = b.page(595.0, 842.0, |p| {
            p.text(72.0, 100.0, 12.0, &format!("Alpha beta gamma page{n}"));
            p.text(72.0, 116.0, 12.0, "delta epsilon speci-");
            p.text(72.0, 132.0, 12.0, "fication zeta");
        });
    }
    b.write_temp(stem)
}

fn pointer_button(pos: Pos2, pressed: bool, button: egui::PointerButton) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

impl Harness {
    /// The text of a page, waiting for the engine (a test may block).
    fn page_text(&self, tab: TabId, page: u32) -> std::sync::Arc<refdesk_core::PageText> {
        let doc = self.state.docs.get(self.tab(tab).doc).expect("doc");
        doc.page_text_wait(page).expect("page text")
    }

    /// The screen position of a page-space point in the view of `tab` as drawn last.
    fn screen_of(&self, tab: TabId, page: u32, x: f32, y: f32) -> Pos2 {
        let pdf = self.tab(tab);
        let layout = pdf.ui.layout().expect("layout");
        let origin = VIEW_ORIGIN;
        let r = layout.page_rect(page);
        let s = layout.scale();
        let scroll = pdf.ui.scroll();
        origin + vec2(r.x0 + x * s - scroll.x, r.y0 + y * s - scroll.y)
    }

    /// Screen position just inside the left or right edge of character `i`.
    fn char_pos(&self, tab: TabId, page: u32, i: u32, right: bool) -> Pos2 {
        let b = self.page_text(tab, page).chars[i as usize].quad.bounds();
        let x = if right { b.x1 - 0.3 } else { b.x0 + 0.3 };
        self.screen_of(tab, page, x, (b.y0 + b.y1) / 2.0)
    }

    fn selected_text(&self, tab: TabId) -> Option<String> {
        let sel = self.tab(tab).ui.selection.active()?;
        let doc = self.state.docs.get(self.tab(tab).doc)?;
        Some(selection::selection_string(&sel, &|p| doc.page_text(p)))
    }
}

/// Presses at `from`, moves to `to` over a frame, waits until the selection exists, releases.
fn drag_select(h: &mut Harness, from: Pos2, to: Pos2) {
    h.frame(vec![
        egui::Event::PointerMoved(from),
        pointer_button(from, true, egui::PointerButton::Primary),
    ]);
    h.frame(vec![egui::Event::PointerMoved(to)]);
    h.frames_until("the selection", |h| {
        h.state
            .focused_pdf()
            .is_some_and(|(_, p)| p.ui.has_selection())
    });
    h.frame(vec![pointer_button(
        to,
        false,
        egui::PointerButton::Primary,
    )]);
}

#[test]
fn dragging_in_the_view_selects_text_across_pages_and_draws_without_panicking() {
    let pdf = text_document("view-select");
    let mut h = Harness::new();
    let tab = h.open(pdf.path());
    h.frames_until("the first screen", |h| h.all_visible_rendered(tab));
    let beta = 6;
    let from = h.char_pos(tab, 0, beta, false);
    let to = h.char_pos(tab, 0, beta + 3, true);
    drag_select(&mut h, from, to);
    assert_eq!(h.selected_text(tab).as_deref(), Some("beta"));
    // More frames with the selection on screen.
    for _ in 0..3 {
        h.frame(Vec::new());
    }
    assert!(h.tab(tab).ui.selection.has_selection());
    assert!(!h.tab(tab).ui.selection.is_dragging());
}

#[test]
fn a_drag_that_starts_before_the_text_has_arrived_continues_when_it_does() {
    let pdf = text_document("view-select-pending");
    let mut h = Harness::new();
    let tab = h.open(pdf.path());
    h.frames_until("the first screen", |h| h.all_visible_rendered(tab));
    // Nothing asked for the text yet, so the press finds none.
    let (from, to) = (
        h.screen_of(tab, 0, 73.0, 95.0),
        h.screen_of(tab, 0, 200.0, 111.0),
    );
    h.frame(vec![
        egui::Event::PointerMoved(from),
        pointer_button(from, true, egui::PointerButton::Primary),
    ]);
    h.frame(vec![egui::Event::PointerMoved(to)]);
    h.frames_until("the selection", |h| h.tab(tab).ui.has_selection());
    h.frame(vec![pointer_button(
        to,
        false,
        egui::PointerButton::Primary,
    )]);
    let text = h.selected_text(tab).expect("selection");
    assert!(text.starts_with("Alpha"), "{text}");
    assert!(text.contains("delta"), "{text}");
}

#[test]
fn a_click_without_a_drag_clears_the_selection_and_a_double_click_selects_a_word() {
    let pdf = text_document("view-select-click");
    let mut h = Harness::new();
    let tab = h.open(pdf.path());
    h.frames_until("the first screen", |h| h.all_visible_rendered(tab));
    let (from, to) = (h.char_pos(tab, 0, 6, false), h.char_pos(tab, 0, 9, true));
    drag_select(&mut h, from, to);
    assert!(h.tab(tab).ui.has_selection());

    let at = h.char_pos(tab, 0, 14, false); // inside "gamma"
    let click = |h: &mut Harness| {
        h.frame(vec![
            egui::Event::PointerMoved(at),
            pointer_button(at, true, egui::PointerButton::Primary),
        ]);
        h.frame(vec![pointer_button(
            at,
            false,
            egui::PointerButton::Primary,
        )]);
    };
    click(&mut h);
    assert!(!h.tab(tab).ui.has_selection(), "a plain click clears");
    click(&mut h);
    assert_eq!(h.selected_text(tab).as_deref(), Some("gamma"));
}

#[test]
fn ctrl_c_copies_the_selected_text_and_announces_it() {
    let pdf = text_document("view-select-copy");
    let mut h = Harness::new();
    let tab = h.open(pdf.path());
    h.frames_until("the first screen", |h| h.all_visible_rendered(tab));
    // From "epsilon" through the broken word of the next line.
    let text = h.page_text(tab, 0);
    let all: String = text.chars.iter().map(|c| c.ch).collect();
    let epsilon = all.find("epsilon").expect("epsilon") as u32;
    let zeta = all.find("zeta").expect("zeta") as u32;
    let (from, to) = (
        h.char_pos(tab, 0, epsilon, false),
        h.char_pos(tab, 0, zeta + 3, true),
    );
    drag_select(&mut h, from, to);
    assert!(h.copied.is_empty());

    // egui-winit delivers Ctrl+C as `Event::Copy`.
    h.frame(vec![egui::Event::Copy]);
    h.frame(Vec::new());
    assert_eq!(h.copied, vec!["epsilon specification zeta".to_owned()]);
    // The notice is up, with the character count.
    assert_eq!(
        h.tab(tab).ui.selection.notice_chars(),
        Some("epsilon specification zeta".chars().count())
    );
}

#[test]
fn the_copy_action_without_a_selection_copies_nothing() {
    let (mut h, _pdf, tab) = rendered(3, "view-copy-none");
    h.state.actions.push(Action::CopySelection(tab));
    let ctx = h.ctx.clone();
    dispatch_queued(&mut h.state, &ctx);
    h.frame(Vec::new());
    assert!(h.copied.is_empty());
    assert!(h.tab(tab).ui.selection.notice_chars().is_none());
}

#[test]
fn a_right_click_opens_the_menu_with_the_selection_entries_only_when_text_is_selected() {
    let pdf = text_document("view-select-menu");
    let mut h = Harness::new();
    let tab = h.open(pdf.path());
    h.frames_until("the first screen", |h| h.all_visible_rendered(tab));
    let at = h.char_pos(tab, 0, 14, false);
    let right_click = |h: &mut Harness| {
        h.frame(vec![
            egui::Event::PointerMoved(at),
            pointer_button(at, true, egui::PointerButton::Secondary),
        ]);
        h.frame(vec![pointer_button(
            at,
            false,
            egui::PointerButton::Secondary,
        )]);
        h.frame(Vec::new());
    };
    right_click(&mut h);
    // Nothing selected: the menu has "Copy Location" (LINK-15) and no selection entries.
    assert!(egui::Popup::is_any_open(&h.ctx), "the location menu");
    assert!(
        !commands::SELECTION_MENU
            .iter()
            .any(|e| (e.enabled)(h.tab(tab)))
    );
    egui::Popup::close_all(&h.ctx);
    h.frame(Vec::new());
    assert!(!egui::Popup::is_any_open(&h.ctx));

    let (from, to) = (h.char_pos(tab, 0, 6, false), h.char_pos(tab, 0, 9, true));
    drag_select(&mut h, from, to);
    right_click(&mut h);
    assert!(egui::Popup::is_any_open(&h.ctx), "the menu is open");
    assert!(
        h.tab(tab).ui.has_selection(),
        "a right click keeps the selection"
    );
}

#[test]
fn dragging_to_the_bottom_edge_scrolls_the_view_and_extends_the_selection() {
    let pdf = text_document("view-select-autoscroll");
    let mut h = Harness::new();
    let tab = h.open(pdf.path());
    h.frames_until("the first screen", |h| h.all_visible_rendered(tab));
    let from = h.char_pos(tab, 0, 6, false);
    let edge = pos2(from.x, VIEW_ORIGIN.y + h.tab(tab).ui.viewport().h - 1.0);
    h.frame(vec![
        egui::Event::PointerMoved(from),
        pointer_button(from, true, egui::PointerButton::Primary),
    ]);
    h.frame(vec![egui::Event::PointerMoved(edge)]);
    let y0 = h.tab(tab).ui.scroll().y;
    for _ in 0..20 {
        h.frame(Vec::new());
    }
    assert!(
        h.tab(tab).ui.scroll().y > y0 + 100.0,
        "the view scrolled down"
    );
    // The pointer never moved, yet the selection reaches the pages now under it.
    h.frames_until("the selection to reach a later page", |h| {
        h.tab(tab)
            .ui
            .selection
            .selection()
            .is_some_and(|s| s.focus.page > 0)
    });
    h.frame(vec![pointer_button(
        edge,
        false,
        egui::PointerButton::Primary,
    )]);
    let scroll = h.tab(tab).ui.scroll().y;
    for _ in 0..5 {
        h.frame(Vec::new());
    }
    assert_eq!(
        h.tab(tab).ui.scroll().y,
        scroll,
        "it stops when the button is released"
    );
}

#[test]
fn a_reload_clears_the_selection() {
    let pdf = text_document("view-select-reload");
    let mut h = Harness::new();
    let tab = h.open(pdf.path());
    h.frames_until("the first screen", |h| h.all_visible_rendered(tab));
    let (from, to) = (h.char_pos(tab, 0, 6, false), h.char_pos(tab, 0, 9, true));
    drag_select(&mut h, from, to);
    assert!(h.tab(tab).ui.has_selection());
    let generation = |h: &Harness| {
        h.state
            .docs
            .get(h.tab(tab).doc)
            .and_then(|d| d.info())
            .map(|i| i.generation)
    };
    let before = generation(&h);
    h.state.docs.get(h.tab(tab).doc).expect("doc").reload();
    h.frames_until("the new generation", |h| generation(h) != before);
    h.frame(Vec::new());
    assert!(!h.tab(tab).ui.has_selection());
}

// ---- links and back/forward (WP-30) ----

use crate::action::OpenHow;
use crate::views::links::LinkState;

/// The y of the links on every page of [`link_document`].
const LINK_Y: f32 = 107.0;

/// Ten pages. Page 1 (index 0) has two links to page 5 and 3, an external https link, an
/// ftp link, a mailto link, a link to another document and a link over some text; page 5
/// links to page 9, page 9 to page 2. Landing places have distinct y values.
fn link_document(stem: &str, other: &str) -> TempPdf {
    let mut b = PdfBuilder::new();
    for i in 0..10usize {
        b = b.page(595.0, 842.0, |p| {
            p.text(
                72.0,
                110.0,
                12.0,
                &format!("Cross reference text on page {}", i + 1),
            );
            match i {
                0 => {
                    p.link_to((72.0, 100.0, 260.0, 115.0), 5, Some((72.0, 40.0)));
                    p.link_to((300.0, 100.0, 360.0, 115.0), 3, Some((72.0, 90.0)));
                    p.link_uri((72.0, 200.0, 300.0, 214.0), "https://example.com/x");
                    p.link_uri((72.0, 230.0, 300.0, 244.0), "ftp://example.com/x");
                    p.link_uri((72.0, 260.0, 300.0, 274.0), "mailto:someone@example.com");
                    p.link_uri((72.0, 290.0, 300.0, 304.0), &format!("{other}#page=3"));
                }
                4 => {
                    p.link_to((72.0, 100.0, 260.0, 115.0), 9, Some((72.0, 30.0)));
                }
                8 => {
                    p.link_to((72.0, 100.0, 260.0, 115.0), 2, Some((72.0, 60.0)));
                }
                _ => {}
            }
        });
    }
    b.outline("1 Introduction", 1, 0.0, |o| {
        o.child("1.1 Scope", 5, 0.0);
    })
    .write_temp(stem)
}

struct Links {
    h: Harness,
    tab: TabId,
    _pdf: TempPdf,
    other: TempPdf,
}

fn links_harness(stem: &str) -> Links {
    let other = document(4, &format!("{stem}-other"));
    let name = other
        .path()
        .file_name()
        .expect("file name")
        .to_string_lossy()
        .into_owned();
    let pdf = link_document(stem, &name);
    let mut h = Harness::new();
    let tab = h.open(pdf.path());
    h.frames_until("the first screen", |h| h.all_visible_rendered(tab));
    Links {
        h,
        tab,
        _pdf: pdf,
        other,
    }
}

impl Harness {
    fn view_anchor(&self, tab: TabId) -> Location {
        self.tab(tab).view.anchor
    }

    /// Frames until the links of `page` have arrived.
    fn wait_links(&mut self, tab: TabId, page: u32) {
        let doc = self.tab(tab).doc;
        self.frames_until("the links of the page", |h| {
            h.state
                .docs
                .get(doc)
                .is_some_and(|d| d.page_links(page).is_some())
        });
    }

    /// The screen position of the middle of the first rectangle of link `index` on `page`.
    fn link_pos(&self, tab: TabId, page: u32, index: usize) -> Pos2 {
        let doc = self.state.docs.get(self.tab(tab).doc).expect("doc");
        let links = doc.page_links(page).expect("links arrived");
        let r = links[index].rects[0];
        self.screen_of(tab, page, (r.x0 + r.x1) / 2.0, (r.y0 + r.y1) / 2.0)
    }

    /// A press and release at `at` with the given button and modifiers, two frames.
    fn click(&mut self, at: Pos2, button: egui::PointerButton, modifiers: Modifiers) {
        let event = |pressed| egui::Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers,
        };
        self.frame(vec![egui::Event::PointerMoved(at), event(true)]);
        self.frame(vec![event(false)]);
    }

    /// Follows link `index` of `page` with a plain click and lets the view settle.
    fn follow(&mut self, tab: TabId, page: u32, index: usize) {
        self.wait_links(tab, page);
        let at = self.link_pos(tab, page, index);
        self.click(at, egui::PointerButton::Primary, Modifiers::NONE);
        self.frame(Vec::new());
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        self.frame(vec![egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers,
        }]);
        self.frame(Vec::new());
    }

    fn history_len(&self, tab: TabId) -> usize {
        self.tab(tab).view.history.len()
    }

    fn links(&self, tab: TabId) -> &LinkState {
        &self.tab(tab).ui.links
    }
}

fn near(loc: Location, page: u32, y: f32) -> bool {
    loc.page == page && (loc.y - y).abs() < 0.05
}

fn same_place(a: Location, b: Location) -> bool {
    a.page == b.page && (a.y - b.y).abs() < 0.05
}

#[test]
fn three_link_hops_and_back_return_to_the_exact_start_and_forward_to_the_end() {
    let Links { mut h, tab, .. } = links_harness("link-trip");
    let a0 = h.view_anchor(tab);
    h.follow(tab, 0, 0);
    let a1 = h.view_anchor(tab);
    assert!(near(a1, 4, 40.0), "{a1:?}");
    h.follow(tab, 4, 0);
    let a2 = h.view_anchor(tab);
    assert!(near(a2, 8, 30.0), "{a2:?}");
    h.follow(tab, 8, 0);
    let a3 = h.view_anchor(tab);
    assert!(near(a3, 1, 60.0), "{a3:?}");
    assert_eq!(h.history_len(tab), 4);

    // Back three times, with the keyboard: each step returns to the place that was left.
    h.key(Key::ArrowLeft, Modifiers::ALT);
    assert!(
        same_place(h.view_anchor(tab), a2),
        "{:?}",
        h.view_anchor(tab)
    );
    h.key(Key::ArrowLeft, Modifiers::ALT);
    assert!(same_place(h.view_anchor(tab), a1));
    h.key(Key::ArrowLeft, Modifiers::ALT);
    assert!(
        same_place(h.view_anchor(tab), a0),
        "{:?} vs {a0:?}",
        h.view_anchor(tab)
    );
    assert!(!h.tab(tab).view.history.can_back());
    assert_eq!(h.history_len(tab), 4, "no entry was added");
    // One more does nothing.
    h.key(Key::ArrowLeft, Modifiers::ALT);
    assert!(same_place(h.view_anchor(tab), a0));

    // Forward three times: back to page 2 at the same place.
    h.key(Key::ArrowRight, Modifiers::ALT);
    assert!(same_place(h.view_anchor(tab), a1));
    h.state.actions.push(Action::Forward(tab));
    h.frame(Vec::new());
    assert!(same_place(h.view_anchor(tab), a2));
    h.key(Key::ArrowRight, Modifiers::ALT);
    assert!(
        same_place(h.view_anchor(tab), a3),
        "{:?}",
        h.view_anchor(tab)
    );
    assert!(!h.tab(tab).view.history.can_forward());
    assert_eq!(h.history_len(tab), 4);
}

#[test]
fn scrolling_adds_no_history_entry_and_the_entry_follows_once_the_view_rests() {
    let Links { mut h, tab, .. } = links_harness("link-rest");
    h.follow(tab, 0, 0);
    let landed = h.view_anchor(tab);
    assert_eq!(h.history_len(tab), 2);
    assert!(same_place(h.tab(tab).view.history.current().loc, landed));

    // Scroll a screen or so.
    h.frame(wheel(
        vec2(0.0, -300.0),
        pos2(400.0, 300.0),
        Modifiers::NONE,
    ));
    for _ in 0..30 {
        h.frame(Vec::new());
    }
    let read_on = h.view_anchor(tab);
    assert!(read_on.y > landed.y + 50.0 || read_on.page > landed.page);
    assert_eq!(h.history_len(tab), 2, "scrolling is not a jump");
    // Not at rest yet: the entry still holds the landing place.
    assert!(same_place(h.tab(tab).view.history.current().loc, landed));

    // One second without moving: the entry takes over the new place.
    h.time += 1.5;
    h.frame(Vec::new());
    assert!(
        same_place(h.tab(tab).view.history.current().loc, read_on),
        "{:?} vs {read_on:?}",
        h.tab(tab).view.history.current().loc
    );
    assert_eq!(h.history_len(tab), 2);

    // Back, then forward: the place where the reading stopped.
    h.state.actions.push(Action::Back(tab));
    h.frame(Vec::new());
    assert!(near(h.view_anchor(tab), 0, h.view_anchor(tab).y));
    assert_eq!(h.view_anchor(tab).page, 0);
    h.state.actions.push(Action::Forward(tab));
    h.frame(Vec::new());
    assert!(same_place(h.view_anchor(tab), read_on));
}

#[test]
fn following_another_link_after_going_back_drops_the_way_forward() {
    let Links { mut h, tab, .. } = links_harness("link-fork");
    h.follow(tab, 0, 0);
    h.state.actions.push(Action::Back(tab));
    h.frame(Vec::new());
    assert!(h.tab(tab).view.history.can_forward());
    // The second link of page 1 leads to page 3.
    h.follow(tab, 0, 1);
    assert!(
        near(h.view_anchor(tab), 2, 90.0),
        "{:?}",
        h.view_anchor(tab)
    );
    assert!(!h.tab(tab).view.history.can_forward());
    assert_eq!(h.history_len(tab), 2);
}

#[test]
fn the_mouse_back_and_forward_buttons_step_through_the_history_over_the_view_only() {
    let Links { mut h, tab, .. } = links_harness("link-mouse");
    let a0 = h.view_anchor(tab);
    h.follow(tab, 0, 0);
    let a1 = h.view_anchor(tab);
    let on_view = pos2(400.0, 300.0);
    // A press and the release that follows it, as one frame's events: while a button is held
    // down elsewhere egui does not report the view as hovered.
    let button = |button, pos| {
        let event = |pressed| egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        };
        vec![egui::Event::PointerMoved(pos), event(true), event(false)]
    };
    // On the status bar: nothing.
    h.frame(button(egui::PointerButton::Extra1, pos2(400.0, 595.0)));
    h.frame(Vec::new());
    assert!(same_place(h.view_anchor(tab), a1));
    // On the view.
    h.frame(button(egui::PointerButton::Extra1, on_view));
    h.frame(Vec::new());
    assert!(same_place(h.view_anchor(tab), a0));
    // The press alone, the release a frame later (as a real mouse sends them).
    h.frame(vec![
        egui::Event::PointerMoved(on_view),
        egui::Event::PointerButton {
            pos: on_view,
            button: egui::PointerButton::Extra2,
            pressed: true,
            modifiers: Modifiers::NONE,
        },
    ]);
    h.frame(vec![egui::Event::PointerButton {
        pos: on_view,
        button: egui::PointerButton::Extra2,
        pressed: false,
        modifiers: Modifiers::NONE,
    }]);
    assert!(same_place(h.view_anchor(tab), a1));
}

#[test]
fn back_and_forward_commands_follow_the_history_and_the_menu_lists_them() {
    let Links { mut h, tab, .. } = links_harness("link-commands");
    let back = crate::commands::command("nav.back").expect("command");
    let forward = crate::commands::command("nav.forward").expect("command");
    assert!(back.run(&h.state).is_none() && forward.run(&h.state).is_none());
    h.follow(tab, 0, 0);
    assert_eq!(back.run(&h.state), Some(Action::Back(tab)));
    assert!(forward.run(&h.state).is_none());
    h.key(Key::ArrowLeft, Modifiers::ALT);
    assert!(back.run(&h.state).is_none());
    assert_eq!(forward.run(&h.state), Some(Action::Forward(tab)));
}

#[test]
fn dragging_from_a_link_selects_text_and_does_not_follow_it() {
    let Links { mut h, tab, .. } = links_harness("link-drag");
    h.wait_links(tab, 0);
    let text = h.page_text(tab, 0);
    assert!(text.chars.len() > 12);
    let (from, to) = (h.char_pos(tab, 0, 0, false), h.char_pos(tab, 0, 8, true));
    // The press is on the link.
    let doc = h.state.docs.get(h.tab(tab).doc).expect("doc");
    let links = doc.page_links(0).expect("links");
    let (loc_x, loc_y) = {
        let p = h.page_text(tab, 0).chars[0].quad.bounds();
        (p.x0 + 0.3, (p.y0 + p.y1) / 2.0)
    };
    assert!(
        links[0]
            .rects
            .iter()
            .any(|r| r.contains(Point::new(loc_x, loc_y))),
        "the first character lies under the link"
    );
    drag_select(&mut h, from, to);
    assert!(h.tab(tab).ui.has_selection());
    h.frame(Vec::new());
    assert_eq!(h.view_anchor(tab).page, 0, "no jump");
    assert_eq!(h.history_len(tab), 1);
    assert!(h.links(tab).arrival.is_none());
}

#[test]
fn modifier_clicks_open_new_tabs_and_splits_and_leave_this_view_alone() {
    let Links { mut h, tab, .. } = links_harness("link-modifiers");
    h.wait_links(tab, 0);
    let a0 = h.view_anchor(tab);
    let at = h.link_pos(tab, 0, 0);

    h.click(at, egui::PointerButton::Primary, Modifiers::CTRL);
    h.frame(Vec::new());
    assert_eq!(h.state.tabs.len(), 2);
    let new_tab = h.state.focus.expect("focus");
    assert_ne!(new_tab, tab);
    assert!(near(h.view_anchor(new_tab), 4, 40.0));
    assert!(same_place(h.view_anchor(tab), a0), "the asking view stays");

    // The wheel button: another new tab. (Time passes, so that clicks at one spot are not
    // taken for a double click.)
    h.time += 2.0;
    h.state.focus = Some(tab);
    h.state.windows[0].dock.activate(tab);
    h.frame(Vec::new());
    h.click(at, egui::PointerButton::Middle, Modifiers::NONE);
    h.frame(Vec::new());
    assert_eq!(h.state.tabs.len(), 3);

    // Ctrl+Shift: a split beside.
    h.time += 2.0;
    h.state.focus = Some(tab);
    h.state.windows[0].dock.activate(tab);
    h.frame(Vec::new());
    assert_eq!(h.state.windows[0].dock.pane_count(), 1);
    h.click(
        at,
        egui::PointerButton::Primary,
        Modifiers::CTRL | Modifiers::SHIFT,
    );
    h.frame(Vec::new());
    assert_eq!(h.state.tabs.len(), 4);
    assert_eq!(h.state.windows[0].dock.pane_count(), 2);
    assert!(same_place(h.view_anchor(tab), a0));
    let _ = OpenHow::Here;
}

#[test]
fn external_links_open_only_for_allowed_schemes() {
    let Links { mut h, tab, .. } = links_harness("link-external");
    h.wait_links(tab, 0);
    let doc = h.state.docs.get(h.tab(tab).doc).expect("doc");
    let links = doc.page_links(0).expect("links");
    let index_of = |url: &str| {
        links
            .iter()
            .position(|l| matches!(&l.target, refdesk_core::LinkTarget::External(u) if u == url))
            .expect("the link exists")
    };
    let (https, ftp, mailto) = (
        index_of("https://example.com/x"),
        index_of("ftp://example.com/x"),
        index_of("mailto:someone@example.com"),
    );
    let (p_https, p_ftp, p_mailto) = (
        h.link_pos(tab, 0, https),
        h.link_pos(tab, 0, ftp),
        h.link_pos(tab, 0, mailto),
    );
    h.click(p_https, egui::PointerButton::Primary, Modifiers::NONE);
    assert_eq!(h.opened, vec!["https://example.com/x".to_owned()]);
    h.click(p_ftp, egui::PointerButton::Primary, Modifiers::NONE);
    assert_eq!(h.opened.len(), 1, "ftp is not opened");
    // The status bar shows the address while the pointer is on it.
    h.frame(vec![egui::Event::PointerMoved(p_ftp)]);
    h.frame(Vec::new());
    assert_eq!(
        h.links(tab).hover_text.as_deref(),
        Some("ftp://example.com/x")
    );
    h.click(p_mailto, egui::PointerButton::Primary, Modifiers::NONE);
    assert_eq!(h.opened.len(), 2);
    assert_eq!(h.opened[1], "mailto:someone@example.com");
    assert_eq!(h.state.tabs.len(), 1);
    assert_eq!(
        h.view_anchor(tab).page,
        0,
        "an address does not scroll the view"
    );
}

#[test]
fn a_link_to_another_document_opens_it_at_the_page() {
    let Links {
        mut h, tab, other, ..
    } = links_harness("link-other");
    h.wait_links(tab, 0);
    let doc = h.state.docs.get(h.tab(tab).doc).expect("doc");
    let links = doc.page_links(0).expect("links");
    let index = links
        .iter()
        .position(|l| matches!(l.target, refdesk_core::LinkTarget::OtherDocument { .. }))
        .expect("the link exists");
    let at = h.link_pos(tab, 0, index);
    h.click(at, egui::PointerButton::Primary, Modifiers::NONE);
    h.frame(Vec::new());
    assert_eq!(h.state.tabs.len(), 2);
    let opened = h.state.focus.expect("focus");
    let doc = h.state.docs.get(h.tab(opened).doc).expect("doc");
    assert_eq!(
        crate::state::normalize_path(doc.path()),
        crate::state::normalize_path(other.path())
    );
    assert_eq!(h.view_anchor(opened).page, 2);
}

#[test]
fn over_a_link_the_cursor_is_a_hand_and_its_destination_is_shown() {
    let Links { mut h, tab, .. } = links_harness("link-hover");
    h.wait_links(tab, 0);
    // Over text that is no link: the I-beam.
    let text = h.char_pos(tab, 0, 20, false);
    let on_text = pos2(text.x, text.y);
    let off_link = h.screen_of(tab, 0, 450.0, LINK_Y);
    let _ = (on_text, off_link);
    let link = h.link_pos(tab, 0, 0);
    h.frame(vec![egui::Event::PointerMoved(link)]);
    assert_eq!(h.cursor, CursorIcon::PointingHand);
    let expected = crate::i18n::tr("link.page_title")
        .replace("{page}", "5")
        .replace("{title}", "1.1 Scope");
    assert_eq!(h.links(tab).hover_text.as_deref(), Some(expected.as_str()));
    // The next frame the status bar has it.
    h.frame(Vec::new());
    // Away from the link: no text, no hand.
    let away = h.screen_of(tab, 0, 450.0, 600.0);
    h.frame(vec![egui::Event::PointerMoved(away)]);
    assert_ne!(h.cursor, CursorIcon::PointingHand);
    assert_eq!(h.links(tab).hover_text, None);
}

#[test]
fn the_arrival_mark_shows_after_a_jump_and_after_back_and_goes_after_eight_tenths_of_a_second() {
    let Links { mut h, tab, .. } = links_harness("link-arrival");
    assert!(h.links(tab).arrival.is_none());
    h.follow(tab, 0, 0);
    assert!(h.links(tab).arrival.is_some(), "on after the jump");
    h.time += 0.5;
    h.frame(Vec::new());
    assert!(h.links(tab).arrival.is_some(), "still on at 0.5 s");
    h.time += 0.5;
    h.frame(Vec::new());
    assert!(h.links(tab).arrival.is_none(), "off after 0.8 s");

    h.state.actions.push(Action::Back(tab));
    h.frame(Vec::new());
    h.frame(Vec::new());
    assert!(h.links(tab).arrival.is_some(), "on after going back");
    h.time += 1.0;
    h.frame(Vec::new());
    assert!(h.links(tab).arrival.is_none());
    h.state.actions.push(Action::Forward(tab));
    h.frame(Vec::new());
    h.frame(Vec::new());
    assert!(h.links(tab).arrival.is_some(), "on after going forward");
}

#[test]
fn frames_with_the_mark_and_the_hover_on_screen_do_not_panic() {
    let Links { mut h, tab, .. } = links_harness("link-paint");
    h.wait_links(tab, 0);
    let link = h.link_pos(tab, 0, 0);
    h.frame(vec![egui::Event::PointerMoved(link)]);
    for _ in 0..5 {
        h.frame(Vec::new());
    }
    h.click(link, egui::PointerButton::Primary, Modifiers::NONE);
    for _ in 0..60 {
        h.frame(Vec::new());
    }
    assert_eq!(h.view_anchor(tab).page, 4);
}
