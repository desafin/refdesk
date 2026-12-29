//! refdesk application entry point.

// A GUI program on Windows: no console window opens when Explorer or the Start menu starts it
// (PORT-10). Output for a terminal goes through `platform::attach_console`. Debug builds are the
// same so that what is tried in the test machine is what ships; their log reaches the terminal
// they are started from all the same. Not for the test harness, whose output cargo reads.
// A crate attribute, so it can only be here (an exception to rule R-11, ARCHITECTURE §1).
#![cfg_attr(not(test), windows_subsystem = "windows")]

/// An absolute path for tests: the literal on Linux, `C:` and the literal on Windows.
#[cfg(test)]
#[cfg(unix)]
macro_rules! test_abs {
    ($path:literal) => {
        $path
    };
}
#[cfg(test)]
#[cfg(windows)]
macro_rules! test_abs {
    ($path:literal) => {
        concat!("C:", $path)
    };
}

/// An absolute path for tests that never touch the disk: `/refdesk-test…` on Linux,
/// `C:/refdesk-test…` on Windows (where `/refdesk-test` has no drive and is not absolute).
#[cfg(test)]
#[cfg(unix)]
macro_rules! test_path {
    ($rest:literal) => {
        concat!("/refdesk-test", $rest)
    };
}
#[cfg(test)]
#[cfg(windows)]
macro_rules! test_path {
    ($rest:literal) => {
        concat!("C:/refdesk-test", $rest)
    };
}

mod action;
mod app;
mod cli;
mod commands;
mod i18n;
mod overlays;
mod panels;
mod persist;
mod platform;
mod session;
mod state;
mod task;
mod theme;
mod views;
mod windows;

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;

use eframe::egui;
use refdesk_core::{
    Config, IpcListener, IpcRequest, Language, Paths, Prefs, TranslateRequest, backend_from_config,
    effective_translate_config, ipc, translate,
};

use crate::app::RefdeskApp;
use crate::cli::Cli;
use crate::i18n::Lang;
use crate::session::Startup;

/// Opens the socket other instances send their requests to. Every request is queued on `tx` and
/// the UI is woken up. Failure (another instance owns the socket, no permission) is only a
/// warning: the application still starts, it just cannot receive requests.
fn start_listener(
    socket: &Path,
    tx: mpsc::Sender<IpcRequest>,
    ctx: egui::Context,
) -> Option<IpcListener> {
    let started = ipc::listen(socket, move |request| {
        // The receiver is gone only while the application shuts down.
        let _ = tx.send(request);
        ctx.request_repaint();
    });
    match started {
        Ok(listener) => Some(listener),
        Err(err) => {
            log::warn!(
                "single-instance socket {} unavailable: {err}",
                socket.display()
            );
            eprintln!(
                "refdesk: warning: cannot listen on {}: {err}",
                socket.display()
            );
            None
        }
    }
}

/// Writes log records to standard error. Records of refdesk itself pass at `level`; other
/// crates (eframe, wgpu, …) are capped at `warn` so `debug` stays readable.
struct StderrLogger {
    level: log::LevelFilter,
}

impl StderrLogger {
    fn allows(&self, metadata: &log::Metadata) -> bool {
        let limit = if metadata.target().starts_with("refdesk") {
            self.level
        } else {
            self.level.min(log::LevelFilter::Warn)
        };
        metadata.level() <= limit
    }
}

impl log::Log for StderrLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        self.allows(metadata)
    }

    fn log(&self, record: &log::Record) {
        if self.allows(record.metadata()) {
            eprintln!(
                "refdesk [{} {}] {}",
                record.level(),
                record.target(),
                record.args()
            );
        }
    }

    fn flush(&self) {}
}

/// The log level named by `REFDESK_LOG`: error, warn, info or debug (any case). Anything else,
/// or nothing, is `warn`.
fn log_level(value: Option<&str>) -> log::LevelFilter {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("error") => log::LevelFilter::Error,
        Some("info") => log::LevelFilter::Info,
        Some("debug") => log::LevelFilter::Debug,
        _ => log::LevelFilter::Warn,
    }
}

