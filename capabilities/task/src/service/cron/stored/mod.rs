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
mod sealed;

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
        let mut template = Template::new(T::MODE, schedule.persisted(), payload, &options);
        let legacy = template
            .legacy_encoding()
            .map_err(|_| CronScheduleError::TooLarge)?;
        let id = template
            .id(T::NAME, T::VERSION)
            .map_err(CronScheduleError::Storage)?;
        let plain = template.payload.clone();
        let task_type = StoredTaskType {
            kind: T::KEY,
            name: T::NAME.to_owned(),
            version: T::VERSION,
        };
        let deadline = deadline_after(self.inner.settings.admission_timeout);
        let _in_flight = self.stored_cron_in_flight(durable)?;
        loop {
            let existing = tokio::time::timeout_at(deadline, durable.store.get_cron(id))
                .await
                .map_err(|_| CronScheduleError::Storage(TaskStoreError::Unavailable))?
                .map_err(CronScheduleError::Storage)?;
            let existing = existing.filter(|record| !record.cancelled);
            let stored = existing.as_ref().map(|record| &record.admission.input[..]);
            self.seal_template::<T>(&mut template, &plain, stored)?;
            let input = template.encode().map_err(|_| CronScheduleError::TooLarge)?;
            let fingerprint = blake3::derive_key("kxed.task.cron.template.v1", &input);
            let (mut claimed, mut resume) = (None, None);
            if let Some(record) = existing {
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
                let stored = &record.admission.input;
                claimed = Some((record.incarnation, record.next_due_unix_ms));
                if legacy.as_ref() == Some(stored) {
                    // 触发集合不变的认领沿用旧游标，停机期间的积压照常补跑；改为 crontab 语义的认领从现在重新起算。
                    resume = record
                        .next_due_unix_ms
                        .filter(|_| template.fires_like_legacy());
                } else if self.same_plan_opened::<T>(&mut template, &plain, stored) {
                    return Ok(self.stored_cron_handle(record));
                } else if self.sealed_unreadable::<T>(stored) {
                    // 加密模板的旧 key 已移出配置：这份模板再也解不开，同 id 的新登记接替它并沿用游标。
                    resume = record.next_due_unix_ms;
                } else {
                    return Err(CronScheduleError::Storage(
                        TaskStoreError::IdempotencyConflict,
                    ));
                }
            }
            let now = tokio::time::timeout_at(deadline, durable.store.clock_unix_ms())
                .await
                .map_err(|_| CronScheduleError::Storage(TaskStoreError::Unavailable))?
                .map_err(CronScheduleError::Storage)?;
            let first = match resume {
                Some(due) => due,
                None => Self::first_after(&template, now)?,
            };
            template
                .instance_input(id, T::NAME, first)
                .map_err(|_| CronScheduleError::TooLarge)?;
            let admission = CronAdmission {
                id,
                task_type: task_type.clone(),
                input: input.clone(),
                fingerprint,
                first_due_unix_ms: first,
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
                // 并发的首次登记各自加密，密文不同；输家重读后沿用赢家的密文或按明文判同一计划。
                None => {
                    match tokio::time::timeout_at(deadline, durable.store.register_cron(admission))
                        .await
                        .map_err(|_| TaskStoreError::CronCommitUnknown(id))
                        .and_then(|registered| registered)
                    {
                        Ok(record) => record,
                        Err(TaskStoreError::IdempotencyConflict) => continue,
                        Err(error) => return Err(CronScheduleError::Storage(error)),
                    }
                }
            };
            durable.signals.admitted_due(T::MODE, first);
            return Ok(self.stored_cron_handle(record));
        }
    }

    fn stored_cron_in_flight(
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
            self.inner.settings.control_timeout(),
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
        if record.admission.task_type.name != T::NAME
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
