use crate::consensus::error::ConsensusError;
use crate::consensus::log_store::{LogStore, VoteState};
use crate::consensus::types::{LogEntry, LogId, LogIndex, Snapshot, Term};
use parking_lot::RwLock;
use std::collections::BTreeMap;

#[derive(Default)]
struct Inner {
    vote: VoteState,
    purged: LogId,
    entries: BTreeMap<LogIndex, LogEntry>,
    snapshot: Option<Snapshot>,
}

/// 纯内存日志存储实现，供单机测试、`TestApp` 与确定性多节点故障测试使用。
#[derive(Default)]
pub struct MemoryLogStore {
    inner: RwLock<Inner>,
}

impl MemoryLogStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl LogStore for MemoryLogStore {
    fn save_vote(&self, vote: VoteState) -> Result<(), ConsensusError> {
        self.inner.write().vote = vote;
        Ok(())
    }

    fn read_vote(&self) -> Result<VoteState, ConsensusError> {
        Ok(self.inner.read().vote)
    }

    fn append_batch(&self, entries: &[LogEntry]) -> Result<(), ConsensusError> {
        if entries.is_empty() {
            return Ok(());
        }
        let mut guard = self.inner.write();
        for entry in entries {
            if entry.index == 0 {
                return Err(ConsensusError::storage("log index must be >= 1"));
            }
            if entry.index <= guard.purged.index {
                return Err(ConsensusError::storage(format!(
                    "cannot append log index {} <= purged index {}",
                    entry.index, guard.purged.index
                )));
            }
            guard.entries.insert(entry.index, entry.clone());
        }
        Ok(())
    }

    fn read_range(
        &self,
        start: LogIndex,
        end_exclusive: LogIndex,
    ) -> Result<Vec<LogEntry>, ConsensusError> {
        if start >= end_exclusive {
            return Ok(Vec::new());
        }
        let guard = self.inner.read();
        Ok(guard
            .entries
            .range(start..end_exclusive)
            .map(|(_, entry)| entry.clone())
            .collect())
    }

    fn last_log_id(&self) -> Result<LogId, ConsensusError> {
        let guard = self.inner.read();
        if let Some((_, last)) = guard.entries.iter().next_back() {
            return Ok(last.log_id());
        }
        Ok(guard.purged)
    }

    fn first_log_index(&self) -> Result<LogIndex, ConsensusError> {
        let guard = self.inner.read();
        if let Some((first, _)) = guard.entries.iter().next() {
            return Ok(*first);
        }
        Ok(guard.purged.index + 1)
    }

    fn entry_term(&self, index: LogIndex) -> Result<Option<Term>, ConsensusError> {
        if index == 0 {
            return Ok(Some(0));
        }
        let guard = self.inner.read();
        if index == guard.purged.index {
            return Ok(Some(guard.purged.term));
        }
        if index < guard.purged.index {
            return Ok(None);
        }
        Ok(guard.entries.get(&index).map(|entry| entry.term))
    }

    fn truncate_from(&self, from_index: LogIndex) -> Result<(), ConsensusError> {
        let mut guard = self.inner.write();
        guard.entries.split_off(&from_index);
        Ok(())
    }

    fn purge_up_to(&self, up_to_index: LogIndex, up_to_term: Term) -> Result<(), ConsensusError> {
        let mut guard = self.inner.write();
        if up_to_index > guard.purged.index {
            guard.purged = LogId::new(up_to_term, up_to_index);
        }
        let keep_from = up_to_index.saturating_add(1);
        guard.entries = guard.entries.split_off(&keep_from);
        Ok(())
    }

    fn save_snapshot(&self, snapshot: &Snapshot) -> Result<(), ConsensusError> {
        if !snapshot.is_valid() {
            return Err(ConsensusError::snapshot(
                "snapshot checksum verification failed",
            ));
        }
        self.inner.write().snapshot = Some(snapshot.clone());
        Ok(())
    }

    fn load_snapshot(&self) -> Result<Option<Snapshot>, ConsensusError> {
        Ok(self.inner.read().snapshot.clone())
    }
}
