use super::{resolve, WebhookSource, UNTIMED_REPLAY_RETENTION, WEBHOOK_TOLERANCE};
use crate::crypto::signer::unix_now;
use crate::{AppCtx, AppErr, StatusCode};
use axum::extract::{FromRequest, Request};
use bytes::Bytes;
use serde::de::DeserializeOwned;
use std::marker::PhantomData;
use std::time::Duration;

/// 验过签名的原始 body。签名无效、缺头、时间戳超出窗口都返回 403、code `signature_invalid`，
/// 读 body 失败按 axum 的状态码返回、code `invalid_body`；密钥来源见 [`super::Webhook`]。
pub struct VerifiedWebhook<S> {
    body: Bytes,
    replay_key: String,
    timed: bool,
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

    /// 重放去重键 `webhook:<NAME>:<sha256>`，只由签名覆盖的字节算出：`standard_webhooks` 取已签的 `webhook-id`，重投也不变；
    /// `kxed` 与 `stripe` 取时间戳加 body，重投时随新时间戳变化，业务仍按事件 id 幂等；`github` 取 body，重投与重放相同。
    pub fn replay_key(&self) -> &str {
        &self.replay_key
    }

    /// 去重键要保留的时长：带时间戳的格式是 2 × [`WEBHOOK_TOLERANCE`]，之后同一份投递已被时间窗拒绝；
    /// `github` 格式没有时间窗，取 [`UNTIMED_REPLAY_RETENTION`]，更早的重放挡不住。
    pub fn replay_window(&self) -> Duration {
        if self.timed {
            WEBHOOK_TOLERANCE * 2
        } else {
            UNTIMED_REPLAY_RETENTION
        }
    }
}

impl<S> std::fmt::Debug for VerifiedWebhook<S> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("VerifiedWebhook")
            .field("source", &std::any::type_name::<S>())
            .field("body_bytes", &self.body.len())
            .field("replay_key", &self.replay_key)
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
        let delivery = webhook.delivery_at(&headers, &body, unix_now())?;
        Ok(Self {
            body,
            replay_key: format!("webhook:{}:{}", S::NAME, delivery.digest),
            timed: delivery.issued.is_some(),
            source: PhantomData,
        })
    }
}
