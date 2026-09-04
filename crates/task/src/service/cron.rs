use super::cron_admit::CronTemplateInput;
use super::{ServiceInner, TaskService};
use crate::codec::encode_bounded;
use crate::cron::CronControl;
use crate::runtime::CronRecord;
use crate::{
    CronCancelOutcome, CronControlError, CronHandle, CronLookupError, CronOccurrence,
    CronOccurrenceCursor, CronReadError, CronSchedule, CronScheduleError, CronScheduleId,
    TaskOptions, TaskSpec, TaskSubmitError, MAX_CRON_OCCURRENCE_PAGE,
};
use std::any::TypeId;
use std::marker::PhantomData;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::Ordering;
use std::sync::Arc;

impl TaskService {
    pub async fn schedule_cron<T: TaskSpec>(
        &self,
        task: T,
        schedule: CronSchedule,
        options: TaskOptions,
    ) -> Result<CronHandle<T>, CronScheduleError> {
        self.check_cron_admission()?;
        options.validate_cron_for::<T>()?;
        let runner = self
            .inner
            .registry
            .runner::<T>()
            .ok_or(CronScheduleError::NoExecutor)?;
        let payload_limit = self
            .inner
            .settings
            .scheduled_bytes
            .min(T::MAX_ENCODED_INPUT_BYTES);
        let payload =
            std::panic::catch_unwind(AssertUnwindSafe(|| encode_bounded(&task, payload_limit)))
                .map_err(|_| CronScheduleError::Serialization)?
                .map_err(|error| match error {
                    postcard::Error::SerializeBufferFull => CronScheduleError::TooLarge,
                    _ => CronScheduleError::Serialization,
                })?;
        let (record, fresh) = self
            .insert_cron_template(CronTemplateInput {
                kind: T::KIND,
                identity: T::IDENTITY,
                version: T::VERSION,
                type_id: TypeId::of::<T>(),
                expression: Arc::from(schedule.normalized()),
                payload,
                runner,
                options,
            })
            .await?;
        self.publish_new_schedule(&record, fresh).await?;
        Ok(self.make_cron_handle(record))
    }

    pub fn lookup_schedule<T: TaskSpec>(
        &self,
        id: CronScheduleId,
    ) -> Result<CronHandle<T>, CronLookupError> {
        let record = self
            .inner
            .runtime
            .cron
            .lookup(id)
            .ok_or(CronLookupError::NotFound)?;
        if record.kind != T::KIND || record.type_id != TypeId::of::<T>() {
            return Err(CronLookupError::TypeMismatch {
                expected_kind: T::KIND,
                actual_kind: record.kind,
            });
        }
        if record.identity != T::IDENTITY || record.version != T::VERSION {
            return Err(CronLookupError::SchemaMismatch);
        }
        Ok(self.make_cron_handle(record))
    }

    pub(super) fn make_cron_handle<T: TaskSpec>(&self, record: Arc<CronRecord>) -> CronHandle<T> {
        let id = record.id;
        let control: Arc<dyn CronControl<T>> = Arc::new(LocalCronControl::<T> {
            owner: self.inner.clone(),
            record,
            marker: PhantomData,
        });
        CronHandle::new(id, control)
    }

    pub(super) fn check_cron_admission(&self) -> Result<(), CronScheduleError> {
        self.check_external_admission()
            .map_err(|error| match error {
                TaskSubmitError::ForbiddenOrigin => CronScheduleError::ForbiddenOrigin,
                _ => CronScheduleError::Closed,
            })
    }
}

struct LocalCronControl<T> {
    owner: Arc<ServiceInner>,
    record: Arc<CronRecord>,
    marker: PhantomData<T>,
}

impl<T: TaskSpec> CronControl<T> for LocalCronControl<T> {
    fn cancel(&self) -> crate::TaskFuture<'_, Result<CronCancelOutcome, CronControlError>> {
        Box::pin(async move {
            if self.owner.runtime.done.load(Ordering::Acquire) {
                return Err(CronControlError::Closed);
            }
            let outcome = self
                .owner
                .runtime
                .cron
                .cancel(self.record.id)
                .unwrap_or(CronCancelOutcome::AlreadyCancelled);
            if outcome == CronCancelOutcome::Cancelled {
                self.owner
                    .runtime
                    .metrics
                    .record_occurrence(crate::metrics::CronOccurrenceOutcome::Cancelled);
            }
            Ok(outcome)
        })
    }

    fn occurrences(
        &self,
        cursor: CronOccurrenceCursor,
        limit: usize,
    ) -> crate::TaskFuture<'_, Result<Vec<CronOccurrence<T>>, CronReadError>> {
        Box::pin(async move {
            if !(1..=MAX_CRON_OCCURRENCE_PAGE).contains(&limit) {
                return Err(CronReadError::InvalidLimit);
            }
            let after = match cursor {
                CronOccurrenceCursor::Start => None,
                CronOccurrenceCursor::After(id) if id.schedule_id() == self.record.id => Some(id),
                CronOccurrenceCursor::After(_) => return Err(CronReadError::InvalidCursor),
            };
            let service = TaskService {
                inner: self.owner.clone(),
            };
            let occurrences = self
                .record
                .occurrences()
                .into_iter()
                .filter(|occurrence| after.is_none_or(|after| occurrence.id > after))
                .filter_map(|occurrence| {
                    let entry = self.owner.runtime.lookup(occurrence.task_id)?;
                    Some(CronOccurrence::new(
                        occurrence.id,
                        service.make_handle(entry),
                    ))
                })
                .take(limit)
                .collect();
            Ok(occurrences)
        })
    }
}
