use super::super::normalize::tests::page;
use super::*;

fn q(text: &str) -> SearchQuery {
    SearchQuery {
        text: text.to_string(),
        ..SearchQuery::default()
    }
}

fn find(query: &SearchQuery, lines: &[&str]) -> Vec<SearchMatch> {
    let m = Matcher::new(query).unwrap();
    m.find_in_page(0, &page(lines), None)
}

fn found(query: &SearchQuery, lines: &[&str]) -> Vec<String> {
    find(query, lines).into_iter().map(|m| m.matched).collect()
}

#[test]
fn hyphenated_word_is_found_across_two_lines() {
    let ms = find(&q("specification"), &["the speci-", "fication says"]);
    assert_eq!(ms.len(), 1);
    let m = &ms[0];
    assert_eq!(m.matched, "specification");
    // "speci-" is original 4..10, "fication" 10..18: the range covers both lines.
    assert_eq!(m.chars, 4..18);
    assert_eq!(m.rects.len(), 2);
    assert_eq!(m.rects[0], crate::geom::Rect::new(40.0, 0.0, 100.0, 12.0));
    assert_eq!(m.rects[1], crate::geom::Rect::new(0.0, 20.0, 80.0, 32.0));
    assert!(m.cont.is_none());
    assert_eq!(m.before, "the ");
    assert_eq!(m.after, " says");
}

#[test]
fn the_context_keeps_the_letters_as_they_are_written() {
    let ms = find(&q("sws_em"), &["See SWS_EM_01004 in the", "PDF Spec"]);
    assert_eq!(ms.len(), 1);
    assert_eq!(ms[0].before, "See ");
    assert_eq!(ms[0].matched, "SWS_EM");
    assert_eq!(ms[0].after, "_01004 in the PDF Spec");
    // The match itself does not depend on it.
    assert_eq!(ms[0].chars, 4..10);
}

#[test]
fn a_page_with_a_letter_that_grows_when_lowercased_shows_the_folded_text() {
    // "ß" becomes "ss": the written text is one character shorter than the searched one,
    // so the context comes from the searched (folded) text and still lines up.
    let ms = find(&q("abc"), &["Straße ABC Def"]);
    assert_eq!(ms.len(), 1);
    assert_eq!(ms[0].before, "strasse ");
    assert_eq!(ms[0].matched, "abc");
    assert_eq!(ms[0].after, " def");
    assert_eq!(ms[0].chars, 7..10);
}

#[test]
fn line_break_is_a_space() {
    let ms = find(&q("state machine"), &["the state", "machine is"]);
    assert_eq!(ms.len(), 1);
    assert_eq!(ms[0].chars, 4..16);
    assert_eq!(ms[0].rects.len(), 2);
    assert_eq!(ms[0].matched, "state machine");
}

#[test]
fn ligature_is_found_and_the_range_is_the_ligature() {
    let ms = find(&q("file"), &["a \u{FB01}le b"]);
    assert_eq!(ms.len(), 1);
    assert_eq!(ms[0].chars, 2..5); // ﬁ, l, e
    // Searching the middle of a ligature still covers the whole glyph.
    let ms = find(&q("il"), &["a \u{FB01}le"]);
    assert_eq!(ms[0].chars, 2..4);
    // The query may use the ligature too.
    assert_eq!(found(&q("\u{FB01}le"), &["a file"]).len(), 1);
}

#[test]
fn case_options() {
    assert_eq!(found(&q("state"), &["State STATE state"]).len(), 3);
    let cs = SearchQuery {
        case_sensitive: true,
        ..q("State")
    };
    let ms = find(&cs, &["State STATE state"]);
    assert_eq!(ms.len(), 1);
    assert_eq!(ms[0].chars, 0..5);
}

