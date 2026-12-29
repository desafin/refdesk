use super::*;

#[test]
fn both_sections_share_the_height_by_the_split() {
    let l = layout(600.0, true, true, 0.25, None);
    let shared = 600.0 - 2.0 * HEADER_H - SPLITTER_H;
    assert!(l.splitter);
    assert!((l.explorer_body - shared * 0.25).abs() < 1e-3);
    assert!((l.explorer_body + l.outline_body - shared).abs() < 1e-3);
}

#[test]
fn the_view_switch_takes_its_row_and_the_sections_share_the_rest() {
    assert_eq!(below_switch(600.0), 600.0 - SWITCH_H);
    assert_eq!(below_switch(10.0), 0.0, "never negative");
    let rest = below_switch(600.0);
    let l = layout(rest, true, true, 0.25, None);
    let shared = 600.0 - SWITCH_H - 2.0 * HEADER_H - SPLITTER_H;
    assert!((l.explorer_body - shared * 0.25).abs() < 1e-3);
    assert!((l.explorer_body + l.outline_body - shared).abs() < 1e-3);
    assert_eq!(SidebarView::default(), SidebarView::Files);
}

#[test]
fn the_three_switch_buttons_share_the_row_equally_whatever_its_width() {
    for total in [0.0, 30.0, 120.0, 240.0, 600.0] {
        let w = switch_button_width(total, 3);
        assert!(w >= 0.0);
        // Three buttons and two gaps never exceed the row (they fill it when it is wide).
        assert!(3.0 * w + 2.0 * SWITCH_GAP <= total.max(2.0 * SWITCH_GAP) + 1e-3);
        if total >= 2.0 * SWITCH_GAP {
            assert!((3.0 * w + 2.0 * SWITCH_GAP - total).abs() < 1e-3);
        }
    }
    assert_eq!(switch_button_width(100.0, 0), 0.0);
    assert_eq!(switch_button_width(100.0, 1), 100.0);
}

#[test]
fn the_sidebar_switches_between_its_three_views_and_the_rest_of_the_height_is_unchanged() {
    let ctx = egui::Context::default();
    let (mut state, _, _) = two_windows();
    assert_eq!(state.windows[1].sidebar_view, SidebarView::Files);
    dispatch(&mut state, Action::ShowPages, &ctx);
    assert_eq!(state.windows[1].sidebar_view, SidebarView::Pages);
    assert!(state.windows[1].toc_open, "the sidebar opens");
    assert_eq!(state.windows[0].sidebar_view, SidebarView::Files);
    dispatch(&mut state, Action::ShowGlobalSearch, &ctx);
    assert_eq!(state.windows[1].sidebar_view, SidebarView::Search);
    dispatch(&mut state, Action::ShowPages, &ctx);
    // The commands that show the explorer or a section turn the view back to Files.
    dispatch(&mut state, Action::ShowExplorer, &ctx);
    assert_eq!(state.windows[1].sidebar_view, SidebarView::Files);
    dispatch(&mut state, Action::ShowPages, &ctx);
    let outline = Action::ToggleSidebarSection {
        window: state.windows[1].id,
        section: SidebarSection::Outline,
    };
    dispatch(&mut state, outline, &ctx);
    assert_eq!(state.windows[1].sidebar_view, SidebarView::Files);
    // Every view is drawn below the one switch row of the same height.
    for view in [SidebarView::Files, SidebarView::Search, SidebarView::Pages] {
        state.windows[1].sidebar_view = view;
        state.windows[0].sidebar_view = view;
        state.windows[0].toc_open = true;
        for _ in 0..2 {
            frame(&ctx, &mut state, Vec::new());
        }
    }
}

#[test]
fn a_folded_section_leaves_its_height_to_the_other() {
    let bodies = 600.0 - 2.0 * HEADER_H;
    assert_eq!(
        layout(600.0, false, true, 0.5, None),
        SectionLayout {
            explorer_body: 0.0,
            outline_body: bodies,
            splitter: false
        }
    );
    assert_eq!(
        layout(600.0, true, false, 0.5, None),
        SectionLayout {
            explorer_body: bodies,
            outline_body: 0.0,
            splitter: false
        }
    );
}

