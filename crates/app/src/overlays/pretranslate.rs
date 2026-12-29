//! Background translation: the documents of a project translated ahead of reading, sentence by
//! sentence (`docs/ARCHITECTURE.md` §4.16, TR-15 ~ 19).
//!
//! The work is core's [`PretranslateJob`]; this module decides what it works on and shows how
//! far it got:
//!
//! * It is only for projects (`refdesk_core::project`). Whether it is on, and paused, is kept in
//!   the project's own `pretranslate.json`.
//! * One document at a time ([`pick_document`]): the focused PDF tab's document, else another
//!   open project document, else the rest of the project in explorer order (opened in the
//!   background, closed when done). A focus that moves to another project document takes the
//!   job there once the page in progress is done ([`plan`]).
//! * The page being read in the focused view goes to the job's page order half a second after
//!   the scrolling stopped ([`PageReporter`]).
//! * A translation the user asked for comes first: the shared [`Hub::busy`] flag is raised when a
//!   popup starts a job and while the model loads; the job does not send a segment while it is up.
//! * Popups read the stores of the open project documents ([`Lookup`]); a store is read on a
//!   thread when its document opens, and the job fills the same copy.
//! * It pauses on battery power ([`refdesk_core::platform::on_battery`]: the power supplies on
//!   Linux, `GetSystemPowerStatus` on Windows; read every 30 seconds on a thread) unless
//!   `[translate] pretranslate_on_battery` says otherwise.
//!
//! Only `dispatch` changes this state through [`toggle`], [`toggle_pause`] and [`clear`] (R-6);
//! [`tick`] runs in `logic()`. Files, fingerprints and the server are only touched on threads
//! (R-1). The decisions and texts are plain functions, tested without egui (R-10).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use egui::Ui;
use refdesk_core::project;
use refdesk_core::translate::pretranslate::{document_key, list, remove_all};
use refdesk_core::translate::{
    PageSource, PretranslateJob, PretranslateOptions, PretranslateOrder, PretranslateSettings,
    PretranslateSetup, PretranslateSnapshot, PretranslateStatus, PretranslateStore, SharedStore,
    store_path,
};
use refdesk_core::{DocumentHandle, TranslateError, fingerprint_file};

use crate::action::{Action, notifier};
use crate::i18n::tr;
use crate::overlays::translate::{FailureHint, Readiness, error_text};
use crate::panels::toc::reading_location;
use crate::state::{AppState, StatusNotice, Tab, normalize_path};

/// Seconds after the app starts (or a project opens) before a job that was on goes on.
pub const RESUME_DELAY: f64 = 10.0;
/// Seconds the page being read must stay the same before the job hears of it.
pub const PAGE_SETTLE: f64 = 0.5;
/// How often the power supply is read.
pub const POWER_POLL: Duration = Duration::from_secs(30);
/// Seconds a notice stays in the status bar.
const NOTICE_SECS: f64 = 3.0;
/// How long a clearing waits for the job thread to let go of its store.
const CLEAR_WAIT: Duration = Duration::from_secs(10);

// ------------------------------------------------------------------------------------------------
// Pure decisions
// ------------------------------------------------------------------------------------------------

/// Why the job is paused, if it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PauseReason {
    /// The user paused it.
    User,
    /// The machine runs on battery.
    Battery,
}

/// The pause in effect: the user's, else the battery's (unless allowed on battery).
pub fn pause_reason(user: bool, battery: bool, allow_on_battery: bool) -> Option<PauseReason> {
    if user {
        Some(PauseReason::User)
    } else if battery && !allow_on_battery {
        Some(PauseReason::Battery)
    } else {
        None
    }
}

/// The document to translate. `eligible` says whether a document is in the project and not
/// finished. In order: the focused document; the current one if it is open; another open
/// document (in the given order); the current one; the rest of the project (explorer order).
/// The current document is kept where the order allows, so that a job does not hop between
/// documents of the same rank.
pub fn pick_document(
    focused: Option<&Path>,
    current: Option<&Path>,
    open: &[PathBuf],
    project_files: &[PathBuf],
    eligible: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    if let Some(f) = focused.filter(|f| eligible(f)) {
        return Some(f.to_path_buf());
    }
    let current = current.filter(|c| eligible(c));
    if let Some(c) = current.filter(|c| open.iter().any(|o| o == c)) {
        return Some(c.to_path_buf());
    }
    if let Some(o) = open.iter().find(|o| eligible(o)) {
        return Some(o.clone());
    }
    if let Some(c) = current {
        return Some(c.to_path_buf());
    }
    project_files.iter().find(|p| eligible(p)).cloned()
}

/// What to do with the job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plan {
    /// Leave it as it is.
    Keep,
    /// Let it finish its page, then stop (another document comes first).
    StopAfterPage,
    /// Start one for this document.
    Start(PathBuf),
}

/// The step from the current job (`current`, `stopping` when it was already asked to stop) to
/// the `desired` document.
pub fn plan(current: Option<&Path>, stopping: bool, desired: Option<&Path>) -> Plan {
    match (current, desired) {
        (None, Some(d)) => Plan::Start(d.to_path_buf()),
        (None, None) => Plan::Keep,
        (Some(c), Some(d)) if c == d => Plan::Keep,
        (Some(_), _) if stopping => Plan::Keep,
        (Some(_), _) => Plan::StopAfterPage,
    }
}

/// Tells the page being read once it stayed the same for [`PAGE_SETTLE`] seconds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageReporter {
    pending: Option<(u32, f64)>,
    reported: Option<u32>,
}

