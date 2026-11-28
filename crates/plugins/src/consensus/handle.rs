use crate::consensus::engine::ConsensusEngine;
use crate::consensus::error::ConsensusError;
use crate::consensus::state_machine::StateMachine;
use crate::consensus::types::{ClientRequestId, ClusterStatus, NodeId, SnapshotMeta};
use parking_lot::RwLock;
use std::sync::Arc;

/// 注入到 `AppCtx` 中的强类型共识句柄。
/// 在 `Plugin::build` 注入，供下游插件与 handler 执行提案、线性一致读、快照与 Leadership Transfer。
pub struct ConsensusHandle<SM: StateMachine> {
    inner: Arc<RwLock<Option<Arc<dyn ConsensusEngine<SM>>>>>,
}

impl<SM: StateMachine> Clone for ConsensusHandle<SM> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<SM: StateMachine> ConsensusHandle<SM> {
    pub(crate) fn unbound() -> Self {
        Self {
            inner: Arc::new(RwLock::new(None)),
        }
    }

    pub fn from_engine(engine: Arc<dyn ConsensusEngine<SM>>) -> Self {
        Self {
            inner: Arc::new(RwLock::new(Some(engine))),
        }
    }

    pub(crate) fn bind(&self, engine: Arc<dyn ConsensusEngine<SM>>) {
        *self.inner.write() = Some(engine);
    }

    pub(crate) fn unbind(&self) -> Option<Arc<dyn ConsensusEngine<SM>>> {
        self.inner.write().take()
    }

    fn engine(&self) -> Result<Arc<dyn ConsensusEngine<SM>>, ConsensusError> {
        self.inner
            .read()
            .as_ref()
            .cloned()
            .ok_or(ConsensusError::NotStarted)
    }

    /// 提交单条状态机写命令。
    pub async fn propose(&self, command: SM::Command) -> Result<SM::Response, ConsensusError> {
        self.engine()?.propose(command, None).await
    }

    /// 提交带幂等标识 `(client_id, request_seq)` 的单条状态机写命令，防止重试或切主双写。
    pub async fn propose_idempotent(
        &self,
        command: SM::Command,
        request_id: ClientRequestId,
    ) -> Result<SM::Response, ConsensusError> {
        self.engine()?.propose(command, Some(request_id)).await
    }

    /// 批量提交多条状态机写命令（支持每条携带可选幂等标识），享受底层 WAL 组提交。
    pub async fn propose_batch(
        &self,
        commands: Vec<(SM::Command, Option<ClientRequestId>)>,
    ) -> Result<Vec<SM::Response>, ConsensusError> {
        self.engine()?.propose_batch(commands).await
    }

    /// 执行线性一致只读查询（在集群模式下经 ReadIndex 确认多数派后再读状态机）。
    pub async fn read(&self, query: SM::Query) -> Result<SM::QueryResponse, ConsensusError> {
        self.engine()?.linearizable_read(query).await
    }

    /// 执行本地弱一致只读查询（不等待 ReadIndex 多数派确认）。
    pub async fn local_read(&self, query: SM::Query) -> Result<SM::QueryResponse, ConsensusError> {
        self.engine()?.local_read(query).await
    }

    /// 获取当前节点角色、任期、Leader、日志提交与应用进度。
    pub fn status(&self) -> Result<ClusterStatus, ConsensusError> {
        Ok(self.engine()?.status())
    }

    /// 主动触发快照落盘与前缀日志清理。
    pub async fn trigger_snapshot(&self) -> Result<SnapshotMeta, ConsensusError> {
        self.engine()?.trigger_snapshot().await
    }

    /// 若本节点为 Leader，将领导权平滑转移给目标节点（`None` 自动选择最新 Follower）。
    pub async fn transfer_leadership(&self, target: Option<NodeId>) -> Result<(), ConsensusError> {
        self.engine()?.transfer_leadership(target).await
    }
}
