mod admission;
mod server;

pub(crate) use admission::track_http_requests;
pub(crate) use server::serve;

use axum::extract::State;
use axum::response::IntoResponse;
use axum::routing::{any, get, MethodRouter};
use axum::Router;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::TcpListener;

pub(crate) type MetricsRenderer = Arc<dyn Fn() -> String + Send + Sync>;
type ReadinessCheck = Arc<dyn Fn() -> bool + Send + Sync>;

#[derive(Clone)]
pub(crate) struct HttpState {
    pub(crate) readiness: ReadinessCheck,
    pub(crate) metrics: MetricsRenderer,
}

pub(crate) fn health_router(state: HttpState) -> Router {
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/readyz", get(readyz))
        .route("/metrics", get(metrics))
        .with_state(state)
}

async fn reserved_probe() {}

fn reserved_methods() -> MethodRouter {
    any(reserved_probe)
        .connect(reserved_probe)
        .delete(reserved_probe)
        .get(reserved_probe)
        .head(reserved_probe)
        .options(reserved_probe)
        .patch(reserved_probe)
        .post(reserved_probe)
        .put(reserved_probe)
        .trace(reserved_probe)
}

pub(crate) fn reserved_path_guard() -> Router {
    Router::new()
        .route("/healthz", reserved_methods())
        .route("/readyz", reserved_methods())
        .route("/metrics", reserved_methods())
}

async fn readyz(State(state): State<HttpState>) -> impl IntoResponse {
    if (state.readiness)() {
        (axum::http::StatusCode::OK, "ready")
    } else {
        (axum::http::StatusCode::SERVICE_UNAVAILABLE, "not ready")
    }
}

async fn metrics(State(state): State<HttpState>) -> impl IntoResponse {
    (axum::http::StatusCode::OK, (state.metrics)())
}

pub(crate) async fn bind(addr: SocketAddr) -> std::io::Result<(TcpListener, SocketAddr)> {
    let listener = TcpListener::bind(addr).await?;
    let local = listener.local_addr()?;
    Ok((listener, local))
}
