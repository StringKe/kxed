use super::support::{body, counter, oversized_record, request};
use crate::session::{Session, SessionPlugin};
use kxed_core::http::Router;
use kxed_core::http::StatusCode;
use kxed_core::http::get;
use kxed_core::http::header::SET_COOKIE;
use kxed_core::plugin::{HttpStage, Plugin, PluginResult, PluginRun};
use kxed_core::testing::PluginHarness;

struct ConflictingSessionStage;

impl Plugin for ConflictingSessionStage {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        ctx.http_transform(HttpStage::Session, |graphs| graphs)
    }
}

#[tokio::test]
async fn memory_sessions_persist_and_emit_secure_cookie_attributes() {
    let router = Router::new().route("/", get(counter));
    let mut running = PluginHarness::new()
        .plugin(SessionPlugin::new())
        .boot_http(router, None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    assert!(running.websocket().is_none());

    let first = router.call_oneshot(request(None)).await;
    let set_cookie = first
        .headers()
        .get(SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    assert_eq!(body(first.into_body()).await, "0");
    for attribute in [
        "id=",
        "HttpOnly",
        "Secure",
        "SameSite=Strict",
        "Path=/",
        "Max-Age=86400",
    ] {
        assert!(
            set_cookie.contains(attribute),
            "missing {attribute}: {set_cookie}"
        );
    }

    let cookie = set_cookie.split(';').next().unwrap();
    let second = router.call_oneshot(request(Some(cookie))).await;
    assert_eq!(body(second.into_body()).await, "1");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn oversized_session_record_fails_the_request_without_a_cookie() {
    let router = Router::new().route("/", get(oversized_record));
    let mut running = PluginHarness::new()
        .config_override("session.max_record_bytes", 256)
        .plugin(SessionPlugin::new())
        .boot_http(router, None)
        .await
        .unwrap();
    let response = running.http().unwrap().call_oneshot(request(None)).await;
    assert_eq!(
        response.status(),
        kxed_core::http::StatusCode::INTERNAL_SERVER_ERROR
    );
    assert!(response.headers().get(SET_COOKIE).is_none());
    running.shutdown().await.unwrap();
}

async fn rotate_then_fail(session: Session) -> StatusCode {
    session.cycle_id().await.unwrap();
    session.save().await.unwrap();
    StatusCode::SERVICE_UNAVAILABLE
}

async fn modify_then_fail(session: Session) -> StatusCode {
    session.insert("counter", 100_u64).await.unwrap();
    StatusCode::SERVICE_UNAVAILABLE
}

fn at(path: &str, cookie: &str) -> kxed_core::http::Request {
    kxed_core::http::Request::builder()
        .uri(path)
        .header(kxed_core::http::header::COOKIE, cookie)
        .body(kxed_core::http::Body::empty())
        .unwrap()
}

fn session_cookie(response: &kxed_core::http::Response) -> Option<String> {
    let value = response.headers().get(SET_COOKIE)?.to_str().unwrap();
    Some(value.split(';').next().unwrap().to_owned())
}

/// 原 ID 在轮换时已从存储删除，失败响应仍须带回新 ID，否则浏览器停在失效的 cookie 上。
#[tokio::test]
async fn a_failed_response_still_delivers_an_id_the_handler_already_rotated() {
    let router = Router::new()
        .route("/", get(counter))
        .route("/rotate", get(rotate_then_fail))
        .route("/modify", get(modify_then_fail));
    let mut running = PluginHarness::new()
        .plugin(SessionPlugin::new())
        .boot_http(router, None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    let first = router.call_oneshot(request(None)).await;
    let original = session_cookie(&first).unwrap();

    let unrotated = router.call_oneshot(at("/modify", &original)).await;
    assert_eq!(unrotated.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(session_cookie(&unrotated), None);

    let rotated = router.call_oneshot(at("/rotate", &original)).await;
    assert_eq!(rotated.status(), StatusCode::SERVICE_UNAVAILABLE);
    let replacement = session_cookie(&rotated).expect("the rotated id must reach the client");
    assert_ne!(replacement, original);

    let kept = router.call_oneshot(at("/", &replacement)).await;
    assert_eq!(body(kept.into_body()).await, "1");
    let stale = router.call_oneshot(at("/", &original)).await;
    assert_eq!(body(stale.into_body()).await, "0");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn combined_memory_payload_budget_is_rejected_at_startup() {
    let error = PluginHarness::new()
        .config_override("session.memory.max_entries", 16_385)
        .plugin(SessionPlugin::new())
        .boot()
        .await
        .err()
        .expect("combined memory payload budget must fail")
        .to_string();
    assert!(error.contains("256 MiB payload budget"), "{error}");
}

/// 匿名池同样驻留在进程内存里，它的容量计入同一个 payload 预算。
#[tokio::test]
async fn the_anonymous_pool_counts_toward_the_memory_budget() {
    let error = PluginHarness::new()
        .config_override("session.memory.max_anonymous_entries", 4_097)
        .plugin(SessionPlugin::new())
        .boot()
        .await
        .err()
        .expect("anonymous capacity beyond the payload budget must fail")
        .to_string();
    assert!(error.contains("256 MiB payload budget"), "{error}");
}

#[tokio::test]
async fn session_stage_is_a_singleton() {
    let error = PluginHarness::new()
        .plugin(SessionPlugin::new())
        .plugin(ConflictingSessionStage)
        .boot()
        .await
        .err()
        .expect("duplicate session stage must fail")
        .to_string();
    assert!(error.contains("HTTP stage Session"), "{error}");
}

#[tokio::test]
async fn invalid_cookie_key_is_rejected_without_disclosure() {
    let secret = "not-base64-super-secret";
    let message = PluginHarness::new()
        .config_override("session.cookie.protection.mode", "signed")
        .config_override("session.cookie.protection.key", secret)
        .plugin(SessionPlugin::new())
        .boot()
        .await
        .err()
        .expect("invalid session key must fail")
        .to_string();
    assert!(message.contains("session cookie protection key"));
    assert!(!message.contains(secret));
}
