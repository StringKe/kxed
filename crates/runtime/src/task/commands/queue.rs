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
}

impl Command for QueuePause {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let service = service(ctx)?;
        let paused = match self.duration {
            Some(PauseFor(duration)) => service.pause_queue_for(&self.queue, duration).await,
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
}

impl Command for QueueResume {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let service = service(ctx)?;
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
}

impl Command for QueueUpdate {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let service = service(ctx)?;
        let concurrency = if self.reset_concurrency {
            None
        } else {
            self.concurrency
        };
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task::{TaskSettings, DEFAULT_TASK_QUEUE};
    use kxed_core::command::{CommandExit, USAGE_CODE};
    use kxed_core::StatusCode;

    #[test]
    fn pause_durations_read_the_usual_spellings() {
        let parse = |text: &str| text.parse::<PauseFor>();
        assert_eq!(parse("90s"), Ok(PauseFor(Duration::from_secs(90))));
        assert_eq!(parse("10m"), Ok(PauseFor(Duration::from_secs(600))));
        assert_eq!(parse("2h30m"), Ok(PauseFor(Duration::from_secs(9000))));
        for invalid in ["", "soon", "-5m"] {
            let error = parse(invalid).unwrap_err();
            assert!(error.contains("not a duration"), "{invalid}: {error}");
        }
    }

    #[test]
    fn a_wrong_queue_name_or_value_is_a_usage_error_and_storage_errors_keep_their_mapping() {
        let unknown = refused(QueueControlError::UnknownQueue {
            name: "reprots".to_owned(),
            known: "default, reports".to_owned(),
        });
        assert_eq!(unknown.code(), Some(USAGE_CODE));
        assert_eq!(unknown.command_exit(), Some(CommandExit::Usage));
        let message = unknown.to_string();
        assert!(message.contains("reprots"), "{message}");
        assert!(message.contains("default, reports"), "{message}");
        for invalid in [
            QueueControlError::InvalidDuration,
            QueueControlError::InvalidConcurrency { limit: 8 },
        ] {
            assert_eq!(refused(invalid).code(), Some(USAGE_CODE));
        }
        let timeout = refused(QueueControlError::Timeout);
        assert_eq!(
            timeout,
            AppErr::from(crate::task::TaskControlError::Timeout)
        );
        let invalid = AppErr::from(QueueControlError::InvalidDuration);
        assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
        assert_eq!(invalid.code(), Some("task_invalid_queue_control"));
    }

    /// 覆盖值写进控制行后回显当前并发，`--reset-concurrency` 回到配置值；越界取值与写错的队列名是用法错误。
    #[tokio::test]
    async fn the_update_command_overrides_and_resets_the_concurrency() {
        let service = TaskService::new(TaskSettings::default()).unwrap();
        let concurrency = |output: Output| output.to_json()["concurrency"].clone();
        let narrowed = adjusted(&service, DEFAULT_TASK_QUEUE, Some(1))
            .await
            .unwrap();
        assert_eq!(concurrency(narrowed), serde_json::json!(1));
        let reset = adjusted(&service, DEFAULT_TASK_QUEUE, None).await.unwrap();
        assert_eq!(concurrency(reset), serde_json::Value::Null);
        let limit = service.settings().concurrency;
        for invalid in [0, limit + 1] {
            let error = adjusted(&service, DEFAULT_TASK_QUEUE, Some(invalid))
                .await
                .unwrap_err();
            assert_eq!(error.command_exit(), Some(CommandExit::Usage), "{invalid}");
        }
        let unknown = adjusted(&service, "reprots", Some(1)).await.unwrap_err();
        assert_eq!(unknown.code(), Some(USAGE_CODE));
        service.shutdown().await.unwrap();
    }

    /// 暂停与并发覆盖在表里各占一列；未配置的 default 没有并发上限，写成空值。
    #[tokio::test]
    async fn the_list_shows_pause_state_and_concurrency_per_queue() {
        let service = TaskService::new(TaskSettings::default()).unwrap();
        service.pause_queue(DEFAULT_TASK_QUEUE).await.unwrap();
        let table = listed(service.queue_states().await.unwrap());
        let default = &table.rows()[0];
        assert_eq!(default[0].text(), DEFAULT_TASK_QUEUE);
        assert_eq!(default[1].text(), "true");
        assert_eq!(default[2].text(), "-");
        assert_eq!(default[3].text(), "-");
        service.resume_queue(DEFAULT_TASK_QUEUE).await.unwrap();
        let table = listed(service.queue_states().await.unwrap());
        assert_eq!(table.rows()[0][1].text(), "false");
        service.shutdown().await.unwrap();
        assert_eq!(listed(Vec::new()).empty_message(), "No Task queues.");
    }
}
