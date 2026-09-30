use axum::extract::Request;
use axum::http::StatusCode;
use axum::middleware::{from_fn, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::Route;
use kxed_core::plugin::PublicHttpGraphs;
use std::convert::Infallible;
use tower_sessions::Session;

/// tower-sessions 对 5xx 响应不保存也不下发 cookie。handler 已经轮换并保存了新 ID 时，
/// 旧 ID 在存储里已被删除，不下发新 ID 会让浏览器留在失效的旧 cookie 上，同 cookie 的其他登录随之失效。
/// 所以内层把这类 5xx 暂时报成 200 让 session 层照常下发，外层再还原真实状态码。
#[derive(Clone, Copy)]
struct DeferredStatus(StatusCode);

pub(crate) fn around<L>(graphs: PublicHttpGraphs, session: L) -> PublicHttpGraphs
where
    L: tower::Layer<Route> + Clone + Send + Sync + 'static,
    L::Service: tower::Service<Request> + Clone + Send + Sync + 'static,
    <L::Service as tower::Service<Request>>::Response: IntoResponse + 'static,
    <L::Service as tower::Service<Request>>::Error: Into<Infallible> + 'static,
    <L::Service as tower::Service<Request>>::Future: Send + 'static,
{
    graphs
        .layer_all(from_fn(deliver_rotated_id))
        .layer_all(session)
        .layer_all(from_fn(restore_status))
        .layer_all(from_fn(crate::failure::unavailable_as_503))
}

async fn deliver_rotated_id(request: Request, next: Next) -> Response {
    let Some(session) = request.extensions().get::<Session>().cloned() else {
        return next.run(request).await;
    };
    let before = session.id();
    let mut response = next.run(request).await;
    let status = response.status();
    let after = session.id();
    if status.is_server_error() && after.is_some() && after != before {
        response.extensions_mut().insert(DeferredStatus(status));
        *response.status_mut() = StatusCode::OK;
    }
    response
}

async fn restore_status(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    if let Some(DeferredStatus(status)) = response.extensions_mut().remove::<DeferredStatus>() {
        *response.status_mut() = status;
    }
    response
}
