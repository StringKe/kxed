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

fn http_max_body_bytes(repository: ConfigRepository) -> usize {
    RuntimeConfig::from_repository(repository)
        .unwrap()
        .into_parts()
        .server
        .limits
        .http_max_body_bytes
}

#[test]
fn http_body_limit_layers_default_file_and_env() {
    assert_eq!(
        http_max_body_bytes(ConfigLoader::testing().load().unwrap()),
        2 * 1024 * 1024
    );
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/server.toml"),
        "[http]\nmax_body_bytes = 65536\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join(".env"),
        "KXED__SERVER__HTTP__MAX_BODY_BYTES=131072\n",
    )
    .unwrap();
    let loader = || ConfigLoader::testing().root(root.path()).read_files(true);

    assert_eq!(http_max_body_bytes(loader().load().unwrap()), 65_536);
    assert_eq!(
        http_max_body_bytes(loader().read_dotenv(true).load().unwrap()),
        131_072
    );
}

#[test]
fn http_body_limit_outside_its_range_fails_closed_without_echoing_the_value() {
    for value in [0, MAX_HTTP_BODY_LIMIT + 1] {
        let repository = ConfigLoader::testing()
            .with_override("server.http.max_body_bytes", value)
            .unwrap()
            .load()
            .unwrap();
        let error = RuntimeConfig::from_repository(repository)
            .err()
            .unwrap_or_else(|| panic!("server.http.max_body_bytes = {value} must be rejected"))
            .to_string();
        assert!(error.contains("http.max_body_bytes"), "{error}");
        assert!(
            !error.contains(&(MAX_HTTP_BODY_LIMIT + 1).to_string()),
            "{error}"
        );
    }
}

fn in_flight_body_bytes(repository: ConfigRepository) -> usize {
    RuntimeConfig::from_repository(repository)
        .unwrap()
        .into_parts()
        .server
        .limits
        .http_max_in_flight_body_bytes
}

#[test]
fn in_flight_body_budget_layers_default_file_and_env() {
    let loaded = |overrides: &[(&str, usize)]| {
        let mut loader = ConfigLoader::testing();
        for (path, value) in overrides {
            loader = loader.with_override(path, *value).unwrap();
        }
        in_flight_body_bytes(loader.load().unwrap())
    };
    assert_eq!(loaded(&[]), 64 * 1024 * 1024);
    // 未配置时不低于单个请求的上限，只调大 max_body_bytes 的部署不会因此启动失败。
    assert_eq!(
        loaded(&[("server.http.max_body_bytes", 100 * 1024 * 1024)]),
        100 * 1024 * 1024
    );

    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/server.toml"),
        "[http]\nmax_in_flight_body_bytes = 33554432\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join(".env"),
        "KXED__SERVER__HTTP__MAX_IN_FLIGHT_BODY_BYTES=16777216\n",
    )
    .unwrap();
    let loader = || ConfigLoader::testing().root(root.path()).read_files(true);
    assert_eq!(in_flight_body_bytes(loader().load().unwrap()), 33_554_432);
    assert_eq!(
        in_flight_body_bytes(loader().read_dotenv(true).load().unwrap()),
        16_777_216
    );
}

#[test]
fn an_in_flight_body_budget_below_one_request_fails_closed_without_echoing_the_value() {
    let cases: [&[(&str, usize)]; 3] = [
        &[("server.http.max_in_flight_body_bytes", 0)],
        &[("server.http.max_in_flight_body_bytes", 2_097_151)],
        &[
            ("server.http.max_in_flight_body_bytes", 8_388_608),
            ("server.http.grpc.max_message_bytes", 8_388_609),
        ],
    ];
    for overrides in cases {
        let mut loader = ConfigLoader::testing();
        for (path, value) in overrides {
            loader = loader.with_override(path, *value).unwrap();
        }
        let error = RuntimeConfig::from_repository(loader.load().unwrap())
            .err()
            .unwrap_or_else(|| panic!("{overrides:?} must be rejected"))
            .to_string();
        assert!(error.contains("http.max_in_flight_body_bytes"), "{error}");
        for (_, value) in overrides.iter().filter(|(_, value)| *value > 0) {
            assert!(!error.contains(&value.to_string()), "{error}");
        }
    }
}

