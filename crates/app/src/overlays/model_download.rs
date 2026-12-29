//! Downloading the translation model inside the app (`docs/ARCHITECTURE.md` §5.12, WP-107,
//! TR-20 ~ 23): the dialog that asks for consent to the model's license, the progress and "Stop"
//! in the status bar, and what happens when it ends.
//!
//! The list of models and the download itself are `refdesk_core::models`; the download runs on
//! a [`DownloadJob`] thread (R-1). The state is one for the app (`AppState.translate.download`):
//! one download at a time. Only `dispatch` changes it (R-6). The texts are plain functions
//! ([`size_text`], [`progress_text`], [`failure_text`]), tested without egui (R-10).

use std::path::{Path, PathBuf};

use egui::{Align, Layout, RichText, UiBuilder};
use refdesk_core::EmbeddedBackend;
use refdesk_core::models::{
    self, CatalogModel, DownloadEnv, DownloadError, DownloadJob, DownloadSnapshot, DownloadState,
    Installed,
};

use crate::action::{Action, notifier};
use crate::i18n::tr;
use crate::state::{AppState, StatusNotice};

/// Seconds a notice about the download stays in the status bar (longer than others: it may
/// carry a reason).
const NOTICE_SECS: f64 = 8.0;

/// What the dialog and the status bar ask for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadAction {
    /// Open the dialog (`--install-model`, the menu, the palette, the translation popup).
    Show,
    /// Close the dialog; a running download goes on.
    Close,
    /// The user accepted the license: start downloading.
    Start,
    /// Stop the running download (what was received stays for the next time).
    Stop,
    /// Open the models folder in the file manager.
    OpenFolder,
    /// Open a web page of the model (its source or its license) in the browser.
    OpenLink(&'static str),
}

/// What the dialog shows about the models folder, read when it opens and when a download ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderFacts {
    /// The models folder; `None` without a place to keep files (tests).
    pub dir: Option<PathBuf>,
    /// Whether the model is there.
    pub installed: Installed,
    /// Free bytes in the folder's volume, when they could be read.
    pub free: Option<u64>,
}

impl Default for FolderFacts {
    fn default() -> FolderFacts {
        FolderFacts {
            dir: None,
            installed: Installed::Missing,
            free: None,
        }
    }
}

/// The model download's state, one for the app.
pub struct ModelDownloadApp {
    /// The dialog is open.
    pub open: bool,
    /// What the download uses. `None`: the real one (HTTPS, the system's free space), made when
    /// a download starts. Tests put fakes here.
    pub env: Option<DownloadEnv>,
    /// The model offered: the list's default.
    pub model: &'static CatalogModel,
    /// The folder as last read.
    pub facts: FolderFacts,
    /// The last download's failure, shown in the dialog until the next one starts.
    pub last_error: Option<DownloadError>,
    /// A download ended with the model in place since the dialog was last closed: the dialog
    /// says "Downloaded" instead of "Already downloaded".
    pub finished_here: bool,
    /// "Stop" was pressed and the download's thread has not ended yet (it may wait on the
    /// network): "Stopping…", and "Stop" is off.
    pub stopping: bool,
    job: Option<DownloadJob>,
}

impl Default for ModelDownloadApp {
    fn default() -> ModelDownloadApp {
        ModelDownloadApp {
            open: false,
            env: None,
            model: models::default_model(),
            facts: FolderFacts::default(),
            last_error: None,
            finished_here: false,
            stopping: false,
            job: None,
        }
    }
}

impl std::fmt::Debug for ModelDownloadApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModelDownloadApp")
            .field("open", &self.open)
            .field("facts", &self.facts)
            .field("job", &self.job)
            .finish_non_exhaustive()
    }
}

impl ModelDownloadApp {
    /// Where the running download is; `None` when none runs.
    pub fn progress(&self) -> Option<DownloadSnapshot> {
        self.job.as_ref().map(DownloadJob::snapshot)
    }

    /// Whether a download runs.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn running(&self) -> bool {
        self.job.is_some()
    }
}

/// Whether "Download a Model…" is offered: only in an executable with the embedded engine, the
/// only one that reads model files (TR-20). The dialog itself opens in any build
/// (`--install-model`), with a note when the engine is missing.
pub fn offered() -> bool {
    EmbeddedBackend::built()
}

/// The models folder: `[translate] models_dir`, else the one of [`refdesk_core::Paths`].
pub fn models_dir(state: &AppState) -> Option<PathBuf> {
    let paths = state.paths.as_ref()?;
    Some(state.config.translate.models_dir_or(paths))
}

/// Reads the folder's facts (two file system calls; no download).
fn read_facts(state: &AppState) -> FolderFacts {
    let d = &state.translate.download;
    let Some(dir) = models_dir(state) else {
        return FolderFacts::default();
    };
    let free_space: fn(&Path) -> std::io::Result<u64> = match &d.env {
        Some(env) => env.free_space,
        None => refdesk_core::platform::free_space,
    };
    FolderFacts {
        installed: models::installed(d.model, &dir),
        free: free_space(&dir).ok(),
        dir: Some(dir),
    }
}

