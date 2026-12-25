//! Fly 账户 Passkey（WebAuthn / FIDO2）HTTP 端点与页面渲染集成测试。

use super::support::{Browser, Fixture};
use crate::auth::{MemoryPasskeyStore, PasskeyCredential, PasskeyStore};
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

async fn post_json(
    browser: &mut Browser,
    path: &str,
    body: Value,
    csrf_header: Option<&str>,
) -> (StatusCode, Value) {
    let mut req = Request::builder()
        .method("POST")
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(cookie) = &browser.cookie {
        req = req.header(header::COOKIE, cookie);
    }
    if let Some(csrf) = csrf_header {
        req = req.header("x-csrf-token", csrf);
    }
    let response = browser
        .router
        .clone()
        .oneshot(req.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    for set in response.headers().get_all(header::SET_COOKIE) {
        let pair = set.to_str().unwrap().split(';').next().unwrap();
        let name = pair.split('=').next().unwrap();
        let mut jar: Vec<&str> = browser.cookie.as_deref().map_or_else(Vec::new, |jar| {
            jar.split("; ")
                .filter(|kept| kept.split('=').next() != Some(name))
                .collect()
        });
        jar.push(pair);
        browser.cookie = Some(jar.join("; "));
    }
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let parsed: Value = serde_json::from_slice(&bytes).unwrap_or_else(|_| {
        panic!(
            "expected JSON response for {path}, got: {}",
            String::from_utf8_lossy(&bytes)
        )
    });
    (status, parsed)
}

#[tokio::test]
async fn disabled_passkeys_render_nothing_and_return_404() {
    let mut fixture = Fixture::boot().await;
    let login = fixture.browser.get("/account/login").await;
    assert_eq!(login.status, StatusCode::OK);
    assert!(!login.html.contains("data-kxed-passkey-login"));
    assert!(!login.html.contains("/account/login/passkey/start"));

    let req = Request::builder()
        .method("GET")
        .uri("/account/passkeys")
        .body(Body::empty())
        .unwrap();
    let missing = fixture.browser.router.clone().oneshot(req).await.unwrap();
    assert_ne!(missing.status(), StatusCode::OK);
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn login_page_and_passkey_login_start_contract() {
    let store = MemoryPasskeyStore::new();
    let mut fixture = Fixture::with_passkeys(store).await;

    let login = fixture.browser.get("/account/login").await;
    assert_eq!(login.status, StatusCode::OK);
    assert!(login.html.contains("data-kxed-passkey-login"));
    assert!(login.html.contains("data-kxed-passkey-conditional"));
    assert!(
        login
            .html
            .contains(r#"data-kxed-passkey-start="/account/login/passkey/start""#)
    );
    assert!(
        login
            .html
            .contains(r#"data-kxed-passkey-finish="/account/login/passkey/finish""#)
    );
    assert!(login.html.contains("data-kxed-passkey-csrf="));
    let csrf = login.csrf();

    // 缺少 CSRF 返回 403
    let (status, err) = post_json(
        &mut fixture.browser,
        "/account/login/passkey/start",
        json!({}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(err["error"], "csrf_rejected");

    // 无用户名 Discoverable / Conditional UI 模式
    let (status, start_resp) = post_json(
        &mut fixture.browser,
        "/account/login/passkey/start",
        json!({}),
        Some(&csrf),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(start_resp["publicKey"]["challenge"].is_string());
    assert_eq!(start_resp["publicKey"]["rpId"], "localhost");

    // 带用户名（即使不存在也降级为 discoverable，不泄露用户存在性）
    let (status, named_resp) = post_json(
        &mut fixture.browser,
        "/account/login/passkey/start",
        json!({ "csrf": csrf, "username": "nonexistent-user" }),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(named_resp["publicKey"]["challenge"].is_string());
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn passkey_management_page_register_start_and_delete_ownership() {
    let store = MemoryPasskeyStore::new();
    let mut fixture = Fixture::with_passkeys(store.clone()).await;

    // 未登录访问 /account/passkeys 跳转登录页
    let anon = fixture.browser.get("/account/passkeys").await;
    assert_eq!(anon.status, StatusCode::SEE_OTHER);
    assert_eq!(anon.location.as_deref(), Some("/account/login"));

    // 登录 alice
    let login = fixture.browser.get("/account/login").await;
    let login_csrf = login.csrf();
    let signed_in = fixture
        .browser
        .post(
            "/account/login",
            login_csrf.as_str(),
            &[("username", "alice"), ("password", "correct-password")],
        )
        .await;
    assert_eq!(signed_in.status, StatusCode::SEE_OTHER);

    // 预置两条密钥：一条属于 alice，一条属于 bob（验证跨用户删除隔离）
    let viewer = fixture.viewer().await;
    let alice_subject = viewer.subject().unwrap().to_owned();
    let alice_id = kxed_utils::id::next_id_i64();
    let bob_id = kxed_utils::id::next_id_i64();
    store
        .save(PasskeyCredential {
            id: alice_id,
            subject: alice_subject.clone(),
            credential_id: b"alice-cred-1".to_vec(),
            passkey_json: r#"{"stub":"alice"}"#.to_owned(),
            name: "MacBook Pro".to_owned(),
            transports: vec!["internal".to_owned()],
            sign_count: 2,
            created_at: 1_700_000_000,
            last_used_at: Some(1_700_000_500),
        })
        .await
        .unwrap();
    store
        .save(PasskeyCredential {
            id: bob_id,
            subject: "bob-other".to_owned(),
            credential_id: b"bob-cred-1".to_vec(),
            passkey_json: r#"{"stub":"bob"}"#.to_owned(),
            name: "Bob Key".to_owned(),
            transports: vec!["usb".to_owned()],
            sign_count: 0,
            created_at: 1_700_000_000,
            last_used_at: None,
        })
        .await
        .unwrap();

    // 账户中心页面展示已绑定设备、新增按钮、1Password 忽略属性与 SubNavigation
    let page = fixture.browser.get("/account/passkeys").await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.html.contains("data-kxed-passkey-register"));
    assert!(
        page.html
            .contains(r#"data-kxed-passkey-start="/account/passkeys/register/start""#)
    );
    assert!(
        page.html
            .contains(r#"data-kxed-passkey-finish="/account/passkeys/register/finish""#)
    );
    assert!(page.html.contains(r#"data-1p-ignore="true""#));
    assert!(page.html.contains("MacBook Pro"));
    assert!(!page.html.contains("Bob Key"));
    let csrf = page.csrf();

    // register/start 返回 CreationChallengeResponse JSON，包含 excludeCredentials
    let (status, reg_start) = post_json(
        &mut fixture.browser,
        "/account/passkeys/register/start",
        json!({}),
        Some(&csrf),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(reg_start["publicKey"]["challenge"].is_string());
    assert_eq!(reg_start["publicKey"]["rp"]["id"], "localhost");
    assert_eq!(
        reg_start["publicKey"]["excludeCredentials"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );

    // 越权删除 bob 的密钥应被拒绝（404）
    let (status, _) = post_json(
        &mut fixture.browser,
        "/account/passkeys/delete",
        json!({ "id": bob_id.to_string() }),
        Some(&csrf),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(store.list_by_subject("bob-other").await.unwrap().len(), 1);

    // 删除自己的密钥成功（JSON 模式）
    let (status, del_resp) = post_json(
        &mut fixture.browser,
        "/account/passkeys/delete",
        json!({ "id": alice_id.to_string() }),
        Some(&csrf),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(del_resp["ok"], true);
    assert!(
        store
            .list_by_subject(&alice_subject)
            .await
            .unwrap()
            .is_empty()
    );
    fixture.running.shutdown().await.unwrap();
}
