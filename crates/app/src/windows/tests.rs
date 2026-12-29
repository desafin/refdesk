use super::*;
use crate::action::{OpenTarget, dispatch, dispatch_queued};
use crate::i18n::{current_lang, lookup};
use crate::windows::dock::SplitDir;
use egui::{Pos2, Rect, vec2};

/// Files dropped on the window from the file manager (OPEN-8, PORT-11), through a real frame.
#[test]
fn dropped_files_open_and_dropped_folders_become_the_workspace() {
    let dir = std::env::temp_dir().join(format!("refdesk-test-drop-{}", std::process::id()));
    let folder = dir.join("specs");
    std::fs::create_dir_all(&folder).expect("create folder");
    let (pdf, md) = (dir.join("a.pdf"), dir.join("notes.md"));
    #[derive(Debug)]
    struct Dropped(PathBuf);
    impl egui::DroppedFile for Dropped {
        fn path(&self) -> &std::path::Path {
            &self.0
        }
        fn bytes(&self) -> Result<Vec<u8>, String> {
            std::fs::read(&self.0).map_err(|e| e.to_string())
        }
    }
    let dropped = |path: Option<PathBuf>| -> egui::DroppedFileHandle {
        std::sync::Arc::new(Dropped(path.unwrap_or_default()))
    };
    let mut harness = egui_kittest::Harness::new_ui_state(
        |ui, (state, queue): &mut (AppState, Vec<Action>)| show_all(ui, state, queue),
        (AppState::new(), Vec::new()),
    );
    harness.run_steps(1);
    harness.state_mut().1.clear();
    harness.input_mut().dropped_files = vec![
        dropped(Some(pdf.clone())),
        dropped(Some(folder.clone())),
        dropped(None),
        dropped(Some(md.clone())),
    ];
    harness.step();
    let queue = &harness.state().1;
    assert_eq!(
        queue,
        &vec![
            Action::OpenFolder(folder.clone()),
            Action::OpenFiles(vec![
                OpenTarget {
                    path: pdf,
                    page: None
                },
                OpenTarget {
                    path: md,
                    page: None
                },
            ]),
        ]
    );
    // The next frame has nothing dropped.
    harness.state_mut().1.clear();
    harness.step();
    assert!(harness.state().1.is_empty(), "{:?}", harness.state().1);
    assert!(dropped_actions(&[]).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// How a test path shows once the app has normalized it (`C:\\…` on Windows).
fn shown(path: &str) -> String {
    crate::state::normalize_path(std::path::Path::new(path))
        .display()
        .to_string()
}

/// One frame of the menu bar of window 0 with `events`: the texts painted and the buttons of
/// the accessibility tree with their rectangles. The actions the menus ask for go to `queued`.
fn menu_frame(
    ctx: &egui::Context,
    state: &AppState,
    time: f64,
    events: Vec<egui::Event>,
    queued: &mut Vec<Action>,
) -> (Vec<String>, Vec<(String, Rect)>) {
    fn texts(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(text) => out.push(text.galley.text().to_owned()),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| texts(s, out)),
            _ => {}
        }
    }
    ctx.enable_accesskit();
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 900.0))),
        time: Some(time),
        events,
        ..Default::default()
    };
    let output = ctx.run_ui(input, |ui| {
        Panel::top(Id::unique("menu_bar_test")).show(ui, |ui| menu_bar(ui, state, 0, queued));
    });
    let mut painted = Vec::new();
    for clipped in &output.shapes {
        texts(&clipped.shape, &mut painted);
    }
    let buttons = output
        .platform_output
        .accesskit_update
        .clone()
        .map(|u| u.nodes)
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, n)| n.role() == egui::accesskit::Role::Button)
        .filter_map(|(_, n)| {
            let b = n.bounds()?;
            Some((
                n.label()?.to_owned(),
                Rect::from_min_max(
                    Pos2::new(b.x0 as f32, b.y0 as f32),
                    Pos2::new(b.x1 as f32, b.y1 as f32),
                ),
            ))
        })
        .collect();
    output.drop_without_applying_deltas();
    (painted, buttons)
}