fn notice(state: &mut AppState, text: String, ctx: &egui::Context) {
    state.status_notice = Some(StatusNotice {
        text,
        until: ctx.input(|i| i.time) + NOTICE_SECS,
    });
    ctx.request_repaint();
}

/// Carries out a [`DownloadAction`] (from `dispatch` only).
pub fn dispatch(state: &mut AppState, action: DownloadAction, ctx: &egui::Context) {
    match action {
        DownloadAction::Show => {
            state.translate.download.facts = read_facts(state);
            state.translate.download.open = true;
        }
        DownloadAction::Close => {
            let d = &mut state.translate.download;
            d.open = false;
            d.finished_here = false;
        }
        DownloadAction::Start => start(state, ctx),
        DownloadAction::Stop => {
            let d = &mut state.translate.download;
            if let Some(job) = &d.job {
                job.cancel();
                d.stopping = true;
            }
        }
        DownloadAction::OpenFolder => {
            if let Some(dir) = state.translate.download.facts.dir.clone() {
                // Made when missing, so that there is something to open.
                if let Err(e) = std::fs::create_dir_all(&dir) {
                    log::warn!("cannot create {}: {e}", dir.display());
                }
                crate::views::help::open_path(state, &dir, ctx);
            }
        }
        // The launcher that opens the Help menu's web pages; an address is handed over as it is.
        DownloadAction::OpenLink(url) => crate::views::help::open_path(state, Path::new(url), ctx),
    }
    ctx.request_repaint();
}

/// Starts the download after the user's consent, unless one runs.
fn start(state: &mut AppState, ctx: &egui::Context) {
    if state.translate.download.job.is_some() {
        return;
    }
    let Some(dir) = models_dir(state) else {
        return;
    };
    let d = &mut state.translate.download;
    let env = d.env.clone().unwrap_or_default();
    d.last_error = None;
    d.finished_here = false;
    d.stopping = false;
    d.job = Some(DownloadJob::start(d.model, dir, env, notifier(ctx)));
}

/// Per frame, in `logic()`: takes the end of the download. A finished model is announced, the
/// model list is read again and the model is loaded again when translation was waiting for it
/// (`translate::model_installed`).
pub fn tick(state: &mut AppState, ctx: &egui::Context) {
    let Some(snapshot) = state.translate.download.progress() else {
        return;
    };
    let state_of = snapshot.state;
    if !matches!(state_of, DownloadState::Done(_) | DownloadState::Failed(_)) {
        return;
    }
    state.translate.download.job = None;
    state.translate.download.stopping = false;
    state.translate.download.facts = read_facts(state);
    match state_of {
        DownloadState::Done(path) => {
            log::info!("model downloaded: {}", path.display());
            state.translate.download.finished_here = true;
            notice(state, tr("download.done").to_owned(), ctx);
            crate::overlays::translate::model_installed(state, ctx);
        }
        DownloadState::Failed(DownloadError::AlreadyInstalled(_)) => {
            notice(state, tr("download.present").to_owned(), ctx);
            crate::overlays::translate::model_installed(state, ctx);
        }
        DownloadState::Failed(e) => {
            log::warn!("model download: {e}");
            let kept = part_kept(&state.translate.download.facts);
            notice(state, failure_text(&e, kept), ctx);
            state.translate.download.last_error = Some(e);
        }
        _ => {}
    }
}

// ------------------------------------------------------------------------------------------------
// Texts
// ------------------------------------------------------------------------------------------------

