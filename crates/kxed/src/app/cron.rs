use super::App;
use kxed_task::{IntoCronSchedule, TaskService, TaskSpec};
use std::sync::Arc;

impl App {
    /// 全部 plugin ready 之后、`start` 返回之前以 Task identity 为名声明一个 Cron 计划：`.cron("0/5 * * * * *", Heartbeat)`。
    /// 要设补跑或重叠策略时传 `CronSchedule::parse(..)?.with_misfire(CronMisfire::Latest)`；表达式错误经 `KXED_CONFIG_CHECK` 预检与 `start` 报出同一条。
    /// 计划按名字对账：重复声明不会多触发，改表达式或 payload 时替换旧计划，删掉这一行后下次启动取消它。同一 Task 类型排多个计划用 [`App::cron_named`]。
    pub fn cron<T: TaskSpec>(self, schedule: impl IntoCronSchedule, task: T) -> Self {
        self.cron_named(T::IDENTITY, schedule, task)
    }

    /// 与 [`App::cron`] 相同，计划名由调用方给出；同一 Task 类型下名字重复时 `start` 失败，因为同名计划会互相替换。
    pub fn cron_named<T: TaskSpec>(
        mut self,
        name: &'static str,
        schedule: impl IntoCronSchedule,
        task: T,
    ) -> Self {
        if self.cron_names.contains(&(T::IDENTITY, name)) {
            self.startup_errors.push(format!(
                "Cron schedule name {name} for {} is declared twice",
                T::IDENTITY
            ));
            return self;
        }
        self.cron_names.push((T::IDENTITY, name));
        let checked = schedule
            .into_cron_schedule()
            .map_err(|error| error.to_string());
        let schedule = match checked.and_then(|schedule| {
            TaskService::check_cron_declaration::<T>(name)
                .map(|()| schedule)
                .map_err(|error| error.to_string())
        }) {
            Ok(schedule) => schedule,
            Err(error) => {
                self.startup_errors.push(format!(
                    "Cron schedule for {} named {name} is invalid: {error}",
                    T::IDENTITY
                ));
                return self;
            }
        };
        self.crons
            .push(Box::new(move |service: Arc<TaskService>, generation| {
                Box::pin(async move {
                    service
                        .declare_app_cron(name, schedule, task, generation)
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
