use crate::storage::MAX_STORE_CLAIM_BATCH;
use crate::{TaskControlAdapter, TaskId, TaskSubmitError};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::{mpsc, Notify};
use tokio_util::sync::CancellationToken;

mod readers;

const MAX_NOTIFICATION_BYTES: usize = 2048;

#[derive(Clone, Copy)]
pub(super) enum Signal {
    Admitted,
    Settled(TaskId),
}

#[derive(Default, Serialize, Deserialize)]
struct Notification {
    admitted: bool,
    settled: Vec<TaskId>,
}

pub(crate) struct Signals {
    pub admitted: Notify,
    readers: Arc<readers::Readers>,
    outbound: mpsc::Sender<Signal>,
}

impl Signals {
    pub(super) fn new() -> (Self, mpsc::Receiver<Signal>) {
        let (outbound, receiver) = mpsc::channel(MAX_STORE_CLAIM_BATCH);
        (
            Self {
                admitted: Notify::new(),
                readers: Arc::default(),
                outbound,
            },
            receiver,
        )
    }

    pub fn admitted(&self) {
        self.admitted.notify_one();
        // 有界提示可以丢弃；接纳事务和轮询才决定任务是否存在。
        let _ = self.outbound.try_send(Signal::Admitted);
    }

    pub fn settled(&self, id: TaskId) {
        self.readers.notify(id);
        let _ = self.outbound.try_send(Signal::Settled(id));
    }

    pub fn subscribe(&self, id: TaskId) -> readers::Reader {
        self.readers.subscribe(id)
    }

    pub fn receive(&self, wire: &[u8]) -> Result<(), TaskSubmitError> {
        if wire.len() > MAX_NOTIFICATION_BYTES {
            return Err(TaskSubmitError::Serialization);
        }
        let notification: Notification =
            crate::codec::decode_bounded(wire).map_err(|_| TaskSubmitError::Serialization)?;
        if notification.settled.len() > MAX_STORE_CLAIM_BATCH {
            return Err(TaskSubmitError::Serialization);
        }
        if notification.admitted {
            self.admitted.notify_one();
        }
        for id in notification.settled {
            // 入站提示不能再次转发，否则集群会反复传播同一批变更。
            self.readers.notify(id);
        }
        Ok(())
    }
}

pub(super) async fn forward(
    mut receiver: mpsc::Receiver<Signal>,
    adapter: Arc<dyn TaskControlAdapter>,
    stop: CancellationToken,
) -> Result<(), crate::storage::TaskStoreError> {
    let mut pending = Vec::with_capacity(MAX_STORE_CLAIM_BATCH);
    loop {
        tokio::select! {
            biased;
            () = stop.cancelled() => return Ok(()),
            count = receiver.recv_many(&mut pending, MAX_STORE_CLAIM_BATCH) => {
                if count == 0 { return Ok(()); }
            }
        }
        let mut notification = Notification::default();
        for signal in pending.drain(..) {
            match signal {
                Signal::Admitted => notification.admitted = true,
                Signal::Settled(id) => notification.settled.push(id),
            }
        }
        let wire: Bytes = crate::codec::encode_bounded(&notification, MAX_NOTIFICATION_BYTES)
            .expect("bounded storage notification fits its wire budget");
        if notification.settled.is_empty() {
            adapter.notify_admission(wire);
        } else {
            adapter.notify_storage(wire);
        }
    }
}

#[cfg(test)]
mod tests;
