use super::*;
use crate::action::{OpenTarget, dispatch};
use crate::i18n::{Lang, lookup};
use crate::state::Tab;
use std::collections::HashSet;

#[test]
fn command_ids_are_unique() {
    let mut seen = HashSet::new();
    for c in COMMANDS {
        assert!(seen.insert(c.id), "duplicate command id {}", c.id);
    }
}

#[test]
fn shortcuts_are_unique() {
    let mut seen = HashSet::new();
    for c in COMMANDS {
        for s in c.all_shortcuts() {
            assert!(seen.insert(s), "duplicate shortcut {s:?} on {}", c.id);
        }
    }
}

#[test]
fn every_name_key_exists_in_both_languages() {
    for c in COMMANDS {
        for lang in [Lang::Ko, Lang::En] {
            assert!(
                lookup(lang, c.name_key).is_some(),
                "{} has no {lang:?} text for {}",
                c.id,
                c.name_key
            );
        }
    }
    for g in MenuGroup::ALL {
        for lang in [Lang::Ko, Lang::En] {
            assert!(lookup(lang, g.name_key()).is_some());
        }
    }
}

#[test]
fn the_go_menu_lists_back_forward_and_go_to_page_with_their_shortcuts() {
    let go: Vec<&str> = in_menu(MenuGroup::Go).map(|c| c.id).collect();
    assert_eq!(
        go,
        vec![
            "nav.back",
            "nav.forward",
            "nav.link_hints",
            "nav.link_hints_new_tab",
            "view.goto_page"
        ]
    );
    let shortcut = |id| command(id).and_then(|c| c.shortcut);
    assert_eq!(
        shortcut("nav.back"),
        Some(KeyboardShortcut::new(Modifiers::ALT, Key::ArrowLeft))
    );
    assert_eq!(
        shortcut("nav.forward"),
        Some(KeyboardShortcut::new(Modifiers::ALT, Key::ArrowRight))
    );
    assert!(MenuGroup::ALL.contains(&MenuGroup::Go));
    assert!(!in_menu(MenuGroup::View).any(|c| c.id == "view.goto_page"));
}

#[test]
fn back_and_forward_are_possible_only_where_the_history_goes() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    let back = command("nav.back").expect("command");
    let forward = command("nav.forward").expect("command");
    // The start page: no history.
    assert!(!(back.enabled)(&state) && !(forward.enabled)(&state));
    dispatch(
        &mut state,
        Action::OpenFiles(vec![OpenTarget::parse(test_path!("/a.pdf"))]),
        &ctx,
    );
    let tab = state.focus.expect("focus");
    assert!(!(back.enabled)(&state) && !(forward.enabled)(&state));
    dispatch(
        &mut state,
        Action::Navigate {
            tab,
            to: refdesk_core::Location::new(3, 0.0, 10.0),
            how: crate::action::OpenHow::Here,
        },
        &ctx,
    );
    assert_eq!(back.run(&state), Some(Action::Back(tab)));
    assert!(forward.run(&state).is_none());
    dispatch(&mut state, Action::Back(tab), &ctx);
    assert!(back.run(&state).is_none());
    assert_eq!(forward.run(&state), Some(Action::Forward(tab)));
}

#[test]
fn pane_commands_are_in_the_tab_menu_with_their_shortcuts() {
    let tab_menu: Vec<&str> = in_menu(MenuGroup::Tab).map(|c| c.id).collect();
    for (id, shortcut) in [
        (
            "tab.split_right",
            KeyboardShortcut::new(CTRL, Key::Backslash),
        ),
        (
            "tab.split_down",
            KeyboardShortcut::new(CTRL_SHIFT, Key::Backslash),
        ),
        (
            "tab.focus_next_pane",
            KeyboardShortcut::new(Modifiers::NONE, Key::F6),
        ),
        (
            "tab.reopen_closed",
            KeyboardShortcut::new(CTRL_SHIFT, Key::T),
        ),
    ] {
        assert!(tab_menu.contains(&id), "{id} is not in the Tab menu");
        let c = COMMANDS.iter().find(|c| c.id == id).expect("command");
        assert_eq!(c.shortcut, Some(shortcut), "{id}");
    }
    for id in ["tab.next", "tab.prev", "tab.duplicate"] {
        assert!(tab_menu.contains(&id), "{id} is not in the Tab menu");
    }
}

