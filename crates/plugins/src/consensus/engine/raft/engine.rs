use super::{ActorCommand, MAX_FORWARD_RETRIES};
use crate::consensus::engine::ConsensusEngine;
use crate::consensus::error::ConsensusError;
use crate::consensus::log_store::LogStore;
use crate::consensus::state_machine::StateMachine;
use crate::consensus::transport::{
    ConsensusRpc, ConsensusRpcResponse, ConsensusTransport, ForwardWriteReq, ForwardWriteResp,
    ReadIndexReq, ReadIndexResp,
};
use crate::consensus::types::{
    ClientRequestId, ClusterStatus, LogIndex, NodeId, NodeRole, SnapshotMeta,
};
use async_trait::async_trait;
use parking_lot::RwLock;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

/// 纯 Rust 实现的完整 Raft 共识引擎核心。
/// 支持选举、持久化投票、批量复制、快照安装、Leadership Transfer、写转发、幂等去重与 ReadIndex 线性一致读。
pub struct RaftEngine<SM, S, T>
where
    SM: StateMachine,
    S: LogStore,
    T: ConsensusTransport,
{
    pub(super) node_id: NodeId,
    pub(super) proposal_timeout: Duration,
    pub(super) rpc_timeout: Duration,
    pub(super) cmd_tx: mpsc::Sender<ActorCommand<SM>>,
    pub(super) status: Arc<RwLock<ClusterStatus>>,
    pub(super) transport: Arc<T>,
    pub(super) log_store: Arc<S>,
    pub(super) stop: CancellationToken,
}

impl<SM, S, T> RaftEngine<SM, S, T>
where
    SM: StateMachine,
    S: LogStore,
    T: ConsensusTransport,
{
    async fn propose_raw_local(
        &self,
        commands: Vec<(Vec<u8>, Option<ClientRequestId>)>,
    ) -> Result<Vec<Vec<u8>>, ConsensusError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorCommand::ProposeRaw {
                commands,
                reply: reply_tx,
            })
            .await
            .map_err(|_| ConsensusError::Draining)?;
        tokio::time::timeout(self.proposal_timeout, reply_rx)
            .await
            .map_err(|_| ConsensusError::Timeout)?
            .map_err(|_| ConsensusError::Draining)?
    }

    async fn request_read_index_local(&self) -> Result<LogIndex, ConsensusError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorCommand::ReadIndex { reply: reply_tx })
            .await
            .map_err(|_| ConsensusError::Draining)?;
        tokio::time::timeout(self.proposal_timeout, reply_rx)
            .await
            .map_err(|_| ConsensusError::Timeout)?
            .map_err(|_| ConsensusError::Draining)?
    }
}

