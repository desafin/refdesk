use super::*;
use crate::action::{dispatch, dispatch_queued};
use crate::state::WindowState;

fn open_pdf(state: &mut AppState, ctx: &Context, path: &str) -> TabId {
    dispatch(state, Action::OpenFiles(vec![OpenTarget::parse(path)]), ctx);
    state.focus.expect("focused tab")
}

fn state_with(ctx: &Context, names: &[&str]) -> (AppState, Vec<TabId>) {
    let mut state = AppState::new();
    let tabs = names
        .iter()
        .map(|n| open_pdf(&mut state, ctx, &format!(test_path!("/{}.pdf"), n)))
        .collect();
    (state, tabs)
}

fn ids(items: &[CommandItem]) -> Vec<&'static str> {
    items.iter().map(|i| i.command.id).collect()
}

fn names(items: &[QuickItem]) -> Vec<&str> {
    items.iter().map(|i| i.name.as_str()).collect()
}

fn open_palette(state: &mut AppState, mode: PaletteMode) {
    toggle(state, mode, &Context::default());
    assert!(state.palette.open.is_some());
}

fn set_query(state: &mut AppState, query: &str) {
    if let Some(open) = &mut state.palette.open {
        open.query = query.to_owned();
    }
}

// ---- matching and ranking of commands ----

#[test]
fn korean_english_and_identifier_queries_find_the_same_command() {
    let state = AppState::new();
    for (lang, query) in [
        (Lang::Ko, "분할"),
        (Lang::En, "split"),
        (Lang::Ko, "split"),
        (Lang::En, "tab.split"),
    ] {
        let found = ids(&command_items(&state, lang, query, &[]));
        assert!(found.contains(&"tab.split_right"), "{lang:?} {query}");
        assert!(found.contains(&"tab.split_down"), "{lang:?} {query}");
        assert!(!found.contains(&"app.quit"), "{lang:?} {query}");
    }
    // The identifier works in both languages.
    for lang in [Lang::Ko, Lang::En] {
        let found = ids(&command_items(&state, lang, "view.zoom", &[]));
        for id in ["view.zoom_in", "view.zoom_out", "view.zoom_reset"] {
            assert!(found.contains(&id), "{lang:?} {id}");
        }
    }
}

#[test]
fn an_empty_query_lists_every_command_in_table_order() {
    let state = AppState::new();
    let items = command_items(&state, Lang::En, "", &[]);
    let table: Vec<&str> = COMMANDS.iter().map(|c| c.id).collect();
    assert_eq!(ids(&items), table);
    let items = command_items(&state, Lang::Ko, "  ", &[]);
    assert_eq!(ids(&items), table);
}

#[test]
fn rows_carry_name_menu_and_the_matched_characters() {
    let state = AppState::new();
    let items = command_items(&state, Lang::Ko, "분할", &[]);
    let right = items
        .iter()
        .find(|i| i.command.id == "tab.split_right")
        .expect("row");
    assert_eq!(right.name, "오른쪽으로 분할");
    assert_eq!(right.menu, "탭");
    assert_eq!(right.name_positions, vec![6, 7]);
    let chars: Vec<char> = right.name.chars().collect();
    let lit: String = right.name_positions.iter().map(|i| chars[*i]).collect();
    assert_eq!(lit, "분할");
    // A match through the English name or the id highlights nothing in the Korean name.
    let items = command_items(&state, Lang::Ko, "zoom", &[]);
    assert!(items.iter().all(|i| i.name_positions.is_empty()));
    assert!(!items.is_empty());
    let items = command_items(&state, Lang::En, "zoom", &[]);
    let zoom_in = items
        .iter()
        .find(|i| i.command.id == "view.zoom_in")
        .expect("row");
    assert_eq!(zoom_in.name_positions, vec![0, 1, 2, 3]);
    assert_eq!(zoom_in.menu, "View");
}

#[test]
fn a_word_start_match_ranks_above_a_middle_match() {
    let state = AppState::new();
    let items = command_items(&state, Lang::En, "ct", &[]);
    let found = ids(&items);
    assert_eq!(found.first(), Some(&"tab.close"), "{found:?}");
}

#[test]
fn contiguous_matches_rank_above_scattered_ones_and_ties_keep_table_order() {
    let state = AppState::new();
    let items = command_items(&state, Lang::En, "zoom", &[]);
    // "Zoom In" and "Zoom Out" match identically: table order. "Actual Size" has no zoom.
    let found = ids(&items);
    let pos = |id: &str| found.iter().position(|i| *i == id);
    assert!(pos("view.zoom_in") < pos("view.zoom_out"));
    assert!(pos("view.zoom_in").is_some());
    // Scattered "ptn" is a weaker match than contiguous "pane".
    let scattered = command_items(&state, Lang::En, "fnp", &[]);
    assert!(ids(&scattered).contains(&"tab.focus_next_pane"));
}

#[test]
fn disabled_commands_are_listed_but_have_no_action() {
    let ctx = Context::default();
    let state = AppState::new();
    let items = command_items(&state, Lang::En, "close tab", &[]);
    let close = items
        .iter()
        .find(|i| i.command.id == "tab.close")
        .expect("listed");
    assert!(!close.enabled);
    assert!(close.command.run(&state).is_none());

    let (state, _) = state_with(&ctx, &["a"]);
    let items = command_items(&state, Lang::En, "close tab", &[]);
    let close = items
        .iter()
        .find(|i| i.command.id == "tab.close")
        .expect("listed");
    assert!(close.enabled);
    assert!(close.command.run(&state).is_some());
}

