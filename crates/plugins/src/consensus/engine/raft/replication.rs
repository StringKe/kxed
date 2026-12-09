use super::actor::RaftActor;
use super::ActorCommand;
use crate::consensus::error::ConsensusError;
use crate::consensus::log_store::LogStore;
use crate::consensus::state_machine::StateMachine;
use crate::consensus::transport::{
    AppendEntriesReq, AppendEntriesResp, ConsensusRpc, ConsensusRpcResponse, ConsensusTransport,
};
use crate::consensus::types::{LogEntry, LogIndex, NodeId, NodeRole, Term};
use std::sync::Arc;

impl<SM, S, T> RaftActor<SM, S, T>
where
    SM: StateMachine,
    S: LogStore,
    T: ConsensusTransport,
{
    pub(super) async fn on_append_entries(
        &mut self,
        req: AppendEntriesReq,
    ) -> (AppendEntriesResp, bool) {
        if req.term < self.current_term {
            return (
                AppendEntriesResp {
                    term: self.current_term,
                    success: false,
                    match_index: 0,
                    conflict_index: None,
                    conflict_term: None,
                },
                false,
            );
        }

        if req.term > self.current_term || self.role != NodeRole::Follower {
            self.step_down(req.term, Some(req.leader_id)).await;
        } else {
            self.leader_id = Some(req.leader_id);
        }

        let last_log = self.log_store.last_log_id().unwrap_or_default();
        if req.prev_log_index > last_log.index {
            return (
                AppendEntriesResp {
                    term: self.current_term,
                    success: false,
                    match_index: 0,
                    conflict_index: Some(last_log.index + 1),
                    conflict_term: None,
                },
                true,
            );
        }

        if req.prev_log_index > 0 {
            match self.log_store.entry_term(req.prev_log_index).ok().flatten() {
                Some(term) if term == req.prev_log_term => {}
                Some(conflict_term) => {
                    let first_idx = self.log_store.first_log_index().unwrap_or(1);
                    let mut conflict_index = req.prev_log_index;
                    while conflict_index > first_idx {
                        if self.log_store.entry_term(conflict_index - 1).ok().flatten()
                            == Some(conflict_term)
                        {
                            conflict_index -= 1;
                        } else {
                            break;
                        }
                    }
                    return (
                        AppendEntriesResp {
                            term: self.current_term,
                            success: false,
                            match_index: 0,
                            conflict_index: Some(conflict_index),
                            conflict_term: Some(conflict_term),
                        },
                        true,
                    );
                }
                None => {
                    // prev_log_index 位于已快照清理区域之前：要求 Leader 从当前已应用之后重发。
                    return (
                        AppendEntriesResp {
                            term: self.current_term,
                            success: false,
                            match_index: self.last_snapshot_index,
                            conflict_index: Some(self.last_snapshot_index + 1),
                            conflict_term: None,
                        },
                        true,
                    );
                }
            }
        }

        // 按 Raft Figure 2 Receiver Rule 5，记录本次 RPC 验证到的最大日志索引。
        let last_new_index = req
            .entries
            .last()
            .map(|e| e.index)
            .unwrap_or(req.prev_log_index);

        // 检查并解决日志冲突后批量追加新条目。
        let mut to_append: Vec<LogEntry> = Vec::new();
        for entry in req.entries {
            if entry.index <= self.last_snapshot_index {
                continue;
            }
            match self.log_store.entry_term(entry.index).ok().flatten() {
                Some(existing_term) if existing_term == entry.term => {}
                Some(_) => {
                    let entry_index = entry.index;
                    if let Err(err) = self
                        .run_store_blocking(move |store| store.truncate_from(entry_index))
                        .await
                    {
                        tracing::error!(node_id = self.node_id, error = %err, "truncate conflict log failed");
                        return (
                            AppendEntriesResp {
                                term: self.current_term,
                                success: false,
                                match_index: 0,
                                conflict_index: None,
                                conflict_term: None,
                            },
                            true,
                        );
                    }
                    to_append.push(entry);
                }
                None => {
                    to_append.push(entry);
                }
            }
        }

        if !to_append.is_empty() {
            if let Err(err) = self
                .run_store_blocking(move |store| store.append_batch(&to_append))
                .await
            {
                tracing::error!(node_id = self.node_id, error = %err, "follower append_batch failed");
                return (
                    AppendEntriesResp {
                        term: self.current_term,
                        success: false,
                        match_index: 0,
                        conflict_index: None,
                        conflict_term: None,
                    },
                    true,
                );
            }
        }

        if req.leader_commit > self.commit_index {
            let next_commit = req.leader_commit.min(last_new_index);
            if next_commit > self.commit_index {
                self.commit_index = next_commit;
                self.apply_committed().await;
            }
        }

        (
            AppendEntriesResp {
                term: self.current_term,
                success: true,
                match_index: last_new_index,
                conflict_index: None,
                conflict_term: None,
            },
            true,
        )
    }

    pub(super) async fn broadcast_append_entries(&mut self, read_round: Option<u64>) {
        if self.role != NodeRole::Leader {
            return;
        }
        let peers = self.peers.clone();
        for peer in peers {
            self.replicate_to_peer(peer, read_round, read_round.is_some())
                .await;
        }
    }

    pub(super) async fn replicate_to_peer(
        &mut self,
        peer: NodeId,
        read_round: Option<u64>,
        force_heartbeat: bool,
    ) {
        if self.role != NodeRole::Leader {
            return;
        }
        if !force_heartbeat && self.replicating.contains(&peer) {
            return;
        }

        let first_idx = self.log_store.first_log_index().unwrap_or(1);
        let next_idx = self.next_index.get(&peer).copied().unwrap_or(1).max(1);

        // 若目标节点落后于已快照清理边界且非纯心跳确认，则流式推送快照。
        if !force_heartbeat && next_idx < first_idx && self.last_snapshot_index > 0 {
            self.send_snapshot_to_peer(peer).await;
            return;
        }

        let prev_log_index = next_idx.saturating_sub(1);
        let Some(prev_log_term) = self.log_store.entry_term(prev_log_index).ok().flatten() else {
            if self.last_snapshot_index > 0 {
                self.send_snapshot_to_peer(peer).await;
            }
            return;
        };

        let last_log_index = self.log_store.last_log_id().map(|id| id.index).unwrap_or(0);
        let entries = if force_heartbeat && self.replicating.contains(&peer) {
            Vec::new()
        } else if next_idx <= last_log_index {
            let end_exclusive =
                (next_idx + self.config.max_batch_size as u64).min(last_log_index + 1);
            self.log_store
                .read_range(next_idx, end_exclusive)
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        let last_sent_index = entries.last().map(|e| e.index).unwrap_or(prev_log_index);
        if !force_heartbeat || !self.replicating.contains(&peer) {
            self.replicating.insert(peer);
        }

        let req = AppendEntriesReq {
            term: self.current_term,
            leader_id: self.node_id,
            prev_log_index,
            prev_log_term,
            entries,
            leader_commit: self.commit_index,
        };
        let transport = Arc::clone(&self.transport);
        let tx = self.cmd_tx.clone();
        let term_sent = self.current_term;

        self.in_flight_rpcs.spawn(async move {
            let res = transport
                .send_rpc(peer, ConsensusRpc::AppendEntries(req))
                .await
                .and_then(|resp| match resp {
                    ConsensusRpcResponse::AppendEntries(ae) => Ok(ae),
                    ConsensusRpcResponse::Error(msg) => Err(ConsensusError::transport(msg)),
                    _ => Err(ConsensusError::transport(
                        "unexpected rpc response for AppendEntries",
                    )),
                });
            let _ = tx
                .send(ActorCommand::AppendResponse {
                    from: peer,
                    term_sent,
                    last_sent_index,
                    read_round,
                    response: res,
                })
                .await;
        });
    }

    pub(super) async fn handle_append_response(
        &mut self,
        from: NodeId,
        term_sent: Term,
        last_sent_index: LogIndex,
        read_round: Option<u64>,
        result: Result<AppendEntriesResp, ConsensusError>,
    ) {
        self.replicating.remove(&from);

        let Ok(resp) = result else {
            return;
        };

        if resp.term > self.current_term {
            self.step_down(resp.term, None).await;
            return;
        }
        if self.role != NodeRole::Leader || self.current_term != term_sent {
            return;
        }

        if resp.success {
            let prev_match = self.match_index.get(&from).copied().unwrap_or(0);
            let new_match = prev_match
                .max(last_sent_index)
                .max(resp.match_index.min(last_sent_index));
            self.match_index.insert(from, new_match);
            self.next_index.insert(from, new_match + 1);

            self.advance_commit_index().await;
            self.ack_read_rounds(from, read_round);
            self.maybe_send_timeout_now().await;

            let last_log_index = self.log_store.last_log_id().map(|id| id.index).unwrap_or(0);
            if new_match < last_log_index {
                self.replicate_to_peer(from, None, false).await;
            }
        } else {
            let current_next = self.next_index.get(&from).copied().unwrap_or(1);
            let new_next = match (resp.conflict_term, resp.conflict_index) {
                (Some(cterm), Some(cidx)) => {
                    let first = self.log_store.first_log_index().unwrap_or(1);
                    let mut found = None;
                    let mut probe = current_next.saturating_sub(1);
                    while probe >= first {
                        if self.log_store.entry_term(probe).ok().flatten() == Some(cterm) {
                            found = Some(probe + 1);
                            break;
                        }
                        if probe == 0 {
                            break;
                        }
                        probe -= 1;
                    }
                    found.unwrap_or(cidx).max(1)
                }
                (None, Some(cidx)) => cidx.max(1),
                _ => current_next.saturating_sub(1).max(1),
            };
            self.next_index.insert(from, new_next);
            self.replicate_to_peer(from, None, false).await;
        }
    }
}
