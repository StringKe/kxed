//! 敏感操作前要求最近确认过密码，对应 Laravel 的 `password.confirm`。确认结果是 `app.key` 签名的 token，
//! 绑定 guard、subject 与认证记录，客户端放进 [`RECENT_AUTH_HEADER`]；不写认证存储，各进程配同一把 `app.key` 即可。

use axum::extract::Request;
use axum::response::{IntoResponse, Response};
use kxed_core::crypto::{AppCtxCrypto, Signer};
use kxed_core::{AppCtx, AppErr, Identity, StatusCode};
use serde::{Deserialize, Serialize};
use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::{Duration, UNIX_EPOCH};
use tower::{Layer, Service};

/// 客户端带确认 token 的请求头。
pub const RECENT_AUTH_HEADER: &str = "x-password-confirmation";

/// 确认 token 自身的有效期，与 Laravel `auth.password_timeout` 的缺省值相同；`max_age` 更短时以 `max_age` 为准。
pub const RECENT_AUTH_TTL: Duration = Duration::from_secs(3 * 60 * 60);

const PURPOSE: &str = "auth password confirmation";

#[derive(Serialize, Deserialize)]
struct Confirmation {
    guard: String,
    subject: String,
    session: Option<String>,
    confirmed_at: u64,
}

/// `ctx.recent_auth()?` 返回的确认入口。
#[derive(Clone, Debug)]
pub struct RecentAuth {
    signer: Signer,
}

impl RecentAuth {
    pub fn new(signer: Signer) -> Self {
        Self { signer }
    }

    /// handler 重新验过当前账户的密码后调用，返回交给客户端的确认 token。
    pub fn confirm(&self, identity: &Identity) -> Result<String, AppErr> {
        let confirmation = Confirmation {
            guard: identity.guard().as_str().to_owned(),
            subject: identity.subject().to_owned(),
            session: identity.auth_session().map(str::to_owned),
            confirmed_at: unix_seconds(),
        };
        Ok(self
            .signer
            .sign_token(PURPOSE, &confirmation, RECENT_AUTH_TTL)?)
    }

    /// token 属于这个身份（同一 guard、subject 与认证记录）且确认时刻距今不到 `max_age` 才放行；
    /// 缺失、被改、过期或属于别的身份与登录都是 403 `reauthentication_required`，客户端据此弹出密码确认。
    pub fn check(
        &self,
        identity: &Identity,
        token: Option<&str>,
        max_age: Duration,
    ) -> Result<(), AppErr> {
        let confirmation: Confirmation = token
            .and_then(|token| self.signer.verify_token(PURPOSE, token).ok())
            .ok_or_else(reauthentication_required)?;
        let owned = confirmation.guard == identity.guard().as_str()
            && confirmation.subject == identity.subject()
            && confirmation.session.as_deref() == identity.auth_session();
        let fresh = confirmation.confirmed_at.saturating_add(max_age.as_secs()) > unix_seconds();
        if owned && fresh {
            Ok(())
        } else {
            Err(reauthentication_required())
        }
    }
}

/// 路由 layer：放行前要求 primary guard 的身份带着 `max_age` 内的确认 token。没有身份 401，认证存储不可用 503，
/// 确认不成立 403 `reauthentication_required`，`app.key` 未配置 500 `app_key_missing`。写在要保护的路由或分组上：
/// `router.route("/account/password", put(change).layer(require_recent_auth(Duration::from_secs(900))))`。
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
        // 请求体不是 Sync，上下文与请求头在进入 future 之前取出。
        let ctx = AppCtx::from_extensions(request.extensions());
        let token = request
            .headers()
            .get(RECENT_AUTH_HEADER)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        Box::pin(async move {
            match admit(ctx, token, max_age).await {
                Ok(()) => ready.call(request).await,
                Err(error) => Ok(error.into_response()),
            }
        })
    }
}

async fn admit(
    ctx: Result<AppCtx, AppErr>,
    token: Option<String>,
    max_age: Duration,
) -> Result<(), AppErr> {
    let ctx = ctx?;
    let identity = ctx.require_identity().await?;
    RecentAuth::new(ctx.signer()?).check(&identity, token.as_deref(), max_age)
}

fn reauthentication_required() -> AppErr {
    AppErr::new(StatusCode::FORBIDDEN, "password confirmation is required")
        .with_code("reauthentication_required")
}

fn unix_seconds() -> u64 {
    kxed_core::clock::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}
