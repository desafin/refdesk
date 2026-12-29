//! The sidebar (WS-7): the left panel of a window, with the explorer section above and the table
//! of contents section below (`docs/ARCHITECTURE.md` §5.9).
//!
//! Each section has a header (fold triangle, name, small buttons on the right); a click on the
//! header folds the section. While both are open the boundary between them can be dragged
//! (`WindowState::sidebar_split`); a folded section leaves its height to the other. How the
//! height is shared is the pure function [`layout`]. The sidebar's state is per window.
//!
//! A thin row at the top switches between three views (WP-55, WP-73): "Files" (the two
//! sections), "Search" (the search in all open documents, `panels/global_search.rs`) and
//! "Pages" (thumbnails of the focused document, `panels/thumbnails.rs`).

use std::path::PathBuf;

use egui::{Align, CursorIcon, Layout, Pos2, Rect, RichText, Sense, TextStyle, Ui, UiBuilder};

use crate::action::Action;
use crate::i18n::tr;
use crate::panels::explorer::{self, WorkspaceView};
use crate::panels::global_search;
use crate::panels::marks;
use crate::panels::thumbnails;
use crate::panels::toc::{self, title_job, triangle};
use crate::state::{AppState, DocStore, Tab, TabId, TabStore};

/// Share of the height the explorer takes in a window that was never adjusted.
pub const DEFAULT_SPLIT: f32 = 0.5;
/// The smallest and largest share the boundary can be dragged to (as in `SessionWindow`).
pub const SPLIT_RANGE: (f32, f32) = (0.1, 0.9);
/// Height of a section header.
pub const HEADER_H: f32 = 22.0;
/// Height of the draggable boundary between the two open sections.
pub const SPLITTER_H: f32 = 6.0;
/// Height of the row that switches between the views (WP-55).
pub const SWITCH_H: f32 = 24.0;

/// What the sidebar of a window shows (WP-55).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SidebarView {
    /// The explorer and the table of contents.
    #[default]
    Files,
    /// The search in all open documents.
    Search,
    /// Thumbnails of the pages of the focused document (WP-73).
    Pages,
    /// Bookmarks, marks and highlights (WP-74).
    Marks,
}

/// Space between the buttons of the view switch.
pub const SWITCH_GAP: f32 = 2.0;

/// The width of each of `n` buttons that share a row `total` wide with [`SWITCH_GAP`] between
/// them: the same for all, so a narrow sidebar shortens the buttons instead of pushing the last
/// one out.
pub fn switch_button_width(total: f32, n: usize) -> f32 {
    if n == 0 {
        return 0.0;
    }
    ((total - SWITCH_GAP * (n - 1) as f32) / n as f32).max(0.0)
}

/// The height left for the view below the switch row in a sidebar of height `total`.
pub fn below_switch(total: f32) -> f32 {
    (total - SWITCH_H).max(0.0)
}

/// One section of the sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarSection {
    /// The file explorer, above.
    Explorer,
    /// The table of contents, below.
    Outline,
}

/// How the sidebar's height is shared, from the top: explorer header, explorer body, the
/// boundary, outline header, outline body. A folded section has a body of 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SectionLayout {
    /// Height of the explorer's body.
    pub explorer_body: f32,
    /// Height of the table of contents' body.
    pub outline_body: f32,
    /// Whether the boundary between the bodies is shown (both open, the explorer shows a tree).
    pub splitter: bool,
}

/// A share kept within [`SPLIT_RANGE`]; a value that is not a number becomes the default.
pub fn clamp_split(split: f32) -> f32 {
    if split.is_nan() {
        DEFAULT_SPLIT
    } else {
        split.clamp(SPLIT_RANGE.0, SPLIT_RANGE.1)
    }
}

