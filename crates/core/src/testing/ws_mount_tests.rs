use super::PluginHarness;
use crate::plugin::{Plugin, PluginBuild, PluginFuture, PluginResult, PluginShutdown};
use crate::WsRoutes;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::Router;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tower::ServiceExt;

struct Routes(Arc<AtomicBool>);

impl Plugin for Routes {
    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        let routes = ctx.state::<WsRoutes>()?;
        routes.ws("/_bare", |_socket| async { Ok(()) })?;
        routes.ws_with_get(
            "/_page",
            |_socket| async { Ok(()) },
            |_request| async { "page".into_response() },
        )
    }

    fn shutdown<'a>(&'a mut self, _ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            self.0.store(true, Ordering::SeqCst);
            Ok(())
        })
    }
}

async fn status(router: &Router, path: &str, upgrade: bool) -> StatusCode {
    let mut request = Request::get(path);
    if upgrade {
        request = request
            .header(header::CONNECTION, "upgrade")
            .header(header::UPGRADE, "websocket");
    }
    router
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap()
        .status()
}

#[tokio::test]
async fn http_harness_serves_websocket_paths_like_the_facade() {
    let mut running = PluginHarness::new()
        .plugin(Routes(Arc::default()))
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let http = running.http().unwrap();
    assert_eq!(status(&http, "/_page", false).await, StatusCode::OK);
    assert_eq!(
        status(&http, "/_bare", false).await,
        StatusCode::UPGRADE_REQUIRED
    );
    assert_eq!(
        status(&http, "/_bare", true).await,
        StatusCode::NOT_IMPLEMENTED
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn http_harness_mounts_websocket_paths_on_the_separate_graph() {
    let mut running = PluginHarness::new()
        .plugin(Routes(Arc::default()))
        .boot_http(Router::new(), Some(Router::new()))
        .await
        .unwrap();
    assert_eq!(
        status(&running.websocket().unwrap(), "/_page", false).await,
        StatusCode::OK
    );
    assert_eq!(
        status(&running.http().unwrap(), "/_page", false).await,
        StatusCode::NOT_FOUND
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn http_harness_rejects_a_websocket_path_that_an_http_route_already_serves() {
    let stopped = Arc::new(AtomicBool::new(false));
    let error = PluginHarness::new()
        .plugin(Routes(stopped.clone()))
        .boot_http(
            Router::new().route("/_page", get(|| async { "http" })),
            None,
        )
        .await
        .err()
        .expect("a colliding WebSocket path must fail HTTP harness assembly")
        .to_string();
    assert!(error.contains("duplicate route path"), "{error}");
    assert!(stopped.load(Ordering::SeqCst));
}
