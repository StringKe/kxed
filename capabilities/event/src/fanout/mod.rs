use crate::handler::invoke_event_on;
use crate::metrics::EventMetrics;
use crate::{Bytes, EventOn};
use kxed_core::plugin::{PluginError, PluginResult};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::hash::BuildHasher;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::{mpsc, watch, OwnedSemaphorePermit, Semaphore};

const EVENT_FANOUT_SHARDS: usize = 64;
const EVENT_QUEUE_CAPACITY: usize = 256;
const EVENT_SUBSCRIBER_BYTE_CAPACITY: usize = 1024 * 1024;
const EVENT_PROCESS_BYTE_CAPACITY: usize = 64 * 1024 * 1024;

pub(crate) type EventSubscribers = Arc<[EventSubscriber]>;
type EventFanoutShard = Mutex<HashMap<&'static str, EventRoute>>;

/// 订阅者与它们声明的 schema version 放在同一条记录里：跨进程 accept 必须在
/// 投递前用同一份视图判定版本，两份状态分开存会各自漂移。
#[derive(Clone)]
pub(crate) struct EventRoute {
    pub(crate) version: u32,
    pub(crate) subscribers: EventSubscribers,
}

enum EventByteLease {
    Exclusive { _permit: OwnedSemaphorePermit },
    Shared { _permit: Arc<OwnedSemaphorePermit> },
}

struct EventDelivery {
    payload: Bytes,
    process: Option<EventByteLease>,
    subscriber: Option<OwnedSemaphorePermit>,
}

impl EventDelivery {
    fn into_parts(self) -> (Bytes, Option<EventByteLease>, Option<OwnedSemaphorePermit>) {
        (self.payload, self.process, self.subscriber)
    }
}

#[derive(Clone)]
pub(crate) struct EventSubscriber {
    sender: mpsc::Sender<EventDelivery>,
    bytes: Arc<Semaphore>,
}

impl EventSubscriber {
    fn channel() -> (Self, mpsc::Receiver<EventDelivery>) {
        let (sender, receiver) = mpsc::channel(EVENT_QUEUE_CAPACITY);
        (
            Self {
                sender,
                bytes: Arc::new(Semaphore::new(EVENT_SUBSCRIBER_BYTE_CAPACITY)),
            },
            receiver,
        )
    }

    fn try_send(&self, payload: Bytes, process: Option<EventByteLease>) -> EventSendResult {
        let Some(subscriber) = reserve_bytes(&self.bytes, payload.len()) else {
            return EventSendResult::SubscriberBytes;
        };
        self.sender
            .try_send(EventDelivery {
                payload,
                process,
                subscriber,
            })
            .map(|_| EventSendResult::Sent)
            .unwrap_or_else(|error| match error {
                mpsc::error::TrySendError::Full(_) => EventSendResult::SubscriberItems,
                mpsc::error::TrySendError::Closed(_) => EventSendResult::Closed,
            })
    }

    fn is_closed(&self) -> bool {
        self.sender.is_closed()
    }
}

