use super::*;
use crate::action::{Action, dispatch};
use refdesk_core::Paths;

/// A directory under the system temp directory, removed on drop.
struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new() -> TempDir {
        use std::sync::atomic::{AtomicU32, Ordering};
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "refdesk-wp56-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create temp dir");
        TempDir(path)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn q(text: &str) -> SearchQuery {
    SearchQuery {
        text: text.to_string(),
        ..SearchQuery::default()
    }
}

fn opts(text: &str, case: bool, word: bool, regex: bool) -> SearchQuery {
    SearchQuery {
        text: text.to_string(),
        case_sensitive: case,
        whole_word: word,
        regex,
    }
}

/// A history with the given texts, the last one the newest.
fn history(texts: &[&str]) -> SearchHistory {
    let mut h = SearchHistory::default();
    for (i, t) in texts.iter().enumerate() {
        h.record(&q(t), i as i64 + 1);
    }
    h
}

// --- Recall ------------------------------------------------------------------------------

#[test]
fn up_walks_from_the_newest_to_the_oldest_and_stops_at_the_end() {
    let h = history(&["a", "b", "c"]);
    let mut r = Recall::default();
    let typed = q("zz");
    assert_eq!(r.older(&h, &typed), Some(q("c")));
    assert!(r.is_active());
    assert_eq!(r.older(&h, &q("c")), Some(q("b")));
    assert_eq!(r.older(&h, &q("b")), Some(q("a")));
    assert_eq!(r.older(&h, &q("a")), None, "stops at the oldest");
    assert_eq!(r.older(&h, &q("a")), None);
    // Still at the oldest: one down goes back to b.
    assert_eq!(r.newer(&h, &q("a")), Some(q("b")));
}

#[test]
fn down_comes_back_and_ends_at_the_draft() {
    let h = history(&["a", "b", "c"]);
    let mut r = Recall::default();
    let typed = opts("zz", true, false, true);
    assert_eq!(r.newer(&h, &typed), None, "not walking: nothing");
    r.older(&h, &typed);
    r.older(&h, &q("c"));
    assert_eq!(r.newer(&h, &q("b")), Some(q("c")));
    assert_eq!(
        r.newer(&h, &q("c")),
        Some(typed.clone()),
        "the text and the options typed before"
    );
    assert!(!r.is_active());
    assert_eq!(r.newer(&h, &typed), None, "the walk is over");
    // The next up starts at the newest again.
    assert_eq!(r.older(&h, &typed), Some(q("c")));
}

#[test]
fn the_newest_entry_equal_to_the_field_is_skipped() {
    let h = history(&["a", "b", "c"]);
    let mut r = Recall::default();
    assert_eq!(
        r.older(&h, &q("c")),
        Some(q("b")),
        "one press shows another text"
    );
    assert_eq!(r.older(&h, &q("b")), Some(q("a")));
    assert_eq!(r.newer(&h, &q("a")), Some(q("b")));
    assert_eq!(
        r.newer(&h, &q("b")),
        Some(q("c")),
        "the draft, which equals the newest entry"
    );
    assert!(!r.is_active());

    // With a single entry that is the field's text there is nothing else to show.
    let one = history(&["only"]);
    let mut r = Recall::default();
    assert_eq!(r.older(&one, &q("only")), None);
    assert!(!r.is_active());
    // The same text with other options is another entry.
    assert_eq!(
        r.older(&one, &opts("only", true, false, false)),
        Some(q("only"))
    );
}

#[test]
fn an_empty_history_gives_nothing() {
    let h = SearchHistory::default();
    let mut r = Recall::default();
    assert_eq!(r.older(&h, &q("x")), None);
    assert_eq!(r.newer(&h, &q("x")), None);
    assert!(!r.is_active());
}

#[test]
fn reset_starts_over_from_the_newest() {
    let h = history(&["a", "b", "c"]);
    let mut r = Recall::default();
    r.older(&h, &q(""));
    r.older(&h, &q("c"));
    r.reset();
    assert!(!r.is_active());
    assert_eq!(r.older(&h, &q("typed")), Some(q("c")));
    assert_eq!(r.newer(&h, &q("c")), Some(q("typed")));
}

