//! The search of a PDF view: the search bar above it, the highlights over its pages and the
//! result list beside the window (FIND-1 ~ FIND-6, `docs/ARCHITECTURE.md` §4.8).
//!
//! The search itself is `refdesk_core::SearchJob`, which runs on its own thread. This module
//! decides what the screen shows of it, and everything that decides something is a plain function
//! or a method of [`SearchState`] that does not touch egui, so it is tested without a window
//! (rule R-10): which match is the current one, where the next and the previous one are, how the
//! list wraps around, where the view has to scroll to show a match, which rectangles of which
//! pages are highlighted, how the result list is laid out, and when a typed query starts a search.
//! [`show_bar`] and [`show_results_panel`] only draw those results and turn input into calls.
//!
//! The state of a search belongs to a view ([`crate::views::pdf_view::PdfViewUiState::search`]),
//! so every tab searches on its own. It is not saved.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{
    Button, Color32, Frame, Id, Key, Modifiers, Panel, Popup, PopupCloseBehavior, Pos2, RichText,
    ScrollArea, Sense, Stroke, TextEdit, TextStyle, Ui, WidgetInfo, vec2,
};
use refdesk_core::{
    DocumentHandle, DocumentInfo, Location, Notifier, Outline, PageLayout, Place, Point,
    Rect as PageRect, ScopeChoice, SearchError, SearchHistory, SearchJob, SearchMatch, SearchQuery,
    SearchSnapshot, Size, scope_choices, selection_text,
};

use crate::action::Action;
use crate::i18n::tr;
use crate::panels::breadcrumb::{SEPARATOR, ellipsize};
use crate::panels::search_history::{self, HistoryEvent, Recall, Settle, SettleStep};
use crate::state::{AppState, DocStore, PdfTab, Tab, TabId, TabStore, WindowId};
use crate::views::copy_text::{self, Part};
use crate::views::links::page_label;
use crate::views::pdf_view::anchor_at;
use crate::views::selection::COPY_OPTIONS;

/// A typed query starts a search this long after the last keystroke.
pub const INPUT_DELAY_SECS: f64 = 0.15;
/// The longest selected text that "Find" takes over into the input field, in characters.
pub const MAX_SELECTION_CHARS: usize = 200;
/// How long the "continued from the start" notice stays, in seconds.
pub const WRAP_NOTICE_SECS: f64 = 1.5;
/// The width of the result list that has not been resized.
pub const DEFAULT_RESULTS_WIDTH: f32 = 320.0;
/// The narrowest and the widest the result list can be dragged to.
pub const RESULTS_WIDTH_RANGE: (f32, f32) = (180.0, 800.0);
/// A match counts as comfortably in view when it is at least this fraction of the viewport
/// height away from the top and the bottom edge.
const REVEAL_MARGIN: f32 = 0.1;
/// The same for the left and right edge, in logical pixels.
const REVEAL_MARGIN_X: f32 = 16.0;
/// The text before a match is cut to this many characters in the result list, so that the match
/// itself stays in view in a narrow panel.
const BEFORE_CHARS: usize = 24;
/// The matched text is cut to this many characters in the result list.
const MATCH_CHARS: usize = 80;

// ---------------------------------------------------------------------------------------------
// Pure logic: the selected text as a query
// ---------------------------------------------------------------------------------------------

/// The query a selected text makes. `raw` is the text as selected, one `\n` per line end.
///
/// `strict` (Ctrl+F) takes a selection of one line of at most [`MAX_SELECTION_CHARS`] characters
/// and nothing else, so a selected paragraph does not become a search for the whole paragraph.
/// Not strict (the context menu entry, where the user asked for this text) joins the lines with
/// blanks and cuts the text at [`MAX_SELECTION_CHARS`].
pub fn selection_query(raw: &str, strict: bool) -> Option<String> {
    if strict {
        let text = raw.trim();
        let ok = !text.is_empty()
            && !text.contains(['\n', '\r'])
            && text.chars().count() <= MAX_SELECTION_CHARS;
        return ok.then(|| text.to_owned());
    }
    let joined = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if joined.is_empty() {
        return None;
    }
    Some(joined.chars().take(MAX_SELECTION_CHARS).collect())
}

// ---------------------------------------------------------------------------------------------
// Pure logic: which match is the current one
// ---------------------------------------------------------------------------------------------

/// Where a match starts: its page and the top-left corner of its first rectangle.
pub fn match_start(m: &SearchMatch) -> Location {
    let (x, y) = m.rects.first().map_or((0.0, 0.0), |r| (r.x0, r.y0));
    Location::new(m.page, x, y)
}

/// A match that does not move when matches are added before it: the page and the first
/// character. The list of matches is in document order, so the key finds it again by bisection.
pub type MatchKey = (u32, u32);

/// The key of a match.
pub fn match_key(m: &SearchMatch) -> MatchKey {
    (m.page, m.chars.start)
}

/// The index of the match with this key, if it is there.
pub fn find_key(matches: &[SearchMatch], key: MatchKey) -> Option<usize> {
    let i = matches.partition_point(|m| match_key(m) < key);
    matches.get(i).filter(|m| match_key(m) == key).map(|_| i)
}

/// Whether a match starts at `from` or after it (page first, then the height of its first line).
fn starts_at_or_after(m: &SearchMatch, from: Location) -> bool {
    m.page > from.page || (m.page == from.page && match_start(m).y >= from.y)
}

/// The first match at or after `from`. When there is none: the first match of the document if the
/// search `finished` (the search wraps around), else `None` (a later page may still have one).
pub fn next_from(matches: &[SearchMatch], from: Location, finished: bool) -> Option<usize> {
    let first = matches.partition_point(|m| m.page < from.page);
    matches[first..]
        .iter()
        .position(|m| starts_at_or_after(m, from))
        .map(|i| i + first)
        .or_else(|| (finished && !matches.is_empty()).then_some(0))
}

/// The last match before `from`. When there is none: the last match of the document if the search
/// `finished`, else `None`.
pub fn prev_from(matches: &[SearchMatch], from: Location, finished: bool) -> Option<usize> {
    let end = matches.partition_point(|m| m.page <= from.page);
    matches[..end]
        .iter()
        .rposition(|m| !starts_at_or_after(m, from))
        .or_else(|| (finished && !matches.is_empty()).then(|| matches.len() - 1))
}

/// The result of stepping from one match to the next or the previous.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    /// The match stepped to.
    pub index: usize,
    /// The step went past the end (or the start) of the document and wrapped around.
    pub wrapped: bool,
}

/// The match after (or before) match `current` of `len` matches. Past the last match it wraps to
/// the first one, and the other way round, once the search has `finished`; before that there is
/// nothing to step to, because the matches that come later are not known yet.
pub fn step_index(len: usize, current: usize, forward: bool, finished: bool) -> Option<Step> {
    if len == 0 || current >= len {
        return None;
    }
    let (index, wrapped) = if forward {
        if current + 1 < len {
            (current + 1, false)
        } else if finished {
            (0, true)
        } else {
            return None;
        }
    } else if current > 0 {
        (current - 1, false)
    } else if finished {
        (len - 1, true)
    } else {
        return None;
    };
    Some(Step { index, wrapped })
}

// ---------------------------------------------------------------------------------------------
// Pure logic: highlights
// ---------------------------------------------------------------------------------------------

/// Which matches lie on which page: built once per snapshot, so that drawing a frame looks at
/// the matches of the visible pages only.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageIndex {
    /// For each page the range of the matches that start on it (they are in document order).
    starts: Vec<Range<u32>>,
    /// For each page the matches that start on the page before and run on to it.
    conts: BTreeMap<u32, Vec<u32>>,
}