#[test]
fn the_edit_menu_has_the_capture_commands_and_the_capture_settings_submenu() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    state.prefs.capture_format = Some(refdesk_core::CaptureFormat::Jpeg);
    let mut time = 0.0;
    let mut frame = |events: Vec<egui::Event>| {
        time += 0.1;
        menu_frame(&ctx, &state, time, events, &mut Vec::new())
    };
    let click = |at: Pos2| {
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        vec![
            vec![egui::Event::PointerMoved(at)],
            vec![press(true)],
            vec![press(false)],
        ]
    };
    let find = |buttons: &[(String, Rect)], label: &str| {
        buttons
            .iter()
            .find(|(l, _)| l == label)
            .unwrap_or_else(|| panic!("no {label} in {buttons:?}"))
            .1
            .center()
    };
    let (_, buttons) = frame(Vec::new());
    for events in click(find(&buttons, tr("menu.edit"))) {
        frame(events);
    }
    let (painted, buttons) = frame(Vec::new());
    let shows = |painted: &[String], key: &str| painted.iter().any(|t| t == tr(key));
    for key in [
        "cmd.edit.capture_region",
        "cmd.edit.capture_page",
        "cmd.edit.capture_series",
        "menu.capture_settings",
    ] {
        assert!(shows(&painted, key), "{key}: {painted:?}");
    }
    // The format and the folder commands are in the submenu only, so that the Edit menu
    // fits a window on a 768-pixel-high screen.
    for key in [
        "menu.capture_format",
        "cmd.edit.capture_folder_pick",
        "cmd.edit.capture_folder_open",
    ] {
        assert!(!shows(&painted, key), "{key}: {painted:?}");
    }
    // The submenu opens on hover, checks the format in effect and has the folder commands.
    let at = find(&buttons, tr("menu.capture_settings"));
    frame(vec![egui::Event::PointerMoved(at)]);
    frame(Vec::new());
    let (painted, _) = frame(Vec::new());
    assert!(
        painted.contains(&crate::theme::row_text("JPEG", true))
            && painted.contains(&crate::theme::row_text("PNG", false)),
        "{painted:?}"
    );
    for key in [
        "menu.capture_format",
        "cmd.edit.capture_folder_pick",
        "cmd.edit.capture_folder_open",
    ] {
        assert!(shows(&painted, key), "{key}: {painted:?}");
    }
}

#[test]
fn the_capture_settings_submenu_runs_its_folder_commands() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    // A place to save captures enables the folder commands; nothing is written there.
    state.paths = Some(refdesk_core::Paths::under(
        &std::env::temp_dir().join("refdesk-menu-test-unused"),
    ));
    let mut queued = Vec::new();
    let mut time = 0.0;
    let mut frame = |events: Vec<egui::Event>, queued: &mut Vec<Action>| {
        time += 0.1;
        menu_frame(&ctx, &state, time, events, queued)
    };
    let press = |at: Pos2, pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let find = |buttons: &[(String, Rect)], label: &str| {
        buttons
            .iter()
            .find(|(l, _)| l == label)
            .unwrap_or_else(|| panic!("no {label} in {buttons:?}"))
            .1
            .center()
    };
    let (_, buttons) = frame(Vec::new(), &mut queued);
    let edit = find(&buttons, tr("menu.edit"));
    frame(vec![egui::Event::PointerMoved(edit)], &mut queued);
    frame(vec![press(edit, true)], &mut queued);
    frame(vec![press(edit, false)], &mut queued);
    let (_, buttons) = frame(Vec::new(), &mut queued);
    let settings = find(&buttons, tr("menu.capture_settings"));
    frame(vec![egui::Event::PointerMoved(settings)], &mut queued);
    frame(Vec::new(), &mut queued);
    let (_, buttons) = frame(Vec::new(), &mut queued);
    let open = find(&buttons, tr("cmd.edit.capture_folder_open"));
    frame(vec![egui::Event::PointerMoved(open)], &mut queued);
    frame(Vec::new(), &mut queued);
    assert!(queued.is_empty(), "{queued:?}");
    frame(vec![press(open, true)], &mut queued);
    frame(vec![press(open, false)], &mut queued);
    assert!(
        matches!(queued.as_slice(), [Action::OpenCaptureFolder]),
        "{queued:?}"
    );
    // The click closed the menus.
    let (painted, _) = frame(Vec::new(), &mut queued);
    assert!(
        !painted
            .iter()
            .any(|t| t == tr("cmd.edit.capture_folder_open")),
        "{painted:?}"
    );
}