#[test]
fn recently_run_commands_come_first_for_an_empty_query_only() {
    let state = AppState::new();
    let recent = ["app.quit", "file.open"];
    let items = command_items(&state, Lang::En, "", &recent);
    assert_eq!(&ids(&items)[..2], &["app.quit", "file.open"]);
    // The rest keeps table order.
    let rest: Vec<&str> = ids(&items)[2..].to_vec();
    let table: Vec<&str> = COMMANDS
        .iter()
        .map(|c| c.id)
        .filter(|id| !recent.contains(id))
        .collect();
    assert_eq!(rest, table);
    // With a query the score decides.
    let items = command_items(&state, Lang::En, "open", &recent);
    assert_eq!(ids(&items).first(), Some(&"file.open"));
}

#[test]
fn the_commands_run_from_the_palette_are_remembered_latest_first() {
    let mut state = AppState::new();
    for id in ["file.open", "app.quit", "file.open"] {
        state
            .palette
            .note_command(commands::command(id).expect("command").id);
    }
    assert_eq!(state.palette.recent_commands(), &["file.open", "app.quit"]);
    for id in COMMANDS.iter().map(|c| c.id).cycle().take(30) {
        state.palette.note_command(id);
    }
    assert_eq!(state.palette.recent_commands().len(), MAX_RECENT_COMMANDS);
}

// ---- quick open ----

#[test]
fn quick_open_lists_every_open_tab_with_its_window() {
    let ctx = Context::default();
    let (mut state, tabs) = state_with(&ctx, &["a", "b", "c"]);
    // Move tab `c` into a second window.
    let second = state.new_window_id();
    state.windows.push(WindowState::new(second));
    state.windows[0].dock.remove_tab(tabs[2]);
    state.windows[1].dock.add_tab(tabs[2], None);

    let items = quick_items(&state, "", &[]);
    assert_eq!(items.len(), 3);
    for (tab, window) in [(tabs[0], 0), (tabs[1], 0), (tabs[2], 1)] {
        let item = items
            .iter()
            .find(|i| i.target == QuickTarget::Tab(tab))
            .expect("row");
        assert_eq!(item.window, Some(window));
    }
    let c = items
        .iter()
        .find(|i| i.target == QuickTarget::Tab(tabs[2]))
        .expect("row");
    assert_eq!(c.name, "c.pdf");
    assert_eq!(
        c.path,
        crate::state::normalize_path(Path::new(test_path!("/c.pdf")))
            .display()
            .to_string()
    );
}

#[test]
fn the_start_page_is_not_listed() {
    let state = AppState::new();
    assert!(quick_items(&state, "", &[]).is_empty());
}

#[test]
fn quick_open_orders_by_recent_focus_with_the_current_tab_last() {
    let ctx = Context::default();
    let (mut state, tabs) = state_with(&ctx, &["a", "b", "c"]);
    // Focus history: c (now), b, a.
    assert_eq!(
        names(&quick_items(&state, "", &[])),
        ["b.pdf", "a.pdf", "c.pdf"]
    );

    dispatch(&mut state, Action::FocusTab(tabs[0]), &ctx);
    assert_eq!(
        names(&quick_items(&state, "", &[])),
        ["c.pdf", "b.pdf", "a.pdf"]
    );

    // Ctrl+P, Enter: the top row is the tab we came from.
    dispatch(&mut state, Action::FocusTab(tabs[2]), &ctx);
    assert_eq!(names(&quick_items(&state, "", &[]))[0], "a.pdf");
}

#[test]
fn tabs_that_never_had_the_focus_follow_the_others_in_window_order() {
    let ctx = Context::default();
    let (mut state, tabs) = state_with(&ctx, &["a", "b", "c"]);
    state.palette = PaletteState::default();
    state.palette.note_focus(Some(tabs[1]));
    state.focus = Some(tabs[2]);
    // b was focused; a never was; c is current.
    assert_eq!(
        names(&quick_items(&state, "", &[])),
        ["b.pdf", "a.pdf", "c.pdf"]
    );
}

#[test]
fn recent_documents_come_after_the_open_tabs_and_skip_open_ones() {
    let ctx = Context::default();
    let (mut state, _) = state_with(&ctx, &["a", "b"]);
    let recent = vec![
        PathBuf::from(test_abs!("/docs/r1.pdf")),
        PathBuf::from(test_path!("/a.pdf")),
        PathBuf::from(test_abs!("/docs/r2.pdf")),
    ];
    let items = quick_items(&state, "", &recent);
    assert_eq!(names(&items), ["a.pdf", "b.pdf", "r1.pdf", "r2.pdf"]);
    assert_eq!(
        items[2].target,
        QuickTarget::Recent(PathBuf::from(test_abs!("/docs/r1.pdf")))
    );
    assert_eq!(items[2].window, None);
    // The source is asked with the state; it decides what is recent.
    let source = |_: &AppState| vec![PathBuf::from("/x/y.pdf")];
    let provider: RecentDocuments<'_> = &source;
    let built = build_items(&mut state, Lang::En, PaletteMode::QuickOpen, "", provider);
    assert_eq!(built.len(), 3);
}

