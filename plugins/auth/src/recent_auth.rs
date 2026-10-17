//! 敏感操作前要求最近确认过密码，对应 Laravel 的 `password.confirm`。确认结果是 `app.key` 签名的 token，
//! 绑定 guard、subject 与这次登录（认证记录，JWT 是 `jti` 或到期时刻）；不写认证存储，各进程配同一把 `app.key` 即可。

use crate::PasswordVerifier;
use axum::extract::Request;
use axum::response::{IntoResponse, Response};
use kxed_core::crypto::{AppCtxCrypto, Signer};
use kxed_core::{AppCtx, AppErr, Identity, SecretString, StatusCode};
use kxed_plugin_security::{RateLimiter, RateQuota};
use serde::{Deserialize, Serialize};
use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, UNIX_EPOCH};
use tower::{Layer, Service};

/// 客户端带确认 token 的请求头。
pub const RECENT_AUTH_HEADER: &str = "x-password-confirmation";

/// 表单应用把确认 token 存进 session 的键；请求头缺失时 layer 读它。
pub const RECENT_AUTH_SESSION_KEY: &str = "kxed.auth.password_confirmation";

/// 确认 token 自身的有效期，与 Laravel `auth.password_timeout` 的缺省值相同；`max_age` 更短时以 `max_age` 为准。
pub const RECENT_AUTH_LIFETIME: Duration = Duration::from_secs(3 * 60 * 60);

/// 确认密码按账户计数的额度：300 秒内 5 次，确认成功即清零，满额返回 429 `rate_limited`。
pub const PASSWORD_CONFIRMATION_QUOTA: RateQuota =
    RateQuota::per("auth-password-confirmation", 5, Duration::from_secs(300), 5);

const PURPOSE: &str = "auth password confirmation";

#[derive(Serialize, Deserialize)]
struct Confirmation {
    guard: String,
    subject: String,
    credential: Credential,
    confirmed_at: u64,
}

/// 区分同一账户两次登录的凭据：有认证记录时是记录 id；JWT 没有记录，取 `jti`，没有 `jti` 时取到期时刻（整秒）。
#[derive(PartialEq, Serialize, Deserialize)]
enum Credential {
    Session(String),
    Expires(u64),
    Token(String),
}

impl Credential {
    fn of(identity: &Identity) -> Option<Self> {
        if let Some(session) = identity.auth_session() {
            return Some(Self::Session(session.to_owned()));
        }
        if let Some(id) = identity.credential_id() {
            return Some(Self::Token(id.to_owned()));
        }
        let expires = identity.expires_at()?.duration_since(UNIX_EPOCH).ok()?;
        Some(Self::Expires(expires.as_secs()))
    }
}

/// `ctx.recent_auth()?` 返回的确认入口。
#[derive(Clone)]
pub struct RecentAuth {
    signer: Signer,
    limiter: RateLimiter,
    passwords: Arc<PasswordVerifier>,
}

impl RecentAuth {
    pub fn new(signer: Signer, limiter: RateLimiter, passwords: Arc<PasswordVerifier>) -> Self {
        Self {
            signer,
            limiter,
            passwords,
        }
    }

    /// 重新校验当前账户的密码（`stored` 是账户行的哈希），通过后返回交给客户端的确认 token。按 guard 加 subject
    /// 计 [`PASSWORD_CONFIRMATION_QUOTA`]，满额 429 `rate_limited`；密码不符 422 `invalid_password`。身份没有认证记录、
    /// 凭据标识与到期时刻时 500 `auth_password_confirmation_unsupported`，这样的 token 分不出同一账户的另一次登录。
    pub async fn confirm(
        &self,
        identity: &Identity,
        password: SecretString,
        stored: String,
    ) -> Result<String, AppErr> {
        let credential = Credential::of(identity).ok_or_else(unbound)?;
        let limit_key = format!("{}:{}", identity.guard().as_str(), identity.subject());
        self.limiter
            .check(&PASSWORD_CONFIRMATION_QUOTA, &limit_key)
            .await?;
        if !self.passwords.verify(password, stored).await? {
            return Err(
                AppErr::new(StatusCode::UNPROCESSABLE_ENTITY, "password is incorrect")
                    .with_code("invalid_password"),
            );
        }
        if let Err(error) = self
            .limiter
            .clear(&PASSWORD_CONFIRMATION_QUOTA, &limit_key)
            .await
        {
            tracing::warn!(%error, "password confirmation failure count was not cleared");
        }
        let confirmation = Confirmation {
            guard: identity.guard().as_str().to_owned(),
            subject: identity.subject().to_owned(),
            credential,
            confirmed_at: unix_seconds(),
        };
        Ok(self
            .signer
            .sign_token(PURPOSE, &confirmation, RECENT_AUTH_LIFETIME)?)
    }