#[test]
fn both_folded_shows_only_the_two_headers() {
    let l = layout(600.0, false, false, 0.5, None);
    assert_eq!(
        (l.explorer_body, l.outline_body, l.splitter),
        (0.0, 0.0, false)
    );
    // A sidebar lower than two headers gives no negative heights.
    let l = layout(10.0, true, true, 0.5, None);
    assert!(l.explorer_body >= 0.0 && l.outline_body >= 0.0);
}

#[test]
fn an_explorer_without_a_tree_takes_only_what_it_needs() {
    let l = layout(600.0, true, true, 0.5, Some(28.0));
    assert_eq!(l.explorer_body, 28.0);
    assert_eq!(l.outline_body, 600.0 - 2.0 * HEADER_H - 28.0);
    assert!(!l.splitter);
    // Alone it still gets the whole height.
    assert_eq!(
        layout(600.0, true, false, 0.5, Some(28.0)).explorer_body,
        600.0 - 2.0 * HEADER_H
    );
}

#[test]
fn the_split_is_kept_within_its_range() {
    assert_eq!(clamp_split(0.0), SPLIT_RANGE.0);
    assert_eq!(clamp_split(2.0), SPLIT_RANGE.1);
    assert_eq!(clamp_split(f32::NAN), DEFAULT_SPLIT);
    assert_eq!(clamp_split(0.3), 0.3);
    let shared = 600.0 - 2.0 * HEADER_H - SPLITTER_H;
    let moved = dragged_split(0.5, shared * 0.1, 600.0);
    assert!((moved - 0.6).abs() < 1e-4);
    assert_eq!(dragged_split(0.5, 10_000.0, 600.0), SPLIT_RANGE.1);
    assert_eq!(dragged_split(0.5, -10_000.0, 600.0), SPLIT_RANGE.0);
    assert_eq!(dragged_split(0.5, 50.0, 0.0), 0.5);
    let l = layout(600.0, true, true, 5.0, None);
    assert!((l.explorer_body - shared * SPLIT_RANGE.1).abs() < 1e-3);
}

// --- actions and drawing, without a window -------------------------------------------

use crate::action::dispatch;
use crate::state::WindowState;
use crate::windows::show_window;

/// A state with a second window that shows a start page, focused.
fn two_windows() -> (AppState, TabId, TabId) {
    let mut state = AppState::new();
    let first = state.main_window().dock.tabs()[0];
    let id = state.new_window_id();
    let second = state.tabs.insert(Tab::Start);
    let mut window = WindowState::new(id);
    window.dock.add_tab(second, None);
    state.windows.push(window);
    state.focus = Some(second);
    (state, first, second)
}

fn flags(w: &WindowState) -> (bool, bool, bool) {
    (w.toc_open, w.explorer_open, w.outline_open)
}

#[test]
fn f9_shows_and_hides_the_whole_sidebar_of_the_focused_window_only() {
    let ctx = egui::Context::default();
    let (mut state, first, _) = two_windows();
    dispatch(&mut state, Action::ToggleToc, &ctx);
    assert_eq!(flags(&state.windows[1]), (true, true, true));
    assert_eq!(flags(&state.windows[0]), (false, true, true));
    // The sections keep their state while the sidebar is hidden.
    state.windows[1].outline_open = false;
    dispatch(&mut state, Action::ToggleToc, &ctx);
    assert_eq!(flags(&state.windows[1]), (false, true, false));
    dispatch(&mut state, Action::ToggleToc, &ctx);
    assert_eq!(flags(&state.windows[1]), (true, true, false));
    state.focus = Some(first);
    dispatch(&mut state, Action::ToggleToc, &ctx);
    assert_eq!(flags(&state.windows[0]), (true, true, true));
}

#[test]
fn show_explorer_opens_the_sidebar_and_the_section_and_asks_for_the_filter_box() {
    let ctx = egui::Context::default();
    let (mut state, _, _) = two_windows();
    state.windows[1].explorer_open = false;
    dispatch(&mut state, Action::ShowExplorer, &ctx);
    assert_eq!(flags(&state.windows[1]), (true, true, true));
    assert!(state.windows[1].explorer.focus_filter);
    assert!(!state.windows[0].explorer.focus_filter);
    assert!(!state.windows[0].toc_open);
    // Again while it shows: it stays shown.
    dispatch(&mut state, Action::ShowExplorer, &ctx);
    assert!(state.windows[1].toc_open && state.windows[1].explorer_open);
}

