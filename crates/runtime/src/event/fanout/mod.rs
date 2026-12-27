mod report;
mod runner;
mod subscriber;

use crate::event::metrics::EventMetrics;
use crate::event::{Bytes, EventOn, EventPropagation, OnDelivery, current_event_propagation};
use kxed_core::sync::RwLock;
use kxed_core::{AppCtx, ExecutionOrigin, TraceContext};
pub(crate) use report::report_failure;
pub(crate) use runner::SubscriberRunner;
use std::collections::HashMap;
use std::hash::BuildHasher;
use std::sync::Arc;
#[cfg(test)]
use subscriber::{EVENT_QUEUE_CAPACITY, EVENT_SUBSCRIBER_BYTE_CAPACITY};
use subscriber::{EventByteLease, EventSendResult, Publisher, reserve_bytes};
pub(crate) use subscriber::{EventDelivery, EventSubscriber};
#[cfg(test)]
use tokio::sync::mpsc;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

const EVENT_FANOUT_SHARDS: usize = 64;
const EVENT_PROCESS_BYTE_CAPACITY: usize = 64 * 1024 * 1024;

type EventFanoutShard = RwLock<HashMap<&'static str, EventRoute>>;

#[derive(Clone)]
pub(crate) struct EventRoute {
    /// `every_process` 订阅者在前、once 订阅者在后；远端帧只投递前 `each` 个。
    subscribers: Arc<[EventSubscriber]>,
    each: usize,
}