impl PageReporter {
    /// The page to report at `now`, if one is due (each page once).
    pub fn step(&mut self, now: f64, page: Option<u32>) -> Option<u32> {
        let page = page?;
        match self.pending {
            Some((p, _)) if p == page => {}
            _ => self.pending = Some((page, now)),
        }
        let (p, since) = self.pending?;
        if now - since >= PAGE_SETTLE && self.reported != Some(p) {
            self.reported = Some(p);
            return Some(p);
        }
        None
    }

    /// Seconds until the pending page is due, if one is waiting.
    pub fn wait(&self, now: f64) -> Option<f64> {
        let (p, since) = self.pending?;
        (self.reported != Some(p)).then(|| (since + PAGE_SETTLE - now).max(0.0))
    }

    /// Forgets everything (another document got the focus).
    pub fn reset(&mut self) {
        *self = PageReporter::default();
    }
}

// ------------------------------------------------------------------------------------------------
// Texts
// ------------------------------------------------------------------------------------------------

/// What the status bar says about the job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shown {
    /// Getting ready: the delay after start, reading the store, opening the document.
    Preparing,
    /// Translating.
    Running,
    /// Paused by the user.
    Paused,
    /// Paused because the machine runs on battery.
    Battery,
    /// Waiting for a translation the user asked for.
    Foreground,
    /// The backend cannot be used; the text says why.
    Blocked(String),
    /// Every document of the project is done.
    Done,
}

/// The state shown for a job snapshot (or none) and the pause in effect.
pub fn shown(
    snapshot: Option<&PretranslateSnapshot>,
    pause: Option<PauseReason>,
    all_done: bool,
    hint: &FailureHint,
) -> Shown {
    match pause {
        Some(PauseReason::User) => return Shown::Paused,
        Some(PauseReason::Battery) => return Shown::Battery,
        None => {}
    }
    let Some(snap) = snapshot else {
        return if all_done {
            Shown::Done
        } else {
            Shown::Preparing
        };
    };
    match &snap.status {
        PretranslateStatus::Running => Shown::Running,
        PretranslateStatus::Paused => Shown::Paused,
        PretranslateStatus::WaitingForeground => Shown::Foreground,
        PretranslateStatus::Blocked(e) => Shown::Blocked(blocked_reason(e, hint)),
        PretranslateStatus::Finished if all_done => Shown::Done,
        PretranslateStatus::Starting
        | PretranslateStatus::Finished
        | PretranslateStatus::Stopped
        | PretranslateStatus::NoDocument => Shown::Preparing,
    }
}

fn blocked_reason(e: &TranslateError, hint: &FailureHint) -> String {
    error_text(e, hint)
}

/// "37%" of the pages of a document, rounded down (100% only when all are done).
pub fn percent(done: u32, total: u32) -> Option<u32> {
    (total > 0).then(|| ((u64::from(done) * 100) / u64::from(total)) as u32)
}

/// The text of the status bar indicator: "Translating ahead 37%", with the state after it.
pub fn label(shown: &Shown, percent: Option<u32>) -> String {
    let base = match percent {
        Some(p) => tr("pretranslate.label").replace("{}", &p.to_string()),
        None => tr("pretranslate.label_plain").to_owned(),
    };
    match shown {
        Shown::Running | Shown::Preparing => base,
        Shown::Foreground => format!("{base} · {}", tr("pretranslate.short_foreground")),
        Shown::Paused => format!("{base} · {}", tr("pretranslate.short_paused")),
        Shown::Battery => format!("{base} · {}", tr("pretranslate.short_battery")),
        Shown::Blocked(_) => tr("pretranslate.label_blocked").to_owned(),
        Shown::Done => tr("pretranslate.label_done").to_owned(),
    }
}

/// The state in words, for the hover text and the accessible name.
pub fn state_text(shown: &Shown) -> String {
    match shown {
        Shown::Preparing => tr("pretranslate.state_preparing").to_owned(),
        Shown::Running => tr("pretranslate.state_running").to_owned(),
        Shown::Paused => tr("pretranslate.state_paused").to_owned(),
        Shown::Battery => tr("pretranslate.state_battery").to_owned(),
        Shown::Foreground => tr("pretranslate.state_foreground").to_owned(),
        Shown::Blocked(why) => tr("pretranslate.state_blocked").replace("{}", why),
        Shown::Done => tr("pretranslate.state_done").to_owned(),
    }
}

/// `1234567` as "1,234,567".
pub fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// A time left in hours and minutes: "about 2 h 5 min", "less than a minute".
pub fn duration_text(d: Duration) -> String {
    let minutes = d.as_secs().div_ceil(60);
    if d.as_secs() < 60 {
        return tr("pretranslate.eta_under_minute").to_owned();
    }
    let (h, m) = (minutes / 60, minutes % 60);
    if h == 0 {
        tr("pretranslate.eta_minutes").replace("{m}", &m.to_string())
    } else {
        tr("pretranslate.eta_hours")
            .replace("{h}", &h.to_string())
            .replace("{m}", &m.to_string())
    }
}

/// What the hover text of the indicator tells.
#[derive(Clone, Debug, PartialEq)]
pub struct Details {
    /// File name of the document being translated.
    pub doc: Option<String>,
    /// Its pages done and pages.
    pub pages: Option<(u32, u32)>,
    /// Segments per second.
    pub rate: Option<f32>,
    /// Time left for the document.
    pub remaining: Option<Duration>,
    /// The state.
    pub shown: Shown,
    /// Documents of the project done, and documents.
    pub project: Option<(usize, usize)>,
    /// Paused (by the user): a click resumes.
    pub paused: bool,
}

