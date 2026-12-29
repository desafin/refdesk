use super::*;
use std::path::Path;
use std::sync::RwLock;

use refdesk_core::translate::{
    Outcome, PretranslateStore, SharedStore, StoredSegment, segments, text_hash,
};
use refdesk_core::{Quad, TextBlock, TextChar, TextLine, TextPos};

use crate::overlays::pretranslate::{Hub, Lookup};
use crate::overlays::translate::TranslateApp;
use crate::overlays::translate::fake::{self, Log};

const DOC: &str = "/project/spec.pdf";

/// A page whose blocks are lists of lines (characters 10 pt wide).
fn page(blocks: &[&[&str]]) -> Arc<PageText> {
    let mut pt = PageText::default();
    let mut y = 72.0;
    for lines in blocks {
        let first = pt.lines.len() as u32;
        for text in *lines {
            let start = pt.chars.len() as u32;
            for (i, ch) in text.chars().enumerate() {
                let x = 72.0 + i as f32 * 10.0;
                pt.chars.push(TextChar {
                    ch,
                    quad: Quad {
                        ul: Point::new(x, y),
                        ur: Point::new(x + 10.0, y),
                        ll: Point::new(x, y + 12.0),
                        lr: Point::new(x + 10.0, y + 12.0),
                    },
                    size: 12.0,
                });
            }
            pt.lines.push(TextLine {
                chars: start..pt.chars.len() as u32,
                bounds: Rect::new(72.0, y, 72.0 + text.len() as f32 * 10.0, y + 12.0),
            });
            y += 16.0;
        }
        pt.blocks.push(TextBlock {
            lines: first..pt.lines.len() as u32,
            bounds: Rect::new(72.0, 72.0, 600.0, y),
        });
        y += 8.0;
    }
    Arc::new(pt)
}

fn find(pt: &PageText, needle: &str) -> Range<u32> {
    let all: String = pt.chars.iter().map(|c| c.ch).collect();
    let byte = all.find(needle).expect("needle");
    let start = all[..byte].chars().count() as u32;
    start..start + needle.chars().count() as u32
}

fn ahead(text: &str) -> String {
    format!("<{text}>")
}

/// Every segment of the pages stored as translated ("<text>"), except those `skip` names.
fn store_of(identity: &str, pages: &[Arc<PageText>], skip: &[&str]) -> SharedStore {
    let mut s = PretranslateStore::new("f00d", identity, pages.len() as u32);
    for (p, text) in pages.iter().enumerate() {
        let segs = segments(text)
            .into_iter()
            .map(|g| StoredSegment {
                hash: text_hash(&g.text),
                outcome: if skip.contains(&g.text.as_str()) {
                    Outcome::Skipped
                } else {
                    Outcome::Translated(ahead(&g.text))
                },
                chars: g.chars,
            })
            .collect();
        s.set_page(p as u32, segs);
    }
    Arc::new(RwLock::new(s))
}

struct Setup {
    log: Arc<Log>,
    hub: Arc<Hub>,
    env: ViewEnv,
    ctx: egui::Context,
}

fn setup(store: SharedStore) -> Setup {
    let log = Log::new();
    let t = TranslateApp::new(fake::factory(&log));
    let hub = Arc::new(Hub::default());
    let lookup = Lookup::single(Arc::clone(&hub), Path::new(DOC), store);
    let env = t
        .view_env(false)
        .with_pretranslate(lookup)
        .for_doc(Path::new(DOC));
    Setup {
        log,
        hub,
        env,
        ctx: egui::Context::default(),
    }
}

fn select(
    view: &mut TranslateView,
    s: &Setup,
    pages: &[Arc<PageText>],
    from: TextPos,
    to: TextPos,
) {
    let texts = |p: u32| pages.get(p as usize).cloned();
    open_selection(
        view,
        &s.env,
        Selection {
            anchor: from,
            focus: to,
        },
        &texts,
        0,
        &s.ctx,
    );
}

fn at(page: u32, ch: u32) -> TextPos {
    TextPos { page, ch }
}

#[test]
fn a_selection_whose_sentences_are_all_stored_shows_them_at_once() {
    let pages = vec![page(&[&["First one. The watchdog runs. Last one."]])];
    let s = setup(store_of("translategemma:4b|ko", &pages, &[]));
    let mut view = TranslateView::default();
    // From the middle of "watchdog" to the middle of "Last".
    let from = find(&pages[0], "chdog").start;
    let to = find(&pages[0], "Last").start + 2;
    select(&mut view, &s, &pages, at(0, from), at(0, to));
    let popup = view.popup().expect("popup");
    assert!(popup.pretranslated);
    assert!(popup.main.cached);
    assert_eq!(popup.main.state, PartState::Done);
    assert_eq!(
        popup.main.text,
        format!("{} {}", ahead("The watchdog runs."), ahead("Last one."))
    );
    // The original line is the whole sentences, not the selected part.
    assert_eq!(popup.source, "The watchdog runs. Last one.");
    assert!(s.log.requests().is_empty(), "no backend asked");
    assert!(
        !s.env
            .pre
            .as_ref()
            .is_some_and(|p| p.hub.busy.load(std::sync::atomic::Ordering::Relaxed))
    );
}

