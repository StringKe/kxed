use crate::security::exempt::PluginPathExemptions;
use crate::security::guards::GuardLayer;
use crate::security::guards::body_limit::BodyLimits;
use crate::security::guards::client_ip::{AttachClient, AttachForwardedProxy, ForwardedClient};
use crate::security::guards::csrf::Csrf;
use crate::security::guards::edge::Edge;
use crate::security::guards::forwarded::ObserveForwarded;
use crate::security::guards::host::{HostGuard, TrustedHosts};
use crate::security::guards::https_redirect::HttpsRedirect;
use crate::security::guards::origin::WebsocketOrigin;
use crate::security::guards::origin_secret::OriginSecretGuard;
use crate::security::guards::preflight::{CorsPolicy, PreflightLayer};
use crate::security::rate::{ClientKey, GovernorGuard};
use crate::security::route_rate::{RouteLimits, RouteRate};
use crate::security::{
    CspPreset, SecurityConfig, SecurityMetrics, SecurityPipelineHooks, TrustedProxyPolicy,
};
use kxed_core::http::header::REFERRER_POLICY;
use kxed_core::http::middleware::{BoxHttpService, Middleware};
use kxed_core::http::{HeaderName, HeaderValue};
use kxed_core::plugin::{AppState, PluginError, PluginResult, PublicHttpGraphs};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Default)]
struct MiddlewareStack(Vec<Arc<dyn Middleware>>);

impl MiddlewareStack {
    fn push<M: Middleware>(&mut self, layer: M) {
        self.0.push(Arc::new(layer));
    }

    fn push_opt<M: Middleware>(&mut self, layer: Option<M>) {
        if let Some(layer) = layer {
            self.0.push(Arc::new(layer));
        }
    }
}

impl Middleware for MiddlewareStack {
    fn wrap(&self, mut next: BoxHttpService) -> BoxHttpService {
        for layer in self.0.iter().rev() {
            next = layer.wrap(next);
        }
        next
    }
}

pub(crate) struct PreparedSecurity {
    body_limit: usize,
    rate_period: Duration,
    rate_burst: u32,
    cors: Option<PreflightLayer>,
    websocket_origins: Option<Arc<Vec<String>>>,
    websocket_exempt_paths: Arc<BTreeSet<Box<str>>>,
    csrf_origins: Option<Arc<Vec<String>>>,
    csrf_exempt_prefixes: Arc<[String]>,
    csrf_exempt_paths: Arc<BTreeSet<Box<str>>>,
    forwarded_ignored: bool,
    trusted_hosts: Option<TrustedHosts>,
    hsts: HeaderValue,
    hsts_on_http: bool,
    response_headers: Vec<(HeaderName, HeaderValue)>,
    route_overridable: Vec<(HeaderName, HeaderValue)>,
}

pub(crate) enum RateStage {
    Process(ClientKey),
    #[cfg(feature = "security-redis")]
    Shared(std::sync::Arc<crate::security::shared_rate::SharedLimits>),
}

