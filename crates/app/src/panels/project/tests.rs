use super::*;
use crate::action::{dispatch as app_dispatch, dispatch_queued};
use crate::panels::explorer::{
    MenuOn, WorkspaceView, header_title, menu_entries, menu_entries_for,
};
use crate::views::test_support::{Repaints, watch_repaints};
use refdesk_core::Paths;
use refdesk_core::testutil::PdfBuilder;
use std::sync::atomic::AtomicU32;

// --- helpers ---------------------------------------------------------------------------

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "refdesk-wp91-{}-{}-{name}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("temp dir");
        TempDir(crate::state::normalize_path(&path))
    }

    fn join(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn pdf(text: &str) -> Vec<u8> {
    PdfBuilder::new()
        .page(612.0, 792.0, |p| {
            p.text(72.0, 100.0, 12.0, text);
        })
        .build()
}

fn write(path: &Path, bytes: &[u8]) {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).expect("dirs");
    }
    std::fs::write(path, bytes).expect("write");
}

#[derive(Default)]
struct FakeChooser {
    pdfs: Mutex<Vec<PathBuf>>,
    folder: Mutex<Option<PathBuf>>,
    asked: Mutex<Vec<String>>,
}

impl Chooser for FakeChooser {
    fn pick_pdfs(&self, title: &str, _start: Option<&Path>) -> Vec<PathBuf> {
        self.asked.lock().expect("lock").push(title.to_owned());
        self.pdfs.lock().expect("lock").clone()
    }
    fn pick_folder(&self, title: &str, _start: Option<&Path>) -> Option<PathBuf> {
        self.asked.lock().expect("lock").push(title.to_owned());
        self.folder.lock().expect("lock").clone()
    }
}

#[derive(Default)]
struct FakeClipboard(Mutex<Vec<PathBuf>>);

impl FileClipboard for FakeClipboard {
    fn file_list(&self) -> Vec<PathBuf> {
        self.0.lock().expect("lock").clone()
    }
}

struct Env {
    ctx: egui::Context,
    repaints: Repaints,
    state: AppState,
    dir: TempDir,
    chooser: Arc<FakeChooser>,
    clipboard: Arc<FakeClipboard>,
}

impl Env {
    fn new(name: &str) -> Env {
        let dir = TempDir::new(name);
        let ctx = egui::Context::default();
        let repaints = watch_repaints(&ctx);
        let mut state = AppState::new();
        state.paths = Some(Paths::under(&dir.join("app")));
        let chooser = Arc::new(FakeChooser::default());
        let clipboard = Arc::new(FakeClipboard::default());
        state.project.services = ProjectServices {
            chooser: Arc::clone(&chooser) as Arc<dyn Chooser>,
            clipboard: Arc::clone(&clipboard) as Arc<dyn FileClipboard>,
        };
        Env {
            ctx,
            repaints,
            state,
            dir,
            chooser,
            clipboard,
        }
    }

    fn run(&mut self, action: Action) {
        app_dispatch(&mut self.state, action, &self.ctx);
        dispatch_queued(&mut self.state, &self.ctx);
    }

    fn project(&mut self, action: ProjectAction) {
        self.run(Action::Project(action));
    }

    /// Runs the app's per-frame work until `check` holds.
    fn settle(&mut self, what: &str, check: impl Fn(&AppState) -> bool) {
        let Env {
            ctx,
            repaints,
            state,
            ..
        } = self;
        repaints.wait_until(what, || {
            // egui passes on one repaint request per frame.
            ctx.run_ui(egui::RawInput::default(), |_| {})
                .drop_without_applying_deltas();
            tick(state, ctx);
            crate::panels::explorer::poll_workspace(state);
            dispatch_queued(state, ctx);
            check(state)
        });
    }

    /// A project called `name` at `<dir>/<rel>`, opened, with its first scan done.
    fn open_project(&mut self, rel: &str, name: &str) -> PathBuf {
        let root = self.dir.join(rel);
        Project::create_at(&root, name, 1_000).expect("project");
        self.run(Action::OpenFolder(root.clone()));
        self.settle("the first scan", |s| index_of(s).is_some());
        root
    }

    fn import_done(&mut self) {
        self.settle("the import", |s| {
            s.project.import.is_none() && s.project.queue.is_empty()
        });
    }

    fn has_file(&mut self, rel: &str) {
        let rel = PathBuf::from(rel);
        self.settle("the file in the explorer", |s| {
            index_of(s).is_some_and(|i| i.find(&rel).is_some())
        });
    }
}

fn index_of(state: &AppState) -> Option<Arc<refdesk_core::WorkspaceIndex>> {
    state.workspace.as_ref().and_then(|w| w.scan.index())
}

fn snapshot(state: &AppState) -> Option<Arc<ImportSnapshot>> {
    state.project.import.as_ref().map(|r| r.job.snapshot())
}

fn waiting_clash(state: &AppState) -> bool {
    snapshot(state).is_some_and(|s| matches!(s.state, ImportState::Waiting(_)))
}

