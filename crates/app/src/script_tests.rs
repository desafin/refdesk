//! The install scripts change the user's home directory, so they are only ever run with
//! `--dry-run` and a throwaway `HOME`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn scripts_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts")
}

fn scratch_home(name: &str) -> PathBuf {
    let home = std::env::temp_dir().join(format!("refdesk-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).expect("create scratch home");
    home
}

fn entries(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .expect("read scratch home")
        .map(|e| e.expect("entry").path())
        .collect()
}

#[test]
fn scripts_have_valid_bash_syntax() {
    for script in ["install.sh", "uninstall.sh", "install-model.sh"] {
        let status = Command::new("bash")
            .arg("-n")
            .arg(scripts_dir().join(script))
            .status()
            .expect("run bash");
        assert!(status.success(), "{script} has a syntax error");
    }
}

#[test]
fn dry_runs_change_nothing() {
    let home = scratch_home("dry-run");
    for (script, args) in [
        ("install.sh", &["--dry-run"][..]),
        ("install.sh", &["--dry-run", "--set-default"][..]),
        ("uninstall.sh", &["--dry-run"][..]),
    ] {
        let output = Command::new("bash")
            .arg(scripts_dir().join(script))
            .args(args)
            .env("HOME", &home)
            .env_remove("XDG_DATA_HOME")
            .output()
            .expect("run script");
        assert!(
            output.status.success(),
            "{script} {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(entries(&home).is_empty(), "{script} {args:?} wrote files");
    }
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn dry_run_install_names_every_step_and_leaves_the_default_alone() {
    let home = scratch_home("dry-run-text");
    let run = |extra: &[&str]| {
        let output = Command::new("bash")
            .arg(scripts_dir().join("install.sh"))
            .arg("--dry-run")
            .args(extra)
            .env("HOME", &home)
            .output()
            .expect("run script");
        String::from_utf8_lossy(&output.stdout).into_owned()
    };
    let plain = run(&[]);
    for needle in [
        ".local/bin/refdesk",
        "refdesk.desktop",
        "refdesk.svg",
        "cargo build",
    ] {
        assert!(plain.contains(needle), "missing {needle}:\n{plain}");
    }
    assert!(
        !plain.contains("xdg-mime"),
        "the default must not change:\n{plain}"
    );
    assert!(run(&["--set-default"]).contains("xdg-mime default refdesk.desktop application/pdf"));
    let _ = std::fs::remove_dir_all(&home);
}

/// A stale icon cache in the user's hicolor folder (Chrome leaves one) hides a newly
/// installed icon, so both scripts rebuild a cache that is there and leave a missing one alone.
#[test]
fn scripts_rebuild_an_icon_cache_only_when_there_is_one() {
    let home = scratch_home("icon-cache");
    let hicolor = home.join(".local/share/icons/hicolor");
    let run = |script: &str| {
        let output = Command::new("bash")
            .arg(scripts_dir().join(script))
            .arg("--dry-run")
            .env("HOME", &home)
            .output()
            .expect("run script");
        assert!(
            output.status.success(),
            "{script}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        // Either the rebuild command or, without the tool, a note naming it.
        format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    };
    for script in ["install.sh", "uninstall.sh"] {
        let text = run(script);
        assert!(!text.contains("update-icon-cache"), "{script}:\n{text}");
    }
    std::fs::create_dir_all(&hicolor).expect("create hicolor");
    let cache = hicolor.join("icon-theme.cache");
    std::fs::write(&cache, b"stale").expect("write cache");
    for script in ["install.sh", "uninstall.sh"] {
        let text = run(script);
        assert!(text.contains("update-icon-cache"), "{script}:\n{text}");
        assert!(
            text.contains(&*hicolor.to_string_lossy()),
            "{script}:\n{text}"
        );
    }
    assert_eq!(std::fs::read(&cache).expect("read cache"), b"stale");
    let _ = std::fs::remove_dir_all(&home);
}

/// Puts a copy of install-model.sh at `script` and a stand-in refdesk at `refdesk` that
/// prints its arguments.
///
/// Both are put there by `install`, another process, because they are run right away. While
/// this process has a file open for writing, a process that another test starts at that moment
/// holds the file open as well until it becomes its own program, and running the file
/// meanwhile fails with "Text file busy".
fn model_script_layout(script: &Path, refdesk: &Path) {
    for path in [script, refdesk] {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    }
    // The text of the stand-in; never run itself.
    let stand_in = refdesk.with_extension("text");
    std::fs::write(&stand_in, "#!/bin/sh\necho \"refdesk $*\"\n").expect("write");
    for (from, to) in [
        (scripts_dir().join("install-model.sh"), script),
        (stand_in, refdesk),
    ] {
        let status = Command::new("install")
            .args(["-m", "755"])
            .arg(&from)
            .arg(to)
            .status()
            .expect("run install");
        assert!(status.success(), "install {}", to.display());
    }
}

/// The model script only runs the refdesk next to it with `--install-model` (WP-107): in the
/// release folder (`bin/refdesk`) and as the .deb installs it (`/usr/bin`, side by side).
#[test]
fn the_model_script_runs_the_refdesk_next_to_it() {
    let home = scratch_home("install-model");
    for (script, refdesk) in [
        (
            "tar/refdesk-1/install-model.sh",
            "tar/refdesk-1/bin/refdesk",
        ),
        ("deb/usr/bin/refdesk-install-model", "deb/usr/bin/refdesk"),
    ] {
        let (script, refdesk) = (home.join(script), home.join(refdesk));
        model_script_layout(&script, &refdesk);
        let output = Command::new(&script)
            .env("PATH", "/usr/bin:/bin")
            .output()
            .expect("run script");
        assert!(output.status.success(), "{}", script.display());
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "refdesk --install-model\n"
        );
        let help = Command::new(&script)
            .arg("--help")
            .output()
            .expect("run script");
        let text = String::from_utf8_lossy(&help.stdout);
        assert!(
            text.contains(&format!("Runs: {} --install-model", refdesk.display())),
            "{text}"
        );
        let bad = Command::new(&script)
            .arg("--bogus")
            .output()
            .expect("run script");
        assert_eq!(bad.status.code(), Some(2));
    }
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn unknown_script_options_are_refused() {
    let output = Command::new("bash")
        .arg(scripts_dir().join("install.sh"))
        .arg("--bogus")
        .output()
        .expect("run script");
    assert_eq!(output.status.code(), Some(2));
}
