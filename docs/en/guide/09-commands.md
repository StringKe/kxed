# Operations commands

This page looks at dead letters with the built-in `task dead list`, then writes a command of its own, `orders charge <order>`.

With no arguments or with `serve` the application binary starts the service, and with a subcommand it runs that one command and exits. Run with the same environment variables and in the same working directory as the service processes, a command reads the same configuration and Task storage, so `./app task dead list` shows the dead letters the service processes left behind; for systemd, containers and Kubernetes see [running operations commands](../../../deploy/README.md#执行运维命令).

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

Create `src/orders.rs`:

```rust
use kxed::command::Record;
use kxed::prelude::*;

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

/// Submits a charge for one order; a service process runs it.
#[derive(Command)]
#[command(name = "orders charge")]
pub(crate) struct ChargeOrder {
    /// The order number
    order: u64,
}

impl Command for ChargeOrder {
    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        ctx.submit(ChargeCard { order: self.order }).await?;
        Ok(Record::new().field("order", self.order).into())
    }
}
```

`src/main.rs`:

```rust
mod orders;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .version(env!("CARGO_PKG_VERSION"))
        .routes(|router| {
            router.route("/charges/{order}", post(orders::charge));
        })
        .run()
        .await
}
```

`main` has no command-line branch: `#[kxed::main]` records the command line and `run()` decides between starting the service and running a command. `#[derive(Command)]` registers through inventory, so compiling it into the binary is enough for it to appear in `./app --help`.

## Verification

Start the service process first; it runs the charge submitted below:

```bash run
cargo run
```

Open another terminal and run the commands in the same project directory. A freshly started service process has no dead letters:

```bash exec
cargo run -- task dead list
```

Expected output:

```text output
No dead letters.
```

The command of our own submits a charge from another process, and a service process runs it:

```bash exec
cargo run -- orders charge 7
```

Expected output:

```text output
order  7
```

Once the service process has put that charge into the dead letters, `cargo run -- task dead list` lists it and `cargo run -- task dead retry --all --name ChargeCard` replays it as a new Task.

## Built-in commands

| Command | Purpose |
|---|---|
| `serve` | Starts the service, the same as running without a subcommand |
| `about` | Versions, compiled features, registered plugins, the Task storage backend (`not opened` when the storage will not be opened) and the listen addresses |
| `routes [--path <prefix>]` | HTTP and WebSocket routes of the application, plugins that have an instance and kxed, and the listener each one is on; routes inside `Router::group` are listed one by one, a row of kind `mount` is an axum Router or a static directory whose routes are not expanded, and a mount with path `*` comes from `map_axum`, `merge_axum`, `fallback` or `App::axum_router`; `--path` also keeps the mount rows that may contain the path. Unexpanded mounts are listed in the note after the table and in `unexpanded_mounts` under `--json`; plugins built by `App::plugins_with` have no instance, and their names are listed in the note and in `unlisted_plugins` |
| `config check` | Checks the configuration `serve` would use; exits 0 on pass and 78 on failure, see [the config check](../../CONFIGURATION.md#配置预检) |
| `config show [<namespace>] [--all]` | Effective configuration values; the argument is a namespace or a key prefix, and secrets show as `<redacted>` |
| `event list` | Declared events, their subscribers and each subscription's delivery |
| `resident list` | Declared Residents, the messages each one handles and its limits |
| `task list [--name <task>]` | Backlog in the shared storage per declaration; names stored but not declared in the binary are marked `undeclared` |
| `task show <id>`, `task cancel <id>` | Look up and cancel a Task by id |
| `task dead list [--name <task>] [--limit <n>] [--after <cursor>] [--all]` | Lists dead letters, 1 to 256 per page; `--all` reads at most 10000 rows at a time, the result carries `next` when more remain, and `--all --after <next>` continues |
| `task dead retry <id>…`, `task dead retry --all [--name <task>] [--after <cursor>]` | Replays dead letters, by ids or with `--all`; prints `old_id`, `new_id` and `error`, and `--json` is `{items, next}`; `--all` handles at most 10000 rows at a time, the result carries `next` when more remain, and `--all --after <next>` continues; when one row cannot be replayed the replayed rows are still listed and the command exits 1; when a storage error interrupts it, the replayed rows are printed first, then the error, and the command exits by that error (69 for unavailable storage) |
| `task dead purge <id>…`, `task dead purge --all [--name <task>]` | Purges dead letters, by ids or with `--all`; destructive; `--all` purges page by page to the end and prints `purged`; when a storage error interrupts it, the purged count is printed first, then the error, and the command exits by that error |
| `cron list [--task <name>]`, `cron run <name>` | List schedules and their next due time; `cron run` submits once right away without moving the cursor |
| `stat` | Task storage statistics: backlog, dead letters and Cron are read separately, so when one section fails the others are still printed and the command exits 1; the cause is a `note:` line on stderr, or the `errors` array under `--json`. On Redis storage the backlog and dead letter census reads record by record, takes longer as records grow and is bounded by `tasks.storage.startup_timeout` (10s by default) |
| `stat --remote [<host:port>]…` | Reads `/stat` on the management port of running processes; repeatable, and without a value it finds the service process on this machine. One row per node, and `--json` is `{nodes, total}` |
| `stat --remote <host:port> --cluster` | That one node gathers the snapshot of every member through the cluster; `--cluster` needs `--remote`, and `--remote` must resolve to a single address |
| `help [<command>]` | Help |

Plugins that are compiled in bring their own commands, each shown only when its plugin is registered; running a command whose plugin is not registered reports which plugin it belongs to. `./app help <command>` lists the arguments and options:

| Command | Plugin | Purpose |
|---|---|---|
| `migrate status`, `migrate up`, `migrate down` | `SeaOrmPlugin`, behind the `seaorm-migration` feature | List the migrations and their status, apply the pending ones, roll back the most recently applied ones; `migrate down` is destructive |
| `search status` | `SearchPlugin` | Sync backlog, dead letters and latest import of each index |
| `search dead list`, `search dead retry` | `SearchPlugin` | List the changes of an index that automatic retries gave up on, and put them back into the outbox to sync again |
| `search relay run` | `SearchPlugin` | Claims and processes one batch of outbox changes |
| `auth sessions`, `auth revoke`, `auth prune` | `AuthPlugin` | List the tokens and sessions of a subject that are still valid, revoke them, delete expired records; `auth revoke` is destructive |
| `session stat` | `SessionPlugin` | The session backend and how many unexpired sessions it holds |
| `fly tenant create`, `fly user create` | `FlyAccountPlugin` | Create a tenant, create an account (the password is prompted for without echo on a terminal, and is the first line of stdin without one) |
| `fly user show`, `fly user list` | `FlyAccountPlugin` | Show an account by username (the printed `user` is the subject of `auth sessions` and `auth revoke`), list accounts page by page in id order |
| `fly user password`, `fly user disable`, `fly user enable` | `FlyAccountPlugin` | Reset a password without the current one, disable an account, enable it again; the first two are destructive |
| `fly member add`, `fly member remove`, `fly member show` | `FlyAccountPlugin` | Add an account to a tenant, remove it, show its role; `fly member remove` is destructive |
| `fly totp import`, `fly totp reset` | `FlyAccountPlugin` | Import a TOTP secret an older system already bound (base32), clear a lost second factor; `fly totp reset` is destructive |

`docs-check` compares both tables with the command declarations in the code, entry by entry.

The global options apply to every command: `--json` prints the result as one JSON document, `--env <name>` switches the environment, `--color <auto|always|never>` controls colors, `-v` turns on info logs and `-vv` adds debug logs; logs and errors go to stderr, and stdout holds only the result. A mistyped filter (`task list --name`, `task dead list/retry/purge --name`, `cron list --task`, `config show`) exits 64 and lists the available names instead of printing an empty table.

## Write a command

- `#[command(name = "orders charge")]` is the command path. Each segment is lowercase kebab-case, and the first one cannot be `serve` or `help`. A plugin's command adds `plugin = P` and appears only when `P` is registered.
- Reserved names apply to options only: a long name cannot be `json`, `color`, `env`, `verbose`, `help` or `version`, a short name cannot be `-v`, `-h` or `-V`, and a destructive command also reserves `--force`; the field name of a positional argument is unrestricted.
- The first paragraph of the type's rustdoc is its description in `--help`, and a field's rustdoc describes the argument; `#[command(about = "..", long_about = "..")]` and `#[arg(help = "..")]` override the rustdoc. `kxed::command_group!("orders", "Order operations")` gives the `orders` group its one-line description.
- A field without `long` or `short` is positional, `bool` is a flag, `Option<T>` may be left out and `Vec<T>` repeats; `#[arg(long, short, default = 64)]` writes an option. Field types implement `FromStr`; a value that does not parse exits 64 and names the argument.
- `#[arg]` also takes `range = 1..=256` (number literals, or the half-open `range = 1..` for a lower bound only; the range shows in the help and a value outside it is rejected with 64 while parsing), `value_name = "N"` (the placeholder in the help), `required` (a `Vec<T>` needs at least one value), `conflicts_with = "field"` and `requires = "field"` (the name of another field), and `required_unless = "all"` (this argument is required when none of the listed ones is given, which expresses "an id or `--all`"; it goes on an `Option` or `Vec` field, and a missing argument exits 64 before the confirmation prompt).
- A `#[command(offline)]` command reads only the configuration and starts no plugin, so its body can use only `ctx.config` and `ctx.environment`; the default boot command starts every plugin as the next section describes. A `#[command(destructive)]` command asks once on a terminal (the prompt shows the environment and the full command line, and answering no exits 1) and needs `--force` elsewhere.
- `run` returns an `Output`: a `Table`, a `Record` (both, and `Cell`, come from `kxed::command`), `Output::value(&serializable)` or `Output::text`, rendered as JSON under `--json`. A table row is a tuple, `table.push((order.id, order.name, order.total))`, each cell converted through `Into<Cell>`; a value that only implements `Display` is written `Cell::display(value)`. Use a `Record` for a result of one or two values, so `--json` yields an object with keys; `Output::text` is only a JSON string under `--json`, and suits a command whose whole result is one value a shell captures as is (`token="$(./app token ..)"`). For a partial success return `output.failed()`: the result is printed as usual and the command exits 1.
- An `AppErr` decides the exit code, and `usage_error(..)` (in the prelude) exits 64. Use `?` directly in the command body: the cause of `AppErr::internal(..)`, a `String`, an `io::Error` and `ctx.config::<T>()?` is shown on the `error:` line, so there is no need to wrap it again for the operator to see it.

In tests, `App::call(["orders", "charge", "7"])` from the `testing` feature runs a command and returns the exit code, stdout and stderr.

## What each capability does in the command process

The closure of `App::plugins_with` runs in the service process and in every boot command, and does not run in offline commands; inside it only connect and construct, leave migrations to `SeaOrmPlugin::from_connection(db).migrate::<Migrator>(lock)`, and write initial data as a migration or an operations command, see [wiring in the Fly guide](../../FLY-GUIDE.md#接线).

A boot command takes the App's own configuration and turns off Task execution, Cron scanning, Resident hosting and public connections; it does not join the cluster, listens only on random loopback ports and does not schedule `App::cron` declarations. The command body receives an `AppCtx` and reads state such as `TaskService` from it; when it returns the process shuts down, and Ctrl-C during the command also shuts down and exits 130.

Plugins the application registers start as usual, and plugins with background work check `CommandProcess::active(&ctx.app_state())`: SeaORM does not migrate automatically and Search does not start its sync relay. Livecell builds no forwarder: the value of `livecell.forward.enabled` takes no part in the decision, so `true` in the service configuration does not affect commands.

Capabilities that write to shared storage take effect; outbound calls that depend on live connections or the cluster view are refused, and online queries only see the command process itself:

| Call | Result |
|---|---|
| `ctx.submit(task)`, dead letter and Cron management on `TaskService` | Takes effect: written to the shared storage at `tasks.storage.url` and run by the service processes |
| `ctx.emit(event)` | Each durable subscriber gets a persistent Task that the service processes run; default and `every_process` subscribers run only locally in the command process and never reach the service processes |
| `ctx.push(uid, event)` | Refused: `Rejected(Reject::Closed)`, 503 with code `closed`, and the command exits 69; the command process has no connections |
| `ctx.broadcast(topic, event)` | Refused: `Rejected(Reject::Closed)`, as above |
| `call` and `notify` on `ctx.resident::<R>(id)` | Refused: returns `ResidentCallError::Closed` at once (code `resident_closed`, 69) without waiting for retries; the command process hosts no Resident and is not in the cluster |
| A `#[dispatch]` function | Refused: `DispatchError::NoExecutor` (code `dispatch_no_executor`, 69); the body does not run on the command process's own state |
| `is_online`, `online_count`, `topic_members` | An empty view: `false`, 0 and an empty list |

When one of these four calls is refused, stderr carries one more note saying the command process refused it; to notify online users or change state in the service processes, submit a Task and do it in its `run`, which a service process runs.

Commands that read or write process-local storage are refused with 69, and read commands do not print an empty result either: when the command process has no Task storage shared with the service processes (the app declares no Task and no durable subscriber so the storage is not opened, TaskPlugin runs in its in-memory mode, or `tasks.storage.url` is an in-memory SQLite) the `task` and `cron` commands and the local `stat` are refused, and so are the `auth` and `session` commands on a process-local store.

When `database.url` is an in-memory SQLite the `migrate`, `search` and `fly` commands are refused with 69 as well (the `fly` check applies when `livecell-fly-seaorm` is on). An application command that reads or writes the database writes `DatabaseCapability::require_shared(&ctx)?` first to reach the same conclusion.

The default SQLite file is resolved against the working directory, so a command run from another directory creates a new empty database; stderr then carries a warning with the absolute path of the file, and [troubleshooting](troubleshooting.md) has the fix.

## Exit codes

0 success, 1 any other error the command returns, 64 usage error, 69 storage or a remote node unavailable, 70 command conflict or panic, 78 configuration error, 130 stopped by a signal. The full definitions are in [SPEC section 2](../../SPEC.md#2-应用依赖和入口).

## Reference

- [Dead letter operations in the task-queues example](../../../examples/task-queues/README.md#死信运维): the full `task dead` and `cron list` flow, with tests
- [The plugin-stack example](../../../examples/plugin-stack/README.md): the application command `notes touch` under a plugin stack
- [Dead letters, priorities and queues](04-tasks.md#dead-letters-priorities-and-queues)
