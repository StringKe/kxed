# 配置

本篇定义一个带范围检查的 `PageConfig` 配置结构体，演示如何用 TOML 文件和环境变量按优先级覆盖默认值。跑通后可用命令行查看生效值并在启动前拦截错误配置。

## 定义配置结构体

新建 `Cargo.toml`：

```toml
[package]
name = "guide-config"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = "0.0.19-alpha"
```

给结构体派生 `ConfigSection` 后，去掉末尾 `Config` 的小写名字就是它的配置段名。例如 `PageConfig` 自动对应配置文件 `config/page.toml`、配置段 `page` 以及环境变量前缀 `KXED__PAGE__`。

新建 `src/page.rs`：

```rust
use kxed::prelude::*;

#[derive(Deserialize, ConfigSection)]
#[config(check = check_page)]
pub(crate) struct PageConfig {
    #[config(default = "kxed")]
    pub(crate) title: String,
    #[config(default = 20)]
    pub(crate) size: usize,
}

fn check_page(config: &PageConfig) -> Result<(), String> {
    if (1..=100).contains(&config.size) {
        Ok(())
    } else {
        Err("size must be in 1..=100".to_owned())
    }
}
```

只要模块被挂进了工程，`App::new().run()` 在监听任何端口之前都会自动运行 `check_page` 检查配置是否合法。新建 `src/main.rs`：

```rust
mod page;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new().run().await
}
```

> [!TIP]
> 在业务函数或 HTTP 路由里读取配置时，直接写 `ctx.config::<PageConfig>()?` 就能拿到校验好的结构体，写 `ctx.environment()?` 可读取当前环境名（路由内读取的完整示例见 [HTTP 路由](18-http.md)）。

`#[derive(Deserialize, ConfigSection)]` 常用属性速查如下：

| 标注位置 | 属性写法 | 作用 |
| --- | --- | --- |
| 结构体 | `#[config(namespace = "billing.stripe")]` | 自定义配置段名（省略时取类型名去掉末尾 `Config` 的 snake_case） |
| 结构体 | `#[config(check = check_fn)]` | 指定 `fn(&Self) -> Result<(), String>`，在启动与 `config check` 时做跨字段范围校验 |
| 结构体 | `#[config(cluster_consistent = ["currency"])]` | 声明多节点集群中各实例取值必须一致的字段 |
| 字段 | `#[config(default = 20)]` | 设置字面量默认值（数值与布尔不加引号，字符串加引号）；未标此项的字段为必填 |
| 字段 | `SecretString` 类型或 `#[config(secret)]` | 标记敏感凭据，`./app config show` 与报错输出自动脱敏为 `<redacted>` |

## 验证

在工程目录创建 `config/page.toml` 把每页条数改成 `50`，再用自带的 `config show` 命令加 `--all` 打印 `page` 下所有配置项的最终生效值：

```bash exec
mkdir -p config
printf 'size = 50\n' > config/page.toml
cargo run -- config show page --all
```

预期输出（文件里写了的 `size` 变成 `50`，没写的 `title` 取代码里的默认值 `kxed`）：

```text output
KEY         VALUE
page.size   50
page.title  kxed
```

接着在命令行传入环境变量覆盖同一个字段（不加 `--all` 时只显示被文件或环境变量显式改过的项）：

```bash exec
KXED__PAGE__SIZE=30 cargo run -- config show page
```

预期输出（环境变量优先级高于配置文件，因此生效值变为 `30`）：

```text output
KEY        VALUE
page.size  30
```