/// Shares `total` (the sidebar's height) between the sections. `compact` is the height the
/// explorer's body needs when it has no tree to show (see `explorer::compact_body_height`):
/// then it takes only that and the table of contents the rest.
pub fn layout(
    total: f32,
    explorer_open: bool,
    outline_open: bool,
    split: f32,
    compact: Option<f32>,
) -> SectionLayout {
    let bodies = (total - 2.0 * HEADER_H).max(0.0);
    match (explorer_open, outline_open) {
        (true, true) => match compact {
            Some(h) => {
                let explorer_body = h.min(bodies);
                SectionLayout {
                    explorer_body,
                    outline_body: bodies - explorer_body,
                    splitter: false,
                }
            }
            None => {
                let shared = (bodies - SPLITTER_H).max(0.0);
                let explorer_body = shared * clamp_split(split);
                SectionLayout {
                    explorer_body,
                    outline_body: shared - explorer_body,
                    splitter: true,
                }
            }
        },
        (true, false) => SectionLayout {
            explorer_body: bodies,
            outline_body: 0.0,
            splitter: false,
        },
        (false, true) => SectionLayout {
            explorer_body: 0.0,
            outline_body: bodies,
            splitter: false,
        },
        (false, false) => SectionLayout {
            explorer_body: 0.0,
            outline_body: 0.0,
            splitter: false,
        },
    }
}

/// The share after dragging the boundary by `dy` points in a sidebar of height `total`.
pub fn dragged_split(split: f32, dy: f32, total: f32) -> f32 {
    let shared = total - 2.0 * HEADER_H - SPLITTER_H;
    if shared <= 1.0 {
        return clamp_split(split);
    }
    clamp_split(clamp_split(split) + dy / shared)
}

/// The document a window's focused tab shows (the side in use of a comparison), normalized like
/// the paths of the workspace index.
fn current_document(tabs: &TabStore, docs: &DocStore, tab: Option<TabId>) -> Option<PathBuf> {
    let doc = match tabs.get(tab?)? {
        Tab::Pdf(pdf) => pdf.doc,
        Tab::Diff(diff) => diff.side(diff.active).doc,
        Tab::Start | Tab::Help(_) => return None,
    };
    // Document paths are normalized when they are opened; this only copies.
    docs.get(doc).map(|d| d.path().to_path_buf())
}