#[test]
fn quick_open_matches_file_names_and_paths_and_prefers_names() {
    let ctx = Context::default();
    let (state, _) = state_with(&ctx, &["alpha", "beta"]);
    let recent = vec![PathBuf::from("/notes/alpha-notes/readme.pdf")];

    let items = quick_items(&state, "alpha", &recent);
    // The tab named alpha beats the document that only has alpha in its path.
    assert_eq!(names(&items), ["alpha.pdf", "readme.pdf"]);
    assert_eq!(items[0].name_positions, vec![0, 1, 2, 3, 4]);
    assert_eq!(items[1].name_positions, Vec::<usize>::new());
    assert!(!items[1].path_positions.is_empty());

    // Both live under /refdesk-test: the path finds both tabs.
    let items = quick_items(&state, "refdesk-test", &[]);
    assert_eq!(items.len(), 2);
    assert!(quick_items(&state, "zzz", &recent).is_empty());
}

// ---- selection ----

#[test]
fn the_selection_stops_at_both_ends() {
    assert_eq!(move_selection(0, 5, Step::Up), 0);
    assert_eq!(move_selection(4, 5, Step::Down), 4);
    assert_eq!(move_selection(1, 5, Step::Down), 2);
    assert_eq!(move_selection(3, 5, Step::Up), 2);
    assert_eq!(move_selection(2, 5, Step::PageDown), 4);
    assert_eq!(move_selection(2, 5, Step::PageUp), 0);
    assert_eq!(move_selection(2, 50, Step::PageDown), 2 + PAGE_ROWS);
    assert_eq!(move_selection(30, 50, Step::PageUp), 30 - PAGE_ROWS);
    assert_eq!(move_selection(2, 5, Step::Home), 0);
    assert_eq!(move_selection(2, 5, Step::End), 4);
    assert_eq!(move_selection(3, 0, Step::Down), 0);
    // A selection beyond the list counts as the last row.
    assert_eq!(move_selection(9, 5, Step::Up), 3);
}

#[test]
fn a_shorter_list_brings_the_selection_back_inside() {
    assert_eq!(clamp_selection(7, 3), 2);
    assert_eq!(clamp_selection(1, 3), 1);
    assert_eq!(clamp_selection(5, 0), 0);
}

// ---- opening, closing, choosing ----

#[test]
fn the_shortcut_opens_closes_and_switches_the_list() {
    let mut state = AppState::new();
    assert!(state.palette.open.is_none());
    toggle(&mut state, PaletteMode::Commands, &Context::default());
    assert_eq!(
        state.palette.open.as_ref().map(|o| o.mode),
        Some(PaletteMode::Commands)
    );
    // Typing something, then the other shortcut: the other list, nothing typed.
    set_query(&mut state, "abc");
    toggle(&mut state, PaletteMode::QuickOpen, &Context::default());
    let open = state.palette.open.as_ref().expect("still open");
    assert_eq!(open.mode, PaletteMode::QuickOpen);
    assert_eq!(open.query, "");
    // The same shortcut again closes.
    toggle(&mut state, PaletteMode::QuickOpen, &Context::default());
    assert!(state.palette.open.is_none());
}

#[test]
fn the_palette_opens_on_the_window_of_the_focused_tab() {
    let ctx = Context::default();
    let (mut state, tabs) = state_with(&ctx, &["a", "b"]);
    let second = state.new_window_id();
    state.windows.push(WindowState::new(second));
    state.windows[0].dock.remove_tab(tabs[1]);
    state.windows[1].dock.add_tab(tabs[1], None);
    dispatch(&mut state, Action::FocusTab(tabs[1]), &ctx);
    toggle(&mut state, PaletteMode::Commands, &Context::default());
    assert_eq!(state.palette.open.as_ref().map(|o| o.window), Some(second));
}

#[test]
fn the_show_palette_action_toggles_through_dispatch() {
    let ctx = Context::default();
    let mut state = AppState::new();
    dispatch(&mut state, Action::ShowPalette(PaletteMode::Commands), &ctx);
    assert!(state.palette.open.is_some());
    dispatch(&mut state, Action::ShowPalette(PaletteMode::Commands), &ctx);
    assert!(state.palette.open.is_none());
}

#[test]
fn a_palette_whose_window_is_gone_is_closed() {
    let ctx = Context::default();
    let mut state = AppState::new();
    toggle(&mut state, PaletteMode::Commands, &Context::default());
    let missing = state.new_window_id();
    if let Some(open) = &mut state.palette.open {
        open.window = missing;
    }
    dispatch(&mut state, Action::OpenFileDialog, &ctx);
    assert!(state.palette.open.is_none());
}

