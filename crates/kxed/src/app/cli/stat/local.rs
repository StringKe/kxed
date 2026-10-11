use super::super::builtin::BuiltinOutcome;
use crate::app::App;
use crate::runtime::RuntimeConfig;
use crate::{AppCtx, AppErr};
use axum::http::StatusCode;
use kxed_core::command::{Cell, Output, Record};
use kxed_core::ConfigRepository;
use kxed_task::{TaskDeclaration, TaskService, MAX_CRON_SCHEDULE_PAGE};
use std::time::SystemTime;

/// 命令进程按服务进程的配置连同一份 Task 存储；各声明的积压与死信明细见 `task list`、`task dead list`。
/// 内存模式下与 `task` 命令给出同一条警告。
pub(super) async fn stat(app: App) -> Result<BuiltinOutcome, AppErr> {
    let custom_store = app.task_store.is_some();
    app.run_booted("stat", move |ctx| async move {
        collect(ctx, custom_store).await.map(Output::from)
    })
    .await
}

async fn collect(ctx: AppCtx, custom_store: bool) -> Result<Record, AppErr> {
    let backend = if custom_store {
        "custom".to_owned()
    } else {
        storage_scheme(&ctx)?
    };
    let tasks = kxed_task::command_service(&ctx)?;
    let backlog = tasks.backlog().await.map_err(|error| {
        AppErr::new(
            StatusCode::SERVICE_UNAVAILABLE,
            format!("Task storage ({backend}) is unreachable: {error}"),
        )
    })?;
    let total = |field: fn(&kxed_task::TaskBacklog) -> u64| backlog.iter().map(field).sum::<u64>();
    let dead: u64 = tasks
        .dead_census()
        .await?
        .iter()
        .map(|census| census.dead)
        .sum();
    let cron = cron_census(&tasks).await?;
    Ok(Record::new()
        .field("storage_backend", backend)
        .field("tasks_unfinished", total(|row| row.unfinished))
        .field("tasks_scheduled", total(|row| row.scheduled))
        .field("tasks_queued", total(|row| row.queued))
        .field("tasks_running", total(|row| row.running))
        .field(
            "tasks_waiting",
            total(|row| row.mapping + row.waiting_children + row.reducing),
        )
        .field("dead_letters", dead)
        .field("cron_schedules", cron.schedules)
        .field(
            "cron_next_due",
            Cell::from(cron.next.as_ref().map(|(at, _)| *at)),
        )
        .field(
            "cron_next_schedule",
            Cell::opt(cron.next.map(|(_, name)| name)),
        ))
}

fn storage_scheme(ctx: &AppCtx) -> Result<String, AppErr> {
    let repository = ctx.require_state::<ConfigRepository>()?;
    let parts = RuntimeConfig::from_repository((*repository).clone())
        .map_err(|error| super::super::exit::startup_failure(&*error))?
        .into_parts();
    Ok(parts.task_storage.scheme().to_owned())
}

#[derive(Default)]
struct CronCensus {
    schedules: u64,
    /// 最早的下次触发时刻与计划名，名字写成 `<task>/<schedule>`，与 `cron run` 的写法一致。
    next: Option<(SystemTime, String)>,
}

/// 计划按 Task 类型存放，没有跨类型的列举：逐个声明翻页到底。
async fn cron_census(tasks: &TaskService) -> Result<CronCensus, AppErr> {
    let mut census = CronCensus::default();
    for declaration in inventory::iter::<TaskDeclaration> {
        let mut after = None;
        loop {
            let page = tasks
                .cron_schedules_named(declaration.identity, after, MAX_CRON_SCHEDULE_PAGE)
                .await?;
            for schedule in &page {
                census.schedules += 1;
                let Some(due) = schedule.next_due else {
                    continue;
                };
                if census.next.as_ref().is_none_or(|(next, _)| due < *next) {
                    let name = schedule.name.as_deref().unwrap_or(declaration.identity);
                    census.next = Some((due, format!("{}/{name}", declaration.identity)));
                }
            }
            if page.len() < MAX_CRON_SCHEDULE_PAGE {
                break;
            }
            after = page.last().map(|schedule| schedule.id);
        }
    }
    Ok(census)
}
