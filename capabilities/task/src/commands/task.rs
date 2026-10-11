use super::{command_service as service, unknown_task};
use crate::{CancelOutcome, TaskBacklog, TaskDeclaration, TaskId, TaskMode, TaskPlugin};
use kxed_core::command::{Cell, Command, Output, Record, Table};
use kxed_core::{AppCtx, AppErr};

#[derive(Command)]
#[command(
    name = "task list",
    plugin = TaskPlugin,
    about = "Summarize the unfinished Tasks in the shared storage by declaration",
    long_about = "A name with stored records that no declaration or alias claims is listed with mode undeclared; those records are never claimed again."
)]
struct TaskList {
    #[arg(long, help = "Only list this declaration (name or alias)")]
    name: Option<String>,
}

impl Command for TaskList {
    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        let backlog = service(&ctx)?.backlog().await?;
        let declared: Vec<&'static TaskDeclaration> = crate::validate_registry()
            .map(|tasks| tasks.iter().collect())
            .unwrap_or_default();
        Ok(backlog_table(&declared, backlog, self.name.as_deref())?.into())
    }
}

/// 别名名下的记录仍由当前声明领取，计入当前声明那一行。
pub(super) fn backlog_table(
    declared: &[&'static TaskDeclaration],
    backlog: Vec<TaskBacklog>,
    only: Option<&str>,
) -> Result<Table, AppErr> {
    let mut rows: Vec<(Option<&'static TaskDeclaration>, TaskBacklog)> = declared
        .iter()
        .map(|declaration| {
            let empty = TaskBacklog {
                name: declaration.identity.to_owned(),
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
    for (declaration, counts) in rows {
        let selected = only.is_none_or(|only| match declaration {
            Some(declaration) => declaration.names().any(|(_, name)| name == only),
            None => counts.name == only,
        });
        if !selected {
            continue;
        }
        let waiting = counts.mapping + counts.waiting_children + counts.reducing;
        table.push([
            Cell::from(counts.name),
            Cell::from(declaration.map_or("undeclared", |declaration| mode(declaration.mode))),
            Cell::opt(declaration.map(|declaration| declaration.queue)),
            Cell::opt(declaration.map(|declaration| declaration.version)),
            Cell::from(counts.scheduled),
            Cell::from(counts.queued),
            Cell::from(counts.running),
            Cell::from(waiting),
            Cell::from(counts.unfinished),
        ]);
    }
    if let (Some(only), true) = (only, table.rows().is_empty()) {
        let declared = declared.iter().map(|declaration| declaration.identity);
        return Err(unknown_task(only, declared));
    }
    Ok(table)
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
    plugin = TaskPlugin,
    about = "Show the declaration and status of one Task; a failed Task also shows its failure code and message"
)]
struct TaskShow {
    #[arg(help = "Task id")]
    id: TaskId,
}

impl Command for TaskShow {
    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        let info = service(&ctx)?.inspect_any(self.id).await?;
        let mut record = Record::new()
            .field("id", info.id.to_string())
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

#[derive(Command)]
#[command(
    name = "task cancel",
    plugin = TaskPlugin,
    about = "Cancel one unfinished Task; a Task already in a terminal state reports that status instead"
)]
struct TaskCancel {
    #[arg(help = "Task id")]
    id: TaskId,
}

impl Command for TaskCancel {
    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        let (cancelled, status) = match service(&ctx)?.cancel_any(self.id).await? {
            CancelOutcome::Cancelled => (true, "cancelled".to_owned()),
            CancelOutcome::TooLate { status } => (false, status.to_string()),
        };
        Ok(Record::new()
            .field("id", self.id.to_string())
            .field("cancelled", cancelled)
            .field("status", status)
            .into())
    }
}
