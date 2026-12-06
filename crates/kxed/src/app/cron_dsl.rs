//! 声明式 Cron 注册 DSL：`App::crons(|cron| { cron.daily_at(3, 0, Cleanup).timezone("Asia/Shanghai"); })`。
//! 所有表达式、时区与重名错误在 `config check` 预检与 `start` 中按同一口径校验。

use super::App;
use kxed_runtime::task::{CronMisfire, CronOverlap, CronSchedule, IntoCronSchedule, TaskSpec};

type ApplyFn = Box<dyn FnOnce(App) -> App>;

/// `App::crons` 闭包内的声明式 Cron 注册器。
#[derive(Default)]
pub struct CronRegistrar {
    entries: Vec<ApplyFn>,
}

impl CronRegistrar {
    /// 以原始表达式或 `CronSchedule` 声明一个定时任务，返回条目配置器以链式设置名称、时区、补跑与重叠策略。
    pub fn schedule<T: TaskSpec>(
        &mut self,
        schedule: impl IntoCronSchedule,
        task: T,
    ) -> CronEntryBuilder<'_, T> {
        let parsed = schedule
            .into_cron_schedule()
            .map_err(|error| error.to_string());
        CronEntryBuilder {
            registrar: self,
            name: T::NAME,
            schedule: parsed,
            task: Some(task),
        }
    }

    /// 每 `n` 秒（`1..=59`）触发一次。
    pub fn every_seconds<T: TaskSpec>(&mut self, n: u8, task: T) -> CronEntryBuilder<'_, T> {
        CronEntryBuilder {
            registrar: self,
            name: T::NAME,
            schedule: CronSchedule::every_seconds(n).map_err(|error| error.to_string()),
            task: Some(task),
        }
    }

    /// 每 `n` 分钟（`1..=59`）触发一次。
    pub fn every_minutes<T: TaskSpec>(&mut self, n: u8, task: T) -> CronEntryBuilder<'_, T> {
        CronEntryBuilder {
            registrar: self,
            name: T::NAME,
            schedule: CronSchedule::every_minutes(n).map_err(|error| error.to_string()),
            task: Some(task),
        }
    }

    /// 每小时第 `minute` 分（`0..=59`）触发一次。
    pub fn hourly_at<T: TaskSpec>(&mut self, minute: u8, task: T) -> CronEntryBuilder<'_, T> {
        CronEntryBuilder {
            registrar: self,
            name: T::NAME,
            schedule: CronSchedule::hourly_at(minute).map_err(|error| error.to_string()),
            task: Some(task),
        }
    }

    /// 每日 `hour:minute` 触发一次。
    pub fn daily_at<T: TaskSpec>(
        &mut self,
        hour: u8,
        minute: u8,
        task: T,
    ) -> CronEntryBuilder<'_, T> {
        CronEntryBuilder {
            registrar: self,
            name: T::NAME,
            schedule: CronSchedule::daily_at(hour, minute).map_err(|error| error.to_string()),
            task: Some(task),
        }
    }

    /// 每周指定星期（`SUN`..`SAT`）的 `hour:minute` 触发一次。
    pub fn weekly_on<T: TaskSpec>(
        &mut self,
        weekday: &str,
        hour: u8,
        minute: u8,
        task: T,
    ) -> CronEntryBuilder<'_, T> {
        CronEntryBuilder {
            registrar: self,
            name: T::NAME,
            schedule: CronSchedule::weekly_on(weekday, hour, minute)
                .map_err(|error| error.to_string()),
            task: Some(task),
        }
    }

    pub(super) fn apply(self, app: App) -> App {
        self.entries
            .into_iter()
            .fold(app, |current, entry| entry(current))
    }
}

/// 单条 Cron 声明的链式配置器；Drop 时自动登记到 [`CronRegistrar`]。
pub struct CronEntryBuilder<'a, T: TaskSpec> {
    registrar: &'a mut CronRegistrar,
    name: &'static str,
    schedule: Result<CronSchedule, String>,
    task: Option<T>,
}

impl<T: TaskSpec> CronEntryBuilder<'_, T> {
    /// 指定计划名（同一 Task 类型排多个计划时必填）。
    pub fn named(mut self, name: &'static str) -> Self {
        self.name = name;
        self
    }

    /// 设置 IANA 时区（如 `"Asia/Shanghai"`、`"UTC"`）。
    pub fn timezone(mut self, tz: &str) -> Self {
        let current = std::mem::replace(&mut self.schedule, Err(String::new()));
        self.schedule =
            current.and_then(|s| s.with_timezone(tz).map_err(|error| error.to_string()));
        self
    }

    /// 设置停机恢复后的补跑策略。
    pub fn misfire(mut self, misfire: CronMisfire) -> Self {
        let current = std::mem::replace(&mut self.schedule, Err(String::new()));
        self.schedule = current.map(|s| s.with_misfire(misfire));
        self
    }

    /// 设置上一次未结束时的重叠策略。
    pub fn overlap(mut self, overlap: CronOverlap) -> Self {
        let current = std::mem::replace(&mut self.schedule, Err(String::new()));
        self.schedule = current.map(|s| s.with_overlap(overlap));
        self
    }
}

impl<T: TaskSpec> Drop for CronEntryBuilder<'_, T> {
    fn drop(&mut self) {
        let Some(task) = self.task.take() else {
            return;
        };
        let name = self.name;
        let schedule = std::mem::replace(&mut self.schedule, Err(String::new()));
        self.registrar
            .entries
            .push(Box::new(move |mut app| match schedule {
                Ok(schedule) => app.cron_named(name, schedule, task),
                Err(error) => {
                    app.startup_errors.push(format!(
                        "Cron schedule for {} named {name} is invalid: {error}",
                        T::NAME
                    ));
                    app
                }
            }));
    }
}

impl App {
    /// 声明式批量注册 Cron 计划，复用 `config check` 预检、构建代次与重名校验。
    pub fn crons(self, configure: impl FnOnce(&mut CronRegistrar)) -> Self {
        let mut registrar = CronRegistrar::default();
        configure(&mut registrar);
        registrar.apply(self)
    }
}
