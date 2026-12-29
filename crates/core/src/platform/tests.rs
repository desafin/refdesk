use super::*;

#[test]
fn unc_and_device_paths_are_told_from_local_ones() {
    for remote in [
        r"\\server\share\a.pdf",
        "//server/share/a.pdf",
        r"\\?\UNC\server\share\a.pdf",
        r"\\.\pipe\x",
        r"\\.\C:\a.pdf",
        r"\/server/x",
    ] {
        assert!(is_unc_or_device_path(remote), "{remote}");
    }
    for local in [
        r"C:\docs\a.pdf",
        "C:/docs/a.pdf",
        r"\\?\C:\docs\a.pdf",
        r"\\?\c:/docs/a.pdf",
        "/home/u/a.pdf",
        r"\docs\a.pdf",
        "a.pdf",
        "",
        r"\",
    ] {
        assert!(!is_unc_or_device_path(local), "{local}");
    }
}

#[test]
fn documents_are_named_by_extension() {
    for doc in ["a.pdf", "A.PDF", "notes.md", "x/y.Markdown"] {
        assert!(is_document_name(Path::new(doc)), "{doc}");
    }
    for other in ["a.exe", "a.pdf.exe", "pdf", "a.mdx", "a", "a.desktop"] {
        assert!(!is_document_name(Path::new(other)), "{other}");
    }
}

#[test]
fn model_names_with_a_colon_are_not_file_names_on_windows() {
    for name in [
        "translategemma-4b-it.Q4_K_M.gguf",
        "translategemma-4b-it.Q4_K_M",
        "모델.gguf",
        r"sub\m.gguf",
        "sub/m.gguf",
        "a b.gguf",
    ] {
        assert!(model_name_fits_file_names(name, false), "{name}");
        assert!(model_name_fits_file_names(name, true), "{name}");
    }
    for name in [
        "translategemma:4b",
        "llama3:latest",
        "C:m.gguf",
        "m.gguf:stream",
        "m?.gguf",
        "m*.gguf",
        "m|x",
        "m\"x",
        "<m>",
        "m\u{1}.gguf",
    ] {
        assert!(model_name_fits_file_names(name, false), "{name}");
        assert!(!model_name_fits_file_names(name, true), "{name}");
    }
    assert_eq!(
        model_name_is_a_file_name("translategemma:4b"),
        !cfg!(windows)
    );
    assert!(model_name_is_a_file_name("m.gguf"));
}

#[test]
fn free_space_is_read_for_a_folder_that_does_not_exist_yet() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let here = free_space(tmp.path()).expect("free space");
    assert!(here > 0, "a test machine has some room");
    let below = free_space(&tmp.path().join("a").join("b")).expect("free space");
    // The same volume; other processes may write in between.
    let diff = here.abs_diff(below);
    assert!(diff < 512 * 1024 * 1024, "{here} vs {below}");
    assert!(!tmp.path().join("a").exists(), "nothing is created");
}

fn supply(dir: &Path, name: &str, kind: &str, online: Option<&str>) {
    let d = dir.join(name);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("type"), format!("{kind}\n")).unwrap();
    if let Some(o) = online {
        std::fs::write(d.join("online"), format!("{o}\n")).unwrap();
    }
}

#[test]
fn battery_is_read_from_the_mains_supplies() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("power_supply");
    // No folder, no supplies: a desktop on mains.
    assert!(!power_supply_on_battery(&root));
    std::fs::create_dir_all(&root).unwrap();
    assert!(!power_supply_on_battery(&root));
    // A battery alone says nothing about the mains.
    supply(&root, "BAT1", "Battery", None);
    assert!(!power_supply_on_battery(&root));
    supply(&root, "ADP1", "Mains", Some("0"));
    assert!(power_supply_on_battery(&root));
    supply(&root, "ADP1", "Mains", Some("1"));
    assert!(!power_supply_on_battery(&root));
    // Two mains supplies: one online is enough.
    supply(&root, "USB0", "Mains", Some("0"));
    assert!(!power_supply_on_battery(&root));
    supply(&root, "ADP1", "Mains", Some("0"));
    assert!(power_supply_on_battery(&root));
}

