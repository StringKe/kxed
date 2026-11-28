pub mod memory;
pub mod wal;

use crate::consensus::error::ConsensusError;
use crate::consensus::types::{LogEntry, LogId, LogIndex, NodeId, Snapshot, Term};
use serde::{Deserialize, Serialize};

pub use memory::MemoryLogStore;
pub use wal::FileWalLogStore;

/// 持久化任期与投票状态（必须在发送投票响应或发起选举前落盘）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoteState {
    pub current_term: Term,
    pub voted_for: Option<NodeId>,
}

impl VoteState {
    pub const fn new(current_term: Term, voted_for: Option<NodeId>) -> Self {
        Self {
            current_term,
            voted_for,
        }
    }
}

/// 持久化日志、任期投票与快照存储抽象。
/// 修改操作返回 `Ok(())` 时须满足持久性契约（磁盘实现已完成 `sync_data`），崩溃恢复后日志连续且投票不倒退。
pub trait LogStore: Send + Sync + 'static {
    /// 持久化当前任期与投票对象。
    fn save_vote(&self, vote: VoteState) -> Result<(), ConsensusError>;

    /// 读取最后一次持久化的任期与投票对象。
    fn read_vote(&self) -> Result<VoteState, ConsensusError>;

    /// 批量顺序追加日志条目（要求条目索引严格递增且连续）。
    fn append_batch(&self, entries: &[LogEntry]) -> Result<(), ConsensusError>;

    /// 读取 `[start, end_exclusive)` 范围内的日志条目。
    fn read_range(
        &self,
        start: LogIndex,
        end_exclusive: LogIndex,
    ) -> Result<Vec<LogEntry>, ConsensusError>;

    /// 返回当前最后一条日志（若日志全被快照清理则返回已清理边界）的 `(term, index)`。
    fn last_log_id(&self) -> Result<LogId, ConsensusError>;

    /// 返回当前仍在日志存储中的首条日志索引；若当前无活跃日志条目则返回 `last_log_id.index + 1`。
    fn first_log_index(&self) -> Result<LogIndex, ConsensusError>;

    /// 查询指定日志索引对应的任期（包括已被快照清理的边界索引 `purged_index`）。
    fn entry_term(&self, index: LogIndex) -> Result<Option<Term>, ConsensusError>;

    /// 从 `from_index`（含）起截断后续冲突日志条目。
    fn truncate_from(&self, from_index: LogIndex) -> Result<(), ConsensusError>;

    /// 清理 `<= up_to_index` 的已快照前缀日志，记录清理边界 `(up_to_term, up_to_index)`。
    fn purge_up_to(&self, up_to_index: LogIndex, up_to_term: Term) -> Result<(), ConsensusError>;

    /// 原子保存最新快照。
    fn save_snapshot(&self, snapshot: &Snapshot) -> Result<(), ConsensusError>;

    /// 读取最新保存的快照（若无则返回 `Ok(None)`）。
    fn load_snapshot(&self) -> Result<Option<Snapshot>, ConsensusError>;

    /// 显式刷盘（关闭阶段调用）。
    fn flush(&self) -> Result<(), ConsensusError> {
        Ok(())
    }
}

/// 公开的 `LogStore` 契约测试套件，供任何自定义存储实现验证投票、批量写入、截断、清理与快照语义。
pub mod log_store_contract_tests {
    use super::{LogStore, VoteState};
    use crate::consensus::types::{ClientRequestId, LogEntry, LogId, Snapshot};

    /// 对任意 `LogStore` 实现运行完整的单实例语义契约测试。
    pub fn run_all<F, S>(mut make_store: F)
    where
        F: FnMut() -> S,
        S: LogStore,
    {
        test_vote_roundtrip(&make_store());
        test_append_and_read_range(&make_store());
        test_truncate_and_overwrite(&make_store());
        test_purge_and_boundaries(&make_store());
        test_snapshot_roundtrip(&make_store());
    }