fn pdf_tabs(state: &AppState) -> Vec<(TabId, PathBuf, bool)> {
    let mut out: Vec<(TabId, PathBuf, bool)> = state
        .tabs
        .iter()
        .filter_map(|(id, t)| match t {
            Tab::Pdf(p) => Some((id, state.docs.get(p.doc)?.path().to_path_buf(), p.preview)),
            _ => None,
        })
        .collect();
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

// --- pure decisions ---------------------------------------------------------------------

#[test]
fn the_location_follows_the_name_until_it_is_changed_by_hand() {
    let base = PathBuf::from("/home/u/Documents/refdesk");
    let mut d = NewProjectDialog::new(base.clone());
    assert_eq!(d.location, base.display().to_string());
    d.name = "Net / Specs".into();
    d.name_changed();
    assert_eq!(d.root(), base.join("Net  Specs"));
    d.location = "/data/mine".into();
    d.location_changed();
    d.name = "Other".into();
    d.name_changed();
    assert_eq!(d.root(), PathBuf::from("/data/mine"));
    // Choosing a folder with "Browse…" puts the project in it and follows the name again.
    d.set_base(PathBuf::from("/data"));
    assert_eq!(d.root(), PathBuf::from("/data/Other"));
    assert_eq!(default_location(&base, "..x"), base.join("x"));
}

#[test]
fn the_dialog_says_what_is_wrong_and_what_will_happen() {
    let loc = test_abs!("/p/Specs");
    let v = new_project_view("", loc, true, Some(&FolderState::Missing));
    assert_eq!(v.error.as_deref(), Some(tr("project.new.empty_name")));
    assert_eq!(v.button, CreateButton::Disabled);
    let v = new_project_view("...", test_abs!("/p"), true, Some(&FolderState::Missing));
    assert_eq!(v.error.as_deref(), Some(tr("project.new.unusable_name")));
    let v = new_project_view("Specs", "relative/x", false, Some(&FolderState::Missing));
    assert_eq!(v.error.as_deref(), Some(tr("project.new.bad_location")));
    let v = new_project_view("Specs", loc, true, None);
    assert_eq!(
        (v.note.as_deref(), v.button),
        (Some(tr("project.new.checking")), CreateButton::Disabled)
    );
    for state in [FolderState::Missing, FolderState::Empty] {
        let v = new_project_view("Specs", loc, true, Some(&state));
        assert_eq!(
            (v.error, v.note, v.button),
            (None, None, CreateButton::Create)
        );
    }
    let v = new_project_view("Specs", loc, true, Some(&FolderState::HasFiles(3)));
    assert_eq!(v.note, Some(tr("project.new.has_pdfs").replace("{n}", "3")));
    assert_eq!(v.button, CreateButton::Create);
    let v = new_project_view("Specs", loc, true, Some(&FolderState::HasFiles(0)));
    assert_eq!(v.note.as_deref(), Some(tr("project.new.existing")));
    let v = new_project_view("", loc, true, Some(&FolderState::Project("Old".into())));
    assert_eq!(v.button, CreateButton::Open);
    assert_eq!(
        v.note,
        Some(tr("project.new.is_project").replace("{}", "Old"))
    );
    let v = new_project_view("Specs", loc, true, Some(&FolderState::NotFolder));
    assert_eq!(v.error.as_deref(), Some(tr("project.new.not_folder")));
    assert_eq!(v.button, CreateButton::Disabled);
}

#[test]
fn folders_are_looked_at_for_the_dialog() {
    let dir = TempDir::new("probe");
    let no = AtomicBool::new(false);
    assert_eq!(
        probe_folder(&dir.join("missing"), &no),
        FolderState::Missing
    );
    std::fs::create_dir_all(dir.join("empty")).expect("dir");
    assert_eq!(probe_folder(&dir.join("empty"), &no), FolderState::Empty);
    write(&dir.join("full/a.pdf"), b"a");
    write(&dir.join("full/x/b.PDF"), b"b");
    write(&dir.join("full/notes.txt"), b"n");
    assert_eq!(
        probe_folder(&dir.join("full"), &no),
        FolderState::HasFiles(2)
    );
    write(&dir.join("other/notes.txt"), b"n");
    assert_eq!(
        probe_folder(&dir.join("other"), &no),
        FolderState::HasFiles(0)
    );
    write(&dir.join("file"), b"f");
    assert_eq!(probe_folder(&dir.join("file"), &no), FolderState::NotFolder);
    Project::create_at(&dir.join("proj"), "Old One", 1).expect("project");
    assert_eq!(
        probe_folder(&dir.join("proj"), &no),
        FolderState::Project("Old One".into())
    );
}

fn files(paths: &[(&str, u64)]) -> Vec<SurveyFile> {
    paths
        .iter()
        .map(|(p, size)| SurveyFile {
            rel: PathBuf::from(p),
            size: *size,
        })
        .collect()
}

#[test]
fn the_picker_starts_with_everything_checked_and_filters_by_path() {
    let mut list = PickList::new(&files(&[
        ("docs/spec/a.pdf", 100),
        ("docs/guide.pdf", 50),
        ("Other/B.pdf", 7),
    ]));
    assert!(list.rows.iter().all(|r| r.checked && !r.touched));
    assert_eq!(list.totals(), (3, 157));
    assert_eq!(*list.shown("SPEC"), vec![0]);
    assert_eq!(*list.shown(" docs "), vec![0, 1]);
    assert_eq!(*list.shown(""), vec![0, 1, 2]);
    // "Select none" and "Select all" only touch what the filter lets through.
    list.set_shown("docs", false);
    assert_eq!(
        list.rows.iter().map(|r| r.checked).collect::<Vec<_>>(),
        [false, false, true]
    );
    assert_eq!(list.totals(), (1, 7));
    list.set_shown("guide", true);
    assert_eq!(list.totals(), (2, 57));
    list.toggle(2);
    assert_eq!(list.totals(), (1, 50));
}

#[test]
fn already_there_unchecks_only_the_rows_left_alone() {
    let mut list = PickList::new(&files(&[("a.pdf", 1), ("b.pdf", 2), ("c.pdf", 3)]));
    list.toggle(1);
    list.toggle(1); // checked again, by hand
    let existing = HashMap::from([
        (0, PathBuf::from("have/a.pdf")),
        (1, PathBuf::from("have/b.pdf")),
    ]);
    list.apply_existing(&existing);
    assert_eq!(
        list.rows
            .iter()
            .map(|r| (r.checked, r.existing.is_some()))
            .collect::<Vec<_>>(),
        [(false, true), (true, true), (true, false)]
    );
    assert!(pick_row_name(&list.rows[0]).contains(tr("project.pick.already")));
    assert_eq!(
        pick_row_name(&list.rows[2]),
        tr("project.pick.row")
            .replace("{path}", "c.pdf")
            .replace("{size}", "3 B")
            .replace("{check}", tr("project.pick.checked"))
    );
}

#[test]
fn the_picker_targets_keep_or_flatten_the_sub_folders() {
    let list = PickList::new(&files(&[("x/a.pdf", 1), ("b.pdf", 2)]));
    let folder = Path::new("/src/Manuals");
    let keep = list.items(folder, Path::new("refs"), true);
    assert_eq!(
        keep,
        vec![
            ImportItem {
                source: PathBuf::from("/src/Manuals/x/a.pdf"),
                dest: PathBuf::from("refs/Manuals/x/a.pdf")
            },
            ImportItem {
                source: PathBuf::from("/src/Manuals/b.pdf"),
                dest: PathBuf::from("refs/Manuals/b.pdf")
            },
        ]
    );
    let flat = list.items(folder, Path::new(""), false);
    assert_eq!(
        flat.iter().map(|i| i.dest.clone()).collect::<Vec<_>>(),
        [PathBuf::from("a.pdf"), PathBuf::from("b.pdf")]
    );
}

#[test]
fn thousands_of_picker_rows_filter_quickly_and_the_result_is_kept() {
    let many: Vec<SurveyFile> = (0..20_000)
        .map(|i| SurveyFile {
            rel: PathBuf::from(format!("dir{}/doc{i}.pdf", i % 50)),
            size: 1,
        })
        .collect();
    let mut list = PickList::new(&many);
    let start = std::time::Instant::now();
    let shown = list.shown("dir7/");
    assert_eq!(shown.len(), 400);
    assert!(start.elapsed() < std::time::Duration::from_secs(2));
    // The same filter again is the same list, not a new one.
    assert!(Arc::ptr_eq(&shown, &list.shown("dir7/")));
    list.set_shown("dir7/", false);
    assert_eq!(list.totals().0, 19_600);
}

fn snap(results: Vec<ImportOutcome>, not_pdf: usize, state: ImportState) -> ImportSnapshot {
    ImportSnapshot {
        total: results.len(),
        done: results.len(),
        results: results
            .into_iter()
            .enumerate()
            .map(|(i, outcome)| refdesk_core::ImportResult {
                source: PathBuf::from(format!("/src/f{i}.pdf")),
                dest: PathBuf::from(format!("f{i}.pdf")),
                outcome,
            })
            .collect(),
        not_pdf,
        state,
        ..ImportSnapshot::default()
    }
}

#[test]
fn progress_texts_count_the_file_being_copied() {
    let mut s = ImportSnapshot::default();
    assert_eq!(progress_text(&s, 0), tr("project.import.starting"));
    s.total = 12;
    s.done = 2;
    s.current = Some(PathBuf::from("/src/spec.pdf"));
    let expected = tr("project.import.progress")
        .replace("{i}", "3")
        .replace("{n}", "12")
        .replace("{name}", "spec.pdf");
    assert_eq!(progress_text(&s, 0), expected);
    assert_eq!(
        progress_text(&s, 2),
        format!(
            "{expected}{}",
            tr("project.import.queued").replace("{n}", "2")
        )
    );
}

#[test]
fn result_texts_name_each_kind_of_outcome() {
    use ImportOutcome as O;
    let n = |key: &str, n: usize| tr(key).replace("{n}", &n.to_string());
    let all = snap(
        vec![
            O::Imported,
            O::Replaced,
            O::AlreadyThere {
                existing: PathBuf::from("have.pdf"),
            },
            O::Skipped(SkipReason::Declined),
            O::Failed("denied".into()),
        ],
        2,
        ImportState::Done,
    );
    assert_eq!(
        summary_text(&all),
        [
            n("project.import.done", 2),
            n("project.import.already", 1),
            n("project.import.skipped", 3),
            n("project.import.failed", 1)
        ]
        .join(", ")
    );
    let counts = ImportCounts::of(&all);
    assert!(counts.has_details());
    let lines = detail_lines(&all);
    assert_eq!(lines.len(), 4);
    assert!(lines[0].starts_with("f2.pdf — "));
    assert!(lines[2].contains("denied"));

    let clean = snap(vec![O::Imported; 9], 0, ImportState::Done);
    assert_eq!(summary_text(&clean), n("project.import.done", 9));
    assert!(!ImportCounts::of(&clean).has_details());
    // Images a Markdown document shows from outside its folder are named in the details.
    let mut outside = clean.clone();
    outside.images_outside = 2;
    assert!(ImportCounts::of(&outside).has_details());
    assert_eq!(
        detail_lines(&outside),
        vec![n("project.detail.images_outside", 2)]
    );
    let only_dupes = snap(
        vec![O::AlreadyThere {
            existing: PathBuf::from("x.pdf"),
        }],
        0,
        ImportState::Done,
    );
    assert_eq!(
        summary_text(&only_dupes),
        format!(
            "{}, {}",
            n("project.import.done", 0),
            n("project.import.already", 1)
        )
    );
    assert!(!ImportCounts::of(&only_dupes).has_details());
    let cancelled = snap(vec![O::Imported], 0, ImportState::Cancelled);
    assert_eq!(
        summary_text(&cancelled),
        tr("project.import.cancelled").replace("{}", &n("project.import.done", 1))
    );
}

#[test]
fn pasted_text_names_files_only_when_every_line_does() {
    let dir = TempDir::new("paste-text");
    write(&dir.join("a b.pdf"), b"a");
    write(&dir.join("c.pdf"), b"c");
    let a = dir.join("a b.pdf");
    let c = dir.join("c.pdf");
    let uri = format!("file://{}", a.display().to_string().replace(' ', "%20"));
    let text = format!("# copied\n{uri}\n{}\n\n", c.display());
    assert_eq!(paths_from_text(&text), vec![a.clone(), c.clone()]);
    // `file://localhost/tmp/…/c.pdf` on Linux, `file://localhost/C:/…/c.pdf` on Windows.
    let c_uri_path = c.display().to_string().replace('\\', "/");
    let slash = if c_uri_path.starts_with('/') { "" } else { "/" };
    assert_eq!(
        paths_from_text(&format!("file://localhost{slash}{c_uri_path}")),
        vec![c.clone()]
    );
    assert!(paths_from_text("hello world").is_empty());
    assert!(paths_from_text(&format!("{}\nnot a path", c.display())).is_empty());
    assert!(paths_from_text(&dir.join("gone.pdf").display().to_string()).is_empty());
    assert!(paths_from_text("").is_empty());
}

#[test]
fn pasted_uris_follow_the_link_rules_and_never_reach_another_computer() {
    let dir = TempDir::new("paste-uri");
    write(&dir.join("a b.pdf"), b"a");
    let a = dir.join("a b.pdf");
    // `file:///C:/…/a%20b.pdf` on Windows, `file:///tmp/…/a%20b.pdf` on Linux. The
    // temporary folder may come in the long form `\\?\C:\…`, which a URI does not have.
    let long = a.display().to_string();
    let plain = long.strip_prefix(r"\\?\").unwrap_or(&long);
    let slashed = plain.replace('\\', "/").replace(' ', "%20");
    let uri = format!("file:///{}", slashed.trim_start_matches('/'));
    assert_eq!(paths_from_text(&uri), vec![PathBuf::from(plain)]);
    for remote in [
        r"\\server\share\a.pdf",
        "//server/share/a.pdf",
        "file://server/share/a.pdf",
        "file:////server/share/a.pdf",
    ] {
        assert!(
            paths_from_text(&format!("{}\n{remote}", a.display())).is_empty(),
            "{remote}"
        );
    }
}

#[test]
fn names_typed_in_the_explorer_become_paths_next_to_the_old_ones() {
    let file = Path::new("specs/tcp.pdf");
    assert_eq!(rename_start_text(file, false), "tcp");
    assert_eq!(
        rename_target(file, " udp ", false),
        Ok(PathBuf::from("specs/udp.pdf"))
    );
    assert_eq!(
        rename_target(file, "udp.PDF", false),
        Ok(PathBuf::from("specs/udp.PDF"))
    );
    assert_eq!(rename_start_text(Path::new("specs"), true), "specs");
    assert_eq!(
        rename_target(Path::new("specs"), "rfc", true),
        Ok(PathBuf::from("rfc"))
    );
    for bad in ["", "  ", "a/b", ".hidden"] {
        assert!(rename_target(file, bad, false).is_err(), "{bad:?}");
        assert!(new_folder_target(Path::new(""), bad).is_err(), "{bad:?}");
    }
    assert_eq!(
        new_folder_target(Path::new("specs"), "drafts"),
        Ok(PathBuf::from("specs/drafts"))
    );
}

#[test]
fn names_follow_the_rules_of_this_system_with_a_reason() {
    let windows = platform::NameRules::CURRENT == platform::NameRules::Windows;
    let file = Path::new("specs/tcp.pdf");
    // The same names as before on Linux: anything but `/`, control characters and a
    // leading dot.
    for name in ["a:b", "CON", "nul", "x?", "end."] {
        assert_eq!(
            new_folder_target(Path::new(""), name).is_ok(),
            !windows,
            "{name}"
        );
        assert_eq!(rename_target(file, name, false).is_ok(), !windows, "{name}");
    }
    assert_eq!(
        new_folder_target(Path::new(""), "a/b"),
        Err(tr("project.name.invalid").to_owned())
    );
    assert_eq!(
        new_folder_target(Path::new(""), "a\u{7}b"),
        Err(tr("project.name.invalid").to_owned())
    );
    // Each problem has its own message.
    assert_eq!(
        name_problem_text(NameProblem::BadChar(':'), "a:b"),
        tr("project.name.bad_char").replace("{}", ":")
    );
    assert_eq!(
        name_problem_text(NameProblem::Reserved, "NUL"),
        tr("project.name.reserved").replace("{}", "NUL")
    );
    assert_eq!(
        name_problem_text(NameProblem::TrailingDotOrSpace, "a."),
        tr("project.name.trailing")
    );
    assert_eq!(
        name_problem_text(NameProblem::TooLong, "x"),
        tr("project.name.too_long")
    );
    if windows {
        assert_eq!(
            rename_target(file, "nul", false),
            Err(tr("project.name.reserved").replace("{}", "nul"))
        );
        assert_eq!(
            new_folder_target(Path::new(""), "a|b"),
            Err(tr("project.name.bad_char").replace("{}", "|"))
        );
        // A case-only rename is a rename.
        assert_eq!(
            rename_target(file, "TCP", false),
            Ok(PathBuf::from("specs/TCP.pdf"))
        );
    }
}

#[test]
fn project_only_menu_entries_are_listed_only_for_a_project() {
    let names = |on, project| -> Vec<&'static str> {
        let m = crate::panels::explorer::MenuContext {
            on,
            idx: None,
            path: PathBuf::new(),
            rel: PathBuf::new(),
            expanded: false,
            filtering: false,
            pick: None,
            current: None,
            window: crate::state::WindowId::MAIN,
        };
        menu_entries_for(on, project)
            .map(|e| (e.name)(&m))
            .collect()
    };
    for on in [MenuOn::File, MenuOn::Folder, MenuOn::Empty] {
        let m_names: Vec<&str> = {
            let m = crate::panels::explorer::MenuContext {
                on,
                idx: None,
                path: PathBuf::new(),
                rel: PathBuf::new(),
                expanded: false,
                filtering: false,
                pick: None,
                current: None,
                window: crate::state::WindowId::MAIN,
            };
            menu_entries(on).map(|e| (e.name)(&m)).collect()
        };
        let plain = names(on, false);
        assert_eq!(plain, m_names);
        let project_only = [
            "explorer.menu.import_here",
            "explorer.menu.import_folder",
            "explorer.menu.new_folder",
            "explorer.menu.rename",
            "explorer.menu.trash",
        ];
        assert!(plain.iter().all(|n| !project_only.contains(n)), "{on:?}");
        let with = names(on, true);
        assert!(with.len() > plain.len());
        assert_eq!(with[..plain.len()], plain[..]);
        for n in &with {
            for lang in [crate::i18n::Lang::Ko, crate::i18n::Lang::En] {
                assert!(crate::i18n::lookup(lang, n).is_some(), "{n}");
            }
        }
    }
    assert!(names(MenuOn::Folder, true).contains(&"explorer.menu.import_here"));
    assert!(names(MenuOn::File, true).contains(&"explorer.menu.trash"));
    assert!(names(MenuOn::Empty, true).contains(&"explorer.menu.import_folder"));
}

// --- opening projects -------------------------------------------------------------------

#[test]
fn a_project_folder_opens_as_a_project_and_a_plain_folder_as_before() {
    let mut env = Env::new("open");
    let root = env.open_project("proj", "Network Specs");
    let ws = env.state.workspace.as_ref().expect("workspace");
    assert_eq!(ws.root, root);
    assert_eq!(
        ws.project.as_ref().map(|p| p.name.as_str()),
        Some("Network Specs")
    );
    let view = WorkspaceView::of(ws);
    assert_eq!(
        header_title(Some(&view)),
        ("Network Specs".to_owned(), Some(root.display().to_string()))
    );
    assert_eq!(
        crate::windows::window_title(&env.state, 0),
        tr("window.title").replace("{title}", "Network Specs")
    );

    let plain = env.dir.join("plain");
    write(&plain.join("a.pdf"), &pdf("a"));
    env.run(Action::OpenFolder(plain.clone()));
    let ws = env.state.workspace.as_ref().expect("workspace");
    assert!(ws.project.is_none());
    assert_eq!(header_title(Some(&WorkspaceView::of(ws))).0, "plain");
    assert_eq!(crate::windows::window_title(&env.state, 0), "refdesk");
}

#[test]
fn the_project_comes_back_with_the_session_and_from_the_command_line() {
    let mut env = Env::new("session");
    let root = env.open_project("proj", "Kept");
    let session = crate::session::to_session(&env.state);
    let mut restored = AppState::new();
    crate::session::restore(&mut restored, &session, &env.ctx);
    let ws = restored.workspace.as_ref().expect("restored");
    assert_eq!(ws.root, root);
    assert_eq!(ws.project.as_ref().map(|p| p.name.as_str()), Some("Kept"));

    // `refdesk FOLDER` asks for the folder as an open target; the folder opens as the
    // workspace, so a project folder opens as the project.
    let cli = crate::cli::parse([std::ffi::OsString::from(root.clone())]);
    let crate::cli::Cli::Run {
        request: refdesk_core::IpcRequest::Open { targets, .. },
        ..
    } = cli
    else {
        panic!("not an open: {cli:?}");
    };
    assert_eq!(targets.len(), 1);
    let mut fresh = AppState::new();
    app_dispatch(
        &mut fresh,
        Action::OpenFolder(targets[0].path.clone()),
        &env.ctx,
    );
    assert_eq!(
        fresh
            .workspace
            .as_ref()
            .and_then(|w| w.project.as_ref())
            .map(|p| p.name.clone()),
        Some("Kept".into())
    );
}

#[test]
fn the_new_project_dialog_makes_the_project_and_opens_it() {
    let mut env = Env::new("create");
    let other = env.dir.join("other");
    write(&other.join("x.pdf"), &pdf("x"));
    env.run(Action::OpenFolder(other.clone()));
    env.project(ProjectAction::NewDialog);
    let dialog = env.state.project.new_dialog.as_mut().expect("dialog");
    assert_eq!(dialog.base, env.dir.join("app/projects"));
    dialog.name = "My Specs".into();
    dialog.name_changed();
    let root = dialog.root();
    assert_eq!(root, env.dir.join("app/projects/My Specs"));
    dialog.check(&env.ctx);
    env.settle("the folder check", |s| {
        s.project
            .new_dialog
            .as_ref()
            .is_some_and(|d| d.folder_state().is_some())
    });
    let dialog = env.state.project.new_dialog.as_ref().expect("dialog");
    assert_eq!(dialog.folder_state(), Some(FolderState::Missing));
    assert_eq!(dialog.view().button, CreateButton::Create);
    env.project(ProjectAction::Create {
        root: root.clone(),
        name: "My Specs".into(),
    });
    assert!(env.state.project.new_dialog.is_none());
    assert!(core_project::is_project(&root));
    let ws = env.state.workspace.as_ref().expect("workspace");
    assert_eq!(ws.root, root);
    assert_eq!(
        ws.project.as_ref().map(|p| p.name.as_str()),
        Some("My Specs")
    );

    // Making it again fails inside the dialog.
    env.project(ProjectAction::NewDialog);
    env.project(ProjectAction::Create {
        root,
        name: "Again".into(),
    });
    assert!(
        env.state
            .project
            .new_dialog
            .as_ref()
            .and_then(|d| d.failure.as_ref())
            .is_some()
    );
}

#[test]
fn opening_a_folder_that_is_not_a_project_asks_first() {
    let mut env = Env::new("prompt");
    let folder = env.dir.join("loose");
    write(&folder.join("a.pdf"), &pdf("a"));
    *env.chooser.folder.lock().expect("lock") = Some(folder.clone());
    env.project(ProjectAction::OpenDialog);
    env.settle("the question", |s| s.project.prompt.is_some());
    assert_eq!(env.state.project.prompt.as_deref(), Some(folder.as_path()));
    assert!(env.state.workspace.is_none());
    env.project(ProjectAction::Create {
        root: folder.clone(),
        name: "loose".into(),
    });
    assert!(env.state.project.prompt.is_none());
    assert!(has_project(&env.state));
    assert!(folder.join("a.pdf").is_file());
}

#[test]
fn the_open_folder_becomes_a_project_in_place_and_is_remembered_as_one() {
    let mut env = Env::new("in-place");
    let folder = env.dir.join("library");
    write(&folder.join("a.pdf"), &pdf("a"));
    env.run(Action::OpenFolder(folder.clone()));
    assert!(!has_project(&env.state));
    env.project(ProjectAction::Create {
        root: folder.clone(),
        name: "Library".into(),
    });
    assert_eq!(
        open_project(&env.state).map(|(r, p)| (r.to_path_buf(), p.name.clone())),
        Some((folder.clone(), "Library".to_owned()))
    );
    let recent = env.state.doc_db.recent_folders(1);
    assert_eq!(recent[0].path, folder);
    assert_eq!(recent[0].project.as_deref(), Some("Library"));
}

// --- importing ----------------------------------------------------------------------------

#[test]
fn importing_one_file_copies_it_shows_it_and_opens_a_preview_tab() {
    let mut env = Env::new("import-one");
    let root = env.open_project("proj", "P");
    let src = env.dir.join("src/one.pdf");
    write(&src, &pdf("one"));
    env.run(Action::ImportIntoProject {
        sources: vec![src.clone()],
        into: PathBuf::new(),
    });
    assert!(env.state.project.import.is_some());
    env.import_done();
    assert!(root.join("one.pdf").is_file());
    env.has_file("one.pdf");
    assert_eq!(
        pdf_tabs(&env.state),
        vec![(pdf_tabs(&env.state)[0].0, root.join("one.pdf"), true)]
    );
    let summary = env.state.project.summary.clone().expect("summary");
    assert_eq!(summary.text, tr("project.import.done").replace("{n}", "1"));
    assert!(!summary.has_details);
    assert!(src.is_file(), "the original stays");
}

#[test]
fn importing_several_files_chooses_the_first_in_the_explorer_without_opening_it() {
    let mut env = Env::new("import-many");
    let root = env.open_project("proj", "P");
    let a = env.dir.join("src/a.pdf");
    let b = env.dir.join("src/b.pdf");
    write(&a, &pdf("a"));
    write(&b, &pdf("b"));
    write(&env.dir.join("src/n.txt"), b"n");
    *env.chooser.pdfs.lock().expect("lock") = vec![a, b, env.dir.join("src/n.txt")];
    env.project(ProjectAction::ImportDialog {
        into: PathBuf::from("refs"),
    });
    env.settle("the import to start", |s| s.project.import.is_some());
    env.import_done();
    env.has_file("refs/b.pdf");
    assert!(root.join("refs/a.pdf").is_file());
    let index = index_of(&env.state).expect("index");
    let first = index.find(Path::new("refs/a.pdf")).expect("a");
    env.settle("the selection", |s| {
        s.windows[0].explorer.cursor() == Some(first)
    });
    assert!(pdf_tabs(&env.state).is_empty());
    let summary = env.state.project.summary.clone().expect("summary");
    assert!(summary.has_details);
    assert_eq!(summary.details.len(), 1);
    assert_eq!(
        env.state.windows[0].explorer.cursor_folder(),
        Some(PathBuf::from("refs"))
    );
    assert_eq!(import_target(&env.state), PathBuf::from("refs"));
}

fn clash(env: &mut Env, root: &Path) -> Vec<PathBuf> {
    write(&root.join("doc.pdf"), &pdf("old"));
    ["x", "y"]
        .iter()
        .map(|d| {
            let p = env.dir.join(&format!("{d}/doc.pdf"));
            write(&p, &pdf(d));
            p
        })
        .collect()
}

#[test]
fn a_clash_waits_for_the_dialog_and_apply_to_all_settles_the_rest() {
    for (choice, all, expected) in [
        (
            ConflictChoice::KeepBoth,
            true,
            vec!["doc (2).pdf", "doc (3).pdf"],
        ),
        (ConflictChoice::Skip, true, vec![]),
        (ConflictChoice::Replace, true, vec!["doc.pdf", "doc.pdf"]),
        (
            ConflictChoice::KeepBoth,
            false,
            vec!["doc (2).pdf", "doc (3).pdf"],
        ),
    ] {
        let mut env = Env::new("clash");
        let root = env.open_project("proj", "P");
        let sources = clash(&mut env, &root);
        env.run(Action::ImportIntoProject {
            sources,
            into: PathBuf::new(),
        });
        env.settle("the clash", waiting_clash);
        env.project(ProjectAction::Resolve { choice, all });
        if !all {
            env.settle("the second clash", |s| {
                waiting_clash(s) && snapshot(s).is_some_and(|x| x.done == 1)
            });
            env.project(ProjectAction::Resolve { choice, all: false });
        }
        env.import_done();
        let copied: Vec<String> = std::fs::read_dir(&root)
            .expect("dir")
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("doc ("))
            .collect();
        let mut copied = copied;
        copied.sort();
        let want: Vec<String> = expected
            .iter()
            .filter(|n| n.starts_with("doc ("))
            .map(|s| s.to_string())
            .collect();
        assert_eq!(copied, want, "{choice:?} {all}");
        if choice == ConflictChoice::Replace {
            assert_eq!(core_project::list_trash(&root).expect("trash").len(), 2);
        }
    }
}

