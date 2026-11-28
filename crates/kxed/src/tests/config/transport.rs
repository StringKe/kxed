use super::*;

fn limits(repository: ConfigRepository) -> TransportLimits {
    RuntimeConfig::from_repository(repository)
        .unwrap()
        .into_parts()
        .server
        .limits
}

fn rejected(path: &str, value: impl serde::Serialize) -> String {
    let repository = ConfigLoader::testing()
        .with_override(path, value)
        .unwrap()
        .load()
        .unwrap();
    RuntimeConfig::from_repository(repository)
        .err()
        .unwrap_or_else(|| panic!("{path} must be rejected"))
        .to_string()
}

#[test]
fn transport_limits_default_to_the_documented_values() {
    let limits = limits(ConfigLoader::testing().load().unwrap());
    assert_eq!(limits.connections_max, 4_096);
    assert_eq!(limits.connections_per_source, 256);
    assert_eq!(
        limits.exempt_sources,
        vec![
            "127.0.0.0/8".parse::<ipnet::IpNet>().unwrap(),
            "::1/128".parse().unwrap()
        ]
    );
    assert_eq!(limits.tcp_first_frame_timeout, Duration::from_secs(10));
    assert_eq!(limits.tcp_read_idle_timeout, Duration::from_secs(300));
    assert_eq!(limits.websocket_read_idle_timeout, Duration::from_secs(60));
    assert_eq!(limits.udp_max_bindings, 4_096);
    assert_eq!(limits.dispatch_timeout, Duration::from_secs(5));
}

#[test]
fn an_unset_source_quota_never_exceeds_a_lowered_connection_limit() {
    let lowered = limits(
        ConfigLoader::testing()
            .with_override("server.connections.max", 2)
            .unwrap()
            .load()
            .unwrap(),
    );
    assert_eq!(lowered.connections_per_source, 2);
}

#[test]
fn transport_limits_layer_defaults_file_and_env() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/server.toml"),
        "[connections]\nmax = 100\nmax_per_source = 10\n[udp]\nmax_bindings = 7\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join(".env"),
        "KXED__SERVER__CONNECTIONS__MAX=200\nKXED__DISPATCH__TIMEOUT=2s\n",
    )
    .unwrap();

    let file = limits(
        ConfigLoader::testing()
            .root(root.path())
            .read_files(true)
            .load()
            .unwrap(),
    );
    assert_eq!(file.connections_max, 100);
    assert_eq!(file.connections_per_source, 10);
    assert_eq!(file.udp_max_bindings, 7);
    assert_eq!(file.dispatch_timeout, Duration::from_secs(5));

    let env = limits(
        ConfigLoader::testing()
            .root(root.path())
            .read_files(true)
            .read_dotenv(true)
            .load()
            .unwrap(),
    );
    assert_eq!(env.connections_max, 200);
    assert_eq!(env.connections_per_source, 10);
    assert_eq!(env.dispatch_timeout, Duration::from_secs(2));
}

#[test]
fn counts_outside_their_range_fail_closed_with_the_key_name() {
    for (path, value, key) in [
        ("server.connections.max", 0, "connections.max"),
        (
            "server.connections.max",
            MAX_CONNECTION_LIMIT + 1,
            "connections.max",
        ),
        ("server.udp.max_bindings", 0, "udp.max_bindings"),
        (
            "server.udp.max_bindings",
            MAX_UDP_BINDING_LIMIT + 1,
            "udp.max_bindings",
        ),
        (
            "server.connections.max_per_source",
            4_097,
            "connections.max_per_source",
        ),
    ] {
        let error = rejected(path, value);
        assert!(error.contains(key), "{path}: {error}");
        assert!(!error.contains(&value.to_string()), "{path}: {error}");
    }
}

#[test]
fn deadlines_outside_their_range_fail_closed() {
    for (path, value) in [
        ("server.tcp.first_frame_timeout", "50ms"),
        ("server.tcp.first_frame_timeout", "11m"),
        ("server.tcp.read_idle_timeout", "500ms"),
        ("server.tcp.read_idle_timeout", "25h"),
        ("server.websocket.read_idle_timeout", "500ms"),
        ("dispatch.timeout", "50ms"),
        ("dispatch.timeout", "11m"),
    ] {
        let error = rejected(path, value);
        assert!(!error.contains(value), "{path}: {error}");
    }
}

#[test]
fn an_invalid_exempt_source_names_its_index_without_echoing_the_value() {
    let error = rejected(
        "server.connections.exempt_sources",
        vec!["10.0.0.0/8", "not-a-network"],
    );
    assert!(error.contains("connections.exempt_sources[1]"), "{error}");
    assert!(!error.contains("not-a-network"), "{error}");
}

#[test]
fn exempt_sources_accept_addresses_and_networks() {
    let repository = ConfigLoader::testing()
        .with_override(
            "server.connections.exempt_sources",
            vec!["10.1.2.3", "fd00::/8"],
        )
        .unwrap()
        .load()
        .unwrap();
    let exempt = limits(repository).exempt_sources;
    assert_eq!(
        exempt,
        vec![
            "10.1.2.3/32".parse::<ipnet::IpNet>().unwrap(),
            "fd00::/8".parse().unwrap()
        ]
    );
}