#[test]
fn the_windows_power_status_is_read() {
    // On mains, with and without a battery.
    assert_eq!(power_status_on_battery(1, 0), Some(false));
    assert_eq!(power_status_on_battery(1, 8), Some(false));
    // On battery: high, low, critical.
    assert_eq!(power_status_on_battery(0, 1), Some(true));
    assert_eq!(power_status_on_battery(0, 4), Some(true));
    // No battery at all: a desktop, whatever the line says.
    assert_eq!(power_status_on_battery(255, 128), Some(false));
    assert_eq!(power_status_on_battery(0, 128), Some(false));
    // Unknown.
    assert_eq!(power_status_on_battery(255, 255), None);
    assert_eq!(power_status_on_battery(255, 1), None);
    assert_eq!(power_status_on_battery(0, 255), Some(true));
}

#[test]
fn the_first_display_language_is_taken() {
    let multi = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    assert_eq!(
        first_of_multi_string(&multi("ko-KR\0en-US\0\0")),
        Some("ko-KR".to_string())
    );
    assert_eq!(
        first_of_multi_string(&multi("en-US\0\0")),
        Some("en-US".to_string())
    );
    assert_eq!(first_of_multi_string(&multi("\0\0")), None);
    assert_eq!(first_of_multi_string(&[]), None);
    assert_eq!(first_of_multi_string(&[0xD800, 0]), None);
}

#[test]
fn mtime_secs_matches_the_modified_time() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a");
    std::fs::write(&file, b"x").unwrap();
    let meta = std::fs::metadata(&file).unwrap();
    let modified = meta
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    assert_eq!(mtime_secs(&meta), i64::try_from(modified).unwrap());
}

#[test]
fn utf8_bytes_become_an_os_string() {
    assert_eq!(
        os_string_from_bytes("한글 a.pdf".as_bytes().to_vec()),
        Some(OsString::from("한글 a.pdf"))
    );
}

#[test]
fn replace_file_replaces_the_target() {
    let dir = tempfile::tempdir().unwrap();
    let (from, to) = (dir.path().join("new"), dir.path().join("old"));
    std::fs::write(&from, b"new").unwrap();
    std::fs::write(&to, b"old").unwrap();
    replace_file(&from, &to).unwrap();
    assert_eq!(std::fs::read(&to).unwrap(), b"new");
    assert!(!from.exists());
    sync_dir(dir.path()).unwrap();
}

#[test]
fn read_document_gives_the_file_or_its_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.pdf");
    std::fs::write(&file, b"%PDF-1.7").unwrap();
    match read_document(&file).unwrap() {
        DocumentSource::Path(p) => assert_eq!(Path::new(&p), file),
        DocumentSource::Bytes(b) => assert_eq!(b, b"%PDF-1.7"),
    }
    assert!(read_document(&dir.path().join("missing.pdf")).is_err());
}

#[test]
fn documents_are_safe_on_both_systems() {
    let dir = tempfile::tempdir().unwrap();
    let pdf = dir.path().join("a.pdf");
    std::fs::write(&pdf, b"%PDF").unwrap();
    assert!(!is_dangerous_to_open(
        &pdf,
        &std::fs::metadata(&pdf).unwrap()
    ));
}

#[cfg(unix)]
#[test]
fn on_unix_a_desktop_launcher_is_dangerous() {
    let dir = tempfile::tempdir().unwrap();
    let launcher = dir.path().join("evil.desktop");
    std::fs::write(&launcher, b"[Desktop Entry]").unwrap();
    let meta = std::fs::metadata(&launcher).unwrap();
    assert!(is_dangerous_to_open(&launcher, &meta));
}

