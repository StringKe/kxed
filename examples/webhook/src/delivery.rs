//! 出站 webhook：一次投递是一条带死信的 Task，每次 attempt 重新签名再经 `ctx.http()` 发出，失败分类决定重试还是进死信。

use kxed::prelude::*;
use kxed::serde_json::to_vec;
use kxed::task::RetryPolicy;
use std::time::Duration;

/// 对方订阅者的签名来源：`NAME` 选配置 `webhooks.subscriber`，格式缺省 `Kxed`；密钥由双方约定，不从 `app.key` 派生。
pub(crate) struct Subscriber;

impl WebhookSource for Subscriber {
    const NAME: &'static str = "subscriber";
}

/// `webhook_delivery.url`、`webhook_delivery.max_attempts` 与 `webhook_delivery.backoff_ms`（环境变量 `KXED__WEBHOOK_DELIVERY__URL` 等）。
#[derive(Deserialize, ConfigSection)]
#[serde(deny_unknown_fields)]
#[config(namespace = "webhook_delivery", check = check_delivery)]
pub(crate) struct DeliveryConfig {
    #[config(default = "http://127.0.0.1:9000/hooks/orders")]
    pub(crate) url: String,
    #[config(default = 10)]
    pub(crate) max_attempts: u32,
    #[config(default = 500)]
    pub(crate) backoff_ms: u64,
}

fn check_delivery(config: &DeliveryConfig) -> Result<(), String> {
    if !config.url.starts_with("http://") && !config.url.starts_with("https://") {
        return Err("url must start with http:// or https://".into());
    }
    if !(1..=16).contains(&config.max_attempts) {
        return Err("max_attempts must be in 1..=16".into());
    }
    if !(1..=60_000).contains(&config.backoff_ms) {
        return Err("backoff_ms must be in 1..=60000".into());
    }
    Ok(())
}

impl DeliveryConfig {
    /// 与 `retry = "at_least_once"` 同一档（结果未知的失败也重试），次数与间隔取配置。
    pub(crate) fn retry(&self) -> RetryPolicy {
        RetryPolicy::exponential(self.max_attempts, Duration::from_millis(self.backoff_ms))
            .idempotent()
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct DeliverWebhook {
    pub(crate) order: u64,
}

#[derive(Serialize)]
struct Payload<'a> {
    id: &'a str,
    #[serde(rename = "type")]
    kind: &'static str,
    order: u64,
}

/// 4xx 是对方明确拒收，直接进死信；503、408、429 与其余 5xx、超时、连接中断按 `Task` 的退避重试。
#[task(dead_letter, max_input = 256)]
impl NormalTask for DeliverWebhook {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        let delivery = ctx.config::<DeliveryConfig>()?;
        // 事件 id 取投递键：提交时带了 `.key(..)`，重试与重放都不变，对方据此去重。
        let key = ctx.delivery_key();
        let payload = Payload {
            id: key.as_str(),
            kind: "order.shipped",
            order: self.order,
        };
        let body = to_vec(&payload).map_err(AppErr::internal)?;
        // 签名带时间戳，对方只收 5 分钟内的；每次 attempt 重签，退避再久也不会过期。
        let signed = ctx.webhook::<Subscriber>()?.sign(&body);
        let mut request = ctx
            .http()?
            .post(&delivery.url)
            .header("content-type", "application/json")
            .timeout(Duration::from_secs(5));
        for (name, value) in &signed {
            let value = value.to_str().map_err(AppErr::internal)?;
            request = request.header(name.as_str(), value);
        }
        request.body(body).receive_text().await?;
        Ok(())
    }
}
