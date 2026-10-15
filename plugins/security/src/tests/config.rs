use super::support::repository;
use crate::{SecurityConfig, SecurityPlugin, TrustedProxyPolicy};
use kxed_core::plugin::PluginManager;
use kxed_core::{ConfigLoader, ConfigRepository};
use serde_json::json;
use std::time::Duration;

#[test]
fn defaults_are_closed_and_valid() {
    let config = repository(&[]).config::<SecurityConfig>().unwrap();
    assert!(config.cors.allow_origins.is_empty());
    assert!(!config.cors.allow_credentials);
    assert_eq!(config.trusted_proxy.policy, TrustedProxyPolicy::Unset);
    assert!(config.max_body_bytes > 0);
    assert!(config.cors.enforce_websocket_origin);
    assert!(config.csrf.enabled);
    assert!(config.rate_limit.routes.is_empty());
}

#[test]
fn route_rate_limits_accept_valid_tiers_and_name_the_failing_entry() {
    let accepted = repository(&[(
        "security.rate_limit.routes",
        json!([
            {"path_prefix": "/login", "requests_per_minute": 5, "burst": 5},
            {"path_prefix": "/sms", "requests_per_hour": 3, "burst": 1},
            {"path_prefix": "/api/", "requests_per_second": 1_000_000, "burst": 1_000_000}
        ]),
    )]);
    let config = accepted.config::<SecurityConfig>().unwrap();
    let emissions = config
        .rate_limit
        .routes
        .iter()
        .map(|route| route.emission())
        .collect::<Vec<_>>();
    assert_eq!(
        emissions,
        [
            Duration::from_secs(12),
            Duration::from_secs(1_200),
            Duration::from_micros(1)
        ]
    );
    let route = |prefix: &str, rps: u32| json!({"path_prefix": prefix, "requests_per_second": rps, "burst": 1});
    let too_many = (0..33)
        .map(|index| route(&format!("/r{index}"), 1))
        .collect::<Vec<_>>();
    for (routes, expected) in [
        (
            json!([route("login", 1)]),
            "rate_limit.routes[0].path_prefix",
        ),
        (
            json!([route("/a", 1), route("/login?x", 1)]),
            "rate_limit.routes[1].path_prefix",
        ),
        (
            json!([route("/log%69n", 1)]),
            "rate_limit.routes[0].path_prefix",
        ),
        (json!(too_many), "at most 32"),
        (
            json!([route("/login", 1), route("/login", 2)]),
            "rate_limit.routes[1].path_prefix duplicates",
        ),
        (
            json!([route("/login", 0)]),
            "rate_limit.routes[0].requests_per_second",
        ),
        (
            json!([{"path_prefix": "/login", "requests_per_minute": 0, "burst": 1}]),
            "rate_limit.routes[0].requests_per_minute",
        ),
        (
            json!([{"path_prefix": "/login", "requests_per_second": 1, "requests_per_minute": 5, "burst": 1}]),
            "must set exactly one of",
        ),
        (
            json!([{"path_prefix": "/login", "burst": 1}]),
            "must set exactly one of",
        ),
    ] {
        assert_rejected(
            repository(&[("security.rate_limit.routes", routes)]),
            expected,
        );
    }
}

#[test]
fn wildcard_with_credentials_is_rejected() {
    let repository = repository(&[
        ("security.cors.allow_origins", json!(["*"])),
        ("security.cors.allow_credentials", json!(true)),
    ]);
    assert_rejected(repository, "wildcard origin");
}

#[test]
fn malformed_origins_and_headers_are_rejected() {
    let origin = repository(&[(
        "security.cors.allow_origins",
        json!(["https://example.com/private"]),
    )]);
    assert_rejected(origin, "without path");

    let header = repository(&[(
        "security.headers.content_security_policy",
        json!("default-src 'none'\r\nx-injected: yes"),
    )]);
    assert_rejected(header, "bounded HTTP header");

    let oversized_origin = format!("https://{}.example", "a".repeat(2_049));
    let origin = repository(&[("security.cors.allow_origins", json!([oversized_origin]))]);
    assert_rejected(origin, "2048 bytes");

    let header = repository(&[(
        "security.headers.content_security_policy",
        json!("a".repeat(8_193)),
    )]);
    assert_rejected(header, "bounded HTTP header");
}