#[derive(Clone, Copy)]
enum EventSendResult {
    Sent,
    SubscriberItems,
    SubscriberBytes,
    Closed,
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

pub(crate) struct SubscriberRunner {
    handler: &'static EventOn,
    receiver: mpsc::Receiver<EventDelivery>,
    metrics: Arc<EventMetrics>,
}

impl SubscriberRunner {
    /// handler 没有取消信号：drain 给出的放弃时刻一到就 drop 在途调用，否则 managed task 的收尾会等满全局期限，Presence 的最终快照拿不到预算。
    pub(crate) async fn run(
        mut self,
        mut abandon: watch::Receiver<Option<Instant>>,
    ) -> PluginResult {
        while let Some(delivery) = self.receiver.recv().await {
            let (payload, process, subscriber) = delivery.into_parts();
            tokio::select! {
                biased;
                () = invoke_event_on(self.handler, payload, &self.metrics) => {}
                () = abandoned(&mut abandon) => {
                    return Err(PluginError::message(format!(
                        "event handler drain slice elapsed; cancelled an in-flight {} handler",
                        self.handler.identity
                    )));
                }
            }
            drop((process, subscriber));
        }
        Ok(())
    }
}

async fn abandoned(abandon: &mut watch::Receiver<Option<Instant>>) {
    match abandon.wait_for(Option::is_some).await.map(|at| *at) {
        Ok(Some(at)) => tokio::time::sleep_until(at.into()).await,
        _ => std::future::pending().await,
    }
}

impl EventFanout {
    pub(crate) fn from_handlers(
        handlers: impl IntoIterator<Item = &'static EventOn>,
        metrics: Arc<EventMetrics>,
    ) -> (Self, Vec<SubscriberRunner>) {
        let mut subscribers: HashMap<&'static str, (u32, Vec<EventSubscriber>)> = HashMap::new();
        let mut runners = Vec::new();
        for handler in handlers {
            let (subscriber, receiver) = EventSubscriber::channel();
            subscribers
                .entry(handler.identity)
                .or_insert_with(|| (handler.version, Vec::new()))
                .1
                .push(subscriber);
            runners.push(SubscriberRunner {
                handler,
                receiver,
                metrics: metrics.clone(),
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
            shards[index].lock().insert(
                identity,
                EventRoute {
                    version,
                    subscribers: Arc::from(subscribers),
                },
            );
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

    /// 返回是否至少一个 subscriber 接纳了这次投递。
    pub(crate) fn dispatch_snapshot(
        &self,
        identity: &str,
        subscribers: EventSubscribers,
        payload: Bytes,
    ) -> bool {
        if subscribers.is_empty() {
            return false;
        }
        let Some(process) = reserve_bytes(&self.inner.process_bytes, payload.len()) else {
            self.inner.metrics.record_process_reject(subscribers.len());
            return false;
        };
        let (accepted, closed) = self.send(&subscribers, payload, process);
        if closed {
            self.prune_closed(identity);
        }
        accepted
    }

    /// 跨进程帧的 payload 是 Fabric 读缓冲的零拷贝切片，排队时钉住整块缓冲而预算只计 payload 长度；
    /// 复制成独立分配后 subscriber 与进程预算计的就是实际保留的字节。
    pub(crate) fn dispatch_remote(
        &self,
        identity: &str,
        subscribers: EventSubscribers,
        payload: &[u8],
    ) -> bool {
        self.dispatch_snapshot(identity, subscribers, Bytes::copy_from_slice(payload))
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
        subscribers: &[EventSubscriber],
        payload: Bytes,
        process: Option<OwnedSemaphorePermit>,
    ) -> (bool, bool) {
        if subscribers.len() == 1 {
            let process = process.map(|permit| EventByteLease::Exclusive { _permit: permit });
            return self.observe(subscribers[0].try_send(payload, process));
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
            let (sent, gone) = self.observe(subscriber.try_send(delivery, lease));
            accepted |= sent;
            closed |= gone;
        }
        (accepted, closed)
    }

    /// 返回 (是否接纳, subscriber 是否已关闭)。
    fn observe(&self, result: EventSendResult) -> (bool, bool) {
        match result {
            EventSendResult::Sent => (true, false),
            EventSendResult::SubscriberItems => {
                self.inner.metrics.record_subscriber_items();
                (false, false)
            }
            EventSendResult::SubscriberBytes => {
                self.inner.metrics.record_subscriber_bytes();
                (false, false)
            }
            EventSendResult::Closed => {
                self.inner.metrics.record_closed();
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
            shard.insert(
                key,
                EventRoute {
                    version,
                    subscribers: Arc::from(live),
                },
            );
        }
    }

    fn shard(&self, identity: &str) -> &EventFanoutShard {
        let index = self.inner.hash.hash_one(identity) as usize % self.inner.shards.len();
        &self.inner.shards[index]
    }
}

fn reserve_bytes(budget: &Arc<Semaphore>, bytes: usize) -> Option<Option<OwnedSemaphorePermit>> {
    if bytes == 0 {
        return Some(None);
    }
    let bytes = u32::try_from(bytes).ok()?;
    budget.clone().try_acquire_many_owned(bytes).ok().map(Some)
}

#[cfg(test)]
mod tests;
