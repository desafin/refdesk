use super::*;
use crate::store::atomic::bad_path;
use std::fs;

fn load_str(text: &str) -> Config {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    fs::write(&path, text).unwrap();
    Config::load(&path)
}

#[test]
fn defaults_are_as_specified() {
    let c = Config::default();
    assert_eq!(c.theme, Theme::System);
    assert_eq!(c.language, Language::Auto);
    assert!(c.restore_session);
    assert_eq!(c.default_zoom, DefaultZoom::FitWidth);
    assert_eq!(c.texture_cache_mb, 2048);
    assert_eq!(c.capture.scale, 2.0);
    assert!(!c.capture.always_save);
    assert_eq!(c.capture.dir, None);
    assert!(c.keys.is_empty());
}

#[test]
fn roundtrip_save_and_load() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config/config.toml");
    let mut c = Config {
        theme: Theme::Dark,
        language: Language::Ko,
        restore_session: false,
        default_zoom: DefaultZoom::Percent(133.3),
        texture_cache_mb: 512,
        ..Config::default()
    };
    c.capture = CaptureConfig {
        scale: 3.0,
        always_save: true,
        dir: Some(PathBuf::from("/tmp/shots")),
        format: CaptureFormat::Jpeg,
        jpeg_quality: 75,
    };
    c.keys.insert("find".into(), "Ctrl+F".into());
    c.keys.insert("quick_open".into(), "Ctrl+P".into());
    c.save(&path).unwrap();
    assert_eq!(Config::load(&path), c);
    assert!(!bad_path(&path).exists());
}

#[test]
fn default_config_roundtrips() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    Config::default().save(&path).unwrap();
    assert_eq!(Config::load(&path), Config::default());
}

#[test]
fn empty_and_missing_files_give_all_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    assert_eq!(Config::load(&path), Config::default());
    fs::write(&path, "").unwrap();
    assert_eq!(Config::load(&path), Config::default());
    assert!(!bad_path(&path).exists());
}

#[test]
fn invalid_toml_gives_defaults_and_a_bad_copy() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let junk = b"theme = = =\n[[[";
    fs::write(&path, junk).unwrap();
    assert_eq!(Config::load(&path), Config::default());
    assert_eq!(fs::read(bad_path(&path)).unwrap(), junk);
    assert!(!path.exists());
}

#[test]
fn only_the_wrong_values_fall_back() {
    let c = load_str(
        r#"
            theme = "neon"
            language = "ko"
            restore_session = "yes"
            default_zoom = "huge"
            texture_cache_mb = -5

            [capture]
            scale = -1.0
            always_save = true
            dir = 12

            [keys]
            find = "Ctrl+F"
            bad = 3
            "#,
    );
    let d = Config::default();
    assert_eq!(c.theme, d.theme);
    assert_eq!(c.language, Language::Ko);
    assert_eq!(c.restore_session, d.restore_session);
    assert_eq!(c.default_zoom, d.default_zoom);
    assert_eq!(c.texture_cache_mb, d.texture_cache_mb);
    assert_eq!(c.capture.scale, d.capture.scale);
    assert!(c.capture.always_save);
    assert_eq!(c.capture.dir, None);
    assert_eq!(c.keys.len(), 1);
    assert_eq!(c.keys["find"], "Ctrl+F");
}

#[test]
fn wrongly_typed_tables_fall_back() {
    let c = load_str("theme = \"dark\"\ncapture = 5\nkeys = \"x\"\n");
    assert_eq!(c.theme, Theme::Dark);
    assert_eq!(c.capture, CaptureConfig::default());
    assert!(c.keys.is_empty());
}

#[test]
fn unknown_keys_are_ignored_and_higher_version_is_read() {
    let c = load_str("version = 42\nfuture_option = true\ntheme = \"light\"\n[new_table]\nx = 1\n");
    assert_eq!(c.theme, Theme::Light);
    assert!(c.restore_session);
}

#[test]
fn default_zoom_accepts_three_forms() {
    assert_eq!(
        load_str("default_zoom = \"fit-width\"").default_zoom,
        DefaultZoom::FitWidth
    );
    assert_eq!(
        load_str("default_zoom = \"fit-page\"").default_zoom,
        DefaultZoom::FitPage
    );
    assert_eq!(
        load_str("default_zoom = 125").default_zoom,
        DefaultZoom::Percent(125.0)
    );
    assert_eq!(
        load_str("default_zoom = 87.5").default_zoom,
        DefaultZoom::Percent(87.5)
    );
    assert_eq!(
        load_str("default_zoom = \"150%\"").default_zoom,
        DefaultZoom::Percent(150.0)
    );
}

