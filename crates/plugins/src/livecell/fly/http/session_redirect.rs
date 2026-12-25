//! 未登录或会话已失效的浏览器 HTML GET 导航重定向中间件：
//! 受保护页面收到 403/401 时，未登录或会话已失效则 303 重定向回登录页（携带失效 Cookie 时一并清理）；
//! 已登录且会话有效但无权限的请求，以及 AJAX/JSON/API 请求保留原 401/403。

use super::pages::sign_in_again_with_scheme;
use crate::livecell::fly::FlyAccounts;
use crate::session::{SameSiteConfig, Session, SessionCookieConfig};
use axum::Router;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use kxed_core::RequestContext;
use std::sync::Arc;
use tower_cookies::Cookie;
use tower_cookies::cookie::SameSite;

/// 清除失效会话 Cookie 所需的属性快照（与 `SessionPlugin` 下发属性保持一致）。
#[derive(Clone)]
pub(in crate::livecell::fly) struct SessionCookieClearSpec {
    name: String,
    path: String,
    domain: Option<String>,
    http_only: bool,
    same_site: SameSite,
    secure: bool,
}

impl SessionCookieClearSpec {
    pub(in crate::livecell::fly) fn from_config(
        cookie: &SessionCookieConfig,
        effective_secure: bool,
    ) -> Self {
        let same_site = match cookie.same_site {
            SameSiteConfig::Strict => SameSite::Strict,
            SameSiteConfig::Lax => SameSite::Lax,
            SameSiteConfig::None => SameSite::None,
        };
        Self {
            name: cookie.name.clone(),
            path: cookie.path.clone(),
            domain: cookie.domain.clone(),
            http_only: cookie.http_only,
            same_site,
            secure: effective_secure,
        }
    }

    fn clear_header(&self) -> Option<HeaderValue> {
        let mut cookie = Cookie::build((self.name.clone(), ""))
            .path(self.path.clone())
            .http_only(self.http_only)
            .same_site(self.same_site)
            .secure(self.secure)
            .build();
        cookie.make_removal();
        if let Some(domain) = self.domain.as_deref() {
            cookie.set_domain(domain.to_owned());
        }
        HeaderValue::from_str(&cookie.to_string()).ok()
    }
}

struct RedirectState {
    accounts: Arc<FlyAccounts>,
    cookie_spec: SessionCookieClearSpec,
    admin_hosts: crate::livecell::http::AdminHosts,
}

pub(in crate::livecell::fly) fn apply(
    router: Router,
    accounts: Arc<FlyAccounts>,
    cookie_spec: SessionCookieClearSpec,
    admin_hosts: crate::livecell::http::AdminHosts,
) -> Router {
    let state = Arc::new(RedirectState {
        accounts,
        cookie_spec,
        admin_hosts,
    });
    router.layer(axum::middleware::from_fn_with_state(
        state,
        redirect_revoked_session_html_get,
    ))
}

