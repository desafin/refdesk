//! Projects in the app (WP-91, `docs/SPEC.md` §7.15): making and opening projects, importing
//! PDFs into them, and managing their files from the explorer.
//!
//! A project is a workspace folder with a project file (`docs/ARCHITECTURE.md` §4.15). There is
//! no separate "open project" state: every way of opening a workspace folder reads the project
//! file, and [`ProjectInfo`] sits in the workspace (`state::Workspace::project`).
//!
//! Every way to import from outside (the file chooser, the explorer's menu, pasting) ends in one
//! action, [`Action::ImportIntoProject`]. The folder picker's checked list ends in
//! [`ProjectAction::ImportItems`]. Imports run one at a time on a core [`ImportJob`]; further
//! requests wait in a queue. The file chooser and the clipboard sit behind traits
//! ([`ProjectServices`]) so tests can use fakes; both are only called on threads of their own
//! (R-1), and what they return comes back through an inbox that [`tick`] empties.
//!
//! The decisions (the new project dialog, the folder picker's list, the progress and result
//! texts, pasted text, rename targets) are plain functions tested without egui (R-10).

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use egui::{Align, Layout, RichText, Ui, UiBuilder, WidgetInfo};
use refdesk_core::platform::{self, NameProblem};
use refdesk_core::project::{self as core_project, TrashEntry, folder_name, is_document_name};
use refdesk_core::workspace::scan;
use refdesk_core::{
    ConflictChoice, ConflictPolicy, ImportItem, ImportJob, ImportOutcome, ImportSnapshot,
    ImportState, Project, ProjectError, ScanLimits, SkipReason, SourceSurvey, SurveyFile,
    SurveyState,
};

use crate::action::{self, Action, ExplorerOpen, OpenTarget};
use crate::i18n::tr;
use crate::state::{AppState, Tab, TabId};

// ---------------------------------------------------------------------------------------------
// The project of the workspace

/// What the app knows about the project of the open workspace folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectInfo {
    /// The project's name.
    pub name: String,
    /// What was wrong with the project file, if anything.
    pub warning: Option<String>,
}

impl ProjectInfo {
    /// Reads the project file of `root`; `None` when `root` is not a project. The file is small
    /// and read once when the folder is opened.
    pub fn read(root: &Path) -> Option<ProjectInfo> {
        if !core_project::is_project(root) {
            return None;
        }
        match Project::open(root) {
            Ok(p) => Some(ProjectInfo {
                name: p.name().to_owned(),
                warning: p.warning().map(str::to_owned),
            }),
            Err(e) => {
                log::warn!("cannot read the project at {}: {e}", root.display());
                let name = root.file_name().map_or_else(
                    || root.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                );
                Some(ProjectInfo {
                    name,
                    warning: Some(e.to_string()),
                })
            }
        }
    }
}

/// Whether `root` is a project folder (one look at the disk).
pub fn is_project_folder(root: &Path) -> bool {
    core_project::is_project(root)
}

/// The root and name of the open project, if the workspace is one.
pub fn open_project(state: &AppState) -> Option<(&Path, &ProjectInfo)> {
    let ws = state.workspace.as_ref()?;
    ws.project.as_ref().map(|p| (ws.root.as_path(), p))
}

/// A project is open (the workspace folder has a project file).
pub fn has_project(state: &AppState) -> bool {
    open_project(state).is_some()
}

/// The folder (below the project root) imports go to when nothing else is said: the folder
/// chosen in the explorer of the focused window (the folder of a chosen file), else the root.
pub fn import_target(state: &AppState) -> PathBuf {
    state
        .focused_window()
        .explorer
        .cursor_folder()
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------------------------
// The outside world

/// The file chooser. Its methods block until the user is done; the app calls them on threads of
/// their own. Tests use a fake that answers at once.
pub trait Chooser: Send + Sync {
    /// Lets the user pick any number of PDF files; empty when cancelled.
    fn pick_pdfs(&self, title: &str, start: Option<&Path>) -> Vec<PathBuf>;
    /// Lets the user pick a folder; `None` when cancelled.
    fn pick_folder(&self, title: &str, start: Option<&Path>) -> Option<PathBuf>;
}

/// The files on the clipboard (copied in a file manager). Blocking; called on a thread of its
/// own. Tests use a fake.
pub trait FileClipboard: Send + Sync {
    /// The files on the clipboard; empty when there are none.
    fn file_list(&self) -> Vec<PathBuf>;
}

/// The XDG desktop portal's file chooser, through `rfd`.
struct RfdChooser;

impl Chooser for RfdChooser {
    fn pick_pdfs(&self, title: &str, start: Option<&Path>) -> Vec<PathBuf> {
        let mut dialog = rfd::FileDialog::new()
            .set_title(title)
            .add_filter(tr("dialog.filter"), crate::app::DOCUMENT_EXTENSIONS);
        if let Some(dir) = start.filter(|d| d.is_dir()) {
            dialog = dialog.set_directory(dir);
        }
        dialog.pick_files().unwrap_or_default()
    }

    fn pick_folder(&self, title: &str, start: Option<&Path>) -> Option<PathBuf> {
        let mut dialog = rfd::FileDialog::new().set_title(title);
        if let Some(dir) = start.filter(|d| d.is_dir()) {
            dialog = dialog.set_directory(dir);
        }
        dialog.pick_folder()
    }
}

/// The system clipboard's file list, through `arboard` (`text/uri-list`).
struct ArboardFiles;

impl FileClipboard for ArboardFiles {
    fn file_list(&self) -> Vec<PathBuf> {
        match arboard::Clipboard::new() {
            Ok(mut clipboard) => clipboard.get().file_list().unwrap_or_default(),
            Err(e) => {
                log::debug!("no clipboard: {e}");
                Vec::new()
            }
        }
    }
}

/// How the project features reach the file chooser and the clipboard.
#[derive(Clone)]
pub struct ProjectServices {
    /// The file chooser.
    pub chooser: Arc<dyn Chooser>,
    /// The clipboard's file list.
    pub clipboard: Arc<dyn FileClipboard>,
}

impl Default for ProjectServices {
    fn default() -> Self {
        ProjectServices {
            chooser: Arc::new(RfdChooser),
            clipboard: Arc::new(ArboardFiles),
        }
    }
}

impl std::fmt::Debug for ProjectServices {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ProjectServices")
    }
}

/// The files named by pasted text: one per line, as an absolute path or a `file://` URI, each
/// of which must exist. Empty unless every non-empty line names a file or folder (so pasting a
/// sentence does nothing). URIs follow the link rules ([`refdesk_core::link::file_path_of`]:
/// `file:///C:/a` is `C:\a` on Windows), and a line naming a file on another computer
/// ([`refdesk_core::platform::is_remote`]) makes it empty without anything being touched.
/// Reads the disk; call it off the UI thread.
pub fn paths_from_text(text: &str) -> Vec<PathBuf> {
    use refdesk_core::platform::{self, PathStyle};
    let mut out = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if line.starts_with('#') {
            continue; // a comment line of text/uri-list
        }
        let path = if line.starts_with("file://") {
            // `file:///a/b` or `file://localhost/a/b`
            match refdesk_core::link::file_path_of(line, PathStyle::CURRENT)
                .and_then(platform::os_string_from_bytes)
            {
                Some(path) => PathBuf::from(path),
                None => return Vec::new(),
            }
        } else {
            PathBuf::from(line)
        };
        if platform::is_remote(&path)
            || !path.is_absolute()
            || std::fs::symlink_metadata(&path).is_err()
        {
            return Vec::new();
        }
        out.push(path);
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Actions

/// What the project features ask `dispatch` for (besides [`Action::ImportIntoProject`]).
#[derive(Clone, Debug, PartialEq)]
pub enum ProjectAction {
    /// Show the new project dialog (PROJ-1).
    NewDialog,
    /// Close the new project dialog.
    CloseNewDialog,
    /// Let the user choose the folder new projects are made in, for the dialog.
    BrowseLocation,
    /// The folder chosen for the dialog: the project goes into it.
    SetLocationBase(PathBuf),
    /// Make the project and open it.
    Create {
        /// The project's folder.
        root: PathBuf,
        /// Its name.
        name: String,
    },
    /// Ask for a folder to open as a project (PROJ-4).
    OpenDialog,
    /// Open this folder as a project: at once when it is one, else after asking.
    Open(PathBuf),
    /// Close the "not a project" question.
    ClosePrompt,
    /// Ask for PDF files to import into the folder `into` of the project (PROJ-2).
    ImportDialog {
        /// The target folder below the project root.
        into: PathBuf,
    },
    /// Ask for a folder whose PDFs are picked to be imported into `into`.
    ImportFolderDialog {
        /// The target folder below the project root.
        into: PathBuf,
    },
    /// Show the picker for the PDFs below `folder`, to import into `into`.
    OpenPicker {
        /// The folder to import from.
        folder: PathBuf,
        /// The target folder below the project root.
        into: PathBuf,
    },
    /// Close the picker.
    ClosePicker,
    /// Import these files, each to its own target (the picker's checked rows).
    ImportItems(Vec<ImportItem>),
    /// Read the clipboard's files (Ctrl+V outside a text field); `text` is the text egui
    /// delivered with the paste, used when the clipboard has no file list.
    Paste {
        /// The pasted text, if any.
        text: Option<String>,
    },
    /// The clipboard's files have been read.
    Pasted {
        /// The files and folders.
        files: Vec<PathBuf>,
        /// The target folder below the project root.
        into: PathBuf,
    },
    /// Cancel the running import.
    Cancel,
    /// Settle the name clash the import waits on.
    Resolve {
        /// What to do.
        choice: ConflictChoice,
        /// Do the same for the clashes after it.
        all: bool,
    },
    /// Show the list of what the last import did not copy.
    ShowDetails,
    /// Close that list.
    CloseDetails,
    /// Make the folder `rel` in the project (PROJ-5).
    NewFolder {
        /// The new folder below the project root.
        rel: PathBuf,
    },
    /// Rename `from` to `to`, both below the project root. Open documents follow.
    Rename {
        /// The old path below the root.
        from: PathBuf,
        /// The new path below the root.
        to: PathBuf,
    },
    /// Ask whether to move `rel` to the project's trash.
    AskTrash {
        /// The file or folder below the project root.
        rel: PathBuf,
    },
    /// Close that question.
    CancelTrash,
    /// Move `rel` to the project's trash, closing its tabs.
    Trash {
        /// The file or folder below the project root.
        rel: PathBuf,
    },
    /// Show the project's trash.
    ShowTrash,
    /// Close the trash dialog.
    CloseTrash,
    /// Put an item of the trash back.
    Restore(String),
    /// Delete everything in the trash.
    EmptyTrash,
    /// Show the dialog that renames the open project.
    RenameProjectDialog,
    /// Close that dialog.
    CloseRenameProject,
    /// Rename the open project (not its folder).
    RenameProject(String),
}

// ---------------------------------------------------------------------------------------------
// The new project dialog

/// What the folder of a new project looks like now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FolderState {
    /// It does not exist yet.
    Missing,
    /// It exists and is empty.
    Empty,
    /// It exists, has things in it, and this many PDFs below it.
    HasFiles(usize),
    /// It already is a project with this name.
    Project(String),
    /// Something that is not a folder is there.
    NotFolder,
}