#[test]
fn keep_tab_open_is_in_the_tab_menu_the_tab_bar_menu_and_the_palette() {
    let tab_menu: Vec<&str> = in_menu(MenuGroup::Tab).map(|c| c.id).collect();
    assert!(tab_menu.contains(&"tab.pin"));
    let pin = command("tab.pin").expect("command");
    assert_eq!(pin.shortcut, None);
    assert!(TAB_MENU.iter().any(|e| e.command_id == Some("tab.pin")));
    // The palette lists every command of the table.
    let state = AppState::new();
    let items = crate::overlays::palette::command_items(&state, Lang::En, "keep tab", &[]);
    assert_eq!(items.first().map(|i| i.command.id), Some("tab.pin"));
    assert!(!items[0].enabled, "no preview tab to keep");
}

#[test]
fn tab_menu_entries_have_texts_and_known_commands() {
    let names: Vec<&str> = TAB_MENU.iter().map(|e| e.name_key).collect();
    assert_eq!(
        names,
        vec![
            "cmd.tab.close",
            "cmd.tab.close_others",
            "cmd.tab.duplicate",
            "cmd.tab.pin",
            "cmd.tab.split_right",
            "cmd.tab.split_down",
            "cmd.edit.copy_location",
            "cmd.window.detach_tab",
        ]
    );
    for e in TAB_MENU {
        for lang in [Lang::Ko, Lang::En] {
            assert!(lookup(lang, e.name_key).is_some(), "{}", e.name_key);
        }
        if let Some(id) = e.command_id {
            assert!(COMMANDS.iter().any(|c| c.id == id), "unknown command {id}");
        }
    }
}

#[test]
fn tab_menu_availability_follows_the_clicked_tab() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    let start = state.main_window().dock.tabs()[0];
    assert!(TAB_MENU.iter().all(|e| !(e.enabled)(&state, start)));
    dispatch(
        &mut state,
        Action::OpenFiles(vec![OpenTarget::parse(test_path!("/a.pdf"))]),
        &ctx,
    );
    let (a, _) = state.focused_pdf().expect("pdf tab");
    let enabled: Vec<bool> = TAB_MENU.iter().map(|e| (e.enabled)(&state, a)).collect();
    assert_eq!(
        enabled,
        vec![true, false, true, false, true, true, true, true]
    );
    assert_eq!((TAB_MENU[0].action)(a), Action::CloseTab(a));
    dispatch(&mut state, Action::DuplicateTab(a), &ctx);
    assert!((TAB_MENU[1].enabled)(&state, a));
}

#[test]
fn pane_command_availability() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    let find = |id: &str| COMMANDS.iter().find(|c| c.id == id).expect("command");
    for id in [
        "tab.split_right",
        "tab.split_down",
        "tab.focus_next_pane",
        "tab.reopen_closed",
    ] {
        assert!(find(id).run(&state).is_none(), "{id} should be unavailable");
    }
    dispatch(
        &mut state,
        Action::OpenFiles(vec![OpenTarget::parse(test_path!("/a.pdf"))]),
        &ctx,
    );
    let (a, _) = state.focused_pdf().expect("pdf tab");
    assert_eq!(
        find("tab.split_right").run(&state),
        Some(Action::SplitTab {
            tab: a,
            dir: SplitDir::Right
        })
    );
    assert_eq!(
        find("tab.split_down").run(&state),
        Some(Action::SplitTab {
            tab: a,
            dir: SplitDir::Down
        })
    );
    assert!(find("tab.focus_next_pane").run(&state).is_none());
    dispatch(
        &mut state,
        Action::SplitTab {
            tab: a,
            dir: SplitDir::Right,
        },
        &ctx,
    );
    assert_eq!(
        find("tab.focus_next_pane").run(&state),
        Some(Action::FocusNextPane)
    );
    // Each pane has one tab: next/previous tab have nothing to switch to.
    assert!(find("tab.next").run(&state).is_none());
    dispatch(&mut state, Action::CloseTab(a), &ctx);
    assert_eq!(
        find("tab.reopen_closed").run(&state),
        Some(Action::ReopenClosedTab)
    );
}

#[test]
fn diff_commands_are_in_the_view_menu_with_their_shortcuts() {
    let menu: Vec<&str> = in_menu(MenuGroup::View).map(|c| c.id).collect();
    for (id, shortcut) in [
        ("diff.start", None),
        (
            "diff.toggle_changes",
            Some(KeyboardShortcut::new(Modifiers::NONE, Key::F8)),
        ),
        (
            "diff.next_change",
            Some(KeyboardShortcut::new(Modifiers::NONE, Key::F7)),
        ),
        (
            "diff.prev_change",
            Some(KeyboardShortcut::new(Modifiers::SHIFT, Key::F7)),
        ),
    ] {
        assert!(menu.contains(&id), "{id} is not in the View menu");
        assert_eq!(command(id).expect("command").shortcut, shortcut, "{id}");
    }
    // Without a comparison tab there is no change to move to.
    let state = AppState::new();
    assert!(
        command("diff.next_change")
            .expect("command")
            .run(&state)
            .is_none()
    );
    assert!(
        command("diff.prev_change")
            .expect("command")
            .run(&state)
            .is_none()
    );
    assert_eq!(
        command("diff.start").expect("command").run(&state),
        Some(Action::ShowDiffDialog)
    );
}

