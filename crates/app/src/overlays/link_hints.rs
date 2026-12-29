//! Keyboard link hints (LINK-13): every link in view gets a label of letters; typing a label
//! follows that link like a click (or like a middle click, in a new tab).
//!
//! The "Link Hints" command (dispatch) collects the links in view, labels them and sets
//! `AppState::key_grab`, so the shortcut table leaves the letters alone. The view then reads the
//! keys ([`input`]) and paints the labels ([`paint`]). Whatever ends the mode — a chosen link,
//! Esc, a letter no label has, scrolling, a click, two seconds without a key, the focus going
//! elsewhere, the tab closing — clears the view's session, and [`settle`] (run after each frame's
//! actions) takes the grab down with it.
//!
//! The decisions are plain functions on plain data, tested without egui (rule R-10): the labels
//! ([`labels`]), which links get one and in what order ([`visible_targets`]), and narrowing by
//! the typed letters ([`LinkHints::type_char`]).

use std::cmp::Ordering;
use std::sync::Arc;
use std::time::Duration;

use egui::{Color32, FontId, Key, Sense, Stroke, StrokeKind, Ui, WidgetInfo};
use refdesk_core::{DocumentInfo, Link, PageLayout, Point, Rect, Size};

use crate::action::Action;
use crate::i18n::tr;
use crate::state::{AppState, KeyGrab, StatusNotice, Tab, TabId};
use crate::views::links::{self, ClickButton, ClickMods, LinkAction};
use crate::views::pdf_view::PdfViewUiState;

/// The letters of the labels, the ones nearest the resting hand first.
pub const ALPHABET: &str = "asdfghjklqwertyuiopzxcvbnm";
/// The mode ends after this long (seconds) without a key.
pub const IDLE_SECS: f64 = 2.0;
/// How long the "no links in view" notice stays (seconds).
pub const NONE_NOTICE_SECS: f64 = 3.0;

// ------------------------------------------------------------------------------------------------
// Labels
// ------------------------------------------------------------------------------------------------

/// The length of every label when there are `n` links: the fewest letters that give each its own.
pub fn label_len(n: usize) -> usize {
    let base = ALPHABET.chars().count();
    let mut len = 1;
    let mut count = base;
    while count < n {
        len += 1;
        count = count.saturating_mul(base);
    }
    len
}

/// The labels of `n` links, all of length [`label_len`], in [`ALPHABET`] order (the first link
/// gets "a", or "aa", and so on).
pub fn labels(n: usize) -> Vec<String> {
    let letters: Vec<char> = ALPHABET.chars().collect();
    let base = letters.len();
    let len = label_len(n);
    (0..n)
        .map(|i| {
            let mut digits = vec![0usize; len];
            let mut rest = i;
            for d in digits.iter_mut().rev() {
                *d = rest % base;
                rest /= base;
            }
            digits.into_iter().map(|d| letters[d]).collect()
        })
        .collect()
}

// ------------------------------------------------------------------------------------------------
// Which links
// ------------------------------------------------------------------------------------------------

/// A link that gets a label: its page, the index of its (first) piece in the page's list, and the
/// link with the rectangles of all its pieces.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    /// The page (zero-based).
    pub page: u32,
    /// The index in the links of the page.
    pub index: usize,
    /// The link.
    pub link: Link,
}

/// Whether `next` continues `prev` on the following line: the same target, starting below the
/// last line of `prev` within about a line's height.
fn continues(prev: &Link, next: &Link) -> bool {
    if prev.target != next.target {
        return false;
    }
    let (Some(last), Some(first)) = (prev.rects.last(), next.rects.first()) else {
        return false;
    };
    let line = last.height().max(first.height()).max(1.0);
    first.y0 >= last.y0 + line * 0.5 && first.y0 <= last.y1 + line * 1.5
}

/// The links of a page, with pieces that continue each other (a link broken across lines that
/// the document stores as two annotations) joined into one.
pub fn group(page: u32, links: &[Link]) -> Vec<Target> {
    let mut out: Vec<Target> = Vec::new();
    for (index, link) in links.iter().enumerate() {
        if link.rects.is_empty() {
            continue;
        }
        if let Some(prev) = out.last_mut()
            && continues(&prev.link, link)
        {
            prev.link.rects.extend(link.rects.iter().copied());
            continue;
        }
        out.push(Target {
            page,
            index,
            link: link.clone(),
        });
    }
    out
}