/// 按由外至内的顺序叠装外层维护挂点、响应安全头、回源秘钥校验、代理协议/主机解析、Host 白名单、HTTPS 重定向、
/// `SitePolicyLayer` 挂点、WebSocket Origin、CORS、无状态 CSRF、客户端地址、全局/分档限流与请求体上限。
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_transform(
    config: &SecurityConfig,
    rate: RateStage,
    metrics: SecurityMetrics,
    probe_has_session: bool,
    app_state: AppState,
    csp_preset: Option<CspPreset>,
    exemptions: &PluginPathExemptions,
    hooks: SecurityPipelineHooks,
) -> PluginResult<impl FnOnce(PublicHttpGraphs) -> PublicHttpGraphs + Send + 'static> {
    let prepared = prepare(config, csp_preset, exemptions)?;
    #[cfg(feature = "security-redis")]
    let shared: Option<Arc<dyn Middleware>> = match &rate {
        RateStage::Shared(limits) => {
            let limits = limits.clone();
            Some(Arc::new(kxed_core::http::middleware::from_fn(
                move |request: kxed_core::http::Request,
                      next: kxed_core::http::middleware::Next| {
                    crate::security::shared_rate::guard(limits.clone(), request, next)
                },
            )))
        }
        RateStage::Process(_) => None,
    };
    #[cfg(not(feature = "security-redis"))]
    let shared: Option<Arc<dyn Middleware>> = None;
    let (routes, governor) = rate_layers(config, rate, &prepared, &metrics)?;
    let forwarded_client =
        (!prepared.forwarded_ignored).then(|| ForwardedClient::new(&config.trusted_proxy));
    let https_redirect = config
        .https_redirect
        .enabled
        .then(|| HttpsRedirect::new(&config.trusted_proxy, prepared.trusted_hosts.clone()));
    let guard_metrics = || metrics.clone();
    let origin_secret = OriginSecretGuard::new(&config.trusted_proxy, guard_metrics());
    let forwarded_proxy = forwarded_client.clone().map(|client| AttachForwardedProxy {
        client,
        trust_forwarded_host: config.trusted_proxy.trust_forwarded_host,
        require_origin_secret: config.trusted_proxy.has_origin_secrets(),
    });
    let mut outer_stack = MiddlewareStack::default();
    outer_stack.push(GuardLayer::new(Edge {
        overriding: prepared.response_headers,
        fallback: prepared.route_overridable,
        hsts: Some(prepared.hsts),
        hsts_on_http: prepared.hsts_on_http,
        scheme_resolver: forwarded_client.clone(),
    }));
    outer_stack.push_opt(origin_secret.map(GuardLayer::new));
    outer_stack.push_opt(forwarded_proxy.map(GuardLayer::new));
    outer_stack.push_opt(prepared.trusted_hosts.map(|hosts| {
        GuardLayer::new(HostGuard {
            hosts,
            metrics: guard_metrics(),
        })
    }));
    outer_stack.push_opt(https_redirect.map(GuardLayer::new));
    let websocket_origins = prepared.websocket_origins;
    let websocket_exempt_paths = prepared.websocket_exempt_paths;
    let cors = prepared.cors;
    let csrf_origins = prepared.csrf_origins;
    let csrf_exempt_prefixes = prepared.csrf_exempt_prefixes;
    let csrf_exempt_paths = prepared.csrf_exempt_paths;
    let forwarded_ignored = prepared.forwarded_ignored;
    let body_limit = prepared.body_limit;
    Ok(move |graphs: PublicHttpGraphs| {
        let has_session = resolve_has_session(probe_has_session, &app_state);
        let mut inner_stack = MiddlewareStack::default();
        inner_stack.push_opt(websocket_origins.map(|allowed| {
            GuardLayer::new(WebsocketOrigin {
                allowed,
                exempt_paths: websocket_exempt_paths,
                scheme_resolver: forwarded_client.clone(),
                metrics: metrics.clone(),
            })
        }));
        inner_stack.push_opt(cors);
        inner_stack.push_opt(csrf_origins.map(|allowed| {
            GuardLayer::new(Csrf {
                allowed,
                exempt_prefixes: csrf_exempt_prefixes,
                exempt_paths: csrf_exempt_paths,
                scheme_resolver: forwarded_client.clone(),
                metrics: metrics.clone(),
                has_session,
            })
        }));
        inner_stack.push_opt(forwarded_client.map(|client| {
            GuardLayer::new(AttachClient {
                client,
                metrics: metrics.clone(),
            })
        }));
        inner_stack.push_opt(
            forwarded_ignored.then(|| GuardLayer::new(ObserveForwarded(metrics.clone()))),
        );
        inner_stack.push_opt(shared);
        inner_stack.push_opt(governor);
        inner_stack.push_opt(routes.map(|limits| GuardLayer::new(RouteRate(limits))));
        inner_stack.push(GuardLayer::new(BodyLimits {
            max_bytes: body_limit,
            metrics,
        }));
        let mut graphs = graphs.layer_all(inner_stack);
        if let Some(after_host_guard) = hooks.take_after_host_guard() {
            graphs = after_host_guard(graphs);
        }
        graphs = graphs.layer_all(outer_stack);
        if let Some(outer) = hooks.take_outer() {
            graphs = outer(graphs);
        }
        graphs
    })
}

fn resolve_has_session(probe_has_session: bool, app_state: &AppState) -> bool {
    #[cfg(feature = "session")]
    {
        probe_has_session || app_state.get::<crate::session::SessionReader>().is_some()
    }
    #[cfg(not(feature = "session"))]
    {
        let _ = (probe_has_session, app_state);
        false
    }
}

