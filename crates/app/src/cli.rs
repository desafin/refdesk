//! Command-line parsing (`docs/SPEC.md` OPEN-2, DIFF-1). A pure function: it reads no
//! environment and touches no files, so the tests need no window.
//!
//! ```text
//! refdesk [--no-restore] [--no-single-instance] [folder] [file[#page=N]]...
//! refdesk --find text [folder] [file...]
//! refdesk --diff old.pdf new.pdf
//! refdesk --translate text
//! refdesk --install-model
//! ```
//!
//! Paths stay as typed here. `main` makes them absolute against the current directory before
//! they are sent to another instance.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

use refdesk_core::{IpcRequest, OpenTarget};

use crate::i18n::tr;

/// What the command line asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cli {
    /// Start (or hand the request to a running instance).
    Run {
        /// What to open. A bare `refdesk` is an empty `Open`.
        request: IpcRequest,
        /// `false` with `--no-single-instance`: do not look for a running instance and do not
        /// open the socket.
        single_instance: bool,
        /// `false` with `--no-restore`: start without the last session (it is still saved).
        restore: bool,
    },
    /// Print the usage text and exit with status 0.
    Help,
    /// Print the version and exit with status 0.
    Version,
    /// Translate the text with the configured model, print it and exit (TR-10). No window, no
    /// socket.
    Translate(String),
    /// A mistake in the arguments: print the message and the usage to stderr, exit with status 2.
    Error(String),
}

/// The usage text, in the language of the process.
pub fn usage() -> String {
    tr("cli.help").to_owned()
}

/// `refdesk <version>`.
pub fn version_text() -> String {
    format!("refdesk {}", env!("CARGO_PKG_VERSION"))
}

/// Interprets the arguments after the program name.
///
/// * `--help`/`-h` and `--version`/`-V` win at the point they are met.
/// * `--diff A B` takes the next two arguments as they are (no `#page=` handling). It cannot be
///   combined with files or repeated.
/// * `--find TEXT` takes the next argument as the text to search all open documents for
///   (FIND-12). It must not be empty, cannot be repeated and cannot be combined with `--diff`.
/// * `--translate TEXT` takes the next argument as the text to translate (TR-10). It must not be
///   empty and cannot be combined with any other argument.
/// * `--install-model` opens the dialog that downloads the translation model, in the running
///   instance if there is one (TR-23). It stands alone, except for `--no-single-instance` (then
///   this process opens the dialog itself): with any other argument it is an error.
/// * `--` ends the options: everything after it is a file, even if it starts with `-`.
/// * An argument that starts with `-` and is not a known option is an error (a lone `-` is a file
///   name). An argument that is not valid UTF-8 is a file without a page request.
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Cli {
    let mut args = args.into_iter();
    let mut targets: Vec<OpenTarget> = Vec::new();
    let mut diff: Option<(PathBuf, PathBuf)> = None;
    let mut find: Option<String> = None;
    let mut single_instance = true;
    let mut restore = true;
    let mut options_ended = false;
    let mut translate: Option<String> = None;
    let mut install_model = false;
    // Any argument other than `--translate TEXT` and `--install-model` (which stand alone).
    let mut other_arguments = false;
    // Any of them other than `--no-single-instance`, the one `--install-model` takes.
    let mut beyond_no_single = false;

    while let Some(arg) = args.next() {
        if !options_ended && arg.to_str() == Some("--install-model") {
            if install_model || translate.is_some() {
                return Cli::Error(tr("cli.install_model_alone").to_owned());
            }
            install_model = true;
            continue;
        }
        if !options_ended && arg.to_str() == Some("--translate") {
            if translate.is_some() {
                return Cli::Error(tr("cli.translate_alone").to_owned());
            }
            let text = args.next().map(|a| a.to_string_lossy().into_owned());
            match text.filter(|t| !t.trim().is_empty()) {
                Some(text) => translate = Some(text),
                None => return Cli::Error(tr("cli.translate_needs_text").to_owned()),
            }
            continue;
        }
        other_arguments = true;
        beyond_no_single |= options_ended || arg.to_str() != Some("--no-single-instance");
        if !options_ended && let Some(text) = arg.to_str() {
            match text {
                "--" => {
                    options_ended = true;
                    continue;
                }
                "--help" | "-h" => return Cli::Help,
                "--version" | "-V" => return Cli::Version,
                "--no-single-instance" => {
                    single_instance = false;
                    continue;
                }
                "--no-restore" => {
                    restore = false;
                    continue;
                }
                "--diff" => {
                    if diff.is_some() {
                        return Cli::Error(tr("cli.diff_twice").to_owned());
                    }
                    let (Some(left), Some(right)) = (args.next(), args.next()) else {
                        return Cli::Error(tr("cli.diff_needs_two").to_owned());
                    };
                    diff = Some((left.into(), right.into()));
                    continue;
                }
                "--find" => {
                    if find.is_some() {
                        return Cli::Error(tr("cli.find_twice").to_owned());
                    }
                    let text = args.next().map(|a| a.to_string_lossy().into_owned());
                    match text.filter(|t| !t.trim().is_empty()) {
                        Some(text) => find = Some(text),
                        None => return Cli::Error(tr("cli.find_needs_text").to_owned()),
                    }
                    continue;
                }
                _ if text.starts_with('-') && text != "-" => {
                    return Cli::Error(tr("cli.unknown_option").replace("{}", text));
                }
                _ => {}
            }
        }
        targets.push(file_target(&arg));
    }

    if let Some(text) = translate {
        if other_arguments || install_model {
            return Cli::Error(tr("cli.translate_alone").to_owned());
        }
        return Cli::Translate(text);
    }
    if install_model {
        if beyond_no_single {
            return Cli::Error(tr("cli.install_model_alone").to_owned());
        }
        return Cli::Run {
            request: IpcRequest::InstallModel,
            single_instance,
            restore: true,
        };
    }
    let request = match diff {
        Some(_) if !targets.is_empty() => {
            return Cli::Error(tr("cli.diff_with_files").to_owned());
        }
        Some(_) if find.is_some() => {
            return Cli::Error(tr("cli.find_with_diff").to_owned());
        }
        Some((left, right)) => IpcRequest::Diff { left, right },
        None => IpcRequest::Open { targets, find },
    };
    Cli::Run {
        request,
        single_instance,
        restore,
    }
}

/// A file argument. One that is not valid UTF-8 cannot carry a `#page=` suffix.
fn file_target(arg: &OsStr) -> OpenTarget {
    match arg.to_str() {
        Some(text) => OpenTarget::parse(text),
        None => OpenTarget {
            path: PathBuf::from(arg),
            page: None,
        },
    }
}

#[cfg(test)]
mod tests;
