use crate::{
    CronHandle, CronLookupError, CronReadError, CronSchedule, CronScheduleError, CronScheduleId,
    CronScheduleInfo, InstanceTrigger, TaskHandle, TaskOptions, TaskService, TaskSpec,
    TaskSubmitError,
};
use kxed_core::AppCtx;
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// 从任何带 `AppCtx` 的上下文提交 Task 与 Cron。service 取自 `AppState`，没有安装 `TaskPlugin` 时返回 `Closed`；
/// 停机后 service 自身的准入闸门同样返回 `Closed`，不会绕过 drain。
pub trait AppCtxTasks {
    fn submit<T: TaskSpec>(
        &self,
        task: T,
        options: TaskOptions,
    ) -> impl Future<Output = Result<TaskHandle<T>, TaskSubmitError>> + Send;

    fn submit_at<T: TaskSpec>(
        &self,
        task: T,
        at: SystemTime,
        options: TaskOptions,
    ) -> impl Future<Output = Result<TaskHandle<T>, TaskSubmitError>> + Send;

    fn submit_after<T: TaskSpec>(
        &self,
        task: T,
        delay: Duration,
        options: TaskOptions,
    ) -> impl Future<Output = Result<TaskHandle<T>, TaskSubmitError>> + Send;

    fn schedule_cron<T: TaskSpec>(
        &self,
        task: T,
        schedule: CronSchedule,
        options: TaskOptions,
    ) -> impl Future<Output = Result<CronHandle<T>, CronScheduleError>> + Send;

    /// 按名字对账的计划，语义见 [`TaskService::declare_cron`]。
    fn declare_cron<T: TaskSpec>(
        &self,
        name: &str,
        task: T,
        schedule: CronSchedule,
        options: TaskOptions,
    ) -> impl Future<Output = Result<CronHandle<T>, CronScheduleError>> + Send;

    /// 分页列出 `T` 仍会触发的计划，语义见 [`TaskService::cron_schedules`]。
    fn cron_schedules<T: TaskSpec>(
        &self,
        after: Option<CronScheduleId>,
        limit: usize,
    ) -> impl Future<Output = Result<Vec<CronScheduleInfo>, CronReadError>> + Send;

    fn lookup_schedule<T: TaskSpec>(
        &self,
        id: CronScheduleId,
    ) -> impl Future<Output = Result<CronHandle<T>, CronLookupError>> + Send;

    /// 在调用方的 sea-orm 连接或事务里接纳，语义见 [`TaskService::submit_in`]。
    #[cfg(feature = "storage-sql")]
    #[cfg_attr(docsrs, doc(cfg(feature = "storage-sql")))]
    fn submit_in<T: TaskSpec, C: sea_orm::ConnectionTrait>(
        &self,
        connection: &C,
        task: T,
        trigger: InstanceTrigger,
        options: TaskOptions,
    ) -> impl Future<Output = Result<TaskHandle<T>, TaskSubmitError>> + Send;
}

fn service<X: AsRef<AppCtx> + ?Sized>(ctx: &X) -> Option<Arc<TaskService>> {
    ctx.as_ref().state::<TaskService>()
}

impl<X: AsRef<AppCtx> + ?Sized> AppCtxTasks for X {
    fn submit<T: TaskSpec>(
        &self,
        task: T,
        options: TaskOptions,
    ) -> impl Future<Output = Result<TaskHandle<T>, TaskSubmitError>> + Send {
        let service = service(self);
        async move {
            let service = service.ok_or(TaskSubmitError::Closed)?;
            service.submit(task, InstanceTrigger::Now, options).await
        }
    }

    fn submit_at<T: TaskSpec>(
        &self,
        task: T,
        at: SystemTime,
        options: TaskOptions,
    ) -> impl Future<Output = Result<TaskHandle<T>, TaskSubmitError>> + Send {
        let service = service(self);
        async move {
            let service = service.ok_or(TaskSubmitError::Closed)?;
            service.submit_at(task, at, options).await
        }
    }

    fn submit_after<T: TaskSpec>(
        &self,
        task: T,
        delay: Duration,
        options: TaskOptions,
    ) -> impl Future<Output = Result<TaskHandle<T>, TaskSubmitError>> + Send {
        let service = service(self);
        async move {
            let service = service.ok_or(TaskSubmitError::Closed)?;
            service.submit_after(task, delay, options).await
        }
    }

    fn schedule_cron<T: TaskSpec>(
        &self,
        task: T,
        schedule: CronSchedule,
        options: TaskOptions,
    ) -> impl Future<Output = Result<CronHandle<T>, CronScheduleError>> + Send {
        let service = service(self);
        async move {
            let service = service.ok_or(CronScheduleError::Closed)?;
            service.schedule_cron(task, schedule, options).await
        }
    }

    fn declare_cron<T: TaskSpec>(
        &self,
        name: &str,
        task: T,
        schedule: CronSchedule,
        options: TaskOptions,
    ) -> impl Future<Output = Result<CronHandle<T>, CronScheduleError>> + Send {
        let service = service(self);
        let name = name.to_owned();
        async move {
            let service = service.ok_or(CronScheduleError::Closed)?;
            service.declare_cron(&name, task, schedule, options).await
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

    fn lookup_schedule<T: TaskSpec>(
        &self,
        id: CronScheduleId,
    ) -> impl Future<Output = Result<CronHandle<T>, CronLookupError>> + Send {
        let service = service(self);
        async move {
            let service = service.ok_or(CronLookupError::Closed)?;
            service.lookup_schedule::<T>(id).await
        }
    }

    #[cfg(feature = "storage-sql")]
    fn submit_in<T: TaskSpec, C: sea_orm::ConnectionTrait>(
        &self,
        connection: &C,
        task: T,
        trigger: InstanceTrigger,
        options: TaskOptions,
    ) -> impl Future<Output = Result<TaskHandle<T>, TaskSubmitError>> + Send {
        let service = service(self);
        async move {
            let service = service.ok_or(TaskSubmitError::Closed)?;
            service.submit_in(connection, task, trigger, options).await
        }
    }
}
