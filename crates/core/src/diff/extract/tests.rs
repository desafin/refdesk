#![allow(clippy::unwrap_used)]

use super::*;
use crate::diff::test_pages::{block_page, line_page, source};

const KEEP_NOISE: ExtractOptions = ExtractOptions {
    skip_repeated_lines: false,
    ignore_case: false,
    margins: Margins {
        top: 0.0,
        bottom: 0.0,
        left: 0.0,
        right: 0.0,
    },
};

fn run(pages: Vec<PageText>, opts: ExtractOptions) -> DocTokens {
    let sources: Vec<PageSource> = pages.into_iter().map(source).collect();
    extract(&sources, &opts)
}

fn keys(doc: &DocTokens) -> Vec<&str> {
    doc.words.iter().map(|w| w.key.as_str()).collect()
}

fn para_keys(doc: &DocTokens, p: usize) -> Vec<&str> {
    doc.paragraph_words(&doc.paragraphs[p])
        .iter()
        .map(|w| w.key.as_str())
        .collect()
}

/// Every word's characters, read back from the page, give its key (for words without
/// line-break joins and normalisation).
fn assert_ranges_spell_keys(doc: &DocTokens) {
    for w in &doc.words {
        assert_eq!(doc.word_text(w), w.key, "{w:?}");
    }
}

fn with_margins(margins: Margins) -> ExtractOptions {
    ExtractOptions {
        margins,
        ..KEEP_NOISE
    }
}

fn top(v: f32) -> Margins {
    Margins {
        top: v,
        ..Margins::default()
    }
}

#[test]
fn a_word_is_left_out_by_the_centre_of_its_box() {
    // Page height 792, margin 0.25: the band ends at 198. Boxes are 12 high.
    let page = |top: f32| vec![line_page(&[(top, "inside"), (400.0, "body")])];
    let kept = |top: f32| keys(&run(page(top), with_margins(self::top(0.25)))).len() == 2;
    assert!(!kept(191.9), "centre 197.9 is inside the band");
    assert!(kept(192.1), "centre 198.1 is outside the band");
    assert!(!kept(0.0) && !kept(-30.0), "beyond the page edge too");
    // With no margin everything stays, also what lies beyond the page.
    let all = run(page(-30.0), with_margins(Margins::default()));
    assert_eq!(keys(&all), ["inside", "body"]);
}

#[test]
fn only_the_words_in_the_band_go_and_the_rest_of_the_line_stays() {
    let mut pt = PageText::default();
    crate::diff::test_pages::add_block_at(&mut pt, 5.0, 300.0, &["ab cd ef"]);
    let left = Margins {
        left: 0.04,
        ..Margins::default()
    };
    // Widths 6: "ab" is centred at 11, "cd" at 29, the band ends at 24.48.
    let doc = run(vec![pt], with_margins(left));
    assert_eq!(keys(&doc), ["cd", "ef"]);
    assert_eq!(doc.words[0].chars, 3..5, "positions still index the page");
}

#[test]
fn margins_are_fractions_of_each_pages_own_size() {
    let a = source(line_page(&[(30.0, "head"), (400.0, "body")]));
    let mut b = source(line_page(&[(30.0, "head"), (400.0, "body")]));
    b.size = crate::geom::Size::new(612.0, 300.0);
    let opts = with_margins(top(0.2));
    let doc = extract(&[a, b], &opts);
    // Page 0: band ends at 158, "head" (centre 36) goes. Page 1: band ends at 60, "head" goes
    // too; "body" at 406 is outside on page 0 but below the page on page 1, and is kept.
    assert_eq!(keys(&doc), ["body", "body"]);
    let c = source(line_page(&[(55.0, "head"), (400.0, "body")]));
    let mut d = c.clone();
    d.size = crate::geom::Size::new(612.0, 100.0);
    // Centre 61: inside 0.2 * 792 = 158.4, outside 0.2 * 100 = 20.
    let doc = extract(&[c, d], &opts);
    assert_eq!(keys(&doc), ["body", "head", "body"]);
}

