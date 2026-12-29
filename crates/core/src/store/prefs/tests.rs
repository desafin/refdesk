use super::*;
use crate::store::atomic::bad_path;
use crate::store::paths::Paths;
use std::fs;

fn prefs_with(speed: Option<f32>) -> Prefs {
    Prefs {
        scroll_speed: speed,
        ..Prefs::default()
    }
}

#[test]
fn prefs_file_is_in_the_state_dir() {
    let paths = Paths::under(Path::new("/r"));
    assert_eq!(
        paths.prefs_file(),
        std::path::PathBuf::from("/r/state/prefs.json")
    );
}

#[test]
fn prefs_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state/prefs.json");
    let prefs = prefs_with(Some(3.0));
    prefs.save(&path).unwrap();
    assert_eq!(Prefs::load(&path), prefs);
    assert!(!bad_path(&path).exists());
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("\"version\""), "{text}");
}

#[test]
fn an_unset_value_is_not_written_and_reads_back_unset() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("prefs.json");
    Prefs::default().save(&path).unwrap();
    assert!(!fs::read_to_string(&path).unwrap().contains("scroll_speed"));
    assert_eq!(Prefs::load(&path), Prefs::default());
}

#[test]
fn a_missing_or_empty_file_gives_the_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("prefs.json");
    assert_eq!(Prefs::load(&path), Prefs::default());
    fs::write(&path, "  \n").unwrap();
    assert_eq!(Prefs::load(&path), Prefs::default());
    assert!(!bad_path(&path).exists());
}

#[test]
fn a_damaged_file_gives_the_defaults_and_a_bad_copy() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("prefs.json");
    let junk = b"{ \"scroll_speed\": ";
    fs::write(&path, junk).unwrap();
    assert_eq!(Prefs::load(&path), Prefs::default());
    assert_eq!(fs::read(bad_path(&path)).unwrap(), junk);
    assert!(!path.exists());

    // Valid JSON that is not an object is damaged too.
    fs::write(&path, "[1, 2]").unwrap();
    assert_eq!(Prefs::load(&path), Prefs::default());
    assert!(!path.exists());
}

#[test]
fn unknown_fields_are_ignored_and_a_wrong_type_is_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("prefs.json");
    fs::write(
        &path,
        r#"{"version": 1, "future_thing": {"a": 1}, "scroll_speed": 4}"#,
    )
    .unwrap();
    assert_eq!(Prefs::load(&path), prefs_with(Some(4.0)));
    fs::write(&path, r#"{"scroll_speed": "fast"}"#).unwrap();
    assert_eq!(Prefs::load(&path), Prefs::default());
    assert!(!bad_path(&path).exists());
}

#[test]
fn a_missing_field_takes_its_default() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("prefs.json");
    fs::write(&path, "{}").unwrap();
    assert_eq!(Prefs::load(&path), Prefs::default());
}

#[test]
fn theme_and_page_colours_roundtrip_and_win_over_the_config() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("prefs.json");
    let prefs = Prefs {
        theme: Some(Theme::Light),
        page_colors: Some(PageColorsPref::FollowTheme),
        ..Prefs::default()
    };
    prefs.save(&path).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("\"theme\": \"light\""), "{text}");
    assert!(text.contains("\"page_colors\": \"follow_theme\""), "{text}");
    let back = Prefs::load(&path);
    assert_eq!(back, prefs);
    let config = Config {
        theme: Theme::Dark,
        ..Config::default()
    };
    assert_eq!(effective_theme(&back, &config), Theme::Light);
    assert_eq!(effective_theme(&Prefs::default(), &config), Theme::Dark);
}

#[test]
fn a_file_without_theme_or_page_colours_reads_and_unknown_values_are_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("prefs.json");
    fs::write(&path, r#"{"version": 1, "scroll_speed": 3}"#).unwrap();
    let p = Prefs::load(&path);
    assert_eq!(
        (p.theme, p.page_colors, p.scroll_speed),
        (None, None, Some(3.0))
    );
    fs::write(
        &path,
        r#"{"theme": "neon", "page_colors": 5, "scroll_speed": 2}"#,
    )
    .unwrap();
    let p = Prefs::load(&path);
    assert_eq!(
        (p.theme, p.page_colors, p.scroll_speed),
        (None, None, Some(2.0))
    );
    assert!(!bad_path(&path).exists());
    Prefs::default().save(&path).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(
        !text.contains("theme") && !text.contains("page_colors"),
        "{text}"
    );
}

