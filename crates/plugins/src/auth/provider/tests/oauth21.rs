use super::support::{
    basic_auth, build_harness, extract_hidden_input, send_form, send_get, send_json,
};
use crate::auth::oauth::pkce_s256_challenge;
use crate::auth::provider::OAuthAuditKind;
use kxed_core::http::StatusCode;
use kxed_core::http::header::{CACHE_CONTROL, CONTENT_SECURITY_POLICY, LOCATION, X_FRAME_OPTIONS};
use serde_json::{Value, json};
use url::Url;

#[tokio::test]
async fn metadata_rfc8414_and_rfc9728_endpoints_return_expected_documents() {
    let h = build_harness(None, |_| {}).await;
    let (status, _, body) =
        send_get(&h.router, "/.well-known/oauth-authorization-server", None).await;
    assert_eq!(status, StatusCode::OK);
    let doc: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(doc["issuer"], "https://idp.example.com");
    assert_eq!(doc["code_challenge_methods_supported"], json!(["S256"]));
    assert_eq!(doc["response_types_supported"], json!(["code"]));
    assert_eq!(
        doc["registration_endpoint"],
        "https://idp.example.com/oauth2/register"
    );

    let (status, _, body) =
        send_get(&h.router, "/.well-known/oauth-protected-resource", None).await;
    assert_eq!(status, StatusCode::OK);
    let pr: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(pr["resource"], "https://api.example.com/mcp");
    assert_eq!(
        pr["authorization_servers"],
        json!(["https://idp.example.com"])
    );
}

