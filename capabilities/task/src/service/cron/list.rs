use crate::durable::cron::template::Template;
use crate::service::TaskService;
use crate::storage::{CronList, StoredTaskType, TaskStoreError};
use crate::{CronReadError, CronScheduleId, CronScheduleInfo, TaskSpec, MAX_CRON_SCHEDULE_PAGE};
use std::time::{Duration, UNIX_EPOCH};

impl TaskService {
    /// 列出 `T` 当前声明下仍会触发的计划，按 id 升序分页，`after` 是上一页最后一条的 id。
    /// 持久模式读共享存储；显式内存模式列本进程持有的计划（宣告让 scheduling 成员各持一份），没有下次触发时刻。
    pub async fn cron_schedules<T: TaskSpec>(
        &self,
        after: Option<CronScheduleId>,
        limit: usize,
    ) -> Result<Vec<CronScheduleInfo>, CronReadError> {
        let task_type = StoredTaskType {
            kind: T::KEY,
            name: T::NAME.to_owned(),
            version: T::VERSION,
        };
        self.schedules_of(task_type, after, limit).await
    }

    /// 与 `cron_schedules` 相同，只是按声明名字（`#[task]` 的名字或它的别名）查找，供拿不到 Task 类型的运维命令使用。
    /// 别名解析到当前声明，列出的是当前声明下的计划；名字没有注册到本 service 时返回 [`CronReadError::UnknownTask`]。
    pub async fn cron_schedules_named(
        &self,
        task: &str,
        after: Option<CronScheduleId>,
        limit: usize,
    ) -> Result<Vec<CronScheduleInfo>, CronReadError> {
        let task_type = self
            .inner
            .registry
            .declared(task)
            .ok_or_else(|| CronReadError::UnknownTask(task.to_owned()))?;
        self.schedules_of(task_type, after, limit).await
    }

    async fn schedules_of(
        &self,
        task_type: StoredTaskType,
        after: Option<CronScheduleId>,
        limit: usize,
    ) -> Result<Vec<CronScheduleInfo>, CronReadError> {
        if !(1..=MAX_CRON_SCHEDULE_PAGE).contains(&limit) {
            return Err(CronReadError::InvalidLimit);
        }
        let Some(durable) = self.inner.durable.get() else {
            return Ok(self
                .inner
                .runtime
                .cron
                .active_of(&task_type.name, task_type.version)
                .into_iter()
                .filter(|record| after.is_none_or(|after| record.id > after))
                .take(limit)
                .map(|record| CronScheduleInfo {
                    id: record.id,
                    name: record.label.as_ref().map(|label| label.name.clone()),
                    expression: record.expression.to_string(),
                    next_due: None,
                })
                .collect());
        };
        let request = CronList {
            task_type,
            after,
            limit,
        };
        let records = tokio::time::timeout(
            self.inner.settings.control_deadline(),
            durable.store.list_cron(request),
        )
        .await
        .map_err(|_| CronReadError::Storage(TaskStoreError::Unavailable))?
        .map_err(CronReadError::Storage)?;
        records
            .into_iter()
            .map(|record| {
                let template =
                    Template::decode(&record.admission.input).map_err(CronReadError::Storage)?;
                Ok(CronScheduleInfo {
                    id: record.admission.id,
                    name: template.name().map(str::to_owned),
                    expression: template.schedule.normalized().to_owned(),
                    next_due: record.next_due_unix_millis.and_then(|due| {
                        u64::try_from(due)
                            .ok()
                            .map(|millis| UNIX_EPOCH + Duration::from_millis(millis))
                    }),
                })
            })
            .collect()
    }
}