#[test]
fn a_cancelled_import_says_so_and_imports_wait_in_a_queue() {
    let mut env = Env::new("cancel");
    let root = env.open_project("proj", "P");
    let sources = clash(&mut env, &root);
    let later = env.dir.join("later.pdf");
    write(&later, &pdf("later"));
    env.run(Action::ImportIntoProject {
        sources,
        into: PathBuf::new(),
    });
    env.settle("the clash", waiting_clash);
    env.run(Action::ImportIntoProject {
        sources: vec![later],
        into: PathBuf::new(),
    });
    assert_eq!(env.state.project.queue.len(), 1);
    let snap = snapshot(&env.state).expect("running");
    assert!(progress_text(&snap, 1).ends_with(&tr("project.import.queued").replace("{n}", "1")));
    env.project(ProjectAction::Cancel);
    // The cancelled one ends, then the waiting one runs.
    env.import_done();
    assert!(root.join("later.pdf").is_file());
    assert!(!root.join("doc (2).pdf").exists());
    assert_eq!(
        env.state.project.summary.as_ref().map(|s| s.text.clone()),
        Some(tr("project.import.done").replace("{n}", "1"))
    );
}

#[test]
fn without_a_project_importing_opens_the_files_instead() {
    let mut env = Env::new("no-project");
    let a = env.dir.join("a.pdf");
    write(&a, &pdf("a"));
    env.run(Action::ImportIntoProject {
        sources: vec![a.clone()],
        into: PathBuf::new(),
    });
    assert!(env.state.project.import.is_none());
    assert_eq!(pdf_tabs(&env.state).len(), 1);
    assert_eq!(pdf_tabs(&env.state)[0].1, a);
}