#[test]
fn zoom_commands_apply_to_a_comparison_tab() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    dispatch(
        &mut state,
        Action::StartDiff {
            left: test_path!("/a.pdf").into(),
            right: test_path!("/b.pdf").into(),
        },
        &ctx,
    );
    let tab = state.focus.expect("comparison");
    assert_eq!(
        command("view.zoom_reset").expect("command").run(&state),
        Some(Action::SetZoom {
            tab,
            zoom: ZoomMode::Custom(1.0)
        })
    );
    assert!(command("tab.close").expect("command").run(&state).is_some());
    assert!(
        command("tab.split_right")
            .expect("command")
            .run(&state)
            .is_none()
    );
}

#[test]
fn window_commands_are_in_the_window_menu_with_their_shortcuts() {
    let menu: Vec<&str> = in_menu(MenuGroup::Window).map(|c| c.id).collect();
    assert_eq!(
        menu,
        vec![
            "window.new",
            "window.detach_tab",
            "window.merge_all",
            "window.close"
        ]
    );
    let find = |id: &str| COMMANDS.iter().find(|c| c.id == id).expect("command");
    assert_eq!(
        find("window.new").shortcut,
        Some(KeyboardShortcut::new(CTRL_SHIFT, Key::N))
    );
    assert_eq!(
        find("window.detach_tab").shortcut,
        Some(KeyboardShortcut::new(CTRL_ALT, Key::N))
    );
    assert_eq!(find("window.merge_all").shortcut, None);
    assert_eq!(
        find("window.close").shortcut,
        Some(KeyboardShortcut::new(CTRL_SHIFT, Key::W))
    );
}

#[test]
fn window_command_availability_and_actions() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    let find = |id: &str| COMMANDS.iter().find(|c| c.id == id).expect("command");
    let main = state.main_window().id;
    assert_eq!(find("window.new").run(&state), Some(Action::NewWindow));
    assert_eq!(find("window.detach_tab").run(&state), None);
    assert_eq!(find("window.merge_all").run(&state), None);
    assert_eq!(
        find("window.close").run(&state),
        Some(Action::CloseWindow(main))
    );

    dispatch(
        &mut state,
        Action::OpenFiles(vec![OpenTarget::parse(test_path!("/a.pdf"))]),
        &ctx,
    );
    let (a, _) = state.focused_pdf().expect("pdf tab");
    assert_eq!(
        find("window.detach_tab").run(&state),
        Some(Action::DetachTab(a))
    );
    dispatch(&mut state, Action::DetachTab(a), &ctx);
    let second = state.windows[1].id;
    assert_eq!(
        find("window.merge_all").run(&state),
        Some(Action::MergeAllWindows)
    );
    // Close Window acts on the window of the focused tab.
    assert_eq!(
        find("window.close").run(&state),
        Some(Action::CloseWindow(second))
    );
}

#[test]
fn window_shortcuts_are_told_apart_from_tab_shortcuts() {
    let ctx = egui::Context::default();
    let state = state_with_tabs(&ctx, 2);
    let (tab, _) = state.focused_pdf().expect("pdf tab");
    let main = state.main_window().id;
    assert_eq!(
        press(&ctx, &state, CTRL_SHIFT, Key::W),
        Some(Action::CloseWindow(main))
    );
    assert_eq!(
        press(&ctx, &state, Modifiers::CTRL, Key::W),
        Some(Action::CloseTab(tab))
    );
    assert_eq!(
        press(&ctx, &state, CTRL_SHIFT, Key::N),
        Some(Action::NewWindow)
    );
    assert_eq!(
        press(&ctx, &state, CTRL_ALT, Key::N),
        Some(Action::DetachTab(tab))
    );
}

#[test]
fn split_shortcuts_are_told_apart() {
    let ctx = egui::Context::default();
    let state = state_with_tabs(&ctx, 1);
    let (tab, _) = state.focused_pdf().expect("pdf tab");
    assert_eq!(
        press(&ctx, &state, Modifiers::CTRL, Key::Backslash),
        Some(Action::SplitTab {
            tab,
            dir: SplitDir::Right
        })
    );
    for key in [Key::Backslash, Key::Pipe] {
        assert_eq!(
            press(&ctx, &state, CTRL_SHIFT, key),
            Some(Action::SplitTab {
                tab,
                dir: SplitDir::Down
            }),
            "{key:?}"
        );
    }
}

