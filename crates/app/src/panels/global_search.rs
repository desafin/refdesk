//! Search in all open documents (FIND-7 ~ FIND-12, `docs/ARCHITECTURE.md` §5.10).
//!
//! One search for the whole application ([`GlobalSearch`], `AppState::global_search`): a query
//! and its options, and for every document that a PDF tab shows one `refdesk_core::SearchJob`
//! with what it found so far. The sidebar of every window can show it (its "Search" view); the
//! PDF views tint its matches on their pages under the matches of their own search; F4 and
//! Shift+F4 step through its matches across documents.
//!
//! What decides something is a plain function or a method that does not touch egui, so it is
//! tested without a window (rule R-10): which documents are searched and in which order, how the
//! result list is laid out as rows, the summary line and the percent done, the next and the
//! previous match across documents, and which tab shows a result. [`show_view`] only draws and
//! turns input into actions; moving tabs and views is `dispatch`'s job (R-6), done by
//! [`go_to_result`] and [`step`].

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use egui::{
    Color32, Id, Key, Modifiers, Pos2, Rect, RichText, ScrollArea, Sense, TextEdit, TextStyle, Ui,
    WidgetInfo, vec2,
};
use refdesk_core::{
    LayoutNode, Notifier, PageLayout, Place, Point, Rect as PageRect, SearchError, SearchHistory,
    SearchJob, SearchMatch, SearchQuery, SearchSnapshot, Size, natural_cmp,
};

use crate::action::Action;
use crate::i18n::tr;
use crate::panels::search::{
    self, MatchKey, MatchRect, PageIndex, find_key, line_job, match_job, match_key, match_rects,
    row_text,
};
use crate::panels::search_history::{self, HistoryEvent, Recall, Settle, SettleStep};
use crate::panels::sidebar::SidebarView;
use crate::panels::toc::{scroll_target, triangle};
use crate::state::{
    AppState, DocId, DocStore, PdfTab, Tab, TabId, TabStore, WindowId, WindowState,
};
use crate::views::links::page_label;
use crate::windows::dock::DockLayout;

/// Room left of a match line, so that it sits under the name of its document.
const MATCH_INDENT: f32 = 18.0;

// ---------------------------------------------------------------------------------------------
// Pure logic: which documents are searched
// ---------------------------------------------------------------------------------------------

/// The file name of `path`, for showing and for ordering.
pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// The documents to search, in the order the result list shows them: each document once, by the
/// natural order of the file names (`doc2` before `doc10`, letters without regard to case), then
/// by the whole path.
pub fn target_order(docs: Vec<(DocId, PathBuf)>) -> Vec<(DocId, PathBuf)> {
    let mut seen = HashSet::new();
    let mut docs: Vec<(DocId, PathBuf)> =
        docs.into_iter().filter(|(d, _)| seen.insert(*d)).collect();
    docs.sort_by(|a, b| {
        natural_cmp(&file_name(&a.1), &file_name(&b.1)).then_with(|| a.1.cmp(&b.1))
    });
    docs
}

/// The documents that the PDF tabs of all windows show, in [`target_order`]. Comparison tabs and
/// start pages search nothing.
pub fn targets(windows: &[WindowState], tabs: &TabStore, docs: &DocStore) -> Vec<(DocId, PathBuf)> {
    let shown = windows
        .iter()
        .flat_map(|w| w.dock.tabs())
        .filter_map(|t| tabs.pdf(t).map(|p| p.doc))
        .filter_map(|d| docs.get(d).map(|h| (d, h.path().to_path_buf())))
        .collect();
    target_order(shown)
}

// ---------------------------------------------------------------------------------------------
// Pure logic: the summary
// ---------------------------------------------------------------------------------------------

/// The percent of the pages searched, over all documents: the pages done of every document over
/// the pages of every document. `None` once every search has finished. Each part is (pages
/// done, pages in the document, finished).
pub fn progress_percent(parts: impl IntoIterator<Item = (u32, u32, bool)>) -> Option<u32> {
    let (mut done, mut total, mut running) = (0u64, 0u64, false);
    for (d, t, finished) in parts {
        running |= !finished;
        // A finished search counts all of its pages as done, whatever it reported on the way.
        done += u64::from(if finished { t.max(d) } else { d.min(t) });
        total += u64::from(t);
    }
    running.then(|| {
        done.saturating_mul(100)
            .checked_div(total)
            .unwrap_or(0)
            .min(100) as u32
    })
}

/// What the search found, over all documents.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    /// Matches in all documents.
    pub matches: usize,
    /// Documents with at least one match.
    pub docs_with_matches: usize,
    /// Percent of the pages searched while a search runs ([`progress_percent`]).
    pub percent: Option<u32>,
    /// Some document has more matches than a search collects (`SearchSnapshot::truncated`).
    pub truncated: bool,
}

/// The line above the results: "124 results in 3 documents" (with "(searching 62%)" while a
/// search runs), "No results" once the search is over, "No open documents" without a PDF tab.
/// `None` when there is nothing to say (no query).
pub fn summary_text(totals: &Totals, any_docs: bool, searched: bool) -> Option<String> {
    if !any_docs {
        return Some(tr("gsearch.no_docs").to_owned());
    }
    if !searched {
        return None;
    }
    let searching = totals
        .percent
        .map(|p| tr("gsearch.searching").replace("{percent}", &p.to_string()));
    if totals.matches == 0 {
        return Some(match totals.percent {
            Some(p) => tr("gsearch.searching_alone").replace("{percent}", &p.to_string()),
            None => tr("gsearch.none").to_owned(),
        });
    }
    let found = found_text(totals.matches, totals.docs_with_matches);
    Some(match searching {
        Some(s) => format!("{found} {s}"),
        None => found,
    })
}

/// "124 results in 3 documents". English has a singular ("1 result in 1 document"); the Korean
/// text is the same for every count.
pub fn found_text(matches: usize, docs: usize) -> String {
    let key = match (matches, docs) {
        (1, _) => "gsearch.summary_one",
        (_, 1) => "gsearch.summary_one_doc",
        _ => "gsearch.summary",
    };
    tr(key)
        .replace("{docs}", &docs.to_string())
        .replace("{n}", &matches.to_string())
}