// --- pasting ------------------------------------------------------------------------------

#[test]
fn pasting_files_imports_them_into_the_chosen_folder() {
    let mut env = Env::new("paste");
    let root = env.open_project("proj", "P");
    write(&root.join("refs/old.pdf"), &pdf("old"));
    // The watcher may not be set up yet; scan by hand.
    env.run(Action::RefreshWorkspace);
    env.has_file("refs/old.pdf");
    let index = index_of(&env.state).expect("index");
    let old = index.find(Path::new("refs/old.pdf")).expect("old");
    env.state.windows[0]
        .explorer
        .select_path(&index, Path::new("refs/old.pdf"));
    assert_eq!(env.state.windows[0].explorer.cursor(), Some(old));
    let a = env.dir.join("a.pdf");
    write(&a, &pdf("a"));
    *env.clipboard.0.lock().expect("lock") = vec![a];
    env.project(ProjectAction::Paste { text: None });
    env.settle("the paste", |s| {
        s.project.import.is_some() || s.project.summary.is_some()
    });
    env.import_done();
    assert!(root.join("refs/a.pdf").is_file());
}

#[test]
fn pasting_nothing_does_nothing_and_text_paths_are_used_without_a_file_list() {
    let mut env = Env::new("paste-empty");
    let root = env.open_project("proj", "P");
    env.project(ProjectAction::Paste {
        text: Some("just some words".into()),
    });
    // The clipboard thread ends without an action; nothing starts.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while Arc::strong_count(&env.state.project.inbox) > 1 {
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    tick(&mut env.state, &env.ctx);
    assert!(env.state.actions.is_empty());
    assert!(env.state.project.import.is_none());

    let b = env.dir.join("b.pdf");
    write(&b, &pdf("b"));
    env.project(ProjectAction::Paste {
        text: Some(format!("{}\n", b.display())),
    });
    env.settle("the paste", |s| {
        s.project.import.is_some() || s.project.summary.is_some()
    });
    env.import_done();
    assert!(root.join("b.pdf").is_file());
}