/// The hover text: document and pages, speed and time left, state, the project, what a click
/// does.
pub fn tooltip(d: &Details) -> String {
    let mut lines = Vec::new();
    match (&d.doc, d.pages) {
        (Some(doc), Some((done, total))) => lines.push(
            tr("pretranslate.tip_pages")
                .replace("{doc}", doc)
                .replace("{done}", &thousands(u64::from(done)))
                .replace("{total}", &thousands(u64::from(total))),
        ),
        (Some(doc), None) => lines.push(doc.clone()),
        _ => {}
    }
    if let Some(rate) = d.rate {
        let mut line = tr("pretranslate.tip_rate").replace("{}", &format!("{rate:.1}"));
        if let Some(left) = d.remaining {
            line = format!(
                "{line} · {}",
                tr("pretranslate.tip_left").replace("{}", &duration_text(left))
            );
        }
        lines.push(line);
    }
    lines.push(tr("pretranslate.tip_state").replace("{}", &state_text(&d.shown)));
    if let Some((done, total)) = d.project {
        lines.push(
            tr("pretranslate.tip_project")
                .replace("{done}", &done.to_string())
                .replace("{total}", &total.to_string()),
        );
    }
    lines.push(
        if d.paused {
            tr("pretranslate.tip_click_resume")
        } else {
            tr("pretranslate.tip_click_pause")
        }
        .to_owned(),
    );
    lines.join("\n")
}

/// The accessible name of the indicator: "Background translation: Translating ahead 37%,
/// running".
pub fn accessible_name(label: &str, shown: &Shown) -> String {
    format!(
        "{}: {label}, {}",
        tr("cmd.view.pretranslate"),
        state_text(shown)
    )
}

// ------------------------------------------------------------------------------------------------
// What popups share with the job
// ------------------------------------------------------------------------------------------------

/// Shared by the popups and the job.
#[derive(Debug, Default)]
pub struct Hub {
    /// Up while a translation the user asked for runs (or the model loads): the job waits.
    pub busy: Arc<AtomicBool>,
    misses: Mutex<Vec<(PathBuf, u32)>>,
}

impl Hub {
    /// A popup had to translate on the spot on `page` of `doc`: that page goes first.
    pub fn missed(&self, doc: &Path, page: u32) {
        let mut m = self.misses.lock().unwrap_or_else(PoisonError::into_inner);
        if !m.iter().any(|(d, p)| d == doc && *p == page) {
            m.push((doc.to_path_buf(), page));
        }
    }

    /// A popup starts a job of its own.
    pub fn foreground_started(&self) {
        self.busy.store(true, Ordering::Release);
    }

    /// The pages missed and not yet routed (tests).
    #[cfg(test)]
    pub fn misses(&self) -> Vec<(PathBuf, u32)> {
        self.misses
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn take_misses(&self) -> Vec<(PathBuf, u32)> {
        std::mem::take(&mut *self.misses.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// The stores the popups may read, by the path the views know their document by. Cheap to clone.
#[derive(Clone, Debug, Default)]
pub struct Lookup {
    /// Shared with the job.
    pub hub: Arc<Hub>,
    stores: Arc<HashMap<PathBuf, SharedStore>>,
}

/// What one view's popup gets.
#[derive(Clone, Debug)]
pub struct PopupPre {
    /// Shared with the job.
    pub hub: Arc<Hub>,
    /// The document (as the job knows it) and its store, when it has one.
    pub doc: Option<(PathBuf, SharedStore)>,
}

impl Lookup {
    /// A lookup with one store (tests).
    #[cfg(test)]
    pub fn single(hub: Arc<Hub>, path: &Path, store: SharedStore) -> Lookup {
        Lookup {
            hub,
            stores: Arc::new(HashMap::from([(path.to_path_buf(), store)])),
        }
    }

    /// What the view of the document opened from `path` gets.
    pub fn resolve(&self, path: &Path) -> PopupPre {
        PopupPre {
            hub: Arc::clone(&self.hub),
            doc: self
                .stores
                .get(path)
                .map(|s| (path.to_path_buf(), Arc::clone(s))),
        }
    }
}

// ------------------------------------------------------------------------------------------------
// State
// ------------------------------------------------------------------------------------------------

/// The open project.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Project {
    root: PathBuf,
    data: PathBuf,
}

/// A document's store, read on a thread.
#[derive(Clone)]
struct Loaded {
    store: SharedStore,
    path: PathBuf,
    complete: bool,
}

type LoadResult = Arc<Mutex<Option<Option<Loaded>>>>;

enum SlotState {
    Loading(LoadResult),
    Ready(Loaded),
    Failed,
}

/// A project document the app keeps a store for: an open one, or the one the job works on.
struct Slot {
    handle: DocumentHandle,
    generation: u32,
    state: SlotState,
}

/// The job and the document it works on.
struct Running {
    doc: PathBuf,
    job: PretranslateJob,
    order: Arc<PretranslateOrder>,
    store: SharedStore,
    store_path: PathBuf,
    stopping: bool,
    paused: bool,
}

/// Background translation, one for the app (`AppState.pretranslate`).
pub struct PretranslateApp {
    /// On and paused, for the open project.
    pub settings: PretranslateSettings,
    /// The machine runs on battery (set by the power thread; tests set it).
    pub on_battery: Arc<AtomicBool>,
    /// Tuning of the jobs (tests write after every page).
    pub options: PretranslateOptions,
    /// The confirmation of "Clear Translations Made Ahead" is open.
    pub confirm_clear: bool,
    project: Option<Project>,
    checked_root: Option<PathBuf>,
    checked_at: f64,
    identity: String,
    hub: Arc<Hub>,
    lookup: Lookup,
    lookup_dirty: bool,
    slots: HashMap<PathBuf, Slot>,
    /// View paths by their normalized form.
    aliases: HashMap<PathBuf, PathBuf>,
    running: Option<Running>,
    /// Documents found done (or unreadable) since the project or the model changed.
    finished: HashSet<PathBuf>,
    /// Pages popups missed, for documents the job is not on yet.
    urgent: HashMap<PathBuf, Vec<u32>>,
    resume_at: Option<f64>,
    reporter: PageReporter,
    reporter_doc: Option<PathBuf>,
    /// The page last reported for a document.
    reading: Option<(PathBuf, u32)>,
    /// The last snapshot and its document, for the status bar between jobs.
    last: Option<(PathBuf, Arc<PretranslateSnapshot>)>,
    progress: Arc<Mutex<Option<(usize, usize)>>>,
    clearing: Option<Arc<AtomicBool>>,
    power: Option<PowerWatch>,
}

impl Default for PretranslateApp {
    fn default() -> PretranslateApp {
        let hub = Arc::new(Hub::default());
        PretranslateApp {
            settings: PretranslateSettings::default(),
            on_battery: Arc::new(AtomicBool::new(false)),
            options: PretranslateOptions::default(),
            confirm_clear: false,
            project: None,
            checked_root: None,
            checked_at: f64::NEG_INFINITY,
            identity: String::new(),
            lookup: Lookup {
                hub: Arc::clone(&hub),
                stores: Arc::default(),
            },
            hub,
            lookup_dirty: false,
            slots: HashMap::new(),
            aliases: HashMap::new(),
            running: None,
            finished: HashSet::new(),
            urgent: HashMap::new(),
            resume_at: None,
            reporter: PageReporter::default(),
            reporter_doc: None,
            reading: None,
            last: None,
            progress: Arc::default(),
            clearing: None,
            power: None,
        }
    }
}

impl PretranslateApp {
    /// A project is open: the feature can be used.
    pub fn has_project(&self) -> bool {
        self.project.is_some()
    }

    /// The feature is on for the open project, so the model stays loaded.
    pub fn keeps_model(&self) -> bool {
        self.project.is_some() && self.settings.enabled
    }

    /// The stores the popups read.
    pub fn lookup(&self) -> Lookup {
        self.lookup.clone()
    }

    /// The document the job works on.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn current_doc(&self) -> Option<&Path> {
        self.running.as_ref().map(|r| r.doc.as_path())
    }

    /// The job's snapshot.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn snapshot(&self) -> Option<Arc<PretranslateSnapshot>> {
        self.running.as_ref().map(|r| r.job.snapshot())
    }

    /// The page order of the job.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn order(&self) -> Option<Arc<PretranslateOrder>> {
        self.running.as_ref().map(|r| Arc::clone(&r.order))
    }

