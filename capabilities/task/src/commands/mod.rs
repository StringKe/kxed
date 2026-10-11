//! `task` 与 `cron` 运维命令。全部是启动档，owner 是 `TaskPlugin`；默认 assembly 总是注册它，所以这些命令总是出现。

mod cron;
mod dead;
mod task;
#[cfg(test)]
mod tests;

use crate::{CronScheduleId, TaskControlError, TaskId, TaskService};
use kxed_core::command::Cell;
use kxed_core::{AppCtx, AppErr};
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

/// 命令进程里的 `TaskService`。内存模式下命令进程有自己的一份空存储，命令照常执行，只提醒结果看不到服务进程的记录。
/// facade 的 `stat` 也经它取 service，两处的警告是同一条。
#[doc(hidden)]
pub fn command_service(ctx: &AppCtx) -> Result<Arc<TaskService>, AppErr> {
    let service = ctx.state::<TaskService>().ok_or(TaskControlError::Closed)?;
    if service.process_local() {
        tracing::warn!("tasks.storage.url is not set: this command process keeps Tasks in its own memory and cannot see the Tasks of serving processes");
    }
    Ok(service)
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
