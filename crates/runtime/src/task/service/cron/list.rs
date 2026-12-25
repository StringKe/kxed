use crate::task::durable::cron::template::Template;
use crate::task::service::TaskService;
use crate::task::service::control::rows::ControlFault;
use crate::task::storage::{
    CronCatalog, CronList, StoredCronSchedule, StoredTaskType, TaskStoreError,
};
use crate::task::{
    CronReadError, CronScheduleId, CronScheduleInfo, CronSchedulePage, CronScheduleRow,
    MAX_CRON_SCHEDULE_PAGE, TaskSpec,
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
    pub async fn cron_schedules_by_name(
        &self,
        task: &str,
        after: Option<CronScheduleId>,
        limit: usize,
    ) -> Result<Vec<CronScheduleInfo>, CronReadError> {
        let types = self.declared_types(task)?;
        self.schedules_of(types, after, limit).await
    }

    /// 运维列表分页，按 id 升序；`next` 仅在后续仍有记录时给出，不会指向空页。
    /// `task` 为 `None` 时列全部计划（含当前进程无本地声明的计划）；给声明名或别名时列该声明主名与各别名下的计划；给其他名字时按字面匹配存储里的未声明计划，存储中也无匹配记录时返回 [`CronReadError::UnknownTask`]。
    pub async fn cron_schedule_page(
        &self,
        task: Option<&str>,
        after: Option<CronScheduleId>,
        limit: usize,
    ) -> Result<CronSchedulePage, CronReadError> {
        if !(1..=MAX_CRON_SCHEDULE_PAGE).contains(&limit) {
            return Err(CronReadError::InvalidLimit);
        }
        self.sync_cron_pause().await?;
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
        let deadline = self.inner.settings.control_timeout();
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
            .map(|target| target.name);
        let task = primary.map_or_else(|| stored.name.clone(), str::to_owned);
        let info = self.info_of(&task, record)?;
        Ok(CronScheduleRow {
            task,
            declared: primary.is_some(),
            info,
        })
    }

    /// 显式内存模式：本进程持有的计划全部归属本进程注册的声明，不存在未声明计划。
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

    fn held<'a>(
        &'a self,
        task_type: &'a StoredTaskType,
        after: Option<CronScheduleId>,
    ) -> impl Iterator<Item = CronScheduleInfo> + 'a {
        self.inner
            .runtime
            .cron
            .active_of(&task_type.name, task_type.version)
            .into_iter()
            .filter(move |record| after.is_none_or(|after| record.id > after))
            .map(move |record| {
                let name = record.label.as_ref().map(|label| label.name.clone());
                let (label, description) = self.cron_display(&task_type.name, name.as_deref());
                CronScheduleInfo {
                    id: record.id,
                    name,
                    label,
                    description,
                    expression: record.expression.to_string(),
                    next_due: None,
                    paused: self.inner.runtime.cron.is_paused(record.id),
                }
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
        self.sync_cron_pause().await?;
        let Some(durable) = self.inner.durable.get() else {
            let mut held: Vec<_> = types
                .iter()
                .flat_map(|task_type| self.held(task_type, after))
                .collect();
            held.sort_by_key(|info| info.id);
            held.truncate(limit);
            return Ok(held);
        };
        let deadline = self.inner.settings.control_timeout();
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
        records
            .into_iter()
            .map(|record| {
                let stored = &record.admission.task_type;
                let task = self
                    .inner
                    .registry
                    .cron_target(stored.kind, &stored.name, stored.version)
                    .map_or_else(|| stored.name.clone(), |target| target.name.to_owned());
                self.info_of(&task, record)
            })
            .collect()
    }

    fn info_of(
        &self,
        task: &str,
        record: StoredCronSchedule,
    ) -> Result<CronScheduleInfo, CronReadError> {
        let template = Template::decode(&record.admission.input).map_err(CronReadError::Storage)?;
        let name = template.name().map(str::to_owned);
        let (label, description) = self.cron_display(task, name.as_deref());
        let id = record.admission.id;
        Ok(CronScheduleInfo {
            id,
            name,
            label,
            description,
            expression: template.schedule.normalized().to_owned(),
            next_due: record.next_due_unix_ms.and_then(|due| {
                u64::try_from(due)
                    .ok()
                    .map(|millis| UNIX_EPOCH + Duration::from_millis(millis))
            }),
            paused: self.inner.runtime.cron.is_paused(id),
        })
    }

    async fn sync_cron_pause(&self) -> Result<(), CronReadError> {
        self.refresh_queue_control()
            .await
            .map(drop)
            .map_err(|fault| match fault {
                ControlFault::Timeout => CronReadError::Storage(TaskStoreError::Unavailable),
                ControlFault::Storage(error) => CronReadError::Storage(error),
            })
    }
}
