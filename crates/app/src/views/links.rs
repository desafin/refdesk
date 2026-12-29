//! Links in the PDF view: what is under the pointer, what it says, what a click does, the mark
//! that shows where a jump landed, and the rest timer that keeps the history entry current.
//!
//! Everything here is a plain function or plain data, tested without egui (rule R-10). The view
//! (`pdf_view.rs`) reads the pointer, asks these functions, and paints or queues the result.
//! Links are in page space (R-5); only the helpers that return `*_rects` / `*_band` produce
//! viewport positions, and they do not store them.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use refdesk_core::link::hit_test;
use refdesk_core::nav::dest::resolve;
use refdesk_core::{DocKind, Link, LinkTarget, Location, Outline, PageLayout, Point, Rect, Size};

use crate::action::OpenHow;
use crate::i18n::tr;
use crate::overlays::link_hints::LinkHints;
use crate::overlays::link_preview::PreviewState;
use crate::overlays::pinned_preview::PinnedPreviews;
use crate::views::selection::{self, Hit};

/// How long the mark of a jump's landing place takes to fade out.
pub const ARRIVAL_SECS: f64 = 0.8;
/// The scroll position counts as at rest after this long without change; then the history entry
/// of the view takes it over (LINK-3).
pub const REST_SECS: f64 = 1.0;
/// The mark starts this many logical pixels above the landing place...
pub const ARRIVAL_ABOVE: f32 = 4.0;
/// ...and is this high.
pub const ARRIVAL_HEIGHT: f32 = 24.0;
/// Schemes of external links that are opened with the default program.
pub const OPENABLE_SCHEMES: &[&str] = &["http", "https", "mailto"];

// ------------------------------------------------------------------------------------------------
// Where the pointer is
// ------------------------------------------------------------------------------------------------

/// The links of a page, or `None` while they have not arrived. The function queues the request.
pub type PageLinks<'a> = &'a dyn Fn(u32) -> Option<Arc<[Link]>>;

/// A link found under a position.
#[derive(Clone, Debug, PartialEq)]
pub struct LinkHit {
    /// The page the link is on (zero-based).
    pub page: u32,
    /// The index of the link in the list of that page.
    pub index: usize,
    /// The link.
    pub link: Link,
}

/// The link at a document position found by the view's hit test. `None` off the page, while the
/// links of the page have not arrived, and where there is none.
pub fn link_at_hit(hit: &Hit, links_of: PageLinks) -> Option<LinkHit> {
    if !hit.on_page {
        return None;
    }
    let links = links_of(hit.loc.page)?;
    let index = hit_test(&links, Point::new(hit.loc.x, hit.loc.y))?;
    Some(LinkHit {
        page: hit.loc.page,
        index,
        link: links[index].clone(),
    })
}

/// The link under `viewport_pos`, a position relative to the top-left corner of the view, with
/// the view scrolled to `scroll` (content space).
pub fn link_at(
    layout: &PageLayout,
    scroll: Point,
    viewport_pos: Point,
    links_of: PageLinks,
) -> Option<LinkHit> {
    let hit = selection::locate(layout, scroll, viewport_pos)?;
    link_at_hit(&hit, links_of)
}

/// The rectangles of a link on `page` as positions relative to the top-left corner of the view.
pub fn screen_rects(layout: &PageLayout, scroll: Point, page: u32, rects: &[Rect]) -> Vec<Rect> {
    let origin = layout.page_rect(page);
    let s = layout.scale();
    rects
        .iter()
        .map(|r| {
            Rect::new(
                origin.x0 + r.x0 * s - scroll.x,
                origin.y0 + r.y0 * s - scroll.y,
                origin.x0 + r.x1 * s - scroll.x,
                origin.y0 + r.y1 * s - scroll.y,
            )
        })
        .collect()
}

// ------------------------------------------------------------------------------------------------
// What a link says
// ------------------------------------------------------------------------------------------------

/// What to show about a link (LINK-5, LINK-7).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkInfo {
    /// A place in this document: the page as numbered on it (its label when it has one) and the
    /// title of the section there, when the document has a table of contents that covers it.
    Page {
        /// The page label, or the page number from 1.
        label: String,
        /// The section title.
        title: Option<String>,
    },
    /// An external address, as written.
    Url(String),
    /// Another document, with the page in it (from 1) when the link names one.
    File {
        /// The file name.
        name: String,
        /// The page number.
        page: Option<u32>,
    },
}

