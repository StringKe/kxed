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
        self.schedules_of(vec![task_type], after, limit).await
    }

    /// 与 `cron_schedules` 相同，只是按声明名字（`#[task]` 的名字或它的别名）查找，供拿不到 Task 类型的运维命令使用。
    /// 列出这个声明在主名与各别名下存下的计划；名字没有注册到本 service 时返回 [`CronReadError::UnknownTask`]。
    pub async fn cron_schedules_named(
        &self,
        task: &str,
        after: Option<CronScheduleId>,
        limit: usize,
    ) -> Result<Vec<CronScheduleInfo>, CronReadError> {
        let types = self.declared_types(task)?;
        self.schedules_of(types, after, limit).await
    }

    /// 运维列表的一页，按 id 升序；`next` 只在后面还有时给出：读满一页后再探一条，不会指向空页。
    /// `task` 为 `None` 时列全部计划，含本 binary 已经没有声明的遗留计划；给出声明名或别名时列这个声明在主名与各别名下的计划；
    /// 给出其他名字时按存储里的名字列遗留计划，存储里也没有这个名字的计划时返回 [`CronReadError::UnknownTask`]。
    pub async fn cron_schedule_page(
        &self,
        task: Option<&str>,
        after: Option<CronScheduleId>,
        limit: usize,
    ) -> Result<CronSchedulePage, CronReadError> {
        if !(1..=MAX_CRON_SCHEDULE_PAGE).contains(&limit) {
            return Err(CronReadError::InvalidLimit);
        }
        let Some(durable) = self.inner.durable.get() else {
            return self.held_page(task, after, limit);
        };
        let declared = task.map(|task| self.inner.registry.declared_types(task));
        let tasks = task
            .zip(declared.as_ref())
            .map(|(task, types)| match types.as_slice() {
                [] => vec![task.to_owned()],
                types => types.iter().map(|stored| stored.name.clone()).collect(),
            });
        let deadline = self.inner.settings.control_deadline();
        let catalog = |after, limit| {
            let read = durable.store.cron_catalog(CronCatalog {
                tasks: tasks.clone(),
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
        let undeclared = declared.as_ref().is_some_and(Vec::is_empty);
        if let Some(task) = task.filter(|_| undeclared && after.is_none() && page.is_empty()) {
            return Err(CronReadError::UnknownTask(task.to_owned()));
        }
        let last = page.last().map(|record| record.admission.id);
        let more = page.len() == limit && !catalog(last, 1).await?.is_empty();
        let rows = page
            .into_iter()
            .map(|record| self.row_of(record))
            .collect::<Result<Vec<_>, CronReadError>>()?;
        Ok(CronSchedulePage {
            rows,
            next: last.filter(|_| more),
        })
    }

    fn declared_types(&self, task: &str) -> Result<Vec<StoredTaskType>, CronReadError> {
        let types = self.inner.registry.declared_types(task);
        if types.is_empty() {
            return Err(CronReadError::UnknownTask(task.to_owned()));
        }
        Ok(types)
    }

    /// task 列写主名：按别名存下的计划与主名下的同属一个声明。
    fn row_of(&self, record: StoredCronSchedule) -> Result<CronScheduleRow, CronReadError> {
        let stored = &record.admission.task_type;
        let primary = self
            .inner
            .registry
            .cron_target(stored.kind, &stored.name, stored.version)
            .map(|target| target.identity);
        let task = primary.map_or_else(|| stored.name.clone(), str::to_owned);
        Ok(CronScheduleRow {
            task,
            declared: primary.is_some(),
            info: info_of(record)?,
        })
    }

    /// 显式内存模式：本进程持有的计划都记在本进程注册的声明下，没有遗留计划。
    fn held_page(
        &self,
        task: Option<&str>,
        after: Option<CronScheduleId>,
        limit: usize,
    ) -> Result<CronSchedulePage, CronReadError> {
        let declared = match task {
            Some(task) => self.declared_types(task)?,
            None => self.inner.registry.stored_declarations(None),
        };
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
        Ok(CronSchedulePage { rows, next })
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
        types: Vec<StoredTaskType>,
        after: Option<CronScheduleId>,
        limit: usize,
    ) -> Result<Vec<CronScheduleInfo>, CronReadError> {
        if !(1..=MAX_CRON_SCHEDULE_PAGE).contains(&limit) {
            return Err(CronReadError::InvalidLimit);
        }
        let Some(durable) = self.inner.durable.get() else {
            let mut held: Vec<_> = types
                .iter()
                .flat_map(|task_type| self.held(task_type, after))
                .collect();
            held.sort_by_key(|info| info.id);
            held.truncate(limit);
            return Ok(held);
        };
        let deadline = self.inner.settings.control_deadline();
        let mut records = Vec::new();
        for task_type in types {
            let request = CronList {
                task_type,
                after,
                limit,
            };
            let read = tokio::time::timeout(deadline, durable.store.list_cron(request))
                .await
                .map_err(|_| CronReadError::Storage(TaskStoreError::Unavailable))?
                .map_err(CronReadError::Storage)?;
            records.extend(read);
        }
        records.sort_by_key(|record| record.admission.id);
        records.truncate(limit);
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
