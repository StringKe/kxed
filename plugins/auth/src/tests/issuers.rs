use super::support::*;
use crate::{AuthConfig, AuthPolicy};
use axum::http::StatusCode;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use jsonwebtoken::Algorithm;
use kxed_core::ConfigLoader;
use serde_json::{json, Value};
use tower::ServiceExt;

const INTERNAL: &str = "https://idp.internal";
const PARTNER: &str = "https://partner.example";
const PARTNER_KEY: &[u8] = b"partner-signing-secret-partner-signing-secret";

fn key(kid: &str, issuer: Option<&str>, secret: &[u8]) -> Value {
    let mut key = json!({
        "kid": kid,
        "algorithm": "HS256",
        "material": {"format": "hmac_base64", "value": STANDARD.encode(secret)}
    });
    if let Some(issuer) = issuer {
        key["issuer"] = json!(issuer);
    }
    key
}

fn two_issuers(keys: Value) -> ConfigLoader {
    loader(AuthPolicy::Required, &[], 8_192)
        .with_override("auth.jwt.issuers", [INTERNAL, PARTNER])
        .unwrap()
        .with_override("auth.jwt.keys", keys)
        .unwrap()
}

#[test]
fn multiple_issuers_require_each_key_to_name_a_listed_issuer() {
    let section = |keys: Value| {
        two_issuers(keys)
            .load()
            .unwrap()
            .section::<AuthConfig>()
            .map(|_| ())
    };
    let unbound = json!([
        key("internal", Some(INTERNAL), KEY),
        key("partner", None, PARTNER_KEY)
    ]);
    assert!(section(unbound).is_err());
    let unlisted = json!([
        key("internal", Some(INTERNAL), KEY),
        key("partner", Some("https://other.example"), PARTNER_KEY)
    ]);
    assert!(section(unlisted).is_err());
    let bound = json!([
        key("internal", Some(INTERNAL), KEY),
        key("partner", Some(PARTNER), PARTNER_KEY)
    ]);
    assert!(section(bound).is_ok());
}

/// 合作方用自己的 key 签发内部 issuer 的 token，不能得到内部 subject 的身份。
#[tokio::test]
async fn a_key_cannot_sign_for_another_trusted_issuer() {
    let keys = json!([
        key("internal", Some(INTERNAL), KEY),
        key("partner", Some(PARTNER), PARTNER_KEY)
    ]);
    let (router, mut manager) = boot(two_issuers(keys).load().unwrap()).await;
    let cases = [
        ("internal", KEY.as_slice(), INTERNAL, StatusCode::OK),
        ("partner", PARTNER_KEY, PARTNER, StatusCode::OK),
        ("partner", PARTNER_KEY, INTERNAL, StatusCode::UNAUTHORIZED),
        (
            "internal",
            KEY.as_slice(),
            PARTNER,
            StatusCode::UNAUTHORIZED,
        ),
    ];
    for (kid, secret, issuer, expected) in cases {
        let token = token_for(Algorithm::HS256, secret, Some(kid), issuer, "kxed-api");
        let response = router
            .clone()
            .oneshot(request("/private", Some(&token)))
            .await
            .unwrap();
        assert_eq!(response.status(), expected, "kid={kid} iss={issuer}");
    }
    manager.shutdown().await.unwrap();
}
