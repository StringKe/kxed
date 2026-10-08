use super::App;
use crate::{CronSchedule, TaskOptions, TaskService, TaskSpec};
use std::sync::Arc;

impl App {
    /// 全部 plugin ready 之后、`start` 返回之前以 Task identity 为名声明一个 Cron 计划；排程失败时启动回滚并返回错误。
    /// 计划按名字对账：每次启动重复声明不会多触发，改表达式、payload 或 options 时原子替换旧计划。
    /// 同一 Task 类型要排多个计划时用 [`App::cron_named`]。
    pub fn cron<T: TaskSpec>(self, task: T, schedule: CronSchedule, options: TaskOptions) -> Self {
        self.cron_named(T::IDENTITY, task, schedule, options)
    }

    /// 与 [`App::cron`] 相同，计划名由调用方给出；同一 Task 类型下名字重复时 `start` 失败，因为同名计划会互相替换。
    pub fn cron_named<T: TaskSpec>(
        mut self,
        name: &'static str,
        task: T,
        schedule: CronSchedule,
        options: TaskOptions,
    ) -> Self {
        if self.cron_names.contains(&(T::IDENTITY, name)) {
            self.startup_errors.push(format!(
                "Cron schedule name {name} for {} is declared twice",
                T::IDENTITY
            ));
            return self;
        }
        self.cron_names.push((T::IDENTITY, name));
        self.crons.push(Box::new(move |service: Arc<TaskService>| {
            Box::pin(async move {
                service
                    .declare_cron(name, task, schedule, options)
                    .await
                    .map(drop)
                    .map_err(|error| {
                        format!(
                            "Cron schedule for {} named {name} failed: {error}",
                            T::IDENTITY
                        )
                        .into()
                    })
            })
        }));
        self
    }
}
