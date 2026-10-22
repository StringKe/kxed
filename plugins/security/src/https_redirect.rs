//! `security.https_redirect`：明文请求的 GET 与 HEAD 308 到 `https://` 同路径，其余方法 400。
//! 请求是否已是 HTTPS 先看可信代理写的 `X-Forwarded-Proto`，再看 host 为 TLS listener 写入的 `Scheme::HTTPS` 扩展。

use crate::client_ip::ForwardedClient;
use crate::{TrustedProxyConfig, TrustedProxyPolicy};
use axum::extract::Request;
use axum::http::header::LOCATION;
use axum::http::uri::Scheme;
use axum::http::{HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use kxed_core::AppErr;

#[derive(Clone)]
pub(crate) struct HttpsRedirect {
    /// 只在 `forwarded_headers` 策略下采信 `X-Forwarded-Proto`，信任与否和 `ClientIp` 同一个判定。
    forwarded: Option<ForwardedClient>,
}

impl HttpsRedirect {
    pub(crate) fn new(trusted_proxy: &TrustedProxyConfig) -> Self {
        let forwarded = (trusted_proxy.policy == TrustedProxyPolicy::ForwardedHeaders)
            .then(|| ForwardedClient::new(trusted_proxy));
        Self { forwarded }
    }

    fn is_https(&self, request: &Request) -> bool {
        let trusted = self
            .forwarded
            .as_ref()
            .is_some_and(|client| client.trusts_peer(request));
        if trusted {
            if let Some(proto) = crate::forwarded::forwarded_proto(request.headers()) {
                return proto.eq_ignore_ascii_case("https");
            }
        }
        request.extensions().get::<Scheme>() == Some(&Scheme::HTTPS)
    }
}

pub(crate) async fn guard(redirect: HttpsRedirect, request: Request, next: Next) -> Response {
    if redirect.is_https(&request) {
        return next.run(request).await;
    }
    location(&request).map_or_else(https_required, |location| {
        (StatusCode::PERMANENT_REDIRECT, [(LOCATION, location)]).into_response()
    })
}

/// 跳转只给 GET 与 HEAD：308 让浏览器原样重发方法与请求体，明文里已经发出的写请求不该再自动重发一次。
/// 端口不带过去，HTTPS 走默认的 443。
fn location(request: &Request) -> Option<HeaderValue> {
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        return None;
    }
    let host = crate::host::request_host(request)?;
    let path = request
        .uri()
        .path_and_query()
        .map_or("/", |path| path.as_str());
    let path = if path.starts_with('/') { path } else { "/" };
    HeaderValue::from_str(&format!("https://{host}{path}")).ok()
}

fn https_required() -> Response {
    AppErr::new(
        StatusCode::BAD_REQUEST,
        "this endpoint requires HTTPS; send the request to https://",
    )
    .with_code("http_https_required")
    .into_response()
}
