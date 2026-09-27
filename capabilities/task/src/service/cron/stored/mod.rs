use crate::durable::cron::template::Template;
use crate::durable::DurableRuntime;
use crate::runtime::{deadline_after, InflightGuard};
use crate::service::TaskService;
use crate::storage::{CronAdmission, StoredCronSchedule, StoredTaskType, TaskStoreError};
use crate::{
    CronHandle, CronLookupError, CronSchedule, CronScheduleError, CronScheduleId, TaskOptions,
    TaskSpec, TriggerError,
};
use bytes::Bytes;
use std::marker::PhantomData;
use std::sync::Arc;

mod control;

impl TaskService {
    pub(in crate::service) async fn schedule_stored<T: TaskSpec>(
        &self,
        durable: &DurableRuntime,
        payload: Bytes,
        schedule: CronSchedule,
        options: TaskOptions,
    ) -> Result<CronHandle<T>, CronScheduleError> {
        if T::MODE == crate::TaskMode::Normal
            && !self
                .inner
                .runtime
                .result_pool
                .accepts(options.max_encoded_result_bytes())
        {
            return Err(CronScheduleError::TooLarge);
        }
        let legacy = schedule
            .legacy()
            .map(|legacy| Template::new(T::MODE, legacy, payload.clone(), &options).encode())
            .transpose()
            .map_err(|_| CronScheduleError::TooLarge)?;
        let template = Template::new(T::MODE, schedule.persisted(), payload, &options);
        let id = template
            .id(T::IDENTITY, T::VERSION)
            .map_err(CronScheduleError::Storage)?;
        let input = template.encode().map_err(|_| CronScheduleError::TooLarge)?;
        let fingerprint = blake3::derive_key("kxed.task.cron.template.v1", &input);
        let task_type = StoredTaskType {
            kind: T::KIND,
            identity: T::IDENTITY.to_owned(),
            version: T::VERSION,
        };
        let deadline = deadline_after(self.inner.settings.admission_deadline);
        let _inflight = {
            let _admission = self
                .inner
                .runtime
                .admission
                .read()
                .unwrap_or_else(|error| error.into_inner());
            self.check_cron_admission()?;
            if durable.is_finished() {
                return Err(CronScheduleError::Closed);
            }
            InflightGuard::new(
                self.inner.runtime.inflight.clone(),
                self.inner.runtime.idle.clone(),
            )
        };
        let existing = tokio::time::timeout_at(deadline, durable.store.get_cron(id))
            .await
            .map_err(|_| CronScheduleError::Storage(TaskStoreError::Unavailable))?
            .map_err(CronScheduleError::Storage)?;
        if let Some(record) = existing.filter(|record| !record.cancelled) {
            if record.admission.task_type == task_type
                && record.admission.fingerprint == fingerprint
                && record.admission.input == input
            {
                return Ok(self.stored_cron_handle(record));
            }
            if record.admission.task_type != task_type
                || legacy.as_ref() != Some(&record.admission.input)
            {
                return Err(CronScheduleError::Storage(
                    TaskStoreError::IdempotencyConflict,
                ));
            }
            // 同一调用在星期换算前落库的记录按旧语义触发：取消它并以新模板在同一 id 上重建。
            let cancel = durable.store.cancel_cron(
                id,
                record.incarnation,
                self.inner.settings.result_ttl,
                kxed_core::audit::current_actor(),
            );
            tokio::time::timeout_at(deadline, cancel)
                .await
                .map_err(|_| CronScheduleError::Storage(TaskStoreError::CronCommitUnknown(id)))?
                .map_err(CronScheduleError::Storage)?;
        }
        let now = tokio::time::timeout_at(deadline, durable.store.clock_unix_millis())
            .await
            .map_err(|_| CronScheduleError::Storage(TaskStoreError::Unavailable))?
            .map_err(CronScheduleError::Storage)?;
        let first = template
            .next_after(now)
            .map_err(CronScheduleError::Storage)?
            .ok_or(CronScheduleError::InvalidSchedule(
                TriggerError::CronNoFuture,
            ))?;
        template
            .instance_input(id, T::IDENTITY, first, now)
            .map_err(|_| CronScheduleError::TooLarge)?;
        let admission = CronAdmission {
            id,
            task_type,
            input,
            fingerprint,
            first_due_unix_millis: first,
            actor: kxed_core::audit::current_actor(),
        };
        let record = tokio::time::timeout_at(deadline, durable.store.register_cron(admission))
            .await
            .map_err(|_| CronScheduleError::Storage(TaskStoreError::CronCommitUnknown(id)))?
            .map_err(CronScheduleError::Storage)?;
        durable.signals.admitted_due(T::MODE, first);
        Ok(self.stored_cron_handle(record))
    }

    pub(in crate::service) async fn lookup_stored_cron<T: TaskSpec>(
        &self,
        durable: &DurableRuntime,
        id: CronScheduleId,
    ) -> Result<CronHandle<T>, CronLookupError> {
        let record = tokio::time::timeout(
            self.inner.settings.control_deadline,
            durable.store.get_cron(id),
        )
        .await
        .map_err(|_| CronLookupError::Storage(TaskStoreError::Unavailable))?
        .map_err(CronLookupError::Storage)?
        .ok_or(CronLookupError::NotFound)?;
        if record.admission.task_type.kind != T::KIND {
            return Err(CronLookupError::TypeMismatch {
                expected_kind: T::KIND,
                actual_kind: record.admission.task_type.kind,
            });
        }
        if record.admission.task_type.identity != T::IDENTITY
            || record.admission.task_type.version != T::VERSION
        {
            return Err(CronLookupError::SchemaMismatch);
        }
        Ok(self.stored_cron_handle(record))
    }

    fn stored_cron_handle<T: TaskSpec>(&self, record: StoredCronSchedule) -> CronHandle<T> {
        CronHandle::new(
            record.admission.id,
            Arc::new(control::StoredCronControl::<T> {
                owner: self.inner.clone(),
                id: record.admission.id,
                incarnation: record.incarnation,
                marker: PhantomData,
            }),
        )
    }
}
