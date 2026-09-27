use super::support::{body, counter, oversized_record, request};
use crate::SessionPlugin;
use axum::http::header::SET_COOKIE;
use axum::routing::get;
use axum::Router;
use kxed_core::plugin::{HttpStage, Plugin, PluginFuture, PluginStart};
use kxed_core::testing::PluginHarness;
use tower::ServiceExt;

struct ConflictingSessionStage;

impl Plugin for ConflictingSessionStage {
    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move { ctx.http_transform(HttpStage::Session, |graphs| graphs) })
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

    let first = router.clone().oneshot(request(None)).await.unwrap();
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
    let second = router.oneshot(request(Some(cookie))).await.unwrap();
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
    let response = running
        .http()
        .unwrap()
        .oneshot(request(None))
        .await
        .unwrap();
    assert_eq!(
        response.status(),
        axum::http::StatusCode::INTERNAL_SERVER_ERROR
    );
    assert!(response.headers().get(SET_COOKIE).is_none());
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn combined_memory_payload_budget_is_rejected_at_startup() {
    let error = PluginHarness::new()
        .config_override("session.memory.max_capacity", 16_385)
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
        .config_override("session.memory.anonymous_max_capacity", 4_097)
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
        .config_override("session.cookie.protection.key_base64", secret)
        .plugin(SessionPlugin::new())
        .boot()
        .await
        .err()
        .expect("invalid session key must fail")
        .to_string();
    assert!(message.contains("session cookie protection key"));
    assert!(!message.contains(secret));
}
