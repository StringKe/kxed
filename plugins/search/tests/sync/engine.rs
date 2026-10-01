//! 包装 `MemoryEngine` 的故障注入引擎：按脚本对指定 key 返回 Retryable 或 Failed，
//! 对整批返回 Unavailable 或永久挂起，并记录每个到达内存引擎的写入。

use kxed_plugin_search::{
    Engine, EngineCaps, IndexOp, IndexSchema, IndexWriter, MemoryEngine, OpOutcome, Scope,
    SearchEngine, SearchError, SearchHits, SearchRequest,
};
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};
use tokio::sync::Notify;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyFault {
    Retryable,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchFault {
    Unavailable,
    Hang,
    /// 到达时通知 `paused`，等 `resume` 后照常写入。
    Pause,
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
    pub outcome: OpOutcome,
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
    echo_target: Mutex<bool>,
    drops: Mutex<Vec<String>>,
    rejected: Mutex<HashSet<String>>,
    missing_unavailable: Mutex<bool>,
    ensure_hold: Mutex<Option<Hold>>,
    ensured: Mutex<Vec<String>>,
    swap_hold: Mutex<Option<Hold>>,
    flush_hold: Mutex<Option<Hold>>,
    unversioned: Mutex<bool>,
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

    pub fn batch_sizes(&self) -> Vec<usize> {
        lock(&self.inner.batch_sizes).clone()
    }

    pub fn writes(&self) -> Vec<Write> {
        lock(&self.inner.writes).clone()
    }

    pub fn applied(&self, key: &str) -> Vec<Write> {
        self.writes()
            .into_iter()
            .filter(|write| write.key == key && write.outcome == OpOutcome::Applied)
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
    fn caps(&self) -> EngineCaps {
        let mut caps = self.inner.memory.caps();
        if let Some(docs) = *lock(&self.inner.max_batch_docs) {
            caps.max_batch_docs = docs;
        }
        if let Some(bytes) = *lock(&self.inner.max_batch_bytes) {
            caps.max_batch_bytes = bytes;
        }
        caps.external_versions &= !*lock(&self.inner.unversioned);
        caps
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

impl IndexWriter for FaultEngine {
    async fn ensure_index(&self, schema: &IndexSchema) -> Result<(), SearchError> {
        self.hold(&self.inner.ensure_hold).await?;
        lock(&self.inner.ensured).push(schema.index().to_owned());
        self.inner.memory.ensure_index(schema).await
    }

    async fn upsert(
        &self,
        index: &str,
        key: &str,
        version: u64,
        document: Value,
    ) -> Result<OpOutcome, SearchError> {
        let op = IndexOp::Upsert {
            key: key.to_owned(),
            version,
            document,
        };
        Ok(self.upsert_batch(index, vec![op]).await?.remove(0))
    }

    async fn delete(&self, index: &str, key: &str, version: u64) -> Result<OpOutcome, SearchError> {
        let op = IndexOp::Delete {
            key: key.to_owned(),
            version,
        };
        Ok(self.upsert_batch(index, vec![op]).await?.remove(0))
    }

    async fn upsert_batch(
        &self,
        index: &str,
        ops: Vec<IndexOp>,
    ) -> Result<Vec<OpOutcome>, SearchError> {
        let fault = lock(&self.inner.batch_faults).pop_front();
        match fault {
            Some(BatchFault::Unavailable) => return Err(SearchError::Unavailable),
            Some(BatchFault::Hang) => std::future::pending::<()>().await,
            Some(BatchFault::Pause) => {
                self.inner.entered.notify_one();
                self.inner.resume.notified().await;
            }
            None => {}
        }
        let missing_unavailable = *lock(&self.inner.missing_unavailable);
        if missing_unavailable && self.inner.memory.flush(index).await.is_err() {
            return Err(SearchError::Unavailable);
        }
        lock(&self.inner.batch_sizes).push(ops.len());
        if lock(&self.inner.rejected).contains(index) {
            let rejected = OpOutcome::Failed("scripted index rejection".to_owned());
            return Ok(vec![rejected; ops.len()]);
        }
        let mut outcomes = Vec::with_capacity(ops.len());
        for op in ops {
            let (key, version, delete) = match &op {
                IndexOp::Upsert { key, version, .. } => (key.clone(), *version, false),
                IndexOp::Delete { key, version } => (key.clone(), *version, true),
            };
            let outcome = match self.key_fault(&key) {
                Some(KeyFault::Retryable) => OpOutcome::Retryable("scripted retryable".to_owned()),
                Some(KeyFault::Failed) => OpOutcome::Failed("scripted failure".to_owned()),
                None => {
                    let written = self.inner.memory.upsert_batch(index, vec![op]).await?;
                    let outcome = written.into_iter().next().expect("one outcome per op");
                    lock(&self.inner.writes).push(Write {
                        index: index.to_owned(),
                        key,
                        version,
                        delete,
                        outcome: outcome.clone(),
                    });
                    outcome
                }
            };
            outcomes.push(outcome);
        }
        Ok(outcomes)
    }

    async fn flush(&self, index: &str) -> Result<(), SearchError> {
        self.hold(&self.inner.flush_hold).await?;
        self.inner.memory.flush(index).await
    }

    /// 丢失回包时切换已经生效；`echo_target` 时按 Typesense 旧行为把别名当前指向当作旧索引返回。
    async fn swap_alias(&self, alias: &str, physical: &str) -> Result<Option<String>, SearchError> {
        self.hold(&self.inner.swap_hold).await?;
        let before = self.inner.memory.alias_target(alias).await?;
        let swapped = self.inner.memory.swap_alias(alias, physical).await?;
        if std::mem::take(&mut *lock(&self.inner.lose_swap_reply)) {
            return Err(SearchError::Unavailable);
        }
        Ok(if *lock(&self.inner.echo_target) {
            before
        } else {
            swapped
        })
    }

    async fn alias_target(&self, alias: &str) -> Result<Option<String>, SearchError> {
        self.inner.memory.alias_target(alias).await
    }

    async fn drop_index(&self, index: &str) -> Result<(), SearchError> {
        lock(&self.inner.drops).push(index.to_owned());
        self.inner.memory.drop_index(index).await
    }
}
