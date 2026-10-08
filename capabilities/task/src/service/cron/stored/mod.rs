use crate::durable::cron::template::Template;
use crate::durable::DurableRuntime;
use crate::runtime::{deadline_after, InflightGuard};
use crate::service::TaskService;
use crate::storage::{CronAdmission, StoredCronSchedule, StoredTaskType, TaskStoreError};
use crate::{
    CronHandle, CronLookupError, CronSchedule, CronScheduleError, CronScheduleId, TaskOptions,
    TaskSpec,
};
use bytes::Bytes;
use std::marker::PhantomData;
use std::sync::Arc;

mod control;
mod named;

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
                .accepts(options.result_limit())
        {
            return Err(CronScheduleError::TooLarge);
        }
        let template = Template::new(T::MODE, schedule.persisted(), payload, &options);
        let legacy = template
            .legacy_encoding()
            .map_err(|_| CronScheduleError::TooLarge)?;
        let id = template
            .id(T::IDENTITY, T::VERSION)
            .map_err(CronScheduleError::Storage)?;
        let input = template.encode().map_err(|_| CronScheduleError::TooLarge)?;
        let fingerprint = blake3::derive_key("kxed.task.cron.template.v1", &input);
        let task_type = StoredTaskType {
            kind: T::KEY,
            identity: T::IDENTITY.to_owned(),
            version: T::VERSION,
        };
        let deadline = deadline_after(self.inner.settings.admission_deadline);
        let _inflight = self.stored_cron_inflight(durable)?;
        loop {
            let existing = tokio::time::timeout_at(deadline, durable.store.get_cron(id))
                .await
                .map_err(|_| CronScheduleError::Storage(TaskStoreError::Unavailable))?
                .map_err(CronScheduleError::Storage)?;
            let (mut claimed, mut resume) = (None, None);
            if let Some(record) = existing.filter(|record| !record.cancelled) {
                if record.admission.task_type == task_type
                    && record.admission.fingerprint == fingerprint
                    && record.admission.input == input
                {
                    return Ok(self.stored_cron_handle(record));
                }
                if record.admission.task_type != task_type {
                    return Err(CronScheduleError::Storage(
                        TaskStoreError::IdempotencyConflict,
                    ));
                }
                // 未认领的 format 2 旧记录要先认领，否则之后同 id 的另一种写法会把它改成不同语义。
                if legacy.as_ref() != Some(&record.admission.input) {
                    if Template::decode(&record.admission.input)
                        .is_ok_and(|stored| template.same_plan(&stored))
                    {
                        return Ok(self.stored_cron_handle(record));
                    }
                    return Err(CronScheduleError::Storage(
                        TaskStoreError::IdempotencyConflict,
                    ));
                }
                claimed = Some((record.incarnation, record.next_due_unix_millis));
                // 触发集合不变的认领沿用旧游标，停机期间的积压照常补跑；改为 crontab 语义的认领从现在重新起算。
                resume = record
                    .next_due_unix_millis
                    .filter(|_| template.fires_like_legacy());
            }
            let now = tokio::time::timeout_at(deadline, durable.store.clock_unix_millis())
                .await
                .map_err(|_| CronScheduleError::Storage(TaskStoreError::Unavailable))?
                .map_err(CronScheduleError::Storage)?;
            let first = match resume {
                Some(due) => due,
                None => Self::first_after(&template, now)?,
            };
            template
                .instance_input(id, T::IDENTITY, first)
                .map_err(|_| CronScheduleError::TooLarge)?;
            let admission = CronAdmission {
                id,
                task_type: task_type.clone(),
                input: input.clone(),
                fingerprint,
                first_due_unix_millis: first,
                actor: kxed_core::audit::current_actor(),
            };
            // 星期换算前落库的 format 2 记录由升级后首个同 id 调用认领：以读到的代次和游标为条件原子换成带格式标记的新模板。
            // 竞争的 advance 或另一认领方先写入时替换落空并重读，重读看到的是对方已完整写入的新代次，不会按现在重新起算。
            let record = match claimed {
                Some((incarnation, cursor)) => {
                    let replace = durable.store.replace_cron(admission, incarnation, cursor);
                    let replaced = tokio::time::timeout_at(deadline, replace)
                        .await
                        .map_err(|_| TaskStoreError::CronCommitUnknown(id))
                        .and_then(|replaced| replaced)
                        .map_err(CronScheduleError::Storage)?;
                    match replaced {
                        Some(record) => record,
                        None => continue,
                    }
                }
                None => tokio::time::timeout_at(deadline, durable.store.register_cron(admission))
                    .await
                    .map_err(|_| TaskStoreError::CronCommitUnknown(id))
                    .and_then(|registered| registered)
                    .map_err(CronScheduleError::Storage)?,
            };
            durable.signals.admitted_due(T::MODE, first);
            return Ok(self.stored_cron_handle(record));
        }
    }

    fn stored_cron_inflight(
        &self,
        durable: &DurableRuntime,
    ) -> Result<InflightGuard, CronScheduleError> {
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
        Ok(InflightGuard::new(
            self.inner.runtime.inflight.clone(),
            self.inner.runtime.idle.clone(),
        ))
    }

    fn first_after(template: &Template, after: i64) -> Result<i64, CronScheduleError> {
        template
            .next_after(after)
            .map_err(CronScheduleError::Storage)?
            .ok_or(CronScheduleError::InvalidSchedule(
                crate::TriggerError::CronNoFuture,
            ))
    }

    pub(in crate::service) async fn lookup_stored_cron<T: TaskSpec>(
        &self,
        durable: &DurableRuntime,
        id: CronScheduleId,
    ) -> Result<CronHandle<T>, CronLookupError> {
        let record = tokio::time::timeout(
            self.inner.settings.control_deadline(),
            durable.store.get_cron(id),
        )
        .await
        .map_err(|_| CronLookupError::Storage(TaskStoreError::Unavailable))?
        .map_err(CronLookupError::Storage)?
        .ok_or(CronLookupError::NotFound)?;
        if record.admission.task_type.kind != T::KEY {
            return Err(CronLookupError::TypeMismatch {
                expected_kind: T::KEY,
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
                replaceable: Template::decode(&record.admission.input)
                    .is_ok_and(|template| template.awaits_claim() || template.name().is_some()),
                marker: PhantomData,
            }),
        )
    }
}
