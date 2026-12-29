//! The translation popup of one PDF view (`docs/ARCHITECTURE.md` §5.12, TR-2 ~ 4).
//!
//! A word popup opens when the pointer rests on a word for [`SHOW_DELAY`] in translation mode
//! and closes [`CLOSE_DELAY`] after the pointer left both the word and the popup, or at once on
//! scrolling, a click elsewhere or a key. A selection popup opens when a selection is finished
//! in translation mode (or by "Translate Selection") and stays until the selection goes or
//! changes, Esc, or its close button.
//!
//! The decisions are plain functions and data, tested without egui (R-10): the timing
//! ([`WordTimer`]), which word counts ([`word_target`]), what is asked ([`word_requests`],
//! [`selection_requests`]), the size and place ([`clamp_size`], [`popup_rect`]) and the texts
//! shown ([`part_text`]). The UI thread never calls a backend: every request is a
//! [`TranslateJob`] (R-1), or a cache hit, or the translations made ahead in a project (TR-17):
//! when every sentence a selection touches is stored, the popup shows them at once.

use std::ops::Range;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use egui::{Color32, Id, Key, Order, RichText, Ui, vec2};
use refdesk_core::translate::{Assembled, assemble, prepare_passage, sentence_around};
use refdesk_core::{
    PageText, Point, Rect, Selection, Size, TranslateBackend, TranslateError, TranslateJob,
    TranslateRequest, TranslateState, TranslationCache,
};

use crate::action::{Action, notifier};
use crate::i18n::tr;
use crate::overlays::link_preview::{interrupted_by, place, visible_bounds};
use crate::views::links;
use crate::views::pdf_view::PdfViewUiState;
use crate::views::selection::{self, PageTexts};

use super::pretranslate::{Lookup, PopupPre};
use super::translate::{FailureHint, Readiness, error_text};

/// The pointer has to rest on a word this long (seconds) before its popup opens.
pub const SHOW_DELAY: f64 = 0.5;
/// A word popup closes this long (seconds) after the pointer left the word and the popup.
pub const CLOSE_DELAY: f64 = 0.2;
/// The popup is at most this fraction of the view width wide...
pub const WIDTH_FRACTION: f32 = 0.6;
/// ...but that limit is at least this many logical pixels...
pub const MIN_WIDTH: f32 = 220.0;
/// ...and at most this many.
pub const MAX_WIDTH: f32 = 560.0;
/// The popup is at most this fraction of the view height high (then it scrolls).
pub const HEIGHT_FRACTION: f32 = 0.5;
/// A word with more characters than this is not translated as a word.
pub const MAX_WORD_CHARS: usize = 40;
/// The source line of a selection popup shows at most this many characters.
pub const SOURCE_CHARS: usize = 80;
/// The size assumed before the popup was drawn once.
const FIRST_GUESS: Size = Size { w: 300.0, h: 90.0 };
/// Room for the buttons below the scrolled text.
const CHROME_HEIGHT: f32 = 44.0;

// ------------------------------------------------------------------------------------------------
// Which word, and when
// ------------------------------------------------------------------------------------------------

/// A word of a page: its page and character range.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WordKey {
    /// Zero-based page.
    pub page: u32,
    /// First character.
    pub start: u32,
    /// One past the last character.
    pub end: u32,
}

impl WordKey {
    /// The character range.
    pub fn range(&self) -> Range<u32> {
        self.start..self.end
    }
}

/// Whether `c` is a letter of the Latin script (ASCII, Latin-1 and Latin Extended).
fn is_latin_letter(c: char) -> bool {
    c.is_ascii_alphabetic() || (c.is_alphabetic() && ('\u{00C0}'..='\u{024F}').contains(&c))
}

