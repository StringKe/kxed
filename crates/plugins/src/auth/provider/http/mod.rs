mod authorize;
mod device;
mod oauth;

use super::{OAuthPageResponse, OAuthProviderConfig, OAuthProviderError, OAuthProviderService};
use crate::security::RateQuota;
use kxed_core::command::RouteInfo;
use kxed_core::http::extract::Json;
use kxed_core::http::header::{
    AUTHORIZATION, CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE, PRAGMA, REFERRER_POLICY,
    X_FRAME_OPTIONS,
};
use kxed_core::http::response::{IntoResponse, Redirect, Response};
use kxed_core::http::{HeaderMap, HeaderValue, Method, Router, StatusCode, get, post};
use std::sync::Arc;
use std::time::Duration;

const TOKEN_QUOTA: RateQuota =
    RateQuota::per("oauth-provider-token", 60, Duration::from_secs(60), 60);
const MANAGE_QUOTA: RateQuota =
    RateQuota::per("oauth-provider-manage", 30, Duration::from_secs(60), 30);
const REVOCATION_STATUS_QUOTA: RateQuota = RateQuota::per(
    "oauth-provider-revocation-status",
    120,
    Duration::from_secs(60),
    120,
);
const DEVICE_QUOTA: RateQuota =
    RateQuota::per("oauth-provider-device", 30, Duration::from_secs(60), 30);

pub(crate) fn revocation_status_paths(
    config: &OAuthProviderConfig,
    extra_path: Option<&str>,
) -> Vec<String> {
    let prefix = config.path_prefix.trim_end_matches('/');
    let default_path = format!("{prefix}/revocation-status");
    let mut paths = vec![default_path.clone()];
    for candidate in [extra_path, config.revocation_status_path.as_deref()]
        .into_iter()
        .flatten()
    {
        let trimmed = candidate.trim();
        if trimmed.starts_with('/') && !paths.iter().any(|existing| existing == trimmed) {
            paths.push(trimmed.to_owned());
        }
    }
    paths
}

/// 构建 OAuth 2.1 / OIDC / Device Code 全部协议路由（可直接挂载到任意 `kxed_core::http::Router` 或测试 harness）。
pub fn router(service: Arc<OAuthProviderService>) -> Router {
    router_with_revocation_path(service, None)
}

/// 构建包含可选额外 `revocation-status` 兼容路径的完整 OAuth Provider 路由。
pub(crate) fn router_with_revocation_path(
    service: Arc<OAuthProviderService>,
    extra_revocation_path: Option<&str>,
) -> Router {
    let prefix = service
        .config()
        .path_prefix
        .trim_end_matches('/')
        .to_owned();
    let mut router = Router::new()
        .route("/.well-known/openid-configuration", get(oauth::discovery))
        .route(
            "/.well-known/oauth-authorization-server",
            get(oauth::discovery),
        )
        .route("/.well-known/jwks.json", get(oauth::jwks))
        .route(&format!("{prefix}/authorize"), get(authorize::authorize))
        .route(&format!("{prefix}/consent"), post(authorize::consent))
        .route(&format!("{prefix}/token"), post(oauth::token))
        .route(&format!("{prefix}/revoke"), post(oauth::revoke))
        .route(&format!("{prefix}/introspect"), post(oauth::introspect))
        .route(&format!("{prefix}/register"), post(oauth::register))
        .route(
            &format!("{prefix}/userinfo"),
            get(authorize::userinfo).post(authorize::userinfo),
        )
        .route(
            &format!("{prefix}/logout"),
            get(authorize::logout_get).post(authorize::logout_post),
        )
        .route(
            &format!("{prefix}/device_authorization"),
            post(device::device_authorization),
        )
        .route(
            &format!("{prefix}/device"),
            get(device::device_page_get).post(device::device_page_post),
        );
    for rev_path in revocation_status_paths(service.config(), extra_revocation_path) {
        router = router.route(&rev_path, post(oauth::revocation_status));
    }
    if service.config().protected_resource.enabled {
        router = router.route(
            "/.well-known/oauth-protected-resource",
            get(oauth::protected_resource),
        );
    }
    router.with_state(service)
}

/// 返回需要向 `AuthPlugin` 的 `AnonymousPaths` 登记的精确匿名路径（保留浏览器会话解析，供授权、同意、登出与设备确认页使用）。
pub(crate) fn anonymous_paths(config: &OAuthProviderConfig) -> Vec<String> {
    let prefix = config.path_prefix.trim_end_matches('/');
    vec![
        format!("{prefix}/authorize"),
        format!("{prefix}/consent"),
        format!("{prefix}/logout"),
        format!("{prefix}/device"),
    ]
}

