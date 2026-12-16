//! relay 把 outbox 行交给通道投递。通道名写在行里，结局分四类，由 relay 统一结算。

mod custom;
#[cfg(any(
    feature = "notify-http",
    all(feature = "notify", feature = "http-client")
))]
mod http;
mod push;
mod registry;

pub use custom::{ChannelDelivery, ChannelOutcome, NotifyChannel};
#[cfg(any(
    feature = "notify-http",
    all(feature = "notify", feature = "http-client")
))]
pub use http::HttpChannel;
pub(crate) use registry::ChannelRegistry;

use crate::notify::store::outbox::Delivery;
use kxed_core::plugin::AppState;
use kxed_core::push_spi::InstalledUserPush;
use std::time::{Duration, Instant};

pub(crate) const PUSH: &str = "push";
pub(crate) const DATABASE: &str = "database";

/// 一次通道投递的结局。
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// 这一行投递已结算；标签用于指标：`delivered`、`offline`、`unconfirmed` 或 `dropped`。
    Done(&'static str),
    /// 这一行的失败，计入尝试次数，按默认退避重试，次数用尽进死信。
    Retry(String),
    /// 这一行被上游要求等待指定时长后重试，计入尝试次数，次数用尽进死信。
    RetryAfter(Duration, String),
    /// 投递面整体不可用，与这一行无关：退避后重试，不计尝试次数。
    Unavailable(String),
    /// 结局不确定（请求已发出但未确认结果），严禁自动重试，直接进死信等待人工核对。
    Uncertain(String),
    /// 重试不会成功，直接进死信。
    Dead(String),
}

pub(crate) async fn deliver(
    push: &InstalledUserPush,
    channels: &ChannelRegistry,
    state: &AppState,
    row: &Delivery,
    deadline: Instant,
) -> Outcome {
    if row.channel == PUSH {
        // 通道在截止前没有回话时帧可能已经发出，与 `Unconfirmed` 同样处理。
        let delivering = push::deliver(push, state, row);
        return tokio::time::timeout_at(deadline.into(), delivering)
            .await
            .unwrap_or(Outcome::Done("unconfirmed"));
    }
    match channels.get(&row.channel) {
        Some(channel) => custom::deliver(channel, state, row, deadline).await,
        // 本进程未登记该通道名时留给已登记它的进程消费，不推进死信。
        None => Outcome::Unavailable(format!(
            "channel {:?} is unknown to this process",
            row.channel
        )),
    }
}
