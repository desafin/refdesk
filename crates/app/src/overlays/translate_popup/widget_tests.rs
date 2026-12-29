use super::*;
use std::time::Instant;

use egui::{Event, Modifiers, PointerButton, Pos2, pos2};
use refdesk_core::testutil::{PdfBuilder, TempPdf};
use refdesk_core::{TranslateKind, TranslateRequest};

use crate::action::{OpenTarget, dispatch, dispatch_queued};
use crate::overlays::palette::PaletteMode;
use crate::overlays::translate::fake::{self, Log};
use crate::overlays::translate::{self, TranslateApp};
use crate::panels::status_bar;
use crate::state::{AppState, PdfTab, Tab, TabId};
use crate::views::preload;
use crate::views::test_support::{Repaints, TIMEOUT, watch_repaints};
use crate::views::textures::collect_rendered;

const SCREEN: egui::Vec2 = egui::vec2(900.0, 700.0);
const SENTENCE: &str = "The watchdog supervises the liveness of each process.";

struct Harness {
    ctx: egui::Context,
    repaints: Repaints,
    state: AppState,
    log: Arc<Log>,
    time: f64,
    copied: Vec<String>,
    /// Labels and values of the accessibility tree of the last frame, with their bounds.
    nodes: Vec<(String, egui::Rect)>,
}

impl Harness {
    fn new() -> Harness {
        let ctx = egui::Context::default();
        let repaints = watch_repaints(&ctx);
        let log = Log::new();
        let mut state = AppState::new();
        state.translate = TranslateApp::new(fake::factory(&log));
        translate::start(&mut state, &ctx);
        Harness {
            ctx,
            repaints,
            state,
            log,
            time: 1.0,
            copied: Vec::new(),
            nodes: Vec::new(),
        }
    }

    fn open(&mut self, path: &std::path::Path) -> TabId {
        let target = OpenTarget {
            path: path.to_path_buf(),
            page: None,
        };
        dispatch(&mut self.state, Action::OpenFiles(vec![target]), &self.ctx);
        self.state.focus.expect("focused")
    }

    fn act(&mut self, action: Action) {
        dispatch(&mut self.state, action, &self.ctx);
    }