/// Looks at `path` for the dialog. Reads the disk (a scan of the folder); call it off the UI
/// thread.
pub fn probe_folder(path: &Path, cancel: &AtomicBool) -> FolderState {
    match std::fs::metadata(path) {
        Err(_) => return FolderState::Missing,
        Ok(meta) if !meta.is_dir() => return FolderState::NotFolder,
        Ok(_) => {}
    }
    if core_project::is_project(path) {
        let name = ProjectInfo::read(path).map(|p| p.name).unwrap_or_default();
        return FolderState::Project(name);
    }
    let empty = std::fs::read_dir(path).map_or(true, |mut d| d.next().is_none());
    if empty {
        return FolderState::Empty;
    }
    let pdfs = scan(path, &ScanLimits::default(), cancel).map_or(0, |i| i.file_count());
    FolderState::HasFiles(pdfs)
}

/// The main button of the new project dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreateButton {
    /// "Create", possible.
    Create,
    /// "Open": the folder already is a project.
    Open,
    /// "Create", not possible now.
    Disabled,
}

/// What the new project dialog shows for its fields: an error, a note and the main button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewProjectView {
    /// Why the project cannot be made.
    pub error: Option<String>,
    /// What will happen.
    pub note: Option<String>,
    /// The main button.
    pub button: CreateButton,
}

/// The location that follows the name: `base/<folder name of name>`.
pub fn default_location(base: &Path, name: &str) -> PathBuf {
    base.join(folder_name(name))
}

/// Decides what the dialog shows for `name`, `location` (which `follows_name` unless it was
/// changed by hand) and what is known about the folder there (`None` while it is being looked
/// at).
pub fn new_project_view(
    name: &str,
    location: &str,
    follows_name: bool,
    folder: Option<&FolderState>,
) -> NewProjectView {
    let view = |error: Option<String>, note: Option<String>, button| NewProjectView {
        error,
        note,
        button,
    };
    let location = location.trim();
    if let Some(FolderState::Project(existing)) = folder {
        return view(
            None,
            Some(tr("project.new.is_project").replace("{}", existing)),
            CreateButton::Open,
        );
    }
    if name.trim().is_empty() {
        return view(
            Some(tr("project.new.empty_name").to_owned()),
            None,
            CreateButton::Disabled,
        );
    }
    if follows_name && folder_name(name).is_empty() {
        return view(
            Some(tr("project.new.unusable_name").to_owned()),
            None,
            CreateButton::Disabled,
        );
    }
    let path = Path::new(location);
    if location.is_empty() || !path.is_absolute() {
        return view(
            Some(tr("project.new.bad_location").to_owned()),
            None,
            CreateButton::Disabled,
        );
    }
    if path
        .file_name()
        .is_none_or(|n| folder_name(&n.to_string_lossy()).is_empty())
    {
        return view(
            Some(tr("project.new.unusable_name").to_owned()),
            None,
            CreateButton::Disabled,
        );
    }
    // A folder typed by hand must have a name the system takes (on Windows no `CON`, no dot at
    // the end …; PORT-8).
    if let Some(name) = path.file_name().map(|n| n.to_string_lossy())
        && let Err(problem) = platform::check_file_name(&name)
    {
        return view(
            Some(name_problem_text(problem, &name)),
            None,
            CreateButton::Disabled,
        );
    }
    match folder {
        None => view(
            None,
            Some(tr("project.new.checking").to_owned()),
            CreateButton::Disabled,
        ),
        Some(FolderState::NotFolder) => view(
            Some(tr("project.new.not_folder").to_owned()),
            None,
            CreateButton::Disabled,
        ),
        Some(FolderState::Missing | FolderState::Empty) => view(None, None, CreateButton::Create),
        Some(FolderState::HasFiles(0)) => view(
            None,
            Some(tr("project.new.existing").to_owned()),
            CreateButton::Create,
        ),
        Some(FolderState::HasFiles(n)) => view(
            None,
            Some(tr("project.new.has_pdfs").replace("{n}", &n.to_string())),
            CreateButton::Create,
        ),
        Some(FolderState::Project(_)) => view(None, None, CreateButton::Open),
    }
}

/// A look at a folder for the dialog, on a thread of its own.
struct FolderProbe {
    path: PathBuf,
    result: Arc<Mutex<Option<FolderState>>>,
    cancel: Arc<AtomicBool>,
}

impl Drop for FolderProbe {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl FolderProbe {
    fn start(path: PathBuf, ctx: &egui::Context) -> FolderProbe {
        let result = Arc::new(Mutex::new(None));
        let cancel = Arc::new(AtomicBool::new(false));
        let (slot, stop, dir, ctx) = (
            Arc::clone(&result),
            Arc::clone(&cancel),
            path.clone(),
            ctx.clone(),
        );
        let spawned = std::thread::Builder::new()
            .name("refdesk-project-probe".into())
            .spawn(move || {
                let state = probe_folder(&dir, &stop);
                if !stop.load(Ordering::Relaxed) {
                    *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(state);
                    ctx.request_repaint();
                }
            });
        if let Err(e) = spawned {
            log::warn!("cannot look at {}: {e}", path.display());
            *result.lock().unwrap_or_else(PoisonError::into_inner) = Some(FolderState::Missing);
        }
        FolderProbe {
            path,
            result,
            cancel,
        }
    }

    fn state(&self) -> Option<FolderState> {
        self.result
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// The new project dialog (PROJ-1).
pub struct NewProjectDialog {
    /// The name field.
    pub name: String,
    /// The location field: the project's folder.
    pub location: String,
    /// The location was changed by hand; it no longer follows the name.
    pub location_edited: bool,
    /// The folder the location follows the name in.
    pub base: PathBuf,
    /// Why making the project failed, from the last try.
    pub failure: Option<String>,
    probe: Option<FolderProbe>,
}

impl std::fmt::Debug for NewProjectDialog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewProjectDialog")
            .field("name", &self.name)
            .field("location", &self.location)
            .finish_non_exhaustive()
    }
}

impl NewProjectDialog {
    /// A dialog with an empty name whose location follows the name below `base`.
    pub fn new(base: PathBuf) -> NewProjectDialog {
        NewProjectDialog {
            location: path_text(&base),
            name: String::new(),
            location_edited: false,
            base,
            failure: None,
            probe: None,
        }
    }

    /// The name changed: the location follows unless it was changed by hand.
    pub fn name_changed(&mut self) {
        if !self.location_edited {
            self.location = path_text(&default_location(&self.base, &self.name));
        }
        self.failure = None;
    }

