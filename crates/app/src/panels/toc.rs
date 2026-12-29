//! The table of contents panel (TOC-1 ~ TOC-7): a tree beside the tabs of one window that shows
//! the outline of the focused document.
//!
//! Everything that decides something is a plain function or a method of [`TocState`] that does
//! not touch egui, so it is tested without a window (rule R-10): which rows are visible, which
//! section is the current one, what the filter matches, how the collapsed state is saved and
//! restored. [`show`] only draws those results and turns clicks into [`Action`]s.

use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::sync::Arc;

use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{Key, Pos2, Rect, RichText, ScrollArea, Sense, Shape, Stroke, TextEdit, TextStyle, Ui};
use refdesk_core::{Location, Outline, PageLayout, Point};

use crate::action::{Action, OpenHow};
use crate::i18n::tr;
use crate::panels::status_bar;
use crate::state::{DocStore, PdfTab, Tab, TabId, TabStore};
use crate::views::pdf_view::anchor_at;

/// The width of a panel that has not been resized.
pub const DEFAULT_TOC_WIDTH: f32 = 260.0;
/// The narrowest and the widest the panel can be dragged to.
pub const TOC_WIDTH_RANGE: (f32, f32) = (140.0, 700.0);
/// Each level of nesting moves a row this far to the right.
const INDENT: f32 = 14.0;
/// Rows nested deeper than this are not indented any further, so they stay readable.
const MAX_INDENT_DEPTH: u16 = 12;
/// The section the reader is in is judged at this fraction of the viewport height below its top,
/// so that a heading just scrolled off the top still counts as the current section.
const READING_LINE: f32 = 0.25;

// ---------------------------------------------------------------------------------------------
// Pure logic
// ---------------------------------------------------------------------------------------------

/// Whether a row has a fold triangle and which way it points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fold {
    /// No children to show: no triangle.
    Leaf,
    /// Its children are shown.
    Open,
    /// It has children that are hidden.
    Closed,
}

/// One visible line of the tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// Index into `Outline::items`.
    pub idx: u32,
    /// Nesting depth, top level 0.
    pub depth: u16,
    /// The fold triangle.
    pub fold: Fold,
    /// Byte ranges of the title the filter matched, for highlighting. Empty without a filter.
    pub matches: Vec<Range<usize>>,
}

/// The entries that start out folded: every entry that has children.
pub fn initial_collapsed(outline: &Outline) -> BTreeSet<u32> {
    (0..outline.items.len() as u32)
        .filter(|&i| outline.has_children(i))
        .collect()
}

/// The lines to show for a set of folded entries, in document order. The children of a folded
/// entry are left out.
pub fn visible_rows(outline: &Outline, collapsed: &BTreeSet<u32>) -> Vec<Row> {
    let mut rows = Vec::new();
    // While set, items deeper than this are inside a folded entry.
    let mut hidden_below: Option<u16> = None;
    for (i, item) in outline.items.iter().enumerate() {
        if let Some(depth) = hidden_below {
            if item.depth > depth {
                continue;
            }
            hidden_below = None;
        }
        let idx = i as u32;
        let fold = if !outline.has_children(idx) {
            Fold::Leaf
        } else if collapsed.contains(&idx) {
            hidden_below = Some(item.depth);
            Fold::Closed
        } else {
            Fold::Open
        };
        rows.push(Row {
            idx,
            depth: item.depth,
            fold,
            matches: Vec::new(),
        });
    }
    rows
}

/// A character compared without regard to case.
fn fold_char(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// The byte ranges of `title` that equal `needle` ignoring case, left to right without overlap.
/// `needle` is already folded with [`fold_char`]. Empty for an empty needle.
pub fn match_ranges(title: &str, needle: &[char]) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    if needle.is_empty() {
        return out;
    }
    let hay: Vec<(usize, char)> = title
        .char_indices()
        .map(|(at, c)| (at, fold_char(c)))
        .collect();
    let mut i = 0;
    while i + needle.len() <= hay.len() {
        if hay[i..i + needle.len()]
            .iter()
            .zip(needle)
            .all(|((_, h), n)| h == n)
        {
            let start = hay[i].0;
            let end = hay.get(i + needle.len()).map_or(title.len(), |(at, _)| *at);
            out.push(start..end);
            i += needle.len();
        } else {
            i += 1;
        }
    }
    out
}

