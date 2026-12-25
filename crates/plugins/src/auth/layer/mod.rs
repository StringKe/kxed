pub(crate) mod anonymous;
pub(crate) mod cookie_fallback;
mod locale_strip;
#[cfg(test)]
mod locale_strip_tests;
pub(crate) mod path_policy;
#[cfg(test)]
mod path_policy_tests;
mod resolve;
#[cfg(test)]
mod tests;

pub use anonymous::{AnonymousPaths, AnonymousRule};
#[cfg(feature = "auth-session")]
pub(crate) use cookie_fallback::SessionCookieClear;
pub(crate) use cookie_fallback::StatelessCookieFallback;
#[cfg(feature = "livecell-fly")]
pub(crate) use cookie_fallback::{
    StatelessCookieOutcome, StatelessCookieVerifier, VerifiedStatelessCookie,
};
#[cfg(feature = "fuzz")]
pub(crate) use resolve::{Rejection, bearer_token};

use crate::auth::jwt::JwtVerifier;
use crate::auth::login_page::is_navigation;
use crate::auth::stateful::token_guard;
use crate::auth::{AuthConfig, AuthError, AuthGuards, AuthMetrics, AuthOutcome, UnavailableCause};
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::Response;
use cookie_fallback::redirect_unauthenticated;
use kxed_core::audit::ActorIdKind;
use kxed_core::plugin::{PluginResult, PublicHttpGraphs};
use kxed_core::{AppErr, Identity, RequestContext, canonical_path};
use kxed_web_site::{SiteAuthPolicy, SitePolicy};
#[cfg(feature = "auth-session")]
use resolve::SessionCredential;
use resolve::{
    Credentials, Rejection as LayerRejection, bearer_token as extract_bearer,
    resolve as resolve_identities,
};
use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tower::{Layer, Service};

pub(crate) struct AuthRuntime {
    max_bearer_bytes: usize,
    jwt: Option<JwtVerifier>,
    pub(super) guards: Arc<AuthGuards>,
    metrics: Arc<AuthMetrics>,
    pub(super) cookie_fallback: Arc<StatelessCookieFallback>,
    pub(super) principal_type: Option<String>,
    #[cfg(feature = "auth-session")]
    pub(super) session_cookie_clear: Option<SessionCookieClear>,
}

impl AuthRuntime {
    pub(crate) fn compile(
        config: &AuthConfig,
        guards: Arc<AuthGuards>,
        metrics: Arc<AuthMetrics>,
        actor_id: ActorIdKind,
        cookie_fallback: Arc<StatelessCookieFallback>,
    ) -> PluginResult<Arc<Self>> {
        Ok(Arc::new(Self {
            max_bearer_bytes: config.max_bearer_bytes,
            jwt: JwtVerifier::compile(config, actor_id)?,
            guards,
            metrics,
            cookie_fallback,
            principal_type: config.principal_type.clone(),
            #[cfg(feature = "auth-session")]
            session_cookie_clear: None,
        }))
    }

    #[cfg(feature = "auth-session")]
    pub(crate) fn with_session_cookie_clear(
        mut self: Arc<Self>,
        clear: Option<SessionCookieClear>,
    ) -> Arc<Self> {
        if let Some(inner) = Arc::get_mut(&mut self) {
            inner.session_cookie_clear = clear;
        }
        self
    }

    pub(super) async fn token_identity(
        &self,
        token: &str,
    ) -> Result<Arc<Identity>, LayerRejection> {
        let Some(guard) = token_guard(token) else {
            return self
                .jwt
                .as_ref()
                .ok_or(LayerRejection::Unauthorized)
                .and_then(|jwt| {
                    jwt.authenticate(token)
                        .map_err(|_| LayerRejection::Unauthorized)
                });
        };
        let sessions = self.guards.get(guard).ok_or(LayerRejection::Unauthorized)?;
        Ok(Arc::new(sessions.authenticate_token(token).await?))
    }

    /// 长连接适配器从子协议或首帧提取的 Bearer 令牌复用同一套 JWT 与有状态令牌校验。
    pub(crate) async fn bearer_identity(&self, token: &str) -> Result<Arc<Identity>, AppErr> {
        match self.token_identity(token).await {
            Ok(identity) => Ok(identity),
            Err(LayerRejection::Unauthorized) => Err(AppErr::unauthorized()),
            Err(LayerRejection::Unavailable) => Err(AppErr::authentication_unavailable()),
            Err(LayerRejection::BadRequest | LayerRejection::Conflict) => Err(AppErr::new(
                StatusCode::BAD_REQUEST,
                "the bearer token is ambiguous or malformed",
            )),
        }
    }
}

pub(crate) fn transform(
    runtime: Arc<AuthRuntime>,
) -> impl FnOnce(PublicHttpGraphs) -> PublicHttpGraphs + Send + 'static {
    move |graphs| graphs.layer_all(AuthLayer(runtime))
}

/// 直接实现 `tower::Service`，避免 `middleware::from_fn` 额外装箱 `Next` 与提取器适配层。
#[derive(Clone)]
struct AuthLayer(Arc<AuthRuntime>);

impl<S> Layer<S> for AuthLayer {
    type Service = Authenticate<S>;

