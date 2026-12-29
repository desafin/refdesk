use super::*;
use refdesk_core::{Quad, TextBlock, TextChar, TextLine, TextPos, TranslateKind};

use crate::overlays::translate::FailureHint;

// ---- which word ----

/// One line of text; characters 10 pt wide.
fn line(text: &str) -> PageText {
    let mut pt = PageText::default();
    for (i, ch) in text.chars().enumerate() {
        let x = 72.0 + i as f32 * 10.0;
        pt.chars.push(TextChar {
            ch,
            quad: Quad {
                ul: Point::new(x, 100.0),
                ur: Point::new(x + 10.0, 100.0),
                ll: Point::new(x, 112.0),
                lr: Point::new(x + 10.0, 112.0),
            },
            size: 12.0,
        });
    }
    let n = pt.chars.len() as u32;
    pt.lines.push(TextLine {
        chars: 0..n,
        bounds: Rect::new(72.0, 100.0, 72.0 + n as f32 * 10.0, 112.0),
    });
    pt.blocks.push(TextBlock {
        lines: 0..1,
        bounds: Rect::new(72.0, 100.0, 600.0, 112.0),
    });
    pt
}

/// The target around the first character of `needle` in `text`.
fn target_in(text: &str, needle: &str) -> Option<String> {
    let pt = line(text);
    let byte = text.find(needle).expect("needle");
    let ch = text[..byte].chars().count() as u32;
    word_target(&pt, ch).map(|(_, w)| w)
}

#[test]
fn which_words_are_translated() {
    assert_eq!(
        target_in("the watchdog runs", "watchdog").as_deref(),
        Some("watchdog")
    );
    // Punctuation around a word is not part of it.
    assert_eq!(
        target_in("(watchdog), next", "watchdog").as_deref(),
        Some("watchdog")
    );
    assert_eq!(
        target_in("end of process.", "process").as_deref(),
        Some("process")
    );
    // An identifier has Latin letters.
    assert_eq!(
        target_in("see SWS_EM_01004 here", "SWS").as_deref(),
        Some("SWS_EM_01004")
    );
    assert_eq!(target_in("café au lait", "café").as_deref(), Some("café"));
    // Numbers, symbols, Korean, one letter, too long.
    assert_eq!(target_in("value 12345 ms", "12345"), None);
    assert_eq!(target_in("a -> b", "->"), None);
    assert_eq!(target_in("영어 감시자 단어", "감시자"), None);
    assert_eq!(target_in("x a y", " a ").or(target_in("x a y", "a")), None);
    let long = "a".repeat(41);
    assert_eq!(target_in(&format!("x {long} y"), &long), None);
    let ok = "a".repeat(40);
    assert_eq!(target_in(&format!("x {ok} y"), &ok), Some(ok));
}

#[test]
fn the_range_of_a_word_target_leaves_out_the_punctuation() {
    let pt = line("(watchdog),");
    let (range, word) = word_target(&pt, 3).expect("a word");
    assert_eq!(word, "watchdog");
    assert_eq!(range, 1..9);
}

// ---- the timer ----

fn key(start: u32) -> WordKey {
    WordKey {
        page: 0,
        start,
        end: start + 4,
    }
}

fn at(now: f64, over: Option<WordKey>) -> Frame {
    Frame {
        now,
        over,
        over_popup: false,
        interrupted: false,
        blocked: false,
    }
}

#[test]
fn a_word_popup_opens_after_half_a_second_and_not_before() {
    let a = key(0);
    let mut t = WordTimer::default();
    assert_eq!(t.step(at(10.0, Some(a))), None);
    assert_eq!(t.step(at(10.3, Some(a))), None);
    assert_eq!(t.step(at(10.499, Some(a))), None);
    assert_eq!(t.step(at(10.5, Some(a))), Some(a));
    assert!(t.remaining(10.5).is_none());
}

#[test]
fn another_word_starts_the_clock_again_and_the_same_word_keeps_it() {
    let (a, b) = (key(0), key(10));
    let mut t = WordTimer::default();
    t.step(at(1.0, Some(a)));
    // Moving inside the same word is resting on it.
    t.step(at(1.2, Some(a)));
    assert_eq!(t.step(at(1.5, Some(a))), Some(a));
    let mut t = WordTimer::default();
    t.step(at(1.0, Some(a)));
    assert_eq!(t.step(at(1.4, Some(b))), None);
    assert_eq!(t.step(at(1.8, Some(b))), None);
    assert_eq!(t.step(at(1.9, Some(b))), Some(b));
    assert_eq!(t.remaining(1.95), None);
    let mut t = WordTimer::default();
    t.step(at(1.0, Some(a)));
    let left = t.remaining(1.2).expect("pending");
    assert!((left.as_secs_f64() - 0.3).abs() < 1e-6);
}