// ---------------------------------------------------------------------------------------------
// Pure logic: the rows of the result list
// ---------------------------------------------------------------------------------------------

/// One row of the result list. Every row is one line high.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    /// The head of a document: its name and number of matches.
    Head {
        /// The document.
        doc: DocId,
        /// How many matches it has.
        count: usize,
        /// Its matches are folded away.
        collapsed: bool,
    },
    /// One match: an index into the matches of the document.
    Match {
        /// The document.
        doc: DocId,
        /// The match.
        index: usize,
    },
}

/// The rows of one document: its head, then its matches unless it is folded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Group {
    doc: DocId,
    /// The row of the head.
    first_row: usize,
    count: usize,
    collapsed: bool,
}

/// The flat list of rows, described per document: the n-th row is found by bisecting the first
/// rows of the documents, so a list of hundreds of thousands of rows costs only what the visible
/// rows cost.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RowIndex {
    groups: Vec<Group>,
    len: usize,
}

impl RowIndex {
    /// The rows of documents with these numbers of matches, in this order. A document without a
    /// match has no row; a folded one only its head.
    pub fn build(counts: &[(DocId, usize)], collapsed: &HashSet<DocId>) -> RowIndex {
        let mut groups = Vec::with_capacity(counts.len());
        let mut len = 0;
        for &(doc, count) in counts {
            if count == 0 {
                continue;
            }
            let folded = collapsed.contains(&doc);
            groups.push(Group {
                doc,
                first_row: len,
                count,
                collapsed: folded,
            });
            len += 1 + if folded { 0 } else { count };
        }
        RowIndex { groups, len }
    }

    /// The number of rows.
    pub fn len(&self) -> usize {
        self.len
    }

    /// There is no row at all.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The n-th row.
    pub fn row(&self, n: usize) -> Option<Row> {
        if n >= self.len {
            return None;
        }
        let at = self
            .groups
            .partition_point(|g| g.first_row <= n)
            .checked_sub(1)?;
        let g = self.groups.get(at)?;
        let offset = n - g.first_row;
        Some(if offset == 0 {
            Row::Head {
                doc: g.doc,
                count: g.count,
                collapsed: g.collapsed,
            }
        } else {
            Row::Match {
                doc: g.doc,
                index: offset - 1,
            }
        })
    }

    /// The row that shows match `index` of `doc`; `None` when the document is folded or has no
    /// such match.
    pub fn row_of(&self, doc: DocId, index: usize) -> Option<usize> {
        let g = self.groups.iter().find(|g| g.doc == doc)?;
        (!g.collapsed && index < g.count).then_some(g.first_row + 1 + index)
    }
}

// ---------------------------------------------------------------------------------------------
// Pure logic: next and previous
// ---------------------------------------------------------------------------------------------

/// Where a step to the next or the previous match starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepFrom {
    /// From the current result: match `.1` of document `.0`.
    Current(DocId, usize),
    /// From a place in a document (where its focused view is): `.1` matches of document `.0` lie
    /// before it.
    Position(DocId, usize),
    /// From nowhere: forward goes to the very first match, backward to the very last.
    Nowhere,
}

/// The match one step forward (or backward) from `from`, in document order and then in the order
/// of the matches of a document. Past the last match of a document it goes on with the first
/// match of the next document, past the last document with the first; backward the other way
/// round. Documents without matches are passed over (folded ones are not). `counts` are the
/// documents in their order with their numbers of matches. `None` when there is no match at all.
pub fn step_target(
    counts: &[(DocId, usize)],
    from: StepFrom,
    forward: bool,
) -> Option<(DocId, usize)> {
    let with: Vec<(DocId, usize)> = counts.iter().copied().filter(|(_, n)| *n > 0).collect();
    let len = with.len();
    if len == 0 {
        return None;
    }
    let first_of = |k: usize| (with[k].0, 0);
    let last_of = |k: usize| (with[k].0, with[k].1 - 1);
    let nowhere = if forward {
        first_of(0)
    } else {
        last_of(len - 1)
    };
    let (k, before) = match from {
        // `before`: how many matches of document `k` lie before the place stepped from.
        StepFrom::Current(doc, i) => match with.iter().position(|(d, n)| *d == doc && i < *n) {
            Some(k) if forward => (k, i + 1),
            Some(k) => (k, i),
            None => return Some(nowhere),
        },
        StepFrom::Position(doc, p) => match with.iter().position(|(d, _)| *d == doc) {
            Some(k) => (k, p.min(with[k].1)),
            None => return Some(nowhere),
        },
        StepFrom::Nowhere => return Some(nowhere),
    };
    Some(if forward {
        if before < with[k].1 {
            (with[k].0, before)
        } else {
            first_of((k + 1) % len)
        }
    } else if before > 0 {
        (with[k].0, before - 1)
    } else {
        last_of((k + len - 1) % len)
    })
}

// ---------------------------------------------------------------------------------------------
// Pure logic: which tab shows a result
// ---------------------------------------------------------------------------------------------

/// A PDF tab that shows the document of a result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabSpot {
    /// The tab.
    pub tab: TabId,
    /// Its window.
    pub window: WindowId,
    /// It is the active tab of its pane, so its view is on screen.
    pub visible: bool,
}

/// The tab to show a result in, of the tabs that show its document (windows in order, tabs in
/// order): the focused tab when it is one of them; else one of window `window` (where the
/// result was asked for), a visible one first; else one of another window, a visible one first.
/// `None` when no tab shows the document (any more).
pub fn pick_tab(
    spots: &[TabSpot],
    focus: Option<TabId>,
    window: Option<WindowId>,
) -> Option<TabId> {
    if let Some(f) = focus
        && spots.iter().any(|s| s.tab == f)
    {
        return Some(f);
    }
    let best = |of: &mut dyn Iterator<Item = &TabSpot>| {
        let all: Vec<&TabSpot> = of.collect();
        all.iter()
            .find(|s| s.visible)
            .or(all.first())
            .map(|s| s.tab)
    };
    if let Some(w) = window
        && let Some(tab) = best(&mut spots.iter().filter(|s| s.window == w))
    {
        return Some(tab);
    }
    best(&mut spots.iter())
}