#[test]
fn menus_show_shortcuts_as_the_shortcut_list_writes_them() {
    let ctx = egui::Context::default();
    let state = AppState::new();
    let mut time = 0.0;
    let mut frame = |events| {
        time += 0.1;
        menu_frame(&ctx, &state, time, events, &mut Vec::new())
    };
    for group in MenuGroup::ALL {
        let (_, buttons) = frame(Vec::new());
        let title = tr(group.name_key());
        let at = buttons
            .iter()
            .find(|(label, _)| label == title)
            .unwrap_or_else(|| panic!("no menu {title} in {buttons:?}"))
            .1
            .center();
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![egui::Event::PointerMoved(at)]);
        frame(vec![press(true)]);
        frame(vec![press(false)]);
        let (painted, _) = frame(Vec::new());
        for command in commands::in_menu(group) {
            let Some(shortcut) = command.shortcut else {
                continue;
            };
            let shown = commands::shortcut_label(&shortcut);
            assert!(
                painted.contains(&shown),
                "{} shows no {shown:?} in {painted:?}",
                command.id
            );
            // Not egui's own spelling where it differs (`Alt+Left`, `Ctrl+Equals`).
            let egui_text = ctx.format_shortcut(&shortcut);
            if egui_text != shown {
                assert!(
                    !painted.contains(&egui_text),
                    "{} shows {egui_text:?}",
                    command.id
                );
            }
        }
        // Close the menu again.
        frame(vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        frame(Vec::new());
    }
    // The keys that egui spells differently are among those checked.
    let go: Vec<String> = commands::in_menu(MenuGroup::Go)
        .filter_map(|c| c.shortcut.as_ref().map(commands::shortcut_label))
        .collect();
    assert!(go.contains(&"Alt+←".to_owned()), "{go:?}");
}

fn open(state: &mut AppState, ctx: &egui::Context, path: &str) -> TabId {
    dispatch(state, Action::OpenFiles(vec![OpenTarget::parse(path)]), ctx);
    state.focus.expect("focused")
}

fn frame(ctx: &egui::Context, state: &mut AppState) -> Vec<Action> {
    let mut queue = Vec::new();
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 700.0))),
        ..Default::default()
    };
    ctx.run_ui(input, |ui| show_window(ui, state, 0, &mut queue))
        .drop_without_applying_deltas();
    queue
}

#[test]
fn second_and_later_tabs_of_a_document_are_numbered() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    let a = open(&mut state, &ctx, test_path!("/dir/spec.pdf"));
    let b = open(&mut state, &ctx, test_path!("/other.pdf"));
    dispatch(&mut state, Action::DuplicateTab(a), &ctx);
    let a2 = state.focus.expect("copy");
    dispatch(
        &mut state,
        Action::SplitTab {
            tab: a,
            dir: SplitDir::Right,
        },
        &ctx,
    );
    let a3 = state.focus.expect("split view");

    let nth = lookup(current_lang(), "tab.nth").expect("key");
    assert_eq!(tab_title(&state, a), "spec.pdf");
    assert_eq!(tab_title(&state, b), "other.pdf");
    assert_eq!(
        tab_title(&state, a2),
        nth.replace("{name}", "spec.pdf").replace("{n}", "2")
    );
    assert_eq!(
        tab_title(&state, a3),
        nth.replace("{name}", "spec.pdf").replace("{n}", "3")
    );
    assert_eq!(
        tab_tooltip(&state, a2).as_deref(),
        Some(shown(test_path!("/dir/spec.pdf")).as_str())
    );

    // Closing the first view renumbers the others.
    dispatch(&mut state, Action::CloseTab(a), &ctx);
    assert_eq!(tab_title(&state, a2), "spec.pdf");
}

