//! 本地注册表中单个激活实体的槽位资源、投递句柄与差分扫描条目。

use crate::resident::ownership::OwnershipGuard;
use crate::resident::ResidentId;
use std::any::Any;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use tokio::sync::futures::Notified;
use tokio::sync::{mpsc, Notify, OwnedSemaphorePermit, Semaphore};
use tokio::task::AbortHandle;

/// 单条排队或处理中消息持有的进程级邮箱字节许可。
pub(crate) type MailboxPermit = OwnedSemaphorePermit;

/// 单个实体允许同时排队的远端入站调用上限，防止慢实体耗尽单条会话的传输层入站额度。
pub(crate) const REMOTE_CALLS_PER_ENTITY: usize = 4;

/// 定位进程内具体实体实例的复合键，由类型路由键 `kind` 与业务标识 `id` 组成。
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct ResidentKey {
    pub kind: u64,
    pub id: ResidentId,
}

/// 实体邮箱中的类型擦除信封。
pub(crate) type ResidentEnvelope = Box<dyn Any + Send>;

/// 排空关停信号：先置关停标记再撤销归属令牌，使忙碌中的 actor 将停用原因归类为 `Shutdown` 而非 `Relocated`。
#[derive(Default)]
pub(crate) struct ShutdownSignal {
    requested: AtomicBool,
    notify: Notify,
}

impl ShutdownSignal {
    pub(crate) fn request(&self, ownership: &OwnershipGuard) {
        self.requested.store(true, Ordering::Release);
        ownership.revoke();
        self.notify.notify_one();
    }

    pub(crate) fn requested(&self) -> bool {
        self.requested.load(Ordering::Acquire)
    }

    pub(crate) fn notified(&self) -> Notified<'_> {
        self.notify.notified()
    }
}

/// 本地已激活实体持有的信箱、控制信号、围栏值与容量信号量许可，随槽位移除自动归还配额。
pub(crate) struct ResidentSlot {
    pub inbox: mpsc::Sender<ResidentEnvelope>,
    pub shutdown: Arc<ShutdownSignal>,
    pub relocate: Arc<Notify>,
    pub ownership: Arc<OwnershipGuard>,
    pub fence: u64,
    pub key_digest: [u8; 16],
    pub verified_epoch: Arc<AtomicU64>,
    /// 实体任务启动后回填的取消句柄，供排空超时与停机阶段强制终止任务。
    pub abort: Arc<OnceLock<AbortHandle>>,
    remote_calls: Arc<Semaphore>,
    _instance: OwnedSemaphorePermit,
    _id_bytes: OwnedSemaphorePermit,
}

impl ResidentSlot {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        inbox: mpsc::Sender<ResidentEnvelope>,
        shutdown: Arc<ShutdownSignal>,
        relocate: Arc<Notify>,
        ownership: Arc<OwnershipGuard>,
        fence: u64,
        key_digest: [u8; 16],
        verified_epoch: u64,
        abort: Arc<OnceLock<AbortHandle>>,
        instance: OwnedSemaphorePermit,
        id_bytes: OwnedSemaphorePermit,
    ) -> Self {
        Self {
            inbox,
            shutdown,
            relocate,
            ownership,
            fence,
            key_digest,
            verified_epoch: Arc::new(AtomicU64::new(verified_epoch)),
            abort,
            remote_calls: Arc::new(Semaphore::new(REMOTE_CALLS_PER_ENTITY)),
            _instance: instance,
            _id_bytes: id_bytes,
        }
    }

    fn queued(&self) -> usize {
        self.inbox.max_capacity() - self.inbox.capacity()
    }

    pub(super) fn handle(&self) -> ResidentHandle {
        ResidentHandle {
            inbox: self.inbox.clone(),
            verified_epoch: self.verified_epoch.clone(),
            relocate: self.relocate.clone(),
            ownership: self.ownership.clone(),
            remote_calls: self.remote_calls.clone(),
        }
    }
}

impl super::ResidentTable {
    /// 汇总全部在册邮箱中已入队但尚未被 actor 取走的消息总数。
    pub fn mailbox_depth(&self) -> usize {
        self.shards
            .iter()
            .map(|shard| {
                shard
                    .read()
                    .values()
                    .map(ResidentSlot::queued)
                    .sum::<usize>()
            })
            .sum()
    }

    /// 非阻塞预留进程级邮箱字节配额；配额随消息信封持有至处理完毕或丢弃。
    pub fn reserve_mailbox_bytes(&self, charge: usize) -> Option<MailboxPermit> {
        let charge = u32::try_from(charge).unwrap_or(u32::MAX);
        self.mailbox_bytes
            .clone()
            .try_acquire_many_owned(charge)
            .ok()
    }

    /// 当前被排队与执行中消息占用的邮箱总字节数。
    pub fn mailbox_bytes_in_use(&self) -> usize {
        self.mailbox_bytes_limit
            .saturating_sub(self.mailbox_bytes.available_permits())
    }
}

/// 不持有分片锁的轻量实体操作句柄，供调用方投递消息、核验 `verified_epoch` 或通知实体让出归属。
#[derive(Clone)]
pub(crate) struct ResidentHandle {
    pub inbox: mpsc::Sender<ResidentEnvelope>,
    pub verified_epoch: Arc<AtomicU64>,
    pub relocate: Arc<Notify>,
    pub ownership: Arc<OwnershipGuard>,
    pub remote_calls: Arc<Semaphore>,
}

impl ResidentHandle {
    /// 先撤销归属令牌再发出让出通知，确保业务派生连接在进入 `deactivate` 前先行中止。
    pub(crate) fn yield_ownership(&self) {
        self.ownership.revoke();
        self.relocate.notify_one();
    }
}

/// 差分扫描抽样出的单条活跃实体摘要与让出通道。
pub(crate) struct ActiveEntry {
    pub key_digest: [u8; 16],
    pub relocate: Arc<Notify>,
    pub ownership: Arc<OwnershipGuard>,
}

impl ActiveEntry {
    pub(crate) fn yield_ownership(&self) {
        self.ownership.revoke();
        self.relocate.notify_one();
    }
}

/// 单次有界抽样结果；`completed` 为 `true` 表示本轮已完整扫完快照内的全部槽位。
pub(crate) struct SweepBatch {
    pub entries: Vec<ActiveEntry>,
    pub completed: bool,
}
