//! Translation mode, the backend, the cache and the model list: the app-wide part of the
//! translation feature (`docs/ARCHITECTURE.md` §5.12, TR-1, TR-7, TR-12). The popup of each view
//! is in [`super::translate_popup`].
//!
//! Only `dispatch` changes this state (R-6): [`toggle_mode`], [`translate_selection`],
//! [`set_model`], [`refresh_models`], [`retry_warm_up`]. [`tick`] runs in `logic()`: it takes the
//! results of the warm-up and of the model list, and saves the cache five seconds after it
//! changed. Every call to the server runs on a job thread (R-1).
//!
//! The texts of the status bar, the menu rows and the failure explanations are plain functions
//! ([`readiness_text`], [`error_text`], [`model_menu_rows`]), tested without egui (R-10).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use egui::Ui;
use refdesk_core::translate::embedded::file_of_identity;
use refdesk_core::{
    Paths, Prefs, TranslateBackend, TranslateBackendKind, TranslateConfig, TranslateError,
    TranslateJob, TranslateState, TranslationCache, atomic_write, backend_from_config,
    effective_translate_config, effective_translate_mode,
};

use crate::action::{Action, notifier};
use crate::i18n::tr;
use crate::state::{AppState, StatusNotice, Tab, TabId};

pub use super::translate_popup::ViewEnv;

/// The cache is written this long (seconds) after it first changed.
pub const CACHE_SAVE_DELAY: f64 = 5.0;
/// Seconds a translation notice stays in the status bar.
const NOTICE_SECS: f64 = 3.0;

/// Builds a backend for a configuration. The app uses [`backend_from_config`]; tests put in
/// fakes.
pub type BackendFactory = Arc<dyn Fn(&TranslateConfig) -> Arc<dyn TranslateBackend> + Send + Sync>;

/// Whether the model is ready.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Readiness {
    /// Translation mode is off; the model was not loaded on purpose.
    Off,
    /// The model is being loaded.
    Loading,
    /// The model is loaded.
    Ready,
    /// Loading failed, for this reason.
    Failed(TranslateError),
}

/// The names a failure explanation needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FailureHint {
    /// Which API.
    pub backend: TranslateBackendKind,
    /// The server address; for the embedded backend, the models folder.
    pub endpoint: String,
    /// The model in use.
    pub model: String,
    /// The local fallback model file.
    pub fallback_model: String,
    /// The local models folder.
    pub models_dir: String,
}

impl FailureHint {
    fn of(config: &TranslateConfig) -> FailureHint {
        let endpoint = match (&config.backend, &config.models_dir) {
            (TranslateBackendKind::Embedded, Some(dir)) => dir.display().to_string(),
            _ => config.endpoint(),
        };
        FailureHint {
            backend: config.backend,
            endpoint,
            model: config.model.clone(),
            fallback_model: config.fallback_model.clone(),
            models_dir: config
                .models_dir_or(&Paths::from_env())
                .display()
                .to_string(),
        }
    }
}

/// What the user can do about a failure, with the address and the model filled in.
pub fn error_text(e: &TranslateError, hint: &FailureHint) -> String {
    let fill = |key: &str| {
        tr(key)
            .replace("{endpoint}", &hint.endpoint)
            .replace("{model}", &hint.model)
    };
    let engine = |message: &str| tr("translate.err.engine").replace("{message}", message);
    match (e, hint.backend) {
        (TranslateError::Unreachable(_), TranslateBackendKind::Ollama) => {
            fill("translate.err.unreachable_ollama")
        }
        (TranslateError::Unreachable(_), TranslateBackendKind::OpenAi) => {
            fill("translate.err.unreachable_openai")
        }
        (TranslateError::ModelMissing(_), TranslateBackendKind::Ollama) => {
            fill("translate.err.model_missing_ollama")
        }
        (TranslateError::ModelMissing(_), TranslateBackendKind::OpenAi) => {
            fill("translate.err.model_missing_openai")
        }
        (TranslateError::ModelMissing(_), TranslateBackendKind::Embedded) => {
            fill("translate.err.model_missing_embedded")
        }
        (TranslateError::Unreachable(message), TranslateBackendKind::Embedded) => engine(message),
        (TranslateError::NotBuilt, _) => tr("translate.err.not_built").to_owned(),
        (TranslateError::Engine(message), _) => engine(message),
        (TranslateError::MissingApiKey(name), _) => {
            tr("translate.err.missing_api_key").replace("{name}", name)
        }
        (TranslateError::Fallback { server, local }, _) => {
            let local_hint = FailureHint {
                backend: TranslateBackendKind::Embedded,
                endpoint: hint.models_dir.clone(),
                model: hint.fallback_model.clone(),
                fallback_model: hint.fallback_model.clone(),
                models_dir: hint.models_dir.clone(),
            };
            tr("translate.err.fallback")
                .replace("{install}", install_model_text(local))
                .replace("{server}", &error_text(server, hint))
                .replace("{local}", &error_text(local, &local_hint))
        }
        (TranslateError::Http { status, message }, _) => tr("translate.err.http")
            .replace("{status}", &status.to_string())
            .replace("{message}", message),
        (TranslateError::Protocol(message), _) => {
            tr("translate.err.protocol").replace("{message}", message)
        }
        (TranslateError::Cancelled, _) => tr("translate.err.cancelled").to_owned(),
    }
}