    /// A frame at time `at` with these events, drawn like a window: the status bar and the
    /// focused tab with its translation environment.
    fn frame_at(&mut self, at: f64, events: Vec<Event>) {
        self.time = at;
        self.ctx.enable_accesskit();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, SCREEN)),
            time: Some(at),
            events,
            ..Default::default()
        };
        collect_rendered(&self.ctx, &self.state.docs, &mut self.state.textures);
        preload::step(&self.ctx, &mut self.state);
        let state = &mut self.state;
        let mut queue = Vec::new();
        let output = self.ctx.run_ui(input, |ui| {
            translate::tick(state, ui.ctx());
            queue.extend(crate::commands::handle_shortcuts(ui.ctx(), state));
            egui::Panel::bottom("status").show(ui, |ui| {
                status_bar::show(ui, state, state.focus, &mut queue);
            });
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ui, |ui| draw_active(ui, state, &mut queue));
        });
        for command in &output.platform_output.commands {
            if let egui::OutputCommand::CopyText(text) = command {
                self.copied.push(text.clone());
            }
        }
        self.nodes = output
            .platform_output
            .accesskit_update
            .clone()
            .map(|u| u.nodes)
            .unwrap_or_default()
            .into_iter()
            .flat_map(|(_, n)| {
                let rect = n.bounds().map_or(egui::Rect::NOTHING, |b| {
                    egui::Rect::from_min_max(
                        pos2(b.x0 as f32, b.y0 as f32),
                        pos2(b.x1 as f32, b.y1 as f32),
                    )
                });
                [n.label().map(str::to_owned), n.value().map(str::to_owned)]
                    .into_iter()
                    .flatten()
                    .map(move |t| (t, rect))
            })
            .collect();
        output.drop_without_applying_deltas();
        self.state.actions.append(&mut queue);
        dispatch_queued(&mut self.state, &self.ctx);
    }

    /// Frames at the same time until `check` holds, waiting for repaints in between. The
    /// clock does not move, so no delay passes while waiting.
    fn frames_until(&mut self, what: &str, mut check: impl FnMut(&Harness) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            self.frame_at(self.time, Vec::new());
            if check(self) {
                return;
            }
            self.repaints.wait_one(what, deadline);
        }
    }

    fn tab(&self, tab: TabId) -> &PdfTab {
        self.state.tabs.pdf(tab).expect("pdf tab")
    }

    fn popup(&self, tab: TabId) -> Option<&Popup> {
        self.tab(tab).ui.translate.popup()
    }

    fn main_text(&self, tab: TabId) -> Option<String> {
        self.popup(tab).map(|p| p.main.text.clone())
    }

    fn page_text(&self, tab: TabId, page: u32) -> Arc<PageText> {
        let doc = self.state.docs.get(self.tab(tab).doc).expect("doc");
        doc.page_text_wait(page).expect("page text")
    }

    /// The character range of the first `needle` on `page`.
    fn find(&self, tab: TabId, page: u32, needle: &str) -> Range<u32> {
        let text = self.page_text(tab, page);
        let all: String = text.chars.iter().map(|c| c.ch).collect();
        let byte = all.find(needle).expect("needle on the page");
        let start = all[..byte].chars().count() as u32;
        start..start + needle.chars().count() as u32
    }

    /// The screen position of the middle of character `i` of `page`.
    fn char_pos(&self, tab: TabId, page: u32, i: u32) -> Pos2 {
        let b = self.page_text(tab, page).chars[i as usize].quad.bounds();
        let ui = &self.tab(tab).ui;
        let layout = ui.layout().expect("layout");
        let r = layout.page_rect(page);
        let s = layout.scale();
        let scroll = ui.scroll();
        pos2(
            r.x0 + (b.x0 + b.x1) / 2.0 * s - scroll.x,
            r.y0 + (b.y0 + b.y1) / 2.0 * s - scroll.y,
        )
    }

    fn has_node(&self, text: &str) -> bool {
        self.nodes.iter().any(|(t, _)| t == text)
    }

    fn node_rect(&self, text: &str) -> Option<egui::Rect> {
        self.nodes.iter().find(|(t, _)| t == text).map(|(_, r)| *r)
    }

    fn select(&mut self, tab: TabId, selection: Selection) {
        if let Some(Tab::Pdf(pdf)) = self.state.tabs.get_mut(tab) {
            pdf.ui.selection.set_for_test(selection);
        }
    }

    fn mode_on(&mut self) {
        self.act(Action::ToggleTranslateMode);
        self.frames_until("the model", |h| {
            h.state.translate.readiness == translate::Readiness::Ready
        });
    }

    fn click(&mut self, at: Pos2) {
        self.frame_at(
            self.time,
            vec![Event::PointerMoved(at), pointer_button(at, true)],
        );
        self.frame_at(self.time, vec![pointer_button(at, false)]);
    }
}

fn pointer_button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

fn draw_active(ui: &mut Ui, state: &mut AppState, queue: &mut Vec<Action>) {
    let Some(active) = state.main_window().dock.focused_tab() else {
        return;
    };
    let overlay_open = state.palette.open.is_some();
    let env = state.translate.view_env(overlay_open);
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
        tab.ui.translate.env = Some(env);
        let cx = crate::views::pdf_view::ViewContext {
            tab_id: active,
            focused: *focus == Some(active),
            textures,
            queue,
        };
        let history = refdesk_core::SearchHistory::default();
        crate::windows::draw_pdf_tab(ui, tab, doc, cx, false, overlay_open, &history);
    }
}

fn document(stem: &str) -> TempPdf {
    PdfBuilder::new()
        .page(612.0, 792.0, |p| {
            p.text(72.0, 100.0, 12.0, SENTENCE);
            p.text(72.0, 160.0, 12.0, "https://example.com/");
            p.link_uri((72.0, 150.0, 250.0, 164.0), "https://example.com/");
            p.text(72.0, 240.0, 12.0, "A long speci-");
            p.text(72.0, 256.0, 12.0, "fication of the thing.");
        })
        .write_temp(stem)
}

