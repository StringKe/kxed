use super::super::redact::{Leaf, is_sensitive_name, looks_secret};
use serde_json::json;

const ROTATED_KEYS: [&str; 6] = [
    "session.cookie.protection.key",
    "session.cookie.protection.previous_keys",
    "livecell.uploads.token_key",
    "livecell.uploads.previous_token_keys",
    "fly.accounts.totp_key",
    "fly.accounts.previous_totp_keys",
];

fn leaf(key: &str) -> Leaf {
    let (_, field) = key.split_once('.').expect("namespace.field");
    Leaf {
        key: key.to_owned(),
        field: field.to_owned(),
        value: json!("sentinel"),
    }
}

/// 这 6 个密钥键漏登记时按名字判定仍遮住它们；单独的 `key`、`keys` 与 `cache.key` 这类排序键不受影响。
#[test]
fn rotated_key_material_is_redacted_by_its_name_without_registration() {
    for key in ROTATED_KEYS {
        assert!(looks_secret(&leaf(key)), "{key}");
    }
    for name in [
        "token_key",
        "totp_key",
        "previous_keys",
        "previous_token_keys",
        "protection_key",
    ] {
        assert!(is_sensitive_name(name), "{name}");
    }
    for key in [
        "cache.key",
        "cache.keys",
        "search.sort.key",
        "livecell.uploads.prefix",
    ] {
        assert!(!looks_secret(&leaf(key)), "{key}");
    }
}

/// 登记这一层：session 的两个 cookie 保护密钥在 `config show` 里按新路径显示 `<redacted>`。
#[cfg(feature = "session")]
#[tokio::test]
async fn session_cookie_protection_keys_are_redacted_by_their_paths() {
    let key = "c2VudGluZWwtc2Vzc2lvbi1jb29raWUtcHJvdGVjdGlvbi1rZXktNjQtYnl0ZXMtbG9uZy1lbm91Z2gh";
    let overrides = [
        ("session.cookie.protection.key", json!(key)),
        ("session.cookie.protection.previous_keys", json!([key])),
    ];
    for namespace in [None, Some("session")] {
        let rows = super::show::shown(&overrides, namespace).await;
        let text = rows.to_string();
        assert!(!text.contains(key), "{namespace:?}: {text}");
        let current = super::show::the_row(&rows, "session.cookie.protection.key");
        assert_eq!(current["value"], "<redacted>", "{namespace:?}: {text}");
        let previous = super::show::the_row(&rows, "session.cookie.protection.previous_keys[0]");
        assert_eq!(previous["value"], "<redacted>", "{namespace:?}: {text}");
    }
}

/// `webhooks` 通配 `secret_keys`、`server.tls.acme.dns.api_token` 与 `security.trusted_proxy.origin_secret` 在 `config show` 均显示 `<redacted>`。
#[tokio::test]
async fn webhooks_server_acme_and_security_origin_secrets_are_redacted_in_config_show() {
    let overrides = [
        (
            "webhooks.stripe.secret",
            json!("whsec_sentinel_current_value"),
        ),
        (
            "webhooks.stripe.previous_secrets",
            json!(["whsec_sentinel_previous_value"]),
        ),
        (
            "server.tls.acme.dns.api_token",
            json!("cf_sentinel_acme_dns_token"),
        ),
        #[cfg(feature = "security")]
        (
            "security.trusted_proxy.origin_secret",
            json!("origin_sentinel_shared_secret"),
        ),
        #[cfg(feature = "security")]
        (
            "security.trusted_proxy.origin_secrets",
            json!(["origin_sentinel_rotated_secret"]),
        ),
    ];
    for namespace in [
        "webhooks",
        "server",
        #[cfg(feature = "security")]
        "security",
    ] {
        let rows = super::show::shown(&overrides, Some(namespace)).await;
        let text = rows.to_string();
        for (path, value) in &overrides {
            if !path.starts_with(namespace) {
                continue;
            }
            let (key, raw) = if value.is_array() {
                (format!("{path}[0]"), &value[0])
            } else {
                ((*path).to_owned(), value)
            };
            assert!(!text.contains(raw.as_str().unwrap()), "{text}");
            assert_eq!(
                super::show::the_row(&rows, &key)["value"],
                "<redacted>",
                "{key}"
            );
        }
    }
}

#[tokio::test]
async fn config_show_sorts_webhook_sources_independently_of_insertion_order() {
    for count in 2..=8 {
        let mut config = json!({});
        let mut expected = vec![];
        for index in (0..count).rev() {
            let name = format!("store_{index}");
            config[&name] = json!({"secret": "current", "previous_secrets": ["first", "second"]});
            for field in ["secret", "previous_secrets[0]", "previous_secrets[1]"] {
                expected.push(format!("webhooks.{name}.{field}"));
            }
        }
        expected.sort();
        let rows = super::show::shown(&[("webhooks", config)], Some("webhooks")).await;
        let rows = rows.as_array().unwrap();
        assert_eq!(rows.len(), expected.len());
        for (row, key) in rows.iter().zip(expected) {
            assert_eq!(row["key"], key);
            assert_eq!(row["value"], "<redacted>", "{key}");
        }
    }
}
