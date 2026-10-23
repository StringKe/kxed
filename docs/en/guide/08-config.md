# Configuration

This page writes a typed config section for the application and overrides its default with a configuration file and with an environment variable.

## Write the code

Create `Cargo.toml`:

```toml
[package]
name = "guide-config"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

Create `src/web.rs`:

```rust
use kxed::prelude::*;

#[derive(Deserialize, ConfigSection)]
#[config(check = check_chat)]
pub(crate) struct ChatConfig {
    #[config(default = 256)]
    pub(crate) max_text_bytes: usize,
}

fn check_chat(config: &ChatConfig) -> Result<(), String> {
    if (1..=4096).contains(&config.max_text_bytes) {
        Ok(())
    } else {
        Err("max_text_bytes must be in 1..=4096".to_owned())
    }
}

#[derive(Serialize)]
pub(crate) struct ConfigView {
    environment: String,
    max_text_bytes: usize,
}

pub(crate) async fn show_config(ctx: AppCtx) -> Result<Json<ConfigView>, AppErr> {
    let chat = ctx.config::<ChatConfig>()?;
    Ok(Json(ConfigView {
        environment: ctx.environment()?,
        max_text_bytes: chat.max_text_bytes,
    }))
}
```

`src/main.rs`:

```rust
mod web;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router.route("/config", get(web::show_config));
        })
        .run()
        .await
}
```

`#[derive(ConfigSection)]` derives the namespace from the type name: `ChatConfig` reads the `chat` section. `#[config(default = ..)]` gives a field its default, and a field without a default is required; `#[config(check = ..)]` validates the value range.

`main` does not need to read configuration first. Sections compiled into the binary are validated automatically at startup: an invalid value or a missing required field fails before any port binds, with an error naming the key and its environment variable. Any context reads it with `ctx.config::<ChatConfig>()?`, and reads the environment name this process selected with `ctx.environment()?`.

## Verification

```bash exec
mkdir -p config
printf 'max_text_bytes = 64\n' > config/chat.toml
```

Start the process:

```bash run
cargo run
```

```bash exec
curl --fail http://127.0.0.1:8080/config; echo
```

Expected output:

```text output
{"environment":"local","max_text_bytes":64}
```

Now override the same key with an environment variable and restart the process:

```bash run
KXED__CHAT__MAX_TEXT_BYTES=32 cargo run
```

```bash exec
curl --fail http://127.0.0.1:8080/config; echo
```

Expected output:

```text output
{"environment":"local","max_text_bytes":32}
```

## Sources and precedence

The override order from lowest to highest (the second-to-last line is the `KXED__*` variables of the process environment):

```text
ConfigLoader::with_default
-> config/**/*.toml
-> config/environments/<KXED_ENV>/**/*.toml
-> config/credentials/<KXED_ENV>.toml.enc
-> .env
-> .env.<KXED_ENV>
-> 进程环境里的 KXED__* 变量
-> ConfigLoader::with_override
```

The file path is the namespace: `config/plugins/mail.toml` is `plugins.mail`. Environment variables use double underscores for nesting, so `KXED__SERVER__HTTP__BIND` maps to `server.http.bind`. `KXED_ENV` selects the environment and defaults to `local`.

