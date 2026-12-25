use super::support::{basic_auth, build_harness, extract_hidden_input, send_form, send_get};
use crate::auth::oauth::pkce_s256_challenge;
use crate::auth::provider::{
    OAuthBearer, OAuthResourceConfig, OAuthResourceLayer, OAuthResourceVerifier,
};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use kxed_core::http::extract::Json;
use kxed_core::http::header::{LOCATION, WWW_AUTHENTICATE};
use kxed_core::http::{Router, StatusCode, get};
use serde_json::{Value, json};
use url::Url;

#[tokio::test]
async fn resource_server_layer_validates_jwt_opaque_scope_audience_and_revocation() {
    let h = build_harness(None, |_| {}).await;
    let cfg = OAuthResourceConfig::new("https://idp.example.com", "https://api.example.com/mcp")
        .with_required_scopes(vec!["mcp:read".to_owned()])
        .with_resource_metadata_url("https://idp.example.com/.well-known/oauth-protected-resource");
    let verifier = OAuthResourceVerifier::from_service(&h.service, cfg);
    let protected = Router::new()
        .route(
            "/mcp/tools",
            get(|OAuthBearer(token): OAuthBearer| async move {
                Json(json!({
                    "sub": token.subject,
                    "client_id": token.client_id,
                    "scopes": token.scopes,
                    "tenant": token.tenant,
                }))
            }),
        )
        .layer(OAuthResourceLayer::new(verifier));

    // 1. 缺失 Bearer 返 401 + RFC 9728 resource_metadata
    let (st, headers, _) = send_get(&protected, "/mcp/tools", None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    let www = headers.get(WWW_AUTHENTICATE).unwrap().to_str().unwrap();
    assert!(www.contains("error=\"invalid_token\""));
    assert!(www.contains(
        "resource_metadata=\"https://idp.example.com/.well-known/oauth-protected-resource\""
    ));

    // 2. 伪造 alg=none JWT 严拒
    let forged_hdr = URL_SAFE_NO_PAD.encode(r#"{"alg":"none","typ":"at+jwt"}"#);
    let forged_body = URL_SAFE_NO_PAD.encode(
        r#"{"iss":"https://idp.example.com","sub":"attacker","aud":["https://api.example.com/mcp"],"exp":9999999999,"scope":"mcp:read"}"#,
    );
    let forged = format!("{forged_hdr}.{forged_body}.");
    let (st, _, _) = send_get(&protected, "/mcp/tools", Some(&forged)).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // 3. 签发带 mcp:read 的 JWT access token -> 通过并提取主体与租户
    let (st, _, body) = send_form(
        &h.router,
        "/oauth2/token",
        Some(&basic_auth("web-app", "web-secret")),
        &[("grant_type", "client_credentials"), ("scope", "mcp:read")],
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let jwt_token = serde_json::from_str::<Value>(&body).unwrap()["access_token"]
        .as_str()
        .unwrap()
        .to_owned();

    let (st, _, body) = send_get(&protected, "/mcp/tools", Some(&jwt_token)).await;
    assert_eq!(st, StatusCode::OK);
    let resp: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(resp["client_id"], "web-app");

    // 4. 签发缺少 mcp:read 的 Opaque token -> 403 insufficient_scope
    let verifier_pkce = "resource-opaque-verifier-0123456789abcdefghijklmnop";
    let challenge = pkce_s256_challenge(verifier_pkce);
    let cb = "https://third.example.com/cb";
    let (_, _, html) = send_get(
        &h.router,
        &format!("/oauth2/authorize?response_type=code&client_id=consent-app&redirect_uri={cb}&scope=openid&code_challenge={challenge}&code_challenge_method=S256"),
        None,
    )
    .await;
    let csrf = extract_hidden_input(&html, "csrf_token");
    let (_, headers, _) = send_form(
        &h.router,
        "/oauth2/consent",
        None,
        &[("csrf_token", &csrf), ("decision", "approve")],
    )
    .await;
    let code = Url::parse(headers.get(LOCATION).unwrap().to_str().unwrap())
        .unwrap()
        .query_pairs()
        .find(|(k, _)| k == "code")
        .unwrap()
        .1
        .into_owned();
    let (_, _, body) = send_form(
        &h.router,
        "/oauth2/token",
        Some(&basic_auth("consent-app", "consent-secret")),
        &[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", cb),
            ("code_verifier", verifier_pkce),
        ],
    )
    .await;
    let opaque_token = serde_json::from_str::<Value>(&body).unwrap()["access_token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(opaque_token.starts_with("kxat_"));

    let (st, headers, _) = send_get(&protected, "/mcp/tools", Some(&opaque_token)).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert!(
        headers
            .get(WWW_AUTHENTICATE)
            .unwrap()
            .to_str()
            .unwrap()
            .contains("insufficient_scope")
    );

    // 5. 撤销 JWT 后资源端立即拒绝
    let (st, _, _) = send_form(
        &h.router,
        "/oauth2/revoke",
        Some(&basic_auth("web-app", "web-secret")),
        &[("token", &jwt_token)],
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _, _) = send_get(&protected, "/mcp/tools", Some(&jwt_token)).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
}