/// The word around character `ch` that a popup may translate: `PageText::word_at` without
/// punctuation at its ends, 2 to 40 characters with at least one Latin letter. Numbers alone,
/// symbols and Korean words are not translated. Gives the range and the text.
pub fn word_target(page: &PageText, ch: u32) -> Option<(Range<u32>, String)> {
    let range = page.word_at(ch);
    let chars: Vec<char> = page
        .chars
        .get(range.start as usize..range.end as usize)?
        .iter()
        .map(|c| c.ch)
        .collect();
    let keep = |c: &char| c.is_alphanumeric() || *c == '_';
    let first = chars.iter().position(keep)?;
    let last = chars.iter().rposition(keep)?;
    let word: String = chars[first..=last].iter().collect();
    let count = last + 1 - first;
    if !(2..=MAX_WORD_CHARS).contains(&count) || !word.chars().any(is_latin_letter) {
        return None;
    }
    let start = range.start + first as u32;
    Some((start..start + count as u32, word))
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Phase {
    #[default]
    Idle,
    Waiting {
        key: WordKey,
        since: f64,
    },
    Open {
        key: WordKey,
        away_since: Option<f64>,
    },
}

/// What one frame says about the pointer, for [`WordTimer::step`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    /// The time of the frame, in seconds.
    pub now: f64,
    /// The word under the pointer that may open a popup.
    pub over: Option<WordKey>,
    /// The pointer is over the popup.
    pub over_popup: bool,
    /// Scrolling, a click outside the popup or a key.
    pub interrupted: bool,
    /// No word popup now: translation mode off, a link under the pointer, a drag, a menu, the
    /// search field, the palette, the capture mode, a selection popup.
    pub blocked: bool,
}

/// The timing of the word popup: [`SHOW_DELAY`] to open, [`CLOSE_DELAY`] to close.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WordTimer {
    phase: Phase,
    /// A word whose popup was closed by scrolling, a click or a key: it does not open again
    /// until the pointer has left it.
    suppressed: Option<WordKey>,
}

impl WordTimer {
    /// Advances to the frame `f`. Returns the word whose popup is open after it.
    pub fn step(&mut self, f: Frame) -> Option<WordKey> {
        if f.blocked {
            self.phase = Phase::Idle;
            return None;
        }
        if f.interrupted {
            self.suppressed = f.over.or(self.open_key());
            self.phase = Phase::Idle;
            return None;
        }
        if self.suppressed.is_some() && self.suppressed != f.over {
            self.suppressed = None;
        }
        let over = f.over.filter(|k| Some(*k) != self.suppressed);
        self.phase = match self.phase {
            Phase::Idle => match over {
                Some(key) => Phase::Waiting { key, since: f.now },
                None => Phase::Idle,
            },
            Phase::Waiting { key, since } => match over {
                Some(k) if k == key && f.now - since >= SHOW_DELAY => Phase::Open {
                    key,
                    away_since: None,
                },
                Some(k) if k == key => Phase::Waiting { key, since },
                Some(k) => Phase::Waiting {
                    key: k,
                    since: f.now,
                },
                None => Phase::Idle,
            },
            Phase::Open { key, away_since } => match over {
                Some(k) if k == key => Phase::Open {
                    key,
                    away_since: None,
                },
                Some(k) => Phase::Waiting {
                    key: k,
                    since: f.now,
                },
                None if f.over_popup => Phase::Open {
                    key,
                    away_since: None,
                },
                None => {
                    let away = away_since.unwrap_or(f.now);
                    if f.now - away >= CLOSE_DELAY {
                        Phase::Idle
                    } else {
                        Phase::Open {
                            key,
                            away_since: Some(away),
                        }
                    }
                }
            },
        };
        self.open_key()
    }

    /// The word whose popup is open.
    pub fn open_key(&self) -> Option<WordKey> {
        match self.phase {
            Phase::Open { key, .. } => Some(key),
            _ => None,
        }
    }

    /// Closes the popup now, and keeps it closed while the pointer stays on that word.
    pub fn close(&mut self) {
        self.suppressed = self.open_key().or(self.suppressed);
        self.phase = Phase::Idle;
    }

    /// Time until the popup opens or closes by itself; `None` when nothing is pending.
    pub fn remaining(&self, now: f64) -> Option<Duration> {
        let left = match self.phase {
            Phase::Waiting { since, .. } => SHOW_DELAY - (now - since),
            Phase::Open {
                away_since: Some(away),
                ..
            } => CLOSE_DELAY - (now - away),
            _ => return None,
        };
        Some(Duration::from_secs_f64(left.max(0.0)))
    }
}

/// Whether a finished press should open a selection popup: a press just ended in translation
/// mode, and it left a selection that is not the one already shown.
pub fn selection_finished(
    was_dragging: bool,
    dragging: bool,
    mode: bool,
    selection: Option<Selection>,
    shown: Option<Selection>,
) -> bool {
    was_dragging && !dragging && mode && selection.is_some() && selection != shown
}

// ------------------------------------------------------------------------------------------------
// What is asked
// ------------------------------------------------------------------------------------------------

