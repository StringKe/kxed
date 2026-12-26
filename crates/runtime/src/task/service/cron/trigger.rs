use crate::task::durable::cron::template::Template;
use crate::task::durable::envelope::{Envelope, unix_ms};
use crate::task::idempotency::Fingerprint;
use crate::task::runtime::InflightGuard;
use crate::task::service::TaskService;
use crate::task::storage::{StoredTaskType, TaskAdmission, TaskStoreError};
use crate::task::{
    CronLookupError, CronTriggerError, InstanceTrigger, IntoCronScheduleId, TaskId,
    TaskOptionsError, TaskOrigin, TaskSubmitError,
};
use std::time::SystemTime;

fn lookup(error: CronLookupError) -> CronTriggerError {
    CronTriggerError::Lookup(error)
}

fn stored(error: TaskStoreError) -> CronTriggerError {
    lookup(CronLookupError::Storage(error))
}

impl TaskService {
    /// 立即按计划的模板接纳一条普通 Task 并返回它的 TaskId，供运维补跑或验证计划。
    /// 不推进计划游标、不算一次 occurrence、不受 `CronOverlap` 约束；新 Task 的来源是 `TaskOrigin::Instance(Now)`，不带计划的幂等键。
    /// 内存模式返回 [`CronTriggerError::ProcessLocal`]：每个进程各持一份计划，命令进程看不到服务进程的计划。
    pub async fn trigger_cron(
        &self,
        id: impl IntoCronScheduleId,
    ) -> Result<TaskId, CronTriggerError> {
        let id = id
            .into_cron_schedule_id()
            .map_err(|error| lookup(CronLookupError::InvalidId(error)))?;
        let durable = self
            .inner
            .durable
            .get()
            .ok_or(CronTriggerError::ProcessLocal)?;
        let read = durable.store.get_cron(id);
        let record = tokio::time::timeout(self.inner.settings.control_timeout(), read)
            .await
            .map_err(|_| stored(TaskStoreError::Unavailable))?
            .map_err(stored)?
            .filter(|record| !record.cancelled)
            .ok_or(lookup(CronLookupError::NotFound))?;
        let declared = &record.admission.task_type;
        let template = Template::decode(&record.admission.input).map_err(stored)?;
        let target = self
            .inner
            .registry
            .cron_target(declared.kind, &declared.name, declared.version)
            .filter(|target| target.runner.mode() == template.mode)
            .ok_or(lookup(CronLookupError::SchemaMismatch))?;
        let options = template
            .options()
            .map_err(stored)?
            .without_idempotency_key();
        let submit = |error| CronTriggerError::Submit(self.fail(error));
        if template.mode == crate::task::TaskMode::Normal
            && !self
                .inner
                .runtime
                .result_pool
                .accepts(options.result_limit())
        {
            return Err(submit(TaskSubmitError::TooLarge));
        }
        let now = SystemTime::now();
        let deadline = options
            .timeout()
            .map(|timeout| {
                now.checked_add(timeout)
                    .ok_or(TaskOptionsError::InvalidExecutionTimeout)
            })
            .transpose()
            .map_err(|error| submit(TaskSubmitError::InvalidOptions(error)))?;
        let origin = TaskOrigin::Instance(InstanceTrigger::Now);
        let fingerprint = Fingerprint::from_parts(
            target.kind,
            declared.version,
            template.mode,
            &template.payload,
            origin.clone(),
            &options,
        );
        let fingerprint = postcard::to_stdvec(&fingerprint)
            .map_err(|_| submit(TaskSubmitError::Serialization))?;
        let envelope = Envelope::new(
            template.mode,
            template.payload.clone(),
            origin,
            deadline,
            &options,
        );
        let unique = options
            .unique()
            .map(|unique| unique.to_key(target.name, self.inner.settings.result_ttl))
            .transpose()
            .map_err(|error| submit(TaskSubmitError::Storage(error)))?;
        let admission = TaskAdmission {
            id: crate::task::service::next_id(),
            task_type: StoredTaskType {
                kind: target.kind,
                name: target.name.to_owned(),
                version: declared.version,
            },
            input: envelope
                .encode()
                .map_err(|error| submit(TaskSubmitError::Storage(error)))?,
            due_unix_ms: unix_ms(now).map_err(|error| submit(TaskSubmitError::Storage(error)))?,
            scheduled: false,
            idempotency: None,
            fingerprint: blake3::derive_key("kxed.task.storage.admission.v1", &fingerprint),
            actor: kxed_core::audit::current_actor(),
            priority: target.runner.priority(),
            trace: kxed_core::trace::current(),
            exclusive: options.exclusive().cloned(),
            unique,
        };
        let inflight = {
            let _admission = self
                .inner
                .runtime
                .admission
                .read()
                .unwrap_or_else(|error| error.into_inner());
            self.check_external_admission().map_err(submit)?;
            if durable.is_finished() {
                return Err(submit(TaskSubmitError::Closed));
            }
            InflightGuard::new(
                self.inner.runtime.inflight.clone(),
                self.inner.runtime.idle.clone(),
            )
        };
        let deadline = crate::task::runtime::deadline_after(self.inner.settings.admission_timeout);
        let admitted = durable.store.admit_by(admission, deadline).await;
        drop(inflight);
        let task = admitted.map_err(|error| submit(TaskSubmitError::Storage(error)))?;
        durable.signals.admitted(template.mode);
        Ok(task)
    }
}
