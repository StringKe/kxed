mod cancel;
mod list;

use super::command_service as service;
use crate::task::{TaskId, TaskPlugin};
#[cfg(test)]
pub(super) use cancel::count_pending_matches;
#[cfg(all(test, feature = "task-sqlite"))]
pub(super) use cancel::{cancel_foreign, pending_name_known, pending_outcome, preview_cancel};
use kxed_core::command::{Command, Output, Record};
use kxed_core::{AppCtx, AppErr};
#[cfg(all(test, feature = "task-sqlite"))]
pub(super) use list::foreign_table;
#[cfg(test)]
pub(super) use list::{above_max, backlog_table};

#[derive(Command)]
#[command(
    name = "task show",
    owners = [TaskPlugin],
    about = "Show the declaration and status of one Task; a failed Task also shows its failure code and message"
)]
struct TaskShow {
    #[arg(value_name = "TASK", help = "Task id")]
    id: TaskId,
}

impl Command for TaskShow {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let info = service(ctx)?.inspect_any(self.id).await?;
        let mut record = Record::new()
            .field("id", info.id)
            .field("name", info.name)
            .field("version", info.version)
            .field("status", info.status.as_str());
        if let Some(failure) = info.failure {
            record = record
                .field("code", failure.code)
                .field("message", failure.message);
        }
        Ok(record.into())
    }
}
