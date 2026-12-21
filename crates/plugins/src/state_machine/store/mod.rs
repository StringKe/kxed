//! 状态机存储适配器契约（[`StateMachineStore`]）及内置实现。

mod memory;
#[cfg(feature = "state-machine-redis")]
#[cfg_attr(docsrs, doc(cfg(feature = "state-machine-redis")))]
mod redis;
#[cfg(any(
    feature = "state-machine-sql",
    all(feature = "state-machine", feature = "seaorm")
))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(
        feature = "state-machine-sql",
        all(feature = "state-machine", feature = "seaorm")
    )))
)]
pub mod sql;

pub use memory::MemoryStateMachineStore;
#[cfg(feature = "state-machine-redis")]
#[cfg_attr(docsrs, doc(cfg(feature = "state-machine-redis")))]
pub use redis::RedisStateMachineStore;
#[cfg(any(
    feature = "state-machine-sql",
    all(feature = "state-machine", feature = "seaorm")
))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(
        feature = "state-machine-sql",
        all(feature = "state-machine", feature = "seaorm")
    )))
)]
pub use sql::SqlStateMachineStore;
#[cfg(all(
    any(
        feature = "state-machine-sql",
        all(feature = "state-machine", feature = "seaorm")
    ),
    feature = "seaorm-migration"
))]
#[cfg_attr(
    docsrs,
    doc(cfg(all(
        any(
            feature = "state-machine-sql",
            all(feature = "state-machine", feature = "seaorm")
        ),
        feature = "seaorm-migration"
    )))
)]
pub use sql::{state_machine_migrations, state_machine_migrations_with_tables};

use kxed_core::{AppErr, StatusCode};
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::pin::Pin;
use thiserror::Error;

/// Object-safe 异步存储返回类型，供运行时以 `Arc<dyn StateMachineStore>` 持有任意适配器。
pub type StoreFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// 存储适配器层错误类型。
#[non_exhaustive]
#[derive(Debug, Error)]
pub enum StoreError {
    /// 底层存储不可用或连接超时。
    #[error("state machine store unavailable: {0}")]
    Unavailable(String),

    /// 存储层数据编解码失败或记录损坏。
    #[error("state machine store corrupted data: {0}")]
    Corrupted(String),
}

impl From<StoreError> for AppErr {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::Unavailable(detail) => AppErr::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "state_machine_store_unavailable",
            )
            .with_detail("reason", detail),
            StoreError::Corrupted(detail) => AppErr::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "state_machine_store_corrupted",
            )
            .with_detail("reason", detail),
        }
    }
}

/// 持久化在存储层中的状态机实例快照。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineRecord {
    pub machine: String,
    pub entity_id: String,
    pub state: String,
    pub version: u64,
    pub data: serde_json::Value,
    pub created_at_unix_ms: i64,
    pub updated_at_unix_ms: i64,
}

/// 单次成功转移的审计记录。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransitionRecord {
    pub machine: String,
    pub entity_id: String,
    pub version: u64,
    pub from_state: String,
    pub to_state: String,
    pub event: String,
    pub actor: Option<String>,
    pub idempotency_key: Option<String>,
    pub metadata: serde_json::Value,
    pub data: serde_json::Value,
    pub occurred_at_unix_ms: i64,
}

/// 创建实例的结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CreateResult {
    Created(MachineRecord),
    AlreadyExists(MachineRecord),
}

/// 原子 CAS 提交请求。
#[derive(Clone, Debug)]
pub struct CommitRequest {
    pub expected_version: u64,
    pub next_record: MachineRecord,
    pub transition: TransitionRecord,
}

/// 原子 CAS 提交结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommitResult {
    /// 写入成功。
    Committed(MachineRecord),
    /// 命中幂等键，返回已存在的历史转移记录。
    IdempotentReplay(TransitionRecord),
    /// 实例不存在。
    NotFound,
    /// 乐观锁版本冲突，附带当前实际版本。
    VersionConflict { actual: u64 },
}

/// 转移历史查询条件（按版本号倒序返回，最新在前）。
#[derive(Clone, Debug)]
pub struct HistoryQuery {
    pub machine: String,
    pub entity_id: String,
    pub limit: usize,
    pub before_version: Option<u64>,
}

impl HistoryQuery {
    /// 构造默认历史查询条件。
    pub fn new(machine: impl Into<String>, entity_id: impl Into<String>, limit: usize) -> Self {
        Self {
            machine: machine.into(),
            entity_id: entity_id.into(),
            limit: limit.clamp(1, 1000),
            before_version: None,
        }
    }

    /// 游标分页：仅查询版本号小于 `version` 的历史记录。
    pub fn before_version(mut self, version: u64) -> Self {
        self.before_version = Some(version);
        self
    }
}

/// 状态机存储适配器契约；业务可实现此 trait 将状态直接映射到自有存储或业务表。
pub trait StateMachineStore: Send + Sync + 'static {
    /// 加载实例当前状态快照。
    fn load<'a>(
        &'a self,
        machine: &'a str,
        entity_id: &'a str,
    ) -> StoreFuture<'a, Result<Option<MachineRecord>, StoreError>>;

    /// 若实例不存在则原子创建，已存在时返回当前记录。
    fn create_if_absent<'a>(
        &'a self,
        record: &'a MachineRecord,
    ) -> StoreFuture<'a, Result<CreateResult, StoreError>>;

    /// 在同一原子边界内完成幂等检查、版本 CAS 更新与审计记录写入。
    fn compare_and_swap<'a>(
        &'a self,
        request: &'a CommitRequest,
    ) -> StoreFuture<'a, Result<CommitResult, StoreError>>;

    /// 查询实体的转移历史记录（按版本号倒序）。
    fn history<'a>(
        &'a self,
        query: &'a HistoryQuery,
    ) -> StoreFuture<'a, Result<Vec<TransitionRecord>, StoreError>>;

    /// 按幂等键查询历史转移记录。
    fn find_by_idempotency<'a>(
        &'a self,
        machine: &'a str,
        entity_id: &'a str,
        key: &'a str,
    ) -> StoreFuture<'a, Result<Option<TransitionRecord>, StoreError>>;
}

pub(crate) fn now_unix_ms() -> i64 {
    match kxed_core::clock::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(since) => kxed_utils::time::duration_ms_i64(since),
        Err(before) => -kxed_utils::time::duration_ms_i64(before.duration()),
    }
}
