# 配置

本篇给应用写一个 typed config section，并用配置文件和环境变量分别覆盖它的默认值。

## 写代码

新建 `Cargo.toml`：

```toml
[package]
name = "guide-config"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

新建 `src/web.rs`：

```rust
use kxed::prelude::*;

/// 应用自己的 typed 配置：`NAMESPACE` 认领 `chat` 这一段，`defaults` 给出全部
/// 默认值，`validate` 在读取该 section 时判定取值区间。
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

`src/main.rs`：

```rust
mod web;

use kxed::prelude::*;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    // 启动前先解析自己的 config section：非法取值在绑定 listener 之前就失败。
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

配置由 `ConfigLoader` 组装成不可变的 `ConfigRepository`。`ConfigSection` 给框架、官方插件和业务提供 typed namespace、默认值和启动期校验。

`main` 先 `RuntimeConfig::load()` 再 `section::<ChatConfig>()`，既认领了 `chat`，也让它的错误发生在绑定任何 listener 之前。读取结果交给 `App::exit_on_config_error`，配置预检时出错也打印报告。

## 验证

```bash exec
mkdir -p config
printf 'max_text_bytes = 64\n' > config/chat.toml
```

启动进程：

```bash run
cargo run
```

```bash exec
curl --fail http://127.0.0.1:8080/config; echo
```

预期输出：

```text output
{"environment":"local","max_text_bytes":64}
```

再用环境变量覆盖同一个 key 并重启进程：

```bash run
KXED__CHAT__MAX_TEXT_BYTES=32 cargo run
```

```bash exec
curl --fail http://127.0.0.1:8080/config; echo
```

预期输出：

```text output
{"environment":"local","max_text_bytes":32}
```

## 来源与优先级

从低到高的覆盖优先级是固定的：

```text
ConfigLoader::with_default
-> config/**/*.toml
-> config/environments/<KXED_ENV>/**/*.toml
-> .env
-> .env.<KXED_ENV>
-> 进程环境里的 KXED__* 变量
-> ConfigLoader::with_override
```

默认环境是 `local`，`KXED_ENV` 选择环境目录名，`KXED_CONFIG_DIR` 选择配置目录（默认是工作目录下的 `config`）。这两个变量可以写在进程环境里，也可以写在工作目录的 `.env` 里，进程环境优先。`config/` 存在而 `KXED_ENV` 指向的 `config/environments/<env>` 目录与 `.env.<env>` 文件都不存在时启动失败，拼错的环境名因此不会悄悄落回默认配置。

文件路径就是 namespace：`config/server.toml` 是 `server`，`config/plugins/mail.toml` 是 `plugins.mail`。环境变量用双下划线表示层级，`KXED__SERVER__HTTP__BIND` 对应 `server.http.bind`。列表在环境变量里写逗号分隔文本，例如 `KXED__FABRIC__SEEDS=10.0.0.2:7901,10.0.0.3:7901`；对象列表用从 0 开始的下标，例如 `KXED__AUTH__GUARD_PATHS__0__PREFIX=/admin`。

## 未认领的配置与预检

非法取值、非 UTF-8 和未知 typed field 在解析该 section 时 fail closed。没有任何 section 认领的 namespace 也让启动失败：拼错第一段的 `KXED__SERVR__HTTP__BIND` 不会被静默忽略。检查发生在任何 plugin 启动之前，认领来源只有三种：

- 框架加载期读取的 section。
- 应用在 `run()` 之前自己读过的 section。只在 handler 里用 `ctx.config::<T>()` 延迟读取的不算，要在 `main` 里先读一次；Plugin 在 `build` 或 `start` 里顺带读到的也不算。
- 用 `config_section!` 登记、且没有 owner 或 owner plugin 已注册或声明的 section。

确实要保留无人读取的配置时设 `KXED__CONFIG__STRICT=false`，这时只写一条 warn。完整规则见 [配置参考](../CONFIGURATION.md)。

发布前运行 `KXED_CONFIG_CHECK=1 cargo run` 只检查配置、不启动进程，检查项、结论、`App::plugins_with` 的写法与集群一致键指纹见 [配置预检](../CONFIGURATION.md#配置预检)。

## 常用配置

| Config key | 环境变量 | 默认 | 谁读它 |
|---|---|---|---|
| `server.http.bind` | `KXED__SERVER__HTTP__BIND` | `127.0.0.1:8080` | HTTP、WebSocket upgrade；没有配置 management 时也承载 `/healthz`、`/readyz`、`/metrics` |
| `server.management.bind` | `KXED__SERVER__MANAGEMENT__BIND` | 空 | 运维端点的独立 listener；HTTP 或 WebSocket 绑定非回环地址时必填 |
| `server.tcp.listeners.<name>.bind` | `KXED__SERVER__TCP__LISTENERS__<NAME>__BIND` | `server.tcp.bind`，即 `127.0.0.1:9443` | `App::tcp(name, ..)` 注册的业务 TCP 监听；配置了却没有注册的名字启动失败 |
| `server.udp.listeners.<name>.bind` | `KXED__SERVER__UDP__LISTENERS__<NAME>__BIND` | `server.udp.bind`，即 `127.0.0.1:9444` | `App::udp(name, ..)` 注册的业务 UDP 监听 |
| `server.public.enabled` | `KXED__SERVER__PUBLIC__ENABLED` | `true` | 关掉后只保留三个运维 endpoint |
| `tasks.execution.enabled` | `KXED__TASKS__EXECUTION__ENABLED` | `true` | [后台任务](04-tasks.md)的 Task handler |
| `tasks.scheduling.enabled` | `KXED__TASKS__SCHEDULING__ENABLED` | `true` | [Cron](05-cron.md) 的 timer |
| `residents.hosting.enabled` | `KXED__RESIDENTS__HOSTING__ENABLED` | `true` | [Resident](06-resident.md) 的房间实体是否落在本进程 |
| `residents.call_timeout` | `KXED__RESIDENTS__CALL_TIMEOUT` | `5s` | `ResidentRef::call` 的默认截止时间 |
| `residents.idle_timeout` | `KXED__RESIDENTS__IDLE_TIMEOUT` | `5m` | 声明省略 `idle` 时的空闲回收时间 |
| `fabric.cluster.bind` | `KXED__FABRIC__CLUSTER__BIND` | 空：没有 `fabric.seeds` 时取 `127.0.0.1:0`，有 seeds 时取 `127.0.0.1:7900` | 进程间 TCP |
| `fabric.gossip.bind` | `KXED__FABRIC__GOSSIP__BIND` | cluster bind 的同一 IP、端口加 1；cluster 端口为 0 时也取 0 | 进程间 gossip UDP |
| `fabric.seeds` | `KXED__FABRIC__SEEDS` | 空 | 逗号分隔的其他进程 gossip 地址 |
| `fabric.placement.expected_nodes` | `KXED__FABRIC__PLACEMENT__EXPECTED_NODES` | 空 | 集群规模；`seeds` 非空时必填，Resident 放置的 quorum 取 `expected_nodes / 2 + 1` |
| `chat.max_text_bytes` | `KXED__CHAT__MAX_TEXT_BYTES` | `256` | 本篇的 `ChatConfig` |
| `database.url` | `KXED__DATABASE__URL` | 空 | [Search](12-search.md) 的 `SeaOrmPlugin` |
| `search.sync.enabled` | `KXED__SEARCH__SYNC__ENABLED` | `false` | [Search](12-search.md) 的 outbox 与 relay |

托管 Resident 的进程对 Task 执行面的要求见 [推导默认值与键间约束](../CONFIGURATION.md#推导默认值与键间约束)。要让某个进程只做房间的调用方，把 `residents.hosting.enabled` 显式设为 `false`。

## 改端口

改端口有两条等价路径。写 `config/server.toml`：

```toml
[http]
bind = "127.0.0.1:9000"
```

或者设环境变量，它的优先级高于文件：

```bash
KXED__SERVER__HTTP__BIND=127.0.0.1:9000 cargo run
```

## 参考

- [配置参考](../CONFIGURATION.md)：全部配置键、缺省值与键间约束
- [配置预检](../CONFIGURATION.md#配置预检)：`KXED_CONFIG_CHECK` 的检查项与结论
- [集群一致键](../CONFIGURATION.md#集群一致键)