#[test]
fn pasting_without_a_project_opens_tabs_or_the_folder() {
    let mut env = Env::new("paste-plain");
    let a = env.dir.join("a.pdf");
    write(&a, &pdf("a"));
    *env.clipboard.0.lock().expect("lock") = vec![a.clone()];
    env.project(ProjectAction::Paste { text: None });
    env.settle("the tab", |s| !pdf_tabs(s).is_empty());
    assert_eq!(pdf_tabs(&env.state)[0].1, a);

    let folder = env.dir.join("f");
    write(&folder.join("c.pdf"), &pdf("c"));
    env.project(ProjectAction::Pasted {
        files: vec![folder.clone()],
        into: PathBuf::new(),
    });
    assert_eq!(
        env.state.workspace.as_ref().map(|w| w.root.clone()),
        Some(folder)
    );
}

#[test]
fn ctrl_v_outside_a_text_field_becomes_a_paste_and_inside_one_types_text() {
    let ctx = egui::Context::default();
    let state = AppState::new();
    let field = egui::Id::unique("test-field");
    let mut text = String::new();
    let mut taken = Vec::new();
    let mut frame = |events: Vec<egui::Event>, focus: bool, text: &mut String| {
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| {
            taken.push(take_paste(ui.ctx(), &state));
            let r = ui.add(egui::TextEdit::singleline(text).id(field));
            if focus {
                r.request_focus();
            } else {
                r.surrender_focus();
            }
        })
        .drop_without_applying_deltas();
    };
    frame(Vec::new(), true, &mut text);
    frame(vec![egui::Event::Paste("typed".into())], true, &mut text);
    assert_eq!(text, "typed");
    frame(Vec::new(), false, &mut text);
    frame(vec![egui::Event::Paste("/x.pdf".into())], false, &mut text);
    assert_eq!(text, "typed");
    assert_eq!(
        taken,
        vec![
            None,
            None,
            None,
            Some(Action::Project(ProjectAction::Paste {
                text: Some("/x.pdf".into())
            }))
        ]
    );
}

