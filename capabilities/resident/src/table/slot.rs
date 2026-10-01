//! 本机表里一条已激活记录的资源与句柄类型。与 `ResidentTable` 的索引/预算
//! 逻辑分开：这些类型同时被 actor、watch loop 与 inbound 持有，索引本身不是。

use crate::ownership::OwnershipGuard;
use crate::ResidentId;
use std::any::Any;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use tokio::sync::futures::Notified;
use tokio::sync::{mpsc, Notify, OwnedSemaphorePermit, Semaphore};
use tokio::task::AbortHandle;

/// 一条排队消息占用的进程级邮箱字节预算。
pub(crate) type MailboxPermit = OwnedSemaphorePermit;

/// 同一实体同时在等的远端 call 上限。远小于 Fabric 每 session 的 24 个入站 ask 额度，
/// 一个慢实体占不满它，同一 peer 发往其他实体的 call 不必排在它后面。
pub(crate) const REMOTE_CALLS_PER_ENTITY: usize = 4;

/// 表内定位一个实体的复合键；`kind` 来自 `Resident::KIND`，与业务 id 一起
/// 区分同一进程里挂载的不同 Resident 类型。
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct ResidentKey {
    pub kind: u16,
    pub id: ResidentId,
}

/// actor 邮箱里的类型擦除消息；实际类型由持有该 slot 的调用方与 actor 任务
/// 共同决定（都由同一个 `R::KIND` 钉住），downcast 失败即框架不变量被打破。
pub(crate) type ResidentEnvelope = Box<dyn Any + Send>;

/// drain 的关停请求。忙碌的 actor 回到 loop 顶部时先看到的是归属失效，
/// 只有先于撤销写入的标记能让它把这次停用归为 `Shutdown` 而不是 `Relocated`。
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

/// 一个已激活实体在本机的全部资源：邮箱、关停信号、归属凭证、fence 与容量凭
/// 证，随 `Drop` 归还。`key_digest` 与放置 HRW 共用同一次哈希，`verified_epoch`
/// 是 `locate_existing()` 的记忆化标记，`relocate` 是差分 pass 触发 `Relocated` 的信号。sweep 的轮转进度不在这里：它是整张表一份的迭代计划（见 `table/sweep.rs`）。
pub(crate) struct ResidentSlot {
    pub inbox: mpsc::Sender<ResidentEnvelope>,
    pub shutdown: Arc<ShutdownSignal>,
    pub relocate: Arc<Notify>,
    pub ownership: Arc<OwnershipGuard>,
    pub fence: u64,
    pub key_digest: [u8; 16],
    pub verified_epoch: Arc<AtomicU64>,
    /// actor task 的取消句柄。预算耗尽时 drain/shutdown 必须真的取消 future 并
    /// join，否则业务状态是被进程退出丢弃而不是析构；`OnceLock` 是因为 slot 要
    /// 先提交、释放分片锁之后才 spawn，句柄只能在那之后回填。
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
    /// 全部在册 mailbox 里已投递、actor 还没取走的消息数；读时按 slot 求和，热路径不维护计数。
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

    /// 预留进程级邮箱字节预算；许可证随 envelope 持有到它被处理或丢弃。单实体
    /// 深度上限乘实例数不能约束总内存，预算不足时立即失败，调用方按 `Busy` 处理。
    pub fn reserve_mailbox_bytes(&self, charge: usize) -> Option<MailboxPermit> {
        let charge = u32::try_from(charge).unwrap_or(u32::MAX);
        self.mailbox_bytes
            .clone()
            .try_acquire_many_owned(charge)
            .ok()
    }

    /// 当前被排队与处理中消息占用的邮箱字节数。
    pub fn mailbox_bytes_in_use(&self) -> usize {
        self.mailbox_bytes_limit
            .saturating_sub(self.mailbox_bytes.available_permits())
    }
}

/// 一个已存在实体的把手快照，供调用方在不持有分片锁的情况下投递消息、做
/// `verified_epoch` 记忆化，以及（`relocate`）触发一次 `Relocated` 停
/// 用——`accept_release` 用它把不再是 owner 但仍有 slot 的实体推向 Yielding。
#[derive(Clone)]
pub(crate) struct ResidentHandle {
    pub inbox: mpsc::Sender<ResidentEnvelope>,
    pub verified_epoch: Arc<AtomicU64>,
    pub relocate: Arc<Notify>,
    pub ownership: Arc<OwnershipGuard>,
    pub remote_calls: Arc<Semaphore>,
}

impl ResidentHandle {
    /// 让出归属的唯一正确顺序：先撤销归属凭证，再通知 actor 停用。反过来会让
    /// 业务在 `deactivate` 已经开始之后才看到失效信号，失去「先断连再收尾」。
    pub(crate) fn yield_ownership(&self) {
        self.ownership.revoke();
        self.relocate.notify_one();
    }
}

/// watch loop 差分 pass 采样到的一条已激活记录；只携带 sweep 需要的三样东
/// 西，不携带 `ResidentKey`——sweep 只需要判断「还归不归我」与「怎么通知它」。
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

/// 一次有界采样的结果。`completed` 为真表示本轮已经把快照里的全部 slot 采过
/// 一遍，watch loop 据此决定下一个 tick 是否继续轮转——只扫一轮 256 条就停会
/// 把「超过 256 个实体」的节点留下大量陈旧 slot。
pub(crate) struct SweepBatch {
    pub entries: Vec<ActiveEntry>,
    pub completed: bool,
}
