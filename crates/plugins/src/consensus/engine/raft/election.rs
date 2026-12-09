use super::actor::RaftActor;
use super::{ActorCommand, PendingTransfer};
use crate::consensus::error::ConsensusError;
use crate::consensus::log_store::LogStore;
use crate::consensus::state_machine::StateMachine;
use crate::consensus::transport::{
    ConsensusRpc, ConsensusRpcResponse, ConsensusTransport, RequestVoteReq, RequestVoteResp,
    TimeoutNowReq, TimeoutNowResp,
};
use crate::consensus::types::{LogEntry, NodeId, NodeRole, Term};
use std::sync::Arc;
use tokio::sync::oneshot;
use tokio::time::Instant;

impl<SM, S, T> RaftActor<SM, S, T>
where
    SM: StateMachine,
    S: LogStore,
    T: ConsensusTransport,
{
    pub(super) async fn start_election(&mut self) {
        self.current_term += 1;
        self.role = NodeRole::Candidate;
        self.voted_for = Some(self.node_id);
        self.leader_id = None;
        self.votes_received.clear();
        self.votes_received.insert(self.node_id);
        self.persist_vote().await;

        tracing::debug!(
            node_id = self.node_id,
            term = self.current_term,
            "starting raft election"
        );

        if self.votes_received.len() >= self.quorum() {
            self.become_leader().await;
            return;
        }

        let last_log = self.log_store.last_log_id().unwrap_or_default();
        let req = RequestVoteReq {
            term: self.current_term,
            candidate_id: self.node_id,
            last_log_index: last_log.index,
            last_log_term: last_log.term,
        };

        for &peer in &self.peers {
            let transport = Arc::clone(&self.transport);
            let tx = self.cmd_tx.clone();
            let term_sent = self.current_term;
            let rpc = ConsensusRpc::RequestVote(req.clone());
            self.in_flight_rpcs.spawn(async move {
                if let Ok(ConsensusRpcResponse::RequestVote(resp)) =
                    transport.send_rpc(peer, rpc).await
                {
                    let _ = tx
                        .send(ActorCommand::VoteResponse {
                            from: peer,
                            term_sent,
                            response: resp,
                        })
                        .await;
                }
            });
        }
    }

    async fn become_leader(&mut self) {
        self.role = NodeRole::Leader;
        self.leader_id = Some(self.node_id);
        self.replicating.clear();

        let last_index = self.log_store.last_log_id().map(|id| id.index).unwrap_or(0);
        let noop_index = last_index + 1;
        let noop = LogEntry::blank(noop_index, self.current_term);
        if let Err(err) = self
            .run_store_blocking(move |store| store.append_batch(&[noop]))
            .await
        {
            tracing::error!(node_id = self.node_id, error = %err, "failed to append leader no-op");
            self.step_down(self.current_term, None).await;
            return;
        }
        self.leader_noop_index = noop_index;

        for &peer in &self.peers {
            self.next_index.insert(peer, noop_index);
            self.match_index.insert(peer, 0);
        }

        tracing::info!(
            node_id = self.node_id,
            term = self.current_term,
            noop_index,
            "became raft leader"
        );
        metrics::counter!("kxed_consensus_elections_won_total").increment(1);

        self.advance_commit_index().await;
        self.broadcast_append_entries(None).await;
    }

    pub(super) async fn on_request_vote(&mut self, req: RequestVoteReq) -> (RequestVoteResp, bool) {
        if req.term < self.current_term {
            return (
                RequestVoteResp {
                    term: self.current_term,
                    vote_granted: false,
                },
                false,
            );
        }

        if req.term > self.current_term {
            self.step_down(req.term, None).await;
        }

        let last_log = self.log_store.last_log_id().unwrap_or_default();
        let log_up_to_date =
            (req.last_log_term, req.last_log_index) >= (last_log.term, last_log.index);
        let can_vote = self.voted_for.is_none() || self.voted_for == Some(req.candidate_id);

        if can_vote && log_up_to_date {
            self.voted_for = Some(req.candidate_id);
            self.persist_vote().await;
            return (
                RequestVoteResp {
                    term: self.current_term,
                    vote_granted: true,
                },
                true,
            );
        }

        (
            RequestVoteResp {
                term: self.current_term,
                vote_granted: false,
            },
            false,
        )
    }

    pub(super) async fn handle_vote_response(
        &mut self,
        from: NodeId,
        term_sent: Term,
        resp: RequestVoteResp,
    ) {
        if resp.term > self.current_term {
            self.step_down(resp.term, None).await;
            return;
        }
        if self.role != NodeRole::Candidate || self.current_term != term_sent {
            return;
        }
        if resp.vote_granted {
            self.votes_received.insert(from);
            if self.votes_received.len() >= self.quorum() {
                self.become_leader().await;
            }
        }
    }

    pub(super) async fn handle_transfer_leadership(
        &mut self,
        target: Option<NodeId>,
        reply: oneshot::Sender<Result<(), ConsensusError>>,
    ) {
        if self.role != NodeRole::Leader {
            let _ = reply.send(Err(ConsensusError::NotLeader {
                leader_id: self.leader_id,
            }));
            return;
        }
        if self.peers.is_empty() {
            let _ = reply.send(Ok(()));
            return;
        }

        let chosen = match target {
            Some(id) if self.peers.contains(&id) => id,
            Some(id) => {
                let _ = reply.send(Err(ConsensusError::transfer_failed(format!(
                    "target node {id} is not a cluster peer"
                ))));
                return;
            }
            None => *self
                .peers
                .iter()
                .max_by_key(|&&p| self.match_index.get(&p).copied().unwrap_or(0))
                .expect("peers non-empty"),
        };

        self.pending_transfer = Some(PendingTransfer {
            target: chosen,
            deadline: Instant::now() + self.config.proposal_timeout,
            timeout_sent: false,
            reply,
        });
        self.maybe_send_timeout_now().await;
    }

    pub(super) async fn maybe_send_timeout_now(&mut self) {
        let Some(transfer) = self.pending_transfer.as_mut() else {
            return;
        };
        if transfer.timeout_sent {
            return;
        }
        let target = transfer.target;
        let last_index = self.log_store.last_log_id().map(|id| id.index).unwrap_or(0);
        let peer_match = self.match_index.get(&target).copied().unwrap_or(0);
        if peer_match >= last_index {
            transfer.timeout_sent = true;
            let transport = Arc::clone(&self.transport);
            let req = ConsensusRpc::TimeoutNow(TimeoutNowReq {
                term: self.current_term,
                leader_id: self.node_id,
            });
            self.in_flight_rpcs.spawn(async move {
                let _ = transport.send_rpc(target, req).await;
            });
        } else {
            self.replicate_to_peer(target, None, true).await;
        }
    }

    pub(super) fn check_transfer_timeout(&mut self) {
        if let Some(ref transfer) = self.pending_transfer {
            if Instant::now() >= transfer.deadline {
                if let Some(expired) = self.pending_transfer.take() {
                    let _ = expired.reply.send(Err(ConsensusError::transfer_failed(
                        "target follower did not take leadership before timeout",
                    )));
                }
            }
        }
    }

    pub(super) async fn on_timeout_now(&mut self, req: TimeoutNowReq) -> TimeoutNowResp {
        if req.term < self.current_term {
            return TimeoutNowResp {
                term: self.current_term,
                started_election: false,
            };
        }
        if req.term > self.current_term {
            self.step_down(req.term, Some(req.leader_id)).await;
        }
        self.start_election().await;
        TimeoutNowResp {
            term: self.current_term,
            started_election: true,
        }
    }
}