/// What the filter box shows: the entries whose title contains `filter` (ignoring case) and
/// all their ancestors, with the matched parts of the titles. Folding does not apply; every
/// ancestor of a match is open. A blank filter matches nothing here; callers use
/// [`visible_rows`] then.
pub fn filtered_rows(outline: &Outline, filter: &str) -> Vec<Row> {
    let needle: Vec<char> = filter.trim().chars().map(fold_char).collect();
    let n = outline.items.len();
    let mut keep = vec![false; n];
    let mut ranges: Vec<Vec<Range<usize>>> = vec![Vec::new(); n];
    for (i, item) in outline.items.iter().enumerate() {
        let found = match_ranges(&item.title, &needle);
        if found.is_empty() {
            continue;
        }
        ranges[i] = found;
        // Keep the whole chain above. Once an ancestor is kept, everything above it is too.
        let mut cur = i;
        loop {
            if keep[cur] {
                break;
            }
            keep[cur] = true;
            match outline.items[cur].parent {
                // A parent always comes before its child; anything else is damaged data.
                Some(p) if (p as usize) < cur => cur = p as usize,
                _ => break,
            }
        }
    }
    let mut has_shown_child = vec![false; n];
    for (i, item) in outline.items.iter().enumerate() {
        if keep[i]
            && let Some(p) = item.parent
            && let Some(flag) = has_shown_child.get_mut(p as usize)
        {
            *flag = true;
        }
    }
    outline
        .items
        .iter()
        .enumerate()
        .filter(|(i, _)| keep[*i])
        .map(|(i, item)| Row {
            idx: i as u32,
            depth: item.depth,
            fold: if has_shown_child[i] {
                Fold::Open
            } else {
                Fold::Leaf
            },
            matches: std::mem::take(&mut ranges[i]),
        })
        .collect()
}

/// Unfolds every ancestor of `idx`. Returns whether anything changed.
pub fn reveal(outline: &Outline, collapsed: &mut BTreeSet<u32>, idx: u32) -> bool {
    let mut changed = false;
    for ancestor in outline.ancestors(idx) {
        changed |= collapsed.remove(&ancestor);
    }
    changed
}

/// The location the current section is judged at: the quarter-height line of the viewport, in
/// the page space of the page under it. Without a layout (nothing drawn yet) the anchor itself.
pub fn reading_location(
    anchor: Location,
    layout: Option<&PageLayout>,
    viewport_h: f32,
) -> Location {
    let Some(layout) = layout.filter(|l| anchor.page < l.page_count()) else {
        return anchor;
    };
    let top = layout.content_pos(anchor);
    anchor_at(layout, Point::new(top.x, top.y + viewport_h * READING_LINE))
}

/// The scroll offset that brings row `row` into view in a list whose rows are `stride` apart,
/// shown through a viewport `view_h` high that is scrolled to `offset`. `None` when the row is
/// fully visible already. A row that has to move is put a third of the way down the viewport.
pub fn scroll_target(row: usize, stride: f32, offset: f32, view_h: f32) -> Option<f32> {
    let top = row as f32 * stride;
    let bottom = top + stride;
    if view_h > 0.0 && top >= offset && bottom <= offset + view_h {
        return None;
    }
    Some((top - view_h / 3.0).max(0.0))
}

