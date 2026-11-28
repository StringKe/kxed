use super::admission::Prepared;
use super::{TaskService, TaskServiceError};
use crate::task::storage::{SqlTaskStore, TaskStore, TaskStoreError};
use crate::task::{
    InstanceTrigger, TaskHandle, TaskOptionsError, TaskSettings, TaskSpec, TaskSubmitError,
};
use std::sync::Arc;

impl TaskService {
    /// 用 SQL 存储建立持久 service，等同 `with_storage(.., Arc::new(store))`：SQL 存储经任一入口都能 `.within(&txn)`。
    pub async fn with_sql_storage(
        settings: TaskSettings,
        state: kxed_core::plugin::AppState,
        store: SqlTaskStore,
    ) -> Result<Self, TaskServiceError> {
        let shared: Arc<dyn TaskStore> = Arc::new(store);
        Self::with_storage(settings, state, shared).await
    }

    /// `Submit::within` 的入口：在调用方的 sea-orm 事务里接纳，事务回滚则记录不存在，提交后才会被领取。
    /// 事务必须开在 Task 存储所在的同一数据库与 schema 上；handler 的外部副作用仍需幂等。
    pub(crate) async fn admit_within<T: TaskSpec, C: sea_orm::ConnectionTrait>(
        &self,
        connection: &C,
        task: T,
        trigger: InstanceTrigger,
        options: crate::task::TaskOptions,
    ) -> Result<TaskHandle<T>, TaskSubmitError> {
        if options.cancellation().is_some() {
            return Err(self.fail(TaskSubmitError::InvalidOptions(
                TaskOptionsError::TransactionLinkedCancellation,
            )));
        }
        let (Some(durable), Some(store)) = (self.inner.durable.get(), self.inner.sql.get()) else {
            return Err(self.fail(TaskSubmitError::TransactionUnsupported));
        };
        let Prepared {
            options,
            timing,
            payload,
            identity,
            plain,
            ..
        } = self
            .prepare(&task, trigger, options)
            .map_err(|error| self.fail(error))?;
        #[cfg(feature = "testing")]
        let recorded = timing.recorded(T::NAME, &plain, &options);
        let _ = plain;
        let actor = kxed_core::audit::current_actor();
        let admission = self
            .stored_admission::<T>((payload, &identity), &timing, &options, actor)
            .map_err(|error| self.fail(error))?;
        let due = admission.due_unix_ms;
        let id = store
            .admit_within(connection, admission)
            .await
            .map_err(|error| {
                self.fail(match error {
                    TaskStoreError::IdempotencyConflict => TaskSubmitError::IdempotencyConflict,
                    error => TaskSubmitError::Storage(error),
                })
            })?;
        // 调用方提交前领取读不到这条记录；提前唤醒只多一次空领取，提交后的到期仍由轮询兜底。
        durable.signals.admitted_due(T::MODE, due);
        #[cfg(feature = "testing")]
        crate::task::testing::submitted_within(id, recorded);
        Ok(self.stored_handle(id))
    }
}
