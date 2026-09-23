use crate::storage::MAX_STORE_CLAIM_BATCH;
use crate::TaskId;
use tokio::sync::{broadcast, Notify};

pub(crate) struct Signals {
    pub admitted: Notify,
    pub settled: broadcast::Sender<TaskId>,
}

impl Signals {
    pub fn new() -> Self {
        let (settled, _) = broadcast::channel(MAX_STORE_CLAIM_BATCH);
        Self {
            admitted: Notify::new(),
            settled,
        }
    }

    pub fn settled(&self, id: TaskId) {
        // 通知只加快本机读结果；没有等待者、落后或跨进程时仍从存储轮询。
        let _ = self.settled.send(id);
    }
}
