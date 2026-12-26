use crate::consensus::config::ConsensusConfig;
use crate::consensus::engine::{
    ConsensusEngine, DedupLookup, DedupTable, DedupWindowTracker, decode_engine_snapshot,
    encode_engine_snapshot,
};
use crate::consensus::error::ConsensusError;
use crate::consensus::log_store::LogStore;
use crate::consensus::state_machine::StateMachine;
use crate::consensus::types::{
    ClientRequestId, ClusterStatus, CommittedEntry, EntryPayload, LogEntry, LogIndex, NodeId,
    NodeRole, Snapshot, SnapshotMeta, Term,
};
use async_trait::async_trait;
use parking_lot::Mutex;
use std::sync::Arc;

struct StandaloneState<SM> {
    sm: SM,
    dedup: DedupTable,
    last_index: LogIndex,
    last_applied: LogIndex,
    last_snapshot_index: LogIndex,
    accepting_writes: bool,
}

/// 单节点（`N=1`）直通共识引擎。
/// 保持与 `RaftEngine` 一致的 `LogStore` 持久化、组提交、幂等去重与快照语义，无需选举与网络通信。
pub struct StandaloneEngine<SM, S> {
    node_id: NodeId,
    snapshot_threshold: u64,
    log_store: Arc<S>,
    state: Mutex<StandaloneState<SM>>,
}

impl<SM, S> StandaloneEngine<SM, S>
where
    SM: StateMachine,
    S: LogStore,
{
    /// 创建并恢复单机引擎：从 `log_store` 加载最新快照并重放其后的全部日志条目。
    pub fn open(
        config: &ConsensusConfig,
        mut state_machine: SM,
        log_store: Arc<S>,
    ) -> Result<Self, ConsensusError> {
        let mut dedup = DedupTable::new(config.dedup_capacity);
        let mut last_applied: LogIndex = 0;
        let mut last_snapshot_index: LogIndex = 0;

        if let Some(snapshot) = log_store.load_snapshot()? {
            if !snapshot.is_valid() {
                return Err(ConsensusError::snapshot(
                    "standalone snapshot checksum mismatch",
                ));
            }
            decode_engine_snapshot(&mut state_machine, &mut dedup, &snapshot.data)?;
            last_applied = snapshot.meta.last_included_index;
            last_snapshot_index = snapshot.meta.last_included_index;
        }

        let last_log = log_store.last_log_id()?;
        if last_log.index > last_applied {
            let entries = log_store.read_range(last_applied + 1, last_log.index + 1)?;
            apply_entries_to_sm(&mut state_machine, &mut dedup, &entries)?;
            last_applied = last_log.index;
        }

        Ok(Self {
            node_id: config.node_id,
            snapshot_threshold: config.snapshot_threshold,
            log_store,
            state: Mutex::new(StandaloneState {
                sm: state_machine,
                dedup,
                last_index: last_log.index,
                last_applied,
                last_snapshot_index,
                accepting_writes: true,
            }),
        })
    }

    fn take_snapshot_locked(
        &self,
        guard: &mut StandaloneState<SM>,
    ) -> Result<SnapshotMeta, ConsensusError> {
        let term: Term = self.log_store.entry_term(guard.last_applied)?.unwrap_or(1);
        let bytes = encode_engine_snapshot(&guard.sm, &guard.dedup)?;
        let snapshot = Snapshot::build(guard.last_applied, term, bytes);
        self.log_store.save_snapshot(&snapshot)?;
        if guard.last_applied > 0 {
            self.log_store.purge_up_to(guard.last_applied, term)?;
        }
        guard.last_snapshot_index = guard.last_applied;
        Ok(snapshot.meta)
    }
}