#[test]
fn a_pdf_view_in_a_pane_is_laid_out_to_the_pane_width() {
    use crate::views::test_support::watch_repaints;
    use refdesk_core::testutil::PdfBuilder;

    let pdf = PdfBuilder::new()
        .page(595.0, 842.0, |p| {
            p.text(72.0, 100.0, 24.0, "Page 1");
        })
        .write_temp("wp20-pane-width");
    let ctx = egui::Context::default();
    let repaints = watch_repaints(&ctx);
    let mut state = AppState::new();
    let tab = open(
        &mut state,
        &ctx,
        pdf.path().to_str().expect("utf-8 temp path"),
    );
    let doc = state
        .docs
        .get(state.tabs.pdf(tab).expect("pdf").doc)
        .expect("doc")
        .clone();
    repaints.wait_until("the document info", || doc.info().is_some());
    let zoom_of = |state: &AppState, t: TabId| {
        state
            .tabs
            .pdf(t)
            .and_then(|p| p.ui.effective_zoom)
            .expect("laid out")
    };

    frame(&ctx, &mut state);
    frame(&ctx, &mut state);
    let whole = zoom_of(&state, tab);

    dispatch(
        &mut state,
        Action::SplitTab {
            tab,
            dir: SplitDir::Right,
        },
        &ctx,
    );
    let other = state.focus.expect("split view");
    frame(&ctx, &mut state);
    frame(&ctx, &mut state);
    let (left, right) = (zoom_of(&state, tab), zoom_of(&state, other));
    // Fit width: each half is laid out to about half the width.
    assert!(left < whole * 0.6 && left > whole * 0.4, "{whole} {left}");
    assert!((left - right).abs() < whole * 0.05, "{left} {right}");
}

#[test]
fn the_start_page_title_and_menu() {
    let state = AppState::new();
    let start = state.main_window().dock.tabs()[0];
    assert_eq!(tab_title(&state, start), tr("tab.start"));
    assert_eq!(tab_tooltip(&state, start), None);
    let menu = tab_menu(&state, start);
    assert_eq!(menu.len(), TAB_MENU.len());
    assert!(
        menu.iter()
            .all(|m| matches!(m, MenuItem::Entry(e) if !e.enabled))
    );
}

#[test]
fn drawing_two_tabs_and_a_split_does_not_panic_and_reports_two_panes() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    for _ in 0..2 {
        assert!(frame(&ctx, &mut state).is_empty(), "nothing was clicked");
    }
    let a = open(&mut state, &ctx, test_path!("/missing-a.pdf"));
    open(&mut state, &ctx, test_path!("/missing-b.pdf"));
    for _ in 0..3 {
        assert!(frame(&ctx, &mut state).is_empty(), "nothing was clicked");
    }
    assert_eq!(state.main_window().dock.pane_rects().len(), 1);

    dispatch(
        &mut state,
        Action::SplitTab {
            tab: a,
            dir: SplitDir::Right,
        },
        &ctx,
    );
    for _ in 0..3 {
        let queue = frame(&ctx, &mut state);
        assert!(queue.is_empty(), "nothing was clicked: {queue:?}");
    }
    let rects = state.main_window().dock.pane_rects();
    assert_eq!(rects.len(), 2);
    let (left, right) = (rects[0].0, rects[1].0);
    assert!(left.is_positive() && right.is_positive());
    assert!(left.center().x < right.center().x, "{left:?} {right:?}");
}

