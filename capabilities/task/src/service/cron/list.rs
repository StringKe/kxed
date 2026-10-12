use crate::durable::cron::template::Template;
use crate::service::TaskService;
use crate::storage::{CronCatalog, CronList, StoredCronSchedule, StoredTaskType, TaskStoreError};
use crate::{
    CronReadError, CronScheduleId, CronScheduleInfo, CronSchedulePage, CronScheduleRow, TaskSpec,
    MAX_CRON_SCHEDULE_PAGE,
};
use kxed_core::command::page_of;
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
        let task_type = self.declared_type(task)?;
        self.schedules_of(task_type, after, limit).await
    }

    /// 运维列表的一页，按 id 升序。`task` 为 `None` 时列全部声明的计划，加上存储里已经没有声明的遗留计划；
    /// 给出名字或别名时只列那一个声明。`next` 只在后面还有时给出：读满一页后再探一条，不会指向空页。
    pub async fn cron_schedule_page(
        &self,
        task: Option<&str>,
        after: Option<CronScheduleId>,
        limit: usize,
    ) -> Result<CronSchedulePage, CronReadError> {
        if !(1..=MAX_CRON_SCHEDULE_PAGE).contains(&limit) {
            return Err(CronReadError::InvalidLimit);
        }
        let declared = match task {
            Some(task) => vec![self.declared_type(task)?],
            None => self.inner.registry.stored_declarations(None),
        };
        let Some(durable) = self.inner.durable.get() else {
            return Ok(self.held_page(&declared, after, limit));
        };
        let deadline = self.inner.settings.control_deadline();
        let catalog = |after, limit| {
            let read = durable.store.cron_catalog(CronCatalog {
                declared: declared.clone(),
                only_declared: task.is_some(),
                after,
                limit,
            });
            async move {
                tokio::time::timeout(deadline, read)
                    .await
                    .map_err(|_| CronReadError::Storage(TaskStoreError::Unavailable))?
                    .map_err(CronReadError::Storage)
            }
        };
        let page = catalog(after, limit).await?;
        let last = page.schedules.last().map(|record| record.admission.id);
        let full = page.schedules.len() == limit;
        let more = full && !catalog(last, 1).await?.schedules.is_empty();
        let rows = page
            .schedules
            .into_iter()
            .map(|record| {
                Ok(CronScheduleRow {
                    task: record.admission.task_type.name.clone(),
                    declared: declared.contains(&record.admission.task_type),
                    info: info_of(record)?,
                })
            })
            .collect::<Result<Vec<_>, CronReadError>>()?;
        Ok(CronSchedulePage {
            rows,
            next: last.filter(|_| more),
            undeclared_listed: task.is_none() && page.covers_undeclared,
        })
    }

    fn declared_type(&self, task: &str) -> Result<StoredTaskType, CronReadError> {
        self.inner
            .registry
            .declared(task)
            .ok_or_else(|| CronReadError::UnknownTask(task.to_owned()))
    }

    /// 显式内存模式：本进程持有的计划都有声明，没有遗留，`undeclared_listed` 恒为真。
    fn held_page(
        &self,
        declared: &[StoredTaskType],
        after: Option<CronScheduleId>,
        limit: usize,
    ) -> CronSchedulePage {
        let mut rows: Vec<CronScheduleRow> = declared
            .iter()
            .flat_map(|task_type| {
                let held = self.held(task_type, after);
                held.map(move |info| CronScheduleRow {
                    task: task_type.name.clone(),
                    declared: true,
                    info,
                })
            })
            .collect();
        rows.sort_by_key(|row| row.info.id);
        let (rows, more) = page_of(rows, limit);
        let next = rows.last().filter(|_| more).map(|row| row.info.id);
        CronSchedulePage {
            rows,
            next,
            undeclared_listed: true,
        }
    }

    fn held(
        &self,
        task_type: &StoredTaskType,
        after: Option<CronScheduleId>,
    ) -> impl Iterator<Item = CronScheduleInfo> {
        self.inner
            .runtime
            .cron
            .active_of(&task_type.name, task_type.version)
            .into_iter()
            .filter(move |record| after.is_none_or(|after| record.id > after))
            .map(|record| CronScheduleInfo {
                id: record.id,
                name: record.label.as_ref().map(|label| label.name.clone()),
                expression: record.expression.to_string(),
                next_due: None,
            })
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
            return Ok(self.held(&task_type, after).take(limit).collect());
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
        records.into_iter().map(info_of).collect()
    }
}

fn info_of(record: StoredCronSchedule) -> Result<CronScheduleInfo, CronReadError> {
    let template = Template::decode(&record.admission.input).map_err(CronReadError::Storage)?;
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
}
