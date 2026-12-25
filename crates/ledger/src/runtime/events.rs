//! 复式账本关键领域事件定义与无反向依赖事件发射预留点（供接入 `EventEmitter` 或业务审计监听）。

use std::panic::{AssertUnwindSafe, catch_unwind};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// 账本批提交落盘成功事件载荷（仅包含脱敏摘要与提交序号，不含外部凭据）。
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(default)]
pub struct LedgerBatchCommittedEvent {
    pub group_id: String,
    pub commit_seq: u64,
    pub fence: u64,
    pub timestamp_ms: u64,
    pub accounts_count: usize,
    #[serde(with = "u128_vec_as_strings")]
    pub committed_transfer_ids: Vec<u128>,
    pub tombstones_count: usize,
    pub refund_deltas_count: usize,
    pub resolved_pendings_count: usize,
}

/// 账本分片检查点快照持久化成功事件载荷。
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(default)]
pub struct LedgerSnapshotSavedEvent {
    pub group_id: String,
    pub commit_seq: u64,
    pub fence: u64,
    pub timestamp_ms: u64,
    pub accounts_count: usize,
    pub transfers_count: usize,
}

/// 复式账本运行时对外发射的关键领域事件。
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LedgerDomainEvent {
    BatchCommitted(LedgerBatchCommittedEvent),
    SnapshotSaved(LedgerSnapshotSavedEvent),
}

impl LedgerDomainEvent {
    /// 返回稳定事件名，便于桥接统一事件总线或领域事件 Outbox。
    pub fn event_name(&self) -> &'static str {
        match self {
            Self::BatchCommitted(_) => "ledger.batch.committed",
            Self::SnapshotSaved(_) => "ledger.snapshot.saved",
        }
    }

    /// 返回事件所属账本分片标识。
    pub fn group_id(&self) -> &str {
        match self {
            Self::BatchCommitted(event) => &event.group_id,
            Self::SnapshotSaved(event) => &event.group_id,
        }
    }

    /// 返回事件对应的分片提交序号。
    pub fn commit_seq(&self) -> u64 {
        match self {
            Self::BatchCommitted(event) => event.commit_seq,
            Self::SnapshotSaved(event) => event.commit_seq,
        }
    }
}

/// 复式账本关键事件接收槽（用于桥接全局 `EventEmitter`、审计或业务监听，实现不应阻塞提交热路径）。
pub trait LedgerEventSink: Send + Sync + 'static {
    fn on_event(&self, event: LedgerDomainEvent);
}

/// 默认空事件接收槽，零额外开销。
#[derive(Clone, Copy, Debug, Default)]
pub struct NoopLedgerEventSink;

impl LedgerEventSink for NoopLedgerEventSink {
    fn on_event(&self, _event: LedgerDomainEvent) {}
}

pub(super) fn dispatch_event(sink: &dyn LedgerEventSink, event: LedgerDomainEvent) {
    let name = event.event_name();
    let group_id = event.group_id().to_owned();
    let commit_seq = event.commit_seq();
    if catch_unwind(AssertUnwindSafe(|| sink.on_event(event))).is_err() {
        tracing::warn!(
            event = name,
            group_id = %group_id,
            commit_seq,
            "ledger event sink panicked; ignored to preserve commit path"
        );
    }
}

mod u128_vec_as_strings {
    use super::{Deserialize, Deserializer, Serialize, Serializer};

    pub(super) fn serialize<S: Serializer>(
        values: &[u128],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let strings: Vec<String> = values.iter().map(u128::to_string).collect();
        strings.serialize(serializer)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<u128>, D::Error> {
        let raw = Vec::<String>::deserialize(deserializer)?;
        raw.into_iter()
            .map(|text| text.parse::<u128>().map_err(serde::de::Error::custom))
            .collect()
    }
}
