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

/// A declined charge goes straight to the dead letters and waits for an operator to replay it.
#[task(dead_letter)]
pub(crate) struct ChargeCard {
    order: u64,
}

impl NormalTask for ChargeCard {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> {
        Err(AppErr::conflict(format!("order {} was declined", self.order)))
    }
}

pub(crate) async fn charge(ctx: AppCtx, Path(order): Path<u64>) -> Result<String, AppErr> {
    let handle = ctx.submit(ChargeCard { order }, TaskOptions::default()).await?;
    Ok(format!("{}\n", handle.id()))
}

/// List everything before replaying: a replayed Task that fails again re-enters the dead letters later, and replaying while listing would count it in this round.
pub(crate) async fn replay_dead_letters(ctx: AppCtx) -> kxed::Result<Vec<kxed::TaskId>> {
    let service = ctx.require_state::<kxed::TaskService>()?;
    let mut dead = Vec::new();
    let mut after = None;
    loop {
        let query = kxed::DeadLetterQuery {
            identity: None,
            after,
            limit: 256,
        };
        let page = service.dead_letters(query).await?;
        dead.extend(page.letters.iter().map(|letter| letter.id));
        match page.next {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    let mut replayed = Vec::with_capacity(dead.len());
    for id in dead {
        replayed.push(service.requeue_dead(id).await?);
    }
    Ok(replayed)
}

/// The same command body mounted as an operations route in the service process.
pub(crate) async fn replay(ctx: AppCtx) -> Result<String, AppErr> {
    let replayed = replay_dead_letters(ctx)
        .await
        .map_err(|error| AppErr::from(error.to_string()))?;
    Ok(format!("{}\n", replayed.len()))
}
```

`src/main.rs`:

```rust
mod commands;

use kxed::prelude::*;

#[kxed::tokio::main]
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
                .run_command(ConfigLoader::new(), commands::replay_dead_letters)
                .await?;
            println!("replayed {} dead letters", replayed.len());
            Ok(())
        }
        _ => app.run().await,
    }
}
```

Commands such as migrations, seeds, dead letter replay and manual Task submission share the configuration and the Task storage of the service processes, but must not claim Tasks, scan Crons, host Residents or join the cluster the way a service process does. Branch on the command line in main, call `App::run_command(loader, command)` in the command branch, and `run()` as usual otherwise.

## Verification

A freshly started service process has no dead letters, so the operations route calls the same command body and replays 0:

```bash exec
curl --fail -X POST http://127.0.0.1:8080/dead-letters/replay
```

Expected output:

```text output
0
```

The command branch runs in another terminal. Once the service process has claimed a charge submitted with `POST /charges/{order}` and put it into the dead letters, `cargo run -- replay-dead-letters` replays it as a new Task, prints `replayed 1 dead letters` and exits.

## Configuration the command process overrides

`run_command` overrides these keys on top of `loader` before starting: `tasks.execution.enabled`, `tasks.scheduling.enabled`, `residents.hosting.enabled` and `server.public.enabled` become `false`; `fabric.seeds` is emptied and `fabric.placement.expected_nodes` and `quorum` become 1; Fabric and HTTP bind `127.0.0.1:0`; no management listener is opened and `server.addr_file` is not written.

`App::cron` declarations are not scheduled in the command process, and `App::http_bind`, `ws_bind` and `management_bind` are ignored. `command` receives an `AppCtx` and takes `TaskService` and other runtime state from it; when it returns the entry point shuts down, and a failed command shuts down first and then returns the command's error. Tasks submitted and Crons scheduled by the command land in the shared storage and are executed by the service processes.

## Configuration and plugins

`run_command` loads its own configuration, so the `App` of the command branch does not call `runtime_config`. An application section that the service process reads in main is not read by the command branch, so register it with `kxed::config_section!(AppConfig)`; otherwise startup under `config.strict` reports an unclaimed namespace.

With `KXED_CONFIG_CHECK=1` it prints the check report for the overridden configuration and exits without running the command; the verdict is in [the config check](../../CONFIGURATION.md#配置预检). Plugins registered by the application start as usual; whether plugins with background work (for example the Search sync relay) are registered in the command branch is up to the application.

## Reference

- [Admin commands of the plugin-stack example](../../../examples/plugin-stack/README.md#管理命令): `compose()` returns the routes and plugins shared by the service process and the command, with tests
- [task-queues example](../../../examples/task-queues/README.md#运行): `src/command.rs` filters dead letters by identity before replaying them
- [Dead letters, priorities and queues](04-tasks.md#dead-letters-priorities-and-queues)