#[test]
fn every_command_is_in_a_menu_and_menus_cover_the_table() {
    let listed: usize = MenuGroup::ALL.iter().map(|g| in_menu(*g).count()).sum();
    assert_eq!(listed, COMMANDS.len());
}

#[test]
fn workspace_and_sidebar_commands_are_in_their_menus_with_their_shortcuts() {
    let file: Vec<&str> = in_menu(MenuGroup::File).map(|c| c.id).collect();
    let view: Vec<&str> = in_menu(MenuGroup::View).map(|c| c.id).collect();
    // Next to the commands they belong with.
    assert_eq!(
        file[..3],
        ["file.open", "file.open_folder", "file.close_folder"]
    );
    let toc = view
        .iter()
        .position(|id| *id == "view.toggle_toc")
        .expect("toggle_toc");
    assert_eq!(
        view[toc..toc + 6],
        [
            "view.toggle_toc",
            "view.show_explorer",
            "view.show_pages",
            "view.toggle_explorer_section",
            "view.toggle_outline_section",
            "view.refresh_explorer",
        ]
    );
    let shortcut = |id: &str| command(id).and_then(|c| c.shortcut);
    assert_eq!(
        shortcut("file.open_folder"),
        Some(KeyboardShortcut::new(CTRL_SHIFT, Key::O))
    );
    assert_eq!(
        shortcut("view.show_explorer"),
        Some(KeyboardShortcut::new(CTRL_SHIFT, Key::E))
    );
    assert_eq!(
        shortcut("view.toggle_toc"),
        Some(KeyboardShortcut::new(Modifiers::NONE, Key::F9))
    );
}

#[test]
fn workspace_commands_need_a_workspace_and_section_commands_name_the_focused_window() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    let run = |state: &AppState, id: &str| command(id).and_then(|c| c.run(state));
    assert_eq!(run(&state, "file.close_folder"), None);
    assert_eq!(run(&state, "view.refresh_explorer"), None);
    assert_eq!(
        run(&state, "file.open_folder"),
        Some(Action::OpenFolderDialog)
    );
    assert_eq!(
        run(&state, "view.show_explorer"),
        Some(Action::ShowExplorer)
    );
    assert_eq!(
        run(&state, "view.toggle_outline_section"),
        Some(Action::ToggleSidebarSection {
            window: state.main_window().id,
            section: SidebarSection::Outline
        })
    );
    dispatch(&mut state, Action::NewWindow, &ctx);
    assert_eq!(
        run(&state, "view.toggle_explorer_section"),
        Some(Action::ToggleSidebarSection {
            window: state.windows[1].id,
            section: SidebarSection::Explorer
        })
    );
    dispatch(
        &mut state,
        Action::OpenFolder(std::path::PathBuf::from(test_path!("/wp71-folder"))),
        &ctx,
    );
    assert_eq!(run(&state, "file.close_folder"), Some(Action::CloseFolder));
    assert_eq!(
        run(&state, "view.refresh_explorer"),
        Some(Action::RefreshWorkspace)
    );
}

#[test]
fn ctrl_shift_o_opens_a_folder_and_ctrl_o_a_file() {
    let ctx = egui::Context::default();
    let state = AppState::new();
    assert_eq!(
        press(&ctx, &state, CTRL_SHIFT, Key::O),
        Some(Action::OpenFolderDialog)
    );
    assert_eq!(
        press(&ctx, &state, Modifiers::CTRL, Key::O),
        Some(Action::OpenFileDialog)
    );
    assert_eq!(
        press(&ctx, &state, CTRL_SHIFT, Key::E),
        Some(Action::ShowExplorer)
    );
}

#[test]
fn specified_commands_exist_with_their_default_shortcuts() {
    let shortcut = |id: &str| {
        COMMANDS
            .iter()
            .find(|c| c.id == id)
            .unwrap_or_else(|| panic!("missing command {id}"))
            .shortcut
    };
    assert_eq!(
        shortcut("file.open"),
        Some(KeyboardShortcut::new(CTRL, Key::O))
    );
    assert_eq!(
        shortcut("tab.close"),
        Some(KeyboardShortcut::new(CTRL, Key::W))
    );
    assert_eq!(
        shortcut("tab.next"),
        Some(KeyboardShortcut::new(CTRL, Key::Tab))
    );
    assert_eq!(
        shortcut("tab.prev"),
        Some(KeyboardShortcut::new(CTRL_SHIFT, Key::Tab))
    );
    assert_eq!(
        shortcut("view.zoom_in"),
        Some(KeyboardShortcut::new(CTRL, Key::Equals))
    );
    assert_eq!(
        shortcut("view.zoom_out"),
        Some(KeyboardShortcut::new(CTRL, Key::Minus))
    );
    assert_eq!(
        shortcut("view.zoom_reset"),
        Some(KeyboardShortcut::new(CTRL, Key::Num0))
    );
    assert_eq!(
        shortcut("app.quit"),
        Some(KeyboardShortcut::new(CTRL, Key::Q))
    );
    for id in ["tab.duplicate", "view.fit_width", "view.fit_page"] {
        assert!(COMMANDS.iter().any(|c| c.id == id), "missing command {id}");
    }
}

