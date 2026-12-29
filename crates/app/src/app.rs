//! `RefdeskApp`: the `eframe::App` implementation (`docs/ARCHITECTURE.md` §5.2).
//!
//! One frame:
//! 1. `logic()` turns outside events (the file chooser's result) into actions and runs the
//!    session save timer.
//! 2. `ui()` draws every window (`windows::show_all`); widgets only push actions onto the queue.
//! 3. The end of `ui()` dispatches the queue. Structure changes happen only there (rule R-6).
//!
//! At start the last session is restored (`session::start`); on exit it is saved.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use egui::Ui;
use refdesk_core::{IpcListener, IpcRequest, Prefs, Theme};

use crate::action::{Action, OpenTarget, apply_scroll_speed, dispatch_queued};
use crate::i18n::tr;
use crate::overlays::model_download::DownloadAction;
use crate::panels::explorer;
use crate::panels::global_search;
use crate::session::{self, Saver, Startup};
use crate::state::AppState;
use crate::theme;
use crate::views::{preload, textures};
use crate::windows;

/// The application.
pub struct RefdeskApp {
    state: AppState,
    /// Receives the files chosen in the dialog. `Some` while a dialog is open.
    dialog: Option<Receiver<Vec<PathBuf>>>,
    /// Receives the folder chosen in the folder dialog. `Some` while it is open (WS-1).
    folder_dialog: Option<Receiver<Option<PathBuf>>>,
    /// Requests from other `refdesk` processes (`refdesk_core::ipc`).
    remote: Receiver<IpcRequest>,
    /// Keeps the socket open for as long as the app lives.
    _listener: Option<IpcListener>,
    /// Saves the session and the document records (SES-5).
    saver: Saver,
}

impl RefdeskApp {
    /// Creates the app. `initial` is this process's own command line; it is handled like a
    /// request from another process, but the window is not raised. `remote` delivers the requests
    /// of other processes; `listener` is the open socket they arrive on, if there is one.
    /// `startup` holds the settings and the stored session.
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        initial: IpcRequest,
        remote: Receiver<IpcRequest>,
        listener: Option<IpcListener>,
        startup: Startup,
    ) -> RefdeskApp {
        theme::install(&cc.egui_ctx);
        apply_theme(&cc.egui_ctx, startup.config.theme);
        let (state, saver) = initial_state(startup, initial, &cc.egui_ctx);
        RefdeskApp {
            state,
            dialog: None,
            folder_dialog: None,
            remote,
            _listener: listener,
            saver,
        }
    }
}

/// The state the app starts with: the last session restored (when allowed), then the files of
/// the command line added as tabs (SES-2).
fn initial_state(startup: Startup, initial: IpcRequest, ctx: &egui::Context) -> (AppState, Saver) {
    let mut state = AppState::new();
    let saver = session::start(&mut state, startup, ctx);
    start_prefs(&mut state, ctx);
    state.actions.extend(actions_for_request(initial));
    (state, saver)
}

/// Reads `prefs.json` (when there is a place to read it from) and gives egui the scroll speed in
/// effect. egui has one setting for every window, so once is enough.
fn start_prefs(state: &mut AppState, ctx: &egui::Context) {
    if let Some(paths) = &state.paths {
        state.prefs = Prefs::load(&paths.prefs_file());
    }
    crate::panels::search_history::load_into(state);
    crate::panels::marks::load_into(state);
    apply_scroll_speed(state, ctx);
    crate::action::apply_markdown_line_length(state);
    crate::overlays::translate::start(state, ctx);
    crate::overlays::pretranslate::start(state, ctx);
    theme::apply_theme_setting(state, ctx);
}

/// Applies the `theme` setting.
fn apply_theme(ctx: &egui::Context, theme: Theme) {
    ctx.set_theme(match theme {
        Theme::System => egui::ThemePreference::System,
        Theme::Light => egui::ThemePreference::Light,
        Theme::Dark => egui::ThemePreference::Dark,
    });
}

impl RefdeskApp {
    /// Runs the save timer and schedules the frame a pending save needs.
    fn tick_saver(&mut self, ctx: &egui::Context) {
        session::poll_fingerprints(&mut self.state, ctx);
        let now = ctx.input(|i| i.time);
        if let Some(wait) = self.saver.tick(&mut self.state, now) {
            ctx.request_repaint_after(wait);
        }
    }
}

