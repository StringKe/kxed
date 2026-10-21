use kxed::logging::{LogFormat, Logging, LoggingError};

/// 全局 subscriber 每个进程只能装一次；nextest 让每个测试独占进程，这里在同一个测试里先装再重复装。
#[test]
fn logging_installs_once_per_process() {
    let guard = Logging::new().filter("info").init().expect("first install");
    assert_eq!(guard.line_drop_total(), 0);
    assert_eq!(guard.drop_counter().line_drop_total(), 0);
    tracing::info!(target: "kxed::tests", "logging installed");

    let again = Logging::new().init();
    assert!(
        matches!(again, Err(LoggingError::AlreadyInstalled)),
        "{:?}",
        again.err()
    );
}

#[test]
fn an_invalid_filter_is_rejected_instead_of_falling_back() {
    let error = Logging::new()
        .filter("kxed=[")
        .init()
        .err()
        .expect("invalid filter");
    assert!(
        matches!(error, LoggingError::InvalidFilter { .. }),
        "{error:?}"
    );
    assert!(std::error::Error::source(&error).is_some());
}

#[test]
fn log_formats_parse_only_text_and_json() {
    assert_eq!("json".parse::<LogFormat>().unwrap(), LogFormat::Json);
    assert_eq!("text".parse::<LogFormat>().unwrap(), LogFormat::Text);
    let error = "yaml".parse::<LogFormat>().unwrap_err();
    assert!(
        matches!(&error, LoggingError::InvalidFormat(format) if format == "yaml"),
        "{error:?}"
    );
    assert!(
        error.to_string().contains("\"text\" or \"json\""),
        "{error}"
    );
}