/// The title of each item as it appears in a saved path. A title that an earlier sibling already
/// uses gets one NUL character per earlier sibling, so equal siblings have different paths.
fn path_segments(outline: &Outline) -> Vec<String> {
    let mut seen: HashMap<(Option<u32>, &str), usize> = HashMap::new();
    outline
        .items
        .iter()
        .map(|item| {
            let count = seen.entry((item.parent, item.title.as_str())).or_insert(0);
            let segment = format!("{}{}", item.title, "\0".repeat(*count));
            *count += 1;
            segment
        })
        .collect()
}

/// The path of segments from the top level down to each item.
fn item_paths(outline: &Outline) -> Vec<Vec<String>> {
    let segments = path_segments(outline);
    let mut paths: Vec<Vec<String>> = Vec::with_capacity(segments.len());
    for (i, segment) in segments.into_iter().enumerate() {
        let mut path = match outline.items[i].parent {
            Some(p) if (p as usize) < i => paths[p as usize].clone(),
            _ => Vec::new(),
        };
        path.push(segment);
        paths.push(path);
    }
    paths
}

/// The folded entries as title paths, in document order, for saving (`DocRecord.toc_collapsed`).
/// Paths, not indices, so a changed document still finds its entries.
#[allow(dead_code)] // used by session saving (a later work package)
pub fn export_collapsed(outline: &Outline, collapsed: &BTreeSet<u32>) -> Vec<Vec<String>> {
    if collapsed.is_empty() {
        return Vec::new();
    }
    let paths = item_paths(outline);
    collapsed
        .iter()
        .filter_map(|&i| paths.get(i as usize).cloned())
        .collect()
}

/// The entries of `outline` named by saved title paths. Paths that no entry has any more (the
/// document changed) are ignored; so are entries that cannot be folded.
pub fn import_collapsed(outline: &Outline, saved: &[Vec<String>]) -> BTreeSet<u32> {
    if saved.is_empty() {
        return BTreeSet::new();
    }
    let by_path: HashMap<Vec<String>, u32> = item_paths(outline)
        .into_iter()
        .enumerate()
        .filter(|(i, _)| outline.has_children(*i as u32))
        .map(|(i, path)| (path, i as u32))
        .collect();
    saved
        .iter()
        .filter_map(|path| by_path.get(path).copied())
        .collect()
}

/// What one frame of the panel draws.
#[derive(Clone, Debug, PartialEq)]
pub struct Prepared {
    /// The lines.
    pub rows: Arc<Vec<Row>>,
    /// The section the reader is in.
    pub current: Option<u32>,
    /// Its ancestors, nearest first.
    pub ancestors: Vec<u32>,
    /// The current section is not the one of the previous frame (and no filter is active).
    pub current_changed: bool,
    /// The position of the current section in `rows`, if it is shown.
    pub current_row: Option<usize>,
    /// A filter is active: folding is ignored and the triangles do nothing.
    pub filtering: bool,
}

/// The result of [`filtered_rows`] with what it was computed for.
#[derive(Clone, Debug)]
struct FilterCache {
    filter: String,
    generation: u32,
    rows: Arc<Vec<Row>>,
}

/// The state of the panel for one view. Not saved; the folded entries can be exported as title
/// paths ([`TocState::collapsed_paths`]) for the session.
#[derive(Clone, Debug, Default)]
pub struct TocState {
    /// The text of the filter box.
    pub filter: String,
    /// The folded entries; `None` until the outline is known (then every entry with children).
    collapsed: Option<BTreeSet<u32>>,
    /// Saved folded entries waiting for the outline to be known.
    pending_paths: Option<Vec<Vec<String>>>,
    /// The document generation `collapsed` belongs to.
    generation: Option<u32>,
    /// The current section as of the last frame without a filter.
    last_current: Option<u32>,
    /// The rows of the last filter, so that frames in which nothing changed do not search again.
    filter_cache: Option<FilterCache>,
    /// The reading position of the last frame drawn.
    last_reading: Option<Location>,
    /// Scroll offset and height of the list as of the last frame, for [`scroll_target`].
    scroll_offset: f32,
    view_height: f32,
}