#[test]
fn a_history_that_changes_during_the_walk_does_not_panic_or_lose_the_place() {
    let mut h = history(&["a", "b", "c", "d"]);
    let mut r = Recall::default();
    r.older(&h, &q("")); // d
    r.older(&h, &q("d")); // c
    r.older(&h, &q("c")); // b
    // The history shrinks to nothing under the walk.
    h.clear();
    assert_eq!(r.older(&h, &q("b")), None);
    assert!(!r.is_active(), "nothing left to walk");

    // An entry at the shown place is replaced: the place is clamped.
    let mut h = history(&["a", "b", "c", "d"]);
    let mut r = Recall::default();
    r.older(&h, &q(""));
    r.older(&h, &q("d"));
    r.older(&h, &q("c"));
    r.older(&h, &q("b")); // a, at the end
    h.remove(3);
    h.remove(2);
    assert!(r.newer(&h, &q("a")).is_some());
    r.older(&h, &q("x"));
    r.older(&h, &q("x"));
    r.older(&h, &q("x"));

    // The shown entry moved to the front (it was recorded in another tab): the walk goes on
    // from where the entry is now.
    let mut h = history(&["a", "b", "c"]);
    let mut r = Recall::default();
    r.older(&h, &q("")); // c
    r.older(&h, &q("c")); // b, at index 1
    h.record(&q("b"), 10); // now b, c, a
    assert_eq!(r.older(&h, &q("b")), Some(q("c")));
    assert_eq!(r.older(&h, &q("c")), Some(q("a")));
}

// --- Settle ------------------------------------------------------------------------------

fn recorded(step: SettleStep) -> (SearchQuery, Option<SearchQuery>) {
    match step {
        SettleStep::Record { query, replaces } => (query, replaces),
        other => panic!("expected Record, got {other:?}"),
    }
}

#[test]
fn a_query_is_recorded_once_after_two_seconds() {
    let mut s = Settle::default();
    let hello = q("hello");
    match s.observe(&hello, true, 10.0) {
        SettleStep::Wait(d) => assert!((d.as_secs_f64() - 2.0).abs() < 1e-9),
        other => panic!("{other:?}"),
    }
    match s.observe(&hello, true, 11.5) {
        SettleStep::Wait(d) => assert!((d.as_secs_f64() - 0.5).abs() < 1e-9),
        other => panic!("{other:?}"),
    }
    let (query, replaces) = recorded(s.observe(&hello, true, 12.0));
    assert_eq!(query, hello);
    assert_eq!(replaces, None);
    assert_eq!(s.observe(&hello, true, 12.1), SettleStep::Idle);
    assert_eq!(s.observe(&hello, true, 99.0), SettleStep::Idle);
}

#[test]
fn nothing_is_recorded_without_results_or_text() {
    let mut s = Settle::default();
    let x = q("nothing");
    assert_eq!(s.observe(&x, false, 0.0), SettleStep::Idle);
    assert_eq!(s.observe(&x, false, 30.0), SettleStep::Idle);
    // The results arrive late: the query has been stable all along.
    assert!(matches!(
        s.observe(&x, true, 31.0),
        SettleStep::Record { .. }
    ));
    let mut s = Settle::default();
    assert_eq!(s.observe(&q("  "), true, 0.0), SettleStep::Idle);
    assert_eq!(s.observe(&q("  "), true, 50.0), SettleStep::Idle);
}

#[test]
fn a_change_restarts_the_clock() {
    let mut s = Settle::default();
    s.observe(&q("a"), true, 0.0);
    assert!(matches!(s.observe(&q("a"), true, 1.9), SettleStep::Wait(_)));
    // The text changes: two seconds count from here.
    assert!(matches!(
        s.observe(&q("ab"), true, 2.0),
        SettleStep::Wait(_)
    ));
    assert!(matches!(
        s.observe(&q("ab"), true, 3.9),
        SettleStep::Wait(_)
    ));
    assert!(matches!(
        s.observe(&q("ab"), true, 4.0),
        SettleStep::Record { .. }
    ));
    // An option change restarts it too.
    s.observe(&opts("ab", true, false, false), true, 5.0);
    assert!(matches!(
        s.observe(&opts("ab", true, false, false), true, 6.0),
        SettleStep::Wait(_)
    ));
    assert!(matches!(
        s.observe(&opts("ab", true, false, false), true, 7.0),
        SettleStep::Record { .. }
    ));
}

#[test]
fn a_settled_beginning_is_offered_for_replacing() {
    let mut s = Settle::default();
    s.observe(&q("hel"), true, 0.0);
    let (query, replaces) = recorded(s.observe(&q("hel"), true, 2.0));
    assert_eq!((query, replaces), (q("hel"), None));
    s.observe(&q("hello"), true, 3.0);
    let (query, replaces) = recorded(s.observe(&q("hello"), true, 5.0));
    assert_eq!(query, q("hello"));
    assert_eq!(replaces, Some(q("hel")));
    // Only the one before: a third query replaces "hello", not "hel".
    s.observe(&q("hello world"), true, 6.0);
    let (_, replaces) = recorded(s.observe(&q("hello world"), true, 8.0));
    assert_eq!(replaces, Some(q("hello")));
}

