//! 后台 Redis Pub/Sub 唤醒桥接循环：将跨进程频道事件转发到本进程 `Notify`，断线或首连失败按退避重连，停机立即退出。

use super::RedisWakeupSubscriber;
use crate::outbox::BackoffSchedule;
use crate::redis::RedisPool;
use kxed_core::plugin::PluginStopToken;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;

const RECONNECT_BASE: Duration = Duration::from_secs(1);
const RECONNECT_MAX: Duration = Duration::from_secs(30);

/// 持续订阅指定 Redis 频道并在收到跨进程唤醒或重连恢复时触发 `local.notify_one()`；
/// 停机时立即释放独立连接退出，绝不拖延 Relay 停机预算。
pub(crate) async fn run_redis_wakeup_bridge(
    pool: RedisPool,
    channel: String,
    local: Arc<Notify>,
    stop: PluginStopToken,
) {
    let backoff = BackoffSchedule::new(RECONNECT_BASE, RECONNECT_MAX);
    let mut failures = 0_u32;
    while !stop.is_cancelled() {
        let mut sub = tokio::select! {
            biased;
            () = stop.cancelled() => return,
            sub = RedisWakeupSubscriber::connect(&pool, channel.clone()) => sub,
        };
        if !sub.is_active() {
            failures = failures.saturating_add(1);
            let delay = backoff.delay_for_attempt(failures);
            tokio::select! {
                biased;
                () = stop.cancelled() => return,
                () = tokio::time::sleep(delay) => continue,
            }
        }
        if failures > 0 {
            // 断线恢复后主动补扫一次，覆盖订阅中断窗口内的写入。
            local.notify_one();
        }
        failures = 0;
        loop {
            tokio::select! {
                biased;
                () = stop.cancelled() => {
                    drop(sub);
                    return;
                }
                event = sub.recv_event() => match event {
                    Some(()) => local.notify_one(),
                    None => break,
                }
            }
        }
        failures = failures.saturating_add(1);
        let delay = backoff.delay_for_attempt(failures);
        tokio::select! {
            biased;
            () = stop.cancelled() => return,
            () = tokio::time::sleep(delay) => {}
        }
    }
}
