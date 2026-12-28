use super::*;

fn shutdown_budget(repository: ConfigRepository) -> crate::server::TransportLimits {
    RuntimeConfig::from_repository(repository)
        .unwrap()
        .into_parts()
        .server
        .limits
}

fn rejected(path: &str, value: &str) -> String {
    let repository = ConfigLoader::testing()
        .with_override(path, value)
        .unwrap()
        .load()
        .unwrap();
    RuntimeConfig::from_repository(repository)
        .err()
        .unwrap_or_else(|| panic!("{path}={value} must be rejected"))
        .to_string()
}

#[test]
fn shutdown_defaults_match_expected_windows() {
    let budget = shutdown_budget(ConfigLoader::testing().load().unwrap()).shutdown;
    assert_eq!(budget.drain_delay, Duration::from_secs(5));
    assert_eq!(budget.timeout, crate::plugin::PLUGIN_SHUTDOWN_DEADLINE);
    assert_eq!(budget.http_drain, Duration::from_secs(5));
    assert_eq!(budget.connection_drain, Duration::from_secs(3));
    assert_eq!(budget.task_drain, Duration::from_secs(3));
}

#[test]
fn shutdown_windows_layer_defaults_file_and_env() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/server.toml"),
        "[shutdown]\ndrain_delay = \"90s\"\ntimeout = \"45s\"\nhttp_drain = \"20s\"\nconnection_drain = \"15s\"\ntask_drain = \"10s\"\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join(".env"),
        "KXED__SERVER__SHUTDOWN__TIMEOUT=60s\nKXED__SERVER__SHUTDOWN__TASK_DRAIN=25s\n",
    )
    .unwrap();

    let file = shutdown_budget(
        ConfigLoader::testing()
            .root(root.path())
            .read_files(true)
            .load()
            .unwrap(),
    )
    .shutdown;
    assert_eq!(file.drain_delay, Duration::from_secs(90));
    assert_eq!(file.timeout, Duration::from_secs(45));
    assert_eq!(file.http_drain, Duration::from_secs(20));
    assert_eq!(file.connection_drain, Duration::from_secs(15));
    assert_eq!(file.task_drain, Duration::from_secs(10));

    let env = shutdown_budget(
        ConfigLoader::testing()
            .root(root.path())
            .read_files(true)
            .read_dotenv(true)
            .load()
            .unwrap(),
    )
    .shutdown;
    assert_eq!(env.timeout, Duration::from_secs(60));
    assert_eq!(env.task_drain, Duration::from_secs(25));
    assert_eq!(env.http_drain, Duration::from_secs(20));
}

#[test]
fn shutdown_boundaries_accept_limits_and_reject_out_of_range() {
    let lower = ConfigLoader::testing()
        .with_override("server.shutdown.drain_delay", "0s")
        .unwrap()
        .with_override("server.shutdown.timeout", "1s")
        .unwrap()
        .with_override("server.shutdown.http_drain", "100ms")
        .unwrap()
        .with_override("server.shutdown.connection_drain", "0s")
        .unwrap()
        .with_override("server.shutdown.task_drain", "0s")
        .unwrap()
        .load()
        .unwrap();
    let lower = shutdown_budget(lower).shutdown;
    assert_eq!(lower.drain_delay, Duration::ZERO);
    assert_eq!(lower.timeout, Duration::from_secs(1));
    assert_eq!(lower.http_drain, Duration::from_millis(100));
    assert_eq!(lower.connection_drain, Duration::ZERO);
    assert_eq!(lower.task_drain, Duration::ZERO);

    let upper = ConfigLoader::testing()
        .with_override("server.shutdown.drain_delay", "120s")
        .unwrap()
        .with_override("server.shutdown.timeout", "300s")
        .unwrap()
        .with_override("server.shutdown.http_drain", "300s")
        .unwrap()
        .with_override("server.shutdown.connection_drain", "300s")
        .unwrap()
        .with_override("server.shutdown.task_drain", "300s")
        .unwrap()
        .load()
        .unwrap();
    let upper = shutdown_budget(upper).shutdown;
    assert_eq!(upper.drain_delay, Duration::from_secs(120));
    assert_eq!(upper.timeout, Duration::from_secs(300));
    assert_eq!(upper.http_drain, Duration::from_secs(300));
    assert_eq!(upper.connection_drain, Duration::from_secs(300));
    assert_eq!(upper.task_drain, Duration::from_secs(300));

    for (path, value, key) in [
        (
            "server.shutdown.drain_delay",
            "121s",
            "shutdown.drain_delay",
        ),
        ("server.shutdown.timeout", "999ms", "shutdown.timeout"),
        ("server.shutdown.timeout", "301s", "shutdown.timeout"),
        ("server.shutdown.http_drain", "50ms", "shutdown.http_drain"),
        ("server.shutdown.http_drain", "301s", "shutdown.http_drain"),
        (
            "server.shutdown.connection_drain",
            "301s",
            "shutdown.connection_drain",
        ),
        ("server.shutdown.task_drain", "301s", "shutdown.task_drain"),
    ] {
        let error = rejected(path, value);
        assert!(error.contains(key), "{path}: {error}");
        assert!(!error.contains(value), "{path}: {error}");
    }
    assert!(rejected("server.shutdown.timeout", "0s").contains("shutdown.timeout"));
}

#[test]
fn residents_window_scales_with_shutdown_timeout() {
    // residents 停机窗口随 server.shutdown.timeout 放大，20s 加 5s 的超时组合可以通过校验。
    let expanded = ConfigLoader::testing()
        .with_override("server.shutdown.timeout", "60s")
        .unwrap()
        .with_override("residents.call_timeout", "20s")
        .unwrap()
        .with_override("residents.deactivate_timeout", "5s")
        .unwrap()
        .load()
        .unwrap();
    let resident = RuntimeConfig::from_repository(expanded)
        .unwrap()
        .into_parts()
        .resident;
    assert_eq!(resident.call_timeout, Duration::from_secs(20));
    assert_eq!(resident.deactivate_timeout, Duration::from_secs(5));

    // 超出扩容后停机窗口 80%（48s）仍 fail-closed。
    let overflow = ConfigLoader::testing()
        .with_override("server.shutdown.timeout", "60s")
        .unwrap()
        .with_override("residents.call_timeout", "45s")
        .unwrap()
        .with_override("residents.deactivate_timeout", "5s")
        .unwrap()
        .load()
        .unwrap();
    let message = RuntimeConfig::from_repository(overflow)
        .err()
        .expect("exceeding 80% of 60s window must fail")
        .to_string();
    assert!(
        message.contains("must not exceed 48s"),
        "unexpected error: {message}"
    );
    assert!(message.contains("1m shutdown window"), "{message}");

    // 调短 server.shutdown.timeout 不误伤默认 residents 配置。
    let shortened = ConfigLoader::testing()
        .with_override("server.shutdown.timeout", "2s")
        .unwrap()
        .load()
        .unwrap();
    assert!(RuntimeConfig::from_repository(shortened).is_ok());
}