/// The active tab of every pane of `dock`, read from its session form.
fn visible_tabs(dock: &DockLayout) -> Vec<TabId> {
    let all = dock.tabs();
    let key_of = |t: TabId| {
        all.iter()
            .position(|x| *x == t)
            .map_or_else(String::new, |i| i.to_string())
    };
    let mut out = Vec::new();
    let mut stack = vec![dock.to_layout(key_of)];
    while let Some(node) = stack.pop() {
        match node {
            LayoutNode::Tabs { tabs, active } => {
                if let Some(tab) = tabs
                    .get(active)
                    .and_then(|k| k.parse::<usize>().ok())
                    .and_then(|i| all.get(i))
                {
                    out.push(*tab);
                }
            }
            LayoutNode::Split { first, second, .. } => {
                stack.push(*second);
                stack.push(*first);
            }
        }
    }
    out
}

/// The PDF tabs of all windows that show `doc`.
fn tab_spots(state: &AppState, doc: DocId) -> Vec<TabSpot> {
    let mut spots = Vec::new();
    for window in &state.windows {
        let visible = visible_tabs(&window.dock);
        for tab in window.dock.tabs() {
            if state.tabs.pdf(tab).is_some_and(|p| p.doc == doc) {
                spots.push(TabSpot {
                    tab,
                    window: window.id,
                    visible: visible.contains(&tab),
                });
            }
        }
    }
    spots
}

// ---------------------------------------------------------------------------------------------
// Pure logic: highlights
// ---------------------------------------------------------------------------------------------

/// What a PDF view needs to tint the matches of its document: borrowed for one frame, nothing is
/// copied.
#[derive(Clone, Copy, Debug)]
pub struct DocMarks<'a> {
    /// Which matches lie on which page.
    pub index: &'a PageIndex,
    /// The matches of the document.
    pub matches: &'a [SearchMatch],
    /// The current result, when it is a match of this document.
    pub current: Option<usize>,
}

impl DocMarks<'_> {
    /// The rectangles of the matches on the pages that overlap the viewport (see
    /// [`match_rects`]).
    pub fn rects(&self, layout: &PageLayout, scroll: Point, viewport: Size) -> Vec<MatchRect> {
        match_rects(
            self.index,
            self.matches,
            self.current,
            layout,
            scroll,
            viewport,
        )
    }
}

/// The marks for the view of `tab`: those of its document for a PDF tab, none for a comparison
/// tab or a start page.
pub fn marks_for_tab<'a>(search: &'a GlobalSearch, tab: &Tab) -> Option<DocMarks<'a>> {
    match tab {
        Tab::Pdf(pdf) => search.marks(pdf.doc),
        Tab::Diff(_) | Tab::Start | Tab::Help(_) => None,
    }
}

// ---------------------------------------------------------------------------------------------
// The state
// ---------------------------------------------------------------------------------------------

/// When the typed query is searched.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Due {
    /// At once: an option was toggled, a search was asked for.
    Now,
    /// [`search::INPUT_DELAY_SECS`] after this time (seconds): the text was edited.
    After(f64),
}

/// The moments at which the user is taken to have used the query (where the search history
/// records it, FIND-14). See [`GlobalSearch::note_used`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueryUse {
    /// Enter, Shift+Enter, F4 or Shift+F4 moved to another result.
    Step,
    /// A result row was clicked.
    ResultClicked,
    /// The clear button (or command) is about to drop the query.
    Cleared,
}

/// The search of one document.
struct DocEntry {
    id: DocId,
    job: Option<SearchJob>,
    /// The generation of the document the job runs on.
    generation: Option<u32>,
    /// What is shown: the matches, in document order.
    snapshot: Arc<SearchSnapshot>,
    /// `snapshot` is the one of the current job (not what the job before it left).
    live: bool,
    index: PageIndex,
    /// (pages done, pages in the document, finished) of the job as of the last frame.
    progress: (u32, u32, bool),
}

impl DocEntry {
    fn new(id: DocId) -> DocEntry {
        DocEntry {
            id,
            job: None,
            generation: None,
            snapshot: Arc::default(),
            live: false,
            index: PageIndex::default(),
            progress: (0, 0, true),
        }
    }
}

/// The scroll position of the result list of one window, as of the last frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct ListView {
    offset: f32,
    view_h: f32,
    /// The value of [`GlobalSearch::follow`] this list scrolled to last.
    followed: u64,
}

/// The search in all open documents. One for the application; not saved.
#[derive(Default)]
pub struct GlobalSearch {
    /// The query as typed and its three options.
    pub query: SearchQuery,
    /// The window whose input field takes the keyboard (and selects its text) in the next frame.
    pub focus_input: Option<WindowId>,
    /// How many document searches were started (tests).
    pub starts: u32,
    /// The last time the user was taken to have used the query (tests; see
    /// [`GlobalSearch::note_used`]).
    pub last_use: Option<QueryUse>,
    /// ↑ / ↓ in the input field walk through the search history (FIND-13).
    pub recall: Recall,
    /// Records the query when it has stayed for a while with results (FIND-14).
    pub settle: Settle,
    /// The query the jobs run; `None` while nothing is searched.
    running: Option<SearchQuery>,
    due: Option<Due>,
    /// Why the query cannot be searched (an invalid regular expression).
    error: Option<String>,
    /// The searched documents, in [`target_order`].
    docs: Vec<DocEntry>,
    /// Documents whose matches are folded away in the list.
    collapsed: HashSet<DocId>,
    current: Option<(DocId, MatchKey)>,
    /// Counts changes of the documents and their matches; the rows are made again on a change.
    version: u64,
    /// Counts changes of `collapsed`.
    folds: u64,
    rows: Option<(u64, u64, Arc<RowIndex>)>,
    /// Counts changes of the current result; each window's list scrolls to it once.
    follow: u64,
    views: HashMap<WindowId, ListView>,
}

