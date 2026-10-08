mod runner;
mod subscriber;

use crate::metrics::EventMetrics;
use crate::{Bytes, EventOn, OnDelivery};
use kxed_core::{AppCtx, ExecutionOrigin, TraceContext};
use parking_lot::Mutex;
pub(crate) use runner::SubscriberRunner;
use std::collections::HashMap;
use std::hash::BuildHasher;
use std::sync::Arc;
use subscriber::{reserve_bytes, EventByteLease, EventSendResult, Publisher};
pub(crate) use subscriber::{EventDelivery, EventSubscriber};
#[cfg(test)]
use subscriber::{EVENT_QUEUE_CAPACITY, EVENT_SUBSCRIBER_BYTE_CAPACITY};
#[cfg(test)]
use tokio::sync::mpsc;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

const EVENT_FANOUT_SHARDS: usize = 64;
const EVENT_PROCESS_BYTE_CAPACITY: usize = 64 * 1024 * 1024;

type EventFanoutShard = Mutex<HashMap<&'static str, EventRoute>>;

/// 订阅者与它们声明的 schema version 放在同一条记录里：跨进程 accept 必须在
/// 投递前用同一份视图判定版本，两份状态分开存会各自漂移。
#[derive(Clone)]
pub(crate) struct EventRoute {
    pub(crate) version: u32,
    /// 每进程订阅者在前、`once` 订阅者在后；远端帧只投递前 `each` 个。
    subscribers: Arc<[EventSubscriber]>,
    each: usize,
}

impl EventRoute {
    fn new(version: u32, mut subscribers: Vec<EventSubscriber>) -> Self {
        subscribers.sort_by_key(|subscriber| subscriber.delivery != OnDelivery::EachProcess);
        let each = subscribers
            .iter()
            .filter(|subscriber| subscriber.delivery == OnDelivery::EachProcess)
            .count();
        Self {
            version,
            subscribers: Arc::from(subscribers),
            each,
        }
    }

    pub(crate) fn local(&self) -> &[EventSubscriber] {
        &self.subscribers
    }

    pub(crate) fn remote(&self) -> &[EventSubscriber] {
        &self.subscribers[..self.each]
    }

    /// 全部订阅者都是 `once` 时远端没有人会处理这一帧，emit 不再广播。
    pub(crate) fn once_only(&self) -> bool {
        self.each == 0 && !self.subscribers.is_empty()
    }
}

#[derive(Clone)]
pub(crate) struct EventFanout {
    inner: Arc<EventFanoutRegistry>,
}

struct EventFanoutRegistry {
    shards: Box<[EventFanoutShard]>,
    hash: std::collections::hash_map::RandomState,
    process_bytes: Arc<Semaphore>,
    metrics: Arc<EventMetrics>,
}

impl EventFanout {
    pub(crate) fn from_handlers(
        handlers: impl IntoIterator<Item = &'static EventOn>,
        metrics: Arc<EventMetrics>,
        app: AppCtx,
    ) -> (Self, Vec<SubscriberRunner>) {
        let mut subscribers: HashMap<&'static str, (u32, Vec<EventSubscriber>)> = HashMap::new();
        let mut runners = Vec::new();
        // durable 订阅者只经 Task 投递记录执行，普通 emit 的进程内队列不认识它们。
        let handlers = handlers
            .into_iter()
            .filter(|handler| handler.delivery != OnDelivery::Durable);
        for handler in handlers {
            let (subscriber, receiver) = EventSubscriber::channel(handler.delivery);
            subscribers
                .entry(handler.identity)
                .or_insert_with(|| (handler.version, Vec::new()))
                .1
                .push(subscriber);
            runners.push(SubscriberRunner {
                handler,
                receiver,
                metrics: metrics.clone(),
                app: app.clone(),
            });
        }
        (Self::from_subscribers(subscribers, metrics), runners)
    }

    fn from_subscribers(
        subscribers: HashMap<&'static str, (u32, Vec<EventSubscriber>)>,
        metrics: Arc<EventMetrics>,
    ) -> Self {
        let hash = std::collections::hash_map::RandomState::new();
        let shards: Box<[EventFanoutShard]> = (0..EVENT_FANOUT_SHARDS)
            .map(|_| Mutex::new(HashMap::new()))
            .collect();
        for (identity, (version, subscribers)) in subscribers {
            let index = hash.hash_one(identity) as usize % shards.len();
            shards[index]
                .lock()
                .insert(identity, EventRoute::new(version, subscribers));
        }
        Self {
            inner: Arc::new(EventFanoutRegistry {
                shards,
                hash,
                process_bytes: Arc::new(Semaphore::new(EVENT_PROCESS_BYTE_CAPACITY)),
                metrics,
            }),
        }
    }

    pub(crate) fn route(&self, identity: &str) -> Option<EventRoute> {
        self.shard(identity).lock().get(identity).cloned()
    }

