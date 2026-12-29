use super::*;
use crate::action::{OpenTarget, dispatch};
use crate::task::Background;
use crate::views::test_support::{Repaints, watch_repaints};
use egui::accesskit::Role;
use egui::{KeyboardShortcut, Modifiers, Pos2, Rect, vec2};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// A launcher that records what it was asked to open, and fails when told to.
#[derive(Default)]
struct FakeOpener {
    opened: Mutex<Vec<String>>,
    fail: bool,
}

impl FolderOpener for FakeOpener {
    fn open_folder(&self, dir: &Path, ctx: &egui::Context) -> Opening {
        self.opened
            .lock()
            .expect("lock")
            .push(dir.display().to_string());
        let result = if self.fail {
            Err("no browser".to_owned())
        } else {
            Ok(())
        };
        Background::spawn("test-open", ctx, move || result)
    }
}

/// Runs a frame per repaint request until the launcher has answered for everything.
fn until_answered(ctx: &egui::Context, repaints: &Repaints, state: &mut AppState) {
    repaints.wait_until("the launcher", || {
        ctx.run_ui(egui::RawInput::default(), |_| {})
            .drop_without_applying_deltas();
        tick(state);
        state.help.opening.is_empty()
    });
}

fn with_opener(fail: bool) -> (AppState, Arc<FakeOpener>) {
    let mut state = AppState::new();
    let opener = Arc::new(FakeOpener {
        fail,
        ..FakeOpener::default()
    });
    state.help.opener = Arc::clone(&opener) as Arc<dyn FolderOpener>;
    (state, opener)
}

/// Draws window 0 once and returns every named node of the accessibility tree.
fn named_nodes(ctx: &egui::Context, state: &mut AppState) -> Vec<(Role, String, bool)> {
    ctx.enable_accesskit();
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 2400.0))),
        ..Default::default()
    };
    let mut queue = Vec::new();
    let output = ctx.run_ui(input, |ui| {
        crate::windows::show_window(ui, state, 0, &mut queue);
    });
    let update = output.platform_output.accesskit_update.clone();
    output.drop_without_applying_deltas();
    state.actions.append(&mut queue);
    update
        .map(|u| u.nodes)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(_, n)| {
            let name = n.label().or_else(|| n.value())?.to_owned();
            Some((n.role(), name, n.is_disabled()))
        })
        .collect()
}

fn has(nodes: &[(Role, String, bool)], name: &str) -> bool {
    nodes.iter().any(|(_, n, _)| n == name)
}

// --- the shortcut list ---------------------------------------------------------------

#[test]
fn shortcuts_are_written_with_the_character_on_the_key() {
    let s = |m, k| shortcut_label(&KeyboardShortcut::new(m, k));
    let ctrl_shift = Modifiers::CTRL.plus(Modifiers::SHIFT);
    assert_eq!(s(ctrl_shift, Key::O), "Ctrl+Shift+O");
    assert_eq!(s(Modifiers::ALT, Key::ArrowLeft), "Alt+←");
    assert_eq!(s(Modifiers::NONE, Key::F1), "F1");
    assert_eq!(s(Modifiers::CTRL, Key::Backslash), "Ctrl+\\");
    assert_eq!(s(Modifiers::CTRL, Key::Equals), "Ctrl+=");
    assert_eq!(s(Modifiers::NONE, Key::Quote), "'");
    assert_eq!(s(Modifiers::SHIFT, Key::F7), "Shift+F7");
}

