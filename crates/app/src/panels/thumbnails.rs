//! The "Pages" view of the sidebar: the pages of the focused document as a grid of thumbnails
//! (VIEW-13, `docs/ARCHITECTURE.md` §5.9).
//!
//! A thumbnail is not rendered for this view. It is the page's texture in the cache (§5.6): the
//! preview layer holds every page of an open document, so [`show_view`] only asks the cache for
//! the texture nearest in scale and draws it small. A page that has none yet is drawn as an
//! empty sheet and filled in when its texture arrives (the preview layer fills the cache by
//! itself, nearest to where the reader is first).
//!
//! What decides something is a plain function or a method that does not touch egui (rule R-10):
//! how many columns fit, how high a row is, which row a page is in, which cells are on screen,
//! where the list has to scroll to show a page, which pages a search found something on and how
//! many times. [`show_view`] only draws and turns clicks into actions (R-6).
//!
//! Only the cells on screen are laid out and drawn. The rows' heights are summed once into a
//! [`Grid`] (kept between frames while nothing changes), so finding the visible cells is a
//! bisection and a frame costs what its visible cells cost, whatever the page count.

use std::ops::Range;
use std::sync::Arc;

use egui::{
    Align2, Button, Checkbox, Color32, CursorIcon, Id, Pos2, Rect, RichText, ScrollArea, Sense,
    Stroke, StrokeKind, TextStyle, Ui, WidgetInfo, vec2,
};
use refdesk_core::{Location, SearchMatch, Size};

use crate::action::{Action, OpenHow};
use crate::i18n::tr;
use crate::panels::search::line_job;
use crate::state::{DocId, DocStore, Tab, TabId, TabStore, WindowId};
use crate::views::links::{ClickButton, ClickMods, open_how, page_label};
use crate::views::textures::TextureCache;

/// Width of a thumbnail in a window that was never adjusted, in logical pixels.
pub const DEFAULT_WIDTH: f32 = 120.0;
/// The narrowest and the widest thumbnail.
pub const WIDTH_RANGE: (f32, f32) = (80.0, 320.0);
/// How much one press of − or + changes the width.
pub const WIDTH_STEP: f32 = 20.0;
/// Space between cells and under a row.
pub const GAP: f32 = 6.0;
/// Space kept free at the left and right edge of the list (room for the outline of a cell).
pub const SIDE_PAD: f32 = 3.0;
/// Space between a thumbnail and its page label.
pub const CAPTION_GAP: f32 = 2.0;
/// The tallest a page is drawn, as a multiple of its width; a very long page is cut short here.
const MAX_ASPECT: f32 = 4.0;
/// The lowest a page is drawn, as a multiple of its width.
const MIN_ASPECT: f32 = 0.25;
/// The height over the width of a page that has no usable size (A4).
const FALLBACK_ASPECT: f32 = 1.414;

// ---------------------------------------------------------------------------------------------
// Pure logic: the width
// ---------------------------------------------------------------------------------------------

/// A thumbnail width kept within [`WIDTH_RANGE`]; a value that is not a number becomes the
/// default.
pub fn clamp_width(width: f32) -> f32 {
    if width.is_nan() {
        DEFAULT_WIDTH
    } else {
        width.clamp(WIDTH_RANGE.0, WIDTH_RANGE.1)
    }
}

/// The width after `steps` presses of + (negative: −), kept within the range.
pub fn stepped_width(width: f32, steps: i32) -> f32 {
    clamp_width(clamp_width(width) + steps as f32 * WIDTH_STEP)
}

// ---------------------------------------------------------------------------------------------
// Pure logic: the grid
// ---------------------------------------------------------------------------------------------

/// How the cells sit across a list `avail` wide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    /// Cells per row, at least 1.
    pub cols: usize,
    /// Width of a cell (and of the thumbnail in it).
    pub cell_w: f32,
    /// Distance from the left edge of the list to the first cell: the cells are centered.
    pub left: f32,
}

/// The columns for a list `avail` wide and thumbnails `thumb_w` wide: as many as fit, one at
/// least. A list narrower than a thumbnail gets a single narrower column.
pub fn metrics(avail: f32, thumb_w: f32) -> Metrics {
    let thumb_w = clamp_width(thumb_w);
    let inner = (avail - 2.0 * SIDE_PAD).max(1.0);
    let cols = (((inner + GAP) / (thumb_w + GAP)).floor() as usize).max(1);
    let cell_w = thumb_w.min(inner);
    let used = cols as f32 * cell_w + (cols - 1) as f32 * GAP;
    Metrics {
        cols,
        cell_w,
        left: SIDE_PAD + ((inner - used) / 2.0).max(0.0),
    }
}

