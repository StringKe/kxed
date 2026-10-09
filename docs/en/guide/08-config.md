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

/// The application's own typed configuration: `NAMESPACE` claims the `chat` section, `defaults`
/// gives every default value, and `validate` checks the range when the section is read.
#[derive(Deserialize)]
pub(crate) struct ChatConfig {
    pub(crate) max_text_bytes: usize,
}

impl ConfigSection for ChatConfig {
    const NAMESPACE: &'static str = "chat";

    fn defaults() -> kxed::serde_json::Value {
        kxed::serde_json::json!({ "max_text_bytes": 256 })
    }

    fn validate(&self) -> Result<(), kxed::ConfigError> {
        if (1..=4096).contains(&self.max_text_bytes) {
            Ok(())
        } else {
            Err(kxed::ConfigError::Section {
                namespace: Self::NAMESPACE,
                message: "max_text_bytes must be in 1..=4096".to_owned(),
            })
        }
    }
}

#[derive(Serialize)]
pub(crate) struct ConfigView {
    environment: String,
    max_text_bytes: usize,
}

pub(crate) async fn show_config(ctx: AppCtx) -> Result<Json<ConfigView>, AppErr> {
    let repository = ctx.require_state::<kxed::ConfigRepository>()?;
    let chat = ctx.config::<ChatConfig>()?;
    Ok(Json(ConfigView {
        environment: repository.environment().to_owned(),
        max_text_bytes: chat.max_text_bytes,
    }))
}
```

`src/main.rs`:

```rust
mod web;

