//! 包装 `MemoryEngine` 的故障注入引擎：按脚本对指定 key 返回 Retryable、Failed 或 Unavailable，
//! 对整批或指定索引返回 Unavailable 或永久挂起，并记录每个到达内存引擎的写入。

mod writer;

use kxed_plugin_search::{
    Engine, EngineCapabilities, IndexSchema, IndexWriter, MemoryEngine, OperationOutcome, Scope,
    SearchEngine, SearchError, SearchHits, SearchRequest,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};
use tokio::sync::Notify;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyFault {
    Retryable,
    Failed,
    /// 与 Elasticsearch bulk 中单条 `429` 一样按条回 `OperationOutcome::Unavailable`。
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchFault {
    Unavailable,
    Hang,
    /// 到达时通知 `paused`，等 `resume` 后照常写入。
    Pause,
    /// 到达时通知 `paused`，等 `resume` 后整批返回 Unavailable。
    PauseUnavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hold {
    Pause,
    Fail,
}

/// 到达内存引擎的一次写入。`version` 即 relay 或导入给出的版本号。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Write {
    pub index: String,
    pub key: String,
    pub version: u64,
    pub delete: bool,
    pub outcome: OperationOutcome,
}

#[derive(Default)]
struct Inner {
    memory: MemoryEngine,
    key_faults: Mutex<HashMap<String, (KeyFault, u32)>>,
    batch_faults: Mutex<VecDeque<BatchFault>>,
    writes: Mutex<Vec<Write>>,
    batch_sizes: Mutex<Vec<usize>>,
    max_batch_docs: Mutex<Option<u32>>,
    max_batch_bytes: Mutex<Option<u64>>,
    lose_swap_reply: Mutex<bool>,
    unsupported_swap: Mutex<bool>,
    echo_target: Mutex<bool>,
    drops: Mutex<Vec<String>>,
    rejected: Mutex<HashSet<String>>,
    unreachable: Mutex<HashSet<String>>,
    missing_unavailable: Mutex<bool>,
    ensure_hold: Mutex<Option<Hold>>,
    ensured: Mutex<Vec<String>>,
    swap_hold: Mutex<Option<Hold>>,
    flush_hold: Mutex<Option<Hold>>,
    drop_hold: Mutex<Option<Hold>>,
    unversioned: Mutex<bool>,
    arrivals: Mutex<u64>,
    /// 进入 `BatchFault::Hang` 的写入数与其中已被调用方丢弃的数。
    hangs: Mutex<(usize, usize)>,
    entered: Notify,
    resume: Notify,
}

#[derive(Clone, Default)]
pub struct FaultEngine {
    inner: Arc<Inner>,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl FaultEngine {
    pub fn fail_key(&self, key: &str, fault: KeyFault, times: u32) {
        lock(&self.inner.key_faults).insert(key.to_owned(), (fault, times));
    }

    pub fn fail_batches(&self, fault: BatchFault, times: usize) {
        let mut faults = lock(&self.inner.batch_faults);
        faults.extend(std::iter::repeat_n(fault, times));
    }

    pub fn clear_batch_faults(&self) {
        lock(&self.inner.batch_faults).clear();
    }

    /// 此后写入 `index` 整批返回 `Unavailable`，其他索引照常写入。
    pub fn unreachable_index(&self, index: &str) {
        lock(&self.inner.unreachable).insert(index.to_owned());
    }

    pub fn limit_batch_docs(&self, docs: u32) {
        *lock(&self.inner.max_batch_docs) = Some(docs);
    }

    pub fn limit_batch_bytes(&self, bytes: u64) {
        *lock(&self.inner.max_batch_bytes) = Some(bytes);
    }

    /// 下一次别名切换生效后返回 `Unavailable`，模拟回包丢失。
    pub fn lose_next_swap_reply(&self) {
        *lock(&self.inner.lose_swap_reply) = true;
    }

    /// 此后 `swap_alias` 返回 `Unsupported`，模拟不能切换别名的引擎。
    pub fn unsupported_swap(&self) {
        *lock(&self.inner.unsupported_swap) = true;
    }

    /// 此后写入 `index` 的每一条都返回 `Failed`，模拟被删除或映射不兼容的重建目标。
    pub fn reject_index(&self, index: &str) {
        lock(&self.inner.rejected).insert(index.to_owned());
    }

    pub fn echo_alias_target(&self) {
        *lock(&self.inner.echo_target) = true;
    }

    /// 此后写入不存在的索引整批返回 `Unavailable`，与 Typesense、ClickHouse 的缺失索引分类一致。
    pub fn missing_is_unavailable(&self) {
        *lock(&self.inner.missing_unavailable) = true;
    }

    /// 下一次 `ensure_index` 到达时通知 `paused`，等 `resume` 后照常执行；relay 在领取之后、回表之前调用它。
    pub fn pause_next_ensure(&self) {
        *lock(&self.inner.ensure_hold) = Some(Hold::Pause);
    }

    pub fn fail_next_ensure(&self) {
        *lock(&self.inner.ensure_hold) = Some(Hold::Fail);
    }

    /// 下一次 `swap_alias` 到达时通知 `paused`，等 `resume` 后照常切换。
    pub fn pause_next_swap(&self) {
        *lock(&self.inner.swap_hold) = Some(Hold::Pause);
    }

    pub fn fail_next_flush(&self) {
        *lock(&self.inner.flush_hold) = Some(Hold::Fail);
    }

    pub fn pause_next_flush(&self) {
        *lock(&self.inner.flush_hold) = Some(Hold::Pause);
    }

    /// 下一次 `drop_index` 到达时通知 `paused`，等 `resume` 后才记录并删除。
    pub fn pause_next_drop(&self) {
        *lock(&self.inner.drop_hold) = Some(Hold::Pause);
    }

    /// 此后声明 `external_versions = false`，与 Typesense、Meilisearch 一样不按版本拒绝旧写入。
    pub fn without_external_versions(&self) {
        *lock(&self.inner.unversioned) = true;
    }

    /// 调用过 `ensure_index` 的不同索引名，按名字排序。
    pub fn ensured(&self) -> Vec<String> {
        let mut names = lock(&self.inner.ensured).clone();
        names.sort();
        names.dedup();
        names
    }

    pub async fn paused(&self) {
        self.inner.entered.notified().await;
    }

    pub fn resume(&self) {
        self.inner.resume.notify_one();
    }

    /// 别名指向或同名索引；两者都不存在时为 `None`。
    pub async fn served(&self, alias: &str) -> Option<String> {
        self.inner.memory.alias_target(alias).await.unwrap()
    }

    pub fn drops(&self) -> Vec<String> {
        lock(&self.inner.drops).clone()
    }

    /// 已经卡在引擎里的写入个数。
    pub fn entered_hangs(&self) -> usize {
        lock(&self.inner.hangs).0
    }

    /// 卡住的写入里已被调用方丢弃（本轮截止、停止或取消）的个数。
    pub fn abandoned_hangs(&self) -> usize {
        lock(&self.inner.hangs).1
    }

    pub fn batch_sizes(&self) -> Vec<usize> {
        lock(&self.inner.batch_sizes).clone()
    }

    pub fn writes(&self) -> Vec<Write> {
        lock(&self.inner.writes).clone()
    }

    pub fn applied(&self, key: &str) -> Vec<Write> {
        self.writes()
            .into_iter()
            .filter(|write| write.key == key && write.outcome == OperationOutcome::Applied)
            .collect()
    }

    /// 通过别名或物理名检索全部 key，按 key 排序。
    pub async fn keys(&self, schema: &IndexSchema) -> Vec<String> {
        let request = SearchRequest::new(Scope::global()).page(0, 1_000);
        let mut keys = self
            .inner
            .memory
            .search(schema, &request)
            .await
            .unwrap()
            .keys;
        keys.sort();
        keys
    }

    async fn hold(&self, slot: &Mutex<Option<Hold>>) -> Result<(), SearchError> {
        let hold = lock(slot).take();
        if hold == Some(Hold::Fail) {
            return Err(SearchError::Unavailable);
        }
        if hold == Some(Hold::Pause) {
            self.inner.entered.notify_one();
            self.inner.resume.notified().await;
        }
        Ok(())
    }

    fn key_fault(&self, key: &str) -> Option<KeyFault> {
        let mut faults = lock(&self.inner.key_faults);
        let (fault, remaining) = faults.get_mut(key)?;
        if *remaining == 0 {
            return None;
        }
        *remaining -= 1;
        Some(*fault)
    }
}

impl Engine for FaultEngine {
    fn capabilities(&self) -> EngineCapabilities {
        let mut capabilities = self.inner.memory.capabilities();
        if let Some(docs) = *lock(&self.inner.max_batch_docs) {
            capabilities.max_batch_docs = docs;
        }
        if let Some(bytes) = *lock(&self.inner.max_batch_bytes) {
            capabilities.max_batch_bytes = bytes;
        }
        capabilities.external_versions &= !*lock(&self.inner.unversioned);
        capabilities
    }
}

impl SearchEngine for FaultEngine {
    async fn search(
        &self,
        schema: &IndexSchema,
        request: &SearchRequest,
    ) -> Result<SearchHits, SearchError> {
        self.inner.memory.search(schema, request).await
    }
}