fn rate_layers(
    config: &SecurityConfig,
    rate: RateStage,
    prepared: &PreparedSecurity,
    metrics: &SecurityMetrics,
) -> PluginResult<(Option<Arc<RouteLimits>>, Option<GuardLayer<GovernorGuard>>)> {
    #[cfg(feature = "security-redis")]
    let RateStage::Process(key) = rate else {
        return Ok((None, None));
    };
    #[cfg(not(feature = "security-redis"))]
    let RateStage::Process(key) = rate;
    let routes = RouteLimits::new(&config.rate_limit.routes, key.clone(), metrics.clone())?;
    let governor = GovernorGuard::new(
        key,
        prepared.rate_period,
        prepared.rate_burst,
        metrics.clone(),
    )
    .ok_or_else(|| PluginError::message("security rate limiter configuration is invalid"))?;
    Ok((routes, Some(GuardLayer::new(governor))))
}

pub(crate) fn prepare(
    config: &SecurityConfig,
    csp_preset: Option<CspPreset>,
    exemptions: &PluginPathExemptions,
) -> PluginResult<PreparedSecurity> {
    let cors = build_cors(config, exemptions)?;
    let headers = &config.headers;
    let hsts = HeaderValue::from_str(&headers.hsts).map_err(|_| invalid_config())?;
    let response_headers = vec![header(
        "x-content-type-options",
        &headers.x_content_type_options,
    )?];
    let route_overridable = vec![
        header("content-security-policy", headers.effective_csp(csp_preset))?,
        (
            REFERRER_POLICY,
            HeaderValue::from_str(&headers.referrer_policy).map_err(|_| invalid_config())?,
        ),
    ];
    let rate_period = config.rate_limit.emission();
    let explicit = Arc::new(config.cors.explicit_origins());
    let websocket_exempt_paths = Arc::new(
        config
            .cors
            .websocket_origin_exempt_paths
            .iter()
            .chain(&exemptions.ws_paths)
            .map(|path| Box::<str>::from(path.as_str()))
            .collect::<BTreeSet<_>>(),
    );
    let csrf_exempt_prefixes: Arc<[String]> = exemptions
        .csrf_prefixes
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>()
        .into();
    let csrf_exempt_paths = Arc::new(
        exemptions
            .csrf_paths
            .iter()
            .map(|path| Box::<str>::from(path.as_str()))
            .collect::<BTreeSet<_>>(),
    );
    Ok(PreparedSecurity {
        body_limit: config.max_body_bytes,
        rate_period,
        rate_burst: config.rate_limit.burst,
        cors,
        websocket_origins: config
            .cors
            .enforce_websocket_origin
            .then(|| explicit.clone()),
        websocket_exempt_paths,
        csrf_origins: config.csrf.enabled.then_some(explicit),
        csrf_exempt_prefixes,
        csrf_exempt_paths,
        forwarded_ignored: config.trusted_proxy.policy != TrustedProxyPolicy::ForwardedHeaders,
        trusted_hosts: TrustedHosts::new(&config.trusted_hosts),
        hsts,
        hsts_on_http: headers.hsts_on_http,
        response_headers,
        route_overridable,
    })
}

fn build_cors(
    config: &SecurityConfig,
    exemptions: &PluginPathExemptions,
) -> PluginResult<Option<PreflightLayer>> {
    if config.cors.allow_origins.is_empty() {
        return Ok(None);
    }
    let allow_any_origin = config.cors.allow_origins.as_slice() == ["*"];
    let origins = if allow_any_origin {
        Vec::new()
    } else {
        config
            .cors
            .allow_origins
            .iter()
            .map(|origin| HeaderValue::from_str(origin).map_err(|_| invalid_config()))
            .collect::<PluginResult<Vec<_>>>()?
    };
    let headers = config
        .cors
        .header_names()
        .map_err(|error| PluginError::message(error.to_string()))?;
    let cors = CorsPolicy::new(
        allow_any_origin,
        origins,
        headers,
        config.cors.allow_credentials,
    );
    let exempt_prefixes = config
        .cors
        .exempt_path_prefixes
        .iter()
        .chain(&exemptions.cors_prefixes)
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let exempt_paths = config
        .cors
        .exempt_paths
        .iter()
        .chain(&exemptions.cors_paths)
        .map(|path| Box::<str>::from(path.as_str()))
        .collect::<BTreeSet<_>>();
    Ok(Some(PreflightLayer::new(
        cors,
        exempt_prefixes,
        exempt_paths,
    )))
}

fn header(name: &'static str, value: &str) -> PluginResult<(HeaderName, HeaderValue)> {
    let value = HeaderValue::from_str(value).map_err(|_| invalid_config())?;
    Ok((HeaderName::from_static(name), value))
}

fn invalid_config() -> PluginError {
    PluginError::message("security configuration contains an invalid HTTP header value")
}