impl PageIndex {
    /// The index of `matches`, which must be in document order. `pages` is the page count of the
    /// document; pages past it that matches mention are covered as well.
    pub fn build(matches: &[SearchMatch], pages: u32) -> PageIndex {
        let last = matches.last().map_or(0, |m| m.page + 1);
        let mut starts = vec![0..0; pages.max(last) as usize];
        let mut conts: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for (i, m) in matches.iter().enumerate() {
            let i = i as u32;
            if let Some(range) = starts.get_mut(m.page as usize) {
                if range.start == range.end {
                    *range = i..i + 1;
                } else {
                    range.end = i + 1;
                }
            }
            if let Some(cont) = &m.cont {
                conts.entry(cont.page).or_default().push(i);
            }
        }
        PageIndex { starts, conts }
    }

    /// The matches that start on `page`, as indices into the match list.
    pub fn starting_on(&self, page: u32) -> Range<usize> {
        self.starts
            .get(page as usize)
            .map_or(0..0, |r| r.start as usize..r.end as usize)
    }

    /// The matches that start on an earlier page and continue on `page`.
    pub fn continuing_on(&self, page: u32) -> &[u32] {
        self.conts.get(&page).map_or(&[], Vec::as_slice)
    }
}

/// One rectangle to tint, in viewport coordinates (the top-left corner of the view is the
/// origin, logical pixels).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MatchRect {
    /// The area.
    pub rect: PageRect,
    /// It belongs to the current match.
    pub current: bool,
}

/// The rectangles of the matches on the pages that overlap the viewport. A match that runs over a
/// page boundary has its rectangles on both pages.
pub fn match_rects(
    index: &PageIndex,
    matches: &[SearchMatch],
    current: Option<usize>,
    layout: &PageLayout,
    scroll: Point,
    viewport: Size,
) -> Vec<MatchRect> {
    let scale = layout.scale();
    let mut out = Vec::new();
    for page in layout.visible_pages(scroll, viewport) {
        let origin = layout.page_rect(page);
        let mut add = |rects: &[PageRect], is_current: bool| {
            for r in rects {
                out.push(MatchRect {
                    rect: PageRect::new(
                        origin.x0 + r.x0 * scale - scroll.x,
                        origin.y0 + r.y0 * scale - scroll.y,
                        origin.x0 + r.x1 * scale - scroll.x,
                        origin.y0 + r.y1 * scale - scroll.y,
                    ),
                    current: is_current,
                });
            }
        };
        for i in index.starting_on(page) {
            if let Some(m) = matches.get(i) {
                add(&m.rects, current == Some(i));
            }
        }
        for &i in index.continuing_on(page) {
            let i = i as usize;
            if let Some(cont) = matches.get(i).and_then(|m| m.cont.as_ref()) {
                add(&cont.rects, current == Some(i));
            }
        }
    }
    out
}

/// The scroll offset that shows the first line of a match, or `None` when it is comfortably in
/// view already (then the view stays where it is). A match that is not is put a third of the
/// viewport height below the top edge (and a third of its width from the left edge when it is
/// off to the side). `rect` is in the page space of `page`.
pub fn reveal_scroll(
    layout: &PageLayout,
    scroll: Point,
    viewport: Size,
    page: u32,
    rect: PageRect,
) -> Option<Point> {
    if page >= layout.page_count() {
        return None;
    }
    let scale = layout.scale();
    let origin = layout.page_rect(page);
    let (top, bottom) = (origin.y0 + rect.y0 * scale, origin.y0 + rect.y1 * scale);
    let (left, right) = (origin.x0 + rect.x0 * scale, origin.x0 + rect.x1 * scale);
    let margin_y = viewport.h * REVEAL_MARGIN;
    let in_view_y = top >= scroll.y + margin_y && bottom <= scroll.y + viewport.h - margin_y;
    let can_scroll_x = layout.max_scroll(viewport).x > 0.0;
    let in_view_x = !can_scroll_x
        || (left >= scroll.x + REVEAL_MARGIN_X && right <= scroll.x + viewport.w - REVEAL_MARGIN_X);
    if in_view_y && in_view_x {
        return None;
    }
    let y = if in_view_y {
        scroll.y
    } else {
        top - viewport.h / 3.0
    };
    let x = if in_view_x {
        scroll.x
    } else {
        left - viewport.w / 3.0
    };
    let to = layout.clamp_scroll(Point::new(x, y), viewport);
    ((to.x - scroll.x).abs() > 0.5 || (to.y - scroll.y).abs() > 0.5).then_some(to)
}

// ---------------------------------------------------------------------------------------------
// Pure logic: the count text and the input delay
// ---------------------------------------------------------------------------------------------

/// The text beside the input field: "3 / 42", "3 / 100000+" when the search stopped at its limit,
/// "– / 7… 40%" while it still runs (`searching` is the percent of the pages done), and "No
/// match" when the finished search found nothing. `current` is the index of the current match.
pub fn count_text(
    current: Option<usize>,
    snapshot: &SearchSnapshot,
    searching: Option<u32>,
) -> String {
    let found = snapshot.matches.len();
    let n = current.map_or_else(|| "–".to_owned(), |i| (i + 1).to_string());
    match searching {
        Some(percent) => tr("find.count_searching")
            .replace("{n}", &n)
            .replace("{total}", &found.to_string())
            .replace("{percent}", &percent.to_string()),
        None if found == 0 => tr("find.none").to_owned(),
        None => {
            let total = if snapshot.truncated {
                format!("{found}+")
            } else {
                found.to_string()
            };
            tr("find.count")
                .replace("{n}", &n)
                .replace("{total}", &total)
        }
    }
}

/// How long until a query edited at `edited` (seconds) is due to be searched; `None` when it is
/// due at `now`.
pub fn input_delay_left(edited: f64, now: f64) -> Option<Duration> {
    let left = INPUT_DELAY_SECS - (now - edited);
    (left > 0.0).then(|| Duration::from_secs_f64(left))
}

// ---------------------------------------------------------------------------------------------
// Pure logic: the result list
// ---------------------------------------------------------------------------------------------

/// One line of the result list. Both kinds are one line high.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListRow {
    /// The head of the matches of one page.
    Page {
        /// The zero-based page.
        page: u32,
        /// The first match on the page (an index into the match list).
        first: u32,
        /// How many matches start on the page.
        count: u32,
        /// The section of the outline the first match is in (an index into `Outline::items`).
        section: Option<u32>,
    },
    /// One match (an index into the match list).
    Match(u32),
}

/// Where a row sorts: page, then the head before its matches, then the matches in order.
pub type RowKey = (u32, u8, u32);

/// The key of a row.
pub fn row_key(row: &ListRow, matches: &[SearchMatch]) -> RowKey {
    match row {
        ListRow::Page { page, .. } => (*page, 0, 0),
        ListRow::Match(i) => matches
            .get(*i as usize)
            .map_or((u32::MAX, 1, 0), |m| (m.page, 1, m.chars.start)),
    }
}

/// The rows of the list: a head for every page that has matches, each followed by the matches that
/// start on it. The section of a head is the one the first match of its page is in.
pub fn list_rows(matches: &[SearchMatch], outline: &Outline) -> Vec<ListRow> {
    let mut rows = Vec::with_capacity(matches.len() + matches.len() / 4 + 1);
    let mut i = 0;
    while i < matches.len() {
        let page = matches[i].page;
        let end = i + matches[i..].iter().take_while(|m| m.page == page).count();
        rows.push(ListRow::Page {
            page,
            first: i as u32,
            count: (end - i) as u32,
            section: outline.current(match_start(&matches[i])),
        });
        rows.extend((i..end).map(|j| ListRow::Match(j as u32)));
        i = end;
    }
    rows
}

/// The row that shows match `index`.
pub fn row_of_match(rows: &[ListRow], matches: &[SearchMatch], index: usize) -> Option<usize> {
    let key = matches.get(index).map(match_key)?;
    let key = (key.0, 1, key.1);
    let at = rows.partition_point(|r| row_key(r, matches) < key);
    rows.get(at)
        .filter(|r| row_key(r, matches) == key)
        .map(|_| at)
}

