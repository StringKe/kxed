# Admin commands

This page writes a one-off admin command, `replay-dead-letters`: it shares configuration and Task storage with the service process, replays every dead letter and exits.

## Write the code

Create `Cargo.toml`:

```toml
[package]
name = "guide-commands"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

Create `src/commands.rs`:

```rust
use kxed::prelude::*;
use kxed::task::{DeadLetterCursor, DeadLetterQuery, TaskId, TaskService};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// A declined charge goes straight to the dead letters and waits for an operator to replay it.
#[derive(Deserialize, Serialize)]
pub(crate) struct ChargeCard {
    order: u64,
}

#[task(dead_letter)]
impl NormalTask for ChargeCard {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> {
        Err(AppErr::conflict(format!("order {} was declined", self.order)))
    }
}

pub(crate) async fn charge(ctx: AppCtx, Path(order): Path<u64>) -> Result<String, AppErr> {
    let handle = ctx.submit(ChargeCard { order }).await?;
    Ok(format!("{}\n", handle.id()))
}

/// Replays every dead letter page by page; `before` fixes the round at its start, so a replayed Task that fails again is not counted in it.
pub(crate) async fn replay_dead_letters(ctx: AppCtx) -> Result<Vec<TaskId>, AppErr> {
    let service = ctx.require_state::<TaskService>()?;
    let mut query = DeadLetterQuery {
        before: Some(SystemTime::now()),
        ..DeadLetterQuery::default()
    };
    let mut replayed = Vec::new();
    loop {
        let page = service.requeue_dead_letters(query.clone()).await?;
        replayed.extend(page.requeued.into_iter().map(|(_, task)| task));
        match page.next {
            Some(next) => query.after = Some(next),
            None => return Ok(replayed),
        }
    }
}

/// Where a replay round stands: the first request carries no parameters, later ones carry the previous response's `next` as is.
#[derive(Deserialize, Serialize)]
pub(crate) struct ReplayFrom {
    before_ms: Option<u64>,
    after_ms: Option<i64>,
    after_id: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct Replayed {
    replayed: usize,
    failed: usize,
    next: Option<ReplayFrom>,
}

/// The operations route replays one page per request, well inside `server.http.handler_timeout`; a `null` `next` ends the round.
pub(crate) async fn replay(
    ctx: AppCtx,
    Query(from): Query<ReplayFrom>,
) -> Result<Json<Replayed>, AppErr> {
    let service = ctx.require_state::<TaskService>()?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let before_ms = from.before_ms.unwrap_or(u64::try_from(now.as_millis()).unwrap_or(u64::MAX));
    let after = match (from.after_ms, from.after_id) {
        (Some(dead_unix_millis), Some(id)) => Some(DeadLetterCursor {
            dead_unix_millis,
            id: id.parse::<TaskId>()?,
        }),
        (None, None) => None,
        _ => return Err(AppErr::bad_request("after_ms and after_id go together")),
    };
    let query = DeadLetterQuery {
        before: Some(UNIX_EPOCH + Duration::from_millis(before_ms)),
        after,
        ..DeadLetterQuery::default()
    };
    let page = service.requeue_dead_letters(query).await?;
    let next = page.next.map(|cursor| ReplayFrom {
        before_ms: Some(before_ms),
        after_ms: Some(cursor.dead_unix_millis),
        after_id: Some(cursor.id.to_string()),
    });
    Ok(Json(Replayed {
        replayed: page.requeued.len(),
        failed: page.failed.len(),
        next,
    }))
}
```

`src/main.rs`:

```rust
mod commands;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    let app = App::new()
        .version(env!("CARGO_PKG_VERSION"))
        .routes(|router| {
            router
                .route("/charges/{order}", post(commands::charge))
                .route("/dead-letters/replay", post(commands::replay));
        });
    match std::env::args().nth(1).as_deref() {
        Some("replay-dead-letters") => {
            let replayed = app
                .run_command(|ctx| async move { Ok(commands::replay_dead_letters(ctx).await?) })
                .await?;
            println!("replayed {} dead letters", replayed.len());
            Ok(())
        }
        _ => app.run().await,
    }
}
```

Commands such as migrations, seeds, dead letter replay and manual Task submission share the configuration and the Task storage of the service processes, but do not claim Tasks, scan Crons, host Residents or join the cluster. `main` branches on the command line: the command branch calls `app.run_command(command)`, and otherwise `run()` as usual.

## Verification

A freshly started service process has no dead letters, so the operations route replays 0:

```bash exec
curl --fail -X POST http://127.0.0.1:8080/dead-letters/replay
```

Expected output:

```text output
{"replayed":0,"failed":0,"next":null}
```

The command branch runs in another terminal. Once the service process has run a charge submitted with `POST /charges/{order}` and put it into the dead letters, `cargo run -- replay-dead-letters` replays it as a new Task, prints `replayed 1 dead letters` and exits.

## How the command process behaves

`run_command` takes the App's own configuration and turns off Task execution, Cron scanning, Resident hosting and public connections; it does not join the cluster and listens only on random loopback ports. `App::cron` declarations are not scheduled in the command process.

`command` receives an `AppCtx` and takes `TaskService` and other runtime state from it; when it returns the entry point shuts down, and a failed command shuts down first and then returns the command's error. The command body returns `Result<_, AppErr>`: the operations route uses `?` directly, so unavailable storage is still a 503 with `Retry-After`, and the closure in the command branch turns it into `kxed::Result` with `Ok(..?)`. Tasks submitted by the command land in the shared storage and are executed by the service processes.

An application's `#[derive(ConfigSection)]` section claims its namespace once compiled into the binary, so the command branch reads nothing extra. Plugins registered by the application start as usual; whether plugins with background work (for example the Search sync relay) are registered in the command branch is up to the application.

With `KXED_CONFIG_CHECK=1` the command branch prints the check report for the overridden configuration and exits without running the command; the verdict is in [the config check](../../CONFIGURATION.md#配置预检). The full table of keys the entry point overrides is in [SPEC's capability boundaries](../../SPEC.md#11-能力边界).

## What each capability does in the command process

The command process takes no public connections and does not join the cluster, so capabilities that write shared storage work, while capabilities that depend on online connections or the cluster view only see the command process itself:

| Call | Outcome |
|---|---|
| `ctx.submit(task)`, dead-letter and Cron management on `TaskService` | Works: written to the shared storage at `tasks.storage.url` and run by the service processes |
| `ctx.emit(event)` | Each durable subscriber gets a persistent Task run by the service processes; default and `every_process` subscribers run only inside the command process and never reach the service processes |
| `ctx.push(uid, event)` | Returns `Ok(false)`: the command process has no connections |
| `ctx.broadcast(topic, event)` | Has no recipients and returns `Ok`; nobody receives it |
| `is_online`, `online_count`, `topic_members` | Empty view: `false`, 0 and an empty list |

To notify online users from a command, submit a Task and `push` or `broadcast` in its `run`; a service process runs it.

## Reference

- [Admin commands of the plugin-stack example](../../../examples/plugin-stack/README.md#管理命令): the routes and plugins shared by the service process and the command, with tests
- [task-queues example](../../../examples/task-queues/README.md#运行): `src/command.rs` replays the dead letters of one Task kind only
- [Dead letters, priorities and queues](04-tasks.md#dead-letters-priorities-and-queues)
