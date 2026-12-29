//! Preloading every page at a low scale (VIEW-10, `docs/ARCHITECTURE.md` §5.6).
//!
//! When a document becomes ready, all its pages are rendered in the background at one low
//! "preview" scale and kept as textures for as long as the document is open, so wherever the
//! user scrolls there is something to draw at once. Sharp renders at the view's scale replace
//! them on screen as they arrive.
//!
//! Every frame (`logic()`), for every ready document, the pages still missing a preview are
//! requested at [`Priority::Background`], at most [`PRELOAD_BATCH`] of them, nearest to the page
//! the user looks at first. The engine drops pending requests that are not renewed, so the same
//! batch is requested again each frame until it is done. A page whose render failed counts as
//! done: the engine never retries it, so waiting for it would never end.
//!
//! The decisions (preview scale, which pages to request, progress) are plain functions tested
//! without egui (rule R-10); [`step`] connects them to the documents and the texture cache.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use refdesk_core::{DocStatus, PageColors, Priority, RenderKey, Size};

use crate::state::{AppState, DocId, Tab, TabStore};

const GIB: usize = 1024 * 1024 * 1024;

/// Bytes all documents' previews may take together. A candidate for a setting.
pub const PREVIEW_TOTAL_BUDGET: usize = 3 * GIB;
/// Bytes one document's previews may take at most. A candidate for a setting.
pub const PREVIEW_DOC_BUDGET: usize = GIB;
/// Narrowest preview of the widest page, in pixels: enough to recognize a page's layout.
pub const PREVIEW_MIN_WIDTH: f32 = 240.0;
/// Widest preview of the widest page, in pixels: nearly readable.
pub const PREVIEW_MAX_WIDTH: f32 = 900.0;
/// Most preview renders requested per document per frame.
pub const PRELOAD_BATCH: usize = 48;
/// While a preload is unfinished a frame is run at least this often, so that progress (and
/// failed renders, which do not wake the app) is noticed even when no result arrives.
pub const PRELOAD_POLL: Duration = Duration::from_millis(100);

/// The preview byte budget of one document when `open_docs` documents are open:
/// `min(1 GB, 3 GB / open_docs)`.
pub fn doc_budget(open_docs: usize) -> usize {
    PREVIEW_DOC_BUDGET.min(PREVIEW_TOTAL_BUDGET / open_docs.max(1))
}

/// Pages with a usable size (positive and finite).
fn usable(page_sizes: &[Size]) -> impl Iterator<Item = &Size> {
    page_sizes
        .iter()
        .filter(|s| s.w.is_finite() && s.h.is_finite() && s.w > 0.0 && s.h > 0.0)
}

/// The preview width of the widest page, in pixels, for a byte budget:
/// `clamp(sqrt(budget / (pages × 4 × mean height/width)), 240, 900)`. `None` without pages.
pub fn preview_width(page_sizes: &[Size], budget: usize) -> Option<f32> {
    let (count, aspect_sum) = usable(page_sizes).fold((0usize, 0.0f64), |(n, sum), s| {
        (n + 1, sum + f64::from(s.h) / f64::from(s.w))
    });
    if count == 0 {
        return None;
    }
    let aspect = aspect_sum / count as f64;
    let width = (budget as f64 / (count as f64 * 4.0 * aspect)).sqrt();
    Some((width as f32).clamp(PREVIEW_MIN_WIDTH, PREVIEW_MAX_WIDTH))
}

/// The preview rendering scale of a document, times 1000: [`preview_width`] over the width of
/// the widest page, lowered so no page's long side exceeds `max_texture_side`. `None` for a
/// document without pages.
pub fn preview_scale_milli(
    page_sizes: &[Size],
    open_docs: usize,
    max_texture_side: usize,
) -> Option<u32> {
    let width = preview_width(page_sizes, doc_budget(open_docs))?;
    let widest = usable(page_sizes).map(|s| s.w).fold(0.0f32, f32::max);
    let longest = usable(page_sizes)
        .map(|s| s.w.max(s.h))
        .fold(0.0f32, f32::max);
    let mut scale = width / widest;
    let limit = max_texture_side as f32 / longest;
    if scale > limit {
        scale = limit;
    }
    // Round down so no side grows past the limit.
    Some(((scale * 1000.0).floor() as u32).max(1))
}

/// How far a document's preload is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    /// Pages with a preview (or whose preview cannot be rendered).
    pub done: u32,
    /// Pages in the document.
    pub total: u32,
}

impl Progress {
    /// Every page is done.
    pub fn is_complete(&self) -> bool {
        self.done >= self.total
    }
}

/// Counts the done pages.
pub fn progress(page_count: u32, is_done: impl Fn(u32) -> bool) -> Progress {
    Progress {
        done: (0..page_count).filter(|p| is_done(*p)).count() as u32,
        total: page_count,
    }
}

/// The next pages to request: those not done, nearest to `interest` first (on a tie the later
/// page), at most `max`.
pub fn next_requests(
    page_count: u32,
    interest: u32,
    max: usize,
    is_done: impl Fn(u32) -> bool,
) -> Vec<u32> {
    let mut out = Vec::new();
    if page_count == 0 || max == 0 {
        return out;
    }
    let interest = interest.min(page_count - 1);
    let consider = |p: u32, out: &mut Vec<u32>| {
        if !is_done(p) {
            out.push(p);
        }
        out.len() >= max
    };
    if consider(interest, &mut out) {
        return out;
    }
    for d in 1..page_count {
        let after = interest.checked_add(d).filter(|p| *p < page_count);
        let before = interest.checked_sub(d);
        if after.is_none() && before.is_none() {
            break;
        }
        for p in after.into_iter().chain(before) {
            if consider(p, &mut out) {
                return out;
            }
        }
    }
    out
}