impl eframe::App for RefdeskApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if std::mem::take(&mut self.state.file_dialog_requested) && self.dialog.is_none() {
            self.dialog = Some(spawn_file_dialog(ctx));
        }
        poll_file_dialog(&mut self.dialog, &mut self.state.actions);
        if std::mem::take(&mut self.state.folder_dialog_requested) && self.folder_dialog.is_none() {
            self.folder_dialog = Some(spawn_folder_dialog(ctx));
        }
        poll_folder_dialog(&mut self.folder_dialog, &mut self.state.actions);
        // WP-71: the workspace watcher saw a change; scan again.
        explorer::poll_workspace(&self.state);
        // WP-91: chooser and clipboard results, the running import, the folder picker.
        crate::panels::project::tick(&mut self.state, ctx);
        if poll_remote_requests(&self.remote, &mut self.state.actions) {
            bring_to_front(ctx);
        }
        // WP-19: the page colours in effect (the system theme may change at any time).
        theme::sync_page_colors(&mut self.state, ctx);
        // WP-15: upload finished renders; drop textures of closed documents.
        textures::collect_rendered(ctx, &self.state.docs, &mut self.state.textures);
        // WP-17: render every page's preview in the background.
        preload::step(ctx, &mut self.state);
        // WP-55: the search in all open documents follows the open documents and its jobs.
        global_search::tick(&mut self.state, ctx);
        // WP-81: the model warm-up, the model list and the delayed save of translations.
        crate::overlays::translate::tick(&mut self.state, ctx);
        // WP-107: the end of a model download.
        crate::overlays::model_download::tick(&mut self.state, ctx);
        // WP-93: background translation follows the project, the focus and the power supply.
        crate::overlays::pretranslate::tick(&mut self.state, ctx);
        // WP-74: highlights for the views, the mark letter's wait, the delayed save of marks.
        crate::panels::marks::tick(&mut self.state, ctx);
        // WP-97: web pages the Help menu could not open are reported with their address.
        crate::views::help::tick(&mut self.state);
        // WP-41: save the session two seconds after it last changed.
        self.tick_saver(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let mut queue = std::mem::take(&mut self.state.actions);

        // Every window, with its menu bar; shortcuts go to the window that has the keyboard.
        windows::show_all(ui, &mut self.state, &mut queue);

        self.state.actions.append(&mut queue);
        let dispatched = !self.state.actions.is_empty();
        dispatch_queued(&mut self.state, &ctx);
        if dispatched {
            // The save timer runs in `logic()`; make sure it sees what just changed.
            ctx.request_repaint();
        }
    }

    fn on_exit(&mut self) {
        self.saver.save_now(&mut self.state);
        crate::overlays::translate::save_now(&mut self.state);
        crate::overlays::pretranslate::save_now(&mut self.state);
        crate::panels::marks::save_now(&mut self.state);
    }
}

/// What a request asks the application to do. A target that is a folder opens as the workspace
/// (WS-1), before the files, so the files get the focus. Telling a folder from a file is one
/// look at the disk per target, done here, by the instance that handles the request. A text to
/// find (`--find`) is searched for once the files are open.
fn actions_for_request(request: IpcRequest) -> Vec<Action> {
    match request {
        IpcRequest::Open { targets, find } => {
            let (folders, files): (Vec<OpenTarget>, Vec<OpenTarget>) = targets
                .into_iter()
                .partition(|t| t.page.is_none() && t.path.is_dir());
            let mut actions: Vec<Action> = folders
                .into_iter()
                .map(|t| Action::OpenFolder(t.path))
                .collect();
            if !files.is_empty() {
                actions.push(Action::OpenFiles(files));
            }
            if let Some(text) = find.filter(|t| !t.trim().is_empty()) {
                actions.push(Action::GlobalSearchFor(text));
            }
            actions
        }
        IpcRequest::Diff { left, right } => vec![Action::StartDiff { left, right }],
        // `--install-model` (TR-23): the dialog of the model download.
        IpcRequest::InstallModel => vec![Action::ModelDownload(DownloadAction::Show)],
    }
}