/// Installs the standard error logger at the level of `REFDESK_LOG`.
fn init_logging() {
    let level = log_level(std::env::var("REFDESK_LOG").ok().as_deref());
    let logger = Box::leak(Box::new(StderrLogger { level }));
    // Fails only when a logger is already installed, which leaves that one in charge.
    if log::set_logger(logger).is_ok() {
        log::set_max_level(level);
    }
}

/// Applies the `language` setting before any text is looked up.
fn apply_language(language: Language) {
    let lang = match language {
        Language::Auto => return,
        Language::Ko => Lang::Ko,
        Language::En => Lang::En,
    };
    i18n::force_lang(lang);
}

/// `refdesk --translate TEXT` (TR-10): translates with the configured backend and model (the
/// model picked in the app wins), prints the translation and gives the exit status. Blocks: there
/// is no UI here.
fn translate_once(paths: &Paths, config: &Config, text: &str) -> i32 {
    let prefs = Prefs::load(&paths.prefs_file());
    let settings = effective_translate_config(&prefs, &config.translate);
    let backend = backend_from_config(&settings);
    let (passage, cut) = translate::prepare_passage(text);
    if cut {
        eprintln!(
            "refdesk: the text is longer than {} characters; only the beginning is translated",
            translate::MAX_PASSAGE_CHARS
        );
    }
    let request = TranslateRequest::passage(passage);
    let mut raw = String::new();
    let never = AtomicBool::new(false);
    match backend.translate(&request, &never, &mut |piece| raw.push_str(piece)) {
        Ok(()) => {
            println!("{}", translate::clean_output(&request.kind, &raw));
            0
        }
        Err(err) => {
            eprintln!(
                "refdesk: {err} ({} {}, model {})",
                settings.backend.name(),
                settings.endpoint(),
                settings.model
            );
            1
        }
    }
}

fn main() -> eframe::Result {
    platform::attach_console();
    init_logging();
    let paths = Paths::from_env();
    // Read first: the language setting applies to the help text too. Never written by the app.
    let config = Config::load(&paths.config_file());
    apply_language(config.language);
    let (request, single_instance, restore) = match cli::parse(std::env::args_os().skip(1)) {
        Cli::Help => {
            println!("{}", cli::usage());
            return Ok(());
        }
        Cli::Version => {
            println!("{}", cli::version_text());
            return Ok(());
        }
        Cli::Translate(text) => std::process::exit(translate_once(&paths, &config, &text)),
        Cli::Error(message) => {
            eprintln!("refdesk: {message}\n\n{}", cli::usage());
            std::process::exit(2);
        }
        Cli::Run {
            request,
            single_instance,
            restore,
        } => (request, single_instance, restore),
    };

    // A running instance has another current directory: send it absolute paths.
    let request = match std::env::current_dir() {
        Ok(cwd) => request.with_absolute_paths(&cwd),
        Err(err) => {
            log::warn!("cannot read the current directory: {err}");
            request
        }
    };

    let socket = paths.socket_path.clone();
    if single_instance {
        match ipc::send(&socket, &request) {
            // The running instance has it. Nothing left to do.
            Ok(true) => return Ok(()),
            Ok(false) => {}
            Err(err) => {
                log::warn!("could not hand the request to a running instance: {err}");
                eprintln!("refdesk: warning: could not reach a running instance: {err}");
            }
        }
    }

    // The session is read before the window exists: the main window opens at its saved size.
    let startup = Startup::load(paths, config, restore);
    let main_window = session::main_geometry(&startup.session);
    platform::set_app_identity();
    // Shrunk to the screen on Windows, which opens a window past the screen's edge.
    let mut viewport = session::with_fitting_size(
        platform::with_app_identity(egui::ViewportBuilder::default()).with_title("refdesk"),
        session::sane_size(main_window.size),
    );
    if main_window.maximized {
        viewport = viewport.with_maximized(true);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "refdesk",
        options,
        Box::new(move |cc| {
            // After eframe's own lookup of the system fonts.
            platform::add_font_fallback(&cc.egui_ctx);
            let (tx, remote) = mpsc::channel();
            let listener =
                single_instance.then(|| start_listener(&socket, tx, cc.egui_ctx.clone()));
            Ok(Box::new(RefdeskApp::new(
                cc,
                request,
                remote,
                listener.flatten(),
                startup,
            )))
        }),
    )
}

#[cfg(test)]
mod log_tests;

#[cfg(test)]
#[cfg(unix)]
mod script_tests;
