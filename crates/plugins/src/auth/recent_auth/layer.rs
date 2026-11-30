//! 近期重认证路由守卫层：从请求头或 session 读取确认令牌并核对当前登录凭据与时效。

use super::{check, RECENT_AUTH_HEADER};
use axum::extract::Request;
use axum::response::{IntoResponse, Response};
use kxed_core::crypto::AppCtxCrypto;
use kxed_core::{AppCtx, AppErr};
use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;
use tower::{Layer, Service};

/// 构造要求近期重认证的路由守卫层：依次读取 [`RECENT_AUTH_HEADER`] 请求头与会话 [`RECENT_AUTH_SESSION_KEY`](super::RECENT_AUTH_SESSION_KEY)，校验主守卫身份在 `max_age` 内已完成近期重认证；未登录返回 401，未确认返回 403 `auth_password_confirmation_required`。
#[must_use = "a route layer does nothing until passed to `.layer(..)`"]
pub fn require_recent_auth(max_age: Duration) -> RequireRecentAuth {
    RequireRecentAuth { max_age }
}

/// [`require_recent_auth`] 返回的 Tower `Layer` 类型。
#[must_use = "a route layer does nothing until passed to `.layer(..)`"]
#[derive(Clone, Copy, Debug)]
pub struct RequireRecentAuth {
    max_age: Duration,
}

impl<S> Layer<S> for RequireRecentAuth {
    type Service = RequireRecentAuthService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        RequireRecentAuthService {
            inner,
            max_age: self.max_age,
        }
    }
}

/// [`RequireRecentAuth`] 包装的 HTTP `Service` 实现。
#[derive(Clone, Debug)]
pub struct RequireRecentAuthService<S> {
    inner: S,
    max_age: Duration,
}

impl<S> Service<Request> for RequireRecentAuthService<S>
where
    S: Service<Request, Response = Response, Error = Infallible> + Clone + Send + 'static,
    S::Future: Send + 'static,
{
    type Response = Response;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Response, Infallible>> + Send>>;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        self.inner.poll_ready(context)
    }

    fn call(&mut self, request: Request) -> Self::Future {
        let clone = self.inner.clone();
        let mut ready = std::mem::replace(&mut self.inner, clone);
        let max_age = self.max_age;
        // 请求体不是 Sync，上下文、请求头与 session 句柄在进入 future 之前取出。
        let ctx = AppCtx::from_extensions(request.extensions());
        let header = request
            .headers()
            .get(RECENT_AUTH_HEADER)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let session = session_of(&request);
        Box::pin(async move {
            match admit(ctx, header, session, max_age).await {
                Ok(()) => ready.call(request).await,
                Err(error) => Ok(error.into_response()),
            }
        })
    }
}

async fn admit(
    ctx: Result<AppCtx, AppErr>,
    header: Option<String>,
    session: SessionHandle,
    max_age: Duration,
) -> Result<(), AppErr> {
    let ctx = ctx?;
    let identity = ctx.require_identity().await?;
    let token = match header {
        Some(token) => Some(token),
        None => session_token(session).await?,
    };
    check(&ctx.signer()?, &identity, token.as_deref(), max_age)
}

#[cfg(feature = "auth-session")]
type SessionHandle = Option<crate::session::Session>;
#[cfg(not(feature = "auth-session"))]
type SessionHandle = Option<Infallible>;

#[cfg(feature = "auth-session")]
fn session_of(request: &Request) -> SessionHandle {
    request
        .extensions()
        .get::<crate::session::tower_sessions::Session>()
        .cloned()
        .map(crate::session::Session::from)
}

#[cfg(not(feature = "auth-session"))]
fn session_of(_request: &Request) -> SessionHandle {
    None
}

#[cfg(feature = "auth-session")]
async fn session_token(session: SessionHandle) -> Result<Option<String>, AppErr> {
    match session {
        Some(session) => Ok(session
            .get::<String>(super::RECENT_AUTH_SESSION_KEY)
            .await?),
        None => Ok(None),
    }
}

#[cfg(not(feature = "auth-session"))]
async fn session_token(_session: SessionHandle) -> Result<Option<String>, AppErr> {
    Ok(None)
}