#[test]
fn a_pasted_folder_opens_the_picker_and_only_the_checked_files_are_imported() {
    let mut env = Env::new("picker");
    let root = env.open_project("proj", "P");
    write(&root.join("have.pdf"), &pdf("same"));
    let folder = env.dir.join("Manuals");
    write(&folder.join("a.pdf"), &pdf("same"));
    write(&folder.join("sub/b.pdf"), &pdf("b"));
    write(&folder.join("sub/c.pdf"), &pdf("c"));
    write(&folder.join("x.txt"), b"x");
    let loose = env.dir.join("loose.pdf");
    write(&loose, &pdf("loose"));
    *env.clipboard.0.lock().expect("lock") = vec![folder.clone(), loose];
    env.project(ProjectAction::Paste { text: None });
    env.settle("the picker's list", |s| {
        s.project
            .picker
            .as_ref()
            .is_some_and(|p| p.list.is_some() && !p.checking)
    });
    // The loose file was imported at once.
    env.import_done();
    assert!(root.join("loose.pdf").is_file());

    let picker = env.state.project.picker.as_mut().expect("picker");
    let list = picker.list.as_mut().expect("list");
    let labels: Vec<(String, bool, bool)> = list
        .rows
        .iter()
        // `/` between folders whatever the system writes.
        .map(|r| (r.label.replace('\\', "/"), r.checked, r.existing.is_some()))
        .collect();
    assert_eq!(
        labels,
        vec![
            ("sub/b.pdf".into(), true, false),
            ("sub/c.pdf".into(), true, false),
            ("a.pdf".into(), false, true),
        ]
    );
    list.set_shown("c.pdf", false);
    let items = list.items(&picker.folder, &picker.into, picker.keep_structure);
    env.project(ProjectAction::ImportItems(items));
    env.project(ProjectAction::ClosePicker);
    env.import_done();
    assert!(root.join("Manuals/sub/b.pdf").is_file());
    assert!(!root.join("Manuals/sub/c.pdf").exists());
    assert!(!root.join("Manuals/a.pdf").exists());
    assert!(env.state.project.picker.is_none());
}

#[test]
fn import_from_folder_asks_for_the_folder_then_shows_the_picker() {
    let mut env = Env::new("from-folder");
    env.open_project("proj", "P");
    let folder = env.dir.join("in");
    write(&folder.join("a.pdf"), &pdf("a"));
    *env.chooser.folder.lock().expect("lock") = Some(folder.clone());
    let action = crate::commands::command("file.import_folder")
        .expect("command")
        .run(&env.state)
        .expect("enabled");
    env.run(action);
    env.settle("the picker", |s| {
        s.project.picker.as_ref().is_some_and(|p| p.list.is_some())
    });
    assert_eq!(
        env.state.project.picker.as_ref().map(|p| p.folder.clone()),
        Some(folder)
    );
}

