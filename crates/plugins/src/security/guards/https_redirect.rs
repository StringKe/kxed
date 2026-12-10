//! `security.https_redirect` 守卫：明文 `GET`/`HEAD` 请求返回 308 永久重定向至同路径 `https://`，其余明文请求返回 400 `http_https_required`。

use super::client_ip::ForwardedClient;
use super::host::TrustedHosts;
use super::Guard;
use crate::security::{TrustedProxyConfig, TrustedProxyPolicy};
use axum::extract::Request;
use axum::http::header::LOCATION;
use axum::http::{HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use kxed_core::{AppErr, RequestScheme};

#[derive(Clone)]
pub(crate) struct HttpsRedirect {
    forwarded: Option<ForwardedClient>,
    trusted_hosts: Option<TrustedHosts>,
}

impl HttpsRedirect {
    pub(crate) fn new(
        trusted_proxy: &TrustedProxyConfig,
        trusted_hosts: Option<TrustedHosts>,
    ) -> Self {
        let forwarded = (trusted_proxy.policy == TrustedProxyPolicy::ForwardedHeaders)
            .then(|| ForwardedClient::new(trusted_proxy));
        Self {
            forwarded,
            trusted_hosts,
        }
    }

    fn is_https(&self, request: &Request) -> bool {
        match &self.forwarded {
            Some(client) => client.scheme(request),
            None => RequestScheme::from_extensions(request.extensions()),
        }
        .is_https()
    }
}

impl Guard for HttpsRedirect {
    type Ctx = ();

    fn enter(&self, request: &mut Request) -> Result<(), Box<Response>> {
        if self.is_https(request) {
            return Ok(());
        }
        Err(Box::new(
            location(request, self.trusted_hosts.as_ref())
                .map_or_else(https_required, |location| {
                    (StatusCode::PERMANENT_REDIRECT, [(LOCATION, location)]).into_response()
                }),
        ))
    }
}

/// 仅对安全只读方法且命中 `trusted_hosts` 白名单的主机构造默认 443 端口的 `Location`，避免引导客户端自动重发已明文暴露的写请求或发生 Host Header Injection 开放重定向。
fn location(request: &Request, trusted_hosts: Option<&TrustedHosts>) -> Option<HeaderValue> {
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        return None;
    }
    let trusted_hosts = trusted_hosts?;
    let host = super::host::request_host(request)?;
    if !trusted_hosts.allows(&host) {
        return None;
    }
    let path = request
        .uri()
        .path_and_query()
        .map_or("/", |path| path.as_str());
    let path = if path.starts_with('/') { path } else { "/" };
    let mut target = String::with_capacity("https://".len() + host.len() + path.len());
    target.push_str("https://");
    target.push_str(&host);
    target.push_str(path);
    HeaderValue::from_str(&target).ok()
}

fn https_required() -> Response {
    AppErr::new(
        StatusCode::BAD_REQUEST,
        "this endpoint requires HTTPS; send the request to https://",
    )
    .with_code("http_https_required")
    .into_response()
}