/// What the fallback failure adds after the local model's error: where to download the default
/// model (WP-107), unless the executable has no engine to use it with.
pub fn install_model_text(local: &TranslateError) -> &'static str {
    match local {
        TranslateError::NotBuilt => "",
        _ => tr("translate.install_model"),
    }
}

/// Whether `e` means that the local model file is missing, so that downloading one is the fix
/// (the popup then offers "Download a Model…", TR-20).
pub fn needs_model_download(e: &TranslateError, backend: TranslateBackendKind) -> bool {
    match e {
        TranslateError::ModelMissing(_) => backend == TranslateBackendKind::Embedded,
        TranslateError::Fallback { local, .. } => {
            matches!(**local, TranslateError::ModelMissing(_))
        }
        _ => false,
    }
}

/// The short text next to the status bar button, and the explanation for its hover text.
/// Nothing while ready or off.
pub fn readiness_text(r: &Readiness, hint: &FailureHint) -> Option<(String, Option<String>)> {
    match r {
        Readiness::Off | Readiness::Ready => None,
        Readiness::Loading => Some((tr("translate.loading_model").to_owned(), None)),
        Readiness::Failed(e) => Some((
            tr("translate.unavailable").to_owned(),
            Some(error_text(e, hint)),
        )),
    }
}

/// The model list of the menu.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ModelList {
    /// Never asked for.
    #[default]
    NotLoaded,
    /// Being fetched.
    Loading,
    /// The models of the server.
    Loaded(Vec<String>),
    /// The server could not be asked.
    Failed(TranslateError),
}

/// One row of "View ▸ Translation Model".
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelRow {
    /// A model; `checked` for the one in use.
    Model {
        /// Its name.
        name: String,
        /// It is in use.
        checked: bool,
    },
    /// "Loading…".
    Loading,
    /// The list could not be fetched, with the reason on one line.
    Failed(String),
    /// The server has no models.
    Empty,
    /// A separator.
    Separator,
    /// "Use the Model of the Settings File"; enabled when a model was picked in the app.
    UseConfig {
        /// A model was picked in the app.
        enabled: bool,
    },
    /// "Refresh the List".
    Refresh,
    /// "Download a Model…" (WP-107), after a separator; only with the embedded engine.
    Download,
}

/// The rows of the model menu: the models (the one in use checked, and added as one more row
/// when the server does not list it), then the two fixed rows, then "Download a Model…" when
/// `download` (an executable with the embedded engine).
pub fn model_menu_rows(
    list: &ModelList,
    current: &str,
    picked: bool,
    download: bool,
) -> Vec<ModelRow> {
    let mut rows = Vec::new();
    let current_row = ModelRow::Model {
        name: current.to_string(),
        checked: true,
    };
    match list {
        ModelList::NotLoaded | ModelList::Loading => {
            rows.push(ModelRow::Loading);
            rows.push(current_row);
        }
        ModelList::Failed(e) => {
            let reason = e.to_string();
            rows.push(ModelRow::Failed(
                tr("menu.translate_model_failed").replace("{}", &reason),
            ));
            rows.push(current_row);
        }
        ModelList::Loaded(names) => {
            if names.is_empty() {
                rows.push(ModelRow::Empty);
            }
            for name in names {
                rows.push(ModelRow::Model {
                    name: name.clone(),
                    checked: name == current,
                });
            }
            if !names.iter().any(|n| n == current) {
                rows.push(current_row);
            }
        }
    }
    rows.push(ModelRow::Separator);
    rows.push(ModelRow::UseConfig { enabled: picked });
    rows.push(ModelRow::Refresh);
    if download {
        rows.push(ModelRow::Separator);
        rows.push(ModelRow::Download);
    }
    rows
}

