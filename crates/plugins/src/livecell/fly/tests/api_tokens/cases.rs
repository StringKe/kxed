use super::{boot, extract_hidden, extract_token, recv_event};
use crate::auth::AuthSessions;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use kxed_livecell::fly::account::{ApiTokenError, ApiTokenService};
use kxed_livecell::Viewer;
use tower::ServiceExt;

#[tokio::test]
async fn pat_routes_and_profile_entry_stay_absent_when_disabled() {
    let (mut running, _, mut browser, _) = boot(false).await;
    browser.login().await;
    let profile = browser.get("/account/profile").await;
    assert_eq!(profile.status, StatusCode::OK);
    assert!(
        !profile.html.contains("/account/tokens"),
        "{}",
        profile.html
    );
    let req = Request::get("/account/tokens")
        .header(header::COOKIE, browser.cookie.as_deref().unwrap())
        .body(Body::empty())
        .unwrap();
    let reply = browser.router.clone().oneshot(req).await.unwrap();
    assert_eq!(reply.status(), StatusCode::NOT_FOUND);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn end_to_end_pat_issue_bearer_auth_whitelist_csrf_audit_and_revoke() {
    let (mut running, accounts, mut browser, mut events) = boot(true).await;

    let anon = browser.get("/account/tokens").await;
    assert_eq!(anon.status, StatusCode::SEE_OTHER);
    assert!(anon.location.as_deref().unwrap().contains("/account/login"));

    browser.login().await;
    let profile = browser.get("/account/profile").await;
    assert_eq!(profile.status, StatusCode::OK);
    assert!(profile.html.contains("/account/tokens"), "{}", profile.html);
    browser
        .post("/account/tenant", &profile.csrf(), &[("tenant", "alpha")])
        .await;

    let zh_page = browser.get_in("/account/tokens", "zh-CN").await;
    assert_eq!(zh_page.status, StatusCode::OK);
    assert!(zh_page.html.contains("创建 API 令牌") && zh_page.html.contains("暂无有效 API 令牌"));

    let bad_csrf_fields = [
        ("name", "CI"),
        ("abilities", "reports:read"),
        ("expires_in_days", "30"),
    ];
    let bad_csrf = browser
        .post("/account/tokens", "wrong-csrf", &bad_csrf_fields)
        .await;
    assert_eq!(bad_csrf.status, StatusCode::FORBIDDEN);

    let tokens_page = browser.get("/account/tokens").await;
    assert_eq!(tokens_page.status, StatusCode::OK);
    assert!(
        tokens_page.html.contains("<select")
            && tokens_page.html.contains("id=\"kxed-fly-pat-expiry\"")
            && tokens_page.html.contains("class=\"kxed-select\""),
        "{}",
        tokens_page.html
    );
    assert!(tokens_page.html.contains("name=\"expires_in_days\""));
    assert!(tokens_page.html.contains("data-kxed-layout=\"app\""));
    let body = tokens_page
        .html
        .split_once("<body")
        .map_or(tokens_page.html.as_str(), |(_, rest)| rest);
    assert!(!body.contains("kxed-panel-sidebar"));
    assert!(!body.contains("kxed-panel-toggle"));
    assert!(tokens_page.html.contains("runtime.js"));
    assert!(tokens_page.html.contains("alpine-csp.min.js"));
    let csrf = tokens_page.csrf();

    let empty_fields = [("name", "NoAbilities"), ("expires_in_days", "30")];
    let empty_res = browser.post("/account/tokens", &csrf, &empty_fields).await;
    assert_eq!(empty_res.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        empty_res.html.contains("Select at least one ability"),
        "empty abilities with non-empty catalog must show validation error: {}",
        empty_res.html
    );

    let forged_fields = [
        ("name", "Forged"),
        ("abilities", "admin:delete"),
        ("expires_in_days", "30"),
    ];
    let forged = browser.post("/account/tokens", &csrf, &forged_fields).await;
    assert_eq!(forged.status, StatusCode::UNPROCESSABLE_ENTITY);

    let over_fields = [
        ("name", "TooLongLife"),
        ("abilities", "reports:read"),
        ("expires_in_days", "365"),
    ];
    let over_limit = browser.post("/account/tokens", &csrf, &over_fields).await;
    assert_eq!(over_limit.status, StatusCode::UNPROCESSABLE_ENTITY);

    let issued = browser
        .post(
            "/account/tokens",
            &csrf,
            &[
                ("name", "Analytics Sync"),
                ("abilities", "reports:read"),
                ("abilities", "events:write"),
                ("expires_in_days", "30"),
            ],
        )
        .await;
    assert_eq!(issued.status, StatusCode::OK, "{}", issued.html);
    let plain_token = extract_token(&issued.html);
    assert!(plain_token.starts_with("kxt2_"), "{plain_token}");
    assert!(issued.html.contains("not be able to see this token again"));

    let refreshed = browser.get("/account/tokens").await;
    assert_eq!(refreshed.status, StatusCode::OK);
    assert!(!refreshed.html.contains(&plain_token), "{}", refreshed.html);
    for text in ["Analytics Sync", "Read reports", "Write events"] {
        assert!(refreshed.html.contains(text));
    }

    let router = browser.router.clone();
    let call_api = |path: &str, token: &str| {
        let router = router.clone();
        let path = path.to_owned();
        let header_value = format!("Bearer {token}");
        async move {
            let req = Request::get(&path)
                .header(header::AUTHORIZATION, header_value)
                .body(Body::empty())
                .unwrap();
            router.oneshot(req).await.unwrap().status()
        }
    };

    assert_eq!(call_api("/api/reports", &plain_token).await, StatusCode::OK);
    assert_eq!(
        call_api("/api/admin-delete", &plain_token).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call_api("/t/alpha/work", &plain_token).await,
        StatusCode::FORBIDDEN
    );

    let token_id = extract_hidden(&refreshed.html, "token_id");
    let token_viewer = Viewer::authenticated("alice")
        .with_guard("user")
        .with_tenant("alpha")
        .with_auth_session(token_id.as_str());
    assert_eq!(
        accounts.list(&token_viewer).await,
        Err(ApiTokenError::Denied)
    );

    let sessions = running.require_state::<AuthSessions>().unwrap();
    let cookie_id = sessions
        .sessions("alice")
        .await
        .unwrap()
        .into_iter()
        .find(|info| info.kind == crate::auth::AuthKind::Session)
        .unwrap()
        .id;
    let csrf = refreshed.csrf();
    let p = "/account/tokens/revoke";
    let res = browser.post(p, &csrf, &[("token_id", &cookie_id)]).await;
    assert_eq!(res.status, StatusCode::NOT_FOUND);
    assert_eq!(browser.get("/account/tokens").await.status, StatusCode::OK);

    let res = browser.post(p, &csrf, &[("token_id", &token_id)]).await;
    assert_eq!(res.status, StatusCode::SEE_OTHER);
    assert_eq!(
        call_api("/api/reports", &plain_token).await,
        StatusCode::UNAUTHORIZED
    );

    let mut recorded = Vec::new();
    for _ in 0..3 {
        recorded.push(recv_event(&mut events).await);
    }
    let has = |action: &str, detail: &str| {
        recorded
            .iter()
            .any(|(a, actor, d)| a == action && actor == "alice" && d.as_deref() == Some(detail))
    };
    assert!(has("token_issued", "Analytics Sync"), "{recorded:?}");
    assert!(has("revoke", "1"), "{recorded:?}");
    running.shutdown().await.unwrap();
}