impl TocState {
    /// Makes the folded set match `outline`: a fresh outline starts with everything folded (or
    /// with the saved paths), a new generation of the document starts over.
    fn sync(&mut self, outline: &Outline, generation: u32) {
        if self.generation != Some(generation) {
            self.generation = Some(generation);
            self.collapsed = None;
            self.last_current = None;
        }
        if self.collapsed.is_none() {
            self.collapsed = Some(match self.pending_paths.take() {
                Some(paths) => import_collapsed(outline, &paths),
                None => initial_collapsed(outline),
            });
        }
    }

    /// Decides what to draw for `outline` when the reader is at `reading`: see [`Prepared`].
    /// A section that became current is unfolded (not while a filter is active, so clearing
    /// the filter restores the folding from before).
    pub fn prepare(&mut self, outline: &Outline, generation: u32, reading: Location) -> Prepared {
        self.sync(outline, generation);
        let current = outline.current(reading);
        let ancestors = current.map(|c| outline.ancestors(c)).unwrap_or_default();
        let filtering = !self.filter.trim().is_empty();
        let mut current_changed = false;
        if !filtering && current != self.last_current {
            self.last_current = current;
            current_changed = current.is_some();
            if let (Some(c), Some(collapsed)) = (current, self.collapsed.as_mut()) {
                reveal(outline, collapsed, c);
            }
        }
        let rows = if filtering {
            self.filtered(outline, generation)
        } else {
            Arc::new(visible_rows(
                outline,
                self.collapsed.as_ref().unwrap_or(&BTreeSet::new()),
            ))
        };
        let current_row = if current_changed {
            current.and_then(|c| rows.iter().position(|r| r.idx == c))
        } else {
            None
        };
        Prepared {
            rows,
            current,
            ancestors,
            current_changed,
            current_row,
            filtering,
        }
    }

    /// The rows for the current filter, searched again only when the filter or the outline
    /// changed.
    fn filtered(&mut self, outline: &Outline, generation: u32) -> Arc<Vec<Row>> {
        if let Some(cache) = &self.filter_cache
            && cache.filter == self.filter
            && cache.generation == generation
        {
            return Arc::clone(&cache.rows);
        }
        let rows = Arc::new(filtered_rows(outline, &self.filter));
        self.filter_cache = Some(FilterCache {
            filter: self.filter.clone(),
            generation,
            rows: Arc::clone(&rows),
        });
        rows
    }

    /// The folded entries, if the outline has been seen.
    #[cfg(test)]
    pub fn collapsed(&self) -> Option<&BTreeSet<u32>> {
        self.collapsed.as_ref()
    }

    /// Folds an open entry or opens a folded one. Entries without children are left alone.
    pub fn toggle(&mut self, outline: &Outline, idx: u32) {
        if !outline.has_children(idx) {
            return;
        }
        if let Some(collapsed) = self.collapsed.as_mut()
            && !collapsed.remove(&idx)
        {
            collapsed.insert(idx);
        }
    }

    /// Opens every entry.
    pub fn expand_all(&mut self) {
        if let Some(collapsed) = self.collapsed.as_mut() {
            collapsed.clear();
        }
    }

    /// Folds every entry that has children.
    pub fn collapse_all(&mut self, outline: &Outline) {
        self.collapsed = Some(initial_collapsed(outline));
    }

    /// The folded entries as title paths, for saving. Before the outline is seen, what was
    /// handed to [`TocState::set_collapsed_paths`] (nothing if that never happened).
    #[allow(dead_code)] // used by session saving (a later work package)
    pub fn collapsed_paths(&self, outline: &Outline) -> Vec<Vec<String>> {
        match (&self.collapsed, &self.pending_paths) {
            (Some(collapsed), _) => export_collapsed(outline, collapsed),
            (None, Some(pending)) => pending.clone(),
            (None, None) => export_collapsed(outline, &initial_collapsed(outline)),
        }
    }