    /// The store of a document the app keeps, by its normalized path.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn store_of(&self, doc: &Path) -> Option<SharedStore> {
        match &self.slots.get(doc)?.state {
            SlotState::Ready(l) => Some(Arc::clone(&l.store)),
            _ => None,
        }
    }

    /// Drops the job (it writes what it has on its own thread) and the stores.
    fn reset(&mut self) {
        self.running = None;
        self.slots.clear();
        self.finished.clear();
        self.urgent.clear();
        self.last = None;
        self.lookup_dirty = true;
        *self.progress.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    fn pause(&self, allow_on_battery: bool) -> Option<PauseReason> {
        pause_reason(
            self.settings.paused,
            self.on_battery.load(Ordering::Relaxed),
            allow_on_battery,
        )
    }

    fn save_settings(&self) {
        if let Some(p) = &self.project
            && let Err(e) = self.settings.save(&p.data)
        {
            log::warn!(
                "could not save {}: {e}",
                PretranslateSettings::path(&p.data).display()
            );
        }
    }
}

/// Reads the power supply every [`POWER_POLL`] on a thread; stops when dropped.
struct PowerWatch {
    stop: Arc<AtomicBool>,
}

impl Drop for PowerWatch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl PowerWatch {
    fn start(flag: Arc<AtomicBool>, ctx: &egui::Context) -> Option<PowerWatch> {
        let stop = Arc::new(AtomicBool::new(false));
        let (s, ctx) = (Arc::clone(&stop), ctx.clone());
        let spawned = std::thread::Builder::new()
            .name("refdesk-power".into())
            .spawn(move || {
                while !s.load(Ordering::Relaxed) {
                    // Unknown (Windows cannot tell) counts as mains.
                    let battery = refdesk_core::platform::on_battery().unwrap_or(false);
                    if flag.swap(battery, Ordering::Relaxed) != battery {
                        ctx.request_repaint();
                    }
                    for _ in 0..POWER_POLL.as_secs() {
                        if s.load(Ordering::Relaxed) {
                            return;
                        }
                        std::thread::sleep(Duration::from_secs(1));
                    }
                }
            });
        match spawned {
            Ok(_) => Some(PowerWatch { stop }),
            Err(e) => {
                log::warn!("cannot watch the power supply: {e}");
                None
            }
        }
    }
}

/// At start: the power thread.
pub fn start(state: &mut AppState, ctx: &egui::Context) {
    let p = &mut state.pretranslate;
    p.power = PowerWatch::start(Arc::clone(&p.on_battery), ctx);
}

fn notice(state: &mut AppState, text: String, ctx: &egui::Context) {
    state.status_notice = Some(StatusNotice {
        text,
        until: ctx.input(|i| i.time) + NOTICE_SECS,
    });
    ctx.request_repaint();
}

// ------------------------------------------------------------------------------------------------
// Dispatch
// ------------------------------------------------------------------------------------------------

/// `TogglePretranslate`: switches background translation for the open project, remembers it in
/// the project, loads the model and starts at once when it goes on; drops the job when it goes
/// off (and lets the model go when translation mode is off too).
pub fn toggle(state: &mut AppState, ctx: &egui::Context) {
    if state.pretranslate.project.is_none() {
        return;
    }
    let on = !state.pretranslate.settings.enabled;
    let p = &mut state.pretranslate;
    p.settings.enabled = on;
    p.settings.paused = false;
    p.save_settings();
    if on {
        p.resume_at = None;
        crate::overlays::translate::warm_up_for_background(state, ctx);
        notice(state, tr("status.pretranslate_on").to_owned(), ctx);
    } else {
        p.running = None;
        crate::overlays::translate::release_if_unused(state);
        notice(state, tr("status.pretranslate_off").to_owned(), ctx);
    }
}