/// Draws the sidebar of window `window_index` into `ui` (the inside of the left panel). The
/// table of contents shows `focus_tab`, the window's focused tab.
pub fn show(
    ui: &mut Ui,
    state: &mut AppState,
    window_index: usize,
    focus_tab: Option<TabId>,
    queue: &mut Vec<Action>,
) {
    let AppState {
        windows,
        tabs,
        docs,
        workspace,
        global_search,
        search_history,
        textures,
        marks: marks_app,
        ..
    } = state;
    let Some(window) = windows.get_mut(window_index) else {
        return;
    };
    let window_id = window.id;

    // The view switch, and below it the search view or the two sections.
    let whole = ui.available_rect_before_wrap();
    let found = (global_search.searched() && global_search.has_query())
        .then(|| global_search.totals().matches)
        .filter(|n| *n > 0);
    let switch = Rect::from_min_size(whole.min, egui::vec2(whole.width(), SWITCH_H));
    view_switch(ui, switch, &mut window.sidebar_view, found);
    let full = Rect::from_min_max(
        Pos2::new(whole.left(), whole.bottom() - below_switch(whole.height())),
        whole.max,
    );
    if window.sidebar_view == SidebarView::Search {
        let any_docs = tabs.iter().any(|(_, t)| matches!(t, Tab::Pdf(_)));
        let mut body = body_ui(ui, full, "search_body");
        global_search::show_view(
            &mut body,
            global_search,
            docs,
            any_docs,
            window_id,
            search_history,
            queue,
        );
        ui.allocate_rect(whole, Sense::hover());
        return;
    }
    if window.sidebar_view == SidebarView::Pages {
        let mut body = body_ui(ui, full, "pages_body");
        let env = thumbnails::Env {
            tabs,
            docs,
            textures,
            global_search,
            focus_tab,
            window: window_id,
        };
        thumbnails::show_view(&mut body, &mut window.thumbnails, env, queue);
        ui.allocate_rect(whole, Sense::hover());
        return;
    }
    if window.sidebar_view == SidebarView::Marks {
        let mut body = body_ui(ui, full, "marks_body");
        let env = marks::Env {
            marks: marks_app,
            tabs,
            docs,
            focus_tab,
            window: window_id,
        };
        marks::show_view(&mut body, &mut window.marks, env, queue);
        ui.allocate_rect(whole, Sense::hover());
        return;
    }

    let view = workspace.as_ref().map(WorkspaceView::of);
    let current = current_document(tabs, docs, focus_tab);
    let shares = layout(
        full.height(),
        window.explorer_open,
        window.outline_open,
        window.sidebar_split,
        explorer::compact_body_height(view.as_ref()),
    );
    let mut y = full.top();
    let band = |y: f32, h: f32| {
        Rect::from_min_size(Pos2::new(full.left(), y), egui::vec2(full.width(), h))
    };

    // Explorer.
    let (title, tooltip) = explorer::header_title(view.as_ref());
    let explorer_open = window.explorer_open;
    let clicked = header(
        ui,
        band(y, HEADER_H),
        "explorer",
        &title,
        tooltip.as_deref(),
        explorer_open,
        |ui| explorer::header_buttons(ui, view.as_ref(), &mut window.explorer, queue),
    );
    // A project's header renames the project (WP-91).
    if view.as_ref().is_some_and(|v| v.project.is_some()) {
        clicked.context_menu(|ui| {
            if ui.button(tr("cmd.file.rename_project")).clicked() {
                queue.push(Action::Project(
                    crate::panels::project::ProjectAction::RenameProjectDialog,
                ));
                ui.close();
            }
        });
    }
    if clicked.clicked() {
        queue.push(Action::ToggleSidebarSection {
            window: window_id,
            section: SidebarSection::Explorer,
        });
    }
    y += HEADER_H;
    if explorer_open {
        let rect = band(y, shares.explorer_body);
        let mut body = body_ui(ui, rect, "explorer_body");
        explorer::show_body(
            &mut body,
            view.as_ref(),
            &mut window.explorer,
            current.as_deref(),
            window_id,
            queue,
        );
        y += shares.explorer_body;
    }
    if shares.splitter {
        let rect = band(y, SPLITTER_H);
        let response = ui
            .interact(
                rect,
                ui.make_persistent_id("sidebar_splitter"),
                Sense::drag(),
            )
            .on_hover_and_drag_cursor(CursorIcon::ResizeVertical);
        let stroke = if response.hovered() || response.dragged() {
            ui.visuals().widgets.hovered.fg_stroke
        } else {
            ui.visuals().widgets.noninteractive.bg_stroke
        };
        ui.painter().hline(rect.x_range(), rect.center().y, stroke);
        if response.dragged() {
            window.sidebar_split =
                dragged_split(window.sidebar_split, response.drag_delta().y, full.height());
        }
        y += SPLITTER_H;
    }

    // Table of contents.
    let outline_open = window.outline_open;
    let clicked = header(
        ui,
        band(y, HEADER_H),
        "outline",
        tr("toc.title"),
        None,
        outline_open,
        |ui| outline_buttons(ui, tabs, docs, focus_tab),
    );
    if clicked.clicked() {
        queue.push(Action::ToggleSidebarSection {
            window: window_id,
            section: SidebarSection::Outline,
        });
    }
    y += HEADER_H;
    if outline_open {
        let mut body = body_ui(ui, band(y, shares.outline_body), "outline_body");
        toc::show(&mut body, tabs, docs, focus_tab, queue);
    }
    ui.allocate_rect(whole, Sense::hover());
}