#[test]
fn the_list_follows_the_menus_and_hides_commands_without_shortcuts() {
    for lang in [Lang::En, Lang::Ko] {
        let groups = shortcut_groups(lang, "", false);
        let menus: Vec<MenuGroup> = groups.iter().map(|g| g.menu).collect();
        let expected: Vec<MenuGroup> = MenuGroup::ALL
            .into_iter()
            .filter(|m| commands::in_menu(*m).any(|c| c.shortcut.is_some()))
            .collect();
        assert_eq!(menus, expected, "{lang:?}");
        for group in &groups {
            assert_eq!(
                group.title,
                lookup(lang, group.menu.name_key()).expect("title")
            );
            let table: Vec<&str> = commands::in_menu(group.menu)
                .filter(|c| c.shortcut.is_some())
                .map(|c| c.id)
                .collect();
            let listed: Vec<&str> = group.rows.iter().map(|r| r.id).collect();
            assert_eq!(listed, table, "menu order of {:?}", group.menu);
            assert!(group.rows.iter().all(|r| r.keys.is_some()));
        }
        // Every command with a shortcut is listed once.
        let total: usize = groups.iter().map(|g| g.rows.len()).sum();
        assert_eq!(
            total,
            COMMANDS.iter().filter(|c| c.shortcut.is_some()).count()
        );

        // "Show all" adds the others, with no keys.
        let all = shortcut_groups(lang, "", true);
        let total: usize = all.iter().map(|g| g.rows.len()).sum();
        assert_eq!(total, COMMANDS.len());
        let close_folder = all
            .iter()
            .flat_map(|g| &g.rows)
            .find(|r| r.id == "file.close_folder")
            .expect("listed");
        assert_eq!(close_folder.keys, None);
        assert!(
            !groups
                .iter()
                .flat_map(|g| &g.rows)
                .any(|r| r.id == "file.close_folder")
        );
    }
}

fn ids(groups: &[ShortcutGroup]) -> Vec<&'static str> {
    groups.iter().flat_map(|g| &g.rows).map(|r| r.id).collect()
}

#[test]
fn the_filter_matches_names_and_keys_in_both_languages() {
    // By name, ignoring case.
    let en = shortcut_groups(Lang::En, "open folder", false);
    assert_eq!(ids(&en), vec!["file.open_folder"]);
    assert_eq!(en[0].title, "File");
    let ko = shortcut_groups(Lang::Ko, "폴더 열기", false);
    assert_eq!(ids(&ko), vec!["file.open_folder"]);
    assert_eq!(ko[0].title, "파일");
    // By keys, ignoring case and spaces.
    for lang in [Lang::En, Lang::Ko] {
        assert_eq!(
            ids(&shortcut_groups(lang, "ctrl + shift + o", false)),
            vec!["file.open_folder"]
        );
        assert!(ids(&shortcut_groups(lang, "F1", false)).contains(&"help.shortcuts"));
    }
    // A name without a shortcut is found only with "show all".
    assert!(shortcut_groups(Lang::En, "close folder", false).is_empty());
    assert_eq!(
        ids(&shortcut_groups(Lang::En, "close folder", true)),
        vec!["file.close_folder"]
    );
    assert!(shortcut_groups(Lang::En, "no such command", true).is_empty());
}

#[test]
fn a_row_is_named_with_its_command_and_keys() {
    let row = shortcut_groups(Lang::En, "open file", false)
        .into_iter()
        .flat_map(|g| g.rows)
        .find(|r| r.id == "file.open")
        .expect("row");
    assert_eq!(row.accessible_name(), "Open File…: Ctrl+O");
}

// --- the guide ----------------------------------------------------------------------

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The part of a Markdown file between its shortcut markers.
fn marked_table(text: &str) -> Option<&str> {
    let begin = "<!-- shortcuts:begin -->\n";
    let start = text.find(begin)? + begin.len();
    let end = text[start..].find("<!-- shortcuts:end -->")? + start;
    Some(&text[start..end])
}

#[test]
fn the_guide_lists_the_shortcuts_of_the_command_table() {
    for (lang, dir) in [(Lang::En, "en"), (Lang::Ko, "ko")] {
        let path = repo().join(format!("docs/guide/{dir}/shortcuts.md"));
        let text = std::fs::read_to_string(&path).expect("shortcuts.md");
        let generated = shortcuts_markdown(lang);
        let table = marked_table(&text).expect("shortcut markers");
        assert!(
            table == generated,
            "{} is out of date. Replace the text between the markers with:\n{generated}",
            path.display()
        );
    }
}