#[test]
fn origins_must_equal_the_browser_serialization() {
    for origin in [
        "https://client.example/",
        "https://client.example#fragment",
        "https://client.example:443",
        "http://client.example:80",
        "https://client.example:",
        "https://Client.Example",
        "HTTPS://client.example",
        "https://user@client.example",
    ] {
        let repository = repository(&[("security.cors.allow_origins", json!([origin]))]);
        assert_rejected(repository, "serialized");
    }
    let accepted = repository(&[(
        "security.cors.allow_origins",
        json!([
            "https://client.example:8443",
            "http://127.0.0.1:3000",
            "http://[::1]:8080"
        ]),
    )]);
    assert_eq!(
        accepted
            .config::<SecurityConfig>()
            .unwrap()
            .cors
            .allow_origins
            .len(),
        3
    );
}

#[test]
fn origin_errors_name_the_whatwg_serialization() {
    for (origin, expected) in [
        ("http://127.1", "`http://127.0.0.1`"),
        ("http://0x7f.0.0.1:3000", "`http://127.0.0.1:3000`"),
        ("http://[0:0:0:0:0:0:0:1]:8080", "`http://[::1]:8080`"),
        ("http://[::FFFF:127.0.0.1]", "`http://[::ffff:7f00:1]`"),
        ("https://ex%61mple.com", "`https://example.com`"),
        ("https://bücher.example", "`https://xn--bcher-kva.example`"),
        ("https://Client.Example:443", "`https://client.example`"),
    ] {
        let repository = repository(&[("security.cors.allow_origins", json!([origin]))]);
        assert_rejected(repository, expected);
    }
    for origin in ["ftp://client.example", "file:///tmp", "not an origin"] {
        let repository = repository(&[("security.cors.allow_origins", json!([origin]))]);
        assert_rejected(repository, "cors.allow_origins");
    }
}

#[test]
fn contradictory_cors_and_header_policies_are_rejected() {
    for (path, value, expected) in [
        (
            "security.cors.allow_origins",
            json!(["*", "https://client.example"]),
            "explicit origins",
        ),
        (
            "security.cors.allow_origins",
            json!(["https://client.example", "https://client.example"]),
            "duplicate",
        ),
        (
            "security.headers.hsts",
            json!("includeSubDomains"),
            "max-age",
        ),
        ("security.headers.hsts", json!("max-age=0"), "max-age"),
        (
            "security.headers.x_content_type_options",
            json!("sniff"),
            "nosniff",
        ),
        (
            "security.headers.referrer_policy",
            json!("always"),
            "referrer_policy",
        ),
    ] {
        assert_rejected(repository(&[(path, value)]), expected);
    }
}

#[test]
fn unbounded_or_zero_limits_are_rejected() {
    for (path, value) in [
        ("security.max_body_bytes", json!(0)),
        ("security.rate_limit.requests_per_second", json!(0)),
        ("security.rate_limit.burst", json!(0)),
        ("security.trusted_proxy.rate_key_buckets", json!(65_537)),
        ("security.rate_limit.backend_timeout", json!("0s")),
        ("security.rate_limit.backend_timeout", json!("5001ms")),
    ] {
        let repository = repository(&[(path, value)]);
        assert_rejected(repository, "must be between");
    }
}

#[test]
fn backend_timeout_reads_a_humantime_duration() {
    let config = repository(&[]).config::<SecurityConfig>().unwrap();
    assert_eq!(
        config.rate_limit.backend_timeout,
        Duration::from_millis(100)
    );
    let repository = repository(&[("security.rate_limit.backend_timeout", json!("2s"))]);
    let config = repository.config::<SecurityConfig>().unwrap();
    assert_eq!(config.rate_limit.backend_timeout, Duration::from_secs(2));
}

