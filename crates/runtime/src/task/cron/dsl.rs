//! 声明式 Cron 注册 DSL、构建代次与声明集合对账，收口在 `kxed-runtime::task::cron` 中，
//! `kxed::App` 仅保留薄透传入口。

use crate::task::{
    CronMisfire, CronOverlap, CronSchedule, IntoCronSchedule, TaskService, TaskSpec,
};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// `#[kxed::main]` 展开时记录的构建时刻（Unix 秒）；新构建代次高于先前构建，使回退部署的低代次节点无法撤销高代次声明的计划。
static BUILD_GENERATION: AtomicU64 = AtomicU64::new(0);

/// 记录当前二进制的构建时刻代次（供 `#[kxed::main]` 宏展开调用）。
pub fn record_build_generation(unix_secs: u64) {
    BUILD_GENERATION.store(unix_secs, Ordering::Relaxed);
}

/// `tasks.cron.generation` 为 0（缺省）时取构建时刻；不经 `#[kxed::main]` 启动的进程没有构建时刻，代次为 0。
pub fn effective_cron_generation(configured: u64) -> u64 {
    effective_generation(configured, BUILD_GENERATION.load(Ordering::Relaxed))
}

fn effective_generation(configured: u64, built: u64) -> u64 {
    if configured == 0 {
        built
    } else {
        configured
    }
}

type CronApplyFn = Box<
    dyn FnOnce(Arc<TaskService>, u64) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>>
        + Send,
>;

/// 应用启动前收集的 Cron 声明集合，负责重名检测、表达式校验、向 `TaskService` 注册与代次对账。
#[derive(Default)]
pub struct CronDeclarations {
    names: Vec<(&'static str, &'static str)>,
    entries: Vec<CronApplyFn>,
}

impl CronDeclarations {
    /// 声明一条命名 Cron 计划；重名或表达式非法时返回可读错误串，供 `config check` 与启动期统一报出。
    pub fn declare<T: TaskSpec>(
        &mut self,
        name: &'static str,
        schedule: impl IntoCronSchedule,
        task: T,
    ) -> Result<(), String> {
        self.declare_with_display(name, schedule, task, None, None)
    }

    /// 声明一条带可选展示名与说明的命名 Cron 计划。
    pub fn declare_with_display<T: TaskSpec>(
        &mut self,
        name: &'static str,
        schedule: impl IntoCronSchedule,
        task: T,
        label: Option<&'static str>,
        description: Option<&'static str>,
    ) -> Result<(), String> {
        self.declare_full(name, schedule, task, label, description, None)
    }

    fn declare_full<T: TaskSpec>(
        &mut self,
        name: &'static str,
        schedule: impl IntoCronSchedule,
        task: T,
        label: Option<&'static str>,
        description: Option<&'static str>,
        heartbeat: Option<&'static str>,
    ) -> Result<(), String> {
        if self.names.contains(&(T::NAME, name)) {
            return Err(format!(
                "Cron schedule name {name} for {} is declared twice",
                T::NAME
            ));
        }
        self.names.push((T::NAME, name));
        let checked = schedule
            .into_cron_schedule()
            .map_err(|error| error.to_string());
        let schedule = checked
            .and_then(|schedule| {
                TaskService::check_cron_declaration::<T>(name)
                    .map(|()| schedule)
                    .map_err(|error| error.to_string())
            })
            .map_err(|error| {
                format!(
                    "Cron schedule for {} named {name} is invalid: {error}",
                    T::NAME
                )
            })?;
        self.entries
            .push(Box::new(move |service: Arc<TaskService>, generation| {
                Box::pin(async move {
                    service.register_cron_display(T::NAME, name, label, description);
                    if !service.settings().scheduling_enabled {
                        return Ok(());
                    }
                    let handle = service
                        .declare_app_cron(name, schedule, task, generation)
                        .await
                        .map_err(|error| {
                            format!("Cron schedule for {} named {name} failed: {error}", T::NAME)
                        })?;
                    if let Some(slug) = heartbeat {
                        service.register_cron_heartbeat(handle.id(), slug);
                    }
                    Ok(())
                })
            }));
        Ok(())
    }

    /// 将声明式 [`CronRegistrar`] 中收集的条目并入当前声明集合，返回全部校验错误。
    pub fn apply_registrar(&mut self, registrar: CronRegistrar) -> Vec<String> {
        let mut errors = Vec::new();
        for entry in registrar.entries {
            if let Err(error) = entry(self) {
                errors.push(error);
            }
        }
        errors
    }

    /// 供不启动服务的子命令清空待排程闭包。
    pub fn clear_entries(&mut self) {
        self.entries.clear();
    }

    /// 排程依赖已激活的 `TaskService`，在全部 plugin ready 后执行；调度关闭时仅登记展示元信息，不写存储也不对账。
    pub async fn apply_to(
        self,
        service: Option<Arc<TaskService>>,
        generation: u64,
    ) -> Result<(), String> {
        let Some(service) = service else {
            return if self.entries.is_empty() {
                Ok(())
            } else {
                Err("App::cron requires the TaskService".to_owned())
            };
        };
        let scheduling = service.settings().scheduling_enabled;
        if !self.entries.is_empty() && scheduling {
            tracing::info!(
                generation,
                "declaring App::cron schedules; a process of a lower generation neither rewrites nor cancels them"
            );
        }
        for schedule in self.entries {
            schedule(service.clone(), generation).await?;
        }
        if scheduling {
            // 对账仅清理未再声明的计划，存储暂不可用时转入后台重试而不阻塞启动。
            service.reconcile_app_crons(self.names, generation).await;
        }
        Ok(())
    }
}

