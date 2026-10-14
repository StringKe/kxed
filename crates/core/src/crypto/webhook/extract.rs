use super::{resolve, WebhookSource};
use crate::{AppCtx, AppErr, StatusCode};
use axum::extract::{FromRequest, Request};
use bytes::Bytes;
use serde::de::DeserializeOwned;
use std::marker::PhantomData;

/// 验过签名的原始 body。签名无效、缺头、时间戳超出窗口都返回 403、code `invalid_signature`，
/// 读 body 失败按 axum 的状态码返回、code `invalid_body`；密钥来源见 [`super::Webhook`]。
pub struct VerifiedWebhook<S> {
    body: Bytes,
    source: PhantomData<fn() -> S>,
}

impl<S> VerifiedWebhook<S> {
    pub fn body(&self) -> &Bytes {
        &self.body
    }

    pub fn into_body(self) -> Bytes {
        self.body
    }

    /// 按 JSON 解码 body；不符时 400 `invalid_json`，与 `Json` extractor 同一个 code。
    pub fn json<T: DeserializeOwned>(&self) -> Result<T, AppErr> {
        serde_json::from_slice(&self.body).map_err(|error| {
            AppErr::new(StatusCode::BAD_REQUEST, error.to_string()).with_code("invalid_json")
        })
    }
}

impl<S> std::fmt::Debug for VerifiedWebhook<S> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("VerifiedWebhook")
            .field("source", &std::any::type_name::<S>())
            .field("body_bytes", &self.body.len())
            .finish()
    }
}

impl<S, St> FromRequest<St> for VerifiedWebhook<S>
where
    S: WebhookSource,
    St: Send + Sync,
{
    type Rejection = AppErr;

    async fn from_request(request: Request, state: &St) -> Result<Self, AppErr> {
        let webhook = resolve::<S>(&AppCtx::from_extensions(request.extensions())?)?;
        let headers = request.headers().clone();
        let body = Bytes::from_request(request, state)
            .await
            .map_err(|rejection| {
                AppErr::new(rejection.status(), rejection.body_text()).with_code("invalid_body")
            })?;
        webhook.verify(&headers, &body)?;
        Ok(Self {
            body,
            source: PhantomData,
        })
    }
}