/// The Markdown files whose links are checked: the guide and the two READMEs.
fn markdown_files() -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
            .expect("read dir")
            .map(|e| e.expect("entry").path())
            .collect();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|e| e == "md") {
                out.push(path);
            }
        }
    }
    let mut files = vec![repo().join("README.md"), repo().join("README.ko.md")];
    walk(&repo().join("docs/guide"), &mut files);
    files
}

/// The local targets of the links and pictures of a Markdown text: `[..](target)`,
/// `src="target"` and `href="target"`, outside code blocks, as (path, fragment). Web
/// addresses are left out; an in-page anchor has an empty path.
fn local_targets(text: &str) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    let mut fenced = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        let mut found = Vec::new();
        for (open, close) in [("](", ')'), ("src=\"", '"'), ("href=\"", '"')] {
            let mut rest = line;
            while let Some(at) = rest.find(open) {
                rest = &rest[at + open.len()..];
                let end = rest.find(close).unwrap_or(rest.len());
                found.push(rest[..end].to_owned());
                rest = &rest[end..];
            }
        }
        for target in found {
            let target = target.split_whitespace().next().unwrap_or("");
            if target.is_empty() || target.contains("://") || target.starts_with("mailto:") {
                continue;
            }
            let (path, fragment) = match target.split_once('#') {
                Some((path, fragment)) => (path, Some(fragment.to_owned())),
                None => (target, None),
            };
            out.push((path.to_owned(), fragment));
        }
    }
    out
}

/// The anchors GitHub gives the headings of a Markdown text: lower case, punctuation
/// dropped, spaces turned into `-`.
fn heading_anchors(text: &str) -> BTreeSet<String> {
    let mut fenced = false;
    let mut out = BTreeSet::new();
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        if fenced || !line.starts_with('#') {
            continue;
        }
        let title = line.trim_start_matches('#').trim();
        let slug: String = title
            .chars()
            .flat_map(char::to_lowercase)
            .filter(|c| c.is_alphanumeric() || *c == '-' || *c == '_' || *c == ' ')
            .map(|c| if c == ' ' { '-' } else { c })
            .collect();
        out.insert(slug);
    }
    out
}

#[test]
fn links_and_pictures_of_the_guide_and_readmes_point_at_files() {
    let mut broken = Vec::new();
    let mut checked = 0;
    for file in markdown_files() {
        let text = std::fs::read_to_string(&file).expect("read");
        let dir = file.parent().expect("parent");
        for (path, fragment) in local_targets(&text) {
            checked += 1;
            let target = if path.is_empty() {
                file.clone()
            } else {
                dir.join(&path)
            };
            if !target.exists() {
                broken.push(format!("{}: {path}", file.display()));
                continue;
            }
            if let Some(fragment) = fragment
                && target.extension().is_some_and(|e| e == "md")
            {
                let anchors = heading_anchors(&std::fs::read_to_string(&target).expect("read"));
                if !anchors.contains(&fragment) {
                    broken.push(format!("{}: {path}#{fragment}", file.display()));
                }
            }
        }
    }
    assert!(checked > 50, "only {checked} links found");
    assert!(broken.is_empty(), "broken links:\n{}", broken.join("\n"));
}

#[test]
fn heading_anchors_follow_github() {
    let anchors =
        heading_anchors("# A, b and c\n## All `[translate]` settings\n## 탭, 분할, 여러 창\n");
    assert!(anchors.contains("a-b-and-c"));
    assert!(anchors.contains("all-translate-settings"));
    assert!(anchors.contains("탭-분할-여러-창"));
}