/// The height of a page of `size` drawn `cell_w` wide. A page without a usable size is drawn
/// like an A4 sheet; a very narrow or very flat one is limited so that no row becomes absurd.
pub fn thumb_height(size: Size, cell_w: f32) -> f32 {
    let aspect = if size.w.is_finite() && size.h.is_finite() && size.w > 0.0 && size.h > 0.0 {
        size.h / size.w
    } else {
        FALLBACK_ASPECT
    };
    cell_w * aspect.clamp(MIN_ASPECT, MAX_ASPECT)
}

/// The rows of a grid of cells with their heights summed: the n-th cell is found by bisection.
/// A row is as high as the highest thumbnail in it plus the label and the gap.
#[derive(Clone, Debug, PartialEq)]
pub struct Grid {
    cols: usize,
    /// The height of the thumbnail of every cell.
    heights: Vec<f32>,
    /// The top of every row, and at the end the total: one more entry than there are rows.
    tops: Vec<f32>,
}

impl Grid {
    /// The grid of cells whose thumbnails are `heights` high, `cols` to a row, with labels
    /// `caption_h` high.
    pub fn build(heights: Vec<f32>, cols: usize, caption_h: f32) -> Grid {
        let cols = cols.max(1);
        let mut tops = Vec::with_capacity(heights.len().div_ceil(cols) + 1);
        let mut top = 0.0f32;
        tops.push(top);
        for row in heights.chunks(cols) {
            let tallest = row.iter().copied().fold(0.0f32, f32::max);
            top += tallest + CAPTION_GAP + caption_h + GAP;
            tops.push(top);
        }
        Grid {
            cols,
            heights,
            tops,
        }
    }

    /// The number of cells.
    pub fn len(&self) -> usize {
        self.heights.len()
    }

    /// There is no cell.
    pub fn is_empty(&self) -> bool {
        self.heights.is_empty()
    }

    /// The number of rows.
    pub fn rows(&self) -> usize {
        self.tops.len() - 1
    }

    /// The height of everything.
    pub fn total_height(&self) -> f32 {
        self.tops.last().copied().unwrap_or(0.0)
    }

    /// The row and the column of cell `n`.
    pub fn slot(&self, n: usize) -> (usize, usize) {
        (n / self.cols, n % self.cols)
    }

    /// The top of row `row`.
    pub fn row_top(&self, row: usize) -> f32 {
        self.tops
            .get(row)
            .copied()
            .unwrap_or_else(|| self.total_height())
    }

    /// The bottom of row `row`, with the gap under it.
    pub fn row_bottom(&self, row: usize) -> f32 {
        self.row_top(row + 1)
    }

    /// The height of the thumbnail of cell `n`.
    pub fn thumb_h(&self, n: usize) -> f32 {
        self.heights.get(n).copied().unwrap_or(0.0)
    }

    /// The cells of the rows that overlap the part of the list from `top` to `top + height`.
    pub fn visible(&self, top: f32, height: f32) -> Range<usize> {
        let rows = self.rows();
        if rows == 0 {
            return 0..0;
        }
        let bottom = top + height.max(0.0);
        // The last row that starts at or above `top` is the first that is seen.
        let first = self
            .tops
            .partition_point(|t| *t <= top)
            .saturating_sub(1)
            .min(rows);
        // Rows that start below the bottom are not seen.
        let end = self.tops[..rows]
            .partition_point(|t| *t < bottom)
            .max(first);
        (first * self.cols).min(self.len())..(end * self.cols).min(self.len())
    }

    /// The scroll offset that shows cell `n` ([`reveal_offset`] for its row); `None` when it is
    /// shown already or when the grid has no such cell.
    pub fn scroll_to(&self, n: usize, offset: f32, view_h: f32) -> Option<f32> {
        if n >= self.len() {
            return None;
        }
        let row = self.slot(n).0;
        reveal_offset(self.row_top(row), self.row_bottom(row), offset, view_h)
    }
}

