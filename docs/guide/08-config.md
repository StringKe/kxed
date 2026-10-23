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

`src/main.rs`：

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

`#[derive(ConfigSection)]` 从类型名推出 namespace：`ChatConfig` 读 `chat` 这一段。`#[config(default = ..)]` 给字段默认值，没写默认值的字段是必填项；`#[config(check = ..)]` 校验取值区间。

`main` 里不需要先读配置。编入 binary 的 section 在启动时自动校验，取值非法、必填项缺失都在绑定任何端口之前失败，报错写出键名和对应的环境变量。任何上下文都用 `ctx.config::<ChatConfig>()?` 读它，本进程选定的环境名用 `ctx.environment()?` 读。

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

从低到高的覆盖优先级：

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

文件路径就是 namespace，`config/plugins/mail.toml` 对应 `plugins.mail`。环境变量用双下划线分层，`KXED__SERVER__HTTP__BIND` 对应 `server.http.bind`。`KXED_ENV` 选环境，缺省是 `local`。

`.env` 与 `.env.<KXED_ENV>` 只承载 `KXED__*` 配置和 `KXED_ENV`、`KXED_CONFIG_DIR` 两个选择器：`RUST_LOG`、`KXED_LOG_FORMAT` 与应用用 `std::env::var` 读的变量写在 `.env` 里不生效，键名列入启动日志 `configuration loaded` 一行的 `dotenv_ignored`。日志级别在进程环境里设，应用自己的配置写成上文那样的 typed section，再用 `KXED__<NAMESPACE>__<KEY>` 写进 `.env`。列表、对象列表与环境目录的写法见 [配置参考的来源与优先级](../CONFIGURATION.md#来源与优先级)。

`config/credentials/<KXED_ENV>.toml.enc` 是加密的配置文件，数据库密码这类 secret 加密后可以随代码入库：进程环境变量 `KXED_CREDENTIALS_KEY` 给出密钥（用 `openssl rand 64 | base64 | tr -d '\n'` 生成），`cargo run -- credentials update` 从 stdin 读一份 TOML 加密写入，`cargo run -- credentials show` 解密输出。文件在而密钥没设、密钥不对或内容被改时启动失败，写法与失败条件见 [加密配置文件](../CONFIGURATION.md#加密配置文件)。

换配置目录或在测试里覆盖键时，把自己的 loader 交给 `App::new().config(ConfigLoader::new()..)`。`App::config` 只设置配置来源；读 section 一律写 `config::<T>()`，handler 里是 `ctx.config::<T>()`，`provide_with` 闭包里是参数上的 `config.config::<T>()`。

## 用配置构造 service

handler 要的 service 依赖配置时，用 `provide_with` 在启动时构造一次，handler 用 `ctx.require_state::<T>()?` 取：

<!-- 不编译：只示意写法，MailConfig 与 Mailer 由应用定义 -->
```rust,ignore
App::new()
    .provide_with(|config| Ok(config.config::<MailConfig>()?.mailer()))
    .run()
    .await
```

闭包同步执行、不做 I/O，预检同样执行它。要连库才能构造的依赖交给 `App::plugins_with`，写法见 [Fly 的账户与会话](../FLY.md#账户与会话)。只做判定、不产生 state 的应用规则写 `App::config_rule(|config| { .. Ok(()) })`，它同样在预检与启动里各执行一次，失败时进程不启动。

## 拼错的键与预检

配置里出现没有任何 section 认领的 namespace 时启动失败，拼错第一段的 `KXED__SERVR__HTTP__BIND` 不会被静默忽略。编入 binary 的 section 都认领自己的 namespace，应用不需要另外登记。

plugin 的 section（如 `database` 归 `SeaOrmPlugin`）配了值、对应 plugin 却没注册时同样启动失败，报错列出 `database (SeaOrmPlugin)` 与改法：注册 plugin、删掉这段，或应用自己使用这段时（例如在 `plugins_with` 闭包里自己连库）写 `App::uses_config::<DatabaseConfig>()`，预检与启动各读取校验一次。确实要保留无人读取的配置时设 `KXED__CONFIG__STRICT=false`，这两类都只写 warn。

发布前运行 `cargo run -- config check`，只检查配置、不启动进程，结论见 [配置预检](../CONFIGURATION.md#配置预检)。

## 常用配置

| Config key | 环境变量 | 默认 | 谁读它 |
|---|---|---|---|
| `server.http.bind` | `KXED__SERVER__HTTP__BIND` | `127.0.0.1:8080` | HTTP、WebSocket upgrade；没有配置 management 时也承载 `/healthz`、`/readyz`、`/metrics` |
| `server.management.bind` | `KXED__SERVER__MANAGEMENT__BIND` | 空 | 运维端点的独立 listener；HTTP 或 WebSocket 绑定非回环地址时必填，`server.public.enabled = false` 的进程除外 |
| `server.tcp.listeners.<name>.bind` | `KXED__SERVER__TCP__LISTENERS__<NAME>__BIND` | `server.tcp.bind`，即 `127.0.0.1:9443` | `App::tcp(name, ..)` 注册的业务 TCP 监听 |
| `server.udp.listeners.<name>.bind` | `KXED__SERVER__UDP__LISTENERS__<NAME>__BIND` | `server.udp.bind`，即 `127.0.0.1:9444` | `App::udp(name, ..)` 注册的业务 UDP 监听 |
| `server.public.enabled` | `KXED__SERVER__PUBLIC__ENABLED` | `true` | 关掉后只保留三个运维 endpoint |
| `tasks.execution.enabled` | `KXED__TASKS__EXECUTION__ENABLED` | `true` | [后台任务](04-tasks.md)的 Task handler |
| `tasks.scheduling.enabled` | `KXED__TASKS__SCHEDULING__ENABLED` | `true` | [Cron](05-cron.md) 的 timer |
| `residents.hosting.enabled` | `KXED__RESIDENTS__HOSTING__ENABLED` | `true` | [Resident](06-residents.md) 的房间实体是否落在本进程 |
| `residents.call_timeout` | `KXED__RESIDENTS__CALL_TIMEOUT` | `5s` | `ResidentRef::call` 的默认截止时间 |
| `fabric.seeds` | `KXED__FABRIC__SEEDS` | 空 | 逗号分隔的其他进程 gossip 地址，见[跑多进程](10-cluster.md) |
| `chat.max_text_bytes` | `KXED__CHAT__MAX_TEXT_BYTES` | `256` | 本篇的 `ChatConfig` |
| `database.url` | `KXED__DATABASE__URL` | 空 | `SeaOrmPlugin`，Search、Fly 与业务表共用，见 [SeaORM plugin](../../plugins/seaorm/README.md) |

全部配置键、缺省值和键之间的约束见 [配置参考](../CONFIGURATION.md)。要让某个进程只做房间的调用方，把 `residents.hosting.enabled` 设为 `false`，相关约束见 [推导默认值与键间约束](../CONFIGURATION.md#推导默认值与键间约束)。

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

## 就绪检查

应用自己的依赖（支付网关、内部服务）不可用时也要让负载均衡摘掉本进程，用 `App::health_check` 登记一项检查，不必写 Plugin。下面用 `ctx.http()?` 探测支付网关，出站错误直接 `?`：

<!-- 不编译：本篇工程没有打开 http-client feature；App::health_check 的写法由 crates/kxed/tests/integration/health_check.rs 编译并运行 -->
```rust,ignore
App::new()
    .plugin(HttpClientPlugin::new())
    .health_check("payments", |ctx| async move {
        ctx.http()?.get("https://payments.internal/health").send().await?.error_for_status()?;
        Ok(())
    })
```

全部 plugin 启动后每隔 `health_checks.interval`（缺省 `10s`）调用一次，单次超过 `health_checks.timeout`（缺省 `5s`）、返回 `Err` 或 panic 都算失败。连续失败 `health_checks.failure_threshold`（缺省 3）次后 `/readyz` 返回 503，正文列出 `reason: health check payments`，一次成功即恢复。它只摘流量，已建连接、Task 与 Resident 照常运行；错误原文只写进日志。启动档命令进程不轮询这些检查，`./app doctor` 把每项检查跑一次并逐行列出结果，见 [内建命令](09-commands.md#内建命令)。

`SeaOrmPlugin` 的数据库、`RedisPlugin` 的连接这类官方 plugin 管理的依赖已有内置探测，不用再登记。

## 运行中改的设置

配置在进程启动时读一次，改了要重启。试用天数、发票前缀这类由运营在运行中改的值写成设置组：打开 facade feature `settings`，在 `SeaOrmPlugin` 之后注册 `SettingsPlugin`，把 `SettingsPlugin::migrations()` 并进 Migrator。

<!-- 不编译：本篇工程没有打开 settings feature；同样的写法由 plugins/settings/README.md 的 doctest 编译 -->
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

没有保存过的组读到 `Default` 与版本 0。保存以读到的版本为条件，别人在此期间保存过时返回 409 `settings_version_conflict`，存储不变，重新读取后再改。全部进程每 `settings.refresh_interval`（缺省 `5s`）重读设置表。同时打开 `livecell-fly` 时，`SettingsPage` 给每个设置组生成一张 Fly 编辑页，写法见 [settings README](../../plugins/settings/README.md#fly-设置页)。

## 参考

- [配置参考](../CONFIGURATION.md)：全部配置键、缺省值与键间约束
- [配置预检](../CONFIGURATION.md#配置预检)：`config check` 的检查项与结论
- [集群一致键](../CONFIGURATION.md#集群一致键)
