//! 服务端事件驱动的组件重渲染：`publish` 把消息交给订阅页的 `LiveComponent::info`，每页在自己的页锁内按自己的 viewer 执行并渲染，结果经 session 推送通道送达浏览器。

mod load;
#[cfg(all(test, kxed_loom))]
mod load_tests;
mod message;
mod page;
mod streams;
#[cfg(test)]
mod tests;
mod turn;

pub(super) use load::PageLoads;
pub use message::{MAX_TOPIC_MESSAGE_BYTES, TopicMessage};
#[cfg(test)]
pub(crate) use streams::STREAM_INBOX;

use super::{LivecellRuntime, PageCell, RuntimeError};
use serde::Serialize;
use std::sync::Arc;
use std::time::Instant;
use turn::Turn;

impl LivecellRuntime {
    /// 返回值是本进程内排进处理队列的订阅 page 数；`info` 在后台按页执行，不等它完成。
    /// 同一 page 按调用顺序处理；N>1 时消息经集群扇出到其余节点各自处理，计数不含它们，跨节点不保证顺序。
    /// 可以在 handler 与 `info` 里调用，包括发往本页订阅的 topic：本页的处理排在当前命令释放页锁之后。
    pub async fn publish(
        &self,
        topic: &str,
        name: impl Into<String>,
        payload: impl Serialize,
    ) -> Result<usize, RuntimeError> {
        let payload = serde_json::to_value(payload)
            .map_err(|error| RuntimeError::Serialization(error.to_string()))?;
        let message = TopicMessage::new(topic, name, payload);
        message.check()?;
        let queued = self.dispatch_local(Arc::new(message.clone()));
        self.inner.relay_publish(&message);
        super::trace::record_push(&message.topic, &message.name, queued);
        Ok(queued)
    }

    /// 宿主把对端节点扇出来的消息交给本机：只在本机分发，不继续扇出。
    pub fn publish_relayed(&self, message: TopicMessage) -> Result<usize, RuntimeError> {
        message.check()?;
        Ok(self.dispatch_local(Arc::new(message)))
    }

    /// 页锁的排队位在这里按页依次占好，后台任务再等它：同一 page 上先发布的消息先拿到锁。
    fn dispatch_local(&self, message: Arc<TopicMessage>) -> usize {
        let targets = self
            .inner
            .topics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .subscribers(&message.topic);
        self.expire_stale_subscribers(&targets);
        let live: Vec<String> = {
            let sessions = self
                .inner
                .sessions
                .read()
                .unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            targets
                .into_iter()
                .flat_map(|(session, pages)| {
                    let state = sessions.get(&session);
                    pages.into_iter().filter(move |page| {
                        state
                            .and_then(|state| state.pages.get(page))
                            .is_some_and(|lease| {
                                lease.is_live(
                                    now,
                                    self.inner.config.resume_idle_timeout,
                                    self.inner.config.connection_idle_timeout,
                                )
                            })
                    })
                })
                .collect()
        };
        let cells: Vec<(String, Arc<PageCell>)> = {
            let pages = self.inner.pages.read().unwrap_or_else(|e| e.into_inner());
            live.into_iter()
                .filter_map(|page| pages.get(&page).cloned().map(|cell| (page, cell)))
                .collect()
        };
        let queued = cells.len();
        for (page, cell) in cells {
            let turn = Turn::queue(&cell);
            let runtime = self.clone();
            let message = Arc::clone(&message);
            tokio::spawn(async move { runtime.deliver_info(page, cell, turn, message).await });
        }
        queued
    }
}
