use crate::task::cron::CronControl;
use crate::task::durable::DurableRuntime;
use crate::task::service::{ServiceInner, TaskService};
use crate::task::storage::{CronOccurrenceQuery, TaskStoreError};
use crate::task::{
    CronCancelOutcome, CronControlError, CronOccurrence, CronOccurrenceCursor, CronReadError,
    CronScheduleId, TaskFuture, TaskSpec, MAX_CRON_OCCURRENCE_PAGE,
};
use std::marker::PhantomData;
use std::sync::Arc;

pub(super) struct StoredCronControl<T> {
    pub owner: Arc<ServiceInner>,
    pub id: CronScheduleId,
    pub incarnation: [u8; 16],
    /// 标识同 ID 记录是否可能被原地替换为新代次（待认领模板与 `declare_cron` 命名计划）。
    pub replaceable: bool,
    pub marker: PhantomData<T>,
}

impl<T> StoredCronControl<T> {
    /// 取消未命中原代次时回查当前记录，若存在未取消的新代次则报告 `Superseded`。
    async fn superseded(&self, durable: &DurableRuntime) -> Result<bool, CronControlError> {
        let current = tokio::time::timeout(
            self.owner.settings.control_timeout(),
            durable.store.get_cron(self.id),
        )
        .await
        .map_err(|_| CronControlError::Storage(TaskStoreError::Unavailable))?
        .map_err(CronControlError::Storage)?;
        Ok(current
            .is_some_and(|record| !record.cancelled && record.incarnation != self.incarnation))
    }
}

impl<T: TaskSpec> CronControl<T> for StoredCronControl<T> {
    fn cancel(&self) -> TaskFuture<'_, Result<CronCancelOutcome, CronControlError>> {
        Box::pin(async move {
            let durable = self.owner.durable.get().ok_or(CronControlError::Closed)?;
            let request = durable.store.cancel_cron(
                self.id,
                self.incarnation,
                self.owner.settings.result_ttl,
                kxed_core::audit::current_actor(),
            );
            let cancelled = tokio::time::timeout(self.owner.settings.control_timeout(), request)
                .await
                .map_err(|_| CronControlError::Storage(TaskStoreError::CronCommitUnknown(self.id)))?
                .map_err(CronControlError::Storage)?;
            if cancelled {
                return Ok(CronCancelOutcome::Cancelled);
            }
            if self.replaceable && self.superseded(durable).await? {
                return Ok(CronCancelOutcome::Superseded);
            }
            Ok(CronCancelOutcome::AlreadyCancelled)
        })
    }

    fn occurrences(
        &self,
        cursor: CronOccurrenceCursor,
        limit: usize,
    ) -> TaskFuture<'_, Result<Vec<CronOccurrence<T>>, CronReadError>> {
        Box::pin(async move {
            if !(1..=MAX_CRON_OCCURRENCE_PAGE).contains(&limit) {
                return Err(CronReadError::InvalidLimit);
            }
            let after = match cursor {
                CronOccurrenceCursor::Start => None,
                CronOccurrenceCursor::After(id)
                    if id.schedule_id() == self.id && id.sequence() == 0 =>
                {
                    Some(id)
                }
                CronOccurrenceCursor::After(_) => return Err(CronReadError::InvalidCursor),
            };
            let durable = self.owner.durable.get().ok_or(CronReadError::Closed)?;
            let request = CronOccurrenceQuery {
                id: self.id,
                incarnation: self.incarnation,
                after,
                limit,
            };
            let occurrences = tokio::time::timeout(
                self.owner.settings.control_timeout(),
                durable.store.cron_occurrences(request),
            )
            .await
            .map_err(|_| CronReadError::Storage(TaskStoreError::Unavailable))?
            .map_err(CronReadError::Storage)?;
            let service = TaskService {
                inner: self.owner.clone(),
            };
            Ok(occurrences
                .into_iter()
                .map(|item| CronOccurrence::new(item.id, service.stored_handle(item.task_id)))
                .collect())
        })
    }
}