impl GlobalSearch {
    /// The text in the input field is not empty.
    pub fn has_query(&self) -> bool {
        !self.query.text.trim().is_empty()
    }

    /// A search ran (or runs) for a query: the results describe it.
    pub fn searched(&self) -> bool {
        self.running.is_some()
    }

    /// Why the query cannot be searched, if it cannot.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The text of the field changed at `now` (seconds): the search starts after the input delay.
    pub fn edited(&mut self, now: f64) {
        self.due = Some(Due::After(now));
    }

    /// An option changed, or the query was set from outside: the search starts at once.
    pub fn search_now(&mut self) {
        self.due = Some(Due::Now);
    }

    /// The query was used (see [`QueryUse`]): remembers how. [`used`] calls this and writes the
    /// query to the search history.
    pub fn note_used(&mut self, how: QueryUse) {
        if self.has_query() {
            self.last_use = Some(how);
        }
    }

    /// The search for the query shown has results: what [`Settle`] waits for.
    fn has_current_matches(&self) -> bool {
        self.running.as_ref() == Some(&self.query)
            && self
                .docs
                .iter()
                .any(|d| d.live && !d.snapshot.matches.is_empty())
    }

    /// Puts a query from the history into the field of `window` and searches for it at once.
    /// The field gets the keyboard with all its text selected.
    fn use_query(&mut self, query: SearchQuery, window: WindowId) {
        self.query = query;
        self.focus_input = Some(window);
        self.search_now();
    }

    /// Drops every job and everything they found; the query stays.
    fn clear_results(&mut self) {
        self.docs.clear();
        self.running = None;
        self.current = None;
        self.version += 1;
    }

    /// Clears the search: the query, the jobs, the results and the highlights. The options stay.
    pub fn clear(&mut self) {
        self.recall.reset();
        self.settle.reset();
        self.clear_results();
        self.query.text.clear();
        self.due = None;
        self.error = None;
        self.collapsed.clear();
        self.folds += 1;
    }

    /// One frame of the search. `targets` are the documents to search ([`targets`]), `docs` the
    /// open documents, `now` the time in seconds. Starts the searches of documents that came in,
    /// drops those of documents that went away, searches a reloaded document again (R-7),
    /// starts the query that is due, and takes over what the jobs found. Never waits (R-1).
    /// Returns when a frame is needed (a typed query becomes due); the jobs ask for frames
    /// themselves through `notifier`.
    pub fn update(
        &mut self,
        targets: &[(DocId, PathBuf)],
        docs: &DocStore,
        notifier: &Notifier,
        now: f64,
    ) -> Option<Duration> {
        let mut wait = None;
        let restart = match self.due {
            Some(Due::Now) => true,
            Some(Due::After(edited)) => match search::input_delay_left(edited, now) {
                None => true,
                left => {
                    wait = left;
                    false
                }
            },
            None => false,
        };
        if !restart && self.running.is_none() {
            return wait;
        }
        self.sync_targets(targets, docs, notifier, !restart);
        if restart {
            self.restart(docs, notifier);
        }
        if self.running.is_some() {
            self.follow_generations(docs, notifier);
        }
        self.take_snapshots();
        wait
    }

    /// Makes the documents those of `targets`: new ones are searched for the running query
    /// (when `start` is true), gone ones are dropped with their jobs.
    fn sync_targets(
        &mut self,
        targets: &[(DocId, PathBuf)],
        docs: &DocStore,
        notifier: &Notifier,
        start: bool,
    ) {
        let same = self.docs.len() == targets.len()
            && self.docs.iter().zip(targets).all(|(e, (d, _))| e.id == *d);
        if same {
            return;
        }
        let mut old: HashMap<DocId, DocEntry> = self.docs.drain(..).map(|e| (e.id, e)).collect();
        let query = self.running.clone();
        let mut failed = None;
        for (id, _) in targets {
            let entry = match old.remove(id) {
                Some(entry) => entry,
                None => {
                    let mut entry = DocEntry::new(*id);
                    if start
                        && let Some(query) = &query
                        && let Err(message) = self.start_entry(&mut entry, docs, query, notifier)
                    {
                        failed = Some(message);
                    }
                    entry
                }
            };
            self.docs.push(entry);
        }
        if self
            .current
            .is_some_and(|(d, _)| !self.docs.iter().any(|e| e.id == d))
        {
            self.current = None;
        }
        self.version += 1;
        if let Some(message) = failed {
            self.clear_results();
            self.error = Some(message);
        }
    }

    /// Starts searching every document for the query. An empty query clears the results; an
    /// invalid regular expression clears them and says why.
    fn restart(&mut self, docs: &DocStore, notifier: &Notifier) {
        self.due = None;
        self.error = None;
        if !self.has_query() {
            self.clear_results();
            return;
        }
        let query = self.query.clone();
        self.running = Some(query.clone());
        self.current = None;
        let mut entries = std::mem::take(&mut self.docs);
        let mut failed = None;
        for entry in &mut entries {
            if let Err(message) = self.start_entry(entry, docs, &query, notifier) {
                failed = Some(message);
                break;
            }
        }
        self.docs = entries;
        if let Some(message) = failed {
            self.clear_results();
            self.error = Some(message);
        }
    }

    /// Starts the job of one document. What the job before it found stays shown until the new
    /// one has something, so typing does not make the results blink.
    fn start_entry(
        &mut self,
        entry: &mut DocEntry,
        docs: &DocStore,
        query: &SearchQuery,
        notifier: &Notifier,
    ) -> Result<(), String> {
        let Some(doc) = docs.get(entry.id) else {
            entry.job = None;
            entry.progress = (0, 0, true);
            return Ok(());
        };
        match SearchJob::start(doc.clone(), query.clone(), 0, notifier.clone()) {
            Ok(job) => {
                self.starts += 1;
                entry.job = Some(job);
                entry.live = false;
                entry.generation = doc.info().map(|i| i.generation);
                entry.progress = (0, entry.progress.1, false);
                Ok(())
            }
            Err(SearchError::Empty) => {
                entry.job = None;
                entry.snapshot = Arc::default();
                entry.index = PageIndex::default();
                entry.progress = (0, 0, true);
                Ok(())
            }
            Err(SearchError::InvalidRegex(message)) => Err(message),
            Err(SearchError::Thread(message)) => {
                log::error!("search: {message}");
                Err(message)
            }
        }
    }