/// The requests of a word popup: the meaning of `word` in `sentence`, and the translation of the
/// sentence when `with_sentence` is set and there is one.
pub fn word_requests(
    word: &str,
    sentence: &str,
    with_sentence: bool,
) -> (TranslateRequest, Option<TranslateRequest>) {
    let main = TranslateRequest::word(word, sentence);
    let (prepared, _) = prepare_passage(sentence);
    let second =
        (with_sentence && !prepared.is_empty()).then(|| TranslateRequest::passage(prepared));
    (main, second)
}

/// What a selected text asks: a selection of one word (no white space, at most
/// [`MAX_WORD_CHARS`] characters) is a word in `sentence`; anything else a passage, cut to
/// 2,000 characters. The flag says whether it was cut.
pub fn selection_requests(
    text: &str,
    sentence: impl FnOnce() -> String,
    with_sentence: bool,
) -> (TranslateRequest, Option<TranslateRequest>, bool) {
    let trimmed = text.trim();
    let one_word = !trimmed.is_empty()
        && !trimmed.contains(char::is_whitespace)
        && trimmed.chars().count() <= MAX_WORD_CHARS;
    if one_word {
        let (main, second) = word_requests(trimmed, &sentence(), with_sentence);
        return (main, second, false);
    }
    let (prepared, cut) = prepare_passage(trimmed);
    (TranslateRequest::passage(prepared), None, cut)
}

/// The first [`SOURCE_CHARS`] characters of a text on one line, with "…" when there was more.
pub fn source_line(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= SOURCE_CHARS {
        flat
    } else {
        let mut s: String = flat.chars().take(SOURCE_CHARS).collect();
        s.push('…');
        s
    }
}

// ------------------------------------------------------------------------------------------------
// Size and place
// ------------------------------------------------------------------------------------------------

/// The widest a popup may be in a view of this size: [`WIDTH_FRACTION`] of the view, limited to
/// [`MIN_WIDTH`] ..= [`MAX_WIDTH`], never wider than the view.
pub fn max_width(view: Size) -> f32 {
    (view.w * WIDTH_FRACTION)
        .clamp(MIN_WIDTH, MAX_WIDTH)
        .min(view.w)
        .max(0.0)
}

/// The size of a popup whose content wants `content`: as wide as the content between
/// [`MIN_WIDTH`] and [`max_width`], at most [`HEIGHT_FRACTION`] of the view high.
pub fn clamp_size(content: Size, view: Size) -> Size {
    let max_w = max_width(view);
    let w = content.w.clamp(MIN_WIDTH.min(max_w), max_w);
    let h = content.h.min(view.h * HEIGHT_FRACTION).max(0.0);
    Size::new(w, h)
}

/// The popup for a target (the word, or the last line of the selection) whose visible part is
/// `target`, in a view of size `view`: just below it, above it when there is no room, inside
/// the view and clear of the target (the placing of the link preview).
pub fn popup_rect(target: Rect, view: Size, content: Size) -> Rect {
    place(target, view, clamp_size(content, view)).0
}

// ------------------------------------------------------------------------------------------------
// The popup's state
// ------------------------------------------------------------------------------------------------

/// What the app hands every PDF view for one frame (`AppState.translate`, cloned cheaply).
#[derive(Clone)]
pub struct ViewEnv {
    /// Translation mode is on.
    pub mode: bool,
    /// The backend; only jobs call it.
    pub backend: Arc<dyn TranslateBackend>,
    /// Finished translations.
    pub cache: Arc<Mutex<TranslationCache>>,
    /// Whether the model is loaded.
    pub readiness: Readiness,
    /// Word popups also translate the sentence.
    pub word_with_sentence: bool,
    /// Bumped when the backend is replaced: older popups go.
    pub generation: u64,
    /// The command palette is open: no word popup.
    pub overlay_open: bool,
    /// Names for the texts that explain a failure.
    pub hint: FailureHint,
    /// The stores of the open project documents (background translation, TR-17).
    pub pre_lookup: Option<Lookup>,
    /// What this view's document has of them (see [`ViewEnv::for_doc`]).
    pub pre: Option<PopupPre>,
}

impl ViewEnv {
    /// With the stores of background translation.
    pub fn with_pretranslate(mut self, lookup: Lookup) -> ViewEnv {
        self.pre_lookup = Some(lookup);
        self
    }

    /// The environment of the view of the document opened from `path`.
    pub fn for_doc(&self, path: &std::path::Path) -> ViewEnv {
        let mut env = self.clone();
        env.pre = self.pre_lookup.as_ref().map(|l| l.resolve(path));
        env
    }