    /// Restores folded entries saved with [`TocState::collapsed_paths`]. They are matched to the
    /// outline when it is first drawn; paths the document no longer has are ignored.
    #[allow(dead_code)] // used by session saving (a later work package)
    pub fn set_collapsed_paths(&mut self, paths: Vec<Vec<String>>) {
        self.pending_paths = Some(paths);
        self.collapsed = None;
    }
}

// ---------------------------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------------------------

/// What a row asked for, collected while drawing and applied afterwards.
enum RowEvent {
    Toggle(u32),
    Go(u32, OpenHow),
    CopyTitle(u32),
    CopyText(u32),
    ExpandAll,
    CollapseAll,
}

/// Draws the table of contents section of the sidebar for the focused tab `tab` of a window.
/// Anything but a PDF tab gets a hint.
pub fn show(
    ui: &mut Ui,
    tabs: &mut TabStore,
    docs: &DocStore,
    tab: Option<TabId>,
    queue: &mut Vec<Action>,
) {
    // The section header with the title is drawn by the sidebar (`panels/sidebar.rs`).
    let Some((tab_id, Tab::Pdf(pdf))) = tab.and_then(|id| tabs.get_mut(id).map(|t| (id, t))) else {
        hint(ui, tr("toc.no_document"));
        return;
    };
    let Some(doc) = docs.get(pdf.doc) else {
        hint(ui, tr("toc.no_document"));
        return;
    };
    let Some(info) = doc.info() else {
        let text =
            status_bar::status_text(&doc.status()).unwrap_or_else(|| tr("doc.loading").into());
        hint(ui, &text);
        return;
    };
    let outline = &info.outline;
    if outline.items.is_empty() {
        hint(ui, tr("toc.empty"));
        return;
    }
    show_tree(ui, tab_id, pdf, outline, info.generation, queue);
}

fn hint(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).weak());
}

/// The filter box and the tree of a PDF tab with an outline.
fn show_tree(
    ui: &mut Ui,
    tab: TabId,
    pdf: &mut PdfTab,
    outline: &Outline,
    generation: u32,
    queue: &mut Vec<Action>,
) {
    let reading = reading_location(pdf.view.anchor, pdf.ui.layout(), pdf.ui.viewport().h);
    let toc = &mut pdf.toc;
    // The panel is drawn before the view, so it sees the position of the previous frame. One
    // more frame after every change lets it catch up when the view stops moving.
    if toc.last_reading != Some(reading) {
        toc.last_reading = Some(reading);
        ui.ctx().request_repaint();
    }

    let edit = ui.add(
        TextEdit::singleline(&mut toc.filter)
            .hint_text(tr("toc.filter_hint"))
            .desired_width(f32::INFINITY),
    );
    // The text field gives up the keyboard on Esc by itself; clearing is added to that.
    if (edit.has_focus() || edit.lost_focus()) && ui.input(|i| i.key_pressed(Key::Escape)) {
        toc.filter.clear();
    }
    ui.add_space(2.0);

    let prepared = toc.prepare(outline, generation, reading);
    if prepared.rows.is_empty() {
        hint(ui, tr("toc.no_match"));
        return;
    }

    let row_h = ui.text_style_height(&TextStyle::Body) + 4.0;
    let stride = row_h + ui.spacing().item_spacing.y;
    let mut area = ScrollArea::vertical().auto_shrink([false, false]);
    // The list follows the reader only when the reader is not working in the panel.
    let in_panel = ui.rect_contains_pointer(ui.max_rect());
    if !in_panel
        && let Some(row) = prepared.current_row
        && let Some(offset) = scroll_target(row, stride, toc.scroll_offset, toc.view_height)
    {
        area = area.vertical_scroll_offset(offset);
    }

    let mut events = Vec::new();
    let output = area.show_rows(ui, row_h, prepared.rows.len(), |ui, range| {
        for row in &prepared.rows[range] {
            show_row(ui, row_h, row, outline, &prepared, &mut events);
        }
    });
    toc.scroll_offset = output.state.clamped_offset().y;
    toc.view_height = output.inner_rect.height();

    for event in events {
        match event {
            RowEvent::Toggle(idx) => toc.toggle(outline, idx),
            RowEvent::Go(idx, how) => {
                if let Some(target) = outline.items.get(idx as usize).and_then(|i| i.target) {
                    // The horizontal position of a heading is its margin; it is dropped so that
                    // a zoomed-in view does not scroll sideways.
                    queue.push(Action::Navigate {
                        tab,
                        to: Location::new(target.page, 0.0, target.y),
                        how,
                    });
                }
            }
            RowEvent::CopyTitle(idx) => {
                if let Some(item) = outline.items.get(idx as usize) {
                    ui.ctx().copy_text(item.title.clone());
                }
            }
            RowEvent::CopyText(item) => queue.push(Action::CopyOutlineItemText { tab, item }),
            RowEvent::ExpandAll => toc.expand_all(),
            RowEvent::CollapseAll => toc.collapse_all(outline),
        }
    }
}

