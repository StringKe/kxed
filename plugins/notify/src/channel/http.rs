use super::{ChannelDelivery, NotifyChannel};
use kxed_core::plugin::PluginDeclaration;
use kxed_core::AppCtx;
use kxed_plugin_http_client::{AppCtxHttp, HttpClientCapability, HttpClientError};

/// 把通道正文原样 POST 到一个固定 URL 的通用通道，适合 Slack、飞书等 incoming webhook 与应用自己的投递服务。
/// 请求经 `HttpClientPlugin` 发出（期限、地址过滤与 `HttpFake` 照常生效），带 `Idempotency-Key: <outbox_id>`；
/// 上游 5xx、429、408 与网络失败退避重试，其余 4xx 进死信。
#[derive(Clone, Debug)]
pub struct HttpChannel {
    url: String,
}

impl HttpChannel {
    /// URL 写错不在这里报错，投递时得到 `http_client_invalid_request` 并进死信。
    pub fn post_json(url: impl Into<String>) -> Self {
        Self { url: url.into() }
    }
}

impl NotifyChannel for HttpChannel {
    type Error = HttpClientError;

    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require_capability::<HttpClientCapability>();
    }

    /// 2xx 即送达，不看回包内容：超过 `MAX_RESPONSE_BYTES` 的 2xx 回包同样算送达，进死信后重放会换幂等键重复投递。
    /// 没有跟随的 3xx 不算送达，与 4xx 一样进死信。
    async fn deliver(
        &self,
        ctx: &AppCtx,
        delivery: &ChannelDelivery,
    ) -> Result<(), HttpClientError> {
        // 依赖已在 declare 声明，客户端缺失只会出现在绕过 lifecycle 的装配里；target 不写 URL，webhook 令牌常在路径里。
        let client = ctx.http().map_err(|_| HttpClientError::InvalidRequest {
            target: "POST".to_owned(),
            reason: "HttpClientPlugin is not registered".to_owned(),
        })?;
        let sent = client
            .post(&self.url)
            .header("idempotency-key", &delivery.outbox_id.to_string())
            .json(&delivery.body)
            .receive_text()
            .await;
        match sent {
            Ok(_) | Err(HttpClientError::TooLarge { .. }) => Ok(()),
            Err(error) => Err(error),
        }
    }
}