/// Sorts targets into reading order: by page, then by line from the top, then from the left. Two
/// links whose first lines overlap by half a line height are on one line.
pub fn reading_order(targets: &mut [Target]) {
    let top = |t: &Target| t.link.rects.first().copied().unwrap_or_default();
    targets.sort_by(|a, b| {
        let (ra, rb) = (top(a), top(b));
        a.page
            .cmp(&b.page)
            .then(ra.y0.partial_cmp(&rb.y0).unwrap_or(Ordering::Equal))
            .then(ra.x0.partial_cmp(&rb.x0).unwrap_or(Ordering::Equal))
    });
    // Group into lines, then order each line from the left.
    let mut start = 0;
    while start < targets.len() {
        let first = top(&targets[start]);
        let page = targets[start].page;
        let half = first.height().max(1.0) * 0.5;
        let mut end = start + 1;
        while end < targets.len()
            && targets[end].page == page
            && (top(&targets[end]).y0 - first.y0).abs() < half
        {
            end += 1;
        }
        targets[start..end]
            .sort_by(|a, b| top(a).x0.partial_cmp(&top(b).x0).unwrap_or(Ordering::Equal));
        start = end;
    }
}

/// The links in view, in reading order: those of `pages` (page, links) with a piece that is at
/// least partly inside a viewport of size `viewport` scrolled to `scroll` in `layout`.
pub fn visible_targets(
    pages: &[(u32, Arc<[Link]>)],
    layout: &PageLayout,
    scroll: Point,
    viewport: Size,
) -> Vec<Target> {
    let view = Rect::new(0.0, 0.0, viewport.w, viewport.h);
    let mut out: Vec<Target> = pages
        .iter()
        .filter(|(page, _)| *page < layout.page_count())
        .flat_map(|(page, links)| group(*page, links))
        .filter(|t| {
            links::screen_rects(layout, scroll, t.page, &t.link.rects)
                .iter()
                .any(|r| r.intersects(&view))
        })
        .collect();
    reading_order(&mut out);
    out
}

// ------------------------------------------------------------------------------------------------
// The session of one view
// ------------------------------------------------------------------------------------------------

/// A labelled link.
#[derive(Clone, Debug, PartialEq)]
pub struct Hint {
    /// The letters to type.
    pub label: String,
    /// The link.
    pub target: Target,
    /// What the link says (the text of its tooltip), for the accessible name.
    pub name: String,
}

/// What a typed letter did.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// Fewer labels match; more letters are needed.
    Narrowed,
    /// One label is left: follow it. The session is over.
    Chosen {
        /// The chosen link.
        hint: Hint,
        /// Open it in a new tab.
        new_tab: bool,
    },
    /// No label starts with the letters: the session is over.
    Cancelled,
}

#[derive(Clone, Debug, PartialEq)]
struct Session {
    hints: Vec<Hint>,
    typed: String,
    new_tab: bool,
    last_key: f64,
}

/// The link hints of one PDF view. Not saved; a copy of a view starts without them.
#[derive(Debug, Default)]
pub struct LinkHints {
    session: Option<Session>,
}

impl Clone for LinkHints {
    fn clone(&self) -> LinkHints {
        LinkHints::default()
    }
}

impl LinkHints {
    /// Starts labelling `hints` at time `now` (seconds).
    pub fn begin(&mut self, hints: Vec<Hint>, new_tab: bool, now: f64) {
        self.session = Some(Session {
            hints,
            typed: String::new(),
            new_tab,
            last_key: now,
        });
    }

    /// Whether labels are shown.
    pub fn is_active(&self) -> bool {
        self.session.is_some()
    }

    /// The letters typed so far.
    pub fn typed(&self) -> &str {
        self.session.as_ref().map_or("", |s| s.typed.as_str())
    }