#[test]
fn running_a_command_closes_the_palette_and_queues_its_action() {
    let ctx = Context::default();
    let (mut state, tabs) = state_with(&ctx, &["a"]);
    open_palette(&mut state, PaletteMode::Commands);
    set_query(&mut state, "duplicate");
    let mut queue = Vec::new();
    assert!(choose(
        &mut state,
        &Context::default(),
        Lang::En,
        &no_recent_documents,
        0,
        &mut queue
    ));
    assert_eq!(queue, vec![Action::DuplicateTab(tabs[0])]);
    assert!(state.palette.open.is_none());
    assert_eq!(state.palette.recent_commands(), &["tab.duplicate"]);
    // The queued action is the ordinary one.
    state.actions.append(&mut queue);
    dispatch_queued(&mut state, &ctx);
    assert_eq!(state.main_window().dock.tabs().len(), 2);
}

#[test]
fn running_a_disabled_command_does_nothing_and_keeps_the_palette_open() {
    let mut state = AppState::new();
    open_palette(&mut state, PaletteMode::Commands);
    set_query(&mut state, "close tab");
    let mut queue = Vec::new();
    assert!(!choose(
        &mut state,
        &Context::default(),
        Lang::En,
        &no_recent_documents,
        0,
        &mut queue
    ));
    assert!(queue.is_empty());
    assert!(state.palette.open.is_some());
    assert!(state.palette.recent_commands().is_empty());
    // A row that does not exist is not a command either.
    assert!(!choose(
        &mut state,
        &Context::default(),
        Lang::En,
        &no_recent_documents,
        99,
        &mut queue
    ));
}

#[test]
fn choosing_the_command_that_opens_the_palette_reopens_it() {
    let ctx = Context::default();
    let mut state = AppState::new();
    open_palette(&mut state, PaletteMode::Commands);
    set_query(&mut state, "quick open");
    let mut queue = Vec::new();
    assert!(choose(
        &mut state,
        &Context::default(),
        Lang::En,
        &no_recent_documents,
        0,
        &mut queue
    ));
    assert_eq!(queue, vec![Action::ShowPalette(PaletteMode::QuickOpen)]);
    state.actions.append(&mut queue);
    dispatch_queued(&mut state, &ctx);
    assert_eq!(
        state.palette.open.as_ref().map(|o| o.mode),
        Some(PaletteMode::QuickOpen)
    );
}

#[test]
fn choosing_a_tab_of_another_window_focuses_it() {
    let ctx = Context::default();
    let (mut state, tabs) = state_with(&ctx, &["a", "b"]);
    let second = state.new_window_id();
    state.windows.push(WindowState::new(second));
    state.windows[0].dock.remove_tab(tabs[0]);
    state.windows[1].dock.add_tab(tabs[0], None);
    assert_eq!(state.focus, Some(tabs[1]));

    open_palette(&mut state, PaletteMode::QuickOpen);
    set_query(&mut state, "a.pdf");
    let mut queue = Vec::new();
    assert!(choose(
        &mut state,
        &Context::default(),
        Lang::En,
        &no_recent_documents,
        0,
        &mut queue
    ));
    assert_eq!(queue, vec![Action::FocusTab(tabs[0])]);
    state.actions.append(&mut queue);
    dispatch_queued(&mut state, &ctx);
    assert_eq!(state.focus, Some(tabs[0]));
    assert_eq!(state.windows[1].dock.focused_tab(), Some(tabs[0]));
}

#[test]
fn choosing_a_recent_document_opens_it() {
    let ctx = Context::default();
    let (mut state, _) = state_with(&ctx, &["a"]);
    let source = |_: &AppState| vec![PathBuf::from(test_abs!("/docs/old.pdf"))];
    open_palette(&mut state, PaletteMode::QuickOpen);
    let mut queue = Vec::new();
    // Row 0 is the open tab, row 1 the recent document.
    assert!(choose(
        &mut state,
        &Context::default(),
        Lang::En,
        &source,
        1,
        &mut queue
    ));
    assert_eq!(
        queue,
        vec![Action::OpenFiles(vec![OpenTarget {
            path: PathBuf::from(test_abs!("/docs/old.pdf")),
            page: None
        }])]
    );
    assert!(state.palette.open.is_none());
}

#[test]
fn the_palette_commands_are_in_the_view_menu_with_their_shortcuts() {
    let view: Vec<&str> = commands::in_menu(commands::MenuGroup::View)
        .map(|c| c.id)
        .collect();
    for (id, shortcut) in [
        (
            COMMANDS_COMMAND_ID,
            KeyboardShortcut::new(Modifiers::CTRL.plus(Modifiers::SHIFT), Key::P),
        ),
        (
            QUICK_OPEN_COMMAND_ID,
            KeyboardShortcut::new(Modifiers::CTRL, Key::P),
        ),
    ] {
        assert!(view.contains(&id), "{id}");
        let command = commands::command(id).expect("command");
        assert_eq!(command.shortcut, Some(shortcut));
        assert!(command.run(&AppState::new()).is_some(), "{id} always runs");
    }
}

// ---- frames without a window ----

const SCREEN: egui::Vec2 = egui::vec2(1000.0, 700.0);

fn input(events: Vec<egui::Event>) -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
        events,
        ..Default::default()
    }
}

fn key(key: Key, modifiers: Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers,
    }
}

