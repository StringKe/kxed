use super::{command_service as service, unknown_task};
use crate::storage::MAX_FOREIGN_FORMAT_PAGE;
use crate::{
    CancelOutcome, TaskBacklog, TaskControlError, TaskId, TaskMode, TaskPlugin, TaskRegistration,
    TaskService,
};
use kxed_core::command::{Cell, Command, Output, Record, Table};
use kxed_core::{AppCtx, AppErr};

#[derive(Command)]
#[command(
    name = "task list",
    owners = [TaskPlugin],
    about = "Summarize the unfinished Tasks in the shared storage by declaration",
    long_about = "A name with stored records that no declaration or alias claims is listed with mode undeclared; those records are never claimed again. With --max the table is printed as usual and the command exits 1 when the declaration has more unfinished Tasks than COUNT, so a cron job or monitor can alert on the exit code. With --foreign-format the command instead lists up to 512 unfinished records whose envelope format this binary cannot read: no process of this version runs them, and task cancel --foreign-format ends them."
)]
struct TaskList {
    #[arg(long, help = "Only list this declaration (name or alias)")]
    name: Option<String>,
    #[arg(
        long,
        requires = "name",
        value_name = "COUNT",
        help = "With --name, exit 1 when the declaration has more than COUNT unfinished Tasks"
    )]
    max: Option<u64>,
    #[arg(
        conflicts_with = "name",
        help = "List the unfinished records in an envelope format this binary cannot read"
    )]
    foreign_format: bool,
}

impl Command for TaskList {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        if self.foreign_format {
            return Ok(foreign_table(service(ctx)?.as_ref()).await?.into());
        }
        let backlog = service(ctx)?.backlog().await?;
        let declared: Vec<&'static TaskRegistration> = crate::validate_registry()
            .map(|tasks| tasks.iter().collect())
            .unwrap_or_default();
        let (table, unfinished) = backlog_table(&declared, backlog, self.name.as_deref())?;
        Ok(above_max(table, unfinished, self.max))
    }
}

/// 超过阈值时表格照常输出，以 1 退出；`--json` 的文档不变，原因写在 stderr 的 note。
pub(super) fn above_max(table: Table, unfinished: u64, max: Option<u64>) -> Output {
    match max.filter(|max| unfinished > *max) {
        Some(max) => Output::from(table.note(format!(
            "{unfinished} unfinished Tasks, more than --max {max}"
        )))
        .failed(),
        None => table.into(),
    }
}

/// 别名名下的记录仍由当前声明领取，计入当前声明那一行。另返回所列各行 `unfinished` 之和，`--max` 按它判断。
pub(super) fn backlog_table(
    declared: &[&'static TaskRegistration],
    backlog: Vec<TaskBacklog>,
    only: Option<&str>,
) -> Result<(Table, u64), AppErr> {
    let mut rows: Vec<(Option<&'static TaskRegistration>, TaskBacklog)> = declared
        .iter()
        .map(|declaration| {
            let empty = TaskBacklog {
                name: declaration.name.to_owned(),
                ..TaskBacklog::default()
            };
            (Some(*declaration), empty)
        })
        .collect();
    let mut undeclared = Vec::new();
    for counts in backlog {
        let owner = rows.iter_mut().find(|(declaration, _)| {
            declaration
                .is_some_and(|declaration| declaration.names().any(|(_, name)| name == counts.name))
        });
        match owner {
            Some((_, total)) => add(total, &counts),
            None => undeclared.push((None, counts)),
        }
    }
    rows.extend(undeclared);
    let mut table = Table::new([
        "name",
        "mode",
        "queue",
        "version",
        "scheduled",
        "queued",
        "running",
        "waiting",
        "unfinished",
    ])
    .empty("No Task declarations.");
    let mut unfinished = 0;
    for (declaration, counts) in rows {
        let selected = only.is_none_or(|only| match declaration {
            Some(declaration) => declaration.names().any(|(_, name)| name == only),
            None => counts.name == only,
        });
        if !selected {
            continue;
        }
        let waiting = counts.mapping + counts.waiting_children + counts.reducing;
        unfinished += counts.unfinished;
        table.push((
            counts.name,
            declaration.map_or("undeclared", |declaration| mode(declaration.mode)),
            Cell::opt(declaration.map(|declaration| declaration.queue)),
            Cell::opt(declaration.map(|declaration| declaration.version)),
            counts.scheduled,
            counts.queued,
            counts.running,
            waiting,
            counts.unfinished,
        ));
    }
    if let (Some(only), true) = (only, table.rows().is_empty()) {
        let declared = declared.iter().map(|declaration| declaration.name);
        return Err(unknown_task(only, declared));
    }
    Ok((table, unfinished))
}

fn add(total: &mut TaskBacklog, counts: &TaskBacklog) {
    total.unfinished += counts.unfinished;
    total.scheduled += counts.scheduled;
    total.queued += counts.queued;
    total.running += counts.running;
    total.mapping += counts.mapping;
    total.waiting_children += counts.waiting_children;
    total.reducing += counts.reducing;
}

const fn mode(mode: TaskMode) -> &'static str {
    match mode {
        TaskMode::Normal => "normal",
        TaskMode::Map => "map",
        TaskMode::MapReduce => "map_reduce",
    }
}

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

pub(super) async fn foreign_table(service: &TaskService) -> Result<Table, TaskControlError> {
    let records = service
        .foreign_format_records(MAX_FOREIGN_FORMAT_PAGE)
        .await?;
    let mut table = Table::new(["id", "name", "version", "status", "format"])
        .empty("No unfinished records in a foreign envelope format.");
    for record in records {
        table.push((
            record.id,
            record.task_type.name,
            record.task_type.version,
            record.status.as_str(),
            record.format,
        ));
    }
    Ok(table)
}

#[derive(Command)]
#[command(
    name = "task cancel",
    owners = [TaskPlugin],
    about = "Cancel one unfinished Task, or with --foreign-format every unfinished record in an envelope format this binary cannot read; a Task already in a terminal state reports that status instead",
    long_about = "Records in a foreign envelope format were written by another version of the binary. Cancel them only after every process that reads that format is gone; while such a process still runs, it would have executed them."
)]
struct TaskCancel {
    #[arg(
        value_name = "TASK",
        required_unless = "foreign_format",
        help = "Task id"
    )]
    id: Option<TaskId>,
    #[arg(
        conflicts_with = "id",
        help = "Cancel every unfinished record in an envelope format this binary cannot read"
    )]
    foreign_format: bool,
}

impl Command for TaskCancel {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let service = service(ctx)?;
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

/// 一页一页取消，取消后的记录不再列出；某一页一条也没取消成（都已进入终态）就停，不在同一页上反复。
pub(super) async fn cancel_foreign(service: &TaskService) -> Result<u64, TaskControlError> {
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
