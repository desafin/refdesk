use super::*;

const CW: f32 = 10.0; // width of a character
const BOX_H: f32 = 12.0; // height of a character box and of a line
const PITCH: f32 = 16.0; // distance between the tops of two lines
const BLOCK_GAP: f32 = 8.0; // extra space before a new block

fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Rect {
    Rect::new(x0, y0, x1, y1)
}

/// Appends one block made of `lines` to `pt`; the first line has its top-left at `(x0, y0)`.
/// Returns the y of the top of the next line after the block.
fn add_block(pt: &mut PageText, x0: f32, y0: f32, lines: &[&str]) -> f32 {
    let line_start = pt.lines.len() as u32;
    let mut y = y0;
    let mut block_bounds: Option<Rect> = None;
    for text in lines {
        let first = pt.chars.len() as u32;
        for (i, ch) in text.chars().enumerate() {
            let x = x0 + i as f32 * CW;
            let (l, r, t, b) = (x, x + CW, y, y + BOX_H);
            pt.chars.push(TextChar {
                ch,
                quad: Quad {
                    ul: Point::new(l, t),
                    ur: Point::new(r, t),
                    ll: Point::new(l, b),
                    lr: Point::new(r, b),
                },
                size: 10.0,
            });
        }
        let last = pt.chars.len() as u32;
        let bounds = rect(x0, y, x0 + text.chars().count() as f32 * CW, y + BOX_H);
        block_bounds = Some(block_bounds.map_or(bounds, |a| a.union(&bounds)));
        pt.lines.push(TextLine {
            chars: first..last,
            bounds,
        });
        y += PITCH;
    }
    pt.blocks.push(TextBlock {
        lines: line_start..pt.lines.len() as u32,
        bounds: block_bounds.unwrap_or_default(),
    });
    y + BLOCK_GAP
}

/// A page whose blocks are stacked at `(x0, y0)`, one slice of lines per block.
fn page_at(x0: f32, y0: f32, blocks: &[&[&str]]) -> PageText {
    let mut pt = PageText::default();
    let mut y = y0;
    for b in blocks {
        y = add_block(&mut pt, x0, y, b);
    }
    pt
}

/// A page at `(72, 72)`.
fn page(blocks: &[&[&str]]) -> PageText {
    page_at(72.0, 72.0, blocks)
}

/// Index of column `col` of line `line`.
fn at(pt: &PageText, line: usize, col: u32) -> u32 {
    pt.lines[line].chars.start + col
}