`.env` and `.env.<KXED_ENV>` carry only `KXED__*` configuration and the two selectors `KXED_ENV` and `KXED_CONFIG_DIR`: `RUST_LOG`, `KXED_LOG_FORMAT` and variables the application reads with `std::env::var` have no effect there, and their key names are listed in `dotenv_ignored` on the `configuration loaded` startup log line. Set the log level in the process environment, and write the application's own settings as a typed section like the one above, then put them in `.env` as `KXED__<NAMESPACE>__<KEY>`. How to write lists, lists of objects and environment directories is in [the configuration reference's sources and precedence](../../CONFIGURATION.md#来源与优先级).

`config/credentials/<KXED_ENV>.toml.enc` is an encrypted configuration file, so secrets such as database passwords can be committed with the code: the process environment variable `KXED_CREDENTIALS_KEY` holds the key (generate it with `openssl rand 64 | base64 | tr -d '\n'`), `cargo run -- credentials update` encrypts a TOML document read from stdin into the file, and `cargo run -- credentials show` prints it decrypted. Startup fails when the file exists and the key is not set, the key is wrong, or the content was modified; the format and the failure conditions are in [encrypted configuration files](../../CONFIGURATION.md#加密配置文件).

To use another configuration directory or override keys in tests, hand your own loader to `App::new().config(ConfigLoader::new()..)`. `App::config` only sets the configuration source; a section is always read with `config::<T>()`, as `ctx.config::<T>()` in a handler and as `config.config::<T>()` on the argument of a `provide_with` closure.

## Building a service from configuration

When a service a handler needs depends on configuration, build it once at startup with `provide_with`, and the handler takes it with `ctx.require_state::<T>()?`:

<!-- not compiled: shows the shape only; MailConfig and Mailer are defined by the application -->
```rust,ignore
App::new()
    .provide_with(|config| Ok(config.config::<MailConfig>()?.mailer()))
    .run()
    .await
```

The closure runs synchronously and does no I/O, and the config check runs it too. Dependencies that need a database connection to be constructed go to `App::plugins_with`, as shown in [Fly accounts and sessions](../../FLY.md#账户与会话). An application rule that only checks and produces no state is written as `App::config_rule(|config| { .. Ok(()) })`; it also runs once in the config check and once at startup, and the process does not start when it fails.

## Misspelled keys and the config check

A namespace in the configuration that no section claims fails startup, so a first segment misspelled as in `KXED__SERVR__HTTP__BIND` is never silently ignored. Every section compiled into the binary claims its own namespace, and the application registers nothing extra.

A plugin's section (such as `database`, read by `SeaOrmPlugin`) that has values while its plugin is not registered also fails startup; the error lists `database (SeaOrmPlugin)` and the fixes: register the plugin, delete the section, or, when the application uses the section itself (for example connecting to the database inside a `plugins_with` closure), write `App::uses_config::<DatabaseConfig>()`, which reads and validates it once in the config check and once at startup. To keep configuration nobody reads, set `KXED__CONFIG__STRICT=false`; both cases then only log a warn.

Before a release, run `cargo run -- config check` to check the configuration without starting the process; the verdict is in [the config check](../../CONFIGURATION.md#配置预检).

## Common settings

| Config key | Environment variable | Default | Read by |
|---|---|---|---|
| `server.http.bind` | `KXED__SERVER__HTTP__BIND` | `127.0.0.1:8080` | HTTP and WebSocket upgrades; also serves `/healthz`, `/readyz` and `/metrics` when management is not configured |
| `server.management.bind` | `KXED__SERVER__MANAGEMENT__BIND` | Empty | Separate listener for the operations endpoints; required when HTTP or WebSocket binds a non-loopback address, except in processes with `server.public.enabled = false` |
| `server.tcp.listeners.<name>.bind` | `KXED__SERVER__TCP__LISTENERS__<NAME>__BIND` | `server.tcp.bind`, that is `127.0.0.1:9443` | Business TCP listener registered by `App::tcp(name, ..)` |
| `server.udp.listeners.<name>.bind` | `KXED__SERVER__UDP__LISTENERS__<NAME>__BIND` | `server.udp.bind`, that is `127.0.0.1:9444` | Business UDP listener registered by `App::udp(name, ..)` |
| `server.public.enabled` | `KXED__SERVER__PUBLIC__ENABLED` | `true` | When off, only the three operations endpoints remain |
| `tasks.execution.enabled` | `KXED__TASKS__EXECUTION__ENABLED` | `true` | The Task handlers of [Background tasks](04-tasks.md) |
| `tasks.scheduling.enabled` | `KXED__TASKS__SCHEDULING__ENABLED` | `true` | The timer of [Cron](05-cron.md) |
| `residents.hosting.enabled` | `KXED__RESIDENTS__HOSTING__ENABLED` | `true` | Whether the room entities of [Resident](06-residents.md) live on this process |
| `residents.call_timeout` | `KXED__RESIDENTS__CALL_TIMEOUT` | `5s` | Default deadline of `ResidentRef::call` |
| `fabric.seeds` | `KXED__FABRIC__SEEDS` | Empty | Comma-separated gossip addresses of other processes, see [Running several processes](10-cluster.md) |
| `chat.max_text_bytes` | `KXED__CHAT__MAX_TEXT_BYTES` | `256` | `ChatConfig` on this page |
| `database.url` | `KXED__DATABASE__URL` | Empty | `SeaOrmPlugin`, shared by Search, Fly and business tables; see the [SeaORM plugin](../../../plugins/seaorm/README.md) |

Every configuration key, its default and the constraints between keys are in the [configuration reference](../../CONFIGURATION.md). To make a process only a caller of rooms, set `residents.hosting.enabled` to `false`; the related constraints are in [derived defaults and key constraints](../../CONFIGURATION.md#推导默认值与键间约束).

## Changing the port

There are two equivalent ways to change the port. Write `config/server.toml`:

```toml
[http]
bind = "127.0.0.1:9000"
```

Or set the environment variable, which takes precedence over the file:

```bash
KXED__SERVER__HTTP__BIND=127.0.0.1:9000 cargo run
```

## Readiness checks

When a dependency of the application itself (a payment gateway, an internal service) is unavailable, the load balancer should also take this process out. Register a check with `App::health_check`; no Plugin is needed. The check below probes the payment gateway with `ctx.http()?`, and the outbound errors go straight through `?`:

<!-- not compiled: this tutorial project does not enable the http-client feature; App::health_check usage is compiled and run by crates/kxed/tests/integration/health_check.rs -->
```rust,ignore
App::new()
    .plugin(HttpClientPlugin::new())
    .health_check("payments", |ctx| async move {
        ctx.http()?.get("https://payments.internal/health").send().await?.error_for_status()?;
        Ok(())
    })
```

After every plugin has started, the check runs every `health_checks.interval` (default `10s`); taking longer than `health_checks.timeout` (default `5s`), returning `Err` or panicking counts as a failure. After `health_checks.failure_threshold` (default 3) failures in a row `/readyz` returns 503 with `reason: health check payments` in the body, and one success restores it. It only takes traffic away: established connections, Tasks and Residents keep running, and the error text goes only to the log. Boot-tier command processes do not poll these checks; `./app doctor` runs each check once and lists the result per row, see [built-in commands](09-commands.md#built-in-commands).

Dependencies an official plugin manages, such as the `SeaOrmPlugin` database or the `RedisPlugin` connection, already have a built-in probe and need no check here.

## Settings changed at runtime

Configuration is read once when the process starts, and a change needs a restart. Values that operations staff change while the application runs, such as trial days or an invoice prefix, belong in a settings group: enable the facade feature `settings`, register `SettingsPlugin` after `SeaOrmPlugin`, and put `SettingsPlugin::migrations()` into the Migrator.

<!-- not compiled: this tutorial project does not enable the settings feature; the same code is compiled by the doctests of plugins/settings/README.md -->
```rust,ignore
#[derive(SettingsGroup, Serialize, Deserialize, Default)]
#[settings(label = "Billing")]
struct Billing {
    trial_days: u32,
    invoice_prefix: String,
}

async fn extend_trial(ctx: AppCtx) -> Result<i64, AppErr> {
    let (mut billing, version) = ctx.settings::<Billing>().await?;
    billing.trial_days += 7;
    ctx.save_settings(&billing, version).await
}
```

A group that was never saved reads as `Default` at version 0. A save is conditional on the version that was read: if someone else saved in the meantime it returns 409 `settings_version_conflict` and the stored value does not change, so read again and redo the change. Every process rereads the settings table every `settings.refresh_interval` (default `5s`). With `livecell-fly` enabled as well, `SettingsPage` builds a Fly edit page for each settings group; see the [settings README](../../../plugins/settings/README.md#fly-设置页).

## Reference

- [Configuration reference](../../CONFIGURATION.md): every configuration key, default and constraint between keys
- [The config check](../../CONFIGURATION.md#配置预检): what `config check` checks and its verdict
- [Cluster-consistent keys](../../CONFIGURATION.md#集群一致键)
