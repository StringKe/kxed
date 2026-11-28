use super::support::Fixture;
use axum::{
    body::Body,
    http::{header, Request, StatusCode},
};
use kxed_core::ExposeSecret;
use kxed_plugin_auth::{AuthPrincipal, AuthSessions, LoginOptions};
use tower::ServiceExt;

/// Panel 是浏览器界面：API bearer token 的 abilities 在 Viewer 里无从表达，账户 token 不能打开 Panel 页面。
#[tokio::test]
async fn bearer_tokens_of_an_account_cannot_open_panel_pages() {
    let mut fixture = Fixture::boot().await;
    fixture.browser.login().await;
    let profile = fixture.browser.get("/account/profile").await;
    fixture
        .browser
        .post("/account/tenant", &profile.csrf(), &[("tenant", "alpha")])
        .await;
    assert_eq!(
        fixture.browser.get("/t/alpha/work").await.status,
        StatusCode::OK
    );
    let sessions = fixture.running.state::<AuthSessions>().unwrap();
    let issued = sessions
        .issue_token(
            AuthPrincipal::new("alice")
                .with_tenant("alpha")
                .with_security_stamp("1"),
            LoginOptions {
                abilities: vec!["reports:read".into()],
                ..LoginOptions::default()
            },
        )
        .await
        .unwrap();
    let request = Request::get("/t/alpha/work")
        .header(
            header::AUTHORIZATION,
            format!("Bearer {}", issued.token.expose_secret()),
        )
        .body(Body::empty())
        .unwrap();
    let response = fixture
        .browser
        .router
        .clone()
        .oneshot(request)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    fixture.running.shutdown().await.unwrap();
}