/// The text of a model row: the name with a check mark for the one in use.
pub fn model_row_text(name: &str, checked: bool) -> String {
    if checked {
        format!("✓ {name}")
    } else {
        format!("\u{2003} {name}")
    }
}

/// What a model list fetch gives.
type ModelsResult = Result<Vec<String>, TranslateError>;

/// A model list fetched on its own thread.
struct ModelsJob {
    cancel: Arc<AtomicBool>,
    result: Arc<Mutex<Option<ModelsResult>>>,
}

impl Drop for ModelsJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl ModelsJob {
    fn start(backend: Arc<dyn TranslateBackend>, ctx: &egui::Context) -> ModelsJob {
        let cancel = Arc::new(AtomicBool::new(false));
        let result: Arc<Mutex<Option<ModelsResult>>> = Arc::default();
        let (c, r, wake) = (Arc::clone(&cancel), Arc::clone(&result), notifier(ctx));
        let spawned = std::thread::Builder::new()
            .name("refdesk-translate-models".into())
            .spawn(move || {
                let got = backend.models(&c);
                *r.lock().unwrap_or_else(PoisonError::into_inner) = Some(got);
                if !c.load(Ordering::Relaxed) {
                    wake();
                }
            });
        if let Err(e) = spawned {
            *result.lock().unwrap_or_else(PoisonError::into_inner) = Some(Err(
                TranslateError::Protocol(format!("cannot start a thread: {e}")),
            ));
        }
        ModelsJob { cancel, result }
    }

    fn take(&self) -> Option<ModelsResult> {
        self.result
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }
}

/// The translation feature's state, one for the app (`AppState.translate`).
pub struct TranslateApp {
    /// Translation mode is on (TR-1).
    pub mode: bool,
    /// The backend for the configuration and the picked model.
    pub backend: Arc<dyn TranslateBackend>,
    /// Builds backends (when the model changes).
    pub factory: BackendFactory,
    /// Finished translations, shared with the views.
    pub cache: Arc<Mutex<TranslationCache>>,
    /// Whether the model is ready.
    pub readiness: Readiness,
    /// The backend's configuration (with the picked model), for texts.
    pub settings: TranslateConfig,
    /// Bumped whenever the backend is replaced.
    pub generation: u64,
    warm_up: Option<TranslateJob>,
    models: ModelList,
    models_job: Option<ModelsJob>,
    cache_dirty_since: Option<f64>,
    /// Set once the cache file has been read (it is read on a thread at start).
    cache_loaded: Arc<AtomicBool>,
    /// Downloading the model (WP-107): one for the app.
    pub download: super::model_download::ModelDownloadApp,
}

impl Default for TranslateApp {
    fn default() -> TranslateApp {
        TranslateApp::new(Arc::new(|c: &TranslateConfig| backend_from_config(c)))
    }
}

impl TranslateApp {
    /// Translation off, the default configuration, an empty cache. Contacts nothing.
    pub fn new(factory: BackendFactory) -> TranslateApp {
        let settings = TranslateConfig::default();
        TranslateApp {
            mode: false,
            backend: factory(&settings),
            factory,
            cache: Arc::default(),
            readiness: Readiness::Off,
            settings,
            generation: 0,
            warm_up: None,
            models: ModelList::NotLoaded,
            models_job: None,
            cache_dirty_since: None,
            cache_loaded: Arc::new(AtomicBool::new(true)),
            download: Default::default(),
        }
    }

    /// The names for failure texts.
    pub fn hint(&self) -> FailureHint {
        FailureHint::of(&self.settings)
    }

    /// What the views get for a frame.
    pub fn view_env(&self, overlay_open: bool) -> ViewEnv {
        ViewEnv {
            mode: self.mode,
            backend: Arc::clone(&self.backend),
            cache: Arc::clone(&self.cache),
            readiness: self.readiness.clone(),
            word_with_sentence: self.settings.word_with_sentence,
            generation: self.generation,
            overlay_open,
            hint: self.hint(),
            pre_lookup: None,
            pre: None,
        }
    }

