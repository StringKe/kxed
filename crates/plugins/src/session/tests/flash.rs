use super::support::{body, counter};
use crate::session::{
    FlashedInput, Session, SessionKey, SessionMetrics, SessionPlugin, SessionReader,
};
use axum::extract::Request;
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::StatusCode;
use axum::routing::get;
use axum::Router;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::AppErr;
use serde_json::{json, Value};
use tower::ServiceExt;

async fn flash(session: Session) -> &'static str {
    session.flash("notice", "saved").await.unwrap();
    "flashed"
}

async fn take(session: Session) -> String {
    let notice = session.take_flash::<String>("notice").await.unwrap();
    notice.unwrap_or_else(|| "none".to_owned())
}

async fn oversized(session: Session) -> &'static str {
    session.flash("notice", "x".repeat(512)).await.unwrap();
    "flashed"
}

async fn rejected(session: Session) -> &'static str {
    let input = json!({ "username": "ab" });
    let error = AppErr::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid input")
        .with_field_error("username", "length is lower than 3")
        .with_field_error("username", "must be lowercase");
    session.flash_input(&input, &error).await.unwrap();
    "redirected"
}

async fn old(session: Session) -> String {
    let flashed: Option<FlashedInput<Value>> = session.take_input().await.unwrap();
    serde_json::to_string(&flashed).unwrap()
}

async fn boot(max_record_bytes: Option<usize>) -> RunningPluginHarness {
    let router = Router::new()
        .route("/flash", get(flash))
        .route("/take", get(take))
        .route("/touch", get(counter))
        .route("/plain", get(|| async { "plain" }))
        .route("/oversized", get(oversized))
        .route("/rejected", get(rejected))
        .route("/old", get(old));
    let mut harness = PluginHarness::new();
    if let Some(limit) = max_record_bytes {
        harness = harness.config_override("session.max_record_bytes", limit);
    }
    harness
        .plugin(SessionPlugin::new())
        .boot_http(router, None)
        .await
        .unwrap()
}

/// 返回响应体与新下发的 cookie。
async fn visit(
    running: &RunningPluginHarness,
    path: &str,
    cookie: Option<&str>,
) -> (StatusCode, String, Option<String>) {
    let mut request = Request::builder().uri(path);
    if let Some(cookie) = cookie {
        request = request.header(COOKIE, cookie);
    }
    let response = running
        .http()
        .unwrap()
        .oneshot(request.body(axum::body::Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let issued = response.headers().get(SET_COOKIE).map(|value| {
        value
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned()
    });
    (status, body(response.into_body()).await, issued)
}

async fn flashed_cookie(running: &RunningPluginHarness, path: &str) -> String {
    let (status, _, cookie) = visit(running, path, None).await;
    assert_eq!(status, StatusCode::OK);
    cookie.expect("writing a flash issues a session cookie")
}

#[tokio::test]
async fn a_flash_is_read_once_on_the_next_request() {
    let mut running = boot(None).await;
    let cookie = flashed_cookie(&running, "/flash").await;
    assert_eq!(visit(&running, "/take", Some(&cookie)).await.1, "saved");
    assert_eq!(visit(&running, "/take", Some(&cookie)).await.1, "none");
    running.shutdown().await.unwrap();
}

/// 中间那次请求读写了 session 却没读闪存，闪存随它结束清掉；不碰 session 的请求不算一次。
#[tokio::test]
async fn an_unread_flash_is_gone_after_one_more_request() {
    let mut running = boot(None).await;
    let cookie = flashed_cookie(&running, "/flash").await;
    assert_eq!(visit(&running, "/touch", Some(&cookie)).await.1, "0");
    assert_eq!(visit(&running, "/take", Some(&cookie)).await.1, "none");

    let cookie = flashed_cookie(&running, "/flash").await;
    assert_eq!(visit(&running, "/plain", Some(&cookie)).await.1, "plain");
    assert_eq!(visit(&running, "/take", Some(&cookie)).await.1, "saved");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_flash_over_the_record_limit_is_a_rejected_session_write() {
    let mut running = boot(Some(256)).await;
    let (status, _, cookie) = visit(&running, "/oversized", None).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(cookie, None);
    let metrics = running.require_state::<SessionMetrics>().unwrap();
    assert_eq!(metrics.record_write_reject_total(), 1);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn flashed_input_returns_the_input_and_field_errors_once() {
    let mut running = boot(None).await;
    let cookie = flashed_cookie(&running, "/rejected").await;
    let (_, flashed, _) = visit(&running, "/old", Some(&cookie)).await;
    let flashed: Value = serde_json::from_str(&flashed).unwrap();
    assert_eq!(
        flashed,
        json!({
            "input": { "username": "ab" },
            "errors": { "username": ["length is lower than 3", "must be lowercase"] },
        })
    );
    assert_eq!(visit(&running, "/old", Some(&cookie)).await.1, "null");
    running.shutdown().await.unwrap();
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Signup {
    username: String,
    password: String,
    password_confirmation: String,
    card_number: String,
    profile: Value,
}

const SECRET: &str = "s3cret-value";

async fn rejected_with_secrets(session: Session) -> &'static str {
    let input = Signup {
        username: "ab".to_owned(),
        password: SECRET.to_owned(),
        password_confirmation: SECRET.to_owned(),
        card_number: SECRET.to_owned(),
        profile: json!({ "currentPassword": SECRET, "attempts": [{ "OldPassword": 7 }] }),
    };
    let error = AppErr::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid input")
        .with_field_error("password", "too short");
    session
        .flash_input_except(&input, &error, &["card_number"])
        .await
        .unwrap();
    "redirected"
}

async fn old_signup(session: Session) -> String {
    let flashed: FlashedInput<Signup> = session.take_input().await.unwrap().unwrap();
    serde_json::to_string(&flashed.input).unwrap()
}

/// 密码类字段与调用方列出的字段不落进 session：存储里读不到原值，同一个类型仍能读回，字符串字段为空串。
#[tokio::test]
async fn flashed_input_never_stores_passwords_or_excluded_fields() {
    let router = Router::new()
        .route("/rejected", get(rejected_with_secrets))
        .route("/old", get(old_signup));
    let mut running = PluginHarness::new()
        .plugin(SessionPlugin::new())
        .boot_http(router, None)
        .await
        .unwrap();
    let cookie = flashed_cookie(&running, "/rejected").await;
    let id: tower_sessions::session::Id = cookie.split_once('=').unwrap().1.parse().unwrap();
    let reader = running.require_state::<SessionReader>().unwrap();
    let stored = reader
        .read(SessionKey::of(&id), "kxed.session.flash_aged")
        .await
        .unwrap()
        .expect("the flashed input is stored");
    assert!(!stored.to_string().contains(SECRET), "{stored}");
    let (status, old, _) = visit(&running, "/old", Some(&cookie)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_str::<Value>(&old).unwrap(),
        json!({
            "username": "ab",
            "password": "",
            "password_confirmation": "",
            "card_number": "",
            "profile": { "currentPassword": "", "attempts": [{}] },
        })
    );
    running.shutdown().await.unwrap();
}