#[test]
fn sharp_s_and_dotted_i_map_back_correctly() {
    // "straße" lowercases to "strasse": the match of "se" starts inside the ß.
    let ms = find(&q("sse"), &["Stra\u{00DF}e"]);
    assert_eq!(ms.len(), 1);
    assert_eq!(ms[0].chars, 4..6); // ß, e
    let ms = find(&q("strasse"), &["x Stra\u{00DF}e"]);
    assert_eq!(ms[0].chars, 2..8);
    // A match that ends in the middle of the ß still covers it.
    let ms = find(&q("stras"), &["Stra\u{00DF}e"]);
    assert_eq!(ms[0].chars, 0..5);
    // 'İ' becomes two characters; the text after it must still line up.
    let ms = find(&q("x"), &["\u{0130}\u{0130}x"]);
    assert_eq!(ms[0].chars, 2..3);
    // Case sensitive: ß is not "ss".
    let cs = SearchQuery {
        case_sensitive: true,
        ..q("strasse")
    };
    assert!(find(&cs, &["stra\u{00DF}e"]).is_empty());
}

#[test]
fn whole_word() {
    let ww = |t: &str| SearchQuery {
        whole_word: true,
        ..q(t)
    };
    assert_eq!(found(&ww("page"), &["pages"]).len(), 0);
    assert_eq!(found(&ww("page"), &["page."]).len(), 1);
    assert_eq!(
        found(&ww("page"), &["a page, pages, (page) page_x xpage"]).len(),
        2
    );
    assert_eq!(found(&ww("SWS_EM"), &["SWS_EM_01004"]).len(), 0);
    assert_eq!(found(&ww("SWS_EM_01004"), &["see SWS_EM_01004."]).len(), 1);
    // A later whole-word occurrence is found after a rejected one.
    assert_eq!(found(&ww("page"), &["pages page"]).len(), 1);
    // Non-word edges do not need a boundary.
    assert_eq!(found(&ww("(a)"), &["x(a)y"]).len(), 1);
}

fn re(t: &str) -> SearchQuery {
    SearchQuery {
        regex: true,
        ..q(t)
    }
}

#[test]
fn regex_matches_and_errors() {
    // Text is not lowercased for a regex; the regex handles case itself.
    let ms = found(
        &re(r"\bREQ_\d+"),
        &["see REQ_12 and req_7 but XREQ_3, REQ_"],
    );
    assert_eq!(ms, ["REQ_12", "req_7"]);
    let cs = SearchQuery {
        case_sensitive: true,
        ..re(r"\bREQ_\d+")
    };
    assert_eq!(found(&cs, &["REQ_12 req_7"]), ["REQ_12"]);
    // Upper-case classes keep working because the text keeps its case.
    assert_eq!(found(&cs.clone(), &["x"]).len(), 0);
    let upper = SearchQuery {
        case_sensitive: true,
        ..re(r"\p{Lu}+")
    };
    assert_eq!(found(&upper, &["abCDe"]), ["CD"]);
    // A pattern may span a line break, which is one space.
    assert_eq!(
        found(&re(r"state\s+machine"), &["state", "machine"]).len(),
        1
    );

    assert!(matches!(
        Matcher::new(&re("(unclosed")),
        Err(SearchError::InvalidRegex(m)) if !m.is_empty()
    ));
    assert!(matches!(Matcher::new(&re("")), Err(SearchError::Empty)));
    assert!(matches!(Matcher::new(&q("   ")), Err(SearchError::Empty)));
    assert!(matches!(Matcher::new(&q("")), Err(SearchError::Empty)));
}

#[test]
fn regex_skips_empty_matches() {
    // `x*` matches the empty string everywhere; only the real run is reported.
    assert_eq!(found(&re("x*"), &["ab xx cd x"]), ["xx", "x"]);
    assert!(found(&re("z*"), &["abc"]).is_empty());
    // Multi-byte text must not break the stepping.
    assert_eq!(found(&re("x*"), &["\u{00E4}x\u{00E4}"]), ["x"]);
}

#[test]
fn regex_whole_word() {
    let r = SearchQuery {
        whole_word: true,
        ..re(r"REQ_\d")
    };
    assert_eq!(found(&r, &["REQ_1 REQ_12 REQ_3"]), ["REQ_1", "REQ_3"]);
}

#[test]
fn white_space_in_the_text_matches_a_single_space() {
    assert_eq!(found(&q("a b"), &["a \t  b a   b"]).len(), 2);
    assert_eq!(found(&q("  a   b  "), &["a b"]).len(), 1);
}