#[test]
fn windows_types_that_run_are_dangerous() {
    let d = |name: &str| is_dangerous_windows_name(name, None);
    for name in [
        "a.exe",
        "a.bat",
        "a.cmd",
        "a.ps1",
        "a.lnk",
        "a.msi",
        "a.js",
        "a.vbs",
        "a.hta",
        "a.scr",
        "a.reg",
        "a.url",
        "a.appref-ms",
        "a.application",
        "a.settingcontent-ms",
        "a.library-ms",
        "a.search-ms",
        "a.cpl",
        "a.msc",
        "a.jar",
        "a.wsf",
        "a.psm1",
        "a.com",
        "a.pif",
        "a.rdp",
        "a.iso",
        "a.chm",
        "a.pdf.exe",
        ".exe",
    ] {
        assert!(d(name), "{name}");
    }
    // Case, and the trailing dots and spaces Windows drops.
    for name in ["A.EXE", "a.Lnk", "a.exe.", "a.exe . .", "a.EXE  "] {
        assert!(d(name), "{name}");
    }
    // An alternate data stream is never opened, whatever its name.
    for name in [
        "a.pdf:evil.exe",
        "a.pdf:x",
        "a.exe::$DATA",
        "a.txt:Zone.Identifier",
    ] {
        assert!(d(name), "{name}");
    }
    // Documents, plain files and files without a type are asked about, as on Linux.
    for name in [
        "a.pdf",
        "a.md",
        "a.txt",
        "a.png",
        "a.docx",
        "a.xml",
        "a.ini",
        "README",
        "a.",
        "a. ",
        "Makefile",
        "a.exe.txt",
        "a.desktop",
    ] {
        assert!(!d(name), "{name}");
    }
    // PATHEXT adds its types, written in any case, with or without the dot.
    let pathext = Some(".COM;.EXE;.BAT;.CMD;.VBS;.JS;.WSF;.MSC;.FOO; bar ;");
    for name in ["a.foo", "a.FOO", "a.bar"] {
        assert!(!d(name), "{name}");
        assert!(is_dangerous_windows_name(name, pathext), "{name}");
    }
    assert!(!is_dangerous_windows_name("a.txt", pathext));
    assert!(!is_dangerous_windows_name("README", Some("")));
    // The list is kept sorted and in lower case without dots, so that it reads like the
    // sources it comes from.
    assert!(WINDOWS_DANGEROUS_TYPES.windows(2).all(|w| w[0] < w[1]));
    assert!(
        WINDOWS_DANGEROUS_TYPES
            .iter()
            .all(|t| !t.contains('.') && t.to_lowercase() == *t)
    );
}

#[test]
fn windows_remote_and_device_names_are_told_from_local_ones() {
    let r = |name: &str| is_remote_name(name, PathStyle::Windows);
    for remote in [
        r"\\server\share\a.pdf",
        "//server/share/a.pdf",
        r"\\?\UNC\server\share\a.pdf",
        r"\\.\COM1",
        r"\??\UNC\server\share\a.pdf",
        r"\??\C:\a.pdf",
        "file://server/share/a.pdf",
        "FILE://Server/share",
        "file:////server/share/a.pdf",
        r"C:\docs\CON",
        r"C:\docs\nul.txt",
        r"C:\docs\Com1.pdf",
        r"C:\docs\LPT9",
        r"C:\docs\com¹",
        r"C:\docs\AUX .pdf",
        r"C:\docs\conout$",
        "NUL",
        r"C:\con\a.pdf",
    ] {
        assert!(r(remote), "{remote}");
    }
    for local in [
        r"C:\docs\a.pdf",
        "C:/docs/a.pdf",
        r"\\?\C:\docs\a.pdf",
        "file:///C:/docs/a.pdf",
        "file://localhost/C:/docs/a.pdf",
        r"Z:\mapped\a.pdf",
        r"C:\docs\console.pdf",
        r"C:\docs\COM10",
        r"C:\docs\LPT",
        r"C:\docs\nullable.txt",
        r"sub\a.pdf",
        "a.pdf",
        "",
    ] {
        assert!(!r(local), "{local}");
    }
    // Linux has none of this.
    for name in [r"\\server\share", "file://server/share", "/dev/null", "CON"] {
        assert!(!is_remote_name(name, PathStyle::Unix), "{name}");
    }
}

#[cfg(unix)]
#[test]
fn on_unix_the_execute_bit_decides() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("tool.txt");
    std::fs::write(&file, b"#!/bin/sh").unwrap();
    let meta = std::fs::metadata(&file).unwrap();
    assert!(!is_executable(&meta));
    assert!(!is_dangerous_to_open(&file, &meta));
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o744)).unwrap();
    let meta = std::fs::metadata(&file).unwrap();
    assert!(is_executable(&meta));
    assert!(is_dangerous_to_open(&file, &meta));
    assert!(!is_remote(Path::new("//server/share")));
}

