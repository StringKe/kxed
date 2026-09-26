use crate::jwt::JwtVerifier;
use crate::stateful::token_guard;
use crate::{AuthConfig, AuthError, AuthGuards, AuthPolicy};
use axum::extract::{Request, State};
use axum::http::header::{AUTHORIZATION, WWW_AUTHENTICATE};
use axum::http::{HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use kxed_core::audit::ActorIdKind;
use kxed_core::plugin::{PluginResult, PublicHttpGraphs};
use kxed_core::{GuardName, Identity, IdentitySet, RequestContext};
use std::sync::Arc;

pub(crate) struct AuthRuntime {
    policy: PathPolicy,
    max_bearer_bytes: usize,
    jwt: Option<JwtVerifier>,
    guards: Arc<AuthGuards>,
}

struct PathPolicy {
    default: AuthPolicy,
    rules: Arc<[PathRule<AuthPolicy>]>,
    default_guard: GuardName,
    guards: Arc<[PathRule<GuardName>]>,
}

struct PathRule<T> {
    prefix: Arc<str>,
    value: T,
}

impl AuthRuntime {
    pub(crate) fn compile(
        config: &AuthConfig,
        guards: Arc<AuthGuards>,
        actor_id: ActorIdKind,
    ) -> PluginResult<Arc<Self>> {
        Ok(Arc::new(Self {
            policy: PathPolicy::compile(config),
            max_bearer_bytes: config.max_bearer_bytes,
            jwt: JwtVerifier::compile(&config.jwt, config.jwt_guard().clone(), actor_id)?,
            guards,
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

impl PathPolicy {
    fn compile(config: &AuthConfig) -> Self {
        let mut rules = config
            .anonymous_paths
            .iter()
            .map(|prefix| (prefix, AuthPolicy::Anonymous))
            .chain(
                config
                    .required_paths
                    .iter()
                    .map(|prefix| (prefix, AuthPolicy::Required)),
            )
            .map(|(prefix, value)| PathRule {
                prefix: Arc::from(prefix.as_str()),
                value,
            })
            .collect::<Vec<_>>();
        rules.sort_by_key(|rule| std::cmp::Reverse(rule.prefix.len()));
        let mut guards = config
            .guard_paths
            .iter()
            .map(|rule| PathRule {
                prefix: Arc::from(rule.prefix.as_str()),
                value: rule.guard.clone(),
            })
            .collect::<Vec<_>>();
        guards.sort_by_key(|rule| std::cmp::Reverse(rule.prefix.len()));
        Self {
            default: config.default_policy,
            rules: rules.into(),
            default_guard: config.default_guard.clone(),
            guards: guards.into(),
        }
    }

    fn requires_identity(&self, path: &str) -> bool {
        longest(&self.rules, path).unwrap_or(&self.default) == &AuthPolicy::Required
    }

    fn primary_guard(&self, path: &str) -> &GuardName {
        longest(&self.guards, path).unwrap_or(&self.default_guard)
    }
}

fn longest<'a, T>(rules: &'a [PathRule<T>], path: &str) -> Option<&'a T> {
    rules
        .iter()
        .find(|rule| path_matches(path, &rule.prefix))
        .map(|rule| &rule.value)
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
    let context = match request.extensions().get::<RequestContext>() {
        Some(context) => context,
        None => return Rejection::Unavailable.into_response(),
    };
    let path = request.uri().path();
    let credentials = match bearer_token(&request, runtime.max_bearer_bytes) {
        Ok(token) => Credentials {
            token,
            #[cfg(feature = "session")]
            session: request.extensions().get::<kxed_plugin_session::Session>(),
        },
        Err(rejection) => return rejection.into_response(),
    };
    if let Err(rejection) = resolve(&runtime, credentials, context, path).await {
        return rejection.into_response();
    }
    if runtime.policy.requires_identity(path) && context.identity().is_none() {
        return Rejection::Unauthorized.into_response();
    }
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
) -> Result<(), Rejection> {
    let mut identities = IdentitySet::new(Some(runtime.policy.primary_guard(path).clone()));
    #[cfg(feature = "session")]
    for sessions in runtime
        .guards
        .iter()
        .filter(|sessions| sessions.supports_sessions())
    {
        let session = credentials.session.ok_or(Rejection::Unavailable)?;
        if let Some(identity) = sessions.authenticate_session(session).await? {
            identities
                .insert(Arc::new(identity))
                .map_err(|_| Rejection::Conflict)?;
        }
    }
    if let Some(token) = credentials.token {
        let identity = runtime.token_identity(token).await?;
        identities
            .insert(identity)
            .map_err(|_| Rejection::Conflict)?;
    }
    if identities.is_empty() {
        return Ok(());
    }
    if context.has_identity() {
        return Err(Rejection::Conflict);
    }
    context
        .set_identities(identities)
        .map_err(|_| Rejection::Conflict)
}

fn bearer_token(request: &Request, max_bytes: usize) -> Result<Option<&str>, Rejection> {
    let mut values = request.headers().get_all(AUTHORIZATION).iter();
    let Some(value) = values.next() else {
        return Ok(None);
    };
    if values.next().is_some() {
        return Err(Rejection::Conflict);
    }
    let value = value.to_str().map_err(|_| Rejection::Unauthorized)?;
    let (scheme, token) = value.split_once(' ').ok_or(Rejection::Unauthorized)?;
    if !scheme.eq_ignore_ascii_case("Bearer")
        || token.is_empty()
        || token.len() > max_bytes
        || token.bytes().any(|byte| byte.is_ascii_whitespace())
    {
        return Err(Rejection::Unauthorized);
    }
    Ok(Some(token))
}

fn path_matches(path: &str, prefix: &str) -> bool {
    prefix == "/"
        || path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|suffix| suffix.starts_with('/'))
}

enum Rejection {
    Unauthorized,
    Conflict,
    Unavailable,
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
            Self::Unauthorized => {
                let mut response = (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
                response.headers_mut().insert(
                    WWW_AUTHENTICATE,
                    HeaderValue::from_static("Bearer realm=\"kxed\""),
                );
                response
            }
            Self::Conflict => (StatusCode::BAD_REQUEST, "conflicting credentials").into_response(),
            Self::Unavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "authentication unavailable",
            )
                .into_response(),
        }
    }
}