    /// Searches a document again whose generation changed since its job started (R-7).
    fn follow_generations(&mut self, docs: &DocStore, notifier: &Notifier) {
        let Some(query) = self.running.clone() else {
            return;
        };
        let mut entries = std::mem::take(&mut self.docs);
        let mut failed = None;
        for entry in &mut entries {
            let now = docs
                .get(entry.id)
                .and_then(|d| d.info())
                .map(|i| i.generation);
            match (entry.generation, now) {
                (Some(old), Some(new)) if old != new => {
                    if let Err(message) = self.start_entry(entry, docs, &query, notifier) {
                        failed = Some(message);
                    }
                }
                (None, Some(_)) if entry.job.is_some() => entry.generation = now,
                _ => {}
            }
        }
        self.docs = entries;
        if let Some(message) = failed {
            self.clear_results();
            self.error = Some(message);
        }
    }

    /// Takes over what the jobs found. Only a document whose snapshot changed gets a new page
    /// index.
    fn take_snapshots(&mut self) {
        let mut changed = false;
        for entry in &mut self.docs {
            let Some(job) = &entry.job else {
                continue;
            };
            let live = job.snapshot();
            entry.progress = (live.pages_done, live.pages_total, live.finished);
            let fresh = live.pages_done > 0 || live.finished;
            if fresh && !(entry.live && Arc::ptr_eq(&live, &entry.snapshot)) {
                entry.index = PageIndex::build(&live.matches, live.pages_total);
                entry.snapshot = live;
                entry.live = true;
                changed = true;
            }
        }
        if changed {
            self.version += 1;
        }
    }

    /// The searched documents and their numbers of matches, in list order.
    pub fn counts(&self) -> Vec<(DocId, usize)> {
        self.docs
            .iter()
            .map(|e| (e.id, e.snapshot.matches.len()))
            .collect()
    }

    /// What the search found, over all documents.
    pub fn totals(&self) -> Totals {
        let mut totals = Totals {
            percent: progress_percent(self.docs.iter().map(|e| e.progress)),
            ..Totals::default()
        };
        for e in &self.docs {
            let n = e.snapshot.matches.len();
            totals.matches += n;
            totals.docs_with_matches += usize::from(n > 0);
            totals.truncated |= e.snapshot.truncated;
        }
        totals
    }

    /// The matches shown for `doc`, in document order.
    pub fn matches(&self, doc: DocId) -> Option<&[SearchMatch]> {
        self.docs
            .iter()
            .find(|e| e.id == doc)
            .map(|e| e.snapshot.matches.as_slice())
    }

    /// The current result: match `.1` of document `.0`. `None` when there is none or its match is
    /// gone (the query changed).
    pub fn current(&self) -> Option<(DocId, usize)> {
        let (doc, key) = self.current?;
        let index = find_key(self.matches(doc)?, key)?;
        Some((doc, index))
    }

    /// Makes match `index` of `doc` the current result; the lists scroll to it.
    pub fn set_current(&mut self, doc: DocId, index: usize) {
        if let Some(m) = self.matches(doc).and_then(|ms| ms.get(index)) {
            self.current = Some((doc, match_key(m)));
            self.follow += 1;
        }
    }

    /// The marks for the views of `doc`; `None` when the search has no match in it.
    pub fn marks(&self, doc: DocId) -> Option<DocMarks<'_>> {
        let entry = self.docs.iter().find(|e| e.id == doc)?;
        if entry.snapshot.matches.is_empty() {
            return None;
        }
        let current = self
            .current
            .filter(|(d, _)| *d == doc)
            .and_then(|(_, key)| find_key(&entry.snapshot.matches, key));
        Some(DocMarks {
            index: &entry.index,
            matches: &entry.snapshot.matches,
            current,
        })
    }

    /// The rows of the result list, made again only when the matches or the folding changed.
    pub fn rows(&mut self) -> Arc<RowIndex> {
        if let Some((version, folds, rows)) = &self.rows
            && *version == self.version
            && *folds == self.folds
        {
            return Arc::clone(rows);
        }
        let rows = Arc::new(RowIndex::build(&self.counts(), &self.collapsed));
        self.rows = Some((self.version, self.folds, Arc::clone(&rows)));
        rows
    }

    /// Folds or unfolds the matches of `doc` in the list.
    pub fn toggle_collapsed(&mut self, doc: DocId) {
        if !self.collapsed.remove(&doc) {
            self.collapsed.insert(doc);
        }
        self.folds += 1;
    }

    /// The number of document searches that run (tests).
    #[cfg(test)]
    pub fn running_jobs(&self) -> usize {
        self.docs.iter().filter(|e| e.job.is_some()).count()
    }

    /// Every document search has finished and its result is shown (tests).
    #[cfg(test)]
    pub fn finished(&self) -> bool {
        self.running.is_some()
            && self
                .docs
                .iter()
                .all(|e| e.job.is_none() || (e.live && e.snapshot.finished))
    }

    /// The searched documents, in list order (tests).
    #[cfg(test)]
    pub fn doc_ids(&self) -> Vec<DocId> {
        self.docs.iter().map(|e| e.id).collect()
    }
}

// ---------------------------------------------------------------------------------------------
// What `dispatch` does
// ---------------------------------------------------------------------------------------------

/// One frame of the search, called once per frame from `logic()`.
pub fn tick(state: &mut AppState, ctx: &egui::Context) {
    let search = &state.global_search;
    if search.running.is_none() && search.due.is_none() {
        return;
    }
    let targets = targets(&state.windows, &state.tabs, &state.docs);
    let now = ctx.input(|i| i.time);
    let notifier = crate::action::notifier(ctx);
    if let Some(wait) = state
        .global_search
        .update(&targets, &state.docs, &notifier, now)
    {
        ctx.request_repaint_after(wait);
    }
}

