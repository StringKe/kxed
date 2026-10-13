use crate::storage::MAX_STORE_CLAIM_BATCH;
use crate::{TaskControlAdapter, TaskId, TaskMode, TaskSubmitError};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::SystemTime;
use tokio::sync::{mpsc, Notify};
use tokio_util::sync::CancellationToken;

mod readers;

pub(crate) use readers::Reader;

const MAX_NOTIFICATION_BYTES: usize = 2048;

/// 领取 lane：0 领取 Normal 声明（含图的子任务），1 领取图 root 声明。
pub(crate) const fn lane(mode: TaskMode) -> usize {
    match mode {
        TaskMode::Normal => 0,
        TaskMode::Map | TaskMode::MapReduce => 1,
    }
}

#[derive(Clone, Copy)]
pub(super) enum Signal {
    Admitted(usize),
    Settled(TaskId),
}

#[derive(Default, Serialize, Deserialize)]
struct Notification {
    admitted: bool,
    settled: Vec<TaskId>,
    /// lane 位图；0 表示不区分 lane，唤醒全部。
    lanes: u8,
}

pub(crate) struct Signals {
    /// 按 lane 分开唤醒：空 lane 的领取要扫过另一 lane 的整个积压，不能被别的 lane 的接纳唤醒。
    pub admitted: [Notify; 2],
    readers: Arc<readers::Readers>,
    outbound: mpsc::Sender<Signal>,
}

impl Signals {
    pub(super) fn new() -> (Self, mpsc::Receiver<Signal>) {
        let (outbound, receiver) = mpsc::channel(MAX_STORE_CLAIM_BATCH);
        (
            Self {
                admitted: [Notify::new(), Notify::new()],
                readers: Arc::default(),
                outbound,
            },
            receiver,
        )
    }

    pub fn admitted(&self, mode: TaskMode) {
        let lane = lane(mode);
        self.admitted[lane].notify_one();
        // 有界提示可以丢弃；接纳事务和轮询才决定任务是否存在。
        let _ = self.outbound.try_send(Signal::Admitted(lane));
    }

    /// 满批领取后把接纳提示转给下一个进程；被唤醒的进程领满时继续接力，提示条数与积压量成正比。
    /// 本机已经立即再领，这里不唤醒本机。
    pub fn relay(&self, lane: usize) {
        let _ = self.outbound.try_send(Signal::Admitted(lane));
    }

    /// 未到期的任务此刻领取不到，唤醒只会多一次空领取；到期后由存储轮询领取。
    pub fn admitted_due(&self, mode: TaskMode, due_unix_millis: i64) {
        if super::envelope::unix_millis(SystemTime::now()).is_ok_and(|now| due_unix_millis <= now) {
            self.admitted(mode);
        }
    }

    pub fn settled(&self, id: TaskId) {
        self.readers.notify(id);
        let _ = self.outbound.try_send(Signal::Settled(id));
    }

    pub fn subscribe(&self, id: TaskId) -> readers::Reader {
        self.readers.subscribe(id)
    }

    /// 只唤醒本实例的读者，不转发给其他实例。
    pub fn wake(&self, id: TaskId) {
        self.readers.notify(id);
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
            for (lane, admitted) in self.admitted.iter().enumerate() {
                if notification.lanes == 0 || notification.lanes & (1 << lane) != 0 {
                    admitted.notify_one();
                }
            }
        }
        for id in notification.settled {
            // 入站提示不能再次转发，否则集群会反复传播同一批变更。
            self.readers.notify(id);
        }
        Ok(())
    }
}

/// `producers_done` 在 dispatcher 与关联取消都结束后触发，停机收尾时提交的终态与取消提示先转发完再返回。
pub(super) async fn forward(
    mut receiver: mpsc::Receiver<Signal>,
    adapter: Arc<dyn TaskControlAdapter>,
    producers_done: CancellationToken,
) -> Result<(), crate::storage::TaskStoreError> {
    let mut pending = Vec::with_capacity(MAX_STORE_CLAIM_BATCH);
    loop {
        tokio::select! {
            biased;
            count = receiver.recv_many(&mut pending, MAX_STORE_CLAIM_BATCH) => {
                if count == 0 { return Ok(()); }
            }
            () = producers_done.cancelled() => {
                while pending.len() < MAX_STORE_CLAIM_BATCH {
                    let Ok(signal) = receiver.try_recv() else { break };
                    pending.push(signal);
                }
                if pending.is_empty() { return Ok(()); }
            }
        }
        let mut notification = Notification::default();
        for signal in pending.drain(..) {
            match signal {
                Signal::Admitted(lane) => {
                    notification.admitted = true;
                    notification.lanes |= 1 << lane;
                }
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
mod golden;
#[cfg(test)]
mod tests;
