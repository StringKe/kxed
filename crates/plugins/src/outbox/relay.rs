//! 统一 Outbox 后台 Relay 驱动循环：`Notify` 即时唤醒 + `poll_interval` 兜底 + 停机交还租约。

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;

/// 运行一轮 Outbox Relay 的统一后台循环。
///
/// - 每轮执行 `on_tick`；
/// - 若 `cancel` 在本轮执行期间触发，则中断当前轮并调用 `on_cancel_in_flight` 交还租约后退出；
/// - 空闲时等待 `wake` 即时唤醒或 `poll_interval` 兜底。
pub async fn run_relay_loop<Cancel, Tick, TickFut, Surrender, SurrenderFut>(
    poll_interval: Duration,
    wake: Arc<Notify>,
    cancel: Cancel,
    mut on_tick: Tick,
    mut on_cancel_in_flight: Surrender,
) where
    Cancel: Future<Output = ()>,
    Tick: FnMut() -> TickFut,
    TickFut: Future<Output = ()>,
    Surrender: FnMut() -> SurrenderFut,
    SurrenderFut: Future<Output = ()>,
{
    tokio::pin!(cancel);
    loop {
        tokio::select! {
            biased;
            () = &mut cancel => return,
            () = async {} => {}
        }
        let tick = on_tick();
        tokio::select! {
            () = &mut cancel => {
                on_cancel_in_flight().await;
                return;
            }
            () = tick => {}
        }
        tokio::select! {
            () = &mut cancel => return,
            () = wake.notified() => {}
            () = tokio::time::sleep(poll_interval) => {}
        }
    }
}
