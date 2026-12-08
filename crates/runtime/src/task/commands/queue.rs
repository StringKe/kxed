//! 队列运行期控制命令：暂停、恢复、调整并发与列出。写入的是共享控制行，对共用 Task 存储的全部进程生效。

use super::command_service as service;
use crate::task::service::{QueueControlError, QueueState};
use crate::task::{TaskPlugin, TaskService};
use kxed_core::command::{Cell, Command, Output, Record, Table};
use kxed_core::{AppCtx, AppErr};
use std::str::FromStr;
use std::time::Duration;

kxed_core::command_group!("task queue", "Pause, resume, update and list Task queues");

/// `--for` 的取值，`90s`、`10m`、`2h30m` 这类写法。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PauseFor(Duration);

impl FromStr for PauseFor {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let invalid = || format!("`{text}` is not a duration; write one like 90s, 10m or 2h30m");
        let parsed: jiff::SignedDuration = text.parse().map_err(|_| invalid())?;
        Duration::try_from(parsed).map(Self).map_err(|_| invalid())
    }
}

#[derive(Command)]
#[command(
    name = "task queue pause",
    owners = [TaskPlugin],
    about = "Pause a Task queue in every process that shares the Task storage",
    long_about = "Processes stop claiming and starting the queue's Tasks within one storage poll interval; Tasks that are already running finish. Without --for the queue stays paused until `task queue resume`."
)]
struct QueuePause {
    #[arg(help = "Queue name")]
    queue: String,
    #[arg(
        long = "for",
        value_name = "DURATION",
        help = "Resume automatically after this long, for example 90s, 10m or 36h"
    )]
    duration: Option<PauseFor>,
    #[arg(help = "Preview target queue pause state without writing control rows")]
    dry_run: bool,
}

impl Command for QueuePause {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let service = service(ctx)?;
        let duration = self.duration.map(|PauseFor(duration)| duration);
        if self.dry_run {
            return preview_pause(&service, &self.queue, duration).await;
        }
        let paused = match duration {
            Some(duration) => service.pause_queue_for(&self.queue, duration).await,
            None => service.pause_queue(&self.queue).await,
        };
        paused.map_err(refused)?;
        shown(&service, &self.queue).await
    }
}

#[derive(Command)]
#[command(
    name = "task queue resume",
    owners = [TaskPlugin],
    about = "Resume a paused Task queue; a queue that is not paused stays as it is"
)]
struct QueueResume {
    #[arg(help = "Queue name")]
    queue: String,
    #[arg(help = "Preview target queue resume state without writing control rows")]
    dry_run: bool,
}

impl Command for QueueResume {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let service = service(ctx)?;
        if self.dry_run {
            return preview_resume(&service, &self.queue).await;
        }
        service.resume_queue(&self.queue).await.map_err(refused)?;
        shown(&service, &self.queue).await
    }
}

#[derive(Command)]
#[command(
    name = "task queue update",
    owners = [TaskPlugin],
    about = "Override a Task queue's concurrency in every process that shares the Task storage, or drop the override with --reset-concurrency",
    long_about = "--concurrency is a per-process limit in 1..=tasks.concurrency and reaches every process within one storage poll interval. --reset-concurrency returns the queue to the concurrency from tasks.queues or the declaration."
)]
struct QueueUpdate {
    #[arg(help = "Queue name")]
    queue: String,
    #[arg(
        long,
        value_name = "N",
        required_unless = "reset_concurrency",
        help = "Concurrency per process, 1 up to tasks.concurrency"
    )]
    concurrency: Option<usize>,
    #[arg(
        conflicts_with = "concurrency",
        help = "Drop the concurrency override and use the configured concurrency again"
    )]
    reset_concurrency: bool,
    #[arg(help = "Preview target queue concurrency without writing control rows")]
    dry_run: bool,
}

impl Command for QueueUpdate {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let service = service(ctx)?;
        let concurrency = if self.reset_concurrency {
            None
        } else {
            self.concurrency
        };
        if self.dry_run {
            return preview_update(&service, &self.queue, concurrency).await;
        }
        adjusted(&service, &self.queue, concurrency).await
    }
}

async fn adjusted(
    service: &TaskService,
    name: &str,
    concurrency: Option<usize>,
) -> Result<Output, AppErr> {
    service
        .set_queue_concurrency(name, concurrency)
        .await
        .map_err(refused)?;
    shown(service, name).await
}