/// `TogglePretranslatePause`: pauses or resumes, remembered in the project.
pub fn toggle_pause(state: &mut AppState, ctx: &egui::Context) {
    let p = &mut state.pretranslate;
    if p.project.is_none() || !p.settings.enabled {
        return;
    }
    p.settings.paused = !p.settings.paused;
    p.save_settings();
    ctx.request_repaint();
}

/// `ClearPretranslations`: unconfirmed, asks; confirmed, drops the job and the stores and
/// removes the project's translations on a thread once the job has let go of its store.
pub fn clear(state: &mut AppState, confirmed: bool, ctx: &egui::Context) {
    let p = &mut state.pretranslate;
    let Some(project) = p.project.clone() else {
        return;
    };
    if !confirmed {
        p.confirm_clear = true;
        return;
    }
    p.confirm_clear = false;
    let held: Vec<Weak<_>> = p
        .running
        .iter()
        .map(|r| Arc::downgrade(&r.store))
        .chain(p.slots.values().filter_map(|s| match &s.state {
            SlotState::Ready(l) => Some(Arc::downgrade(&l.store)),
            _ => None,
        }))
        .collect();
    p.reset();
    // The views hold the stores until their next frame, the job thread until it ends.
    p.lookup = Lookup {
        hub: Arc::clone(&p.hub),
        stores: Arc::default(),
    };
    let done = Arc::new(AtomicBool::new(false));
    p.clearing = Some(Arc::clone(&done));
    let wake = ctx.clone();
    let spawned = std::thread::Builder::new()
        .name("refdesk-pretranslate-clear".into())
        .spawn(move || {
            let started = std::time::Instant::now();
            while held.iter().any(|w| w.strong_count() > 0) && started.elapsed() < CLEAR_WAIT {
                std::thread::sleep(Duration::from_millis(20));
            }
            if let Err(e) = remove_all(&project.data) {
                log::warn!("could not remove the translations made ahead: {e}");
            }
            done.store(true, Ordering::Release);
            wake.request_repaint();
        });
    if let Err(e) = spawned {
        log::warn!("cannot remove the translations made ahead: {e}");
        p.clearing = None;
    }
    notice(state, tr("status.pretranslate_cleared").to_owned(), ctx);
}

/// At exit: the job's store is written now and the job dropped.
pub fn save_now(state: &mut AppState) {
    let Some(r) = state.pretranslate.running.take() else {
        return;
    };
    drop(r.job);
    let st = r.store.read().unwrap_or_else(PoisonError::into_inner);
    if st.dirty() {
        let revision = st.revision();
        match st.save(&r.store_path) {
            Ok(()) => {
                drop(st);
                r.store
                    .write()
                    .unwrap_or_else(PoisonError::into_inner)
                    .mark_saved(revision);
            }
            Err(e) => log::warn!("could not save {}: {e}", r.store_path.display()),
        }
    }
}

// ------------------------------------------------------------------------------------------------
// Per frame
// ------------------------------------------------------------------------------------------------

/// Per frame, in `logic()`: follows the project, the backend and the open documents, keeps the
/// stores, raises the "user's translation first" flag, tells the job the page being read and
/// what popups missed, pauses it, and starts, moves and ends it.
pub fn tick(state: &mut AppState, ctx: &egui::Context) {
    let now = ctx.input(|i| i.time);
    follow_project(state, now);
    let identity = state.translate.backend.identity();
    if identity != state.pretranslate.identity {
        state.pretranslate.reset();
        state.pretranslate.identity = identity;
    }
    update_busy(state);
    if let Some(done) = &state.pretranslate.clearing
        && done.load(Ordering::Acquire)
    {
        state.pretranslate.clearing = None;
        state.pretranslate.reset();
    }
    if state.pretranslate.project.is_none() {
        rebuild_lookup(state);
        return;
    }
    let desired = desired_document(state, now);
    sync_slots(state, desired.as_deref(), ctx);
    rebuild_lookup(state);
    route_misses(state);
    report_page(state, now, ctx);
    apply_pause(state);
    drive(state, desired, ctx);
}

/// Notices a project opened or closed (the workspace changed, or its project file appeared).
fn follow_project(state: &mut AppState, now: f64) {
    let root = state.workspace.as_ref().map(|w| w.root.clone());
    let p = &mut state.pretranslate;
    // A folder that is not a project yet is looked at again every few seconds (it may become
    // one); a stat is cheap.
    let recheck = p.project.is_none() && root.is_some() && now - p.checked_at >= 5.0;
    if root == p.checked_root && !recheck {
        return;
    }
    p.checked_at = now;
    p.checked_root.clone_from(&root);
    let project = root.filter(|r| project::is_project(r)).map(|root| Project {
        data: project::data_dir(&root),
        root,
    });
    if project == p.project {
        return;
    }
    p.reset();
    p.settings = project
        .as_ref()
        .map(|pr| PretranslateSettings::load(&pr.data))
        .unwrap_or_default();
    p.resume_at = (project.is_some() && p.settings.enabled).then_some(now + RESUME_DELAY);
    p.project = project;
}

/// Up while a popup's own job runs or the model loads.
fn update_busy(state: &AppState) {
    let popup = state.tabs.iter().any(|(_, t)| match t {
        Tab::Pdf(p) => p.ui.translate.popup().is_some_and(|p| p.running()),
        _ => false,
    });
    let loading = state.translate.readiness == Readiness::Loading;
    state
        .pretranslate
        .hub
        .busy
        .store(popup || loading, Ordering::Release);
}

