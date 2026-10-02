use crate::body_limit::{self, BodyLimitProbe};
use crate::origin;
use crate::preflight::PreflightLayer;
use crate::{SecurityConfig, SecurityMetrics, SecurityReject};
use axum::body::Body;
use axum::extract::Request;
use axum::http::header::{
    ACCEPT, AUTHORIZATION, CONTENT_TYPE, COOKIE, PROXY_AUTHORIZATION, REFERRER_POLICY, SET_COOKIE,
};
use axum::http::{HeaderName, HeaderValue, Method, StatusCode};
use axum::middleware::{from_fn, Next};
use axum::response::{IntoResponse, Response};
use kxed_core::plugin::{PluginError, PluginResult, PublicHttpGraphs};
use kxed_core::DeadlineSetCookie;
use std::sync::Arc;
use std::time::Duration;
use tower_governor::governor::GovernorConfigBuilder;
use tower_governor::key_extractor::KeyExtractor;
use tower_governor::GovernorLayer;
use tower_http::cors::{AllowOrigin, Any, CorsLayer};
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::sensitive_headers::{
    SetSensitiveRequestHeadersLayer, SetSensitiveResponseHeadersLayer,
};
use tower_http::set_header::SetResponseHeaderLayer;

struct PreparedSecurity {
    body_limit: usize,
    timeout: Duration,
    rate_period: Duration,
    rate_burst: u32,
    cors: Option<PreflightLayer>,
    websocket_origins: Option<Arc<Vec<String>>>,
    response_headers: Vec<(HeaderName, HeaderValue)>,
    referrer_policy: HeaderValue,
}

pub(crate) fn build_transform<K>(
    config: &SecurityConfig,
    extractor: K,
    metrics: SecurityMetrics,
) -> PluginResult<impl FnOnce(PublicHttpGraphs) -> PublicHttpGraphs + Send + 'static>
where
    K: KeyExtractor + Send + Sync + 'static,
    K::Key: Send + Sync + 'static,
{
    let prepared = prepare(config)?;
    let mut defaults = GovernorConfigBuilder::default();
    let mut builder = defaults.key_extractor(extractor);
    builder
        .period(prepared.rate_period)
        .burst_size(prepared.rate_burst);
    let governor = builder
        .finish()
        .ok_or_else(|| PluginError::message("security rate limiter configuration is invalid"))?;
    let governor_metrics = metrics.clone();
    let governor = GovernorLayer::<_, _, Body>::new(governor)
        .error_handler(move |error| governor_metrics.governor_response(error));
    let timeout = prepared.timeout;
    Ok(move |mut graphs: PublicHttpGraphs| {
        graphs = graphs.layer_all(from_fn(body_limit::observe));
        graphs = graphs.layer_all(RequestBodyLimitLayer::new(prepared.body_limit));
        graphs = graphs.layer_all(governor);
        let deadline_metrics = metrics.clone();
        graphs = graphs.layer_all(from_fn(move |request: Request, next: Next| {
            deadline(deadline_metrics.clone(), timeout, request, next)
        }));
        if let Some(cors) = prepared.cors {
            graphs = graphs.layer_all(cors);
        }
        if let Some(allowed) = prepared.websocket_origins {
            graphs = origin::enforce(graphs, allowed, metrics);
        }
        for (name, value) in prepared.response_headers {
            graphs = graphs.layer_all(SetResponseHeaderLayer::overriding(name, value));
        }
        // 账户页等响应需要比全局更严的 referrer 策略，路由自带的值优先。
        graphs = graphs.layer_all(SetResponseHeaderLayer::if_not_present(
            REFERRER_POLICY,
            prepared.referrer_policy,
        ));
        graphs = graphs.layer_all(SetSensitiveResponseHeadersLayer::new([SET_COOKIE]));
        graphs.layer_all(SetSensitiveRequestHeadersLayer::new([
            AUTHORIZATION,
            COOKIE,
            PROXY_AUTHORIZATION,
        ]))
    })
}

// 计时覆盖读 body 与 handler，超时时副作用可能已提交；408 会让浏览器在复用连接上
// 自动重发 POST，所以按服务端不可用返回 503。body limit 的 413 既可能来自 limit 层，
// 也可能来自 handler 读 body 时的 extractor，两条路径都在这里经过。
async fn deadline(
    metrics: SecurityMetrics,
    timeout: Duration,
    mut request: Request,
    next: Next,
) -> Response {
    let probe = BodyLimitProbe::attach(&mut request);
    let set_cookie = DeadlineSetCookie::default();
    request.extensions_mut().insert(set_cookie.clone());
    match tokio::time::timeout(timeout, next.run(request)).await {
        Ok(response) => {
            if response.status() == StatusCode::PAYLOAD_TOO_LARGE && probe.rejected() {
                metrics.record(SecurityReject::BodyLimit);
            }
            response
        }
        Err(_) => {
            metrics.record(SecurityReject::Timeout);
            let mut response = StatusCode::SERVICE_UNAVAILABLE.into_response();
            if let Some(cookie) = set_cookie.take() {
                response.headers_mut().append(SET_COOKIE, cookie);
            }
            response
        }
    }
}

fn prepare(config: &SecurityConfig) -> PluginResult<PreparedSecurity> {
    let cors = build_cors(config)?;
    let headers = &config.headers;
    let response_headers = vec![
        header("strict-transport-security", &headers.hsts)?,
        header("content-security-policy", &headers.content_security_policy)?,
        header("x-content-type-options", &headers.x_content_type_options)?,
    ];
    let referrer_policy =
        HeaderValue::from_str(&headers.referrer_policy).map_err(|_| invalid_config())?;
    let rate = u64::from(config.rate_limit.requests_per_second);
    let rate_period = Duration::from_nanos(1_000_000_000_u64.div_ceil(rate));
    let websocket_origins = config
        .cors
        .enforce_websocket_origin
        .then(|| Arc::new(config.cors.allow_origins.clone()));
    Ok(PreparedSecurity {
        body_limit: config.body_limit_bytes,
        timeout: Duration::from_millis(config.request_timeout_ms),
        rate_period,
        rate_burst: config.rate_limit.burst,
        cors,
        websocket_origins,
        response_headers,
        referrer_policy,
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
        .allow_headers([ACCEPT, AUTHORIZATION, CONTENT_TYPE])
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
