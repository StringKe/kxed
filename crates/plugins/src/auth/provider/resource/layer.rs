use super::OAuthResourceVerifier;
use super::VerifiedAccessToken;
use crate::auth::provider::{OAuthErrorCode, OAuthProviderError};
use kxed_core::http::Request;
use kxed_core::http::extract::FromRequestParts;
use kxed_core::http::header::AUTHORIZATION;
use kxed_core::http::middleware::{BoxHttpService, Middleware};
use kxed_core::http::request::Parts;
use kxed_core::http::response::Response;

/// HTTP 中间件层：保护下游路由，校验 Bearer 令牌并将 [`VerifiedAccessToken`] 写入请求扩展。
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

impl Middleware for OAuthResourceLayer {
    fn wrap(&self, next: BoxHttpService) -> BoxHttpService {
        let verifier = self.verifier.clone();
        BoxHttpService::from_fn(move |mut req: Request| {
            let verifier = verifier.clone();
            let next = next.clone();
            async move {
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
                    return err.into_bearer_response(verifier.resource_metadata_url());
                };
                match verifier.verify_bearer(&token).await {
                    Ok(verified) => {
                        req.extensions_mut().insert(verified);
                        next.call(req).await
                    }
                    Err(err) => err.into_bearer_response(verifier.resource_metadata_url()),
                }
            }
        })
    }
}

/// 请求提取器：在挂载了 [`OAuthResourceLayer`] 的路由 Handler 中提取已验证的 [`VerifiedAccessToken`]。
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