#[test]
fn availability_follows_the_focused_tab() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    let find = |id: &str| COMMANDS.iter().find(|c| c.id == id).expect("command");

    // Only the start page: opening and quitting work, tab commands do not.
    assert!(find("file.open").run(&state).is_some());
    assert!(find("app.quit").run(&state).is_some());
    for id in [
        "tab.close",
        "tab.next",
        "tab.duplicate",
        "view.zoom_in",
        "view.fit_page",
    ] {
        assert!(find(id).run(&state).is_none(), "{id} should be unavailable");
    }

    dispatch(
        &mut state,
        Action::OpenFiles(vec![OpenTarget::parse(test_path!("/a.pdf"))]),
        &ctx,
    );
    for id in [
        "tab.close",
        "tab.duplicate",
        "view.zoom_in",
        "view.fit_page",
    ] {
        assert!(find(id).run(&state).is_some(), "{id} should be available");
    }
    // Next/previous need a second tab.
    assert!(find("tab.next").run(&state).is_none());
    dispatch(
        &mut state,
        Action::OpenFiles(vec![OpenTarget::parse(test_path!("/b.pdf"))]),
        &ctx,
    );
    assert_eq!(find("tab.next").run(&state), Some(Action::NextTab));
    assert_eq!(find("tab.prev").run(&state), Some(Action::PrevTab));
}

#[test]
fn zoom_commands_step_from_the_current_zoom() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    dispatch(
        &mut state,
        Action::OpenFiles(vec![OpenTarget::parse(test_path!("/a.pdf"))]),
        &ctx,
    );
    let (tab, _) = state.focused_pdf().expect("pdf tab");
    let find = |id: &str| COMMANDS.iter().find(|c| c.id == id).expect("command");

    // A fresh view is FitWidth, which steps from 100%.
    assert_eq!(
        find("view.zoom_in").run(&state),
        Some(Action::SetZoom {
            tab,
            zoom: ZoomMode::Custom(1.1)
        })
    );
    assert_eq!(
        find("view.zoom_out").run(&state),
        Some(Action::SetZoom {
            tab,
            zoom: ZoomMode::Custom(0.9)
        })
    );
    assert_eq!(
        find("view.zoom_reset").run(&state),
        Some(Action::SetZoom {
            tab,
            zoom: ZoomMode::Custom(1.0)
        })
    );
    assert_eq!(
        find("view.fit_width").run(&state),
        Some(Action::SetZoom {
            tab,
            zoom: ZoomMode::FitWidth
        })
    );
    assert_eq!(
        find("view.fit_page").run(&state),
        Some(Action::SetZoom {
            tab,
            zoom: ZoomMode::FitPage
        })
    );
}

#[test]
fn zoom_steps_are_clamped_at_both_ends() {
    assert_eq!(zoom_in(ZoomMode::Custom(5.0), None), ZoomMode::Custom(5.0));
    assert_eq!(
        zoom_out(ZoomMode::Custom(0.25), None),
        ZoomMode::Custom(0.25)
    );
    assert_eq!(zoom_in(ZoomMode::Custom(1.3), None), ZoomMode::Custom(1.5));
    assert_eq!(
        zoom_out(ZoomMode::Custom(1.3), None),
        ZoomMode::Custom(1.25)
    );
}

#[test]
fn fit_modes_step_from_their_actual_zoom() {
    // A fit-width view laid out at 137%.
    assert_eq!(
        zoom_in(ZoomMode::FitWidth, Some(1.37)),
        ZoomMode::Custom(1.5)
    );
    assert_eq!(
        zoom_out(ZoomMode::FitPage, Some(1.37)),
        ZoomMode::Custom(1.25)
    );
    // A custom zoom steps from itself whatever the layout said.
    assert_eq!(
        zoom_in(ZoomMode::Custom(1.0), Some(3.0)),
        ZoomMode::Custom(1.1)
    );
}

