use super::PluginHarness;
use crate::audit::current_actor;
use crate::{GuardName, Identity, RequestContext};
use axum::body::{Body, Bytes};
use axum::routing::get;
use axum::Router;
use std::convert::Infallible;
use std::sync::Arc;
use tower::ServiceExt;

async fn streams_actor(context: RequestContext) -> Body {
    let guard = GuardName::new("admin").unwrap();
    let identity = Identity::new(guard, "42", "test").unwrap();
    context.set_identity(Arc::new(identity)).unwrap();
    let chunk = futures_util::stream::once(async {
        let actor = current_actor();
        let text = format!("{}:{}", actor.actor_type(), actor.id().unwrap_or("-"));
        Ok::<_, Infallible>(Bytes::from(text))
    });
    Body::from_stream(chunk)
}

#[tokio::test]
async fn a_streamed_response_body_is_polled_inside_the_request_actor_scope() {
    let mut running = PluginHarness::new()
        .boot_http(Router::new().route("/", get(streams_actor)), None)
        .await
        .unwrap();

    let response = running
        .http()
        .unwrap()
        .oneshot(axum::http::Request::new(Body::empty()))
        .await
        .unwrap();
    let body = axum::body::to_bytes(response.into_body(), 1_024)
        .await
        .unwrap();

    assert_eq!(std::str::from_utf8(&body).unwrap(), "admin:42");
    running.shutdown().await.unwrap();
}
