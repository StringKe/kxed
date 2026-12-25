use super::AppCtxCrypto;
use crate::http::middleware::{BoxHttpService, HttpService, Middleware};
use crate::http::response::IntoResponse;
use crate::http::{OriginalUri, Request, Response, Uri};
use crate::{AppCtx, AppErr};

/// 只放行带有效签名的请求，签名由 [`super::Signer::sign_url`] 签发：无效或过期返回 403、code `signature_invalid`，`app.key` 未配置返回 500、code `app_key_missing`。挂在嵌套路由上时按原始 URI 校验，与签发时的地址一致。
pub fn require_signature() -> RequireSignatureLayer {
    RequireSignatureLayer
}

#[derive(Clone, Copy, Debug, Default)]
pub struct RequireSignatureLayer;

impl Middleware for RequireSignatureLayer {
    fn wrap(&self, next: BoxHttpService) -> BoxHttpService {
        BoxHttpService::new(RequireSignature { inner: next })
    }
}

#[derive(Clone, Debug)]
pub struct RequireSignature<S = BoxHttpService> {
    inner: S,
}

impl<S: HttpService> HttpService for RequireSignature<S> {
    async fn call(&self, request: Request) -> Response {
        match verify(&request) {
            Ok(()) => self.inner.call(request).await,
            Err(rejection) => rejection.into_response(),
        }
    }
}

fn verify(request: &Request) -> Result<(), AppErr> {
    let signer = AppCtx::from_extensions(request.extensions())?.signer()?;
    let uri: &Uri = request
        .extensions()
        .get::<OriginalUri>()
        .map_or(request.uri(), |original| &original.0);
    signer.verify_url(uri.path(), uri.query())?;
    Ok(())
}
