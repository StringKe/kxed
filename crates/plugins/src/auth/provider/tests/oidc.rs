use super::support::{
    TEST_RSA_PEM, basic_auth, build_harness, extract_hidden_input, generate_p256_pkcs8_pem,
    send_form, send_get,
};
use crate::auth::oauth::pkce_s256_challenge;
use crate::auth::provider::{
    BACKCHANNEL_LOGOUT_EVENT, LogoutDeliveryStatus, OAuthProviderService, SigningKey, SigningKeySet,
};
use crate::http_client::{HttpClient, HttpClientConfig};
use axum::Router;
use axum::extract::Form;
use axum::http::header::{LOCATION, SET_COOKIE, USER_AGENT};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use parking_lot::Mutex;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::net::TcpListener;
use url::Url;

#[tokio::test]
async fn oidc_discovery_jwks_rotation_id_token_and_userinfo_work() {
    let h = build_harness(None, |_| {}).await;
    // Discovery 与 JWKS
    let (st, _, body) = send_get(&h.router, "/.well-known/openid-configuration", None).await;
    assert_eq!(st, StatusCode::OK);
    let disc: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(disc["backchannel_logout_supported"], true);
    assert_eq!(
        disc["jwks_uri"],
        "https://idp.example.com/.well-known/jwks.json"
    );

    let (st, _, body) = send_get(&h.router, "/.well-known/jwks.json", None).await;
    assert_eq!(st, StatusCode::OK);
    let jwks: Value = serde_json::from_str(&body).unwrap();
    let keys = jwks["keys"].as_array().unwrap();
    assert_eq!(keys.len(), 2);
    assert_eq!(keys[0]["kid"], "rsa-v1");
    assert_eq!(keys[0]["kty"], "RSA");
    assert_eq!(keys[1]["kid"], "ec-v0");
    assert_eq!(keys[1]["kty"], "EC");
    assert_eq!(keys[1]["crv"], "P-256");

    // 授权码 + nonce 换取 ID Token 与 Access Token
    let verifier = "oidc-pkce-verifier-0123456789abcdefghijklmnopqrstuvwxyz";
    let challenge = pkce_s256_challenge(verifier);
    let cb = "https://app.example.com/callback";
    let (_, headers, _) = send_get(
        &h.router,
        &format!(
            "/oauth2/authorize?response_type=code&client_id=web-app&redirect_uri={cb}&scope=openid%20profile%20email&nonce=nonce-abc&code_challenge={challenge}&code_challenge_method=S256"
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
    let tok: Value = serde_json::from_str(&body).unwrap();
    let id_token = tok["id_token"].as_str().unwrap();
    let access_token = tok["access_token"].as_str().unwrap();

    // 使用密钥集验签 ID Token，核对所有 OIDC Core 标准与扩展声明
    let (hdr, claims): (_, Value) = h
        .service
        .verifying_keys()
        .verify_jwt(id_token, Some("JWT"))
        .unwrap();
    assert_eq!(hdr.kid.as_deref(), Some("rsa-v1"));
    assert_eq!(claims["iss"], "https://idp.example.com");
    assert_eq!(claims["sub"], "emp_1001");
    assert_eq!(claims["aud"], "web-app");
    assert_eq!(claims["nonce"], "nonce-abc");
    assert_eq!(claims["sid"], "sess_alice_1");
    assert_eq!(claims["acr"], "urn:kxed:acr:mfa");
    assert_eq!(claims["amr"], serde_json::json!(["pwd", "mfa"]));
    assert_eq!(claims["tid"], "tenant_acme");
    assert_eq!(claims["email"], "alice@example.com");
    assert_eq!(claims["employee_no"], "001001");
    assert!(claims["at_hash"].as_str().is_some());

    // /userinfo 实时返回档案；停用账户后立即 401
    let (st, _, body) = send_get(&h.router, "/oauth2/userinfo", Some(access_token)).await;
    assert_eq!(st, StatusCode::OK);
    let info: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(info["sub"], "emp_1001");
    assert_eq!(info["name"], "Alice Chen");

    h.subjects
        .disabled_subjects
        .lock()
        .push("emp_1001".to_owned());
    let (st, _, _) = send_get(&h.router, "/oauth2/userinfo", Some(access_token)).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // 验证密钥轮换：用新 ES256 主密钥 + 旧 RSA 密钥构建新密钥集，旧 RSA id_token 仍能验签通过
    let ec_new =
        SigningKey::from_ec_p256_pem(Some("ec-v2".to_owned()), &generate_p256_pkcs8_pem()).unwrap();
    let rsa_old = SigningKey::from_rsa_pem(Some("rsa-v1".to_owned()), TEST_RSA_PEM).unwrap();
    let rotated = SigningKeySet::new(ec_new, vec![rsa_old]).unwrap();
    let (_, verified): (_, Value) = rotated
        .verifying_set()
        .verify_jwt(id_token, Some("JWT"))
        .unwrap();
    assert_eq!(verified["sub"], "emp_1001");
}

#[tokio::test]
async fn prompt_none_login_and_max_age_enforce_reauthentication() {
    let h = build_harness(None, |_| {}).await;
    let challenge = pkce_s256_challenge("prompt-verifier-0123456789abcdefghijklmnopqrstuvwxyz");
    let cb = "https://app.example.com/callback";

    // prompt=login 强制跳登录页
    let (st, headers, _) = send_get(
        &h.router,
        &format!("/oauth2/authorize?response_type=code&client_id=web-app&redirect_uri={cb}&prompt=login&code_challenge={challenge}&code_challenge_method=S256"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::SEE_OTHER);
    assert!(
        headers
            .get(LOCATION)
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("/account/login?force=1")
    );

    // max_age=0 且 auth_time 较旧 + prompt=none 必须返 login_required
    if let Some(sess) = h.subjects.active_session.lock().as_mut() {
        sess.auth_time -= 600;
    }
    let (st, headers, _) = send_get(
        &h.router,
        &format!("/oauth2/authorize?response_type=code&client_id=web-app&redirect_uri={cb}&prompt=none&max_age=60&code_challenge={challenge}&code_challenge_method=S256"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::SEE_OTHER);
    assert!(
        headers
            .get(LOCATION)
            .unwrap()
            .to_str()
            .unwrap()
            .contains("error=login_required")
    );

    // 未登录 + prompt=none 返 login_required
    *h.subjects.active_session.lock() = None;
    let (st, headers, _) = send_get(
        &h.router,
        &format!("/oauth2/authorize?response_type=code&client_id=web-app&redirect_uri={cb}&prompt=none&code_challenge={challenge}&code_challenge_method=S256"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::SEE_OTHER);
    assert!(
        headers
            .get(LOCATION)
            .unwrap()
            .to_str()
            .unwrap()
            .contains("error=login_required")
    );
}

#[tokio::test]
async fn rp_initiated_and_backchannel_logout_with_retry_succeed() {
    let attempts = Arc::new(AtomicUsize::new(0));
    let received_tokens = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
    let att_clone = Arc::clone(&attempts);
    let rec_clone = Arc::clone(&received_tokens);
    let rp_app = Router::new().route(
        "/backchannel-logout",
        post(
            move |headers: HeaderMap, Form(form): Form<HashMap<String, String>>| {
                let att = Arc::clone(&att_clone);
                let rec = Arc::clone(&rec_clone);
                async move {
                    let n = att.fetch_add(1, Ordering::SeqCst);
                    let ua = headers
                        .get(USER_AGENT)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or_default()
                        .to_owned();
                    if n == 0 {
                        return StatusCode::INTERNAL_SERVER_ERROR;
                    }
                    if let Some(tok) = form.get("logout_token") {
                        rec.lock().push((ua, tok.clone()));
                    }
                    StatusCode::OK
                }
            },
        ),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let rp_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, rp_app).await;
    });
    let logout_url = format!("http://{addr}/backchannel-logout");

    let h = build_harness(None, |cfg| {
        cfg.allow_insecure_http = true;
        cfg.clients[0].backchannel_logout_uri = Some(logout_url.clone());
    })
    .await;
    let http = HttpClient::new(&HttpClientConfig::default()).unwrap();
    let service = Arc::new(
        OAuthProviderService::new(
            h.service.config().clone(),
            SigningKeySet::new(
                SigningKey::from_rsa_pem(Some("rsa-v1".to_owned()), TEST_RSA_PEM).unwrap(),
                vec![],
            )
            .unwrap(),
            Arc::clone(h.service.store()),
            Arc::clone(&h.subjects) as Arc<dyn crate::auth::provider::OAuthSubjectSource>,
        )
        .unwrap()
        .with_http_client(http),
    );
    let router = crate::auth::provider::oauth_provider_router(Arc::clone(&service));

    // 先完成一次授权码交换，使 web-app 与主体建立活跃关系并拿到 id_token
    let verifier = "logout-verifier-0123456789abcdefghijklmnopqrstuvwxyz";
    let challenge = pkce_s256_challenge(verifier);
    let cb = "https://app.example.com/callback";
    let (_, headers, _) = send_get(
        &router,
        &format!("/oauth2/authorize?response_type=code&client_id=web-app&redirect_uri={cb}&scope=openid&code_challenge={challenge}&code_challenge_method=S256"),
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
    let (_, _, body) = send_form(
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
    .await;
    let id_token = serde_json::from_str::<Value>(&body).unwrap()["id_token"]
        .as_str()
        .unwrap()
        .to_owned();

    // 不带 id_token_hint 访问 GET /oauth2/logout 必须展示 CSRF 确认页
    let (st, _, html) = send_get(&router, "/oauth2/logout", None).await;
    assert_eq!(st, StatusCode::OK);
    let _csrf = extract_hidden_input(&html, "csrf_token");

    // 带有效 id_token_hint 与精确匹配的 post_logout_redirect_uri 直接完成 RP-Initiated Logout
    let (st, headers, _) = send_get(
        &router,
        &format!(
            "/oauth2/logout?id_token_hint={id_token}&post_logout_redirect_uri=https://app.example.com/logged-out&state=bye"
        ),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::SEE_OTHER);
    assert_eq!(
        headers.get(LOCATION).unwrap(),
        "https://app.example.com/logged-out?state=bye"
    );
    assert!(headers.get(SET_COOKIE).is_some());

    // 首次投递故意返回 500，进入退避；手动将 next_attempt_at 拉回当前后重试成功
    assert_eq!(service.process_due_logout_deliveries(10).await.unwrap(), 0);
    let due_later = service
        .store()
        .claim_due_logout_deliveries("test-requeue", i64::MAX, i64::MAX, 10)
        .await
        .unwrap();
    assert_eq!(due_later.len(), 1);
    assert_eq!(due_later[0].attempts, 1);
    assert!(
        service
            .store()
            .update_logout_delivery(
                &due_later[0].jti,
                "test-requeue",
                LogoutDeliveryStatus::Pending,
                1,
                0,
                None,
            )
            .await
            .unwrap()
    );
    assert_eq!(service.process_due_logout_deliveries(10).await.unwrap(), 1);

    // 验证收到的 logout_token 符合 Back-Channel Logout 1.0 规范（无 nonce、带 events、非空 User-Agent）
    let received = received_tokens.lock().clone();
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].0, "kxed-oauth-provider/1.0");
    let (_, claims): (_, Value) = service
        .verifying_keys()
        .verify_jwt(&received[0].1, Some("logout+jwt"))
        .unwrap();
    assert_eq!(claims["sub"], "emp_1001");
    assert_eq!(claims["aud"], "web-app");
    assert!(claims.get("nonce").is_none());
    assert!(claims["events"].get(BACKCHANNEL_LOGOUT_EVENT).is_some());

    // 验证额外自定义声明（如 deactivate）可经 API 派发
    let mut extra = Map::new();
    extra.insert("action".to_owned(), Value::String("deactivate".to_owned()));
    let count = service
        .dispatch_backchannel_logout("emp_1001", None, extra)
        .await
        .unwrap();
    assert_eq!(count, 1);

    rp_handle.abort();
}

#[tokio::test]
async fn rp_initiated_logout_blocks_cross_site_and_cross_subject_triggers() {
    let h = build_harness(None, |_| {}).await;
    let now = crate::auth::provider::crypto::now_unix_secs().unwrap();

    // 1. 无 id_token_hint 访问 GET /oauth2/logout 只展示确认页，不结束本地会话。
    let (st, headers, html) = send_get(&h.router, "/oauth2/logout", None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(headers.get(SET_COOKIE).is_none());
    let alice_csrf = extract_hidden_input(&html, "csrf_token");

    // 2. 携带伪造/无效 id_token_hint：无重定向时展示确认页不直接登出；带重定向时返 400 且不登出、不重定向。
    let (st, headers, html) = send_get(
        &h.router,
        "/oauth2/logout?id_token_hint=not-a-valid-jwt",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(headers.get(SET_COOKIE).is_none());
    assert!(headers.get(LOCATION).is_none());
    let _ = extract_hidden_input(&html, "csrf_token");

    let (st, headers, _) = send_get(
        &h.router,
        "/oauth2/logout?id_token_hint=not-a-valid-jwt&post_logout_redirect_uri=https://app.example.com/logged-out",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert!(headers.get(SET_COOKIE).is_none());
    assert!(headers.get(LOCATION).is_none());

    // 3. 携带他人（emp_9999）的合法签名 id_token_hint：不得绕过确认页强登当前用户（emp_1001）。
    let rsa_key = SigningKey::from_rsa_pem(Some("rsa-v1".to_owned()), TEST_RSA_PEM).unwrap();
    let key_set = SigningKeySet::new(rsa_key, vec![]).unwrap();
    let bob_id_token = key_set
        .sign_jwt(
            "JWT",
            &serde_json::json!({
                "iss": "https://idp.example.com",
                "sub": "emp_9999",
                "aud": "web-app",
                "sid": "sess_bob_1",
                "iat": now - 60,
                "exp": now + 300
            }),
        )
        .unwrap();
    let (st, headers, html) = send_get(
        &h.router,
        &format!(
            "/oauth2/logout?id_token_hint={bob_id_token}&post_logout_redirect_uri=https://app.example.com/logged-out"
        ),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(headers.get(SET_COOKIE).is_none());
    assert!(headers.get(LOCATION).is_none());
    let _ = extract_hidden_input(&html, "csrf_token");

    // 4. 未注册的 post_logout_redirect_uri 必须拒绝且不登出。
    let expired_alice_id_token = key_set
        .sign_jwt(
            "JWT",
            &serde_json::json!({
                "iss": "https://idp.example.com",
                "sub": "emp_1001",
                "aud": "web-app",
                "sid": "sess_alice_1",
                "iat": now - 3600,
                "exp": now - 1800
            }),
        )
        .unwrap();
    let (st, headers, _) = send_get(
        &h.router,
        &format!(
            "/oauth2/logout?id_token_hint={expired_alice_id_token}&post_logout_redirect_uri=https://evil.example.com/phish"
        ),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert!(headers.get(SET_COOKIE).is_none());
    assert!(headers.get(LOCATION).is_none());

    // 5. POST /oauth2/logout 缺少 CSRF 或使用匿名/他会话签发的 CSRF 均被 403 拒绝且不登出。
    let (st, headers, _) = send_form(&h.router, "/oauth2/logout", None, &[]).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert!(headers.get(SET_COOKIE).is_none());

    let saved_alice = h.subjects.active_session.lock().clone();
    *h.subjects.active_session.lock() = None;
    let (_, _, anon_html) = send_get(&h.router, "/oauth2/logout", None).await;
    let anon_csrf = extract_hidden_input(&anon_html, "csrf_token");
    *h.subjects.active_session.lock() = saved_alice;
    let (st, headers, _) = send_form(
        &h.router,
        "/oauth2/logout",
        None,
        &[("csrf_token", &anon_csrf)],
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert!(headers.get(SET_COOKIE).is_none());

    // 6. 当前会话确认页签发的合法 CSRF POST 可完成登出。
    let (st, headers, _) = send_form(
        &h.router,
        "/oauth2/logout",
        None,
        &[("csrf_token", &alice_csrf)],
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(headers.get(SET_COOKIE).is_some());

    // 7. 已过期但签名与主体匹配当前会话的 id_token_hint + 精确匹配 post_logout_redirect_uri 允许直接完成 RP-Initiated Logout。
    let (st, headers, _) = send_get(
        &h.router,
        &format!(
            "/oauth2/logout?id_token_hint={expired_alice_id_token}&post_logout_redirect_uri=https://app.example.com/logged-out&state=expired-ok"
        ),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::SEE_OTHER);
    assert_eq!(
        headers.get(LOCATION).unwrap(),
        "https://app.example.com/logged-out?state=expired-ok"
    );
    assert!(headers.get(SET_COOKIE).is_some());
}