/// The normalized path of a document as a view knows it (worked out once per path).
fn normalized(aliases: &mut HashMap<PathBuf, PathBuf>, path: &Path) -> PathBuf {
    aliases
        .entry(path.to_path_buf())
        .or_insert_with(|| normalize_path(path))
        .clone()
}

/// The open project documents (normalized, in tab order) and the focused one.
fn open_documents(state: &mut AppState) -> (Vec<PathBuf>, Option<PathBuf>) {
    let Some(root) = state.pretranslate.project.as_ref().map(|p| p.root.clone()) else {
        return (Vec::new(), None);
    };
    let mut tabs: Vec<_> = state.tabs.iter().map(|(id, _)| id).collect();
    tabs.sort();
    let mut open = Vec::new();
    let mut focused = None;
    for id in tabs {
        let Some(pdf) = state.tabs.pdf(id) else {
            continue;
        };
        let Some(doc) = state.docs.get(pdf.doc) else {
            continue;
        };
        let path = normalized(&mut state.pretranslate.aliases, doc.path());
        if !path.starts_with(&root) {
            continue;
        }
        if state.focus == Some(id) {
            focused = Some(path.clone());
        }
        if !open.contains(&path) {
            open.push(path);
        }
    }
    (open, focused)
}

/// The project's PDFs in explorer order.
fn project_files(state: &AppState) -> Vec<PathBuf> {
    let Some(index) = state.workspace.as_ref().and_then(|w| w.scan.index()) else {
        return Vec::new();
    };
    index.files().map(|i| index.abs_path(i)).collect()
}

/// The document the job should work on now (`None` while it is off or waiting).
fn desired_document(state: &mut AppState, now: f64) -> Option<PathBuf> {
    let p = &state.pretranslate;
    if !p.settings.enabled || p.clearing.is_some() {
        return None;
    }
    if p.resume_at.is_some_and(|t| now < t) {
        return None;
    }
    let (open, focused) = open_documents(state);
    let files = project_files(state);
    let p = &state.pretranslate;
    let root = p.project.as_ref().map(|p| p.root.clone())?;
    let current = p.running.as_ref().map(|r| r.doc.clone());
    pick_document(focused.as_deref(), current.as_deref(), &open, &files, |d| {
        d.starts_with(&root) && !p.finished.contains(d)
    })
}

/// Keeps a store for every open project document and for the document the job needs; reads
/// new ones on threads and takes what they read.
fn sync_slots(state: &mut AppState, desired: Option<&Path>, ctx: &egui::Context) {
    let (open, _) = open_documents(state);
    let AppState {
        docs, pretranslate, ..
    } = state;
    let p = pretranslate;
    let Some(project) = p.project.clone() else {
        return;
    };
    // The open documents' own handles, by normalized path.
    let mut handles: HashMap<PathBuf, DocumentHandle> = HashMap::new();
    for (_, doc) in docs.iter() {
        let path = normalized(&mut p.aliases, doc.path());
        if open.contains(&path) {
            handles.insert(path, doc.clone());
        }
    }
    let mut wanted: Vec<PathBuf> = open.clone();
    wanted.extend(desired.map(Path::to_path_buf));
    wanted.extend(p.running.as_ref().map(|r| r.doc.clone()));
    let before = p.slots.len();
    p.slots.retain(|k, _| wanted.contains(k));
    let mut changed = p.slots.len() != before;
    for doc in wanted {
        let generation = handles
            .get(&doc)
            .and_then(DocumentHandle::info)
            .map_or(0, |i| i.generation);
        let stale = p.slots.get(&doc).is_some_and(|s| {
            handles.contains_key(&doc) && s.generation != generation && generation != 0
        });
        if stale {
            // The file changed (R-7): its fingerprint and text did too.
            if p.running.as_ref().is_some_and(|r| r.doc == doc) {
                p.running = None;
            }
            p.slots.remove(&doc);
            p.finished.remove(&doc);
        }
        if !p.slots.contains_key(&doc) {
            let handle = match handles.get(&doc) {
                Some(h) => h.clone(),
                // Not open in a tab: the job opens it in the background (one at a time).
                None => DocumentHandle::open(&doc, notifier(ctx)),
            };
            let result = load_store(&handle, &doc, &project.data, &p.identity, ctx);
            p.slots.insert(
                doc.clone(),
                Slot {
                    handle,
                    generation,
                    state: SlotState::Loading(result),
                },
            );
            changed = true;
        }
    }
    for slot in p.slots.values_mut() {
        if let SlotState::Loading(result) = &slot.state {
            let taken = result.lock().unwrap_or_else(PoisonError::into_inner).take();
            if let Some(loaded) = taken {
                slot.state = match loaded {
                    Some(l) => SlotState::Ready(l),
                    None => SlotState::Failed,
                };
                if slot.generation == 0 {
                    slot.generation = slot.handle.info().map_or(0, |i| i.generation);
                }
                changed = true;
            }
        }
    }
    if changed {
        p.lookup_dirty = true;
    }
}