#[tokio::test]
async fn authorize_rejects_mismatched_redirect_uri_without_redirecting() {
    let h = build_harness(None, |_| {}).await;
    let challenge = pkce_s256_challenge("verifier-with-sufficient-entropy-0123456789abcdef");
    let uri = format!(
        "/oauth2/authorize?response_type=code&client_id=web-app&redirect_uri=https://evil.example.com/cb&code_challenge={challenge}&code_challenge_method=S256"
    );
    let (status, headers, body) = send_get(&h.router, &uri, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(headers.get(LOCATION).is_none());
    assert!(body.contains("invalid_redirect_uri"));
}

#[tokio::test]
async fn authorize_enforces_pkce_s256_and_rejects_implicit_and_password_grants() {
    let h = build_harness(None, |_| {}).await;
    let cb = "https://app.example.com/callback";
    // 1. Implicit response_type=token 必须被拒绝。
    let (status, headers, _) = send_get(
        &h.router,
        &format!(
            "/oauth2/authorize?response_type=token&client_id=web-app&redirect_uri={cb}&state=s1"
        ),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    let loc = headers.get(LOCATION).unwrap().to_str().unwrap();
    assert!(loc.contains("error=unsupported_response_type"));
    assert!(loc.contains("state=s1"));

    // 2. PKCE plain 必须被拒绝。
    let (status, headers, _) = send_get(
        &h.router,
        &format!("/oauth2/authorize?response_type=code&client_id=web-app&redirect_uri={cb}&code_challenge=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa&code_challenge_method=plain"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert!(
        headers
            .get(LOCATION)
            .unwrap()
            .to_str()
            .unwrap()
            .contains("error=invalid_request")
    );

    // 3. grant_type=password 必须被拒绝。
    let (status, _, body) = send_form(
        &h.router,
        "/oauth2/token",
        Some(&basic_auth("web-app", "web-secret")),
        &[
            ("grant_type", "password"),
            ("username", "a"),
            ("password", "b"),
        ],
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let err: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(err["error"], "unsupported_grant_type");
}

#[tokio::test]
async fn consent_page_sets_security_headers_and_supports_approve_and_deny() {
    let h = build_harness(None, |_| {}).await;
    let verifier = "consent-verifier-0123456789abcdefghijklmnopqrstuvwxyz";
    let challenge = pkce_s256_challenge(verifier);
    let auth_url = format!(
        "/oauth2/authorize?response_type=code&client_id=consent-app&redirect_uri=https://third.example.com/cb&scope=openid%20profile&state=st42&code_challenge={challenge}&code_challenge_method=S256"
    );
    let (status, headers, html) = send_get(&h.router, &auth_url, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers.get(X_FRAME_OPTIONS).unwrap(), "DENY");
    assert!(
        headers
            .get(CONTENT_SECURITY_POLICY)
            .unwrap()
            .to_str()
            .unwrap()
            .contains("frame-ancestors 'none'")
    );
    assert_eq!(headers.get(CACHE_CONTROL).unwrap(), "no-store");
    let csrf = extract_hidden_input(&html, "csrf_token");

    // 拒绝同意应回跳 error=access_denied。
    let (status, headers, _) = send_form(
        &h.router,
        "/oauth2/consent",
        None,
        &[("csrf_token", &csrf), ("decision", "deny")],
    )
    .await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert!(
        headers
            .get(LOCATION)
            .unwrap()
            .to_str()
            .unwrap()
            .contains("error=access_denied")
    );

    // 批准同意应签发 code 并保存同意记录，下一次直接免弹同意页。
    let (_, _, html2) = send_get(&h.router, &auth_url, None).await;
    let csrf2 = extract_hidden_input(&html2, "csrf_token");
    let (status, headers, _) = send_form(
        &h.router,
        "/oauth2/consent",
        None,
        &[("csrf_token", &csrf2), ("decision", "approve")],
    )
    .await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert!(
        headers
            .get(LOCATION)
            .unwrap()
            .to_str()
            .unwrap()
            .contains("code=")
    );

    let (status, headers, _) = send_get(&h.router, &auth_url, None).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert!(
        headers
            .get(LOCATION)
            .unwrap()
            .to_str()
            .unwrap()
            .contains("code=")
    );
}

#[tokio::test]
async fn auth_code_replay_and_concurrent_exchange_revokes_issued_tokens() {
    let h = build_harness(None, |_| {}).await;
    let verifier = "pkce-verifier-0123456789abcdefghijklmnopqrstuvwxyz0123";
    let challenge = pkce_s256_challenge(verifier);
    let cb = "https://app.example.com/callback";
    let (status, headers, _) = send_get(
        &h.router,
        &format!(
            "/oauth2/authorize?response_type=code&client_id=web-app&redirect_uri={cb}&scope=openid%20offline_access&state=s9&code_challenge={challenge}&code_challenge_method=S256"
        ),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    let loc = Url::parse(headers.get(LOCATION).unwrap().to_str().unwrap()).unwrap();
    let code = loc
        .query_pairs()
        .find(|(k, _)| k == "code")
        .unwrap()
        .1
        .into_owned();

    // 8 协程并发兑换同一授权码：严格仅 1 次成功，其余失败并触发重放吊销。
    let mut handles = Vec::new();
    for _ in 0..8 {
        let router = h.router.clone();
        let code = code.clone();
        handles.push(tokio::spawn(async move {
            send_form(
                &router,
                "/oauth2/token",
                Some(&basic_auth("web-app", "web-secret")),
                &[
                    ("grant_type", "authorization_code"),
                    ("code", &code),
                    ("redirect_uri", cb),
                    ("code_verifier", verifier),
                ],
            )
            .await
        }));
    }
    let mut successes = Vec::new();
    let mut failures = 0;
    for handle in handles {
        let (st, _, body) = handle.await.unwrap();
        if st == StatusCode::OK {
            successes.push(serde_json::from_str::<Value>(&body).unwrap());
        } else {
            failures += 1;
        }
    }
    assert_eq!(successes.len(), 1);
    assert_eq!(failures, 7);

    // 已被重放的授权码对应的 access_token 经内省应为 inactive，且审计记录包含 TokenReplayDetected。
    let issued_access = successes[0]["access_token"].as_str().unwrap();
    let (st, _, body) = send_form(
        &h.router,
        "/oauth2/introspect",
        Some(&basic_auth("web-app", "web-secret")),
        &[("token", issued_access)],
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let introspect: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(introspect["active"], false);
    assert!(
        h.audit
            .events
            .lock()
            .iter()
            .any(|e| e.kind == OAuthAuditKind::TokenReplayDetected)
    );
}

#[tokio::test]
async fn refresh_rotation_and_replay_revokes_entire_family_plus_introspect_and_revoke() {
    let h = build_harness(None, |_| {}).await;
    let verifier = "refresh-verifier-0123456789abcdefghijklmnopqrstuvwxyz";
    let challenge = pkce_s256_challenge(verifier);
    let cb = "https://app.example.com/callback";
    let (_, headers, _) = send_get(
        &h.router,
        &format!(
            "/oauth2/authorize?response_type=code&client_id=web-app&redirect_uri={cb}&scope=openid%20offline_access%20mcp:read&code_challenge={challenge}&code_challenge_method=S256"
        ),
        None,
    )
    .await;
    let code = Url::parse(headers.get(LOCATION).unwrap().to_str().unwrap())
        .unwrap()
        .query_pairs()
        .find(|(k, _)| k == "code")
        .unwrap()
        .1
        .into_owned();

    // 首次兑换
    let (st, _, body) = send_form(
        &h.router,
        "/oauth2/token",
        Some(&basic_auth("web-app", "web-secret")),
        &[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", cb),
            ("code_verifier", verifier),
        ],
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let tok1: Value = serde_json::from_str(&body).unwrap();
    let rt1 = tok1["refresh_token"].as_str().unwrap();
    let at1 = tok1["access_token"].as_str().unwrap();

    // JWT access token 可正常内省为 active=true
    let (st, _, body) = send_form(
        &h.router,
        "/oauth2/introspect",
        Some(&basic_auth("web-app", "web-secret")),
        &[("token", at1)],
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let info: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(info["active"], true);
    assert_eq!(info["sub"], "emp_1001");

    // 正常轮换 rt1 -> rt2
    let (st, _, body) = send_form(
        &h.router,
        "/oauth2/token",
        Some(&basic_auth("web-app", "web-secret")),
        &[("grant_type", "refresh_token"), ("refresh_token", rt1)],
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let tok2: Value = serde_json::from_str(&body).unwrap();
    let rt2 = tok2["refresh_token"].as_str().unwrap();
    let at2 = tok2["access_token"].as_str().unwrap();
    assert_ne!(rt1, rt2);

    // 重放旧 rt1 -> 拒绝并吊销整条链（rt2 与 at2 全部失效）
    let (st, _, body) = send_form(
        &h.router,
        "/oauth2/token",
        Some(&basic_auth("web-app", "web-secret")),
        &[("grant_type", "refresh_token"), ("refresh_token", rt1)],
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["error"],
        "invalid_grant"
    );

    let (st, _, _) = send_form(
        &h.router,
        "/oauth2/token",
        Some(&basic_auth("web-app", "web-secret")),
        &[("grant_type", "refresh_token"), ("refresh_token", rt2)],
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    let (_, _, body) = send_form(
        &h.router,
        "/oauth2/introspect",
        Some(&basic_auth("web-app", "web-secret")),
        &[("token", at2)],
    )
    .await;
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["active"],
        false
    );
}

#[tokio::test]
async fn client_credentials_revoke_and_dynamic_registration_work_end_to_end() {
    let h = build_harness(None, |_| {}).await;
    // client_credentials 颁码 + RFC 7009 撤销 + 幂等撤销未知令牌
    let (st, _, body) = send_form(
        &h.router,
        "/oauth2/token",
        Some(&basic_auth("web-app", "web-secret")),
        &[("grant_type", "client_credentials"), ("scope", "mcp:read")],
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let tok: Value = serde_json::from_str(&body).unwrap();
    let access = tok["access_token"].as_str().unwrap();
    assert!(tok.get("refresh_token").is_none());

    let (st, _, _) = send_form(
        &h.router,
        "/oauth2/revoke",
        Some(&basic_auth("web-app", "web-secret")),
        &[("token", access)],
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (_, _, body) = send_form(
        &h.router,
        "/oauth2/introspect",
        Some(&basic_auth("web-app", "web-secret")),
        &[("token", access)],
    )
    .await;
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["active"],
        false
    );

    // 未知令牌撤销幂等 200
    let (st, _, _) = send_form(
        &h.router,
        "/oauth2/revoke",
        Some(&basic_auth("web-app", "web-secret")),
        &[("token", "unknown-token-value")],
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // RFC 7591 动态注册：缺少初始令牌返 401，携带后成功注册
    let payload = json!({
        "client_name": "MCP Local Client",
        "redirect_uris": ["http://127.0.0.1:41234/callback"],
        "grant_types": ["authorization_code", "refresh_token"],
        "scope": "openid mcp:read"
    });
    let (st, _, _) = send_json(&h.router, "/oauth2/register", None, &payload).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    let (st, _, body) = send_json(
        &h.router,
        "/oauth2/register",
        Some("init-dcr-token"),
        &payload,
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let reg: Value = serde_json::from_str(&body).unwrap();
    assert!(reg["client_id"].as_str().unwrap().starts_with("kxc_"));
    assert!(reg["client_secret"].as_str().unwrap().starts_with("kxcs_"));
}
