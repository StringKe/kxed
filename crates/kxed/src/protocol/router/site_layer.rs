//! 前置站点策略中间件：统一读取 `TrustedForwardedHost`/`Host` 校验主机、按权威 `RequestScheme` 处理声明式重定向，并注入 `HostCaptures` 与 `Arc<SitePolicy>`。

use super::host_dispatch::extract_request_host;
use super::site_policy::{HostRedirectRule, SitePolicyTable};
use crate::AppErr;
use axum::body::Body;
use axum::extract::Request;
use axum::http::header::LOCATION;
use axum::http::HeaderValue;
use axum::response::{IntoResponse, Response};
use kxed_core::{RawRequestUri, RequestScheme};
use kxed_web_site::{HostCaptures, SitePolicy};
use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tower_layer::Layer;
use tower_service::Service;

/// 装配在 `HttpStage::Security` 代理头解析与 `HostGuard` 之后的站点策略层；`passive` 模式仅预解析 `SitePolicy` 供外层 `ErrorPages` 渲染品牌错误页。
#[derive(Clone)]
pub(crate) struct SitePolicyLayer {
    table: Arc<SitePolicyTable>,
    passive: bool,
}

impl SitePolicyLayer {
    pub(crate) fn new(table: SitePolicyTable) -> Self {
        Self {
            table: Arc::new(table),
            passive: false,
        }
    }

    /// 构造仅预注入 `SitePolicy`/`HostCaptures`、不拦截 400 也不执行 301 重定向的只读视图，供外层自定义 `ErrorPages` 读取站点命名空间。
    pub(crate) fn passive_clone(&self) -> Self {
        Self {
            table: Arc::clone(&self.table),
            passive: true,
        }
    }
}

impl<S> Layer<S> for SitePolicyLayer {
    type Service = SitePolicyService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        SitePolicyService {
            inner,
            table: Arc::clone(&self.table),
            passive: self.passive,
        }
    }
}

#[derive(Clone)]
pub(crate) struct SitePolicyService<S> {
    inner: S,
    table: Arc<SitePolicyTable>,
    passive: bool,
}

pub(crate) enum SitePolicyFuture<F> {
    Inner {
        future: F,
        response_policy: Option<Arc<SitePolicy>>,
    },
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
                if self.passive {
                    return SitePolicyFuture::Inner {
                        future: self.inner.call(request),
                        response_policy: None,
                    };
                }
                return SitePolicyFuture::Immediate(Some(
                    AppErr::bad_request(error.message()).into_response(),
                ));
            }
        };
        if !self.passive {
            if let Some(host) = host.as_deref() {
                if let Some(rule) = self.table.redirect_for(host) {
                    return SitePolicyFuture::Immediate(Some(build_redirect_response(
                        rule, &request,
                    )));
                }
            }
        }
        let raw_uri = RawRequestUri::from_request(&request);
        let (params, policy) = self.table.resolve_host(host.as_deref(), raw_uri.raw_path());
        drop(raw_uri);
        match params {
            Some(params) => {
                request.extensions_mut().insert(params);
            }
            None if !self.passive => {
                request.extensions_mut().remove::<HostCaptures>();
            }
            None => {}
        }
        let response_policy = if self.passive {
            if let Some(policy) = policy {
                SitePolicy::attach_to_extensions(request.extensions_mut(), policy);
            }
            None
        } else {
            match policy {
                Some(policy) => {
                    SitePolicy::attach_to_extensions(request.extensions_mut(), Arc::clone(&policy));
                    Some(policy)
                }
                None => {
                    request.extensions_mut().remove::<Arc<SitePolicy>>();
                    None
                }
            }
        };
        SitePolicyFuture::Inner {
            future: self.inner.call(request),
            response_policy,
        }
    }
}

impl<F> Future for SitePolicyFuture<F>
where
    F: Future<Output = Result<Response, Infallible>> + Unpin,
{
    type Output = Result<Response, Infallible>;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        match self.get_mut() {
            Self::Inner {
                future,
                response_policy,
            } => match Pin::new(future).poll(context) {
                Poll::Ready(Ok(mut response)) => {
                    if let Some(policy) = response_policy.take() {
                        response.extensions_mut().insert(policy);
                    }
                    Poll::Ready(Ok(response))
                }
                Poll::Pending => Poll::Pending,
            },
            Self::Immediate(response) => Poll::Ready(Ok(response
                .take()
                .expect("SitePolicyFuture polled after completion"))),
        }
    }
}

/// 按当前请求权威协议（含可信代理 `X-Forwarded-Proto`）与未解码的 `RawRequestUri::path_and_query()` 构造声明式域名重定向响应。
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