/// Opens the sidebar of the focused window on its search view and returns the window.
fn open_view(state: &mut AppState) -> Option<WindowId> {
    let w = state.focused_window_index();
    let window = state.windows.get_mut(w)?;
    window.toc_open = true;
    window.sidebar_view = SidebarView::Search;
    Some(window.id)
}

/// `Action::ShowGlobalSearch` (Ctrl+Shift+F): shows the search view in the sidebar of the focused
/// window and puts the keyboard into its input field, with the text selected. A selected text of
/// one line in the focused tab becomes the query and is searched at once.
pub fn show(state: &mut AppState, ctx: &egui::Context) {
    let selected = state.focused_pdf().and_then(|(_, pdf)| {
        let doc = state.docs.get(pdf.doc)?;
        search::selected_query(pdf, doc, true)
    });
    let window = open_view(state);
    let search = &mut state.global_search;
    search.focus_input = window;
    if let Some(text) = selected {
        search.query.text = text;
        search.search_now();
    }
    ctx.request_repaint();
}

/// The user used the query (see [`QueryUse`]): it goes to the search history unless it is the
/// newest entry already, and settling does not record it again (FIND-14). Nothing for an empty
/// query.
fn used(state: &mut AppState, how: QueryUse) {
    if !state.global_search.has_query() {
        return;
    }
    state.global_search.note_used(how);
    let query = state.global_search.query.clone();
    state.global_search.settle.used(&query);
    search_history::record(state, &query, None);
}

/// `Action::GlobalSearchFor` (`--find`): searches all documents for `text` and shows the search
/// view in the sidebar of the focused window. A text asked for by name is a used query.
pub fn search_for(state: &mut AppState, text: String, ctx: &egui::Context) {
    open_view(state);
    let search = &mut state.global_search;
    search.recall.reset();
    search.query.text = text;
    search.search_now();
    let query = search.query.clone();
    search.settle.used(&query);
    search_history::record(state, &query, None);
    ctx.request_repaint();
}

/// `Action::ClearGlobalSearch`. A query that was searched is remembered before it goes.
pub fn clear(state: &mut AppState) {
    if state.global_search.searched() {
        used(state, QueryUse::Cleared);
    }
    state.global_search.clear();
}

/// Moves a view to show a match whose first line is `rect` on `page`. A move to another place is
/// a long jump in the history, so Back returns.
fn reveal(pdf: &mut PdfTab, page: u32, rect: PageRect) {
    let Some(to) = search::reveal_target(pdf, page, rect) else {
        return;
    };
    let doc = pdf.view.history.current().doc.clone();
    let from = Place {
        doc: doc.clone(),
        loc: pdf.view.anchor,
    };
    pdf.view.history.jump(from, Place { doc, loc: to });
    pdf.view.anchor = to;
}

/// Goes to match `index` of `doc`: picks the tab ([`pick_tab`]; `window` is where it was asked
/// for), focuses it the way `Action::FocusTab` does (its window comes forward), moves its view
/// and makes the match the current result. Returns false when no tab shows the document.
pub fn go_to_result(
    state: &mut AppState,
    doc: DocId,
    index: usize,
    window: Option<WindowId>,
    ctx: &egui::Context,
) -> bool {
    let Some((page, rect)) = state
        .global_search
        .matches(doc)
        .and_then(|ms| ms.get(index))
        .map(|m| (m.page, m.rects.first().copied().unwrap_or_default()))
    else {
        return false;
    };
    let Some(tab) = pick_tab(&tab_spots(state, doc), state.focus, window) else {
        return false;
    };
    if state.focus != Some(tab) {
        crate::action::dispatch(state, Action::FocusTab(tab), ctx);
    }
    state.global_search.set_current(doc, index);
    if let Some(Tab::Pdf(pdf)) = state.tabs.get_mut(tab) {
        reveal(pdf, page, rect);
    }
    ctx.request_repaint();
    true
}

/// `Action::GlobalSearchGoTo`: a click on a result row.
pub fn go_to_clicked(
    state: &mut AppState,
    doc: DocId,
    index: usize,
    window: WindowId,
    ctx: &egui::Context,
) {
    used(state, QueryUse::ResultClicked);
    go_to_result(state, doc, index, Some(window), ctx);
}

/// `Action::GlobalSearchStep` (F4, Shift+F4, Enter in the field): goes to the next or the
/// previous result ([`step_target`]). Without a current result it starts where the focused view
/// is when its document has matches. Without a query it shows the search view instead.
pub fn step(state: &mut AppState, forward: bool, ctx: &egui::Context) {
    if !state.global_search.has_query() {
        show(state, ctx);
        return;
    }
    let search = &state.global_search;
    let from = match search.current() {
        Some((doc, index)) => StepFrom::Current(doc, index),
        None => state
            .focused_pdf()
            .and_then(|(_, pdf)| {
                let matches = search.matches(pdf.doc).filter(|m| !m.is_empty())?;
                let before =
                    search::next_from(matches, pdf.view.anchor, false).unwrap_or(matches.len());
                Some(StepFrom::Position(pdf.doc, before))
            })
            .unwrap_or(StepFrom::Nowhere),
    };
    let Some((doc, index)) = step_target(&search.counts(), from, forward) else {
        return;
    };
    used(state, QueryUse::Step);
    let window = state.focused_window().id;
    go_to_result(state, doc, index, Some(window), ctx);
}

// ---------------------------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------------------------

fn input_id(window: WindowId) -> Id {
    Id::unique(("global_find_input", window))
}

