use axum::http::{HeaderMap, HeaderValue};
use kxed_core::Identity;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, RwLock};

/// 无状态加密 Cookie 验签结果：包含认证身份、可选 Cedar 主体实体类型与可选滑动续期响应头。
pub(crate) struct VerifiedStatelessCookie {
    pub(crate) identity: Identity,
    pub(crate) principal_type: Option<String>,
    pub(crate) renewed_cookie: Option<HeaderValue>,
}

/// 无状态 Cookie 的核验结论。`Unavailable` 是票据有效但吊销结论拿不到：要求登录的路由回 503，不跳登录也不清 Cookie，
/// 否则 Hub 认得会话又签回来，形成重定向循环。只有 Fly 的无状态 SSO 构造 `Verified` 与 `Unavailable`。
#[cfg_attr(not(feature = "livecell-fly"), allow(dead_code))]
pub(crate) enum StatelessCookieOutcome {
    Verified(Box<VerifiedStatelessCookie>),
    Absent,
    Unavailable(kxed_core::GuardName),
}

/// 无状态加密 Cookie 身份核验接口：当本地会话与 Bearer 均未命中时，作为认证层回退解析跨应用自包含 SSO Cookie。
pub(crate) trait StatelessCookieVerifier: Send + Sync {
    fn verify<'a>(
        &'a self,
        headers: &'a HeaderMap,
    ) -> Pin<Box<dyn Future<Output = StatelessCookieOutcome> + Send + 'a>>;

    /// 复查无状态身份是否仍然有效（过期、撤销钩子等）：`Some(true)` 有效，`Some(false)` 失效，`None` 表示校验依赖不可用。
    fn revalidate<'a>(
        &'a self,
        identity: &'a Identity,
    ) -> Pin<Box<dyn Future<Output = Option<bool>> + Send + 'a>> {
        let valid = !identity.is_expired_at(kxed_core::clock::now());
        Box::pin(async move { Some(valid) })
    }

    /// 若请求头携带了本无状态 SSO Cookie，则返回清除该 Cookie 的 `Set-Cookie`（`Max-Age=0`）。
    fn clear_cookie_header(&self, _headers: &HeaderMap) -> Option<HeaderValue> {
        None
    }

    /// 返回当前无状态 SSO Cookie 名称（用于在写回续期前检查响应是否已下发同名 `Set-Cookie`）。
    fn cookie_name(&self) -> Option<&str> {
        None
    }

    /// 本地会话已认证通过时，若请求携带了可续期的无状态 SSO Cookie 且剩余时间不超过一半，返回续期 `Set-Cookie`。
    fn renew_cookie_header<'a>(
        &'a self,
        _headers: &'a HeaderMap,
    ) -> Pin<Box<dyn Future<Output = Option<HeaderValue>> + Send + 'a>> {
        Box::pin(async { None })
    }
}

/// 挂载在 `AppState` 与 `AuthRuntime` 之间的共享槽位，供下游插件（如 Fly SSO）在启动时登记并在停机时卸载。
#[derive(Clone, Default)]
pub(crate) struct StatelessCookieFallback {
    verifier: Arc<RwLock<Option<Arc<dyn StatelessCookieVerifier>>>>,
}

impl StatelessCookieFallback {
    #[cfg(any(feature = "livecell-fly", test))]
    pub(crate) fn install(&self, verifier: Arc<dyn StatelessCookieVerifier>) {
        if let Ok(mut slot) = self.verifier.write() {
            *slot = Some(verifier);
        }
    }

    #[cfg(feature = "livecell-fly")]
    pub(crate) fn clear(&self) {
        if let Ok(mut slot) = self.verifier.write() {
            *slot = None;
        }
    }

    pub(crate) async fn verify(&self, headers: &HeaderMap) -> StatelessCookieOutcome {
        let verifier = self.verifier.read().ok().and_then(|slot| slot.clone());
        match verifier {
            Some(verifier) => verifier.verify(headers).await,
            None => StatelessCookieOutcome::Absent,
        }
    }

    pub(crate) async fn revalidate(&self, identity: &Identity) -> Option<bool> {
        let verifier = self.verifier.read().ok().and_then(|slot| slot.clone());
        match verifier {
            Some(verifier) => verifier.revalidate(identity).await,
            None => Some(!identity.is_expired_at(kxed_core::clock::now())),
        }
    }

    pub(crate) fn clear_cookie_header(&self, headers: &HeaderMap) -> Option<HeaderValue> {
        let verifier = self.verifier.read().ok().and_then(|slot| slot.clone())?;
        verifier.clear_cookie_header(headers)
    }