    /// The location was changed by hand.
    pub fn location_changed(&mut self) {
        self.location_edited = true;
        self.failure = None;
    }

    /// A folder was chosen with "Browse…": the project goes into it, and the location follows
    /// the name again.
    pub fn set_base(&mut self, base: PathBuf) {
        self.base = base;
        self.location_edited = false;
        self.name_changed();
    }

    /// The project's folder as typed.
    pub fn root(&self) -> PathBuf {
        PathBuf::from(self.location.trim())
    }

    /// Starts looking at the location when it changed. Called every frame the dialog shows.
    pub fn check(&mut self, ctx: &egui::Context) {
        let root = self.root();
        if !root.is_absolute() {
            self.probe = None;
            return;
        }
        if self.probe.as_ref().is_none_or(|p| p.path != root) {
            self.probe = Some(FolderProbe::start(root, ctx));
        }
    }

    /// What is known about the folder at the location.
    pub fn folder_state(&self) -> Option<FolderState> {
        self.probe
            .as_ref()
            .filter(|p| p.path == self.root())
            .and_then(FolderProbe::state)
    }

    /// What the dialog shows now.
    pub fn view(&self) -> NewProjectView {
        let mut view = new_project_view(
            &self.name,
            &self.location,
            !self.location_edited,
            self.folder_state().as_ref(),
        );
        if let Some(failure) = &self.failure {
            view.error = Some(failure.clone());
        }
        view
    }
}

fn path_text(path: &Path) -> String {
    path.display().to_string()
}

// ---------------------------------------------------------------------------------------------
// The folder picker ("Import from Folder…")

/// One PDF of the picker's list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickRow {
    /// The path below the picked folder.
    pub rel: PathBuf,
    /// `rel` for display.
    pub label: String,
    /// `rel` folded to lower case, for the filter.
    folded: String,
    /// Size in bytes.
    pub size: u64,
    /// It will be imported.
    pub checked: bool,
    /// The user changed its check by hand; "already there" leaves it alone.
    pub touched: bool,
    /// The project file with the same content, once that is known.
    pub existing: Option<PathBuf>,
}

/// The rows of the picker and their checks. Plain data: the drawing only reads and toggles.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PickList {
    /// The rows, in the order of the scan.
    pub rows: Vec<PickRow>,
    /// The filter the cached `shown` list is for, and the list.
    cache: Option<(String, Arc<Vec<usize>>)>,
}

impl PickList {
    /// A list of `files`, all checked.
    pub fn new(files: &[SurveyFile]) -> PickList {
        PickList {
            rows: files
                .iter()
                .map(|f| {
                    let label = f.rel.display().to_string();
                    PickRow {
                        folded: label.to_lowercase(),
                        label,
                        rel: f.rel.clone(),
                        size: f.size,
                        checked: true,
                        touched: false,
                        existing: None,
                    }
                })
                .collect(),
            cache: None,
        }
    }

    /// The rows the filter lets through (case ignored, anywhere in the path), as indexes.
    pub fn shown(&mut self, filter: &str) -> Arc<Vec<usize>> {
        let key = filter.trim().to_lowercase();
        if let Some((cached, list)) = &self.cache
            && *cached == key
        {
            return Arc::clone(list);
        }
        let list: Arc<Vec<usize>> = Arc::new(
            self.rows
                .iter()
                .enumerate()
                .filter(|(_, r)| key.is_empty() || r.folded.contains(&key))
                .map(|(i, _)| i)
                .collect(),
        );
        self.cache = Some((key, Arc::clone(&list)));
        list
    }

    /// Checks or unchecks the rows the filter lets through (only those).
    pub fn set_shown(&mut self, filter: &str, checked: bool) {
        for i in self.shown(filter).iter() {
            if let Some(row) = self.rows.get_mut(*i) {
                row.checked = checked;
                row.touched = true;
            }
        }
    }

    /// Flips the check of row `i` by hand.
    pub fn toggle(&mut self, i: usize) {
        if let Some(row) = self.rows.get_mut(i) {
            row.checked = !row.checked;
            row.touched = true;
        }
    }

    /// Marks the rows whose content the project already has (by row index); a row the user has
    /// not touched is unchecked.
    pub fn apply_existing(&mut self, existing: &HashMap<usize, PathBuf>) {
        for (i, rel) in existing {
            if let Some(row) = self.rows.get_mut(*i)
                && row.existing.is_none()
            {
                row.existing = Some(rel.clone());
                if !row.touched {
                    row.checked = false;
                }
            }
        }
    }

    /// Number and total size of the checked rows.
    pub fn totals(&self) -> (usize, u64) {
        self.rows
            .iter()
            .filter(|r| r.checked)
            .fold((0, 0), |(n, b), r| (n + 1, b + r.size))
    }

    /// What to import for the checked rows from `folder` into `into`: below `into/<folder
    /// name>/` with the sub-folders kept, or straight into `into` without them.
    pub fn items(&self, folder: &Path, into: &Path, keep_structure: bool) -> Vec<ImportItem> {
        let base = match folder.file_name() {
            Some(name) if keep_structure => into.join(name),
            _ => into.to_path_buf(),
        };
        self.rows
            .iter()
            .filter(|r| r.checked)
            .filter_map(|r| {
                let dest = if keep_structure {
                    base.join(&r.rel)
                } else {
                    base.join(r.rel.file_name()?)
                };
                Some(ImportItem {
                    source: folder.join(&r.rel),
                    dest,
                })
            })
            .collect()
    }
}

/// The accessible name of a picker row: "Import: docs/a.pdf, 2.1 MB, checked".
pub fn pick_row_name(row: &PickRow) -> String {
    let check = if row.checked {
        tr("project.pick.checked")
    } else {
        tr("project.pick.unchecked")
    };
    let mut text = tr("project.pick.row")
        .replace("{path}", &row.label)
        .replace("{size}", &human_size(row.size))
        .replace("{check}", check);
    if row.existing.is_some() {
        text.push_str(", ");
        text.push_str(tr("project.pick.already"));
    }
    text
}

/// The picker of "Import from Folder…".
pub struct PickerDialog {
    /// The folder the PDFs are picked from.
    pub folder: PathBuf,
    /// The target folder below the project root.
    pub into: PathBuf,
    /// The rows, once the scan has finished.
    pub list: Option<PickList>,
    /// The filter field.
    pub filter: String,
    /// "Keep sub-folders".
    pub keep_structure: bool,
    /// Why the folder could not be read.
    pub error: Option<String>,
    /// Comparing contents with the project is still running.
    pub checking: bool,
    survey: SourceSurvey,
    /// How many "already there" results were applied.
    applied: usize,
}

impl std::fmt::Debug for PickerDialog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PickerDialog")
            .field("folder", &self.folder)
            .finish_non_exhaustive()
    }
}

impl PickerDialog {
    /// Starts surveying `folder` for an import into `into` of the project at `root`.
    pub fn start(root: &Path, folder: PathBuf, into: PathBuf, ctx: &egui::Context) -> Self {
        let survey = SourceSurvey::start(root.to_path_buf(), folder.clone(), action::notifier(ctx));
        PickerDialog {
            folder,
            into,
            list: None,
            filter: String::new(),
            keep_structure: true,
            error: None,
            checking: true,
            survey,
            applied: 0,
        }
    }

    /// Takes in what the survey found since the last call.
    pub fn poll(&mut self) {
        let snap = self.survey.snapshot();
        match &snap.state {
            SurveyState::Scanning => return,
            SurveyState::Failed(e) => {
                self.error = Some(e.clone());
                self.checking = false;
                return;
            }
            SurveyState::Checking | SurveyState::Done => {}
        }
        let list = self.list.get_or_insert_with(|| PickList::new(&snap.files));
        if snap.existing.len() != self.applied {
            list.apply_existing(&snap.existing);
            self.applied = snap.existing.len();
        }
        self.checking = snap.state != SurveyState::Done;
    }
}

/// `1.5 MB`, `320 KB`, `12 B`.
pub fn human_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b < KB {
        format!("{bytes} B")
    } else if b < KB * KB {
        format!("{:.0} KB", b / KB)
    } else if b < KB * KB * KB {
        format!("{:.1} MB", b / (KB * KB))
    } else {
        format!("{:.1} GB", b / (KB * KB * KB))
    }
}

// ---------------------------------------------------------------------------------------------
// Imports: the queue, progress and result texts

/// An import waiting for its turn.
#[derive(Clone, Debug, PartialEq)]
enum Request {
    Sources {
        root: PathBuf,
        sources: Vec<PathBuf>,
        into: PathBuf,
    },
    Items {
        root: PathBuf,
        items: Vec<ImportItem>,
    },
}

/// The import that runs now.
pub struct RunningImport {
    /// The job.
    pub job: ImportJob,
    /// The project it imports into.
    pub root: PathBuf,
}