fn opened(a: WordKey) -> WordTimer {
    let mut t = WordTimer::default();
    t.step(at(1.0, Some(a)));
    assert_eq!(t.step(at(1.5, Some(a))), Some(a));
    t
}

#[test]
fn leaving_the_word_closes_after_a_fifth_of_a_second_unless_the_pointer_is_on_the_popup() {
    let a = key(0);
    let mut t = opened(a);
    assert_eq!(t.step(at(2.0, None)), Some(a));
    assert_eq!(t.step(at(2.19, None)), Some(a));
    assert_eq!(t.step(at(2.2, None)), None);

    let mut t = opened(a);
    t.step(at(2.0, None));
    let on_popup = Frame {
        over_popup: true,
        ..at(2.15, None)
    };
    assert_eq!(t.step(on_popup), Some(a));
    assert_eq!(
        t.step(Frame {
            over_popup: true,
            ..at(9.0, None)
        }),
        Some(a)
    );
    assert_eq!(t.step(at(9.1, None)), Some(a));
    assert_eq!(t.step(at(9.3, None)), None);
}

#[test]
fn scrolling_clicking_or_typing_closes_at_once_and_keeps_it_closed_on_that_word() {
    let a = key(0);
    let mut t = opened(a);
    let hit = Frame {
        interrupted: true,
        ..at(2.0, Some(a))
    };
    assert_eq!(t.step(hit), None);
    // Still on the word: it does not come back.
    assert_eq!(t.step(at(3.0, Some(a))), None);
    assert_eq!(t.step(at(9.0, Some(a))), None);
    // Away and back: the clock runs again.
    t.step(at(9.1, None));
    t.step(at(9.2, Some(a)));
    assert_eq!(t.step(at(9.7, Some(a))), Some(a));
}

#[test]
fn blocked_frames_keep_the_popup_away() {
    let a = key(0);
    let mut t = WordTimer::default();
    t.step(at(1.0, Some(a)));
    let blocked = Frame {
        blocked: true,
        ..at(1.6, Some(a))
    };
    assert_eq!(t.step(blocked), None);
    let mut t = opened(a);
    assert_eq!(
        t.step(Frame {
            blocked: true,
            ..at(2.0, Some(a))
        }),
        None
    );
}

fn sel(a: u32, b: u32) -> Selection {
    Selection {
        anchor: TextPos { page: 0, ch: a },
        focus: TextPos { page: 0, ch: b },
    }
}

#[test]
fn a_finished_press_with_a_new_selection_opens_a_selection_popup() {
    let s = Some(sel(0, 5));
    assert!(selection_finished(true, false, true, s, None));
    assert!(
        !selection_finished(true, true, true, s, None),
        "still dragging"
    );
    assert!(
        !selection_finished(false, false, true, s, None),
        "no press ended"
    );
    assert!(!selection_finished(true, false, false, s, None), "mode off");
    assert!(
        !selection_finished(true, false, true, None, None),
        "a click"
    );
    assert!(
        !selection_finished(true, false, true, s, s),
        "already shown"
    );
    assert!(selection_finished(true, false, true, s, Some(sel(0, 3))));
}

// ---- what is asked ----

#[test]
fn a_word_asks_for_its_meaning_in_the_sentence_and_the_sentence() {
    let (main, second) = word_requests("liveness", "The liveness  of it.", true);
    assert_eq!(
        main,
        TranslateRequest::word("liveness", "The liveness  of it.")
    );
    assert_eq!(
        second,
        Some(TranslateRequest::passage("The liveness of it."))
    );
    let (_, second) = word_requests("liveness", "The liveness of it.", false);
    assert_eq!(second, None);
    let (main, second) = word_requests("liveness", "", true);
    assert_eq!(
        main.kind,
        TranslateKind::Word {
            context: String::new()
        }
    );
    assert_eq!(second, None);
}

#[test]
fn a_selection_of_one_word_is_a_word_and_a_longer_one_a_passage() {
    let (main, second, cut) =
        selection_requests(" watchdog ", || "The watchdog runs.".into(), true);
    assert_eq!(
        main,
        TranslateRequest::word("watchdog", "The watchdog runs.")
    );
    assert_eq!(
        second,
        Some(TranslateRequest::passage("The watchdog runs."))
    );
    assert!(!cut);
    let (main, second, cut) = selection_requests("The watchdog\nruns.", || unreachable!(), true);
    assert_eq!(main, TranslateRequest::passage("The watchdog runs."));
    assert_eq!(second, None);
    assert!(!cut);
    let long = "word ".repeat(500);
    let (main, _, cut) = selection_requests(&long, String::new, true);
    assert!(cut);
    assert!(main.text.chars().count() <= 2000);
    let one_long = "x".repeat(41);
    let (main, _, _) = selection_requests(&one_long, String::new, true);
    assert!(!main.is_word());
}

