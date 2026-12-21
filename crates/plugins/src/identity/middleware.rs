//! 统一身份会话中间件、独立请求提取器、多 Realm 独立 Cookie 读写与 `auth_outage` 503 故障不误踢合同。

use crate::identity::compat::UtcTimestamp;
use crate::identity::config::{CookiePolicy, SessionTransport};
use crate::identity::error::IdentityError;
use crate::identity::model::{SessionWithUser, User, UserSession};
use crate::identity::service::IdentityHandle;
use axum::extract::{FromRequestParts, Request};
use axum::http::header::SET_COOKIE;
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue};
use axum::response::Response;
use kxed_core::{GuardName, Identity, RequestContext};
use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tower::{Layer, Service};

pub(crate) use crate::identity::routes::http::{
    extract_bearer_strict, extract_cookie_value, format_clear_login_csrf_cookie,
    format_clear_session_cookie, format_login_csrf_cookie, format_session_cookie,
    identity_error_response,
};

/// 会话中间件鉴权模式：`Required` 拒绝未登录（401），`Optional` 放行未登录但认证故障仍回 503。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdentitySessionMode {
    Required,
    Optional,
}

/// 已通过身份会话核验的请求态载体，自动注入扩展供业务 handler 与提取器读取。
#[derive(Clone, Debug)]
pub struct CurrentIdentity {
    pub identity: Arc<Identity>,
    pub user: User,
    pub session: UserSession,
    pub impersonator: Option<User>,
    pub from_cookie: bool,
}

impl<S: Send + Sync> FromRequestParts<S> for CurrentIdentity {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts.extensions.get::<Self>().cloned().ok_or_else(|| {
            identity_error_response(IdentityError::Unauthenticated(
                "authentication required".to_owned(),
            ))
        })
    }
}

/// 轻量活跃会话提取载体（不含机密令牌原文）。
#[derive(Clone, Debug)]
pub struct AuthSession {
    pub session: UserSession,
    pub user_id: i64,
    pub realm_id: String,
    pub from_cookie: bool,
}

impl<S: Send + Sync> FromRequestParts<S> for AuthSession {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts.extensions.get::<Self>().cloned().ok_or_else(|| {
            identity_error_response(IdentityError::Unauthenticated(
                "active session required".to_owned(),
            ))
        })
    }
}

/// 独立请求提取器：优先复用中间件注入的 [`CurrentIdentity`]，否则直接按扩展里的 [`IdentityHandle`] 核验。
#[derive(Clone, Debug)]
pub struct IdentitySessionExtractor(pub CurrentIdentity);

impl<S: Send + Sync> FromRequestParts<S> for IdentitySessionExtractor {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        if let Some(current) = parts.extensions.get::<CurrentIdentity>().cloned() {
            return Ok(Self(current));
        }
        let handle = parts
            .extensions
            .get::<IdentityHandle>()
            .cloned()
            .ok_or_else(|| {
                identity_error_response(IdentityError::unavailable("identity handle missing"))
            })?;
        let realm_id = handle.config().default_realm.clone();
        match authenticate_headers(&handle, &realm_id, &parts.headers, None).await {
            Ok(Some((current, _))) => Ok(Self(current)),
            Ok(None) => Err(identity_error_response(IdentityError::Unauthenticated(
                "missing session credential".to_owned(),
            ))),
            Err(err) => Err(identity_error_response(err)),
        }
    }
}

/// 统一身份会话 Tower Layer：支持多 Realm 独立 Cookie / Bearer / Hybrid、半程续期与 503 不误踢合同。
#[derive(Clone)]
pub struct IdentitySessionMiddleware {
    handle: IdentityHandle,
    realm_id: String,
    mode: IdentitySessionMode,
}

impl IdentitySessionMiddleware {
    pub fn new(
        handle: IdentityHandle,
        realm_id: impl Into<String>,
        mode: IdentitySessionMode,
    ) -> Self {
        Self {
            handle,
            realm_id: realm_id.into(),
            mode,
        }
    }

    pub fn required(handle: IdentityHandle, realm_id: impl Into<String>) -> Self {
        Self::new(handle, realm_id, IdentitySessionMode::Required)
    }

    pub fn optional(handle: IdentityHandle, realm_id: impl Into<String>) -> Self {
        Self::new(handle, realm_id, IdentitySessionMode::Optional)
    }
}

impl<S> Layer<S> for IdentitySessionMiddleware {
    type Service = IdentitySessionService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        IdentitySessionService {
            inner,
            handle: self.handle.clone(),
            realm_id: self.realm_id.clone(),
            mode: self.mode,
        }
    }
}

/// [`IdentitySessionMiddleware`] 对应的 Tower Service 实现。
#[derive(Clone)]
pub struct IdentitySessionService<S> {
    inner: S,
    handle: IdentityHandle,
    realm_id: String,
    mode: IdentitySessionMode,
}