#[test]
fn goto_page_command_needs_an_open_document() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    let find = |id: &str| COMMANDS.iter().find(|c| c.id == id).expect("command");
    assert_eq!(
        find("view.goto_page").shortcut,
        Some(KeyboardShortcut::new(CTRL, Key::G))
    );
    assert!(find("view.goto_page").run(&state).is_none());
    // A document that cannot open has no pages to go to.
    dispatch(
        &mut state,
        Action::OpenFiles(vec![OpenTarget::parse(test_path!("/missing.pdf"))]),
        &ctx,
    );
    assert!(find("view.goto_page").run(&state).is_none());
}

/// Runs one headless frame. The texture deltas are discarded: there is no renderer.
fn run_frame(ctx: &egui::Context, input: egui::RawInput, f: impl FnMut(&mut egui::Ui)) {
    ctx.run_ui(input, f).drop_without_applying_deltas();
}

/// Runs one frame with the given key press and returns what the shortcut handler produced.
fn press(ctx: &egui::Context, state: &AppState, modifiers: Modifiers, key: Key) -> Option<Action> {
    let mut out = None;
    let input = egui::RawInput {
        events: vec![egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers,
        }],
        ..Default::default()
    };
    run_frame(ctx, input, |ui| {
        out = handle_shortcuts(ui.ctx(), state);
    });
    out
}

fn state_with_tabs(ctx: &egui::Context, n: usize) -> AppState {
    let mut state = AppState::new();
    for i in 0..n {
        dispatch(
            &mut state,
            Action::OpenFiles(vec![OpenTarget::parse(&format!(test_path!("/{}.pdf"), i))]),
            ctx,
        );
    }
    state
}

#[test]
fn ctrl_tab_and_ctrl_shift_tab_are_told_apart() {
    let ctx = egui::Context::default();
    let state = state_with_tabs(&ctx, 2);
    assert_eq!(
        press(&ctx, &state, Modifiers::CTRL, Key::Tab),
        Some(Action::NextTab)
    );
    assert_eq!(
        press(
            &ctx,
            &state,
            Modifiers::CTRL.plus(Modifiers::SHIFT),
            Key::Tab
        ),
        Some(Action::PrevTab)
    );
}

#[test]
fn shortcut_alias_zoom_in_with_plus_key() {
    let ctx = egui::Context::default();
    let state = state_with_tabs(&ctx, 1);
    let a = press(
        &ctx,
        &state,
        Modifiers::CTRL.plus(Modifiers::SHIFT),
        Key::Plus,
    );
    assert!(matches!(a, Some(Action::SetZoom { .. })));
}

#[test]
fn plain_keys_and_unavailable_commands_produce_nothing() {
    let ctx = egui::Context::default();
    let state = AppState::new();
    assert_eq!(press(&ctx, &state, Modifiers::NONE, Key::O), None);
    // Ctrl+W with only the start page: the command is not possible.
    assert_eq!(press(&ctx, &state, Modifiers::CTRL, Key::W), None);
    assert_eq!(
        press(&ctx, &state, Modifiers::CTRL, Key::O),
        Some(Action::OpenFileDialog)
    );
}

#[test]
fn shortcuts_are_ignored_while_a_text_field_has_focus() {
    let ctx = egui::Context::default();
    let state = AppState::new();
    let mut text = String::new();
    // Frame 1: a text edit takes the focus.
    run_frame(&ctx, egui::RawInput::default(), |ui| {
        let r = ui.text_edit_singleline(&mut text);
        r.request_focus();
    });
    // Frame 2: the focus is in place now.
    run_frame(&ctx, egui::RawInput::default(), |ui| {
        ui.text_edit_singleline(&mut text);
    });
    assert!(ctx.text_edit_focused());
    assert_eq!(press(&ctx, &state, Modifiers::CTRL, Key::O), None);
}

#[test]
fn shortcuts_are_ignored_while_a_mode_waits_for_the_next_keys() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    assert_eq!(
        press(&ctx, &state, Modifiers::CTRL, Key::O),
        Some(Action::OpenFileDialog)
    );
    let tab = state.tabs.insert(Tab::Start);
    state.key_grab = Some(crate::state::KeyGrab::SetMark(tab));
    assert_eq!(press(&ctx, &state, Modifiers::CTRL, Key::O), None);
}