    /// The model list as the menu sees it.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn models(&self) -> &ModelList {
        &self.models
    }

    /// Whether the cache file has been read.
    pub fn cache_loaded(&self) -> bool {
        self.cache_loaded.load(Ordering::Acquire)
    }

    fn start_warm_up(&mut self, ctx: &egui::Context) {
        self.readiness = Readiness::Loading;
        self.warm_up = Some(TranslateJob::warm_up(
            Arc::clone(&self.backend),
            notifier(ctx),
        ));
    }

    fn start_models(&mut self, ctx: &egui::Context) {
        self.models = ModelList::Loading;
        self.models_job = Some(ModelsJob::start(Arc::clone(&self.backend), ctx));
    }

    /// Builds the backend for `config` and `prefs`.
    fn rebuild(&mut self, config: &TranslateConfig, prefs: &Prefs) {
        self.settings = effective_translate_config(prefs, config);
        if self.settings.backend == TranslateBackendKind::Embedded
            && self.settings.models_dir.is_none()
        {
            // Settled once so that texts can name the folder the backend reads.
            self.settings.models_dir = Some(Paths::from_env().models_dir());
        }
        let old = std::mem::replace(&mut self.backend, (self.factory)(&self.settings));
        drop_in_background(old);
        self.generation += 1;
        self.warm_up = None;
        self.models_job = None;
        self.models = ModelList::NotLoaded;
    }
}

/// Drops a replaced backend on a helper thread: the embedded engine waits there until its model
/// is freed (R-1). Other jobs may still hold it; then it goes when they end.
fn drop_in_background(backend: Arc<dyn TranslateBackend>) {
    let spawned = std::thread::Builder::new()
        .name("refdesk-translate-drop".into())
        .spawn(move || drop(backend));
    // Without a thread the backend went with the closure, here.
    if let Err(e) = spawned {
        log::warn!("cannot start a thread to drop the old translation backend: {e}");
    }
}

/// Sets the feature up at start, after `prefs.json` was read: the backend for the settings, the
/// cache read on a thread, and the warm-up when translation mode was left on.
pub fn start(state: &mut AppState, ctx: &egui::Context) {
    let (config, prefs) = (state.config.translate.clone(), state.prefs.clone());
    let t = &mut state.translate;
    t.rebuild(&config, &prefs);
    t.mode = effective_translate_mode(&prefs);
    if let Some(paths) = &state.paths {
        load_cache(t, paths.translations_file());
    }
    if t.mode {
        t.start_warm_up(ctx);
        t.start_models(ctx);
    } else {
        t.readiness = Readiness::Off;
    }
}

/// Reads the cache file on a thread and puts it in place when done.
fn load_cache(t: &mut TranslateApp, path: std::path::PathBuf) {
    let loaded = Arc::new(AtomicBool::new(false));
    t.cache_loaded = Arc::clone(&loaded);
    let cache = Arc::clone(&t.cache);
    let spawned = std::thread::Builder::new()
        .name("refdesk-translations-load".into())
        .spawn(move || {
            let read = TranslationCache::load(&path);
            let mut slot = cache.lock().unwrap_or_else(PoisonError::into_inner);
            // Translations made in the first moments are dropped rather than the whole file.
            *slot = read;
            loaded.store(true, Ordering::Release);
        });
    if let Err(e) = spawned {
        log::warn!("cannot read the translation cache: {e}");
        t.cache_loaded.store(true, Ordering::Release);
    }
}

fn notice(state: &mut AppState, text: String, ctx: &egui::Context) {
    state.status_notice = Some(StatusNotice {
        text,
        until: ctx.input(|i| i.time) + NOTICE_SECS,
    });
    ctx.request_repaint();
}

fn save_prefs(state: &AppState) {
    if let Some(paths) = &state.paths
        && let Err(err) = state.prefs.save(&paths.prefs_file())
    {
        log::warn!("could not save {}: {err}", paths.prefs_file().display());
    }
}

/// Closes the translation popup of every PDF view and drops its jobs.
fn close_all_popups(state: &mut AppState) {
    let ids: Vec<TabId> = state.tabs.iter().map(|(id, _)| id).collect();
    for id in ids {
        if let Some(Tab::Pdf(pdf)) = state.tabs.get_mut(id) {
            pdf.ui.translate.close();
        }
    }
}