#[async_trait]
impl<SM, S, T> ConsensusEngine<SM> for RaftEngine<SM, S, T>
where
    SM: StateMachine,
    S: LogStore,
    T: ConsensusTransport,
{
    async fn propose_batch(
        &self,
        commands: Vec<(SM::Command, Option<ClientRequestId>)>,
    ) -> Result<Vec<SM::Response>, ConsensusError> {
        if commands.is_empty() {
            return Ok(Vec::new());
        }
        let mut raw_commands = Vec::with_capacity(commands.len());
        for (cmd, req_id) in commands {
            let bytes = postcard::to_stdvec(&cmd)
                .map_err(|err| ConsensusError::codec(format!("encode command: {err}")))?;
            raw_commands.push((bytes, req_id));
        }

        let mut target_leader = {
            let st = self.status.read();
            if !st.accepting_writes {
                return Err(ConsensusError::Draining);
            }
            if st.role == NodeRole::Leader {
                Some(self.node_id)
            } else {
                st.leader_id
            }
        };

        for _ in 0..=MAX_FORWARD_RETRIES {
            match target_leader {
                Some(id) if id == self.node_id => {
                    match self.propose_raw_local(raw_commands.clone()).await {
                        Ok(raw_responses) => {
                            return decode_responses::<SM>(&raw_responses);
                        }
                        Err(ConsensusError::NotLeader {
                            leader_id: Some(new_leader),
                        }) if new_leader != self.node_id => {
                            target_leader = Some(new_leader);
                            continue;
                        }
                        Err(err) => return Err(err),
                    }
                }
                Some(leader_id) => {
                    let rpc = ConsensusRpc::ForwardWrite(ForwardWriteReq {
                        commands: raw_commands.clone(),
                    });
                    let resp = tokio::time::timeout(
                        self.proposal_timeout,
                        self.transport.send_rpc(leader_id, rpc),
                    )
                    .await
                    .map_err(|_| ConsensusError::Timeout)??;
                    match resp {
                        ConsensusRpcResponse::ForwardWrite(ForwardWriteResp::Committed(raw)) => {
                            return decode_responses::<SM>(&raw);
                        }
                        ConsensusRpcResponse::ForwardWrite(ForwardWriteResp::NotLeader {
                            leader_id: next,
                        }) => {
                            target_leader = next;
                            if target_leader.is_none() {
                                return Err(ConsensusError::NoQuorum);
                            }
                        }
                        ConsensusRpcResponse::ForwardWrite(ForwardWriteResp::Rejected(msg)) => {
                            return Err(ConsensusError::transport(msg));
                        }
                        ConsensusRpcResponse::Error(msg) => {
                            return Err(ConsensusError::transport(msg));
                        }
                        _ => {
                            return Err(ConsensusError::transport(
                                "unexpected rpc response for ForwardWrite",
                            ));
                        }
                    }
                }
                None => {
                    return Err(ConsensusError::NoQuorum);
                }
            }
        }

        Err(ConsensusError::NotLeader {
            leader_id: self.status.read().leader_id,
        })
    }

    async fn linearizable_read(
        &self,
        query: SM::Query,
    ) -> Result<SM::QueryResponse, ConsensusError> {
        let st = self.status.read().clone();
        let read_index = if st.role == NodeRole::Leader {
            self.request_read_index_local().await?
        } else if let Some(leader_id) = st.leader_id {
            let rpc = ConsensusRpc::ReadIndex(ReadIndexReq { from: self.node_id });
            let resp =
                tokio::time::timeout(self.rpc_timeout, self.transport.send_rpc(leader_id, rpc))
                    .await
                    .map_err(|_| ConsensusError::Timeout)??;
            match resp {
                ConsensusRpcResponse::ReadIndex(ReadIndexResp::Ready(idx)) => idx,
                ConsensusRpcResponse::ReadIndex(ReadIndexResp::NotLeader { leader_id }) => {
                    return Err(ConsensusError::NotLeader { leader_id });
                }
                ConsensusRpcResponse::ReadIndex(ReadIndexResp::Rejected(msg)) => {
                    return Err(ConsensusError::transport(msg));
                }
                _ => return Err(ConsensusError::NoQuorum),
            }
        } else {
            return Err(ConsensusError::NoQuorum);
        };

        let (reply_tx, reply_rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorCommand::WaitAppliedAndRead {
                target_index: read_index,
                query,
                reply: reply_tx,
            })
            .await
            .map_err(|_| ConsensusError::Draining)?;
        tokio::time::timeout(self.proposal_timeout, reply_rx)
            .await
            .map_err(|_| ConsensusError::Timeout)?
            .map_err(|_| ConsensusError::Draining)?
    }

    async fn local_read(&self, query: SM::Query) -> Result<SM::QueryResponse, ConsensusError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorCommand::LocalRead {
                query,
                reply: reply_tx,
            })
            .await
            .map_err(|_| ConsensusError::Draining)?;
        reply_rx.await.map_err(|_| ConsensusError::Draining)
    }

    fn status(&self) -> ClusterStatus {
        self.status.read().clone()
    }

    async fn trigger_snapshot(&self) -> Result<SnapshotMeta, ConsensusError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorCommand::TriggerSnapshot { reply: reply_tx })
            .await
            .map_err(|_| ConsensusError::Draining)?;
        reply_rx.await.map_err(|_| ConsensusError::Draining)?
    }

    async fn transfer_leadership(&self, target: Option<NodeId>) -> Result<(), ConsensusError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorCommand::TransferLeadership {
                target,
                reply: reply_tx,
            })
            .await
            .map_err(|_| ConsensusError::Draining)?;
        tokio::time::timeout(self.proposal_timeout, reply_rx)
            .await
            .map_err(|_| ConsensusError::transfer_failed("leadership transfer timed out"))?
            .map_err(|_| ConsensusError::Draining)?
    }

    async fn begin_drain(&self) -> Result<(), ConsensusError> {
        let is_leader = self.status.read().role == NodeRole::Leader;
        if is_leader {
            let _ = self.transfer_leadership(None).await;
        }
        let (reply_tx, reply_rx) = oneshot::channel();
        if self
            .cmd_tx
            .send(ActorCommand::BeginDrain { reply: reply_tx })
            .await
            .is_ok()
        {
            let _ = reply_rx.await;
        }
        Ok(())
    }

    async fn shutdown(&self) -> Result<(), ConsensusError> {
        self.stop.cancel();
        let store = Arc::clone(&self.log_store);
        let result = tokio::task::spawn_blocking(move || store.flush())
            .await
            .map_err(|err| {
                ConsensusError::storage(format!("raft shutdown flush task failed: {err}"))
            })?;
        if let Err(ref err) = result {
            tracing::error!(error = %err, "failed to flush raft log store during engine shutdown");
        }
        result
    }
}

fn decode_responses<SM: StateMachine>(
    raw: &[Vec<u8>],
) -> Result<Vec<SM::Response>, ConsensusError> {
    let mut out = Vec::with_capacity(raw.len());
    for bytes in raw {
        let resp: SM::Response = postcard::from_bytes(bytes).map_err(|err| {
            ConsensusError::codec(format!("decode state machine response: {err}"))
        })?;
        out.push(resp);
    }
    Ok(out)
}