impl LinkInfo {
    /// The text in the current language: "12쪽 — 7.3.2 제목", the address, or "name — 3쪽".
    pub fn text(&self) -> String {
        match self {
            LinkInfo::Page {
                label,
                title: Some(title),
            } => tr("link.page_title")
                .replace("{page}", label)
                .replace("{title}", title),
            LinkInfo::Page { label, title: None } => tr("link.page").replace("{page}", label),
            LinkInfo::Url(url) => url.clone(),
            LinkInfo::File {
                name,
                page: Some(page),
            } => tr("link.file_page")
                .replace("{name}", name)
                .replace("{page}", &page.to_string()),
            LinkInfo::File { name, page: None } => name.clone(),
        }
    }
}

/// The page as numbered on it: its label if the document has one, else the number from 1.
pub fn page_label(page: u32, labels: &[String]) -> String {
    match labels.get(page as usize) {
        Some(l) if !l.trim().is_empty() => l.clone(),
        _ => (page + 1).to_string(),
    }
}

/// What to show about the target of a link in a document with these pages, page labels and
/// outline. The section is the one the outline says contains the place the link leads to.
pub fn describe(
    target: &LinkTarget,
    page_sizes: &[Size],
    page_labels: &[String],
    outline: &Outline,
) -> LinkInfo {
    match target {
        LinkTarget::Internal(dest) => {
            let size = page_sizes
                .get(dest.page as usize)
                .copied()
                .unwrap_or_default();
            let mut at = resolve(dest, size);
            // A destination past the last page shows as the last page.
            if let Some(last) = page_sizes.len().checked_sub(1) {
                at.page = at.page.min(last as u32);
            }
            let title = outline
                .current(at)
                .and_then(|i| outline.items.get(i as usize))
                .map(|item| item.title.trim().to_owned())
                .filter(|t| !t.is_empty());
            LinkInfo::Page {
                label: page_label(at.page, page_labels),
                title,
            }
        }
        LinkTarget::External(url) => LinkInfo::Url(url.clone()),
        LinkTarget::OtherDocument { path, dest, .. } => LinkInfo::File {
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string()),
            page: dest.map(|d| d.page + 1),
        },
    }
}

// ------------------------------------------------------------------------------------------------
// What a click does
// ------------------------------------------------------------------------------------------------

/// The mouse button of a click on a link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClickButton {
    /// The main button.
    Primary,
    /// The wheel button.
    Middle,
}

/// The modifier keys held at a click.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClickMods {
    /// Ctrl.
    pub ctrl: bool,
    /// Shift.
    pub shift: bool,
}

/// What following a link makes happen.
#[derive(Clone, Debug, PartialEq)]
pub enum LinkAction {
    /// Go to a place in this document, here or in a new view.
    Navigate {
        /// The place.
        to: Location,
        /// Which view shows it.
        how: OpenHow,
    },
    /// Open an address with the default program.
    OpenUrl(String),
    /// Open another document as a tab, at a page (zero-based) or a heading when the link names
    /// one.
    OpenFile {
        /// The file.
        path: PathBuf,
        /// The page.
        page: Option<u32>,
        /// The heading id (`other.md#usage`, MD-6).
        anchor: Option<String>,
    },
    /// Open a local file that is not a document with the default program (MD-6), after the
    /// checks of [`local_open_of`]. A file on another computer comes here too, to be refused.
    OpenLocal(PathBuf),
    /// An address that is not opened; the status bar shows it while the pointer is on the link.
    Blocked(String),
}

/// Where a click on an in-document link opens: a plain click here; Ctrl or the wheel button in a
/// new tab; Ctrl+Shift in a split beside (LINK-6).
pub fn open_how(button: ClickButton, mods: ClickMods) -> OpenHow {
    if mods.ctrl && mods.shift {
        OpenHow::SplitSide
    } else if mods.ctrl || button == ClickButton::Middle {
        OpenHow::NewTab
    } else {
        OpenHow::Here
    }
}

/// Whether an address is opened with the default program: only the schemes of
/// [`OPENABLE_SCHEMES`], compared without regard to case.
pub fn is_openable(url: &str) -> bool {
    let Some((scheme, _)) = url.trim().split_once(':') else {
        return false;
    };
    OPENABLE_SCHEMES
        .iter()
        .any(|allowed| scheme.eq_ignore_ascii_case(allowed))
}

/// What is known about a local file a link points to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalFileFacts {
    /// It is a regular file (after following links).
    pub is_file: bool,
    /// Handing it to its default program could run it
    /// ([`refdesk_core::platform::is_dangerous_to_open`]: an execute bit on Linux, a type that
    /// runs on Windows).
    pub executable: bool,
}

