//! Moving tabs between windows: detaching into a new window, moving to another window, merging
//! every window into the main one, and closing a window (`docs/ARCHITECTURE.md` §5.4).
//!
//! These functions are the structural half of the window actions; only `dispatch` calls them
//! (rule R-6). A moved tab keeps its [`crate::state::TabId`] and its view state: only its place
//! in the window layouts changes.
//!
//! Rules every move follows:
//! - A window that only shows the start page drops it when a tab arrives (as when a document
//!   opens).
//! - A window left without tabs closes; the main window shows the start page instead.

use crate::state::{AppState, ClosedTab, DocId, Tab, TabId, WindowId};

/// Opens a new window that shows the start page, and focuses that page.
pub fn new_window(state: &mut AppState) -> WindowId {
    let id = state.add_window();
    let start = state.tabs.insert(Tab::Start);
    if let Some(w) = state.window_index(id) {
        state.windows[w].dock.add_tab(start, None);
    }
    state.focus = Some(start);
    id
}

/// Moves a PDF or comparison tab into a new window of its own and focuses it. Returns the new
/// window, or `None` (and changes nothing) when the tab is not such a tab in some window.
pub fn detach_tab(state: &mut AppState, tab: TabId) -> Option<WindowId> {
    if !movable(state, tab) {
        return None;
    }
    let from = state.windows[state.window_of(tab)?].id;
    let to = state.add_window();
    move_between(state, tab, from, to);
    Some(to)
}

/// Moves a PDF or comparison tab into the focused pane of window `to` and focuses it. Returns
/// false (and changes nothing) when there is no such window, the tab is not such a tab in some
/// window, or it already is in `to`.
pub fn move_tab(state: &mut AppState, tab: TabId, to: WindowId) -> bool {
    if !movable(state, tab) || state.window_index(to).is_none() {
        return false;
    }
    let Some(from) = state.window_of(tab).map(|w| state.windows[w].id) else {
        return false;
    };
    if from == to {
        return false;
    }
    move_between(state, tab, from, to);
    true
}

/// Moves the tabs of every other window into the focused pane of the main window (windows in
/// list order, tabs in layout order) and closes those windows. Start pages are dropped, not
/// moved. The focused tab stays focused.
pub fn merge_all(state: &mut AppState) {
    let main = state.main_window().id;
    let before = state.focus;
    let others: Vec<WindowId> = state.windows.iter().skip(1).map(|w| w.id).collect();
    for id in others {
        let Some(w) = state.window_index(id) else {
            continue;
        };
        for tab in state.windows[w].dock.tabs() {
            state.windows[w].dock.remove_tab(tab);
            if movable(state, tab) {
                put_tab(state, tab, 0, None);
            } else {
                state.tabs.remove(tab);
            }
        }
        state.remove_window(id);
    }
    let main_dock = &mut state.windows[0].dock;
    match before.filter(|t| main_dock.contains(*t)) {
        Some(tab) => {
            main_dock.activate(tab);
        }
        None => state.focus = main_dock.focused_tab(),
    }
    debug_assert_eq!(state.windows.len(), 1);
    debug_assert_eq!(state.windows[0].id, main);
}

/// Closes a window other than the main one with all its tabs. The PDF tabs are remembered for
/// reopening; a document no other tab (PDF or comparison) shows is dropped. Returns false (and changes nothing) for
/// the main window and for an unknown id.
pub fn close_window(state: &mut AppState, id: WindowId) -> bool {
    if id == state.main_window().id {
        return false;
    }
    let Some(w) = state.window_index(id) else {
        return false;
    };
    let mut docs: Vec<DocId> = Vec::new();
    for tab in state.windows[w].dock.tabs() {
        match state.tabs.remove(tab) {
            Some(Tab::Pdf(pdf)) => {
                if let Some(doc) = state.docs.get(pdf.doc) {
                    let path = doc.path().to_path_buf();
                    state.remember_closed(ClosedTab {
                        path,
                        view: pdf.view,
                    });
                }
                docs.push(pdf.doc);
            }
            Some(Tab::Diff(diff)) => docs.extend(diff.docs()),
            Some(Tab::Start | Tab::Help(_)) | None => {}
        }
    }
    state.remove_window(id);
    for doc in docs {
        if !state.tabs.doc_in_use(doc) {
            state.docs.remove(doc);
        }
    }
    if state.focus.is_none_or(|t| state.window_of(t).is_none()) {
        state.focus = state.main_window().dock.focused_tab();
    }
    true
}

/// Tabs that move between windows: PDF and comparison tabs (start pages are dropped instead).
fn movable(state: &AppState, tab: TabId) -> bool {
    matches!(state.tabs.get(tab), Some(Tab::Pdf(_) | Tab::Diff(_)))
}

/// Puts `tab` into window `w`: right after `near` when given and in that window, else into the
/// focused pane. A window that only shows start pages drops them first. Does not touch the
/// focus.
pub fn put_tab(state: &mut AppState, tab: TabId, w: usize, near: Option<TabId>) {
    let Some(window) = state.windows.get(w) else {
        return;
    };
    let present = window.dock.tabs();
    if present
        .iter()
        .all(|t| matches!(state.tabs.get(*t), Some(Tab::Start)))
    {
        for t in present {
            state.windows[w].dock.remove_tab(t);
            state.tabs.remove(t);
        }
    }
    state.windows[w].dock.add_tab(tab, near);
}

/// Moves `tab` from window `from` to window `to`, focuses it there and settles `from`.
fn move_between(state: &mut AppState, tab: TabId, from: WindowId, to: WindowId) {
    let (Some(f), Some(t)) = (state.window_index(from), state.window_index(to)) else {
        return;
    };
    state.windows[f].dock.remove_tab(tab);
    put_tab(state, tab, t, None);
    state.focus = Some(tab);
    settle(state, from);
}

/// After a tab left window `id`: an empty main window shows the start page, any other empty
/// window closes.
fn settle(state: &mut AppState, id: WindowId) {
    let Some(w) = state.window_index(id) else {
        return;
    };
    if !state.windows[w].dock.is_empty() {
        return;
    }
    if w == 0 {
        let start = state.tabs.insert(Tab::Start);
        state.windows[0].dock.add_tab(start, None);
    } else {
        state.remove_window(id);
    }
}

#[cfg(test)]
mod tests;