/// The scroll offset that shows the band from `top` to `bottom` in a viewport `view_h` high that
/// is scrolled to `offset`: `None` when the whole band is visible already; else the nearest
/// offset (the band at the top edge when it has to move up or is higher than the viewport, at
/// the bottom edge when it has to move down). A viewport of unknown height (0) puts the band at
/// the top.
pub fn reveal_offset(top: f32, bottom: f32, offset: f32, view_h: f32) -> Option<f32> {
    if view_h > 0.0 && top >= offset && bottom <= offset + view_h {
        return None;
    }
    if view_h <= 0.0 || top < offset || bottom - top > view_h {
        return Some(top.max(0.0));
    }
    Some((bottom - view_h).max(0.0))
}

/// Whether the list scrolls to the current page now, and where to. It follows the reader when
/// the current page (or what is listed) changed since it last did and the pointer is not on the
/// list (the user is browsing it by hand). `None` when it stays where it is.
pub fn follow_offset(
    grid: &Grid,
    current: Option<usize>,
    offset: f32,
    view_h: f32,
    changed: bool,
    pointer_on_list: bool,
) -> Option<f32> {
    if !changed || pointer_on_list {
        return None;
    }
    grid.scroll_to(current?, offset, view_h)
}

// ---------------------------------------------------------------------------------------------
// Pure logic: which pages are listed
// ---------------------------------------------------------------------------------------------

/// Whose search the pages with results come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The search of the tab's own document (the search bar).
    InDocument,
    /// The search in all open documents.
    AllDocuments,
}

/// The pages a search found something on, with how many matches start on each, in page order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hits {
    /// The search the hits come from.
    pub source: Source,
    /// (page, matches), each page once, ascending.
    pub pages: Vec<(u32, u32)>,
}

/// The pages of `matches` with their numbers of matches (a match belongs to the page where it
/// starts), ascending. Pages from `page_count` on are dropped. Matches arrive in document order,
/// so this is one pass; a list that is not in order is sorted first.
pub fn page_counts(matches: &[SearchMatch], page_count: u32) -> Vec<(u32, u32)> {
    let mut pages: Vec<u32> = matches
        .iter()
        .map(|m| m.page)
        .filter(|p| *p < page_count)
        .collect();
    if !pages.is_sorted() {
        pages.sort_unstable();
    }
    let mut out: Vec<(u32, u32)> = Vec::new();
    for page in pages {
        match out.last_mut() {
            Some((last, n)) if *last == page => *n += 1,
            _ => out.push((page, 1)),
        }
    }
    out
}

/// The pages to keep when only pages with results are shown: those of the tab's own search when
/// it has results, else those of the search in all documents for this document. `None` when
/// neither has a result on a page of the document.
pub fn hits(
    in_document: &[SearchMatch],
    all_documents: Option<&[SearchMatch]>,
    page_count: u32,
) -> Option<Hits> {
    let own = page_counts(in_document, page_count);
    if !own.is_empty() {
        return Some(Hits {
            source: Source::InDocument,
            pages: own,
        });
    }
    let all = page_counts(all_documents?, page_count);
    (!all.is_empty()).then_some(Hits {
        source: Source::AllDocuments,
        pages: all,
    })
}

/// The cells of the list: every page of the document, or only the pages with hits.
#[derive(Clone, Copy, Debug)]
pub struct Listing<'a> {
    total: u32,
    hits: Option<&'a [(u32, u32)]>,
}

