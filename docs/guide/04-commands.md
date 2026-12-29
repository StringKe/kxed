# 运维命令

给应用添加 `orders charge create` 命令。用它提交一笔必定失败的模拟扣款，再从服务的死信队列查到这笔订单。

## 创建服务与自定义命令

常驻服务负责执行任务，命令进程只提交任务。两者要读写同一个 SQLite 文件。重试用完或遇到不可恢复错误的任务也保存在这个文件里，这类任务叫死信。用一个新目录练习，两个终端都进入这个目录并使用同一套环境变量。这样既能共用相对路径，又不会把旧任务混入结果。

新建 `Cargo.toml`。

```toml
[package]
name = "guide-commands"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

[dependencies]
kxed = { version = "0.0.19-alpha", features = ["task-sqlite"] }
```

新建 `src/orders.rs`。`ChargeOrder` 负责提交任务，`ChargeCard` 模拟扣款被拒。

```rust
use kxed::command::Record;
use kxed::prelude::*;

/// 扣款被拒时直接转入死信，等运维排查后重放。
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

/// 为一张订单提交扣款，交给常驻服务进程执行。
#[derive(Command)]
#[command(name = "orders charge create")]
pub(crate) struct ChargeOrder {
    /// 订单号
    order: u64,
}

impl Command for ChargeOrder {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        ctx.submit(ChargeCard { order: self.order }).await?;
        Ok(Record::new().field("order", self.order).into())
    }
}
```

新建 `src/main.rs`。`#[kxed::main]` 负责分发命令，`#[derive(Command)]` 自动注册子命令。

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

## 验证

终端一启动服务，保持运行。

```bash run
cargo run
```

终端二检查新建的队列。

```bash exec
cargo run -- task dead list
```

预期输出如下。

```text output
No dead letters.
```

提交订单 7。

```bash exec
cargo run -- orders charge create 7
```

预期输出如下。

```text output
order  7
```

`order  7` 表示任务已接纳。执行时，`ChargeCard::run` 固定返回冲突错误，示例不会向任何支付服务扣款。

服务处理完成后，再执行 `cargo run -- task dead list`。列表中应有 `ChargeCard` 的失败记录。若仍为空，用 `cargo run -- task list` 确认任务是否还在等待。检查两端的工作目录、环境和 `cargo run -- about --json` 中的 `task_storage`。两边都显示 `sqlite` 也要核对实际文件路径。

接入真实支付时，用订单号关联支付渠道记录。重放前先对账，避免把已成功的扣款再执行一遍。

## 给 AI 编程工具导出开发规则和应用清单

`ai create --stdout` 预览开发规则，`ai describe --json` 导出应用契约。检查清单里是否有 `ChargeCard`。

```bash exec
cargo run -- ai create --stdout | head -n 1
cargo run -- ai describe --json | grep -o '"ChargeCard"' | head -n 1
```

预期输出如下。

```text output
# AGENTS.md - kxed Application Guidelines
"ChargeCard"
```

## 写一条命令

按参数类型和副作用选择标注。

| 常见需求 | 怎么写 |
| --- | --- |
| 设置多级命令名 | 在结构体上标 `#[command(name = "orders charge create")]`，每段以小写字母开头，只用小写字母、数字和连字符。首段不能用 `serve` 或 `help` |
| 位置参数、开关与可选参数 | 普通字段是位置参数，`bool` 字段变成开关标志，`Option<T>` 可选，`Vec<T>` 允许重复传多次 |
| 选项名与范围限制 | 字段上标 `#[arg(long, short, default = .., range = 1..=256)]`。系统保留了 `json`、`color`、`env`、`config-dir`、`env-file`、`verbose`、`help`、`version` 和 `-v`、`-h`、`-V`，不能占用 |
| 修改或删除前弹确认提示 | 标 `#[command(destructive)]`，交互终端会询问确认，自动化脚本里传 `--force` 放行 |
| 只读配置、跳过插件 | 标 `#[command(offline)]`，默认命令会启动插件 |
| 支持传用户名或 `--id` 二选一 | 使用 `kxed::username_or_id_command!` 宏生成互斥参数 |
| 安全读取密码或密钥 | 调 `kxed::command::prompt_password(min_chars).await?` 在终端不回显读取，不要把密码放在命令行参数里 |
| 同时支持人类阅读与 `--json` | `run` 返回 `Record`、`Table` 或 `Output::value(&v)?`，加 `--json` 时会自动序列化为 JSON |

