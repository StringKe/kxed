use super::AuthRuntime;
use super::cookie_fallback::StatelessCookieOutcome;
#[cfg(feature = "auth-session")]
use crate::auth::UnavailableCause;
use crate::auth::{AuthError, AuthMetrics, AuthOutcome};
use kxed_core::http::header::AUTHORIZATION;
use kxed_core::http::response::{IntoResponse, Response};
use kxed_core::http::{HeaderMap, HeaderValue, Request, StatusCode};
use kxed_core::{AppErr, GuardName, IdentitySet, RequestContext};
use std::sync::Arc;

pub(super) struct Credentials<'a> {
    pub(super) token: Option<&'a str>,
    #[cfg(feature = "auth-session")]
    pub(super) session: SessionCredential,
}

#[cfg(feature = "auth-session")]
pub(super) enum SessionCredential {
    /// 站点声明无状态策略，完全跳过 Cookie guard 认证与会话写回。
    Stateless,
    /// 允许读取会话 Cookie；若配置了 Cookie guard 而此处为 `None`，仍报会话层缺失。
    Enabled(Option<crate::session::Session>),
}

#[cfg(feature = "auth-session")]
impl SessionCredential {
    pub(super) fn as_session(&self) -> Option<&crate::session::Session> {
        match self {
            Self::Stateless => None,
            Self::Enabled(session) => session.as_ref(),
        }
    }
}

pub(super) struct ResolveOutcome {
    pub(super) stale_session_binding: bool,
    pub(super) renewed_sso_cookie: Option<HeaderValue>,
}

/// 解析请求携带的全部凭据并写入 `RequestContext`；同一 guard 同时出现多种凭据或与上游身份冲突时返回 400。
pub(super) async fn resolve(
    runtime: &AuthRuntime,
    credentials: Credentials<'_>,
    headers: &HeaderMap,
    context: &RequestContext,
    path: &str,
    #[cfg_attr(not(feature = "auth-session"), allow(unused_variables))] required: bool,
) -> Result<ResolveOutcome, Rejection> {
    let mut identities = IdentitySet::new(Some(runtime.guards.guard_for_canonical(path).clone()));
    #[cfg_attr(not(feature = "auth-session"), allow(unused_mut))]
    let mut stale_session_binding = false;
    #[cfg(feature = "auth-session")]
    if let SessionCredential::Enabled(session) = &credentials.session {
        let mut cookie_guards = runtime
            .guards
            .iter()
            .filter(|sessions| sessions.supports_sessions());
        if let Some(first) = cookie_guards.next() {
            let session = session
                .as_ref()
                .ok_or_else(|| AuthError::unavailable(UnavailableCause::SessionLayerMissing))?;
            let rest: Vec<_> = cookie_guards.collect();
            // 单一 Cookie guard 时直接等待，省去 `join_all` 的堆分配。
            if rest.is_empty() {
                let result = first.authenticate_session_outcome(session).await;
                stale_session_binding |= admit_session(&mut identities, first, result, required)?;
            } else {
                let guards: Vec<_> = std::iter::once(first).chain(rest).collect();
                let results = futures_util::future::join_all(
                    guards
                        .iter()
                        .map(|sessions| sessions.authenticate_session_outcome(session)),
                )
                .await;
                for (sessions, result) in guards.into_iter().zip(results) {
                    stale_session_binding |=
                        admit_session(&mut identities, sessions, result, required)?;
                }
            }
        }
    }
    if let Some(token) = credentials.token {
        let identity = runtime.token_identity(token).await?;
        identities
            .insert(identity)
            .map_err(|_| Rejection::Conflict)?;
    }
    let mut cookie_principal_type: Option<String> = None;
    let mut renewed_sso_cookie = None;
    if identities.is_empty() && !context.has_identity() {
        match runtime.cookie_fallback.verify(headers).await {
            StatelessCookieOutcome::Verified(verified) => {
                cookie_principal_type = verified.principal_type;
                renewed_sso_cookie = verified.renewed_cookie;
                identities
                    .insert(Arc::new(verified.identity))
                    .map_err(|_| Rejection::Conflict)?;
            }
            StatelessCookieOutcome::Unavailable(_) if required => {
                return Err(Rejection::Unavailable);
            }
            StatelessCookieOutcome::Unavailable(guard) => identities.mark_unavailable(guard),
            StatelessCookieOutcome::Absent => {}
        }
    }
    if context.has_identity() {
        return if identities.is_empty() {
            Ok(ResolveOutcome {
                stale_session_binding,
                renewed_sso_cookie,
            })
        } else {
            Err(Rejection::Conflict)
        };
    }
    if let Some(primary) = identities.primary() {
        let principal_type = cookie_principal_type
            .as_deref()
            .or(runtime.principal_type.as_deref())
            .unwrap_or(primary.guard().as_str());
        if let Ok(uid) = kxed_core::auth::PrincipalUid::new(principal_type, primary.subject()) {
            let _ = context.set_principal(uid);
        }
        let auth_ctx = kxed_core::auth::AuthContext::from_identity(primary);
        let _ = context.set_auth_context(auth_ctx);
    }
    context
        .set_identities(identities)
        .map_err(|_| Rejection::Conflict)?;
    Ok(ResolveOutcome {
        stale_session_binding,
        renewed_sso_cookie,
    })
}

