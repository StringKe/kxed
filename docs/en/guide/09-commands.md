# Operations commands

This page looks at dead letters with the built-in `task dead list`, then writes a command of its own, `orders charge create <order>`.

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
#[command(name = "orders charge create")]
pub(crate) struct ChargeOrder {
    /// The order number
    order: u64,
}

impl Command for ChargeOrder {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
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

`main` has no command-line branch: `#[kxed::main]` records the command line and `run()` decides between starting the service and running a command. When `main` is written another way (for example `#[tokio::main]`), commands are not dispatched: `./app task list` does not start the service, says on stderr that `#[kxed::main]` is required and exits 64. `#[derive(Command)]` registers through inventory, so compiling it into the binary is enough for it to appear in `./app --help`.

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
cargo run -- orders charge create 7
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
| `routes [--path <prefix>]` | HTTP and WebSocket routes of the application, plugins that have an instance and kxed, and the listener each one is on; the name column is the route name given with `MethodRoute::name`, and each gRPC service mounted with `kxed::grpc::GrpcRoutes` is one row `/<package.Service>/*` of kind `grpc`; routes inside `Router::group` are listed one by one, a row of kind `mount` is an axum Router or a static directory whose routes are not expanded, and a mount with path `*` comes from `map_axum`, `merge_axum`, `fallback` or `App::axum_router`; `--path` also keeps the mount rows that may contain the path. Unexpanded mounts are listed in the note after the table and in `unexpanded_mounts` under `--json`; plugins built by `App::plugins_with` have no instance, and their names are listed in the note and in `unlisted_plugins` |
| `config check` | Checks the configuration `serve` would use; exits 0 on pass and 78 on failure, see [the config check](../../CONFIGURATION.md#配置预检) |
| `doctor` | Dependency self-check: starts every plugin in a boot-tier command process, then runs each `App::health_check` once (each run bounded by `health_checks.timeout`), one PASS or FAIL row per plugin and check; the reason of a FAIL row has connection-string credentials and the secret values of the configuration removed. Exits 0 when every row passes and 69 otherwise. When a plugin cannot reach its dependency, startup stops at it: its row is FAIL, and the plugins and checks that did not get their turn are UNKNOWN with the place startup stopped; a configuration error is not a row and still exits as a configuration error, see [the config check](../../CONFIGURATION.md#配置预检). `--json` is `{status, checks}`, each item of `checks` having `name`, `kind` (`plugin` or `health_check`), `status` and `reason` |
| `config show [<namespace>] [--all]` | Effective configuration values; the argument is a namespace or a key prefix, and secrets and keys written by the encrypted configuration file show as `<redacted>` |
| `credentials show` | Decrypts the current environment's `config/credentials/<env>.toml.enc` with `KXED_CREDENTIALS_KEY` and writes the plaintext TOML to stdout byte for byte (no control-character cleaning), secrets included; exits with the configuration error when the file does not exist or cannot be decrypted, see [encrypted configuration files](../../CONFIGURATION.md#加密配置文件) |
| `credentials update [--rekey]` | Reads a whole TOML document from stdin, validates it and replaces the current environment's encrypted configuration file with it, without writing plaintext temporary files; refuses with a configuration error and leaves the file unchanged when the existing file does not decrypt with the current key, and `--rekey` replaces it when changing the key; refuses with a usage error when stdin is a terminal or empty, and with a configuration error when it is not TOML, leaving the file unchanged |
| `event list` | Declared events, their subscribers and each subscription's delivery |
| `resident list` | Declared Residents, the messages each one handles and its limits |
| `task list [--name <task>]` | Backlog in the shared storage per declaration; names stored but not declared in the binary are marked `undeclared` |
| `task list --name <task> --max <COUNT>` | Backlog threshold check: prints this one declaration's backlog as usual and exits 1 when `unfinished` is above COUNT, 0 otherwise, so a cron job or monitor can alert on the exit code |
| `task show <task>`, `task cancel <task>` | Look up and cancel a Task by its Task id; `task cancel` is destructive and needs `--force` outside a terminal |
| `task cancel --all [--name <task>] [--queue <queue>]` | Cancels the Tasks that have not started (`scheduled` and `queued`), instead of an id; `--name` takes a declaration name, an alias or a legacy name in storage, `--queue` takes the queue's declarations, and both together intersect; running Tasks and the children of Map and MapReduce are left alone; at most 10000 per run, the output has `cancelled` and `more`, and when `more` is `true` the same command cancels the next batch |
| `task list --foreign-format`, `task cancel --foreign-format` | List and cancel in bulk the unfinished records whose envelope format this binary cannot read; no process of this version runs them; `task cancel` is destructive and needs `--force` outside a terminal, see [SPEC section 7.7](../../SPEC.md#77-n1n1fabric-adapter-和-durability) |
| `task dead list [--name <task>] [--limit <n>] [--after <cursor>] [--all]` | Lists dead letters; `--all` reads at most 10000 rows at a time, the result carries `next` when more remain, and `--all --after <next>` continues |
| `task dead retry <id>…`, `task dead retry --all [--name <task>] [--after <cursor>]` | Replays dead letters, by ids or with `--all`; prints `old_id`, `new_id` and `error` with the number requeued as `retried`, and `--json` is `{items, next, retried}`; `--all` handles at most 10000 rows at a time, the result carries `next` when more remain, and `--all --after <next>` continues; when one row cannot be replayed the replayed rows are still listed and the command exits 1; when a storage error interrupts it, the replayed rows are printed first, then the error, and the command exits by that error (69 for unavailable storage) |
| `task dead purge <id>…`, `task dead purge --all [--name <task>]` | Purges dead letters, by ids or with `--all`; destructive; `--all` purges at most 10000 rows per run and prints `purged` and `more`, and when `more` is `true` running the same command again continues; when a storage error interrupts it, the purged count is printed first, then the error, and the command exits by that error |
| `task queue pause <queue> [--for <duration>]` | Pauses a queue; within one poll interval every process stops claiming and starting its Tasks, and running ones finish; `--for` takes `90s`, `10m` or `2h30m` and resumes automatically |
| `task queue resume <queue>` | Resumes a paused queue |
| `task queue update <queue> --concurrency <n>`, `task queue update <queue> --reset-concurrency` | Overrides a queue's concurrency in each process with `n` (1 up to `tasks.concurrency`), reaching every process sharing the Task storage within one poll interval; `--reset-concurrency` drops the override and returns to the concurrency from `tasks.queues` or the declaration; an out-of-range value exits 64 |
| `task queue list` | Lists queues with pause state, pause end and concurrency; `configured`, `consume` and `running` describe the process running the command |
| `down [--retry <secs>] [--secret \| --secret-stdin] [--message <text>]` | Puts the app into maintenance: within one `tasks.storage.poll_interval` (100ms by default; 1s when the state lives in the business database) every process sharing the Task storage (the same SQL business database `database.url` when no Task storage is open, the same working directory on this host when neither exists, which is refused under a multi-process configuration) answers business routes and WebSocket upgrades with 503 (code `maintenance`, `Retry-After` 60 by default); operations endpoints keep answering, `/readyz` stays 200, established WebSockets stay open, Tasks and Cron keep running; `--secret` generates a random bypass secret and prints the bypass path once, `--secret-stdin` reads your own secret instead (prompted without echo on a terminal, otherwise the first line of stdin, 32 to 128 characters of `A-Z a-z 0-9 - _`), and a browser that opens `/_kxed/maintenance/<secret>` gets a cookie that lets it through; destructive |
| `up` | Ends maintenance |
| `cron list [--task <name>] [--limit <n>] [--after <id>]`, `cron run <schedule>` | List schedules and their next due time page by page in schedule id order; a schedule whose `status` is `undeclared` belongs to a Task this binary no longer declares, and `--json` is `{items, next}`; `--task` takes a declaration name, an alias (schedules stored under the alias are listed too, with the primary name in the task column) or the stored name of a removed declaration. The argument of `cron run` is a schedule id, `<task>/<name>` or a schedule name; it submits once right away without moving the cursor, `<task>` may be a removed declaration's stored name, and a bare schedule name is looked up among declared schedules only |
| `stat` | Task storage statistics: backlog, dead letters and Cron are read separately, so when one section fails the others are still printed and the command exits 1; the cause is a `note:` line on stderr, or the `errors` array under `--json`. On Redis storage the backlog and dead letter census reads record by record, takes longer as records grow and is bounded by `tasks.storage.startup_timeout` (10s by default) |
| `stat --remote [<host:port>]…` | Reads `/stat` on the management port of running processes; repeatable, and without a value it finds the service process on this machine. One row per node, and `--json` is `{nodes, total}`; the summed columns and `total` keys are the snapshot section name plus the field name, such as `connections_in_flight` and `task_queue_depth`, and the node count is `node_count` |
| `stat --remote <host:port> --cluster` | That one node gathers the snapshot of every member through the cluster; `--cluster` needs `--remote`, and `--remote` must resolve to a single address |
| `help [<command>]` | Help |

The output of `down` and `up` carries `scope`: `shared` means the state went into the shared Task storage or business database and every process sharing it follows; `local` means it went into the host file named in the `file` field, and text mode also writes a `note:` line on stderr saying it only affects this host.

Apps without Task declarations or durable subscribers do not open the business database as Task storage. When `database.url` is an SQL business database, the maintenance state goes into its shared control table `kxed_task_control` and no Task tables are created. Without either, `down` writes a `kxed-maintenance` file in the working directory, deleting it equals `up`, and only processes on the same host with the same working directory read it.

When the configuration describes several processes (`fabric.seeds` is not empty, or `fabric.placement.expected_nodes` or `quorum` is above 1) and only the host file is available, `down` and `up` refuse with exit 69 without writing the file, and stderr gives the fix: set the same shared `database.url` (PostgreSQL, MySQL, TiDB) or `tasks.storage.url` (Redis and Valkey too) on every process. When `tasks.storage.url` is explicitly an in-memory SQLite, the maintenance state stays in one process and `down` and `up` refuse as well.

Plugins that are compiled in bring their own commands, each shown only when its plugin is registered; running a command whose plugin is not registered reports which plugin it belongs to. `./app help <command>` lists the arguments and options:

| Command | Plugin | Purpose |
|---|---|---|
| `migrate status`, `migrate up`, `migrate down`, `migrate reset`, `migrate refresh`, `migrate fresh` | `SeaOrmPlugin`, behind the `seaorm-migration` feature | List the migrations and their status, apply the pending ones, roll back the most recently applied ones, roll back all of them, roll back all and apply again, drop the application tables and apply again; the last four are destructive, `down`, `reset` and `refresh` roll back only migrations that implement `down`, `fresh` leaves the framework tables prefixed `kxed_` alone, and `refresh` and `fresh` run the seeders afterwards with `--seed` |
| `db seed` | `SeaOrmPlugin` | Run the seeders registered with `SeaOrmPlugin::seed` in registration order, or only one with `--class <NAME>`; destructive, and when a seeder fails everything written in that run is rolled back |
| `db rekey` | `SeaOrmPlugin` | After an `app.key` rotation, seal again under the current key the `Encrypted` values in column `<COLUMN>` of table `<ENTITY>` that only an old key opens; `--purpose` defaults to `<ENTITY>.<COLUMN>` and `--key` is the primary key column the pages walk, `id` by default; destructive, prints `rekeyed` and `unreadable`, rewrites nothing when run again, and the old key goes only after `unreadable 0` |
| `search status` | `SearchPlugin` | Sync backlog, dead letters and latest import of each index |
| `search dead list`, `search dead retry` | `SearchPlugin` | List the changes of an index that automatic retries gave up on page by page in id order (`--json` is `{items, next}`); `search dead retry <index> <id>...` or `search dead retry <index> --all [--after <id>]` puts them back into the outbox to sync again and prints `{index, retried, next}`; `--all` handles at most 10000 per run, and `--all --after <next>` continues when the result's `next` is not empty |
| `search relay run` | `SearchPlugin` | Claims and processes one batch of outbox changes |
| `search outbox list`, `search outbox purge` | `SearchPlugin` | Lists every index name found in the outbox and dead letter tables with `registered`, `pending`, `oldest_pending` and `dead_letters`; `search outbox purge <index>` deletes the outbox rows and dead letters of an index name this binary does not register (such as the old name after a rename) and prints `{index, outbox, dead_letters}`, refusing a registered index as a usage error; destructive, run it after every process of the old version has stopped, the steps are in [SYNC.md](../../../plugins/search/SYNC.md#改字段类型) |
| `notify status` | `NotifyPlugin` | Pending push rows per channel, the wait of the oldest one in seconds and the dead letter count |
| `notify dead list`, `notify dead retry`, `notify dead purge` | `NotifyPlugin` | List the pushes that automatic retries gave up on page by page in id order (`--channel`, `--limit`, `--after`); `notify dead retry <id>...` or `--all [--channel <name>] [--after <id>]` puts them back into the outbox for delivery under the same notification id and prints `{retried, next}`; `--all` handles at most 10000 per run, and `--all --after <next>` continues when the result carries `next`; `notify dead purge <id>...` or `--all [--channel <name>]` deletes dead letters (destructive) and prints `{purged, more}`, run it again while `more` is true; the relay deletes dead letters older than `notify.dead_letter_retention` by itself |
| `notify recipient update` | `NotifyPlugin` | `--guard <name>` rewrites the user rows written before connection uids carried a guard, in the inbox, the outbox and the dead letters, into `<guard>:<subject>` and prints `{updated, more}`; one run handles at most 10000 rows, run it again while `more` is true; rewritten rows no longer match, so running it once more after a rolling upgrade is enough, see [connection-uid-guard in UPGRADING](../../UPGRADING.md#connection-uid-guard) for when |
| `feature enable`, `feature disable` | `FeaturesPlugin` | `<FEATURE> [--scope <SCOPE>]` forces a declared feature on or off for one scope (for every scope without `--scope`) and prints `{feature, scope, active}`; serving processes pick it up within `features.refresh_interval`, the resolution order is in the [features README](../../../plugins/features/README.md#覆盖与命令) |
| `feature reset` | `FeaturesPlugin` | `<FEATURE> [--scope <SCOPE>]` removes the override of that scope (without `--scope` only the global override, scope overrides stay in force) so the rollout declared in code applies again, and prints `{feature, scope, removed}`; destructive |
| `auth session list`, `auth session revoke`, `auth session prune` | `AuthPlugin` | List the tokens and sessions of a subject that are still valid, revoke them, delete expired records; `auth session revoke` is destructive; `auth session prune` deletes at most 10000 records per run and prints `pruned` and `more`, and `more` set to `true` means the run stopped at the cap and more may remain, so running the same command again continues |
| `auth user show`, `auth user list` | `AuthPlugin::with_accounts()` | Show a `kxed_users` account by its normalized username (NFKC; case and surrounding whitespace do not matter) or by `--id <ID>`, list accounts page by page in id order; the printed `user` is the subject of `auth session list` and `auth session revoke` and the `--id` value of the other `auth user` commands and `auth totp reset`, which reaches old rows a username no longer finds |
| `auth user create` | `AuthPlugin::with_accounts()` | Create an account, which is how an application with registration closed creates its first one; a taken username is refused with 409 before the password prompt, and the password is entered twice without echo on a terminal, or is the first line of stdin without one |
| `auth user password`, `auth user disable`, `auth user enable`, `auth user delete` | `AuthPlugin::with_accounts()` | Reset a password without the current one (confirmed first on a terminal, entered as for `auth user create`, `--force` in a script), disable an account, enable it again, delete an account with its recovery codes (the username can be registered again; when your own tables still reference the account through a foreign key it refuses with 409 `account_referenced`, delete those rows first); name the account by username or `--id <ID>`; all but `enable` are destructive and end the tokens and sessions the account already holds |
| `auth totp reset` | `AuthPlugin::with_accounts()` | Clear a lost two-factor device: delete the TOTP secret and recovery codes and replace the security stamp, naming the account by username or `--id <ID>`; destructive |
| `auth totp rekey` | `AuthPlugin::with_accounts()` | After an `app.key` rotation, re-encrypt the TOTP secrets that only an old key opens under the current key; it can run again. Run it before removing the old key and remove the key once it reports `unreadable 0`; clear the accounts counted as `unreadable` with `auth totp reset` |
| `session stat` | `SessionPlugin` | The session backend and how many unexpired sessions it holds |
| `fly tenant create`, `fly user create` | `FlyAccountPlugin` | Create a tenant (prints `tenant`, `name` and `created`, whether this run created it), create an account (the password is prompted for without echo on a terminal, and is the first line of stdin without one; the prompt reads stdin and writes stderr, and needs no controlling terminal) |
| `fly user show`, `fly user list` | `FlyAccountPlugin` | Show an account by username or `--id` (a username is matched after NFKC, lowercasing and trimming; the printed `user` is the subject of `auth session list` and `auth session revoke`), list accounts page by page in id order (`--prefix <text>` keeps the usernames that start with it), passing `next` to `--after` when the result carries it |
| `fly user password`, `fly user disable`, `fly user enable`, `fly user delete` | `FlyAccountPlugin` | Reset a password without the current one, disable an account, enable it again, delete an account with its memberships and two-factor secret (the username can be used again; rows of your own tables that reference the account id stay, and when they reference it through a foreign key nothing is deleted and the command reports `account_referenced`, so delete those rows first); name the account by username or by `--id <ID>` from `fly user list`; all but `enable` are destructive |
| `fly member add`, `fly member update`, `fly member remove`, `fly member show` | `FlyAccountPlugin` | Add an account to an existing tenant, change a member's role, remove it, show its role; the tenant comes first and the account after it, and `add` and `update` take the role as `--role <ROLE>`, only a role of `R` once the application registers `with_roles::<R>()` (the operators tenant also takes the operator roles), and report whether this run wrote it as `added` and `updated`; `update` and `remove` keep the tenant's last manager, taking the manager roles from the `TenantRoles` the application registers with `with_roles::<R>()`; `--manager-role <ROLE>` overrides them, and `--allow-no-manager` leaves the tenant without one on purpose; name the account by username or `--id <ID>`; `fly member remove` is destructive |
| `fly member list` | `FlyAccountPlugin` | List the members of a tenant with their roles page by page in account id order, passing `next` to `--after` when the result carries it; a tenant that does not exist is an error (code `fly_tenant_not_found`), not an empty table |
| `fly totp import`, `fly totp reset` | `FlyAccountPlugin` | Import a TOTP secret an older system already bound (base32), clear a lost two-factor device; name the account by username or `--id <ID>`; both are destructive |
| `fly totp rekey` | `FlyAccountPlugin` | After a TOTP key rotation, re-encrypt stored secrets that only an old key opens under the current key; once it reports `unreadable 0` the old key can be removed |

`docs-check` compares both tables with the command declarations in the code, entry by entry.

The global options apply to every command: `--json` prints the result as one JSON document, `--env <name>` switches the environment, `--color <auto|always|never>` controls colors, `-v` turns on info logs and `-vv` adds debug logs; logs and errors go to stderr, and stdout holds only the result.

`--env`, `-v` and `-vv` apply to `serve` as well, and `-v` overrides `RUST_LOG`; `--json` and `--color` apply only to a command's result, and `serve` exits 64 when given either.

A mistyped filter (`task list --name`, `--name` and `--queue` of `task cancel --all`, `task dead list/retry/purge --name`, the queue name of `task queue pause/resume/update`, `cron list --task`, `config show`, `auth session list/revoke/prune --guard`) exits 64 and lists the available names instead of printing an empty table; a removed declaration's name that still has records in storage is not a typo.

Every list command that pages takes `--limit` with a default of 64 and a maximum of 256; pass `next` to `--after` when the result carries it, and a result without `next` is the last page.

## Write a command

- `#[command(name = "orders charge create")]` is the command path. Each segment is lowercase kebab-case, and the first one cannot be `serve` or `help`. A plugin's command adds `owners = [P]` (the same spelling as `#[config(owners = [P])]`, several owners allowed) and appears only when one of them is registered.
- Reserved names apply to options only: a long name cannot be `json`, `color`, `env`, `verbose`, `help` or `version`, a short name cannot be `-v`, `-h` or `-V`, and a destructive command also reserves `--force`; the field name of a positional argument is unrestricted.
- The first paragraph of the type's rustdoc is its description in `--help`, and a field's rustdoc describes the argument; `#[command(about = "..", long_about = "..")]` and `#[arg(help = "..")]` override the rustdoc. `kxed::command_group!("orders", "Order operations")` gives the `orders` group its one-line description.
- A field without `long` or `short` is positional, `bool` is a flag, `Option<T>` may be left out and `Vec<T>` repeats; `#[arg(long, short, default = 64)]` writes an option. Field types implement `FromStr`; a value that does not parse exits 64 and names the argument.
- `#[arg]` also takes `range = 1..=256` (number literals, or the half-open `range = 1..` for a lower bound only; the range shows in the help and a value outside it is rejected with 64 while parsing), `value_name = "N"` (the placeholder in the help), `required` (a `Vec<T>` needs at least one value), `conflicts_with = "field"` and `requires = "field"` (the name of another field), and `required_unless = "all"` (this argument is required when none of the listed ones is given, which expresses "an id or `--all`"; it goes on an `Option` or `Vec` field, and a missing argument exits 64 before the confirmation prompt).
- A `#[command(offline)]` command reads only the configuration and starts no plugin, so its body can use only `ctx.config` and `ctx.environment`; a command without `offline` is a [boot command](../../GLOSSARY.md#部署与运维), which starts every plugin as the next section describes and then runs its body. A `#[command(destructive)]` command asks once on a terminal (the prompt shows the environment, the full command line and the target that `target` resolved, and answering no exits 1) and needs `--force` elsewhere.
- Read-only checks such as whether the target exists go into `async fn check(&self, ctx: &AppCtx) -> Result<(), AppErr>`, which checks nothing by default. It runs before `run` and before the confirmation prompt, so an operator never answers `y` to a command that is bound to fail. `check` and `run` receive the same context, both by reference; write `ctx.clone()` to move it into `tokio::spawn`.
- When a destructive command finds its target by name, return the resolved target from `async fn target(&mut self, ctx: &AppCtx) -> Result<Option<String>, AppErr>`; the prompt shows it after the command line, so the operator can see which record is about to change before answering. `fly user delete` shows the account id and the stored username. It runs after `check` and only when a prompt is shown; by default nothing is added. Write the resolved id back into the command's own arguments (`fly user delete` and `fly member remove` set their `--id` field) and let `run` act on it, so `run` changes the record the operator confirmed. With `--force` or without a terminal there is no prompt and `target` does not run, so those fields may still be empty; `run` resolves them by the same rule itself (`--id` first, then the username) and must not `expect` them.
- A command that names one record by username or `--id` does not write those two arguments by hand: `kxed::username_or_id_command! { "Customer id from orders customer list", "Customer login name", #[command(..)] struct Name { queue: String } }` declares the positional `username: Option<String>` and the `--id <ID>` field `id: Option<i64>`, exactly one of them required. When the key is not an `i64`, write `id: uuid::Uuid,` first and the field becomes `Option<uuid::Uuid>`. Next comes the help text of `--id`, then the help text of the positional argument, which may be left out and is `Login username` by default; the braces hold the fields declared before the username (required positional arguments or options, such as `--role` of `fly member`), written as in a plain struct, and a command without any writes `struct Name;`. A required positional argument cannot follow the optional username, so further arguments are options. `auth user`, `auth totp reset`, `fly user`, `fly member` and `fly totp` are declared this way.
- Keep passwords and secrets out of the arguments, because argv stays in the process list and the shell history. Read a password in the command body with `kxed::command::prompt_password(min_chars).await?`, which takes it twice without echo on a terminal and compares the two; a secret entered once uses `prompt_secret(what, label)`. Without a terminal both read the first line of stdin. They exist on unix only, and `auth user create` and `fly user create` read their passwords this way.
- `run` returns an `Output`: a `Table`, a `Record` (both, and `Cell`, come from `kxed::command`), `Output::value(&serializable)?` or `Output::text`, rendered as JSON under `--json`. A `Table` or a `Record` becomes an `Output` through `.into()` and `Output::text` returns an `Output` directly; only `Output::value` returns `Result<Output, AppErr>`, because serialization can fail, so write `Ok(Output::value(&report)?)`. A table row is a tuple, `table.push((order.id, order.name, order.total))`, each cell converted through `Into<Cell>`; a value that only implements `Display` is written `Cell::display(value)`. A paged result is written `.paged(next)`, and `--json` is `{items, next}`; to add a summary value at the same level follow it with `.field("retried", count)`, which text mode prints after `next`. Use a `Record` for a result of one or two values, so `--json` yields an object with keys; `Output::text` is only a JSON string under `--json`, and suits a command whose whole result is one value a shell captures as is (`token="$(./app token ..)"`). For a partial success return `output.failed()`: the result is printed as usual and the command exits 1. When an error interrupts the command halfway, return `output.interrupted(error)`: the completed part is printed as usual and the exit code follows `error`.
- An `AppErr` decides the exit code, and `usage_error(..)` (in the prelude) exits 64. Use `?` directly in the command body: the cause of `AppErr::internal(..)`, a `String`, an `io::Error` and `ctx.config::<T>()?` is shown on the `error:` line, so there is no need to wrap it again for the operator to see it.

When only one run of a command may be in progress at a time (Laravel's `Isolatable`), hand the work of the command body to `run_exclusive`:

<!-- not compiled: shows the shape only; reconcile is defined by the application; mutual exclusion across processes needs cache.backend = "redis", see below; the same code compiles in the cache README -->
```rust,ignore
impl Command for ReconcileOrders {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let ttl = Duration::from_secs(3_600);
        let Some(orders) = ctx.cache()?.run_exclusive("orders:reconcile", ttl, || reconcile(ctx)).await? else {
            return Err(AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "already running").with_code("orders_reconcile_busy"));
        };
        Ok(Record::new().field("orders", orders).into())
    }
}
```

While another run is in progress `run_exclusive` returns `None` without running the work, and the command exits 69, the code for 503. Once the work finishes, returns an error or panics, the lock is already released and the next run takes it at once; a failed release only writes a warn and does not change the result of the work. The `ttl` only covers a process that crashes before it can release, so set it to the longest the command can take. The lock must be visible across processes, so set `cache.backend = "redis"` with `maxmemory-policy` set to `noeviction` on that Redis (see [the Redis backend section of the cache README](../../../plugins/cache/README.md#redis-后端)): the process-local backend is a separate copy in each command process, and two runs do not exclude each other, and the first lock taken writes a warn. The lock semantics are in [the Cache handle section of the cache README](../../../plugins/cache/README.md#cache-句柄).

In tests, `App::call(["orders", "charge", "create", "7"])` from the `testing` feature runs a command and returns the exit code, stdout and stderr.

## What each capability does in the command process

The closure of `App::plugins_with` runs in the service process and in every boot command, and does not run in offline commands; inside it only connect and construct, leave migrations to `SeaOrmPlugin::from_connection(db).migrate::<Migrator>(lock)`, and write initial data as a migration or an operations command, see [Fly accounts and sessions](../../FLY.md#账户与会话).

A boot command takes the App's own configuration and turns off Task execution, Cron scanning, Resident hosting and public connections; it does not join the cluster, listens only on random loopback ports and does not schedule `App::cron` declarations. The command body receives an `AppCtx` and reads state such as `TaskService` from it; when it returns the process shuts down, and Ctrl-C during the command also shuts down and exits 130.

Plugins the application registers start as usual, and plugins with background work check `CommandProcess::is_active(&ctx.app_state())`: SeaORM does not migrate automatically and Search does not start its sync relay. Livecell builds no forwarder: the value of `livecell.forward.enabled` takes no part in the decision, so `true` in the service configuration does not affect commands.

Write the command body by these three cases:

- Calls that write to shared storage work as usual: `ctx.submit(task)`, dead letter and Cron management on `TaskService`, and the delivery of `ctx.emit(event)` to durable subscribers are all carried on by the service processes.
- To notify online users or change state in the service processes, submit a Task and do it in its `run`. `ctx.push`, `ctx.broadcast`, `call` and `notify` on a Resident and `#[dispatch]` functions are refused in the command process; online queries report nobody online, and a note on stderr says why. The default and `every_process` subscribers of `ctx.emit(event)` do not run in a command process: `emit` is refused when the event has only those subscribers; to have every subscriber run, emit with `.within(&txn)`, make the subscription `durable`, or submit a Task.
- The process-local Cache, rate limit counters and in-memory object store exist only as the command process's own copy, so the service processes cannot read what a command writes there; data the service processes must see goes into the database or the Redis backend.

The return value, error code and exit code of each call are in [SPEC section 2.1](../../SPEC.md#21-命令进程), and so are the conditions under which the official commands refuse to run on process-local storage. A command of your own that reads or writes the database writes `kxed::plugins::seaorm::DatabaseCapability::require_shared(ctx)?` first (any `seaorm-*` feature), and is then refused like the official commands when the database is an in-memory SQLite.

The default Task storage file and a relative `database.url` are resolved against the working directory; when a command runs from another directory and that file does not exist, the command does not create an empty database, exits with 69 and writes the resolved absolute path to stderr, and [troubleshooting](troubleshooting.md) has the fix.

## Exit codes

A command that succeeds exits 0, and a script tells the result apart by 0 or non-zero. The non-zero values separate usage errors, unavailable storage, configuration errors and a stop by a signal according to the kind of the error; the meaning of each value is kept only in [the exit code table in SPEC](../../SPEC.md#命令的两档与退出码).

## Reference

- [Dead letter operations in the task-queues example](../../../examples/task-queues/README.md#死信运维): the full `task dead` and `cron list` flow, with tests
- [The plugin-stack example](../../../examples/plugin-stack/README.md): the application command `notes touch` under a plugin stack
- [Dead letters, priorities and queues](04-tasks.md#dead-letters-priorities-and-queues)
