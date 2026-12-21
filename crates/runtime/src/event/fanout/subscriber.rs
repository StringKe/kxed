use crate::event::{Bytes, EventPropagation, OnDelivery};
use kxed_core::{ExecutionOrigin, TraceContext};
use std::sync::Arc;
use tokio::sync::{mpsc, OwnedSemaphorePermit, Semaphore};

pub(super) const EVENT_QUEUE_CAPACITY: usize = 256;
pub(super) const EVENT_SUBSCRIBER_BYTE_CAPACITY: usize = 1024 * 1024;

pub(super) enum EventByteLease {
    Exclusive { _permit: OwnedSemaphorePermit },
    Shared { _permit: Arc<OwnedSemaphorePermit> },
}

/// emit 处的 trace 上下文、执行来源与传播跳数；跨进程帧没有来源，按 `Application` 与 1 跳处理，远端只投递每进程订阅。
#[derive(Clone)]
pub(crate) struct Publisher {
    pub(crate) trace: Option<TraceContext>,
    pub(crate) origin: ExecutionOrigin,
    pub(crate) propagation: EventPropagation,
}

pub(crate) struct EventDelivery {
    pub(super) payload: Bytes,
    pub(super) publisher: Publisher,
    process: Option<EventByteLease>,
    subscriber: Option<OwnedSemaphorePermit>,
}

pub(super) struct DeliveryParts {
    pub(super) payload: Bytes,
    pub(super) publisher: Publisher,
    pub(super) leases: (Option<EventByteLease>, Option<OwnedSemaphorePermit>),
}

impl EventDelivery {
    pub(super) fn into_parts(self) -> DeliveryParts {
        DeliveryParts {
            payload: self.payload,
            publisher: self.publisher,
            leases: (self.process, self.subscriber),
        }
    }
}

#[derive(Clone)]
pub(crate) struct EventSubscriber {
    sender: mpsc::Sender<EventDelivery>,
    pub(super) bytes: Arc<Semaphore>,
    pub(super) delivery: OnDelivery,
}

impl EventSubscriber {
    pub(super) fn channel(delivery: OnDelivery) -> (Self, mpsc::Receiver<EventDelivery>) {
        let (sender, receiver) = mpsc::channel(EVENT_QUEUE_CAPACITY);
        (
            Self {
                sender,
                bytes: Arc::new(Semaphore::new(EVENT_SUBSCRIBER_BYTE_CAPACITY)),
                delivery,
            },
            receiver,
        )
    }

    pub(super) fn try_send(
        &self,
        payload: Bytes,
        publisher: Publisher,
        process: Option<EventByteLease>,
    ) -> EventSendResult {
        let Some(subscriber) = reserve_bytes(&self.bytes, payload.len()) else {
            return EventSendResult::SubscriberBytes;
        };
        self.sender
            .try_send(EventDelivery {
                payload,
                publisher,
                process,
                subscriber,
            })
            .map(|_| EventSendResult::Sent)
            .unwrap_or_else(|error| match error {
                mpsc::error::TrySendError::Full(_) => EventSendResult::SubscriberItems,
                mpsc::error::TrySendError::Closed(_) => EventSendResult::Closed,
            })
    }

    pub(super) fn is_closed(&self) -> bool {
        self.sender.is_closed()
    }
}

#[derive(Clone, Copy)]
pub(super) enum EventSendResult {
    Sent,
    SubscriberItems,
    SubscriberBytes,
    Closed,
}

pub(super) fn reserve_bytes(
    budget: &Arc<Semaphore>,
    bytes: usize,
) -> Option<Option<OwnedSemaphorePermit>> {
    if bytes == 0 {
        return Some(None);
    }
    let bytes = u32::try_from(bytes).ok()?;
    budget.clone().try_acquire_many_owned(bytes).ok().map(Some)
}