#[test]
fn the_markdown_line_length_comes_from_the_menu_then_the_config() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("prefs.json");
    assert_eq!(Config::default().markdown_line_length, MdLineLength::Normal);
    assert_eq!(
        config_from("markdown_line_length = \"wide\"\n").markdown_line_length,
        MdLineLength::Wide
    );
    // An unknown value takes the default; the rest of the file is kept.
    let c = config_from("markdown_line_length = \"huge\"\nscroll_speed = 3.0\n");
    assert_eq!(
        (c.markdown_line_length, c.scroll_speed),
        (MdLineLength::Normal, 3.0)
    );
    let prefs = Prefs {
        markdown_line_length: Some(MdLineLength::Narrow),
        ..Prefs::default()
    };
    prefs.save(&path).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(
        text.contains("\"markdown_line_length\": \"narrow\""),
        "{text}"
    );
    let back = Prefs::load(&path);
    assert_eq!(back, prefs);
    let config = Config {
        markdown_line_length: MdLineLength::Wide,
        ..Config::default()
    };
    assert_eq!(
        effective_markdown_line_length(&back, &config),
        MdLineLength::Narrow
    );
    assert_eq!(
        effective_markdown_line_length(&Prefs::default(), &config),
        MdLineLength::Wide
    );
    fs::write(&path, r#"{"markdown_line_length": "tiny"}"#).unwrap();
    assert_eq!(Prefs::load(&path).markdown_line_length, None);
}

#[test]
fn the_capture_format_comes_from_the_menu_then_the_config() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("prefs.json");
    let config = config_from("[capture]\nformat = \"jpeg\"\n");
    assert_eq!(
        effective_capture_format(&Prefs::default(), &Config::default()),
        CaptureFormat::Png
    );
    assert_eq!(
        effective_capture_format(&Prefs::default(), &config),
        CaptureFormat::Jpeg
    );
    let prefs = Prefs {
        capture_format: Some(CaptureFormat::Png),
        ..Prefs::default()
    };
    prefs.save(&path).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("\"capture_format\": \"png\""), "{text}");
    let back = Prefs::load(&path);
    assert_eq!(back, prefs);
    assert_eq!(effective_capture_format(&back, &config), CaptureFormat::Png);
    // An unknown value is dropped; the rest of the file is kept.
    fs::write(&path, r#"{"capture_format": "gif", "scroll_speed": 3.0}"#).unwrap();
    let back = Prefs::load(&path);
    assert_eq!((back.capture_format, back.scroll_speed), (None, Some(3.0)));
    // Not written while unset.
    Prefs::default().save(&path).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(!text.contains("capture"), "{text}");
}

#[test]
fn the_capture_folder_comes_from_the_menu_then_the_config_then_the_default() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("prefs.json");
    let paths = Paths::under(&dir.path().join("root"));
    let mut config = Config::default();
    let prefs = Prefs::default();
    assert_eq!(
        effective_capture_dir(&prefs, &config, &paths),
        paths.capture_dir
    );
    let configured = dir.path().join("from-config");
    config.capture.dir = Some(configured.clone());
    assert_eq!(effective_capture_dir(&prefs, &config, &paths), configured);
    let picked = dir.path().join("picked 폴더");
    let prefs = Prefs {
        capture_dir: Some(picked.clone()),
        ..Prefs::default()
    };
    assert_eq!(effective_capture_dir(&prefs, &config, &paths), picked);
    prefs.save(&path).unwrap();
    let back = Prefs::load(&path);
    assert_eq!(back, prefs);
    assert_eq!(effective_capture_dir(&back, &config, &paths), picked);
    // An empty or wrong value is dropped.
    for bad in [r#"{"capture_dir": ""}"#, r#"{"capture_dir": 5}"#] {
        fs::write(&path, bad).unwrap();
        assert_eq!(Prefs::load(&path).capture_dir, None, "{bad}");
    }
}

#[test]
fn config_scroll_speed_defaults_to_two_and_a_half() {
    assert_eq!(Config::default().scroll_speed, 2.5);
    assert_eq!(DEFAULT_SCROLL_SPEED, 2.5);
}

