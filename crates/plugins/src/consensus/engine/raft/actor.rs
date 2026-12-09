use super::{
    ActorCommand, IncomingSnapshot, PendingAppliedRead, PendingProposal, PendingReadIndex,
    PendingTransfer,
};
use crate::consensus::config::ConsensusConfig;
use crate::consensus::engine::DedupTable;
use crate::consensus::error::ConsensusError;
use crate::consensus::log_store::{LogStore, VoteState};
use crate::consensus::state_machine::StateMachine;
use crate::consensus::transport::ConsensusTransport;
use crate::consensus::types::{ClusterStatus, LogIndex, NodeId, NodeRole, Term};
use parking_lot::RwLock;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::task::JoinSet;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

/// Raft 核心事件循环 Actor（单任务串行驱动所有状态迁移，网络 I/O 异步派发不阻塞主循环）。
pub struct RaftActor<SM, S, T>
where
    SM: StateMachine,
    S: LogStore,
    T: ConsensusTransport,
{
    pub(super) node_id: NodeId,
    pub(super) peers: Vec<NodeId>,
    pub(super) config: ConsensusConfig,
    pub(super) sm: SM,
    pub(super) dedup: DedupTable,
    pub(super) log_store: Arc<S>,
    pub(super) transport: Arc<T>,
    pub(super) status: Arc<RwLock<ClusterStatus>>,
    pub(super) cmd_tx: mpsc::Sender<ActorCommand<SM>>,
    pub(super) cmd_rx: mpsc::Receiver<ActorCommand<SM>>,
    pub(super) stop: CancellationToken,

    pub(super) role: NodeRole,
    pub(super) current_term: Term,
    pub(super) voted_for: Option<NodeId>,
    pub(super) leader_id: Option<NodeId>,
    pub(super) commit_index: LogIndex,
    pub(super) last_applied: LogIndex,
    pub(super) last_snapshot_index: LogIndex,
    pub(super) accepting_writes: bool,

    pub(super) votes_received: HashSet<NodeId>,
    pub(super) next_index: HashMap<NodeId, LogIndex>,
    pub(super) match_index: HashMap<NodeId, LogIndex>,
    pub(super) replicating: HashSet<NodeId>,
    pub(super) leader_noop_index: LogIndex,

    pub(super) pending_proposals: Vec<PendingProposal>,
    pub(super) pending_reads: Vec<PendingReadIndex>,
    pub(super) pending_applied_reads: Vec<PendingAppliedRead<SM>>,
    pub(super) next_read_round: u64,
    pub(super) pending_transfer: Option<PendingTransfer>,
    pub(super) incoming_snapshot: Option<IncomingSnapshot>,
    pub(super) in_flight_rpcs: JoinSet<()>,
    pub(super) rng_state: u64,
}