    /// Tells background translation that a popup's own job starts.
    fn foreground_started(&self) {
        let hub = self
            .pre
            .as_ref()
            .map(|p| &p.hub)
            .or(self.pre_lookup.as_ref().map(|l| &l.hub));
        if let Some(hub) = hub {
            hub.foreground_started();
        }
    }

    /// The stored translation of a selection (`(page, text, characters)` per page), when every
    /// segment it touches was translated ahead by the backend in use. A miss tells background
    /// translation which pages to do first.
    fn stored(&self, parts: &[(u32, &PageText, Range<u32>)]) -> Option<Assembled> {
        let pre = self.pre.as_ref()?;
        let (doc, store) = pre.doc.as_ref()?;
        let store = store.read().unwrap_or_else(PoisonError::into_inner);
        if store.identity() != self.backend.identity() {
            return None;
        }
        match assemble(&store, parts) {
            Ok(a) => Some(a),
            Err(pages) => {
                for page in pages {
                    pre.hub.missed(doc, page);
                }
                None
            }
        }
    }
}

impl std::fmt::Debug for ViewEnv {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ViewEnv")
            .field("mode", &self.mode)
            .field("readiness", &self.readiness)
            .field("generation", &self.generation)
            .finish_non_exhaustive()
    }
}

/// Where a part of a popup is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PartState {
    /// Waiting for (more of) the answer.
    Running,
    /// Complete.
    Done,
    /// Failed.
    Failed(TranslateError),
}

/// One request of a popup and what came of it.
#[derive(Debug)]
pub struct Part {
    /// What was asked.
    pub req: TranslateRequest,
    job: Option<TranslateJob>,
    /// The translation so far.
    pub text: String,
    /// Running, done or failed.
    pub state: PartState,
    /// It came from the cache: no backend was asked.
    #[cfg_attr(not(test), allow(dead_code))]
    pub cached: bool,
}

/// The text a part shows: the translation, else "Translating…" (or "Preparing the model…"
/// while the model loads), else the reason it failed.
pub fn part_text(
    text: &str,
    state: &PartState,
    readiness: &Readiness,
    hint: &FailureHint,
) -> String {
    if !text.is_empty() {
        return text.to_string();
    }
    match state {
        PartState::Failed(e) => error_text(e, hint),
        _ => match readiness {
            Readiness::Off | Readiness::Loading => tr("translate.loading_model").to_owned(),
            _ => tr("translate.working").to_owned(),
        },
    }
}

/// What the popup is about.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// A word under the pointer.
    Word(WordKey),
    /// A selection.
    Selection(Selection),
}

/// An open popup.
#[derive(Debug)]
pub struct Popup {
    /// What it is about.
    pub target: Target,
    /// The original text (the word, or the start of the selection).
    pub source: String,
    /// The meaning of the word, or the translation of the passage.
    pub main: Part,
    /// The translation of the word's sentence.
    pub sentence: Option<Part>,
    /// The passage was cut to 2,000 characters.
    pub truncated: bool,
    /// Something shown came from the translations made ahead (TR-17).
    pub pretranslated: bool,
    /// The page the popup sits at and the lines it stays clear of (page space, R-5).
    anchor_page: u32,
    anchor_rects: Vec<Rect>,
    /// The word's lines, tinted while the popup is open.
    highlight: Vec<Rect>,
    /// The size the popup took when last drawn.
    measured: Option<Size>,
    env_generation: u64,
    doc_generation: u32,
}

impl Popup {
    /// Whether this is a word popup (from hovering).
    pub fn is_word(&self) -> bool {
        matches!(self.target, Target::Word(_))
    }

    /// The parts, main first.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn parts(&self) -> impl Iterator<Item = &Part> {
        std::iter::once(&self.main).chain(self.sentence.iter())
    }

    fn parts_mut(&mut self) -> impl Iterator<Item = &mut Part> {
        std::iter::once(&mut self.main).chain(self.sentence.iter_mut())
    }

    /// Whether some part is still waiting for its job.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn running(&self) -> bool {
        self.parts().any(|p| p.job.is_some())
    }
}

/// The translation state of one view. Not saved; a duplicated view starts without a popup.
#[derive(Default)]
pub struct TranslateView {
    /// Set by the window before the view is drawn. `None` (views drawn elsewhere, tests of other
    /// features): no translation at all.
    pub env: Option<ViewEnv>,
    timer: WordTimer,
    popup: Option<Popup>,
    was_dragging: bool,
    /// "Download a Model…" was pressed in the popup; the next `update` queues the action (the
    /// popup is drawn where there is no action queue).
    download_requested: bool,
}

impl Clone for TranslateView {
    fn clone(&self) -> TranslateView {
        TranslateView::default()
    }
}

