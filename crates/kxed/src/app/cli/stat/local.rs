use super::super::builtin::BuiltinOutcome;
use crate::app::App;
use crate::runtime::RuntimeConfig;
use crate::{AppCtx, AppErr};
use axum::http::StatusCode;
use kxed_core::command::{Cell, Output, Record};
use kxed_core::ConfigRepository;
use kxed_task::{TaskControlError, TaskDeclaration, TaskService, MAX_CRON_SCHEDULE_PAGE};
use std::fmt::Display;
use std::future::Future;
use std::time::{Duration, SystemTime};

/// 命令进程按服务进程的配置连同一份 Task 存储；各声明的积压与死信明细见 `task list`、`task dead list`。
/// 存储没有打开或是内存 SQLite 时与 `task` 命令同样拒绝。
pub(super) async fn stat(app: App, json: bool) -> Result<BuiltinOutcome, AppErr> {
    let custom_store = app.task_store.is_some();
    app.run_booted("stat", move |ctx| async move {
        collect(ctx, custom_store, json).await
    })
    .await
}

/// 积压、死信、Cron 三段各读各的：一段失败时它的字段是空值，其余段照常输出，命令以 1 退出；三段都失败才整条报错。
/// 原因不走日志（日志级别会把它滤掉）：文本模式是 stderr 的 `note:` 行，`--json` 是文档里的 `errors` 数组。
/// Redis 存储下积压与死信的普查逐条读记录，Cron 一段按声明逐页翻完；三段各自受 `tasks.storage.startup_timeout` 约束。
async fn collect(ctx: AppCtx, custom_store: bool, json: bool) -> Result<Output, AppErr> {
    let backend = if custom_store {
        "custom".to_owned()
    } else {
        storage_scheme(&ctx)?
    };
    let tasks = kxed_task::command_service(&ctx)?;
    let mut failures = Vec::new();
    let backlog = section(&mut failures, &backend, "backlog", tasks.backlog().await);
    let dead = section(
        &mut failures,
        &backend,
        "dead letters",
        tasks.dead_census().await,
    );
    let deadline = tasks.settings().storage_startup_deadline;
    let cron = section(
        &mut failures,
        &backend,
        "Cron schedules",
        bounded(deadline, cron_census(&tasks)).await,
    );
    if let (None, None, None) = (&backlog, &dead, &cron) {
        return Err(AppErr::new(
            StatusCode::SERVICE_UNAVAILABLE,
            failures.join("; "),
        ));
    }
    let total = |field: fn(&kxed_task::TaskBacklog) -> u64| {
        let sum = |rows: &Vec<kxed_task::TaskBacklog>| {
            rows.iter()
                .fold(0_u64, |total, row| total.saturating_add(field(row)))
        };
        Cell::opt(backlog.as_ref().map(sum))
    };
    let dead = dead.map(|census| {
        census
            .iter()
            .fold(0_u64, |total, row| total.saturating_add(row.dead))
    });
    let next = cron.as_ref().and_then(|census| census.next.as_ref());
    let record = Record::new()
        .field("storage_backend", backend)
        .field("tasks_unfinished", total(|row| row.unfinished))
        .field("tasks_scheduled", total(|row| row.scheduled))
        .field("tasks_queued", total(|row| row.queued))
        .field("tasks_running", total(|row| row.running))
        .field(
            "tasks_waiting",
            total(|row| row.mapping + row.waiting_children + row.reducing),
        )
        .field("dead_letters", Cell::opt(dead))
        .field(
            "cron_schedules",
            Cell::opt(cron.as_ref().map(|census| census.schedules)),
        )
        .field("cron_next_due", Cell::from(next.map(|(at, _)| *at)))
        .field(
            "cron_next_schedule",
            Cell::opt(next.map(|(_, name)| name.clone())),
        );
    Ok(report(record, failures, json))
}

/// `errors` 在 `--json` 下总是存在，没有失败时是空数组，脚本不用先判断键在不在。
pub(super) fn report(record: Record, failures: Vec<String>, json: bool) -> Output {
    let failed = !failures.is_empty();
    let output = if json {
        let mut document = record.to_json();
        document["errors"] = serde_json::json!(failures);
        Output::Value(document)
    } else {
        failures.into_iter().fold(record, Record::note).into()
    };
    if failed {
        output.failed()
    } else {
        output
    }
}

/// 一段的读取结果：失败时把原因记进 `failures`。超时与存储故障分开说，超时给出要调的键。
pub(super) fn section<T, E>(
    failures: &mut Vec<String>,
    backend: &str,
    what: &str,
    read: Result<T, E>,
) -> Option<T>
where
    E: Into<SectionError>,
{
    match read.map_err(Into::into) {
        Ok(value) => Some(value),
        Err(SectionError::Timeout) => {
            failures.push(format!(
                "reading {what} from Task storage ({backend}) did not finish within tasks.storage.startup_timeout; raise it for a large backlog"
            ));
            None
        }
        Err(SectionError::Failed(reason)) => {
            failures.push(format!(
                "reading {what} from Task storage ({backend}) failed: {reason}"
            ));
            None
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum SectionError {
    Timeout,
    Failed(String),
}

/// 一段读取的整体期限：单页各有自己的期限，页数没有上界，到期归入 `Timeout`，不与存储自己报的失败混在一起。
pub(super) async fn bounded<T>(
    deadline: Duration,
    read: impl Future<Output = Result<T, String>>,
) -> Result<T, SectionError> {
    tokio::time::timeout(deadline, read)
        .await
        .map_err(|_| SectionError::Timeout)?
        .map_err(SectionError::Failed)
}

impl From<TaskControlError> for SectionError {
    fn from(error: TaskControlError) -> Self {
        match error {
            TaskControlError::Timeout => Self::Timeout,
            other => Self::Failed(other.to_string()),
        }
    }
}

impl From<String> for SectionError {
    fn from(reason: String) -> Self {
        Self::Failed(reason)
    }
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
    /// 最早的下次触发时刻与它的写法：有名计划是 `<task>/<name>`，无名计划是计划 id，两种 `cron run` 都接受。
    next: Option<(SystemTime, String)>,
}

/// 只数本 binary 会触发的计划，所以逐个声明翻页到底：按声明读走声明索引，
/// 跨声明的 `cron_schedule_page` 在 SQL 上走不了它，在 Redis 上每页要读声明数乘页长。
async fn cron_census(tasks: &TaskService) -> Result<CronCensus, String> {
    let mut census = CronCensus::default();
    for declaration in inventory::iter::<TaskDeclaration> {
        let mut after = None;
        loop {
            let page = tasks
                .cron_schedules_named(declaration.identity, after, MAX_CRON_SCHEDULE_PAGE)
                .await
                .map_err(|error| error.to_string())?;
            for schedule in &page {
                census.schedules += 1;
                let Some(due) = schedule.next_due else {
                    continue;
                };
                if census.next.as_ref().is_none_or(|(next, _)| due < *next) {
                    let name =
                        cron_run_name(declaration.identity, schedule.name.as_deref(), &schedule.id);
                    census.next = Some((due, name));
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

/// `cron run` 认 `<task>/<name>` 与计划 id；无名计划没有前一种写法。
pub(super) fn cron_run_name(task: &str, name: Option<&str>, id: &impl Display) -> String {
    match name {
        Some(name) => format!("{task}/{name}"),
        None => id.to_string(),
    }
}