fn config_from(text: &str) -> Config {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    fs::write(&path, text).unwrap();
    Config::load(&path)
}

#[test]
fn config_scroll_speed_is_read_and_bad_values_fall_back() {
    assert_eq!(config_from("scroll_speed = 4.0").scroll_speed, 4.0);
    assert_eq!(config_from("scroll_speed = 3").scroll_speed, 3.0);
    assert_eq!(config_from("scroll_speed = 0.25").scroll_speed, 0.25);
    assert_eq!(config_from("scroll_speed = 10.0").scroll_speed, 10.0);
    for bad in [
        "scroll_speed = 0.1",
        "scroll_speed = 11",
        "scroll_speed = -2",
        "scroll_speed = nan",
        "scroll_speed = inf",
        "scroll_speed = \"fast\"",
        "scroll_speed = true",
    ] {
        assert_eq!(config_from(bad).scroll_speed, 2.5, "{bad}");
    }
}

#[test]
fn a_bad_scroll_speed_does_not_affect_other_settings() {
    let c = config_from("scroll_speed = \"fast\"\ntheme = \"dark\"\ntexture_cache_mb = 99\n");
    assert_eq!(c.scroll_speed, 2.5);
    assert_eq!(c.theme, crate::store::config::Theme::Dark);
    assert_eq!(c.texture_cache_mb, 99);
}

#[test]
fn config_scroll_speed_roundtrips_through_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let c = Config {
        scroll_speed: 2.2,
        ..Config::default()
    };
    c.save(&path).unwrap();
    assert!(
        fs::read_to_string(&path)
            .unwrap()
            .contains("scroll_speed = 2.2\n")
    );
    assert_eq!(Config::load(&path), c);
}

#[test]
fn the_effective_speed_prefers_the_preference() {
    let config = Config {
        scroll_speed: 4.0,
        ..Config::default()
    };
    assert_eq!(effective_scroll_speed(&prefs_with(Some(1.5)), &config), 1.5);
    assert_eq!(effective_scroll_speed(&prefs_with(None), &config), 4.0);
    assert_eq!(
        effective_scroll_speed(&Prefs::default(), &Config::default()),
        2.5
    );
}

#[test]
fn the_effective_speed_is_limited_to_the_range() {
    let config = Config::default();
    assert_eq!(
        effective_scroll_speed(&prefs_with(Some(0.01)), &config),
        0.25
    );
    assert_eq!(
        effective_scroll_speed(&prefs_with(Some(99.0)), &config),
        10.0
    );
    assert_eq!(
        effective_scroll_speed(&prefs_with(Some(f32::NAN)), &config),
        2.5
    );
    // A config built in code with a bad value is limited too.
    let wild = Config {
        scroll_speed: 50.0,
        ..Config::default()
    };
    assert_eq!(effective_scroll_speed(&Prefs::default(), &wild), 10.0);
}

#[test]
fn stepping_moves_one_step_inside_the_list() {
    assert_eq!(step_scroll_speed(2.5, true), 3.0);
    assert_eq!(step_scroll_speed(2.5, false), 2.0);
    assert_eq!(step_scroll_speed(1.0, false), 0.5);
    assert_eq!(step_scroll_speed(5.0, true), 8.0);
}

#[test]
fn stepping_stays_at_the_ends() {
    assert_eq!(step_scroll_speed(8.0, true), 8.0);
    assert_eq!(step_scroll_speed(0.5, false), 0.5);
    // Beyond the list the value is kept rather than pulled back to the end.
    assert_eq!(step_scroll_speed(9.0, true), 9.0);
    assert_eq!(step_scroll_speed(0.3, false), 0.3);
}

#[test]
fn stepping_from_a_value_between_steps_goes_to_the_nearest_step_in_that_direction() {
    assert_eq!(step_scroll_speed(2.2, true), 2.5);
    assert_eq!(step_scroll_speed(2.2, false), 2.0);
    assert_eq!(step_scroll_speed(6.0, true), 8.0);
    assert_eq!(step_scroll_speed(6.0, false), 5.0);
    assert_eq!(step_scroll_speed(0.3, true), 0.5);
    assert_eq!(step_scroll_speed(9.0, false), 8.0);
}