/// Draws one row: the fold triangle, the title (one line, shortened with "…" when too long,
/// whole in a tooltip) and handles its clicks and its right-click menu.
fn show_row(
    ui: &mut Ui,
    row_h: f32,
    row: &Row,
    outline: &Outline,
    prepared: &Prepared,
    events: &mut Vec<RowEvent>,
) {
    let Some(item) = outline.items.get(row.idx as usize) else {
        return;
    };
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), row_h), Sense::hover());
    let indent = f32::from(row.depth.min(MAX_INDENT_DEPTH)) * INDENT;
    let fold_rect =
        Rect::from_min_size(rect.min + egui::vec2(indent, 0.0), egui::vec2(row_h, row_h));
    let title_rect = Rect::from_min_max(Pos2::new(fold_rect.right(), rect.top()), rect.max);

    let id = ui.make_persistent_id(("toc_row", row.idx));
    let title = ui.interact(title_rect, id.with("title"), Sense::click());
    // The row as a button with its title (and, for a branch, whether it is open) in the
    // accessibility tree, so screen checks can read and press it.
    title.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &item.title));
    if row.fold != Fold::Leaf {
        ui.ctx().accesskit_node_builder(title.id, |node| {
            node.set_expanded(row.fold == Fold::Open);
        });
    }
    let foldable = row.fold != Fold::Leaf && !prepared.filtering;
    let fold = foldable.then(|| ui.interact(fold_rect, id.with("fold"), Sense::click()));
    let hovered = title.hovered() || fold.as_ref().is_some_and(|f| f.hovered());

    let is_current = prepared.current == Some(row.idx);
    let is_ancestor = prepared.ancestors.contains(&row.idx);
    let visuals = ui.visuals().clone();
    let painter = ui.painter();
    if is_current {
        painter.rect_filled(rect, 2.0, visuals.selection.bg_fill);
    } else if is_ancestor {
        painter.rect_filled(rect, 2.0, visuals.selection.bg_fill.gamma_multiply(0.3));
    } else if hovered {
        painter.rect_filled(rect, 2.0, visuals.widgets.hovered.weak_bg_fill);
    }
    let text_color = if is_current {
        visuals.selection.stroke.color
    } else {
        visuals.text_color()
    };

    if row.fold != Fold::Leaf {
        let color = if hovered {
            visuals.strong_text_color()
        } else {
            visuals.weak_text_color()
        };
        painter.add(triangle(fold_rect, row.fold == Fold::Open, color));
    }

    let job = title_job(
        &item.title,
        &row.matches,
        ui.style().text_styles[&TextStyle::Body].clone(),
        text_color,
        visuals.warn_fg_color.gamma_multiply(0.45),
        (title_rect.width() - 4.0).max(0.0),
    );
    let galley = ui.painter().layout_job(job);
    let pos = Pos2::new(
        title_rect.left() + 2.0,
        title_rect.center().y - galley.size().y / 2.0,
    );
    let elided = galley.elided;
    ui.painter().galley(pos, galley, text_color);

    let title = if elided {
        title.on_hover_text(&item.title)
    } else {
        title
    };

    if fold.as_ref().is_some_and(|f| f.clicked()) {
        events.push(RowEvent::Toggle(row.idx));
    }
    let how = if title.middle_clicked() || (title.clicked() && ui.input(|i| i.modifiers.ctrl)) {
        Some(OpenHow::NewTab)
    } else if title.clicked() {
        Some(OpenHow::Here)
    } else {
        None
    };
    if let Some(how) = how {
        if item.target.is_some() {
            events.push(RowEvent::Go(row.idx, how));
        } else if foldable {
            // An entry that goes nowhere only folds.
            events.push(RowEvent::Toggle(row.idx));
        }
    }

    title.context_menu(|ui| {
        let has_target = item.target.is_some();
        if ui
            .add_enabled(has_target, egui::Button::new(tr("toc.open_new_tab")))
            .clicked()
        {
            events.push(RowEvent::Go(row.idx, OpenHow::NewTab));
            ui.close();
        }
        if ui
            .add_enabled(has_target, egui::Button::new(tr("toc.open_split")))
            .clicked()
        {
            events.push(RowEvent::Go(row.idx, OpenHow::SplitSide));
            ui.close();
        }
        if ui.button(tr("toc.copy_title")).clicked() {
            events.push(RowEvent::CopyTitle(row.idx));
            ui.close();
        }
        if ui
            .add_enabled(has_target, egui::Button::new(tr("toc.copy_section_text")))
            .clicked()
        {
            events.push(RowEvent::CopyText(row.idx));
            ui.close();
        }
        ui.separator();
        if ui.button(tr("toc.expand_all")).clicked() {
            events.push(RowEvent::ExpandAll);
            ui.close();
        }
        if ui.button(tr("toc.collapse_all")).clicked() {
            events.push(RowEvent::CollapseAll);
            ui.close();
        }
    });
}

