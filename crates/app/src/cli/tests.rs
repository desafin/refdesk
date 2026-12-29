use super::*;

fn parse_strs(args: &[&str]) -> Cli {
    parse(args.iter().map(OsString::from))
}

fn target(path: &str, page: Option<u32>) -> OpenTarget {
    OpenTarget {
        path: PathBuf::from(path),
        page,
    }
}

fn open(targets: Vec<OpenTarget>, single_instance: bool) -> Cli {
    Cli::Run {
        request: IpcRequest::Open {
            targets,
            find: None,
        },
        single_instance,
        restore: true,
    }
}

#[test]
fn no_arguments_is_an_empty_open() {
    assert_eq!(parse_strs(&[]), open(vec![], true));
}

#[test]
fn several_files_keep_their_order() {
    assert_eq!(
        parse_strs(&["b.pdf", "a.pdf", "c.pdf"]),
        open(
            vec![
                target("b.pdf", None),
                target("a.pdf", None),
                target("c.pdf", None)
            ],
            true
        )
    );
}

#[test]
fn a_page_fragment_is_one_based_in_and_zero_based_out() {
    assert_eq!(
        parse_strs(&["a.pdf#page=12", "b.pdf"]),
        open(vec![target("a.pdf", Some(11)), target("b.pdf", None)], true)
    );
}

#[test]
fn diff_takes_two_files() {
    assert_eq!(
        parse_strs(&["--diff", "old.pdf", "new.pdf"]),
        Cli::Run {
            request: IpcRequest::Diff {
                left: PathBuf::from("old.pdf"),
                right: PathBuf::from("new.pdf"),
            },
            single_instance: true,
            restore: true,
        }
    );
}

#[test]
fn diff_paths_are_taken_as_typed_without_page_handling() {
    let Cli::Run {
        request: IpcRequest::Diff { left, right },
        ..
    } = parse_strs(&["--diff", "a.pdf#page=3", "b.pdf"])
    else {
        panic!("expected a diff request");
    };
    assert_eq!(left, PathBuf::from("a.pdf#page=3"));
    assert_eq!(right, PathBuf::from("b.pdf"));
}

#[test]
fn diff_with_too_few_arguments_is_an_error() {
    assert!(matches!(parse_strs(&["--diff"]), Cli::Error(_)));
    assert!(matches!(parse_strs(&["--diff", "a.pdf"]), Cli::Error(_)));
}

#[test]
fn diff_cannot_be_combined_with_files_or_repeated() {
    for args in [
        &["--diff", "a.pdf", "b.pdf", "c.pdf"][..],
        &["c.pdf", "--diff", "a.pdf", "b.pdf"][..],
        &["--diff", "a.pdf", "b.pdf", "--diff", "c.pdf", "d.pdf"][..],
    ] {
        assert!(matches!(parse_strs(args), Cli::Error(_)), "{args:?}");
    }
}

#[test]
fn an_unknown_option_is_an_error_naming_it() {
    let Cli::Error(message) = parse_strs(&["--bogus", "a.pdf"]) else {
        panic!("expected an error");
    };
    assert!(message.contains("--bogus"), "{message}");
    assert!(matches!(parse_strs(&["-x"]), Cli::Error(_)));
    // `--diff=a` is not a supported spelling.
    assert!(matches!(parse_strs(&["--diff=a.pdf"]), Cli::Error(_)));
}

#[test]
fn help_and_version() {
    assert_eq!(parse_strs(&["--help"]), Cli::Help);
    assert_eq!(parse_strs(&["-h"]), Cli::Help);
    assert_eq!(parse_strs(&["a.pdf", "--help"]), Cli::Help);
    assert_eq!(parse_strs(&["--version"]), Cli::Version);
    assert_eq!(parse_strs(&["-V"]), Cli::Version);
}