#[cfg(windows)]
#[test]
fn on_windows_text_is_safe_and_unc_paths_are_remote() {
    let dir = tempfile::tempdir().unwrap();
    let text = dir.path().join("notes.txt");
    std::fs::write(&text, b"x").unwrap();
    let meta = std::fs::metadata(&text).unwrap();
    assert!(!is_dangerous_to_open(&text, &meta));
    assert!(!is_executable(&meta));
    assert!(is_remote(Path::new(r"\\server\share\a.pdf")));
    assert!(!is_remote(&text));
}

#[cfg(windows)]
#[test]
fn windows_tells_the_display_language_and_answers_about_the_battery() {
    let lang = ui_language().expect("a display language");
    assert!(lang.len() >= 2 && lang.is_ascii(), "{lang}");
    // Any answer will do (the test machine may be a laptop); it must not fail.
    let _ = on_battery();
}

#[cfg(windows)]
#[test]
fn an_open_document_can_be_replaced_renamed_and_deleted() {
    // What MuPDF gets on Windows holds no handle on the file (PORT-6).
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.pdf");
    std::fs::write(&file, b"%PDF-1.7 one").unwrap();
    let source = read_document(&file).unwrap();
    assert!(matches!(source, DocumentSource::Bytes(_)));
    let other = dir.path().join("b.pdf");
    std::fs::write(&other, b"%PDF-1.7 two").unwrap();
    replace_file(&other, &file).unwrap();
    let renamed = dir.path().join("c.pdf");
    std::fs::rename(&file, &renamed).unwrap();
    std::fs::remove_file(&renamed).unwrap();
    drop(source);
}

// --- Paths and names (WP-101) ---

#[test]
fn linux_names_refuse_only_the_separator_and_control_characters() {
    let rules = NameRules::Linux;
    for ok in [
        "a.pdf", "a:b", "a\\b", "CON", "nul.txt", "a.", "a ", "?*<>|\"", "한글", ".hidden",
    ] {
        assert_eq!(rules.check(ok), Ok(()), "{ok}");
    }
    assert_eq!(rules.check(""), Err(NameProblem::Empty));
    assert_eq!(rules.check("a/b"), Err(NameProblem::BadChar('/')));
    assert_eq!(rules.check("a\tb"), Err(NameProblem::BadChar('\t')));
    assert_eq!(rules.check("."), Err(NameProblem::Reserved));
    assert_eq!(rules.check(".."), Err(NameProblem::Reserved));
    assert_eq!(rules.check(&"x".repeat(300)), Ok(()));
}

#[test]
fn windows_names_refuse_its_characters_ends_device_names_and_length() {
    let rules = NameRules::Windows;
    for ok in [
        "a.pdf",
        "한글 문서 (v2).pdf",
        ".hidden",
        "CONSOLE",
        "COM10",
        "LPT",
        "a.con",
        "nul_.txt",
        "x.NUL",
        "a . b",
    ] {
        assert_eq!(rules.check(ok), Ok(()), "{ok}");
    }
    for c in ['\\', '/', ':', '*', '?', '"', '<', '>', '|', '\n', '\u{1}'] {
        assert_eq!(
            rules.check(&format!("a{c}b")),
            Err(NameProblem::BadChar(c)),
            "{c:?}"
        );
    }
    for end in ["a.", "a ", "a. ", "a.pdf."] {
        assert_eq!(
            rules.check(end),
            Err(NameProblem::TrailingDotOrSpace),
            "{end}"
        );
    }
    for device in [
        "CON",
        "con",
        "Prn",
        "AUX",
        "NUL",
        "nul.txt",
        "NUL.tar.gz",
        "COM1",
        "com9.pdf",
        "COM0",
        "LPT1",
        "lpt9",
        "COM\u{b9}",
        "com\u{b2}.txt",
        "LPT\u{b3}",
        "CONIN$",
        "conout$",
        "CON .txt",
    ] {
        assert_eq!(rules.check(device), Err(NameProblem::Reserved), "{device}");
    }
    assert_eq!(rules.check(".."), Err(NameProblem::Reserved));
    assert_eq!(rules.check(&"x".repeat(255)), Ok(()));
    assert_eq!(rules.check(&"x".repeat(256)), Err(NameProblem::TooLong));
    // UTF-16 units count: 127 characters outside the BMP are 254 units, one more is 256.
    assert_eq!(rules.check(&"😀".repeat(127)), Ok(()));
    assert_eq!(rules.check(&"😀".repeat(128)), Err(NameProblem::TooLong));
}

