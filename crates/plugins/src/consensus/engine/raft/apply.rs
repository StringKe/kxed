use super::ProposalSlot;
use super::actor::RaftActor;
use crate::consensus::engine::{DedupLookup, DedupWindowTracker};
use crate::consensus::error::ConsensusError;
use crate::consensus::log_store::LogStore;
use crate::consensus::state_machine::StateMachine;
use crate::consensus::transport::ConsensusTransport;
use crate::consensus::types::{ClientRequestId, CommittedEntry, EntryPayload, LogIndex, NodeRole};
use std::collections::HashMap;

impl<SM, S, T> RaftActor<SM, S, T>
where
    SM: StateMachine,
    S: LogStore,
    T: ConsensusTransport,
{
    pub(super) async fn advance_commit_index(&mut self) {
        if self.role != NodeRole::Leader {
            return;
        }
        let last_log_index = self.log_store.last_log_id().map(|id| id.index).unwrap_or(0);
        let mut matched: Vec<LogIndex> = Vec::with_capacity(self.cluster_size());
        matched.push(last_log_index);
        for &peer in &self.peers {
            matched.push(self.match_index.get(&peer).copied().unwrap_or(0));
        }
        matched.sort_unstable_by(|a, b| b.cmp(a));
        let quorum_idx = matched[self.quorum() - 1];

        if quorum_idx > self.commit_index
            && self.log_store.entry_term(quorum_idx).ok().flatten() == Some(self.current_term)
        {
            self.commit_index = quorum_idx;
            self.apply_committed().await;
            self.ack_read_rounds(self.node_id, None);
        }
    }

    pub(super) async fn apply_committed(&mut self) {
        if self.commit_index <= self.last_applied {
            return;
        }
        let entries = match self
            .log_store
            .read_range(self.last_applied + 1, self.commit_index + 1)
        {
            Ok(list) => list,
            Err(err) => {
                tracing::error!(node_id = self.node_id, error = %err, "read committed entries failed");
                return;
            }
        };

        let mut batch: Vec<CommittedEntry<SM::Command>> = Vec::new();
        let mut meta_list: Vec<(LogIndex, Option<ClientRequestId>)> = Vec::new();
        let mut in_batch_dups: Vec<(LogIndex, usize)> = Vec::new();
        let mut index_responses: HashMap<LogIndex, Vec<u8>> = HashMap::new();
        let mut tracker = DedupWindowTracker::new();

        for entry in &entries {
            if let EntryPayload::Normal {
                command,
                request_id,
            } = &entry.payload
            {
                if let Some(id) = *request_id {
                    match tracker.lookup(&self.dedup, id) {
                        DedupLookup::HitExisting(cached) => {
                            index_responses.insert(entry.index, cached.to_vec());
                            continue;
                        }
                        DedupLookup::HitPending(src_idx) => {
                            in_batch_dups.push((entry.index, src_idx));
                            continue;
                        }
                        DedupLookup::Miss => {}
                    }
                }
                match postcard::from_bytes::<SM::Command>(command) {
                    Ok(decoded) => {
                        let apply_idx = batch.len();
                        if let Some(id) = *request_id {
                            tracker.record_miss(&self.dedup, id, apply_idx);
                        }
                        batch.push(CommittedEntry {
                            index: entry.index,
                            term: entry.term,
                            command: decoded,
                        });
                        meta_list.push((entry.index, *request_id));
                    }
                    Err(err) => {
                        tracing::error!(
                            node_id = self.node_id,
                            index = entry.index,
                            error = %err,
                            "failed to decode committed command"
                        );
                    }
                }
            }
        }

        if !batch.is_empty() {
            let responses = self.sm.apply_batch(&batch);
            let mut applied_encoded: Vec<Option<Vec<u8>>> = vec![None; meta_list.len()];
            for (apply_idx, ((index, req_id), resp)) in
                meta_list.into_iter().zip(responses).enumerate()
            {
                if let Ok(encoded) = postcard::to_stdvec(&resp) {
                    if let Some(id) = req_id {
                        self.dedup.insert(id, encoded.clone());
                    }
                    applied_encoded[apply_idx] = Some(encoded.clone());
                    index_responses.insert(index, encoded);
                }
            }
            for (dup_index, src_idx) in in_batch_dups {
                if let Some(encoded) = applied_encoded.get(src_idx).and_then(|item| item.as_ref()) {
                    index_responses.insert(dup_index, encoded.clone());
                }
            }
        }

        self.last_applied = self.commit_index;

        // 原地填充已应用的响应槽，并唤醒所有已完成提交应用的提案等待者。
        let mut still_pending = Vec::new();
        for mut pending in self.pending_proposals.drain(..) {
            for slot in &mut pending.slots {
                if let ProposalSlot::PendingIndex(idx) = slot
                    && let Some(bytes) = index_responses.get(idx)
                {
                    *slot = ProposalSlot::Cached(bytes.clone());
                }
            }
            if pending.end_index <= self.last_applied {
                let mut out = Vec::with_capacity(pending.slots.len());
                let mut ok = true;
                for slot in pending.slots {
                    match slot {
                        ProposalSlot::Cached(bytes) => out.push(bytes),
                        ProposalSlot::PendingIndex(_) => {
                            ok = false;
                            break;
                        }
                    }
                }
                if ok {
                    let _ = pending.reply.send(Ok(out));
                } else {
                    let _ = pending.reply.send(Err(ConsensusError::LeadershipLost));
                }
            } else {
                still_pending.push(pending);
            }
        }
        self.pending_proposals = still_pending;

        self.drain_applied_reads();

        if self.config.snapshot_threshold > 0
            && self.last_applied.saturating_sub(self.last_snapshot_index)
                >= self.config.snapshot_threshold
            && let Err(err) = self.create_snapshot().await
        {
            tracing::warn!(node_id = self.node_id, error = %err, "automatic snapshot creation failed");
        }
    }

    pub(super) fn drain_applied_reads(&mut self) {
        let mut remaining = Vec::new();
        for read in self.pending_applied_reads.drain(..) {
            if self.last_applied >= read.target_index {
                let resp = self.sm.query(&read.query);
                let _ = read.reply.send(Ok(resp));
            } else {
                remaining.push(read);
            }
        }
        self.pending_applied_reads = remaining;
    }
}
