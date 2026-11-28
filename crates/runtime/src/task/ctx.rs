use crate::task::{
    CronHandle, CronLookupError, CronReadError, CronScheduleError, CronScheduleId,
    CronScheduleInfo, IntoCronSchedule, ParseCronScheduleIdError, ParseTaskIdError, Submit,
    TaskHandle, TaskId, TaskLookupError, TaskService, TaskSpec, TaskSubmitError,
};
use kxed_core::{AppCtx, AppErr};
use std::future::Future;
use std::sync::Arc;

/// 任务操作入参转换契约，支持传入 [`TaskId`] 或其十六进制文本引用，格式非法时返回 `InvalidId`。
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

/// Cron 计划操作入参转换契约，支持传入 [`CronScheduleId`] 或其十六进制文本引用，格式非法时返回 `InvalidId`。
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

/// 面向任意 `AsRef<AppCtx>` 上下文的后台任务与 Cron 调度扩展方法；未安装 [`TaskPlugin`](crate::task::TaskPlugin) 或处于停机排空期时拒绝准入。
pub trait AppCtxTasks {
    /// 获取 [`TaskService`] 以执行队列启停、死信管理与维护查询；未注册时返回 500 `state_not_registered`。
    fn tasks(&self) -> Result<Arc<TaskService>, AppErr>;

    /// 构建单条任务提交请求：`ctx.submit(task).await?` 立即入队，链式调度与幂等选项见 [`Submit`]。
    fn submit<T: TaskSpec>(&self, task: T) -> Submit<'_, T>;

    /// 批量接纳同类型的多条任务（单批上限 1000 条），返回与输入同序的句柄；持久化存储下保证整批原子提交。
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
