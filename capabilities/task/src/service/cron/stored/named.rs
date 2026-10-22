use crate::durable::cron::template::Template;
use crate::durable::DurableRuntime;
use crate::runtime::deadline_after;
use crate::service::TaskService;
use crate::storage::{CronAdmission, StoredTaskType, TaskStoreError};
use crate::{CronHandle, CronSchedule, CronScheduleError, TaskOptions, TaskSpec};
use bytes::Bytes;

/// 每一轮落空都意味着另一方刚写入了新代次；连续落空说明多个版本在同时声明同名计划，交回调用方重试。
const MAX_DECLARE_ROUNDS: usize = 8;

impl TaskService {
    /// 同名记录内容相同时原样返回；内容不同时以读到的代次与游标为条件 `replace_cron`，替换落空（被推进或被并发改写）就重读。
    /// 已取消或不存在时 `register_cron` 新建，并发注册方先写入导致冲突时同样重读，重读后按内容决定返回或替换。
    /// `managed` 是 `App::cron` 代次：记录由更高代次的 `App::cron` 声明时原样返回，滚动发布中重启的旧进程不改写新版本的计划。
    pub(in crate::service) async fn declare_stored<T: TaskSpec>(
        &self,
        durable: &DurableRuntime,
        name: &str,
        payload: Bytes,
        schedule: CronSchedule,
        options: TaskOptions,
        managed: Option<u64>,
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
        let mut template = Template::new(T::MODE, schedule.persisted(), payload, &options)
            .with_name(name)
            .managed(managed.is_some())
            .generation(managed.unwrap_or(0));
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
        let unavailable = |_| CronScheduleError::Storage(TaskStoreError::Unavailable);
        let commit_unknown = |_| CronScheduleError::Storage(TaskStoreError::CronCommitUnknown(id));
        for _ in 0..MAX_DECLARE_ROUNDS {
            let existing = tokio::time::timeout_at(deadline, durable.store.get_cron(id))
                .await
                .map_err(unavailable)?
                .map_err(CronScheduleError::Storage)?;
            if existing
                .as_ref()
                .is_some_and(|record| record.admission.task_type != task_type)
            {
                return Err(CronScheduleError::Storage(
                    TaskStoreError::IdempotencyConflict,
                ));
            }
            let existing = existing.filter(|record| !record.cancelled);
            let stored = existing.as_ref().map(|record| &record.admission.input[..]);
            self.seal_template::<T>(&mut template, &plain, stored)?;
            let input = template.encode().map_err(|_| CronScheduleError::TooLarge)?;
            let fingerprint = blake3::derive_key("kxed.task.cron.template.v1", &input);
            let (mut previous, mut resume) = (None, None);
            if let Some(record) = existing {
                if record.admission.fingerprint == fingerprint && record.admission.input == input {
                    return Ok(self.stored_cron_handle(record));
                }
                let stored = Template::decode(&record.admission.input).ok();
                let newer = stored.as_ref().filter(|stored| {
                    template.is_managed()
                        && stored.is_managed()
                        && stored.declared_generation() > template.declared_generation()
                });
                if let Some(stored) = newer {
                    tracing::warn!(
                        name,
                        stored_generation = stored.declared_generation(),
                        process_generation = template.declared_generation(),
                        "App::cron kept the schedule declared by a higher generation, usually a newer build; to apply this build's plan, deploy it as the newer build or set tasks.cron.generation above the stored generation"
                    );
                    return Ok(self.stored_cron_handle(record));
                }
                // 载荷按解开后的明文比：加上或去掉 `encrypted` 不算换了计划。
                let app = &self.inner.runtime.app;
                let stored = stored.map(|mut stored| {
                    let opened = crate::sealed::open::<T>(app, stored.payload.clone());
                    if opened.is_ok_and(|opened| opened == plain) {
                        stored.payload = template.payload.clone();
                    }
                    stored
                });
                // 只差 App 标记、代次或 misfire 与 overlap 是同一个触发集合：沿用旧游标，积压按新模板的 misfire 处理。
                resume = stored
                    .map(|stored| {
                        stored
                            .managed(template.is_managed())
                            .generation(template.declared_generation())
                            .with_policy_of(&template)
                    })
                    .filter(|stored| template.is_same_plan(stored))
                    .and(record.next_due_unix_ms);
                previous = Some((record.incarnation, record.next_due_unix_ms));
            }
            let now = tokio::time::timeout_at(deadline, durable.store.clock_unix_ms())
                .await
                .map_err(unavailable)?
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
            let record = match previous {
                Some((incarnation, cursor)) => {
                    let replace = durable.store.replace_cron(admission, incarnation, cursor);
                    match tokio::time::timeout_at(deadline, replace)
                        .await
                        .map_err(commit_unknown)?
                        .map_err(CronScheduleError::Storage)?
                    {
                        Some(record) => record,
                        None => continue,
                    }
                }
                None => {
                    let register = durable.store.register_cron(admission);
                    match tokio::time::timeout_at(deadline, register)
                        .await
                        .map_err(commit_unknown)?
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
        Err(CronScheduleError::AdmissionTimeout)
    }
}
