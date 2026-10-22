use crate::{
    CronHandle, CronLookupError, CronReadError, CronScheduleError, CronScheduleId,
    CronScheduleInfo, IntoCronSchedule, ParseCronScheduleIdError, ParseTaskIdError, Submit,
    TaskHandle, TaskId, TaskLookupError, TaskService, TaskSpec, TaskSubmitError,
};
use kxed_core::{AppCtx, AppErr};
use std::future::Future;
use std::sync::Arc;

/// 所有收 Task id 的方法（`lookup_task`、`TaskService::lookup_task`、`inspect_any`、`cancel_any`、`requeue_dead`、`purge_dead`）共用的 id：
/// `Path<TaskId>` 或 `Json` 取出的 `TaskId`，或它的文本（`&str`、`&String`），文本不合法返回各自错误类型的 `InvalidId`。
pub trait IntoTaskId {
    fn into_task_id(self) -> Result<TaskId, ParseTaskIdError>;
}

impl IntoTaskId for TaskId {
    fn into_task_id(self) -> Result<TaskId, ParseTaskIdError> {
        Ok(self)
    }
}

impl<T: AsRef<str> + ?Sized> IntoTaskId for &T {
    fn into_task_id(self) -> Result<TaskId, ParseTaskIdError> {
        self.as_ref().parse()
    }
}

/// 所有收计划 id 的方法（`lookup_cron`、`TaskService::lookup_cron`、`trigger_cron`）共用的 id：
/// `CronScheduleId` 或它的文本（`&str`、`&String`），文本不合法返回各自错误类型的 `InvalidId`。
pub trait IntoCronScheduleId {
    fn into_cron_schedule_id(self) -> Result<CronScheduleId, ParseCronScheduleIdError>;
}

impl IntoCronScheduleId for CronScheduleId {
    fn into_cron_schedule_id(self) -> Result<CronScheduleId, ParseCronScheduleIdError> {
        Ok(self)
    }
}

impl<T: AsRef<str> + ?Sized> IntoCronScheduleId for &T {
    fn into_cron_schedule_id(self) -> Result<CronScheduleId, ParseCronScheduleIdError> {
        self.as_ref().parse()
    }
}

/// 从任何带 `AppCtx` 的上下文提交、回查 Task 与登记 Cron。service 取自 `AppState`，没有安装 `TaskPlugin` 时返回 `Closed`
/// （`lookup_task` 的错误类型没有 `Closed`，返回同为 503 的 `OwnerUnavailable`）；停机后准入闸门同样返回 `Closed`，不绕过 drain。
pub trait AppCtxTasks {
    /// 队列控制、死信与维护状态这类运维操作的 [`TaskService`]：`ctx.tasks()?.pause_queue("reports").await?`。
    /// 没有安装 `TaskPlugin` 时返回 500、code `state_not_registered`。
    fn tasks(&self) -> Result<Arc<TaskService>, AppErr>;

    /// `ctx.submit(task).await?` 立即入队；`.at`、`.after`、`.key`、`.retry` 等链式方法见 [`Submit`]。
    fn submit<T: TaskSpec>(&self, task: T) -> Submit<'_, T>;

    /// `ctx.submit_all(tasks).await?` 一次接纳同一类型的一批 Task（至多 1000 条），返回与输入同序的 handle；
    /// 持久存储下全成或全不成，语义见 [`TaskService::submit_all`]。
    fn submit_all<T: TaskSpec>(
        &self,
        tasks: impl IntoIterator<Item = T>,
    ) -> impl Future<Output = Result<Vec<TaskHandle<T>>, TaskSubmitError>> + Send;

    /// 按 `TaskId` 或它的文本回查：文本不合法返回 `InvalidId`（400），类型不符与不存在同为 404。
    fn lookup_task<T: TaskSpec>(
        &self,
        id: impl IntoTaskId,
    ) -> impl Future<Output = Result<TaskHandle<T>, TaskLookupError>> + Send;

    /// 运行期登记一个 Cron 计划；优先级取声明值，表达式写错返回 `InvalidSchedule`。
    fn schedule_cron<T: TaskSpec>(
        &self,
        schedule: impl IntoCronSchedule,
        task: T,
    ) -> impl Future<Output = Result<CronHandle<T>, CronScheduleError>> + Send;