#[test]
fn the_toc_command_is_f9_in_the_view_menu_and_always_possible() {
    let view_menu: Vec<&str> = in_menu(MenuGroup::View).map(|c| c.id).collect();
    assert!(view_menu.contains(&"view.toggle_toc"));
    let command = COMMANDS
        .iter()
        .find(|c| c.id == "view.toggle_toc")
        .expect("command");
    assert_eq!(
        command.shortcut,
        Some(KeyboardShortcut::new(Modifiers::NONE, Key::F9))
    );
    // Also on the start page, where the panel shows a hint.
    let ctx = egui::Context::default();
    let state = AppState::new();
    assert_eq!(command.run(&state), Some(Action::ToggleToc));
    assert_eq!(
        press(&ctx, &state, Modifiers::NONE, Key::F9),
        Some(Action::ToggleToc)
    );
    for lang in [Lang::Ko, Lang::En] {
        assert!(lookup(lang, command.name_key).is_some());
    }
}

#[test]
fn the_section_path_command_is_in_the_view_menu_and_toggles_the_line() {
    let command = COMMANDS
        .iter()
        .find(|c| c.id == "view.toggle_breadcrumb")
        .expect("command");
    assert_eq!(command.menu, MenuGroup::View);
    assert!(in_menu(MenuGroup::View).any(|c| c.id == command.id));
    let state = AppState::new();
    assert_eq!(command.run(&state), Some(Action::ToggleBreadcrumb));
    assert!(state.show_breadcrumb, "on by default");
    for lang in [Lang::Ko, Lang::En] {
        assert!(lookup(lang, command.name_key).is_some());
    }
    assert_eq!(
        lookup(Lang::Ko, command.name_key),
        Some("절 경로 표시 켜기/끄기")
    );
}

#[test]
fn the_scroll_speed_commands_are_in_the_view_menu_without_shortcuts() {
    for id in ["view.scroll_faster", "view.scroll_slower"] {
        let command = command(id).expect("command");
        assert_eq!(command.menu, MenuGroup::View);
        assert!(in_menu(MenuGroup::View).any(|c| c.id == id));
        assert_eq!(command.all_shortcuts().count(), 0, "{id}");
        for lang in [Lang::Ko, Lang::En] {
            assert!(lookup(lang, command.name_key).is_some());
        }
    }
    assert_eq!(
        lookup(Lang::Ko, "cmd.view.scroll_faster"),
        Some("스크롤 속도 높이기")
    );
    assert_eq!(
        lookup(Lang::Ko, "cmd.view.scroll_slower"),
        Some("스크롤 속도 낮추기")
    );
}

#[test]
fn the_page_colour_and_theme_commands_are_in_the_view_menu() {
    let toggle = command("view.toggle_page_colors").expect("command");
    assert_eq!(
        toggle.shortcut,
        Some(KeyboardShortcut::new(Modifiers::CTRL, Key::I))
    );
    let cycle = command("view.cycle_theme").expect("command");
    assert_eq!(cycle.all_shortcuts().count(), 0);
    for c in [toggle, cycle] {
        assert_eq!(c.menu, MenuGroup::View);
        assert!(in_menu(MenuGroup::View).any(|m| m.id == c.id));
        for lang in [Lang::Ko, Lang::En] {
            assert!(lookup(lang, c.name_key).is_some(), "{}", c.id);
        }
    }
    // Ctrl+I runs nothing else.
    let ctrl_i = KeyboardShortcut::new(Modifiers::CTRL, Key::I);
    let users: Vec<&str> = COMMANDS
        .iter()
        .filter(|c| c.all_shortcuts().any(|s| s == ctrl_i))
        .map(|c| c.id)
        .collect();
    assert_eq!(users, vec!["view.toggle_page_colors"]);
}

#[test]
fn the_scroll_speed_commands_step_through_the_list() {
    let mut state = AppState::new();
    let faster = find("view.scroll_faster");
    let slower = find("view.scroll_slower");
    // 2.5 is the default.
    assert_eq!(faster.run(&state), Some(Action::SetScrollSpeed(Some(3.0))));
    assert_eq!(slower.run(&state), Some(Action::SetScrollSpeed(Some(2.0))));
    state.prefs.scroll_speed = Some(8.0);
    assert_eq!(faster.run(&state), Some(Action::SetScrollSpeed(Some(8.0))));
    state.prefs.scroll_speed = Some(0.5);
    assert_eq!(slower.run(&state), Some(Action::SetScrollSpeed(Some(0.5))));
    state.prefs.scroll_speed = Some(2.2);
    assert_eq!(faster.run(&state), Some(Action::SetScrollSpeed(Some(2.5))));
    assert_eq!(slower.run(&state), Some(Action::SetScrollSpeed(Some(2.0))));
}

#[test]
fn the_scroll_speed_commands_are_in_the_palette_list() {
    // The palette lists every row of the table.
    for id in ["view.scroll_faster", "view.scroll_slower"] {
        assert!(COMMANDS.iter().any(|c| c.id == id));
    }
}

fn find(id: &str) -> &'static Command {
    command(id).expect("command")
}