impl std::fmt::Debug for TranslateView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TranslateView")
            .field("popup", &self.popup)
            .field("timer", &self.timer)
            .finish_non_exhaustive()
    }
}

impl TranslateView {
    /// The open popup.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn popup(&self) -> Option<&Popup> {
        self.popup.as_ref()
    }

    /// Closes the popup and drops its jobs (which cancels them).
    pub fn close(&mut self) {
        if self.popup.as_ref().is_some_and(Popup::is_word) {
            self.timer.close();
        }
        self.popup = None;
    }
}

/// Starts the request of a part, or takes it from the cache. Returns the part and whether the
/// backend was asked while the model is known to be unavailable (the caller retries loading it).
fn start_part(env: &ViewEnv, req: TranslateRequest, ctx: &egui::Context) -> (Part, bool) {
    let identity = env.backend.identity();
    let hit = env
        .cache
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&identity, &req)
        .map(str::to_owned);
    if let Some(text) = hit {
        return (
            Part {
                req,
                job: None,
                text,
                state: PartState::Done,
                cached: true,
            },
            false,
        );
    }
    let job = TranslateJob::start(Arc::clone(&env.backend), req.clone(), notifier(ctx));
    env.foreground_started();
    let retry = matches!(env.readiness, Readiness::Failed(_));
    (
        Part {
            req,
            job: Some(job),
            text: String::new(),
            state: PartState::Running,
            cached: false,
        },
        retry,
    )
}

/// A part whose translation was made ahead: the text of the sentences and their translation.
fn stored_part(stored: &Assembled) -> Part {
    Part {
        req: TranslateRequest::passage(stored.source.clone()),
        job: None,
        text: stored.translation.clone(),
        state: PartState::Done,
        cached: true,
    }
}

/// Takes what the jobs of the popup have so far; finished translations go into the cache.
fn poll(popup: &mut Popup, env: &ViewEnv) {
    let identity = env.backend.identity();
    for part in popup.parts_mut() {
        let Some(job) = &part.job else {
            continue;
        };
        let snap = job.snapshot();
        part.text.clone_from(&snap.text);
        match &snap.state {
            TranslateState::Running => {}
            TranslateState::Done => {
                part.state = PartState::Done;
                part.job = None;
                if !part.text.trim().is_empty() {
                    env.cache
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .insert(&identity, &part.req, part.text.clone());
                }
            }
            TranslateState::Failed(e) => {
                part.state = PartState::Failed(e.clone());
                part.job = None;
            }
        }
    }
}

/// Opens a word popup for `key`. Returns whether a failed model should be loaded again.
fn open_word(
    view: &mut TranslateView,
    env: &ViewEnv,
    key: WordKey,
    texts: PageTexts,
    doc_generation: u32,
    ctx: &egui::Context,
) -> bool {
    let Some(page) = texts(key.page) else {
        return false;
    };
    let word: String = page
        .chars
        .get(key.start as usize..key.end as usize)
        .unwrap_or(&[])
        .iter()
        .map(|c| c.ch)
        .collect();
    let sentence = sentence_around(&page, key.range());
    let (main_req, second_req) = word_requests(&word, &sentence, env.word_with_sentence);
    let (main, retry_a) = start_part(env, main_req, ctx);
    // The sentence may have been translated ahead (TR-17).
    let stored = second_req
        .as_ref()
        .and_then(|_| env.stored(&[(key.page, &page, key.range())]));
    let (sentence_part, retry_b) = match (second_req, &stored) {
        (Some(_), Some(a)) => (Some(stored_part(a)), false),
        (Some(r), None) => {
            let (p, retry) = start_part(env, r, ctx);
            (Some(p), retry)
        }
        (None, _) => (None, false),
    };
    let rects = page.rects(key.range());
    view.popup = Some(Popup {
        target: Target::Word(key),
        source: word,
        main,
        sentence: sentence_part,
        truncated: false,
        pretranslated: stored.is_some(),
        anchor_page: key.page,
        anchor_rects: rects.clone(),
        highlight: rects,
        measured: None,
        env_generation: env.generation,
        doc_generation,
    });
    retry_a || retry_b
}

