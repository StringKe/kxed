use super::Outcome;
use crate::notify::Recipient;
use crate::notify::store::outbox::Delivery;
use kxed_core::plugin::{AppState, PluginDeclaration};
use kxed_core::{AppCtx, CallFailure, FailureClass};
use serde_json::Value;
use std::future::Future;
use std::pin::Pin;
use std::time::{Duration, Instant};

/// 通道单次投递的非失败结局。
/// `Dropped` 正常移除不进死信，`RetryAfter` 按指定时长重试，`Uncertain` 严禁自动重试、直接进死信等待人工对账。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChannelOutcome {
    Delivered,
    Dropped { reason: String },
    RetryAfter { delay: Duration, reason: String },
    Uncertain { reason: String },
}

impl ChannelOutcome {
    pub fn dropped(reason: impl Into<String>) -> Self {
        Self::Dropped {
            reason: reason.into(),
        }
    }

    pub fn retry_after(delay: Duration, reason: impl Into<String>) -> Self {
        Self::RetryAfter {
            delay,
            reason: reason.into(),
        }
    }

    /// 构造不可盲目重试的 `Uncertain` 终态，由 relay 直接转死信等待人工对账。
    pub fn uncertain(reason: impl Into<String>) -> Self {
        Self::Uncertain {
            reason: reason.into(),
        }
    }
}

/// 应用登记的通知通道（短信、Slack、邮件、推送），经 `NotifyPlugin::with_channel(name, channel)` 登记，`Channels::custom(name)` 选用。
/// 与在线推送走同一张 outbox 与 relay：成功或 `Dropped` 删除行；`RetryAfter` 按指定等待重新排队；错误按 [`CallFailure::class`] 结算，`Settled` 直接进死信，其余计一次尝试、按 `notify.*` 退避重试，次数用尽进死信。投递至少一次，实现方用 `outbox_id` 去重。
pub trait NotifyChannel: Send + Sync + 'static {
    type Error: CallFailure + Send + 'static;

    /// 通道依赖其他 plugin 时在这里声明，写法与 `Plugin::declare` 相同；缺少依赖时应用启动失败。
    fn declare(&self, _dependencies: &mut PluginDeclaration) {}

    /// `ctx` 没有请求，截止时刻是本轮投递的截止，`ctx.require_state` 与各 plugin 的访问器照常可用。
    fn deliver(
        &self,
        ctx: &AppCtx,
        delivery: &ChannelDelivery,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// 返回精细投递结局；默认委托给 [`Self::deliver`] 并在成功时返回 [`ChannelOutcome::Delivered`]。
    fn deliver_outcome(
        &self,
        ctx: &AppCtx,
        delivery: &ChannelDelivery,
    ) -> impl Future<Output = Result<ChannelOutcome, Self::Error>> + Send {
        async move {
            self.deliver(ctx, delivery)
                .await
                .map(|()| ChannelOutcome::Delivered)
        }
    }
}

/// 交给 [`NotifyChannel::deliver`] 的一次投递。`outbox_id` 是幂等键：同一行重试与被其他进程接手时不变，死信重放按新行投递，键随之改变。`body` 是 `Notification::to_channel(name)` 的返回值，`attempts` 含本次。
#[derive(Clone, Debug, PartialEq)]
pub struct ChannelDelivery {
    pub outbox_id: u64,
    pub notification_id: String,
    pub name: String,
    pub recipient: Recipient,
    pub body: Value,
    pub attempts: u32,
}

pub(crate) type DeliverFuture<'a> = Pin<Box<dyn Future<Output = Outcome> + Send + 'a>>;

pub(crate) trait ErasedChannel: Send + Sync + 'static {
    fn declare(&self, dependencies: &mut PluginDeclaration);

    fn deliver<'a>(&'a self, ctx: &'a AppCtx, delivery: &'a ChannelDelivery) -> DeliverFuture<'a>;
}

impl<C: NotifyChannel> ErasedChannel for C {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        NotifyChannel::declare(self, dependencies);
    }

    fn deliver<'a>(&'a self, ctx: &'a AppCtx, delivery: &'a ChannelDelivery) -> DeliverFuture<'a> {
        Box::pin(async move {
            match NotifyChannel::deliver_outcome(self, ctx, delivery).await {
                Ok(ChannelOutcome::Delivered) => Outcome::Done("delivered"),
                Ok(ChannelOutcome::Dropped { reason }) => {
                    tracing::debug!(
                        notification_id = %delivery.notification_id,
                        reason = %reason,
                        "notify delivery dropped"
                    );
                    Outcome::Done("dropped")
                }
                Ok(ChannelOutcome::RetryAfter { delay, reason }) => {
                    Outcome::RetryAfter(delay, reason)
                }
                Ok(ChannelOutcome::Uncertain { reason }) => Outcome::Uncertain(reason),
                Err(error) => settle(&error),
            }
        })
    }
}

/// 投递带 `outbox_id` 幂等键，可能已经执行的失败也可以重发。
fn settle(error: &(impl CallFailure + ?Sized)) -> Outcome {
    let reason = format!("{}: {error}", error.code());
    match error.class() {
        FailureClass::Settled => Outcome::Dead(reason),
        FailureClass::NotExecuted | FailureClass::Indeterminate => Outcome::Retry(reason),
    }
}

pub(super) async fn deliver(
    channel: &dyn ErasedChannel,
    state: &AppState,
    row: &Delivery,
    deadline: Instant,
) -> Outcome {
    let Ok(body) = serde_json::from_str::<Value>(&row.body) else {
        return Outcome::Dead(format!("stored {} body is not JSON", row.channel));
    };
    let delivery = ChannelDelivery {
        outbox_id: u64::try_from(row.id).unwrap_or_default(),
        notification_id: row.notification_id.clone(),
        name: row.name.clone(),
        recipient: row.recipient.clone(),
        body,
        attempts: u32::try_from(row.attempts).unwrap_or(u32::MAX),
    };
    let ctx = AppCtx::new(state.clone()).with_deadline(deadline);
    let delivering = channel.deliver(&ctx, &delivery);
    // 截止时还没回话的投递可能已经执行，幂等键让重发安全，所以计一次尝试后重试。
    tokio::time::timeout_at(deadline.into(), delivering)
        .await
        .unwrap_or_else(|_| {
            Outcome::Retry(format!(
                "channel {:?} did not answer before the round deadline",
                row.channel
            ))
        })
}

#[cfg(test)]
mod tests {
    use super::{Outcome, settle};
    use kxed_core::{AppErr, StatusCode};

    #[test]
    fn a_settled_failure_is_dead_and_the_others_retry() {
        let rejected = AppErr::new(StatusCode::UNPROCESSABLE_ENTITY, "bad number")
            .with_code("sms_invalid_number");
        assert_eq!(
            settle(&rejected),
            Outcome::Dead("sms_invalid_number: bad number".to_owned())
        );
        for status in [StatusCode::SERVICE_UNAVAILABLE, StatusCode::BAD_GATEWAY] {
            let failed = AppErr::new(status, "upstream").with_code("sms_upstream");
            assert_eq!(
                settle(&failed),
                Outcome::Retry("sms_upstream: upstream".to_owned()),
                "{status}"
            );
        }
    }
}