/// The row with this key.
pub fn find_row(rows: &[ListRow], matches: &[SearchMatch], key: RowKey) -> Option<usize> {
    let at = rows.partition_point(|r| row_key(r, matches) < key);
    rows.get(at)
        .filter(|r| row_key(r, matches) == key)
        .map(|_| at)
}

/// The scroll offset that keeps the row at the top of a list in place when rows are added above
/// it: `top` is the row that was at the top (its key and how far it was scrolled out) before the
/// rows changed. `None` when that row is gone.
pub fn keep_top_offset(
    top: (RowKey, f32),
    rows: &[ListRow],
    matches: &[SearchMatch],
    stride: f32,
) -> Option<f32> {
    let row = find_row(rows, matches, top.0)?;
    Some(row as f32 * stride + top.1)
}

/// "12 — Section title", or "12" without a section; `page` is zero-based and shown by its label.
pub fn page_head_text(page: u32, labels: &[String], section: Option<&str>) -> String {
    let label = page_label(page, labels);
    match section.filter(|s| !s.trim().is_empty()) {
        Some(title) => tr("link.page_title")
            .replace("{page}", &label)
            .replace("{title}", title),
        None => tr("link.page").replace("{page}", &label),
    }
}

/// The three parts of a match line: the text before, the match, the text after, each on one
/// line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowText {
    /// The end of the text before the match.
    pub before: String,
    /// The matched text.
    pub matched: String,
    /// The text after the match.
    pub after: String,
}

fn one_line(text: &str) -> String {
    text.replace(char::is_control, " ")
}

/// The line of a match in the result list.
pub fn row_text(m: &SearchMatch) -> RowText {
    let before = one_line(&m.before);
    let count = before.chars().count();
    let before = if count > BEFORE_CHARS {
        let cut = before
            .char_indices()
            .nth(count - BEFORE_CHARS)
            .map_or(0, |(i, _)| i);
        format!("…{}", &before[cut..])
    } else {
        before
    };
    let matched = one_line(&m.matched);
    let matched = if matched.chars().count() > MATCH_CHARS {
        let cut = matched
            .char_indices()
            .nth(MATCH_CHARS)
            .map_or(matched.len(), |(i, _)| i);
        format!("{}…", &matched[..cut])
    } else {
        matched
    };
    RowText {
        before,
        matched,
        after: one_line(&m.after),
    }
}

// ---------------------------------------------------------------------------------------------
// The state of one search
// ---------------------------------------------------------------------------------------------

/// Which way a step wrapped around.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wrap {
    /// Forward past the last match: continued at the first.
    ToStart,
    /// Backward past the first match: continued at the last.
    ToEnd,
}

/// When the typed query is searched.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Due {
    /// At once: an option was toggled, the document was reloaded, a search was asked for.
    Now,
    /// [`INPUT_DELAY_SECS`] after this time (seconds): the text was edited.
    After(f64),
}

/// What [`SearchState::tick`] found out in a frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tick {
    /// The first current match of a new search was chosen: the view shows it ([`reveal_current`]).
    pub reveal: bool,
    /// A frame is needed after this long (a typed query becomes due).
    pub repaint_after: Option<Duration>,
}

/// The search of one view: the query as typed, the running job, what it found, which match is the
/// current one. Not saved.
#[derive(Clone, Debug, Default)]
pub struct SearchState {
    /// The search bar is shown and the matches are highlighted.
    pub open: bool,
    /// The result list is shown beside the window.
    pub list_open: bool,
    /// The query as typed and the three options. It is remembered when the bar is closed.
    pub query: SearchQuery,
    /// The part of the document searched, `None` for all of it (FIND-16). It is picked at a
    /// place and does not follow the view; closing the bar and reloading the document lift it.
    scope: Option<ScopeChoice>,
    /// The input field takes the keyboard focus and selects all its text in the next frame.
    pub focus_input: bool,
    /// The first move away from where the search began was written to the history already.
    pub departed: bool,
    /// How many searches were started (tests).
    pub starts: u32,
    /// ↑ / ↓ in the input field walk through the search history (FIND-13).
    pub recall: Recall,
    /// Records the query when it has stayed for a while (FIND-14).
    pub settle: Settle,
    /// A click in the result list used the query: the bar records it in the next frame.
    record_pending: bool,
    job: Option<Arc<SearchJob>>,
    /// The query the job runs.
    running: Option<SearchQuery>,
    /// The generation of the document the job runs on.
    generation: Option<u32>,
    /// Why the query cannot be searched (an invalid regular expression).
    error: Option<String>,
    due: Option<Due>,
    /// What is shown: the matches, in document order.
    snapshot: Arc<SearchSnapshot>,
    /// `snapshot` is the one of the current job (not what the job before it left).
    live: bool,
    /// Percent of the pages searched while the job runs.
    percent: Option<u32>,
    index: PageIndex,
    /// Counts the snapshots shown; the rows of the list are made again when it changes.
    version: u64,
    current: Option<MatchKey>,
    current_idx: Option<usize>,
    /// Where the current match starts, to search on from there when the query changes.
    current_pos: Option<Location>,
    /// The first match at or after this place becomes the current one as soon as it is known.
    pick: Option<Location>,
    wrap_notice: Option<(Wrap, f64)>,
    /// The current match changed: the list scrolls to it (unless the pointer is on the list).
    pub list_follow: bool,
    rows: Option<(u64, Option<u32>, Arc<Vec<ListRow>>)>,
    list_scroll: ListScroll,
}

/// The scroll position of the result list, as of the last frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct ListScroll {
    offset: f32,
    view_h: f32,
    /// The row at the top and how far it is scrolled out; `None` at the very top.
    top: Option<(RowKey, f32)>,
}

impl SearchState {
    /// The text in the input field is not empty.
    pub fn has_query(&self) -> bool {
        !self.query.text.trim().is_empty()
    }

    /// The part of the document the search is limited to, if it is.
    pub fn scope(&self) -> Option<&ScopeChoice> {
        self.scope.as_ref()
    }

    /// Limits the search to `choice` (`None`, or the whole-document choice, lifts the limit) and
    /// searches again at once. Which match is current is chosen anew, from where the view is.
    /// Nothing happens when the scope is the one that is set.
    pub fn set_scope(&mut self, choice: Option<ScopeChoice>) {
        let choice = choice.filter(|c| c.scope.is_some());
        if self.scope == choice {
            return;
        }
        self.scope = choice;
        self.current = None;
        self.current_idx = None;
        self.current_pos = None;
        self.departed = false;
        self.options_changed();
    }

    /// The matches shown, in document order.
    pub fn snapshot(&self) -> &Arc<SearchSnapshot> {
        &self.snapshot
    }

    /// The index of the current match in [`SearchState::snapshot`].
    #[cfg(test)]
    pub fn current_index(&self) -> Option<usize> {
        self.current_idx
    }

    /// The current match.
    pub fn current_match(&self) -> Option<&SearchMatch> {
        self.snapshot.matches.get(self.current_idx?)
    }

    /// Why the query cannot be searched, if it cannot.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// A search runs for the query: its job is not finished.
    #[cfg(test)]
    pub fn is_searching(&self) -> bool {
        self.percent.is_some()
    }

    /// The finished search found nothing.
    pub fn no_match(&self) -> bool {
        self.live
            && self.running.is_some()
            && self.percent.is_none()
            && self.snapshot.matches.is_empty()
    }

    /// The text of the field changed at `now` (seconds): the search starts after the input delay.
    pub fn edited(&mut self, now: f64) {
        self.due = Some(Due::After(now));
    }

    /// An option changed: the search starts at once.
    pub fn options_changed(&mut self) {
        self.due = Some(Due::Now);
    }

    /// Drops the job and everything it found.
    fn clear_results(&mut self) {
        self.job = None;
        self.running = None;
        self.due = None;
        self.snapshot = Arc::default();
        self.index = PageIndex::default();
        self.version += 1;
        self.live = false;
        self.percent = None;
        self.current = None;
        self.current_idx = None;
        self.current_pos = None;
        self.pick = None;
        self.list_follow = false;
    }

