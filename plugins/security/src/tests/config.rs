use super::support::repository;
use crate::{SecurityConfig, SecurityPlugin, TrustedProxyPolicy};
use kxed_core::plugin::PluginManager;
use kxed_core::ConfigRepository;
use serde_json::json;

#[test]
fn defaults_are_closed_and_valid() {
    let config = repository(&[]).section::<SecurityConfig>().unwrap();
    assert!(config.cors.allow_origins.is_empty());
    assert!(!config.cors.allow_credentials);
    assert_eq!(config.trusted_proxy.policy, TrustedProxyPolicy::Disabled);
    assert!(config.body_limit_bytes > 0);
    assert!(config.request_timeout_ms > 0);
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
fn unbounded_or_zero_limits_are_rejected() {
    for (path, value) in [
        ("security.body_limit_bytes", json!(0)),
        ("security.request_timeout_ms", json!(0)),
        ("security.rate_limit.requests_per_second", json!(0)),
        ("security.rate_limit.burst", json!(0)),
        ("security.trusted_proxy.rate_key_buckets", json!(65_537)),
    ] {
        let repository = repository(&[(path, value)]);
        assert_rejected(repository, "must be between");
    }
}

#[tokio::test]
async fn nested_unknown_field_prevents_plugin_startup() {
    let repository = repository(&[("security.rate_limit.requests_per_minute", json!(100))]);
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager.register(SecurityPlugin::new()).unwrap();
    let error = manager
        .boot()
        .await
        .expect_err("unknown nested config must prevent startup");
    assert!(error.to_string().contains("requests_per_minute"), "{error}");
}

fn assert_rejected(repository: ConfigRepository, expected: &str) {
    let error = repository
        .section::<SecurityConfig>()
        .err()
        .expect("invalid security config must fail");
    assert!(error.to_string().contains(expected), "{error}");
}