/// The fold triangle inside `rect`: pointing down when open, right when folded.
pub(crate) fn triangle(rect: Rect, open: bool, color: egui::Color32) -> Shape {
    let c = rect.center();
    let r = 4.0;
    let points = if open {
        vec![
            c + egui::vec2(-r, -r * 0.5),
            c + egui::vec2(r, -r * 0.5),
            c + egui::vec2(0.0, r * 0.7),
        ]
    } else {
        vec![
            c + egui::vec2(-r * 0.5, -r),
            c + egui::vec2(r * 0.7, 0.0),
            c + egui::vec2(-r * 0.5, r),
        ]
    };
    Shape::convex_polygon(points, color, Stroke::NONE)
}

/// A one-line text with the `matches` ranges highlighted, shortened with "…" past `max_width`.
pub(crate) fn title_job(
    title: &str,
    matches: &[Range<usize>],
    font: egui::FontId,
    color: egui::Color32,
    highlight: egui::Color32,
    max_width: f32,
) -> LayoutJob {
    // Control characters would break the line. Replacing ASCII ones keeps the byte offsets.
    let text = title.replace(|c: char| c.is_ascii_control(), " ");
    let plain = TextFormat::simple(font.clone(), color);
    let marked = TextFormat {
        background: highlight,
        ..TextFormat::simple(font, color)
    };
    let mut job = LayoutJob {
        wrap: TextWrapping {
            max_width,
            max_rows: 1,
            break_anywhere: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut at = 0;
    for range in matches {
        if range.start > at {
            job.append(&text[at..range.start], 0.0, plain.clone());
        }
        job.append(&text[range.clone()], 0.0, marked.clone());
        at = range.end;
    }
    if at < text.len() {
        job.append(&text[at..], 0.0, plain);
    }
    job
}

#[cfg(test)]
mod tests;