    /// Shows the bar. With `text` (the selected text) the field is filled in and searched at once;
    /// else a remembered query is searched again and an empty field just waits. Called again
    /// while the bar is open it selects the text of the field instead. Returns true when a search
    /// has to be started now.
    pub fn open(&mut self, text: Option<String>) -> bool {
        let was_open = self.open;
        self.open = true;
        self.focus_input = true;
        match text {
            Some(text) => {
                self.query.text = text;
                self.current = None;
                self.current_idx = None;
                self.current_pos = None;
                self.departed = false;
                true
            }
            None if was_open => false,
            None => {
                self.current = None;
                self.current_idx = None;
                self.current_pos = None;
                self.departed = false;
                self.has_query()
            }
        }
    }

    /// The query to remember when the bar is closed now: not empty, and a search was started for
    /// it (FIND-14). Ask before [`SearchState::close`], which drops the job.
    pub fn query_to_record_on_close(&self) -> Option<SearchQuery> {
        (self.open && self.has_query() && self.running.is_some()).then(|| self.query.clone())
    }

    /// The search for the query shown has results: what [`Settle`] waits for.
    fn has_current_matches(&self) -> bool {
        self.live && self.running.as_ref() == Some(&self.query) && !self.snapshot.matches.is_empty()
    }

    /// Puts a query from the history into the field and searches for it at once. The field gets
    /// the keyboard with all its text selected.
    fn use_query(&mut self, query: SearchQuery) {
        self.query = query;
        self.focus_input = true;
        self.options_changed();
    }

    /// Hides the bar and the highlights and cancels the search. The query stays for the next time.
    pub fn close(&mut self) {
        self.recall.reset();
        self.settle.reset();
        self.record_pending = false;
        self.open = false;
        self.focus_input = false;
        self.error = None;
        self.wrap_notice = None;
        self.scope = None;
        self.clear_results();
    }

    /// Starts searching for the query from the current match (else from `anchor`, the place the
    /// view is at). The job before it is dropped, which cancels it. An empty query or an invalid
    /// regular expression starts nothing and clears the results.
    pub fn start(
        &mut self,
        doc: &DocumentHandle,
        notifier: &Notifier,
        anchor: Location,
        generation: Option<u32>,
    ) {
        self.due = None;
        self.error = None;
        self.generation = generation;
        let from = self.current_pos.unwrap_or(anchor);
        let scope = self.scope.as_ref().and_then(|c| c.scope);
        match SearchJob::start_in(
            doc.clone(),
            self.query.clone(),
            from.page,
            scope,
            notifier.clone(),
        ) {
            Ok(job) => {
                self.starts += 1;
                self.job = Some(Arc::new(job));
                self.running = Some(self.query.clone());
                self.live = false;
                self.percent = Some(0);
                self.pick = Some(from);
            }
            Err(SearchError::Empty) => self.clear_results(),
            Err(SearchError::InvalidRegex(message)) => {
                self.clear_results();
                self.error = Some(message);
            }
            Err(SearchError::Thread(message)) => {
                log::error!("search: {message}");
                self.clear_results();
                self.error = Some(message);
            }
        }
    }

    /// One frame of the search: starts the search that is due, takes over what the job found, and
    /// chooses the first current match. `generation` is that of the document as of now: a reloaded
    /// document is searched again (R-7). `anchor` is where the view is.
    pub fn tick(
        &mut self,
        doc: &DocumentHandle,
        notifier: &Notifier,
        generation: Option<u32>,
        anchor: Location,
        now: f64,
    ) -> Tick {
        let mut out = Tick::default();
        if self.running.is_some() {
            match (self.generation, generation) {
                (Some(old), Some(new)) if old != new => {
                    // The places of the scope belong to the old text of the document.
                    self.scope = None;
                    self.due = Some(Due::Now);
                }
                (None, Some(_)) => self.generation = generation,
                _ => {}
            }
        }
        match self.due {
            Some(Due::Now) => self.start(doc, notifier, anchor, generation),
            Some(Due::After(edited)) => match input_delay_left(edited, now) {
                None => self.start(doc, notifier, anchor, generation),
                left => out.repaint_after = left,
            },
            None => {}
        }

        let Some(job) = &self.job else {
            return out;
        };
        let live = job.snapshot();
        let total = live.pages_total.max(1);
        self.percent = (!live.finished).then(|| (live.pages_done * 100 / total).min(100));
        // What the job before this one left stays until the new job has something to show, so
        // that typing does not make the highlights blink.
        let fresh = live.pages_done > 0 || live.finished;
        if fresh && !(self.live && Arc::ptr_eq(&live, &self.snapshot)) {
            self.index = PageIndex::build(&live.matches, live.pages_total);
            self.snapshot = live;
            self.version += 1;
            self.live = true;
            self.current_idx = self
                .current
                .and_then(|k| find_key(&self.snapshot.matches, k));
            if self.current_idx.is_none() {
                self.current = None;
            }
        }
        if self.live
            && let Some(from) = self.pick
        {
            let finished = self.snapshot.finished;
            match next_from(&self.snapshot.matches, from, finished) {
                Some(i) => {
                    self.pick = None;
                    self.set_current(i);
                    out.reveal = true;
                }
                None if finished => self.pick = None,
                None => {}
            }
        }
        out
    }

    /// Makes match `index` the current one.
    pub fn set_current(&mut self, index: usize) {
        if let Some(m) = self.snapshot.matches.get(index) {
            self.current = Some(match_key(m));
            self.current_pos = Some(match_start(m));
            self.current_idx = Some(index);
            self.list_follow = true;
        }
    }

    /// Steps to the next or the previous match from the current one (from `anchor` when there is
    /// none). Returns the new index. A step that wraps around is announced for a moment.
    pub fn step(&mut self, forward: bool, anchor: Location, now: f64) -> Option<usize> {
        let snapshot = Arc::clone(&self.snapshot);
        let matches = &snapshot.matches;
        // The matches of an older query are not complete for this one.
        let finished = self.live && snapshot.finished;
        let (index, wrapped) = match self.current_idx {
            Some(i) => {
                let s = step_index(matches.len(), i, forward, finished)?;
                (s.index, s.wrapped)
            }
            None => {
                let from = self.current_pos.unwrap_or(anchor);
                let i = if forward {
                    next_from(matches, from, finished)?
                } else {
                    prev_from(matches, from, finished)?
                };
                (i, false)
            }
        };
        if wrapped {
            let which = if forward { Wrap::ToStart } else { Wrap::ToEnd };
            self.wrap_notice = Some((which, now));
        }
        self.pick = None;
        self.set_current(index);
        Some(index)
    }

    /// The wrap notice to show at `now` and how long it stays.
    pub fn wrap_notice(&self, now: f64) -> Option<(Wrap, Duration)> {
        let (which, since) = self.wrap_notice?;
        let left = WRAP_NOTICE_SECS - (now - since);
        (left > 0.0).then(|| (which, Duration::from_secs_f64(left)))
    }

    /// The rectangles to highlight for the pages of the viewport. Nothing while the bar is closed.
    pub fn highlights(&self, layout: &PageLayout, scroll: Point, viewport: Size) -> Vec<MatchRect> {
        if !self.open {
            return Vec::new();
        }
        match_rects(
            &self.index,
            &self.snapshot.matches,
            self.current_idx,
            layout,
            scroll,
            viewport,
        )
    }

    /// The rows of the result list, made again only when the matches or the outline changed.
    pub fn rows(&mut self, outline: &Outline, generation: u32) -> Arc<Vec<ListRow>> {
        if let Some((version, g, rows)) = &self.rows
            && *version == self.version
            && *g == Some(generation)
        {
            return Arc::clone(rows);
        }
        let rows = Arc::new(list_rows(&self.snapshot.matches, outline));
        self.rows = Some((self.version, Some(generation), Arc::clone(&rows)));
        rows
    }
}