/// The text of the status bar while an import runs: "Importing 3 / 12 — name.pdf".
pub fn progress_text(snap: &ImportSnapshot, waiting: usize) -> String {
    let mut text = if snap.total == 0 && !snap.finished() {
        tr("project.import.starting").to_owned()
    } else {
        let name = snap
            .current
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        tr("project.import.progress")
            .replace("{i}", &(snap.done + 1).min(snap.total).to_string())
            .replace("{n}", &snap.total.to_string())
            .replace("{name}", &name)
    };
    if waiting > 0 {
        text.push_str(&tr("project.import.queued").replace("{n}", &waiting.to_string()));
    }
    text
}

/// Counts of an import's results.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportCounts {
    /// Copied (replacing or not).
    pub imported: usize,
    /// The project had the same content.
    pub already: usize,
    /// Left out (not a PDF, hidden, inside the project, "skip" chosen).
    pub skipped: usize,
    /// Could not be copied.
    pub failed: usize,
    /// Images of Markdown documents outside the document's folder, not copied (MD-9).
    pub images_outside: usize,
}

impl ImportCounts {
    /// The counts of `snap`.
    pub fn of(snap: &ImportSnapshot) -> ImportCounts {
        let mut c = ImportCounts {
            skipped: snap.not_pdf,
            images_outside: snap.images_outside,
            ..ImportCounts::default()
        };
        for r in &snap.results {
            match r.outcome {
                ImportOutcome::Imported | ImportOutcome::Replaced => c.imported += 1,
                ImportOutcome::AlreadyThere { .. } => c.already += 1,
                ImportOutcome::Skipped(_) => c.skipped += 1,
                ImportOutcome::Failed(_) => c.failed += 1,
            }
        }
        c
    }

    /// Whether "Details" has something to show.
    pub fn has_details(&self) -> bool {
        self.skipped + self.failed + self.images_outside > 0
    }
}

/// The result notice: "9 imported, 2 already there, 1 failed".
pub fn summary_text(snap: &ImportSnapshot) -> String {
    let c = ImportCounts::of(snap);
    let mut parts = vec![tr("project.import.done").replace("{n}", &c.imported.to_string())];
    for (n, key) in [
        (c.already, "project.import.already"),
        (c.skipped, "project.import.skipped"),
        (c.failed, "project.import.failed"),
    ] {
        if n > 0 {
            parts.push(tr(key).replace("{n}", &n.to_string()));
        }
    }
    let text = parts.join(", ");
    if snap.state == ImportState::Cancelled {
        tr("project.import.cancelled").replace("{}", &text)
    } else {
        text
    }
}

/// The lines of "Details": every source that was not simply copied, with the reason.
pub fn detail_lines(snap: &ImportSnapshot) -> Vec<String> {
    let mut out = Vec::new();
    for r in &snap.results {
        let name = r.source.file_name().map_or_else(
            || r.source.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        let reason = match &r.outcome {
            ImportOutcome::Imported | ImportOutcome::Replaced => continue,
            ImportOutcome::AlreadyThere { existing } => {
                tr("project.detail.already").replace("{}", &existing.display().to_string())
            }
            ImportOutcome::Skipped(SkipReason::NotPdf) => tr("project.detail.not_pdf").to_owned(),
            ImportOutcome::Skipped(SkipReason::Hidden) => tr("project.detail.hidden").to_owned(),
            ImportOutcome::Skipped(SkipReason::InsideProject) => {
                tr("project.detail.inside").to_owned()
            }
            ImportOutcome::Skipped(SkipReason::Declined) => {
                tr("project.detail.declined").to_owned()
            }
            ImportOutcome::Failed(e) => tr("project.detail.failed").replace("{}", e),
        };
        out.push(format!("{name} — {reason}"));
    }
    if snap.not_pdf > 0 {
        out.push(tr("project.detail.not_pdf_count").replace("{n}", &snap.not_pdf.to_string()));
    }
    if snap.images_outside > 0 {
        out.push(
            tr("project.detail.images_outside").replace("{n}", &snap.images_outside.to_string()),
        );
    }
    out
}

/// The result of the last import, shown for a while in the status bar.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportSummary {
    /// The notice text.
    pub text: String,
    /// The lines of "Details".
    pub details: Vec<String>,
    /// "Details" is offered.
    pub has_details: bool,
    /// When the notice goes away, in egui time (seconds).
    pub until: f64,
}

/// Seconds the result of an import stays in the status bar.
const SUMMARY_SECS: f64 = 8.0;

// ---------------------------------------------------------------------------------------------
// Explorer file management: names

/// The path a file or folder gets when renamed to `text` in place: next to the old one, a file
/// keeping its extension (typing it again is allowed).
///
/// # Errors
///
/// The text, as an i18n'd message, when it cannot be a name.
pub fn rename_target(rel: &Path, text: &str, is_dir: bool) -> Result<PathBuf, String> {
    let mut name = check_entry_name(text)?;
    if !is_dir && let Some(ext) = rel.extension() {
        let ext = ext.to_string_lossy();
        let typed = Path::new(&name)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(&*ext));
        if !typed {
            name = format!("{name}.{ext}");
            platform::check_file_name(&name).map_err(|p| name_problem_text(p, &name))?;
        }
    }
    Ok(rel.parent().unwrap_or(Path::new("")).join(name))
}

/// The path of a new folder called `text` inside `parent`.
///
/// # Errors
///
/// As [`rename_target`].
pub fn new_folder_target(parent: &Path, text: &str) -> Result<PathBuf, String> {
    Ok(parent.join(check_entry_name(text)?))
}

/// The name typed for a file or folder, trimmed, when it can be one: not empty, not hidden (a
/// leading `.`), and taken by the system ([`platform::check_file_name`]: `/` and control
/// characters; on Windows also `\ : * ? " < > |`, a dot or space at the end, device names,
/// more than 255 characters).
///
/// # Errors
///
/// Why not, as an i18n'd message.
fn check_entry_name(text: &str) -> Result<String, String> {
    let name = text.trim();
    if name.is_empty() {
        return Err(tr("project.name.empty").to_owned());
    }
    if name.starts_with('.') {
        return Err(tr("project.name.invalid").to_owned());
    }
    platform::check_file_name(name).map_err(|p| name_problem_text(p, name))?;
    Ok(name.to_owned())
}

/// Why `name` cannot be a file name, for the user.
pub fn name_problem_text(problem: NameProblem, name: &str) -> String {
    match problem {
        NameProblem::Empty => tr("project.name.empty").to_owned(),
        NameProblem::BadChar(c) if c == '/' || c.is_control() => {
            tr("project.name.invalid").to_owned()
        }
        NameProblem::BadChar(c) => tr("project.name.bad_char").replace("{}", &c.to_string()),
        NameProblem::TrailingDotOrSpace => tr("project.name.trailing").to_owned(),
        NameProblem::Reserved => tr("project.name.reserved").replace("{}", name),
        NameProblem::TooLong => tr("project.name.too_long").to_owned(),
    }
}

/// The text the rename field starts with: a file's name without its extension.
pub fn rename_start_text(rel: &Path, is_dir: bool) -> String {
    let part = if is_dir {
        rel.file_name()
    } else {
        rel.file_stem()
    };
    part.map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------------------------
// The state

/// Something a chooser or clipboard thread brought back.
#[derive(Debug)]
enum Incoming {
    Action(Action),
}

/// Everything the project features keep. One for the whole application. Only `dispatch` (and
/// the dialogs' own fields while they are drawn) change it.
#[derive(Default)]
pub struct ProjectApp {
    /// The chooser and the clipboard.
    pub services: ProjectServices,
    /// The new project dialog, while it is open.
    pub new_dialog: Option<NewProjectDialog>,
    /// "Not a project. Make it one?" for this folder, while it is asked.
    pub prompt: Option<PathBuf>,
    /// The import that runs now.
    pub import: Option<RunningImport>,
    /// Imports waiting for their turn.
    queue: VecDeque<Request>,
    /// "Apply to the remaining clashes" in the clash dialog.
    pub apply_to_all: bool,
    /// The result of the last import, while it is shown.
    pub summary: Option<ImportSummary>,
    /// The list of "Details" is open.
    pub details_open: bool,
    /// The folder picker, while it is open.
    pub picker: Option<PickerDialog>,
    /// Pasted folders waiting for the picker, with their target.
    pending_folders: VecDeque<(PathBuf, PathBuf)>,
    /// "Move to the project's trash?" for this path below the root, while it is asked.
    pub confirm_trash: Option<PathBuf>,
    /// The trash dialog's list, while it is open.
    pub trash: Option<Vec<TrashEntry>>,
    /// The name field of "Rename Project…" and why the last name was refused, while it is open.
    pub rename_project: Option<(String, Option<String>)>,
    /// After an import of several files: the first one, to be chosen in the explorer once the
    /// scan has it.
    select_after: Option<PathBuf>,
    inbox: Arc<Mutex<Vec<Incoming>>>,
}

impl std::fmt::Debug for ProjectApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProjectApp").finish_non_exhaustive()
    }
}