    /// 按名字对账的计划，语义见 [`TaskService::declare_cron`]。
    fn declare_cron<T: TaskSpec>(
        &self,
        name: &str,
        schedule: impl IntoCronSchedule,
        task: T,
    ) -> impl Future<Output = Result<CronHandle<T>, CronScheduleError>> + Send;

    /// 分页列出 `T` 仍会触发的计划，语义见 [`TaskService::cron_schedules`]。
    fn cron_schedules<T: TaskSpec>(
        &self,
        after: Option<CronScheduleId>,
        limit: usize,
    ) -> impl Future<Output = Result<Vec<CronScheduleInfo>, CronReadError>> + Send;

    /// 与 `lookup_task` 同样按 id 或它的文本回查：文本不合法返回 `InvalidId`（400），类型不符与不存在同为 404。
    fn lookup_cron<T: TaskSpec>(
        &self,
        id: impl IntoCronScheduleId,
    ) -> impl Future<Output = Result<CronHandle<T>, CronLookupError>> + Send;
}

fn service<C: AsRef<AppCtx> + ?Sized>(ctx: &C) -> Option<Arc<TaskService>> {
    ctx.as_ref().state::<TaskService>()
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxTasks for C {
    #[track_caller]
    fn tasks(&self) -> Result<Arc<TaskService>, AppErr> {
        self.as_ref().require_state::<TaskService>()
    }

    fn submit<T: TaskSpec>(&self, task: T) -> Submit<'_, T> {
        Submit::new(service(self), task)
    }

    fn submit_all<T: TaskSpec>(
        &self,
        tasks: impl IntoIterator<Item = T>,
    ) -> impl Future<Output = Result<Vec<TaskHandle<T>>, TaskSubmitError>> + Send {
        let service = service(self);
        let tasks: Vec<T> = tasks.into_iter().collect();
        async move {
            let service = service.ok_or(TaskSubmitError::Closed)?;
            service.submit_all(tasks).await
        }
    }

    fn lookup_task<T: TaskSpec>(
        &self,
        id: impl IntoTaskId,
    ) -> impl Future<Output = Result<TaskHandle<T>, TaskLookupError>> + Send {
        let service = service(self);
        let id = id.into_task_id();
        async move {
            let id = id.map_err(TaskLookupError::InvalidId)?;
            let service = service.ok_or(TaskLookupError::OwnerUnavailable)?;
            service.lookup_task::<T>(id).await
        }
    }

    fn schedule_cron<T: TaskSpec>(
        &self,
        schedule: impl IntoCronSchedule,
        task: T,
    ) -> impl Future<Output = Result<CronHandle<T>, CronScheduleError>> + Send {
        let service = service(self);
        let schedule = schedule.into_cron_schedule();
        async move {
            let service = service.ok_or(CronScheduleError::Closed)?;
            let schedule = schedule.map_err(CronScheduleError::InvalidSchedule)?;
            service.schedule_cron(schedule, task).await
        }
    }

    fn declare_cron<T: TaskSpec>(
        &self,
        name: &str,
        schedule: impl IntoCronSchedule,
        task: T,
    ) -> impl Future<Output = Result<CronHandle<T>, CronScheduleError>> + Send {
        let service = service(self);
        let name = name.to_owned();
        let schedule = schedule.into_cron_schedule();
        async move {
            let service = service.ok_or(CronScheduleError::Closed)?;
            let schedule = schedule.map_err(CronScheduleError::InvalidSchedule)?;
            service.declare_cron(&name, schedule, task).await
        }
    }

    fn cron_schedules<T: TaskSpec>(
        &self,
        after: Option<CronScheduleId>,
        limit: usize,
    ) -> impl Future<Output = Result<Vec<CronScheduleInfo>, CronReadError>> + Send {
        let service = service(self);
        async move {
            let service = service.ok_or(CronReadError::Closed)?;
            service.cron_schedules::<T>(after, limit).await
        }
    }

    fn lookup_cron<T: TaskSpec>(
        &self,
        id: impl IntoCronScheduleId,
    ) -> impl Future<Output = Result<CronHandle<T>, CronLookupError>> + Send {
        let service = service(self);
        let id = id.into_cron_schedule_id();
        async move {
            let id = id.map_err(CronLookupError::InvalidId)?;
            let service = service.ok_or(CronLookupError::Closed)?;
            service.lookup_cron::<T>(id).await
        }
    }
}