    /// Whether the chosen link opens in a new tab.
    #[cfg(test)]
    pub fn new_tab(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.new_tab)
    }

    /// The hints whose label starts with the typed letters, in reading order.
    pub fn matching(&self) -> impl Iterator<Item = &Hint> {
        self.session.iter().flat_map(|s| {
            s.hints
                .iter()
                .filter(move |h| h.label.starts_with(s.typed.as_str()))
        })
    }

    /// Ends the session.
    pub fn cancel(&mut self) {
        self.session = None;
    }

    /// Types the letter `c` at `now`: narrows the labels, follows the one that is left, or ends
    /// the session when none starts with the letters.
    pub fn type_char(&mut self, c: char, now: f64) -> Step {
        let Some(s) = &mut self.session else {
            return Step::Cancelled;
        };
        s.typed.push(c.to_ascii_lowercase());
        s.last_key = now;
        let mut left = s.hints.iter().filter(|h| h.label.starts_with(&s.typed));
        match (left.next(), left.next()) {
            (None, _) => {
                self.session = None;
                Step::Cancelled
            }
            (Some(hint), None) => {
                let step = Step::Chosen {
                    hint: hint.clone(),
                    new_tab: s.new_tab,
                };
                self.session = None;
                step
            }
            _ => Step::Narrowed,
        }
    }

    /// Takes back the last typed letter.
    pub fn backspace(&mut self, now: f64) {
        if let Some(s) = &mut self.session {
            s.typed.pop();
            s.last_key = now;
        }
    }

    /// Whether [`IDLE_SECS`] passed without a key by `now`.
    pub fn expired(&self, now: f64) -> bool {
        self.session
            .as_ref()
            .is_some_and(|s| now - s.last_key >= IDLE_SECS)
    }

    /// Time until the session expires; `None` without one.
    pub fn remaining(&self, now: f64) -> Option<Duration> {
        let s = self.session.as_ref()?;
        Some(Duration::from_secs_f64(
            (IDLE_SECS - (now - s.last_key)).max(0.0),
        ))
    }
}

// ------------------------------------------------------------------------------------------------
// Commands (called by `dispatch`)
// ------------------------------------------------------------------------------------------------

/// The labelled links in view of a PDF tab, or `None` when the tab is not laid out yet.
fn hints_in_view(state: &AppState, tab: TabId) -> Option<Vec<Hint>> {
    let pdf = state.tabs.pdf(tab)?;
    let doc = state.docs.get(pdf.doc)?;
    let info = doc.info()?;
    let layout = pdf.ui.layout()?;
    let pages: Vec<(u32, Arc<[Link]>)> = pdf
        .ui
        .visible_pages()
        .filter_map(|p| doc.page_links(p).map(|links| (p, links)))
        .collect();
    let targets = visible_targets(&pages, layout, pdf.ui.scroll(), pdf.ui.viewport());
    let names = labels(targets.len());
    Some(
        targets
            .into_iter()
            .zip(names)
            .map(|(target, label)| {
                let name = links::describe(
                    &target.link.target,
                    &info.page_sizes,
                    &info.page_labels,
                    &info.outline,
                )
                .text();
                Hint {
                    label,
                    target,
                    name,
                }
            })
            .collect(),
    )
}

/// "Link Hints": labels the links in view of a PDF tab and takes the keyboard for the letters.
/// Without links in view only a notice says so.
pub fn start(state: &mut AppState, tab: TabId, new_tab: bool, ctx: &egui::Context) {
    let now = ctx.input(|i| i.time);
    let Some(hints) = hints_in_view(state, tab) else {
        return;
    };
    if hints.is_empty() {
        state.status_notice = Some(StatusNotice {
            text: tr("hints.none").to_owned(),
            until: now + NONE_NOTICE_SECS,
        });
        ctx.request_repaint();
        return;
    }
    if let Some(Tab::Pdf(pdf)) = state.tabs.get_mut(tab) {
        pdf.ui.links.hints.begin(hints, new_tab, now);
        state.key_grab = Some(KeyGrab::LinkHints { tab, new_tab });
    }
    ctx.request_repaint();
}