/// Reads the store of `doc` on a thread: its fingerprint, its page count, the store file.
fn load_store(
    handle: &DocumentHandle,
    doc: &Path,
    data: &Path,
    identity: &str,
    ctx: &egui::Context,
) -> LoadResult {
    let result: LoadResult = Arc::default();
    let (slot, handle, doc, data, identity, wake) = (
        Arc::clone(&result),
        handle.clone(),
        doc.to_path_buf(),
        data.to_path_buf(),
        identity.to_string(),
        ctx.clone(),
    );
    let spawned = std::thread::Builder::new()
        .name("refdesk-pretranslate-load".into())
        .spawn(move || {
            let loaded = (|| {
                let fingerprint = fingerprint_file(&doc)
                    .map_err(|e| log::warn!("cannot read {}: {e}", doc.display()))
                    .ok()?;
                let pages = PageSource::page_count(&handle)?;
                // A Markdown document laid out at another line length is another document.
                let line_length = handle.info().and_then(|i| i.line_length);
                let fingerprint = document_key(&fingerprint, line_length);
                let path = store_path(&data, &fingerprint, &identity);
                let store = PretranslateStore::open(&path, &fingerprint, &identity, pages);
                let complete = store.is_complete();
                Some(Loaded {
                    store: Arc::new(std::sync::RwLock::new(store)),
                    path,
                    complete,
                })
            })();
            *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(loaded);
            wake.request_repaint();
        });
    if let Err(e) = spawned {
        log::warn!("cannot read the translations made ahead: {e}");
        *result.lock().unwrap_or_else(PoisonError::into_inner) = Some(None);
    }
    result
}

/// The stores the views see: the open documents', under the paths their handles have.
fn rebuild_lookup(state: &mut AppState) {
    if !std::mem::take(&mut state.pretranslate.lookup_dirty) {
        return;
    }
    let mut stores = HashMap::new();
    let p = &state.pretranslate;
    for (raw, norm) in &p.aliases {
        if let Some(Slot {
            state: SlotState::Ready(l),
            ..
        }) = p.slots.get(norm)
        {
            stores.insert(raw.clone(), Arc::clone(&l.store));
        }
    }
    state.pretranslate.lookup = Lookup {
        hub: Arc::clone(&state.pretranslate.hub),
        stores: Arc::new(stores),
    };
}

/// Pages that popups missed go first: now for the job's document, later for the others.
fn route_misses(state: &mut AppState) {
    let p = &mut state.pretranslate;
    for (doc, page) in p.hub.take_misses() {
        let doc = normalized(&mut p.aliases, &doc);
        match &p.running {
            Some(r) if r.doc == doc => r.order.prioritize(page),
            _ => {
                let pages = p.urgent.entry(doc).or_default();
                pages.retain(|q| *q != page);
                pages.insert(0, page);
            }
        }
    }
}

/// Tells the job the page being read in the focused view, once it settled.
fn report_page(state: &mut AppState, now: f64, ctx: &egui::Context) {
    let focused = state.focused_pdf().and_then(|(_, pdf)| {
        let doc = state.docs.get(pdf.doc)?;
        let page = reading_location(pdf.view.anchor, pdf.ui.layout(), pdf.ui.viewport().h).page;
        Some((doc.path().to_path_buf(), page))
    });
    let p = &mut state.pretranslate;
    let Some((raw, page)) = focused else {
        p.reporter.reset();
        p.reporter_doc = None;
        return;
    };
    let doc = normalized(&mut p.aliases, &raw);
    if p.reporter_doc.as_ref() != Some(&doc) {
        p.reporter.reset();
        p.reporter_doc = Some(doc.clone());
    }
    if let Some(page) = p.reporter.step(now, Some(page)) {
        p.reading = Some((doc.clone(), page));
        if let Some(r) = &p.running
            && r.doc == doc
        {
            r.order.set_current(page);
        }
    }
    if let Some(wait) = p.reporter.wait(now) {
        ctx.request_repaint_after(Duration::from_secs_f64(wait));
    }
}

fn apply_pause(state: &mut AppState) {
    let allow = state.config.translate.pretranslate_on_battery;
    let p = &mut state.pretranslate;
    let pause = p.pause(allow).is_some();
    if let Some(r) = &mut p.running
        && r.paused != pause
    {
        r.job.set_paused(pause);
        r.paused = pause;
    }
}

/// Ends finished jobs, moves the job to the desired document and starts it there.
fn drive(state: &mut AppState, desired: Option<PathBuf>, ctx: &egui::Context) {
    let now = ctx.input(|i| i.time);
    let p = &mut state.pretranslate;
    if !p.settings.enabled {
        p.running = None;
        return;
    }
    if let Some(t) = p.resume_at {
        if now < t {
            ctx.request_repaint_after(Duration::from_secs_f64(t - now));
            return;
        }
        p.resume_at = None;
        crate::overlays::translate::warm_up_for_background(state, ctx);
    }
    let p = &mut state.pretranslate;
    if let Some(r) = &p.running {
        let snap = r.job.snapshot();
        p.last = Some((r.doc.clone(), Arc::clone(&snap)));
        match snap.status {
            PretranslateStatus::Finished | PretranslateStatus::NoDocument => {
                p.finished.insert(r.doc.clone());
                p.running = None;
                refresh_progress(state);
                return;
            }
            PretranslateStatus::Stopped => {
                p.running = None;
                return;
            }
            _ => {}
        }
    }
    let current = p.running.as_ref().map(|r| r.doc.clone());
    let stopping = p.running.as_ref().is_some_and(|r| r.stopping);
    match plan(current.as_deref(), stopping, desired.as_deref()) {
        Plan::Keep => {}
        Plan::StopAfterPage => {
            if let Some(r) = &mut p.running {
                r.job.stop_after_page();
                r.stopping = true;
            }
        }
        Plan::Start(doc) => start_job(state, &doc, ctx),
    }
}