// ---------------------------------------------------------------------------------------------
// Moving the view
// ---------------------------------------------------------------------------------------------

/// Which moves of the view go into the history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Record {
    /// The first move away from where the search began: one long jump, so that Back returns
    /// there. The moves after it (next, previous) add nothing.
    FirstDeparture,
    /// Every move that changes the place: a click in the result list.
    Always,
}

/// Moves the view of `pdf` to `to`, and records the move as the history rule says.
fn move_view(pdf: &mut PdfTab, to: Location, record: Record) {
    let first = !pdf.ui.search.departed;
    if record == Record::Always || first {
        let doc = pdf.view.history.current().doc.clone();
        let from = Place {
            doc: doc.clone(),
            loc: pdf.view.anchor,
        };
        pdf.view.history.jump(from, Place { doc, loc: to });
        pdf.ui.search.departed = true;
    }
    pdf.view.anchor = to;
}

/// Shows the current match of `pdf`: scrolls the view so that the match is a third of the
/// viewport height below its top edge, unless it is comfortably in view already. Returns true when
/// the view moved.
pub fn reveal_current(pdf: &mut PdfTab, record: Record) -> bool {
    let Some(m) = pdf.ui.search.current_match() else {
        return false;
    };
    let Some(rect) = m.rects.first().copied() else {
        return false;
    };
    let Some(to) = reveal_target(pdf, m.page, rect) else {
        return false;
    };
    move_view(pdf, to, record);
    true
}

/// Where the view of `pdf` has to go to show a match whose first line is `rect` on `page` (see
/// [`reveal_scroll`]), or `None` when it is comfortably in view already. A view that was never
/// laid out goes to the top of the match's line, which is all that is known then.
pub(crate) fn reveal_target(pdf: &PdfTab, page: u32, rect: PageRect) -> Option<Location> {
    match pdf.ui.layout() {
        Some(layout) if page < layout.page_count() => {
            let scroll = pdf.ui.scroll();
            let viewport = pdf.ui.viewport();
            let to = reveal_scroll(layout, scroll, viewport, page, rect)?;
            Some(anchor_at(layout, to))
        }
        // Not laid out yet: the top of the match's line is all that is known.
        _ => Some(Location::new(page, 0.0, (rect.y0 - 24.0).max(0.0))),
    }
}

/// Makes match `index` the current one and shows it. A click in the result list: a move that
/// changes the place is a long jump in the history.
pub fn go_to_result(pdf: &mut PdfTab, index: usize) -> bool {
    if index >= pdf.ui.search.snapshot().matches.len() {
        return false;
    }
    pdf.ui.search.set_current(index);
    // Keeps the list from scrolling under the pointer that clicked it.
    pdf.ui.search.list_follow = false;
    // A click on a result is a use of the query (FIND-14); the bar writes it to the history.
    pdf.ui.search.record_pending = true;
    reveal_current(pdf, Record::Always);
    true
}

/// Next or previous match (F3, Shift+F3, Enter, Shift+Enter): moves the current match and shows
/// it. Returns true when the current match changed.
pub fn step_tab(pdf: &mut PdfTab, forward: bool, now: f64) -> bool {
    let anchor = pdf.view.anchor;
    if pdf.ui.search.step(forward, anchor, now).is_none() {
        return false;
    }
    reveal_current(pdf, Record::FirstDeparture);
    true
}

/// Opens the search bar of `pdf` (Ctrl+F): focus goes to the input field. A selected text takes
/// the place of the query and is searched at once (see [`selection_query`] for `strict`). With
/// no selected text, a tab that has not searched yet (its query is empty) takes the newest
/// query of `history`, options included, and searches for it at once (FIND-15).
pub fn find_in(
    pdf: &mut PdfTab,
    doc: &DocumentHandle,
    notifier: &Notifier,
    strict: bool,
    history: &SearchHistory,
) {
    let selected = selected_query(pdf, doc, strict);
    let anchor = pdf.view.anchor;
    let generation = doc.info().map(|i| i.generation);
    let search = &mut pdf.ui.search;
    let selected = match selected {
        Some(text) => Some(text),
        None if !search.open && !search.has_query() => history.latest().map(|entry| {
            // The options come with the text; `open` sets the text.
            let query = entry.to_query();
            let text = query.text.clone();
            search.query = query;
            text
        }),
        None => None,
    };
    if search.open(selected) {
        search.start(doc, notifier, anchor, generation);
    }
}

/// The query the selected text of `pdf` makes, if it makes one (see [`selection_query`] for
/// `strict`). Reads only page text that is there already.
pub(crate) fn selected_query(pdf: &PdfTab, doc: &DocumentHandle, strict: bool) -> Option<String> {
    pdf.ui.selection.active().and_then(|sel| {
        let raw = if strict {
            selection_text(
                &sel,
                |p| doc.page_text(p),
                refdesk_core::CopyOptions {
                    join_lines: false,
                    dehyphenate: false,
                },
            )
        } else {
            selection_text(&sel, |p| doc.page_text(p), COPY_OPTIONS)
        };
        selection_query(&raw, strict)
    })
}

/// F3 and Shift+F3 for the tab `tab`: steps through the matches. Without a search it opens the
/// bar like Ctrl+F does.
pub fn step(state: &mut AppState, tab: TabId, forward: bool, ctx: &egui::Context) {
    let AppState {
        docs,
        tabs,
        search_history,
        ..
    } = state;
    let Some(Tab::Pdf(pdf)) = tabs.get_mut(tab) else {
        return;
    };
    let Some(doc) = docs.get(pdf.doc) else {
        return;
    };
    if pdf.ui.search.open && pdf.ui.search.has_query() {
        let now = ctx.input(|i| i.time);
        // F3 moves through the results: the query is in use (FIND-14).
        if step_tab(pdf, forward, now) {
            let query = pdf.ui.search.query.clone();
            pdf.ui.search.settle.used(&query);
            super::search_history::record(state, &query, None);
        }
    } else {
        find_in(
            pdf,
            doc,
            &crate::action::notifier(ctx),
            true,
            search_history,
        );
    }
}

/// Ctrl+F (`from_menu` false) and "Search for This Text" (`from_menu` true) for the tab `tab`.
pub fn find(state: &mut AppState, tab: TabId, from_menu: bool, ctx: &egui::Context) {
    let AppState {
        docs,
        tabs,
        search_history,
        ..
    } = state;
    if let Some(Tab::Pdf(pdf)) = tabs.get_mut(tab)
        && let Some(doc) = docs.get(pdf.doc)
    {
        find_in(
            pdf,
            doc,
            &crate::action::notifier(ctx),
            !from_menu,
            search_history,
        );
    }
}