/// A harness with `document` open, laid out, its first page's text and links there.
fn opened(stem: &str) -> (Harness, TabId, TempPdf) {
    let pdf = document(stem);
    let mut h = Harness::new();
    let tab = h.open(pdf.path());
    h.frames_until("the page", |h| {
        let doc = h.state.docs.get(h.tab(tab).doc).expect("doc");
        h.tab(tab).ui.layout().is_some()
            && doc.page_text(0).is_some()
            && doc.page_links(0).is_some()
    });
    (h, tab, pdf)
}

/// Rests the pointer on the middle of `word` from `t`; gives its position.
fn rest_on(h: &mut Harness, tab: TabId, word: &str, t: f64) -> Pos2 {
    let range = h.find(tab, 0, word);
    let pos = h.char_pos(tab, 0, range.start + 1);
    h.frame_at(t, vec![Event::PointerMoved(pos)]);
    pos
}

/// Opens the popup of "watchdog" and waits for its answers.
fn open_watchdog(h: &mut Harness, tab: TabId) -> Pos2 {
    let pos = rest_on(h, tab, "watchdog", 10.0);
    h.frame_at(10.6, Vec::new());
    assert!(h.popup(tab).is_some(), "the popup opened");
    pos
}

// ---- hovering ----

#[test]
fn resting_on_a_word_asks_for_the_word_in_its_sentence_and_the_sentence() {
    let (mut h, tab, _pdf) = opened("tr-hover");
    h.mode_on();
    rest_on(&mut h, tab, "watchdog", 10.0);
    h.frame_at(10.3, Vec::new());
    h.frame_at(10.49, Vec::new());
    assert!(h.popup(tab).is_none());
    assert!(
        h.log.requests().is_empty(),
        "nothing asked before half a second"
    );
    h.frame_at(10.51, Vec::new());
    assert!(h.popup(tab).is_some());
    h.log.wait("two requests", |i| i.requests.len() == 2);
    let reqs: Vec<TranslateRequest> = h.log.requests().into_iter().map(|(_, r)| r).collect();
    assert!(
        reqs.contains(&TranslateRequest::word("watchdog", SENTENCE)),
        "{reqs:?}"
    );
    assert!(
        reqs.contains(&TranslateRequest::passage(SENTENCE)),
        "{reqs:?}"
    );
    h.frames_until("the answers", |h| {
        h.popup(tab).is_some_and(|p| !p.running())
    });
    let popup = h.popup(tab).expect("popup");
    assert_eq!(popup.main.text, "뜻[watchdog]");
    assert_eq!(
        popup.sentence.as_ref().map(|p| p.text.clone()),
        Some(format!("번역[{SENTENCE}]"))
    );
    // The popup's texts are in the accessibility tree.
    h.frame_at(h.time, Vec::new());
    assert!(h.has_node("뜻[watchdog]"), "{:?}", h.nodes);
    assert!(h.has_node(&format!("번역[{SENTENCE}]")));
}

#[test]
fn without_the_sentence_setting_only_the_word_is_asked() {
    let (mut h, tab, _pdf) = opened("tr-word-only");
    h.state.translate.settings.word_with_sentence = false;
    h.mode_on();
    open_watchdog(&mut h, tab);
    h.log.wait("one request", |i| !i.requests.is_empty());
    h.frames_until("the answer", |h| h.popup(tab).is_some_and(|p| !p.running()));
    assert_eq!(h.log.requests().len(), 1);
    assert!(h.popup(tab).expect("popup").sentence.is_none());
}