// --- file management ------------------------------------------------------------------------

#[test]
fn folders_are_made_and_a_renamed_open_document_keeps_its_tab() {
    let mut env = Env::new("rename");
    let root = env.open_project("proj", "P");
    write(&root.join("a.pdf"), &pdf("a"));
    env.project(ProjectAction::NewFolder {
        rel: PathBuf::from("drafts"),
    });
    assert!(root.join("drafts").is_dir());

    env.run(Action::OpenFiles(vec![OpenTarget {
        path: root.join("a.pdf"),
        page: None,
    }]));
    let (tab, _, _) = pdf_tabs(&env.state)[0].clone();
    if let Some(Tab::Pdf(p)) = env.state.tabs.get_mut(tab) {
        p.view.anchor = refdesk_core::Location::new(0, 0.0, 120.0);
    }
    env.project(ProjectAction::Rename {
        from: PathBuf::from("a.pdf"),
        to: PathBuf::from("drafts/b.pdf"),
    });
    assert!(root.join("drafts/b.pdf").is_file());
    let tabs = pdf_tabs(&env.state);
    assert_eq!(tabs.len(), 1);
    assert_eq!(tabs[0].0, tab);
    assert_eq!(tabs[0].1, root.join("drafts/b.pdf"));
    assert_eq!(
        env.state.tabs.pdf(tab).map(|p| p.view.anchor),
        Some(refdesk_core::Location::new(0, 0.0, 120.0))
    );
    assert!(env.state.docs.find(&root.join("a.pdf")).is_none());

    // A name that is taken is refused and nothing moves.
    write(&root.join("c.pdf"), &pdf("c"));
    env.project(ProjectAction::Rename {
        from: PathBuf::from("c.pdf"),
        to: PathBuf::from("drafts/b.pdf"),
    });
    assert!(root.join("c.pdf").is_file());
}

#[test]
fn removing_from_the_project_closes_the_tab_and_the_trash_gives_it_back() {
    let mut env = Env::new("trash");
    let root = env.open_project("proj", "P");
    write(&root.join("x.pdf"), &pdf("x"));
    env.run(Action::OpenFiles(vec![OpenTarget {
        path: root.join("x.pdf"),
        page: None,
    }]));
    assert_eq!(pdf_tabs(&env.state).len(), 1);
    env.project(ProjectAction::AskTrash {
        rel: PathBuf::from("x.pdf"),
    });
    assert_eq!(
        env.state.project.confirm_trash,
        Some(PathBuf::from("x.pdf"))
    );
    env.project(ProjectAction::Trash {
        rel: PathBuf::from("x.pdf"),
    });
    assert!(env.state.project.confirm_trash.is_none());
    assert!(pdf_tabs(&env.state).is_empty());
    assert!(!root.join("x.pdf").exists());
    env.project(ProjectAction::ShowTrash);
    let entries = env.state.project.trash.clone().expect("trash list");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].rel_path, PathBuf::from("x.pdf"));
    env.project(ProjectAction::Restore(entries[0].id.clone()));
    assert!(root.join("x.pdf").is_file());
    assert_eq!(env.state.project.trash, Some(Vec::new()));
    env.has_file("x.pdf");
}

#[test]
fn a_new_folder_shows_in_the_explorer_at_once_and_is_chosen() {
    let mut env = Env::new("new-folder");
    env.open_project("proj", "P");
    env.project(ProjectAction::NewFolder {
        rel: PathBuf::from("drafts/deep"),
    });
    env.has_file("drafts/deep");
    let index = index_of(&env.state).expect("index");
    let deep = index.find(Path::new("drafts/deep")).expect("deep");
    env.settle("the selection", |s| {
        s.windows[0].explorer.cursor() == Some(deep)
    });
    assert_eq!(index.file_count(), 0, "folders are not counted as files");
    assert!(env.state.status_notice.is_none());
    assert_eq!(import_target(&env.state), PathBuf::from("drafts/deep"));

    // A plain folder still lists only the folders that hold PDFs.
    let plain = env.dir.join("plain");
    write(&plain.join("a.pdf"), &pdf("a"));
    std::fs::create_dir_all(plain.join("empty")).expect("dir");
    env.run(Action::OpenFolder(plain));
    env.settle("the plain scan", |s| index_of(s).is_some());
    let index = index_of(&env.state).expect("index");
    assert!(index.find(Path::new("empty")).is_none());
    assert_eq!(index.entries.len(), 1);
}

#[test]
fn importing_here_on_an_empty_folder_row_fills_it() {
    let mut env = Env::new("import-empty");
    let root = env.open_project("proj", "P");
    env.project(ProjectAction::NewFolder {
        rel: PathBuf::from("drafts"),
    });
    env.has_file("drafts");
    let index = index_of(&env.state).expect("index");
    let idx = index.find(Path::new("drafts")).expect("drafts");
    let m = crate::panels::explorer::MenuContext {
        on: MenuOn::Folder,
        idx: Some(idx),
        path: index.abs_path(idx),
        rel: PathBuf::from("drafts"),
        expanded: false,
        filtering: false,
        pick: None,
        current: None,
        window: crate::state::WindowId::MAIN,
    };
    let effect = menu_entries_for(MenuOn::Folder, true)
        .find(|e| (e.name)(&m) == "explorer.menu.import_here")
        .and_then(|e| (e.effect)(&m));
    let Some(crate::panels::explorer::MenuEffect::Queue(action)) = effect else {
        panic!("no import entry: {effect:?}");
    };
    assert_eq!(
        action,
        Action::Project(ProjectAction::ImportDialog {
            into: PathBuf::from("drafts")
        })
    );
    let x = env.dir.join("x.pdf");
    write(&x, &pdf("x"));
    *env.chooser.pdfs.lock().expect("lock") = vec![x];
    env.run(action);
    env.settle("the import to start", |s| {
        s.project.import.is_some() || s.project.summary.is_some()
    });
    env.import_done();
    assert!(root.join("drafts/x.pdf").is_file());
    env.has_file("drafts/x.pdf");
}

#[test]
fn renaming_the_project_changes_its_name_everywhere_but_not_its_folder() {
    let mut env = Env::new("rename-project");
    let rename = crate::commands::command("file.rename_project").expect("command");
    assert!(!(rename.enabled)(&env.state));
    let root = env.open_project("proj", "Old Name");
    let action = rename.run(&env.state).expect("enabled");
    env.run(action);
    assert_eq!(
        env.state.project.rename_project,
        Some(("Old Name".to_owned(), None))
    );
    env.project(ProjectAction::RenameProject("   ".into()));
    assert!(
        env.state
            .project
            .rename_project
            .as_ref()
            .is_some_and(|(_, e)| e.is_some())
    );
    env.project(ProjectAction::RenameProject("New Name".into()));
    assert!(env.state.project.rename_project.is_none());
    assert_eq!(Project::open(&root).expect("open").name(), "New Name");
    assert!(root.is_dir());
    let ws = env.state.workspace.as_ref().expect("workspace");
    assert_eq!(ws.root, root);
    assert_eq!(header_title(Some(&WorkspaceView::of(ws))).0, "New Name");
    assert_eq!(
        crate::windows::window_title(&env.state, 0),
        tr("window.title").replace("{title}", "New Name")
    );
    let page = crate::session::start_page(&mut env.state);
    assert_eq!(
        page.recent_projects
            .iter()
            .map(|p| (p.name.clone(), p.path.clone()))
            .collect::<Vec<_>>(),
        vec![("New Name".to_owned(), root)]
    );
}