/// "Find in This Chapter" for the tab `tab`: opens the search bar like Ctrl+F does and limits the
/// search to the top-level chapter the view is in (FIND-16). Before the first chapter the bar
/// opens without a limit and the status bar says why.
pub fn find_in_chapter(state: &mut AppState, tab: TabId, ctx: &egui::Context) {
    let AppState {
        docs,
        tabs,
        search_history,
        ..
    } = state;
    let Some(Tab::Pdf(pdf)) = tabs.get_mut(tab) else {
        return;
    };
    let Some(doc) = docs.get(pdf.doc) else {
        return;
    };
    let Some(info) = doc.info() else {
        return;
    };
    let pages = u32::try_from(info.page_sizes.len()).unwrap_or(u32::MAX);
    let choice = copy_text::choice_at(
        &info.outline,
        copy_text::reading_place(pdf),
        pages,
        Part::Chapter,
    );
    let found = choice.is_some();
    // The scope is set first, so that the search the bar starts is the limited one.
    if choice.is_some() {
        pdf.ui.search.set_scope(choice);
    }
    find_in(
        pdf,
        doc,
        &crate::action::notifier(ctx),
        true,
        search_history,
    );
    if !found {
        crate::action::dispatch(
            state,
            Action::ShowNotice(tr("status.no_section").into()),
            ctx,
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Drawing: the search bar
// ---------------------------------------------------------------------------------------------

/// The longest the chip of the scope gets before its text is cut with "…".
const CHIP_MAX_WIDTH: f32 = 200.0;

/// The scope button beside the options, the chip that names the scope when there is one, and the
/// × that lifts it. Returns what the user chose: `Some(None)` is the whole document. `place` is
/// where the view is, which decides what the list offers.
fn scope_controls(
    ui: &mut Ui,
    id: Id,
    active: Option<&ScopeChoice>,
    info: Option<&DocumentInfo>,
    place: Location,
) -> Option<Option<ScopeChoice>> {
    let list_id = id.with("scope_list");
    let has_sections = info.is_some_and(|i| i.outline.items.iter().any(|it| it.target.is_some()));
    // A scope that is on can always be changed back, even if the outline is gone.
    let enabled = has_sections || active.is_some();
    let hint = if enabled {
        tr("find.scope_hint")
    } else {
        tr("find.scope_no_outline")
    };
    let response = ui
        .push_id(id, |ui| {
            ui.add_enabled(
                enabled,
                Button::new(tr("find.scope")).selected(active.is_some()),
            )
            .on_hover_text(hint)
            .on_disabled_hover_text(hint)
        })
        .inner;
    response
        .widget_info(|| WidgetInfo::labeled(egui::Role::Button, enabled, tr("find.scope_label")));

    let mut event = None;
    if enabled {
        Popup::from_toggle_button_response(&response)
            .id(list_id)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                let pages =
                    info.map_or(0, |i| u32::try_from(i.page_sizes.len()).unwrap_or(u32::MAX));
                let choices = match info {
                    Some(i) => scope_choices(&i.outline, place, pages),
                    None => vec![ScopeChoice::whole_document()],
                };
                for (step, choice) in choices.into_iter().enumerate() {
                    let selected = active.map(|a| a.item) == Some(choice.item);
                    let title = if choice.item.is_none() {
                        tr("find.scope_all").to_owned()
                    } else {
                        choice.title.clone()
                    };
                    // Each step of the path is indented under the one above it.
                    let shown = format!("{}{title}", "  ".repeat(step.saturating_sub(1)));
                    let row = ui.selectable_label(selected, shown);
                    row.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, &title));
                    if row.clicked() {
                        event = Some(choice.scope.is_some().then_some(choice));
                    }
                }
            });
        if event.is_some() {
            Popup::close_id(ui.ctx(), list_id);
        }
    } else {
        Popup::close_id(ui.ctx(), list_id);
    }

    if let Some(choice) = active {
        let full = choice.path.join(&format!(" {SEPARATOR} "));
        let font = TextStyle::Body.resolve(ui.style());
        let painter = ui.painter().clone();
        let measure = |text: &str| {
            painter
                .layout_no_wrap(text.to_owned(), font.clone(), Color32::PLACEHOLDER)
                .size()
                .x
        };
        let text = ellipsize(&choice.title, CHIP_MAX_WIDTH, &measure);
        let fill = ui.visuals().selection.bg_fill.gamma_multiply(0.5);
        Frame::NONE
            .fill(fill)
            .corner_radius(4.0)
            .inner_margin(egui::Margin::symmetric(6, 1))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let chip = ui.add(egui::Label::new(text).sense(Sense::hover()));
                    chip.widget_info(|| {
                        WidgetInfo::labeled(
                            egui::Role::Label,
                            true,
                            tr("find.scope_chip").replace("{}", &full),
                        )
                    });
                    chip.on_hover_text(&full);
                    let clear = ui
                        .small_button("×")
                        .on_hover_text(tr("find.scope_clear_hint"));
                    clear.widget_info(|| {
                        WidgetInfo::labeled(egui::Role::Button, true, tr("find.scope_clear_label"))
                    });
                    if clear.clicked() {
                        event = Some(None);
                    }
                });
            });
    }
    event
}

fn input_id(tab: TabId) -> Id {
    Id::unique(("find_input", tab))
}

/// The query is in use (Enter, F3, a click on a result, closing the bar): settling does not
/// record it again, and it goes to the search history (FIND-14) unless it is the newest entry
/// already. Nothing for an empty query.
fn record_used(
    search: &mut SearchState,
    history: &SearchHistory,
    queue: &mut Vec<Action>,
    query: SearchQuery,
) {
    if query.text.trim().is_empty() {
        return;
    }
    search.settle.used(&query);
    if !history.is_latest(&query) {
        queue.push(Action::RecordSearch {
            query,
            replaces: None,
        });
    }
}

/// Moves to the next or the previous match and, when that worked, records the query.
fn step_and_record(
    pdf: &mut PdfTab,
    forward: bool,
    now: f64,
    history: &SearchHistory,
    queue: &mut Vec<Action>,
) {
    if step_tab(pdf, forward, now) {
        let query = pdf.ui.search.query.clone();
        record_used(&mut pdf.ui.search, history, queue, query);
    }
}

/// Closes the bar and records the query that was searched (FIND-14).
fn close_and_record(pdf: &mut PdfTab, history: &SearchHistory, queue: &mut Vec<Action>) {
    let query = pdf.ui.search.query_to_record_on_close();
    pdf.ui.search.close();
    if let Some(query) = query {
        record_used(&mut pdf.ui.search, history, queue, query);
    }
}

