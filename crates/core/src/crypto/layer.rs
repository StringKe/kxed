use super::AppCtxCrypto;
use crate::{AppCtx, AppErr};
use axum::extract::OriginalUri;
use axum::http::{Request, Uri};
use axum::response::{IntoResponse, Response};
use futures_util::future::{ready, Either, Ready};
use std::task::{Context, Poll};
use tower::{Layer, Service};

/// 只放行带有效签名的请求，签名由 [`super::Signer::sign_url`] 签发：无效或过期返回 403、code `signature_invalid`，
/// `app.key` 未配置返回 500、code `app_key_missing`。挂在嵌套路由上时按原始 URI 校验，与签发时的地址一致。
pub fn require_signature() -> RequireSignatureLayer {
    RequireSignatureLayer
}

#[derive(Clone, Copy, Debug, Default)]
pub struct RequireSignatureLayer;

impl<S> Layer<S> for RequireSignatureLayer {
    type Service = RequireSignature<S>;

    fn layer(&self, inner: S) -> Self::Service {
        RequireSignature { inner }
    }
}

#[derive(Clone, Debug)]
pub struct RequireSignature<S> {
    inner: S,
}

impl<S, B> Service<Request<B>> for RequireSignature<S>
where
    S: Service<Request<B>, Response = Response>,
{
    type Response = Response;
    type Error = S::Error;
    type Future = Either<S::Future, Ready<Result<Response, S::Error>>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, request: Request<B>) -> Self::Future {
        match verify(&request) {
            Ok(()) => Either::Left(self.inner.call(request)),
            Err(rejection) => Either::Right(ready(Ok(rejection.into_response()))),
        }
    }
}

fn verify<B>(request: &Request<B>) -> Result<(), AppErr> {
    let signer = AppCtx::from_extensions(request.extensions())?.signer()?;
    let uri: &Uri = request
        .extensions()
        .get::<OriginalUri>()
        .map_or(request.uri(), |original| &original.0);
    signer.verify_url(uri.path(), uri.query())?;
    Ok(())
}
