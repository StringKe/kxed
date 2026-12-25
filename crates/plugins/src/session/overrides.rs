use crate::session::config::cookie::CookieSpec;
use crate::session::layer::HttpTransform;
pub(crate) use crate::session::sso_url::{
    build_sso_login_redirect, expand_next_with_request_host, resolve_sso_login_url,
    validate_redirect_next,
};
#[cfg(feature = "livecell-fly")]
pub(crate) use crate::session::sso_url::{canonical_host, extract_request_host, rewrite_url_host};
use axum::extract::{Request, State};
use axum::http::header::{CACHE_CONTROL, LOCATION, REFERRER_POLICY};
use axum::http::{HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use kxed_core::plugin::{PluginResult, ProcessLocalProbe};
use kxed_core::{AppErr, RequestScheme, SecretString};
use percent_encoding::percent_decode_str;
use std::sync::Arc;

/// 插件在 `declare` 阶段发布给 `SessionPlugin` 的显式 SSO 覆写。
/// `Some(overrides)` 表示代码侧显式启用并覆写，`None` 表示代码侧显式关闭（优先于 TOML）。
pub(crate) struct PublishedSessionOverrides(pub(crate) Option<SessionOverrides>);

/// Fly 账户插件在 `declare` 阶段发布的本地登录路径与排除路由，供 TOML `[fly.accounts.sso]` 构建登录跳转覆写。
#[cfg(feature = "livecell-fly")]
pub(crate) struct PublishedFlyLoginSurface {
    pub(crate) local_login_path: String,
    pub(crate) excluded_routes: Vec<String>,
}

pub(crate) fn resolve_overrides(
    probe: &ProcessLocalProbe,
    local: Option<&SessionOverrides>,
) -> PluginResult<SessionOverrides> {
    if let Some(overrides) = local {
        return Ok(overrides.clone());
    }
    if let Some(published) = probe.published::<PublishedSessionOverrides>().next() {
        return Ok(published.0.clone().unwrap_or_default());
    }
    #[cfg(feature = "livecell-fly")]
    if let Some(surface) = probe.published::<PublishedFlyLoginSurface>().next() {
        let fly = probe.config::<crate::livecell::FlyAccountConfig>()?;
        if let Some(overrides) = fly
            .sso
            .to_session_overrides(&surface.local_login_path, &surface.excluded_routes)
        {
            return Ok(overrides);
        }
    }
    Ok(SessionOverrides::default())
}

#[derive(Clone, Default)]
pub(crate) struct SessionOverrides {
    pub(crate) cookie_name: Option<String>,
    pub(crate) cookie_domain: Option<String>,
    pub(crate) session_namespace: Option<String>,
    pub(crate) shared_key: Option<SecretString>,
    pub(crate) login_redirect: Option<SessionLoginRedirect>,
}

#[derive(Clone)]
pub(crate) struct SessionLoginRedirect {
    pub(crate) local_login_path: String,
    pub(crate) sso_login_url: String,
    pub(crate) allowed_redirect_hosts: Vec<String>,
    pub(crate) excluded_routes: Vec<String>,
    pub(crate) strict_origin_check: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
}

impl SessionOverrides {
    pub(crate) fn apply_to_cookie(&self, mut spec: CookieSpec) -> CookieSpec {
        if let Some(name) = &self.cookie_name {
            spec.name = name.clone();
        }
        if let Some(domain) = &self.cookie_domain {
            spec.domain = Some(domain.clone());
        }
        spec
    }
}

pub(crate) fn wrap_login_redirect(
    inner: HttpTransform,
    redirect: SessionLoginRedirect,
) -> HttpTransform {
    let redirect = Arc::new(redirect);
    Box::new(move |graphs| {
        let graphs = inner(graphs);
        graphs.layer_all(axum::middleware::from_fn_with_state(
            redirect,
            rewrite_login_redirect,
        ))
    })
}

async fn rewrite_login_redirect(
    State(config): State<Arc<SessionLoginRedirect>>,
    request: Request,
    next: Next,
) -> Response {
    let headers = request.headers().clone();
    let request_scheme = request.extensions().get::<RequestScheme>().copied();
    let mut response = next.run(request).await;
    if !matches!(response.status(), StatusCode::FOUND | StatusCode::SEE_OTHER) {
        return response;
    }
    let Some(location) = response
        .headers()
        .get(LOCATION)
        .and_then(|value| value.to_str().ok())
    else {
        return response;
    };
    let Some(return_to) = extract_local_login_return_to(location, &config.local_login_path) else {
        return response;
    };
    let excluded: Vec<&str> = config.excluded_routes.iter().map(String::as_str).collect();
    let strict_origin = config
        .strict_origin_check
        .as_ref()
        .is_none_or(|check| check());
    let Some(resolved_login_url) = resolve_sso_login_url(
        &config.sso_login_url,
        &config.allowed_redirect_hosts,
        &headers,
        request_scheme,
        strict_origin,
    ) else {
        tracing::warn!(
            target: "kxed::session",
            login_url = %config.sso_login_url,
            "rejecting SSO login redirect: request Host is missing, invalid, or not in allowed_redirect_hosts"
        );
        let mut rejected = AppErr::new(StatusCode::BAD_REQUEST, "invalid redirect host")
            .with_code("invalid_redirect_host")
            .into_response();
        rejected
            .headers_mut()
            .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
        rejected
            .headers_mut()
            .insert(REFERRER_POLICY, HeaderValue::from_static("same-origin"));
        return rejected;
    };
    let validated = return_to
        .as_deref()
        .and_then(|raw| {
            validate_redirect_next(
                raw,
                &config.allowed_redirect_hosts,
                &excluded,
                strict_origin,
            )
        })
        .map(|path| {
            expand_next_with_request_host(
                &path,
                &resolved_login_url,
                &config.allowed_redirect_hosts,
                &headers,
                request_scheme,
                strict_origin,
            )
        });
    let target = build_sso_login_redirect(&resolved_login_url, validated.as_deref());
    if let Ok(value) = HeaderValue::from_str(&target) {
        response.headers_mut().insert(LOCATION, value);
        response
            .headers_mut()
            .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
        response
            .headers_mut()
            .insert(REFERRER_POLICY, HeaderValue::from_static("same-origin"));
    }
    response
}

fn extract_local_login_return_to(location: &str, local_login_path: &str) -> Option<Option<String>> {
    if location == local_login_path {
        return Some(None);
    }
    let rest = location.strip_prefix(local_login_path)?.strip_prefix('?')?;
    for pair in rest.split('&') {
        if let Some(raw) = pair.strip_prefix("return_to=") {
            let decoded = percent_decode_str(raw).decode_utf8().ok()?.into_owned();
            return Some(Some(decoded));
        }
    }
    Some(None)
}
#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderMap;
    use axum::http::header::HOST;

    #[test]
    fn expand_next_prefers_authoritative_request_scheme_over_spoofed_forwarded_proto() {
        let mut headers = HeaderMap::new();
        headers.insert(HOST, HeaderValue::from_static("192.168.1.10:3000"));
        headers.insert("x-forwarded-proto", HeaderValue::from_static("https"));
        let http_next = expand_next_with_request_host(
            "/dashboard",
            "https://sso.example.com/login",
            &[],
            &headers,
            Some(RequestScheme::Http),
            false,
        );
        assert_eq!(http_next, "http://192.168.1.10:3000/dashboard");

        let http_login = resolve_sso_login_url(
            "{scheme}://{host}:18000/account/login",
            &[],
            &headers,
            Some(RequestScheme::Http),
            false,
        );
        assert_eq!(
            http_login.as_deref(),
            Some("http://192.168.1.10:18000/account/login")
        );

        headers.insert("x-forwarded-proto", HeaderValue::from_static("http"));
        let https_next = expand_next_with_request_host(
            "/dashboard",
            "http://sso.example.com/login",
            &[],
            &headers,
            Some(RequestScheme::Https),
            false,
        );
        assert_eq!(https_next, "https://192.168.1.10:3000/dashboard");

        let https_login = resolve_sso_login_url(
            "{scheme}://{host}:18000/account/login",
            &[],
            &headers,
            Some(RequestScheme::Https),
            false,
        );
        assert_eq!(
            https_login.as_deref(),
            Some("https://192.168.1.10:18000/account/login")
        );
    }

    #[tokio::test]
    async fn rejected_redirect_host_returns_structured_app_err_response() {
        use axum::Router;
        use axum::body::Body;
        use axum::routing::get;
        use tower::ServiceExt;

        let redirect = Arc::new(SessionLoginRedirect {
            local_login_path: "/login".to_owned(),
            sso_login_url: "{scheme}://{host}/sso".to_owned(),
            allowed_redirect_hosts: vec!["allowed.example.com".to_owned()],
            excluded_routes: vec!["/login".to_owned()],
            strict_origin_check: None,
        });
        let app = Router::new()
            .route(
                "/protected",
                get(|| async { (StatusCode::SEE_OTHER, [(LOCATION, "/login?return_to=/app")]) }),
            )
            .layer(axum::middleware::from_fn_with_state(
                redirect,
                rewrite_login_redirect,
            ));

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/protected")
                    .header(HOST, "evil.example.net")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(response.headers().get(CACHE_CONTROL).unwrap(), "no-store");
        assert_eq!(
            response.headers().get(REFERRER_POLICY).unwrap(),
            "same-origin"
        );
        let content_type = response
            .headers()
            .get(axum::http::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(content_type.contains("application/json"), "{content_type}");
        let body = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["error"], "invalid_redirect_host", "{json}");
        assert_eq!(json["message"], "invalid redirect host", "{json}");
    }
}
