use super::support::*;
use crate::auth::{AuthConfig, AuthGuard, AuthPlugin, AuthPolicy, MemoryAuthStore};
use axum::http::StatusCode;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use jsonwebtoken::Algorithm;
use kxed_core::plugin::PluginManager;
use kxed_core::ConfigLoader;
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt;

const INTERNAL: &str = "https://idp.internal";
const PARTNER: &str = "https://partner.example";
const PARTNER_KEY: &[u8] = b"partner-signing-secret-partner-signing-secret";

fn key(kid: &str, issuer: Option<&str>, guard: Option<&str>, secret: &[u8]) -> Value {
    let mut key = json!({
        "kid": kid,
        "algorithm": "HS256",
        "material": {"format": "hmac_base64", "value": STANDARD.encode(secret)}
    });
    if let Some(issuer) = issuer {
        key["issuer"] = json!(issuer);
    }
    if let Some(guard) = guard {
        key["guard"] = json!(guard);
    }
    key
}

fn two_issuers(keys: Value) -> ConfigLoader {
    loader(AuthPolicy::Required, &["/identities"], 8_192)
        .with_override("auth.jwt.issuers", [INTERNAL, PARTNER])
        .unwrap()
        .with_override("auth.jwt.keys", keys)
        .unwrap()
}

fn section(keys: Value) -> Result<(), kxed_core::ConfigError> {
    two_issuers(keys)
        .load()
        .unwrap()
        .config::<AuthConfig>()
        .map(|_| ())
}

#[test]
fn multiple_issuers_require_each_key_to_name_a_listed_issuer() {
    let unbound = json!([
        key("internal", Some(INTERNAL), None, KEY),
        key("partner", None, Some("partner"), PARTNER_KEY)
    ]);
    assert!(section(unbound).is_err());
    let unlisted = json!([
        key("internal", Some(INTERNAL), None, KEY),
        key(
            "partner",
            Some("https://other.example"),
            Some("partner"),
            PARTNER_KEY
        )
    ]);
    assert!(section(unlisted).is_err());
    let bound = json!([
        key("internal", Some(INTERNAL), None, KEY),
        key("partner", Some(PARTNER), Some("partner"), PARTNER_KEY)
    ]);
    assert!(section(bound).is_ok());
}

/// Identity 不含 issuer，两个 issuer 共用 guard 时同名 sub 会成为同一身份，配置必须拒绝。
#[test]
fn issuers_sharing_a_guard_are_rejected() {
    let implicit = json!([
        key("internal", Some(INTERNAL), None, KEY),
        key("partner", Some(PARTNER), None, PARTNER_KEY)
    ]);
    assert!(section(implicit).is_err());
    let explicit = json!([
        key("internal", Some(INTERNAL), Some("partner"), KEY),
        key("partner", Some(PARTNER), Some("partner"), PARTNER_KEY)
    ]);
    assert!(section(explicit).is_err());
    let rotation = json!([
        key("internal-old", Some(INTERNAL), None, KEY),
        key("internal-new", Some(INTERNAL), None, PARTNER_KEY),
        key("partner", Some(PARTNER), Some("partner"), PARTNER_KEY)
    ]);
    assert!(section(rotation).is_ok());
}

/// JWT 默认落到带 AuthStore 的 guard 时，外部 `sub` 与本地记录共用身份空间，必须显式写出 guard 才启动。
#[tokio::test]
async fn jwt_defaulting_onto_a_store_backed_guard_fails_closed_until_the_guard_is_explicit() {
    let store = || Arc::new(MemoryAuthStore::new(16).unwrap());
    let validator = super::stateful::accepting;
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(repository(AuthPolicy::Required, &[], 8_192))
        .unwrap();
    manager
        .register(AuthPlugin::new().with_store(store(), validator()))
        .unwrap();
    let message = manager.boot().await.unwrap_err().to_string();
    assert!(message.contains("auth.jwt.guard"), "{message}");

    let explicit = loader(AuthPolicy::Required, &[], 8_192)
        .with_override("auth.jwt.guard", "user")
        .unwrap();
    let separate = loader(AuthPolicy::Required, &[], 8_192)
        .with_override("auth.jwt.guard", "partner")
        .unwrap();
    for config in [explicit, separate] {
        let plugin = AuthPlugin::new()
            .with_store(store(), validator())
            .guard(AuthGuard::new("partner").unwrap());
        let (_, mut manager) = boot_with(config.load().unwrap(), plugin).await;
        manager.shutdown().await.unwrap();
    }
}

/// 合作方 key 只能签发自己 issuer 的 token，其身份落在合作方 guard，同名 sub 不会得到内部 guard 的身份。
#[tokio::test]
async fn same_subject_from_two_issuers_resolves_to_distinct_identities() {
    let keys = json!([
        key("internal", Some(INTERNAL), None, KEY),
        key("partner", Some(PARTNER), Some("partner"), PARTNER_KEY)
    ]);
    let plugin = AuthPlugin::new().guard(AuthGuard::new("partner").unwrap());
    let (router, mut manager) = boot_with(two_issuers(keys).load().unwrap(), plugin).await;
    let cases = [
        (
            "internal",
            KEY.as_slice(),
            INTERNAL,
            StatusCode::OK,
            "user:alice",
        ),
        (
            "partner",
            PARTNER_KEY,
            PARTNER,
            StatusCode::OK,
            "partner:alice",
        ),
        (
            "partner",
            PARTNER_KEY,
            INTERNAL,
            StatusCode::UNAUTHORIZED,
            "",
        ),
        (
            "internal",
            KEY.as_slice(),
            PARTNER,
            StatusCode::UNAUTHORIZED,
            "",
        ),
    ];
    for (kid, secret, issuer, expected, identities) in cases {
        let token = token_for(Algorithm::HS256, secret, Some(kid), issuer, "kxed-api");
        let response = router
            .clone()
            .oneshot(request("/identities", Some(&token)))
            .await
            .unwrap();
        let (status, body) = response_body(response).await;
        assert_eq!(status, expected, "kid={kid} iss={issuer}");
        if status == StatusCode::OK {
            assert_eq!(body, identities, "kid={kid} iss={issuer}");
        }
    }
    let partner = token_for(
        Algorithm::HS256,
        PARTNER_KEY,
        Some("partner"),
        PARTNER,
        "kxed-api",
    );
    let response = router
        .clone()
        .oneshot(request("/private", Some(&partner)))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    manager.shutdown().await.unwrap();
}
