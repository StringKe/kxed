use crate::consensus::log_store::LogStore;
use crate::consensus::transport::ConsensusTransport;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

pub(super) struct DynLogStore(pub(super) Arc<dyn LogStore>);

impl LogStore for DynLogStore {
    fn save_vote(
        &self,
        vote: crate::consensus::log_store::VoteState,
    ) -> Result<(), crate::consensus::ConsensusError> {
        self.0.save_vote(vote)
    }

    fn read_vote(
        &self,
    ) -> Result<crate::consensus::log_store::VoteState, crate::consensus::ConsensusError> {
        self.0.read_vote()
    }

    fn append_batch(
        &self,
        entries: &[crate::consensus::LogEntry],
    ) -> Result<(), crate::consensus::ConsensusError> {
        self.0.append_batch(entries)
    }

    fn read_range(
        &self,
        start: crate::consensus::LogIndex,
        end_exclusive: crate::consensus::LogIndex,
    ) -> Result<Vec<crate::consensus::LogEntry>, crate::consensus::ConsensusError> {
        self.0.read_range(start, end_exclusive)
    }

    fn last_log_id(&self) -> Result<crate::consensus::LogId, crate::consensus::ConsensusError> {
        self.0.last_log_id()
    }

    fn first_log_index(
        &self,
    ) -> Result<crate::consensus::LogIndex, crate::consensus::ConsensusError> {
        self.0.first_log_index()
    }

    fn entry_term(
        &self,
        index: crate::consensus::LogIndex,
    ) -> Result<Option<crate::consensus::Term>, crate::consensus::ConsensusError> {
        self.0.entry_term(index)
    }

    fn truncate_from(
        &self,
        from_index: crate::consensus::LogIndex,
    ) -> Result<(), crate::consensus::ConsensusError> {
        self.0.truncate_from(from_index)
    }

    fn purge_up_to(
        &self,
        up_to_index: crate::consensus::LogIndex,
        up_to_term: crate::consensus::Term,
    ) -> Result<(), crate::consensus::ConsensusError> {
        self.0.purge_up_to(up_to_index, up_to_term)
    }

    fn save_snapshot(
        &self,
        snapshot: &crate::consensus::Snapshot,
    ) -> Result<(), crate::consensus::ConsensusError> {
        self.0.save_snapshot(snapshot)
    }

    fn load_snapshot(
        &self,
    ) -> Result<Option<crate::consensus::Snapshot>, crate::consensus::ConsensusError> {
        self.0.load_snapshot()
    }

    fn flush(&self) -> Result<(), crate::consensus::ConsensusError> {
        self.0.flush()
    }
}

pub(super) struct DynTransport(pub(super) Arc<dyn ConsensusTransport>);

#[async_trait::async_trait]
impl ConsensusTransport for DynTransport {
    async fn send_rpc(
        &self,
        target: crate::consensus::NodeId,
        request: crate::consensus::transport::ConsensusRpc,
    ) -> Result<crate::consensus::transport::ConsensusRpcResponse, crate::consensus::ConsensusError>
    {
        self.0.send_rpc(target, request).await
    }

    async fn serve(
        &self,
        handler: Arc<dyn crate::consensus::transport::RpcHandler>,
        stop: CancellationToken,
    ) -> Result<(), crate::consensus::ConsensusError> {
        self.0.serve(handler, stop).await
    }
}
