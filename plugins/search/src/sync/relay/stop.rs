//! plugin 托管的 relay 循环与平滑停止。状态机见 SYNC.md。

use super::SyncRelay;
use crate::sync::outbox;
use crate::sync::sql::now_ms;
use crate::IndexWriter;
use kxed_core::plugin::{PluginResult, PluginStopToken};
use std::sync::Arc;
use std::time::Instant;

impl<E: IndexWriter> SyncRelay<E> {
    /// stop 之后进行中的一轮最多运行到 `deadline`，之后放弃并交还本轮仍持有的租约。
    /// 未设置时以本轮截止时间为界；`SearchPlugin` 在 drain 中按退出预算设置。
    pub fn stop_by(&self, deadline: Instant) {
        self.stop_deadline.send_replace(Some(deadline));
    }

    /// plugin 托管的循环：批满时立即继续，空闲或出错时等待轮询间隔；只在 stop 时返回。
    pub async fn run(self: Arc<Self>, stop: PluginStopToken) -> PluginResult {
        let mut held: Vec<(String, Instant)> = Vec::new();
        while !stop.is_cancelled() {
            let token = self.next_token();
            let started = Instant::now();
            let mut round = Box::pin(self.round(&token, started));
            let outcome = tokio::select! {
                biased;
                result = &mut round => Some(result),
                () = self.stop_grace(&stop, started) => None,
            };
            drop(round);
            let lease = self.settings().lease;
            held.retain(|(_, since)| since.elapsed() < lease);
            let busy = match outcome {
                Some(Ok(report)) => {
                    if report.abandoned > 0 {
                        held.push((token, started));
                    }
                    report.claimed >= u64::from(self.settings().batch_size)
                }
                Some(Err(error)) => {
                    tracing::warn!(error = %error, "search sync relay round failed");
                    held.push((token, started));
                    false
                }
                None => {
                    tracing::warn!("search sync relay stopped before its round finished");
                    held.push((token, started));
                    break;
                }
            };
            if busy {
                continue;
            }
            tokio::select! {
                biased;
                () = stop.cancelled() => break,
                () = tokio::time::sleep(self.settings().poll_interval) => {}
            }
        }
        for (token, _) in &held {
            self.surrender(token).await;
        }
        Ok(())
    }

    /// stop 之后才开始计时；宽限取 `stop_by` 与本轮截止时间中较早的一个。
    async fn stop_grace(&self, stop: &PluginStopToken, started: Instant) {
        stop.cancelled().await;
        let fallback = self.round_deadline(started);
        let mut published = self.stop_deadline.subscribe();
        let until = tokio::select! {
            biased;
            Ok(deadline) = published.wait_for(Option::is_some) => {
                (*deadline).map_or(fallback, |deadline| deadline.min(fallback))
            }
            () = tokio::time::sleep_until(fallback.into()) => fallback,
        };
        tokio::time::sleep_until(until.into()).await;
    }

    /// 交还失败时这些行在租约到期后被重领，退出不因此报错。
    async fn surrender(&self, token: &str) {
        let db = self.search.database().clone();
        if let Err(error) = outbox::surrender(&*db, token, now_ms()).await {
            tracing::warn!(error = %error, "search sync relay could not release its leases on stop");
        }
    }
}