/// The preload plan of one document for this frame: the pages to request and the progress.
/// `None` unless the document is ready (nothing can be rendered before).
pub fn plan_doc(
    status: &DocStatus,
    page_count: Option<u32>,
    interest: u32,
    is_done: impl Fn(u32) -> bool,
) -> Option<(Vec<u32>, Progress)> {
    if *status != DocStatus::Ready {
        return None;
    }
    let count = page_count?;
    let requests = next_requests(count, interest, PRELOAD_BATCH, &is_done);
    Some((requests, progress(count, is_done)))
}

/// The page the preload of a document starts from: the current page of its focused view, else
/// of its first view, else page 0. `views` lists `(focused, current page)` per view.
pub fn interest_page(views: impl IntoIterator<Item = (bool, u32)>) -> u32 {
    let mut first = None;
    for (focused, page) in views {
        if focused {
            return page;
        }
        first.get_or_insert(page);
    }
    first.unwrap_or(0)
}

/// The views of `doc` as `(focused, current page)`, in tab order.
fn views_of(tabs: &TabStore, focus: Option<crate::state::TabId>, doc: DocId) -> Vec<(bool, u32)> {
    let mut views: Vec<_> = tabs
        .iter()
        .filter_map(|(id, tab)| match tab {
            Tab::Pdf(p) if p.doc == doc => Some((
                id,
                focus == Some(id),
                p.ui.current_page.unwrap_or(p.view.anchor.page),
            )),
            _ => None,
        })
        .collect();
    views.sort_by_key(|(id, _, _)| *id);
    views.into_iter().map(|(_, f, p)| (f, p)).collect()
}

/// The preload of one document.
#[derive(Clone, Debug, Default)]
struct DocPreload {
    generation: u32,
    scale_milli: u32,
    /// The page colours the previews are made in; a change starts the preload over (VIEW-7).
    colors: PageColors,
    /// Pages whose preview render failed.
    failed: HashSet<u32>,
    /// The pages requested last frame.
    requested: Vec<u32>,
    progress: Progress,
}

/// The preload state of all documents. Lives in `AppState`.
#[derive(Clone, Debug, Default)]
pub struct Preloader {
    docs: HashMap<DocId, DocPreload>,
}

impl Preloader {
    /// The progress of `doc`'s preload while it is unfinished; `None` once it is finished (or
    /// before it started).
    pub fn progress(&self, doc: DocId) -> Option<Progress> {
        self.docs
            .get(&doc)
            .map(|d| d.progress)
            .filter(|p| !p.is_complete())
    }

    /// The preview scale chosen for `doc`, once its preload started.
    #[cfg(test)]
    pub fn scale_milli(&self, doc: DocId) -> Option<u32> {
        self.docs.get(&doc).map(|d| d.scale_milli)
    }
}

/// Runs the preload for one frame: picks each ready document's preview scale, requests the next
/// batch of missing previews and updates the progress. Called from `logic()` after
/// `textures::collect_rendered`.
pub fn step(ctx: &egui::Context, state: &mut AppState) {
    let AppState {
        docs,
        tabs,
        focus,
        textures,
        preload,
        ..
    } = state;
    let max_side = ctx.input(|i| i.max_texture_side);
    let ready: Vec<_> = docs
        .iter()
        .filter(|(_, d)| d.status() == DocStatus::Ready)
        .filter_map(|(id, d)| d.info().map(|info| (id, d, info)))
        .collect();
    preload
        .docs
        .retain(|id, _| ready.iter().any(|(r, _, _)| r == id));
    let mut busy = false;
    for (id, doc, info) in &ready {
        let (id, generation) = (*id, info.generation);
        let entry = preload.docs.entry(id).or_default();
        let Some(scale_milli) = preview_scale_milli(&info.page_sizes, ready.len(), max_side) else {
            *entry = DocPreload::default();
            continue;
        };
        let colors = textures.page_colors();
        if entry.generation != generation
            || entry.scale_milli != scale_milli
            || entry.colors != colors
        {
            *entry = DocPreload {
                generation,
                scale_milli,
                colors,
                ..DocPreload::default()
            };
        }
        textures.set_preview_scale(id, generation, scale_milli);
        let key = |page| RenderKey {
            page,
            scale_milli,
            generation,
        };
        for page in std::mem::take(&mut entry.requested) {
            if !textures.has_preview(id, key(page)) && doc.render_failed(key(page)) {
                entry.failed.insert(page);
            }
        }
        let pending: HashSet<u32> = textures
            .pending_keys(id)
            .filter(|k| k.scale_milli == scale_milli && k.generation == generation)
            .map(|k| k.page)
            .collect();
        let failed = &entry.failed;
        let is_done = |p: u32| {
            textures.has_preview(id, key(p)) || pending.contains(&p) || failed.contains(&p)
        };
        let interest = interest_page(views_of(tabs, *focus, id));
        let count = info.page_sizes.len() as u32;
        let Some((requests, progress)) =
            plan_doc(&DocStatus::Ready, Some(count), interest, is_done)
        else {
            continue;
        };
        // Within one priority the engine serves the most recent request first: the nearest
        // page is requested last.
        for page in requests.iter().rev() {
            doc.request_render(key(*page), Priority::Background);
        }
        entry.requested = requests;
        entry.progress = progress;
        busy |= !progress.is_complete();
    }
    if busy {
        ctx.request_repaint_after(PRELOAD_POLL);
    }
}

#[cfg(test)]
mod tests;

/// The preload driven frame by frame without a window, on real documents.
#[cfg(test)]
mod preload_tests;

/// The preload starts over in new page colours (VIEW-7), on a real document without a window.
#[cfg(test)]
mod page_colors_tests;