#[test]
fn sections_fold_per_window_and_a_hidden_sidebar_comes_back_with_the_section() {
    let ctx = egui::Context::default();
    let (mut state, _, _) = two_windows();
    let (main, other) = (state.windows[0].id, state.windows[1].id);
    let toggle = |window, section| Action::ToggleSidebarSection { window, section };
    // Hidden: shown with the section open.
    state.windows[1].outline_open = false;
    dispatch(&mut state, toggle(other, SidebarSection::Outline), &ctx);
    assert_eq!(flags(&state.windows[1]), (true, true, true));
    // Shown: folds and unfolds.
    dispatch(&mut state, toggle(other, SidebarSection::Explorer), &ctx);
    assert_eq!(flags(&state.windows[1]), (true, false, true));
    dispatch(&mut state, toggle(other, SidebarSection::Outline), &ctx);
    assert_eq!(flags(&state.windows[1]), (true, false, false));
    dispatch(&mut state, toggle(other, SidebarSection::Explorer), &ctx);
    assert_eq!(flags(&state.windows[1]), (true, true, false));
    // The other window is untouched; a window that is gone is ignored.
    assert_eq!(flags(&state.windows[0]), (false, true, true));
    dispatch(&mut state, toggle(main, SidebarSection::Explorer), &ctx);
    assert_eq!(flags(&state.windows[0]), (true, true, true));
    let gone = state.new_window_id();
    dispatch(&mut state, toggle(gone, SidebarSection::Explorer), &ctx);
}

fn frame(ctx: &egui::Context, state: &mut AppState, events: Vec<egui::Event>) -> Vec<Action> {
    let mut queue = Vec::new();
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1000.0, 700.0))),
        events,
        ..Default::default()
    };
    ctx.run_ui(input, |ui| show_window(ui, state, 0, &mut queue))
        .drop_without_applying_deltas();
    queue
}

fn click(ctx: &egui::Context, state: &mut AppState, pos: Pos2) -> Vec<Action> {
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let mut queue = frame(ctx, state, vec![egui::Event::PointerMoved(pos)]);
    queue.extend(frame(ctx, state, vec![button(true)]));
    queue.extend(frame(ctx, state, vec![button(false)]));
    queue
}

#[test]
fn clicking_a_header_asks_to_fold_its_section_of_this_window() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    dispatch(&mut state, Action::ToggleToc, &ctx);
    for _ in 0..2 {
        assert!(frame(&ctx, &mut state, Vec::new()).is_empty());
    }
    // The explorer header is the first line of the panel below the view switch.
    let queue = click(
        &ctx,
        &mut state,
        Pos2::new(60.0, 2.0 + SWITCH_H + HEADER_H / 2.0),
    );
    assert_eq!(
        queue,
        vec![Action::ToggleSidebarSection {
            window: state.main_window().id,
            section: SidebarSection::Explorer,
        }]
    );
    for action in queue {
        dispatch(&mut state, action, &ctx);
    }
    assert!(!state.main_window().explorer_open);
    // Folded, the outline header comes right below it.
    frame(&ctx, &mut state, Vec::new());
    let queue = click(
        &ctx,
        &mut state,
        Pos2::new(60.0, 2.0 + SWITCH_H + HEADER_H * 1.5),
    );
    assert_eq!(
        queue,
        vec![Action::ToggleSidebarSection {
            window: state.main_window().id,
            section: SidebarSection::Outline,
        }]
    );
    for action in queue {
        dispatch(&mut state, action, &ctx);
    }
    // Both folded: only the two headers; drawing goes on.
    assert_eq!(flags(state.main_window()), (true, false, false));
    for _ in 0..2 {
        assert!(frame(&ctx, &mut state, Vec::new()).is_empty());
    }
}

#[test]
fn the_open_folder_button_of_an_empty_explorer_asks_for_the_folder_chooser() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    dispatch(&mut state, Action::ToggleToc, &ctx);
    frame(&ctx, &mut state, Vec::new());
    let mut found = false;
    for y in (26..60).step_by(3) {
        let queue = click(&ctx, &mut state, Pos2::new(30.0, SWITCH_H + y as f32));
        if queue.contains(&Action::OpenFolderDialog) {
            found = true;
            break;
        }
    }
    assert!(found, "the button under the explorer header");
    dispatch(&mut state, Action::OpenFolderDialog, &ctx);
    assert!(state.folder_dialog_requested);
}
