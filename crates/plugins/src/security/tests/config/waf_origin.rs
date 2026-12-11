use crate::security::tests::support::repository;
use crate::security::{SecurityConfig, SecurityPlugin};
use kxed_core::plugin::{Plugin, PluginManager, ProcessLocalProbe};
use serde_json::json;

const TEST_SECRET: &str = "origin-secret-token-2026-abcdef";

/// 配置校验：自定义 IP 头须配合 `forwarded_headers` 且为合法 header 名；回源秘钥须成对、长度 >= 16 且不泄露秘钥原文。
#[tokio::test]
async fn config_validation_enforces_pairing_policy_and_secret_strength() {
    let cases = [
        (
            "client_ip_header under unset policy",
            vec![(
                "security.trusted_proxy.client_ip_header",
                json!("CF-Connecting-IP"),
            )],
            "forwarded_headers",
            None,
        ),
        (
            "client_ip_header under peer policy",
            vec![
                ("security.trusted_proxy.policy", json!("peer")),
                (
                    "security.trusted_proxy.client_ip_header",
                    json!("CF-Connecting-IP"),
                ),
            ],
            "forwarded_headers",
            None,
        ),
        (
            "empty client_ip_header",
            vec![
                ("security.trusted_proxy.policy", json!("forwarded_headers")),
                ("security.trusted_proxy.client_ip_header", json!("")),
            ],
            "trusted_proxy.client_ip_header",
            None,
        ),
        (
            "invalid client_ip_header token",
            vec![
                ("security.trusted_proxy.policy", json!("forwarded_headers")),
                (
                    "security.trusted_proxy.client_ip_header",
                    json!("Bad Header:Name"),
                ),
            ],
            "trusted_proxy.client_ip_header",
            None,
        ),
        (
            "origin_secret_header without origin_secret",
            vec![(
                "security.trusted_proxy.origin_secret_header",
                json!("X-Origin-Verify"),
            )],
            "must be set together",
            None,
        ),
        (
            "origin_secret without origin_secret_header",
            vec![("security.trusted_proxy.origin_secret", json!(TEST_SECRET))],
            "must be set together",
            Some(TEST_SECRET),
        ),
        (
            "empty origin_secret_header",
            vec![
                ("security.trusted_proxy.origin_secret_header", json!("")),
                ("security.trusted_proxy.origin_secret", json!(TEST_SECRET)),
            ],
            "trusted_proxy.origin_secret_header",
            Some(TEST_SECRET),
        ),
        (
            "empty origin_secret",
            vec![
                (
                    "security.trusted_proxy.origin_secret_header",
                    json!("X-Origin-Verify"),
                ),
                ("security.trusted_proxy.origin_secret", json!("")),
            ],
            "at least 16 bytes",
            None,
        ),
        (
            "weak origin_secret (< 16 bytes)",
            vec![
                (
                    "security.trusted_proxy.origin_secret_header",
                    json!("X-Origin-Verify"),
                ),
                (
                    "security.trusted_proxy.origin_secret",
                    json!("too-short-15byt"),
                ),
            ],
            "at least 16 bytes",
            Some("too-short-15byt"),
        ),
        (
            "origin_secret with control chars",
            vec![
                (
                    "security.trusted_proxy.origin_secret_header",
                    json!("X-Origin-Verify"),
                ),
                (
                    "security.trusted_proxy.origin_secret",
                    json!("secret-with-crlf\r\ninjected-header"),
                ),
            ],
            "trusted_proxy.origin_secret",
            Some("secret-with-crlf"),
        ),
        (
            "origin_secret with whitespace only (>=16 bytes)",
            vec![
                (
                    "security.trusted_proxy.origin_secret_header",
                    json!("X-Origin-Verify"),
                ),
                (
                    "security.trusted_proxy.origin_secret",
                    json!("                "),
                ),
            ],
            "non-whitespace",
            None,
        ),
        (
            "origin_secrets without origin_secret_header",
            vec![(
                "security.trusted_proxy.origin_secrets",
                json!([TEST_SECRET]),
            )],
            "must be set together",
            Some(TEST_SECRET),
        ),
        (
            "origin_secrets containing empty entry",
            vec![
                (
                    "security.trusted_proxy.origin_secret_header",
                    json!("X-Origin-Verify"),
                ),
                (
                    "security.trusted_proxy.origin_secrets",
                    json!([TEST_SECRET, ""]),
                ),
            ],
            "origin_secrets[1]",
            Some(TEST_SECRET),
        ),
        (
            "origin_secrets containing whitespace entry",
            vec![
                (
                    "security.trusted_proxy.origin_secret_header",
                    json!("X-Origin-Verify"),
                ),
                (
                    "security.trusted_proxy.origin_secrets",
                    json!([TEST_SECRET, "secret with space 123456"]),
                ),
            ],
            "origin_secrets[1]",
            Some("secret with space"),
        ),
        (
            "trust_forwarded_host under unset policy",
            vec![("security.trusted_proxy.trust_forwarded_host", json!(true))],
            "forwarded_headers",
            None,
        ),
        (
            "trust_forwarded_host under peer policy",
            vec![
                ("security.trusted_proxy.policy", json!("peer")),
                ("security.trusted_proxy.trust_forwarded_host", json!(true)),
            ],
            "forwarded_headers",
            None,
        ),
    ];

    for (label, overrides, expected, forbidden_leak) in cases {
        let repo = repository(&overrides);
        let error = repo
            .config::<SecurityConfig>()
            .err()
            .unwrap_or_else(|| panic!("{label}: expected config error"))
            .to_string();
        assert!(error.contains(expected), "{label}: {error}");
        if let Some(secret) = forbidden_leak {
            assert!(
                !error.contains(secret),
                "{label}: error must not leak secret: {error}"
            );
        }
    }

    // 预检与启动对弱秘钥给出一致的配置错误且不泄露秘钥原文。
    let weak = || {
        repository(&[
            (
                "security.trusted_proxy.origin_secret_header",
                json!("X-Origin-Verify"),
            ),
            ("security.trusted_proxy.origin_secret", json!("weak-secret")),
        ])
    };
    let checked = SecurityPlugin::check_type_config(&ProcessLocalProbe::new(weak(), Vec::new()))
        .expect_err("config check rejects weak origin_secret")
        .to_string();
    assert!(checked.contains("at least 16 bytes"), "{checked}");
    assert!(!checked.contains("weak-secret"), "{checked}");

    let mut manager = PluginManager::new();
    manager.provide_framework_state(weak()).unwrap();
    manager.register(SecurityPlugin::new()).unwrap();
    let boot_err = manager.boot().await.expect_err("startup fails closed");
    assert!(boot_err.is_configuration(), "{boot_err}");
    assert!(!boot_err.to_string().contains("weak-secret"), "{boot_err}");

    // TrustedProxyConfig 的 Debug 输出不得泄露单值或多值回源秘钥原文。
    let sec_a = "debug-redaction-secret-alpha-001";
    let sec_b = "debug-redaction-secret-beta-002";
    let valid_repo = repository(&[
        (
            "security.trusted_proxy.origin_secret_header",
            json!("X-Origin-Verify"),
        ),
        ("security.trusted_proxy.origin_secret", json!(sec_a)),
        ("security.trusted_proxy.origin_secrets", json!([sec_b])),
    ]);
    let cfg = valid_repo.config::<SecurityConfig>().unwrap();
    let debug = format!("{:?}", cfg.trusted_proxy);
    assert!(!debug.contains(sec_a), "{debug}");
    assert!(!debug.contains(sec_b), "{debug}");
}
