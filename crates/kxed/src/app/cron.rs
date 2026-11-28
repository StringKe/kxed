use super::App;
use kxed_runtime::task::{IntoCronSchedule, TaskService, TaskSpec};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// `#[kxed::main]` 展开时记录的构建时刻（Unix 秒）；新构建代次高于先前构建，使回退部署的低代次节点无法撤销高代次声明的计划。
/// 取 `SOURCE_DATE_EPOCH` 时要求它随发布递增，规则见 TASK 第 5 节。
static BUILD_GENERATION: AtomicU64 = AtomicU64::new(0);

/// `tasks.cron.generation` 为 0（缺省）时取构建时刻；不经 `#[kxed::main]` 启动的进程没有构建时刻，代次为 0。
pub(super) fn cron_generation(configured: u64) -> u64 {
    effective_generation(configured, BUILD_GENERATION.load(Ordering::Relaxed))
}

fn effective_generation(configured: u64, built: u64) -> u64 {
    if configured == 0 {
        built
    } else {
        configured
    }
}

impl App {
    #[doc(hidden)]
    pub fn __record_build_generation(unix_secs: u64) {
        BUILD_GENERATION.store(unix_secs, Ordering::Relaxed);
    }

    /// 全部 plugin ready 之后、`start` 返回之前以 Task 的 name 为名声明一个 Cron 计划：`.cron("0/5 * * * * *", Heartbeat)`。
    /// 要设补跑或重叠策略时传 `CronSchedule::parse(..)?.with_misfire(CronMisfire::CatchUp)`；表达式错误经 `config check` 预检与 `start` 报出同一条。
    /// 计划按名字对账：重复声明不会多触发，改表达式或 payload 时覆盖同名计划，删掉这一行后下次启动取消它。同一 Task 类型排多个计划用 [`App::cron_named`]。
    pub fn cron<T: TaskSpec>(self, schedule: impl IntoCronSchedule, task: T) -> Self {
        self.cron_named(T::NAME, schedule, task)
    }

    /// 与 [`App::cron`] 相同，计划名由调用方给出；同一 Task 类型下名字重复时 `start` 失败，因为同名计划会互相替换。
    pub fn cron_named<T: TaskSpec>(
        mut self,
        name: &'static str,
        schedule: impl IntoCronSchedule,
        task: T,
    ) -> Self {
        if self.cron_names.contains(&(T::NAME, name)) {
            self.startup_errors.push(format!(
                "Cron schedule name {name} for {} is declared twice",
                T::NAME
            ));
            return self;
        }
        self.cron_names.push((T::NAME, name));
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
                    T::NAME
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
                            format!("Cron schedule for {} named {name} failed: {error}", T::NAME)
                                .into()
                        })
                })
            }));
        self
    }
}

#[cfg(test)]
mod tests {
    use super::effective_generation;

    #[test]
    fn the_build_time_is_the_generation_unless_configured() {
        assert_eq!(effective_generation(0, 1_790_000_000), 1_790_000_000);
        assert_eq!(effective_generation(7, 1_790_000_000), 7);
        assert_eq!(effective_generation(0, 0), 0);
    }
}