#[test]
fn default_zoom_out_of_range_falls_back() {
    for text in [
        "default_zoom = 0",
        "default_zoom = -50",
        "default_zoom = 100000",
    ] {
        assert_eq!(load_str(text).default_zoom, DefaultZoom::FitWidth, "{text}");
    }
}

#[test]
fn default_zoom_converts_to_zoom_mode() {
    assert_eq!(DefaultZoom::FitWidth.to_zoom_mode(), ZoomMode::FitWidth);
    assert_eq!(DefaultZoom::FitPage.to_zoom_mode(), ZoomMode::FitPage);
    assert_eq!(
        DefaultZoom::Percent(150.0).to_zoom_mode(),
        ZoomMode::Custom(1.5)
    );
    assert_eq!(
        DefaultZoom::Percent(100.0).to_zoom_mode(),
        ZoomMode::Custom(1.0)
    );
}

#[test]
fn keys_table_is_read() {
    let c = load_str("[keys]\nfind = \"Ctrl+F\"\n\"toc.toggle\" = \"F9\"\n");
    assert_eq!(c.keys.len(), 2);
    assert_eq!(c.keys["toc.toggle"], "F9");
}

#[test]
fn capture_scale_accepts_an_integer() {
    assert_eq!(load_str("[capture]\nscale = 3\n").capture.scale, 3.0);
}

#[test]
fn capture_dir_falls_back_to_the_paths_default() {
    let paths = Paths::under(Path::new("/r"));
    let mut c = Config::default();
    assert_eq!(c.capture_dir(&paths), PathBuf::from("/r/captures"));
    c.capture.dir = Some(PathBuf::from("/custom"));
    assert_eq!(c.capture_dir(&paths), PathBuf::from("/custom"));
}

fn capture_notes(text: &str) -> (CaptureConfig, Vec<String>) {
    let table: toml::Table = toml::from_str(text).unwrap();
    let mut notes = Vec::new();
    let config = Config::from_table(&table, &mut notes);
    (config.capture, notes)
}

#[test]
fn the_capture_format_and_jpeg_quality_are_read() {
    let (c, notes) = capture_notes("");
    assert_eq!((c.format, c.jpeg_quality), (CaptureFormat::Png, 90));
    assert!(notes.is_empty());
    let (c, notes) = capture_notes("[capture]\nformat = \"jpeg\"\njpeg_quality = 70\n");
    assert_eq!((c.format, c.jpeg_quality), (CaptureFormat::Jpeg, 70));
    assert!(notes.is_empty(), "{notes:?}");
    for edge in [1, 100] {
        let (c, _) = capture_notes(&format!("[capture]\njpeg_quality = {edge}\n"));
        assert_eq!(c.jpeg_quality, edge);
    }
    assert_eq!(CaptureFormat::Png.extension(), "png");
    assert_eq!(CaptureFormat::Jpeg.extension(), "jpg");
}

#[test]
fn a_jpeg_quality_out_of_range_gives_ninety_and_one_note() {
    for bad in ["0", "101", "-5", "90.5", "\"high\"", "1000000000000"] {
        let text = format!("[capture]\nformat = \"jpeg\"\njpeg_quality = {bad}\nscale = 3\n");
        let (c, notes) = capture_notes(&text);
        assert_eq!(c.jpeg_quality, DEFAULT_JPEG_QUALITY, "{bad}");
        assert_eq!(notes.len(), 1, "{bad}: {notes:?}");
        assert!(notes[0].contains("jpeg_quality"), "{notes:?}");
        // The rest of the table is kept.
        assert_eq!((c.format, c.scale), (CaptureFormat::Jpeg, 3.0));
    }
    // An unknown format takes the default, with its own note.
    let (c, notes) = capture_notes("[capture]\nformat = \"gif\"\n");
    assert_eq!(c.format, CaptureFormat::Png);
    assert_eq!(notes.len(), 1, "{notes:?}");
}