#[test]
fn sanitized_names_pass_the_check_of_their_rules() {
    let linux = NameRules::Linux;
    assert_eq!(linux.sanitize("a/b\tc"), "a_b_c");
    assert_eq!(linux.sanitize("a:b*?.  "), "a:b*?.  ");
    assert_eq!(linux.sanitize("CON"), "CON");
    assert_eq!(linux.sanitize(".."), "");
    assert_eq!(linux.sanitize(""), "");

    let windows = NameRules::Windows;
    assert_eq!(
        windows.sanitize("a/b\\c:d*e?f\"g<h>i|j"),
        "a_b_c_d_e_f_g_h_i_j"
    );
    assert_eq!(windows.sanitize("report. . "), "report");
    assert_eq!(windows.sanitize("CON"), "CON_");
    assert_eq!(windows.sanitize("nul.txt"), "nul_.txt");
    assert_eq!(windows.sanitize("com\u{b9}"), "com\u{b9}_");
    assert_eq!(windows.sanitize("..."), "");
    assert_eq!(windows.sanitize(" . "), "");
    let long = windows.sanitize(&"x".repeat(300));
    assert_eq!(long.encode_utf16().count(), 255);
    let device_long = format!("CON.{}", "x".repeat(251));
    assert_eq!(windows.check(&windows.sanitize(&device_long)), Ok(()));
    for name in [
        "a/b",
        "CON",
        "a.",
        "x".repeat(400).as_str(),
        "LPT1. ",
        "한글?",
        "😀".repeat(200).as_str(),
    ] {
        for rules in [linux, windows] {
            let clean = rules.sanitize(name);
            assert!(
                clean.is_empty() || rules.check(&clean).is_ok(),
                "{rules:?} {name}"
            );
        }
    }
}

#[test]
fn windows_name_keys_ignore_case_trailing_dots_spaces_and_streams() {
    let windows = NameRules::Windows;
    let key = windows.name_key(".refdesk");
    for same in [
        ".REFDESK",
        ".refdesk.",
        ".refdesk ",
        ".ReFdEsK. .",
        ".refdesk:x",
        ".refdesk::$DATA",
    ] {
        assert_eq!(windows.name_key(same), key, "{same}");
    }
    assert_ne!(windows.name_key(".refdesk2"), key);
    assert_ne!(windows.name_key("refdesk"), key);
    assert_eq!(windows.name_key("Ä.pdf"), windows.name_key("ä.PDF"));

    let linux = NameRules::Linux;
    assert_ne!(linux.name_key(".REFDESK"), linux.name_key(".refdesk"));
    assert_ne!(linux.name_key(".refdesk."), linux.name_key(".refdesk"));
}

#[test]
fn same_file_name_follows_the_rules_of_this_system() {
    let (a, b) = (OsStr::new(".refdesk"), OsStr::new(".REFDESK"));
    assert!(same_file_name(a, a));
    assert_eq!(
        same_file_name(a, b),
        NameRules::CURRENT == NameRules::Windows
    );
}