/// One frame the way `RefdeskApp::ui` runs it: shortcuts first, then the window. Dispatches
/// the queue at the end, like the app does.
fn frame(ctx: &Context, state: &mut AppState, events: Vec<egui::Event>) {
    let mut queue = Vec::new();
    ctx.run_ui(input(events), |ui| {
        queue.extend(commands::handle_shortcuts(ui.ctx(), state));
        crate::windows::show_window(ui, state, 0, &mut queue);
    })
    .drop_without_applying_deltas();
    state.actions.append(&mut queue);
    dispatch_queued(state, ctx);
}

fn settle(ctx: &Context, state: &mut AppState) {
    for _ in 0..3 {
        frame(ctx, state, vec![]);
    }
}

#[test]
fn typing_and_enter_run_the_command_without_panicking() {
    let ctx = Context::default();
    let (mut state, _) = state_with(&ctx, &["a"]);
    open_palette(&mut state, PaletteMode::Commands);
    settle(&ctx, &mut state);

    frame(&ctx, &mut state, vec![egui::Event::Text("duplic".into())]);
    assert_eq!(
        state.palette.open.as_ref().map(|o| o.query.as_str()),
        Some("duplic")
    );
    assert_eq!(state.main_window().dock.tabs().len(), 1);

    frame(&ctx, &mut state, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(state.palette.open.is_none());
    assert_eq!(state.main_window().dock.tabs().len(), 2, "the command ran");
    settle(&ctx, &mut state);
}

#[test]
fn arrow_keys_move_the_selection_and_escape_closes() {
    let ctx = Context::default();
    let (mut state, tabs) = state_with(&ctx, &["a"]);
    open_palette(&mut state, PaletteMode::Commands);
    settle(&ctx, &mut state);
    let selected = |s: &AppState| s.palette.open.as_ref().map(|o| o.selected);
    assert_eq!(selected(&state), Some(0));
    frame(&ctx, &mut state, vec![key(Key::ArrowDown, Modifiers::NONE)]);
    frame(&ctx, &mut state, vec![key(Key::ArrowDown, Modifiers::NONE)]);
    assert_eq!(selected(&state), Some(2));
    frame(&ctx, &mut state, vec![key(Key::ArrowUp, Modifiers::NONE)]);
    assert_eq!(selected(&state), Some(1));
    frame(&ctx, &mut state, vec![key(Key::End, Modifiers::NONE)]);
    assert_eq!(selected(&state), Some(COMMANDS.len() - 1));
    frame(&ctx, &mut state, vec![key(Key::ArrowDown, Modifiers::NONE)]);
    assert_eq!(selected(&state), Some(COMMANDS.len() - 1), "no wrap");
    frame(&ctx, &mut state, vec![key(Key::Home, Modifiers::NONE)]);
    assert_eq!(selected(&state), Some(0));

    frame(&ctx, &mut state, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(state.palette.open.is_none());
    assert_eq!(state.focus, Some(tabs[0]));
}

#[test]
fn other_shortcuts_do_nothing_while_the_palette_is_open() {
    let ctx = Context::default();
    let (mut state, _) = state_with(&ctx, &["a"]);
    let ctrl_w = key(Key::W, Modifiers::CTRL);
    // Without the palette Ctrl+W closes the tab.
    let mut probe = Vec::new();
    ctx.run_ui(input(vec![ctrl_w.clone()]), |ui| {
        probe.extend(commands::handle_shortcuts(ui.ctx(), &state));
    })
    .drop_without_applying_deltas();
    assert!(matches!(probe.as_slice(), [Action::CloseTab(_)]));

    open_palette(&mut state, PaletteMode::Commands);
    settle(&ctx, &mut state);
    frame(&ctx, &mut state, vec![ctrl_w.clone()]);
    let mut probe = Vec::new();
    ctx.run_ui(input(vec![ctrl_w]), |ui| {
        probe.extend(commands::handle_shortcuts(ui.ctx(), &state));
    })
    .drop_without_applying_deltas();
    assert!(probe.is_empty());
    assert_eq!(
        state.main_window().dock.tabs().len(),
        1,
        "the tab is still open"
    );
    assert!(state.palette.open.is_some());
}

#[test]
fn shortcuts_are_blocked_from_the_very_first_frame_of_the_palette() {
    let ctx = Context::default();
    let (mut state, _) = state_with(&ctx, &["a"]);
    open_palette(&mut state, PaletteMode::Commands);
    // No frame has run, so the text field has not taken the focus yet.
    assert!(!ctx.text_edit_focused());
    let mut probe = Vec::new();
    ctx.run_ui(input(vec![key(Key::W, Modifiers::CTRL)]), |ui| {
        probe.extend(commands::handle_shortcuts(ui.ctx(), &state));
    })
    .drop_without_applying_deltas();
    assert!(probe.is_empty());
}

#[test]
fn the_shortcuts_close_and_switch_while_the_palette_is_open() {
    let ctx = Context::default();
    let (mut state, _) = state_with(&ctx, &["a"]);
    let ctrl_shift_p = key(Key::P, Modifiers::CTRL.plus(Modifiers::SHIFT));
    let ctrl_p = key(Key::P, Modifiers::CTRL);

    // Closed: Ctrl+Shift+P opens the command palette.
    frame(&ctx, &mut state, vec![ctrl_shift_p.clone()]);
    assert_eq!(
        state.palette.open.as_ref().map(|o| o.mode),
        Some(PaletteMode::Commands)
    );
    settle(&ctx, &mut state);
    // Ctrl+P switches to quick open.
    frame(&ctx, &mut state, vec![ctrl_p.clone()]);
    assert_eq!(
        state.palette.open.as_ref().map(|o| o.mode),
        Some(PaletteMode::QuickOpen)
    );
    settle(&ctx, &mut state);
    // Ctrl+Shift+P switches back, Ctrl+Shift+P again closes.
    frame(&ctx, &mut state, vec![ctrl_shift_p.clone()]);
    assert_eq!(
        state.palette.open.as_ref().map(|o| o.mode),
        Some(PaletteMode::Commands)
    );
    frame(&ctx, &mut state, vec![ctrl_shift_p]);
    assert!(state.palette.open.is_none());
    // Ctrl+P opens quick open and, pressed again, closes it.
    frame(&ctx, &mut state, vec![ctrl_p.clone()]);
    assert_eq!(
        state.palette.open.as_ref().map(|o| o.mode),
        Some(PaletteMode::QuickOpen)
    );
    frame(&ctx, &mut state, vec![ctrl_p]);
    assert!(state.palette.open.is_none());
}

#[test]
fn quick_open_with_enter_switches_between_two_tabs() {
    let ctx = Context::default();
    let (mut state, tabs) = state_with(&ctx, &["a", "b"]);
    assert_eq!(state.focus, Some(tabs[1]));
    for expected in [tabs[0], tabs[1], tabs[0]] {
        frame(&ctx, &mut state, vec![key(Key::P, Modifiers::CTRL)]);
        settle(&ctx, &mut state);
        frame(&ctx, &mut state, vec![key(Key::Enter, Modifiers::NONE)]);
        assert!(state.palette.open.is_none());
        assert_eq!(state.focus, Some(expected));
    }
}

#[test]
fn a_click_outside_closes_the_palette() {
    let ctx = Context::default();
    let (mut state, _) = state_with(&ctx, &["a"]);
    open_palette(&mut state, PaletteMode::Commands);
    settle(&ctx, &mut state);
    // The bottom-left corner is far from the palette at the top centre.
    let at = egui::pos2(10.0, SCREEN.y - 10.0);
    let click = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    frame(&ctx, &mut state, vec![egui::Event::PointerMoved(at)]);
    frame(&ctx, &mut state, vec![click(true)]);
    assert!(state.palette.open.is_some(), "closes on release");
    frame(&ctx, &mut state, vec![click(false)]);
    assert!(state.palette.open.is_none());
}

#[test]
fn both_lists_draw_without_panicking_for_odd_input() {
    let ctx = Context::default();
    let (mut state, _) = state_with(&ctx, &["a", "b"]);
    for mode in [PaletteMode::Commands, PaletteMode::QuickOpen] {
        state.palette.open = None;
        open_palette(&mut state, mode);
        settle(&ctx, &mut state);
        for text in ["분할", "zzzz-no-match", "", "  ", "a.pdf"] {
            set_query(&mut state, text);
            frame(&ctx, &mut state, vec![]);
            frame(&ctx, &mut state, vec![key(Key::ArrowDown, Modifiers::NONE)]);
            frame(&ctx, &mut state, vec![key(Key::PageDown, Modifiers::NONE)]);
        }
    }
}

// ---- the files of the workspace (WS-6) ----

/// An index of the workspace test_abs!("/ws") with these files (folders are made from the paths), in
/// the order given, which must list a folder's files together.
fn folder_index(files: &[String]) -> Arc<WorkspaceIndex> {
    use refdesk_core::WorkspaceEntry;
    let mut entries: Vec<WorkspaceEntry> = Vec::new();
    for file in files {
        let rel = PathBuf::from(file);
        let mut parent = None;
        let mut so_far = PathBuf::new();
        let components: Vec<_> = rel.components().collect();
        for (depth, part) in components.iter().enumerate() {
            so_far.push(part);
            let is_file = depth + 1 == components.len();
            let known = entries.iter().position(|e| e.rel_path == so_far);
            let at = match known {
                Some(at) => at,
                None => {
                    entries.push(WorkspaceEntry {
                        name: part.as_os_str().to_string_lossy().into_owned(),
                        rel_path: so_far.clone(),
                        kind: if is_file {
                            EntryKind::Pdf
                        } else {
                            EntryKind::Dir
                        },
                        parent,
                        depth: depth as u16,
                    });
                    entries.len() - 1
                }
            };
            parent = Some(at as u32);
        }
    }
    Arc::new(WorkspaceIndex::new(
        PathBuf::from(test_abs!("/ws")),
        entries,
        false,
    ))
}

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

fn quick(
    state: &mut AppState,
    index: &Arc<WorkspaceIndex>,
    query: &str,
    recent: &[PathBuf],
) -> Vec<QuickItem> {
    sync_folder(&mut state.palette, Some(index), query);
    quick_items(state, query, recent)
}

#[test]
fn quick_open_lists_tabs_then_folder_files_then_recent_documents_without_repeats() {
    let ctx = Context::default();
    let mut state = AppState::new();
    open_pdf(&mut state, &ctx, test_abs!("/ws/specs/a.pdf"));
    let index = folder_index(&strings(&["specs/a.pdf", "specs/b.pdf", "c.pdf"]));
    let recent = vec![
        PathBuf::from(test_abs!("/ws/c.pdf")),
        PathBuf::from(test_abs!("/docs/r.pdf")),
        PathBuf::from(test_abs!("/ws/specs/a.pdf")),
    ];
    let items = quick(&mut state, &index, "", &recent);
    assert_eq!(names(&items), ["a.pdf", "b.pdf", "c.pdf", "r.pdf"]);
    assert!(matches!(items[0].target, QuickTarget::Tab(_)));
    assert_eq!(
        items[1].target,
        QuickTarget::Folder(PathBuf::from(test_abs!("/ws/specs/b.pdf")))
    );
    assert_eq!(
        items[1].path,
        Path::new("specs").join("b.pdf").display().to_string(),
        "the path relative to the folder, with the system's separator"
    );
    assert_eq!(
        items[2].target,
        QuickTarget::Folder(PathBuf::from(test_abs!("/ws/c.pdf")))
    );
    assert_eq!(
        items[3].target,
        QuickTarget::Recent(PathBuf::from(test_abs!("/docs/r.pdf")))
    );
    // With a query the parts keep their order.
    let items = quick(&mut state, &index, "pdf", &recent);
    let kinds: Vec<&str> = items
        .iter()
        .map(|i| match i.target {
            QuickTarget::Tab(_) => "tab",
            QuickTarget::Folder(_) => "folder",
            QuickTarget::FolderMore(_) => "more",
            QuickTarget::Recent(_) => "recent",
        })
        .collect();
    assert_eq!(kinds, ["tab", "folder", "folder", "recent"]);
    // Without a workspace there is no folder part, and nothing of the folder is held.
    sync_folder(&mut state.palette, None, "");
    assert_eq!(
        names(&quick_items(&state, "", &recent)),
        ["a.pdf", "c.pdf", "r.pdf"]
    );
}

#[test]
fn an_empty_query_lists_the_first_fifty_files_and_a_line_for_the_rest() {
    let ctx = Context::default();
    let mut state = AppState::new();
    let files: Vec<String> = (0..120).map(|n| format!("doc{n:03}.pdf")).collect();
    let index = folder_index(&files);
    open_pdf(&mut state, &ctx, test_abs!("/ws/doc000.pdf"));
    let items = quick(&mut state, &index, "", &[]);
    let folder: Vec<&QuickItem> = items
        .iter()
        .filter(|i| matches!(i.target, QuickTarget::Folder(_)))
        .collect();
    assert_eq!(folder.len(), FOLDER_FIRST_FILES);
    assert_eq!(folder[0].name, "doc001.pdf", "the open one is left out");
    let last = items.last().expect("rows");
    assert_eq!(
        last.target,
        QuickTarget::FolderMore(120 - 1 - FOLDER_FIRST_FILES)
    );
    assert!(last.name.contains("69"), "{}", last.name);
    // The line does nothing when chosen.
    open_palette(&mut state, PaletteMode::QuickOpen);
    let mut queue = Vec::new();
    let source = |_: &AppState| Vec::new();
    assert!(!choose(
        &mut state,
        &ctx,
        Lang::En,
        &source,
        items.len() - 1,
        &mut queue
    ));
    assert!(queue.is_empty());
    assert!(state.palette.open.is_some());
}

#[test]
fn a_query_lists_the_best_matches_first_and_at_most_two_hundred() {
    let mut state = AppState::new();
    let mut files: Vec<String> = (0..300).map(|n| format!("misc/file{n:03}.pdf")).collect();
    files.push("target/notes.pdf".into());
    files.push("zeta-target.pdf".into());
    let index = folder_index(&files);
    let items = quick(&mut state, &index, "target", &[]);
    assert_eq!(
        names(&items),
        ["zeta-target.pdf", "notes.pdf"],
        "a name match first"
    );
    let items = quick(&mut state, &index, "file", &[]);
    assert_eq!(items.len(), FOLDER_MATCHES);
    assert!(items.windows(2).all(|w| w[0].score >= w[1].score));
    assert!(
        !items
            .iter()
            .any(|i| matches!(i.target, QuickTarget::FolderMore(_)))
    );
    assert!(quick(&mut state, &index, "zzz", &[]).is_empty());
}

#[test]
fn a_growing_query_matches_the_same_as_a_fresh_one() {
    let files: Vec<String> = (0..500)
        .map(|n| format!("area{}/Spec {n} Rev{}.pdf", n % 7, n % 3))
        .collect();
    let index = folder_index(&files);
    let mut typed = AppState::new();
    for query in ["s", "sp", "spe", "spec 1", "spec 1 r"] {
        sync_folder(&mut typed.palette, Some(&index), query);
    }
    let mut fresh = AppState::new();
    let a = quick_items(&typed, "spec 1 r", &[]);
    let b = quick(&mut fresh, &index, "spec 1 r", &[]);
    assert!(!a.is_empty());
    assert_eq!(names(&a), names(&b));
    // Going back to a shorter query matches again from all files.
    sync_folder(&mut typed.palette, Some(&index), "s");
    assert_eq!(quick_items(&typed, "s", &[]).len(), FOLDER_MATCHES);
}

#[test]
fn the_folder_is_matched_again_only_when_the_query_or_the_index_changes() {
    let index = folder_index(&strings(&["a.pdf", "b.pdf"]));
    let mut state = AppState::new();
    sync_folder(&mut state.palette, Some(&index), "a");
    let hits = |state: &AppState| {
        Arc::clone(&state.palette.folder.search.as_ref().expect("searched").hits)
    };
    let first = hits(&state);
    sync_folder(&mut state.palette, Some(&index), "a");
    sync_folder(&mut state.palette, Some(&index), " A ");
    assert!(Arc::ptr_eq(&first, &hits(&state)), "the same key");
    sync_folder(&mut state.palette, Some(&index), "b");
    assert!(!Arc::ptr_eq(&first, &hits(&state)));
    let other = folder_index(&strings(&["a.pdf"]));
    sync_folder(&mut state.palette, Some(&other), "b");
    assert!(hits(&state).is_empty(), "a new index is read again");
}

#[test]
fn choosing_a_file_of_the_folder_opens_an_ordinary_tab() {
    let dir = std::env::temp_dir().join(format!("refdesk-wp72-palette-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("sub")).expect("folders");
    std::fs::write(dir.join("sub/pick.pdf"), b"").expect("file");
    let dir = crate::state::normalize_path(&dir);
    let ctx = Context::default();
    let repaints = crate::views::test_support::watch_repaints(&ctx);
    let mut state = AppState::new();
    dispatch(&mut state, Action::OpenFolder(dir.clone()), &ctx);
    repaints.wait_until("the scan", || {
        ctx.run_ui(egui::RawInput::default(), |_| {})
            .drop_without_applying_deltas();
        workspace_index(&state).is_some_and(|i| i.file_count() == 1)
    });
    open_palette(&mut state, PaletteMode::QuickOpen);
    set_query(&mut state, "pick");
    let source = |_: &AppState| Vec::new();
    let mut queue = Vec::new();
    assert!(choose(&mut state, &ctx, Lang::En, &source, 0, &mut queue));
    let path = dir.join("sub/pick.pdf");
    assert_eq!(
        queue,
        vec![Action::OpenFiles(vec![OpenTarget {
            path: path.clone(),
            page: None
        }])]
    );
    state.actions.append(&mut queue);
    dispatch_queued(&mut state, &ctx);
    let (_, pdf) = state.focused_pdf().expect("opened");
    assert!(!pdf.preview);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fifty_thousand_files_are_matched_quickly_per_typed_character() {
    use std::time::{Duration, Instant};
    let files: Vec<String> = (0..50)
        .flat_map(|t| {
            (0..10).flat_map(move |s| {
                (0..100)
                    .map(move |f| format!("area{t}/part{s}/Specification {t}-{s}-{f} Revision.pdf"))
            })
        })
        .collect();
    let index = {
        // Built directly: the generic builder above looks folders up linearly.
        use refdesk_core::WorkspaceEntry;
        let mut entries = Vec::new();
        for t in 0..50u32 {
            let top = entries.len() as u32;
            entries.push(WorkspaceEntry {
                name: format!("area{t}"),
                rel_path: PathBuf::from(format!("area{t}")),
                kind: EntryKind::Dir,
                parent: None,
                depth: 0,
            });
            for s in 0..10u32 {
                let sub = entries.len() as u32;
                entries.push(WorkspaceEntry {
                    name: format!("part{s}"),
                    rel_path: PathBuf::from(format!("area{t}/part{s}")),
                    kind: EntryKind::Dir,
                    parent: Some(top),
                    depth: 1,
                });
                for f in 0..100u32 {
                    let name = format!("Specification {t}-{s}-{f} Revision.pdf");
                    entries.push(WorkspaceEntry {
                        rel_path: PathBuf::from(format!("area{t}/part{s}/{name}")),
                        name,
                        kind: EntryKind::Pdf,
                        parent: Some(sub),
                        depth: 2,
                    });
                }
            }
        }
        Arc::new(WorkspaceIndex::new(
            PathBuf::from(test_abs!("/ws")),
            entries,
            false,
        ))
    };
    assert_eq!(index.file_count(), files.len());
    let mut state = AppState::new();
    let t = Instant::now();
    sync_folder(&mut state.palette, Some(&index), "");
    let prepare = t.elapsed();
    let mut timings = Vec::new();
    for query in ["s", "sp", "spe", "spec 4", "spec 42", "spec 42-"] {
        let t = Instant::now();
        sync_folder(&mut state.palette, Some(&index), query);
        let items = quick_items(&state, query, &[]);
        timings.push((query, t.elapsed(), items.len()));
    }
    let t = Instant::now();
    let again = quick_items(&state, "spec 42-", &[]);
    let frame = t.elapsed();
    eprintln!(
        "WP-72 quick open timing for {} files: preparing the files {prepare:?}; per typed \
             query (match + list): {timings:?}; a frame with the same query {frame:?}",
        files.len()
    );
    assert!(!again.is_empty());
    // Generous (debug build): nothing per frame, nothing quadratic.
    assert!(prepare < Duration::from_secs(3));
    for (query, took, _) in &timings {
        assert!(*took < Duration::from_secs(3), "{query}: {took:?}");
    }
    assert!(frame < Duration::from_millis(100), "{frame:?}");
}