#[test]
fn translate_defaults() {
    let t = Config::default().translate;
    assert_eq!(t.backend, TranslateBackendKind::Ollama);
    assert_eq!(t.endpoint, None);
    assert_eq!(t.endpoint(), "http://127.0.0.1:11434");
    assert_eq!(t.model, "translategemma:4b");
    assert_eq!(t.api_key_env, None);
    assert!(t.offline_fallback);
    assert_eq!(t.fallback_model, DEFAULT_FALLBACK_MODEL);
    assert_eq!(t.target, "ko");
    assert_eq!(t.keep_alive_minutes, 30);
    assert!(t.word_with_sentence);
    assert_eq!(t.passage_prompt, None);
    assert_eq!(t.word_prompt, None);
    assert_eq!(load_str("[translate]\n").translate, t);
}

#[test]
fn translate_items_are_read() {
    let c = load_str(
        r#"
            [translate]
            backend = "openai"
            endpoint = "http://192.168.0.5:8080/"
            model = "qwen2.5:7b"
            api_key_env = "SERVICE_API_KEY"
            offline_fallback = false
            fallback_model = "local.gguf"
            target = "JA"
            keep_alive_minutes = 5
            word_with_sentence = false
            passage_prompt = "To {target}: {text}"
            word_prompt = "{word} in {sentence}"
            "#,
    );
    let t = c.translate;
    assert_eq!(t.backend, TranslateBackendKind::OpenAi);
    assert_eq!(t.endpoint.as_deref(), Some("http://192.168.0.5:8080/"));
    assert_eq!(t.endpoint(), "http://192.168.0.5:8080");
    assert_eq!(t.model, "qwen2.5:7b");
    assert_eq!(t.api_key_env.as_deref(), Some("SERVICE_API_KEY"));
    assert!(!t.offline_fallback);
    assert_eq!(t.fallback_model, "local.gguf");
    assert_eq!(t.target, "ja");
    assert_eq!(t.keep_alive_minutes, 5);
    assert!(!t.word_with_sentence);
    assert_eq!(t.passage_prompt.as_deref(), Some("To {target}: {text}"));
    assert_eq!(t.word_prompt.as_deref(), Some("{word} in {sentence}"));
}

#[test]
fn the_openai_backend_has_its_own_default_address() {
    let t = load_str("[translate]\nbackend = \"openai\"\n").translate;
    assert_eq!(t.endpoint(), "http://127.0.0.1:8080");
    let t = load_str("[translate]\nbackend = \"OpenAI\"\n").translate;
    assert_eq!(t.backend, TranslateBackendKind::OpenAi);
}

#[test]
fn https_endpoints_are_accepted() {
    let t =
        load_str("[translate]\nbackend = \"openai\"\nendpoint = \"https://api.example.test/v1\"\n")
            .translate;
    assert_eq!(t.endpoint(), "https://api.example.test/v1");
}

#[test]
fn wrong_translate_values_fall_back_one_by_one() {
    let c = load_str(
        r#"
            theme = "dark"
            [translate]
            backend = "llamafile"
            endpoint = "ftp://x"
            model = "  "
            target = ""
            keep_alive_minutes = 0
            word_with_sentence = "yes"
            passage_prompt = "no placeholder"
            word_prompt = "uses {text} not word"
            "#,
    );
    assert_eq!(c.translate, TranslateConfig::default());
    assert_eq!(c.theme, Theme::Dark);
    let negative = load_str("[translate]\nkeep_alive_minutes = -3\nmodel = \"m\"\n");
    assert_eq!(negative.translate.keep_alive_minutes, 30);
    assert_eq!(negative.translate.model, "m");
    let not_table = load_str("translate = 3\ntexture_cache_mb = 7\n");
    assert_eq!(not_table.translate, TranslateConfig::default());
    assert_eq!(not_table.texture_cache_mb, 7);
}

#[test]
fn https_endpoint_is_accepted() {
    let t = load_str("[translate]\nendpoint = \"https://example.com\"\nmodel = \"m\"\n").translate;
    assert_eq!(t.endpoint.as_deref(), Some("https://example.com"));
    assert_eq!(t.endpoint(), "https://example.com");
    assert_eq!(t.model, "m");
    let t = load_str("[translate]\nendpoint = \"HTTP://localhost:1\"\n").translate;
    assert_eq!(t.endpoint(), "HTTP://localhost:1");
    let t = load_str("[translate]\nendpoint = \"http://\"\n").translate;
    assert_eq!(t.endpoint, None);
}