/// Selects something in the view of the focused tab (the text itself is not needed).
fn select_in_focused_tab(state: &mut AppState) -> TabId {
    use refdesk_core::{Selection, TextPos};
    let tab = state.focus.expect("a focused tab");
    let Some(Tab::Pdf(pdf)) = state.tabs.get_mut(tab) else {
        panic!("a pdf tab");
    };
    pdf.ui.selection.set_for_test(Selection {
        anchor: TextPos { page: 0, ch: 2 },
        focus: TextPos { page: 0, ch: 9 },
    });
    tab
}

fn copy_event_frame(ctx: &egui::Context, state: &AppState) -> (Option<Action>, bool) {
    let mut out = None;
    let mut left = true;
    let input = egui::RawInput {
        events: vec![egui::Event::Copy],
        ..Default::default()
    };
    run_frame(ctx, input, |ui| {
        out = handle_shortcuts(ui.ctx(), state);
        left = ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy)));
    });
    (out, left)
}

#[test]
fn copy_is_in_the_edit_menu_with_ctrl_c() {
    let copy = find("edit.copy");
    assert_eq!(copy.menu, MenuGroup::Edit);
    assert_eq!(copy.shortcut, Some(KeyboardShortcut::new(CTRL, Key::C)));
    assert!(in_menu(MenuGroup::Edit).any(|c| c.id == "edit.copy"));
    assert!(MenuGroup::ALL.contains(&MenuGroup::Edit));
}

#[test]
fn copy_is_disabled_without_a_selection_and_enabled_with_one() {
    let ctx = egui::Context::default();
    let mut state = state_with_tabs(&ctx, 1);
    let copy = find("edit.copy");
    assert!(!(copy.enabled)(&state), "a view without a selection");
    assert_eq!(copy.run(&state), None);
    let start = AppState::new();
    assert!(!(copy.enabled)(&start), "the start page");

    let tab = select_in_focused_tab(&mut state);
    assert!((copy.enabled)(&state));
    assert_eq!(copy.run(&state), Some(Action::CopySelection(tab)));
}

#[test]
fn ctrl_c_runs_copy_as_a_key_press_and_as_the_copy_event_of_egui_winit() {
    let ctx = egui::Context::default();
    let mut state = state_with_tabs(&ctx, 1);
    assert_eq!(press(&ctx, &state, Modifiers::CTRL, Key::C), None);
    // Without a selection the event is left for other widgets.
    assert_eq!(copy_event_frame(&ctx, &state), (None, true));

    let tab = select_in_focused_tab(&mut state);
    assert_eq!(
        press(&ctx, &state, Modifiers::CTRL, Key::C),
        Some(Action::CopySelection(tab))
    );
    // egui-winit reports Ctrl+C as `Event::Copy`; it is taken when the command can run.
    assert_eq!(
        copy_event_frame(&ctx, &state),
        (Some(Action::CopySelection(tab)), false)
    );
}

#[test]
fn copy_event_is_left_alone_while_a_text_field_has_focus() {
    let ctx = egui::Context::default();
    let mut state = state_with_tabs(&ctx, 1);
    select_in_focused_tab(&mut state);
    let mut text = String::new();
    run_frame(&ctx, egui::RawInput::default(), |ui| {
        ui.text_edit_singleline(&mut text).request_focus();
    });
    run_frame(&ctx, egui::RawInput::default(), |ui| {
        ui.text_edit_singleline(&mut text);
    });
    assert!(ctx.text_edit_focused());
    assert_eq!(copy_event_frame(&ctx, &state), (None, true));
}

#[test]
fn selection_menu_entries_have_texts_known_commands_and_follow_the_selection() {
    assert!(!SELECTION_MENU.is_empty());
    for entry in SELECTION_MENU {
        for lang in [Lang::Ko, Lang::En] {
            assert!(lookup(lang, entry.name_key).is_some(), "{}", entry.name_key);
        }
        if let Some(id) = entry.command_id {
            assert!(command(id).is_some(), "unknown command {id}");
        }
    }
    let copy = SELECTION_MENU
        .iter()
        .find(|e| e.command_id == Some("edit.copy"))
        .expect("copy entry");
    let ctx = egui::Context::default();
    let mut state = state_with_tabs(&ctx, 1);
    let tab = state.focus.expect("tab");
    let pdf = |s: &AppState| s.tabs.pdf(tab).cloned().expect("pdf tab");
    assert!(!(copy.enabled)(&pdf(&state)));
    select_in_focused_tab(&mut state);
    assert!((copy.enabled)(&pdf(&state)));
    assert_eq!((copy.action)(tab), Action::CopySelection(tab));
}