// --- drawing and the accessibility tree ----------------------------------------------------

fn button_labels(env: &mut Env) -> Vec<String> {
    env.ctx.enable_accesskit();
    let mut queue = Vec::new();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1000.0, 700.0),
        )),
        ..Default::default()
    };
    let output = env.ctx.run_ui(input, |ui| {
        crate::windows::show_window(ui, &mut env.state, 0, &mut queue)
    });
    let update = output.platform_output.accesskit_update.clone();
    output.drop_without_applying_deltas();
    update
        .map(|u| u.nodes)
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, n)| {
            matches!(
                n.role(),
                egui::accesskit::Role::Button | egui::accesskit::Role::CheckBox
            )
        })
        .filter_map(|(_, n)| n.label().map(str::to_owned))
        .collect()
}

#[test]
fn an_empty_project_shows_how_to_import_and_the_header_has_the_import_button() {
    let mut env = Env::new("a11y");
    env.open_project("proj", "Empty One");
    let labels = button_labels(&mut env);
    assert!(
        labels.iter().any(|l| l == tr("explorer.import_first")),
        "{labels:?}"
    );
    assert!(
        labels.iter().any(|l| l == tr("explorer.import_button")),
        "{labels:?}"
    );

    // A plain folder has neither.
    let plain = env.dir.join("plain");
    write(&plain.join("a.pdf"), &pdf("a"));
    env.run(Action::OpenFolder(plain));
    env.settle("the scan", |s| index_of(s).is_some());
    let labels = button_labels(&mut env);
    assert!(
        !labels.iter().any(|l| l == tr("explorer.import_button")),
        "{labels:?}"
    );
}

#[test]
fn every_dialog_draws_and_names_its_buttons() {
    let mut env = Env::new("dialogs");
    let root = env.open_project("proj", "P");
    let sources = clash(&mut env, &root);
    env.run(Action::ImportIntoProject {
        sources,
        into: PathBuf::new(),
    });
    env.settle("the clash", waiting_clash);
    let labels = button_labels(&mut env);
    for key in [
        "project.conflict.replace",
        "project.conflict.keep_both",
        "project.conflict.skip",
        "project.import.cancel",
    ] {
        assert!(labels.iter().any(|l| l == tr(key)), "{key}: {labels:?}");
    }
    env.project(ProjectAction::Resolve {
        choice: ConflictChoice::Skip,
        all: true,
    });
    env.import_done();

    let folder = env.dir.join("pick");
    write(&folder.join("a.pdf"), &pdf("a"));
    env.project(ProjectAction::OpenPicker {
        folder,
        into: PathBuf::new(),
    });
    env.settle("the picker", |s| {
        s.project
            .picker
            .as_ref()
            .is_some_and(|p| p.list.is_some() && !p.checking)
    });
    env.project(ProjectAction::NewDialog);
    env.project(ProjectAction::AskTrash {
        rel: PathBuf::from("doc.pdf"),
    });
    env.project(ProjectAction::ShowTrash);
    env.state.project.prompt = Some(root.clone());
    env.project(ProjectAction::RenameProjectDialog);
    // A new egui window is measured, unseen, in its first frame.
    button_labels(&mut env);
    let labels = button_labels(&mut env);
    let row = tr("project.pick.row")
        .replace("{path}", "a.pdf")
        .replace(
            "{size}",
            &human_size(
                std::fs::metadata(env.dir.join("pick/a.pdf"))
                    .expect("meta")
                    .len(),
            ),
        )
        .replace("{check}", tr("project.pick.checked"));
    for want in [
        row,
        tr("project.pick.import").replace("{n}", "1"),
        tr("project.new.create").to_owned(),
        tr("project.new.browse").to_owned(),
        tr("project.trash.move").to_owned(),
        tr("project.trash.empty_button").to_owned(),
        tr("project.prompt.make").to_owned(),
        tr("project.prompt.folder").to_owned(),
        tr("project.rename.ok").to_owned(),
    ] {
        assert!(labels.contains(&want), "{want}: {labels:?}");
    }
}

// --- the start page and the commands --------------------------------------------------------

#[test]
fn the_start_page_lists_recent_projects_and_marks_the_gone_ones() {
    use egui_kittest::kittest::Queryable;
    let mut env = Env::new("start");
    let kept = env.open_project("kept", "Kept Project");
    let gone = env.open_project("gone", "Gone Project");
    let plain = env.dir.join("plain");
    write(&plain.join("a.pdf"), &pdf("a"));
    std::fs::remove_file(gone.join(core_project::PROJECT_FILE)).expect("remove");
    env.run(Action::OpenFolder(plain.clone()));
    let page = crate::session::start_page(&mut env.state);
    assert_eq!(
        page.recent_projects
            .iter()
            .map(|p| (p.name.clone(), p.path.clone(), p.exists))
            .collect::<Vec<_>>(),
        vec![
            ("Gone Project".to_owned(), gone, false),
            ("Kept Project".to_owned(), kept, true)
        ]
    );
    assert_eq!(page.recent_folders, vec![plain]);

    let mut harness = egui_kittest::Harness::new_ui_state(
        |ui, queue: &mut Vec<Action>| crate::views::start_page::show(ui, &page, queue),
        Vec::new(),
    );
    harness.run();
    harness.get_by_label("Kept Project").click();
    harness.run();
    harness.get_by_label(tr("start.new_project_button")).click();
    harness.run();
    assert_eq!(
        harness.state(),
        &vec![
            Action::Project(ProjectAction::Open(env.dir.join("kept"))),
            Action::Project(ProjectAction::NewDialog)
        ]
    );
}

#[test]
fn the_project_commands_are_in_the_file_menu_and_import_needs_a_project() {
    use crate::commands::{MenuGroup, command, in_menu};
    let file: Vec<&str> = in_menu(MenuGroup::File).map(|c| c.id).collect();
    let at = file
        .iter()
        .position(|id| *id == "file.close_folder")
        .expect("close");
    assert_eq!(
        file[at + 1..at + 7],
        [
            "file.new_project",
            "file.open_project",
            "file.import",
            "file.import_folder",
            "file.import_paste",
            "file.project_trash"
        ]
    );
    let import = command("file.import").expect("import");
    assert_eq!(
        import.shortcut,
        Some(egui::KeyboardShortcut::new(
            egui::Modifiers::CTRL.plus(egui::Modifiers::SHIFT),
            egui::Key::I
        ))
    );
    let mut env = Env::new("commands");
    assert!(!(import.enabled)(&env.state));
    assert!(!(command("file.project_trash").expect("trash").enabled)(
        &env.state
    ));
    assert!((command("file.new_project").expect("new").enabled)(
        &env.state
    ));
    env.open_project("proj", "P");
    assert!((import.enabled)(&env.state));
    assert_eq!(
        import.run(&env.state),
        Some(Action::Project(ProjectAction::ImportDialog {
            into: PathBuf::new()
        }))
    );
}
