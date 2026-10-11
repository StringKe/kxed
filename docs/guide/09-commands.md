# 运维命令

本篇用应用 binary 自带的 `task dead list` 查看死信，再写一条自己的命令 `orders charge <order>`。

应用 binary 不带参数或带 `serve` 时启动服务，带子命令时执行一条命令后退出。命令带着服务进程的同一份环境变量、在同一个工作目录下执行时，读到的是同一份配置和 Task 存储，`./app task dead list` 看到的就是服务进程留下的死信；systemd、容器与 Kubernetes 下的写法见 [执行运维命令](../../deploy/README.md#执行运维命令)。

## 写代码

新建 `Cargo.toml`：

```toml
[package]
name = "guide-commands"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

新建 `src/orders.rs`：

```rust
use kxed::command::Record;
use kxed::prelude::*;

/// 扣款被拒时直接进死信，等运维重放。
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

/// 为一张订单提交扣款，由服务进程执行。
#[derive(Command)]
#[command(name = "orders charge")]
pub(crate) struct ChargeOrder {
    /// 订单号
    order: u64,
}

impl Command for ChargeOrder {
    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        ctx.submit(ChargeCard { order: self.order }).await?;
        Ok(Record::new().field("order", self.order).into())
    }
}
```

`src/main.rs`：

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

`main` 里没有命令行分支：`#[kxed::main]` 记下命令行，`run()` 决定启动服务还是执行命令。`#[derive(Command)]` 经 inventory 登记，编进 binary 就出现在 `./app --help` 里。

## 验证

先启动服务进程，后面提交的扣款由它执行：

```bash run
cargo run
```

另开一个终端，在同一个工程目录下执行命令。服务进程刚启动时没有死信：

```bash exec
cargo run -- task dead list
```

预期输出：

```text output
No dead letters.
```

自己的命令在另一个进程里提交扣款，由服务进程执行：

```bash exec
cargo run -- orders charge 7
```

预期输出：

```text output
order  7
```

服务进程把这笔扣款放进死信之后，`cargo run -- task dead list` 列出它，`cargo run -- task dead retry --all --name ChargeCard` 把它重放成新 Task。

## 内建命令