#[test]
fn backend_timeout_layers_defaults_file_and_env() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/security.toml"),
        "[rate_limit]\nbackend_timeout = \"2s\"\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join(".env"),
        "KXED__SECURITY__RATE_LIMIT__BACKEND_TIMEOUT=3s\n",
    )
    .unwrap();
    let timeout = |loader: ConfigLoader| {
        let config = loader.load().unwrap().config::<SecurityConfig>().unwrap();
        config.rate_limit.backend_timeout
    };
    let loader = || ConfigLoader::testing().root(root.path());
    assert_eq!(timeout(loader()), Duration::from_millis(100));
    assert_eq!(timeout(loader().read_files(true)), Duration::from_secs(2));
    assert_eq!(
        timeout(loader().read_files(true).read_dotenv(true)),
        Duration::from_secs(3)
    );
}

/// 承认只在 `fabric.allow_process_local` 一处表达，rate_limit 里的旧键按未知字段拒绝且不回显值。
#[test]
fn a_rate_limit_acknowledgement_key_fails_closed_without_echoing_the_value() {
    let error = repository(&[(
        "security.rate_limit.per_process_in_cluster",
        json!("secret-yes"),
    )])
    .config::<SecurityConfig>()
    .err()
    .expect("the rate_limit section has no acknowledgement key");
    let message = error.to_string();
    assert!(message.contains("per_process_in_cluster"), "{message}");
    assert!(!message.contains("secret-yes"), "{message}");
}

#[tokio::test]
async fn nested_unknown_field_prevents_plugin_startup() {
    for key in ["requests_per_minute", "backend_timeout_ms"] {
        let path = format!("security.rate_limit.{key}");
        let repository = repository(&[(path.as_str(), json!(100))]);
        let mut manager = PluginManager::new();
        manager.provide_framework_state(repository).unwrap();
        manager.register(SecurityPlugin::new()).unwrap();
        let error = manager
            .boot()
            .await
            .expect_err("unknown nested config must prevent startup");
        assert!(error.to_string().contains(key), "{error}");
    }
}

#[test]
fn the_config_check_rejects_what_start_would_reject() {
    use kxed_core::plugin::{Plugin, ProcessLocalProbe};
    let check = |repository| {
        SecurityPlugin::check_type_config(&ProcessLocalProbe::new(repository, Vec::new()))
    };
    check(repository(&[])).expect("defaults pass the check");
    let error = check(repository(&[(
        "security.cors.allow_origins",
        json!(["https://example.com/private"]),
    )]))
    .expect_err("an origin with a path fails the check");
    assert!(error.to_string().contains("without path"), "{error}");
}

/// 同一份错误配置在预检与启动里是同一类别：`redis` 后端缺连接池时预检经进程内实现面报出，启动失败归为配置错误，文案一致。
#[tokio::test]
async fn a_config_the_check_rejects_fails_startup_as_a_configuration_error() {
    use kxed_core::plugin::{Plugin, ProcessLocalProbe};
    let backend = || repository(&[("security.rate_limit.backend", json!("redis"))]);
    let checked = SecurityPlugin::new()
        .process_local_surfaces(&ProcessLocalProbe::new(backend(), Vec::new()))
        .expect_err("the config check rejects a redis backend without a pool")
        .to_string();
    assert!(checked.contains("security.rate_limit.backend"), "{checked}");
    let mut manager = PluginManager::new();
    manager.provide_framework_state(backend()).unwrap();
    manager.register(SecurityPlugin::new()).unwrap();
    let error = manager.boot().await.expect_err("startup fails closed");
    assert!(error.is_configuration(), "{error}");
    assert!(error.to_string().contains(&checked), "{error}");
}

fn assert_rejected(repository: ConfigRepository, expected: &str) {
    let error = repository
        .config::<SecurityConfig>()
        .err()
        .expect("invalid security config must fail");
    assert!(error.to_string().contains(expected), "{error}");
}