#[test]
fn dropped_words_are_not_noise_candidates_and_the_rest_still_is() {
    // Four pages with a running header in the top band and a footer in the bottom band.
    let page = |n: usize| {
        line_page(&[
            (20.0, &format!("Guide page {n}")),
            (300.0, &format!("Body of page {n} is unique")),
            (740.0, &format!("Footer {n}")),
        ])
    };
    let pages = || (1..=4).map(page).collect::<Vec<_>>();
    let skip = ExtractOptions::default();
    let plain = run(pages(), skip);
    assert_eq!(plain.removed_lines.len(), 8, "header and footer are noise");
    let cut = ExtractOptions {
        margins: top(0.1),
        ..skip
    };
    let doc = run(pages(), cut);
    let removed: Vec<&str> = doc.removed_lines.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(removed, ["Footer 1", "Footer 2", "Footer 3", "Footer 4"]);
    assert!(!keys(&doc).contains(&"Guide"));
    assert!(keys(&doc).contains(&"Body"));
}

#[test]
fn a_paragraph_continues_over_a_page_break_when_the_header_is_left_out() {
    let pages = vec![
        line_page(&[(400.0, "the sentence starts here and")]),
        line_page(&[(20.0, "Chapter two"), (100.0, "goes on to the end.")]),
    ];
    let doc = run(pages, with_margins(top(0.1)));
    assert_eq!(doc.paragraphs.len(), 1);
    assert_eq!(
        keys(&doc),
        [
            "the", "sentence", "starts", "here", "and", "goes", "on", "to", "the", "end."
        ]
    );
}

#[test]
fn words_split_on_whitespace_and_keep_punctuation() {
    let doc = run(
        vec![block_page(&[(300.0, &["Hello, world!  (see", "foo) foo"])])],
        KEEP_NOISE,
    );
    assert_eq!(keys(&doc), ["Hello,", "world!", "(see", "foo)", "foo"]);
    assert_ranges_spell_keys(&doc);
    assert_eq!(doc.words[0].chars, 0..6);
    assert_eq!(doc.words[1].chars, 7..13);
    assert!(doc.words.iter().all(|w| w.page == 0 && w.tail.is_none()));
    assert_ne!(doc.words[3].key, doc.words[4].key);
}

#[test]
fn ligatures_are_split_in_the_key_only() {
    let doc = run(
        vec![line_page(&[(300.0, "the \u{FB01}le \u{FB02}ow")])],
        KEEP_NOISE,
    );
    assert_eq!(keys(&doc), ["the", "file", "flow"]);
    // The ligature is one character on the page.
    assert_eq!(doc.words[1].chars, 4..7);
    assert_eq!(doc.word_text(&doc.words[1]), "\u{FB01}le");
}

#[test]
fn ignore_case_lowercases_keys() {
    let page = || vec![line_page(&[(300.0, "Hello WORLD Straße")])];
    let opts = ExtractOptions {
        ignore_case: true,
        ..KEEP_NOISE
    };
    assert_eq!(keys(&run(page(), opts)), ["hello", "world", "straße"]);
    assert_eq!(keys(&run(page(), KEEP_NOISE)), ["Hello", "WORLD", "Straße"]);
}

#[test]
fn soft_hyphens_and_zero_width_characters_leave_the_key() {
    let doc = run(
        vec![line_page(&[(
            300.0,
            "con\u{00AD}fig zero\u{200B}width \u{200B}",
        )])],
        KEEP_NOISE,
    );
    assert_eq!(keys(&doc), ["config", "zerowidth"]);
}

#[test]
fn hyphenated_line_break_joins_the_word() {
    let doc = run(
        vec![block_page(&[(300.0, &["the speci-", "fication says"])])],
        KEEP_NOISE,
    );
    assert_eq!(keys(&doc), ["the", "specification", "says"]);
    let w = &doc.words[1];
    assert_eq!(w.chars, 4..18);
    assert_eq!(w.tail, None);
    assert_eq!(doc.word_text(w), "speci-fication");
    assert_eq!(doc.paragraphs.len(), 1);
}

#[test]
fn other_hyphen_characters_join_too() {
    for hyphen in ['\u{2010}', '\u{00AD}'] {
        let first = format!("the speci{hyphen}");
        let doc = run(
            vec![block_page(&[(300.0, &[&first, "fication"])])],
            KEEP_NOISE,
        );
        assert_eq!(keys(&doc), ["the", "specification"], "{hyphen:?}");
    }
}