async fn redirect_revoked_session_html_get(
    State(state): State<Arc<RedirectState>>,
    request: Request,
    next: Next,
) -> Response {
    if request.method() != Method::GET || !state.admin_hosts.allows(&request) {
        return next.run(request).await;
    }
    if kxed_web_site::SitePolicy::from_extensions(request.extensions())
        .is_some_and(|policy| policy.auth == kxed_web_site::SiteAuthPolicy::Passthrough)
    {
        return next.run(request).await;
    }
    let path = request.uri().path();
    if is_public_account_entry(&state.accounts, path) {
        return next.run(request).await;
    }
    let is_account = is_account_route(&state.accounts, path);
    let is_html_nav = is_browser_html_get(request.headers());
    if !is_account && !is_html_nav {
        return next.run(request).await;
    }

    let session = request
        .extensions()
        .get::<crate::session::tower_sessions::Session>()
        .cloned()
        .map(Session::from);
    let has_session_cookie = has_cookie(request.headers(), &state.cookie_spec.name);
    let sso = state.accounts.effective_sso();
    let has_sso_cookie = sso.enabled && has_cookie(request.headers(), sso.effective_cookie_name());
    let carried_auth_cookie =
        has_session_cookie || has_sso_cookie || session.as_ref().is_some_and(|s| s.id().is_some());
    // 账户路由自身处理无 Cookie 跳转；仅在携带旧 Cookie 时介入清理失效会话。
    if is_account && !carried_auth_cookie {
        return next.run(request).await;
    }

    let identity = request
        .extensions()
        .get::<RequestContext>()
        .and_then(|ctx| ctx.identity());
    let target = request
        .uri()
        .path_and_query()
        .map(|pq| pq.as_str().to_owned());
    let req_headers = request.headers().clone();
    let req_scheme = request
        .extensions()
        .get::<kxed_core::RequestScheme>()
        .copied();

    let mut response = next.run(request).await;
    let is_auth_failure = matches!(
        response.status(),
        StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED
    );
    let is_account_login_redirect = is_account && response.status() == StatusCode::SEE_OTHER;
    if !(is_account_login_redirect || (is_auth_failure && is_html_nav)) {
        return response;
    }

    let viewer = identity
        .as_deref()
        .map(|id| crate::livecell::assembly::viewer(Some(id)));
    if let Some(ref viewer) = viewer {
        match state.accounts.is_session_valid(viewer).await {
            // 会话仍有效：若因未完成强制合规（如 TOTP/改密）被面板拒绝，保留原路径并 303 引导至独立合规页且不清 Cookie。
            Ok(true) => {
                if !is_account && response.status() == StatusCode::FORBIDDEN {
                    if let Ok(Some(required)) =
                        state.accounts.pending_compliance_redirect(viewer).await
                    {
                        if let (Some(ref sess), Some(raw_target)) = (&session, target.as_deref()) {
                            if let Some(safe_target) = state.accounts.return_path(raw_target) {
                                let _ = sess
                                    .insert(
                                        crate::livecell::fly::session::COMPLIANCE_NEXT_KEY,
                                        safe_target,
                                    )
                                    .await;
                                let _ = sess.save().await;
                            }
                        }
                        tracing::info!(
                            target: "kxed::livecell::access",
                            guard = viewer.guard().unwrap_or(""),
                            subject = viewer.subject().unwrap_or(""),
                            tenant = viewer.tenant().unwrap_or(""),
                            path = target.as_deref().unwrap_or(""),
                            location = %required,
                            reason = "pending_compliance_redirect",
                            "redirecting panel request to required compliance page"
                        );
                        return axum::response::Redirect::to(&required).into_response();
                    }
                }
                return response;
            }
            // 认证存储暂不可用时不误判为登出。
            Err(_) => return response,
            Ok(false) => {}
        }
    }

    let mut flushed_session = false;
    if let Some(ref sess) = session {
        if sess.id().is_some() && sess.flush().await.is_ok() {
            flushed_session = true;
        }
    }

    if !is_account_login_redirect {
        response =
            sign_in_again_with_scheme(&state.accounts, target.as_deref(), &req_headers, req_scheme);
    }
    if has_session_cookie && !flushed_session {
        if let Some(clear) = state.cookie_spec.clear_header() {
            response.headers_mut().append(header::SET_COOKIE, clear);
        }
    }
    if has_sso_cookie {
        if let Some(clear_sso) = state.accounts.clear_stateless_cookie(viewer.as_ref()) {
            response.headers_mut().append(header::SET_COOKIE, clear_sso);
        }
    }
    response
}

fn is_browser_html_get(headers: &HeaderMap) -> bool {
    if headers.contains_key(header::AUTHORIZATION) {
        return false;
    }
    if headers
        .get("x-requested-with")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("xmlhttprequest"))
    {
        return false;
    }
    if headers
        .get("sec-fetch-mode")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| !v.eq_ignore_ascii_case("navigate"))
    {
        return false;
    }
    kxed_core::accepts_html(headers)
}

fn is_account_route(accounts: &FlyAccounts, path: &str) -> bool {
    let base = accounts.base();
    path == base
        || path
            .strip_prefix(base)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn is_public_account_entry(accounts: &FlyAccounts, path: &str) -> bool {
    let login = accounts.login_path();
    if path == login
        || path
            .strip_prefix(&login)
            .is_some_and(|rest| rest.starts_with('/'))
    {
        return true;
    }
    let Some(rest) = path
        .strip_prefix(accounts.base())
        .and_then(|rest| rest.strip_prefix('/'))
    else {
        return false;
    };
    let rest = rest.trim_end_matches('/');
    matches!(rest, "login" | "register" | "challenge") || rest.starts_with("login/")
}

fn has_cookie(headers: &HeaderMap, name: &str) -> bool {
    for value in headers.get_all(header::COOKIE) {
        let Ok(raw) = value.to_str() else {
            continue;
        };
        for pair in raw.split(';') {
            let Some((k, v)) = pair.split_once('=') else {
                continue;
            };
            if k.trim() == name && !v.trim().is_empty() {
                return true;
            }
        }
    }
    false
}
