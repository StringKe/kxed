use crate::jwt::JwtVerifier;
use crate::stateful::token_guard;
use crate::{AuthConfig, AuthError, AuthGuards, AuthMetrics, AuthOutcome, UnavailableCause};
use axum::extract::{Request, State};
use axum::http::header::AUTHORIZATION;
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use kxed_core::audit::ActorIdKind;
use kxed_core::plugin::{PluginResult, PublicHttpGraphs};
use kxed_core::{canonical_path, AppErr, GuardName, Identity, IdentitySet, RequestContext};
use std::sync::Arc;

pub(crate) struct AuthRuntime {
    max_bearer_bytes: usize,
    jwt: Option<JwtVerifier>,
    guards: Arc<AuthGuards>,
    metrics: Arc<AuthMetrics>,
}

impl AuthRuntime {
    pub(crate) fn compile(
        config: &AuthConfig,
        guards: Arc<AuthGuards>,
        metrics: Arc<AuthMetrics>,
        actor_id: ActorIdKind,
    ) -> PluginResult<Arc<Self>> {
        Ok(Arc::new(Self {
            max_bearer_bytes: config.max_bearer_bytes,
            jwt: JwtVerifier::compile(config, actor_id)?,
            guards,
            metrics,
        }))
    }

    async fn token_identity(&self, token: &str) -> Result<Arc<Identity>, Rejection> {
        let Some(guard) = token_guard(token) else {
            return self
                .jwt
                .as_ref()
                .ok_or(Rejection::Unauthorized)
                .and_then(|jwt| jwt.authenticate(token).map_err(|_| Rejection::Unauthorized));
        };
        let sessions = self.guards.get(guard).ok_or(Rejection::Unauthorized)?;
        Ok(Arc::new(sessions.authenticate_token(token).await?))
    }
}

pub(crate) fn transform(
    runtime: Arc<AuthRuntime>,
) -> impl FnOnce(PublicHttpGraphs) -> PublicHttpGraphs + Send + 'static {
    move |graphs| graphs.layer_all(axum::middleware::from_fn_with_state(runtime, authenticate))
}

async fn authenticate(
    State(runtime): State<Arc<AuthRuntime>>,
    request: Request,
    next: Next,
) -> Response {
    let metrics = &runtime.metrics;
    let context = match request.extensions().get::<RequestContext>() {
        Some(context) => context,
        None => {
            let error = AuthError::unavailable(UnavailableCause::RequestContextMissing);
            return Rejection::from(error).record(metrics, None);
        }
    };
    let Some(path) = canonical_path(request.uri().path()) else {
        return Rejection::BadRequest.record(metrics, None);
    };
    let path = path.as_ref();
    let guard = Some(runtime.guards.guard_for_canonical(path));
    let credentials = match bearer_token(&request, runtime.max_bearer_bytes) {
        Ok(token) => Credentials {
            token,
            #[cfg(feature = "session")]
            session: request.extensions().get::<kxed_plugin_session::Session>(),
        },
        Err(rejection) => return rejection.record(metrics, guard),
    };
    let required = runtime.guards.requires_identity_canonical(path);
    if let Err(rejection) = resolve(&runtime, credentials, context, path, required).await {
        return rejection.record(metrics, guard);
    }
    let authenticated = context.identity().is_some();
    if required && !authenticated {
        return Rejection::Unauthorized.record(metrics, guard);
    }
    let outcome = if authenticated {
        AuthOutcome::Authenticated
    } else {
        AuthOutcome::Anonymous
    };
    metrics.record(guard, outcome);
    next.run(request).await
}

struct Credentials<'a> {
    token: Option<&'a str>,
    #[cfg(feature = "session")]
    session: Option<&'a kxed_plugin_session::Session>,
}

/// 同一 guard 只能由一种凭据认证：cookie 与 bearer 指向同一 guard，或上游已写入身份时返回 400。
async fn resolve(
    runtime: &AuthRuntime,
    credentials: Credentials<'_>,
    context: &RequestContext,
    path: &str,
    #[cfg_attr(not(feature = "session"), allow(unused_variables))] required: bool,
) -> Result<(), Rejection> {
    let mut identities = IdentitySet::new(Some(runtime.guards.guard_for_canonical(path).clone()));
    #[cfg(feature = "session")]
    {
        let mut cookie_guards = runtime
            .guards
            .iter()
            .filter(|sessions| sessions.supports_sessions());
        if let Some(first) = cookie_guards.next() {
            let session = credentials
                .session
                .ok_or_else(|| AuthError::unavailable(UnavailableCause::SessionLayerMissing))?;
            let rest: Vec<_> = cookie_guards.collect();
            // 绝大多数应用只有一个 cookie guard：直接等待它，不为单个 future 分配 join_all 的槽位。
            if rest.is_empty() {
                let result = first.authenticate_session(session).await;
                admit_session(&mut identities, first, result, required)?;
            } else {
                let guards: Vec<_> = std::iter::once(first).chain(rest).collect();
                let results = futures_util::future::join_all(
                    guards
                        .iter()
                        .map(|sessions| sessions.authenticate_session(session)),
                )
                .await;
                for (sessions, result) in guards.into_iter().zip(results) {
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
    if context.has_identity() {
        // 只有不可用标记时保留上游写入的身份。
        return if identities.is_empty() {
            Ok(())
        } else {
            Err(Rejection::Conflict)
        };
    }
    context
        .set_identities(identities)
        .map_err(|_| Rejection::Conflict)
}

#[cfg(feature = "session")]
fn admit_session(
    identities: &mut IdentitySet,
    sessions: &crate::AuthSessions,
    result: Result<Option<Identity>, AuthError>,
    required: bool,
) -> Result<(), Rejection> {
    match result {
        Ok(Some(identity)) => identities
            .insert(Arc::new(identity))
            .map_err(|_| Rejection::Conflict),
        Ok(None) => Ok(()),
        // 匿名路径不依赖 cookie 身份：存储故障只让该身份缺席并记下标记，读身份的一方据此回 503 而不是 401。
        Err(AuthError::Unavailable | AuthError::Capacity) if !required => {
            identities.mark_unavailable(sessions.guard().clone());
            Ok(())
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
    // 反向代理的 Basic 等其他 scheme 不是本层凭据，按无凭据交给路径策略。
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
    fn record(self, metrics: &AuthMetrics, guard: Option<&GuardName>) -> Response {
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
                .with_code("ambiguous_request_path"),
            Self::Unauthorized => AppErr::unauthorized(),
            Self::Conflict => AppErr::new(StatusCode::BAD_REQUEST, "conflicting credentials")
                .with_code("conflicting_credentials"),
            Self::Unavailable => AppErr::authentication_unavailable(),
        }
        .into_response()
    }
}