impl ProjectApp {
    /// Runs `work` on a thread of its own; the action it returns is dispatched on a later
    /// frame.
    fn in_background(
        &self,
        ctx: &egui::Context,
        name: &str,
        work: impl FnOnce(&ProjectServices) -> Option<Action> + Send + 'static,
    ) {
        let (services, inbox, ctx) = (self.services.clone(), Arc::clone(&self.inbox), ctx.clone());
        let spawned = std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                if let Some(action) = work(&services) {
                    inbox
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push(Incoming::Action(action));
                }
                ctx.request_repaint();
            });
        if let Err(e) = spawned {
            log::error!("cannot start the {name} thread: {e}");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Dispatch

fn notice(state: &mut AppState, text: String, ctx: &egui::Context) {
    action::dispatch(state, Action::ShowNotice(text), ctx);
}

fn base_dir(state: &AppState) -> PathBuf {
    state
        .paths
        .as_ref()
        .map(refdesk_core::Paths::default_projects_dir)
        .unwrap_or_default()
}

/// `Action::ImportIntoProject`: copies `sources` into the folder `into` of the open project.
/// Without a project, PDFs open as tabs and a single folder opens as the workspace (PROJ-7).
pub fn import_into(
    state: &mut AppState,
    sources: Vec<PathBuf>,
    into: PathBuf,
    ctx: &egui::Context,
) {
    let Some((root, _)) = open_project(state) else {
        open_without_project(state, sources, ctx);
        return;
    };
    let root = root.to_path_buf();
    if sources.is_empty() {
        return;
    }
    enqueue(
        state,
        Request::Sources {
            root,
            sources,
            into,
        },
        ctx,
    );
}

/// What pasted or dropped files do while no project is open: PDFs open as tabs, a single folder
/// becomes the workspace.
fn open_without_project(state: &mut AppState, sources: Vec<PathBuf>, ctx: &egui::Context) {
    let (dirs, files): (Vec<PathBuf>, Vec<PathBuf>) = sources.into_iter().partition(|p| p.is_dir());
    let pdfs: Vec<OpenTarget> = files
        .into_iter()
        .filter(|p| p.file_name().is_some_and(is_document_name))
        .map(|path| OpenTarget { path, page: None })
        .collect();
    if let [dir] = dirs.as_slice() {
        action::dispatch(state, Action::OpenFolder(dir.clone()), ctx);
    }
    if !pdfs.is_empty() {
        action::dispatch(state, Action::OpenFiles(pdfs), ctx);
    }
}

fn enqueue(state: &mut AppState, request: Request, ctx: &egui::Context) {
    state.project.queue.push_back(request);
    start_next(state, ctx);
}

/// Starts the next waiting import when none runs.
fn start_next(state: &mut AppState, ctx: &egui::Context) {
    if state.project.import.is_some() {
        return;
    }
    let Some(request) = state.project.queue.pop_front() else {
        return;
    };
    let notifier = action::notifier(ctx);
    let (root, job) = match request {
        Request::Sources {
            root,
            sources,
            into,
        } => {
            let job = ImportJob::start(root.clone(), sources, into, ConflictPolicy::Ask, notifier);
            (root, job)
        }
        Request::Items { root, items } => {
            let job = ImportJob::start_items(root.clone(), items, ConflictPolicy::Ask, notifier);
            (root, job)
        }
    };
    state.project.apply_to_all = false;
    state.project.summary = None;
    state.project.details_open = false;
    state.project.import = Some(RunningImport { job, root });
    ctx.request_repaint();
}

/// Applies one [`ProjectAction`].
pub fn dispatch(state: &mut AppState, action: ProjectAction, ctx: &egui::Context) {
    match action {
        ProjectAction::NewDialog => {
            state.project.new_dialog = Some(NewProjectDialog::new(base_dir(state)));
        }
        ProjectAction::CloseNewDialog => state.project.new_dialog = None,
        ProjectAction::BrowseLocation => {
            let start = state.project.new_dialog.as_ref().map(|d| d.base.clone());
            state
                .project
                .in_background(ctx, "refdesk-project-chooser", move |s| {
                    let title = tr("project.new.browse_title");
                    let picked = s.chooser.pick_folder(title, start.as_deref())?;
                    Some(Action::Project(ProjectAction::SetLocationBase(picked)))
                });
        }
        ProjectAction::SetLocationBase(base) => {
            if let Some(dialog) = &mut state.project.new_dialog {
                dialog.set_base(base);
            }
        }
        ProjectAction::Create { root, name } => create(state, &root, &name, ctx),
        ProjectAction::OpenDialog => {
            let start = base_dir(state);
            state
                .project
                .in_background(ctx, "refdesk-project-chooser", move |s| {
                    let picked = s
                        .chooser
                        .pick_folder(tr("project.open_title"), Some(&start))?;
                    Some(Action::Project(ProjectAction::Open(picked)))
                });
        }
        ProjectAction::Open(path) => {
            if core_project::is_project(&path) {
                state.project.prompt = None;
                action::dispatch(state, Action::OpenFolder(path), ctx);
            } else if path.is_dir() {
                state.project.prompt = Some(path);
            } else {
                notice(
                    state,
                    tr("project.missing").replace("{}", &path_text(&path)),
                    ctx,
                );
            }
        }
        ProjectAction::ClosePrompt => state.project.prompt = None,
        ProjectAction::ImportDialog { into } => {
            let Some((root, _)) = open_project(state) else {
                return;
            };
            let start = root.join(&into);
            state
                .project
                .in_background(ctx, "refdesk-import-chooser", move |s| {
                    let files = s
                        .chooser
                        .pick_pdfs(tr("project.import_title"), Some(&start));
                    (!files.is_empty()).then_some(Action::ImportIntoProject {
                        sources: files,
                        into,
                    })
                });
        }
        ProjectAction::ImportFolderDialog { into } => {
            if !has_project(state) {
                return;
            }
            state
                .project
                .in_background(ctx, "refdesk-import-chooser", move |s| {
                    let folder = s
                        .chooser
                        .pick_folder(tr("project.import_folder_title"), None)?;
                    Some(Action::Project(ProjectAction::OpenPicker { folder, into }))
                });
        }
        ProjectAction::OpenPicker { folder, into } => {
            let Some((root, _)) = open_project(state) else {
                return;
            };
            let root = root.to_path_buf();
            if state.project.picker.is_some() {
                state.project.pending_folders.push_back((folder, into));
            } else {
                state.project.picker = Some(PickerDialog::start(&root, folder, into, ctx));
            }
        }
        ProjectAction::ClosePicker => {
            state.project.picker = None;
            if let Some((folder, into)) = state.project.pending_folders.pop_front() {
                dispatch(state, ProjectAction::OpenPicker { folder, into }, ctx);
            }
        }
        ProjectAction::ImportItems(items) => {
            let Some((root, _)) = open_project(state) else {
                return;
            };
            let root = root.to_path_buf();
            if !items.is_empty() {
                enqueue(state, Request::Items { root, items }, ctx);
            }
        }
        ProjectAction::Paste { text } => {
            let into = import_target(state);
            state.project.in_background(ctx, "refdesk-paste", move |s| {
                let mut files = s.clipboard.file_list();
                if files.is_empty()
                    && let Some(text) = &text
                {
                    files = paths_from_text(text);
                }
                (!files.is_empty())
                    .then_some(Action::Project(ProjectAction::Pasted { files, into }))
            });
        }
        ProjectAction::Pasted { files, into } => pasted(state, files, into, ctx),
        ProjectAction::Cancel => {
            if let Some(run) = &state.project.import {
                run.job.cancel();
            }
        }
        ProjectAction::Resolve { choice, all } => {
            if let Some(run) = &state.project.import {
                run.job.resolve(choice, all);
            }
        }
        ProjectAction::ShowDetails => state.project.details_open = true,
        ProjectAction::CloseDetails => state.project.details_open = false,
        ProjectAction::NewFolder { rel } => {
            let Some((root, _)) = open_project(state) else {
                return;
            };
            match core_project::create_folder(root, &rel) {
                // The project's scan lists empty folders: the new one is chosen once it is in.
                Ok(path) => state.project.select_after = Some(path),
                Err(e) => notice(state, error_text(&e), ctx),
            }
            crate::panels::explorer::refresh(state);
        }
        ProjectAction::Rename { from, to } => rename(state, &from, &to, ctx),
        ProjectAction::AskTrash { rel } => state.project.confirm_trash = Some(rel),
        ProjectAction::CancelTrash => state.project.confirm_trash = None,
        ProjectAction::Trash { rel } => {
            state.project.confirm_trash = None;
            trash(state, &rel, ctx);
        }
        ProjectAction::ShowTrash => reload_trash(state),
        ProjectAction::CloseTrash => state.project.trash = None,
        ProjectAction::Restore(id) => {
            let Some((root, _)) = open_project(state) else {
                return;
            };
            match core_project::restore(root, &id) {
                Ok(rel) => notice(
                    state,
                    tr("project.restored").replace("{}", &path_text(&rel)),
                    ctx,
                ),
                Err(e) => notice(state, error_text(&e), ctx),
            }
            crate::panels::explorer::refresh(state);
            reload_trash(state);
        }
        ProjectAction::RenameProjectDialog => {
            if let Some((_, info)) = open_project(state) {
                state.project.rename_project = Some((info.name.clone(), None));
            }
        }
        ProjectAction::CloseRenameProject => state.project.rename_project = None,
        ProjectAction::RenameProject(name) => rename_project(state, &name),
        ProjectAction::EmptyTrash => {
            if let Some((root, _)) = open_project(state)
                && let Err(e) = core_project::empty_trash(root)
            {
                notice(state, error_text(&e), ctx);
            }
            reload_trash(state);
        }
    }
    ctx.request_repaint();
}

/// A core error as a message for the user.
fn error_text(e: &ProjectError) -> String {
    let path = |p: &PathBuf| path_text(p);
    match e {
        ProjectError::EmptyName => tr("project.name.empty").to_owned(),
        ProjectError::AlreadyProject(p) => tr("project.error.already").replace("{}", &path(p)),
        ProjectError::Exists(p) => tr("project.error.exists").replace("{}", &path(p)),
        ProjectError::Missing(p) => tr("project.error.missing").replace("{}", &path(p)),
        ProjectError::Outside(p) | ProjectError::Protected(p) | ProjectError::NotProject(p) => {
            tr("project.error.path").replace("{}", &path(p))
        }
        ProjectError::Io { .. } => tr("project.error.io").replace("{}", &e.to_string()),
    }
}

/// Renames the open project: the project file, the workspace's name (header, window title) and
/// the recent projects. A refused name stays in the dialog with the reason.
fn rename_project(state: &mut AppState, name: &str) {
    let Some((root, _)) = open_project(state) else {
        return;
    };
    let root = root.to_path_buf();
    let result = Project::open(&root).and_then(|mut p| p.rename(name).map(|()| p));
    match result {
        Ok(project) => {
            if let Some(info) = state.workspace.as_mut().and_then(|w| w.project.as_mut()) {
                info.name = project.name().to_owned();
                info.warning = None;
            }
            state.project.rename_project = None;
            crate::session::record_folder(state, &root);
        }
        Err(e) => {
            let text = error_text(&e);
            if let Some((_, error)) = &mut state.project.rename_project {
                *error = Some(text);
            }
        }
    }
}

fn create(state: &mut AppState, root: &Path, name: &str, ctx: &egui::Context) {
    match Project::create(root, name) {
        Ok(_) => {
            state.project.new_dialog = None;
            state.project.prompt = None;
            action::dispatch(state, Action::OpenFolder(root.to_path_buf()), ctx);
        }
        Err(e) => {
            let text = error_text(&e);
            match &mut state.project.new_dialog {
                Some(dialog) => dialog.failure = Some(text),
                None => notice(state, text, ctx),
            }
        }
    }
}

/// `ProjectAction::Pasted`: with a project, folders go through the picker and files are
/// imported; without one, PDFs open and a single folder becomes the workspace (PROJ-7).
fn pasted(state: &mut AppState, files: Vec<PathBuf>, into: PathBuf, ctx: &egui::Context) {
    if !has_project(state) {
        open_without_project(state, files, ctx);
        return;
    }
    let (dirs, files): (Vec<PathBuf>, Vec<PathBuf>) = files.into_iter().partition(|p| p.is_dir());
    for folder in dirs {
        dispatch(
            state,
            ProjectAction::OpenPicker {
                folder,
                into: into.clone(),
            },
            ctx,
        );
    }
    if !files.is_empty() {
        import_into(state, files, into, ctx);
    }
}

/// The open tabs (PDF tabs) whose document lies at or below `path` (compared by
/// [`platform::path_key`]).
fn tabs_below(state: &AppState, path: &Path) -> Vec<(TabId, PathBuf)> {
    state
        .tabs
        .iter()
        .filter_map(|(id, tab)| match tab {
            Tab::Pdf(pdf) => {
                let doc = state.docs.get(pdf.doc)?;
                rest_below(doc.path(), path).map(|_| (id, doc.path().to_path_buf()))
            }
            _ => None,
        })
        .collect()
}

/// `path` relative to `base` when it is `base` or below it, compared by
/// [`platform::path_key`] (on Windows in any case); the rest keeps the names of `path`.
fn rest_below(path: &Path, base: &Path) -> Option<PathBuf> {
    platform::path_key(path)
        .starts_with(&platform::path_key(base))
        .then(|| path.components().skip(base.components().count()).collect())
}

/// Renames inside the project; the PDF tabs of documents that moved follow them: they keep their
/// views and get a document at the new path.
fn rename(state: &mut AppState, from: &Path, to: &Path, ctx: &egui::Context) {
    let Some((root, _)) = open_project(state) else {
        return;
    };
    let root = root.to_path_buf();
    let old = crate::state::normalize_path(&root.join(from));
    if let Err(e) = core_project::rename(&root, from, to) {
        notice(state, error_text(&e), ctx);
        return;
    }
    let new = crate::state::normalize_path(&root.join(to));
    let moved = tabs_below(state, &old);
    // The documents being moved. When only the case changed (Windows), the new path finds them
    // too; they are opened again under the new name so that it shows.
    let moving: HashSet<crate::state::DocId> = moved
        .iter()
        .filter_map(|(tab, _)| state.tabs.pdf(*tab).map(|pdf| pdf.doc))
        .collect();
    let mut opened: HashMap<PathBuf, crate::state::DocId> = HashMap::new();
    let mut old_docs = HashSet::new();
    for (tab, path) in moved {
        let Some(rest) = rest_below(&path, &old) else {
            continue;
        };
        let target = if rest.as_os_str().is_empty() {
            new.clone()
        } else {
            new.join(rest)
        };
        let doc = *opened.entry(target.clone()).or_insert_with(|| {
            let found = state
                .docs
                .find(&target)
                .filter(|d| old == new || !moving.contains(d));
            found.unwrap_or_else(|| {
                state.docs.insert(refdesk_core::DocumentHandle::open(
                    &target,
                    action::notifier(ctx),
                ))
            })
        });
        if let Some(Tab::Pdf(pdf)) = state.tabs.get_mut(tab) {
            old_docs.insert(pdf.doc);
            pdf.doc = doc;
            pdf.ui = crate::views::pdf_view::PdfViewUiState::default();
        }
    }
    for doc in old_docs {
        if !state.tabs.doc_in_use(doc) {
            state.docs.remove(doc);
        }
    }
    crate::panels::explorer::refresh(state);
}

/// Moves `rel` to the project's trash after closing the tabs of the documents in it.
fn trash(state: &mut AppState, rel: &Path, ctx: &egui::Context) {
    let Some((root, _)) = open_project(state) else {
        return;
    };
    let root = root.to_path_buf();
    let path = crate::state::normalize_path(&root.join(rel));
    for (tab, _) in tabs_below(state, &path) {
        action::dispatch(state, Action::CloseTab(tab), ctx);
    }
    match core_project::trash(&root, rel) {
        Ok(_) => notice(
            state,
            tr("project.trashed").replace("{}", &path_text(rel)),
            ctx,
        ),
        Err(e) => notice(state, error_text(&e), ctx),
    }
    crate::panels::explorer::refresh(state);
}

fn reload_trash(state: &mut AppState) {
    let Some((root, _)) = open_project(state) else {
        state.project.trash = None;
        return;
    };
    state.project.trash = Some(core_project::list_trash(root).unwrap_or_else(|e| {
        log::warn!("cannot read the project's trash: {e}");
        Vec::new()
    }));
}

// ---------------------------------------------------------------------------------------------
// Every frame

/// Takes in what the chooser and clipboard threads brought, follows the running import and the
/// picker's survey, and finishes an import that has ended. Called once per frame from
/// `logic()`.
pub fn tick(state: &mut AppState, ctx: &egui::Context) {
    let incoming = std::mem::take(
        &mut *state
            .project
            .inbox
            .lock()
            .unwrap_or_else(PoisonError::into_inner),
    );
    for Incoming::Action(a) in incoming {
        state.actions.push(a);
    }
    if let Some(picker) = &mut state.project.picker {
        picker.poll();
    }
    let finished = state
        .project
        .import
        .as_ref()
        .map(|run| run.job.snapshot())
        .filter(|snap| snap.finished());
    if let Some(snap) = finished
        && let Some(run) = state.project.import.take()
    {
        finish_import(state, &run.root, &snap, ctx);
        start_next(state, ctx);
    }
    select_imported(state);
}

/// An import ended: the result notice, the explorer scanned again, and the imported document
/// opened (one) or chosen in the explorer (several).
fn finish_import(state: &mut AppState, root: &Path, snap: &ImportSnapshot, ctx: &egui::Context) {
    let counts = ImportCounts::of(snap);
    state.project.summary = Some(ImportSummary {
        text: summary_text(snap),
        details: detail_lines(snap),
        has_details: counts.has_details(),
        until: ctx.input(|i| i.time) + SUMMARY_SECS,
    });
    // The watcher sees the new files too; this covers a folder that is not watched.
    if state.workspace.as_ref().is_some_and(|w| w.root == root) {
        crate::panels::explorer::refresh(state);
    }
    let copied: Vec<PathBuf> = snap
        .results
        .iter()
        .filter(|r| matches!(r.outcome, ImportOutcome::Imported | ImportOutcome::Replaced))
        .map(|r| root.join(&r.dest))
        .collect();
    match copied.as_slice() {
        [one] => {
            let window = state.focused_window().id;
            state.actions.push(Action::OpenFromExplorer {
                path: one.clone(),
                window,
                how: ExplorerOpen::Preview,
            });
        }
        [first, ..] => state.project.select_after = Some(first.clone()),
        [] => {}
    }
}

/// Chooses the first document of the last import in the focused window's explorer, once the
/// scan has it.
fn select_imported(state: &mut AppState) {
    let Some(path) = state.project.select_after.clone() else {
        return;
    };
    let Some(index) = state.workspace.as_ref().and_then(|w| w.scan.index()) else {
        return;
    };
    let Ok(rel) = path.strip_prefix(&index.root) else {
        state.project.select_after = None;
        return;
    };
    if index.find(rel).is_none() {
        return;
    }
    let w = state.focused_window_index();
    if let Some(window) = state.windows.get_mut(w)
        && window.explorer.select_path(&index, rel)
    {
        state.project.select_after = None;
    }
}

/// Takes a paste (Ctrl+V) out of this frame's input when no text field has the keyboard, and
/// turns it into [`ProjectAction::Paste`]. Called once per frame by the window that has the
/// keyboard, after the shortcuts.
pub fn take_paste(ctx: &egui::Context, state: &AppState) -> Option<Action> {
    if ctx.text_edit_focused() || state.palette.open.is_some() || state.key_grab.is_some() {
        return None;
    }
    ctx.input_mut(|input| {
        let at = input
            .events
            .iter()
            .position(|e| matches!(e, egui::Event::Paste(_) | egui::Event::PasteImage(_)))?;
        let text = match input.events.remove(at) {
            egui::Event::Paste(text) => Some(text),
            _ => None,
        };
        Some(Action::Project(ProjectAction::Paste { text }))
    })
}

// ---------------------------------------------------------------------------------------------
// Drawing

fn named_button(ui: &mut Ui, text: &str, enabled: bool) -> egui::Response {
    let response = ui.add_enabled(enabled, egui::Button::new(text));
    let label = text.to_owned();
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, enabled, &label));
    response
}

