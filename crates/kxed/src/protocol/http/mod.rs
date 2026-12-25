mod admission;
mod admitted;
mod after_response;
mod body_budget;
mod client_source;
pub(crate) mod compression;
mod deadline;
mod drive;
mod embedded;
pub(crate) mod error_page;
pub(crate) mod error_report;
#[cfg(feature = "http2")]
mod executor;
pub(crate) mod grpc_stream;
mod handler_deadline;
mod linger;
mod long_response;
pub(crate) mod maintenance;
mod negotiate;
mod server;
mod signals;
pub mod sse;
pub(crate) mod stat;
pub(crate) mod static_files;
pub(crate) mod trace;
mod trailing_slash;
mod write_deadline;

pub use kxed_web_site::{etag, pwa, sitemap, AssetManifest, Etagged};

pub mod seo {
    pub use crate::protocol::http::static_files::{
        inject_spa_html, SpaHeadInjector, SpaInjection, SPA_HEAD_PLACEHOLDER, SPA_STATE_PLACEHOLDER,
    };
    pub use kxed_web_site::seo::*;
}

pub(crate) use admission::{track_http_requests, track_http_requests_with_body_limit};
pub(crate) use body_budget::BodyBudget;
pub use embedded::{EmbeddedAsset, EmbeddedAssets};
pub(crate) use server::{serve, ConnectionScope, ServeOptions};
pub(crate) use trace::TraceParent;
#[cfg(feature = "fuzz")]
pub(crate) use trace::{inbound_request_id, trace_parent};
#[cfg(feature = "fuzz")]
pub(crate) use trailing_slash::safe_redirect_location;
pub use trailing_slash::{TrailingSlashLayer, TrailingSlashPolicy, TrailingSlashService};

use axum::extract::State;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::Router;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::TcpListener;

pub(crate) type MetricsRenderer = Arc<dyn Fn() -> String + Send + Sync>;
/// 返回未就绪原因，空表示就绪。
type ReadinessCheck = Arc<dyn Fn() -> Vec<String> + Send + Sync>;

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

async fn readyz(State(state): State<HttpState>) -> impl IntoResponse {
    let reasons = (state.readiness)();
    if reasons.is_empty() {
        return (axum::http::StatusCode::OK, String::from("ready"));
    }
    let mut body = String::from("not ready\n");
    for reason in reasons {
        body.push_str("reason: ");
        body.push_str(&reason);
        body.push('\n');
    }
    (axum::http::StatusCode::SERVICE_UNAVAILABLE, body)
}

async fn metrics(State(state): State<HttpState>) -> impl IntoResponse {
    (axum::http::StatusCode::OK, (state.metrics)())
}

/// 仅挂在内网管理端口的任务预排空控制路由；未启用 `TaskPlugin` 时安全返回空闲快照。
pub(crate) fn task_drain_router(state: kxed_core::plugin::AppState) -> Router {
    Router::new()
        .route(
            "/drain/tasks",
            get(task_drain_status)
                .post(begin_task_drain)
                .delete(resume_task_drain),
        )
        .route("/drain/tasks/resume", post(resume_task_drain))
        .with_state(state)
}

fn combine_drain_status(
    task: kxed_runtime::task::TaskDrainStatus,
    bg: Option<&kxed_core::plugin::BackgroundDrain>,
) -> kxed_runtime::task::TaskDrainStatus {
    match bg {
        Some(bg) => kxed_runtime::task::TaskDrainStatus {
            draining: task.draining || bg.is_draining(),
            in_flight: task.in_flight.saturating_add(bg.in_flight()),
        },
        None => task,
    }
}

async fn task_drain_status(
    State(state): State<kxed_core::plugin::AppState>,
) -> axum::Json<kxed_runtime::task::TaskDrainStatus> {
    let task_status = state
        .get::<kxed_runtime::task::TaskService>()
        .map_or_else(kxed_runtime::task::TaskDrainStatus::idle, |service| {
            service.task_drain_status()
        });
    let bg = state.get::<kxed_core::plugin::BackgroundDrain>();
    axum::Json(combine_drain_status(task_status, bg.as_deref()))
}

async fn begin_task_drain(
    State(state): State<kxed_core::plugin::AppState>,
) -> axum::Json<kxed_runtime::task::TaskDrainStatus> {
    let bg = state.get::<kxed_core::plugin::BackgroundDrain>();
    if let Some(bg) = bg.as_deref() {
        bg.begin_drain();
    }
    let task_status = state
        .get::<kxed_runtime::task::TaskService>()
        .map_or_else(kxed_runtime::task::TaskDrainStatus::idle, |service| {
            service.begin_task_drain()
        });
    axum::Json(combine_drain_status(task_status, bg.as_deref()))
}

async fn resume_task_drain(
    State(state): State<kxed_core::plugin::AppState>,
) -> (
    axum::http::StatusCode,
    axum::Json<kxed_runtime::task::TaskDrainStatus>,
) {
    let bg = state.get::<kxed_core::plugin::BackgroundDrain>();
    let bg_resumed = bg
        .as_deref()
        .is_none_or(kxed_core::plugin::BackgroundDrain::cancel_drain);
    let (task_resumed, task_status) = if bg_resumed {
        state.get::<kxed_runtime::task::TaskService>().map_or_else(
            || (true, kxed_runtime::task::TaskDrainStatus::idle()),
            |service| service.resume_task_drain(),
        )
    } else {
        let status = state
            .get::<kxed_runtime::task::TaskService>()
            .map_or_else(kxed_runtime::task::TaskDrainStatus::idle, |service| {
                service.task_drain_status()
            });
        (false, status)
    };
    let resumed = bg_resumed && task_resumed;
    if !resumed {
        if let Some(bg) = bg.as_deref() {
            bg.begin_drain();
        }
    }
    let status = combine_drain_status(task_status, bg.as_deref());
    let code = if resumed {
        axum::http::StatusCode::OK
    } else {
        axum::http::StatusCode::CONFLICT
    };
    (code, axum::Json(status))
}

pub(crate) async fn bind(addr: SocketAddr) -> std::io::Result<(TcpListener, SocketAddr)> {
    let listener = TcpListener::bind(addr).await?;
    let local = listener.local_addr()?;
    Ok((listener, local))
}