/// Draws the row that switches the sidebar between its views into `rect`. `found` is the number
/// of results of the search in all documents, shown beside "Search".
fn view_switch(ui: &mut Ui, rect: Rect, view: &mut SidebarView, found: Option<usize>) {
    let mut row = ui.new_child(
        UiBuilder::new()
            .id_salt("sidebar_view_switch")
            .max_rect(rect.shrink2(egui::vec2(4.0, 1.0)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    let search = match found {
        Some(n) => tr("sidebar.search_count").replace("{n}", &n.to_string()),
        None => tr("sidebar.search").to_owned(),
    };
    let entries = [
        (
            SidebarView::Files,
            tr("sidebar.files").to_owned(),
            "sidebar.files_hint",
        ),
        (SidebarView::Search, search, "sidebar.search_hint"),
        (
            SidebarView::Pages,
            tr("sidebar.pages").to_owned(),
            "sidebar.pages_hint",
        ),
        (
            SidebarView::Marks,
            tr("sidebar.marks").to_owned(),
            "sidebar.marks_hint",
        ),
    ];
    // Buttons of equal width that fill the row; a label that does not fit is cut short.
    row.spacing_mut().item_spacing.x = SWITCH_GAP;
    let size = egui::vec2(
        switch_button_width(row.available_width(), entries.len()),
        row.available_height(),
    );
    for (which, label, hint) in entries {
        if row
            .add_sized(
                size,
                egui::Button::selectable(*view == which, label).truncate(),
            )
            .on_hover_text(tr(hint))
            .clicked()
        {
            *view = which;
        }
    }
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        ui.visuals().widgets.noninteractive.bg_stroke,
    );
}

/// A child `Ui` that draws exactly into `rect`, clipped to it.
fn body_ui(ui: &mut Ui, rect: Rect, salt: &str) -> Ui {
    let mut body = ui.new_child(
        UiBuilder::new()
            .id_salt(("sidebar", salt))
            .max_rect(rect.shrink2(egui::vec2(0.0, 2.0)))
            .layout(Layout::top_down(Align::Min)),
    );
    body.set_clip_rect(rect.intersect(ui.clip_rect()));
    body
}

/// Draws a section header into `rect` and returns its response (folding the section on a click
/// is the caller's job). `buttons` draws the small buttons, right to left from the right edge;
/// they take their clicks before the header does.
fn header(
    ui: &mut Ui,
    rect: Rect,
    salt: &str,
    title: &str,
    tooltip: Option<&str>,
    open: bool,
    buttons: impl FnOnce(&mut Ui),
) -> egui::Response {
    let response = ui.interact(
        rect,
        ui.make_persistent_id(("sidebar_header", salt)),
        Sense::click(),
    );
    let visuals = ui.visuals().clone();
    let fill = if response.hovered() {
        visuals.widgets.hovered.weak_bg_fill
    } else {
        visuals.faint_bg_color
    };
    ui.painter().rect_filled(rect, 0.0, fill);
    let fold_rect = Rect::from_min_size(rect.min, egui::vec2(HEADER_H, HEADER_H));
    ui.painter()
        .add(triangle(fold_rect, open, visuals.strong_text_color()));

    let mut row = ui.new_child(
        UiBuilder::new()
            .id_salt(("sidebar_header_buttons", salt))
            .max_rect(rect.shrink2(egui::vec2(4.0, 0.0)))
            .layout(Layout::right_to_left(Align::Center)),
    );
    buttons(&mut row);
    let buttons_left = row.min_rect().left().min(rect.right());

    let job = title_job(
        title,
        &[],
        ui.style().text_styles[&TextStyle::Button].clone(),
        visuals.strong_text_color(),
        visuals.strong_text_color(),
        (buttons_left - fold_rect.right() - 6.0).max(0.0),
    );
    let galley = ui.painter().layout_job(job);
    let pos = Pos2::new(fold_rect.right(), rect.center().y - galley.size().y / 2.0);
    ui.painter()
        .galley(pos, galley, visuals.strong_text_color());

    match tooltip {
        Some(text) => response.on_hover_text(text),
        None => response,
    }
}

/// The buttons of the table of contents header: fold every entry of the focused document.
fn outline_buttons(ui: &mut Ui, tabs: &mut TabStore, docs: &DocStore, focus_tab: Option<TabId>) {
    let Some(Tab::Pdf(pdf)) = focus_tab.and_then(|t| tabs.get_mut(t)) else {
        return;
    };
    let Some(info) = docs.get(pdf.doc).and_then(|d| d.info()) else {
        return;
    };
    if info.outline.items.is_empty() {
        return;
    }
    let clicked = ui
        .add(egui::Button::new(RichText::new("⊟").small()).frame(false))
        .on_hover_text(tr("toc.collapse_all"))
        .clicked();
    if clicked {
        pdf.toc.collapse_all(&info.outline);
    }
}

#[cfg(test)]
mod tests;