/// Centre point of the box of character `i`.
fn centre(pt: &PageText, i: u32) -> Point {
    let b = pt.chars[i as usize].quad.bounds();
    Point::new((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0)
}

const PLAIN: CopyOptions = CopyOptions {
    join_lines: false,
    dehyphenate: false,
};
const JOIN: CopyOptions = CopyOptions {
    join_lines: true,
    dehyphenate: false,
};
const JOIN_DEHYPHEN: CopyOptions = CopyOptions {
    join_lines: true,
    dehyphenate: true,
};

fn pos(page: u32, ch: u32) -> TextPos {
    TextPos { page, ch }
}

// ---- char_at ----

#[test]
fn char_at_on_a_character() {
    let pt = page(&[&["hello world"]]);
    // Line top is 72; the box of column 3 spans x 102..112.
    assert_eq!(pt.char_at(Point::new(105.0, 78.0)), Some(3));
    assert_eq!(pt.char_at(Point::new(72.0, 72.0)), Some(0), "corner");
}

#[test]
fn char_at_right_margin_near_and_far() {
    let pt = page(&[&["hello"]]); // x 72..122, height 12
    let y = 78.0;
    assert_eq!(
        pt.char_at(Point::new(130.0, y)),
        Some(4),
        "8pt past the end"
    );
    assert_eq!(
        pt.char_at(Point::new(122.0 + 24.0, y)),
        Some(4),
        "exactly 2 heights"
    );
    assert_eq!(pt.char_at(Point::new(122.0 + 24.5, y)), None, "too far");
    assert_eq!(pt.char_at(Point::new(500.0, y)), None);
}

#[test]
fn char_at_left_margin() {
    let pt = page(&[&["hello"]]);
    assert_eq!(pt.char_at(Point::new(60.0, 78.0)), Some(0));
    assert_eq!(pt.char_at(Point::new(40.0, 78.0)), None);
}

#[test]
fn char_at_gap_between_lines_is_none() {
    let pt = page(&[&["hello", "world"]]);
    // Line 0 spans y 72..84, line 1 spans 88..100.
    assert_eq!(pt.char_at(Point::new(80.0, 86.0)), None);
    assert_eq!(pt.char_at(Point::new(80.0, 40.0)), None, "above the text");
    assert_eq!(pt.char_at(Point::new(80.0, 200.0)), None, "below the text");
}

#[test]
fn char_at_page_without_text_is_none() {
    let pt = PageText::default();
    assert_eq!(pt.char_at(Point::new(10.0, 10.0)), None);
}

#[test]
fn char_at_two_columns_picks_the_column_of_the_point() {
    let mut pt = page_at(72.0, 72.0, &[&["left col"]]);
    add_block(&mut pt, 300.0, 72.0, &["right col"]);
    assert_eq!(pt.char_at(Point::new(310.0, 78.0)), Some(8));
    // In the gap, closer to the right column (300) than to the left one (152).
    assert_eq!(pt.char_at(Point::new(290.0, 78.0)), Some(8));
}

// ---- nearest_char / caret_at ----

#[test]
fn nearest_char_outside_the_text() {
    let pt = page(&[&["hello", "world"]]);
    assert_eq!(pt.nearest_char(Point::new(0.0, 0.0)), Some(0), "top left");
    assert_eq!(
        pt.nearest_char(Point::new(90.0, 0.0)),
        Some(1),
        "above, over col 1"
    );
    assert_eq!(
        pt.nearest_char(Point::new(5.0, 80.0)),
        Some(0),
        "left of line 0"
    );
    assert_eq!(
        pt.nearest_char(Point::new(5.0, 95.0)),
        Some(5),
        "left of line 1"
    );
    assert_eq!(
        pt.nearest_char(Point::new(500.0, 500.0)),
        Some(9),
        "bottom right"
    );
    assert_eq!(
        pt.nearest_char(Point::new(90.0, 500.0)),
        Some(6),
        "below, over col 1"
    );
}

#[test]
fn nearest_char_in_the_gap_between_lines_picks_the_closer_line() {
    let pt = page(&[&["hello", "world"]]);
    assert_eq!(pt.nearest_char(Point::new(80.0, 85.0)), Some(0));
    assert_eq!(pt.nearest_char(Point::new(80.0, 87.0)), Some(5));
}

#[test]
fn nearest_char_without_text_is_none() {
    assert_eq!(PageText::default().nearest_char(Point::new(1.0, 1.0)), None);
    assert_eq!(PageText::default().caret_at(Point::new(1.0, 1.0)), None);
}

#[test]
fn caret_at_left_and_right_half_of_a_character() {
    let pt = page(&[&["hello"]]); // column 2 spans x 92..102, middle 97
    let y = 78.0;
    assert_eq!(pt.caret_at(Point::new(93.0, y)), Some(2), "left half");
    assert_eq!(pt.caret_at(Point::new(96.9, y)), Some(2));
    assert_eq!(pt.caret_at(Point::new(97.1, y)), Some(3), "right half");
    assert_eq!(pt.caret_at(Point::new(101.0, y)), Some(3));
}

#[test]
fn caret_at_page_corners_and_margins() {
    let pt = page(&[&["hello", "world"]]);
    assert_eq!(pt.caret_at(Point::new(0.0, 0.0)), Some(0), "top left");
    assert_eq!(
        pt.caret_at(Point::new(500.0, 500.0)),
        Some(10),
        "after the last char"
    );
    assert_eq!(
        pt.caret_at(Point::new(500.0, 78.0)),
        Some(5),
        "right of line 0"
    );
    assert_eq!(
        pt.caret_at(Point::new(0.0, 95.0)),
        Some(5),
        "left of line 1"
    );
}

// ---- two columns ----

#[test]
fn two_column_range_stays_in_the_left_column() {
    // Reading order: the whole left column, then the whole right column.
    let mut pt = page_at(72.0, 72.0, &[&["left one", "left two", "left three"]]);
    add_block(
        &mut pt,
        320.0,
        72.0,
        &["right one", "right two", "right three"],
    );
    // Drag from line 0 of the left column to line 2 of the left column, ending the pointer
    // far over in the right column's x range on the same row as line 2.
    let a = pt.caret_at(Point::new(80.0, 78.0)).unwrap_or(0);
    let b = pt.caret_at(Point::new(150.0, 112.0)).unwrap_or(0);
    assert!(a < b);
    let rects = pt.rects(a..b);
    assert_eq!(rects.len(), 3);
    for r in &rects {
        assert!(
            r.x0 >= 72.0 && r.x1 <= 72.0 + 10.0 * CW,
            "rect {r:?} left the column"
        );
    }
}

#[test]
fn two_column_drag_end_in_the_gutter_picks_nearest_column() {
    let mut pt = page_at(72.0, 72.0, &[&["left one", "left two"]]);
    add_block(&mut pt, 320.0, 72.0, &["right one", "right two"]);
    // Row of line 1 (y 88..100), x in the gutter, closer to the left column (ends at 152).
    let end = pt.caret_at(Point::new(200.0, 94.0));
    assert_eq!(end, Some(16), "after the last char of 'left two'");
}

// ---- word_at ----

fn word(pt: &PageText, line: usize, col: u32) -> String {
    let r = pt.word_at(at(pt, line, col));
    pt.chars[r.start as usize..r.end as usize]
        .iter()
        .map(|c| c.ch)
        .collect()
}

#[test]
fn word_at_ordinary_word() {
    let pt = page(&[&["the quick fox"]]);
    assert_eq!(word(&pt, 0, 5), "quick");
    assert_eq!(word(&pt, 0, 4), "quick", "first letter");
    assert_eq!(word(&pt, 0, 8), "quick", "last letter");
    assert_eq!(pt.word_at(5), 4..9);
}

#[test]
fn word_at_stops_before_the_full_stop() {
    let pt = page(&[&["It ends here. Next"]]);
    assert_eq!(word(&pt, 0, 9), "here");
    assert_eq!(pt.word_at(at(&pt, 0, 12)), 12..13, "the dot itself");
}

#[test]
fn word_at_dotted_number_is_one_word() {
    let pt = page(&[&["see 7.3.2 for"]]);
    assert_eq!(word(&pt, 0, 4), "7.3.2");
    assert_eq!(word(&pt, 0, 5), "7.3.2", "on the dot");
    assert_eq!(word(&pt, 0, 8), "7.3.2");
}

#[test]
fn word_at_trailing_dot_after_a_number_is_not_included() {
    let pt = page(&[&["in 7.3. Then"]]);
    assert_eq!(word(&pt, 0, 3), "7.3");
    assert_eq!(pt.word_at(at(&pt, 0, 6)), 6..7);
}

#[test]
fn word_at_identifier_with_underscores() {
    let pt = page(&[&["id SWS_EM_01004 ok"]]);
    assert_eq!(word(&pt, 0, 3), "SWS_EM_01004");
    assert_eq!(word(&pt, 0, 9), "SWS_EM_01004");
}

#[test]
fn word_at_two_words_around_a_dot() {
    let pt = page(&[&["foo.bar"]]);
    assert_eq!(word(&pt, 0, 1), "foo");
    assert_eq!(word(&pt, 0, 5), "bar");
    assert_eq!(pt.word_at(3), 3..4);
}

#[test]
fn word_at_space_and_punctuation_is_one_char() {
    let pt = page(&[&["a  (b)"]]);
    assert_eq!(pt.word_at(1), 1..2, "space");
    assert_eq!(pt.word_at(2), 2..3, "second space");
    assert_eq!(pt.word_at(3), 3..4, "paren");
}

#[test]
fn word_at_does_not_cross_lines() {
    let pt = page(&[&["state", "machine"]]);
    assert_eq!(word(&pt, 0, 4), "state", "word at the end of a line");
    assert_eq!(word(&pt, 1, 0), "machine", "word at the start of a line");
    assert_eq!(pt.word_at(4), 0..5);
    assert_eq!(pt.word_at(5), 5..12);
}

#[test]
fn word_at_unicode_letters_and_out_of_range() {
    let pt = page(&[&["한글 text"]]);
    assert_eq!(pt.word_at(1), 0..2);
    assert_eq!(pt.word_at(99), 7..7);
}

// ---- line_of / block_of ----

#[test]
fn line_of_gives_the_whole_line() {
    let pt = page(&[&["hello", "big", "world"]]);
    assert_eq!(pt.line_of(0), 0..5);
    assert_eq!(pt.line_of(4), 0..5);
    assert_eq!(pt.line_of(5), 5..8);
    assert_eq!(pt.line_of(12), 8..13);
    assert_eq!(pt.line_of(13), 13..13, "past the end");
}

#[test]
fn block_of_gives_the_whole_paragraph() {
    let pt = page(&[&["one two", "three"], &["four"], &["five", "six"]]);
    // Characters: 0..7 | 7..12 | 12..16 | 16..20 | 20..23
    assert_eq!(pt.block_of(0), 0..12);
    assert_eq!(pt.block_of(11), 0..12);
    assert_eq!(pt.block_of(12), 12..16);
    assert_eq!(pt.block_of(22), 16..23);
    assert_eq!(pt.block_of(99), 23..23);
}

// ---- rects ----

#[test]
fn rects_part_of_one_line() {
    let pt = page(&[&["hello world"]]);
    let r = pt.rects(2..5);
    assert_eq!(r, vec![rect(92.0, 72.0, 122.0, 84.0)]);
}

#[test]
fn rects_over_three_lines_gives_three_rects() {
    let pt = page(&[&["hello", "big world", "end"]]);
    // Characters: 0..5 | 5..14 | 14..17. From col 3 of line 0 to col 2 of line 2.
    let r = pt.rects(3..16);
    assert_eq!(
        r,
        vec![
            rect(102.0, 72.0, 122.0, 84.0),
            rect(72.0, 88.0, 162.0, 100.0),
            rect(72.0, 104.0, 92.0, 116.0),
        ]
    );
}

#[test]
fn rects_empty_and_out_of_range() {
    let pt = page(&[&["hello"]]);
    assert!(pt.rects(2..2).is_empty());
    let (hi, lo) = (4, 2);
    assert!(pt.rects(hi..lo).is_empty(), "reversed range");
    assert!(pt.rects(5..9).is_empty(), "entirely past the end");
    assert_eq!(
        pt.rects(3..99),
        vec![rect(102.0, 72.0, 122.0, 84.0)],
        "cut off"
    );
    assert!(PageText::default().rects(0..3).is_empty());
}

// ---- text ----

#[test]
fn text_without_joining_keeps_every_line_break() {
    let pt = page(&[&["one two", "three"], &["four"]]);
    assert_eq!(pt.text(0..16, PLAIN), "one two\nthree\nfour");
}

#[test]
fn text_part_of_a_line_and_trailing_whitespace_is_removed() {
    let pt = page(&[&["one two ", "three"]]);
    assert_eq!(pt.text(4..8, PLAIN), "two");
    assert_eq!(pt.text(0..0, PLAIN), "");
    assert_eq!(pt.text(0..99, PLAIN), "one two \nthree");
}

#[test]
fn text_joining_lines_within_a_paragraph() {
    let pt = page(&[&["one two", "three"], &["four", "five"]]);
    assert_eq!(pt.text(0..21, JOIN), "one two three\nfour five");
}

#[test]
fn text_joining_does_not_double_a_space_at_the_line_end() {
    let pt = page(&[&["one two ", "three"]]);
    assert_eq!(pt.text(0..13, JOIN), "one two three");
}

#[test]
fn text_joining_keeps_unblocked_lines_apart() {
    let mut pt = page(&[&["one", "two"]]);
    pt.blocks.clear();
    assert_eq!(pt.text(0..6, JOIN), "one\ntwo");
}

#[test]
fn text_dehyphenate_joins_the_word() {
    let pt = page(&[&["the speci-", "fication says"]]);
    assert_eq!(pt.text(0..23, JOIN_DEHYPHEN), "the specification says");
    assert_eq!(pt.text(0..23, JOIN), "the speci- fication says");
    assert_eq!(pt.text(0..23, PLAIN), "the speci-\nfication says");
}

#[test]
fn text_dehyphenate_keeps_hyphen_before_uppercase() {
    let pt = page(&[&["use Wi-", "Fi now"]]);
    assert_eq!(pt.text(0..13, JOIN_DEHYPHEN), "use Wi- Fi now");
}

#[test]
fn text_dehyphenate_keeps_numeric_ranges() {
    let pt = page(&[&["pages 1-", "2 only"]]);
    assert_eq!(pt.text(0..14, JOIN_DEHYPHEN), "pages 1- 2 only");
    let pt = page(&[&["pages x-", "2 only"]]);
    assert_eq!(pt.text(0..14, JOIN_DEHYPHEN), "pages x- 2 only");
}

#[test]
fn text_dehyphenate_does_not_join_across_paragraphs() {
    let pt = page(&[&["a speci-"], &["fication"]]);
    assert_eq!(pt.text(0..16, JOIN_DEHYPHEN), "a speci-\nfication");
}

#[test]
fn text_dehyphenate_needs_a_letter_before_the_hyphen() {
    let pt = page(&[&["a -", "b"]]);
    assert_eq!(pt.text(0..4, JOIN_DEHYPHEN), "a - b");
}

#[test]
fn text_out_of_range_is_cut() {
    let pt = page(&[&["abc"]]);
    assert_eq!(pt.text(1..100, PLAIN), "bc");
    assert_eq!(pt.text(50..100, PLAIN), "");
}

// ---- Selection ----

#[test]
fn selection_ordered_when_dragged_backwards() {
    let sel = Selection {
        anchor: pos(3, 5),
        focus: pos(2, 40),
    };
    assert_eq!(sel.ordered(), (pos(2, 40), pos(3, 5)));
    assert_eq!(sel.pages(), 2..=3);
    let same_page = Selection {
        anchor: pos(1, 9),
        focus: pos(1, 2),
    };
    assert_eq!(same_page.ordered(), (pos(1, 2), pos(1, 9)));
    let fwd = Selection {
        anchor: pos(0, 1),
        focus: pos(0, 4),
    };
    assert_eq!(fwd.ordered(), (pos(0, 1), pos(0, 4)));
}

#[test]
fn selection_is_empty() {
    let p = pos(1, 3);
    assert!(
        Selection {
            anchor: p,
            focus: p
        }
        .is_empty()
    );
    assert!(
        !Selection {
            anchor: p,
            focus: pos(1, 4)
        }
        .is_empty()
    );
    assert!(
        !Selection {
            anchor: p,
            focus: pos(2, 3)
        }
        .is_empty()
    );
}

#[test]
fn selection_range_on_a_single_page() {
    let sel = Selection {
        anchor: pos(4, 8),
        focus: pos(4, 3),
    };
    assert_eq!(sel.range_on(4, 20), Some(3..8));
    assert_eq!(sel.range_on(3, 20), None);
    assert_eq!(sel.range_on(5, 20), None);
    assert_eq!(sel.range_on(4, 5), Some(3..5), "clamped to the page");
    let empty = Selection {
        anchor: pos(4, 3),
        focus: pos(4, 3),
    };
    assert_eq!(empty.range_on(4, 20), None);
}

#[test]
fn selection_range_on_three_pages() {
    let sel = Selection {
        anchor: pos(5, 12),
        focus: pos(3, 4),
    };
    assert_eq!(sel.range_on(2, 30), None);
    assert_eq!(sel.range_on(3, 30), Some(4..30), "first page: the tail");
    assert_eq!(sel.range_on(4, 25), Some(0..25), "middle page: all of it");
    assert_eq!(sel.range_on(5, 40), Some(0..12), "last page: the head");
    assert_eq!(sel.range_on(6, 40), None);
    assert_eq!(sel.range_on(4, 0), None, "middle page without text");
}

fn three_pages() -> Vec<Arc<PageText>> {
    vec![
        Arc::new(page(&[&["p0 first", "p0 second"]])), // 8 + 9 chars
        Arc::new(page(&[&["p1 only"]])),               // 7 chars
        Arc::new(page(&[&["p2 first", "p2 second"]])),
    ]
}

#[test]
fn selection_text_over_three_pages() {
    let pages = three_pages();
    let get = |n: u32| pages.get(n as usize).cloned();
    let sel = Selection {
        anchor: pos(0, 3),
        focus: pos(2, 11),
    };
    assert_eq!(
        selection_text(&sel, get, PLAIN),
        "first\np0 second\np1 only\np2 first\np2"
    );
}

#[test]
fn selection_text_within_one_page_and_reversed() {
    let pages = three_pages();
    let get = |n: u32| pages.get(n as usize).cloned();
    let sel = Selection {
        anchor: pos(0, 11),
        focus: pos(0, 3),
    };
    assert_eq!(selection_text(&sel, get, PLAIN), "first\np0");
    let empty = Selection {
        anchor: pos(0, 3),
        focus: pos(0, 3),
    };
    assert_eq!(selection_text(&empty, get, PLAIN), "");
}

#[test]
fn selection_text_skips_pages_without_text() {
    let pages = three_pages();
    let get = |n: u32| {
        if n == 1 {
            None
        } else {
            pages.get(n as usize).cloned()
        }
    };
    let sel = Selection {
        anchor: pos(0, 8),
        focus: pos(2, 4),
    };
    assert_eq!(selection_text(&sel, get, PLAIN), "p0 second\np2 f");
}

#[test]
fn selection_text_passes_the_copy_options() {
    let pages = [Arc::new(page(&[&["the speci-", "fication"]]))];
    let get = |n: u32| pages.get(n as usize).cloned();
    let sel = Selection {
        anchor: pos(0, 0),
        focus: pos(0, 18),
    };
    assert_eq!(
        selection_text(&sel, get, JOIN_DEHYPHEN),
        "the specification"
    );
}

// ---- line numbers of captures (SHOT-9) ----

/// A page made of lines with the given bounds `(x0, y0, x1, y1)`, in this reading order. The
/// line numbers look at the bounds only.
fn lines_at(bounds: &[(f32, f32, f32, f32)]) -> PageText {
    PageText {
        lines: bounds
            .iter()
            .map(|&(x0, y0, x1, y1)| TextLine {
                chars: 0..0,
                bounds: rect(x0, y0, x1, y1),
            })
            .collect(),
        ..PageText::default()
    }
}

#[test]
fn a_capture_is_named_after_the_first_line_it_covers() {
    // Lines at y 72..84, 88..100, 104..116, x 72..(72 + 10 per character).
    let pt = page(&[&["first line", "second line", "third line"]]);
    assert_eq!(pt.line_number_in(rect(60.0, 70.0, 300.0, 200.0)), 1);
    assert_eq!(pt.line_number_in(rect(60.0, 86.0, 300.0, 200.0)), 2);
    // Only the middle line, and only part of its width.
    assert_eq!(pt.line_number_in(rect(100.0, 87.0, 110.0, 101.0)), 2);
    assert_eq!(pt.line_number_in(rect(100.0, 103.0, 110.0, 117.0)), 3);
}

#[test]
fn half_the_height_of_a_line_is_enough() {
    let pt = page(&[&["first line", "second line"]]);
    // Line 1 is 72..84 (12 high): 6 points of it count, 5.5 do not.
    assert_eq!(pt.line_number_in(rect(72.0, 78.0, 200.0, 200.0)), 1);
    assert_eq!(pt.line_number_in(rect(72.0, 78.5, 200.0, 200.0)), 2);
    // The same at the bottom edge of the rectangle, for line 2 (88..100).
    assert_eq!(pt.line_number_in(rect(72.0, 86.0, 200.0, 94.0)), 2);
    assert_eq!(pt.line_number_in(rect(72.0, 86.0, 200.0, 93.5)), 1);
    // Touching a line on its side is no horizontal overlap.
    let right_of = pt.lines[0].bounds.x1;
    assert_eq!(
        pt.line_number_in(rect(right_of, 0.0, right_of + 50.0, 30.0)),
        0
    );
}

#[test]
fn rows_are_counted_from_the_top_whatever_the_reading_order() {
    // As in a real PDF: the engine reads the page number at the bottom first, a heading, then
    // a table whose cells are lines of their own, three to a row.
    let pt = lines_at(&[
        (300.0, 808.9, 310.0, 818.8), // "ii", the page number
        (72.0, 63.5, 250.0, 79.8),    // "Revision history"
        (72.0, 98.1, 120.0, 108.6),   // "Version"
        (200.0, 98.1, 230.0, 108.6),  // "Date"
        (300.0, 98.1, 350.0, 108.6),  // "Changes"
        (72.0, 118.4, 90.0, 128.9),   // "0.9"
        (200.0, 118.4, 260.0, 128.9), // "2025-11-20"
        (300.0, 118.4, 400.0, 128.9), // "Draft for review."
    ]);
    assert_eq!(pt.line_number_in(rect(60.0, 60.0, 300.0, 85.0)), 1);
    // A table row is one line, whichever cell the rectangle starts in.
    assert_eq!(pt.line_number_in(rect(60.0, 95.0, 420.0, 135.0)), 2);
    assert_eq!(pt.line_number_in(rect(290.0, 95.0, 420.0, 112.0)), 2);
    assert_eq!(pt.line_number_in(rect(190.0, 115.0, 270.0, 132.0)), 3);
    // The page number is the last line, and a whole page starts at the heading.
    assert_eq!(pt.line_number_in(rect(290.0, 800.0, 320.0, 830.0)), 4);
    assert_eq!(pt.line_number_in(rect(0.0, 0.0, 612.0, 842.0)), 1);
}

#[test]
fn lines_side_by_side_share_their_row() {
    // Two columns whose lines stand at the same heights: the left column has three lines,
    // the right one two, read after the whole left column.
    let mut pt = PageText::default();
    add_block(&mut pt, 72.0, 72.0, &["left one", "left two", "left three"]);
    add_block(&mut pt, 300.0, 72.0, &["right one", "right two"]);
    assert_eq!(pt.lines.len(), 5);
    assert_eq!(pt.line_number_in(rect(290.0, 70.0, 400.0, 90.0)), 1);
    assert_eq!(pt.line_number_in(rect(290.0, 86.0, 400.0, 130.0)), 2);
    assert_eq!(pt.line_number_in(rect(60.0, 100.0, 400.0, 130.0)), 3);
    // Across both columns: the topmost row.
    assert_eq!(pt.line_number_in(rect(60.0, 86.0, 400.0, 130.0)), 2);
}

#[test]
fn a_raised_or_taller_line_joins_its_row_and_steps_do_not_chain() {
    // A superscript (its centre is inside the line) and a taller heading beside small text
    // (the small line's centre is inside it) are in the row of the line they stand beside.
    let pt = lines_at(&[
        (72.0, 100.0, 200.0, 112.0),  // a line
        (200.0, 97.0, 206.0, 104.0),  // a raised footnote mark after it
        (72.0, 140.0, 150.0, 170.0),  // a tall heading
        (160.0, 150.0, 300.0, 160.0), // small text beside it
        (72.0, 180.0, 200.0, 192.0),  // the next line
    ]);
    assert_eq!(pt.line_number_in(rect(199.0, 96.0, 207.0, 105.0)), 1);
    assert_eq!(pt.line_number_in(rect(155.0, 148.0, 310.0, 162.0)), 2);
    assert_eq!(pt.line_number_in(rect(60.0, 178.0, 210.0, 194.0)), 3);
    // Lines that step down 4 points at a time: the second is in the first one's row, the third
    // would be in the second one's but is compared with the first line of the row, so the
    // steps do not chain into one row.
    let steps = lines_at(&[
        (72.0, 100.0, 150.0, 112.0),
        (160.0, 104.0, 240.0, 116.0),
        (250.0, 108.0, 330.0, 120.0),
    ]);
    assert_eq!(steps.line_number_in(rect(155.0, 103.0, 245.0, 117.0)), 1);
    assert_eq!(steps.line_number_in(rect(245.0, 107.0, 335.0, 121.0)), 2);
}

#[test]
fn a_figure_is_named_after_the_nearest_line_above_it() {
    let mut pt = PageText::default();
    // Left column: rows 1 to 4, down to y 132. Right column: rows 1 and 2, down to y 100.
    add_block(&mut pt, 72.0, 72.0, &["l1", "l2", "l3", "l4"]);
    add_block(&mut pt, 300.0, 72.0, &["r1", "r2"]);
    // Under the left column.
    assert_eq!(pt.line_number_in(rect(72.0, 300.0, 90.0, 400.0)), 4);
    // Under the right column: the row of its last line, though the left column goes lower.
    assert_eq!(pt.line_number_in(rect(300.0, 300.0, 320.0, 400.0)), 2);
    // In the gutter or beside everything: the lowest line of all.
    assert_eq!(pt.line_number_in(rect(200.0, 300.0, 250.0, 400.0)), 4);
    // A bottom on the top edge of the rectangle counts as above it.
    let bottom = pt.lines[0].bounds.y1;
    assert_eq!(pt.line_number_in(rect(72.0, bottom, 90.0, bottom + 2.0)), 1);
    // Above all text, nothing is above it.
    assert_eq!(pt.line_number_in(rect(72.0, 10.0, 400.0, 60.0)), 0);
}

#[test]
fn a_page_without_lines_gives_zero_and_a_whole_page_its_first_line() {
    let whole = rect(0.0, 0.0, 612.0, 792.0);
    assert_eq!(PageText::default().line_number_in(whole), 0);
    let pt = page(&[&["header"], &["body one", "body two"]]);
    assert_eq!(pt.line_number_in(whole), 1);
    // The engine reads the lower right line first; the row at the top is still 1.
    let mut columns = PageText::default();
    add_block(&mut columns, 300.0, 50.0, &["right first in order"]);
    add_block(&mut columns, 72.0, 30.0, &["left, higher"]);
    assert_eq!(columns.line_number_in(whole), 1);
    assert_eq!(columns.line_number_in(rect(290.0, 45.0, 520.0, 70.0)), 2);
}

#[test]
fn centre_helper_hits_its_character() {
    // Guards the test helpers themselves: the centre of every box maps back to it.
    let pt = page(&[&["ab", "cd"]]);
    for i in 0..4 {
        assert_eq!(pt.char_at(centre(&pt, i)), Some(i));
    }
}