#[test]
fn the_guide_has_the_same_pages_in_both_languages_linked_to_each_other() {
    let names = |dir: &str| -> BTreeSet<String> {
        std::fs::read_dir(repo().join("docs/guide").join(dir))
            .expect("guide dir")
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".md"))
            .collect()
    };
    let (en, ko) = (names("en"), names("ko"));
    assert_eq!(en, ko);
    for page in [
        "index.md",
        "getting-started.md",
        "reading.md",
        "search.md",
        "marks.md",
        "compare.md",
        "projects.md",
        "translation.md",
        "shortcuts.md",
        "settings.md",
        "command-line.md",
        "building.md",
    ] {
        assert!(en.contains(page), "{page} is missing");
    }
    for name in &en {
        for (from, to) in [("en", "ko"), ("ko", "en")] {
            let text = std::fs::read_to_string(repo().join(format!("docs/guide/{from}/{name}")))
                .expect("read");
            let first = text.lines().take(3).collect::<Vec<_>>().join("\n");
            assert!(
                first.contains(&format!("](../{to}/{name})")),
                "docs/guide/{from}/{name} does not start with a link to ../{to}/{name}"
            );
        }
    }
}

#[test]
fn the_online_guide_follows_the_interface_language() {
    assert!(user_guide_url(Lang::En).ends_with("/docs/guide/en/index.md"));
    assert!(user_guide_url(Lang::Ko).ends_with("/docs/guide/ko/index.md"));
    for lang in [Lang::En, Lang::Ko] {
        assert!(user_guide_url(lang).starts_with(REPO_URL));
        let page = user_guide_url(lang)
            .split("/blob/main/")
            .nth(1)
            .expect("path");
        assert!(repo().join(page).is_file(), "{page}");
    }
}

// --- the Help menu --------------------------------------------------------------------

#[test]
fn the_help_menu_is_last_and_lists_its_commands() {
    assert_eq!(MenuGroup::ALL.last(), Some(&MenuGroup::Help));
    let help: Vec<&str> = commands::in_menu(MenuGroup::Help).map(|c| c.id).collect();
    assert_eq!(
        help,
        vec![
            "help.getting_started",
            "help.shortcuts",
            "help.user_guide",
            "help.report_issue",
            "help.about"
        ]
    );
    let f1 = KeyboardShortcut::new(Modifiers::NONE, Key::F1);
    let with_f1: Vec<&str> = COMMANDS
        .iter()
        .filter(|c| c.all_shortcuts().any(|s| s == f1))
        .map(|c| c.id)
        .collect();
    assert_eq!(with_f1, vec!["help.shortcuts"]);
    for lang in [Lang::En, Lang::Ko] {
        assert!(lookup(lang, "menu.help").is_some());
    }
    // The palette finds them.
    let state = AppState::new();
    let items = crate::overlays::palette::command_items(&state, Lang::En, "shortcuts", &[]);
    assert_eq!(items.first().map(|i| i.command.id), Some("help.shortcuts"));
}

#[test]
fn a_help_page_opens_once() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    let show = |state: &mut AppState, page| {
        dispatch(state, Action::Help(HelpAction::Show(page)), &ctx);
    };
    show(&mut state, HelpPage::GettingStarted);
    let first = state.focus.expect("focus");
    assert!(matches!(
        state.tabs.get(first),
        Some(Tab::Help(h)) if h.page == HelpPage::GettingStarted
    ));
    // It took the start page's place.
    assert_eq!(state.main_window().dock.tabs(), vec![first]);
    dispatch(
        &mut state,
        Action::OpenFiles(vec![OpenTarget::parse(test_path!("/a.pdf"))]),
        &ctx,
    );
    assert_ne!(state.focus, Some(first));
    show(&mut state, HelpPage::GettingStarted);
    assert_eq!(state.focus, Some(first), "the open tab is shown again");
    assert_eq!(state.main_window().dock.tab_count(), 2);
    // The shortcut page is a tab of its own, also only once.
    show(&mut state, HelpPage::Shortcuts);
    let shortcuts = state.focus.expect("focus");
    assert_ne!(shortcuts, first);
    show(&mut state, HelpPage::Shortcuts);
    assert_eq!(state.focus, Some(shortcuts));
    assert_eq!(state.main_window().dock.tab_count(), 3);
    // F1 runs the command that shows it.
    assert_eq!(
        commands::command("help.shortcuts").and_then(|c| c.run(&state)),
        Some(Action::Help(HelpAction::Show(HelpPage::Shortcuts)))
    );
    // Help tabs close with the "Close Tab" command and are not saved.
    assert!(commands::command("tab.close").is_some_and(|c| (c.enabled)(&state)));
    dispatch(&mut state, Action::CloseTab(shortcuts), &ctx);
    assert!(find_page(&state, HelpPage::Shortcuts).is_none());
    let saved = crate::session::to_session(&state);
    assert_eq!(saved.tabs.len(), 1, "only the PDF tab is saved");
}