impl LocalFileFacts {
    /// The facts of `path`; `None` when it does not exist or cannot be read.
    pub fn of(path: &std::path::Path) -> Option<LocalFileFacts> {
        std::fs::metadata(path).ok().map(|m| LocalFileFacts {
            is_file: m.is_file(),
            executable: refdesk_core::platform::is_dangerous_to_open(path, &m),
        })
    }
}

/// Whether a local file that is not a document may go to its default program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalOpen {
    /// Never: it is missing, not a file, executable or a desktop launcher. Opening those "with
    /// the default program" would run them, which a document must not be able to do.
    Refuse,
    /// Only after the user says "Open": the default program of some formats runs them too
    /// (`.jar`, `.exe` under Wine), and a downloaded document's links are not to be trusted.
    Confirm,
    /// Never, and not even looked at: it is on another computer (Windows: `\\server\share\…`,
    /// `file://server/…`, a device name, [`refdesk_core::platform::is_remote`]). Reaching for it
    /// can send the user's credentials to that computer (PORT-7).
    Remote,
}

/// What may happen to a local file a link points to (MD-6), from its name and `facts`.
pub fn local_open(path: &std::path::Path, facts: Option<LocalFileFacts>) -> LocalOpen {
    let launcher = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("desktop"));
    match facts {
        Some(f) if f.is_file && !f.executable && !launcher => LocalOpen::Confirm,
        _ => LocalOpen::Refuse,
    }
}

/// [`local_open`] of a file on disk; [`LocalOpen::Remote`], without touching it, for a file on
/// another computer.
pub fn local_open_of(path: &std::path::Path) -> LocalOpen {
    if refdesk_core::platform::is_remote(path) {
        return LocalOpen::Remote;
    }
    local_open(path, LocalFileFacts::of(path))
}

/// The confirmation before a local file goes to its default program, while one is waiting:
/// its path, "Open" and "Cancel" (MD-6). Escape and a click outside cancel.
pub fn show_open_confirm(
    ctx: &egui::Context,
    state: &crate::state::AppState,
    queue: &mut Vec<crate::action::Action>,
) {
    let Some(path) = &state.open_confirm else {
        return;
    };
    let id = egui::Id::unique("link_open_confirm");
    let response = egui::Modal::new(id).show(ctx, |ui| {
        ui.set_max_width(440.0);
        ui.label(egui::RichText::new(tr("link.open_confirm_title")).strong());
        ui.add(egui::Label::new(tr("link.open_confirm_body")).wrap());
        ui.add_space(4.0);
        ui.add(
            egui::Label::new(egui::RichText::new(path.display().to_string()).monospace()).wrap(),
        );
        ui.add_space(8.0);
        let mut chosen = None;
        ui.horizontal(|ui| {
            if ui.button(tr("link.open_confirm_open")).clicked() {
                chosen = Some(true);
            }
            if ui.button(tr("link.open_confirm_cancel")).clicked() {
                chosen = Some(false);
            }
        });
        chosen
    });
    let escape = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    let answer = match response.inner {
        Some(open) => Some(open),
        None if escape || response.backdrop_response.clicked() => Some(false),
        None => None,
    };
    if let Some(open) = answer {
        queue.push(crate::action::Action::ConfirmOpenWithDefaultApp { open });
    }
}

/// What a click with `button` and `mods` on a link to `target` does. `page_sizes` are the pages
/// of the document the link is in. The zoom a destination asks for is ignored (LINK-1).
pub fn follow(
    target: &LinkTarget,
    button: ClickButton,
    mods: ClickMods,
    page_sizes: &[Size],
) -> LinkAction {
    match target {
        LinkTarget::Internal(dest) => {
            let size = page_sizes
                .get(dest.page as usize)
                .copied()
                .unwrap_or_default();
            LinkAction::Navigate {
                to: resolve(dest, size),
                how: open_how(button, mods),
            }
        }
        LinkTarget::External(url) if is_openable(url) => LinkAction::OpenUrl(url.trim().to_owned()),
        LinkTarget::External(url) => LinkAction::Blocked(url.clone()),
        LinkTarget::OtherDocument {
            path,
            dest,
            fragment,
        } => {
            let is_document = path.file_name().and_then(DocKind::from_name).is_some();
            // A file on another computer, even a document, goes where local files are
            // refused with a notice (`local_open_of`); opening it as a document would touch it.
            if is_document && !refdesk_core::platform::is_remote(path) {
                LinkAction::OpenFile {
                    path: path.clone(),
                    page: dest.map(|d| d.page),
                    anchor: fragment.clone(),
                }
            } else {
                LinkAction::OpenLocal(path.clone())
            }
        }
    }
}