impl<S> Service<Request> for IdentitySessionService<S>
where
    S: Service<Request, Response = Response, Error = Infallible> + Clone + Send + 'static,
    S::Future: Send + 'static,
{
    type Response = Response;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Response, Infallible>> + Send>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, mut request: Request) -> Self::Future {
        let clone = self.inner.clone();
        let mut next = std::mem::replace(&mut self.inner, clone);
        let (handle, realm_id, mode) = (self.handle.clone(), self.realm_id.clone(), self.mode);
        Box::pin(async move {
            let client_ip = request
                .extensions()
                .get::<RequestContext>()
                .and_then(|ctx| ctx.auth_context().client_ip)
                .map(|ip| ip.to_string());
            match authenticate_headers(&handle, &realm_id, request.headers(), client_ip.as_deref())
                .await
            {
                Ok(Some((current, renewed_cookie))) => {
                    if let Some(req_ctx) = request.extensions().get::<RequestContext>() {
                        let _ = req_ctx.set_identity(Arc::clone(&current.identity));
                    }
                    let auth_session = AuthSession {
                        session: current.session.clone(),
                        user_id: current.user.id,
                        realm_id: current.user.realm_id.clone(),
                        from_cookie: current.from_cookie,
                    };
                    request
                        .extensions_mut()
                        .insert(Arc::clone(&current.identity));
                    request.extensions_mut().insert(current);
                    request.extensions_mut().insert(auth_session);
                    let Ok(mut response) = next.call(request).await;
                    if let Some(val) = renewed_cookie.and_then(|c| HeaderValue::from_str(&c).ok()) {
                        response.headers_mut().append(SET_COOKIE, val);
                    }
                    Ok(response)
                }
                Ok(None) if mode == IdentitySessionMode::Required => Ok(identity_error_response(
                    IdentityError::Unauthenticated("authentication required".to_owned()),
                )),
                // 故障不误踢合同（auth_outage）：返回 503 + Retry-After，绝不下发清 Cookie 头。
                Err(err) if err.is_unavailable() => Ok(identity_error_response(err)),
                Err(err) if mode == IdentitySessionMode::Required => {
                    Ok(identity_error_response(err))
                }
                Ok(None) | Err(_) => next.call(request).await,
            }
        })
    }
}

pub(crate) async fn authenticate_headers(
    handle: &IdentityHandle,
    realm_id: &str,
    headers: &HeaderMap,
    client_ip: Option<&str>,
) -> Result<Option<(CurrentIdentity, Option<String>)>, IdentityError> {
    let policy = handle.session_policy_for_realm(realm_id);
    let Some((raw_token, from_cookie)) =
        extract_session_token(headers, realm_id, &policy.web.transport, &policy.web.cookie)?
    else {
        return Ok(None);
    };
    let device_id = headers
        .get(policy.app_device.device_id_header.as_str())
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let pair = handle
        .authenticate_session(&raw_token, Some(realm_id), device_id, client_ip)
        .await?;
    let now = UtcTimestamp::now();
    let elapsed_seen = now
        .as_unix_micros()
        .saturating_sub(pair.session.last_seen_at.as_unix_micros())
        .abs();
    let renewed = if from_cookie
        && pair.session.last_seen_at > pair.session.created_at
        && elapsed_seen <= 2_000_000
    {
        let max_age = (pair.session.expires_at.as_unix_secs() - now.as_unix_secs()).max(1) as u64;
        Some(format_session_cookie(
            &policy.web.cookie,
            realm_id,
            &raw_token,
            max_age,
        ))
    } else {
        None
    };
    let core_identity = build_core_identity(&pair, from_cookie)?;
    Ok(Some((
        CurrentIdentity {
            identity: Arc::new(core_identity),
            user: pair.user,
            session: pair.session,
            impersonator: pair.impersonator,
            from_cookie,
        },
        renewed,
    )))
}

pub(crate) fn build_core_identity(
    pair: &SessionWithUser,
    from_cookie: bool,
) -> Result<Identity, IdentityError> {
    let cfg_err = |err: kxed_core::IdentityError| IdentityError::Configuration(err.to_string());
    let guard = GuardName::new(pair.user.realm_id.as_str())
        .unwrap_or_else(|_| GuardName::new("identity").expect("valid fallback guard"));
    let scheme = if from_cookie {
        Identity::SESSION_SCHEME
    } else {
        "bearer"
    };
    let mut ident = Identity::new(guard, pair.user.id.to_string(), scheme)
        .map_err(cfg_err)?
        .with_auth_session(pair.session.id.to_string())
        .map_err(cfg_err)?
        .with_expires_at(pair.session.expires_at.to_system_time());
    if from_cookie {
        ident = ident.as_cookie_session();
    }
    if let Some(ref tid) = pair.session.tenant_id {
        ident = ident.with_tenant(tid.as_str()).map_err(cfg_err)?;
    }
    let mut meta: Vec<(&'static str, String)> = vec![
        ("realm", pair.user.realm_id.clone()),
        ("public_id", pair.user.public_id.clone()),
        ("kind", pair.user.kind.as_str().to_owned()),
    ];
    if let Some(ref loc) = pair.user.preferred_locale {
        meta.push(("preferred_locale", loc.clone()));
    }
    if let Some(ref tz) = pair.user.timezone {
        meta.push(("timezone", tz.clone()));
    }
    if let Some(ref tid) = pair.session.tenant_id {
        meta.push(("tenant_id", tid.clone()));
    }
    if let Some(imp) = pair.session.impersonator_user_id {
        meta.push(("impersonator_user_id", imp.to_string()));
    }
    ident.with_metadata(meta).map_err(cfg_err)
}

pub(crate) fn extract_session_token(
    headers: &HeaderMap,
    realm_id: &str,
    transport: &SessionTransport,
    cookie_policy: &CookiePolicy,
) -> Result<Option<(String, bool)>, IdentityError> {
    let cookie = || {
        let name = cookie_policy.cookie_name_for_realm(realm_id);
        extract_cookie_value(headers, &name).map(|v| (v, true))
    };
    match transport {
        SessionTransport::Cookie => Ok(cookie()),
        SessionTransport::Bearer => Ok(extract_bearer_strict(headers)?.map(|t| (t, false))),
        SessionTransport::CookieOrBearer => match extract_bearer_strict(headers)? {
            Some(tok) => Ok(Some((tok, false))),
            None => Ok(cookie()),
        },
    }
}