#[test]
fn the_user_guide_opens_in_the_interface_language() {
    let ctx = egui::Context::default();
    let repaints = watch_repaints(&ctx);
    let (mut state, opener) = with_opener(false);
    dispatch(&mut state, Action::Help(HelpAction::OpenUserGuide), &ctx);
    dispatch(&mut state, Action::Help(HelpAction::ReportIssue), &ctx);
    assert_eq!(
        *opener.opened.lock().expect("lock"),
        vec![
            user_guide_url(current_lang()).to_owned(),
            ISSUES_URL.to_owned()
        ]
    );
    until_answered(&ctx, &repaints, &mut state);
    assert!(state.actions.is_empty(), "nothing to report");
}

#[test]
fn an_address_that_cannot_be_opened_is_shown_in_the_status_bar() {
    let ctx = egui::Context::default();
    let repaints = watch_repaints(&ctx);
    let (mut state, opener) = with_opener(true);
    dispatch(&mut state, Action::Help(HelpAction::ReportIssue), &ctx);
    assert_eq!(opener.opened.lock().expect("lock").len(), 1);
    until_answered(&ctx, &repaints, &mut state);
    assert!(
        matches!(&state.actions[..], [Action::ShowNotice(text)] if text.contains(ISSUES_URL)),
        "{:?}",
        state.actions
    );
    // Reported once.
    state.actions.clear();
    tick(&mut state);
    assert!(state.actions.is_empty());
}

#[test]
fn about_shows_the_version_and_closes() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    dispatch(&mut state, Action::Help(HelpAction::ShowAbout), &ctx);
    assert!(state.help.about_open);
    let nodes = named_nodes(&ctx, &mut state);
    let version = tr("help.about.version").replace("{version}", VERSION);
    assert!(VERSION.split('.').count() == 3, "{VERSION}");
    assert!(has(&nodes, &version), "{nodes:?}");
    assert!(has(&nodes, REPO_URL));
    assert!(has(
        &nodes,
        &tr("help.about.license").replace("{license}", LICENSE)
    ));
    assert!(has(&nodes, tr("help.about.close")));
    dispatch(&mut state, Action::Help(HelpAction::CloseAbout), &ctx);
    assert!(!state.help.about_open);
    let nodes = named_nodes(&ctx, &mut state);
    assert!(!has(&nodes, &version));
}

// --- drawing --------------------------------------------------------------------------

#[test]
fn getting_started_shows_its_steps_and_buttons() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    dispatch(
        &mut state,
        Action::Help(HelpAction::Show(HelpPage::GettingStarted)),
        &ctx,
    );
    let nodes = named_nodes(&ctx, &mut state);
    for (i, step) in STEPS.iter().enumerate() {
        let title = format!("{}. {}", i + 1, tr(step.title_key));
        assert!(has(&nodes, &title), "{title} in {nodes:?}");
        if let Some(id) = step.command {
            let name = tr(commands::command(id).expect("command").name_key);
            assert!(
                nodes
                    .iter()
                    .any(|(role, n, _)| *role == Role::Button && n == name),
                "button {name}"
            );
        }
    }
    assert!(has(&nodes, tr("help.open_guide")));
    assert!(has(&nodes, tr("help.show_shortcuts")));
    assert!(has(&nodes, tr("help.tab.getting_started")), "tab title");
}