impl<'a> Listing<'a> {
    /// Every page of a document of `total` pages.
    pub fn all(total: u32) -> Listing<'a> {
        Listing { total, hits: None }
    }

    /// Only these pages (see [`Hits::pages`]).
    pub fn only(hits: &'a [(u32, u32)]) -> Listing<'a> {
        Listing {
            total: 0,
            hits: Some(hits),
        }
    }

    /// The number of cells.
    pub fn len(&self) -> usize {
        self.hits.map_or(self.total as usize, <[_]>::len)
    }

    /// There is no cell.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The page in cell `n`.
    pub fn page(&self, n: usize) -> Option<u32> {
        match self.hits {
            Some(h) => h.get(n).map(|(p, _)| *p),
            None => (n < self.total as usize).then_some(n as u32),
        }
    }

    /// The number of matches on the page in cell `n`; `None` when every page is listed.
    pub fn count(&self, n: usize) -> Option<u32> {
        self.hits?.get(n).map(|(_, c)| *c)
    }

    /// The cell of `page` and whether it is exactly that page: with only some pages listed, a
    /// page that is not among them gives the first listed page after it (else the last one).
    pub fn position(&self, page: u32) -> Option<(usize, bool)> {
        if self.is_empty() {
            return None;
        }
        match self.hits {
            None => {
                let n = (page as usize).min(self.len() - 1);
                Some((n, n == page as usize))
            }
            Some(h) => {
                let at = h.partition_point(|(p, _)| *p < page);
                let n = at.min(h.len() - 1);
                Some((n, h.get(n).is_some_and(|(p, _)| *p == page)))
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The state
// ---------------------------------------------------------------------------------------------

/// What the list followed last: it scrolls again when this changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FollowKey {
    tab: TabId,
    page: u32,
    /// Only pages with results were listed.
    filtered: bool,
}

/// What a cached grid was built for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct GridKey {
    doc: DocId,
    generation: u32,
    pages: u32,
    cols: usize,
    cell_w: u32,
    caption_h: u32,
}

/// The Pages view of one window. Not saved.
#[derive(Clone, Debug)]
pub struct ThumbState {
    /// Width of a thumbnail ([`WIDTH_RANGE`]).
    pub width: f32,
    /// Only pages with search results are listed (when a search has any).
    pub only_matches: bool,
    /// The scroll offset of the list as of the last frame.
    offset: f32,
    /// The height of the list as of the last frame.
    view_h: f32,
    followed: Option<FollowKey>,
    /// The grid of all pages, kept while nothing it depends on changes.
    grid: Option<(GridKey, Arc<Grid>)>,
}

impl Default for ThumbState {
    fn default() -> ThumbState {
        ThumbState {
            width: DEFAULT_WIDTH,
            only_matches: false,
            offset: 0.0,
            view_h: 0.0,
            followed: None,
            grid: None,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Names
// ---------------------------------------------------------------------------------------------

/// The accessible name of a cell: "Page 12", or "Page 12, 3 results" when the cell has a count.
pub fn cell_label(label: &str, count: Option<u32>) -> String {
    let page = tr("link.page").replace("{page}", label);
    match count {
        None => page,
        Some(n) => {
            let key = if n == 1 {
                "pages.item_count_one"
            } else {
                "pages.item_count"
            };
            tr(key)
                .replace("{page}", &page)
                .replace("{n}", &n.to_string())
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------------------------

/// What [`show_view`] reads besides its own state.
pub struct Env<'a> {
    /// The tabs.
    pub tabs: &'a TabStore,
    /// The open documents.
    pub docs: &'a DocStore,
    /// The texture cache the thumbnails are taken from.
    pub textures: &'a mut TextureCache,
    /// The search in all documents.
    pub global_search: &'a crate::panels::global_search::GlobalSearch,
    /// The focused tab of the window.
    pub focus_tab: Option<TabId>,
    /// The window.
    pub window: WindowId,
}

fn hint(ui: &mut Ui, text: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(text).weak());
}

/// Draws the Pages view into `ui` (the sidebar below its view switch): the controls and the
/// grid of the document of the focused tab.
pub fn show_view(ui: &mut Ui, thumbs: &mut ThumbState, env: Env<'_>, queue: &mut Vec<Action>) {
    let Env {
        tabs,
        docs,
        textures,
        global_search,
        focus_tab,
        window,
    } = env;
    let Some((tab, Tab::Pdf(pdf))) = focus_tab.and_then(|t| Some((t, tabs.get(t)?))) else {
        hint(ui, tr("pages.no_doc"));
        return;
    };
    let Some(info) = docs.get(pdf.doc).and_then(|d| d.info()) else {
        hint(ui, tr("pages.loading"));
        return;
    };
    let page_count = info.page_sizes.len() as u32;
    let found = hits(
        &pdf.ui.search.snapshot().matches,
        global_search.matches(pdf.doc),
        page_count,
    );
    let filtered = thumbs.only_matches && found.is_some();

    controls(ui, thumbs, found.as_ref());

    // What is listed and how it is laid out.
    let list_rect = ui.available_rect_before_wrap();
    let avail = (list_rect.width() - ui.spacing().scroll.allocated_width()).max(0.0);
    let m = metrics(avail, thumbs.width);
    let caption_h = ui.text_style_height(&TextStyle::Small) + 2.0;
    let listing = match (&found, filtered) {
        (Some(h), true) => Listing::only(&h.pages),
        _ => Listing::all(page_count),
    };
    let size_of = |page: u32| {
        info.page_sizes
            .get(page as usize)
            .copied()
            .unwrap_or(Size::new(0.0, 0.0))
    };
    let grid = match (filtered, thumbs.grid.as_ref()) {
        (false, Some((key, grid))) if *key == grid_key(pdf.doc, &info, m, caption_h) => {
            Arc::clone(grid)
        }
        _ => {
            let heights = (0..listing.len())
                .map(|n| thumb_height(size_of(listing.page(n).unwrap_or(0)), m.cell_w))
                .collect();
            let grid = Arc::new(Grid::build(heights, m.cols, caption_h));
            if !filtered {
                thumbs.grid = Some((grid_key(pdf.doc, &info, m, caption_h), Arc::clone(&grid)));
            }
            grid
        }
    };

    if grid.is_empty() {
        return;
    }

    // The page the view is at, and where the list has to go to show it.
    let current_page = pdf.view.anchor.page.min(page_count.saturating_sub(1));
    let position = listing.position(current_page);
    let key = FollowKey {
        tab,
        page: current_page,
        filtered,
    };
    let changed = thumbs.followed != Some(key);
    thumbs.followed = Some(key);
    let follow = follow_offset(
        &grid,
        position.map(|(n, _)| n),
        thumbs.offset,
        thumbs.view_h,
        changed,
        ui.rect_contains_pointer(list_rect),
    );

    let mut area = ScrollArea::vertical()
        .id_salt(("thumbnails", window))
        .content_margin(egui::Margin::ZERO)
        .auto_shrink([false, false]);
    if let Some(offset) = follow {
        area = area.vertical_scroll_offset(offset);
    }
    let ppp = ui.ctx().pixels_per_point();
    let output = area.show_viewport(ui, |ui, viewport| {
        let (_, whole) = ui.allocate_space(vec2(avail, grid.total_height()));
        for n in grid.visible(viewport.min.y, viewport.height()) {
            let Some(page) = listing.page(n) else {
                continue;
            };
            let (row, col) = grid.slot(n);
            let at = Pos2::new(
                whole.left() + m.left + col as f32 * (m.cell_w + GAP),
                whole.top() + grid.row_top(row),
            );
            let thumb = Rect::from_min_size(at, vec2(m.cell_w, grid.thumb_h(n)));
            let size = size_of(page);
            let scale_milli = if size.w > 0.0 && size.w.is_finite() {
                ((m.cell_w * ppp / size.w * 1000.0).round() as u32).max(1)
            } else {
                1000
            };
            let texture = textures
                .nearest(pdf.doc, page, info.generation, scale_milli)
                .map(|t| t.id());
            let label = page_label(page, &info.page_labels);
            let cell = Cell {
                id: ui.make_persistent_id(("thumbnail", page)),
                thumb,
                caption_h,
                label: &label,
                count: listing.count(n),
                current: position == Some((n, true)),
                texture,
            };
            if let Some(how) = draw_cell(ui, &cell) {
                queue.push(Action::Navigate {
                    tab,
                    to: Location::new(page, 0.0, 0.0),
                    how,
                });
            }
        }
    });
    thumbs.offset = output.state.clamped_offset().y;
    thumbs.view_h = output.inner_rect.height();
}

fn grid_key(doc: DocId, info: &refdesk_core::DocumentInfo, m: Metrics, caption_h: f32) -> GridKey {
    GridKey {
        doc,
        generation: info.generation,
        pages: info.page_sizes.len() as u32,
        cols: m.cols,
        cell_w: m.cell_w.to_bits(),
        caption_h: caption_h.to_bits(),
    }
}

/// The row of controls above the grid: smaller and larger thumbnails, and the toggle that keeps
/// only the pages with search results.
fn controls(ui: &mut Ui, thumbs: &mut ThumbState, found: Option<&Hits>) {
    ui.add_space(2.0);
    ui.horizontal_wrapped(|ui| {
        let buttons = [
            ("−", -1, thumbs.width > WIDTH_RANGE.0, "pages.smaller"),
            ("+", 1, thumbs.width < WIDTH_RANGE.1, "pages.larger"),
        ];
        for (text, steps, enabled, name) in buttons {
            let response = ui.add_enabled(
                enabled,
                Button::new(text).min_size(vec2(ui.spacing().interact_size.y, 0.0)),
            );
            response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, enabled, tr(name)));
            if response.on_hover_text(tr(name)).clicked() {
                thumbs.width = stepped_width(thumbs.width, steps);
            }
        }
        let available = found.is_some();
        let mut on = thumbs.only_matches && available;
        let tip = match found.map(|h| h.source) {
            Some(Source::InDocument) => tr("pages.only_matches_doc"),
            Some(Source::AllDocuments) => tr("pages.only_matches_all"),
            None => tr("pages.only_matches_none"),
        };
        let response = ui
            .add_enabled(available, Checkbox::new(&mut on, tr("pages.only_matches")))
            .on_hover_text(tip)
            .on_disabled_hover_text(tip);
        if response.changed() {
            thumbs.only_matches = on;
        }
    });
}

/// What [`draw_cell`] draws.
struct Cell<'a> {
    id: Id,
    /// Where the thumbnail goes; the label goes under it.
    thumb: Rect,
    caption_h: f32,
    label: &'a str,
    /// Matches on the page, when the list shows them.
    count: Option<u32>,
    /// The view is at this page.
    current: bool,
    texture: Option<egui::TextureId>,
}

/// Draws one cell and returns how the user asked to open its page, if they did (a click: here; a
/// middle click or Ctrl: a new tab; Ctrl+Shift: beside, as for a link).
fn draw_cell(ui: &mut Ui, cell: &Cell<'_>) -> Option<OpenHow> {
    let hit = Rect::from_min_size(
        cell.thumb.min,
        vec2(
            cell.thumb.width(),
            cell.thumb.height() + CAPTION_GAP + cell.caption_h,
        ),
    );
    let response = ui
        .interact(hit, cell.id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    response.widget_info(|| {
        WidgetInfo::labeled(egui::Role::Button, true, cell_label(cell.label, cell.count))
    });
    let visuals = ui.visuals().clone();
    let painter = ui.painter();
    match cell.texture {
        Some(texture) => {
            let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
            painter.image(texture, cell.thumb, uv, Color32::WHITE);
        }
        // Not rendered yet: an empty sheet of the page's shape.
        None => {
            painter.rect_filled(cell.thumb, 0.0, Color32::WHITE);
        }
    }
    let outline = if cell.current {
        Stroke::new(2.0, visuals.selection.stroke.color)
    } else if response.hovered() {
        visuals.widgets.hovered.fg_stroke
    } else {
        Stroke::new(1.0, visuals.widgets.noninteractive.bg_stroke.color)
    };
    painter.rect_stroke(cell.thumb, 0.0, outline, StrokeKind::Outside);

    if let Some(n) = cell.count {
        let font = ui.style().text_styles[&TextStyle::Small].clone();
        let galley = painter.layout_no_wrap(n.to_string(), font, visuals.selection.stroke.color);
        let pad = vec2(4.0, 1.0);
        let badge = Rect::from_min_size(
            Pos2::new(
                cell.thumb.right() - galley.size().x - 2.0 * pad.x - 2.0,
                cell.thumb.top() + 2.0,
            ),
            galley.size() + 2.0 * pad,
        );
        painter.rect_filled(badge, 3.0, visuals.selection.bg_fill);
        painter.galley(badge.min + pad, galley, visuals.selection.stroke.color);
    }

    let caption = Rect::from_min_size(
        Pos2::new(cell.thumb.left(), cell.thumb.bottom() + CAPTION_GAP),
        vec2(cell.thumb.width(), cell.caption_h),
    );
    let font = ui.style().text_styles[&TextStyle::Small].clone();
    let color = if cell.current {
        visuals.strong_text_color()
    } else {
        visuals.weak_text_color()
    };
    let galley = ui
        .painter()
        .layout_job(line_job(cell.label, font, color, caption.width()));
    let center = Align2::CENTER_TOP.align_size_within_rect(galley.size(), caption);
    ui.painter().galley(center.min, galley, color);

    let button = if response.middle_clicked() {
        ClickButton::Middle
    } else if response.clicked() {
        ClickButton::Primary
    } else {
        return None;
    };
    let mods = ui.input(|i| ClickMods {
        ctrl: i.modifiers.ctrl || i.modifiers.command,
        shift: i.modifiers.shift,
    });
    Some(open_how(button, mods))
}

#[cfg(test)]
mod tests;
