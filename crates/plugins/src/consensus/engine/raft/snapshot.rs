use super::actor::RaftActor;
use super::{ActorCommand, IncomingSnapshot, INITIAL_SNAPSHOT_CAP_BYTES, MAX_SNAPSHOT_BYTES};
use crate::consensus::engine::{decode_engine_snapshot, encode_engine_snapshot};
use crate::consensus::error::ConsensusError;
use crate::consensus::log_store::LogStore;
use crate::consensus::state_machine::StateMachine;
use crate::consensus::transport::{
    ConsensusRpc, ConsensusRpcResponse, ConsensusTransport, InstallSnapshotChunkReq,
    InstallSnapshotChunkResp,
};
use crate::consensus::types::{LogIndex, NodeId, NodeRole, Snapshot, SnapshotMeta, Term};
use std::sync::Arc;

impl<SM, S, T> RaftActor<SM, S, T>
where
    SM: StateMachine,
    S: LogStore,
    T: ConsensusTransport,
{
    pub(super) async fn on_install_snapshot_chunk(
        &mut self,
        req: InstallSnapshotChunkReq,
    ) -> (InstallSnapshotChunkResp, bool) {
        if req.term < self.current_term {
            return (
                InstallSnapshotChunkResp {
                    term: self.current_term,
                    accepted: false,
                },
                false,
            );
        }

        if req.term > self.current_term || self.role != NodeRole::Follower {
            self.step_down(req.term, Some(req.leader_id)).await;
        } else {
            self.leader_id = Some(req.leader_id);
        }

        if req.meta.size_bytes > MAX_SNAPSHOT_BYTES {
            tracing::warn!(
                node_id = self.node_id,
                size_bytes = req.meta.size_bytes,
                max_bytes = MAX_SNAPSHOT_BYTES,
                "rejected oversized snapshot metadata"
            );
            self.incoming_snapshot = None;
            return (
                InstallSnapshotChunkResp {
                    term: self.current_term,
                    accepted: false,
                },
                true,
            );
        }

        if req.meta.last_included_index <= self.last_snapshot_index {
            return (
                InstallSnapshotChunkResp {
                    term: self.current_term,
                    accepted: true,
                },
                true,
            );
        }

        if req.offset == 0 {
            let cap = (req.meta.size_bytes as usize).min(INITIAL_SNAPSHOT_CAP_BYTES);
            self.incoming_snapshot = Some(IncomingSnapshot {
                meta: req.meta.clone(),
                buffer: Vec::with_capacity(cap),
            });
        }

        let Some(incoming) = self.incoming_snapshot.as_mut() else {
            return (
                InstallSnapshotChunkResp {
                    term: self.current_term,
                    accepted: false,
                },
                true,
            );
        };

        if incoming.meta != req.meta || incoming.buffer.len() as u64 != req.offset {
            self.incoming_snapshot = None;
            return (
                InstallSnapshotChunkResp {
                    term: self.current_term,
                    accepted: false,
                },
                true,
            );
        }

        let next_len = incoming
            .buffer
            .len()
            .checked_add(req.data.len())
            .map(|n| n as u64);
        if next_len.is_none_or(|n| n > req.meta.size_bytes || n > MAX_SNAPSHOT_BYTES) {
            tracing::warn!(
                node_id = self.node_id,
                offset = req.offset,
                chunk_len = req.data.len(),
                declared_size = req.meta.size_bytes,
                "rejected snapshot chunk exceeding declared or max size"
            );
            self.incoming_snapshot = None;
            return (
                InstallSnapshotChunkResp {
                    term: self.current_term,
                    accepted: false,
                },
                true,
            );
        }

        incoming.buffer.extend_from_slice(&req.data);

        if req.done {
            let finished = self.incoming_snapshot.take().expect("incoming snapshot");
            let snapshot = Snapshot {
                meta: finished.meta,
                data: finished.buffer,
            };
            if !snapshot.is_valid() {
                tracing::warn!(
                    node_id = self.node_id,
                    "received corrupted snapshot checksum"
                );
                return (
                    InstallSnapshotChunkResp {
                        term: self.current_term,
                        accepted: false,
                    },
                    true,
                );
            }
            if let Err(err) = decode_engine_snapshot(&mut self.sm, &mut self.dedup, &snapshot.data)
            {
                tracing::error!(node_id = self.node_id, error = %err, "install snapshot to state machine failed");
                return (
                    InstallSnapshotChunkResp {
                        term: self.current_term,
                        accepted: false,
                    },
                    true,
                );
            }
            // 按 Raft InstallSnapshot Rule 6/7：若本地在 last_included_index 处不存在同 term 条目，
            // 必须先截断 > last_included_index 的冲突后缀日志，再保存快照并清理前缀。
            let suffix_matches = self
                .log_store
                .entry_term(snapshot.meta.last_included_index)
                .ok()
                .flatten()
                == Some(snapshot.meta.last_included_term);
            if !suffix_matches {
                let truncate_from = snapshot.meta.last_included_index.saturating_add(1);
                if let Err(err) = self
                    .run_store_blocking(move |store| store.truncate_from(truncate_from))
                    .await
                {
                    tracing::error!(
                        node_id = self.node_id,
                        error = %err,
                        "truncate conflicting log suffix after snapshot failed"
                    );
                }
            }
            let snap_to_save = snapshot.clone();
            if let Err(err) = self
                .run_store_blocking(move |store| store.save_snapshot(&snap_to_save))
                .await
            {
                tracing::error!(node_id = self.node_id, error = %err, "save installed snapshot failed");
                return (
                    InstallSnapshotChunkResp {
                        term: self.current_term,
                        accepted: false,
                    },
                    true,
                );
            }
            let purge_index = snapshot.meta.last_included_index;
            let purge_term = snapshot.meta.last_included_term;
            if let Err(err) = self
                .run_store_blocking(move |store| store.purge_up_to(purge_index, purge_term))
                .await
            {
                tracing::error!(node_id = self.node_id, error = %err, "purge log after snapshot failed");
            }
            self.last_snapshot_index = snapshot.meta.last_included_index;
            self.last_applied = self.last_applied.max(snapshot.meta.last_included_index);
            self.commit_index = self.commit_index.max(snapshot.meta.last_included_index);
            self.drain_applied_reads();
        }

        (
            InstallSnapshotChunkResp {
                term: self.current_term,
                accepted: true,
            },
            true,
        )
    }

    pub(super) async fn send_snapshot_to_peer(&mut self, peer: NodeId) {
        let snapshot = match self.log_store.load_snapshot() {
            Ok(Some(snap)) => snap,
            _ => match self.create_snapshot().await {
                Ok(_) => match self.log_store.load_snapshot() {
                    Ok(Some(snap)) => snap,
                    _ => return,
                },
                Err(_) => return,
            },
        };

        self.replicating.insert(peer);
        let transport = Arc::clone(&self.transport);
        let tx = self.cmd_tx.clone();
        let term_sent = self.current_term;
        let leader_id = self.node_id;
        let chunk_size = self.config.snapshot_chunk_bytes.max(1024);
        let last_included_index = snapshot.meta.last_included_index;

        self.in_flight_rpcs.spawn(async move {
            let total = snapshot.data.len();
            let mut offset = 0usize;
            let last_resp = loop {
                let end = (offset + chunk_size).min(total);
                let done = end >= total;
                let req = InstallSnapshotChunkReq {
                    term: term_sent,
                    leader_id,
                    meta: snapshot.meta.clone(),
                    offset: offset as u64,
                    data: snapshot.data[offset..end].to_vec(),
                    done,
                };
                match transport
                    .send_rpc(peer, ConsensusRpc::InstallSnapshotChunk(req))
                    .await
                {
                    Ok(ConsensusRpcResponse::InstallSnapshotChunk(resp)) => {
                        let accepted = resp.accepted && resp.term <= term_sent;
                        if !accepted || done {
                            break Ok(resp);
                        }
                        offset = end;
                    }
                    Ok(ConsensusRpcResponse::Error(msg)) => {
                        break Err(ConsensusError::transport(msg));
                    }
                    Ok(_) => {
                        break Err(ConsensusError::transport(
                            "unexpected rpc response for InstallSnapshotChunk",
                        ));
                    }
                    Err(err) => {
                        break Err(err);
                    }
                }
            };

            let _ = tx
                .send(ActorCommand::SnapshotSent {
                    from: peer,
                    term_sent,
                    last_included_index,
                    response: last_resp,
                })
                .await;
        });
    }

    pub(super) async fn handle_snapshot_sent(
        &mut self,
        from: NodeId,
        term_sent: Term,
        last_included_index: LogIndex,
        result: Result<InstallSnapshotChunkResp, ConsensusError>,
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
        if resp.accepted {
            let prev_match = self.match_index.get(&from).copied().unwrap_or(0);
            let new_match = prev_match.max(last_included_index);
            self.match_index.insert(from, new_match);
            self.next_index.insert(from, new_match + 1);
            self.advance_commit_index().await;
            let last_log_index = self.log_store.last_log_id().map(|id| id.index).unwrap_or(0);
            if new_match < last_log_index {
                self.replicate_to_peer(from, None, false).await;
            }
        }
    }

    pub(super) async fn create_snapshot(&mut self) -> Result<SnapshotMeta, ConsensusError> {
        let index = self.last_applied;
        let term = self
            .log_store
            .entry_term(index)?
            .unwrap_or(self.current_term);
        let data = encode_engine_snapshot(&self.sm, &self.dedup)?;
        let snapshot = Snapshot::build(index, term, data);
        let meta = snapshot.meta.clone();
        self.run_store_blocking(move |store| store.save_snapshot(&snapshot))
            .await?;
        if index > 0 {
            self.run_store_blocking(move |store| store.purge_up_to(index, term))
                .await?;
        }
        self.last_snapshot_index = index;
        tracing::info!(
            node_id = self.node_id,
            index,
            term,
            size_bytes = meta.size_bytes,
            "created consensus snapshot"
        );
        Ok(meta)
    }
}