/// Draws the search view of window `window` into `ui` (the sidebar below its view switch): the
/// input field with the options, the summary and the result list. `any_docs` says whether some
/// PDF tab is open.
pub fn show_view(
    ui: &mut Ui,
    search: &mut GlobalSearch,
    docs: &DocStore,
    any_docs: bool,
    window: WindowId,
    history: &SearchHistory,
    queue: &mut Vec<Action>,
) {
    ui.add_space(2.0);
    show_input(ui, search, window, history, queue);
    if let Some(message) = search.error() {
        ui.colored_label(
            ui.visuals().error_fg_color,
            tr("find.regex_error").replace("{}", message),
        );
    }
    let totals = search.totals();
    if let Some(text) = summary_text(
        &totals,
        any_docs,
        search.searched() && search.error().is_none(),
    ) {
        ui.label(RichText::new(text).weak());
    }
    if totals.truncated {
        ui.label(RichText::new(tr("gsearch.truncated")).color(ui.visuals().warn_fg_color));
    }
    ui.separator();
    show_results(ui, search, docs, window, queue);
}

/// The input field of the search view and its history, option and clear buttons, with their
/// keys. This is where the query is typed; the moments it counts as used are marked ([`used`]
/// is called for them from `dispatch`: Enter and F4 queue `GlobalSearchStep`, the clear button
/// `ClearGlobalSearch`, a result row `GlobalSearchGoTo`).
///
/// `history` is the search history, shared with the search bars of the views: ↑ / ↓ in the
/// field walk through it, the history button lists it, and a query that stays for a while with
/// results is recorded (FIND-13, FIND-14).
pub fn show_input(
    ui: &mut Ui,
    search: &mut GlobalSearch,
    window: WindowId,
    history: &SearchHistory,
    queue: &mut Vec<Action>,
) {
    let ctx = ui.ctx().clone();
    let now = ui.input(|i| i.time);
    let id = input_id(window);
    let history_id = id.with("history");
    let in_field = ui.memory(|m| m.has_focus(id));
    // An open history list has Esc and Enter.
    let list_open = search_history::is_list_open(&ctx, history_id);

    // ↑ / ↓ walk through the history. A one-line field would move its cursor with them, so they
    // are taken before it sees them; with Shift they stay the field's (they select).
    if in_field && !list_open {
        let (older, newer) = ui.input_mut(|i| {
            let walk = !i.modifiers.shift;
            (
                walk && i.consume_key(Modifiers::NONE, Key::ArrowUp),
                walk && i.consume_key(Modifiers::NONE, Key::ArrowDown),
            )
        });
        if older || newer {
            let current = search.query.clone();
            let recalled = if older {
                search.recall.older(history, &current)
            } else {
                search.recall.newer(history, &current)
            };
            if let Some(query) = recalled {
                search.use_query(query, window);
                ctx.request_repaint();
            }
        }
    }

    // The keys of the field, taken before the field sees them. The shortcut table does not see
    // keys while a text field has the keyboard, so F4 is handled here too. Shift is compared
    // loosely, so the variants with Shift are asked first.
    if in_field && !list_open {
        let (escape, prev, next, select) = ui.input_mut(|i| {
            let escape = i.consume_key(Modifiers::NONE, Key::Escape);
            let prev = i.consume_key(Modifiers::SHIFT, Key::Enter)
                || i.consume_key(Modifiers::SHIFT, Key::F4);
            let next = i.consume_key(Modifiers::NONE, Key::Enter)
                || i.consume_key(Modifiers::NONE, Key::F4);
            let select = i.consume_key(Modifiers::CTRL.plus(Modifiers::SHIFT), Key::F);
            (escape, prev, next, select)
        });
        if escape {
            // The keyboard goes back to the focused view; the search stays.
            ui.memory_mut(|m| m.surrender_focus(id));
        } else if prev || next {
            // Used: stepping through the results (FIND-14).
            queue.push(Action::GlobalSearchStep { forward: next });
        } else if select {
            search.focus_input = Some(window);
        }
    }

    if search.focus_input == Some(window) {
        search.focus_input = None;
        let mut state = TextEdit::load_state(&ctx, id).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::select_all_str(
                &search.query.text,
            )));
        TextEdit::store_state(&ctx, id, state);
        ui.memory_mut(|m| m.request_focus(id));
    }

    let mut edited = false;
    let mut options_changed = false;
    let mut clear = false;
    let mut history_event = None;
    let error = search.error().is_some();
    let no_result =
        search.searched() && search.totals() == Totals::default() && !search.query.text.is_empty();
    let dark = ui.visuals().dark_mode;
    ui.horizontal_wrapped(|ui| {
        let buttons = 5.0 * 30.0;
        let mut field = TextEdit::singleline(&mut search.query.text)
            .id(id)
            .hint_text(tr("gsearch.hint"))
            .desired_width((ui.available_width() - buttons).max(80.0));
        if error || no_result {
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
        if !search.query.text.is_empty()
            && ui.button("×").on_hover_text(tr("gsearch.clear")).clicked()
        {
            clear = true;
        }
    });

    match history_event {
        Some(HistoryEvent::Pick(query)) => {
            search.recall.reset();
            search.use_query(query, window);
            ctx.request_repaint();
        }
        Some(HistoryEvent::Remove(index)) => queue.push(Action::RemoveSearchHistory(index)),
        Some(HistoryEvent::Clear) => queue.push(Action::ClearSearchHistory),
        None => {}
    }
    if edited || options_changed {
        // What is in the field is the user's own again: ↑ starts from the newest entry.
        search.recall.reset();
    }
    if edited {
        search.edited(now);
        // The search starts when the delay is over; wake up then.
        ctx.request_repaint_after(Duration::from_secs_f64(search::INPUT_DELAY_SECS));
    }
    if options_changed {
        search.search_now();
        ctx.request_repaint();
    }
    if clear {
        // Used: the clear button (FIND-14); `dispatch` notes it before the query goes.
        queue.push(Action::ClearGlobalSearch);
        return;
    }

    // Settling: a query with results that stays for a while is recorded (FIND-14).
    let has_matches = search.has_current_matches();
    match search.settle.observe(&search.query, has_matches, now) {
        SettleStep::Idle => {}
        SettleStep::Wait(left) => ctx.request_repaint_after(left),
        SettleStep::Record { query, replaces } => {
            queue.push(Action::RecordSearch { query, replaces });
        }
    }
}

