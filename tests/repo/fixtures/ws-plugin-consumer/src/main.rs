mod plugin;
mod serve;
mod sink;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use kxed_core::plugin::LifecyclePhase;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{WsRoutes, RESERVED_HTTP_PATHS};
use plugin::{ChatPlugin, LifecycleLog, RouteAudit, ECHO_PATH, GREETING, PLAIN_PATH};
use tower::ServiceExt;

type BoxError = Box<dyn std::error::Error>;

#[tokio::main]
async fn main() -> Result<(), BoxError> {
    let log = LifecycleLog::default();
    let mut running = PluginHarness::new()
        .plugin(ChatPlugin::new(log.clone()))
        .boot_http(Router::new(), None)
        .await?;

    assert!(running.readiness().is_ready());
    assert_eq!(running.lifecycle_phase(), LifecyclePhase::Ready);
    assert_eq!(log.phases(), ["build", "start", "ready"]);

    verify_route_table(&running)?;
    verify_http(&running).await?;
    verify_websocket(&running).await?;
    verify_dropped_shutdown_sender(&running).await?;

    running.shutdown().await?;
    assert_eq!(running.lifecycle_phase(), LifecyclePhase::Stopped);
    assert_eq!(log.phases(), ["build", "start", "ready", "shutdown"]);
    println!("PASS: kxed-core only plugin served HTTP and WebSocket routes through one lifecycle");
    Ok(())
}

fn verify_route_table(running: &RunningPluginHarness) -> Result<(), BoxError> {
    let audit = running.require_state::<RouteAudit>()?;
    assert!(audit.accepted.is_empty(), "{:?}", audit.accepted);
    assert_eq!(audit.rejected.len(), 1 + RESERVED_HTTP_PATHS.len());
    assert!(
        audit.rejected[0].contains("duplicate"),
        "{}",
        audit.rejected[0]
    );
    for (path, message) in RESERVED_HTTP_PATHS.iter().zip(&audit.rejected[1..]) {
        assert!(message.contains(path), "{message}");
        assert!(message.contains("reserved"), "{message}");
    }

    assert_eq!(running.ws_route_paths(), vec![ECHO_PATH, PLAIN_PATH]);
    assert!(running.ws_routes()[0].get.is_some());
    assert!(running.ws_routes()[1].get.is_none());

    let registry = running.require_state::<WsRoutes>()?;
    assert!(registry.ws("/ws/late", plugin::echo).is_err());
    assert!(registry.seal().is_err());
    Ok(())
}

async fn verify_http(running: &RunningPluginHarness) -> Result<(), BoxError> {
    let router = running.http().expect("HTTP graph");
    let allowed = router.clone().oneshot(get("/plugin/greeting")).await?;
    assert_eq!(allowed.status(), StatusCode::OK);
    assert_eq!(body(allowed).await?, format!("{GREETING}: anonymous"));

    let denied = router.oneshot(get("/plugin/denied")).await?;
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        body(denied).await?,
        r#"{"error":"app_error","message":"identity is required","status":403,"request_id":"plugin-harness-2"}"#
    );
    Ok(())
}

async fn verify_websocket(running: &RunningPluginHarness) -> Result<(), BoxError> {
    let route = &running.ws_routes()[0];
    let exchange = serve::round_trip(
        route.handler.clone(),
        running.app_state(),
        &["hello", "again"],
    )
    .await?;

    assert_eq!(exchange.outcome, "ok");
    assert_eq!(
        exchange.replies,
        [format!("{GREETING}: hello"), format!("{GREETING}: again")]
    );
    assert_eq!(
        exchange.events,
        [
            "bind:fixture-user",
            "join:lobby",
            "terminate",
            "leave:lobby",
            "unbind",
            "close",
        ]
    );
    Ok(())
}

async fn verify_dropped_shutdown_sender(running: &RunningPluginHarness) -> Result<(), BoxError> {
    let route = &running.ws_routes()[0];
    let closed = serve::dropped_shutdown_sender(route.handler.clone(), running.app_state()).await?;
    assert_eq!(closed.outcome, "ok");
    assert!(closed.close_frame);
    assert_eq!(
        closed.events,
        [
            "bind:fixture-user",
            "join:lobby",
            "terminate",
            "leave:lobby",
            "unbind",
            "close"
        ]
    );
    Ok(())
}

fn get(path: &str) -> Request<Body> {
    Request::builder()
        .uri(path)
        .body(Body::empty())
        .expect("request")
}

async fn body(response: axum::response::Response) -> Result<String, BoxError> {
    let bytes = response.into_body().collect().await?.to_bytes();
    Ok(String::from_utf8(bytes.to_vec())?)
}
