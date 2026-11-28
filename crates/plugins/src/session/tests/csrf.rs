use super::support::body;
use super::unavailable::FlakyBackend;
use crate::session::{
    verify_csrf, CsrfToken, RequireCsrfHeader, Session, SessionPlugin, CSRF_HEADER,
};
use axum::body::Body;
use axum::extract::Request;
use axum::http::header::{CONTENT_TYPE, COOKIE, SET_COOKIE};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Form, Router};
use kxed_core::testing::PluginHarness;
use kxed_core::AppErr;
use serde::Deserialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tower::ServiceExt;

#[derive(Deserialize)]
struct Submitted {
    csrf: String,
}

async fn token(CsrfToken(token): CsrfToken) -> String {
    token
}

async fn form(session: Session, Form(submitted): Form<Submitted>) -> Result<&'static str, AppErr> {
    verify_csrf(&session, &submitted.csrf).await?;
    Ok("accepted")
}

async fn header(_: RequireCsrfHeader) -> &'static str {
    "accepted"
}

fn routes() -> Router {
    Router::new()
        .route("/token", get(token))
        .route("/form", post(form))
        .route("/header", post(header))
}

async fn boot(plugin: SessionPlugin) -> (kxed_core::testing::RunningPluginHarness, Router) {
    let running = PluginHarness::new()
        .plugin(plugin)
        .boot_http(routes(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    (running, router)
}

/// 取 token，返回 token 与对应的 session cookie。
async fn issue(router: &Router, cookie: Option<&str>) -> (String, String) {
    let mut request = Request::get("/token");
    if let Some(cookie) = cookie {
        request = request.header(COOKIE, cookie);
    }
    let response = router
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let cookie = match response.headers().get(SET_COOKIE) {
        Some(value) => value
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned(),
        None => cookie.unwrap().to_owned(),
    };
    (body(response.into_body()).await, cookie)
}

async fn submit_form(router: &Router, cookie: &str, csrf: &str) -> (StatusCode, String) {
    let request = Request::post("/form")
        .header(COOKIE, cookie)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(format!("csrf={csrf}")))
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    (response.status(), body(response.into_body()).await)
}

async fn submit_header(router: &Router, cookie: &str, csrf: Option<&str>) -> (StatusCode, String) {
    let mut request = Request::post("/header").header(COOKIE, cookie);
    if let Some(csrf) = csrf {
        request = request.header(CSRF_HEADER, csrf);
    }
    let response = router
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    (response.status(), body(response.into_body()).await)
}

fn rejected(outcome: (StatusCode, String)) {
    assert_eq!(outcome.0, StatusCode::FORBIDDEN, "{}", outcome.1);
    let json: serde_json::Value = serde_json::from_str(&outcome.1).unwrap();
    assert_eq!(json["error"], "csrf_token_mismatch", "{json}");
}

#[tokio::test]
async fn one_session_keeps_one_token_and_accepts_it_by_form_or_header() {
    let (mut running, router) = boot(SessionPlugin::new()).await;
    let (token, cookie) = issue(&router, None).await;
    assert_eq!(token.len(), 64);
    assert!(
        token.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "{token}"
    );
    assert_eq!(issue(&router, Some(&cookie)).await.0, token);
    assert_eq!(
        submit_form(&router, &cookie, &token).await,
        (StatusCode::OK, "accepted".to_owned())
    );
    assert_eq!(
        submit_header(&router, &cookie, Some(&token)).await,
        (StatusCode::OK, "accepted".to_owned())
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn missing_wrong_and_malformed_tokens_are_403_with_the_csrf_code() {
    let (mut running, router) = boot(SessionPlugin::new()).await;
    let (token, cookie) = issue(&router, None).await;
    let mut wrong = token.clone().into_bytes();
    wrong[0] = if wrong[0] == b'0' { b'1' } else { b'0' };
    let wrong = String::from_utf8(wrong).unwrap();
    rejected(submit_header(&router, &cookie, None).await);
    rejected(submit_header(&router, &cookie, Some(&wrong)).await);
    rejected(submit_header(&router, &cookie, Some(&token[..63])).await);
    rejected(submit_form(&router, &cookie, "").await);
    rejected(submit_form(&router, &cookie, &wrong).await);
    rejected(submit_form(&router, &cookie, &format!("{token}0")).await);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_session_without_a_token_and_another_sessions_token_are_rejected() {
    let (mut running, router) = boot(SessionPlugin::new()).await;
    let (first, first_cookie) = issue(&router, None).await;
    let (second, second_cookie) = issue(&router, None).await;
    assert_ne!(first, second);
    rejected(submit_form(&router, &first_cookie, &second).await);
    rejected(submit_header(&router, &second_cookie, Some(&first)).await);
    let fresh = Request::post("/header")
        .header(CSRF_HEADER, &first)
        .body(Body::empty())
        .unwrap();
    let response = router.clone().oneshot(fresh).await.unwrap();
    rejected((response.status(), body(response.into_body()).await));
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_session_store_outage_is_503_instead_of_a_rejection() {
    let down = Arc::new(AtomicBool::new(false));
    let (mut running, router) = boot(SessionPlugin::backend(FlakyBackend::new(
        down.clone(),
        Arc::default(),
    )))
    .await;
    let (token, cookie) = issue(&router, None).await;
    down.store(true, Ordering::SeqCst);
    let (status, _) = submit_header(&router, &cookie, Some(&token)).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let request = Request::get("/token")
        .header(COOKIE, &cookie)
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        router.clone().oneshot(request).await.unwrap().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    down.store(false, Ordering::SeqCst);
    assert_eq!(
        submit_header(&router, &cookie, Some(&token)).await.0,
        StatusCode::OK
    );
    running.shutdown().await.unwrap();
}

#[test]
fn csrf_errors_map_to_403_with_a_code_and_503() {
    let rejected = AppErr::from(crate::session::CsrfError::Rejected);
    assert_eq!(rejected.status(), StatusCode::FORBIDDEN);
    assert_eq!(rejected.code(), Some("csrf_token_mismatch"));
    let unavailable = AppErr::from(crate::session::CsrfError::Unavailable);
    assert_eq!(unavailable.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(unavailable.code(), Some("csrf_unavailable"));
    use kxed_core::{CallFailure, FailureClass};
    assert_eq!(
        crate::session::CsrfError::Rejected.class(),
        FailureClass::Settled
    );
    assert_eq!(
        crate::session::CsrfError::Unavailable.class(),
        FailureClass::NotExecuted
    );
}
