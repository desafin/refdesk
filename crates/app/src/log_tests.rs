use super::*;
use log::{Level, LevelFilter, Log, Metadata};

#[test]
fn log_level_comes_from_the_variable_with_warn_as_default() {
    assert_eq!(log_level(None), LevelFilter::Warn);
    assert_eq!(log_level(Some("error")), LevelFilter::Error);
    assert_eq!(log_level(Some("warn")), LevelFilter::Warn);
    assert_eq!(log_level(Some("INFO")), LevelFilter::Info);
    assert_eq!(log_level(Some(" debug ")), LevelFilter::Debug);
    assert_eq!(log_level(Some("trace?")), LevelFilter::Warn);
    assert_eq!(log_level(Some("")), LevelFilter::Warn);
}

#[test]
fn other_crates_are_capped_at_warn() {
    let logger = StderrLogger {
        level: LevelFilter::Debug,
    };
    let meta = |level, target| Metadata::builder().level(level).target(target).build();
    assert!(logger.enabled(&meta(Level::Debug, "refdesk::action")));
    assert!(logger.enabled(&meta(Level::Debug, "refdesk_core::engine")));
    assert!(!logger.enabled(&meta(Level::Info, "wgpu_core")));
    assert!(logger.enabled(&meta(Level::Warn, "eframe")));
    let quiet = StderrLogger {
        level: LevelFilter::Error,
    };
    assert!(!quiet.enabled(&meta(Level::Warn, "refdesk::app")));
}