#[test]
fn verbatim_windows_paths_are_written_the_ordinary_way_when_they_can_be() {
    let plain = |t: &str| plain_windows_path(t);
    assert_eq!(
        plain(r"\\?\C:\docs\a.pdf").as_deref(),
        Some(r"C:\docs\a.pdf")
    );
    assert_eq!(plain(r"\\?\c:\").as_deref(), Some(r"c:\"));
    assert_eq!(
        plain(r"\\?\UNC\server\share\a.pdf").as_deref(),
        Some(r"\\server\share\a.pdf")
    );
    assert_eq!(
        plain(r"\\?\unc\server\share").as_deref(),
        Some(r"\\server\share")
    );
    let long = format!(r"\\?\C:\{}\a.pdf", "d".repeat(300));
    assert_eq!(plain(&long), Some(long[4..].to_owned()));
    for kept in [
        r"\\?\C:\docs\a.",
        r"\\?\C:\docs \a.pdf",
        r"\\?\C:\NUL",
        r"\\?\C:\x\com1.txt",
        r"\\?\C:\a\..\b",
        r"\\?\C:\a\.\b",
        r"\\?\C:\a/b",
        r"\\?\C:\a\\b",
        r"\\?\C:",
        r"\\?\C:a",
        r"\\?\Volume{0b1c2d3e-0000-0000-0000-100000000000}\a.pdf",
        r"\\?\UNC\server\share\x.",
    ] {
        assert_eq!(plain(kept), None, "{kept}");
    }
    for not_verbatim in [r"C:\a.pdf", r"\\server\share", "/home/u/a.pdf", r"\\.\C:\a"] {
        assert_eq!(plain(not_verbatim), None, "{not_verbatim}");
    }
}

#[test]
fn windows_path_keys_ignore_case_separators_and_the_verbatim_prefix() {
    let key = windows_path_key(r"C:\X\A.pdf");
    for same in [
        r"c:/x/a.PDF",
        r"\\?\C:\X\A.pdf",
        r"\\?\c:\x\a.pdf",
        "C:/X\\a.pdf",
    ] {
        assert_eq!(windows_path_key(same), key, "{same}");
    }
    assert_ne!(windows_path_key(r"C:\X\B.pdf"), key);
    assert_eq!(
        windows_path_key(r"\\?\UNC\Server\Share\a.pdf"),
        windows_path_key(r"\\server\share\A.PDF")
    );
    assert_eq!(windows_path_key("한글/문서.pdf"), r"한글\문서.PDF");
}

#[test]
fn the_hidden_and_system_attributes_hide() {
    assert!(!attributes_are_hidden(0));
    assert!(!attributes_are_hidden(0x10 | 0x20 | 0x1)); // directory, archive, read-only
    assert!(attributes_are_hidden(0x2));
    assert!(!attributes_are_hidden(0x4)); // system only: shown, as in File Explorer
    assert!(attributes_are_hidden(0x2 | 0x4 | 0x20));
}

#[test]
fn canonical_paths_are_plain_and_keys_match_two_spellings() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("Doc.pdf");
    std::fs::write(&file, b"%PDF").unwrap();
    let real = canonical(&file).unwrap();
    assert!(real.is_absolute());
    assert!(
        !real.to_string_lossy().starts_with(r"\\?\"),
        "{}",
        real.display()
    );
    assert_eq!(
        canonical(&dir.path().join(".").join("Doc.pdf")).unwrap(),
        real
    );
    assert_eq!(plain_path(&real), real);
    assert!(same_path(&real, &real));
    assert!(path_key(&real).starts_with(&path_key(real.parent().unwrap())));
    assert!(canonical(&dir.path().join("missing.pdf")).is_err());
}

#[test]
fn same_entry_tells_one_entry_from_two() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (dir.path().join("a.pdf"), dir.path().join("b.pdf"));
    std::fs::write(&a, b"1").unwrap();
    std::fs::write(&b, b"1").unwrap();
    assert!(same_entry(&a, &a).unwrap());
    assert!(same_entry(&a, &dir.path().join(".").join("a.pdf")).unwrap());
    assert!(!same_entry(&a, &b).unwrap());
    assert!(same_entry(dir.path(), dir.path()).unwrap());
    assert!(!same_entry(dir.path(), &a).unwrap());
    assert!(same_entry(&a, &dir.path().join("missing")).is_err());
}

#[test]
fn dot_names_are_hidden_on_both_systems() {
    let dir = tempfile::tempdir().unwrap();
    let (shown, hidden) = (dir.path().join("a.pdf"), dir.path().join(".a.pdf"));
    std::fs::write(&shown, b"").unwrap();
    std::fs::write(&hidden, b"").unwrap();
    let meta = |p: &Path| std::fs::symlink_metadata(p).unwrap();
    assert!(!is_hidden(&shown, &meta(&shown)));
    assert!(is_hidden(&hidden, &meta(&hidden)));
    assert!(!is_hidden_path(&shown));
    assert!(is_hidden_path(&hidden));
    assert!(is_hidden_path(&dir.path().join(".gone")));
    let listed: Vec<(String, bool)> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            (
                e.file_name().to_string_lossy().into_owned(),
                is_hidden_entry(&e),
            )
        })
        .collect();
    assert!(listed.contains(&("a.pdf".to_owned(), false)));
    assert!(listed.contains(&(".a.pdf".to_owned(), true)));
}