#[test]
fn clicking_another_tab_title_focuses_it() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    let a = open(&mut state, &ctx, test_path!("/missing-a.pdf"));
    let b = open(&mut state, &ctx, test_path!("/missing-b.pdf"));
    frame(&ctx, &mut state);
    frame(&ctx, &mut state);
    // The tab bar is at the top of the pane; the first tab starts at its left edge.
    let (pane, _) = state.main_window().dock.pane_rects()[0];
    let at = pane.left_top() + vec2(20.0, 10.0);
    let click = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let mut queue = Vec::new();
    for events in [
        vec![egui::Event::PointerMoved(at)],
        vec![click(true)],
        vec![click(false)],
    ] {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 700.0))),
            events,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| show_window(ui, &mut state, 0, &mut queue))
            .drop_without_applying_deltas();
    }
    assert!(queue.contains(&Action::FocusTab(a)), "{queue:?}");
    state.actions.append(&mut queue);
    dispatch_queued(&mut state, &ctx);
    assert_eq!(state.focus, Some(a));
    assert_ne!(state.focus, Some(b));
    assert_eq!(state.main_window().dock.focused_tab(), Some(a));
}

#[test]
fn double_clicking_the_title_of_a_preview_tab_keeps_it_open() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    dispatch(
        &mut state,
        Action::OpenFromExplorer {
            path: std::path::PathBuf::from(test_path!("/wp72-title.pdf")),
            window: WindowId::MAIN,
            how: crate::action::ExplorerOpen::Preview,
        },
        &ctx,
    );
    let tab = state.focus.expect("focus");
    assert!(tab_label(&state, tab).italic);
    frame(&ctx, &mut state);
    frame(&ctx, &mut state);
    let (pane, _) = state.main_window().dock.pane_rects()[0];
    let at = pane.left_top() + vec2(20.0, 10.0);
    let double_click = |ctx: &egui::Context, state: &mut AppState, start: f64| {
        let click = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut queue = Vec::new();
        for (i, events) in [
            vec![egui::Event::PointerMoved(at)],
            vec![click(true)],
            vec![click(false)],
            vec![click(true)],
            vec![click(false)],
        ]
        .into_iter()
        .enumerate()
        {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 700.0))),
                time: Some(start + i as f64 * 0.05),
                events,
                ..Default::default()
            };
            ctx.run_ui(input, |ui| show_window(ui, state, 0, &mut queue))
                .drop_without_applying_deltas();
        }
        queue
    };
    let queue = double_click(&ctx, &mut state, 10.0);
    assert!(queue.contains(&Action::PinTab(tab)), "{queue:?}");
    state.actions.extend(queue);
    dispatch_queued(&mut state, &ctx);
    assert!(!tab_label(&state, tab).italic);
    // An ordinary tab asks for nothing.
    let queue = double_click(&ctx, &mut state, 20.0);
    assert!(
        !queue.iter().any(|a| matches!(a, Action::PinTab(_))),
        "{queue:?}"
    );
}

/// Runs one headless frame of every window with these input events. `focused` says whether
/// the root window has the keyboard. Returns the queued actions and the root's viewport
/// commands.
fn frame_all(
    ctx: &egui::Context,
    state: &mut AppState,
    events: Vec<egui::Event>,
    focused: bool,
) -> (Vec<Action>, Vec<ViewportCommand>) {
    let mut queue = Vec::new();
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 1000.0))),
        focused,
        events,
        ..Default::default()
    };
    let output = ctx.run_ui(input, |ui| show_all(ui, state, &mut queue));
    let commands = output
        .viewport_output
        .get(&ViewportId::ROOT)
        .map(|v| v.commands.clone())
        .unwrap_or_default();
    output.drop_without_applying_deltas();
    (queue, commands)
}

fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers,
    }
}

/// The main window shows a.pdf, a second window b.pdf, which has the focus.
fn two_windows(ctx: &egui::Context) -> (AppState, TabId, TabId) {
    let mut state = AppState::new();
    let a = open(&mut state, ctx, test_path!("/a.pdf"));
    let b = open(&mut state, ctx, test_path!("/b.pdf"));
    dispatch(&mut state, Action::DetachTab(b), ctx);
    (state, a, b)
}

