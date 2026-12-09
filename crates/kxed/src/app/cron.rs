use super::App;
use kxed_runtime::task::{
    effective_cron_generation, record_build_generation, CronRegistrar, IntoCronSchedule, TaskSpec,
};

pub(super) fn cron_generation(configured: u64) -> u64 {
    effective_cron_generation(configured)
}

impl App {
    #[doc(hidden)]
    pub fn __record_build_generation(unix_secs: u64) {
        record_build_generation(unix_secs);
    }

    /// 全部 plugin ready 之后、`start` 返回之前以 Task 的 name 为名声明一个 Cron 计划：`.cron("0/5 * * * * *", Heartbeat)`。
    pub fn cron<T: TaskSpec>(self, schedule: impl IntoCronSchedule, task: T) -> Self {
        self.cron_named(T::NAME, schedule, task)
    }

    /// 与 [`App::cron`] 相同，计划名由调用方给出；同一 Task 类型下名字重复时 `start` 失败。
    pub fn cron_named<T: TaskSpec>(
        mut self,
        name: &'static str,
        schedule: impl IntoCronSchedule,
        task: T,
    ) -> Self {
        if let Err(error) = self.crons.declare(name, schedule, task) {
            self.startup_errors.push(error);
        }
        self
    }

    /// 声明式批量注册 Cron 计划，复用 `config check` 预检、构建代次与重名校验。
    pub fn crons(mut self, configure: impl FnOnce(&mut CronRegistrar)) -> Self {
        let mut registrar = CronRegistrar::default();
        configure(&mut registrar);
        self.startup_errors
            .extend(self.crons.apply_registrar(registrar));
        self
    }
}
