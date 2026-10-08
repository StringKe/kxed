use crate::cron::CronControl;
use crate::durable::DurableRuntime;
use crate::service::{ServiceInner, TaskService};
use crate::storage::{CronOccurrenceQuery, TaskStoreError};
use crate::{
    CronCancelOutcome, CronControlError, CronOccurrence, CronOccurrenceCursor, CronReadError,
    CronScheduleId, TaskFuture, TaskSpec, MAX_CRON_OCCURRENCE_PAGE,
};
use std::marker::PhantomData;
use std::sync::Arc;

pub(super) struct StoredCronControl<T> {
    pub owner: Arc<ServiceInner>,
    pub id: CronScheduleId,
    pub incarnation: [u8; 16],
    /// 同 id 可能换成新代次：待认领的旧记录与 `declare_cron` 的命名计划。
    pub replaceable: bool,
    pub marker: PhantomData<T>,
}

impl<T> StoredCronControl<T> {
    /// 旧记录被认领时原地换代，没有已取消的中间状态；落空的取消若仍看到生效的其他代次，不能报告为已停止。
    async fn superseded(&self, durable: &DurableRuntime) -> Result<bool, CronControlError> {
        let current = tokio::time::timeout(
            self.owner.settings.control_deadline(),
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
            let cancelled = tokio::time::timeout(self.owner.settings.control_deadline(), request)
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
                self.owner.settings.control_deadline(),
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