#[test]
fn hyphen_before_a_capital_or_after_a_non_letter_stays() {
    let doc = run(
        vec![block_page(&[(
            300.0,
            &["uses Wi-", "Fi and 3-", "way and -", "x"],
        )])],
        KEEP_NOISE,
    );
    assert_eq!(
        keys(&doc),
        ["uses", "Wi-", "Fi", "and", "3-", "way", "and", "-", "x"]
    );
    assert_ranges_spell_keys(&doc);
}

#[test]
fn hyphenated_page_break_puts_the_second_piece_in_the_tail() {
    let doc = run(
        vec![
            block_page(&[(300.0, &["Intro."]), (400.0, &["the speci-"])]),
            block_page(&[(100.0, &["fication is here."])]),
        ],
        KEEP_NOISE,
    );
    assert_eq!(
        keys(&doc),
        ["Intro.", "the", "specification", "is", "here."]
    );
    let w = &doc.words[2];
    assert_eq!((w.page, w.chars.clone()), (0, 10..16));
    assert_eq!(w.tail, Some((1, 0..8)));
    assert_eq!(w.end(), TextPos { page: 1, ch: 8 });
    assert_eq!(doc.word_text(w), "speci-fication");
    assert_eq!(doc.paragraphs.len(), 2);
    assert_eq!(para_keys(&doc, 1), ["the", "specification", "is", "here."]);
}

#[test]
fn paragraph_broken_by_a_page_is_joined() {
    let doc = run(
        vec![
            block_page(&[(300.0, &["First one."]), (600.0, &["The parser reads the"])]),
            block_page(&[(100.0, &["configuration file first."]), (200.0, &["Next."])]),
        ],
        KEEP_NOISE,
    );
    assert_eq!(doc.paragraphs.len(), 3);
    assert_eq!(
        para_keys(&doc, 1),
        [
            "The",
            "parser",
            "reads",
            "the",
            "configuration",
            "file",
            "first."
        ]
    );
    let p = &doc.paragraphs[1];
    assert_eq!(p.start, TextPos { page: 0, ch: 10 });
    assert_eq!(p.end, TextPos { page: 1, ch: 25 });
    assert_eq!(p.words, 2..9);
}

#[test]
fn sentence_end_stops_the_join() {
    for last in [
        "done.",
        "done!",
        "done?",
        "follows:",
        "(done.)",
        "\u{201C}done.\u{201D}",
    ] {
        let doc = run(
            vec![
                line_page(&[(600.0, &format!("It is {last}"))]),
                line_page(&[(100.0, "and then more")]),
            ],
            KEEP_NOISE,
        );
        assert_eq!(doc.paragraphs.len(), 2, "{last}");
    }
}

#[test]
fn capital_start_on_the_next_page_stops_the_join() {
    let doc = run(
        vec![
            line_page(&[(600.0, "A heading without a stop")]),
            line_page(&[(100.0, "The next paragraph")]),
        ],
        KEEP_NOISE,
    );
    assert_eq!(doc.paragraphs.len(), 2);
}

#[test]
fn join_skips_header_lines_and_pages_without_text() {
    // The engine may put the header after the body in reading order.
    let pages: Vec<PageText> = (1..=4)
        .map(|n| {
            let body = match n {
                1 => "the text runs on",
                2 => "over the page",
                3 => "",
                _ => "and past a blank page.",
            };
            line_page(&[(300.0, body), (30.0, &format!("Manual v2 — Page {n}"))])
        })
        .collect();
    let doc = run(pages, ExtractOptions::default());
    assert_eq!(doc.removed_lines.len(), 4);
    assert_eq!(doc.paragraphs.len(), 1);
    assert_eq!(doc.words.len(), 12);
    assert!(doc.words.iter().all(|w| !w.key.contains("Page")));
}

