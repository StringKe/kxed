//! `task` 与 `cron` 运维命令。全部是启动档，owner 是 `TaskPlugin`；默认 assembly 总是注册它，所以这些命令总是出现。

mod cron;
mod dead;
#[cfg(all(test, feature = "storage-sqlite"))]
mod foreign_tests;
mod queue;
mod task;
#[cfg(test)]
mod tests;

use crate::{CronScheduleId, DeadCensus, TaskControlError, TaskDeclaration, TaskId, TaskService};
use kxed_core::command::Cell;
use kxed_core::{AppCtx, AppErr, StatusCode};
use std::sync::Arc;

impl From<TaskId> for Cell {
    fn from(id: TaskId) -> Self {
        Self::display(id)
    }
}

impl From<CronScheduleId> for Cell {
    fn from(id: CronScheduleId) -> Self {
        Self::display(id)
    }
}

kxed_core::command_group!(
    "task",
    "Inspect and control Tasks in the shared Task storage"
);
kxed_core::command_group!("task dead", "List, requeue and purge dead letters");
kxed_core::command_group!("cron", "List Cron schedules and trigger one now");

/// 与 `CronTriggerError::ProcessLocal` 同一个 code：都是命令进程与服务进程不共享 Task 存储。
const PROCESS_LOCAL_CODE: &str = "task_process_local";

/// 没有声明时只有显式写出的非缺省 SQL URL 或 Redis URL 会打开存储；另一种成因是 TaskPlugin 的显式内存模式。
pub(super) const NOT_OPEN: &str = "Task storage is not open in this process: the app declares no Task and no durable Event subscriber, so Task storage is opened only when tasks.storage.url names a non-default SQL database or a Redis or Valkey server, or TaskPlugin runs in its in-memory mode. This command would only see its own empty memory, so it is refused; declare a Task so that the storage is opened";

pub(super) const IN_MEMORY_SQLITE: &str = "Task storage is an in-memory SQLite database: tasks.storage.url gives every process its own copy, so this command would only see its own empty database and is refused; point tasks.storage.url at the database the serving processes use";

/// 命令进程里的 `TaskService`。本进程没有与服务进程共享的 Task 存储时一律以 503 拒绝（退出 69），读命令也不例外：
/// 它只读得到自己的空内存，输出空结果会被当成「服务进程没有记录」。auth、session 的进程内 store 是同一结论。
/// facade 的 `stat` 也经它取 service。
#[doc(hidden)]
pub fn command_service(ctx: &AppCtx) -> Result<Arc<TaskService>, AppErr> {
    let service = ctx.state::<TaskService>().ok_or(TaskControlError::Closed)?;
    if service.process_local() {
        return Err(process_local(NOT_OPEN));
    }
    if service.in_memory_sqlite() {
        return Err(process_local(IN_MEMORY_SQLITE));
    }
    Ok(service)
}

/// `down` 与 `up` 用的 `TaskService`：没有打开 Task 存储、但宿主给了本地维护文件时也放行，
/// 其余与 [`command_service`] 同一口径。
#[doc(hidden)]
pub fn maintenance_service(ctx: &AppCtx) -> Result<Arc<TaskService>, AppErr> {
    let service = ctx.state::<TaskService>().ok_or(TaskControlError::Closed)?;
    if !service.maintenance_shared() {
        return Err(process_local(NOT_OPEN));
    }
    if service.in_memory_sqlite() {
        return Err(process_local(IN_MEMORY_SQLITE));
    }
    Ok(service)
}

pub(super) fn process_local(message: &'static str) -> AppErr {
    AppErr::new(StatusCode::SERVICE_UNAVAILABLE, message).with_code(PROCESS_LOCAL_CODE)
}

/// 名字不属于任何声明时按用法错误拒绝并列出可选名字，过滤条件写错不会得到一张空表。
fn unknown_task(name: &str, known: impl IntoIterator<Item = &'static str>) -> AppErr {
    let mut known: Vec<&str> = known.into_iter().collect();
    known.sort_unstable();
    known.dedup();
    kxed_core::command::usage_error(format!(
        "no Task is named {name}; declared: {}",
        known.join(", ")
    ))
}

/// 死信命令的 `--name`：属于某个声明或别名，或存储里确有这个名字的死信（声明已删除、死信还在）时放行，
/// 其余按写错的名字拒绝，与 `task list --name` 同一口径。
fn dead_name_known(
    name: &str,
    declared: &[&'static TaskDeclaration],
    census: &[DeadCensus],
) -> Result<(), AppErr> {
    let claimed = declared
        .iter()
        .any(|declaration| declaration.names().any(|(_, known)| known == name));
    if claimed || census.iter().any(|row| row.name == name) {
        return Ok(());
    }
    let stored = census.iter().map(|row| row.name.as_str());
    let mut known: Vec<&str> = declared
        .iter()
        .map(|declaration| declaration.identity)
        .chain(stored)
        .collect();
    known.sort_unstable();
    known.dedup();
    Err(kxed_core::command::usage_error(format!(
        "no Task or dead letter is named {name}; known: {}",
        known.join(", ")
    )))
}

/// 校验死信命令的 `--name`；没给名字时不做普查。
async fn check_dead_name(service: &TaskService, name: Option<&str>) -> Result<(), AppErr> {
    let Some(name) = name else {
        return Ok(());
    };
    let declared: Vec<&'static TaskDeclaration> = crate::validate_registry()
        .map(|tasks| tasks.iter().collect())
        .unwrap_or_default();
    let census = service.dead_census().await?;
    dead_name_known(name, &declared, &census)
}
