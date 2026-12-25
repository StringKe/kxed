//! 前置站点策略中间件：统一读取 `TrustedForwardedHost`/`Host` 校验主机、按权威 `RequestScheme` 处理声明式重定向，并注入 `HostCaptures` 与 `Arc<SitePolicy>`。

use super::host_dispatch::extract_request_host;
use super::site_policy::{HostRedirectRule, SitePolicyTable};
use crate::AppErr;
use kxed_core::http::header::LOCATION;
use kxed_core::http::middleware::{BoxHttpService, Middleware};
use kxed_core::http::response::IntoResponse;
use kxed_core::http::{Body, HeaderValue, Request, Response};
use kxed_core::{RawRequestUri, RequestScheme};
use kxed_web_site::{HostCaptures, SitePolicy};
use std::sync::Arc;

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

impl Middleware for SitePolicyLayer {
    fn wrap(&self, next: BoxHttpService) -> BoxHttpService {
        let table = Arc::clone(&self.table);
        let passive = self.passive;
        BoxHttpService::from_fn(move |mut request: Request| {
            let table = Arc::clone(&table);
            let next = next.clone();
            async move {
                let host = match extract_request_host(&request) {
                    Ok(host) => host,
                    Err(error) => {
                        if passive {
                            return next.call(request).await;
                        }
                        return AppErr::bad_request(error.message()).into_response();
                    }
                };
                if !passive
                    && let Some(host) = host.as_deref()
                    && let Some(rule) = table.redirect_for(host)
                {
                    return build_redirect_response(rule, &request);
                }
                let raw_uri = RawRequestUri::from_request(&request);
                let (params, policy) = table.resolve_host(host.as_deref(), raw_uri.raw_path());
                drop(raw_uri);
                match params {
                    Some(params) => {
                        request.extensions_mut().insert(params);
                    }
                    None if !passive => {
                        request.extensions_mut().remove::<HostCaptures>();
                    }
                    None => {}
                }
                let response_policy = if passive {
                    if let Some(policy) = policy {
                        SitePolicy::attach_to_extensions(request.extensions_mut(), policy);
                    }
                    None
                } else {
                    match policy {
                        Some(policy) => {
                            SitePolicy::attach_to_extensions(
                                request.extensions_mut(),
                                Arc::clone(&policy),
                            );
                            Some(policy)
                        }
                        None => {
                            request.extensions_mut().remove::<Arc<SitePolicy>>();
                            None
                        }
                    }
                };
                let mut response = next.call(request).await;
                if let Some(policy) = response_policy {
                    response.extensions_mut().insert(policy);
                }
                response
            }
        })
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