如果你传入超出 `1..=100` 范围的值（比如 `KXED__PAGE__SIZE=500`），运行 `cargo run -- config check` 会在第一行打印 `config check: FAIL` 并指出具体出错的键名和环境变量，直接启动服务也会立即拒绝运行（详见 [配置预检](../CONFIGURATION.md#配置预检)）。

## 配置来源与覆盖顺序

同一个配置项在多处同时出现时，从低到高按下面的顺序覆盖（越往下优先级越高）：

```mermaid
flowchart TD
    d["代码默认值 ConfigLoader::with_default"] --> t["config/**/*.toml"]
    t --> e["config/environments/{KXED_ENV}/**/*.toml"]
    e --> c["config/credentials/{KXED_ENV}.toml.enc"]
    c --> n[".env"]
    n --> ne[".env.{KXED_ENV}"]
    ne --> v["系统环境变量 KXED__*"]
    v --> o["测试覆盖 ConfigLoader::with_override"]
```

日常按环境管理配置时注意这三条规则：

- **目录与环境变量映射**：嵌套目录对应点号分层，环境变量用双下划线分层。例如 `config/plugins/mail.toml` 对应 `plugins.mail`，`server.http.bind` 对应环境变量 `KXED__SERVER__HTTP__BIND`。环境变量 `KXED_ENV` 决定加载哪个环境子目录，不设时默认为 `local`（数组写法见 [配置参考的来源与优先级](../CONFIGURATION.md#来源与优先级)）。
- **`.env` 文件只认框架变量**：`.env` 和 `.env.<KXED_ENV>` 只读取 `KXED__*`、`KXED_ENV` 与 `KXED_CONFIG_DIR`；像 `RUST_LOG`、`KXED_LOG_FORMAT` 或自定义业务变量写在 `.env` 里不会生效（启动日志会在 `dotenv_ignored` 提示），请在终端或进程管理器里直接设置。
- **加密保存线上密钥**：需要把第三方 API 密钥随代码库提交时，先用 `openssl rand 64 | base64 | tr -d '\n'` 生成主密钥放入环境变量 `KXED_CREDENTIALS_KEY`，再运行 `cargo run -- credentials update` 加密生成 `config/credentials/<KXED_ENV>.toml.enc`（查看明文用 `credentials show`，详见 [加密配置文件](../CONFIGURATION.md#加密配置文件)）。

生产应用直接沿用 `App::new()` 默认的 `ConfigLoader::new()`（未设 `KXED_CONFIG_DIR` 时依次查找工作目录 `./config` 与可执行文件旁 `<exe_dir>/config`），**不要**写 `ConfigLoader::new().root(env!("CARGO_MANIFEST_DIR"))` 把开发机编译期路径写进二进制；多应用工作区本地从仓库根启动时，可传 `KXED_CONFIG_DIR=apps/<app>/config` 或切到应用目录运行。仅在测试或特殊目录结构下调用 `App::new().config(ConfigLoader::new()..)` 传入自定义加载器。

## 改端口

不改配置时 HTTP 默认监听 `127.0.0.1:8080`。想换成 `9000` 端口有两种做法。

方式一：写 `config/server.toml`：

```toml
[http]
bind = "127.0.0.1:9000"
```

方式二：启动时传入优先级更高的环境变量：

```bash
KXED__SERVER__HTTP__BIND=127.0.0.1:9000 cargo run
```

## 防拼写错误与初始化共享客户端

部署时如果把环境变量 `KXED__SERVER__HTTP__BIND` 手误敲成 `KXED__SERVR__HTTP__BIND`，或者写了 `config/database.toml` 却忘了挂载 `SeaOrmPlugin`，进程会在启动时直接报错指出哪个配置项无人使用。上线前跑一条 `cargo run -- config check` 就能提前检查全部配置而不绑定端口（应用自行读取某段配置可调 `App::uses_config::<DatabaseConfig>()` 声明，确需放行多余配置可设 `KXED__CONFIG__STRICT=false`）。

如果你的发信客户端、第三方 SDK 需要根据配置在启动时构造一次，随后在所有请求里复用，使用 `provide_with` 注册，处理请求时用 `ctx.require_state::<T>()?` 取出：

<!-- 不编译：只示意写法，MailConfig 与 Mailer 由应用定义 -->
```rust,ignore
App::new()
    .provide_with(|config| Ok(config.config::<MailConfig>()?.mailer()))
    .run()
    .await
```

`provide_with` 在启动与 `config check` 时都会同步运行，内部不要发网络请求；需要连接数据库后才能初始化的对象请改用 `App::plugins_with`（见 [Fly 的账户与会话](../../crates/livecell/docs/FLY.md#账户与会话)）。只想做跨字段联合检查而不生成共享对象时，使用 `App::config_rule(|config| { .. Ok(()) })`。

## 常用配置速查

| 配置键 | 对应环境变量 | 默认值 | 用途说明 |
| --- | --- | --- | --- |
| `server.http.bind` | `KXED__SERVER__HTTP__BIND` | `127.0.0.1:8080` | HTTP 与 WebSocket 监听地址；未单独配管理端口时也提供健康检查 |
| `server.management.bind` | `KXED__SERVER__MANAGEMENT__BIND` | 空 | 独立承载 `/healthz`、`/readyz`、`/metrics` 的内网管理端口（公网监听时必填） |
| `server.tcp.listeners.<name>.bind` | `KXED__SERVER__TCP__LISTENERS__<NAME>__BIND` | `server.tcp.bind`（`127.0.0.1:9443`） | `App::tcp(name, ..)` 注册的自定义 TCP 服务监听地址 |
| `server.udp.listeners.<name>.bind` | `KXED__SERVER__UDP__LISTENERS__<NAME>__BIND` | `server.udp.bind`（`127.0.0.1:9444`） | `App::udp(name, ..)` 注册的自定义 UDP 服务监听地址 |
| `server.public.enabled` | `KXED__SERVER__PUBLIC__ENABLED` | `true` | 设为 `false` 后关闭对外业务端口，只保留管理探针（纯后台 worker 常用） |
| `tasks.execution.enabled` | `KXED__TASKS__EXECUTION__ENABLED` | `true` | 当前实例是否消费并执行 [后台任务](10-tasks.md) |
| `tasks.scheduling.enabled` | `KXED__TASKS__SCHEDULING__ENABLED` | `true` | 当前实例是否运行 [定时任务](11-cron.md) 调度器 |
| `residents.hosting.enabled` | `KXED__RESIDENTS__HOSTING__ENABLED` | `true` | 当前实例是否托管 [有状态房间](14-residents.md) 实例 |
| `residents.call_timeout` | `KXED__RESIDENTS__CALL_TIMEOUT` | `7500ms` | 调用有状态房间方法的默认超时时间 |
| `fabric.seeds` | `KXED__FABRIC__SEEDS` | 空 | 多实例组网时的固定种子地址列表（逗号分隔），见 [多实例集群](16-cluster.md) |
| `page.size` | `KXED__PAGE__SIZE` | `20` | 本篇自定义的 `PageConfig` 字段 |
| `database.url` | `KXED__DATABASE__URL` | 空 | `SeaOrmPlugin` 主数据库连接串，见 [SeaORM plugin](../../crates/plugins/docs/SEAORM.md) |

全部配置项与组合约束详见 [配置参考](../CONFIGURATION.md) 与 [推导默认值与键间约束](../CONFIGURATION.md#推导默认值与键间约束)。

## 就绪检查

当服务依赖的外部支付接口或内部下游服务挂掉时，我们希望负载均衡暂停把新用户流量分给当前节点。用 `App::health_check` 登记一个异步检查函数即可实现自动摘流（`SeaOrmPlugin` 和 `RedisPlugin` 已自带连接探测，不需要重复登记）：

<!-- 不编译：本篇工程没有打开 http-client feature；App::health_check 的写法由 crates/kxed/tests/integration/health_check.rs 编译并运行 -->
```rust,ignore
App::new()
    .plugin(HttpClientPlugin::new())
    .health_check("payments", |ctx| async move {
        ctx.http()?.get("https://payments.internal/health").send().await?.error_for_status()?;
        Ok(())
    })
```

后台默认每隔 `health_checks.interval`（`10s`）探测一次，单次超时 `health_checks.timeout`（`5s`）。连续失败达 `health_checks.failure_threshold`（`3` 次）后，`/readyz` 返回 `503` 并标明 `reason: health check payments`（错误详情只记日志），后续单次成功即恢复 `200`。

就绪检查失败只让网关切走新请求，正在处理的连接和后台任务照常运行；排查时可在终端执行 `./app doctor` 手动跑一遍全部检查（见 [内建命令](04-commands.md#内建命令)）。

如果某项外部依赖需要单独设更短或更长的探测间隔（取值范围 `100ms` 到 `1h`），改用 `health_check_every`：

<!-- 不编译：片段省略了探测正文；health_check_every 的写法由 crates/kxed/tests/integration/health_check.rs 编译并运行 -->
```rust,ignore
App::new()
    .health_check_every("payments", Duration::from_secs(2), |ctx| async move { /* 同上 */ Ok(()) })
    .health_check("search", |ctx| async move { Ok(()) })
```

## 运行中动态修改业务设置

TOML 文件和环境变量只在实例启动时读取一次。如果像免费试用天数、发票编号前缀这类业务参数需要运营人员在管理后台随时修改、不重启即生效，可以开启 `settings` 与 `seaorm-*` 特性，在 `SeaOrmPlugin` 之后挂载 `SettingsPlugin` 并把 `SettingsPlugin::migrations()` 加入数据库迁移：

<!-- 不编译：本篇工程没有打开 settings 与 seaorm 特性；完整迁移见 crates/plugins/docs/SETTINGS.md -->
```rust,ignore
use kxed::plugins::seaorm::{MigrationLock, SeaOrmPlugin};
use kxed::plugins::settings::{SettingsGroup, SettingsPlugin};
use kxed::prelude::*;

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

let app = App::new()
    .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("app.migrations")))
    .plugin(SettingsPlugin::new());
```

首次读取时返回 `Default` 默认值和版本号 `0`；保存时如果别人刚好抢先改过导致版本号对不上，会返回 `409` `settings_version_conflict` 防止互相覆盖。多实例部署时每个实例默认每 `settings.refresh_interval`（`5s`）自动刷新一次最新值；配合 Fly 后台还能直接用 `SettingsPage` 生成可视化设置表单，详见 [settings README](../../crates/plugins/docs/SETTINGS.md#fly-设置页)。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 启动提示 `have no ConfigSection` 或 `read by plugins this App does not register` | 环境变量或 TOML 键名拼错，或写了某插件的配置但未注册该插件 | 修正键名拼写，补挂对应 `.plugin(..)`，或调 `App::uses_config::<C>()` 声明由业务自读 |
| 环境变量改了配置但未生效 | 把双下划线 `__` 写成了单下划线，或把 `RUST_LOG` 写进了 `.env` 文件 | 框架配置统一写 `KXED__段名__键名`；`RUST_LOG` 直接在终端或 systemd 环境变量中设置 |
| 编译提示 `takes a number literal` | `#[config(default = ..)]` 给数值或布尔字段加了字符串引号 | 去掉引号写成 `#[config(default = 50)]`，字符串字段才保留引号 |
| 执行 `config check` 卡住超时 | 在 `provide_with` 闭包内发起了阻塞网络请求 | `provide_with` 只构造客户端句柄，需要联网初始化的逻辑改放 `App::plugins_with` |

## 参考

- [配置参考](../CONFIGURATION.md)：全部框架与插件配置键及默认值
- [配置预检](../CONFIGURATION.md#配置预检)：`config check` 的完整检查规则
- [集群一致键](../CONFIGURATION.md#集群一致键)：多节点集群下必须保持一致的配置项