/// Moves the requests that other processes have sent so far into `actions`. Returns whether there
/// was any (even an empty `Open`, which only asks for the window to come forward).
fn poll_remote_requests(remote: &Receiver<IpcRequest>, actions: &mut Vec<Action>) -> bool {
    let mut any = false;
    while let Ok(request) = remote.try_recv() {
        any = true;
        actions.extend(actions_for_request(request));
    }
    any
}

/// Asks for the window to be shown. Wayland compositors may refuse a focus request from a window
/// that was not just activated, so the user's attention is requested too (GNOME then shows its
/// "is ready" notice).
fn bring_to_front(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
        egui::UserAttentionType::Informational,
    ));
}

/// The file name extensions the file choosers offer: PDF and Markdown (MD-1). The portal
/// matches them case by case, so the usual spellings are listed.
pub const DOCUMENT_EXTENSIONS: &[&str] = &["pdf", "PDF", "md", "MD", "markdown", "MARKDOWN"];

/// Opens the file chooser on its own thread so the UI never waits for it (rule R-1). The result
/// arrives on the returned channel; the thread then asks for a new frame.
fn spawn_file_dialog(ctx: &egui::Context) -> Receiver<Vec<PathBuf>> {
    let (tx, rx) = mpsc::channel();
    let ctx = ctx.clone();
    let spawned = std::thread::Builder::new()
        .name("file-dialog".into())
        .spawn(move || {
            let picked = rfd::FileDialog::new()
                .set_title(tr("dialog.title"))
                .add_filter(tr("dialog.filter"), DOCUMENT_EXTENSIONS)
                .pick_files()
                .unwrap_or_default();
            // The receiver is gone only when the app is shutting down.
            let _ = tx.send(picked);
            ctx.request_repaint();
        });
    if let Err(err) = spawned {
        // `tx` was dropped with the closure; the poll sees a closed channel and gives up.
        log::error!("could not start the file dialog thread: {err}");
    }
    rx
}

/// Checks (without blocking) whether the dialog has finished and queues `OpenFiles` for its
/// result. Clears `dialog` once it is finished or its thread is gone.
fn poll_file_dialog(dialog: &mut Option<Receiver<Vec<PathBuf>>>, actions: &mut Vec<Action>) {
    let Some(rx) = dialog else {
        return;
    };
    match rx.try_recv() {
        Ok(paths) => {
            *dialog = None;
            if !paths.is_empty() {
                let targets = paths
                    .into_iter()
                    .map(|path| OpenTarget { path, page: None })
                    .collect();
                actions.push(Action::OpenFiles(targets));
            }
        }
        Err(TryRecvError::Empty) => {}
        Err(TryRecvError::Disconnected) => *dialog = None,
    }
}

/// Opens the folder chooser on its own thread (rule R-1), like [`spawn_file_dialog`].
fn spawn_folder_dialog(ctx: &egui::Context) -> Receiver<Option<PathBuf>> {
    let (tx, rx) = mpsc::channel();
    let ctx = ctx.clone();
    let spawned = std::thread::Builder::new()
        .name("folder-dialog".into())
        .spawn(move || {
            let picked = rfd::FileDialog::new()
                .set_title(tr("dialog.folder_title"))
                .pick_folder();
            // The receiver is gone only when the app is shutting down.
            let _ = tx.send(picked);
            ctx.request_repaint();
        });
    if let Err(err) = spawned {
        log::error!("could not start the folder dialog thread: {err}");
    }
    rx
}

/// Checks (without blocking) whether the folder dialog has finished and queues `OpenFolder` for
/// its result. Clears `dialog` once it is finished or its thread is gone.
fn poll_folder_dialog(dialog: &mut Option<Receiver<Option<PathBuf>>>, actions: &mut Vec<Action>) {
    let Some(rx) = dialog else {
        return;
    };
    match rx.try_recv() {
        Ok(picked) => {
            *dialog = None;
            if let Some(path) = picked {
                actions.push(Action::OpenFolder(path));
            }
        }
        Err(TryRecvError::Empty) => {}
        Err(TryRecvError::Disconnected) => *dialog = None,
    }
}

#[cfg(test)]
mod tests;
