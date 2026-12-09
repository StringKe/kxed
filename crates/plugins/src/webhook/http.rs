//! 基于统一出站 HTTP 投递器 `crate::outbox::http` 的 Signed Webhook 传输实现。

use super::types::{
    WebhookDeliveryRequest, WebhookDeliveryResponse, WebhookTransport, WebhookTransportError,
};
use crate::http_client::HttpClient;
use crate::outbox::http::post_webhook_bytes;
use futures_util::future::BoxFuture;

/// 复用 `HttpClientPlugin` 与统一出站 HTTP 投递器的真实传输层（期限、SSRF 地址过滤与 `HttpFake` 自动生效）。
#[derive(Clone, Debug)]
pub struct HttpWebhookTransport {
    client: HttpClient,
}

impl HttpWebhookTransport {
    pub fn new(client: HttpClient) -> Self {
        Self { client }
    }
}

impl WebhookTransport for HttpWebhookTransport {
    fn send(
        &self,
        request: WebhookDeliveryRequest,
    ) -> BoxFuture<'_, Result<WebhookDeliveryResponse, WebhookTransportError>> {
        Box::pin(async move {
            let headers = request.headers.iter().filter_map(|(name, value)| {
                value.to_str().ok().map(|text| (name.as_str(), text))
            });
            match post_webhook_bytes(&self.client, &request.url, headers, request.body).await {
                Ok(status) => Ok(WebhookDeliveryResponse { status }),
                Err(err) if err.retryable => {
                    Err(WebhookTransportError::retryable(err.status, err.message))
                }
                Err(err) => Err(WebhookTransportError::permanent(err.status, err.message)),
            }
        })
    }
}
