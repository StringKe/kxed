use super::super::{SqlTaskStore, TaskStoreError};
use std::future::Future;
use tokio::sync::OwnedSemaphorePermit;

impl SqlTaskStore {
    /// 闸门在排队等许可时才计入调用方的期限；工作在拿到许可后才构造。
    /// 工作内部不能再取许可：闸门只有 1 个许可时会永远等待。
    pub(in crate::storage::sql) fn gated<T, F>(
        &self,
        work: impl FnOnce(SqlTaskStore) -> F + Send + 'static,
    ) -> crate::TaskFuture<'_, Result<T, TaskStoreError>>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, TaskStoreError>> + Send + 'static,
    {
        Box::pin(async move {
            let permit = self.control_permit().await;
            self.with_permit(permit, work).await
        })
    }

    pub(in crate::storage::sql) fn background<T, F>(
        &self,
        work: impl FnOnce(SqlTaskStore) -> F + Send + 'static,
    ) -> crate::TaskFuture<'_, Result<T, TaskStoreError>>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, TaskStoreError>> + Send + 'static,
    {
        Box::pin(async move {
            let permit = self.background_permit().await;
            self.with_permit(permit, work).await
        })
    }

    /// 带许可的工作在独立任务里跑完才交还许可：调用方放弃后语句仍占着连接，许可要一直计入闸门。
    pub(in crate::storage::sql) async fn with_permit<T, F>(
        &self,
        permit: Option<OwnedSemaphorePermit>,
        work: impl FnOnce(SqlTaskStore) -> F,
    ) -> Result<T, TaskStoreError>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, TaskStoreError>> + Send + 'static,
    {
        let work = work(self.clone());
        let Some(permit) = permit else {
            return work.await;
        };
        self.detach(|_| async move {
            let _permit = permit;
            work.await
        })
        .await
    }

    pub(in crate::storage::sql) async fn control_permit(&self) -> Option<OwnedSemaphorePermit> {
        self.control_gate.as_ref()?.foreground().await
    }

    pub(in crate::storage::sql) async fn background_permit(&self) -> Option<OwnedSemaphorePermit> {
        if !self.gate_background {
            return None;
        }
        self.control_gate.as_ref()?.background().await
    }
}
