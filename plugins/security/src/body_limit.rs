use axum::body::Body;
use axum::extract::Request;
use axum::http::header::CONNECTION;
use axum::http::{HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::BoxError;
use http_body_util::{BodyExt, LengthLimitError, Limited};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// 区分安全层自己的 413 与业务 handler 返回的 413，后者不计入 `body_limit`。
#[derive(Clone, Default)]
pub(crate) struct BodyLimitProbe(Arc<AtomicBool>);

impl BodyLimitProbe {
    pub(crate) fn attach(request: &mut Request) -> Self {
        let probe = Self::default();
        request.extensions_mut().insert(probe.clone());
        probe
    }

    pub(crate) fn rejected(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// 不按 Content-Length 预先拒绝：handler 读 body 时才截断，路由因此能为超限渲染自己的 413 页面（例如 Fly 导入的结果页）。
/// 超限后 handler 给出的不是 413 时改回 413 并关闭连接，与 host 准入层对 `server.http.max_body_bytes` 的处理一致。
pub(crate) async fn limit(max_bytes: usize, request: Request, next: Next) -> Response {
    let probe = request
        .extensions()
        .get::<BodyLimitProbe>()
        .cloned()
        .unwrap_or_default();
    let exceeded = probe.clone();
    let request = request.map(|body| {
        Body::new(
            Limited::new(body, max_bytes).map_err(move |error: BoxError| {
                if error.is::<LengthLimitError>() {
                    exceeded.0.store(true, Ordering::Release);
                }
                error
            }),
        )
    });
    let response = next.run(request).await;
    if probe.rejected() && response.status() != StatusCode::PAYLOAD_TOO_LARGE {
        return too_large();
    }
    response
}

fn too_large() -> Response {
    let mut response = (
        StatusCode::PAYLOAD_TOO_LARGE,
        "HTTP request body exceeds security.max_body_bytes",
    )
        .into_response();
    response
        .headers_mut()
        .insert(CONNECTION, HeaderValue::from_static("close"));
    response
}