/// A size for people: `2.5 GB`, `850 MB`, `12 KB` (powers of 1000, as disks are sold).
pub fn size_text(bytes: u64) -> String {
    const KB: f64 = 1e3;
    const MB: f64 = 1e6;
    const GB: f64 = 1e9;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        format!("{:.0} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

/// The status bar's text for a running download.
pub fn progress_text(snapshot: &DownloadSnapshot) -> String {
    match snapshot.state {
        DownloadState::Running => {
            let percent = (snapshot.fraction() * 100.0).floor() as u32;
            tr("download.status.running")
                .replace("{percent}", &percent.to_string())
                .replace("{done}", &size_number(snapshot.done, snapshot.total))
                .replace("{total}", &size_text(snapshot.total))
        }
        DownloadState::Verifying => tr("download.status.verifying").to_owned(),
        _ => tr("download.status.checking").to_owned(),
    }
}

/// `bytes` in the unit [`size_text`] uses for `total`, without the unit (`0.9` of `2.5 GB`).
fn size_number(bytes: u64, total: u64) -> String {
    let unit = size_text(total);
    let scale = match unit.rsplit(' ').next() {
        Some("GB") => 1e9,
        Some("MB") => 1e6,
        Some("KB") => 1e3,
        _ => return bytes.to_string(),
    };
    let decimals = usize::from(scale >= 1e9);
    format!("{:.*}", decimals, bytes as f64 / scale)
}

/// Whether a partial download is in the folder (so that the next download continues it).
pub fn part_kept(facts: &FolderFacts) -> bool {
    matches!(facts.installed, Installed::Partial { .. })
}

/// Why a download failed, for a notice and the dialog. `part_kept`: what was received is still
/// there ([`part_kept`]), so the text says that downloading again continues it.
pub fn failure_text(e: &DownloadError, part_kept: bool) -> String {
    let resumes = |text: &str| {
        if part_kept {
            format!("{text} {}", tr("download.again_resumes"))
        } else {
            text.to_owned()
        }
    };
    let reason = match e {
        DownloadError::Cancelled => return resumes(tr("download.stopped")),
        DownloadError::Busy => return tr("download.busy").to_owned(),
        DownloadError::AlreadyInstalled(_) => return tr("download.present").to_owned(),
        DownloadError::Unverified(path) => {
            return tr("download.unverified").replace("{path}", &path.display().to_string());
        }
        DownloadError::NoSpace { need, free } => {
            return tr("download.no_space")
                .replace("{need}", &size_text(*need))
                .replace("{free}", &size_text(*free));
        }
        DownloadError::Network(message) => tr("download.err.network").replace("{message}", message),
        DownloadError::Http(status) => {
            tr("download.err.http").replace("{status}", &status.to_string())
        }
        DownloadError::BadResume(status) => {
            tr("download.err.resume").replace("{status}", &status.to_string())
        }
        DownloadError::WrongSize { expected, got } => tr("download.err.size")
            .replace("{expected}", &expected.to_string())
            .replace("{got}", &got.to_string()),
        DownloadError::WrongHash => tr("download.err.hash").to_owned(),
        DownloadError::Io(message) => tr("download.err.io").replace("{message}", message),
    };
    resumes(&tr("download.failed").replace("{reason}", &reason))
}

/// The progress text, or "Stopping…" once "Stop" was pressed.
fn running_text(d: &ModelDownloadApp, snapshot: &DownloadSnapshot) -> String {
    if d.stopping {
        tr("download.status.stopping").to_owned()
    } else {
        progress_text(snapshot)
    }
}

/// What the dialog offers.
#[derive(Clone, Debug, PartialEq)]
pub enum DialogKind {
    /// A download runs: its progress, "Stop" and "Close".
    Running(DownloadSnapshot),
    /// The model is there: "Open Folder" and "Close".
    Present,
    /// Another file is in the way: "Open Folder" and "Close".
    Unverified(PathBuf),
    /// Ready to start: "Accept and Download" (enabled when `can_start`) and "Cancel".
    Offer {
        /// Bytes from an earlier download that continue.
        resume: Option<u64>,
        /// Free bytes known to be too few: needed and free.
        no_space: Option<(u64, u64)>,
        /// A download can start (there is a folder and room).
        can_start: bool,
    },
}

/// What the dialog shows now.
pub fn dialog_kind(d: &ModelDownloadApp) -> DialogKind {
    if let Some(snapshot) = d.progress() {
        return DialogKind::Running(snapshot);
    }
    match &d.facts.installed {
        Installed::Present(_) => DialogKind::Present,
        Installed::Unverified(path) => DialogKind::Unverified(path.clone()),
        installed => {
            let have = match installed {
                Installed::Partial { bytes } => *bytes,
                _ => 0,
            };
            let need = d.model.total_size().saturating_sub(have) + models::SPACE_MARGIN;
            let no_space = d.facts.free.filter(|free| *free < need).map(|f| (need, f));
            DialogKind::Offer {
                resume: (have > 0).then_some(have),
                no_space,
                can_start: d.facts.dir.is_some() && no_space.is_none(),
            }
        }
    }
}

// ------------------------------------------------------------------------------------------------
// egui
// ------------------------------------------------------------------------------------------------

/// Draws the dialog while it is open (in the main window).
pub fn show_dialog(ctx: &egui::Context, state: &AppState, queue: &mut Vec<Action>) {
    let d = &state.translate.download;
    if !d.open {
        return;
    }
    let push = |queue: &mut Vec<Action>, a: DownloadAction| queue.push(Action::ModelDownload(a));
    let kind = dialog_kind(d);
    let model = d.model;
    let response = egui::Modal::new(egui::Id::unique("model_download")).show(ctx, |ui| {
        ui.set_max_width(460.0);
        ui.heading(tr("download.title"));
        ui.add_space(6.0);
        ui.strong(model.title);
        ui.label(tr("download.size").replace("{size}", &size_text(model.total_size())));
        ui.horizontal_wrapped(|ui| {
            ui.label(tr("download.source"));
            if ui.link(model.source).on_hover_text(model.source).clicked() {
                push(queue, DownloadAction::OpenLink(model.source));
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(tr("download.license"));
            if ui
                .link(model.license)
                .on_hover_text(model.license_url)
                .clicked()
            {
                push(queue, DownloadAction::OpenLink(model.license_url));
            }
        });
        ui.add_space(4.0);
        ui.add(egui::Label::new(tr("download.third_party")).wrap());
        ui.add_space(6.0);
        match &d.facts.dir {
            Some(dir) => {
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            tr("download.folder").replace("{dir}", &dir.display().to_string()),
                        )
                        .small(),
                    )
                    .wrap(),
                );
            }
            None => {
                ui.colored_label(ui.visuals().warn_fg_color, tr("download.no_folder"));
            }
        }
        if let Some(free) = d.facts.free {
            ui.label(
                RichText::new(tr("download.free").replace("{free}", &size_text(free))).small(),
            );
        }
        if !offered() {
            ui.colored_label(ui.visuals().warn_fg_color, tr("download.not_built"));
        }
        if let Some(e) = &d.last_error {
            let mut text = RichText::new(failure_text(e, part_kept(&d.facts)));
            // Stopping was the user's own choice: told, not warned about.
            if *e != DownloadError::Cancelled {
                text = text.color(ui.visuals().warn_fg_color);
            }
            ui.add(egui::Label::new(text).wrap());
        }
        ui.add_space(8.0);
        let mut close = false;
        match &kind {
            DialogKind::Running(snapshot) => {
                ui.add(egui::ProgressBar::new(snapshot.fraction()).text(running_text(d, snapshot)));
                ui.weak(tr("download.keeps_going"));
                ui.horizontal(|ui| {
                    let stop = egui::Button::new(tr("download.stop"));
                    if ui.add_enabled(!d.stopping, stop).clicked() {
                        push(queue, DownloadAction::Stop);
                    }
                    close |= ui.button(tr("download.close")).clicked();
                });
            }
            DialogKind::Present | DialogKind::Unverified(_) => {
                match &kind {
                    DialogKind::Unverified(path) => {
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    tr("download.unverified")
                                        .replace("{path}", &path.display().to_string()),
                                )
                                .color(ui.visuals().warn_fg_color),
                            )
                            .wrap(),
                        );
                    }
                    _ if d.finished_here => {
                        ui.strong(tr("download.finished"));
                    }
                    _ => {
                        ui.strong(tr("download.present"));
                    }
                }
                ui.horizontal(|ui| {
                    if ui.button(tr("download.open_folder")).clicked() {
                        push(queue, DownloadAction::OpenFolder);
                    }
                    close |= ui.button(tr("download.close")).clicked();
                });
            }
            DialogKind::Offer {
                resume,
                no_space,
                can_start,
            } => {
                if let Some(done) = resume {
                    ui.label(tr("download.resume").replace("{done}", &size_text(*done)));
                }
                if let Some((need, free)) = no_space {
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        tr("download.no_space")
                            .replace("{need}", &size_text(*need))
                            .replace("{free}", &size_text(*free)),
                    );
                }
                ui.horizontal(|ui| {
                    let agree = egui::Button::new(RichText::new(tr("download.agree")).strong());
                    if ui.add_enabled(*can_start, agree).clicked() {
                        push(queue, DownloadAction::Start);
                    }
                    close |= ui.button(tr("download.cancel")).clicked();
                });
            }
        }
        close
    });
    let escape = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    if response.inner || escape || response.backdrop_response.clicked() {
        push(queue, DownloadAction::Close);
    }
}