#[test]
fn no_single_instance_is_a_flag_anywhere() {
    assert_eq!(parse_strs(&["--no-single-instance"]), open(vec![], false));
    assert_eq!(
        parse_strs(&["a.pdf", "--no-single-instance", "b.pdf"]),
        open(vec![target("a.pdf", None), target("b.pdf", None)], false)
    );
    assert_eq!(
        parse_strs(&["--no-single-instance", "--diff", "a.pdf", "b.pdf"]),
        Cli::Run {
            request: IpcRequest::Diff {
                left: PathBuf::from("a.pdf"),
                right: PathBuf::from("b.pdf"),
            },
            single_instance: false,
            restore: true,
        }
    );
}

#[test]
fn no_restore_is_a_flag_anywhere() {
    let Cli::Run {
        request: IpcRequest::Open { targets, .. },
        single_instance,
        restore,
    } = parse_strs(&["a.pdf", "--no-restore", "b.pdf"])
    else {
        panic!("expected an open request");
    };
    assert!(!restore);
    assert!(single_instance);
    assert_eq!(targets, vec![target("a.pdf", None), target("b.pdf", None)]);
    assert!(matches!(
        parse_strs(&["--no-restore", "--no-single-instance"]),
        Cli::Run {
            restore: false,
            single_instance: false,
            ..
        }
    ));
    // After `--` it is a file name.
    assert!(matches!(
        parse_strs(&["--", "--no-restore"]),
        Cli::Run { restore: true, .. }
    ));
}

#[test]
fn options_and_files_may_be_mixed() {
    assert_eq!(
        parse_strs(&["a.pdf#page=2", "--no-single-instance", "b.pdf"]),
        open(vec![target("a.pdf", Some(1)), target("b.pdf", None)], false)
    );
}

#[test]
fn everything_after_a_double_dash_is_a_file() {
    assert_eq!(
        parse_strs(&["--", "--help", "-x", "--diff", "--"]),
        open(
            vec![
                target("--help", None),
                target("-x", None),
                target("--diff", None),
                target("--", None)
            ],
            true
        )
    );
    // Options before the `--` still count.
    assert_eq!(
        parse_strs(&["--no-single-instance", "--", "-a.pdf"]),
        open(vec![target("-a.pdf", None)], false)
    );
}

#[test]
fn a_lone_dash_is_a_file_name() {
    assert_eq!(parse_strs(&["-"]), open(vec![target("-", None)], true));
}

#[cfg(unix)]
#[test]
fn an_argument_that_is_not_utf8_is_a_plain_path() {
    use std::os::unix::ffi::OsStringExt;
    let raw = OsString::from_vec(vec![b'a', 0xff, b'.', b'p', b'd', b'f']);
    let Cli::Run {
        request: IpcRequest::Open { targets, .. },
        ..
    } = parse([raw.clone()])
    else {
        panic!("expected an open request");
    };
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].path, PathBuf::from(raw));
    assert_eq!(targets[0].page, None);
}

#[test]
fn a_folder_argument_stays_a_target_for_the_handling_instance_to_tell() {
    // Whether a path is a folder is decided where the request is handled (it may be sent
    // to a running instance), so parsing keeps it as it was typed.
    assert_eq!(
        parse_strs(&["specs/", "specs/a.pdf#page=3"]),
        Cli::Run {
            request: IpcRequest::Open {
                targets: vec![target("specs/", None), target("specs/a.pdf", Some(2))],
                find: None,
            },
            single_instance: true,
            restore: true,
        }
    );
}

#[test]
fn usage_names_every_option() {
    let text = usage();
    for needle in [
        "--find",
        "--diff",
        "--no-single-instance",
        "--no-restore",
        "--help",
        "--version",
        "--translate",
        "#page=",
    ] {
        assert!(text.contains(needle), "usage lacks {needle}");
    }
    assert!(version_text().starts_with("refdesk "));
}

fn find_request(targets: Vec<OpenTarget>, find: &str) -> Cli {
    Cli::Run {
        request: IpcRequest::Open {
            targets,
            find: Some(find.to_owned()),
        },
        single_instance: true,
        restore: true,
    }
}