    /// 返回是否至少一个 subscriber 接纳了这次投递；handler 以 emit 处的 trace 上下文为父节点。
    pub(crate) fn dispatch_local(
        &self,
        identity: &str,
        subscribers: &[EventSubscriber],
        payload: Bytes,
    ) -> bool {
        if subscribers.is_empty() {
            return false;
        }
        let Some(process) = self.reserve_process(identity, subscribers.len(), payload.len()) else {
            return false;
        };
        let publisher = Publisher {
            trace: kxed_core::trace::current(),
            origin: kxed_core::execution_origin(),
        };
        self.deliver(identity, subscribers, (payload, publisher), process)
    }

    /// 跨进程帧的 payload 是 Fabric 读缓冲的零拷贝切片，排队时钉住整块缓冲而预算只计 payload 长度；
    /// 复制成独立分配后 subscriber 与进程预算计的就是实际保留的字节。进程预算先于复制预留，
    /// 预算耗尽时被拒绝的帧不产生任何分配。
    pub(crate) fn dispatch_remote(
        &self,
        identity: &str,
        subscribers: &[EventSubscriber],
        payload: &[u8],
        trace: Option<TraceContext>,
    ) -> bool {
        if subscribers.is_empty() {
            return false;
        }
        let Some(process) = self.reserve_process(identity, subscribers.len(), payload.len()) else {
            return false;
        };
        let payload = Bytes::copy_from_slice(payload);
        let publisher = Publisher {
            trace,
            origin: ExecutionOrigin::Application,
        };
        self.deliver(identity, subscribers, (payload, publisher), process)
    }

    fn reserve_process(
        &self,
        identity: &str,
        subscribers: usize,
        bytes: usize,
    ) -> Option<Option<OwnedSemaphorePermit>> {
        let reserved = reserve_bytes(&self.inner.process_bytes, bytes);
        if reserved.is_none() {
            self.inner
                .metrics
                .record_process_reject(identity, subscribers);
        }
        reserved
    }

    fn deliver(
        &self,
        identity: &str,
        subscribers: &[EventSubscriber],
        payload: (Bytes, Publisher),
        process: Option<OwnedSemaphorePermit>,
    ) -> bool {
        let (accepted, closed) = self.send(identity, subscribers, payload, process);
        if closed {
            self.prune_closed(identity);
        }
        accepted
    }

    pub(crate) fn clear(&self) {
        for shard in &self.inner.shards {
            shard.lock().clear();
        }
    }

    pub(crate) fn metrics(&self) -> &Arc<EventMetrics> {
        &self.inner.metrics
    }

    pub(crate) fn inflight_bytes(&self) -> usize {
        EVENT_PROCESS_BYTE_CAPACITY - self.inner.process_bytes.available_permits()
    }

    fn send(
        &self,
        identity: &str,
        subscribers: &[EventSubscriber],
        (payload, publisher): (Bytes, Publisher),
        process: Option<OwnedSemaphorePermit>,
    ) -> (bool, bool) {
        if subscribers.len() == 1 {
            let process = process.map(|permit| EventByteLease::Exclusive { _permit: permit });
            return self.observe(
                identity,
                subscribers[0].try_send(payload, publisher, process),
            );
        }
        let process = process.map(Arc::new);
        let mut payload = Some(payload);
        let (mut accepted, mut closed) = (false, false);
        for (index, subscriber) in subscribers.iter().enumerate() {
            let delivery = if index + 1 == subscribers.len() {
                payload
                    .take()
                    .expect("event payload remains for final subscriber")
            } else {
                payload
                    .as_ref()
                    .expect("event payload remains while sharing")
                    .clone()
            };
            let lease = process.as_ref().map(|permit| EventByteLease::Shared {
                _permit: permit.clone(),
            });
            let (sent, gone) =
                self.observe(identity, subscriber.try_send(delivery, publisher, lease));
            accepted |= sent;
            closed |= gone;
        }
        (accepted, closed)
    }

    /// 返回 (是否接纳, subscriber 是否已关闭)。
    fn observe(&self, identity: &str, result: EventSendResult) -> (bool, bool) {
        match result {
            EventSendResult::Sent => (true, false),
            EventSendResult::SubscriberItems => {
                self.inner.metrics.record_subscriber_items(identity);
                (false, false)
            }
            EventSendResult::SubscriberBytes => {
                self.inner.metrics.record_subscriber_bytes(identity);
                (false, false)
            }
            EventSendResult::Closed => {
                self.inner.metrics.record_closed(identity);
                (false, true)
            }
        }
    }

    fn prune_closed(&self, identity: &str) {
        let mut shard = self.shard(identity).lock();
        let Some((key, current)) = shard.get_key_value(identity) else {
            return;
        };
        let key = *key;
        let version = current.version;
        let live = current
            .subscribers
            .iter()
            .filter(|subscriber| !subscriber.is_closed())
            .cloned()
            .collect::<Vec<_>>();
        if live.is_empty() {
            shard.remove(identity);
        } else if live.len() != current.subscribers.len() {
            shard.insert(key, EventRoute::new(version, live));
        }
    }

    fn shard(&self, identity: &str) -> &EventFanoutShard {
        let index = self.inner.hash.hash_one(identity) as usize % self.inner.shards.len();
        &self.inner.shards[index]
    }
}

#[cfg(test)]
mod once_tests;
#[cfg(test)]
mod tests;