#[test]
fn a_query_used_on_purpose_is_not_replaced_and_not_recorded_again() {
    let mut s = Settle::default();
    s.observe(&q("hel"), true, 0.0);
    s.used(&q("hel"));
    assert_eq!(
        s.observe(&q("hel"), true, 10.0),
        SettleStep::Idle,
        "already recorded"
    );
    s.observe(&q("hello"), true, 11.0);
    let (query, replaces) = recorded(s.observe(&q("hello"), true, 13.0));
    assert_eq!(query, q("hello"));
    assert_eq!(replaces, None, "Enter's \"hel\" stays");

    // A query used before it was ever observed is not recorded by settling either.
    let mut s = Settle::default();
    s.used(&q("found"));
    assert_eq!(s.observe(&q("found"), true, 0.0), SettleStep::Idle);
    assert_eq!(s.observe(&q("found"), true, 5.0), SettleStep::Idle);

    // Using a query after settling on an earlier one cuts the link to that one.
    let mut s = Settle::default();
    s.observe(&q("he"), true, 0.0);
    recorded(s.observe(&q("he"), true, 2.0));
    s.used(&q("help"));
    s.observe(&q("helpful"), true, 3.0);
    let (_, replaces) = recorded(s.observe(&q("helpful"), true, 5.0));
    assert_eq!(replaces, None);
}

#[test]
fn reset_forgets_what_was_recorded() {
    let mut s = Settle::default();
    s.observe(&q("a"), true, 0.0);
    recorded(s.observe(&q("a"), true, 2.0));
    s.reset();
    s.observe(&q("a"), true, 10.0);
    let (_, replaces) = recorded(s.observe(&q("a"), true, 12.0));
    assert_eq!(replaces, None);
}

// --- the lines of the list ---------------------------------------------------------------

#[test]
fn a_line_has_the_text_and_the_options_that_are_on() {
    let mut h = SearchHistory::default();
    h.record(&q("plain"), 1);
    h.record(&opts("SWS_EM_01004", true, true, false), 2);
    h.record(&opts("fo+\nbar", false, false, true), 3);
    h.record(&opts("all", true, true, true), 4);
    let lines = history_lines(&h);
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[0].text, "all");
    assert_eq!(lines[0].options, format!("Aa {} .*", tr("find.word_label")));
    assert_eq!(lines[1].text, "fo+ bar", "one line");
    assert_eq!(lines[1].options, ".*");
    assert_eq!(lines[2].text, "SWS_EM_01004");
    assert_eq!(lines[2].options, format!("Aa {}", tr("find.word_label")));
    assert_eq!(lines[3].text, "plain");
    assert_eq!(lines[3].options, "");
    assert_eq!(lines[3].accessible_name(), "plain");
    assert_eq!(lines[1].accessible_name(), "fo+ bar (.*)");
}

// --- dispatch ----------------------------------------------------------------------------

fn state_in(dir: &std::path::Path) -> AppState {
    let mut state = AppState::new();
    state.paths = Some(Paths::under(dir));
    state
}

fn file(dir: &std::path::Path) -> std::path::PathBuf {
    Paths::under(dir).search_history_file()
}

fn record_action(query: SearchQuery, replaces: Option<SearchQuery>) -> Action {
    Action::RecordSearch { query, replaces }
}

fn texts_of(state: &AppState) -> Vec<String> {
    state
        .search_history
        .entries()
        .iter()
        .map(|e| e.text.clone())
        .collect()
}

#[test]
fn recording_changes_the_state_and_the_file() {
    let dir = TempDir::new();
    let ctx = egui::Context::default();
    let mut state = state_in(dir.path());
    dispatch(&mut state, record_action(q("alpha"), None), &ctx);
    dispatch(
        &mut state,
        record_action(opts("beta", true, false, false), None),
        &ctx,
    );
    assert_eq!(texts_of(&state), ["beta", "alpha"]);
    let saved = SearchHistory::load(&file(dir.path()));
    assert_eq!(saved, state.search_history);
    assert!(saved.entries()[0].case_sensitive);
    // An empty query records nothing.
    dispatch(&mut state, record_action(q("  "), None), &ctx);
    assert_eq!(state.search_history.entries().len(), 2);
}