#[test]
fn the_menu_marks_the_current_step() {
    let items = scroll_speed_menu(2.5);
    let speeds: Vec<f32> = items.iter().map(|i| i.speed).collect();
    assert_eq!(speeds, SCROLL_SPEED_STEPS.to_vec());
    let checked: Vec<f32> = items
        .iter()
        .filter(|i| i.checked)
        .map(|i| i.speed)
        .collect();
    assert_eq!(checked, vec![2.5]);
}

#[test]
fn the_menu_shows_a_value_that_is_not_a_step_as_one_more_row() {
    let items = scroll_speed_menu(2.2);
    assert_eq!(items.len(), SCROLL_SPEED_STEPS.len() + 1);
    let at = items.iter().position(|i| i.checked).unwrap();
    assert_eq!(items[at].speed, 2.2);
    assert_eq!(items[at - 1].speed, 2.0);
    assert_eq!(items[at + 1].speed, 2.5);
    assert_eq!(items.iter().filter(|i| i.checked).count(), 1);

    let low = scroll_speed_menu(0.3);
    assert_eq!(
        low[0],
        ScrollSpeedItem {
            speed: 0.3,
            checked: true
        }
    );
    let high = scroll_speed_menu(9.0);
    assert_eq!(
        high.last().copied(),
        Some(ScrollSpeedItem {
            speed: 9.0,
            checked: true
        })
    );
}

#[test]
fn labels_drop_needless_decimals() {
    assert_eq!(scroll_speed_label(2.5), "2.5×");
    assert_eq!(scroll_speed_label(1.0), "1×");
    assert_eq!(scroll_speed_label(0.25), "0.25×");
    assert_eq!(scroll_speed_label(8.0), "8×");
    assert_eq!(scroll_speed_label(10.0), "10×");
}

#[test]
fn line_scroll_speed_is_forty_times_the_multiplier() {
    assert_eq!(line_scroll_speed(3.0), 120.0);
    assert_eq!(line_scroll_speed(1.0), 40.0);
    assert_eq!(multiplier_of_line_scroll_speed(120.0), 3.0);
}

#[test]
fn translate_mode_and_model_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("prefs.json");
    let prefs = Prefs {
        translate_mode: Some(true),
        translate_model: Some("qwen2.5:7b".into()),
        ..Prefs::default()
    };
    prefs.save(&path).unwrap();
    assert_eq!(Prefs::load(&path), prefs);
    let off = Prefs {
        translate_mode: Some(false),
        ..Prefs::default()
    };
    off.save(&path).unwrap();
    assert_eq!(Prefs::load(&path), off);
}

#[test]
fn a_prefs_file_without_translate_fields_reads_as_before() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("prefs.json");
    fs::write(&path, r#"{"version": 1, "scroll_speed": 3.0}"#).unwrap();
    let prefs = Prefs::load(&path);
    assert_eq!(prefs.scroll_speed, Some(3.0));
    assert_eq!(prefs.translate_mode, None);
    assert_eq!(prefs.translate_model, None);
    assert!(!effective_translate_mode(&prefs));
    // Unset fields are not written.
    Prefs::default().save(&path).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(!text.contains("translate"), "{text}");
    // Wrong types are dropped.
    fs::write(&path, r#"{"translate_mode": "on", "translate_model": 5}"#).unwrap();
    assert_eq!(Prefs::load(&path), Prefs::default());
    fs::write(&path, r#"{"translate_model": "  "}"#).unwrap();
    assert_eq!(Prefs::load(&path).translate_model, None);
}

#[test]
fn the_picked_model_wins_over_the_config() {
    let config = TranslateConfig::default();
    let none = Prefs::default();
    assert_eq!(
        effective_translate_model(&none, &config),
        "translategemma:4b"
    );
    let picked = Prefs {
        translate_model: Some("qwen2.5:7b".into()),
        ..Prefs::default()
    };
    assert_eq!(effective_translate_model(&picked, &config), "qwen2.5:7b");
    let effective = effective_translate_config(&picked, &config);
    assert_eq!(effective.model, "qwen2.5:7b");
    assert_eq!(effective.endpoint(), config.endpoint());
    let blank = Prefs {
        translate_model: Some(" ".into()),
        ..Prefs::default()
    };
    assert_eq!(
        effective_translate_model(&blank, &config),
        "translategemma:4b"
    );
    assert!(effective_translate_mode(&Prefs {
        translate_mode: Some(true),
        ..Prefs::default()
    }));
}