#[test]
fn the_source_line_shows_the_start_of_a_long_selection() {
    assert_eq!(source_line("a\n b"), "a b");
    let long = "x".repeat(100);
    let s = source_line(&long);
    assert_eq!(s.chars().count(), SOURCE_CHARS + 1);
    assert!(s.ends_with('…'));
}

#[test]
fn placeholders_and_failures_in_the_popup() {
    let hint = FailureHint {
        backend: refdesk_core::TranslateBackendKind::Ollama,
        endpoint: "http://127.0.0.1:11434".into(),
        model: "m".into(),
        fallback_model: "translategemma-4b-it.Q4_K_M.gguf".into(),
        models_dir: "/home/u/.local/share/refdesk/models".into(),
    };
    let running = PartState::Running;
    assert_eq!(
        part_text("감시", &running, &Readiness::Ready, &hint),
        "감시"
    );
    assert_eq!(
        part_text("", &running, &Readiness::Ready, &hint),
        tr("translate.working")
    );
    assert_eq!(
        part_text("", &running, &Readiness::Loading, &hint),
        tr("translate.loading_model")
    );
    // Without translation mode the model loads with the request.
    assert_eq!(
        part_text("", &running, &Readiness::Off, &hint),
        tr("translate.loading_model")
    );
    let failed = PartState::Failed(TranslateError::ModelMissing("m".into()));
    assert!(part_text("", &failed, &Readiness::Ready, &hint).contains("ollama pull m"));
}

// ---- size and place ----

const VIEW: Size = Size {
    w: 1000.0,
    h: 800.0,
};

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

#[test]
fn the_width_follows_the_content_between_the_limits() {
    assert!(close(clamp_size(Size::new(300.0, 80.0), VIEW).w, 300.0));
    assert!(close(clamp_size(Size::new(100.0, 80.0), VIEW).w, MIN_WIDTH));
    assert!(close(clamp_size(Size::new(900.0, 80.0), VIEW).w, MAX_WIDTH));
    // 60% of a narrow view.
    let narrow = Size::new(500.0, 800.0);
    assert!(close(max_width(narrow), 300.0));
    assert!(close(clamp_size(Size::new(900.0, 80.0), narrow).w, 300.0));
    // A view narrower than the lower limit.
    let tiny = Size::new(200.0, 800.0);
    assert!(close(clamp_size(Size::new(900.0, 80.0), tiny).w, 200.0));
    // At most half the view high.
    assert!(close(clamp_size(Size::new(300.0, 900.0), VIEW).h, 400.0));
}

#[test]
fn the_popup_is_below_the_word_or_above_when_there_is_no_room() {
    let word = Rect::new(300.0, 100.0, 380.0, 114.0);
    let r = popup_rect(word, VIEW, Size::new(300.0, 100.0));
    assert!(r.y0 >= word.y1 && !r.intersects(&word));
    assert!(close(r.width(), 300.0) && close(r.height(), 100.0));
    let low = Rect::new(300.0, 760.0, 380.0, 774.0);
    let r = popup_rect(low, VIEW, Size::new(300.0, 100.0));
    assert!(r.y1 <= low.y0 && !r.intersects(&low));
    assert!(r.y0 >= 0.0);
}

#[test]
fn the_popup_stays_in_the_view_at_the_edges_and_off_its_target() {
    let left = Rect::new(0.0, 100.0, 30.0, 114.0);
    let r = popup_rect(left, VIEW, Size::new(400.0, 100.0));
    assert!(close(r.x0, 0.0));
    let right = Rect::new(970.0, 100.0, 1000.0, 114.0);
    let r = popup_rect(right, VIEW, Size::new(400.0, 100.0));
    assert!(close(r.x1, 1000.0));
    for target in [left, right, Rect::new(400.0, 390.0, 600.0, 404.0)] {
        let r = popup_rect(target, VIEW, Size::new(560.0, 600.0));
        assert!(!r.intersects(&target), "{target:?} {r:?}");
        assert!(r.x0 >= 0.0 && r.x1 <= VIEW.w + 1e-3);
        assert!(r.y0 >= -1e-3 && r.y1 <= VIEW.h + 1e-3);
    }
}