| 命令 | 作用 |
|---|---|
| `serve` | 启动服务，与不带子命令相同 |
| `about` | 版本、编入的 feature、已注册的 plugin、Task 存储后端（存储不会打开时是 `not opened`）与监听地址 |
| `routes [--path <prefix>]` | 应用、已有实例的 plugin 与 kxed 的 HTTP 和 WebSocket 路由，以及各自所在的监听；`Router::group` 里的路由逐条列出，kind 为 `mount` 的行是一个 axum Router 或静态目录，其下的路由不展开，path 为 `*` 的 mount 来自 `map_axum`、`merge_axum`、`fallback` 或 `App::axum_router`；`--path` 同时保留可能包含该路径的 mount 行。没展开的 mount 列在表后的 note 与 `--json` 的 `unexpanded_mounts` 里，`App::plugins_with` 构造的 plugin 没有实例，名字列在 note 与 `unlisted_plugins` 里 |
| `config check` | 按 serve 会用的配置预检，通过退出 0、失败退出 78，见 [配置预检](../CONFIGURATION.md#配置预检) |
| `config show [<namespace>] [--all]` | 生效的配置值，参数可以是 namespace 或键前缀，secret 显示为 `<redacted>` |
| `event list` | 声明的事件与订阅者，以及各订阅的投递方式 |
| `resident list` | 声明的 Resident、各自处理的消息与容量参数 |
| `task list [--name <task>]` | 按声明汇总共享存储里的积压；存储里有、binary 里没有声明的名字标为 `undeclared` |
| `task show <id>`、`task cancel <id>` | 按 id 查看与取消 Task |
| `task dead list [--name <task>] [--limit <n>] [--after <cursor>] [--all]` | 列出死信，每页 1 到 256 条；`--all` 一次至多读 10000 行，没读完时结果带 `next`，用 `--all --after <next>` 续读 |
| `task dead retry <id>…`、`task dead retry --all [--name <task>] [--after <cursor>]` | 重放死信，id 与 `--all` 二选一；输出 `old_id`、`new_id`、`error`，`--json` 是 `{items, next}`；`--all` 一次至多处理 10000 条，没处理完时带 `next`，用 `--all --after <next>` 接着跑；有一条没能重放时已重放的照常列出，命令以 1 退出；被存储错误打断时先输出已重放的行，再报错并按该错误退出（存储不可用是 69） |
| `task dead purge <id>…`、`task dead purge --all [--name <task>]` | 清除死信，id 与 `--all` 二选一；破坏性命令；`--all` 逐页清到底，输出 `purged`；被存储错误打断时先输出已清除的条数，再报错并按该错误退出 |
| `cron list [--task <name>]`、`cron run <name>` | 列出计划与下次触发时刻；`cron run` 立即提交一次，不推进游标 |
| `stat` | Task 存储的统计：积压、死信与 Cron 三段各自读取，某一段失败时其余段照常输出，命令以 1 退出，原因在 stderr 的 `note:` 行，`--json` 下在 `errors` 数组。Redis 存储下积压与死信的普查逐条读记录，耗时随记录数增长，受 `tasks.storage.startup_timeout`（缺省 10s）约束 |
| `stat --remote [<host:port>]…` | 读运行中进程 management 端口的 `/stat`，可写多次，不带值时取本机的服务进程；每节点一行，`--json` 是 `{nodes, total}` |
| `stat --remote <host:port> --cluster` | 由这一个节点经集群收集全部成员的快照；`--cluster` 必须与 `--remote` 一起用，且 `--remote` 只能解析出一个地址 |
| `help [<command>]` | 帮助 |

选入的 plugin 各自带命令，只在对应 plugin 注册时出现；执行一条 plugin 没注册的命令时，错误会指出它属于哪个 plugin。参数与选项看 `./app help <command>`：

| 命令 | plugin | 作用 |
|---|---|---|
| `migrate status`、`migrate up`、`migrate down` | `SeaOrmPlugin`，另需 `seaorm-migration` feature | 列出迁移与状态，应用待执行的迁移，回滚最近应用的迁移；`migrate down` 是破坏性命令 |
| `search status` | `SearchPlugin` | 各索引的同步积压、死信与最近一次导入 |
| `search dead list`、`search dead retry` | `SearchPlugin` | 列出一个索引里自动重试已放弃的变更，把它们放回 outbox 重新同步 |
| `search relay run` | `SearchPlugin` | 领取并处理一批 outbox 变更 |
| `auth sessions`、`auth revoke`、`auth prune` | `AuthPlugin` | 列出一个主体仍有效的 token 与 session，撤销它们，删除过期记录；`auth revoke` 是破坏性命令 |
| `session stat` | `SessionPlugin` | session 后端与未过期的 session 数 |
| `fly tenant create`、`fly user create` | `FlyAccountPlugin` | 建租户，建账户（密码在终端上不回显地提示输入，没有终端时取 stdin 的第一行） |
| `fly user show`、`fly user list` | `FlyAccountPlugin` | 按用户名查看账户（输出的 `user` 是 `auth sessions`、`auth revoke` 的 subject），按 id 分页列出账户 |
| `fly user password`、`fly user disable`、`fly user enable` | `FlyAccountPlugin` | 不校验当前密码重置密码，停用账户，重新启用；前两条是破坏性命令 |
| `fly member add`、`fly member remove`、`fly member show` | `FlyAccountPlugin` | 把账户加入租户、移出租户、查看角色；`fly member remove` 是破坏性命令 |
| `fly totp import`、`fly totp reset` | `FlyAccountPlugin` | 导入旧系统已绑定的 TOTP 密钥（base32），清除丢失的第二因素；`fly totp reset` 是破坏性命令 |

两张表由 `docs-check` 按代码里的命令声明逐条核对。

全局选项对每条命令都有效：`--json` 让结果输出成一份 JSON 文档，`--env <name>` 切换环境，`--color <auto|always|never>` 控制颜色，`-v` 打开 info 日志，`-vv` 再打开 debug 日志；日志与错误写 stderr，stdout 只有结果。名字写错的过滤条件（`task list --name`、`task dead list/retry/purge --name`、`cron list --task`、`config show`）以 64 退出并列出可选名字，不输出空表。

## 写一条命令

- `#[command(name = "orders charge")]` 是命令路径，每段小写 kebab-case，首段不能是 `serve` 或 `help`。plugin 的命令另写 `plugin = P`，只在 `P` 注册时出现。
- 保留名只约束选项：长名不能是 `json`、`color`、`env`、`verbose`、`help`、`version`，短名不能是 `-v`、`-h`、`-V`，破坏性命令另保留 `--force`；位置参数的字段名不受限。
- 类型 rustdoc 的第一段是 `--help` 里的说明，字段 rustdoc 是参数说明；`#[command(about = "..", long_about = "..")]` 与 `#[arg(help = "..")]` 覆盖 rustdoc。`kxed::command_group!("orders", "订单运维")` 给 `orders` 这个组写一行说明。
- 没有 `long`、`short` 的字段是位置参数，`bool` 是 flag，`Option<T>` 可省，`Vec<T>` 可重复；`#[arg(long, short, default = 64)]` 写选项。字段类型要实现 `FromStr`，解析失败时以 64 退出并报出参数名。
- `#[arg]` 还接受 `range = 1..=256`（端点是数字字面量，只有下限时写半开的 `range = 1..`；范围进帮助文本，范围外的值在解析时以 64 拒绝）、`value_name = "N"`（帮助里的占位名）、`required`（`Vec<T>` 至少给一个）、`conflicts_with = "field"` 与 `requires = "field"`（写另一个字段名）、`required_unless = "all"`（所列参数一个都没给时本参数必填，表达「id 或 `--all`」这类二选一，写在 `Option` 或 `Vec` 字段上，缺参数在确认提示之前以 64 报出）。
- `#[command(offline)]` 的命令只读配置、不启动 plugin，命令体里只有 `ctx.config` 与 `ctx.environment` 可用；缺省的启动档命令按下一节启动全部 plugin。`#[command(destructive)]` 的命令在终端上确认一次（提示带环境名与完整命令行，答否时以 1 退出），非终端要带 `--force`。
- `run` 返回 `Output`：`Table`、`Record`（两者与 `Cell` 从 `kxed::command` 引入）、`Output::value(&serializable)` 或 `Output::text`，`--json` 时框架输出 JSON。表格行写元组 `table.push((order.id, order.name, order.total))`，各格经 `Into<Cell>`，只实现 `Display` 的值写 `Cell::display(value)`。结果只有一两个值时用 `Record`，`--json` 下是带键的对象；`Output::text` 在 `--json` 下只是一个 JSON 字符串，留给结果本身就是一个要被 shell 原样接走的值的命令（`token="$(./app token ..)"`）。部分成功时返回 `output.failed()`，结果照常输出，命令以 1 退出。
- 返回 `AppErr` 时退出码按错误决定，`usage_error(..)`（在 prelude 里）以 64 退出。命令体里直接用 `?`：`AppErr::internal(..)`、`String`、`io::Error` 与 `ctx.config::<T>()?` 的原因显示在 `error:` 行，不必为了让运维看到原因再包一层。

测试里用 `testing` feature 的 `App::call(["orders", "charge", "7"])` 执行命令，得到退出码、stdout 与 stderr。

## 命令进程里各能力的结局

`App::plugins_with` 的闭包在服务进程与每条启动档命令里都执行，离线命令不执行；闭包里只连库与构造，迁移交给 `SeaOrmPlugin::from_connection(db).migrate::<Migrator>(lock)`，初始数据写成迁移或运维命令，见 [Fly 教程的接线](../FLY-GUIDE.md#接线)。

启动档命令在 App 的同一份配置上关掉 Task 执行、Cron 扫描、Resident 托管与公开连接，不加入集群，监听只开在回环的随机端口，`App::cron` 的声明不排程。命令体拿到 `AppCtx`，从中取 `TaskService` 等 state；返回后进程停机，执行中按 Ctrl-C 也会停机并以 130 退出。

应用注册的 plugin 照常启动，带后台工作的 plugin 用 `CommandProcess::active(&ctx.app_state())` 判断自己在命令进程里：SeaORM 不自动迁移，Search 不启动同步 relay。Livecell 不建转发器，`livecell.forward.enabled` 的取值不参与判定，服务进程配置里写了 `true` 也不影响命令。

写共享存储的能力有效，依赖在线连接或集群视图的出站调用被拒绝，在线查询只看到命令进程自己：

| 调用 | 结局 |
|---|---|
| `ctx.submit(task)`、`TaskService` 的死信与 Cron 管理 | 有效：写进 `tasks.storage.url` 的共享存储，由服务进程执行 |
| `ctx.emit(event)` | durable 订阅者各得到一条持久 Task，由服务进程执行；缺省与 `every_process` 订阅者只在命令进程本机执行，不到服务进程 |
| `ctx.push(uid, event)` | 拒绝：`Rejected(Reject::Closed)`，503、code `closed`，命令以 69 退出；命令进程没有任何连接 |
| `ctx.broadcast(topic, event)` | 拒绝：`Rejected(Reject::Closed)`，同上 |
| `ctx.resident::<R>(id)` 的 `call` 与 `notify` | 拒绝：立即返回 `ResidentCallError::Closed`（code `resident_closed`，69），不等重试；命令进程不承载 Resident 也不在集群里 |
| `#[dispatch]` 函数 | 拒绝：`DispatchError::NoExecutor`（code `dispatch_no_executor`，69），不在命令进程自己的状态上执行函数体 |
| `is_online`、`online_count`、`topic_members` | 空视图：`false`、0 与空列表 |

这四种调用被拒时 stderr 另有一行 note 说明是命令进程拒绝了它们；要通知在线用户或改服务进程里的状态，提交一个 Task，在它的 `run` 里做，由服务进程执行。

读写进程内存储的命令以 69 拒绝，读命令也不输出空结果：命令进程没有与服务进程共享的 Task 存储时（应用没有 Task 声明与 durable 订阅者因而存储没有打开，TaskPlugin 的内存模式，或 `tasks.storage.url` 是内存 SQLite）`task`、`cron` 命令与本机 `stat` 拒绝，`auth` 与 `session` 命令在进程内 store 上同样拒绝。

`database.url` 是内存 SQLite 时 `migrate`、`search` 与 `fly` 命令同样以 69 拒绝（`fly` 的判定在开了 `livecell-fly-seaorm` 时生效）。应用自己读写数据库的命令在开头写 `DatabaseCapability::require_shared(&ctx)?` 得到同一个结论。

缺省的 SQLite 文件按工作目录解析，换一个目录执行命令会新建一份空库，这时 stderr 有一条带文件绝对路径的警告，改法见[排查](troubleshooting.md)。

## 退出码

0 成功，1 命令返回的其他错误，64 用法错误，69 存储或远程节点不可用，70 命令冲突或 panic，78 配置错误，130 被信号中止。完整定义见 [SPEC 第 2 节](../SPEC.md#2-应用依赖和入口)。

## 参考

- [task-queues 示例的死信运维](../../examples/task-queues/README.md#死信运维)：`task dead` 与 `cron list` 的完整流程，带测试
- [plugin-stack 示例](../../examples/plugin-stack/README.md)：plugin 组合下的应用命令 `notes touch`
- [死信、优先级与队列](04-tasks.md#死信优先级与队列)
