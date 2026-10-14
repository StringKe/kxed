//! 收不下 diff 的订阅连接改收全量：先试一次立即入队，出站预算不足时起一个任务等预算，等到后按那一刻的成员表发全量。
//! 等待期间这条连接跳过后续 diff。跳过、计算全量、入队与移出等待集合在同一把锁里，被跳过的变化一定落在稍后的全量里。

use super::text::state_text;
use crate::connection::{ConnectionWire, TopicSink};
use crate::outbound::ClientFrameSender;
use crate::topic::TopicSnapshot;
use axum::extract::ws::Utf8Bytes;
use kxed_presence::{FrameSendError, FrameSink, TopicPresence};
use parking_lot::Mutex;
use std::collections::HashSet;
use std::sync::Arc;

/// 读 topic 此刻的成员表；runtime 已经关闭时是空表。
pub(super) type States = Arc<dyn Fn(&str) -> TopicPresence + Send + Sync>;

/// 正在等出站预算的 (连接 id, topic)。
type Waiting = HashSet<(u64, Arc<str>)>;

#[derive(Clone)]
pub(super) struct Resync {
    states: States,
    waiting: Arc<Mutex<Waiting>>,
}

impl Resync {
    pub(super) fn new(states: States) -> Self {
        Self {
            states,
            waiting: Arc::default(),
        }
    }

    /// 把 `texts` 投给 `topic` 的每个 WebSocket 订阅者；`texts` 为 `None`（diff 太大或积压超限）时全部改发全量。
    pub(super) fn fan_out(
        &self,
        topic: &Arc<str>,
        snapshot: &TopicSnapshot,
        texts: Option<&[Utf8Bytes]>,
    ) {
        let mut waiting = self.waiting.lock();
        let mut state = None;
        for (&id, sink) in snapshot.connections() {
            if !matches!(sink.wire, ConnectionWire::WebSocket) {
                continue;
            }
            let key = (id, topic.clone());
            if waiting.contains(&key) || texts.is_some_and(|texts| sent(&sink.sender, texts)) {
                continue;
            }
            let text = state
                .get_or_insert_with(|| state_text(topic, &(self.states)(topic)))
                .clone();
            if sink.sender.try_send_local_websocket_text(text) == Err(FrameSendError::Full) {
                waiting.insert(key.clone());
                self.wait(key, sink.clone());
            }
        }
    }

    /// 等预算的任务至多存活 `OUTBOUND_STALL_LIMIT`，每个 (连接, topic) 至多一个；仍等不到的连接按慢读关闭。
    fn wait(&self, key: (u64, Arc<str>), sink: Arc<TopicSink>) {
        let resync = self.clone();
        tokio::spawn(async move {
            let reserved = sink
                .sender
                .reserve_local_websocket(crate::protocol::MAX_WEBSOCKET_PAYLOAD)
                .await;
            let mut waiting = resync.waiting.lock();
            waiting.remove(&key);
            match reserved {
                Ok(slot) => slot.send(state_text(&key.1, &(resync.states)(&key.1))),
                Err(FrameSendError::Full) => FrameSink::close(&sink.sender),
                Err(FrameSendError::Closed) => {}
            }
        });
    }
}

/// 全部入队或连接已关闭时为真；连接队列或进程出站预算收不下时为假，由调用方改发全量。
fn sent(sender: &ClientFrameSender, texts: &[Utf8Bytes]) -> bool {
    for text in texts {
        match sender.try_send_local_websocket_text(text.clone()) {
            Ok(()) => {}
            Err(FrameSendError::Closed) => return true,
            Err(FrameSendError::Full) => return false,
        }
    }
    true
}