/// Draws the search bar above the view of a PDF tab, when it is open, and handles its keys.
/// Typing, the options and Enter start and move the search; the view is moved from here (the
/// bar is drawn before the view, which picks the new position up in the same frame).
///
/// `history` is the search history, for ↑ / ↓ and the history button; what the bar wants
/// recorded, removed or cleared goes into `queue` as actions (FIND-13, FIND-14).
///
/// The three parts of [`search_history`] attach to the input field like this: `search.recall`
/// answers ↑ / ↓ (see [`handle_keys`]), [`search_history::history_button`] stands beside the
/// field, and `search.settle` is asked once per frame what to record.
pub fn show_bar(
    ui: &mut Ui,
    pdf: &mut PdfTab,
    doc: &DocumentHandle,
    tab: TabId,
    focused: bool,
    history: &SearchHistory,
    queue: &mut Vec<Action>,
) {
    if !pdf.ui.search.open {
        return;
    }
    let ctx = ui.ctx().clone();
    let now = ui.input(|i| i.time);
    let generation = doc.info().map(|i| i.generation);
    let tick = pdf.ui.search.tick(
        doc,
        &crate::action::notifier(&ctx),
        generation,
        pdf.view.anchor,
        now,
    );
    if tick.reveal {
        reveal_current(pdf, Record::FirstDeparture);
    }
    if let Some(left) = tick.repaint_after {
        ctx.request_repaint_after(left);
    }

    let id = input_id(tab);
    let history_id = id.with("history");
    // A click in the result list used the query.
    if std::mem::take(&mut pdf.ui.search.record_pending) {
        let query = pdf.ui.search.query.clone();
        record_used(&mut pdf.ui.search, history, queue, query);
    }
    let has_focus = ui.memory(|m| m.has_focus(id));
    // The keys are the bar's while the field has the keyboard, and while this view has it and no
    // other text field does. An open history list has Esc.
    let list_open = search_history::is_list_open(&ctx, history_id);
    if !list_open && (has_focus || (focused && !ctx.text_edit_focused())) {
        handle_keys(ui, pdf, id, has_focus, now, history, queue);
        if !pdf.ui.search.open {
            ui.memory_mut(|m| m.surrender_focus(id));
            return;
        }
    }

    let place = copy_text::reading_place(pdf);
    let info = doc.info();
    let search = &mut pdf.ui.search;
    if std::mem::take(&mut search.focus_input) {
        let mut state = TextEdit::load_state(&ctx, id).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::select_all_str(
                &search.query.text,
            )));
        TextEdit::store_state(&ctx, id, state);
        ui.memory_mut(|m| m.request_focus(id));
    }

    let mut list_toggled = false;
    let mut close = false;
    let mut edited = false;
    let mut options_changed = false;
    let mut step_dir = None;
    let mut history_event = None;
    let mut scope_event = None;
    let no_match = search.no_match();
    let error = search.error().map(str::to_owned);
    let dark = ui.visuals().dark_mode;
    Frame::NONE
        .fill(ui.visuals().panel_fill)
        .inner_margin(4.0)
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let mut field = TextEdit::singleline(&mut search.query.text)
                    .id(id)
                    .hint_text(tr("find.hint"))
                    .desired_width(240.0);
                if no_match || error.is_some() {
                    field = field.background_color(if dark {
                        Color32::from_rgb(92, 38, 38)
                    } else {
                        Color32::from_rgb(255, 208, 208)
                    });
                }
                if ui.add(field).changed() {
                    edited = true;
                }
                history_event = search_history::history_button(ui, history_id, history);
                let count = count_text(search.current_idx, &search.snapshot, search.percent);
                if error.is_none() && search.has_query() {
                    let text = RichText::new(count);
                    ui.label(if no_match {
                        text.color(ui.visuals().error_fg_color)
                    } else {
                        text
                    });
                }
                if ui.button("↑").on_hover_text(tr("find.prev")).clicked() {
                    step_dir = Some(false);
                }
                if ui.button("↓").on_hover_text(tr("find.next")).clicked() {
                    step_dir = Some(true);
                }
                let toggles = [
                    ("Aa", &mut search.query.case_sensitive, "find.case"),
                    (
                        tr("find.word_label"),
                        &mut search.query.whole_word,
                        "find.word",
                    ),
                    (".*", &mut search.query.regex, "find.regex"),
                ];
                for (label, flag, hint) in toggles {
                    let on = *flag;
                    if ui
                        .selectable_label(on, label)
                        .on_hover_text(tr(hint))
                        .clicked()
                    {
                        *flag = !on;
                        options_changed = true;
                    }
                }
                scope_event =
                    scope_controls(ui, id.with("scope"), search.scope(), info.as_deref(), place);
                if ui
                    .selectable_label(search.list_open, tr("find.list"))
                    .on_hover_text(tr("find.list_hint"))
                    .clicked()
                {
                    list_toggled = true;
                }
                if let Some((which, left)) = search.wrap_notice(now) {
                    ui.label(
                        RichText::new(match which {
                            Wrap::ToStart => tr("find.wrapped_start"),
                            Wrap::ToEnd => tr("find.wrapped_end"),
                        })
                        .color(ui.visuals().warn_fg_color),
                    );
                    ui.ctx().request_repaint_after(left);
                }
                if ui.button("×").on_hover_text(tr("find.close")).clicked() {
                    close = true;
                }
            });
            if let Some(message) = &error {
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    tr("find.regex_error").replace("{}", message),
                );
            }
        });

    match history_event {
        Some(HistoryEvent::Pick(query)) => {
            let search = &mut pdf.ui.search;
            search.recall.reset();
            search.use_query(query);
            ctx.request_repaint();
        }
        Some(HistoryEvent::Remove(index)) => queue.push(Action::RemoveSearchHistory(index)),
        Some(HistoryEvent::Clear) => queue.push(Action::ClearSearchHistory),
        None => {}
    }
    if let Some(choice) = scope_event {
        pdf.ui.search.set_scope(choice);
        ctx.request_repaint();
    }
    if edited || options_changed {
        // What is in the field is the user's own again: ↑ starts from the newest entry.
        pdf.ui.search.recall.reset();
    }
    if edited {
        pdf.ui.search.edited(now);
        // The search starts when the delay is over; wake up then.
        ctx.request_repaint_after(Duration::from_secs_f64(INPUT_DELAY_SECS));
    }
    if options_changed {
        pdf.ui.search.options_changed();
        ctx.request_repaint();
    }
    if list_toggled {
        pdf.ui.search.list_open = !pdf.ui.search.list_open;
    }
    if let Some(forward) = step_dir {
        step_and_record(pdf, forward, now, history, queue);
    }
    if close {
        close_and_record(pdf, history, queue);
        ui.memory_mut(|m| m.surrender_focus(id));
        return;
    }

    // Settling: a query with results that stays for a while is recorded (FIND-14).
    let search = &mut pdf.ui.search;
    let has_matches = search.has_current_matches();
    match search.settle.observe(&search.query, has_matches, now) {
        SettleStep::Idle => {}
        SettleStep::Wait(left) => ctx.request_repaint_after(left),
        SettleStep::Record { query, replaces } => {
            queue.push(Action::RecordSearch { query, replaces });
        }
    }
}

/// The keys of the search bar: Esc closes it, Enter and Shift+Enter step. While the field has the
/// keyboard F3, Shift+F3 step too, Ctrl+F selects the text of the field, Ctrl+Shift+F and F4,
/// Shift+F4 go on to the search in all documents (the shortcut table does not see keys while a
/// text field has the keyboard), and ↑ / ↓ walk through the search history (FIND-13). A
/// single-line `TextEdit` would move its cursor on ↑ / ↓, so the keys are taken here, before the
/// field is drawn.
fn handle_keys(
    ui: &mut Ui,
    pdf: &mut PdfTab,
    id: Id,
    in_field: bool,
    now: f64,
    history: &SearchHistory,
    queue: &mut Vec<Action>,
) {
    let ctx = ui.ctx().clone();
    // Shift is compared loosely, so the variant with Shift is asked first.
    let (escape, prev, next, find, older, newer, all) = ui.input_mut(|i| {
        // Shift+↑ / Shift+↓ are the field's own (selecting), not the history's.
        let walk = in_field && !i.modifiers.shift;
        let older = walk && i.consume_key(Modifiers::NONE, Key::ArrowUp);
        let newer = walk && i.consume_key(Modifiers::NONE, Key::ArrowDown);
        let escape = i.consume_key(Modifiers::NONE, Key::Escape);
        let prev = i.consume_key(Modifiers::SHIFT, Key::Enter)
            || (in_field && i.consume_key(Modifiers::SHIFT, Key::F3));
        let next = i.consume_key(Modifiers::NONE, Key::Enter)
            || (in_field && i.consume_key(Modifiers::NONE, Key::F3));
        // The search in all documents (FIND-7, FIND-10), which the shortcut table would start.
        let all = if !in_field {
            None
        } else if i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::F) {
            Some(Action::ShowGlobalSearch)
        } else if i.consume_key(Modifiers::SHIFT, Key::F4) {
            Some(Action::GlobalSearchStep { forward: false })
        } else if i.consume_key(Modifiers::NONE, Key::F4) {
            Some(Action::GlobalSearchStep { forward: true })
        } else {
            None
        };
        let find = in_field && i.consume_key(Modifiers::CTRL, Key::F);
        (escape, prev, next, find, older, newer, all)
    });
    if let Some(action) = all {
        queue.push(action);
    } else if escape {
        close_and_record(pdf, history, queue);
        ctx.memory_mut(|m| m.surrender_focus(id));
    } else if prev {
        step_and_record(pdf, false, now, history, queue);
    } else if next {
        step_and_record(pdf, true, now, history, queue);
    } else if older || newer {
        let search = &mut pdf.ui.search;
        let current = search.query.clone();
        let recalled = if older {
            search.recall.older(history, &current)
        } else {
            search.recall.newer(history, &current)
        };
        if let Some(query) = recalled {
            search.use_query(query);
            ctx.request_repaint();
        }
    } else if find {
        pdf.ui.search.focus_input = true;
        ctx.request_repaint();
    }
}

// ---------------------------------------------------------------------------------------------
// Drawing: the result list
// ---------------------------------------------------------------------------------------------