fn dialog_window(title: &str) -> egui::Window<'_> {
    egui::Window::new(title)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
}

/// Draws the project dialogs that are open. Called by the window that has the focus.
pub fn show_dialogs(ctx: &egui::Context, state: &mut AppState, queue: &mut Vec<Action>) {
    new_project_dialog(ctx, state, queue);
    prompt_dialog(ctx, state, queue);
    conflict_dialog(ctx, state, queue);
    picker_dialog(ctx, state, queue);
    details_dialog(ctx, state, queue);
    trash_dialogs(ctx, state, queue);
    rename_project_dialog(ctx, state, queue);
}

fn rename_project_dialog(ctx: &egui::Context, state: &mut AppState, queue: &mut Vec<Action>) {
    let Some((text, error)) = &mut state.project.rename_project else {
        return;
    };
    let mut open = true;
    dialog_window(tr("project.rename.title"))
        .open(&mut open)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(tr("project.new.name"));
                ui.add(egui::TextEdit::singleline(text).desired_width(280.0));
            });
            if let Some(error) = error {
                ui.colored_label(ui.visuals().error_fg_color, error.as_str());
            }
            ui.horizontal(|ui| {
                let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                if named_button(ui, tr("project.rename.ok"), true).clicked() || enter {
                    push(queue, ProjectAction::RenameProject(text.clone()));
                }
                if named_button(ui, tr("project.cancel"), true).clicked() {
                    push(queue, ProjectAction::CloseRenameProject);
                }
            });
        });
    if !open {
        push(queue, ProjectAction::CloseRenameProject);
    }
}

