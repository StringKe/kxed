use crate::body_limit::{self, BodyLimitProbe};
use crate::host::TrustedHosts;
use crate::preflight::PreflightLayer;
use crate::rate::ClientKey;
use crate::route_rate::{self, RouteLimits};
use crate::{csrf, origin};
use crate::{SecurityConfig, SecurityMetrics, SecurityRejectReason, TrustedProxyPolicy};
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Request};
use axum::http::header::{AUTHORIZATION, COOKIE, PROXY_AUTHORIZATION, REFERRER_POLICY, SET_COOKIE};
use axum::http::{HeaderName, HeaderValue, Method, StatusCode};
use axum::middleware::{from_fn, Next};
use axum::response::Response;
use kxed_core::plugin::{PluginError, PluginResult, PublicHttpGraphs};
use std::sync::Arc;
use std::time::Duration;
use tower_governor::governor::GovernorConfigBuilder;
use tower_governor::GovernorLayer;
use tower_http::cors::{AllowOrigin, Any, CorsLayer};
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::sensitive_headers::{
    SetSensitiveRequestHeadersLayer, SetSensitiveResponseHeadersLayer,
};
use tower_http::set_header::SetResponseHeaderLayer;

pub(crate) struct PreparedSecurity {
    body_limit: usize,
    rate_period: Duration,
    rate_burst: u32,
    cors: Option<PreflightLayer>,
    websocket_origins: Option<Arc<Vec<String>>>,
    csrf_origins: Option<Arc<Vec<String>>>,
    forwarded_ignored: bool,
    trusted_hosts: Option<TrustedHosts>,
    response_headers: Vec<(HeaderName, HeaderValue)>,
    /// 路由自带的值优先：账户页要更严的 referrer 策略，Livecell 页面要放开脚本与 WebSocket 的 CSP。
    route_overridable: Vec<(HeaderName, HeaderValue)>,
}

/// 限流计数所在：进程内 governor，或 Redis 后端的集群共享计数。
pub(crate) enum RateStage {
    Process(ClientKey),
    #[cfg(feature = "storage-redis")]
    Shared(std::sync::Arc<crate::shared_rate::SharedLimits>),
}

/// 由内到外：body limit、分档限流、全局限流、客户端地址或转发头计数、413 计数、CSRF、CORS、WebSocket Origin、
/// HTTPS 跳转、Host 白名单、响应头。被拒绝的请求不消耗限流 token，308、400、403 与 429 仍带安全响应头。
pub(crate) fn build_transform(
    config: &SecurityConfig,
    rate: RateStage,
    metrics: SecurityMetrics,
) -> PluginResult<impl FnOnce(PublicHttpGraphs) -> PublicHttpGraphs + Send + 'static> {
    let prepared = prepare(config)?;
    let rate = rate_layers(config, &prepared, rate, metrics.clone())?;
    let forwarded_client = (!prepared.forwarded_ignored)
        .then(|| crate::client_ip::ForwardedClient::new(&config.trusted_proxy));
    let https_redirect = config
        .https_redirect
        .enabled
        .then(|| crate::https_redirect::HttpsRedirect::new(&config.trusted_proxy));
    Ok(move |mut graphs: PublicHttpGraphs| {
        graphs = graphs.layer_all(from_fn(body_limit::observe));
        graphs = graphs.layer_all(RequestBodyLimitLayer::new(prepared.body_limit));
        // axum extractor 在没有该扩展时按 2 MiB 截断，与 max_body_bytes 对齐；路由自带的上限在内层仍优先。
        graphs = graphs.layer_all(DefaultBodyLimit::max(prepared.body_limit));
        graphs = rate(graphs);
        if let Some(client) = forwarded_client {
            let client_metrics = metrics.clone();
            graphs = graphs.layer_all(from_fn(move |request: Request, next: Next| {
                crate::client_ip::attach(client.clone(), client_metrics.clone(), request, next)
            }));
        }
        if prepared.forwarded_ignored {
            let forwarded_metrics = metrics.clone();
            graphs = graphs.layer_all(from_fn(move |request: Request, next: Next| {
                crate::forwarded::observe(forwarded_metrics.clone(), request, next)
            }));
        }
        let body_metrics = metrics.clone();
        graphs = graphs.layer_all(from_fn(move |request: Request, next: Next| {
            count_body_limit(body_metrics.clone(), request, next)
        }));
        if let Some(allowed) = prepared.csrf_origins {
            let csrf_metrics = metrics.clone();
            graphs = graphs.layer_all(from_fn(move |request: Request, next: Next| {
                csrf::guard(allowed.clone(), csrf_metrics.clone(), request, next)
            }));
        }
        if let Some(cors) = prepared.cors {
            graphs = graphs.layer_all(cors);
        }
        if let Some(allowed) = prepared.websocket_origins {
            graphs = origin::enforce(graphs, allowed, metrics.clone());
        }
        if let Some(redirect) = https_redirect {
            graphs = graphs.layer_all(from_fn(move |request: Request, next: Next| {
                crate::https_redirect::guard(redirect.clone(), request, next)
            }));
        }
        if let Some(hosts) = prepared.trusted_hosts {
            graphs = graphs.layer_all(from_fn(move |request: Request, next: Next| {
                crate::host::guard(hosts.clone(), metrics.clone(), request, next)
            }));
        }
        for (name, value) in prepared.response_headers {
            graphs = graphs.layer_all(SetResponseHeaderLayer::overriding(name, value));
        }
        for (name, value) in prepared.route_overridable {
            graphs = graphs.layer_all(SetResponseHeaderLayer::if_not_present(name, value));
        }
        graphs = graphs.layer_all(SetSensitiveResponseHeadersLayer::new([SET_COOKIE]));
        graphs.layer_all(SetSensitiveRequestHeadersLayer::new([
            AUTHORIZATION,
            COOKIE,
            PROXY_AUTHORIZATION,
        ]))
    })
}

