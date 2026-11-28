use crate::log_store::LogStore;
use crate::transport::ConsensusTransport;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

pub(super) struct DynLogStore(pub(super) Arc<dyn LogStore>);

impl LogStore for DynLogStore {
    fn save_vote(&self, vote: crate::log_store::VoteState) -> Result<(), crate::ConsensusError> {
        self.0.save_vote(vote)
    }

    fn read_vote(&self) -> Result<crate::log_store::VoteState, crate::ConsensusError> {
        self.0.read_vote()
    }

    fn append_batch(&self, entries: &[crate::LogEntry]) -> Result<(), crate::ConsensusError> {
        self.0.append_batch(entries)
    }

    fn read_range(
        &self,
        start: crate::LogIndex,
        end_exclusive: crate::LogIndex,
    ) -> Result<Vec<crate::LogEntry>, crate::ConsensusError> {
        self.0.read_range(start, end_exclusive)
    }

    fn last_log_id(&self) -> Result<crate::LogId, crate::ConsensusError> {
        self.0.last_log_id()
    }

    fn first_log_index(&self) -> Result<crate::LogIndex, crate::ConsensusError> {
        self.0.first_log_index()
    }

    fn entry_term(
        &self,
        index: crate::LogIndex,
    ) -> Result<Option<crate::Term>, crate::ConsensusError> {
        self.0.entry_term(index)
    }

    fn truncate_from(&self, from_index: crate::LogIndex) -> Result<(), crate::ConsensusError> {
        self.0.truncate_from(from_index)
    }

    fn purge_up_to(
        &self,
        up_to_index: crate::LogIndex,
        up_to_term: crate::Term,
    ) -> Result<(), crate::ConsensusError> {
        self.0.purge_up_to(up_to_index, up_to_term)
    }

    fn save_snapshot(&self, snapshot: &crate::Snapshot) -> Result<(), crate::ConsensusError> {
        self.0.save_snapshot(snapshot)
    }

    fn load_snapshot(&self) -> Result<Option<crate::Snapshot>, crate::ConsensusError> {
        self.0.load_snapshot()
    }

    fn flush(&self) -> Result<(), crate::ConsensusError> {
        self.0.flush()
    }
}

pub(super) struct DynTransport(pub(super) Arc<dyn ConsensusTransport>);

#[async_trait::async_trait]
impl ConsensusTransport for DynTransport {
    async fn send_rpc(
        &self,
        target: crate::NodeId,
        request: crate::transport::ConsensusRpc,
    ) -> Result<crate::transport::ConsensusRpcResponse, crate::ConsensusError> {
        self.0.send_rpc(target, request).await
    }

    async fn serve(
        &self,
        handler: Arc<dyn crate::transport::RpcHandler>,
        stop: CancellationToken,
    ) -> Result<(), crate::ConsensusError> {
        self.0.serve(handler, stop).await
    }
}