/// `ToggleTranslateMode`: switches translation mode, remembers it in `prefs.json`, loads the
/// model when it goes on and drops popups and jobs when it goes off.
pub fn toggle_mode(state: &mut AppState, ctx: &egui::Context) {
    let on = !state.translate.mode;
    state.translate.mode = on;
    state.prefs.translate_mode = Some(on);
    save_prefs(state);
    if on {
        state.translate.start_warm_up(ctx);
        if !matches!(state.translate.models, ModelList::Loaded(_)) {
            state.translate.start_models(ctx);
        }
        notice(state, tr("status.translate_on").to_owned(), ctx);
    } else if state.pretranslate.keeps_model() {
        // Background translation goes on with the model loaded (TR-15).
        close_all_popups(state);
        notice(state, tr("status.translate_off").to_owned(), ctx);
    } else {
        state.translate.readiness = Readiness::Off;
        state.translate.warm_up = None;
        close_all_popups(state);
        // The embedded engine gives its GPU memory back now (TR-14).
        state.translate.backend.release();
        notice(state, tr("status.translate_off").to_owned(), ctx);
    }
}

/// Background translation goes on (or resumes): the model is loaded as for translation mode,
/// unless it already is or is loading.
pub fn warm_up_for_background(state: &mut AppState, ctx: &egui::Context) {
    if state.translate.readiness == Readiness::Off {
        state.translate.start_warm_up(ctx);
    }
}

/// Background translation went off: the model goes too when translation mode is off.
pub fn release_if_unused(state: &mut AppState) {
    if state.translate.mode {
        return;
    }
    let t = &mut state.translate;
    t.readiness = Readiness::Off;
    t.warm_up = None;
    t.backend.release();
}

/// `TranslateSelection`: translates the selection of a PDF tab once, in translation mode or not.
pub fn translate_selection(state: &mut AppState, tab: TabId, ctx: &egui::Context) {
    let env = state
        .translate
        .view_env(state.palette.open.is_some())
        .with_pretranslate(state.pretranslate.lookup());
    let AppState { docs, tabs, .. } = state;
    let Some(Tab::Pdf(pdf)) = tabs.get_mut(tab) else {
        return;
    };
    let (Some(doc), Some(sel)) = (docs.get(pdf.doc), pdf.ui.selection.active()) else {
        return;
    };
    let env = env.for_doc(doc.path());
    let generation = doc.info().map_or(0, |i| i.generation);
    let texts = |p: u32| doc.page_text(p);
    let retry = super::translate_popup::open_selection(
        &mut pdf.ui.translate,
        &env,
        sel,
        &texts,
        generation,
        ctx,
    );
    if retry {
        retry_warm_up(state, ctx);
    }
    ctx.request_repaint();
}

/// `RetryTranslateWarmUp`: a request was made while loading the model had failed; in
/// translation mode, try loading it again (the server may have been started since).
pub fn retry_warm_up(state: &mut AppState, ctx: &egui::Context) {
    let t = &mut state.translate;
    if t.mode && matches!(t.readiness, Readiness::Failed(_)) {
        t.start_warm_up(ctx);
    }
}

/// `SetTranslateModel`: remembers the model picked in the app (`None`: the one of
/// `config.toml`), builds the backend for it, drops popups and jobs, loads the new model in
/// translation mode (or while background translation keeps it) and fetches the list again.
pub fn set_model(state: &mut AppState, model: Option<String>, ctx: &egui::Context) {
    state.prefs.translate_model = model.filter(|m| !m.trim().is_empty());
    save_prefs(state);
    let (config, prefs) = (state.config.translate.clone(), state.prefs.clone());
    state.translate.backend.release();
    state.translate.rebuild(&config, &prefs);
    close_all_popups(state);
    if state.translate.mode || state.pretranslate.keeps_model() {
        // Background translation needs the new model loaded too (TR-19).
        state.translate.start_warm_up(ctx);
    }
    state.translate.start_models(ctx);
    let name = state.translate.settings.model.clone();
    notice(
        state,
        tr("status.translate_model").replace("{}", &name),
        ctx,
    );
}