/// Opens a selection popup for `sel`. Returns whether a failed model should be loaded again.
/// Nothing opens for a selection without text.
pub fn open_selection(
    view: &mut TranslateView,
    env: &ViewEnv,
    sel: Selection,
    texts: PageTexts,
    doc_generation: u32,
    ctx: &egui::Context,
) -> bool {
    let text = selection::selection_string(&sel, texts);
    if text.trim().is_empty() {
        return false;
    }
    let (first, last) = sel.ordered();
    let sentence = || {
        texts(first.page)
            .map(|p| {
                let end = if last.page == first.page {
                    last.ch
                } else {
                    p.chars.len() as u32
                };
                sentence_around(&p, first.ch..end.max(first.ch + 1))
            })
            .unwrap_or_default()
    };
    let (main_req, second_req, truncated) =
        selection_requests(&text, sentence, env.word_with_sentence);
    // What was translated ahead (TR-17): every sentence the selection touches, or for one word
    // the sentence it is in.
    let pages: Vec<(u32, Arc<PageText>, Range<u32>)> = (first.page..=last.page)
        .filter_map(|p| {
            let t = texts(p)?;
            let r = sel.range_on(p, t.chars.len() as u32)?;
            Some((p, t, r))
        })
        .collect();
    let parts: Vec<(u32, &PageText, Range<u32>)> = pages
        .iter()
        .map(|(p, t, r)| (*p, t.as_ref(), r.clone()))
        .collect();
    let wanted = !main_req.is_word() || second_req.is_some();
    let stored = if wanted { env.stored(&parts) } else { None };
    let (main, retry_a, sentence_part, retry_b, source) = match (&stored, second_req) {
        (Some(a), None) if !main_req.is_word() => {
            // The sentences, whole: the translation is theirs.
            (stored_part(a), false, None, false, source_line(&a.source))
        }
        (Some(a), Some(_)) => {
            let (main, retry) = start_part(env, main_req, ctx);
            (main, retry, Some(stored_part(a)), false, source_line(&text))
        }
        (_, second) => {
            let (main, retry_a) = start_part(env, main_req, ctx);
            let (part, retry_b) = match second {
                Some(r) => {
                    let (p, retry) = start_part(env, r, ctx);
                    (Some(p), retry)
                }
                None => (None, false),
            };
            (main, retry_a, part, retry_b, source_line(&text))
        }
    };
    let truncated = truncated && stored.is_none();
    // The popup sits at the last line of the selection.
    let anchor_rects = texts(last.page)
        .and_then(|p| {
            let range = sel.range_on(last.page, p.chars.len() as u32)?;
            p.rects(range).last().copied()
        })
        .map(|r| vec![r])
        .unwrap_or_default();
    view.timer.close();
    view.popup = Some(Popup {
        target: Target::Selection(sel),
        source,
        main,
        sentence: sentence_part,
        truncated,
        pretranslated: stored.is_some(),
        anchor_page: last.page,
        anchor_rects,
        highlight: Vec::new(),
        measured: None,
        env_generation: env.generation,
        doc_generation,
    });
    retry_a || retry_b
}

// ------------------------------------------------------------------------------------------------
// egui
// ------------------------------------------------------------------------------------------------

/// What [`update`] needs from the view for one frame.
pub struct UpdateEnv<'a> {
    /// The view on screen.
    pub view_rect: egui::Rect,
    /// The time of the frame, in seconds.
    pub now: f64,
    /// The pointer is over the view (not over another layer).
    pub hovered: bool,
    /// A link is under the pointer (its preview wins).
    pub over_link: bool,
    /// Something else has the attention: a drag, a menu, the search field, the capture mode.
    pub blocked: bool,
    /// The page texts.
    pub texts: PageTexts<'a>,
    /// The document generation (R-7).
    pub doc_generation: u32,
}

fn to_egui(view_rect: egui::Rect, r: Rect) -> egui::Rect {
    egui::Rect::from_min_max(
        view_rect.min + vec2(r.x0, r.y0),
        view_rect.min + vec2(r.x1, r.y1),
    )
}

/// The popup's rectangle in the view as it is now (view coordinates); `None` when its target is
/// out of sight.
fn geometry(popup: &Popup, state: &PdfViewUiState, view: Size) -> Option<(Rect, Vec<Rect>)> {
    let layout = state.layout()?;
    if popup.anchor_page >= layout.page_count() {
        return None;
    }
    let anchor = links::screen_rects(
        layout,
        state.scroll(),
        popup.anchor_page,
        &popup.anchor_rects,
    );
    let target = visible_bounds(&anchor, view)?;
    let rect = popup_rect(target, view, popup.measured.unwrap_or(FIRST_GUESS));
    let highlight =
        links::screen_rects(layout, state.scroll(), popup.anchor_page, &popup.highlight);
    Some((rect, highlight))
}