// ------------------------------------------------------------------------------------------------
// The mark where a jump landed (LINK-9)
// ------------------------------------------------------------------------------------------------

/// How strong the mark is `now`, for one that started at `started` (seconds): 1 at the start,
/// falling to 0 over [`ARRIVAL_SECS`]. `None` once it is over.
pub fn arrival_strength(started: f64, now: f64) -> Option<f32> {
    let t = ((now - started) / ARRIVAL_SECS).max(0.0);
    (t < 1.0).then_some((1.0 - t) as f32)
}

/// A landing place being marked. The clock starts at the first frame that asks for the strength,
/// so an action that has no clock can start it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Arrival {
    /// The place that was jumped to.
    pub loc: Location,
    started: Option<f64>,
}

impl Arrival {
    /// A mark for `loc` whose clock has not started.
    pub fn new(loc: Location) -> Arrival {
        Arrival { loc, started: None }
    }

    /// The strength at `now` (seconds); the first call starts the clock. `None` when over.
    pub fn strength(&mut self, now: f64) -> Option<f32> {
        let started = *self.started.get_or_insert(now);
        arrival_strength(started, now)
    }
}

/// The band that marks `loc`, relative to the top-left corner of the view: as wide as the page,
/// from [`ARRIVAL_ABOVE`] above the place to [`ARRIVAL_HEIGHT`] high. A place above the page
/// (the margin) is marked at the top of the page.
pub fn arrival_band(layout: &PageLayout, scroll: Point, loc: Location) -> Option<Rect> {
    if loc.page >= layout.page_count() {
        return None;
    }
    let page = layout.page_rect(loc.page);
    let top = page.y0 + loc.y.max(0.0) * layout.scale() - ARRIVAL_ABOVE - scroll.y;
    Some(Rect::new(
        page.x0 - scroll.x,
        top,
        page.x1 - scroll.x,
        top + ARRIVAL_HEIGHT,
    ))
}

// ------------------------------------------------------------------------------------------------
// Scroll at rest (LINK-3)
// ------------------------------------------------------------------------------------------------

/// Notices when the view has stood still for [`REST_SECS`], once per standstill.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrollRest {
    last: Option<Location>,
    since: f64,
    reported: bool,
}

impl ScrollRest {
    /// Records the place the view is at in a frame at `now` (seconds). True once when it has not
    /// changed for [`REST_SECS`]: the caller then updates the history entry (`History::touch`).
    pub fn note(&mut self, at: Location, now: f64) -> bool {
        if self.last != Some(at) {
            self.last = Some(at);
            self.since = now;
            self.reported = false;
            false
        } else if !self.reported && now - self.since >= REST_SECS {
            self.reported = true;
            true
        } else {
            false
        }
    }

    /// Time until [`ScrollRest::note`] reports; `None` when it already did or nothing was noted.
    pub fn remaining(&self, now: f64) -> Option<Duration> {
        if self.reported || self.last.is_none() {
            return None;
        }
        let left = REST_SECS - (now - self.since);
        Some(Duration::from_secs_f64(left.max(0.0)))
    }
}

// ------------------------------------------------------------------------------------------------
// The link state of one view
// ------------------------------------------------------------------------------------------------

/// What a view remembers about links between frames. Not saved.
#[derive(Clone, Debug, Default)]
pub struct LinkState {
    /// What the link under the pointer says, for the status bar.
    pub hover_text: Option<String>,
    /// The landing place being marked.
    pub arrival: Option<Arrival>,
    /// Scroll standstill, for the history entry.
    pub rest: ScrollRest,
    /// The wheel button went down in the view.
    pub middle_down: bool,
    /// The hover preview popup of a link (LINK-8).
    pub preview: PreviewState,
    /// The keyboard link hints (LINK-13), while they are shown.
    pub hints: LinkHints,
    /// The pinned previews (LINK-14).
    pub pinned: PinnedPreviews,
}

impl LinkState {
    /// Sets the text of the link under the pointer. True when it changed.
    pub fn set_hover_text(&mut self, text: Option<String>) -> bool {
        if self.hover_text == text {
            return false;
        }
        self.hover_text = text;
        true
    }

    /// Starts the mark of a landing place.
    pub fn mark_arrival(&mut self, loc: Location) {
        self.arrival = Some(Arrival::new(loc));
    }
}

#[cfg(test)]
mod tests;
