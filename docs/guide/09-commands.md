# 运维命令

本篇用应用 binary 自带的 `task dead list` 查看死信，再写一条自己的命令 `orders charge create <order>`。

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

`main` 里没有命令行分支：`#[kxed::main]` 记下命令行，`run()` 决定启动服务还是执行命令。`main` 换成别的写法（例如 `#[tokio::main]`）时命令不会分发，`./app task list` 不启动服务，在 stderr 说明要写 `#[kxed::main]` 并以 64 退出。`#[derive(Command)]` 经 inventory 登记，编进 binary 就出现在 `./app --help` 里。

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
cargo run -- orders charge create 7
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
| `routes [--path <prefix>]` | 应用、已有实例的 plugin 与 kxed 的 HTTP 和 WebSocket 路由，以及各自所在的监听；name 列是 `MethodRoute::name` 登记的路由名，`kxed::grpc::GrpcRoutes` 挂入的每个 gRPC service 是一行 kind 为 `grpc` 的 `/<package.Service>/*`；`Router::group` 里的路由逐条列出，kind 为 `mount` 的行是一个 axum Router 或静态目录，其下的路由不展开，path 为 `*` 的 mount 来自 `map_axum`、`merge_axum`、`fallback` 或 `App::axum_router`；`--path` 同时保留可能包含该路径的 mount 行。没展开的 mount 列在表后的 note 与 `--json` 的 `unexpanded_mounts` 里，`App::plugins_with` 构造的 plugin 没有实例，名字列在 note 与 `unlisted_plugins` 里 |
| `config check` | 按 serve 会用的配置预检，通过退出 0、失败退出 78，见 [配置预检](../CONFIGURATION.md#配置预检) |
| `doctor` | 依赖自检：以启动档命令进程启动全部 plugin，再把每个 `App::health_check` 各跑一次（单次受 `health_checks.timeout` 约束），每个 plugin 与检查一行 PASS 或 FAIL，FAIL 行的 reason 去掉连接串凭据与配置里的 secret 值；全部 PASS 退出 0，否则退出 69。plugin 连不上依赖时启动停在它那里，它那一行 FAIL，没轮到的 plugin 与检查记 UNKNOWN 并写明停在哪里；配置错误不进表，照常按配置错误退出，见 [配置预检](../CONFIGURATION.md#配置预检)。`--json` 是 `{status, checks}`，`checks` 每项有 `name`、`kind`（`plugin` 或 `health_check`）、`status` 与 `reason` |
| `config show [<namespace>] [--all]` | 生效的配置值，参数可以是 namespace 或键前缀，secret 与加密配置文件写出的键显示为 `<redacted>` |
| `credentials show` | 用 `KXED_CREDENTIALS_KEY` 解密当前环境的 `config/credentials/<env>.toml.enc`，把明文 TOML 逐字节写到 stdout（不做控制字符清理），输出含 secret；文件不存在或解不开时按配置错误退出，见 [加密配置文件](../CONFIGURATION.md#加密配置文件) |
| `credentials update [--rekey]` | 从 stdin 读整份 TOML，校验后加密替换当前环境的加密配置文件，不写明文临时文件；已有文件用当前密钥解不开时按配置错误拒绝、原文件不变，换密钥时带 `--rekey`；stdin 是终端或为空时按用法错误拒绝，不是 TOML 时按配置错误拒绝、原文件不变 |
| `event list` | 声明的事件与订阅者，以及各订阅的投递方式 |
| `resident list` | 声明的 Resident、各自处理的消息与容量参数 |
| `task list [--name <task>]` | 按声明汇总共享存储里的积压；存储里有、binary 里没有声明的名字标为 `undeclared` |
| `task list --name <task> --max <COUNT>` | 积压阈值检查：照常输出这一个声明的积压，`unfinished` 大于 COUNT 时以 1 退出，否则 0，交给定时任务或监控脚本按退出码告警 |
| `task show <task>`、`task cancel <task>` | 按 Task id 查看与取消 Task；`task cancel` 是破坏性命令，非终端时带 `--force` |
| `task cancel --all [--name <task>] [--queue <queue>]` | 取消还没开始执行（`scheduled` 与 `queued`）的 Task，与 id 二选一；`--name` 接受声明名、别名与存储里的遗留名，`--queue` 取该队列的声明，两者同给取交集；执行中的 Task 与 Map、MapReduce 的 child 不受影响；一次至多 10000 条，输出 `cancelled` 与 `more`，`more` 为 `true` 时重跑同一条命令接着取消 |
| `task list --foreign-format`、`task cancel --foreign-format` | 列出与批量取消本 binary 读不懂信封格式的未结束记录，没有本版本的进程会执行它们；`task cancel` 是破坏性命令，非终端时带 `--force`，见 [SPEC 第 7.7 节](../SPEC.md#77-n1n1fabric-adapter-和-durability) |
| `task dead list [--name <task>] [--limit <n>] [--after <cursor>] [--all]` | 列出死信；`--all` 一次至多读 10000 行，没读完时结果带 `next`，用 `--all --after <next>` 续读 |
| `task dead retry <id>…`、`task dead retry --all [--name <task>] [--after <cursor>]` | 重放死信，id 与 `--all` 二选一；输出 `old_id`、`new_id`、`error` 与重投成功的行数 `retried`，`--json` 是 `{items, next, retried}`；`--all` 一次至多处理 10000 条，没处理完时带 `next`，用 `--all --after <next>` 接着跑；有一条没能重放时已重放的照常列出，命令以 1 退出；被存储错误打断时先输出已重放的行，再报错并按该错误退出（存储不可用是 69） |
| `task dead purge <id>…`、`task dead purge --all [--name <task>]` | 清除死信，id 与 `--all` 二选一；破坏性命令；`--all` 一次至多清 10000 条，输出 `purged` 与 `more`，`more` 为 `true` 时重跑同一条命令接着清；被存储错误打断时先输出已清除的条数，再报错并按该错误退出 |
| `task queue pause <queue> [--for <duration>]` | 暂停一个队列，各进程在一个轮询间隔内停止领取与开始执行它的 Task，在执行的照常完成；`--for` 写 `90s`、`10m`、`2h30m`，到期自动恢复 |
| `task queue resume <queue>` | 恢复一个暂停的队列 |
| `task queue update <queue> --concurrency <n>`、`task queue update <queue> --reset-concurrency` | 把一个队列在每个进程上的并发覆盖成 `n`（1 到 `tasks.concurrency`），一个轮询间隔内对共用 Task 存储的全部进程生效；`--reset-concurrency` 撤销覆盖，回到 `tasks.queues` 或声明给出的并发；越界取值以 64 退出 |
| `task queue list` | 列出队列的暂停状态、到期时刻与并发；`configured`、`consume`、`running` 描述执行命令的进程 |
| `down [--retry <secs>] [--secret \| --secret-stdin] [--message <text>]` | 进入维护：共用 Task 存储（没有打开 Task 存储时是同一 SQL 业务库 `database.url`，也没有业务库时是本机同一工作目录，此时多进程配置下拒绝执行）的全部服务进程在一个 `tasks.storage.poll_interval`（缺省 100ms；状态在业务库时是 1s）内对业务路由与 WebSocket upgrade 回 503（code `maintenance`，`Retry-After` 缺省 60）；运维端点照常，`/readyz` 保持 200，已建立的 WebSocket 不断开，Task 与 Cron 照常；`--secret` 生成随机放行口令、只在输出里给出一次放行路径，`--secret-stdin` 改为读入自选口令（终端上不回显，否则取 stdin 第一行，32 到 128 个 `A-Z a-z 0-9 - _` 字符），浏览器打开 `/_kxed/maintenance/<secret>` 后带 cookie 放行；破坏性命令 |
| `up` | 结束维护 |
| `cron list [--task <name>] [--limit <n>] [--after <id>]`、`cron run <schedule>` | 按计划 id 分页列出计划与下次触发时刻，`status` 是 `undeclared` 的计划属于本 binary 已经没有声明的 Task，`--json` 是 `{items, next}`；`--task` 接受声明名、别名（按别名存下的计划也列出，task 列写主名）与遗留计划存下的名字；`cron run` 的实参是计划 id、`<task>/<name>` 或计划名，立即提交一次，不推进游标，`<task>` 也可以是遗留名，裸计划名只在有声明的计划里找 |
| `stat` | Task 存储的统计：积压、死信与 Cron 三段各自读取，某一段失败时其余段照常输出，命令以 1 退出，原因在 stderr 的 `note:` 行，`--json` 下在 `errors` 数组。Redis 存储下积压与死信的普查逐条读记录，耗时随记录数增长，受 `tasks.storage.startup_timeout`（缺省 10s）约束 |
| `stat --remote [<host:port>]…` | 读运行中进程 management 端口的 `/stat`，可写多次，不带值时取本机的服务进程；每节点一行，`--json` 是 `{nodes, total}`；汇总列与 `total` 的键是快照段名加字段名，如 `connections_in_flight`、`task_queue_depth`，节点数是 `node_count` |
| `stat --remote <host:port> --cluster` | 由这一个节点经集群收集全部成员的快照；`--cluster` 必须与 `--remote` 一起用，且 `--remote` 只能解析出一个地址 |
| `help [<command>]` | 帮助 |

`down` 与 `up` 的输出带 `scope`：`shared` 表示写进了共享 Task 存储或业务库，共用它的全部进程跟随；`local` 表示写进了 `file` 字段给出的本机文件，文本模式另在 stderr 写一行 `note:` 说明只作用于本机。

没有 Task 声明与 durable 订阅的应用不把业务库当 Task 存储打开。`database.url` 是 SQL 业务库时，维护状态写进它的共享控制表 `kxed_task_control`，不建 Task 表。两者都没有时，`down` 写工作目录下的 `kxed-maintenance` 文件，删掉它等同 `up`，只有同一台机器、同一工作目录的进程读到它。

配置按多进程写时（`fabric.seeds` 非空，或 `fabric.placement.expected_nodes`、`quorum` 大于 1）而只有本机文件可写，`down` 与 `up` 以 69 拒绝执行、不写文件，stderr 给出改法：每个进程写同一个共享的 `database.url`（PostgreSQL、MySQL、TiDB），或 `tasks.storage.url`（另可用 Redis、Valkey）。`tasks.storage.url` 显式写成内存 SQLite 时维护状态只在本进程，`down` 与 `up` 同样拒绝执行。

选入的 plugin 各自带命令，只在对应 plugin 注册时出现；执行一条 plugin 没注册的命令时，错误会指出它属于哪个 plugin。参数与选项看 `./app help <command>`：

| 命令 | plugin | 作用 |
|---|---|---|
| `migrate status`、`migrate up`、`migrate down`、`migrate reset`、`migrate refresh`、`migrate fresh` | `SeaOrmPlugin`，另需 `seaorm-migration` feature | 列出迁移与状态，应用待执行的迁移，回滚最近应用的迁移，回滚全部，回滚全部后重新应用，删掉业务表后重新应用；后四条是破坏性命令，`down`、`reset` 与 `refresh` 只回滚实现了 `down` 的迁移，`fresh` 不动 `kxed_` 前缀的框架表，`refresh` 与 `fresh` 带 `--seed` 时接着执行 seeder |
| `db seed` | `SeaOrmPlugin` | 按登记顺序执行 `SeaOrmPlugin::seed` 登记的 seeder，`--class <NAME>` 只执行一个；破坏性命令，任一 seeder 失败时这次运行写的数据回滚 |
| `db rekey` | `SeaOrmPlugin` | 轮换 `app.key` 后把 `<ENTITY>` 表 `<COLUMN>` 列里只有旧密钥解得开的 `Encrypted` 值按当前密钥重新加密，`--purpose` 缺省 `<ENTITY>.<COLUMN>`，`--key` 是分页用的主键列、缺省 `id`；破坏性命令，输出 `rekeyed` 与 `unreadable`，重跑不再改写，`unreadable 0` 之后才删旧 key |
| `search status` | `SearchPlugin` | 各索引的同步积压、死信与最近一次导入 |
| `search dead list`、`search dead retry` | `SearchPlugin` | 按 id 分页列出一个索引里自动重试已放弃的变更（`--json` 是 `{items, next}`）；`search dead retry <index> <id>...` 或 `search dead retry <index> --all [--after <id>]` 把它们放回 outbox 重新同步，输出 `{index, retried, next}`；`--all` 一次至多 10000 条，结果的 `next` 非空时用 `--all --after <next>` 续接 |
| `search relay run` | `SearchPlugin` | 领取并处理一批 outbox 变更 |
| `search outbox list`、`search outbox purge` | `SearchPlugin` | 列出 outbox 与死信表里出现过的每个索引名，带 `registered`、`pending`、`oldest_pending` 与 `dead_letters`；`search outbox purge <index>` 删除本 binary 没有登记的索引名（如改名前的旧名字）下的 outbox 行与死信，输出 `{index, outbox, dead_letters}`，登记中的索引以用法错误拒绝；破坏性命令，旧版本进程全部停止后再执行，步骤见 [SYNC.md 的改字段类型](../../plugins/search/SYNC.md#改字段类型) |
| `notify status` | `NotifyPlugin` | 各通道的待推送行数、最早一条的等待秒数与死信数 |
| `notify dead list`、`notify dead retry`、`notify dead purge` | `NotifyPlugin` | 按 id 分页列出放弃自动重试的推送（`--channel`、`--limit`、`--after`）；`notify dead retry <id>...` 或 `--all [--channel <name>] [--after <id>]` 把它们放回 outbox 重新投递，通知 id 不变，输出 `{retried, next}`；`--all` 一次至多 10000 条，结果带 `next` 时用 `--all --after <next>` 续接；`notify dead purge <id>...` 或 `--all [--channel <name>]` 删除死信（破坏性），输出 `{purged, more}`，`more` 为 true 时重跑同一条命令；到期死信由 relay 按 `notify.dead_letter_retention` 自动删除 |
| `notify recipient update` | `NotifyPlugin` | `--guard <name>` 把站内信、outbox 与死信里连接 uid 带 guard 之前写下的用户行改写成 `<guard>:<subject>`，输出 `{updated, more}`；一次至多 10000 行，`more` 为 true 时重跑同一条命令，改写过的行不再匹配，滚动发布后再跑一次即可，时机见 [UPGRADING 的 connection-uid-guard](../UPGRADING.md#connection-uid-guard) |
| `feature enable`、`feature disable` | `FeaturesPlugin` | `<FEATURE> [--scope <SCOPE>]` 把声明过的开关对一个 scope（不带 `--scope` 时对全部 scope）强制打开或关闭，输出 `{feature, scope, active}`；服务进程在 `features.refresh_interval` 内读到，判定顺序见 [features README](../../plugins/features/README.md#覆盖与命令) |
| `feature reset` | `FeaturesPlugin` | `<FEATURE> [--scope <SCOPE>]` 删除这个 scope 的覆盖（不带 `--scope` 时只删全局覆盖，各 scope 的覆盖仍然生效），回到代码声明的放量，输出 `{feature, scope, removed}`；破坏性命令 |
| `auth session list`、`auth session revoke`、`auth session prune` | `AuthPlugin` | 列出一个主体仍有效的 token 与 session，撤销它们，删除过期记录；`auth session revoke` 是破坏性命令；`auth session prune` 一次至多清 10000 条，输出 `pruned` 与 `more`，`more` 为 `true` 表示停在上界、可能还有，重跑同一条命令接着清 |
| `auth user show`、`auth user list` | `AuthPlugin::with_accounts()` | 按规整后的用户名（NFKC、大小写与首尾空白不影响）或 `--id <ID>` 查看 `kxed_users` 账户，按 id 分页列出账户；输出的 `user` 是 `auth session list`、`auth session revoke` 的 subject，也是其余 `auth user`、`auth totp reset` 命令 `--id` 的值，按用户名查不到的旧行用它定位 |
| `auth user create` | `AuthPlugin::with_accounts()` | 建账户，关了注册入口的应用用它建第一个账户；用户名被占用时在提示密码之前以 409 拒绝，密码在终端上不回显地输入两次，没有终端时取 stdin 的第一行 |
| `auth user password`、`auth user disable`、`auth user enable`、`auth user delete` | `AuthPlugin::with_accounts()` | 不校验当前密码重置密码（终端上先确认，输入方式同 `auth user create`，脚本里带 `--force`），停用账户，重新启用，删除账户与它的恢复码（用户名随即可以重新注册；应用自己的表经外键引用这个账户时以 409 `account_referenced` 拒绝，先删那些行）；账户用用户名或 `--id <ID>` 指定，除 `enable` 外都是破坏性命令，账户已签出的 token 与 session 随之失效 |
| `auth totp reset` | `AuthPlugin::with_accounts()` | 为丢失验证器的账户清除两步验证：删 TOTP 密钥与恢复码并换安全戳，账户用用户名或 `--id <ID>` 指定；破坏性命令 |
| `auth totp rekey` | `AuthPlugin::with_accounts()` | 换 `app.key` 后把旧 key 加密的 TOTP 密钥按当前 key 重新加密，可重复运行；删旧 key 前运行，输出 `unreadable 0` 后再删，`unreadable` 计到的账户用 `auth totp reset` 清除 |
| `session stat` | `SessionPlugin` | session 后端与未过期的 session 数 |
| `fly tenant create`、`fly user create` | `FlyAccountPlugin` | 建租户（输出 `tenant`、`name` 与这次是否新建的 `created`），建账户（密码在终端上不回显地提示输入，没有终端时取 stdin 的第一行；提示读 stdin、写 stderr，不要求控制终端） |
| `fly user show`、`fly user list` | `FlyAccountPlugin` | 按用户名或 `--id` 查看账户（用户名经 NFKC、转小写、去首尾空白后匹配，输出的 `user` 是 `auth session list`、`auth session revoke` 的 subject），按 id 分页列出账户（`--prefix <text>` 只列用户名以它开头的），结果带 `next` 时把它传给 `--after` |
| `fly user password`、`fly user disable`、`fly user enable`、`fly user delete` | `FlyAccountPlugin` | 不校验当前密码重置密码，停用账户，重新启用，删除账户连同成员关系与两步验证（用户名随即可以重新开户，应用自己表里引用账户 id 的行不动，经外键引用时什么都不删、报 `account_referenced`，先删引用行）；账户用用户名或 `fly user list` 给出的 `--id <ID>` 指定；除 `enable` 外都是破坏性命令 |
| `fly member add`、`fly member update`、`fly member remove`、`fly member show` | `FlyAccountPlugin` | 把账户加入已存在的租户、改成员角色、移出租户、查看角色；参数是租户在前、账户在后，`add` 与 `update` 的角色写成 `--role <ROLE>`，登记了 `with_roles::<R>()` 时只收 `R` 里的角色（运维租户另收运维角色），结果里这次是否写入分别是 `added` 与 `updated`；`update` 与 `remove` 不让租户失去最后一个管理员，管理员角色缺省取应用经 `with_roles::<R>()` 登记的 `TenantRoles`，`--manager-role <ROLE>` 覆盖它，有意清空时改写 `--allow-no-manager`；账户用用户名或 `--id <ID>` 指定；`fly member remove` 是破坏性命令 |
| `fly member list` | `FlyAccountPlugin` | 按账户 id 分页列出一个租户的成员与角色，结果带 `next` 时把它传给 `--after`；租户不存在时报错（code `fly_tenant_not_found`），不输出空表 |
| `fly totp import`、`fly totp reset` | `FlyAccountPlugin` | 导入旧系统已绑定的 TOTP 密钥（base32），为丢失验证器的账户清除两步验证；账户用用户名或 `--id <ID>` 指定；两条都是破坏性命令 |
| `fly totp rekey` | `FlyAccountPlugin` | 换 TOTP 加密密钥后，把旧 key 加密的已存密钥按当前 key 重新加密，输出 `unreadable 0` 后可以删旧 key |

两张表由 `docs-check` 按代码里的命令声明逐条核对。

全局选项对每条命令都有效：`--json` 让结果输出成一份 JSON 文档，`--env <name>` 切换环境，`--color <auto|always|never>` 控制颜色，`-v` 打开 info 日志，`-vv` 再打开 debug 日志；日志与错误写 stderr，stdout 只有结果。

`--env`、`-v` 与 `-vv` 对 `serve` 同样生效，`-v` 盖过 `RUST_LOG`；`--json` 与 `--color` 只作用于命令的结果，用在 `serve` 上以 64 退出。

名字写错的过滤条件（`task list --name`、`task cancel --all` 的 `--name` 与 `--queue`、`task dead list/retry/purge --name`、`task queue pause/resume/update` 的队列名、`cron list --task`、`config show`、`auth session list/revoke/prune --guard`）以 64 退出并列出可选名字，不输出空表；存储里确有记录的遗留名不算写错。

列表类分页命令的 `--limit` 都是缺省 64、最多 256；结果带 `next` 时把它传给 `--after`，没有 `next` 就是读完了。

## 写一条命令

- `#[command(name = "orders charge create")]` 是命令路径，每段小写 kebab-case，首段不能是 `serve` 或 `help`。plugin 的命令另写 `owners = [P]`（与 `#[config(owners = [P])]` 同一写法，可列多个），只在其中一个注册时出现。
- 保留名只约束选项：长名不能是 `json`、`color`、`env`、`verbose`、`help`、`version`，短名不能是 `-v`、`-h`、`-V`，破坏性命令另保留 `--force`；位置参数的字段名不受限。
- 类型 rustdoc 的第一段是 `--help` 里的说明，字段 rustdoc 是参数说明；`#[command(about = "..", long_about = "..")]` 与 `#[arg(help = "..")]` 覆盖 rustdoc。`kxed::command_group!("orders", "订单运维")` 给 `orders` 这个组写一行说明。
- 没有 `long`、`short` 的字段是位置参数，`bool` 是 flag，`Option<T>` 可省，`Vec<T>` 可重复；`#[arg(long, short, default = 64)]` 写选项。字段类型要实现 `FromStr`，解析失败时以 64 退出并报出参数名。
- `#[arg]` 还接受 `range = 1..=256`（端点是数字字面量，只有下限时写半开的 `range = 1..`；范围进帮助文本，范围外的值在解析时以 64 拒绝）、`value_name = "N"`（帮助里的占位名）、`required`（`Vec<T>` 至少给一个）、`conflicts_with = "field"` 与 `requires = "field"`（写另一个字段名）、`required_unless = "all"`（所列参数一个都没给时本参数必填，表达「id 或 `--all`」这类二选一，写在 `Option` 或 `Vec` 字段上，缺参数在确认提示之前以 64 报出）。
- `#[command(offline)]` 的命令只读配置、不启动 plugin，命令体里只有 `ctx.config` 与 `ctx.environment` 可用；不写 `offline` 的命令是[启动档命令](../GLOSSARY.md#部署与运维)，按下一节启动全部 plugin 后再执行命令体。`#[command(destructive)]` 的命令在终端上确认一次（提示带环境名、完整命令行与 `target` 解析到的目标，答否时以 1 退出），非终端要带 `--force`。
- 目标是否存在这类只读校验写在 `async fn check(&self, ctx: &AppCtx) -> Result<(), AppErr>` 里，缺省不校验。它在 `run` 之前、确认提示之前执行，运维不会先对一条注定失败的命令答 `y`。`check` 与 `run` 拿到的是同一个上下文，都按引用；要把它带进 `tokio::spawn` 时写 `ctx.clone()`。
- 破坏性命令按名字找目标时，写 `async fn target(&mut self, ctx: &AppCtx) -> Result<Option<String>, AppErr>` 返回解析到的目标，提示把它写在命令行之后，运维回车前能核对改的是哪一条；`fly user delete` 写出账户 id 与库里存的用户名。它在 `check` 之后、只在要提示时执行，缺省不写。解析到的 id 写回自己的参数（`fly user delete` 与 `fly member remove` 写进 `--id` 字段），`run` 按它执行，改的就是提示里核对过的那一条。带 `--force` 或没有终端时不提示，`target` 不执行，这些字段可能仍是空的，`run` 要按同一规则自己解析（先看 `--id`，再按用户名查），不能对它们直接 `expect`。
- 按用户名或 `--id` 指定一条记录的命令不必手写这两个参数：`kxed::username_or_id_command! { "Customer id from orders customer list", "Customer login name", #[command(..)] struct Name { queue: String } }` 声明位置参数 `username: Option<String>` 与 `--id <ID>` 的 `id: Option<i64>`，两者二选一。主键不是 `i64` 时在最前面写 `id: uuid::Uuid,`，`id` 字段随之是 `Option<uuid::Uuid>`。接下来是 `--id` 的说明，再后面是位置参数的说明，可以省略，缺省 `Login username`；花括号里是排在用户名之前的字段（必填位置参数或选项，如 `fly member` 的 `--role`），写法同普通 struct，没有时写 `struct Name;`。可选的用户名之后不能再跟必填位置参数，其余参数写成选项。`auth user`、`auth totp reset`、`fly user`、`fly member` 与 `fly totp` 都这样声明。
- 密码与密钥不放进参数，argv 会留在进程列表与 shell 历史里。命令体里用 `kxed::command::prompt_password(min_chars).await?` 读密码，终端上不回显地输入两次并比对；只输一次的密钥用 `prompt_secret(what, label)`。没有终端时两者都读 stdin 的第一行，只在 unix 上提供，`auth user create` 与 `fly user create` 就是这样读的。
- `run` 返回 `Output`：`Table`、`Record`（两者与 `Cell` 从 `kxed::command` 引入）、`Output::value(&serializable)?` 或 `Output::text`，`--json` 时框架输出 JSON。`Table` 与 `Record` 经 `.into()` 成为 `Output`，`Output::text` 直接返回 `Output`；只有 `Output::value` 返回 `Result<Output, AppErr>`，序列化失败是错误，所以写 `Ok(Output::value(&report)?)`。表格行写元组 `table.push((order.id, order.name, order.total))`，各格经 `Into<Cell>`，只实现 `Display` 的值写 `Cell::display(value)`。分页结果写 `.paged(next)`，`--json` 是 `{items, next}`；要在同级再给一个汇总值时接着写 `.field("retried", count)`，文本模式把它写在 `next` 之后。结果只有一两个值时用 `Record`，`--json` 下是带键的对象；`Output::text` 在 `--json` 下只是一个 JSON 字符串，留给结果本身就是一个要被 shell 原样接走的值的命令（`token="$(./app token ..)"`）。部分成功时返回 `output.failed()`，结果照常输出，命令以 1 退出。做到一半被错误打断时返回 `output.interrupted(error)`，已完成的部分照常输出，退出码按 `error` 算。
- 返回 `AppErr` 时退出码按错误决定，`usage_error(..)`（在 prelude 里）以 64 退出。命令体里直接用 `?`：`AppErr::internal(..)`、`String`、`io::Error` 与 `ctx.config::<T>()?` 的原因显示在 `error:` 行，不必为了让运维看到原因再包一层。

同一条命令同一时刻只允许跑一份时（对应 Laravel 的 `Isolatable`），把命令体的工作交给 `run_exclusive`：

<!-- 不编译：只示意写法，reconcile 由应用定义；跨进程互斥要 cache.backend = "redis"，见下文，可编译的同一写法见 cache README -->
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

另一个实例在跑时 `run_exclusive` 返回 `None`，不执行工作，命令以 503 对应的 69 退出。工作结束、返回错误或 panic 时锁都已释放，下一次运行立即可以取到；释放失败只写一条 warn，不改写工作的结果。`ttl` 只在进程崩溃、来不及释放时兜底，取命令的最长耗时。锁要跨进程可见，所以设 `cache.backend = "redis"`，该 Redis 的 `maxmemory-policy` 设为 `noeviction`（见 [cache README 的 Redis 后端](../../plugins/cache/README.md#redis-后端)）：进程内后端在每个命令进程里各有一份，两次运行互不排斥，第一次取锁时写一条 warn。锁的语义见 [cache README 的 Cache 句柄](../../plugins/cache/README.md#cache-句柄)。

测试里用 `testing` feature 的 `App::call(["orders", "charge", "create", "7"])` 执行命令，得到退出码、stdout 与 stderr。

## 命令进程里各能力的结局

`App::plugins_with` 的闭包在服务进程与每条启动档命令里都执行，离线命令不执行；闭包里只连库与构造，迁移交给 `SeaOrmPlugin::from_connection(db).migrate::<Migrator>(lock)`，初始数据写成迁移或运维命令，见 [Fly 的账户与会话](../FLY.md#账户与会话)。

启动档命令在 App 的同一份配置上关掉 Task 执行、Cron 扫描、Resident 托管与公开连接，不加入集群，监听只开在回环的随机端口，`App::cron` 的声明不排程。命令体拿到 `AppCtx`，从中取 `TaskService` 等 state；返回后进程停机，执行中按 Ctrl-C 也会停机并以 130 退出。

应用注册的 plugin 照常启动，带后台工作的 plugin 用 `CommandProcess::is_active(&ctx.app_state())` 判断自己在命令进程里：SeaORM 不自动迁移，Search 不启动同步 relay。Livecell 不建转发器，`livecell.forward.enabled` 的取值不参与判定，服务进程配置里写了 `true` 也不影响命令。

命令体里按下面三类写：

- 写共享存储的调用照常用：`ctx.submit(task)`、`TaskService` 的死信与 Cron 管理、`ctx.emit(event)` 给 durable 订阅者的投递，都由服务进程接着执行。
- 要通知在线用户或改服务进程里的状态时，提交一个 Task，在它的 `run` 里做。`ctx.push`、`ctx.broadcast`、Resident 的 `call` 与 `notify`、`#[dispatch]` 函数在命令进程里被拒绝；在线查询返回无人在线，stderr 另写一行 note 说明原因。`ctx.emit(event)` 的缺省与 `every_process` 订阅者在命令进程里不执行：事件只有这两类订阅者时 `emit` 被拒绝；要让全部订阅者执行，发布带 `.within(&txn)`、把订阅改成 `durable`，或提交 Task。
- 进程内的 Cache、限流计数与内存对象存储只有命令进程自己的一份，写进去的值服务进程读不到；要让服务进程看到的数据写进数据库或 Redis 后端。

逐项的返回值、错误码与退出码见 [SPEC 第 2.1 节](../SPEC.md#21-命令进程)，官方命令在进程内存储上拒绝执行的条件也在那一节。自己读写数据库的命令在开头写 `kxed::plugins::seaorm::DatabaseCapability::require_shared(ctx)?`（任一 `seaorm-*` feature），库是内存 SQLite 时与官方命令一样拒绝。

缺省的 Task 存储文件与相对路径的 `database.url` 按工作目录解析；换一个目录执行命令时，如果该文件不存在，命令不新建空库，以 69 退出并在 stderr 写出解析后的绝对路径，改法见[排查](troubleshooting.md)。

## 退出码

命令成功时以 0 退出，脚本按 0 与非 0 判断结局。非 0 的取值按错误的类别区分用法错误、存储不可用、配置错误与被信号中止，逐个取值的含义只在 [SPEC 的退出码表](../SPEC.md#命令的两档与退出码)维护。

## 参考

- [task-queues 示例的死信运维](../../examples/task-queues/README.md#死信运维)：`task dead` 与 `cron list` 的完整流程，带测试
- [plugin-stack 示例](../../examples/plugin-stack/README.md)：plugin 组合下的应用命令 `notes touch`
- [死信、优先级与队列](04-tasks.md#死信优先级与队列)