/// The popup on screen, if it is shown.
pub fn popup_screen_rect(state: &PdfViewUiState, view_rect: egui::Rect) -> Option<egui::Rect> {
    let popup = state.translate.popup.as_ref()?;
    let view = Size::new(view_rect.width(), view_rect.height());
    geometry(popup, state, view).map(|(r, _)| to_egui(view_rect, r))
}

/// The word under the pointer that may open a popup.
fn word_under_pointer(ui: &Ui, state: &PdfViewUiState, env: &UpdateEnv) -> Option<WordKey> {
    if !env.hovered {
        return None;
    }
    let pos = ui.input(|i| i.pointer.hover_pos())?;
    if !env.view_rect.contains(pos) {
        return None;
    }
    let layout = state.layout()?;
    let v = pos - env.view_rect.min;
    let hit = selection::locate(layout, state.scroll(), Point::new(v.x, v.y))?;
    if !hit.on_page {
        return None;
    }
    let text = (env.texts)(hit.loc.page)?;
    let ch = text.char_at(Point::new(hit.loc.x, hit.loc.y))?;
    let (range, _) = word_target(&text, ch)?;
    Some(WordKey {
        page: hit.loc.page,
        start: range.start,
        end: range.end,
    })
}

/// Runs the popup for one frame, after the pointer was handled: opens and closes word popups on
/// the timer, opens a selection popup when a selection was finished, closes one whose selection
/// went, and takes what the jobs have. Asks for a frame when the timer is pending.
pub fn update(ui: &Ui, state: &mut PdfViewUiState, env: &UpdateEnv, queue: &mut Vec<Action>) {
    let Some(view_env) = state.translate.env.clone() else {
        return;
    };
    let ctx = ui.ctx().clone();
    let dragging = state.selection.is_dragging();
    let selection = state.selection.active();
    let popup_rect = popup_screen_rect(state, env.view_rect);
    let pointer = ui.input(|i| i.pointer.hover_pos());
    let over_popup = popup_rect.zip(pointer).is_some_and(|(r, p)| r.contains(p));
    let over = if over_popup || !view_env.mode {
        None
    } else {
        word_under_pointer(ui, state, env)
    };
    let interrupted = ui.input(|i| interrupted_by(&i.events, popup_rect));
    let escape = ui.input(|i| i.key_pressed(Key::Escape));

    let tv = &mut state.translate;
    let mut retry = false;

    // A popup from another backend or another version of the document goes.
    if tv.popup.as_ref().is_some_and(|p| {
        p.env_generation != view_env.generation || p.doc_generation != env.doc_generation
    }) {
        tv.close();
    }

    // The selection popup: a finished press opens one; a gone or changed selection, or Esc,
    // closes it.
    let was_dragging = std::mem::replace(&mut tv.was_dragging, dragging);
    let shown_selection = match tv.popup.as_ref().map(|p| &p.target) {
        Some(Target::Selection(s)) => Some(*s),
        _ => None,
    };
    if selection_finished(
        was_dragging,
        dragging,
        view_env.mode,
        selection,
        shown_selection,
    ) && let Some(sel) = selection
    {
        retry |= open_selection(tv, &view_env, sel, env.texts, env.doc_generation, &ctx);
    } else if let Some(shown) = shown_selection
        && (selection != Some(shown) || escape)
    {
        tv.close();
    }

    // The word popup.
    let selection_popup = tv.popup.as_ref().is_some_and(|p| !p.is_word());
    let blocked = !view_env.mode
        || env.blocked
        || env.over_link
        || view_env.overlay_open
        || selection_popup
        || dragging;
    let open = tv.timer.step(Frame {
        now: env.now,
        over,
        over_popup,
        interrupted,
        blocked,
    });
    let word_shown = match tv.popup.as_ref().map(|p| &p.target) {
        Some(Target::Word(k)) => Some(*k),
        _ => None,
    };
    if word_shown.is_some() && word_shown != open {
        tv.popup = None;
    }
    if let Some(key) = open
        && word_shown != Some(key)
    {
        retry |= open_word(tv, &view_env, key, env.texts, env.doc_generation, &ctx);
        if tv.popup.is_none() {
            tv.timer.close();
        }
    }

    if let Some(popup) = &mut tv.popup {
        poll(popup, &view_env);
    }
    if let Some(left) = tv.timer.remaining(env.now) {
        ctx.request_repaint_after(left);
    }
    if retry {
        queue.push(Action::RetryTranslateWarmUp);
    }
    if std::mem::take(&mut tv.download_requested) {
        queue.push(Action::ModelDownload(
            crate::overlays::model_download::DownloadAction::Show,
        ));
    }
}