#[cfg(feature = "auth-session")]
fn admit_session(
    identities: &mut IdentitySet,
    sessions: &crate::auth::AuthSessions,
    result: Result<(Option<kxed_core::Identity>, bool), AuthError>,
    required: bool,
) -> Result<bool, Rejection> {
    match result {
        Ok((Some(identity), _)) => {
            identities
                .insert(Arc::new(identity))
                .map_err(|_| Rejection::Conflict)?;
            Ok(false)
        }
        Ok((None, stale)) => Ok(stale),
        // 匿名路径不强依赖 Cookie 身份：存储故障时仅标记该 guard 身份不可用，供下游按需返回 503。
        Err(AuthError::Unavailable | AuthError::Capacity) if !required => {
            identities.mark_unavailable(sessions.guard().clone());
            Ok(false)
        }
        Err(error) => Err(error.into()),
    }
}

pub(crate) fn bearer_token(request: &Request, max_bytes: usize) -> Result<Option<&str>, Rejection> {
    let mut values = request.headers().get_all(AUTHORIZATION).iter();
    let Some(value) = values.next() else {
        return Ok(None);
    };
    if values.next().is_some() {
        return Err(Rejection::Conflict);
    }
    // 非 `Bearer` 方案（如网关侧 `Basic`）不属于本层凭据，按无凭据交由路径策略处理。
    let scheme = value
        .as_bytes()
        .split(|byte| *byte == b' ')
        .next()
        .unwrap_or_default();
    if !scheme.eq_ignore_ascii_case(b"Bearer") {
        return Ok(None);
    }
    let value = value.to_str().map_err(|_| Rejection::Unauthorized)?;
    let (_, token) = value.split_once(' ').ok_or(Rejection::Unauthorized)?;
    if token.is_empty()
        || token.len() > max_bytes
        || token.bytes().any(|byte| byte.is_ascii_whitespace())
    {
        return Err(Rejection::Unauthorized);
    }
    Ok(Some(token))
}

pub(crate) enum Rejection {
    BadRequest,
    Unauthorized,
    Conflict,
    Unavailable,
}

impl Rejection {
    pub(super) fn record(self, metrics: &AuthMetrics, guard: Option<&GuardName>) -> Response {
        let outcome = match self {
            Self::BadRequest => AuthOutcome::BadRequest,
            Self::Unauthorized => AuthOutcome::Unauthorized,
            Self::Conflict => AuthOutcome::Conflict,
            Self::Unavailable => AuthOutcome::Unavailable,
        };
        metrics.record(guard, outcome);
        self.into_response()
    }
}

impl From<AuthError> for Rejection {
    fn from(error: AuthError) -> Self {
        match error {
            AuthError::Invalid | AuthError::Unauthorized => Self::Unauthorized,
            AuthError::Capacity | AuthError::Unavailable => Self::Unavailable,
        }
    }
}

impl IntoResponse for Rejection {
    fn into_response(self) -> Response {
        match self {
            Self::BadRequest => AppErr::new(StatusCode::BAD_REQUEST, "ambiguous request path")
                .with_code("invalid_request_path"),
            Self::Unauthorized => AppErr::unauthorized(),
            Self::Conflict => AppErr::new(StatusCode::BAD_REQUEST, "conflicting credentials")
                .with_code("auth_credentials_conflict"),
            Self::Unavailable => AppErr::authentication_unavailable(),
        }
        .into_response()
    }
}