#[test]
fn moving_inside_a_word_keeps_the_clock_and_another_word_restarts_it() {
    let (mut h, tab, _pdf) = opened("tr-move");
    h.mode_on();
    let range = h.find(tab, 0, "watchdog");
    h.frame_at(
        10.0,
        vec![Event::PointerMoved(h.char_pos(tab, 0, range.start))],
    );
    h.frame_at(
        10.3,
        vec![Event::PointerMoved(h.char_pos(tab, 0, range.end - 1))],
    );
    h.frame_at(10.51, Vec::new());
    assert!(h.popup(tab).is_some(), "the same word: opened on time");
    // Another word starts again.
    let other = h.find(tab, 0, "liveness");
    h.frame_at(
        11.0,
        vec![Event::PointerMoved(h.char_pos(tab, 0, other.start + 2))],
    );
    h.frame_at(11.3, Vec::new());
    assert!(h.popup(tab).is_none());
    h.frame_at(11.51, Vec::new());
    assert!(matches!(
        h.popup(tab).map(|p| &p.target),
        Some(Target::Word(k)) if k.start == other.start
    ));
}

#[test]
fn no_word_popup_on_a_link_while_dragging_with_the_palette_or_without_the_mode() {
    let (mut h, tab, _pdf) = opened("tr-blocked");
    // Mode off.
    rest_on(&mut h, tab, "watchdog", 10.0);
    h.frame_at(11.0, Vec::new());
    assert!(h.popup(tab).is_none());
    h.mode_on();
    // On a link.
    let link = h.find(tab, 0, "example");
    h.frame_at(
        20.0,
        vec![Event::PointerMoved(h.char_pos(tab, 0, link.start))],
    );
    h.frame_at(21.0, Vec::new());
    assert!(h.popup(tab).is_none());
    // While the button is held.
    let range = h.find(tab, 0, "liveness");
    let at = h.char_pos(tab, 0, range.start + 1);
    h.frame_at(
        30.0,
        vec![Event::PointerMoved(at), pointer_button(at, true)],
    );
    h.frame_at(31.0, Vec::new());
    assert!(h.popup(tab).is_none());
    h.frame_at(31.0, vec![pointer_button(at, false)]);
    // With the palette open.
    h.act(Action::ShowPalette(PaletteMode::Commands));
    rest_on(&mut h, tab, "watchdog", 40.0);
    h.frame_at(41.0, Vec::new());
    assert!(h.popup(tab).is_none());
    assert!(h.log.requests().is_empty());
}

// ---- closing ----

#[test]
fn the_pointer_may_move_onto_the_popup_and_leaving_both_closes_it_and_cancels() {
    let (mut h, tab, _pdf) = opened("tr-close");
    h.log.set(|i| i.manual = true);
    h.mode_on();
    open_watchdog(&mut h, tab);
    h.log.wait("the requests", |i| i.requests.len() == 2);
    // Draw once so that the popup has its size.
    h.frame_at(10.61, Vec::new());
    let view = h.tab(tab).ui.viewport();
    let view_rect = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(view.w, view.h));
    let popup = popup_screen_rect(&h.tab(tab).ui, view_rect).expect("popup on screen");
    // Off the word, onto the popup within 0.2 s: it stays.
    let empty = pos2(view_rect.max.x - 5.0, view_rect.max.y - 5.0);
    h.frame_at(11.0, vec![Event::PointerMoved(empty)]);
    h.frame_at(11.1, vec![Event::PointerMoved(popup.center())]);
    h.frame_at(13.0, Vec::new());
    assert!(h.popup(tab).is_some(), "kept while on the popup");
    // Off both for more than 0.2 s: closed, and the jobs are dropped.
    h.frame_at(14.0, vec![Event::PointerMoved(empty)]);
    h.frame_at(14.1, Vec::new());
    assert!(h.popup(tab).is_some());
    h.frame_at(14.25, Vec::new());
    assert!(h.popup(tab).is_none());
    h.log.wait("the cancels", |i| i.cancelled == 2);
}

#[test]
fn scrolling_clicking_or_a_key_closes_a_word_popup_at_once() {
    let events: [fn(Pos2) -> Vec<Event>; 3] = [
        |_| {
            vec![Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -40.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: Modifiers::NONE,
            }]
        },
        |at| vec![pointer_button(at, true), pointer_button(at, false)],
        |_| {
            vec![Event::Key {
                key: egui::Key::A,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }]
        },
    ];
    for (n, make) in events.into_iter().enumerate() {
        let (mut h, tab, _pdf) = opened(&format!("tr-interrupt-{n}"));
        h.mode_on();
        let at = open_watchdog(&mut h, tab);
        h.frame_at(10.7, make(at));
        assert!(h.popup(tab).is_none(), "event {n}");
    }
}