#[test]
fn translate_settings_roundtrip_through_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let c = Config {
        translate: TranslateConfig {
            backend: TranslateBackendKind::OpenAi,
            endpoint: Some("http://127.0.0.1:9000".into()),
            model: "x".into(),
            api_key_env: Some("SERVICE_API_KEY".into()),
            offline_fallback: false,
            fallback_model: "offline.gguf".into(),
            target: "de".into(),
            keep_alive_minutes: 3,
            word_with_sentence: false,
            passage_prompt: Some("{text}".into()),
            word_prompt: Some("{word}".into()),
            models_dir: Some("/m".into()),
            gpu_layers: GpuLayers::Count(20),
            threads: 6,
            context_tokens: 2048,
            pretranslate_on_battery: true,
        },
        ..Config::default()
    };
    c.save(&path).unwrap();
    assert_eq!(Config::load(&path), c);
    let all = Config {
        translate: TranslateConfig {
            backend: TranslateBackendKind::Embedded,
            ..TranslateConfig::default()
        },
        ..Config::default()
    };
    all.save(&path).unwrap();
    assert_eq!(Config::load(&path), all);
}

#[test]
fn embedded_translate_defaults() {
    let t = Config::default().translate;
    assert_eq!(t.models_dir, None);
    assert_eq!(t.gpu_layers, GpuLayers::All);
    assert_eq!(t.threads, 0);
    assert_eq!(t.context_tokens, 4096);
    let paths = Paths::under(Path::new("/r"));
    assert_eq!(t.models_dir_or(&paths), PathBuf::from("/r/data/models"));
}

#[test]
fn embedded_translate_items_are_read() {
    let t = load_str(
        r#"
            [translate]
            backend = "embedded"
            models_dir = "/home/u/models"
            model = "translategemma-4b-it.Q4_K_M"
            gpu_layers = 0
            threads = 12
            context_tokens = 8192
            "#,
    )
    .translate;
    assert_eq!(t.backend, TranslateBackendKind::Embedded);
    assert_eq!(t.backend.name(), "embedded");
    assert_eq!(t.endpoint(), "in-process");
    assert_eq!(t.models_dir, Some(PathBuf::from("/home/u/models")));
    let paths = Paths::under(Path::new("/r"));
    assert_eq!(t.models_dir_or(&paths), PathBuf::from("/home/u/models"));
    assert_eq!(t.model, "translategemma-4b-it.Q4_K_M");
    assert_eq!(t.gpu_layers, GpuLayers::Count(0));
    assert_eq!(t.threads, 12);
    assert_eq!(t.context_tokens, 8192);

    let t = load_str("[translate]\nbackend = \"Embedded\"\ngpu_layers = \"ALL\"\n").translate;
    assert_eq!(t.backend, TranslateBackendKind::Embedded);
    assert_eq!(t.gpu_layers, GpuLayers::All);
    let t = load_str("[translate]\ngpu_layers = 24\n").translate;
    assert_eq!(t.gpu_layers, GpuLayers::Count(24));
}

#[test]
fn wrong_embedded_values_fall_back_one_by_one() {
    let t = load_str(
        r#"
            [translate]
            backend = "embedded"
            models_dir = ""
            gpu_layers = "most"
            threads = -2
            context_tokens = 10
            target = "ja"
            "#,
    )
    .translate;
    assert_eq!(t.backend, TranslateBackendKind::Embedded);
    assert_eq!(t.target, "ja");
    assert_eq!(t.models_dir, None);
    assert_eq!(t.gpu_layers, GpuLayers::All);
    assert_eq!(t.threads, 0);
    assert_eq!(t.context_tokens, 4096);
    for bad in [
        "gpu_layers = -1",
        "gpu_layers = 1.5",
        "gpu_layers = true",
        "threads = \"many\"",
        "context_tokens = 999999999",
        "context_tokens = \"big\"",
        "models_dir = 3",
    ] {
        let t = load_str(&format!("[translate]\nmodel = \"m\"\n{bad}\n")).translate;
        assert_eq!(
            t,
            TranslateConfig {
                model: "m".into(),
                ..TranslateConfig::default()
            },
            "{bad}"
        );
    }
}