    fn layer(&self, inner: S) -> Self::Service {
        Authenticate {
            inner,
            runtime: Arc::clone(&self.0),
        }
    }
}

#[derive(Clone)]
struct Authenticate<S> {
    inner: S,
    runtime: Arc<AuthRuntime>,
}

impl<S> Service<Request> for Authenticate<S>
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
        let ready = std::mem::replace(&mut self.inner, clone);
        let runtime = Arc::clone(&self.runtime);
        Box::pin(async move {
            Ok(crate::auth::stateful::request_cache::scope(
                crate::auth::engine::closure_cache::scope(authenticate(&runtime, request, ready)),
            )
            .await)
        })
    }
}

async fn authenticate<S>(runtime: &AuthRuntime, request: Request, mut next: S) -> Response
where
    S: Service<Request, Response = Response, Error = Infallible>,
{
    let metrics = &runtime.metrics;
    let context = match request.extensions().get::<RequestContext>() {
        Some(context) => context,
        None => {
            let error = AuthError::unavailable(UnavailableCause::RequestContextMissing);
            return LayerRejection::from(error).record(metrics, None);
        }
    };
    let raw_path = request.uri().path();
    let Some(path) = canonical_path(raw_path) else {
        return LayerRejection::BadRequest.record(metrics, None);
    };
    let path = path.as_ref();
    let primary = runtime.guards.guard_for_canonical(path);
    let guard = Some(primary);
    let site_policy = SitePolicy::from_extensions(request.extensions());
    let site_auth = site_policy
        .map(|policy| policy.auth)
        .unwrap_or(SiteAuthPolicy::Default);
    let request_host = locale_strip::resolve_request_host(&request);
    let allowed_locales = locale_strip::resolve_allowed_locales(site_policy, context);
    let mode = locale_strip::with_request_scope(
        request_host.as_deref(),
        allowed_locales.as_deref(),
        || {
            runtime
                .guards
                .path_mode_for_request(site_auth, request.method(), raw_path, path)
        },
    );
    // 透传路径跳过全部凭据提取与校验，原样保留 Authorization 头且不注入任何 Cookie 身份。
    if mode == path_policy::PathAuthMode::Passthrough {
        metrics.record(guard, AuthOutcome::Anonymous);
        let Ok(response) = next.call(request).await;
        return response;
    }
    let required = mode == path_policy::PathAuthMode::Required;
    #[cfg(feature = "auth-session")]
    let stateless_session = site_policy.is_some_and(|policy| policy.session.is_stateless());
    let credentials = match extract_bearer(&request, runtime.max_bearer_bytes) {
        Ok(token) => Credentials {
            token,
            #[cfg(feature = "auth-session")]
            session: if stateless_session {
                SessionCredential::Stateless
            } else {
                SessionCredential::Enabled(
                    request
                        .extensions()
                        .get::<crate::session::tower_sessions::Session>()
                        .cloned()
                        .map(crate::session::Session::from),
                )
            },
        },
        Err(rejection) => return rejection.record(metrics, guard),
    };
    let bearer = credentials.token.is_some();
    #[cfg(feature = "auth-session")]
    let session = credentials.session.as_session().cloned();
    let resolved = match resolve_identities(
        runtime,
        credentials,
        request.headers(),
        context,
        path,
        required,
    )
    .await
    {
        Ok(outcome) => outcome,
        Err(rejection) => return rejection.record(metrics, guard),
    };
    let (stale_session_binding, mut renewed_sso_cookie) =
        (resolved.stale_session_binding, resolved.renewed_sso_cookie);
    #[cfg(feature = "auth-session")]
    if !stateless_session {
        let guards = &runtime.guards;
        let remembered = crate::auth::login_page::intended::remember_on_login_page(
            guards,
            &request,
            path,
            bearer,
            session.as_ref(),
        );
        if remembered.await.is_err() {
            return LayerRejection::Unavailable.record(metrics, guard);
        }
    }
    let authenticated = context.identity().is_some();
    if required && !authenticated {
        // 携带 Bearer 令牌的请求属于 API 调用，不执行浏览器登录页跳转。
        let login = runtime
            .guards
            .login_page_at(primary, &request)
            .filter(|_| !bearer && is_navigation(&request));
        if let Some(login) = login {
            metrics.record(guard, AuthOutcome::Unauthorized);
            return redirect_unauthenticated(
                runtime,
                login,
                request,
                stale_session_binding,
                #[cfg(feature = "auth-session")]
                session.as_ref(),
            )
            .await;
        }
        return LayerRejection::Unauthorized.record(metrics, guard);
    }
    let outcome = if authenticated {
        AuthOutcome::Authenticated
    } else {
        AuthOutcome::Anonymous
    };
    if authenticated && !bearer && renewed_sso_cookie.is_none() {
        renewed_sso_cookie = runtime
            .cookie_fallback
            .renew_cookie_header(request.headers())
            .await;
    }
    metrics.record(guard, outcome);
    let Ok(mut response) = next.call(request).await;
    if let Some(cookie) = renewed_sso_cookie {
        runtime
            .cookie_fallback
            .attach_renewed_cookie(&mut response, cookie);
    }
    response
}