impl EventRoute {
    fn new(mut subscribers: Vec<EventSubscriber>) -> Self {
        subscribers.sort_by_key(|subscriber| subscriber.delivery != OnDelivery::EveryProcess);
        let each = subscribers
            .iter()
            .filter(|subscriber| subscriber.delivery == OnDelivery::EveryProcess)
            .count();
        Self {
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

    /// 全部订阅者均为 `once` 时远端无接收方，`emit` 仅在当前进程内投递。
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
        let mut subscribers: HashMap<&'static str, Vec<EventSubscriber>> = HashMap::new();
        let mut runners = Vec::new();
        // durable 订阅者只经 Task 投递记录执行，普通 emit 的进程内队列不认识它们。
        let handlers = handlers
            .into_iter()
            .filter(|handler| handler.delivery != OnDelivery::Durable);
        for handler in handlers {
            let (subscriber, receiver) = EventSubscriber::channel(handler.delivery);
            subscribers
                .entry(handler.event)
                .or_default()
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
        subscribers: HashMap<&'static str, Vec<EventSubscriber>>,
        metrics: Arc<EventMetrics>,
    ) -> Self {
        let hash = std::collections::hash_map::RandomState::new();
        let mut buckets: Vec<HashMap<&'static str, EventRoute>> =
            (0..EVENT_FANOUT_SHARDS).map(|_| HashMap::new()).collect();
        for (name, subscribers) in subscribers {
            let index = hash.hash_one(name) as usize % buckets.len();
            buckets[index].insert(name, EventRoute::new(subscribers));
        }
        let shards: Box<[EventFanoutShard]> = buckets.into_iter().map(RwLock::new).collect();
        Self {
            inner: Arc::new(EventFanoutRegistry {
                shards,
                hash,
                process_bytes: Arc::new(Semaphore::new(EVENT_PROCESS_BYTE_CAPACITY)),
                metrics,
            }),
        }
    }

    pub(crate) fn route(&self, name: &str) -> Option<EventRoute> {
        self.shard(name).read().get(name).cloned()
    }

    /// 返回是否至少一个 subscriber 接纳了这次投递；handler 以 emit 处的 trace 上下文为父节点。
    pub(crate) fn dispatch_local(
        &self,
        name: &str,
        subscribers: &[EventSubscriber],
        payload: Bytes,
    ) -> bool {
        if subscribers.is_empty() {
            return false;
        }
        let Some(process) = self.reserve_process(name, subscribers.len(), payload.len()) else {
            return false;
        };
        let publisher = Publisher {
            trace: kxed_core::trace::current(),
            origin: kxed_core::execution_origin(),
            propagation: current_event_propagation().next_hop(name),
        };
        self.deliver(name, subscribers, (payload, publisher), process)
    }

    /// 先预留进程字节配额再将远端切片复制为独立缓冲，避免排队钉住整块底层读缓冲，并在超额拒绝时零分配返回。
    pub(crate) fn dispatch_remote(
        &self,
        name: &str,
        subscribers: &[EventSubscriber],
        payload: &[u8],
        trace: Option<TraceContext>,
    ) -> bool {
        if subscribers.is_empty() {
            return false;
        }
        let Some(process) = self.reserve_process(name, subscribers.len(), payload.len()) else {
            return false;
        };
        let payload = Bytes::copy_from_slice(payload);
        let publisher = Publisher {
            trace,
            origin: ExecutionOrigin::Application,
            propagation: EventPropagation::remote_hop(),
        };
        self.deliver(name, subscribers, (payload, publisher), process)
    }

    fn reserve_process(
        &self,
        name: &str,
        subscribers: usize,
        bytes: usize,
    ) -> Option<Option<OwnedSemaphorePermit>> {
        let reserved = reserve_bytes(&self.inner.process_bytes, bytes);
        if reserved.is_none() {
            self.inner.metrics.record_process_reject(name, subscribers);
        }
        reserved
    }

    fn deliver(
        &self,
        name: &str,
        subscribers: &[EventSubscriber],
        payload: (Bytes, Publisher),
        process: Option<OwnedSemaphorePermit>,
    ) -> bool {
        let (accepted, closed) = self.send(name, subscribers, payload, process);
        if closed {
            self.prune_closed(name);
        }
        accepted
    }

    pub(crate) fn clear(&self) {
        for shard in &self.inner.shards {
            shard.write().clear();
        }
    }

    pub(crate) fn metrics(&self) -> &Arc<EventMetrics> {
        &self.inner.metrics
    }

    pub(crate) fn in_flight_bytes(&self) -> usize {
        EVENT_PROCESS_BYTE_CAPACITY - self.inner.process_bytes.available_permits()
    }

    fn send(
        &self,
        name: &str,
        subscribers: &[EventSubscriber],
        (payload, publisher): (Bytes, Publisher),
        process: Option<OwnedSemaphorePermit>,
    ) -> (bool, bool) {
        if subscribers.len() == 1 {
            let process = process.map(|permit| EventByteLease::Exclusive { _permit: permit });
            return self.observe(name, subscribers[0].try_send(payload, publisher, process));
        }
        let process = process.map(Arc::new);
        let mut payload = Some(payload);
        let mut publisher = Some(publisher);
        let (mut accepted, mut closed) = (false, false);
        for (index, subscriber) in subscribers.iter().enumerate() {
            let last = index + 1 == subscribers.len();
            let delivery = if last {
                payload
                    .take()
                    .expect("event payload remains for final subscriber")
            } else {
                payload
                    .as_ref()
                    .expect("event payload remains while sharing")
                    .clone()
            };
            let next_publisher = if last {
                publisher
                    .take()
                    .expect("event publisher remains for final subscriber")
            } else {
                publisher
                    .as_ref()
                    .expect("event publisher remains while sharing")
                    .clone()
            };
            let lease = process.as_ref().map(|permit| EventByteLease::Shared {
                _permit: permit.clone(),
            });
            let (sent, gone) =
                self.observe(name, subscriber.try_send(delivery, next_publisher, lease));
            accepted |= sent;
            closed |= gone;
        }
        (accepted, closed)
    }

    /// 返回 (是否接纳, subscriber 是否已关闭)。
    fn observe(&self, name: &str, result: EventSendResult) -> (bool, bool) {
        match result {
            EventSendResult::Sent => (true, false),
            EventSendResult::SubscriberItems => {
                self.inner.metrics.record_subscriber_items(name);
                (false, false)
            }
            EventSendResult::SubscriberBytes => {
                self.inner.metrics.record_subscriber_bytes(name);
                (false, false)
            }
            EventSendResult::Closed => {
                self.inner.metrics.record_closed(name);
                (false, true)
            }
        }
    }

    fn prune_closed(&self, name: &str) {
        let mut shard = self.shard(name).write();
        let Some((key, current)) = shard.get_key_value(name) else {
            return;
        };
        let key = *key;
        let live = current
            .subscribers
            .iter()
            .filter(|subscriber| !subscriber.is_closed())
            .cloned()
            .collect::<Vec<_>>();
        if live.is_empty() {
            shard.remove(name);
        } else if live.len() != current.subscribers.len() {
            shard.insert(key, EventRoute::new(live));
        }
    }

    fn shard(&self, name: &str) -> &EventFanoutShard {
        let index = self.inner.hash.hash_one(name) as usize % self.inner.shards.len();
        &self.inner.shards[index]
    }
}

#[cfg(test)]
mod tests;