/// A model was downloaded (WP-107, TR-22): the model list is read again and, unless a model is
/// loaded or loading, the backend is built again so that it finds the new file (the embedded
/// engine looks for its file when it is made). When loading had failed and translation (or
/// background translation) wants the model, it is loaded again.
pub fn model_installed(state: &mut AppState, ctx: &egui::Context) {
    let readiness = state.translate.readiness.clone();
    if !matches!(readiness, Readiness::Ready | Readiness::Loading) {
        let (config, prefs) = (state.config.translate.clone(), state.prefs.clone());
        state.translate.backend.release();
        state.translate.rebuild(&config, &prefs);
        close_all_popups(state);
        let wanted = state.translate.mode || state.pretranslate.keeps_model();
        if wanted && matches!(readiness, Readiness::Failed(_)) {
            state.translate.start_warm_up(ctx);
        } else if !wanted {
            state.translate.readiness = Readiness::Off;
        }
    }
    state.translate.start_models(ctx);
}

/// `RefreshTranslateModels`: fetches the model list again.
pub fn refresh_models(state: &mut AppState, ctx: &egui::Context) {
    state.translate.start_models(ctx);
}

/// Per frame, in `logic()`: takes the end of the warm-up and of the model list, and saves the
/// cache [`CACHE_SAVE_DELAY`] seconds after it changed (on a thread).
pub fn tick(state: &mut AppState, ctx: &egui::Context) {
    let now = ctx.input(|i| i.time);
    let t = &mut state.translate;
    if let Some(job) = &t.warm_up {
        let snap = job.snapshot();
        match &snap.state {
            TranslateState::Running => {}
            TranslateState::Done => {
                t.readiness = Readiness::Ready;
                t.warm_up = None;
            }
            TranslateState::Failed(e) => {
                t.readiness = Readiness::Failed(e.clone());
                t.warm_up = None;
            }
        }
    }
    if let Some(result) = t.models_job.as_ref().and_then(ModelsJob::take) {
        t.models = match result {
            Ok(names) => ModelList::Loaded(names),
            Err(e) => ModelList::Failed(e),
        };
        t.models_job = None;
    }
    let dirty = t
        .cache
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .dirty();
    if !dirty || !t.cache_loaded() {
        t.cache_dirty_since = None;
        return;
    }
    let since = *t.cache_dirty_since.get_or_insert(now);
    let left = CACHE_SAVE_DELAY - (now - since);
    if left > 0.0 {
        ctx.request_repaint_after(Duration::from_secs_f64(left));
        return;
    }
    t.cache_dirty_since = None;
    if let Some(paths) = &state.paths {
        save_cache_in_background(&state.translate.cache, paths);
    }
}

/// Writes the cache on a thread; the bytes are made here so that later changes wait for the
/// next save.
fn save_cache_in_background(cache: &Arc<Mutex<TranslationCache>>, paths: &Paths) {
    let bytes = {
        let mut c = cache.lock().unwrap_or_else(PoisonError::into_inner);
        let bytes = c.to_bytes();
        c.mark_saved();
        bytes
    };
    let path = paths.translations_file();
    match bytes {
        Ok(bytes) => {
            let spawned = std::thread::Builder::new()
                .name("refdesk-translations-save".into())
                .spawn(move || {
                    if let Err(e) = atomic_write(&path, &bytes) {
                        log::warn!("could not save {}: {e}", path.display());
                    }
                });
            if let Err(e) = spawned {
                log::warn!("cannot save the translation cache: {e}");
            }
        }
        Err(e) => log::warn!("cannot encode the translation cache: {e}"),
    }
}

/// Saves the cache now, when it changed (at exit).
pub fn save_now(state: &mut AppState) {
    let Some(paths) = &state.paths else {
        return;
    };
    if !state.translate.cache_loaded() {
        return;
    }
    let mut cache = state
        .translate
        .cache
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if !cache.dirty() {
        return;
    }
    match cache.save(&paths.translations_file()) {
        Ok(()) => cache.mark_saved(),
        Err(e) => log::warn!(
            "could not save {}: {e}",
            paths.translations_file().display()
        ),
    }
}

// ------------------------------------------------------------------------------------------------
// egui
// ------------------------------------------------------------------------------------------------

/// The model the menu marks as in use: for the embedded backend the file it loads (which may
/// differ from the configured name), else the configured name.
pub fn current_model(t: &TranslateApp) -> String {
    let identity = t.backend.identity();
    match t.settings.backend {
        TranslateBackendKind::Embedded => {
            file_of_identity(&identity).map_or_else(|| t.settings.model.clone(), str::to_string)
        }
        _ => t.settings.model.clone(),
    }
}