impl<SM, S, T> RaftActor<SM, S, T>
where
    SM: StateMachine,
    S: LogStore,
    T: ConsensusTransport,
{
    pub async fn run(mut self) {
        let mut election_deadline = Instant::now() + self.random_election_timeout();
        let mut heartbeat_deadline = Instant::now() + self.config.heartbeat_interval;

        loop {
            let sleep_until = match self.role {
                NodeRole::Leader => heartbeat_deadline,
                _ => election_deadline,
            };

            tokio::select! {
                _ = self.stop.cancelled() => {
                    break;
                }
                _ = tokio::time::sleep_until(sleep_until) => {
                    if self.role == NodeRole::Leader {
                        self.check_transfer_timeout();
                        self.broadcast_append_entries(None).await;
                        heartbeat_deadline = Instant::now() + self.config.heartbeat_interval;
                    } else {
                        self.start_election().await;
                        election_deadline = Instant::now() + self.random_election_timeout();
                        if self.role == NodeRole::Leader {
                            heartbeat_deadline = Instant::now() + self.config.heartbeat_interval;
                        }
                    }
                }
                Some(_) = self.in_flight_rpcs.join_next(), if !self.in_flight_rpcs.is_empty() => {}
                cmd = self.cmd_rx.recv() => {
                    let Some(cmd) = cmd else { break };
                    let reset_election = self.handle_command(cmd).await;
                    if reset_election {
                        election_deadline = Instant::now() + self.random_election_timeout();
                    }
                    if self.role == NodeRole::Leader {
                        self.drain_queued_proposals().await;
                    }
                }
            }

            self.publish_status();
        }

        self.fail_all_pending(ConsensusError::Draining);
        self.in_flight_rpcs.shutdown().await;
        if let Err(err) = self.run_store_blocking(LogStore::flush).await {
            tracing::error!(
                node_id = self.node_id,
                error = %err,
                "failed to flush raft log store during shutdown"
            );
        }
        self.accepting_writes = false;
        self.publish_status();
    }

    /// 将涉及磁盘写入与 `sync_data`/`sync_all` 的 `LogStore` 持久化操作隔离到 Tokio blocking 池执行，
    /// 避免阻塞 Raft 异步主循环所在的 worker 线程。
    pub(super) async fn run_store_blocking<R, F>(&self, op: F) -> Result<R, ConsensusError>
    where
        R: Send + 'static,
        F: FnOnce(&S) -> Result<R, ConsensusError> + Send + 'static,
    {
        let store = Arc::clone(&self.log_store);
        tokio::task::spawn_blocking(move || op(&store))
            .await
            .map_err(|err| {
                ConsensusError::storage(format!("raft log store blocking task failed: {err}"))
            })?
    }

    pub(super) fn cluster_size(&self) -> usize {
        self.peers.len() + 1
    }

    pub(super) fn quorum(&self) -> usize {
        self.cluster_size() / 2 + 1
    }

    fn random_election_timeout(&mut self) -> Duration {
        let min_ms = self.config.election_timeout_min.as_millis() as u64;
        let max_ms = self.config.election_timeout_max.as_millis() as u64;
        if max_ms <= min_ms {
            return Duration::from_millis(min_ms);
        }
        let mut x = self.rng_state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng_state = if x == 0 { 1 } else { x };
        let r = x.wrapping_mul(0x2545_F491_4F6C_DD1D);
        let span = max_ms - min_ms + 1;
        Duration::from_millis(min_ms + (r % span))
    }

    fn publish_status(&self) {
        let last_log_index = self.log_store.last_log_id().map(|id| id.index).unwrap_or(0);
        *self.status.write() = ClusterStatus {
            node_id: self.node_id,
            role: self.role,
            current_term: self.current_term,
            leader_id: self.leader_id,
            commit_index: self.commit_index,
            last_applied: self.last_applied,
            last_log_index,
            last_snapshot_index: self.last_snapshot_index,
            accepting_writes: self.accepting_writes,
        };
    }

    pub(super) async fn persist_vote(&self) {
        let vote = VoteState::new(self.current_term, self.voted_for);
        if let Err(err) = self
            .run_store_blocking(move |store| store.save_vote(vote))
            .await
        {
            tracing::error!(node_id = self.node_id, error = %err, "failed to persist raft vote state");
        }
    }

    pub(super) async fn step_down(&mut self, new_term: Term, leader: Option<NodeId>) {
        let was_leader = self.role == NodeRole::Leader;
        if new_term > self.current_term {
            self.current_term = new_term;
            self.voted_for = None;
            self.persist_vote().await;
        }
        self.role = NodeRole::Follower;
        self.leader_id = leader;
        self.votes_received.clear();
        self.replicating.clear();
        if was_leader {
            self.fail_leader_pending(ConsensusError::LeadershipLost);
            if let Some(transfer) = self.pending_transfer.take() {
                let _ = transfer.reply.send(Ok(()));
            }
        }
    }

    pub(super) async fn handle_command(&mut self, cmd: ActorCommand<SM>) -> bool {
        match cmd {
            ActorCommand::ProposeRaw { commands, reply } => {
                self.enqueue_proposals(vec![(commands, reply)]).await;
                false
            }
            ActorCommand::ReadIndex { reply } => {
                self.handle_read_index(reply).await;
                false
            }
            ActorCommand::LocalRead { query, reply } => {
                let resp = self.sm.query(&query);
                let _ = reply.send(resp);
                false
            }
            ActorCommand::WaitAppliedAndRead {
                target_index,
                query,
                reply,
            } => {
                if self.last_applied >= target_index {
                    let resp = self.sm.query(&query);
                    let _ = reply.send(Ok(resp));
                } else {
                    self.pending_applied_reads.push(PendingAppliedRead {
                        target_index,
                        query,
                        reply,
                    });
                }
                false
            }
            ActorCommand::TriggerSnapshot { reply } => {
                let _ = reply.send(self.create_snapshot().await);
                false
            }
            ActorCommand::TransferLeadership { target, reply } => {
                self.handle_transfer_leadership(target, reply).await;
                false
            }
            ActorCommand::BeginDrain { reply } => {
                self.accepting_writes = false;
                let _ = reply.send(());
                false
            }
            ActorCommand::InboundRpc {
                from,
                request,
                reply,
            } => self.handle_inbound_rpc(from, request, reply).await,
            ActorCommand::VoteResponse {
                from,
                term_sent,
                response,
            } => {
                self.handle_vote_response(from, term_sent, response).await;
                false
            }
            ActorCommand::AppendResponse {
                from,
                term_sent,
                last_sent_index,
                read_round,
                response,
            } => {
                self.handle_append_response(from, term_sent, last_sent_index, read_round, response)
                    .await;
                false
            }
            ActorCommand::SnapshotSent {
                from,
                term_sent,
                last_included_index,
                response,
            } => {
                self.handle_snapshot_sent(from, term_sent, last_included_index, response)
                    .await;
                false
            }
        }
    }

    fn fail_leader_pending(&mut self, error: ConsensusError) {
        for pending in self.pending_proposals.drain(..) {
            let _ = pending.reply.send(Err(error.clone()));
        }
        for read in self.pending_reads.drain(..) {
            let _ = read.reply.send(Err(error.clone()));
        }
    }

    fn fail_all_pending(&mut self, error: ConsensusError) {
        self.fail_leader_pending(error.clone());
        for read in self.pending_applied_reads.drain(..) {
            let _ = read.reply.send(Err(error.clone()));
        }
        if let Some(transfer) = self.pending_transfer.take() {
            let _ = transfer.reply.send(Err(error));
        }
    }
}