fn push(queue: &mut Vec<Action>, action: ProjectAction) {
    queue.push(Action::Project(action));
}

fn new_project_dialog(ctx: &egui::Context, state: &mut AppState, queue: &mut Vec<Action>) {
    let Some(dialog) = &mut state.project.new_dialog else {
        return;
    };
    dialog.check(ctx);
    let mut open = true;
    dialog_window(tr("project.new.title"))
        .open(&mut open)
        .show(ctx, |ui| {
            egui::Grid::new("project-new-grid")
                .num_columns(2)
                .show(ui, |ui| {
                    ui.label(tr("project.new.name"));
                    let name = ui.add(
                        egui::TextEdit::singleline(&mut dialog.name)
                            .desired_width(320.0)
                            .hint_text(tr("project.new.name_hint")),
                    );
                    if name.changed() {
                        dialog.name_changed();
                    }
                    ui.end_row();
                    ui.label(tr("project.new.location"));
                    ui.horizontal(|ui| {
                        let location = ui.add(
                            egui::TextEdit::singleline(&mut dialog.location).desired_width(240.0),
                        );
                        if location.changed() {
                            dialog.location_changed();
                        }
                        if named_button(ui, tr("project.new.browse"), true).clicked() {
                            push(queue, ProjectAction::BrowseLocation);
                        }
                    });
                    ui.end_row();
                });
            let view = dialog.view();
            if let Some(error) = &view.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            if let Some(note) = &view.note {
                ui.label(RichText::new(note).weak());
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let (label, enabled) = match view.button {
                    CreateButton::Open => (tr("project.new.open"), true),
                    CreateButton::Create => (tr("project.new.create"), true),
                    CreateButton::Disabled => (tr("project.new.create"), false),
                };
                let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                if named_button(ui, label, enabled).clicked() || (enabled && enter) {
                    match view.button {
                        CreateButton::Open => {
                            queue.push(Action::OpenFolder(dialog.root()));
                            push(queue, ProjectAction::CloseNewDialog);
                        }
                        _ => push(
                            queue,
                            ProjectAction::Create {
                                root: dialog.root(),
                                name: dialog.name.clone(),
                            },
                        ),
                    }
                }
                if named_button(ui, tr("project.cancel"), true).clicked() {
                    push(queue, ProjectAction::CloseNewDialog);
                }
            });
        });
    if !open {
        push(queue, ProjectAction::CloseNewDialog);
    }
}

fn prompt_dialog(ctx: &egui::Context, state: &mut AppState, queue: &mut Vec<Action>) {
    let Some(folder) = state.project.prompt.clone() else {
        return;
    };
    let mut open = true;
    dialog_window(tr("project.prompt.title"))
        .open(&mut open)
        .show(ctx, |ui| {
            ui.label(tr("project.prompt.text").replace("{}", &path_text(&folder)));
            ui.horizontal(|ui| {
                if named_button(ui, tr("project.prompt.make"), true).clicked() {
                    let name = folder
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| tr("project.prompt.default_name").to_owned());
                    push(
                        queue,
                        ProjectAction::Create {
                            root: folder.clone(),
                            name,
                        },
                    );
                }
                if named_button(ui, tr("project.prompt.folder"), true).clicked() {
                    queue.push(Action::OpenFolder(folder.clone()));
                    push(queue, ProjectAction::ClosePrompt);
                }
                if named_button(ui, tr("project.cancel"), true).clicked() {
                    push(queue, ProjectAction::ClosePrompt);
                }
            });
        });
    if !open {
        push(queue, ProjectAction::ClosePrompt);
    }
}