    /// 对支持重启恢复的持久化 `LogStore` 运行跨重启持久性契约测试。
    pub fn run_persistence<F, S>(mut reopen_store: F)
    where
        F: FnMut() -> S,
        S: LogStore,
    {
        {
            let store = reopen_store();
            store.save_vote(VoteState::new(3, Some(2))).unwrap();
            let batch = vec![
                LogEntry::normal(1, 1, b"cmd-1".to_vec(), Some(ClientRequestId::new(7, 1))),
                LogEntry::normal(2, 2, b"cmd-2".to_vec(), None),
                LogEntry::normal(3, 3, b"cmd-3".to_vec(), None),
            ];
            store.append_batch(&batch).unwrap();
            store.truncate_from(3).unwrap();
            store
                .append_batch(&[LogEntry::normal(3, 4, b"cmd-3-new".to_vec(), None)])
                .unwrap();
            let snap = Snapshot::build(2, 2, b"snap-at-2".to_vec());
            store.save_snapshot(&snap).unwrap();
            store.purge_up_to(2, 2).unwrap();
            store.flush().unwrap();
        }

        let reopened = reopen_store();
        assert_eq!(reopened.read_vote().unwrap(), VoteState::new(3, Some(2)));
        assert_eq!(reopened.last_log_id().unwrap(), LogId::new(4, 3));
        assert_eq!(reopened.first_log_index().unwrap(), 3);
        assert_eq!(reopened.entry_term(2).unwrap(), Some(2));
        assert_eq!(reopened.entry_term(3).unwrap(), Some(4));
        let remaining = reopened.read_range(3, 4).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].term, 4);
        let snap = reopened
            .load_snapshot()
            .unwrap()
            .expect("snapshot persisted");
        assert!(snap.is_valid());
        assert_eq!(snap.meta.last_included_index, 2);
        assert_eq!(snap.data, b"snap-at-2");
    }

    pub fn test_vote_roundtrip<S: LogStore>(store: &S) {
        assert_eq!(store.read_vote().unwrap(), VoteState::default());
        store.save_vote(VoteState::new(1, Some(1))).unwrap();
        assert_eq!(store.read_vote().unwrap(), VoteState::new(1, Some(1)));
        store.save_vote(VoteState::new(5, None)).unwrap();
        assert_eq!(store.read_vote().unwrap(), VoteState::new(5, None));
    }

    pub fn test_append_and_read_range<S: LogStore>(store: &S) {
        assert_eq!(store.last_log_id().unwrap(), LogId::ZERO);
        assert_eq!(store.first_log_index().unwrap(), 1);
        assert_eq!(store.entry_term(0).unwrap(), Some(0));
        assert_eq!(store.entry_term(1).unwrap(), None);

        let batch = vec![
            LogEntry::blank(1, 1),
            LogEntry::normal(2, 1, b"a".to_vec(), None),
            LogEntry::normal(3, 2, b"b".to_vec(), Some(ClientRequestId::new(1, 1))),
        ];
        store.append_batch(&batch).unwrap();

        assert_eq!(store.last_log_id().unwrap(), LogId::new(2, 3));
        assert_eq!(store.first_log_index().unwrap(), 1);
        assert_eq!(store.entry_term(1).unwrap(), Some(1));
        assert_eq!(store.entry_term(3).unwrap(), Some(2));

        let range = store.read_range(1, 4).unwrap();
        assert_eq!(range, batch);
        let sub = store.read_range(2, 3).unwrap();
        assert_eq!(sub.len(), 1);
        assert_eq!(sub[0].index, 2);
        assert!(store.read_range(4, 10).unwrap().is_empty());
    }

    pub fn test_truncate_and_overwrite<S: LogStore>(store: &S) {
        let batch = vec![
            LogEntry::normal(1, 1, b"v1".to_vec(), None),
            LogEntry::normal(2, 1, b"v2".to_vec(), None),
            LogEntry::normal(3, 1, b"v3".to_vec(), None),
        ];
        store.append_batch(&batch).unwrap();

        store.truncate_from(2).unwrap();
        assert_eq!(store.last_log_id().unwrap(), LogId::new(1, 1));
        assert_eq!(store.entry_term(2).unwrap(), None);

        store
            .append_batch(&[
                LogEntry::normal(2, 2, b"v2-t2".to_vec(), None),
                LogEntry::normal(3, 2, b"v3-t2".to_vec(), None),
            ])
            .unwrap();
        assert_eq!(store.last_log_id().unwrap(), LogId::new(2, 3));
        assert_eq!(store.entry_term(2).unwrap(), Some(2));
        let entries = store.read_range(1, 4).unwrap();
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[1].term, 2);
    }

    pub fn test_purge_and_boundaries<S: LogStore>(store: &S) {
        let batch: Vec<LogEntry> = (1..=5)
            .map(|idx| LogEntry::normal(idx, 2, format!("k{idx}").into_bytes(), None))
            .collect();
        store.append_batch(&batch).unwrap();

        store.purge_up_to(3, 2).unwrap();
        assert_eq!(store.first_log_index().unwrap(), 4);
        assert_eq!(store.entry_term(3).unwrap(), Some(2));
        assert_eq!(store.entry_term(2).unwrap(), None);
        assert_eq!(store.last_log_id().unwrap(), LogId::new(2, 5));
        let remaining = store.read_range(1, 6).unwrap();
        assert_eq!(remaining.len(), 2);
        assert_eq!(remaining[0].index, 4);

        // 清理到超过当前日志尾部的索引（模拟安装更超前快照）
        store.purge_up_to(10, 5).unwrap();
        assert_eq!(store.last_log_id().unwrap(), LogId::new(5, 10));
        assert_eq!(store.first_log_index().unwrap(), 11);
        assert_eq!(store.entry_term(10).unwrap(), Some(5));
        assert!(store.read_range(1, 12).unwrap().is_empty());
    }

    pub fn test_snapshot_roundtrip<S: LogStore>(store: &S) {
        assert!(store.load_snapshot().unwrap().is_none());

        let snap1 = Snapshot::build(5, 2, b"snapshot-one".to_vec());
        store.save_snapshot(&snap1).unwrap();
        let loaded1 = store.load_snapshot().unwrap().expect("snapshot 1");
        assert_eq!(loaded1, snap1);
        assert!(loaded1.is_valid());

        let snap2 = Snapshot::build(12, 4, b"snapshot-two-larger".to_vec());
        store.save_snapshot(&snap2).unwrap();
        let loaded2 = store.load_snapshot().unwrap().expect("snapshot 2");
        assert_eq!(loaded2, snap2);
        assert!(loaded2.is_valid());
    }
}