type RegistrarEntryFn = Box<dyn FnOnce(&mut CronDeclarations) -> Result<(), String>>;

/// `App::crons` 闭包内的声明式 Cron 注册器。
#[derive(Default)]
pub struct CronRegistrar {
    entries: Vec<RegistrarEntryFn>,
}

impl CronRegistrar {
    /// 以原始表达式或 `CronSchedule` 声明一个定时任务，返回条目配置器以链式设置名称、时区、补跑、重叠与心跳。
    pub fn schedule<T: TaskSpec>(
        &mut self,
        schedule: impl IntoCronSchedule,
        task: T,
    ) -> CronEntryBuilder<'_, T> {
        CronEntryBuilder::new(
            self,
            schedule.into_cron_schedule().map_err(|e| e.to_string()),
            task,
        )
    }

    /// 每 `n` 秒（`1..=59`）触发一次。
    pub fn every_seconds<T: TaskSpec>(&mut self, n: u8, task: T) -> CronEntryBuilder<'_, T> {
        CronEntryBuilder::new(
            self,
            CronSchedule::every_seconds(n).map_err(|e| e.to_string()),
            task,
        )
    }

    /// 每 `n` 分钟（`1..=59`）触发一次。
    pub fn every_minutes<T: TaskSpec>(&mut self, n: u8, task: T) -> CronEntryBuilder<'_, T> {
        CronEntryBuilder::new(
            self,
            CronSchedule::every_minutes(n).map_err(|e| e.to_string()),
            task,
        )
    }

    /// 每小时第 `minute` 分（`0..=59`）触发一次。
    pub fn hourly_at<T: TaskSpec>(&mut self, minute: u8, task: T) -> CronEntryBuilder<'_, T> {
        CronEntryBuilder::new(
            self,
            CronSchedule::hourly_at(minute).map_err(|e| e.to_string()),
            task,
        )
    }

    /// 每日 `hour:minute` 触发一次。
    pub fn daily_at<T: TaskSpec>(
        &mut self,
        hour: u8,
        minute: u8,
        task: T,
    ) -> CronEntryBuilder<'_, T> {
        CronEntryBuilder::new(
            self,
            CronSchedule::daily_at(hour, minute).map_err(|e| e.to_string()),
            task,
        )
    }

    /// 每周指定星期（`SUN`..`SAT`）的 `hour:minute` 触发一次。
    pub fn weekly_on<T: TaskSpec>(
        &mut self,
        weekday: &str,
        hour: u8,
        minute: u8,
        task: T,
    ) -> CronEntryBuilder<'_, T> {
        CronEntryBuilder::new(
            self,
            CronSchedule::weekly_on(weekday, hour, minute).map_err(|e| e.to_string()),
            task,
        )
    }
}

/// 单条 Cron 声明的链式配置器；Drop 时自动登记到 [`CronRegistrar`]。
pub struct CronEntryBuilder<'a, T: TaskSpec> {
    registrar: &'a mut CronRegistrar,
    name: &'static str,
    label: Option<&'static str>,
    description: Option<&'static str>,
    heartbeat: Option<&'static str>,
    schedule: Result<CronSchedule, String>,
    task: Option<T>,
}

impl<'a, T: TaskSpec> CronEntryBuilder<'a, T> {
    fn new(
        registrar: &'a mut CronRegistrar,
        schedule: Result<CronSchedule, String>,
        task: T,
    ) -> Self {
        Self {
            registrar,
            name: T::NAME,
            label: None,
            description: None,
            heartbeat: None,
            schedule,
            task: Some(task),
        }
    }
    /// 指定计划名（同一 Task 类型排多个计划时必填）。
    pub fn named(mut self, name: &'static str) -> Self {
        self.name = name;
        self
    }

    /// 指定展示名（如中文业务名称），供后台定时任务列表与详情优先展示。
    pub fn label(mut self, label: &'static str) -> Self {
        self.label = Some(label);
        self
    }

    /// 指定任务说明，供后台定时任务列表与详情展示。
    pub fn description(mut self, description: &'static str) -> Self {
        self.description = Some(description);
        self
    }

    /// 绑定心跳 slug：该计划每次执行成功时输出结构化 `heartbeat` 日志（失败不输出，便于外部断档告警）。
    pub fn heartbeat(mut self, slug: &'static str) -> Self {
        self.heartbeat = Some(slug);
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
        let label = self.label;
        let description = self.description;
        let heartbeat = self.heartbeat;
        let schedule = std::mem::replace(&mut self.schedule, Err(String::new()));
        self.registrar
            .entries
            .push(Box::new(move |declarations| match schedule {
                Ok(schedule) => {
                    declarations.declare_full(name, schedule, task, label, description, heartbeat)
                }
                Err(error) => Err(format!(
                    "Cron schedule for {} named {name} is invalid: {error}",
                    T::NAME
                )),
            }));
    }
}

#[cfg(test)]
#[path = "dsl_tests.rs"]
mod dsl_tests;