#[derive(Command)]
#[command(
    name = "task queue list",
    owners = [TaskPlugin],
    about = "List Task queues with their pause state and concurrency",
    long_about = "paused, paused_until and concurrency come from the shared control rows and are the same in every process; configured, consume and running describe the process that runs this command."
)]
struct QueueList;

impl Command for QueueList {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let states = service(ctx)?.queue_states().await.map_err(refused)?;
        Ok(listed(states).into())
    }
}

/// 写错的队列名与取值按用法错误拒绝（退出 64），并带上已知的队列名；其余沿用控制面的错误映射。
fn refused(error: QueueControlError) -> AppErr {
    match &error {
        QueueControlError::UnknownQueue { .. }
        | QueueControlError::InvalidConcurrency { .. }
        | QueueControlError::InvalidDuration => kxed_core::command::usage_error(error.to_string()),
        _ => error.into(),
    }
}

async fn shown(service: &TaskService, name: &str) -> Result<Output, AppErr> {
    let states = service.queue_states().await.map_err(refused)?;
    let state = states.into_iter().find(|state| state.name == name);
    let Some(state) = state else {
        return Ok(Record::new().field("name", name.to_owned()).into());
    };
    Ok(Record::new()
        .field("name", state.name)
        .field("paused", state.paused)
        .field("paused_until", Cell::from(state.paused_until))
        .field("concurrency", Cell::opt(state.concurrency))
        .into())
}

fn listed(states: Vec<QueueState>) -> Table {
    let mut table = Table::new([
        "name",
        "paused",
        "paused_until",
        "concurrency",
        "configured",
        "consume",
        "running",
    ])
    .empty("No Task queues.");
    for state in states {
        table.push((
            state.name,
            state.paused,
            Cell::from(state.paused_until),
            Cell::opt(state.concurrency),
            Cell::opt(state.configured),
            state.consume,
            state.running,
        ));
    }
    table
}

async fn find_queue_state(service: &TaskService, name: &str) -> Result<Option<QueueState>, AppErr> {
    let states = service.queue_states().await.map_err(refused)?;
    Ok(states.into_iter().find(|state| state.name == name))
}

async fn preview_pause(
    service: &TaskService,
    name: &str,
    duration: Option<Duration>,
) -> Result<Output, AppErr> {
    service.known_queue(name).map_err(refused)?;
    crate::task::storage::expiry_ms(duration)
        .map_err(|_| refused(QueueControlError::InvalidDuration))?;
    let state = find_queue_state(service, name).await?;
    Ok(Record::new()
        .field("dry_run", true)
        .field("name", name.to_owned())
        .field("would_pause", true)
        .field("currently_paused", state.as_ref().is_some_and(|s| s.paused))
        .field("duration_secs", Cell::opt(duration.map(|d| d.as_secs())))
        .field("concurrency", Cell::opt(state.and_then(|s| s.concurrency)))
        .note("dry-run: queue control state was not modified")
        .into())
}

async fn preview_resume(service: &TaskService, name: &str) -> Result<Output, AppErr> {
    service.known_queue(name).map_err(refused)?;
    let state = find_queue_state(service, name).await?;
    let currently_paused = state.as_ref().is_some_and(|s| s.paused);
    Ok(Record::new()
        .field("dry_run", true)
        .field("name", name.to_owned())
        .field("would_resume", currently_paused)
        .field("currently_paused", currently_paused)
        .field("concurrency", Cell::opt(state.and_then(|s| s.concurrency)))
        .note("dry-run: queue control state was not modified")
        .into())
}

async fn preview_update(
    service: &TaskService,
    name: &str,
    concurrency: Option<usize>,
) -> Result<Output, AppErr> {
    service.known_queue(name).map_err(refused)?;
    if let Some(value) = concurrency {
        let limit = service.settings().concurrency;
        if !(1..=limit).contains(&value) {
            return Err(refused(QueueControlError::InvalidConcurrency { limit }));
        }
    }
    let state = find_queue_state(service, name).await?;
    Ok(Record::new()
        .field("dry_run", true)
        .field("name", name.to_owned())
        .field(
            "current_concurrency",
            Cell::opt(state.as_ref().and_then(|s| s.concurrency)),
        )
        .field("would_set_concurrency", Cell::opt(concurrency))
        .field(
            "configured_concurrency",
            Cell::opt(state.and_then(|s| s.configured)),
        )
        .note("dry-run: queue control state was not modified")
        .into())
}

#[cfg(test)]
#[path = "queue_tests.rs"]
mod queue_tests;