    /// token 属于这个身份（同一 guard、subject 与这次登录）且确认时刻距今不到 `max_age` 才放行；
    /// 缺失、被改、过期或属于别的身份与登录都是 403 `auth_password_confirmation_required`，客户端据此弹出密码确认。
    pub fn check(
        &self,
        identity: &Identity,
        token: Option<&str>,
        max_age: Duration,
    ) -> Result<(), AppErr> {
        check(&self.signer, identity, token, max_age)
    }
}

fn check(
    signer: &Signer,
    identity: &Identity,
    token: Option<&str>,
    max_age: Duration,
) -> Result<(), AppErr> {
    let confirmation: Confirmation = token
        .and_then(|token| signer.verify_token(PURPOSE, token).ok())
        .ok_or_else(auth_password_confirmation_required)?;
    let owned = confirmation.guard == identity.guard().as_str()
        && confirmation.subject == identity.subject()
        && Credential::of(identity).is_some_and(|credential| credential == confirmation.credential);
    let fresh = confirmation.confirmed_at.saturating_add(max_age.as_secs()) > unix_seconds();
    if owned && fresh {
        Ok(())
    } else {
        Err(auth_password_confirmation_required())
    }
}

/// 路由 layer：放行前要求 primary guard 的身份带着 `max_age` 内的确认 token，先读请求头，没有时读 session 的
/// [`RECENT_AUTH_SESSION_KEY`]。没有身份 401，存储不可用 503，确认不成立 403 `auth_password_confirmation_required`，
/// `app.key` 未配置 500 `app_key_missing`：`put(change).layer(require_recent_auth(Duration::from_secs(900)))`。
#[must_use = "a route layer does nothing until passed to `.layer(..)`"]
pub fn require_recent_auth(max_age: Duration) -> RequireRecentAuth {
    RequireRecentAuth { max_age }
}

/// [`require_recent_auth`] 返回的 layer。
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

/// [`RequireRecentAuth`] 包住的 service：确认成立时调用内层，否则直接回错误响应。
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

#[cfg(feature = "session")]
type SessionHandle = Option<kxed_plugin_session::Session>;
#[cfg(not(feature = "session"))]
type SessionHandle = Option<Infallible>;

#[cfg(feature = "session")]
fn session_of(request: &Request) -> SessionHandle {
    request
        .extensions()
        .get::<kxed_plugin_session::tower_sessions::Session>()
        .cloned()
        .map(kxed_plugin_session::Session::from)
}

#[cfg(not(feature = "session"))]
fn session_of(_request: &Request) -> SessionHandle {
    None
}

#[cfg(feature = "session")]
async fn session_token(session: SessionHandle) -> Result<Option<String>, AppErr> {
    match session {
        Some(session) => Ok(session.get::<String>(RECENT_AUTH_SESSION_KEY).await?),
        None => Ok(None),
    }
}

#[cfg(not(feature = "session"))]
async fn session_token(_session: SessionHandle) -> Result<Option<String>, AppErr> {
    Ok(None)
}

fn auth_password_confirmation_required() -> AppErr {
    AppErr::new(StatusCode::FORBIDDEN, "password confirmation is required")
        .with_code("auth_password_confirmation_required")
}

fn unbound() -> AppErr {
    AppErr::internal("identity has no authentication record, credential id or expiry to bind a password confirmation to")
        .with_code("auth_password_confirmation_unsupported")
}

fn unix_seconds() -> u64 {
    kxed_core::clock::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}