/// The result list: the rows that are on screen, and only those.
fn show_results(
    ui: &mut Ui,
    search: &mut GlobalSearch,
    docs: &DocStore,
    window: WindowId,
    queue: &mut Vec<Action>,
) {
    let rows = search.rows();
    if rows.is_empty() {
        return;
    }
    let row_h = ui.text_style_height(&TextStyle::Body) + 4.0;
    let stride = row_h + ui.spacing().item_spacing.y;
    let in_list = ui.rect_contains_pointer(ui.max_rect());
    let current = search.current();
    let follow_now = search.follow;
    let view = search.views.entry(window).or_default();
    // The list scrolls to a new current result, unless the pointer is on it (a click there).
    let follow = (view.followed != follow_now && !in_list)
        .then(|| {
            let (doc, index) = current?;
            let row = rows.row_of(doc, index)?;
            scroll_target(row, stride, view.offset, view.view_h)
        })
        .flatten();
    view.followed = follow_now;
    let mut area = ScrollArea::vertical()
        .id_salt(("global_results", window))
        .auto_shrink([false, false]);
    if let Some(offset) = follow {
        area = area.vertical_scroll_offset(offset);
    }

    let mut toggles = Vec::new();
    let output = area.show_rows(ui, row_h, rows.len(), |ui, range| {
        let mut infos: HashMap<DocId, Option<Arc<refdesk_core::DocumentInfo>>> = HashMap::new();
        for n in range {
            match rows.row(n) {
                Some(Row::Head {
                    doc,
                    count,
                    collapsed,
                }) => {
                    let path = docs.get(doc).map(|d| d.path().to_path_buf());
                    if head_row(ui, row_h, path.as_deref(), count, collapsed) {
                        toggles.push(doc);
                    }
                }
                Some(Row::Match { doc, index }) => {
                    let info = infos
                        .entry(doc)
                        .or_insert_with(|| docs.get(doc).and_then(|d| d.info()));
                    let labels = info.as_ref().map_or(&[][..], |i| i.page_labels.as_slice());
                    let Some(m) = search.matches(doc).and_then(|ms| ms.get(index)) else {
                        continue;
                    };
                    if match_row(ui, row_h, m, labels, current == Some((doc, index))) {
                        // Used: a result row was clicked (FIND-14).
                        queue.push(Action::GlobalSearchGoTo { doc, index, window });
                    }
                }
                None => {}
            }
        }
    });
    if let Some(view) = search.views.get_mut(&window) {
        view.offset = output.state.clamped_offset().y;
        view.view_h = output.inner_rect.height();
    }
    for doc in toggles {
        search.toggle_collapsed(doc);
    }
}

/// The accessible name of a document's head row: "geotopo.pdf, 34 results".
pub fn head_label(name: &str, count: usize) -> String {
    let key = if count == 1 {
        "gsearch.head_one"
    } else {
        "gsearch.head"
    };
    tr(key)
        .replace("{name}", name)
        .replace("{n}", &count.to_string())
}

/// The accessible name of a match row: "Page 12: …text before match text after".
pub fn match_label(m: &SearchMatch, labels: &[String]) -> String {
    let text = row_text(m);
    format!(
        "{}: {}{}{}",
        tr("link.page").replace("{page}", &page_label(m.page, labels)),
        text.before,
        text.matched,
        text.after
    )
}

/// Draws the head row of a document; returns whether it was clicked (to fold it).
fn head_row(ui: &mut Ui, row_h: f32, path: Option<&Path>, count: usize, collapsed: bool) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::click());
    let name = path.map(file_name).unwrap_or_default();
    response
        .widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, head_label(&name, count)));
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_expanded(!collapsed);
    });
    let visuals = ui.visuals().clone();
    let fill = if response.hovered() {
        visuals.widgets.hovered.weak_bg_fill
    } else {
        visuals.faint_bg_color
    };
    ui.painter().rect_filled(rect, 2.0, fill);
    let fold = Rect::from_min_size(rect.min, vec2(row_h, row_h));
    ui.painter()
        .add(triangle(fold, !collapsed, visuals.strong_text_color()));
    let font = ui.style().text_styles[&TextStyle::Body].clone();
    let count_galley =
        ui.painter()
            .layout_no_wrap(count.to_string(), font.clone(), visuals.weak_text_color());
    let count_pos = Pos2::new(
        rect.right() - 6.0 - count_galley.size().x,
        rect.center().y - count_galley.size().y / 2.0,
    );
    let name_width = (count_pos.x - fold.right() - 8.0).max(0.0);
    let galley = ui.painter().layout_job(line_job(
        &name,
        font,
        visuals.strong_text_color(),
        name_width,
    ));
    let pos = Pos2::new(fold.right(), rect.center().y - galley.size().y / 2.0);
    ui.painter()
        .galley(pos, galley, visuals.strong_text_color());
    ui.painter()
        .galley(count_pos, count_galley, visuals.weak_text_color());
    let response = match path {
        Some(p) => response.on_hover_text(p.display().to_string()),
        None => response,
    };
    response.clicked()
}

/// Draws the row of one match; returns whether it was clicked.
fn match_row(
    ui: &mut Ui,
    row_h: f32,
    m: &SearchMatch,
    labels: &[String],
    is_current: bool,
) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, match_label(m, labels)));
    let visuals = ui.visuals().clone();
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
    let font = ui.style().text_styles[&TextStyle::Body].clone();
    let label = ui.painter().layout_no_wrap(
        page_label(m.page, labels),
        font.clone(),
        visuals.weak_text_color(),
    );
    let left = rect.left() + MATCH_INDENT;
    let label_pos = Pos2::new(left, rect.center().y - label.size().y / 2.0);
    let text_left = left + label.size().x + 8.0;
    ui.painter()
        .galley(label_pos, label, visuals.weak_text_color());
    let job = match_job(
        &row_text(m),
        font,
        color,
        visuals.strong_text_color(),
        search::global_highlight_colors().1,
        (rect.right() - text_left - 4.0).max(0.0),
    );
    let galley = ui.painter().layout_job(job);
    let pos = Pos2::new(text_left, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(pos, galley, color);
    response.clicked()
}

#[cfg(test)]
mod tests;