/// Called after each frame's actions: keeps `key_grab` and the sessions of the views in step. The
/// grab goes when its session ended, its tab is gone or no longer focused, or the time is up; a
/// session goes when the grab is not its own (another mode took the keyboard).
pub fn settle(state: &mut AppState, ctx: &egui::Context) {
    let now = ctx.input(|i| i.time);
    if let Some(KeyGrab::LinkHints { tab, .. }) = state.key_grab {
        let alive = state.focus == Some(tab)
            && !ctx.text_edit_focused()
            && state
                .tabs
                .pdf(tab)
                .is_some_and(|p| p.ui.links.hints.is_active() && !p.ui.links.hints.expired(now));
        if !alive {
            state.key_grab = None;
        }
    }
    let owner = match state.key_grab {
        Some(KeyGrab::LinkHints { tab, .. }) => Some(tab),
        _ => None,
    };
    let orphans: Vec<TabId> = state
        .tabs
        .iter()
        .filter(|(id, tab)| {
            matches!(tab, Tab::Pdf(p) if p.ui.links.hints.is_active()) && Some(*id) != owner
        })
        .map(|(id, _)| id)
        .collect();
    for id in orphans {
        if let Some(Tab::Pdf(pdf)) = state.tabs.get_mut(id) {
            pdf.ui.links.hints.cancel();
        }
    }
}

// ------------------------------------------------------------------------------------------------
// egui
// ------------------------------------------------------------------------------------------------

/// The letter keys and the letters they type.
const LETTERS: [(Key, char); 26] = [
    (Key::A, 'a'),
    (Key::B, 'b'),
    (Key::C, 'c'),
    (Key::D, 'd'),
    (Key::E, 'e'),
    (Key::F, 'f'),
    (Key::G, 'g'),
    (Key::H, 'h'),
    (Key::I, 'i'),
    (Key::J, 'j'),
    (Key::K, 'k'),
    (Key::L, 'l'),
    (Key::M, 'm'),
    (Key::N, 'n'),
    (Key::O, 'o'),
    (Key::P, 'p'),
    (Key::Q, 'q'),
    (Key::R, 'r'),
    (Key::S, 's'),
    (Key::T, 't'),
    (Key::U, 'u'),
    (Key::V, 'v'),
    (Key::W, 'w'),
    (Key::X, 'x'),
    (Key::Y, 'y'),
    (Key::Z, 'z'),
];

fn letter(key: Key) -> Option<char> {
    LETTERS.iter().find(|(k, _)| *k == key).map(|(_, c)| *c)
}

/// Whether the session takes this key event for itself (it is removed from the input).
fn is_hint_key(event: &egui::Event) -> bool {
    match event {
        egui::Event::Key { key, .. } => {
            letter(*key).is_some() || matches!(key, Key::Escape | Key::Backspace)
        }
        egui::Event::Text(_) => true,
        _ => false,
    }
}

/// Reads this frame's keys for the link hints of the view, when it shows them: letters narrow
/// and choose, Backspace takes one back; Esc, another key, the wheel, a click, the view losing
/// the focus, a text field taking the keyboard, or [`IDLE_SECS`] without a key end the session.
/// A chosen link is followed the way a click (or a middle click, in new-tab mode, or with Shift
/// on the last letter) follows it.
pub fn input(
    ui: &Ui,
    state: &mut PdfViewUiState,
    info: &DocumentInfo,
    tab: TabId,
    focused: bool,
    queue: &mut Vec<Action>,
) {
    let hints = &mut state.links.hints;
    if !hints.is_active() {
        return;
    }
    let now = ui.input(|i| i.time);
    if !focused || ui.ctx().text_edit_focused() || hints.expired(now) {
        hints.cancel();
        return;
    }
    let events = ui.input(|i| i.events.clone());
    let mut chosen = None;
    for event in &events {
        match event {
            egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => match (*key, letter(*key)) {
                (Key::Escape, _) => hints.cancel(),
                (Key::Backspace, _) => hints.backspace(now),
                (_, Some(c)) if !(modifiers.ctrl || modifiers.alt || modifiers.command) => {
                    if let Step::Chosen { hint, new_tab } = hints.type_char(c, now) {
                        chosen = Some((hint, new_tab || modifiers.shift));
                    }
                }
                _ => hints.cancel(),
            },
            egui::Event::MouseWheel { .. } | egui::Event::PointerButton { pressed: true, .. } => {
                hints.cancel();
            }
            _ => {}
        }
        if !hints.is_active() {
            break;
        }
    }
    ui.input_mut(|i| i.events.retain(|e| !is_hint_key(e)));
    if let Some((hint, new_tab)) = chosen {
        follow(ui, &hint, new_tab, &info.page_sizes, tab, queue);
    }
    if let Some(left) = state.links.hints.remaining(now) {
        ui.ctx().request_repaint_after(left);
    }
}