// ---- selections ----

#[test]
fn finishing_a_drag_in_translation_mode_translates_the_selection() {
    let (mut h, tab, _pdf) = opened("tr-drag");
    h.mode_on();
    let range = h.find(tab, 0, "watchdog supervises");
    let from = h.char_pos(tab, 0, range.start);
    let to = h.char_pos(tab, 0, range.end - 1);
    h.frame_at(
        10.0,
        vec![Event::PointerMoved(from), pointer_button(from, true)],
    );
    h.frame_at(10.1, vec![Event::PointerMoved(to)]);
    h.frames_until("the selection", |h| h.tab(tab).ui.has_selection());
    assert!(h.popup(tab).is_none(), "not while dragging");
    h.frame_at(10.2, vec![pointer_button(to, false)]);
    assert!(matches!(
        h.popup(tab).map(|p| &p.target),
        Some(Target::Selection(_))
    ));
    h.log.wait("the request", |i| !i.requests.is_empty());
    let (_, req) = h.log.requests()[0].clone();
    assert_eq!(req.kind, TranslateKind::Passage);
    assert!(req.text.contains("watchdog supervise"), "{}", req.text);
    // The selection popup stays, even long after.
    h.frame_at(30.0, Vec::new());
    assert!(h.popup(tab).is_some());
    // Esc closes it.
    h.frame_at(
        30.1,
        vec![Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(h.popup(tab).is_none());
}

#[test]
fn a_selection_over_lines_is_one_paragraph_and_one_word_is_a_word() {
    let (mut h, tab, _pdf) = opened("tr-lines");
    let start = h.find(tab, 0, "A long").start;
    let end = h.find(tab, 0, "thing.").end;
    h.select(
        tab,
        Selection {
            anchor: refdesk_core::TextPos { page: 0, ch: start },
            focus: refdesk_core::TextPos { page: 0, ch: end },
        },
    );
    // Translation mode is off: the command still translates once.
    h.act(Action::TranslateSelection(tab));
    h.log.wait("the passage", |i| !i.requests.is_empty());
    assert_eq!(
        h.log.requests()[0].1,
        TranslateRequest::passage("A long specification of the thing.")
    );

    let word = h.find(tab, 0, "liveness");
    h.select(
        tab,
        Selection {
            anchor: refdesk_core::TextPos {
                page: 0,
                ch: word.start,
            },
            focus: refdesk_core::TextPos {
                page: 0,
                ch: word.end,
            },
        },
    );
    h.act(Action::TranslateSelection(tab));
    // The word and its sentence go out on two threads, in either order.
    h.log
        .wait("the word and its sentence", |i| i.requests.len() >= 3);
    assert!(
        h.log
            .requests()
            .iter()
            .any(|(_, r)| *r == TranslateRequest::word("liveness", SENTENCE)),
        "{:?}",
        h.log.requests()
    );
    // The selection goes: so does the popup.
    h.frame_at(5.0, Vec::new());
    assert!(h.popup(tab).is_some());
    if let Some(Tab::Pdf(pdf)) = h.state.tabs.get_mut(tab) {
        pdf.ui.selection.clear();
    }
    h.frame_at(5.1, Vec::new());
    assert!(h.popup(tab).is_none());
}

#[test]
fn a_selection_over_two_thousand_characters_is_cut_and_says_so() {
    let mut b = PdfBuilder::new();
    b = b.page(612.0, 792.0, |p| {
        for i in 0..40 {
            let text = format!("line{i:02} alpha beta gamma delta epsilon zeta eta theta iota");
            // Close together so that the last line, where the popup sits, is on screen.
            p.text(40.0, 20.0 + i as f32 * 8.0, 7.0, &text);
        }
    });
    let pdf = b.write_temp("tr-long");
    let mut h = Harness::new();
    let tab = h.open(pdf.path());
    h.frames_until("the page", |h| {
        let doc = h.state.docs.get(h.tab(tab).doc).expect("doc");
        h.tab(tab).ui.layout().is_some() && doc.page_text(0).is_some()
    });
    let n = h.page_text(tab, 0).chars.len() as u32;
    assert!(n > 2000, "{n}");
    h.select(
        tab,
        Selection {
            anchor: refdesk_core::TextPos { page: 0, ch: 0 },
            focus: refdesk_core::TextPos { page: 0, ch: n },
        },
    );
    h.act(Action::TranslateSelection(tab));
    h.log.wait("the passage", |i| !i.requests.is_empty());
    let (_, req) = h.log.requests()[0].clone();
    assert!(req.text.chars().count() <= 2000);
    assert!(h.popup(tab).expect("popup").truncated);
    h.frame_at(2.0, Vec::new());
    h.frame_at(2.0, Vec::new());
    assert!(h.has_node(tr("translate.truncated")), "{:?}", h.nodes);
}

// ---- streaming and the cache ----

#[test]
fn the_text_grows_as_pieces_come_and_the_result_is_remembered() {
    let (mut h, tab, _pdf) = opened("tr-stream");
    h.log.set(|i| i.manual = true);
    let range = h.find(tab, 0, "watchdog supervises");
    let selection = Selection {
        anchor: refdesk_core::TextPos {
            page: 0,
            ch: range.start,
        },
        focus: refdesk_core::TextPos {
            page: 0,
            ch: range.end,
        },
    };
    h.select(tab, selection);
    h.act(Action::TranslateSelection(tab));
    h.log.wait("the request", |i| i.requests.len() == 1);
    h.frame_at(2.0, Vec::new());
    assert_eq!(h.main_text(tab).as_deref(), Some(""));
    h.log.feed("감시자는");
    h.frames_until("the first piece", |h| {
        h.main_text(tab).as_deref() == Some("감시자는")
    });
    h.log.feed(" 감독한다");
    h.frames_until("the second piece", |h| {
        h.main_text(tab).as_deref() == Some("감시자는 감독한다")
    });
    h.log.end();
    h.frames_until("the end", |h| h.popup(tab).is_some_and(|p| !p.running()));
    let req = h.popup(tab).expect("popup").main.req.clone();
    let identity = h.state.translate.backend.identity();
    assert!(
        h.state
            .translate
            .cache
            .lock()
            .unwrap()
            .contains(&identity, &req)
    );

    // Asked again: from the cache, at once, without the backend.
    h.act(Action::TranslateSelection(tab));
    let popup = h.popup(tab).expect("popup");
    assert!(popup.main.cached);
    assert_eq!(popup.main.text, "감시자는 감독한다");
    assert_eq!(h.log.requests().len(), 1);
}

#[test]
fn a_failed_translation_shows_why_and_is_not_remembered() {
    let (mut h, tab, _pdf) = opened("tr-fail");
    h.log
        .set(|i| i.fail = Some(refdesk_core::TranslateError::ModelMissing("m".into())));
    let range = h.find(tab, 0, "watchdog supervises");
    h.select(
        tab,
        Selection {
            anchor: refdesk_core::TextPos {
                page: 0,
                ch: range.start,
            },
            focus: refdesk_core::TextPos {
                page: 0,
                ch: range.end,
            },
        },
    );
    h.act(Action::TranslateSelection(tab));
    h.frames_until("the failure", |h| {
        h.popup(tab)
            .is_some_and(|p| matches!(p.main.state, PartState::Failed(_)))
    });
    let req = h.popup(tab).expect("popup").main.req.clone();
    let identity = h.state.translate.backend.identity();
    assert!(
        !h.state
            .translate
            .cache
            .lock()
            .unwrap()
            .contains(&identity, &req)
    );
    h.frame_at(h.time, Vec::new());
    assert!(
        h.nodes
            .iter()
            .any(|(t, _)| t.contains("ollama pull translategemma:4b")),
        "{:?}",
        h.nodes
    );
}

#[test]
fn the_copy_button_puts_the_translation_on_the_clipboard() {
    let (mut h, tab, _pdf) = opened("tr-copy");
    h.mode_on();
    open_watchdog(&mut h, tab);
    h.frames_until("the answer", |h| h.popup(tab).is_some_and(|p| !p.running()));
    h.frame_at(10.7, Vec::new());
    let button = h.node_rect(tr("translate.copy")).expect("the copy button");
    h.frame_at(10.75, vec![Event::PointerMoved(button.center())]);
    h.click(button.center());
    assert!(
        h.copied.contains(&"뜻[watchdog]".to_string()),
        "{:?}",
        h.copied
    );
}

// ---- the mode and the status bar ----

#[test]
fn the_status_bar_shows_the_button_and_the_readiness() {
    let (mut h, tab, _pdf) = opened("tr-status");
    h.frame_at(2.0, Vec::new());
    assert!(h.has_node(tr("translate.button_off")), "{:?}", h.nodes);
    h.log.set(|i| i.warm_hold = true);
    h.act(Action::ToggleTranslateMode);
    h.frame_at(2.1, Vec::new());
    assert!(h.has_node(tr("translate.button_on")), "{:?}", h.nodes);
    assert!(h.has_node(tr("translate.loading_model")), "{:?}", h.nodes);
    h.log.set(|i| i.warm_hold = false);
    h.frames_until("ready", |h| {
        h.state.translate.readiness == translate::Readiness::Ready
    });
    h.frame_at(2.2, Vec::new());
    assert!(!h.has_node(tr("translate.loading_model")));
    // Clicking the button switches the mode off again.
    let button = h.node_rect(tr("translate.button_on")).expect("button");
    h.click(button.center());
    assert!(!h.state.translate.mode);
    let _ = tab;
}

#[test]
fn switching_the_mode_off_closes_the_popup_and_drops_its_jobs() {
    let (mut h, tab, _pdf) = opened("tr-off");
    h.log.set(|i| i.manual = true);
    h.mode_on();
    open_watchdog(&mut h, tab);
    h.log.wait("the requests", |i| i.requests.len() == 2);
    h.act(Action::ToggleTranslateMode);
    assert!(h.popup(tab).is_none());
    h.log.wait("the cancels", |i| i.cancelled == 2);
}

#[test]
fn a_new_model_closes_the_popup_and_the_next_request_uses_it() {
    let (mut h, tab, _pdf) = opened("tr-model");
    h.mode_on();
    open_watchdog(&mut h, tab);
    h.log.wait("the requests", |i| i.requests.len() == 2);
    h.act(Action::SetTranslateModel(Some("qwen2.5:7b".into())));
    assert!(h.popup(tab).is_none());
    h.frames_until("ready", |h| {
        h.state.translate.readiness == translate::Readiness::Ready
    });
    // The same word again (away first, so the timer starts over).
    h.frame_at(20.0, vec![Event::PointerMoved(pos2(5.0, 5.0))]);
    rest_on(&mut h, tab, "watchdog", 21.0);
    h.frame_at(21.6, Vec::new());
    h.log.wait("new requests", |i| i.requests.len() == 4);
    let models: Vec<String> = h.log.requests().into_iter().map(|(m, _)| m).collect();
    assert_eq!(&models[2..], ["qwen2.5:7b", "qwen2.5:7b"]);
}

#[test]
fn the_shortcuts_run_the_two_commands() {
    let (mut h, tab, _pdf) = opened("tr-keys");
    let key = |key, modifiers| Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    h.frame_at(2.0, vec![key(egui::Key::F2, Modifiers::NONE)]);
    assert!(h.state.translate.mode);
    let range = h.find(tab, 0, "watchdog supervises");
    h.select(
        tab,
        Selection {
            anchor: refdesk_core::TextPos {
                page: 0,
                ch: range.start,
            },
            focus: refdesk_core::TextPos {
                page: 0,
                ch: range.end,
            },
        },
    );
    h.frame_at(2.1, vec![key(egui::Key::F2, Modifiers::SHIFT)]);
    assert!(h.state.translate.mode, "Shift+F2 is not F2");
    assert!(matches!(
        h.popup(tab).map(|p| &p.target),
        Some(Target::Selection(_))
    ));
}
