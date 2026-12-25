//! 基于统一出站 HTTP 投递器 `crate::outbox::http` 的 Signed Webhook 传输实现。

use super::types::{
    WebhookDeliveryRequest, WebhookDeliveryResponse, WebhookTransport, WebhookTransportError,
};
use crate::http_client::HttpClient;
use crate::outbox::http::post_webhook_bytes;
use futures_util::future::BoxFuture;

/// 复用 `HttpClientPlugin` 与统一出站 HTTP 投递器的真实传输层（默认启用 `only_public_targets()` 防 SSRF，期限与 `HttpFake` 自动生效）。
#[derive(Clone, Debug)]
pub struct HttpWebhookTransport {
    client: HttpClient,
}

impl HttpWebhookTransport {
    /// 构造默认启用公网目标 SSRF 过滤（`only_public_targets()`）的 Webhook 传输器。
    pub fn new(client: HttpClient) -> Self {
        Self {
            client: client.only_public_targets(),
        }
    }

    /// 显式关闭额外 `only_public_targets()` 封装，仅限受控内网回调或本地单元测试 mock server 使用。
    pub fn new_unrestricted(client: HttpClient) -> Self {
        Self { client }
    }
}

impl WebhookTransport for HttpWebhookTransport {
    fn send(
        &self,
        request: WebhookDeliveryRequest,
    ) -> BoxFuture<'_, Result<WebhookDeliveryResponse, WebhookTransportError>> {
        Box::pin(async move {
            let headers = request
                .headers
                .iter()
                .filter_map(|(name, value)| value.to_str().ok().map(|text| (name.as_str(), text)));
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

#[cfg(test)]
mod tests {
    use super::HttpWebhookTransport;
    use crate::http_client::{HttpClient, HttpClientPlugin};
    use crate::webhook::{WebhookDeliveryRequest, WebhookTransport};
    use kxed_core::http::HeaderMap;
    use kxed_core::testing::PluginHarness;

    #[tokio::test]
    async fn default_webhook_transport_blocks_private_targets_as_permanent_error() {
        let mut harness = PluginHarness::new()
            .plugin(HttpClientPlugin::new())
            .boot()
            .await
            .expect("boot http client");
        let client = (*harness.require_state::<HttpClient>().expect("http client")).clone();

        let transport = HttpWebhookTransport::new(client);
        for url in [
            "http://127.0.0.1:9/webhook",
            "http://169.254.169.254/latest/meta-data/",
        ] {
            let err = transport
                .send(WebhookDeliveryRequest {
                    id: "evt-ssrf-test".to_owned(),
                    url: url.to_owned(),
                    event_type: "order.created".to_owned(),
                    headers: HeaderMap::new(),
                    body: b"{}".to_vec(),
                })
                .await
                .expect_err("private target must be blocked");
            assert!(!err.retryable, "SSRF denial must be permanent: {err:?}");
            assert_eq!(err.status, None);
        }

        harness.shutdown().await.expect("shutdown");
    }
}