/// The running download in the status bar: its progress and "Stop" (TR-22). Drawn at the right
/// end of the bar, or left of the middle while a project import shows there; hidden while a
/// status notice is up (it lasts a few seconds).
pub fn show_status(ui: &mut egui::Ui, state: &AppState, bar: egui::Rect, queue: &mut Vec<Action>) {
    let Some(snapshot) = state.translate.download.progress() else {
        return;
    };
    if state.status_notice.is_some() {
        return;
    }
    let project_shown = state.project.import.is_some() || state.project.summary.is_some();
    let rect = if project_shown {
        egui::Rect::from_min_max(
            egui::pos2(bar.left(), bar.top()),
            egui::pos2(bar.center().x, bar.bottom()),
        )
    } else {
        egui::Rect::from_min_max(egui::pos2(bar.center().x, bar.top()), bar.max)
    };
    let mut strip = ui.new_child(
        UiBuilder::new()
            .id_salt("model_download_status")
            .max_rect(rect.shrink2(egui::vec2(8.0, 0.0)))
            .layout(Layout::right_to_left(Align::Center)),
    );
    let d = &state.translate.download;
    let stop = egui::Button::new(tr("download.stop")).small();
    if strip.add_enabled(!d.stopping, stop).clicked() {
        queue.push(Action::ModelDownload(DownloadAction::Stop));
    }
    let text = running_text(d, &snapshot);
    if strip
        .add(
            egui::Label::new(text)
                .truncate()
                .sense(egui::Sense::click()),
        )
        .clicked()
    {
        queue.push(Action::ModelDownload(DownloadAction::Show));
    }
    strip.add(egui::Spinner::new().size(12.0));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    use egui::accesskit::Role;
    use refdesk_core::models::fake::{FakeFetch, FreeSpace, model_of, pattern};
    use refdesk_core::{Prefs, TranslateBackendKind, TranslateConfig, TranslateError};

    use crate::action::dispatch;
    use crate::action::scroll_tests::ScratchDir;
    use crate::commands::{self, MenuGroup};
    use crate::overlays::translate::{self, Readiness, TranslateApp, fake};
    use crate::panels::explorer::{FolderOpener, OpenDone};

    const BYTES: usize = 2 * 1024 * 1024 + 77;

    /// Records the addresses and folders it is asked to open.
    #[derive(Default)]
    struct Opener(Mutex<Vec<String>>);

    impl FolderOpener for Opener {
        fn open_folder(&self, dir: &Path, done: OpenDone) {
            self.0.lock().expect("lock").push(dir.display().to_string());
            done(Ok(()));
        }
    }

    struct Setup {
        state: AppState,
        ctx: egui::Context,
        fetch: FakeFetch,
        log: Arc<fake::Log>,
        bytes: Vec<u8>,
        _dir: ScratchDir,
    }

    /// A state with paths under a scratch folder, fake translation backends, a fake download
    /// model, server and free space. Nothing touches the home folder or the network.
    fn setup(name: &str) -> Setup {
        let dir = ScratchDir::new(name);
        let ctx = egui::Context::default();
        let log = fake::Log::new();
        let mut state = AppState::new();
        state.paths = Some(dir.paths());
        state.translate = TranslateApp::new(fake::factory(&log));
        translate::start(&mut state, &ctx);
        let bytes = pattern(BYTES);
        let fetch = FakeFetch::new(bytes.clone());
        state.translate.download.model = model_of(&format!("{name}.gguf"), &bytes);
        state.translate.download.env = Some(fetch.env(FreeSpace::Plenty));
        Setup {
            state,
            ctx,
            fetch,
            log,
            bytes,
            _dir: dir,
        }
    }

    fn target(s: &Setup) -> PathBuf {
        models_dir(&s.state)
            .expect("models dir")
            .join(s.state.translate.download.model.files[0].name)
    }

    fn run(s: &mut Setup, action: DownloadAction) {
        dispatch(&mut s.state, Action::ModelDownload(action), &s.ctx);
    }

    /// Runs `tick` in frames until the download has ended and been taken.
    fn tick_until_done(s: &mut Setup) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while s.state.translate.download.running() {
            let state = &mut s.state;
            s.ctx
                .run_ui(egui::RawInput::default(), |ui| tick(state, ui.ctx()))
                .drop_without_applying_deltas();
            assert!(
                std::time::Instant::now() < deadline,
                "the download did not end"
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    /// Draws window 0 once (the dialog is drawn there) and returns the named nodes of the
    /// accessibility tree, and the actions queued.
    fn draw(s: &mut Setup) -> (Vec<(Role, String, bool)>, Vec<Action>) {
        s.ctx.enable_accesskit();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 900.0),
            )),
            ..Default::default()
        };
        let mut queue = Vec::new();
        let state = &mut s.state;
        let output = s.ctx.run_ui(input, |ui| {
            crate::windows::show_window(ui, state, 0, &mut queue);
        });
        let update = output.platform_output.accesskit_update.clone();
        output.drop_without_applying_deltas();
        let named = update
            .map(|u| u.nodes)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(_, n)| {
                let name = n.label().or_else(|| n.value())?.to_owned();
                Some((n.role(), name, n.is_disabled()))
            })
            .collect();
        (named, queue)
    }

    fn has(nodes: &[(Role, String, bool)], role: Role, name: &str) -> bool {
        nodes.iter().any(|(r, n, _)| *r == role && n == name)
    }

    // ---- the command ---------------------------------------------------------------------

    #[test]
    fn the_command_is_in_the_translation_model_menu_and_hidden_without_the_engine() {
        let command = commands::command(commands::MODEL_DOWNLOAD_COMMAND).expect("command");
        assert_eq!(command.menu, MenuGroup::View);
        assert_eq!(command.name_key, "cmd.view.translate_model_download");
        let state = AppState::new();
        assert!((command.enabled)(&state));
        assert_eq!(
            command.run(&state),
            Some(Action::ModelDownload(DownloadAction::Show))
        );
        assert!(!commands::hidden_in(commands::MODEL_DOWNLOAD_COMMAND, true));
        assert!(commands::hidden_in(commands::MODEL_DOWNLOAD_COMMAND, false));
        assert!(!commands::hidden_in("view.translate_mode", false));
        assert_eq!(
            commands::hidden(commands::MODEL_DOWNLOAD_COMMAND),
            !EmbeddedBackend::built()
        );
        // The last row of "Translation Model ▸", after a separator, with the engine only.
        let list = translate::ModelList::Loaded(vec!["a".into()]);
        let rows = translate::model_menu_rows(&list, "a", false, true);
        let n = rows.len();
        assert_eq!(rows[n - 2], translate::ModelRow::Separator);
        assert_eq!(rows[n - 1], translate::ModelRow::Download);
        let rows = translate::model_menu_rows(&list, "a", false, false);
        assert!(!rows.contains(&translate::ModelRow::Download));
        // The palette lists it where it is offered.
        let items = crate::overlays::palette::command_items(
            &state,
            crate::i18n::Lang::En,
            "Download a Model",
            &[],
        );
        assert_eq!(
            items
                .iter()
                .any(|i| i.command.id == commands::MODEL_DOWNLOAD_COMMAND),
            offered()
        );
    }

    // ---- texts ---------------------------------------------------------------------------

    #[test]
    fn sizes_and_progress_read_as_people_write_them() {
        assert_eq!(size_text(2_489_909_760), "2.5 GB");
        assert_eq!(size_text(850_000_000), "850 MB");
        assert_eq!(size_text(12_300), "12 KB");
        assert_eq!(size_text(12), "12 B");
        let running = DownloadSnapshot {
            state: DownloadState::Running,
            done: 921_266_611,
            total: 2_489_909_760,
        };
        assert_eq!(
            progress_text(&running),
            tr("download.status.running")
                .replace("{percent}", "37")
                .replace("{done}", "0.9")
                .replace("{total}", "2.5 GB")
        );
        let verifying = DownloadSnapshot {
            state: DownloadState::Verifying,
            ..running.clone()
        };
        assert_eq!(progress_text(&verifying), tr("download.status.verifying"));
    }

    #[test]
    fn failure_texts_say_whether_a_new_try_continues() {
        // Whether a part is left decides, not the kind of failure.
        let network = failure_text(&DownloadError::Network("reset".into()), true);
        assert!(network.contains("reset"), "{network}");
        assert!(network.contains(tr("download.again_resumes")), "{network}");
        let nothing = failure_text(&DownloadError::Network("reset".into()), false);
        assert!(!nothing.contains(tr("download.again_resumes")), "{nothing}");
        let http = failure_text(&DownloadError::Http(503), true);
        assert!(http.contains("503") && http.contains(tr("download.again_resumes")));
        let hash = failure_text(&DownloadError::WrongHash, false);
        assert!(!hash.contains(tr("download.again_resumes")), "{hash}");
        assert!(failure_text(&DownloadError::BadResume(206), true).contains("206"));
        assert_eq!(
            failure_text(&DownloadError::Cancelled, false),
            tr("download.stopped")
        );
        assert_eq!(
            failure_text(&DownloadError::Cancelled, true),
            format!(
                "{} {}",
                tr("download.stopped"),
                tr("download.again_resumes")
            )
        );
        assert_eq!(
            failure_text(&DownloadError::Busy, true),
            tr("download.busy")
        );
        let space = failure_text(
            &DownloadError::NoSpace {
                need: 2_600_000_000,
                free: 1_000_000_000,
            },
            false,
        );
        assert!(
            space.contains("2.6 GB") && space.contains("1.0 GB"),
            "{space}"
        );
    }

    // ---- the dialog ----------------------------------------------------------------------

    #[test]
    fn the_dialog_shows_the_model_its_links_and_the_consent() {
        let mut s = setup("dialog");
        s.state.translate.download.model = models::default_model();
        run(&mut s, DownloadAction::Show);
        assert!(s.state.translate.download.open);
        let (nodes, _) = draw(&mut s);
        assert!(has(&nodes, Role::Link, "Gemma Terms of Use"), "{nodes:?}");
        assert!(
            has(
                &nodes,
                Role::Link,
                "https://huggingface.co/mradermacher/translategemma-4b-it-GGUF"
            ),
            "{nodes:?}"
        );
        assert!(
            nodes
                .iter()
                .any(|(_, n, _)| n.contains("TranslateGemma 4B (Q4_K_M)")),
            "{nodes:?}"
        );
        assert!(
            nodes
                .iter()
                .any(|(_, n, _)| n == tr("download.third_party")),
            "{nodes:?}"
        );
        let agree = nodes
            .iter()
            .find(|(r, n, _)| *r == Role::Button && n == tr("download.agree"))
            .expect("the consent button");
        assert!(!agree.2, "enabled");
        assert!(has(&nodes, Role::Button, tr("download.cancel")));

        // The links go to the browser through the Help menu's launcher.
        let opener = Arc::new(Opener::default());
        s.state.help.opener = Arc::clone(&opener) as Arc<dyn FolderOpener>;
        run(
            &mut s,
            DownloadAction::OpenLink(models::default_model().license_url),
        );
        assert_eq!(
            *opener.0.lock().expect("lock"),
            ["https://ai.google.dev/gemma/terms"]
        );

        run(&mut s, DownloadAction::Close);
        assert!(!s.state.translate.download.open);
        let (nodes, _) = draw(&mut s);
        assert!(!has(&nodes, Role::Link, "Gemma Terms of Use"));
    }

    #[test]
    fn without_room_the_dialog_says_so_and_does_not_offer_to_start() {
        let mut s = setup("room");
        s.state.translate.download.env = Some(s.fetch.env(FreeSpace::None));
        run(&mut s, DownloadAction::Show);
        match dialog_kind(&s.state.translate.download) {
            DialogKind::Offer {
                no_space: Some((need, 0)),
                can_start: false,
                resume: None,
            } => assert_eq!(need, BYTES as u64 + models::SPACE_MARGIN),
            other => panic!("{other:?}"),
        }
        let (nodes, _) = draw(&mut s);
        let agree = nodes
            .iter()
            .find(|(r, n, _)| *r == Role::Button && n == tr("download.agree"))
            .expect("the consent button");
        assert!(agree.2, "disabled");
    }

    #[test]
    fn accepting_downloads_on_a_thread_and_ends_with_a_notice_and_the_model_list() {
        let mut s = setup("accept");
        run(&mut s, DownloadAction::Show);
        s.fetch.set(|f| {
            f.hold = true;
            f.hold_after = 1_000_000;
        });
        let lists_before = s.log.get(|i| i.list_calls);
        run(&mut s, DownloadAction::Start);
        assert!(s.state.translate.download.running());
        s.fetch.wait("the first bytes", |f| f.served >= 1_000_000);
        // The dialog shows the progress; the status bar too, with "Stop".
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        // Progress comes every 1% or 0.1 s, so it may stop short of the held byte.
        while s
            .state
            .translate
            .download
            .progress()
            .is_some_and(|p| p.state != DownloadState::Running || p.done == 0)
        {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(matches!(
            dialog_kind(&s.state.translate.download),
            DialogKind::Running(_)
        ));
        let progress = progress_text(&s.state.translate.download.progress().expect("running"));
        assert!(progress.contains('%'), "{progress}");
        let (nodes, _) = draw(&mut s);
        assert!(has(&nodes, Role::Button, tr("download.stop")), "{nodes:?}");
        assert!(
            nodes.iter().any(|(_, n, _)| *n == progress),
            "{progress} in {nodes:?}"
        );
        // Closed, it goes on.
        run(&mut s, DownloadAction::Close);
        s.fetch.set(|f| f.hold = false);
        tick_until_done(&mut s);
        assert_eq!(std::fs::read(target(&s)).expect("model"), s.bytes);
        assert_eq!(
            s.state.status_notice.as_ref().map(|n| n.text.as_str()),
            Some(tr("download.done"))
        );
        assert!(matches!(
            s.state.translate.download.facts.installed,
            Installed::Present(_)
        ));
        s.log
            .wait("the model list again", |i| i.list_calls > lists_before);
        // Opened again: "Downloaded" — it was downloaded here.
        run(&mut s, DownloadAction::Show);
        assert_eq!(
            dialog_kind(&s.state.translate.download),
            DialogKind::Present
        );
        let (nodes, _) = draw(&mut s);
        assert!(has(&nodes, Role::Button, tr("download.open_folder")));
        assert!(
            nodes.iter().any(|(_, n, _)| n == tr("download.finished")),
            "{nodes:?}"
        );
        assert!(!nodes.iter().any(|(_, n, _)| n == tr("download.present")));
        // Closed and opened again: "Already downloaded".
        run(&mut s, DownloadAction::Close);
        run(&mut s, DownloadAction::Show);
        let (nodes, _) = draw(&mut s);
        assert!(
            nodes.iter().any(|(_, n, _)| n == tr("download.present")),
            "{nodes:?}"
        );
    }

    #[test]
    fn stop_keeps_what_came_and_the_next_download_continues() {
        let mut s = setup("stop");
        s.fetch.set(|f| {
            f.hold = true;
            f.hold_after = 700_000;
        });
        run(&mut s, DownloadAction::Start);
        s.fetch.wait("the first bytes", |f| f.served >= 700_000);
        run(&mut s, DownloadAction::Show);
        run(&mut s, DownloadAction::Stop);
        // The thread still waits for the network: "Stopping…", and "Stop" is off.
        assert!(s.state.translate.download.stopping);
        let (nodes, _) = draw(&mut s);
        let stops: Vec<_> = nodes
            .iter()
            .filter(|(r, n, _)| *r == Role::Button && n == tr("download.stop"))
            .collect();
        assert!(
            !stops.is_empty() && stops.iter().all(|(_, _, off)| *off),
            "{nodes:?}"
        );
        assert!(
            nodes
                .iter()
                .any(|(_, n, _)| n.contains(tr("download.status.stopping"))),
            "{nodes:?}"
        );
        s.fetch.set(|f| f.hold = false);
        tick_until_done(&mut s);
        assert!(!s.state.translate.download.stopping);
        assert_eq!(
            s.state.status_notice.as_ref().map(|n| n.text.as_str()),
            Some(
                format!(
                    "{} {}",
                    tr("download.stopped"),
                    tr("download.again_resumes")
                )
                .as_str()
            )
        );
        assert_eq!(
            s.state.translate.download.last_error,
            Some(DownloadError::Cancelled)
        );
        let kept = match s.state.translate.download.facts.installed {
            Installed::Partial { bytes } => bytes,
            ref other => panic!("{other:?}"),
        };
        assert!(kept >= 700_000);
        assert!(matches!(
            dialog_kind(&s.state.translate.download),
            DialogKind::Offer {
                resume: Some(_),
                can_start: true,
                ..
            }
        ));
        run(&mut s, DownloadAction::Start);
        tick_until_done(&mut s);
        assert_eq!(s.fetch.requests()[1].1, kept);
        assert_eq!(std::fs::read(target(&s)).expect("model"), s.bytes);
        assert_eq!(s.state.translate.download.last_error, None);
    }

    #[test]
    fn a_model_already_there_is_told_and_not_downloaded() {
        let mut s = setup("there");
        let path = target(&s);
        std::fs::create_dir_all(path.parent().expect("dir")).expect("mkdir");
        std::fs::write(&path, &s.bytes).expect("write");
        run(&mut s, DownloadAction::Show);
        assert_eq!(
            dialog_kind(&s.state.translate.download),
            DialogKind::Present
        );
        let (nodes, _) = draw(&mut s);
        assert!(
            nodes.iter().any(|(_, n, _)| n == tr("download.present")),
            "{nodes:?}"
        );
        assert!(!has(&nodes, Role::Button, tr("download.agree")));
        // Started anyway (two windows raced): nothing is fetched.
        run(&mut s, DownloadAction::Start);
        tick_until_done(&mut s);
        assert!(s.fetch.requests().is_empty());
        assert_eq!(
            s.state.status_notice.as_ref().map(|n| n.text.as_str()),
            Some(tr("download.present"))
        );
        // Another file of the name is left alone, and the dialog says so.
        std::fs::write(&path, b"mine").expect("write");
        run(&mut s, DownloadAction::Show);
        assert_eq!(
            dialog_kind(&s.state.translate.download),
            DialogKind::Unverified(path.clone())
        );
    }

    #[test]
    fn a_downloaded_model_is_loaded_again_when_translation_waited_for_it() {
        let mut s = setup("reload");
        s.state.config.translate = TranslateConfig {
            backend: TranslateBackendKind::Embedded,
            ..TranslateConfig::default()
        };
        s.log
            .set(|i| i.warm_error = Some(TranslateError::ModelMissing("m".into())));
        translate::start(&mut s.state, &s.ctx);
        dispatch(&mut s.state, Action::ToggleTranslateMode, &s.ctx);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !matches!(s.state.translate.readiness, Readiness::Failed(_)) {
            let state = &mut s.state;
            s.ctx
                .run_ui(egui::RawInput::default(), |ui| {
                    translate::tick(state, ui.ctx())
                })
                .drop_without_applying_deltas();
            assert!(std::time::Instant::now() < deadline);
        }
        let generation = s.state.translate.generation;
        s.log.set(|i| i.warm_error = None);
        run(&mut s, DownloadAction::Start);
        tick_until_done(&mut s);
        assert!(s.state.translate.generation > generation, "rebuilt");
        assert_eq!(s.state.translate.readiness, Readiness::Loading);
        s.log.wait("the second warm-up", |i| i.warm_ups.len() == 2);
        assert_eq!(Prefs::default().translate_model, None);
    }

    #[test]
    fn a_ready_model_is_left_alone_by_a_download() {
        let mut s = setup("ready");
        dispatch(&mut s.state, Action::ToggleTranslateMode, &s.ctx);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while s.state.translate.readiness != Readiness::Ready {
            let state = &mut s.state;
            s.ctx
                .run_ui(egui::RawInput::default(), |ui| {
                    translate::tick(state, ui.ctx())
                })
                .drop_without_applying_deltas();
            assert!(std::time::Instant::now() < deadline);
        }
        let generation = s.state.translate.generation;
        run(&mut s, DownloadAction::Start);
        tick_until_done(&mut s);
        assert_eq!(s.state.translate.generation, generation);
        assert_eq!(s.state.translate.readiness, Readiness::Ready);
    }

    #[test]
    fn the_popup_offers_the_download_when_the_local_model_is_missing() {
        use crate::overlays::translate_popup::{PartState, offers_download};
        let hint = |backend| translate::FailureHint {
            backend,
            endpoint: "/m".into(),
            model: "m".into(),
            fallback_model: "f.gguf".into(),
            models_dir: "/m".into(),
        };
        let missing = PartState::Failed(TranslateError::ModelMissing("m".into()));
        assert_eq!(
            offers_download(&missing, &hint(TranslateBackendKind::Embedded)),
            offered()
        );
        assert!(!offers_download(
            &missing,
            &hint(TranslateBackendKind::Ollama)
        ));
        let fallback = PartState::Failed(TranslateError::Fallback {
            server: Box::new(TranslateError::Unreachable("x".into())),
            local: Box::new(TranslateError::ModelMissing("f.gguf".into())),
        });
        assert_eq!(
            offers_download(&fallback, &hint(TranslateBackendKind::Ollama)),
            offered()
        );
        let unreachable = PartState::Failed(TranslateError::Unreachable("x".into()));
        assert!(!offers_download(
            &unreachable,
            &hint(TranslateBackendKind::Ollama)
        ));
        assert!(!offers_download(
            &PartState::Running,
            &hint(TranslateBackendKind::Embedded)
        ));
    }
}