#[test]
fn find_takes_the_next_argument_as_the_text_and_the_rest_are_files() {
    assert_eq!(
        parse_strs(&["--find", "hello", "a.pdf", "b.pdf"]),
        find_request(vec![target("a.pdf", None), target("b.pdf", None)], "hello")
    );
    // Anywhere among the files, and the text may look like an option or hold blanks.
    assert_eq!(
        parse_strs(&["a.pdf", "--find", "-x two words"]),
        find_request(vec![target("a.pdf", None)], "-x two words")
    );
    // Alone it searches the documents that are open already.
    assert_eq!(
        parse_strs(&["--find", "hello"]),
        find_request(vec![], "hello")
    );
}

#[test]
fn find_with_a_folder_keeps_the_folder_as_a_target() {
    assert_eq!(
        parse_strs(&["--find", "SWS_EM", "specs/"]),
        find_request(vec![target("specs/", None)], "SWS_EM")
    );
}

#[test]
fn find_without_a_text_twice_or_with_diff_is_an_error() {
    for args in [
        &["--find"][..],
        &["--find", ""][..],
        &["--find", "  "][..],
        &["--find", "a", "--find", "b"][..],
        &["--find", "hello", "--diff", "a.pdf", "b.pdf"][..],
        &["--diff", "a.pdf", "b.pdf", "--find", "hello"][..],
    ] {
        assert!(matches!(parse_strs(args), Cli::Error(_)), "{args:?}");
    }
}

#[test]
fn translate_takes_the_next_argument_as_the_text() {
    assert_eq!(
        parse_strs(&["--translate", "The watchdog supervises."]),
        Cli::Translate("The watchdog supervises.".to_owned())
    );
    // The text may look like an option or a file.
    assert_eq!(
        parse_strs(&["--translate", "--diff"]),
        Cli::Translate("--diff".to_owned())
    );
}

#[test]
fn translate_without_a_text_is_an_error() {
    assert!(matches!(parse_strs(&["--translate"]), Cli::Error(_)));
    assert!(matches!(parse_strs(&["--translate", "  "]), Cli::Error(_)));
}

#[test]
fn translate_cannot_be_combined_with_other_arguments() {
    for args in [
        &["--translate", "x", "a.pdf"][..],
        &["a.pdf", "--translate", "x"],
        &["--translate", "x", "--no-single-instance"],
        &["--no-restore", "--translate", "x"],
        &["--translate", "x", "--find", "y"],
        &["--translate", "x", "--diff", "a.pdf", "b.pdf"],
        &["--translate", "x", "--translate", "y"],
    ] {
        assert!(matches!(parse_strs(args), Cli::Error(_)), "{args:?}");
    }
    // Help still wins.
    assert_eq!(parse_strs(&["--translate", "x", "--help"]), Cli::Help);
}

#[test]
fn install_model_alone_asks_for_the_download_dialog() {
    assert_eq!(
        parse_strs(&["--install-model"]),
        Cli::Run {
            request: IpcRequest::InstallModel,
            single_instance: true,
            restore: true,
        }
    );
}

#[test]
fn install_model_cannot_be_combined_with_other_arguments() {
    for args in [
        &["--install-model", "a.pdf"][..],
        &["a.pdf", "--install-model"],
        &["--install-model", "--install-model"],
        &["--install-model", "--no-single-instance", "a.pdf"],
        &["--install-model", "--", "--no-single-instance"],
        &["--no-restore", "--install-model"],
        &["--install-model", "--find", "y"],
        &["--install-model", "--diff", "a.pdf", "b.pdf"],
        &["--install-model", "--translate", "x"],
        &["--translate", "x", "--install-model"],
    ] {
        assert!(matches!(parse_strs(args), Cli::Error(_)), "{args:?}");
    }
    // After `--` it is a file name.
    assert_eq!(
        parse_strs(&["--", "--install-model"]),
        open(vec![target("--install-model", None)], true)
    );
    assert_eq!(parse_strs(&["--install-model", "--help"]), Cli::Help);
}

#[test]
fn install_model_takes_no_single_instance_and_then_opens_the_dialog_here() {
    for args in [
        &["--install-model", "--no-single-instance"][..],
        &["--no-single-instance", "--install-model"],
    ] {
        assert_eq!(
            parse_strs(args),
            Cli::Run {
                request: IpcRequest::InstallModel,
                single_instance: false,
                restore: true,
            },
            "{args:?}"
        );
    }
}