#[test]
fn move_entry_moves_files_and_folders() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (dir.path().join("a.pdf"), dir.path().join("b.pdf"));
    std::fs::write(&a, b"a").unwrap();
    move_entry(&a, &b).unwrap();
    assert!(!a.exists());
    assert_eq!(std::fs::read(&b).unwrap(), b"a");
    let (d, e) = (dir.path().join("d"), dir.path().join("e"));
    std::fs::create_dir(&d).unwrap();
    std::fs::write(d.join("x.pdf"), b"x").unwrap();
    move_entry(&d, &e).unwrap();
    assert!(e.join("x.pdf").is_file());
    assert!(move_entry(&dir.path().join("missing"), &dir.path().join("m2")).is_err());
}

#[cfg(windows)]
#[test]
fn on_windows_paths_and_names_follow_its_rules() {
    let dir = tempfile::tempdir().unwrap();
    // The folder by its long names: the temporary folder may come with a short 8.3 name
    // (`C:\Users\RUNNER~1\…` on the CI runner), which `canonical` makes long and `path_key`
    // does not.
    let file = canonical(dir.path()).unwrap().join("Doc.pdf");
    std::fs::write(&file, b"%PDF").unwrap();
    let real = canonical(&file).unwrap();
    // Another case and the `\\?\` form give the same real path, in the ordinary form.
    let upper = PathBuf::from(file.to_string_lossy().to_uppercase());
    assert_eq!(canonical(&upper).unwrap(), real);
    let verbatim = std::fs::canonicalize(&file).unwrap();
    assert!(verbatim.to_string_lossy().starts_with(r"\\?\"));
    assert_eq!(canonical(&verbatim).unwrap(), real);
    assert_eq!(plain_path(&verbatim), real);
    assert!(same_path(&upper, &real));
    assert!(same_path(&verbatim, &real));
    assert!(same_entry(&upper, &file).unwrap());
    assert_eq!(NameRules::CURRENT, NameRules::Windows);

    // A case-only rename works and does not count as "already there".
    let renamed = dir.path().join("DOC.PDF");
    move_entry(&file, &renamed).unwrap();
    let names: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["DOC.PDF"]);

    // A move never replaces another file.
    let other = dir.path().join("other.pdf");
    std::fs::write(&other, b"other").unwrap();
    let err = move_entry(&renamed, &other).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read(&other).unwrap(), b"other");

    // Long paths.
    let mut deep = dir.path().to_path_buf();
    for i in 0..6 {
        deep.push(format!("{i}-{}", "d".repeat(50)));
    }
    std::fs::create_dir_all(&deep).unwrap();
    let long = deep.join("a.pdf");
    assert!(long.as_os_str().len() > 300);
    std::fs::write(&long, b"%PDF").unwrap();
    let real_long = canonical(&long).unwrap();
    assert!(!real_long.to_string_lossy().starts_with(r"\\?\"));
    assert_eq!(std::fs::read(&real_long).unwrap(), b"%PDF");
    let moved_long = deep.join("b.pdf");
    move_entry(&real_long, &moved_long).unwrap();
    assert!(moved_long.is_file());

    // The hidden attribute hides.
    let secret = dir.path().join("secret.pdf");
    std::fs::write(&secret, b"").unwrap();
    assert!(!is_hidden_path(&secret));
    set_hidden(&secret);
    assert!(is_hidden_path(&secret));
    assert!(is_hidden(
        &secret,
        &std::fs::symlink_metadata(&secret).unwrap()
    ));
}

/// Sets the hidden attribute (test only; the app never sets attributes).
#[cfg(windows)]
fn set_hidden(path: &Path) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_HIDDEN, GetFileAttributesW, SetFileAttributesW,
    };
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: a NUL-terminated path.
    let attrs = unsafe { GetFileAttributesW(wide.as_ptr()) };
    // SAFETY: as above.
    assert_ne!(
        unsafe { SetFileAttributesW(wide.as_ptr(), attrs | FILE_ATTRIBUTE_HIDDEN) },
        0
    );
}
