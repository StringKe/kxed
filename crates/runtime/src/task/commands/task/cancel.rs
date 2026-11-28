use super::super::{command_service as service, unknown_task};
use crate::task::service::MAX_PENDING_CANCEL;
use crate::task::storage::MAX_FOREIGN_FORMAT_PAGE;
use crate::task::{
    CancelOutcome, PendingCancelReport, TaskControlError, TaskId, TaskPlugin, TaskRegistration,
    TaskService,
};
use kxed_core::command::{Command, Output, Record};
use kxed_core::{AppCtx, AppErr};

#[derive(Command)]
#[command(
    name = "task cancel",
    owners = [TaskPlugin],
    destructive,
    about = "Cancel one unfinished Task by id, every Task that has not started with --all (optionally limited by --name and --queue), or with --foreign-format every unfinished record in an envelope format this binary cannot read",
    long_about = "A Task already in a terminal state reports that status instead. --all cancels scheduled and queued Tasks, at most 10000 per run; running Tasks and the children of a running Map or MapReduce root are left alone. When more remain, the result says so and running the same command again cancels the next 10000. Records in a foreign envelope format were written by another version of the binary; cancel them only after every process that reads that format is gone, since such a process would have executed them."
)]
struct TaskCancel {
    #[arg(
        value_name = "TASK",
        required_unless = "all",
        required_unless = "foreign_format",
        help = "Task id"
    )]
    id: Option<TaskId>,
    #[arg(
        conflicts_with = "id",
        help = "Cancel every scheduled or queued Task that has not started, at most 10000 per run"
    )]
    all: bool,
    #[arg(
        long,
        requires = "all",
        help = "With --all, only cancel Tasks of this declaration (name or alias)"
    )]
    name: Option<String>,
    #[arg(
        long,
        requires = "all",
        help = "With --all, only cancel Tasks of the declarations in this queue"
    )]
    queue: Option<String>,
    #[arg(
        conflicts_with = "id",
        conflicts_with = "all",
        help = "Cancel every unfinished record in an envelope format this binary cannot read"
    )]
    foreign_format: bool,
}

impl Command for TaskCancel {
    async fn check(&self, ctx: &AppCtx) -> Result<(), AppErr> {
        let service = service(ctx)?;
        if let Some(queue) = &self.queue {
            service
                .known_queue(queue)
                .map_err(|error| kxed_core::command::usage_error(error.to_string()))?;
        }
        let Some(name) = &self.name else {
            return Ok(());
        };
        let declared: Vec<&'static TaskRegistration> = crate::task::validate_registry()
            .map(|tasks| tasks.iter().collect())
            .unwrap_or_default();
        let stored = service.backlog().await?;
        pending_name_known(name, &declared, stored.iter().map(|row| row.name.as_str()))
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let service = service(ctx)?;
        if self.all {
            let (name, queue) = (self.name.as_deref(), self.queue.as_deref());
            let report = service
                .cancel_pending(name, queue, MAX_PENDING_CANCEL)
                .await?;
            return Ok(pending_outcome(report));
        }
        let (Some(id), false) = (self.id, self.foreign_format) else {
            let cancelled = cancel_foreign(&service).await?;
            return Ok(Record::new().field("cancelled", cancelled).into());
        };
        let (cancelled, status) = match service.cancel_any(id).await? {
            CancelOutcome::Cancelled => (true, "cancelled".to_owned()),
            CancelOutcome::TooLate { status } => (false, status.to_string()),
        };
        Ok(Record::new()
            .field("id", id)
            .field("cancelled", cancelled)
            .field("status", status)
            .into())
    }
}

/// `--all --name` 与 `task list --name` 同一口径：声明名、别名与存储里确有未结束记录的未声明名放行，写错的名字返回用法错误。
pub(in crate::task::commands) fn pending_name_known<'a>(
    name: &str,
    declared: &[&'static TaskRegistration],
    mut stored: impl Iterator<Item = &'a str>,
) -> Result<(), AppErr> {
    let claimed = declared
        .iter()
        .any(|declaration| declaration.names().any(|(_, known)| known == name));
    if claimed || stored.any(|known| known == name) {
        return Ok(());
    }
    Err(unknown_task(
        name,
        declared.iter().map(|declaration| declaration.name),
    ))
}

/// 停在上界时 `more` 为 true，并在结果后说明怎样续接。
pub(in crate::task::commands) fn pending_outcome(report: PendingCancelReport) -> Output {
    let mut record = Record::new()
        .field("cancelled", report.cancelled)
        .field("more", report.more);
    if report.more {
        record = record.note(format!(
            "stopped after {MAX_PENDING_CANCEL} Tasks; run the same command again to cancel the rest"
        ));
    }
    record.into()
}

/// 逐页取消未识别格式的记录（已取消记录自动脱离后续分页）；当单页无任何记录成功取消时终止循环。
pub(in crate::task::commands) async fn cancel_foreign(
    service: &TaskService,
) -> Result<u64, TaskControlError> {
    let mut cancelled = 0;
    loop {
        let mut progressed = false;
        for record in service
            .foreign_format_records(MAX_FOREIGN_FORMAT_PAGE)
            .await?
        {
            if service.cancel_any(record.id).await? == CancelOutcome::Cancelled {
                cancelled += 1;
                progressed = true;
            }
        }
        if !progressed {
            return Ok(cancelled);
        }
    }
}