#[test]
fn window_titles_follow_the_active_tab() {
    let ctx = egui::Context::default();
    assert_eq!(window_title(&AppState::new(), 0), "refdesk");
    let (mut state, _, _) = two_windows(&ctx);
    let template = lookup(current_lang(), "window.title").expect("key");
    assert_eq!(
        window_title(&state, 0),
        template.replace("{title}", "a.pdf")
    );
    assert_eq!(
        window_title(&state, 1),
        template.replace("{title}", "b.pdf")
    );
    dispatch(&mut state, Action::NewWindow, &ctx);
    assert_eq!(window_title(&state, 2), "refdesk");
    // Out of range: no panic.
    assert_eq!(window_title(&state, 9), "refdesk");
}

#[test]
fn window_names_number_the_windows_and_name_their_active_tab() {
    let ctx = egui::Context::default();
    let (state, _, _) = two_windows(&ctx);
    let template = lookup(current_lang(), "window.name").expect("key");
    assert_eq!(
        window_name(&state, 0),
        template.replace("{n}", "1").replace("{title}", "a.pdf")
    );
    assert_eq!(
        window_name(&state, 1),
        template.replace("{n}", "2").replace("{title}", "b.pdf")
    );
}

fn submenu(menu: &[MenuItem], key: &str) -> Option<Vec<(String, Action, bool)>> {
    menu.iter().find_map(|item| match item {
        MenuItem::Submenu { label, entries } if *label == tr(key) => Some(
            entries
                .iter()
                .map(|e| (e.label.clone(), e.action.clone(), e.enabled))
                .collect(),
        ),
        _ => None,
    })
}

fn move_targets(menu: &[MenuItem]) -> Option<Vec<(String, Action, bool)>> {
    submenu(menu, "window.move_to")
}

#[test]
fn compare_with_lists_the_other_open_documents() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    let a = open(&mut state, &ctx, test_path!("/a.pdf"));
    let alone = submenu(&tab_menu(&state, a), "diff.compare_with").expect("submenu");
    assert_eq!(alone.len(), 1);
    assert!(!alone[0].2, "nothing to compare with yet");
    open(&mut state, &ctx, test_path!("/c.pdf"));
    open(&mut state, &ctx, test_path!("/b.pdf"));
    let entries = submenu(&tab_menu(&state, a), "diff.compare_with").expect("submenu");
    let start = |right: &str| Action::StartDiff {
        left: test_path!("/a.pdf").into(),
        right: right.into(),
    };
    assert_eq!(
        entries,
        vec![
            ("b.pdf".to_owned(), start(test_path!("/b.pdf")), true),
            ("c.pdf".to_owned(), start(test_path!("/c.pdf")), true),
        ]
    );

    // A comparison tab: its own title and tooltip, closeable, no compare submenu.
    dispatch(&mut state, start(test_path!("/b.pdf")), &ctx);
    let diff = state.focus.expect("comparison");
    let title = tab_title(&state, diff);
    assert!(
        title.contains("a.pdf") && title.contains("b.pdf"),
        "{title}"
    );
    assert_eq!(
        tab_tooltip(&state, diff).as_deref(),
        Some(
            format!(
                "{}\n{}",
                shown(test_path!("/a.pdf")),
                shown(test_path!("/b.pdf"))
            )
            .as_str()
        )
    );
    assert_eq!(
        window_title(&state, 0),
        tr("window.title").replace("{title}", &title)
    );
    let menu = tab_menu(&state, diff);
    assert!(submenu(&menu, "diff.compare_with").is_none());
    assert!(
        matches!(&menu[0], MenuItem::Entry(e) if e.enabled && e.action == Action::CloseTab(diff))
    );
    for _ in 0..2 {
        assert!(frame(&ctx, &mut state).is_empty());
    }
}