/// "12.3 KB · 2026-11-27 10:00" for one side of a clash.
fn side_text(size: u64, mtime: Option<i64>) -> String {
    let when = mtime
        .and_then(|t| jiff::Timestamp::from_second(t).ok())
        .map(|t| {
            t.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default();
    format!("{} · {when}", human_size(size))
}

fn conflict_dialog(ctx: &egui::Context, state: &mut AppState, queue: &mut Vec<Action>) {
    let Some(run) = &state.project.import else {
        return;
    };
    let snap = run.job.snapshot();
    let ImportState::Waiting(conflict) = &snap.state else {
        return;
    };
    let apply_to_all = &mut state.project.apply_to_all;
    dialog_window(tr("project.conflict.title")).show(ctx, |ui| {
        let name = conflict
            .dest
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        ui.label(tr("project.conflict.text").replace("{}", &name));
        egui::Grid::new("project-conflict")
            .num_columns(2)
            .show(ui, |ui| {
                ui.label(tr("project.conflict.existing"));
                ui.label(side_text(conflict.existing_size, conflict.existing_mtime));
                ui.end_row();
                ui.label(tr("project.conflict.incoming"));
                ui.label(side_text(conflict.source_size, conflict.source_mtime));
                ui.end_row();
            });
        ui.checkbox(apply_to_all, tr("project.conflict.all"));
        ui.horizontal(|ui| {
            for (key, choice) in [
                ("project.conflict.replace", ConflictChoice::Replace),
                ("project.conflict.keep_both", ConflictChoice::KeepBoth),
                ("project.conflict.skip", ConflictChoice::Skip),
            ] {
                if named_button(ui, tr(key), true).clicked() {
                    push(
                        queue,
                        ProjectAction::Resolve {
                            choice,
                            all: *apply_to_all,
                        },
                    );
                }
            }
        });
    });
}

fn picker_dialog(ctx: &egui::Context, state: &mut AppState, queue: &mut Vec<Action>) {
    let target_name = |into: &Path| match (open_project(state), into.as_os_str().is_empty()) {
        (Some((_, info)), true) => info.name.clone(),
        _ => path_text(into),
    };
    let Some(into_name) = state.project.picker.as_ref().map(|p| target_name(&p.into)) else {
        return;
    };
    let Some(picker) = &mut state.project.picker else {
        return;
    };
    let mut open = true;
    let title = tr("project.pick.title").replace("{}", &path_text(&picker.folder));
    egui::Window::new(title)
        .id(egui::Id::unique("project-picker"))
        .collapsible(false)
        .default_size([520.0, 420.0])
        .open(&mut open)
        .show(ctx, |ui| {
            if let Some(err) = &picker.error {
                ui.colored_label(ui.visuals().error_fg_color, err);
                if named_button(ui, tr("project.cancel"), true).clicked() {
                    push(queue, ProjectAction::ClosePicker);
                }
                return;
            }
            let Some(list) = &mut picker.list else {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new());
                    ui.label(tr("project.pick.scanning"));
                });
                return;
            };
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut picker.filter)
                        .hint_text(tr("project.pick.filter"))
                        .desired_width(200.0),
                );
                if named_button(ui, tr("project.pick.all"), true).clicked() {
                    list.set_shown(&picker.filter, true);
                }
                if named_button(ui, tr("project.pick.none"), true).clicked() {
                    list.set_shown(&picker.filter, false);
                }
                if picker.checking {
                    ui.add(egui::Spinner::new().size(12.0));
                }
            });
            let (count, bytes) = list.totals();
            ui.label(
                tr("project.pick.totals")
                    .replace("{n}", &count.to_string())
                    .replace("{size}", &human_size(bytes)),
            );
            let shown = list.shown(&picker.filter);
            let row_h = ui.text_style_height(&egui::TextStyle::Body) + 4.0;
            egui::ScrollArea::vertical()
                .max_height(280.0)
                .auto_shrink([false, true])
                .show_rows(ui, row_h, shown.len(), |ui, range| {
                    for &i in &shown[range] {
                        let Some(row) = list.rows.get(i) else {
                            continue;
                        };
                        let mut checked = row.checked;
                        let mut text = format!("{}  ·  {}", row.label, human_size(row.size));
                        if row.existing.is_some() {
                            text.push_str("  ·  ");
                            text.push_str(tr("project.pick.already"));
                        }
                        let name = pick_row_name(row);
                        let response = ui.checkbox(&mut checked, text);
                        response.widget_info(|| {
                            WidgetInfo::selected(egui::Role::CheckBox, true, checked, &name)
                        });
                        if response.clicked() {
                            list.toggle(i);
                        }
                    }
                });
            ui.separator();
            ui.checkbox(&mut picker.keep_structure, tr("project.pick.keep"));
            ui.label(tr("project.pick.into").replace("{}", &into_name));
            ui.horizontal(|ui| {
                let label = tr("project.pick.import").replace("{n}", &count.to_string());
                if named_button(ui, &label, count > 0).clicked() {
                    let items = list.items(&picker.folder, &picker.into, picker.keep_structure);
                    push(queue, ProjectAction::ImportItems(items));
                    push(queue, ProjectAction::ClosePicker);
                }
                if named_button(ui, tr("project.cancel"), true).clicked() {
                    push(queue, ProjectAction::ClosePicker);
                }
            });
        });
    if !open {
        push(queue, ProjectAction::ClosePicker);
    }
}

fn details_dialog(ctx: &egui::Context, state: &mut AppState, queue: &mut Vec<Action>) {
    if !state.project.details_open {
        return;
    }
    let Some(summary) = &state.project.summary else {
        return;
    };
    let mut open = true;
    egui::Window::new(tr("project.details.title"))
        .collapsible(false)
        .open(&mut open)
        .show(ctx, |ui| {
            ui.label(&summary.text);
            egui::ScrollArea::vertical()
                .max_height(300.0)
                .show(ui, |ui| {
                    for line in &summary.details {
                        ui.label(line);
                    }
                });
            if named_button(ui, tr("project.close"), true).clicked() {
                push(queue, ProjectAction::CloseDetails);
            }
        });
    if !open {
        push(queue, ProjectAction::CloseDetails);
    }
}

fn trash_dialogs(ctx: &egui::Context, state: &mut AppState, queue: &mut Vec<Action>) {
    if let Some(rel) = state.project.confirm_trash.clone() {
        dialog_window(tr("project.trash.confirm_title")).show(ctx, |ui| {
            ui.label(tr("project.trash.confirm").replace("{}", &path_text(&rel)));
            ui.horizontal(|ui| {
                if named_button(ui, tr("project.trash.move"), true).clicked() {
                    push(queue, ProjectAction::Trash { rel: rel.clone() });
                }
                if named_button(ui, tr("project.cancel"), true).clicked() {
                    push(queue, ProjectAction::CancelTrash);
                }
            });
        });
    }
    let Some(entries) = &state.project.trash else {
        return;
    };
    let mut open = true;
    egui::Window::new(tr("project.trash.title"))
        .collapsible(false)
        .open(&mut open)
        .show(ctx, |ui| {
            if entries.is_empty() {
                ui.weak(tr("project.trash.empty"));
            }
            egui::ScrollArea::vertical()
                .max_height(300.0)
                .show(ui, |ui| {
                    for entry in entries {
                        ui.horizontal(|ui| {
                            ui.label(path_text(&entry.rel_path));
                            let label = tr("project.trash.restore");
                            let response = ui.button(label);
                            let name = format!("{label}: {}", path_text(&entry.rel_path));
                            response.widget_info(|| {
                                WidgetInfo::labeled(egui::Role::Button, true, &name)
                            });
                            if response.clicked() {
                                push(queue, ProjectAction::Restore(entry.id.clone()));
                            }
                        });
                    }
                });
            ui.horizontal(|ui| {
                if named_button(ui, tr("project.trash.empty_button"), !entries.is_empty()).clicked()
                {
                    push(queue, ProjectAction::EmptyTrash);
                }
                if named_button(ui, tr("project.close"), true).clicked() {
                    push(queue, ProjectAction::CloseTrash);
                }
            });
        });
    if !open {
        push(queue, ProjectAction::CloseTrash);
    }
}

/// Draws the import's progress (with a cancel button) or its result (with "Details") at the
/// right end of the status bar `bar`.
pub fn show_status(ui: &mut Ui, state: &mut AppState, bar: egui::Rect, queue: &mut Vec<Action>) {
    let now = ui.input(|i| i.time);
    if state
        .project
        .summary
        .as_ref()
        .is_some_and(|s| now >= s.until)
        && !state.project.details_open
    {
        state.project.summary = None;
    }
    let running = state
        .project
        .import
        .as_ref()
        .map(|run| progress_text(&run.job.snapshot(), state.project.queue.len()));
    let summary = state.project.summary.clone();
    if running.is_none() && summary.is_none() {
        return;
    }
    let rect = egui::Rect::from_min_max(egui::pos2(bar.center().x, bar.top()), bar.max);
    let mut strip = ui.new_child(
        UiBuilder::new()
            .id_salt("project_status")
            .max_rect(rect.shrink2(egui::vec2(8.0, 0.0)))
            .layout(Layout::right_to_left(Align::Center)),
    );
    if let Some(text) = running {
        if named_button(&mut strip, tr("project.import.cancel"), true).clicked() {
            push(queue, ProjectAction::Cancel);
        }
        strip.add(egui::Label::new(text).truncate());
        strip.add(egui::Spinner::new().size(12.0));
    } else if let Some(summary) = summary {
        if summary.has_details
            && named_button(&mut strip, tr("project.import.details"), true).clicked()
        {
            push(queue, ProjectAction::ShowDetails);
        }
        strip.add(egui::Label::new(summary.text).truncate());
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(
                (summary.until - now).max(0.0),
            ));
    }
}

#[cfg(test)]
mod tests;