跨进程互斥可用 [Redis 与 `Cache::run_exclusive`](../../crates/plugins/docs/CACHE.md#redis-后端)。开启 `testing` 后，可用 `App::call(["orders", "charge", "create", "7"])` 测试命令。

参数之间有制约时写在字段上，解析阶段就会拒绝，命令体里不用再判断。下面这条命令要么给订单号，要么给 `--all`，两者不能同时给。

<!-- 不编译：摘自 ../../crates/kxed/tests/cli_exit.rs，只有参数声明 -->
```rust,ignore
#[derive(Command)]
#[command(name = "exit wipe", destructive)]
struct Wipe {
    #[arg(required_unless = "all", help = "Orders to wipe")]
    orders: Vec<u64>,
    #[arg(conflicts_with = "orders", help = "Wipe every order")]
    all: bool,
}
```

| 标注 | 作用 |
| --- | --- |
| `#[arg(conflicts_with = "字段名")]` | 两个参数不能同时给 |
| `#[arg(requires = "字段名")]` | 给了本参数就必须同时给另一个 |
| `#[arg(required_unless = "字段名")]` | 另一个没给时本参数必填。字段要是 `Option` 或 `Vec` |
| `#[arg(required)]` | 让 `Vec` 字段至少要有一个值 |
| `#[arg(value_name = "ID")]` | 改帮助里的占位名，缺省是大写字段名 |
| `#[command(long_about = "..")]` | `--help` 里的长说明，适合写执行顺序和后果 |

引号里写字段名，不写命令行上的长名。名字写错或指向自己时编译失败。

## 编写数据排查与修复命令

在 `src/orders.rs` 末尾追加两条命令：

```rust
/// 列出各任务的当前积压数量。
#[derive(Command)]
#[command(name = "orders backlog")]
pub(crate) struct OrdersBacklog;

impl Command for OrdersBacklog {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let mut table = kxed::command::Table::new(["name", "unfinished", "queued", "running"]).empty("No backlog.");
        for backlog in ctx.tasks()?.backlog().await.map_err(|error| AppErr::internal(error.to_string()))? {
            table.push((backlog.name, backlog.unfinished, backlog.queued, backlog.running));
        }
        Ok(table.into())
    }
}

/// 批量取消尚未开始执行的扣款任务。
#[derive(Command)]
#[command(name = "orders charge cancel", destructive)]
pub(crate) struct CancelCharges;

impl Command for CancelCharges {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let report = ctx.tasks()?.cancel_pending(Some("ChargeCard"), None, 1_000).await.map_err(|error| AppErr::internal(error.to_string()))?;
        Ok(Record::new().field("cancelled", report.cancelled).field("more", report.more).into())
    }
}
```

查看当前积压。如果要取消，先核对范围，`orders charge cancel` 一次最多取消 1,000 条等待中的扣款。

```bash exec
cargo run -- orders backlog
```

## 选择目标进程与配置

先用 `./app --config-dir ./config --env-file ./app.env --env production config check` 验证服务读取的目录和环境文件。示例路径要换成实际路径。`setup`、`install`、`service` 自带的 `--env-file` 用于生成服务配置，详见[参数位置](../reference/CONFIGURATION.md#来源与优先级)。

| 问题 | 先做的检查 |
| --- | --- |
| 命令能看到任务，服务却不领取 | 比较两边的数据库和队列，核对[进程角色](../reference/SPEC.md#103-配置派生能力)和暂停状态 |
| 路由表里有名称，端口却无法访问 | `./app routes --json` 列出声明。检查监听、Host、动态挂载项与插件，向真实地址请求一次 |
| 预排空后取消发布 | 在原进程尚未停机时执行 `./app drain --resume`，再用 `--status` 确认恢复。见[排空与恢复](../how-to/OPERATIONS.md#任务排空与恢复) |

## 命令进程里各能力的结局

命令退出后，只有写入共享存储的任务和数据会保留。消费者、调度器、集群和自动迁移由常驻服务启动。详见[命令进程](../reference/SPEC.md#21-命令进程)与[退出码](../reference/SPEC.md#命令的两档与退出码)。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 运行任何子命令都以退出码 `64` 报错 | `main` 入口误用了 `#[tokio::main]`，或子命令需要的插件/特性未启用 | 入口统一改用 `#[kxed::main]`，对照终端 `note:` 提示补开 `seaorm-migration` 等特性 |
| 脚本执行 `migrate down` 或 `cancel` 以 `64` 退出 | 标了 `destructive` 的破坏性命令在无交互终端下默认拦截 | 确认风险后在自动化脚本命令末尾加上 `--force` |
| 命令查不到常驻服务的任务或数据 | 执行子命令时的工作目录或 `KXED_ENV` 与服务进程不同，相对路径 SQLite 连到了空文件 | 切到服务所在目录并传一致的 `--env`，或把数据库 URL 改为绝对路径 |
| 在命令里调 `ctx.push` 或 `ctx.resident` 失败 | 单次运维命令进程不持有客户端长连接，也不加入集群 | 在命令中改为 `ctx.submit(task).await?` 入队，交由常驻服务进程执行推送 |

## 内建命令

用 `cargo run -- help` 查当前应用支持的命令，用 `cargo run -- help task dead retry` 查具体参数。带插件名的命令需要相应插件或 feature。

| 命令 | 用途 |
| --- | --- |
| `serve`、`about` | 启动服务、查看应用版本和已注册插件 |
| `ai describe`、`ai create`、`ai docs show`、`ai page plan`、`routes` | 导出契约、生成受管开发规则、检索同版文档、生成 Fly 页面计划、列出路由 |
| `config check`、`doctor` | 预检配置、诊断插件和依赖 |
| `drain`、`probe ready`、`probe live` | 排空任务、探测就绪和存活状态 |
| `config show`、`credentials show`、`credentials update` | 查看配置、解密或更新凭据。`credentials show` 会输出明文 |
| `event list`、`resident list` | 查事件订阅、房间声明 |
| `task list`、`task show`、`task cancel` | 查积压和任务状态、取消任务 |
| `task dead list`、`task dead retry`、`task dead purge` | 查询、重试或永久清理死信 |
| `task queue pause`、`task queue resume`、`task queue update`、`task queue list` | 暂停和恢复队列、调整和查看并发数 |
| `down`、`up` | 开启或关闭维护模式。共享存储下影响所有实例 |
| `cron list`、`cron run`、`stat` | 查定时计划、手动触发、查看运行统计 |
| `setup`、`install`、`uninstall` | 初始化、安装或卸载应用。可用 `--dry-run` 预览 |
| `service add`、`service update`、`service show` | 注册、更新或预览系统服务 |
| `service start`、`service stop`、`service restart`、`service enable`、`service disable` | 启停服务、设置开机自启 |
| `service status`、`service remove`、`service run`、`help` | 查看或移除服务、前台守护、查看帮助 |
| `migrate status`、`migrate up`、`migrate down`、`migrate reset`、`migrate refresh`、`migrate fresh` | SeaORM 迁移。需要 `seaorm-migration`，重建前请备份数据 |
| `db seed`、`db rekey`、`db session check` | SeaORM 初始化数据、轮换列密钥、预检会话 |
| `search status`、`search dead list`、`search dead retry`、`search relay run`、`search outbox list`、`search outbox purge` | 搜索同步、重试和积压清理 |
| `notify status`、`notify dead list`、`notify dead retry`、`notify dead purge` | 查看通知投递情况、重试或清理失败记录 |
| `feature enable`、`feature disable`、`feature reset` | `SettingsPlugin` 覆盖功能开关或恢复默认规则 |
| `auth session list`、`auth session revoke`、`auth session prune`、`session stat` | 查登录会话、撤销或清理会话、统计 Cookie 会话 |
| `i18n check`、`consensus status` | 检查翻译文件、查看共识状态 |
| `rollups status`、`rollups run`、`rollups worker run` | 查看汇总进度、计算增量、处理回填 |
| `rollups check`、`rollups refresh`、`rollups crash reset` | 检查漂移、安排重算、重置熔断 |
| `fly tenant create`、`fly user create`、`fly user show`、`fly user list` | 创建 Fly 租户与用户、查用户 |
| `fly user password`、`fly user disable`、`fly user enable`、`fly user delete` | 改密码、停用、启用或删除用户 |
| `fly member add`、`fly member update`、`fly member remove`、`fly member show`、`fly member list` | 管理 [Fly 成员](../../crates/livecell/docs/FLY.md#账户运维命令)。修改或移除时显式传 `--manager-role` 才检查最后一名管理员 |
| `fly totp import`、`fly totp reset`、`fly totp rekey` | 导入、重置或重新加密双因素认证密钥 |
| `rpc describe`、`rpc ts`、`rpc java`、`rpc php` | 导出接口定义、生成多语言客户端 |
| `rpc list`、`rpc plan`、`vite plugin` | 查询接口、检查运行位置、生成 Vite 插件 |
| `web-ssr check` | 静态扫描并离线冒烟校验 SSR 构建包；可用 `--request <json>` 提供 `url` 与 `context.plugins`，用 `--stack-limit <bytes>` 调大栈上限（详见 [Web SSR](../../crates/plugins/docs/WEB-SSR.md)） |