/// 返回需要向 `AuthPlugin` 登记为精确透传（`PassthroughExact`）的协议端点：
/// 跳过宿主 `AuthLayer` 对 `Authorization: Bearer/Basic` 的提取与校验，原样交由 OAuth Provider 自验。
pub(crate) fn passthrough_paths(
    config: &OAuthProviderConfig,
    extra_revocation_path: Option<&str>,
) -> Vec<String> {
    let prefix = config.path_prefix.trim_end_matches('/');
    let mut paths = vec![
        "/.well-known/openid-configuration".to_owned(),
        "/.well-known/oauth-authorization-server".to_owned(),
        "/.well-known/jwks.json".to_owned(),
        format!("{prefix}/token"),
        format!("{prefix}/revoke"),
        format!("{prefix}/introspect"),
        format!("{prefix}/register"),
        format!("{prefix}/userinfo"),
        format!("{prefix}/device_authorization"),
    ];
    paths.extend(revocation_status_paths(config, extra_revocation_path));
    if config.protected_resource.enabled {
        paths.push("/.well-known/oauth-protected-resource".to_owned());
    }
    paths
}

/// 返回用于 `kxed` 路由表诊断的 [`RouteInfo`] 清单。
pub(crate) fn route_infos(
    config: &OAuthProviderConfig,
    extra_revocation_path: Option<&str>,
) -> Vec<RouteInfo> {
    let prefix = config.path_prefix.trim_end_matches('/');
    let mut routes = vec![
        RouteInfo::http([Method::GET], "/.well-known/openid-configuration"),
        RouteInfo::http([Method::GET], "/.well-known/oauth-authorization-server"),
        RouteInfo::http([Method::GET], "/.well-known/jwks.json"),
        RouteInfo::http([Method::GET], format!("{prefix}/authorize")),
        RouteInfo::http([Method::POST], format!("{prefix}/consent")),
        RouteInfo::http([Method::POST], format!("{prefix}/token")),
        RouteInfo::http([Method::POST], format!("{prefix}/revoke")),
        RouteInfo::http([Method::POST], format!("{prefix}/introspect")),
        RouteInfo::http([Method::POST], format!("{prefix}/register")),
        RouteInfo::http([Method::GET, Method::POST], format!("{prefix}/userinfo")),
        RouteInfo::http([Method::GET, Method::POST], format!("{prefix}/logout")),
        RouteInfo::http([Method::POST], format!("{prefix}/device_authorization")),
        RouteInfo::http([Method::GET, Method::POST], format!("{prefix}/device")),
    ];
    for rev_path in revocation_status_paths(config, extra_revocation_path) {
        routes.push(RouteInfo::http([Method::POST], rev_path));
    }
    if config.protected_resource.enabled {
        routes.push(RouteInfo::http(
            [Method::GET],
            "/.well-known/oauth-protected-resource",
        ));
    }
    routes
}

pub(super) async fn check_rate_limit(
    service: &OAuthProviderService,
    headers: &HeaderMap,
    endpoint: &str,
    quota: &RateQuota,
) -> Result<(), OAuthProviderError> {
    let Some(limiter) = &service.rate_limiter else {
        return Ok(());
    };
    let source = headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("local");
    let key = format!("oauth_provider|{endpoint}|{source}");
    limiter
        .check(quota, &key)
        .await
        .map_err(|_| OAuthProviderError::RateLimited)?;
    Ok(())
}

pub(super) fn extract_bearer(headers: &HeaderMap) -> Option<String> {
    headers
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|raw| raw.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

pub(super) fn json_no_store<T: serde::Serialize>(status: StatusCode, payload: &T) -> Response {
    let mut resp = (status, Json(payload)).into_response();
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp.headers_mut()
        .insert(PRAGMA, HeaderValue::from_static("no-cache"));
    resp
}

pub(super) fn json_public_cache<T: serde::Serialize>(payload: &T) -> Response {
    let mut resp = (StatusCode::OK, Json(payload)).into_response();
    resp.headers_mut().insert(
        CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=300"),
    );
    resp
}

/// 渲染带防点击劫持（`X-Frame-Options: DENY` + `CSP frame-ancestors 'none'`）与 `no-store` 的交互 HTML 页。
pub(super) fn secure_html_response(status: StatusCode, html: String) -> Response {
    secure_page_response(status, OAuthPageResponse::html(html))
}

/// 渲染页面渲染器产出的 HTML 响应并合并可选附加响应头（如语言偏好 Cookie）。
pub(super) fn secure_page_response(status: StatusCode, page: OAuthPageResponse) -> Response {
    let mut resp = (status, page.html).into_response();
    let headers = resp.headers_mut();
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(PRAGMA, HeaderValue::from_static("no-cache"));
    headers.insert(REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    headers.insert(X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'self'; script-src 'none'; style-src 'self' 'unsafe-inline'; img-src 'self' data: https:; frame-ancestors 'none'; form-action 'self'",
        ),
    );
    for (name, value) in page.extra_headers {
        headers.append(name, value);
    }
    resp
}

pub(super) fn redirect_no_store(target: &str) -> Response {
    let mut resp = Redirect::to(target).into_response();
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp.headers_mut()
        .insert(PRAGMA, HeaderValue::from_static("no-cache"));
    resp.headers_mut()
        .insert(REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    resp
}
