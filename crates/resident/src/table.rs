//! 本机 `ResidentTable`：32 分片索引 + 实例/字节预算 + 类型擦除邮箱。N=1
//! 没有跨进程放置表，这里只维护「我现在托管哪些实体」的本机索引；分片函数
//! 复用 `kxed_fabric::placement::key_digest`，与后续 phase 的 HRW 共用同一次哈希。

use crate::ResidentId;
use kxed_fabric::placement::key_digest;
use parking_lot::RwLock;
use std::any::Any;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::sync::{mpsc, Notify, OwnedSemaphorePermit, Semaphore};

pub(crate) const RESIDENT_SHARDS: usize = 32;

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

/// 一个已激活实体在本机的全部资源：邮箱、关停信号、fence 与容量凭证。
/// `_instance` / `_id_bytes` 用 RAII 持有容量许可证，slot 被移除时随
/// `Drop` 一并归还。设计 §5 的 `yielding` 接管门控属于下一 phase 的跨节点场景，这里不先声明一个永远不会被翻转的字段。
pub(crate) struct ResidentSlot {
    pub inbox: mpsc::Sender<ResidentEnvelope>,
    pub shutdown: Arc<Notify>,
    pub fence: u64,
    _instance: OwnedSemaphorePermit,
    _id_bytes: OwnedSemaphorePermit,
}

impl ResidentSlot {
    pub fn new(
        inbox: mpsc::Sender<ResidentEnvelope>,
        shutdown: Arc<Notify>,
        fence: u64,
        instance: OwnedSemaphorePermit,
        id_bytes: OwnedSemaphorePermit,
    ) -> Self {
        Self {
            inbox,
            shutdown,
            fence,
            _instance: instance,
            _id_bytes: id_bytes,
        }
    }
}

/// 一个已存在实体的把手快照，供调用方在不持有分片锁的情况下投递消息。
#[derive(Clone)]
pub(crate) struct ResidentHandle {
    pub inbox: mpsc::Sender<ResidentEnvelope>,
}

/// 容量耗尽时的拒绝原因；细分到具体预算，供 metrics 与错误映射复用。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReserveError {
    Instances,
    IdBytes,
}

pub(crate) struct ResidentTable {
    shards: [RwLock<HashMap<ResidentKey, ResidentSlot>>; RESIDENT_SHARDS],
    instances: Arc<Semaphore>,
    id_bytes: Arc<Semaphore>,
    active: AtomicUsize,
}

impl ResidentTable {
    pub fn new(instance_limit: usize, id_byte_limit: usize) -> Self {
        Self {
            shards: std::array::from_fn(|_| RwLock::new(HashMap::new())),
            instances: Arc::new(Semaphore::new(instance_limit)),
            id_bytes: Arc::new(Semaphore::new(id_byte_limit)),
            active: AtomicUsize::new(0),
        }
    }

    pub fn active(&self) -> usize {
        self.active.load(Ordering::Relaxed)
    }

    /// 把 `(namespace, id)` 派生成分片键与放置 key digest；调用方把返回的
    /// digest 原样传给 `get` / `insert` / `remove`，避免同一次调用重复哈希。
    pub fn digest_of(namespace: &str, id: &str) -> [u8; 16] {
        key_digest(namespace, id)
    }

    fn shard_index(digest: &[u8; 16]) -> usize {
        let mut prefix = [0u8; 8];
        prefix.copy_from_slice(&digest[..8]);
        (u64::from_be_bytes(prefix) % RESIDENT_SHARDS as u64) as usize
    }

    pub fn get(&self, key: &ResidentKey, digest: &[u8; 16]) -> Option<ResidentHandle> {
        let shard = self.shards[Self::shard_index(digest)].read();
        shard.get(key).map(|slot| ResidentHandle {
            inbox: slot.inbox.clone(),
        })
    }

    /// 尝试预留一个实例名额与该 id 的字节预算；容量耗尽时立即失败，不排队
    /// 等待——`Busy` 对调用方必须是即时可重试的信号，不是隐性阻塞。
    pub fn try_reserve(
        &self,
        id_bytes: usize,
    ) -> Result<(OwnedSemaphorePermit, OwnedSemaphorePermit), ReserveError> {
        let instance = self
            .instances
            .clone()
            .try_acquire_owned()
            .map_err(|_| ReserveError::Instances)?;
        let bytes = u32::try_from(id_bytes).unwrap_or(u32::MAX);
        let id_bytes = self
            .id_bytes
            .clone()
            .try_acquire_many_owned(bytes)
            .map_err(|_| ReserveError::IdBytes)?;
        Ok((instance, id_bytes))
    }

    /// 在持有写锁期间完成「再检查一次是否已存在，否则插入」，避免并发冷激活
    /// 为同一个 id 竞态出两个 actor：并发调用方要么复用刚插入的 slot，要么
    /// 各自拿到不同的容量许可证后把多余的一份还给信号量。
    pub fn insert_if_absent(
        &self,
        key: ResidentKey,
        digest: &[u8; 16],
        make_slot: impl FnOnce() -> ResidentSlot,
    ) -> ResidentHandle {
        let mut shard = self.shards[Self::shard_index(digest)].write();
        if let Some(existing) = shard.get(&key) {
            return ResidentHandle {
                inbox: existing.inbox.clone(),
            };
        }
        let slot = make_slot();
        let handle = ResidentHandle {
            inbox: slot.inbox.clone(),
        };
        shard.insert(key, slot);
        drop(shard);
        self.active.fetch_add(1, Ordering::Relaxed);
        handle
    }

    /// actor 完成 Deactivating 后自摘：只有 fence 仍匹配时才移除，防止一个
    /// 已经被新激活替换的旧 slot 误删新 slot（本 slice 不会发生，因为冷激活
    /// 只在 slot 缺席时发生，但保持这条检查让语义在下一 phase 仍然成立）。
    pub fn remove_if_fence_matches(&self, key: &ResidentKey, digest: &[u8; 16], fence: u64) {
        let mut shard = self.shards[Self::shard_index(digest)].write();
        if shard.get(key).is_some_and(|slot| slot.fence == fence) {
            shard.remove(key);
            drop(shard);
            self.active.fetch_sub(1, Ordering::Relaxed);
        }
    }

    /// 通知全部在册 slot 关停；实际停用由各自的 actor 任务异步完成并自摘，
    /// 这里只广播信号，不等待、不阻塞调用方。
    pub fn notify_shutdown_all(&self) {
        for shard in &self.shards {
            for slot in shard.read().values() {
                slot.shutdown.notify_one();
            }
        }
    }
}