/// Draws the result list in a panel at the right edge of window `window`, when the focused tab
/// has one open (FIND-4).
pub fn show_results_panel(
    ui: &mut Ui,
    tabs: &mut TabStore,
    docs: &DocStore,
    window: WindowId,
    focus: Option<TabId>,
) {
    let Some(Tab::Pdf(pdf)) = focus.and_then(|id| tabs.get_mut(id)) else {
        return;
    };
    if !(pdf.ui.search.open && pdf.ui.search.list_open) {
        return;
    }
    let Some(doc) = docs.get(pdf.doc) else {
        return;
    };
    Panel::right(Id::unique(("search_results", window)))
        .default_size(DEFAULT_RESULTS_WIDTH)
        .size_range(RESULTS_WIDTH_RANGE.0..=RESULTS_WIDTH_RANGE.1)
        .show(ui, |ui| show_results(ui, pdf, doc));
}

/// What a click on a row asks for.
enum RowEvent {
    /// Go to this match.
    Go(usize),
}

fn show_results(ui: &mut Ui, pdf: &mut PdfTab, doc: &DocumentHandle) {
    let info = doc.info();
    let search = &mut pdf.ui.search;
    let total = search.snapshot.matches.len();
    ui.label(RichText::new(format!("{} ({total})", tr("find.results_title"))).strong());
    ui.separator();
    let Some(info) = info else {
        ui.label(RichText::new(tr("doc.loading")).weak());
        return;
    };
    let rows = search.rows(&info.outline, info.generation);
    if rows.is_empty() {
        let text = if search.no_match() {
            tr("find.none")
        } else if search.has_query() {
            ""
        } else {
            tr("find.results_empty")
        };
        ui.label(RichText::new(text).weak());
        return;
    }

    let snapshot = Arc::clone(&search.snapshot);
    let matches = &snapshot.matches;
    let row_h = ui.text_style_height(&TextStyle::Body) + 4.0;
    let stride = row_h + ui.spacing().item_spacing.y;
    let mut area = ScrollArea::vertical().auto_shrink([false, false]);
    let scroll = search.list_scroll;
    let in_panel = ui.rect_contains_pointer(ui.max_rect());
    // Rows that arrive above the one at the top must not make the list jump: the row that was at
    // the top stays there.
    let kept = scroll
        .top
        .and_then(|top| keep_top_offset(top, &rows, matches, stride));
    let follow = (search.list_follow && !in_panel)
        .then(|| {
            let row = row_of_match(&rows, matches, search.current_idx?)?;
            crate::panels::toc::scroll_target(
                row,
                stride,
                kept.unwrap_or(scroll.offset),
                scroll.view_h,
            )
        })
        .flatten();
    search.list_follow = false;
    if let Some(offset) = follow.or(kept.filter(|o| (o - scroll.offset).abs() > 0.5)) {
        area = area.vertical_scroll_offset(offset);
    }

    let current = search.current_idx;
    let mut events = Vec::new();
    let output = area.show_rows(ui, row_h, rows.len(), |ui, range| {
        for row in &rows[range] {
            show_row(
                ui,
                row_h,
                row,
                matches,
                current,
                &info.outline,
                &info.page_labels,
                &mut events,
            );
        }
    });
    let offset = output.state.clamped_offset().y;
    let top_row = (offset / stride).floor() as usize;
    search.list_scroll = ListScroll {
        offset,
        view_h: output.inner_rect.height(),
        top: (offset > 0.5)
            .then(|| {
                let row = rows.get(top_row)?;
                Some((row_key(row, matches), offset - top_row as f32 * stride))
            })
            .flatten(),
    };

    for event in events {
        match event {
            RowEvent::Go(index) => {
                go_to_result(pdf, index);
            }
        }
    }
}

/// Draws one row of the list and reports its click.
#[allow(clippy::too_many_arguments)]
fn show_row(
    ui: &mut Ui,
    row_h: f32,
    row: &ListRow,
    matches: &[SearchMatch],
    current: Option<usize>,
    outline: &Outline,
    labels: &[String],
    events: &mut Vec<RowEvent>,
) {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::click());
    let visuals = ui.visuals().clone();
    let font = ui.style().text_styles[&TextStyle::Body].clone();
    let width = (rect.width() - 8.0).max(0.0);
    match *row {
        ListRow::Page {
            page,
            first,
            count,
            section,
        } => {
            let title = section
                .and_then(|i| outline.items.get(i as usize))
                .map(|item| item.title.as_str());
            let head = page_head_text(page, labels, title);
            let text = format!(
                "{head}  ({})",
                tr("find.match_count").replace("{n}", &count.to_string())
            );
            let job = line_job(&text, font, visuals.strong_text_color(), width);
            let galley = ui.painter().layout_job(job);
            ui.painter().rect_filled(rect, 2.0, visuals.faint_bg_color);
            let pos = Pos2::new(rect.left() + 4.0, rect.center().y - galley.size().y / 2.0);
            ui.painter()
                .galley(pos, galley, visuals.strong_text_color());
            if response.clicked() {
                events.push(RowEvent::Go(first as usize));
            }
        }
        ListRow::Match(index) => {
            let Some(m) = matches.get(index as usize) else {
                return;
            };
            let is_current = current == Some(index as usize);
            if is_current {
                ui.painter()
                    .rect_filled(rect, 2.0, visuals.selection.bg_fill);
            } else if response.hovered() {
                ui.painter()
                    .rect_filled(rect, 2.0, visuals.widgets.hovered.weak_bg_fill);
            }
            let color = if is_current {
                visuals.selection.stroke.color
            } else {
                visuals.text_color()
            };
            let text = row_text(m);
            let job = match_job(
                &text,
                font,
                color,
                visuals.strong_text_color(),
                visuals.warn_fg_color.gamma_multiply(0.45),
                width,
            );
            let galley = ui.painter().layout_job(job);
            let pos = Pos2::new(rect.left() + 12.0, rect.center().y - galley.size().y / 2.0);
            ui.painter().galley(pos, galley, color);
            if response.clicked() {
                events.push(RowEvent::Go(index as usize));
            }
        }
    }
}

pub(crate) fn wrapping(width: f32) -> TextWrapping {
    TextWrapping {
        max_width: width,
        max_rows: 1,
        break_anywhere: true,
        ..Default::default()
    }
}

/// A one-line text, shortened with "…" past `width`.
pub(crate) fn line_job(text: &str, font: egui::FontId, color: Color32, width: f32) -> LayoutJob {
    let mut job = LayoutJob {
        wrap: wrapping(width),
        ..Default::default()
    };
    job.append(&one_line(text), 0.0, TextFormat::simple(font, color));
    job
}

/// The line of a match: the text before, the match marked, the text after.
pub(crate) fn match_job(
    text: &RowText,
    font: egui::FontId,
    color: Color32,
    strong: Color32,
    highlight: Color32,
    width: f32,
) -> LayoutJob {
    let mut job = LayoutJob {
        wrap: wrapping(width),
        ..Default::default()
    };
    job.append(&text.before, 0.0, TextFormat::simple(font.clone(), color));
    job.append(
        &text.matched,
        0.0,
        TextFormat {
            background: highlight,
            ..TextFormat::simple(font.clone(), strong)
        },
    );
    job.append(&text.after, 0.0, TextFormat::simple(font, color));
    job
}

/// The colors of the highlights over the pages: all matches, and the current one with its border.
pub fn highlight_colors() -> (Color32, Color32, Stroke) {
    (
        Color32::from_rgba_unmultiplied(255, 214, 0, 96),
        Color32::from_rgba_unmultiplied(255, 120, 0, 150),
        Stroke::new(1.5, Color32::from_rgb(200, 80, 0)),
    )
}

/// The colors of the highlights of the search of all open documents (FIND-9): teal, so that they
/// differ from the yellow and orange of [`highlight_colors`] and from the blue of a selection,
/// light enough for the text under them to stay readable. They are painted below the others.
pub fn global_highlight_colors() -> (Color32, Color32, Stroke) {
    (
        Color32::from_rgba_unmultiplied(0, 200, 190, 72),
        Color32::from_rgba_unmultiplied(0, 160, 150, 140),
        Stroke::new(1.5, Color32::from_rgb(0, 105, 100)),
    )
}

#[cfg(test)]
mod tests;