fn allow_without_security(repository: ConfigRepository) -> bool {
    RuntimeConfig::from_repository(repository)
        .unwrap()
        .into_parts()
        .server
        .serve
        .allow_without_security
}

#[test]
fn allow_without_security_layers_default_file_and_env() {
    assert!(!allow_without_security(
        ConfigLoader::testing().load().unwrap()
    ));
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/server.toml"),
        "[http]\nallow_without_security = true\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join(".env"),
        "KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY=false\n",
    )
    .unwrap();
    let loader = || ConfigLoader::testing().root(root.path()).read_files(true);

    assert!(allow_without_security(loader().load().unwrap()));
    assert!(!allow_without_security(
        loader().read_dotenv(true).load().unwrap()
    ));
}

#[test]
fn a_non_boolean_allow_without_security_fails_closed_without_echoing_the_value() {
    let repository = ConfigLoader::testing()
        .with_override("server.http.allow_without_security", "sometimes")
        .unwrap()
        .load()
        .unwrap();
    let error = RuntimeConfig::from_repository(repository)
        .err()
        .expect("a non-boolean acknowledgement must be rejected")
        .to_string();
    assert!(error.contains("server"), "{error}");
    assert!(!error.contains("sometimes"), "{error}");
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

#[test]
fn http_listener_max_body_bytes_layers_and_bounds() {
    let repo = ConfigLoader::testing()
        .with_override("server.http.max_body_bytes", 524_288_usize)
        .unwrap()
        .with_override("server.http.listeners.rtp_admin.bind", "127.0.0.1:18081")
        .unwrap()
        .with_override(
            "server.http.listeners.rtp_admin.max_body_bytes",
            2_097_152_usize,
        )
        .unwrap()
        .load()
        .unwrap();
    let parts = RuntimeConfig::from_repository(repo).unwrap().into_parts();
    assert_eq!(parts.server.limits.http_max_body_bytes, 524_288);
    let listener = parts
        .server
        .http_listeners
        .get("rtp_admin")
        .expect("rtp_admin config");
    assert_eq!(listener.bind, Some("127.0.0.1:18081".parse().unwrap()));
    assert_eq!(listener.max_body_bytes, Some(2_097_152));

    // 超范围与低于预算的配置均 fail-closed 且不回显值。
    for value in [0, MAX_HTTP_BODY_LIMIT + 1] {
        let bad = ConfigLoader::testing()
            .with_override("server.http.listeners.rtp_admin.max_body_bytes", value)
            .unwrap()
            .load()
            .unwrap();
        let error = RuntimeConfig::from_repository(bad)
            .err()
            .expect("out-of-range listener max_body_bytes must fail")
            .to_string();
        assert!(error.contains("rtp_admin.max_body_bytes"), "{error}");
        assert!(
            !error.contains(&(MAX_HTTP_BODY_LIMIT + 1).to_string()),
            "{error}"
        );
    }

    let below_budget = ConfigLoader::testing()
        .with_override("server.http.max_body_bytes", 524_288_usize)
        .unwrap()
        .with_override("server.http.max_in_flight_body_bytes", 1_048_576_usize)
        .unwrap()
        .with_override(
            "server.http.listeners.rtp_admin.max_body_bytes",
            2_097_152_usize,
        )
        .unwrap()
        .load()
        .unwrap();
    let error = RuntimeConfig::from_repository(below_budget)
        .err()
        .expect("in-flight budget below listener max_body_bytes must fail")
        .to_string();
    assert!(error.contains("max_in_flight_body_bytes"), "{error}");
}
