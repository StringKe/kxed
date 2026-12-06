//! 基于 `HttpClient` 的出站 Signed Webhook 传输实现（开启 `http-client` feature 可用）。

use super::types::{
    WebhookDeliveryRequest, WebhookDeliveryResponse, WebhookTransport, WebhookTransportError,
};
use crate::http_client::{HttpClient, HttpClientError};
use futures_util::future::BoxFuture;

/// 复用 `HttpClientPlugin` 的真实 HTTP 传输层（期限、SSRF 地址过滤与 `HttpFake` 自动生效）。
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
            let mut req = self.client.post(&request.url);
            for (name, value) in &request.headers {
                if let Ok(text) = value.to_str() {
                    req = req.header(name.as_str(), text);
                }
            }
            match req.body(request.body).receive_text().await {
                Ok(_) | Err(HttpClientError::TooLarge { .. }) => {
                    Ok(WebhookDeliveryResponse { status: 200 })
                }
                Err(HttpClientError::Status { response, .. }) => {
                    let status = response.status().as_u16();
                    let retryable = matches!(status, 408 | 429 | 500..=599);
                    let message = format!("upstream returned HTTP {status}");
                    if retryable {
                        Err(WebhookTransportError::retryable(Some(status), message))
                    } else {
                        Err(WebhookTransportError::permanent(Some(status), message))
                    }
                }
                Err(error @ HttpClientError::InvalidRequest { .. }) => {
                    Err(WebhookTransportError::permanent(None, error.to_string()))
                }
                Err(error) => Err(WebhookTransportError::retryable(None, error.to_string())),
            }
        })
    }
}
