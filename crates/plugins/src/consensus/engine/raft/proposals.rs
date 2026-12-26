use super::actor::RaftActor;
use super::{ActorCommand, PendingProposal, PendingReadIndex, ProposalSlot, RawProposalBatch};
use crate::consensus::error::ConsensusError;
use crate::consensus::log_store::LogStore;
use crate::consensus::state_machine::StateMachine;
use crate::consensus::transport::{
    ConsensusRpc, ConsensusRpcResponse, ConsensusTransport, ForwardWriteResp, ReadIndexResp,
};
use crate::consensus::types::{LogEntry, LogIndex, NodeId, NodeRole};
use std::collections::HashSet;
use tokio::sync::oneshot;

impl<SM, S, T> RaftActor<SM, S, T>
where
    SM: StateMachine,
    S: LogStore,
    T: ConsensusTransport,
{
    /// 组提交优化：合并通道中已就绪的多个 `ProposeRaw` 为单次 `LogStore::append_batch`。
    pub(super) async fn drain_queued_proposals(&mut self) {
        if self.role != NodeRole::Leader
            || !self.accepting_writes
            || self.pending_transfer.is_some()
        {
            return;
        }
        let mut batched = Vec::new();
        let mut deferred = Vec::new();
        while batched.len() < self.config.max_batch_size {
            match self.cmd_rx.try_recv() {
                Ok(ActorCommand::ProposeRaw { commands, reply }) => {
                    batched.push((commands, reply));
                }
                Ok(other) => {
                    deferred.push(other);
                    break;
                }
                Err(_) => break,
            }
        }
        if !batched.is_empty() {
            self.enqueue_proposals(batched).await;
        }
        for cmd in deferred {
            let _ = self.handle_command(cmd).await;
        }
    }

    pub(super) async fn enqueue_proposals(&mut self, batches: Vec<RawProposalBatch>) {
        if !self.accepting_writes {
            for (_, reply) in batches {
                let _ = reply.send(Err(ConsensusError::Draining));
            }
            return;
        }
        if self.role != NodeRole::Leader || self.pending_transfer.is_some() {
            let leader = self.leader_id;
            for (_, reply) in batches {
                let _ = reply.send(Err(ConsensusError::NotLeader { leader_id: leader }));
            }
            return;
        }

        let mut next_index = self.log_store.last_log_id().map(|id| id.index).unwrap_or(0);
        let mut entries_to_append: Vec<LogEntry> = Vec::new();
        let mut new_pending: Vec<PendingProposal> = Vec::with_capacity(batches.len());

        for (commands, reply) in batches {
            let mut slots = Vec::with_capacity(commands.len());
            let mut batch_end_index: LogIndex = 0;

            for (cmd_bytes, req_id) in commands {
                // 仅在无任何未应用日志项领先当前指令时，才可安全走已提交去重表快路径；
                // 否则须写入日志交由 apply_committed 按顺序推进去重窗口，避免误命中将被淘汰的旧记录。
                if next_index == self.last_applied
                    && let Some(id) = req_id
                    && let Some(cached) = self.dedup.get(&id)
                {
                    slots.push(ProposalSlot::Cached(cached.to_vec()));
                    continue;
                }
                next_index += 1;
                batch_end_index = next_index;
                entries_to_append.push(LogEntry::normal(
                    next_index,
                    self.current_term,
                    cmd_bytes,
                    req_id,
                ));
                slots.push(ProposalSlot::PendingIndex(next_index));
            }

            if batch_end_index == 0 {
                // 全部命中幂等去重表，无需追加日志即可立即返回。
                let responses: Vec<Vec<u8>> = slots
                    .into_iter()
                    .map(|s| match s {
                        ProposalSlot::Cached(b) => b,
                        ProposalSlot::PendingIndex(_) => unreachable!(),
                    })
                    .collect();
                let _ = reply.send(Ok(responses));
            } else {
                new_pending.push(PendingProposal {
                    end_index: batch_end_index,
                    slots,
                    reply,
                });
            }
        }

        if entries_to_append.is_empty() {
            return;
        }

        let append_count = entries_to_append.len() as u64;
        if let Err(err) = self
            .run_store_blocking(move |store| store.append_batch(&entries_to_append))
            .await
        {
            for pending in new_pending {
                let _ = pending.reply.send(Err(err.clone()));
            }
            return;
        }

        metrics::counter!("kxed_consensus_proposals_total", "mode" => "raft")
            .increment(append_count);

        self.pending_proposals.extend(new_pending);
        self.advance_commit_index().await;
        self.broadcast_append_entries(None).await;
    }

    pub(super) async fn handle_read_index(
        &mut self,
        reply: oneshot::Sender<Result<LogIndex, ConsensusError>>,
    ) {
        if self.role != NodeRole::Leader {
            let _ = reply.send(Err(ConsensusError::NotLeader {
                leader_id: self.leader_id,
            }));
            return;
        }
        let read_index = self.commit_index.max(self.leader_noop_index);
        if self.peers.is_empty() && self.commit_index >= read_index {
            let _ = reply.send(Ok(read_index));
            return;
        }

        let round = self.next_read_round;
        self.next_read_round += 1;
        let mut acks = HashSet::new();
        acks.insert(self.node_id);

        self.pending_reads.push(PendingReadIndex {
            round,
            term: self.current_term,
            read_index,
            acks,
            reply,
        });
        self.broadcast_append_entries(Some(round)).await;
    }

    pub(super) async fn handle_inbound_rpc(
        &mut self,
        _from: NodeId,
        request: ConsensusRpc,
        reply: oneshot::Sender<ConsensusRpcResponse>,
    ) -> bool {
        match request {
            ConsensusRpc::RequestVote(req) => {
                let (resp, reset) = self.on_request_vote(req).await;
                let _ = reply.send(ConsensusRpcResponse::RequestVote(resp));
                reset
            }
            ConsensusRpc::AppendEntries(req) => {
                let (resp, reset) = self.on_append_entries(req).await;
                let _ = reply.send(ConsensusRpcResponse::AppendEntries(resp));
                reset
            }
            ConsensusRpc::InstallSnapshotChunk(req) => {
                let (resp, reset) = self.on_install_snapshot_chunk(req).await;
                let _ = reply.send(ConsensusRpcResponse::InstallSnapshotChunk(resp));
                reset
            }
            ConsensusRpc::TimeoutNow(req) => {
                let resp = self.on_timeout_now(req).await;
                let _ = reply.send(ConsensusRpcResponse::TimeoutNow(resp));
                true
            }
            ConsensusRpc::ForwardWrite(req) => {
                let (tx, rx) = oneshot::channel();
                self.enqueue_proposals(vec![(req.commands, tx)]).await;
                self.in_flight_rpcs.spawn(async move {
                    let resp = match rx.await {
                        Ok(Ok(bytes)) => ForwardWriteResp::Committed(bytes),
                        Ok(Err(ConsensusError::NotLeader { leader_id })) => {
                            ForwardWriteResp::NotLeader { leader_id }
                        }
                        Ok(Err(err)) => ForwardWriteResp::Rejected(err.to_string()),
                        Err(_) => ForwardWriteResp::Rejected("leader dropped proposal".to_owned()),
                    };
                    let _ = reply.send(ConsensusRpcResponse::ForwardWrite(resp));
                });
                false
            }
            ConsensusRpc::ReadIndex(_) => {
                let (tx, rx) = oneshot::channel();
                self.handle_read_index(tx).await;
                self.in_flight_rpcs.spawn(async move {
                    let resp = match rx.await {
                        Ok(Ok(idx)) => ReadIndexResp::Ready(idx),
                        Ok(Err(ConsensusError::NotLeader { leader_id })) => {
                            ReadIndexResp::NotLeader { leader_id }
                        }
                        Ok(Err(err)) => ReadIndexResp::Rejected(err.to_string()),
                        Err(_) => ReadIndexResp::Rejected("leader dropped read_index".to_owned()),
                    };
                    let _ = reply.send(ConsensusRpcResponse::ReadIndex(resp));
                });
                false
            }
        }
    }

    pub(super) fn ack_read_rounds(&mut self, from: NodeId, acked_round: Option<u64>) {
        let quorum = self.quorum();
        let mut remaining = Vec::with_capacity(self.pending_reads.len());
        for mut pending in self.pending_reads.drain(..) {
            if pending.term != self.current_term {
                let _ = pending.reply.send(Err(ConsensusError::LeadershipLost));
                continue;
            }
            if acked_round.is_none_or(|r| pending.round <= r) {
                pending.acks.insert(from);
            }
            if pending.acks.len() >= quorum && self.commit_index >= pending.read_index {
                let _ = pending.reply.send(Ok(pending.read_index));
            } else {
                remaining.push(pending);
            }
        }
        self.pending_reads = remaining;
    }
}