#[async_trait]
impl<SM, S> ConsensusEngine<SM> for StandaloneEngine<SM, S>
where
    SM: StateMachine,
    S: LogStore,
{
    async fn propose_batch(
        &self,
        commands: Vec<(SM::Command, Option<ClientRequestId>)>,
    ) -> Result<Vec<SM::Response>, ConsensusError> {
        if commands.is_empty() {
            return Ok(Vec::new());
        }

        let mut guard = self.state.lock();
        if !guard.accepting_writes {
            return Err(ConsensusError::Draining);
        }

        let mut results: Vec<Option<SM::Response>> = (0..commands.len()).map(|_| None).collect();
        let mut to_append: Vec<(usize, LogEntry, SM::Command, Option<ClientRequestId>)> =
            Vec::with_capacity(commands.len());
        let mut in_batch_dups: Vec<(usize, usize)> = Vec::new();
        let mut tracker = DedupWindowTracker::new();

        let mut next_index = guard.last_index;
        for (pos, (cmd, req_id)) in commands.into_iter().enumerate() {
            if let Some(id) = req_id {
                match tracker.lookup(&guard.dedup, id) {
                    DedupLookup::HitExisting(cached) => {
                        let resp: SM::Response = postcard::from_bytes(cached).map_err(|err| {
                            ConsensusError::codec(format!("decode cached dedup response: {err}"))
                        })?;
                        results[pos] = Some(resp);
                        continue;
                    }
                    DedupLookup::HitPending(src_idx) => {
                        in_batch_dups.push((pos, src_idx));
                        continue;
                    }
                    DedupLookup::Miss => {}
                }
            }
            let append_idx = to_append.len();
            if let Some(id) = req_id {
                tracker.record_miss(&guard.dedup, id, append_idx);
            }
            next_index += 1;
            let raw = postcard::to_stdvec(&cmd)
                .map_err(|err| ConsensusError::codec(format!("encode command: {err}")))?;
            let entry = LogEntry::normal(next_index, 1, raw, req_id);
            to_append.push((pos, entry, cmd, req_id));
        }

        if !to_append.is_empty() {
            let log_entries: Vec<LogEntry> =
                to_append.iter().map(|(_, e, _, _)| e.clone()).collect();
            self.log_store.append_batch(&log_entries)?;

            let mut positions = Vec::with_capacity(to_append.len());
            let mut committed = Vec::with_capacity(to_append.len());
            for (pos, entry, cmd, req_id) in to_append {
                positions.push((pos, req_id));
                committed.push(CommittedEntry {
                    index: entry.index,
                    term: entry.term,
                    command: cmd,
                });
            }

            let batch_responses = guard.sm.apply_batch(&committed);
            if batch_responses.len() != positions.len() {
                return Err(ConsensusError::storage(
                    "state machine apply_batch returned mismatched response count",
                ));
            }

            let mut encoded_responses: Vec<Option<Vec<u8>>> = vec![None; positions.len()];
            for (append_idx, ((pos, req_id), resp)) in
                positions.into_iter().zip(batch_responses).enumerate()
            {
                if let Some(id) = req_id {
                    let encoded = postcard::to_stdvec(&resp).map_err(|err| {
                        ConsensusError::codec(format!("encode dedup response: {err}"))
                    })?;
                    guard.dedup.insert(id, encoded.clone());
                    encoded_responses[append_idx] = Some(encoded);
                }
                results[pos] = Some(resp);
            }

            for (pos, src_idx) in in_batch_dups {
                let bytes = encoded_responses
                    .get(src_idx)
                    .and_then(|item| item.as_deref())
                    .ok_or_else(|| ConsensusError::storage("missing in-batch dedup response"))?;
                let resp: SM::Response = postcard::from_bytes(bytes).map_err(|err| {
                    ConsensusError::codec(format!("decode in-batch dedup response: {err}"))
                })?;
                results[pos] = Some(resp);
            }

            guard.last_index = next_index;
            guard.last_applied = next_index;

            if self.snapshot_threshold > 0
                && guard.last_applied.saturating_sub(guard.last_snapshot_index)
                    >= self.snapshot_threshold
            {
                let _ = self.take_snapshot_locked(&mut guard)?;
            }
        }

        metrics::counter!("kxed_consensus_proposals_total", "mode" => "standalone")
            .increment(results.len() as u64);

        results
            .into_iter()
            .map(|item| item.ok_or_else(|| ConsensusError::storage("missing batch response")))
            .collect()
    }

    async fn linearizable_read(
        &self,
        query: SM::Query,
    ) -> Result<SM::QueryResponse, ConsensusError> {
        let guard = self.state.lock();
        Ok(guard.sm.query(&query))
    }

    async fn local_read(&self, query: SM::Query) -> Result<SM::QueryResponse, ConsensusError> {
        let guard = self.state.lock();
        Ok(guard.sm.query(&query))
    }

    fn status(&self) -> ClusterStatus {
        let guard = self.state.lock();
        ClusterStatus {
            node_id: self.node_id,
            role: NodeRole::Standalone,
            current_term: 1,
            leader_id: Some(self.node_id),
            commit_index: guard.last_index,
            last_applied: guard.last_applied,
            last_log_index: guard.last_index,
            last_snapshot_index: guard.last_snapshot_index,
            accepting_writes: guard.accepting_writes,
        }
    }

    async fn trigger_snapshot(&self) -> Result<SnapshotMeta, ConsensusError> {
        let mut guard = self.state.lock();
        self.take_snapshot_locked(&mut guard)
    }

    async fn transfer_leadership(&self, _target: Option<NodeId>) -> Result<(), ConsensusError> {
        Ok(())
    }

    async fn begin_drain(&self) -> Result<(), ConsensusError> {
        self.state.lock().accepting_writes = false;
        Ok(())
    }

    async fn shutdown(&self) -> Result<(), ConsensusError> {
        self.state.lock().accepting_writes = false;
        self.log_store.flush()
    }
}

fn apply_entries_to_sm<SM: StateMachine>(
    sm: &mut SM,
    dedup: &mut DedupTable,
    entries: &[LogEntry],
) -> Result<(), ConsensusError> {
    let mut batch: Vec<CommittedEntry<SM::Command>> = Vec::new();
    let mut req_ids: Vec<Option<ClientRequestId>> = Vec::new();
    let mut tracker = DedupWindowTracker::new();
    for entry in entries {
        if let EntryPayload::Normal {
            command,
            request_id,
        } = &entry.payload
        {
            if let Some(id) = *request_id
                && !matches!(tracker.lookup(dedup, id), DedupLookup::Miss)
            {
                continue;
            }
            let decoded: SM::Command = postcard::from_bytes(command).map_err(|err| {
                ConsensusError::codec(format!(
                    "decode recovered command at {}: {err}",
                    entry.index
                ))
            })?;
            let batch_idx = batch.len();
            if let Some(id) = *request_id {
                tracker.record_miss(dedup, id, batch_idx);
            }
            batch.push(CommittedEntry {
                index: entry.index,
                term: entry.term,
                command: decoded,
            });
            req_ids.push(*request_id);
        }
    }
    if batch.is_empty() {
        return Ok(());
    }
    let responses = sm.apply_batch(&batch);
    for (req_id, resp) in req_ids.into_iter().zip(responses) {
        if let Some(id) = req_id {
            let encoded = postcard::to_stdvec(&resp).map_err(|err| {
                ConsensusError::codec(format!("encode recovered response: {err}"))
            })?;
            dedup.insert(id, encoded);
        }
    }
    Ok(())
}
