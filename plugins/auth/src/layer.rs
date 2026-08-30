use crate::jwt::JwtVerifier;
use crate::{AuthConfig, AuthPolicy};
use axum::extract::{Request, State};
use axum::http::header::{AUTHORIZATION, WWW_AUTHENTICATE};
use axum::http::{HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use kxed_core::plugin::{PluginResult, PublicHttpGraphs};
use kxed_core::RequestContext;
use std::sync::Arc;

pub(crate) struct AuthRuntime {
    policy: PathPolicy,
    max_bearer_bytes: usize,
    jwt: Option<JwtVerifier>,
}

struct PathPolicy {
    default: AuthPolicy,
    rules: Arc<[PathRule]>,
}

struct PathRule {
    prefix: Arc<str>,
    policy: AuthPolicy,
}

impl AuthRuntime {
    pub(crate) fn compile(config: &AuthConfig) -> PluginResult<Arc<Self>> {
        Ok(Arc::new(Self {
            policy: PathPolicy::compile(config),
            max_bearer_bytes: config.max_bearer_bytes,
            jwt: JwtVerifier::compile(&config.jwt)?,
        }))
    }
}

impl PathPolicy {
    fn compile(config: &AuthConfig) -> Self {
        let mut rules = config
            .anonymous_paths
            .iter()
            .map(|prefix| PathRule {
                prefix: Arc::from(prefix.as_str()),
                policy: AuthPolicy::Anonymous,
            })
            .chain(config.required_paths.iter().map(|prefix| PathRule {
                prefix: Arc::from(prefix.as_str()),
                policy: AuthPolicy::Required,
            }))
            .collect::<Vec<_>>();
        rules.sort_by_key(|rule| std::cmp::Reverse(rule.prefix.len()));
        Self {
            default: config.default_policy,
            rules: rules.into(),
        }
    }

    fn requires_identity(&self, path: &str) -> bool {
        self.rules
            .iter()
            .find(|rule| path_matches(path, &rule.prefix))
            .map_or(self.default == AuthPolicy::Required, |rule| {
                rule.policy == AuthPolicy::Required
            })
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
    let context = match request.extensions().get::<RequestContext>() {
        Some(context) => context,
        None => return Rejection::Unavailable.into_response(),
    };
    let token = match bearer_token(&request, runtime.max_bearer_bytes) {
        Ok(token) => token,
        Err(rejection) => return rejection.into_response(),
    };
    let mut has_identity = context.has_identity();
    if has_identity && token.is_some() {
        return Rejection::Conflict.into_response();
    }
    if let Some(token) = token {
        let identity = match runtime
            .jwt
            .as_ref()
            .ok_or(Rejection::Unauthorized)
            .and_then(|jwt| jwt.authenticate(token).map_err(|_| Rejection::Unauthorized))
        {
            Ok(identity) => identity,
            Err(rejection) => return rejection.into_response(),
        };
        if context.set_identity(identity).is_err() {
            return Rejection::Conflict.into_response();
        }
        has_identity = true;
    }
    if runtime.policy.requires_identity(request.uri().path()) && !has_identity {
        return Rejection::Unauthorized.into_response();
    }
    next.run(request).await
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
