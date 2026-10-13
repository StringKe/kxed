//! relay 把 outbox 行交给通道投递。通道名写在行里，结局分四类，由 relay 统一结算。

mod push;

use crate::store::outbox::Delivery;
use kxed_core::plugin::AppState;
use kxed_core::push_spi::InstalledUserPush;

pub(crate) const PUSH: &str = "push";

/// 一次通道投递的结局。
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// 这一行不再需要处理；标签用于指标：`delivered`、`offline` 或 `unconfirmed`。
    Done(&'static str),
    /// 这一行的失败，计入尝试次数，退避后重试，次数用尽进死信。
    Retry(String),
    /// 投递面整体不可用，与这一行无关：退避后重试，不计尝试次数。
    Unavailable(String),
    /// 重试不会成功，直接进死信。
    Dead(String),
}

pub(crate) async fn deliver(push: &InstalledUserPush, state: &AppState, row: &Delivery) -> Outcome {
    match row.channel.as_str() {
        PUSH => push::deliver(push, state, row).await,
        // 滚动升级时新版本写入的通道名旧进程不认识：留给认识它的进程，不推进死信。
        other => Outcome::Unavailable(format!("channel {other:?} is unknown to this process")),
    }
}
