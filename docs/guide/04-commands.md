# 运维命令

本篇使用自带的 `task dead list` 查看死信，并用 `#[derive(Command)]` 编写扣款子命令。同一个可执行文件不带参数时常驻提供服务，带子命令时执行完单次操作即退出。

## 创建服务与自定义命令

只要工作目录和环境变量相同，命令行进程就会和常驻服务进程读取同一份配置、共用同一个任务存储（生产环境运行方式见 [执行运维命令](../../deploy/README.md#执行运维命令)）。

新建 `Cargo.toml`：

```toml
[package]
name = "guide-commands"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { version = "0.0.19-alpha", features = ["task-sqlite"] }
```

下面我们先写一个故意报错转入死信队列的异步扣款任务 `ChargeCard`（异步队列详解见 [后台任务](10-tasks.md)），再写一个自定义命令 `ChargeOrder` 从命令行把指定订单送入扣款队列。新建 `src/orders.rs`：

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

派生了 `#[derive(Command)]` 的结构体会在编译期自动注册进 `./app --help`，不需要去入口函数手动登记。新建 `src/main.rs`：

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

> [!IMPORTANT]
> 入口必须使用 `#[kxed::main]`。它负责在启动时读取命令行参数并决定是常驻监听还是执行子命令；如果误写成 `#[tokio::main]`，运行任何子命令都会报错并以退出码 `64` 结束。

## 验证

在第一个终端启动常驻服务进程，负责在后台消费扣款任务：

```bash run
cargo run
```

另开一个终端进入同一个工程目录，先查看当前的死信列表：

```bash exec
cargo run -- task dead list
```

预期输出：

```text output
No dead letters.
```

接着运行我们刚写的自定义命令，为 7 号订单提交一笔扣款：

```bash exec
cargo run -- orders charge create 7
```

预期输出：

```text output
order  7
```

观察这两个终端的协作过程：

- 第二个终端里的命令进程把任务写入本地 SQLite 队列、打印 `order  7` 后就立即退出了。
- 第一个终端里的服务进程随即取出这条任务执行，因扣款被拒将其放入死信；此时再跑 `cargo run -- task dead list` 就能看到这条失败记录，跑 `cargo run -- task dead retry --all --name ChargeCard` 可以把它重新排入队列执行。

## 内建命令

不写任何代码时，每个 kxed 可执行文件都自带下表中的运维命令：

| 命令 | 作用 |
| --- | --- |
| `serve` | 启动常驻服务进程，与不带任何参数直接运行效果相同 |
| `about` | 打印应用版本、开启的 feature、已注册插件、任务存储类型（未连接显示 `not opened`）与监听地址 |
| `ai describe` | 汇总导出当前二进制登记的全部路由、Procedure 入出参 Schema、Task、Event、Resident、配置预检与契约诊断（加 `--json` 输出完整图谱供 AI 代理读取） |
| `ai create [--out <path>] [--stdout \| --check]` | 按当前二进制实际开启的 feature 与已注册插件，生成或校验裁剪后的 `AGENTS.md` 开发规则文档 |
| `routes [--path <prefix>]` | 列出全部 HTTP、WebSocket 与 gRPC（`/<package.Service>/*`）路由；原生 axum 嵌套记入 `unexpanded_mounts`，`plugins_with` 动态插件记入 `unlisted_plugins` |
| `config check` | 按启动标准检查全部配置是否合法，通过退出 `0`、失败退出 `78`，见 [配置预检](../CONFIGURATION.md#配置预检) |
| `doctor` | 启动所有插件并执行一遍全部 `App::health_check`，逐项打印 PASS、FAIL（自动隐藏密码与密钥，附脱敏根因与修复建议）或 UNKNOWN；插件阶段失败时同步附带 `config_check` 静态预检摘要；全过退出 `0`，失败退出 `69` |
| `drain [--addr <host:port>] [--wait] [--status] [--timeout <duration>] [--interval <duration>]` | 触发或查询运行中进程管理端口的 `/drain/tasks`；加 `--wait` 轮询至在途任务归零（超时退出 `69`），加 `--status` 仅查询不触发排空 |
| `probe ready [--addr <host:port>] [--wait] [--timeout <duration>] [--interval <duration>]` | 免 `curl` 原生探测运行中进程的 `/readyz`；就绪退出 `0`，未就绪或不可达退出 `69`，加 `--wait` 持续轮询至就绪或超时 |
| `probe live [--addr <host:port>] [--wait] [--timeout <duration>] [--interval <duration>]` | 免 `curl` 原生探测运行中进程的 `/healthz`；存活退出 `0`，不可达退出 `69`，加 `--wait` 持续轮询至存活或超时 |
| `config show [<namespace>] [--all]` | 查看最终生效的配置值，可按配置段或前缀过滤，敏感字段自动显示为 `<redacted>` |
| `credentials show` | 用环境变量 `KXED_CREDENTIALS_KEY` 解密输出当前环境的 `config/credentials/<env>.toml.enc` 明文，见 [加密配置文件](../CONFIGURATION.md#加密配置文件) |
| `credentials update [--rekey]` | 从标准输入读取 TOML 校验后加密写入当前环境凭据文件；更换密钥时加 `--rekey`，校验失败不会破坏原文件 |
| `event list` | 列出已声明的事件、订阅处理函数及投递方式 |
| `resident list` | 列出已声明的有状态房间类型、处理的消息及容量参数 |
| `task list [--name <task>]` | 汇总队列中未完成的任务数量；数据库里有记录但当前版本代码未声明的任务标为 `undeclared` |
| `task list --name <task> --max <COUNT>` | 检查指定任务未完成数是否超过阈值，超过时退出码为 `1`，适合接监控脚本告警 |
| `task show <task>`、`task cancel <task>` | 按任务 ID 查看详情或取消任务；`task cancel` 在无终端脚本里需加 `--force` |
| `task cancel --all [--name <task>] [--queue <queue>]` | 批量取消排队中（`scheduled` 与 `queued`）的任务，不影响正在运行的任务；单次最多 10000 条，输出 `more` 为 `true` 时再跑一次继续取消 |
| `task list --foreign-format`、`task cancel --foreign-format` | 查看或批量取消当前版本无法解析参数格式的未完成任务（取消需确认或加 `--force`），见 [TASK 第 7 节](../../crates/runtime/docs/TASK.md#7-n1n1fabric-adapter-和-durability) |
| `task dead list [--name <task>] [--limit <n>] [--after <cursor>] [--all]` | 分页或批量查看死信记录；`--all` 单次最多读 10000 条，带返回游标 `next` 时用 `--all --after <next>` 翻页 |
| `task dead retry <id>...`、`task dead retry --all [--name <task>] [--after <cursor>]` | 按 ID 或批量把死信重新投递为新任务，输出 `old_id`、`new_id`、`error` 与 `retried`；单次最多 10000 条 |
| `task dead purge <id>...`、`task dead purge --all [--name <task>]` | 按 ID 或批量永久清理死信记录（需确认或加 `--force`）；单次最多 10000 条，`more` 为 `true` 时重跑续清 |
| `task queue pause <queue> [--for <duration>]` | 暂停指定队列领取新任务，已在运行的任务照常跑完；`--for` 支持 `90s`、`10m` 等时长，到期自动恢复 |
| `task queue resume <queue>` | 立即恢复已暂停的任务队列 |
| `task queue update <queue> --concurrency <n>`、`task queue update <queue> --reset-concurrency` | 动态调整各节点上该队列的并发上限（`1` 到 `tasks.concurrency`），`--reset-concurrency` 恢复代码声明值 |
| `task queue list` | 查看所有队列的暂停状态、自动恢复时刻与当前并发数 |
| `down [--retry <secs>] [--secret \| --secret-stdin] [--message <text>]` | 开启维护模式：业务请求统一返回 `503` `maintenance`，健康探针与后台任务照常运行；`--secret` 可生成免拦放行路径 `/_kxed/maintenance/<secret>` |
| `up` | 关闭维护模式，恢复正常对外服务 |
| `cron list [--task <name>] [--limit <n>] [--after <id>]`、`cron run <schedule>` | 查看定时计划与下次运行时间；`cron run` 按计划 ID、`<task>/<name>` 或名称立即手动触发一次 |
| `stat` | 汇总打印任务积压、死信数量与定时计划统计 |
| `stat --remote [<host:port>]...` | 读取正在运行的服务节点管理端口 `/stat` 实时状态（默认连本机服务），加 `--json` 输出 `{nodes, total}` |
| `stat --remote <host:port> --cluster` | 通过指定节点汇总整个集群全部成员的运行状态快照 |
| `setup [--workdir <dir>] [--startup \| --keygen] [--privileged-ports] [--dry-run]` | 初始化运行目录（`config/`、`environments/<env>/`、`data/`、`logs/` 与 `.env`）；加 `--startup` 注册守护服务（Linux system unit 加 `--privileged-ports` 授予 `CAP_NET_BIND_SERVICE` 绑定 80/443）；加 `--keygen` 生成随机 Base64 密钥；加 `--dry-run` 仅预演变更不写盘（不可与 `--keygen` 同用） |
| `install [--name <name>] [--workdir <dir>] [--bin-dir <dir>] [--user] [--env-file <file>] [--memory-max <size>] [--privileged-ports] [--no-start] [--force] [--wait] [--dry-run]` | 单二进制自部署与原子升级：安装二进制并备份旧版为 `.prev`，初始化目录与 `.env`（不覆盖已有文件），注册并启动或重启守护；加 `--privileged-ports` 为 Linux system unit 授予 `CAP_NET_BIND_SERVICE`；加 `--dry-run` 免 root 只读预演全部文件变更与守护操作 |
| `uninstall [--name <name>] [--bin-dir <dir>] [--user] [--dry-run]` | 停止并卸载对应 systemd/launchd 服务，删除已安装的二进制与 `.prev` 备份，默认保留工作目录与业务数据；加 `--dry-run` 仅预演待删除项不实际执行 |
| `service add [--workdir <dir>] [--user] [--privileged-ports] [--dry-run]`、`service update [--workdir <dir>] [--user] [--privileged-ports] [--dry-run]` | 注册或更新系统服务定义（Linux systemd system/`--user` 或 macOS launchd LaunchAgent）并重载生效；`--privileged-ports` 授予 `CAP_NET_BIND_SERVICE` 以便非 root 绑定 80/443；加 `--dry-run` 免 root 预演单元差异与启停动作 |
| `service show [--workdir <dir>] [--user] [--privileged-ports]` | 预览将要生成的 systemd unit 或 launchd plist 定义，不写入磁盘 |
| `service start [--user] [--dry-run]`、`service stop [--user] [--dry-run]`、`service restart [--user] [--dry-run]` | 立即启动、优雅停机（走摘流与停机窗口）或平滑重启已注册服务；加 `--dry-run` 仅输出将执行的 `systemctl`/`launchctl` 命令 |
| `service enable [--user] [--dry-run]`、`service disable [--user] [--dry-run]` | 开启开机或登录自启并启动服务，或停止服务并取消自启；加 `--dry-run` 仅输出待执行命令不调用守护管理器 |
| `service status [--user]`、`service remove [--user] [--dry-run]` | 查看守护运行状态、PID 与工作目录（只读免 root）；`remove` 停机并卸载服务定义，保留工作目录与数据，加 `--dry-run` 仅预演卸载项 |
| `service run [--workdir <dir>]` | 便携式前台守护：免 root 跨平台拉起 `serve` 子进程，崩溃时按退避自动重启，转发停机信号并等待优雅退出 |
| `help [<command>]` | 查看全部命令或某条子命令的参数说明 |

> [!NOTE]
> 执行 `down` / `up` 切换维护模式时，连接了共享数据库或任务存储会写入共享控制表（输出 `scope: shared`），所有实例同步生效；配置了多实例集群（如开启 `fabric.discovery.mode` 或 `fabric.seeds` 非空）却没配共享存储时，命令会以退出码 `69` 拒绝执行，防止只关掉单台机器。

开启对应官方插件或 feature 后，还会自动增加下面这些子命令（详细参数可跑 `./app help <command>` 查看）：

| 命令 | plugin | 作用 |
| --- | --- | --- |
| `migrate status`、`migrate up`、`migrate down`、`migrate reset`、`migrate refresh`、`migrate fresh` | `SeaOrmPlugin`，另需 `seaorm-migration` feature | 查看、执行、回滚或重建数据库表迁移（`fresh` 保留 `kxed_` 系统表，`refresh`/`fresh` 可带 `--seed`，多库加 `--connection <name>`） |
| `db seed` | `SeaOrmPlugin` | 按顺序运行已注册的初始化数据脚本（任一报错整批回滚，支持 `--class <NAME>` 与 `--connection <name>`） |
| `db rekey` | `SeaOrmPlugin` | 轮换 `app.key` 后用新密钥重加密指定表的 `Encrypted` 加密列，输出 `unreadable 0` 后即可删掉旧密钥 |
| `search status` | `SearchPlugin` | 查看各全文搜索索引的待同步条数、死信数与最近导入状态 |
| `search dead list`、`search dead retry` | `SearchPlugin` | 查看搜索同步失败记录，或按 ID / `--all [--after <id>]` 重新放回同步队列重试 |
| `search relay run` | `SearchPlugin` | 手动单次执行一批数据库到搜索引擎的增量同步 |
| `search outbox list`、`search outbox purge` | `SearchPlugin` | 查看待同步积压，或清理已下线旧索引的残留记录（见 [SYNC.md 的改字段类型](../../crates/plugins/docs/SEARCH-SYNC.md#改字段类型)） |
| `notify status` | `NotifyPlugin` | 查看各通知通道的待推送数量、最长等待秒数与失败死信数 |
| `notify dead list`、`notify dead retry`、`notify dead purge` | `NotifyPlugin` | 查看、重投或清理通知推送死信（支持 `--channel` 按通道筛选） |
| `feature enable`、`feature disable` | `FeaturesPlugin` | `<FEATURE> [--scope <SCOPE>]` 强制打开或关闭某个功能开关，优先级见 [features README](../../crates/plugins/docs/FEATURES.md#覆盖与命令) |
| `feature reset` | `FeaturesPlugin` | `<FEATURE> [--scope <SCOPE>]` 清除人工开关覆盖，恢复代码里声明的灰度规则 |
| `auth session list`、`auth session revoke`、`auth session prune` | `AuthPlugin` | 查看有效登录会话、强制踢下线或清理已过期的历史会话记录 |
| `auth user show`、`auth user list` | `AuthPlugin::with_accounts()` | 按用户名或 `--id <ID>` 查看及分页列出 `kxed_users` 表中的账户 |
| `auth user create` | `AuthPlugin::with_accounts()` | 创建新账户（交互终端不回显输入两次密码，脚本中从标准输入首行读取） |
| `auth user password`、`auth user disable`、`auth user enable`、`auth user delete` | `AuthPlugin::with_accounts()` | 重置密码、停用、启用或删除账户（被业务表外键引用时返回 `409` `account_referenced`，执行后旧登录态立即失效） |
| `auth totp reset` | `AuthPlugin::with_accounts()` | 清除用户绑定的两步验证器与恢复码，用于用户遗失手机后重置 |
| `auth totp rekey` | `AuthPlugin::with_accounts()` | 轮换 `app.key` 后重加密库中已存的 TOTP 密钥，输出 `unreadable 0` 后可移除旧密钥 |
| `session stat` | `SessionPlugin` | 查看 Cookie 会话存储后端类型与当前未过期会话总数 |
| `i18n check [--dir <DIR>]` | `I18nPlugin` | 离线扫描 `i18n.dir`（或 `--dir`）下的全部 `.ftl` 词库，检查语法错误、相对默认语种的缺 key、多余 key、空值与 `{$var}` 占位符一致性，存在问题时以非零退出码结束（支持 `--json` 接入 CI） |
| `consensus status` | `ConsensusPlugin` | 查看共识节点 ID、运行模式、角色、任期、Leader、commit/applied 索引、写准入与成员列表 |
| `rollups status` | `RollupsPlugin` | 查看全局发布水位线、各汇总表代码与账本版本、重算与重扫进度及崩溃暂停状态 |
| `rollups run` | `RollupsPlugin` | 手动执行一轮增量预聚合刻度计算并推进全局发布水位线 |
| `rollups worker run [--max-days <n>]` | `RollupsPlugin` | 执行待处理的按天回填、升版本重建、每晚漂移重扫与过期标记清理（`--max-days` 范围 `1..=3650`） |
| `rollups check <name> [--from <YYYY-MM-DD> --to <YYYY-MM-DD> \| --slice <JSON>]` | `RollupsPlugin` | 按当前发布水位线只读重算指定日期区间或单个切片并与库内汇总格比对，发现漂移时以非零状态退出 |
| `rollups refresh <name> --from <YYYY-MM-DD> --to <YYYY-MM-DD>` | `RollupsPlugin` | 为指定汇总表排期整日全量重算范围（破坏性命令，与既有待重算范围自动合并） |
| `rollups crash reset <name> [<YYYY-MM-DD>]` | `RollupsPlugin` | 清除指定汇总表的崩溃计数与 24 小时熔断暂停状态（破坏性命令，可选限定具体 UTC 日期） |
| `fly tenant create`、`fly user create` | `FlyAccountPlugin` | 创建 Fly 管理后台租户与管理员账号 |
| `fly user show`、`fly user list` | `FlyAccountPlugin` | 按用户名或 `--id` 查询及分页列出 Fly 后台账号 |
| `fly user password`、`fly user disable`、`fly user enable`、`fly user delete` | `FlyAccountPlugin` | 重置密码、停用、启用或删除 Fly 后台账号及租户成员关系 |
| `fly member add`、`fly member update`、`fly member remove`、`fly member show` | `FlyAccountPlugin` | 管理租户成员与 `--role <ROLE>` 角色（默认禁止移除租户最后一名管理员，确需清空传 `--allow-no-manager`） |
| `fly member list` | `FlyAccountPlugin` | 分页查看指定租户下的全部成员与角色（租户不存在时报 `fly_tenant_not_found`） |
| `fly totp import`、`fly totp reset` | `FlyAccountPlugin` | 导入外部 base32 两步验证密钥或重置 Fly 账号的两步验证 |
| `fly totp rekey` | `FlyAccountPlugin` | 轮换加密密钥后重加密已存的 Fly 两步验证密钥 |
| `rpc describe` | `ProcedurePlugin`（内置） | 离线输出对外业务接口的 JSON 结构描述文档（不启动 plugin、不连数据库和 Redis，stdout 仅含 JSON，运行期 `ProcedureLayers` 的 `limits` 字段离线为空），供多语言客户端生成工具读取 |
| `rpc ts [--target web\|desktop] [--int64 number\|string] [--check] <server.json\|-> [desktop.json] <out.ts\|->` | facade feature `rpc-ts`（编进 binary 就出现） | 根据接口描述文件或 stdin（`-`）生成 TypeScript 客户端，输出支持 `-` 写 stdout（提示走 stderr，不得与 `--check` 同用），写盘为同目录临时文件原子替换；`--int64 string` 可将 `i64`/`u64` 映射为 TS `string`（默认 `number`），`--check` 用于在 CI 检查生成文件是否最新，见 [TypeScript 客户端生成](../../crates/plugins/docs/RPC-TS.md) |
| `rpc java [--package <name>] [--check] <server.json> <out/KxedRpc.java>` | facade feature `rpc-java`（编进 binary 就出现） | 根据接口描述文件生成单文件 Java 客户端，见 [Java 客户端生成](../../crates/plugins/docs/RPC-JAVA.md) |
| `rpc php [--namespace <name>] [--check] <server.json> <out/KxedRpc.php>` | facade feature `rpc-php`（编进 binary 就出现） | 根据接口描述文件生成基于 PSR-18 的单文件 PHP 客户端，见 [PHP 客户端生成](../../crates/plugins/docs/RPC-PHP.md) |
| `rpc list` | `ProcedurePlugin`（内置） | 列出全部 procedure 的读写类型、暴露路径、所需角色权限与运行位置 |
| `rpc plan` | `ProcedurePlugin`（内置） | 打印每个 procedure 在桌面端本机或远端服务的放置决策（前缀不匹配时报 `rpc_placement_conflict`，见 [配置预检](../CONFIGURATION.md#配置预检)） |
| `vite plugin [--check] [--rev] [out.ts]` | facade feature `vite`（编进 binary 就出现） | 输出或校验单文件 Vite 集成插件 `kxed-vite.ts`；`--rev` 打印内嵌版本标识，`-` 输出到标准输出 |

所有命令都支持几个通用选项：`--json` 输出机器可读的 JSON（方便接 `jq` 或脚本），`--env <name>` 切换配置环境，`-v` / `-vv` 在标准错误流打印运行日志。分页列表命令默认 `--limit` 为 64（最大 256），返回结果带 `next` 游标时传给 `--after` 翻下一页；如果传了不存在的任务名或队列名，命令会直接以退出码 `64` 报错并列出合法名字，不会静默返回空表。

## AI 辅助开发：ai describe 与 ai create

kxed 把项目规则生成与运行时契约自省直接内建进你的应用二进制，AI 编码工具无需靠猜测或全仓盲搜即可精准编写业务代码：

```mermaid
flowchart LR
    gen["1. cargo run -- ai create<br/>生成裁剪后的 AGENTS.md"] --> inspect["2. cargo run -- ai describe --json<br/>读取路由 · Procedure Schema · Task · 诊断"]
    inspect --> code["3. AI 代理编写业务代码与测试"]
    code --> verify["4. cargo run -- config check && cargo test<br/>静态预检与集成验证"]
```

| 操作场景 | 执行方式与输出内容 |
| --- | --- |
| 生成项目专属 `AGENTS.md` | 运行 `cargo run -- ai create`（默认写入当前目录 `AGENTS.md`，CI 门禁可用 `ai create --check` 校验是否随 `Cargo.toml` 特性变更同步更新） |
| 导出应用完整契约图谱 | 运行 `cargo run -- ai describe --json`，一次性拿到当前二进制的路由表、Procedure 入出参 JSON Schema、Task/Event/Resident 清单、配置预检结果与契约诊断建议 |
| 接入开发环境只读 MCP 服务 | 开启 `inspect` 特性并在本地环境挂载 `InspectPlugin::new()`，将 AI 工具指向 `POST /inspect/mcp` 实时查询运行态信息（见 [inspect README](../../crates/plugins/docs/INSPECT.md)） |
| 查阅全框架公开速查索引 | 访问官网 `https://kxed.dev/llms.txt` 获取面向大语言模型排版的全框架文档入口 |

在当前工程运行 `ai create --stdout` 与 `ai describe --json` 即可验证离线导出效果：

```bash exec
cargo run -- ai create --stdout | head -n 1
cargo run -- ai describe --json | grep -o '"ChargeCard"' | head -n 1
```

预期输出：

```text output
# AGENTS.md - kxed Application Guidelines
"ChargeCard"
```

## 写一条命令

给业务模块加自定义子命令时，按下表标注结构体和字段即可：

| 常见需求 | 怎么写 |
| --- | --- |
| 设置多级命令名 | 在结构体上标 `#[command(name = "orders charge create")]`，每段用小写字母和连字符（首段不能用 `serve` 或 `help`） |
| 位置参数、开关与可选参数 | 普通字段是位置参数，`bool` 字段变成开关标志，`Option<T>` 可选，`Vec<T>` 允许重复传多次 |
| 选项名与范围限制 | 字段上标 `#[arg(long, short, default = .., range = 1..=256)]`（不要占用系统保留的 `json`、`color`、`env`、`verbose`、`help`、`version` 和 `-v`、`-h`、`-V`） |
| 修改或删除前弹确认提示 | 标 `#[command(destructive)]`，交互终端会询问确认，自动化脚本里传 `--force` 放行 |
| 只读配置、不连数据库或插件 | 标 `#[command(offline)]`；不标时默认启动全部插件后再执行 `run` |
| 支持传用户名或 `--id` 二选一 | 使用 `kxed::username_or_id_command!` 宏生成互斥参数 |
| 安全读取密码或密钥 | 调 `kxed::command::prompt_password(min_chars).await?` 在终端不回显读取，不要把密码放在命令行参数里 |
| 同时支持人类阅读与 `--json` | `run` 返回 `Record`、`Table` 或 `Output::value(&v)?`，加 `--json` 时会自动序列化为 JSON |

如果某条对账或结算命令在整个集群里同一时刻只允许跑一个实例，开启 Redis 缓存后端（配置 `cache.backend = "redis"` 且内存策略设为 `noeviction`，见 [cache README](../../crates/plugins/docs/CACHE.md#redis-后端)）后用 `Cache::run_exclusive` 加分布式互斥锁：

<!-- 不编译：只示意写法，reconcile 由应用定义；跨进程互斥要 cache.backend = "redis"，可编译的同一写法见 cache README -->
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

如果另一个实例正在跑，命令会返回 `503` 并以退出码 `69` 安全结束。在集成测试中开启 `testing` feature 后，可以直接调用 `App::call(["orders", "charge", "create", "7"])` 验证命令输出与退出码。

## 编写数据排查与修复命令

线上需要查看队列积压或批量取消异常数据时，直接写成子命令编进同一个可执行文件，既有完整的编译期类型检查，以后遇到同类问题还能直接复用。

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

执行刚添加的积压查询命令（批量取消命令在脚本里可跑 `./app orders charge cancel --force`）：

```bash exec
cargo run -- orders backlog
```

## 命令进程里各能力的结局

运行子命令时（未标 `offline` 的默认命令），程序同样会加载配置文件并连接数据库、Redis 等插件，但**不会**启动后台任务消费者、定时调度器、有状态房间、集群组网或自动建表迁移，跑完 `run` 函数后立即停机退出：

- **写共享存储正常生效**：调用 `ctx.submit(task)` 提交任务、操作死信或发布持久化事件都会写入共享数据库或 Redis，由正在运行的常驻服务进程去消费执行。
- **在线连接推送不可直接调用**：命令进程手里没有浏览器的实时连接，直接调 `ctx.push`、`ctx.broadcast`、有状态房间或 `#[dispatch]` 会报错拒绝；需要通知在线用户时，请在命令里 `ctx.submit` 提交一个后台任务，让常驻服务进程去推送。
- **不要靠内存跨进程传数据**：内存缓存、内存限流和内存 SQLite 只在当前命令进程存活的这一秒内有效；自定义数据库运维命令可以在开头调用 `DatabaseCapability::require_shared(ctx)?` 防止误连内存库（完整边界见 [SPEC 第 2.1 节](../SPEC.md#21-命令进程)）。
- **固定退出码便于脚本判断**：成功统一返回 `0`；参数传错返回 `64`，数据库或外部依赖连不上返回 `69`，配置检查不过返回 `78`，按 `Ctrl-C` 中断返回 `130`（详见 [SPEC 的退出码表](../SPEC.md#命令的两档与退出码)）。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 运行任何子命令都以退出码 `64` 报错 | `main` 入口误用了 `#[tokio::main]`，或子命令需要的插件/特性未启用 | 入口统一改用 `#[kxed::main]`，对照终端 `note:` 提示补开 `seaorm-migration` 等特性 |
| 脚本执行 `migrate down` 或 `cancel` 以 `64` 退出 | 标了 `destructive` 的破坏性命令在无交互终端下默认拦截 | 确认风险后在自动化脚本命令末尾加上 `--force` |
| 命令查不到常驻服务的任务或数据 | 执行子命令时的工作目录或 `KXED_ENV` 与服务进程不同，相对路径 SQLite 连到了空文件 | 切到服务所在目录并传一致的 `--env`，或把数据库 URL 改为绝对路径 |
| 在命令里调 `ctx.push` 或 `ctx.resident` 失败 | 单次运维命令进程不持有客户端长连接也不加入集群网格 | 在命令中改为 `ctx.submit(task).await?` 入队，交由常驻服务进程执行推送 |

## 参考

- [task-queues 示例的死信运维](../../examples/task-queues/README.md#死信运维)：`task dead` 与 `cron list` 的完整实战流程
- [plugin-stack 示例](../../examples/plugin-stack/README.md)：多插件工程下的自定义业务命令示例
- [死信、优先级与队列](10-tasks.md#死信优先级与队列)：后台任务失败后的死信配置方式