#[test]
fn a_missing_sentence_is_translated_on_the_spot_and_its_page_goes_first() {
    let pages = vec![
        page(&[&["First one. The watchdog runs."]]),
        page(&[&["Another page here. And more of it."]]),
    ];
    // Only page 0 is stored.
    let mut st = PretranslateStore::new("f00d", "translategemma:4b|ko", 2);
    let first = store_of("translategemma:4b|ko", &pages[..1], &[]);
    st.set_page(0, first.read().unwrap().page(0).unwrap().to_vec());
    let s = setup(Arc::new(RwLock::new(st)));
    let mut view = TranslateView::default();
    let end = pages[1].chars.len() as u32;
    select(&mut view, &s, &pages, at(0, 11), at(1, end));
    let popup = view.popup().expect("popup");
    assert!(!popup.pretranslated);
    assert!(!popup.main.cached);
    s.log.wait("the request", |i| i.requests.len() == 1);
    let asked = &s.log.requests()[0].1;
    assert!(
        asked.text.starts_with("The watchdog runs."),
        "{}",
        asked.text
    );
    assert_eq!(s.hub.misses(), vec![(Path::new(DOC).to_path_buf(), 1)]);
    // A popup's own job: background translation waits.
    assert!(s.hub.busy.load(std::sync::atomic::Ordering::Relaxed));
}

#[test]
fn a_skipped_segment_stands_as_it_is_and_pages_join() {
    let pages = vec![
        page(&[&["SWS_EM_01004"], &["The process reports its state."]]),
        page(&[&["It shall do so in time."]]),
    ];
    let s = setup(store_of("translategemma:4b|ko", &pages, &["SWS_EM_01004"]));
    let mut view = TranslateView::default();
    let end = pages[1].chars.len() as u32;
    select(&mut view, &s, &pages, at(0, 0), at(1, end));
    let popup = view.popup().expect("popup");
    assert_eq!(
        popup.main.text,
        format!(
            "SWS_EM_01004 {} {}",
            ahead("The process reports its state."),
            ahead("It shall do so in time.")
        )
    );
    assert_eq!(
        popup.source,
        source_line("SWS_EM_01004 The process reports its state. It shall do so in time.")
    );
    assert!(s.log.requests().is_empty());
}

#[test]
fn the_word_popup_takes_its_sentence_from_the_store() {
    let pages = vec![page(&[&["First one. The watchdog runs. Last one."]])];
    let s = setup(store_of("translategemma:4b|ko", &pages, &[]));
    let mut view = TranslateView::default();
    let r = find(&pages[0], "watchdog");
    let texts = |p: u32| pages.get(p as usize).cloned();
    let key = WordKey {
        page: 0,
        start: r.start,
        end: r.end,
    };
    open_word(&mut view, &s.env, key, &texts, 0, &s.ctx);
    let popup = view.popup().expect("popup");
    let sentence = popup.sentence.as_ref().expect("sentence part");
    assert!(sentence.cached);
    assert_eq!(sentence.text, ahead("The watchdog runs."));
    assert!(popup.pretranslated);
    // The meaning of the word is still asked.
    s.log.wait("the word", |i| i.requests.len() == 1);
    assert!(s.log.requests()[0].1.is_word());

    // A one-word selection does the same.
    let s = setup(store_of("translategemma:4b|ko", &pages, &[]));
    let mut view = TranslateView::default();
    select(&mut view, &s, &pages, at(0, r.start), at(0, r.end));
    let popup = view.popup().expect("popup");
    assert!(popup.main.req.is_word());
    assert_eq!(
        popup.sentence.as_ref().map(|p| p.text.as_str()),
        Some(ahead("The watchdog runs.").as_str())
    );
}

#[test]
fn a_store_of_another_model_is_not_used() {
    let pages = vec![page(&[&["First one. The watchdog runs. Last one."]])];
    let s = setup(store_of("qwen2.5:7b|ko", &pages, &[]));
    let mut view = TranslateView::default();
    select(&mut view, &s, &pages, at(0, 0), at(0, 10));
    let popup = view.popup().expect("popup");
    assert!(!popup.pretranslated);
    s.log.wait("the request", |i| i.requests.len() == 1);
    assert_eq!(s.log.requests()[0].1.text, "First one.");
}
