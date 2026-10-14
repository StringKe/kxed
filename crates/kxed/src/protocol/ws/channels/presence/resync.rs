//! 收不下 diff 的订阅连接改收全量：先试一次立即入队，出站预算不足时这条连接起一个等待任务，逐个 topic 补发全量。
//! 等待期间跳过这条连接在该 topic 上的 diff，并把该 topic 的代数加一。全量在锁外计算、按实际长度预占，入队前在锁内
//! 核对代数：变了就放锁重算再核对，几次仍在变才在锁内重算，被跳过的变化因此一定落在稍后入队的全量里。

use super::text::state_text;
use crate::connection::{ConnectionWire, TopicSink};
use crate::outbound::ClientFrameSender;
use crate::topic::TopicSnapshot;
use axum::extract::ws::Utf8Bytes;
use kxed_presence::{FrameSendError, FrameSink, TopicPresence};
use parking_lot::{Mutex, MutexGuard};
use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::sync::Arc;

/// 锁外重算的次数上限：重算期间 `waiting` 锁不阻塞投递任务的 `fan_out`，成员表持续变化时才退回锁内重算。
const RECOMPUTE_OUTSIDE_LOCK: usize = 4;

/// 读 topic 此刻的成员表；runtime 已经关闭时是空表。
pub(super) type States = Arc<dyn Fn(&str) -> TopicPresence + Send + Sync>;

/// 正在等出站预算的连接 id -> 待补全量的 topic 与它被跳过 diff 的代数。
type Waiting = HashMap<u64, HashMap<Arc<str>, u64>>;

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

    fn state_text(&self, topic: &str) -> Utf8Bytes {
        state_text(topic, &(self.states)(topic))
    }

    /// 把 `texts` 投给 `topic` 的每个 WebSocket 订阅者；`texts` 为 `None`（diff 太大或积压超限）时全部改发全量。
    /// 只由 Presence 的投递任务串行调用；成员表的读取与序列化不在 `waiting` 锁里。
    pub(super) fn fan_out(
        &self,
        topic: &Arc<str>,
        snapshot: &TopicSnapshot,
        texts: Option<&[Utf8Bytes]>,
    ) {
        let state = texts.is_none().then(|| self.state_text(topic));
        let mut missed = Vec::new();
        {
            let mut waiting = self.waiting.lock();
            for (&id, sink) in snapshot.connections() {
                if !matches!(sink.wire, ConnectionWire::WebSocket)
                    || skipped(&mut waiting, id, topic)
                    || texts.is_some_and(|texts| sent(&sink.sender, texts))
                {
                    continue;
                }
                match &state {
                    Some(text) => self.send_or_wait(&mut waiting, id, topic, sink, text.clone()),
                    None => missed.push((id, sink.clone())),
                }
            }
        }
        if missed.is_empty() {
            return;
        }
        let text = self.state_text(topic);
        let mut waiting = self.waiting.lock();
        for (id, sink) in missed {
            if !skipped(&mut waiting, id, topic) {
                self.send_or_wait(&mut waiting, id, topic, &sink, text.clone());
            }
        }
    }

    fn send_or_wait(
        &self,
        waiting: &mut Waiting,
        id: u64,
        topic: &Arc<str>,
        sink: &Arc<TopicSink>,
        text: Utf8Bytes,
    ) {
        if sink.sender.try_send_local_websocket_text(text) != Err(FrameSendError::Full) {
            return;
        }
        match waiting.entry(id) {
            Entry::Occupied(mut topics) => {
                topics.get_mut().insert(topic.clone(), 0);
            }
            Entry::Vacant(entry) => {
                entry.insert(HashMap::from([(topic.clone(), 0)]));
                self.wait(id, sink.clone());
            }
        }
    }

    /// 每条连接至多一个等待任务，每次预算至多等 `OUTBOUND_STALL_LIMIT`；仍等不到的连接按慢读关闭。
    fn wait(&self, id: u64, sink: Arc<TopicSink>) {
        let resync = self.clone();
        tokio::spawn(async move {
            let mut reserve = None;
            while let Some((topic, generation)) = resync.next_topic(id) {
                let text = resync.state_text(&topic);
                let bytes = reserve.take().unwrap_or(text.len());
                let slot = match sink.sender.reserve_local_websocket(bytes).await {
                    Ok(slot) => slot,
                    Err(error) => {
                        resync.waiting.lock().remove(&id);
                        if error == FrameSendError::Full {
                            FrameSink::close(&sink.sender);
                        }
                        return;
                    }
                };
                let Some((mut waiting, text)) = resync.settled(id, &topic, generation, text) else {
                    return;
                };
                if text.len() > bytes {
                    // 等待期间成员表变大：下一轮按两倍预占、至多单帧上限，几轮内一定放得下。
                    reserve = Some((text.len() * 2).min(crate::protocol::MAX_WEBSOCKET_PAYLOAD));
                    continue;
                }
                if let Some(topics) = waiting.get_mut(&id) {
                    topics.remove(&topic);
                }
                slot.send(text);
            }
        });
    }

    /// 返回代数已核对的全量与仍持有的 `waiting` 锁，调用方在同一把锁里撤掉待补项再入队；连接已撤掉等待时为 `None`。
    fn settled(
        &self,
        id: u64,
        topic: &Arc<str>,
        mut generation: u64,
        mut text: Utf8Bytes,
    ) -> Option<(MutexGuard<'_, Waiting>, Utf8Bytes)> {
        for _ in 0..RECOMPUTE_OUTSIDE_LOCK {
            let waiting = self.waiting.lock();
            let current = waiting.get(&id)?.get(topic).copied();
            match current {
                Some(current) if current == generation => return Some((waiting, text)),
                Some(current) => generation = current,
                None => break,
            }
            drop(waiting);
            text = self.state_text(topic);
        }
        let waiting = self.waiting.lock();
        let current = waiting.get(&id)?.get(topic).copied();
        let text = if current == Some(generation) {
            text
        } else {
            self.state_text(topic)
        };
        Some((waiting, text))
    }

    /// 取出这条连接下一个待补的 topic；没有了就在同一把锁里撤掉这条连接的等待。
    fn next_topic(&self, id: u64) -> Option<(Arc<str>, u64)> {
        let mut waiting = self.waiting.lock();
        let next = waiting
            .get(&id)?
            .iter()
            .next()
            .map(|(topic, &generation)| (topic.clone(), generation));
        if next.is_none() {
            waiting.remove(&id);
        }
        next
    }
}

/// 这条连接正在等 `topic` 的全量时跳过 diff，记一次代数，等待任务据此知道算好的全量已经过时。
fn skipped(waiting: &mut Waiting, id: u64, topic: &Arc<str>) -> bool {
    let Some(generation) = waiting
        .get_mut(&id)
        .and_then(|topics| topics.get_mut(topic))
    else {
        return false;
    };
    *generation += 1;
    true
}

/// 全部入队或连接已关闭时为真；连接队列或进程出站预算收不下时为假，由调用方改发全量。
fn sent(sender: &ClientFrameSender, texts: &[Utf8Bytes]) -> bool {
    for text in texts {
        match sender.try_send_local_websocket_text(text.clone()) {
            Ok(()) => {}
            Err(FrameSendError::Full) => return false,
            Err(FrameSendError::Closed) => return true,
        }
    }
    true
}