#[test]
fn the_move_to_window_submenu_lists_the_other_windows() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    let a = open(&mut state, &ctx, test_path!("/a.pdf"));
    // One window: no submenu.
    assert!(move_targets(&tab_menu(&state, a)).is_none());

    let b = open(&mut state, &ctx, test_path!("/b.pdf"));
    dispatch(&mut state, Action::DetachTab(b), &ctx);
    dispatch(&mut state, Action::NewWindow, &ctx);
    let (w2, w3) = (state.windows[1].id, state.windows[2].id);
    let main = state.main_window().id;

    let targets = move_targets(&tab_menu(&state, a)).expect("submenu");
    assert_eq!(
        targets,
        vec![
            (
                window_name(&state, 1),
                Action::MoveTab { tab: a, to: w2 },
                true
            ),
            (
                window_name(&state, 2),
                Action::MoveTab { tab: a, to: w3 },
                true
            ),
        ]
    );
    // The tab's own window is left out.
    let targets = move_targets(&tab_menu(&state, b)).expect("submenu");
    assert_eq!(
        targets
            .iter()
            .map(|(_, action, _)| action.clone())
            .collect::<Vec<_>>(),
        vec![
            Action::MoveTab { tab: b, to: main },
            Action::MoveTab { tab: b, to: w3 }
        ]
    );
    // The detach entry is in the tab menu.
    let menu = tab_menu(&state, a);
    assert!(menu.iter().any(|item| matches!(
        item,
        MenuItem::Entry(e) if e.action == Action::DetachTab(a) && e.enabled
    )));
    // A start page cannot move.
    let start = state.windows[2].dock.tabs()[0];
    let targets = move_targets(&tab_menu(&state, start)).expect("submenu");
    assert!(targets.iter().all(|(_, _, enabled)| !enabled));
}

#[test]
fn drawing_three_windows_draws_the_children_without_panicking() {
    let ctx = egui::Context::default();
    let (mut state, _, _) = two_windows(&ctx);
    dispatch(&mut state, Action::NewWindow, &ctx);
    for _ in 0..3 {
        let (queue, _) = frame_all(&ctx, &mut state, Vec::new(), true);
        assert!(queue.is_empty(), "nothing was clicked: {queue:?}");
    }
    // Headless, the children are egui windows inside the root, but they were laid out.
    for w in 0..3 {
        let rects = state.windows[w].dock.pane_rects();
        assert_eq!(rects.len(), 1);
        assert!(rects[0].0.is_positive(), "window {w}: {rects:?}");
    }
}

#[test]
fn a_shortcut_applies_to_the_focused_tab_of_the_window_that_has_the_keyboard() {
    let ctx = egui::Context::default();
    let (mut state, a, b) = two_windows(&ctx);
    assert_eq!(state.focus, Some(b), "detaching focused the moved tab");

    // The root window has the keyboard: Ctrl+W closes its tab, not the one in window 2.
    let (queue, _) = frame_all(
        &ctx,
        &mut state,
        vec![key(egui::Key::W, egui::Modifiers::CTRL)],
        true,
    );
    assert_eq!(queue, vec![Action::CloseTab(a)]);
    assert_eq!(state.focus, Some(a));
}

#[test]
fn no_window_with_the_keyboard_takes_no_shortcut() {
    let ctx = egui::Context::default();
    let (mut state, _, b) = two_windows(&ctx);
    let (queue, _) = frame_all(
        &ctx,
        &mut state,
        vec![key(egui::Key::W, egui::Modifiers::CTRL)],
        false,
    );
    assert!(queue.is_empty(), "{queue:?}");
    assert_eq!(state.focus, Some(b));
}

#[test]
fn a_shortcut_is_taken_once_per_frame() {
    let ctx = egui::Context::default();
    let (mut state, _, _) = two_windows(&ctx);
    dispatch(&mut state, Action::NewWindow, &ctx);
    // Embedded children share the root's input; still only one action comes out.
    let (queue, _) = frame_all(
        &ctx,
        &mut state,
        vec![key(
            egui::Key::N,
            egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
        )],
        true,
    );
    assert_eq!(queue, vec![Action::NewWindow]);
}

