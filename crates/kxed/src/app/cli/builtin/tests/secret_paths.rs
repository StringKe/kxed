use super::super::redact::{is_sensitive_name, looks_secret, Leaf};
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

/// 这 6 个密钥键漏登记时名字兜底仍遮住它们；单独的 `key`、`keys` 与 `cache.key` 这类排序键不受影响。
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
    let wh_secret = "whsec_sentinel_current_value";
    let wh_prev = "whsec_sentinel_previous_value";
    let acme_token = "cf_sentinel_acme_dns_token";
    let overrides = [
        ("webhooks.stripe.secret", json!(wh_secret)),
        ("webhooks.stripe.previous_secrets", json!([wh_prev])),
        ("server.tls.acme.dns.api_token", json!(acme_token)),
    ];
    let rows = super::show::shown(&overrides, Some("webhooks")).await;
    let text = rows.to_string();
    assert!(!text.contains(wh_secret), "{text}");
    assert!(!text.contains(wh_prev), "{text}");
    assert_eq!(
        super::show::the_row(&rows, "webhooks.stripe.secret")["value"],
        "<redacted>"
    );
    assert_eq!(
        super::show::the_row(&rows, "webhooks.stripe.previous_secrets[0]")["value"],
        "<redacted>"
    );

    let server_rows = super::show::shown(&overrides, Some("server")).await;
    let server_text = server_rows.to_string();
    assert!(!server_text.contains(acme_token), "{server_text}");
    assert_eq!(
        super::show::the_row(&server_rows, "server.tls.acme.dns.api_token")["value"],
        "<redacted>"
    );

    #[cfg(feature = "security")]
    {
        let origin_secret = "origin_sentinel_shared_secret";
        let origin_secret_next = "origin_sentinel_rotated_secret";
        let sec_rows = super::show::shown(
            &[
                ("security.trusted_proxy.origin_secret", json!(origin_secret)),
                (
                    "security.trusted_proxy.origin_secrets",
                    json!([origin_secret_next]),
                ),
            ],
            Some("security"),
        )
        .await;
        let sec_text = sec_rows.to_string();
        assert!(!sec_text.contains(origin_secret), "{sec_text}");
        assert!(!sec_text.contains(origin_secret_next), "{sec_text}");
        assert_eq!(
            super::show::the_row(&sec_rows, "security.trusted_proxy.origin_secret")["value"],
            "<redacted>"
        );
        assert_eq!(
            super::show::the_row(&sec_rows, "security.trusted_proxy.origin_secrets[0]")["value"],
            "<redacted>"
        );
    }
}