type GraphLayer = Box<dyn FnOnce(PublicHttpGraphs) -> PublicHttpGraphs + Send>;

/// 分档在内、全局在外：两档都按同一个来源 key 计数，全局先扣。
#[cfg_attr(
    not(feature = "storage-redis"),
    allow(clippy::infallible_destructuring_match)
)]
fn rate_layers(
    config: &SecurityConfig,
    prepared: &PreparedSecurity,
    rate: RateStage,
    metrics: SecurityMetrics,
) -> PluginResult<GraphLayer> {
    let key = match rate {
        RateStage::Process(key) => key,
        #[cfg(feature = "storage-redis")]
        RateStage::Shared(limits) => {
            return Ok(Box::new(move |graphs: PublicHttpGraphs| {
                graphs.layer_all(from_fn(move |request: Request, next: Next| {
                    crate::shared_rate::guard(limits.clone(), request, next)
                }))
            }));
        }
    };
    let routes = RouteLimits::new(&config.rate_limit.routes, key.clone(), metrics.clone())?;
    let mut defaults = GovernorConfigBuilder::default();
    let mut builder = defaults.key_extractor(key);
    builder
        .period(prepared.rate_period)
        .burst_size(prepared.rate_burst);
    let governor = builder
        .finish()
        .ok_or_else(|| PluginError::message("security rate limiter configuration is invalid"))?;
    let governor = GovernorLayer::<_, _, Body>::new(governor)
        .error_handler(move |error| metrics.governor_response(error));
    Ok(Box::new(move |mut graphs: PublicHttpGraphs| {
        if let Some(routes) = routes {
            graphs = graphs.layer_all(from_fn(move |request: Request, next: Next| {
                route_rate::guard(routes.clone(), request, next)
            }));
        }
        graphs.layer_all(governor)
    }))
}

/// 413 既可能来自 limit 层，也可能来自 handler 读 body 时的 extractor，两条路径都在这里经过。
async fn count_body_limit(metrics: SecurityMetrics, mut request: Request, next: Next) -> Response {
    let probe = BodyLimitProbe::attach(&mut request);
    let response = next.run(request).await;
    if response.status() == StatusCode::PAYLOAD_TOO_LARGE && probe.rejected() {
        metrics.record(SecurityRejectReason::BodyLimit);
    }
    response
}

pub(crate) fn prepare(config: &SecurityConfig) -> PluginResult<PreparedSecurity> {
    let cors = build_cors(config)?;
    let headers = &config.headers;
    let response_headers = vec![
        header("strict-transport-security", &headers.hsts)?,
        header("x-content-type-options", &headers.x_content_type_options)?,
    ];
    let route_overridable = vec![
        header("content-security-policy", &headers.content_security_policy)?,
        (
            REFERRER_POLICY,
            HeaderValue::from_str(&headers.referrer_policy).map_err(|_| invalid_config())?,
        ),
    ];
    let rate_period = config.rate_limit.emission();
    let explicit = Arc::new(config.cors.explicit_origins());
    Ok(PreparedSecurity {
        body_limit: config.max_body_bytes,
        rate_period,
        rate_burst: config.rate_limit.burst,
        cors,
        websocket_origins: config
            .cors
            .enforce_websocket_origin
            .then(|| explicit.clone()),
        csrf_origins: config.csrf.enabled.then_some(explicit),
        forwarded_ignored: config.trusted_proxy.policy != TrustedProxyPolicy::ForwardedHeaders,
        trusted_hosts: TrustedHosts::new(&config.trusted_hosts),
        response_headers,
        route_overridable,
    })
}

fn build_cors(config: &SecurityConfig) -> PluginResult<Option<PreflightLayer>> {
    if config.cors.allow_origins.is_empty() {
        return Ok(None);
    }
    let origins = config
        .cors
        .allow_origins
        .iter()
        .map(|origin| HeaderValue::from_str(origin).map_err(|_| invalid_config()))
        .collect::<PluginResult<Vec<_>>>()?;
    let headers = config
        .cors
        .header_names()
        .map_err(|error| PluginError::message(error.to_string()))?;
    let cors = CorsLayer::new()
        .allow_methods([
            Method::GET,
            Method::HEAD,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers(headers)
        .allow_credentials(config.cors.allow_credentials);
    let cors = if config.cors.allow_origins.as_slice() == ["*"] {
        cors.allow_origin(Any)
    } else {
        cors.allow_origin(AllowOrigin::list(origins))
    };
    Ok(Some(PreflightLayer::new(cors)))
}

fn header(name: &'static str, value: &str) -> PluginResult<(HeaderName, HeaderValue)> {
    let value = HeaderValue::from_str(value).map_err(|_| invalid_config())?;
    Ok((HeaderName::from_static(name), value))
}

fn invalid_config() -> PluginError {
    PluginError::message("security configuration contains an invalid HTTP header value")
}