use kxed::prelude::*;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    // Parse our own config section before startup, so invalid values fail before any listener binds.
    let runtime = App::exit_on_config_error(RuntimeConfig::load())?;
    App::exit_on_config_error(runtime.repository().section::<web::ChatConfig>())?;

    App::new()
        .runtime_config(runtime)
        .routes(|router| {
            router.route("/config", get(web::show_config));
        })
        .run()
        .await
}
```

`ConfigLoader` assembles configuration into an immutable `ConfigRepository`. `ConfigSection` gives the framework, official plugins and business code a typed namespace, defaults and startup validation.

`main` calls `RuntimeConfig::load()` and then `section::<ChatConfig>()`, which both claims `chat` and makes its errors happen before any listener binds. The result goes through `App::exit_on_config_error`, so an error during the config check also prints a report.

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

The override order from lowest to highest is fixed (the second-to-last line is the `KXED__*` variables of the process environment):

```text
ConfigLoader::with_default
-> config/**/*.toml
-> config/environments/<KXED_ENV>/**/*.toml
-> .env
-> .env.<KXED_ENV>
-> 进程环境里的 KXED__* 变量
-> ConfigLoader::with_override
```

The default environment is `local`; `KXED_ENV` selects the environment directory name and `KXED_CONFIG_DIR` selects the configuration directory (default `config` under the working directory). Both variables can be set in the process environment or in `.env` in the working directory, and the process environment wins. When `config/` exists but neither the `config/environments/<env>` directory nor the `.env.<env>` file named by `KXED_ENV` exists, startup fails, so a misspelled environment name never silently falls back to the default configuration.

The file path is the namespace: `config/server.toml` is `server`, and `config/plugins/mail.toml` is `plugins.mail`. Environment variables use double underscores for nesting, so `KXED__SERVER__HTTP__BIND` maps to `server.http.bind`. Lists are comma-separated text in environment variables, for example `KXED__FABRIC__SEEDS=10.0.0.2:7901,10.0.0.3:7901`; lists of objects use zero-based indexes, for example `KXED__AUTH__GUARD_PATHS__0__PREFIX=/admin`.

## Unclaimed configuration and the config check

Invalid values, non-UTF-8 text and unknown typed fields fail closed when the section is parsed. A namespace that no section claims also makes startup fail: a misspelled first segment such as `KXED__SERVR__HTTP__BIND` is never silently ignored. The check runs before any plugin starts, and a namespace is claimed only in three ways:

- Sections the framework reads while loading.
- Sections the application reads itself before `run()`. A section read lazily only in handlers through `ctx.config::<T>()` does not count, so read it once in `main`; a section a Plugin happens to read in `build` or `start` does not count either.
- Sections registered with `config_section!` that have no owner or whose owner plugin is registered or declared.

To keep configuration nobody reads, set `KXED__CONFIG__STRICT=false`, which only writes a warning. The full rules are in the [configuration reference](../../CONFIGURATION.md).

Before a release, run `KXED_CONFIG_CHECK=1 cargo run` to check the configuration without starting the process; the checked items, the verdict, how to write `App::plugins_with` and the cluster-consistent key fingerprints are in [the config check](../../CONFIGURATION.md#配置预检).

## Common settings

| Config key | Environment variable | Default | Read by |
|---|---|---|---|
| `server.http.bind` | `KXED__SERVER__HTTP__BIND` | `127.0.0.1:8080` | HTTP and WebSocket upgrades; also serves `/healthz`, `/readyz` and `/metrics` when management is not configured |
| `server.management.bind` | `KXED__SERVER__MANAGEMENT__BIND` | Empty | Separate listener for the operations endpoints; required when HTTP or WebSocket binds a non-loopback address |
| `server.tcp.listeners.<name>.bind` | `KXED__SERVER__TCP__LISTENERS__<NAME>__BIND` | `server.tcp.bind`, that is `127.0.0.1:9443` | Business TCP listener registered by `App::tcp(name, ..)`; a configured name without a registration fails startup |
| `server.udp.listeners.<name>.bind` | `KXED__SERVER__UDP__LISTENERS__<NAME>__BIND` | `server.udp.bind`, that is `127.0.0.1:9444` | Business UDP listener registered by `App::udp(name, ..)` |
| `server.public.enabled` | `KXED__SERVER__PUBLIC__ENABLED` | `true` | When off, only the three operations endpoints remain |
| `tasks.execution.enabled` | `KXED__TASKS__EXECUTION__ENABLED` | `true` | The Task handlers of [Background tasks](04-tasks.md) |
| `tasks.scheduling.enabled` | `KXED__TASKS__SCHEDULING__ENABLED` | `true` | The timer of [Cron](05-cron.md) |
| `residents.hosting.enabled` | `KXED__RESIDENTS__HOSTING__ENABLED` | `true` | Whether the room entities of [Resident](06-resident.md) can live on this process |
| `residents.call_timeout` | `KXED__RESIDENTS__CALL_TIMEOUT` | `5s` | Default deadline of `ResidentRef::call` |
| `residents.idle_timeout` | `KXED__RESIDENTS__IDLE_TIMEOUT` | `5m` | Idle reclamation time when a declaration omits `idle` |
| `fabric.cluster.bind` | `KXED__FABRIC__CLUSTER__BIND` | Empty: `127.0.0.1:0` without `fabric.seeds`, `127.0.0.1:7900` with seeds | Inter-process TCP |
| `fabric.gossip.bind` | `KXED__FABRIC__GOSSIP__BIND` | Same IP as the cluster bind with the port plus 1; also 0 when the cluster port is 0 | Inter-process gossip UDP |
| `fabric.seeds` | `KXED__FABRIC__SEEDS` | Empty | Comma-separated gossip addresses of other processes |
| `fabric.placement.expected_nodes` | `KXED__FABRIC__PLACEMENT__EXPECTED_NODES` | Empty | Cluster size; required when `seeds` is non-empty, and the Resident placement quorum is `expected_nodes / 2 + 1` |
| `chat.max_text_bytes` | `KXED__CHAT__MAX_TEXT_BYTES` | `256` | `ChatConfig` on this page |
| `database.url` | `KXED__DATABASE__URL` | Empty | `SeaOrmPlugin` on the [Search](12-search.md) page |
| `search.sync.enabled` | `KXED__SEARCH__SYNC__ENABLED` | `false` | The outbox and relay on the [Search](12-search.md) page |

What a process hosting Residents requires of the Task execution surface is in [derived defaults and key constraints](../../CONFIGURATION.md#推导默认值与键间约束). To make a process only a caller of rooms, set `residents.hosting.enabled` to `false` explicitly.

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

## Reference

- [Configuration reference](../../CONFIGURATION.md): every configuration key, default and constraint between keys
- [The config check](../../CONFIGURATION.md#配置预检): what `KXED_CONFIG_CHECK` checks and its verdict
- [Cluster-consistent keys](../../CONFIGURATION.md#集群一致键)