#[test]
fn the_root_title_is_sent_only_when_it_changes() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    let titles = |commands: Vec<ViewportCommand>| -> Vec<String> {
        commands
            .into_iter()
            .filter_map(|c| match c {
                ViewportCommand::Title(t) => Some(t),
                _ => None,
            })
            .collect()
    };
    let (_, first) = frame_all(&ctx, &mut state, Vec::new(), true);
    assert_eq!(titles(first), vec!["refdesk".to_owned()]);
    let (_, again) = frame_all(&ctx, &mut state, Vec::new(), true);
    assert!(titles(again).is_empty());
    open(&mut state, &ctx, test_path!("/a.pdf"));
    let (_, changed) = frame_all(&ctx, &mut state, Vec::new(), true);
    assert_eq!(titles(changed), vec![window_title(&state, 0)]);
}

#[test]
fn viewports_are_the_root_for_the_main_window_and_distinct_for_others() {
    let ctx = egui::Context::default();
    let (mut state, _, _) = two_windows(&ctx);
    dispatch(&mut state, Action::NewWindow, &ctx);
    let ids: Vec<ViewportId> = state
        .windows
        .iter()
        .map(|w| viewport_id(&state, w.id))
        .collect();
    assert_eq!(ids[0], ViewportId::ROOT);
    assert!(ids[1] != ViewportId::ROOT && ids[2] != ViewportId::ROOT);
    assert_ne!(ids[1], ids[2]);
}

#[test]
fn moving_a_tab_asks_its_new_window_to_come_forward() {
    // Headless, only the root viewport keeps commands (child viewports are never really
    // opened), so this moves a tab into the main window.
    let ctx = egui::Context::default();
    let (mut state, _, b) = two_windows(&ctx);
    let main = state.main_window().id;
    let output = ctx.run_ui(egui::RawInput::default(), |_ui| {
        dispatch(&mut state, Action::MoveTab { tab: b, to: main }, &ctx);
    });
    let commands = output
        .viewport_output
        .get(&ViewportId::ROOT)
        .map(|v| v.commands.clone())
        .unwrap_or_default();
    output.drop_without_applying_deltas();
    assert!(commands.contains(&ViewportCommand::Focus), "{commands:?}");
    assert_eq!(state.windows.len(), 1, "the emptied window closed");
}

#[test]
fn scroll_speed_rows_show_the_check_mark_only_on_the_current_speed() {
    let rows: Vec<String> = refdesk_core::scroll_speed_menu(2.5)
        .into_iter()
        .map(scroll_speed_row_text)
        .collect();
    assert_eq!(rows.iter().filter(|r| r.starts_with('✓')).count(), 1);
    assert!(rows.contains(&"✓ 2.5×".to_string()));
    assert!(
        rows.iter()
            .any(|r| r.ends_with(" 1×") && !r.starts_with('✓'))
    );
    // A value from the configuration file gets its own checked row.
    let odd: Vec<String> = refdesk_core::scroll_speed_menu(2.2)
        .into_iter()
        .map(scroll_speed_row_text)
        .collect();
    assert_eq!(odd.len(), rows.len() + 1);
    assert!(odd.contains(&"✓ 2.2×".to_string()));
}

#[test]
fn the_status_notice_goes_away_when_its_time_is_up() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    state.status_notice = Some(crate::state::StatusNotice {
        text: "x".into(),
        until: 5.0,
    });
    let frame_at = |time: f64, state: &mut AppState| {
        let input = egui::RawInput {
            time: Some(time),
            ..Default::default()
        };
        ctx.run_ui(input, |ui| {
            let rect = ui.max_rect();
            show_status_notice(ui, state, rect);
        })
        .drop_without_applying_deltas();
    };
    frame_at(1.0, &mut state);
    assert!(state.status_notice.is_some());
    frame_at(5.5, &mut state);
    assert!(state.status_notice.is_none());
}