#[test]
fn removed_lines_are_reported_and_switchable() {
    let pages = || -> Vec<PageText> {
        (1..=3)
            .map(|n| {
                line_page(&[
                    (30.0, &format!("  Spec v1.{n} — Page {n} ")),
                    (300.0, "Body."),
                ])
            })
            .collect()
    };
    let doc = run(pages(), ExtractOptions::default());
    assert_eq!(
        doc.removed_lines,
        (1..=3)
            .map(|n| RemovedLine {
                page: n - 1,
                line: 0,
                text: format!("Spec v1.{n} — Page {n}"),
            })
            .collect::<Vec<_>>()
    );
    assert_eq!(keys(&doc), ["Body.", "Body.", "Body."]);

    let kept = run(pages(), KEEP_NOISE);
    assert!(kept.removed_lines.is_empty());
    // "Spec v1.n — Page n" is five words, "Body." one.
    assert_eq!(kept.words.len(), 3 * 6);
}

#[test]
fn paragraph_key_follows_the_words_only() {
    let doc = run(
        vec![block_page(&[
            (100.0, &["The worker renders the", "visible pages first."]),
            (200.0, &["The worker renders", "the visible pages first."]),
            (300.0, &["The worker renders the visible", "pages first."]),
            (400.0, &["The worker renders the", "visible pages last."]),
            (500.0, &["The worker renders the", "visible pages first"]),
        ])],
        KEEP_NOISE,
    );
    let k: Vec<u64> = doc.paragraphs.iter().map(|p| p.key).collect();
    assert_eq!(k.len(), 5);
    assert_eq!(k[0], k[1]);
    assert_eq!(k[0], k[2]);
    assert_ne!(k[0], k[3]);
    assert_ne!(k[0], k[4]);
    assert_eq!(
        k[0],
        xxh3_64(b"The worker renders the visible pages first."),
        "stable between runs"
    );
}

#[test]
fn paragraph_key_with_ignore_case() {
    let page = || {
        vec![block_page(&[
            (100.0, &["Read THE file"]),
            (200.0, &["read the File"]),
        ])]
    };
    let opts = ExtractOptions {
        ignore_case: true,
        ..KEEP_NOISE
    };
    let doc = run(page(), opts);
    assert_eq!(doc.paragraphs[0].key, doc.paragraphs[1].key);
    let doc = run(page(), KEEP_NOISE);
    assert_ne!(doc.paragraphs[0].key, doc.paragraphs[1].key);
}

#[test]
fn empty_documents_pages_and_blocks() {
    let doc = extract(&[], &ExtractOptions::default());
    assert!(doc.pages.is_empty() && doc.words.is_empty() && doc.paragraphs.is_empty());

    // An empty page, a page with only blank blocks, a block without lines, a block whose
    // line range is out of bounds and a line whose character range is out of bounds.
    let mut odd = block_page(&[(100.0, &[""]), (200.0, &["   "]), (300.0, &["word"])]);
    odd.blocks.push(crate::text::TextBlock {
        lines: 2..2,
        bounds: Default::default(),
    });
    odd.blocks.push(crate::text::TextBlock {
        lines: 1..99,
        bounds: Default::default(),
    });
    odd.lines[2].chars = 5..99;
    let doc = run(
        vec![PageText::default(), odd, PageText::default()],
        ExtractOptions::default(),
    );
    assert_eq!(doc.pages.len(), 3);
    // "word" (characters 3..7) cut to "rd"; the out-of-range block reads lines 1 and 2 again.
    assert_eq!(keys(&doc), ["rd", "rd"]);
    assert_eq!(doc.paragraphs.len(), 2);
    for p in &doc.paragraphs {
        assert!(!p.words.is_empty());
        assert!(!doc.paragraph_words(p).is_empty());
    }
}

#[test]
fn segments_and_positions_of_a_word() {
    let w = Word {
        key: "x".into(),
        page: 2,
        chars: 5..9,
        tail: Some((3, 0..4)),
    };
    assert_eq!(w.start(), TextPos { page: 2, ch: 5 });
    assert_eq!(w.segments().collect::<Vec<_>>(), [(2, 5..9), (3, 0..4)]);
    let doc = DocTokens::default();
    assert_eq!(doc.word_text(&w), "");
    let bad = Paragraph {
        words: 3..7,
        key: 0,
        start: w.start(),
        end: w.end(),
    };
    assert!(doc.paragraph_words(&bad).is_empty());
}
