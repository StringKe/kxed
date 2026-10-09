use super::builder::set_once;
use super::App;
use crate::{CronSchedule, TaskOptions, TaskService, TaskSpec};
use std::sync::Arc;

impl App {
    /// 全部 plugin ready 之后、`start` 返回之前以 Task identity 为名声明一个 Cron 计划；排程失败时启动回滚并返回错误。
    /// 计划按名字对账：重复声明不会多触发，改表达式、payload 或 options 时替换旧计划，删掉这一行后下次启动取消它。
    /// 同一 Task 类型要排多个计划时用 [`App::cron_named`]。
    pub fn cron<T: TaskSpec>(self, task: T, schedule: CronSchedule, options: TaskOptions) -> Self {
        self.cron_named(T::IDENTITY, task, schedule, options)
    }

    /// 与 [`App::cron`] 相同，计划名由调用方给出；同一 Task 类型下名字重复时 `start` 失败，因为同名计划会互相替换。
    /// 名字长度与 Cron 选项在登记时就判定，错误经 `KXED_CONFIG_CHECK` 预检与 `start` 报出同一条。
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
        if let Err(error) = TaskService::check_cron_declaration::<T>(name, &options) {
            self.startup_errors.push(format!(
                "Cron schedule for {} named {name} is invalid: {error}",
                T::IDENTITY
            ));
            return self;
        }
        self.crons
            .push(Box::new(move |service: Arc<TaskService>, generation| {
                Box::pin(async move {
                    service
                        .declare_app_cron(name, task, schedule, options, generation)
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

    /// 本版本 `App::cron` 声明的代次，默认 0。滚动发布中旧代次的进程重启时，不改写、也不取消更高代次声明的计划。
    /// 每次发布递增，回滚到旧代码也要用更高的代次；重复调用时 `start` 失败。
    pub fn cron_generation(mut self, generation: u64) -> Self {
        let slot = &mut self.cron_generation;
        set_once(
            slot,
            generation,
            "cron_generation",
            &mut self.startup_errors,
        );
        self
    }
}
