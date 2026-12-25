use super::OAuthResourceVerifier;
use super::VerifiedAccessToken;
use crate::auth::provider::{OAuthErrorCode, OAuthProviderError};
use axum::extract::FromRequestParts;
use axum::http::Request;
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;
use axum::response::Response;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use tower::{Layer, Service};

/// Axum / Tower 中间件层：保护下游路由，校验 Bearer 令牌并将 [`VerifiedAccessToken`] 写入请求扩展。
#[derive(Clone, Debug)]
pub struct OAuthResourceLayer {
    verifier: OAuthResourceVerifier,
}

impl OAuthResourceLayer {
    /// 使用给定验证器构造中间件层。
    pub fn new(verifier: OAuthResourceVerifier) -> Self {
        Self { verifier }
    }
}

impl<S> Layer<S> for OAuthResourceLayer {
    type Service = OAuthResourceMiddleware<S>;

    fn layer(&self, inner: S) -> Self::Service {
        OAuthResourceMiddleware {
            inner,
            verifier: self.verifier.clone(),
        }
    }
}

/// [`OAuthResourceLayer`] 生成的 Tower Service。
#[derive(Clone)]
pub struct OAuthResourceMiddleware<S> {
    inner: S,
    verifier: OAuthResourceVerifier,
}

impl<S, B> Service<Request<B>> for OAuthResourceMiddleware<S>
where
    S: Service<Request<B>, Response = Response> + Clone + Send + 'static,
    S::Future: Send + 'static,
    B: Send + 'static,
{
    type Response = Response;
    type Error = S::Error;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, mut req: Request<B>) -> Self::Future {
        let verifier = self.verifier.clone();
        let mut inner = self.inner.clone();
        Box::pin(async move {
            let bearer = req
                .headers()
                .get(AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                .and_then(|raw| raw.strip_prefix("Bearer "))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let Some(token) = bearer else {
                let err = OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidToken,
                    "missing Bearer access token",
                );
                return Ok(err.into_bearer_response(verifier.resource_metadata_url()));
            };
            match verifier.verify_bearer(&token).await {
                Ok(verified) => {
                    req.extensions_mut().insert(verified);
                    inner.call(req).await
                }
                Err(err) => Ok(err.into_bearer_response(verifier.resource_metadata_url())),
            }
        })
    }
}

/// Axum Extractor：在挂载了 [`OAuthResourceLayer`] 的路由 Handler 中提取已验证的 [`VerifiedAccessToken`]。
#[derive(Clone, Debug)]
pub struct OAuthBearer(pub VerifiedAccessToken);

impl<S> FromRequestParts<S> for OAuthBearer
where
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<VerifiedAccessToken>()
            .cloned()
            .map(Self)
            .ok_or_else(|| {
                OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidToken,
                    "missing verified OAuth bearer token",
                )
                .into_bearer_response(None)
            })
    }
}