/// Whether a popup that failed with `state` offers "Download a Model…": the local model file is
/// missing and this executable has the engine that would read it (TR-20).
pub fn offers_download(state: &PartState, hint: &FailureHint) -> bool {
    matches!(state, PartState::Failed(e) if super::translate::needs_model_download(e, hint.backend))
        && super::model_download::offered()
}

/// Paints the open popup above everything, and the tint of its word.
pub fn show(ui: &Ui, state: &mut PdfViewUiState, view_rect: egui::Rect, tab: crate::state::TabId) {
    let Some(env) = state.translate.env.clone() else {
        return;
    };
    let view = Size::new(view_rect.width(), view_rect.height());
    let Some((rect, highlight)) = state
        .translate
        .popup
        .as_ref()
        .and_then(|p| geometry(p, state, view))
    else {
        return;
    };
    let Some(popup) = state.translate.popup.as_mut() else {
        return;
    };
    let painter = ui.painter_at(view_rect);
    let tint = Color32::from_rgba_unmultiplied(255, 196, 0, 60);
    for r in &highlight {
        painter.rect_filled(to_egui(view_rect, *r), 2.0, tint);
    }

    let screen = to_egui(view_rect, rect);
    let max_w = max_width(view);
    let max_h = (view.h * HEIGHT_FRACTION - CHROME_HEIGHT).max(40.0);
    let main_text = part_text(
        &popup.main.text,
        &popup.main.state,
        &env.readiness,
        &env.hint,
    );
    let failed = matches!(popup.main.state, PartState::Failed(_)) && popup.main.text.is_empty();
    let offer_download = failed && offers_download(&popup.main.state, &env.hint);
    let mut download = false;
    let sentence_text = popup
        .sentence
        .as_ref()
        .map(|p| part_text(&p.text, &p.state, &env.readiness, &env.hint));
    let copy_text = popup.main.text.clone();
    let is_word = popup.main.req.is_word();
    let closable = !popup.is_word();
    let mut close = false;
    let response = egui::Area::new(Id::unique(("translate_popup", tab)))
        .order(Order::Tooltip)
        .fixed_pos(screen.min)
        .constrain(false)
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                let inner = (max_w - 16.0).max(MIN_WIDTH - 16.0);
                ui.set_max_width(inner);
                ui.set_min_width((MIN_WIDTH - 16.0).min(inner));
                egui::ScrollArea::vertical()
                    .max_height(max_h)
                    .auto_shrink([true, true])
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(&popup.source).small().weak()).wrap(),
                        );
                        let mut main = RichText::new(main_text);
                        if is_word && !failed {
                            main = main.strong();
                        }
                        if failed {
                            main = main.color(ui.visuals().warn_fg_color);
                        }
                        ui.add(egui::Label::new(main).wrap());
                        if let Some(text) = sentence_text {
                            ui.separator();
                            ui.add(egui::Label::new(RichText::new(text).small()).wrap());
                        }
                        if popup.pretranslated {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(tr("translate.pretranslated")).small().weak(),
                                )
                                .wrap(),
                            );
                        }
                        if popup.truncated {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(tr("translate.truncated")).small().italics(),
                                )
                                .wrap(),
                            );
                        }
                    });
                ui.horizontal(|ui| {
                    if offer_download && ui.small_button(tr("translate.download_model")).clicked() {
                        download = true;
                    }
                    let copy = ui.add_enabled(
                        !copy_text.is_empty(),
                        egui::Button::new(tr("translate.copy")).small(),
                    );
                    if copy.clicked() {
                        ui.ctx().copy_text(copy_text.clone());
                    }
                    if closable && ui.small_button(tr("translate.close")).clicked() {
                        close = true;
                    }
                });
            });
        });
    let size = response.response.rect.size();
    let measured = Size::new(size.x, size.y);
    if popup.measured != Some(measured) {
        popup.measured = Some(measured);
        ui.ctx().request_repaint();
    }
    if close {
        state.translate.close();
    }
    if download {
        // Closed, so that it is not drawn over the dialog while the pointer rests on it.
        state.translate.close();
        state.translate.download_requested = true;
        ui.ctx().request_repaint();
    }
}

#[cfg(test)]
mod tests;

/// The popup on real documents, frame by frame, with a fake backend.
#[cfg(test)]
mod widget_tests;

/// Popups that show the translations made ahead (TR-17).
#[cfg(test)]
mod pretranslate_tests;