#[test]
fn a_step_button_runs_its_command() {
    let state = AppState::new();
    let page = getting_started(&state);
    let open = page.steps[0].button.as_ref().expect("button");
    assert_eq!(open.action, Some(Action::OpenFolderDialog));
    assert_eq!(open.keys.as_deref(), Some("Ctrl+Shift+O"));
    assert!(page.steps[2].button.is_none(), "links: nothing to click");
    assert!(
        page.shortcuts
            .iter()
            .any(|(name, keys)| *name == tr("cmd.help.shortcuts") && keys == "F1")
    );
}

#[test]
fn the_shortcut_page_lists_the_table_and_filters() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    dispatch(
        &mut state,
        Action::Help(HelpAction::Show(HelpPage::Shortcuts)),
        &ctx,
    );
    let open_file = format!("{}: Ctrl+O", tr("cmd.file.open"));
    let nodes = named_nodes(&ctx, &mut state);
    assert!(has(&nodes, &open_file), "{nodes:?}");
    assert!(has(&nodes, &format!("{}: F1", tr("cmd.help.shortcuts"))));
    assert!(has(&nodes, tr("help.shortcuts.filter_label")));
    assert!(has(&nodes, tr("help.shortcuts.show_all")));
    // Without a shortcut: hidden until "show all".
    assert!(!has(&nodes, tr("cmd.file.close_folder")));
    let tab = state.focus.expect("focus");
    let Some(Tab::Help(help)) = state.tabs.get_mut(tab) else {
        panic!("help tab");
    };
    help.show_all = true;
    let nodes = named_nodes(&ctx, &mut state);
    assert!(has(&nodes, tr("cmd.file.close_folder")));
    // The filter.
    let Some(Tab::Help(help)) = state.tabs.get_mut(tab) else {
        panic!("help tab");
    };
    help.filter = "F1".to_owned();
    let nodes = named_nodes(&ctx, &mut state);
    assert!(has(&nodes, &format!("{}: F1", tr("cmd.help.shortcuts"))));
    assert!(!has(&nodes, &open_file));
}

#[test]
fn the_start_page_invites_to_getting_started_only_on_the_first_run() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    let nodes = named_nodes(&ctx, &mut state);
    assert!(!has(&nodes, tr("start.first_run")));
    // The link is always there.
    assert!(
        nodes
            .iter()
            .any(|(role, n, _)| *role == Role::Link && n == tr("start.getting_started"))
    );
    state.first_run = true;
    let nodes = named_nodes(&ctx, &mut state);
    assert!(has(&nodes, tr("start.first_run")), "{nodes:?}");
    assert!(
        nodes
            .iter()
            .any(|(role, n, _)| *role == Role::Button && n == tr("start.first_run_button"))
    );
    // Once a document was opened, the start page lists it instead.
    state
        .doc_db
        .record_folder(Path::new(test_path!("/specs")), 100);
    let nodes = named_nodes(&ctx, &mut state);
    assert!(!has(&nodes, tr("start.first_run")));
}

#[test]
fn the_first_run_is_when_nothing_is_remembered() {
    use refdesk_core::{DocStateDb, Session};
    let empty = (DocStateDb::default(), Session::default());
    assert!(crate::session::is_first_run(&empty.0, &empty.1));
    let mut folders = DocStateDb::default();
    folders.record_folder(Path::new(test_path!("/specs")), 100);
    assert!(!crate::session::is_first_run(&folders, &Session::default()));
    let mut session = Session::default();
    session.tabs.insert(
        "t0".to_owned(),
        refdesk_core::SessionTab::Diff {
            left: PathBuf::from(test_path!("/a.pdf")),
            right: PathBuf::from(test_path!("/b.pdf")),
        },
    );
    assert!(!crate::session::is_first_run(
        &DocStateDb::default(),
        &session
    ));
}