#[test]
fn overlapping_candidates_are_not_reported() {
    let ms = find(&q("aa"), &["aaaa"]);
    assert_eq!(ms.len(), 2);
    assert_eq!(ms[0].chars, 0..2);
    assert_eq!(ms[1].chars, 2..4);
    assert_eq!(find(&q("aa"), &["aaa"]).len(), 1);
}

#[test]
fn no_match_in_empty_page() {
    let m = Matcher::new(&q("a")).unwrap();
    assert!(m.find_in_page(0, &PageText::default(), None).is_empty());
}

#[test]
fn context_is_cut_at_word_boundaries() {
    let words: Vec<String> = (0..30).map(|i| format!("word{i:02}")).collect();
    let line = words.join(" ");
    let ms = find(&q("word15"), &[line.as_str()]);
    let m = &ms[0];
    assert_eq!(m.matched, "word15");
    assert!(m.before.chars().count() <= 40 && m.before.chars().count() >= 30);
    assert!(m.before.starts_with("word"));
    assert!(m.before.ends_with(' '));
    assert!(m.after.chars().count() <= 40 && m.after.chars().count() >= 30);
    assert!(m.after.starts_with(' '));
    assert!(m.after.trim_end().ends_with(|c: char| c.is_ascii_digit()));
    assert!(m.after.trim().split(' ').all(|w| w.len() == 6));
    assert!(m.before.trim().split(' ').all(|w| w.len() == 6));
}

#[test]
fn context_of_a_very_long_word_is_cut_hard() {
    let long = "x".repeat(200);
    let line = format!("{long}needle{long}");
    let ms = find(&q("needle"), &[line.as_str()]);
    assert_eq!(ms[0].before.chars().count(), 40);
    assert_eq!(ms[0].after.chars().count(), 40);
}

#[test]
fn match_at_the_start_and_end_of_a_page() {
    let ms = find(&q("ab"), &["ab cd ab"]);
    assert_eq!(ms.len(), 2);
    assert_eq!(ms[0].before, "");
    assert_eq!(ms[0].after, " cd ab");
    assert_eq!(ms[1].before, "ab cd ");
    assert_eq!(ms[1].after, "");
    assert_eq!(ms[1].chars, 6..8);
}

#[test]
fn phrase_over_a_page_break_belongs_to_the_first_page() {
    let a = page(&["see the state", "machine"]);
    let b = page(&["diagram of it", "more"]);
    let m = Matcher::new(&q("machine diagram")).unwrap();
    let ms = m.find_in_page(3, &a, Some(&b));
    assert_eq!(ms.len(), 1);
    let hit = &ms[0];
    assert_eq!(hit.page, 3);
    assert_eq!(hit.chars, 13..20); // "machine"
    assert_eq!(hit.rects.len(), 1);
    let cont = hit.cont.as_ref().unwrap();
    assert_eq!(cont.page, 4);
    assert_eq!(cont.chars, 0..7); // "diagram"
    assert_eq!(cont.rects.len(), 1);
    assert_eq!(hit.matched, "machine diagram");
    assert_eq!(hit.after, " of it more");
    // The next page alone has no match: it is reported once, by the first page.
    assert!(m.find_in_page(4, &b, None).is_empty());
}

#[test]
fn hyphenated_word_over_a_page_break() {
    let a = page(&["the speci-"]);
    let b = page(&["fication"]);
    let m = Matcher::new(&q("specification")).unwrap();
    let ms = m.find_in_page(0, &a, Some(&b));
    assert_eq!(ms.len(), 1);
    assert_eq!(ms[0].chars, 4..9); // "speci" (the hyphen is not part of the page's range)
    let cont = ms[0].cont.as_ref().unwrap();
    assert_eq!(cont.chars, 0..8);
    // Without a next page there is nothing to find.
    assert!(m.find_in_page(0, &a, None).is_empty());
}

#[test]
fn match_inside_the_continuation_is_not_reported() {
    let a = page(&["tail"]);
    let b = page(&["head words"]);
    let m = Matcher::new(&q("head")).unwrap();
    assert!(m.find_in_page(0, &a, Some(&b)).is_empty());
    assert_eq!(m.find_in_page(1, &b, None).len(), 1);
}