/// Follows a chosen link the way a click does: a jump in this view, or a new tab for a middle
/// click; an address opens in the browser, another document as a tab.
fn follow(
    ui: &Ui,
    hint: &Hint,
    new_tab: bool,
    page_sizes: &[Size],
    tab: TabId,
    queue: &mut Vec<Action>,
) {
    let button = if new_tab {
        ClickButton::Middle
    } else {
        ClickButton::Primary
    };
    match links::follow(
        &hint.target.link.target,
        button,
        ClickMods::default(),
        page_sizes,
    ) {
        LinkAction::Navigate { to, how } => queue.push(Action::Navigate { tab, to, how }),
        other => crate::views::pdf_view::queue_link_action(ui.ctx(), other, queue),
    }
}

/// The accessible name of a label: "Link hint as: Page 12 — 7.3 State management".
pub fn accessible_name(hint: &Hint) -> String {
    tr("hints.a11y")
        .replace("{label}", &hint.label)
        .replace("{target}", &hint.name)
}

/// Paints the labels that still match at the top-left corner of their links: dark boxes with
/// light letters, the typed part in another colour. Each label is an accessible node.
pub fn paint(ui: &Ui, view_rect: egui::Rect, state: &PdfViewUiState, tab: TabId) {
    let hints = &state.links.hints;
    let Some(layout) = state.layout() else {
        return;
    };
    if !hints.is_active() {
        return;
    }
    let typed = hints.typed();
    let painter = ui.painter_at(view_rect);
    let font = FontId::monospace(12.0);
    let fill = Color32::from_rgba_unmultiplied(24, 24, 28, 235);
    let text = Color32::from_rgb(255, 230, 120);
    let done = Color32::from_rgb(130, 200, 255);
    let pad = egui::vec2(3.0, 1.0);
    for (i, hint) in hints.matching().enumerate() {
        let Some(first) = links::screen_rects(
            layout,
            state.scroll(),
            hint.target.page,
            &hint.target.link.rects,
        )
        .into_iter()
        .next() else {
            continue;
        };
        let mut job = egui::text::LayoutJob::default();
        let (head, tail) = hint.label.split_at(typed.len().min(hint.label.len()));
        for (part, color) in [(head, done), (tail, text)] {
            job.append(
                &part.to_uppercase(),
                0.0,
                egui::TextFormat::simple(font.clone(), color),
            );
        }
        let galley = painter.layout_job(job);
        let size = galley.size() + pad * 2.0;
        let at = view_rect.min + egui::vec2(first.x0, first.y0) - egui::vec2(2.0, 2.0);
        let min = egui::pos2(
            at.x.clamp(
                view_rect.min.x,
                (view_rect.max.x - size.x).max(view_rect.min.x),
            ),
            at.y.clamp(
                view_rect.min.y,
                (view_rect.max.y - size.y).max(view_rect.min.y),
            ),
        );
        let rect = egui::Rect::from_min_size(min, size);
        painter.rect_filled(rect, 3.0, fill);
        painter.rect_stroke(
            rect,
            3.0,
            Stroke::new(1.0, Color32::from_black_alpha(200)),
            StrokeKind::Outside,
        );
        painter.galley(rect.min + pad, galley, text);
        let response = ui.interact(
            rect,
            ui.scope_id().with(("link_hint", tab, i)),
            Sense::hover(),
        );
        let name = accessible_name(hint);
        response.widget_info(|| WidgetInfo::labeled(egui::accesskit::Role::Label, true, &name));
    }
}

#[cfg(test)]
pub(crate) mod tests;

/// Link hints in the drawn view, frame by frame, with the shortcut table running.
#[cfg(test)]
mod widget_tests;
