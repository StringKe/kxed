use super::support::*;
use crate::auth::jsonwebtoken::{encode, EncodingKey, Header};
use crate::auth::AuthPolicy;
use axum::http::StatusCode;
use serde_json::{json, Value};
use tower::ServiceExt;

fn signed(tenant: Option<Value>) -> String {
    signed_with("tenant", tenant)
}

fn signed_with(claim: &str, value: Option<Value>) -> String {
    let mut header = Header::new(jsonwebtoken::Algorithm::HS256);
    header.kid = Some("main".to_owned());
    let mut claims = json!({
        "sub": "alice", "role": "admin",
        "iss": "https://issuer.example", "aud": "kxed-api",
        "exp": jsonwebtoken::get_current_timestamp() + 600,
    });
    if let Some(value) = value {
        claims[claim] = value;
    }
    encode(&header, &claims, &EncodingKey::from_secret(KEY).unwrap()).unwrap()
}

/// 字符串 `jti` 成为身份的凭据标识；其他形状不拒绝这张 JWT，只是不带标识。
#[tokio::test]
async fn a_string_jti_becomes_the_credential_id_and_other_shapes_are_ignored() {
    let (router, mut manager) = boot(repository(AuthPolicy::Required, &[], 8_192)).await;
    let cases = [
        (Some(json!("device-1")), "device-1"),
        (Some(json!(7)), ""),
        (Some(json!("")), ""),
        (Some(json!("j".repeat(257))), ""),
        (None, ""),
    ];
    for (jti, expected) in cases {
        let response = router
            .clone()
            .oneshot(request(
                "/private/credential",
                Some(&signed_with("jti", jti.clone())),
            ))
            .await
            .unwrap();
        assert_eq!(
            response_body(response).await,
            (StatusCode::OK, expected.to_owned()),
            "{jti:?}"
        );
    }
    manager.shutdown().await.unwrap();
}

/// `tenant_claim` 只指定租户从哪个 claim 取：缺失得到无租户身份，存在但类型错误或为空仍拒绝。
#[tokio::test]
async fn configured_tenant_claim_is_optional_but_must_be_well_formed_when_present() {
    let (router, mut manager) = boot(repository(AuthPolicy::Required, &[], 8_192)).await;
    let response = router
        .clone()
        .oneshot(request("/private", Some(&signed(None))))
        .await
        .unwrap();
    assert_eq!(
        response_body(response).await,
        (StatusCode::OK, "alice||admin".to_owned())
    );
    for tenant in [json!(""), json!(7), json!(null), json!(["tenant-a"])] {
        let response = router
            .clone()
            .oneshot(request("/private", Some(&signed(Some(tenant.clone())))))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{tenant}");
    }
    manager.shutdown().await.unwrap();
}
