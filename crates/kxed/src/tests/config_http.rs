use super::*;

fn http_timeouts(repository: ConfigRepository) -> HttpTimeouts {
    RuntimeConfig::from_repository(repository)
        .unwrap()
        .into_parts()
        .server
        .limits
        .http_timeouts
}

#[test]
fn http_io_deadlines_default_to_the_documented_values() {
    let repository = ConfigLoader::testing().load().unwrap();
    assert_eq!(http_timeouts(repository), HttpTimeouts::DEFAULT);
}

#[test]
fn http_io_deadlines_layer_defaults_file_and_env() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/server.toml"),
        "[http]\nbody_idle_timeout = \"10s\"\nwrite_idle_timeout = \"20s\"\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join(".env"),
        "KXED__SERVER__HTTP__WRITE_IDLE_TIMEOUT=45s\nKXED__SERVER__HTTP__HANDLER_TIMEOUT=2s\n",
    )
    .unwrap();

    let with_file = ConfigLoader::testing()
        .root(root.path())
        .read_files(true)
        .load()
        .unwrap();
    let file = http_timeouts(with_file);
    assert_eq!(file.body_idle, Duration::from_secs(10));
    assert_eq!(file.body_total, HttpTimeouts::DEFAULT.body_total);
    assert_eq!(file.write_idle, Duration::from_secs(20));
    assert_eq!(file.handler, Duration::from_secs(30));

    let with_env = ConfigLoader::testing()
        .root(root.path())
        .read_files(true)
        .read_dotenv(true)
        .load()
        .unwrap();
    let env = http_timeouts(with_env);
    assert_eq!(env.body_idle, Duration::from_secs(10));
    assert_eq!(env.write_idle, Duration::from_secs(45));
    assert_eq!(env.handler, Duration::from_secs(2));
}

#[test]
fn http_io_deadlines_outside_their_range_fail_closed() {
    for (path, value) in [
        ("server.http.body_idle_timeout", "0ms"),
        ("server.http.body_timeout", "0ms"),
        ("server.http.write_idle_timeout", "0ms"),
        ("server.http.handler_timeout", "0ms"),
        ("server.http.body_timeout", "3601s"),
        ("server.http.write_idle_timeout", "3601s"),
        ("server.http.handler_timeout", "3601s"),
        // 空闲时限大于总时限时空闲时限永远不会先触发，配置自相矛盾。
        ("server.http.body_idle_timeout", "301s"),
    ] {
        let repository = ConfigLoader::testing()
            .with_override(path, value)
            .unwrap()
            .load()
            .unwrap();
        let error = RuntimeConfig::from_repository(repository)
            .err()
            .unwrap_or_else(|| panic!("{path} = {value} must be rejected"));
        assert!(!error.to_string().contains(value), "{error}");
    }
}