#[test]
fn a_typed_beginning_is_replaced_by_the_whole() {
    let dir = TempDir::new();
    let ctx = egui::Context::default();
    let mut state = state_in(dir.path());
    dispatch(&mut state, record_action(q("hel"), None), &ctx);
    dispatch(&mut state, record_action(q("hello"), Some(q("hel"))), &ctx);
    assert_eq!(texts_of(&state), ["hello"]);
    assert_eq!(SearchHistory::load(&file(dir.path())).entries().len(), 1);
    // Not a beginning: both stay.
    dispatch(
        &mut state,
        record_action(q("world"), Some(q("hello"))),
        &ctx,
    );
    assert_eq!(texts_of(&state), ["world", "hello"]);
}

#[test]
fn recording_the_newest_query_again_writes_nothing() {
    let dir = TempDir::new();
    let ctx = egui::Context::default();
    let mut state = state_in(dir.path());
    state.memory.set_clock(std::sync::Arc::new(|| 100));
    dispatch(&mut state, record_action(q("same"), None), &ctx);
    let path = file(dir.path());
    let before = std::fs::read(&path).unwrap();
    // Delete the file: a write would bring it back.
    std::fs::remove_file(&path).unwrap();
    state.memory.set_clock(std::sync::Arc::new(|| 200));
    for _ in 0..3 {
        dispatch(&mut state, record_action(q(" same "), None), &ctx);
    }
    assert!(!path.exists(), "no write for the newest query");
    assert_eq!(
        state.search_history.latest().map(|e| e.last_used),
        Some(100)
    );
    // The file had the first write's content.
    assert!(String::from_utf8_lossy(&before).contains("same"));
    // Another query writes again.
    dispatch(&mut state, record_action(q("other"), None), &ctx);
    assert!(path.exists());
}

#[test]
fn remove_and_clear_change_the_file_too() {
    let dir = TempDir::new();
    let ctx = egui::Context::default();
    let mut state = state_in(dir.path());
    for t in ["a", "b", "c"] {
        dispatch(&mut state, record_action(q(t), None), &ctx);
    }
    dispatch(&mut state, Action::RemoveSearchHistory(1), &ctx);
    assert_eq!(texts_of(&state), ["c", "a"]);
    assert_eq!(SearchHistory::load(&file(dir.path())), state.search_history);
    // Past the end: nothing happens.
    dispatch(&mut state, Action::RemoveSearchHistory(9), &ctx);
    assert_eq!(texts_of(&state), ["c", "a"]);

    assert!(state.status_notice.is_none());
    dispatch(&mut state, Action::ClearSearchHistory, &ctx);
    assert!(state.search_history.is_empty());
    assert!(SearchHistory::load(&file(dir.path())).is_empty());
    assert_eq!(
        state.status_notice.as_ref().map(|n| n.text.clone()),
        Some(tr("status.search_history_cleared").to_string())
    );
}

#[test]
fn without_a_place_to_save_everything_still_works() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    assert!(state.paths.is_none());
    dispatch(&mut state, record_action(q("a"), None), &ctx);
    dispatch(&mut state, record_action(q("b"), None), &ctx);
    dispatch(&mut state, Action::RemoveSearchHistory(0), &ctx);
    assert_eq!(texts_of(&state), ["a"]);
    dispatch(&mut state, Action::ClearSearchHistory, &ctx);
    assert!(state.search_history.is_empty());
}

#[test]
fn a_save_that_fails_is_only_logged() {
    let dir = TempDir::new();
    let ctx = egui::Context::default();
    let mut state = state_in(dir.path());
    // A file where the state directory should be: every write fails.
    std::fs::write(dir.path().join("state"), "not a directory").unwrap();
    dispatch(&mut state, record_action(q("a"), None), &ctx);
    assert_eq!(texts_of(&state), ["a"], "the history lives on in memory");
}

#[test]
fn the_history_is_still_there_after_a_restart() {
    let dir = TempDir::new();
    let ctx = egui::Context::default();
    let mut state = state_in(dir.path());
    dispatch(
        &mut state,
        record_action(opts("SWS_EM_01004", true, true, false), None),
        &ctx,
    );
    dispatch(&mut state, record_action(q("Execution"), None), &ctx);
    drop(state);

    let mut again = state_in(dir.path());
    assert!(again.search_history.is_empty());
    load_into(&mut again);
    assert_eq!(texts_of(&again), ["Execution", "SWS_EM_01004"]);
    assert!(again.search_history.entries()[1].whole_word);
}