/// Starts the job on `doc` once its store is read; a complete store marks the document done.
fn start_job(state: &mut AppState, doc: &Path, ctx: &egui::Context) {
    let allow = state.config.translate.pretranslate_on_battery;
    let backend = Arc::clone(&state.translate.backend);
    let p = &mut state.pretranslate;
    let Some(slot) = p.slots.get(doc) else {
        return;
    };
    let loaded = match &slot.state {
        SlotState::Loading(_) => return,
        SlotState::Failed => {
            p.finished.insert(doc.to_path_buf());
            return;
        }
        SlotState::Ready(l) => l.clone(),
    };
    if loaded.complete {
        p.finished.insert(doc.to_path_buf());
        refresh_progress(state);
        return;
    }
    let order = PretranslateOrder::new();
    if let Some((d, page)) = &p.reading
        && d == doc
    {
        order.set_current(*page);
    }
    for page in p.urgent.remove(doc).unwrap_or_default().into_iter().rev() {
        order.prioritize(page);
    }
    let job = PretranslateJob::start(PretranslateSetup {
        backend,
        source: Arc::new(slot.handle.clone()),
        store: Arc::clone(&loaded.store),
        store_path: loaded.path.clone(),
        order: Arc::clone(&order),
        foreground_busy: Arc::clone(&p.hub.busy),
        notifier: notifier(ctx),
        options: p.options.clone(),
    });
    let paused = p.pause(allow).is_some();
    if paused {
        job.set_paused(true);
    }
    p.running = Some(Running {
        doc: doc.to_path_buf(),
        job,
        order,
        store: loaded.store,
        store_path: loaded.path,
        stopping: false,
        paused,
    });
    refresh_progress(state);
}

/// Counts, on a thread, the project's documents whose translations are complete.
fn refresh_progress(state: &mut AppState) {
    let total = project_files(state).len();
    let p = &state.pretranslate;
    let Some(project) = p.project.clone() else {
        return;
    };
    let identity = p.identity.clone();
    let slot = Arc::clone(&p.progress);
    let spawned = std::thread::Builder::new()
        .name("refdesk-pretranslate-progress".into())
        .spawn(move || {
            let done = list(&project.data)
                .iter()
                .filter(|s| s.identity == identity && s.pages_done == s.page_count)
                .count();
            *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some((done.min(total), total));
        });
    if let Err(e) = spawned {
        log::warn!("cannot count the documents translated ahead: {e}");
    }
}

// ------------------------------------------------------------------------------------------------
// egui
// ------------------------------------------------------------------------------------------------

/// The indicator of the status bar, while background translation is on: "Translating ahead
/// 37%". The hover text tells the details; a click pauses or resumes.
pub fn status_indicator(ui: &mut Ui, state: &AppState, queue: &mut Vec<Action>) {
    let p = &state.pretranslate;
    if !p.keeps_model() {
        return;
    }
    let pause = p.pause(state.config.translate.pretranslate_on_battery);
    let running = p
        .running
        .as_ref()
        .map(|r| (r.doc.clone(), r.job.snapshot()));
    let (doc, snap) = match running.or_else(|| p.last.clone()) {
        Some((d, s)) => (Some(d), Some(s)),
        None => (None, None),
    };
    let all_done = p.running.is_none() && p.resume_at.is_none() && p.clearing.is_none() && {
        let progress = *p.progress.lock().unwrap_or_else(PoisonError::into_inner);
        progress.is_some_and(|(done, total)| done >= total)
    };
    let hint = state.translate.hint();
    let shown = shown(snap.as_deref(), pause, all_done, &hint);
    let pages = snap
        .as_ref()
        .filter(|s| s.page_count > 0)
        .map(|s| (s.pages_done, s.page_count));
    let text = label(&shown, pages.and_then(|(d, t)| percent(d, t)));
    let details = Details {
        doc: doc
            .as_ref()
            .and_then(|d| d.file_name())
            .map(|n| n.to_string_lossy().into_owned()),
        pages,
        rate: snap.as_ref().and_then(|s| s.rate),
        remaining: snap.as_ref().and_then(|s| s.remaining),
        shown: shown.clone(),
        project: *p.progress.lock().unwrap_or_else(PoisonError::into_inner),
        paused: p.settings.paused,
    };
    ui.separator();
    let rich = match &shown {
        Shown::Blocked(_) => egui::RichText::new(&text).color(ui.visuals().warn_fg_color),
        _ => egui::RichText::new(&text),
    };
    let response = ui
        .add(egui::Button::new(rich).frame(false))
        .on_hover_text(tooltip(&details));
    let name = accessible_name(&text, &shown);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
    if response.clicked() {
        queue.push(Action::TogglePretranslatePause);
    }
}

/// The confirmation of "Clear Translations Made Ahead", while it is open.
pub fn show_confirm(ctx: &egui::Context, state: &AppState, queue: &mut Vec<Action>) {
    if !state.pretranslate.confirm_clear {
        return;
    }
    let id = egui::Id::unique("pretranslate_clear");
    let response = egui::Modal::new(id).show(ctx, |ui| {
        ui.set_max_width(360.0);
        ui.label(egui::RichText::new(tr("pretranslate.clear_title")).strong());
        ui.add(egui::Label::new(tr("pretranslate.clear_body")).wrap());
        ui.add_space(8.0);
        let mut chosen = None;
        ui.horizontal(|ui| {
            if ui.button(tr("pretranslate.clear_yes")).clicked() {
                chosen = Some(true);
            }
            if ui.button(tr("pretranslate.clear_no")).clicked() {
                chosen = Some(false);
            }
        });
        chosen
    });
    let escape = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    match response.inner {
        Some(true) => queue.push(Action::ClearPretranslations { confirmed: true }),
        Some(false) => queue.push(Action::CancelClearPretranslations),
        None if escape || response.backdrop_response.clicked() => {
            queue.push(Action::CancelClearPretranslations);
        }
        None => {}
    }
}

/// `CancelClearPretranslations`: closes the confirmation.
pub fn cancel_clear(state: &mut AppState) {
    state.pretranslate.confirm_clear = false;
}

#[cfg(test)]
mod tests;
