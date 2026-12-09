//! 前置站点策略中间件：位于 `SealedHttpPipeline` 最外侧，单次校验 Host、处理声明式重定向，并注入 `HostCaptures` 与合并后的 `Arc<SitePolicy>`。

use super::host_dispatch::extract_request_host;
use super::site_policy::{HostRedirectRule, SitePolicyTable};
use crate::AppErr;
use axum::body::Body;
use axum::extract::Request;
use axum::http::header::LOCATION;
use axum::http::HeaderValue;
use axum::response::{IntoResponse, Response};
use kxed_core::{RawRequestUri, RequestScheme};
use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tower_layer::Layer;
use tower_service::Service;

/// 装配在 `SealedHttpPipeline` 外侧、`maintenance::guard` 内侧的前置站点策略层。
#[derive(Clone)]
pub(crate) struct SitePolicyLayer {
    table: Arc<SitePolicyTable>,
}

impl SitePolicyLayer {
    pub(crate) fn new(table: SitePolicyTable) -> Self {
        Self {
            table: Arc::new(table),
        }
    }
}

impl<S> Layer<S> for SitePolicyLayer {
    type Service = SitePolicyService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        SitePolicyService {
            inner,
            table: Arc::clone(&self.table),
        }
    }
}

#[derive(Clone)]
pub(crate) struct SitePolicyService<S> {
    inner: S,
    table: Arc<SitePolicyTable>,
}

pub(crate) enum SitePolicyFuture<F> {
    Inner(F),
    Immediate(Option<Response>),
}

impl<S> Service<Request> for SitePolicyService<S>
where
    S: Service<Request, Response = Response, Error = Infallible> + Clone + Send + 'static,
    S::Future: Send + Unpin + 'static,
{
    type Response = Response;
    type Error = Infallible;
    type Future = SitePolicyFuture<S::Future>;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        self.inner.poll_ready(context)
    }

    fn call(&mut self, mut request: Request) -> Self::Future {
        let host = match extract_request_host(&request) {
            Ok(host) => host,
            Err(error) => {
                return SitePolicyFuture::Immediate(Some(
                    AppErr::bad_request(error.message()).into_response(),
                ));
            }
        };
        if let Some(host) = host.as_deref() {
            if let Some(rule) = self.table.redirect_for(host) {
                return SitePolicyFuture::Immediate(Some(build_redirect_response(rule, &request)));
            }
        }
        let raw_uri = RawRequestUri::from_request(&request);
        let (params, policy) = self.table.resolve_host(host.as_deref(), raw_uri.raw_path());
        drop(raw_uri);
        if let Some(params) = params {
            request.extensions_mut().insert(params);
        }
        if let Some(policy) = policy {
            kxed_web_site::SitePolicy::attach_to_extensions(request.extensions_mut(), policy);
        }
        SitePolicyFuture::Inner(self.inner.call(request))
    }
}

impl<F> Future for SitePolicyFuture<F>
where
    F: Future<Output = Result<Response, Infallible>> + Unpin,
{
    type Output = Result<Response, Infallible>;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        match self.get_mut() {
            Self::Inner(future) => Pin::new(future).poll(context),
            Self::Immediate(response) => Poll::Ready(Ok(response
                .take()
                .expect("SitePolicyFuture polled after completion"))),
        }
    }
}

/// 按当前请求协议与未解码的 `RawRequestUri::path_and_query()` 构造声明式域名重定向响应。
pub(crate) fn build_redirect_response(rule: &HostRedirectRule, request: &Request) -> Response {
    let scheme = RequestScheme::from_extensions(request.extensions());
    let raw_uri = RawRequestUri::from_request(request);
    let path_and_query = raw_uri.path_and_query();
    let suffix = if path_and_query.starts_with('/') {
        path_and_query
    } else {
        "/"
    };
    let location = format!("{}://{}{}", scheme.as_str(), rule.to_host, suffix);
    let Ok(header_value) = HeaderValue::from_str(&location) else {
        return AppErr::bad_request("request URI cannot be redirected").into_response();
    };
    let mut response = Response::new(Body::empty());
    *response.status_mut() = rule.status;
    response.headers_mut().insert(LOCATION, header_value);
    response
}