    pub(crate) fn cookie_name(&self) -> Option<String> {
        let verifier = self.verifier.read().ok().and_then(|slot| slot.clone())?;
        verifier.cookie_name().map(str::to_owned)
    }

    pub(crate) async fn renew_cookie_header(&self, headers: &HeaderMap) -> Option<HeaderValue> {
        let verifier = self.verifier.read().ok().and_then(|slot| slot.clone())?;
        verifier.renew_cookie_header(headers).await
    }

    pub(crate) fn attach_renewed_cookie(
        &self,
        response: &mut axum::response::Response,
        cookie: HeaderValue,
    ) {
        if matches!(
            response.status(),
            axum::http::StatusCode::UNAUTHORIZED | axum::http::StatusCode::FORBIDDEN
        ) {
            return;
        }
        if let Some(name) = self.cookie_name() {
            let already_set = response
                .headers()
                .get_all(axum::http::header::SET_COOKIE)
                .iter()
                .any(|value| {
                    value.to_str().ok().is_some_and(|raw| {
                        raw.split_once('=')
                            .is_some_and(|(k, _)| k.trim() == name.as_str())
                    })
                });
            if already_set {
                return;
            }
        }
        response
            .headers_mut()
            .append(axum::http::header::SET_COOKIE, cookie);
    }
}

pub(super) async fn redirect_unauthenticated(
    runtime: &super::AuthRuntime,
    login: &str,
    request: axum::extract::Request,
    stale_session_binding: bool,
    #[cfg(feature = "auth-session")] session: Option<&crate::session::Session>,
) -> axum::response::Response {
    use crate::auth::login_page::{login_redirect, login_redirect_with_status};
    use axum::http::StatusCode;
    let clear_sso = runtime
        .cookie_fallback
        .clear_cookie_header(request.headers());
    #[cfg(feature = "auth-session")]
    let has_session_cookie = runtime
        .session_cookie_clear
        .as_ref()
        .is_some_and(|spec| spec.has_cookie(request.headers()));
    #[cfg(feature = "auth-session")]
    let session_missing_in_store =
        has_session_cookie && session.is_none_or(|sess| sess.id().is_none());
    #[cfg(not(feature = "auth-session"))]
    let session_missing_in_store = false;

    let clearing_stale = stale_session_binding || clear_sso.is_some() || session_missing_in_store;
    if !clearing_stale {
        return login_redirect(login, &request);
    }

    let mut response = login_redirect_with_status(login, &request, StatusCode::SEE_OTHER);
    drop(request);
    #[cfg(feature = "auth-session")]
    let mut flushed_session = false;
    #[cfg(feature = "auth-session")]
    if let Some(sess) = session {
        if sess.id().is_some() && sess.flush().await.is_ok() {
            flushed_session = true;
        }
    }

    #[cfg(feature = "auth-session")]
    if has_session_cookie && !flushed_session {
        if let Some(clear) = runtime
            .session_cookie_clear
            .as_ref()
            .and_then(SessionCookieClear::clear_header)
        {
            response
                .headers_mut()
                .append(axum::http::header::SET_COOKIE, clear);
        }
    }
    if let Some(clear_sso) = clear_sso {
        response
            .headers_mut()
            .append(axum::http::header::SET_COOKIE, clear_sso);
    }
    response
}

#[cfg(feature = "auth-session")]
#[derive(Clone)]
pub(crate) struct SessionCookieClear {
    name: String,
    path: String,
    domain: Option<String>,
    http_only: bool,
    same_site: tower_cookies::cookie::SameSite,
    secure: bool,
}

#[cfg(feature = "auth-session")]
impl SessionCookieClear {
    pub(crate) fn from_config(
        cookie: &crate::session::SessionCookieConfig,
        effective_secure: bool,
    ) -> Self {
        use crate::session::SameSiteConfig;
        use tower_cookies::cookie::SameSite;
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

    pub(crate) fn has_cookie(&self, headers: &HeaderMap) -> bool {
        for value in headers.get_all(axum::http::header::COOKIE) {
            let Ok(raw) = value.to_str() else {
                continue;
            };
            for pair in raw.split(';') {
                let Some((k, v)) = pair.split_once('=') else {
                    continue;
                };
                if k.trim() == self.name && !v.trim().is_empty() {
                    return true;
                }
            }
        }
        false
    }

    pub(crate) fn clear_header(&self) -> Option<HeaderValue> {
        let mut cookie = tower_cookies::Cookie::build((self.name.clone(), ""))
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
