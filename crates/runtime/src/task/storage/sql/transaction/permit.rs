use super::super::{SqlTaskStore, TaskStoreError};
use std::future::Future;
use tokio::sync::OwnedSemaphorePermit;

impl SqlTaskStore {
    /// 在排队等待控制面许可期间计入调用方期限，取得许可后再构造工作体（内部禁止重入获取同闸门许可，以免单许可池死锁）。
    pub(in crate::task::storage::sql) fn gated<T, F>(
        &self,
        work: impl FnOnce(SqlTaskStore) -> F + Send + 'static,
    ) -> crate::task::TaskFuture<'_, Result<T, TaskStoreError>>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, TaskStoreError>> + Send + 'static,
    {
        Box::pin(async move {
            let permit = self.control_permit().await;
            self.with_permit(permit, work).await
        })
    }

    pub(in crate::task::storage::sql) fn background<T, F>(
        &self,
        work: impl FnOnce(SqlTaskStore) -> F + Send + 'static,
    ) -> crate::task::TaskFuture<'_, Result<T, TaskStoreError>>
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
    pub(in crate::task::storage::sql) async fn with_permit<T, F>(
        &self,
        permit: Option<OwnedSemaphorePermit>,
        work: impl FnOnce(SqlTaskStore) -> F,
    ) -> Result<T, TaskStoreError>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, TaskStoreError>> + Send + 'static,
    {
        let work = Box::pin(work(self.clone()));
        let Some(permit) = permit else {
            return work.await;
        };
        self.detach(|_| async move {
            let _permit = permit;
            work.await
        })
        .await
    }

    pub(in crate::task::storage::sql) async fn control_permit(
        &self,
    ) -> Option<OwnedSemaphorePermit> {
        self.control_gate.as_ref()?.foreground().await
    }

    pub(in crate::task::storage::sql) async fn background_permit(
        &self,
    ) -> Option<OwnedSemaphorePermit> {
        if !self.gate_background {
            return None;
        }
        self.control_gate.as_ref()?.background().await
    }
}