/// The hover text of the status bar button: the model, the backend and its address; for the
/// embedded backend the model file and its folder.
pub fn button_tooltip(t: &TranslateApp) -> String {
    if t.settings.backend == TranslateBackendKind::Embedded {
        return tr("translate.tooltip_embedded")
            .replace("{model}", &current_model(t))
            .replace("{dir}", &t.hint().endpoint);
    }
    tr("translate.tooltip")
        .replace("{model}", &t.settings.model)
        .replace("{backend}", t.settings.backend.name())
        .replace("{endpoint}", &t.settings.endpoint())
}

/// The accessible name of the status bar button, which says whether the mode is on.
pub fn button_label(mode: bool) -> &'static str {
    if mode {
        tr("translate.button_on")
    } else {
        tr("translate.button_off")
    }
}

/// The "Translate" toggle, with fallback state and readiness next to it.
pub fn status_button(ui: &mut Ui, state: &AppState, queue: &mut Vec<Action>) {
    let t = &state.translate;
    let shortcut = crate::commands::shortcut_text("view.translate_mode");
    let mut tip = button_tooltip(t);
    if let Some(keys) = shortcut {
        tip = format!("{tip}\n{} ({keys})", tr("cmd.view.translate_mode"));
    }
    let response = ui
        .add(egui::Button::selectable(t.mode, tr("translate.button")))
        .on_hover_text(tip);
    let label = button_label(t.mode);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, t.mode, label));
    if response.clicked() {
        queue.push(Action::ToggleTranslateMode);
    }
    if t.backend.local_fallback_active() {
        ui.weak(tr("translate.local_fallback_active"));
    }
    if !t.mode {
        return;
    }
    if let Some((text, why)) = readiness_text(&t.readiness, &t.hint()) {
        match why {
            Some(why) => {
                ui.colored_label(ui.visuals().warn_fg_color, text)
                    .on_hover_text(why);
            }
            None => {
                ui.weak(text);
            }
        }
    }
}

/// "Translation Model ▸": the server's models, then "Use the Model of the Settings File" and
/// "Refresh the List" (TR-12).
pub fn model_menu(ui: &mut Ui, state: &AppState, queue: &mut Vec<Action>) {
    let t = &state.translate;
    ui.menu_button(tr("menu.translate_model"), |ui| {
        if matches!(t.models, ModelList::NotLoaded) {
            queue.push(Action::RefreshTranslateModels);
        }
        let picked = state.prefs.translate_model.is_some();
        let download = super::model_download::offered();
        for row in model_menu_rows(&t.models, &current_model(t), picked, download) {
            match row {
                ModelRow::Model { name, checked } => {
                    let button =
                        egui::Button::new(model_row_text(&name, checked)).selected(checked);
                    if ui.add(button).clicked() {
                        if !checked {
                            queue.push(Action::SetTranslateModel(Some(name)));
                        }
                        ui.close();
                    }
                }
                ModelRow::Loading => {
                    ui.weak(tr("menu.translate_model_loading"));
                }
                ModelRow::Failed(text) => {
                    ui.colored_label(ui.visuals().warn_fg_color, text);
                }
                ModelRow::Empty => {
                    ui.weak(tr("menu.translate_model_empty"));
                }
                ModelRow::Separator => {
                    ui.separator();
                }
                ModelRow::UseConfig { enabled } => {
                    let button = egui::Button::new(tr("menu.translate_model_config"));
                    if ui.add_enabled(enabled, button).clicked() {
                        queue.push(Action::SetTranslateModel(None));
                        ui.close();
                    }
                }
                ModelRow::Refresh => {
                    if ui.button(tr("menu.translate_model_refresh")).clicked() {
                        queue.push(Action::RefreshTranslateModels);
                    }
                }
                ModelRow::Download => {
                    // The command's row of the table, drawn here instead of in the View menu.
                    if let Some(command) =
                        crate::commands::command(crate::commands::MODEL_DOWNLOAD_COMMAND)
                        && ui
                            .add_enabled(
                                (command.enabled)(state),
                                egui::Button::new(tr(command.name_key)),
                            )
                            .clicked()
                    {
                        queue.extend(command.run(state));
                        ui.close();
                    }
                }
            }
        }
    });
}

/// A scripted backend for tests: records what it is asked, answers from a script or piece by
/// piece as the test feeds it, and notices cancellation.
#[cfg(test)]
pub(crate) mod fake;

#[cfg(test)]
mod tests;
