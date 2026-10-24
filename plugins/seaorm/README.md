# kxed-plugin-seaorm

`kxed-plugin-seaorm` 是官方 SeaORM connection pool plugin，管理 startup、health probe 与 graceful close，也管理 `database.connections.<name>` 的[具名连接](#具名连接)；提供冲突时整段重放的[事务](#事务与冲突重试)，通过 `#[audit]` 为业务实体提供审计列与软删除，通过 `#[tenant]` 提供[多租户作用域](#多租户作用域)，通过 `#[lock_version]` 提供[乐观锁](#乐观锁)，另导出[慢语句日志、SQL 指标与连接池 gauge](#慢语句与数据库指标)。日常开发用到的数据工具也在这里：迁移命令、[JSON 列表分页](#分页)、[Seeder](#seeder) 与[测试数据](#测试数据)。

```toml
[dependencies]
kxed-core = { git = "https://github.com/StringKe/kxed.git" }
kxed-plugin-seaorm = { git = "https://github.com/StringKe/kxed.git", default-features = false, features = ["postgres"] }
```

kxed 还没有发布到 crates.io，依赖写成 git 依赖，写法见[仓库 README 快速开始](../../README.md#快速开始)。`postgres` 与 `mysql` driver feature 在编译期引用 `sqlx-core` 补丁副本的标记，开它们时要照抄[依赖补丁](../../README.md#依赖补丁)的 `[patch.crates-io]`，漏掉时编译失败；`sqlite` 不需要补丁表；不带任何 driver feature 时同样编译失败。

数据库 features 为 `postgres`、`mysql` 和 `sqlite`。连接串使用未编译的 backend 时在建立 pool 前失败。re-export 的 `sea_orm` 固定带 `with-chrono`、`with-json` 与 `with-uuid`；实体需要 `rust_decimal::Decimal` 或 `time` crate 的日期时间类型时，开启本 package 的 `decimal` 或 `time`，facade 对应 `seaorm-decimal` 与 `seaorm-time`，它们只在同时开启某个 `seaorm-*` 数据库 feature 时生效。应用可直接注册 `SeaOrmPlugin`，或通过 `kxed::plugins::seaorm` 便利 re-export 使用。本文代码按直接依赖写成 `kxed_plugin_seaorm::..`；只依赖 `kxed` 时 `kxed_plugin_seaorm::X` 写成 `kxed::plugins::seaorm::X`，`tenant` 与 `audit` 另有短路径 `kxed::tenant`、`kxed::audit`，`kxed_core` 的名字与 `AppCtxDatabase`、`PaginateJson`、`TenantScoped` 随 `kxed::prelude::*` 引入，完整换算见[官方插件总表的经 facade 使用](../README.md#经-facade-使用)。

## 后端

一级后端是 PostgreSQL、MySQL 与 TiDB，SQLite 用于单机与测试。TiDB Cloud 已实现（连接串见下），真实环境验证 UNKNOWN：证据只来自自建 TiDB v8.5.8（根 `compose.yaml` 的版本），seaorm 与其余 TiDB 轮次在 `23be8e3d` 上全部 PASS（[第 49 轮 R 段记录](../../docs/verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果)），TiDB Cloud 的 TLS、连接与事务限额的实际行为没有运行过，见 [已知问题](../../docs/KNOWN-ISSUES.md#tidb-cloud)。TiDB 走 MySQL 协议，使用 `mysql` feature 与 `mysql://` URL；SeaORM 对 TiDB 报告 `DbBackend::MySql`，所以方言靠 `kxed_plugin_seaorm::dialect(db).await?` 判断：MySQL 协议连接上它执行 `SELECT CAST(VERSION() AS CHAR) AS version`，版本串含 `-TiDB-` 时返回 `SqlDialect::TiDb`。`SeaOrmPlugin` 启动时做一次检测，结果经 `ctx.db_dialect()?` 读取。

TiDB Cloud 连接串（真实环境验证 UNKNOWN，见上）：

- 端口是 `4000`，用户名带集群前缀，形如 `<prefix>.root`。
- 必须开启 TLS 并校验证书与主机名：`mysql://<prefix>.root:<password>@<host>:4000/<db>?ssl-mode=VERIFY_IDENTITY`。
- Dedicated 集群使用控制台下载的 CA，另加 `ssl-ca=<path>`；Starter 集群的证书由公共 CA 签发，用系统根证书校验，不需要 `ssl-ca`。

TiDB 下有三类在 MySQL 上可用的写法不能使用：

| 写法 | TiDB 行为 | 替代 |
|---|---|---|
| 共享锁：`LockType::Share`、`lock_shared()`（生成 `LOCK IN SHARE MODE`） | 默认报错 1235 | 用 `LockType::Update` / `lock_exclusive()` 排他锁 |
| `FOR UPDATE SKIP LOCKED` | 语句成功但不跳过已锁行，领取类并发会重复处理 | 不使用；改用 `FOR UPDATE` 或 `NOWAIT` 加重试 |
| 只读事务：`SET TRANSACTION READ ONLY`、`AccessMode::ReadOnly` | 报错 1235 | 用普通事务 |

TiDB 须保持默认的悲观事务模式（`tidb_txn_mode = 'pessimistic'`），此时 `FOR UPDATE` 与 `NOWAIT` 语义与 MySQL 相同。审计列的时刻默认值在 TiDB 上是 `CURRENT_TIMESTAMP(6)`：TiDB 不接受 `DEFAULT (UTC_TIMESTAMP(6))`，SQLx 连接把会话时区设为 `+00:00`，默认值仍是 UTC。

## Config

`database.url` 使用 `SecretString`，startup 和 health 错误只返回稳定类别，不输出连接串或 credentials。连接、关闭失败与探测降级各记一条 `warn` 日志，字段 `kind` 是错误类别（如 `database`、`io`、`tls`、`pool_timeout`），`code` 是数据库错误码或 IO 错误种类，IO 与 TLS 错误另带系统描述 `error`。数据库拒绝连接（例如端口未监听）时 SQLx 在 acquire 期限内退避重试，期满记为 `pool_timeout`，不带 `code` 与 `error`；`io` 只来自拒绝连接以外的 IO 错误。没有数据库错误可分类的失败改带字段 `reason`：启动、身份检查、关池与探测超时是 `reason = "timeout"`，`require_writable` 下连到只读节点是 `reason = "read_only"`。探测日志里的 `reason = "timeout"` 与 `kind = "pool_timeout"` 都表示独立探测池在 `database.health_check_timeout` 内没有从数据库得到应答（拒绝连接、网络不可达或数据库过慢）。业务池占满本身不产生探测失败日志，另记一条 `reason = "pool_exhausted"` 的 `warn`。周期探测在未达到降级阈值的每次失败写 `warn`，达到阈值降级时写 `warn`，降级期间的后续失败写 `debug`，恢复写 `info`；这些日志带同样的 `kind`、`code` 或 `reason` 字段。

`kxed_plugin_seaorm::ErrorCause::of(&DbErr)` 给出同样的 `kind`、`code` 与系统描述（结构体字段 `detail`，日志写成字段 `error`），另有 `connection` 标出连接层故障：取不到连接、建连失败，SeaORM 包成 `Query`/`Exec` 的执行期 `io`、`tls`、`protocol`、`pool_timeout`、`pool_closed`、`worker_crashed`，以及服务端在执行中返回的连接类错误：SQLSTATE `08` 类，PostgreSQL `57P01`、`57P02`、`57P03`（服务端关停或尚未接受连接）、`57P05`（`idle_session_timeout` 断开）、`25P03`（`idle_in_transaction_session_timeout` 断开）与 `25006`（只读事务），MySQL 错误号 1053（服务端关停）、4031（空闲超时后服务端断开）、1290 与 1836（只读节点拒绝写入；1290 也用于 `--secure-file-priv` 等其他启动选项的拒绝），TiDB 错误号 9001、9002、9005（PD、TiKV 超时与 Region 不可用）。MySQL 与 TiDB 的这些错误号只带通用 SQLSTATE `HY000`，按错误号识别，`code` 字段仍是 SQLSTATE。依赖本 plugin 的组件据此把这类错误当作暂时不可用，而不是语句错误。

另一个独立字段 `transient` 标出连接仍可用、稍后重试同一语句可能成功的数据库错误：PostgreSQL SQLSTATE `57014`（语句被取消，含 `database.statement_timeout` 触发）、`55P03`（`lock_timeout`）、`40001`（序列化冲突）、`40P01`（死锁）、`53100`（磁盘满）、`53200`（内存不足）、`53400`（超出配置限制），MySQL 与 TiDB 错误号 3024（`max_execution_time` 超时）、1205（锁等待超时）、1213（死锁）、1317（语句被中断）、1038（排序内存不足）、1041（服务端内存不足），TiDB 错误号 9003（TiKV 繁忙）、9004（解锁超时）、9007（写冲突）、8022（事务重试失败）、8028（执行中 schema 变更）、8175（超出 `tidb_mem_quota_query`）、8176（超出实例内存上限），SQLite 扩展码 5、261、517、773（`SQLITE_BUSY` 族）与 6、262（`SQLITE_LOCKED` 族）。SQLite 的 `code` 字段是十进制扩展码，只在错误确实来自 SQLite 时按这组扩展码判断。`transient` 不影响 `connection`，健康探测的复查池只看 `connection`；按超时判定的错误对同一条慢语句是确定性的，调用方把它当作可重试时要另有发现手段。

handler 里对 SeaORM 的结果直接写 `?`，例如 `txn.commit().await?`：本 plugin 打开 `kxed-core` 的 `sea-orm` feature，`From<DbErr> for AppErr` 由 `kxed-core` 实现。分类口径：连接类 503 `database_unavailable`，锁与超时类 503 `database_busy`（两者 `class()` 为 `NotExecuted`），执行期断连 504 `database_connection_lost`（`Indeterminate`），唯一与外键冲突 409 `database_unique_violation`、`database_foreign_key_violation`，`RecordNotFound`、`RecordNotUpdated` 为 404 `not_found`（`Settled`，与 `AppErr::not_found()` 逐字节相同），后端不支持的操作 `DbErr::BackendNotSupported` 没有发出语句，是 500 `database_backend_unsupported`（`Settled`，`may_have_executed()` 为假），其余 500 `database_failed`（`Indeterminate`，`may_have_executed()` 为真，只在幂等时重发）；响应文本固定，`DbErr` 原文不进响应与 Debug。

| 失败阶段 | 重试 |
|---|---|
| 取连接与建连 | 语句还没发出，可以安全重试 |
| 执行期断连 | 语句可能已在服务端生效，结果未知，只有幂等操作可以直接重试，其余操作先核对结果再决定 |
| `transient` 为真的语句错误 | 连接仍可用，稍后重试同一语句可能成功 |

| key | default | contract |
|---|---:|---|
| `database.url` | `""` | 启用 plugin 时必须是已编译 backend 支持且不超过 8192 bytes 的 URL |
| `database.max_connections` | `20` | `1..=256` |
| `database.min_connections` | `1` | `0..=max_connections` |
| `database.startup_timeout` | `10s` | `1ms`..=`5m`，覆盖 connect 与方言检测；失败回滚取剩余预算，至少 `release_ping_timeout` |
| `database.acquire_timeout` | `5s` | `1ms`..=`5m`；SQLx 没有独立的建连超时，池内新建连接也受这个期限约束 |
| `database.idle_timeout` | `10m` | `null` 或 `1s`..=`1year` |
| `database.max_lifetime` | `30m` | `null` 或 `1s`..=`1year` |
| `database.statement_timeout` | `30s` | `null`（关闭）或 `1ms`..=`24h`；PostgreSQL 为连接参数 `statement_timeout`，MySQL 与 TiDB 为每条新连接建立时执行的 `SET SESSION max_execution_time`（MySQL 只约束只读 `SELECT`），SQLite 没有语句期限，值不生效 |
| `database.health_check_interval` | `30s` | `1s`..=`24h` |
| `database.health_check_timeout` | `2s` | `1ms`..=`5m` |
| `database.health_check_failure_threshold` | `3` | `1..=100`，连续失败达到该次数才降级 readiness |
| `database.release_ping_timeout` | `null` | `null` 或 `1ms`..=`5m`；连接归还检查的期限，`null` 取 `health_check_timeout` 与 `acquire_timeout` 中较大者 |
| `database.require_writable` | `false` | 只接受 `postgres:`/`postgresql:`/`mysql:` URL，SQLite 设置时启动前失败；开启后健康探测查询 PostgreSQL `pg_is_in_recovery()` 或 MySQL/TiDB `@@global.read_only`，连到只读节点算一次探测失败，归还检查发现只读节点时关闭该连接。URL 本来就指向只读副本时保持关闭 |
| `database.sqlx_logging` | `false` | 交给 SeaORM/SQLx 的 statement logging 开关 |
| `database.slow_statement_threshold` | `0s` | `0s`（关闭）或 `1ms`..=`1m`；执行不短于它的语句写一条慢语句日志，见[慢语句与数据库指标](#慢语句与数据库指标) |
| `database.slow_statement_level` | `warn` | `trace`、`debug`、`info`、`warn`、`error`；慢语句日志的级别，阈值为 `0s` 时不生效 |
| `database.sqlite_journal_mode` | `null` | `null` 或 `delete`、`truncate`、`persist`、`memory`、`wal`、`off`；只接受 `sqlite:` URL，`null` 沿用 SQLite 默认与文件已有的模式 |
| `database.connections.<name>.url` | 无 | 每个具名连接必填，规则同 `database.url`；`<name>` 是 1 到 64 个小写字母、数字或下划线，见[具名连接](#具名连接) |
| `database.connections.<name>.max_connections` | 沿用 `database.max_connections` | 规则同 `database.max_connections` |
| `database.connections.<name>.min_connections` | 沿用 `database.min_connections` | 规则同 `database.min_connections`；不写时取 `database.min_connections` 与本连接上限中较小者 |
| `database.connections.<name>.require_writable` | `false` | 规则同 `database.require_writable`，按本连接的 URL 判定，不沿用主连接的值 |
| `database.connections.<name>.sqlite_journal_mode` | `null` | 规则同 `database.sqlite_journal_mode`，按本连接的 URL 判定，不沿用主连接的值 |

时长取 humantime 文本，例如 `500ms`、`30s`、`10m`；`1year` 按 365.25 天计。整数或带 `_ms`、`_secs` 后缀的旧键在启动前报错。`database` 下表外的 key 按 [配置合同](../../docs/CONFIGURATION.md) 的 typed section unknown-field 规则在启动前拒绝。`config show` 隐藏 `database.url` 与整个 `database.connections` 子树。

SQLite 内存库（`sqlite::memory:` 或带 `mode=memory` 的 URL）在最后一条连接关闭时销毁，而池按 `idle_timeout` 与 `max_lifetime` 回收连接时不考虑 `min_connections`。使用内存库时 plugin 在池外另持一条连接，库和数据保留到 plugin shutdown，池的回收设置照常生效。内存库只存在于本进程，不适合多进程共享数据。

每个进程对同一数据库最多占用 `database.max_connections + 1` 个连接，多出的 1 个是健康探测池。PostgreSQL 与 MySQL 的探测池按需建立；SQLite 下 SeaORM 建池时要查询 `sqlite_version()`，探测池在 ready 阶段就建连一次，这条连接空闲满 `database.idle_timeout` 后才释放。`sqlite::memory:` 每次解析都得到一个新的内存库，探测池连的不是业务库，业务池占满时的复查只能证明 SQLite driver 可用。Task 存储指向同一数据库时再加 `tasks.storage.max_connections`（默认 4）。N 个进程的总需求是 `N × (database.max_connections + 1 + tasks.storage.max_connections)`，N 按滚动升级峰值计（副本数加 `maxSurge`），这个总数加上运维与迁移连接必须低于数据库服务端上限（PostgreSQL `max_connections` 默认 100）。例如 5 个进程使用默认值共需 125 个连接，超过 PostgreSQL 默认上限，需下调 `database.max_connections` 或提高服务端上限。

多个进程共用一个 SQLite 文件时设置 `wal`：默认的 rollback journal 下，一个停在读事务里的进程（例如被冻结）会让其他进程的写入持续 BUSY，直到超过 SQLx 的 busy timeout 报错。`wal` 不适合网络文件系统，SQLite 要求 WAL 的所有进程在同一主机上。几个进程同时首次把同一文件切到 WAL 时，锁升级直接返回 `SQLITE_BUSY` 或 `SQLITE_LOCKED`，不经过 busy handler；`DatabaseConfig::connect()` 在 `database.startup_timeout` 内重试这两类错误，`SeaOrmPlugin` 建池走同一入口。

需要在 plugin 启动之前拿到连接的应用（例如先建账户 service 再组装 `App`）读 typed section 后调用 `connect()`：`repository.config::<DatabaseConfig>()?.connect().await?`，得到的连接池与 `SeaOrmPlugin` 按同一配置建出，含归还检查与语句期限。把它交给 `SeaOrmPlugin::from_connection(connection)` 注册：`start` 不再连库，直接用这个池检测方言并提供 `DatabaseConnection` state，健康探测（含复查池与 `require_writable`）和停机关池与 `SeaOrmPlugin::new()` 相同；后面照常接 `.migrate::<Migrator>(lock)`，迁移时机与 `migrate` 命令同[业务表迁移](#业务表迁移)。

复查池与 SQLite 内存库判定按 `database.url` 建出，所以交进来的池必须连着同一个库：ready 时比对两边的服务器与库（PostgreSQL 为 `current_database()` 与 `pg_control_system()` 的 `system_identifier`，MySQL 为 `@@server_uuid` 与 `DATABASE()`，SQLite 为主库文件路径；TiDB 的 `server_uuid` 是固定全零值，只比 `DATABASE()`），不一致时以配置错误启动失败，错误文本不带 URL 与凭据；两个内存 SQLite 没有可比的库名，不做这项比对。不注册时这个池没有健康探测与 graceful close，由应用自己持有和关闭。

两边不一致时的报错是 `database: the pool given to SeaOrmPlugin::from_connection and database.url are not the same database`；PostgreSQL 的连接角色被收回 `pg_control_system()` 的执行权限（缺省对所有角色开放）时报 `database identity check failed`。`database.url` 经代理按连接分发到多台 MySQL（ProxySQL 的读写规则、HAProxy 前置的 Galera 或 PXC、组复制多主）时，两个池可能落在不同节点，启动随之失败，修法是让交进来的池与 `database.url` 固定连到同一台主库。`SeaOrmPlugin::new()` 的业务池与复查池按同一个 `database.url` 建立，只比库名，不受代理分发影响。

`new()` 能在这类代理后启动，但 Task 的 `.within` 与 auth、Fly 的 `delete_user_within` 按 `@@server_uuid` 比对事务落到的节点，事务落在另一台时返回 500 `task_transaction_database_mismatch` 或 `account_transaction_database_mismatch`，结果随连接的落点随机变化。`seaorm` 轮次在 mysql 上用 `tests/proxy_topology.rs` 验证：两台 MySQL 前放一个按连接轮转的代理，`new()` 每次都启动成功，同时持有的事务一部分通不过 `same_table`；`from_connection` 交进来的池与复查池落在不同节点时报上面的错误。这些入口要求业务事务与目标表固定连在同一台 MySQL。

PostgreSQL 上同样的比对靠 `system_identifier` 区分集群：`task-sql`、`auth` 与 `fly` 的 pg 轮次各起两台刚 initdb 的集群，在同名库里按同样顺序建表，两边库名与表 OID 相同，另一集群上的事务照样按别的库拒绝。托管 PostgreSQL（RDS、Aurora、Cloud SQL 等）是否给普通角色保留 `pg_control_system()` 的执行权限未验证，本机只能运行自建的 PostgreSQL；部署到托管服务前用应用的连接角色执行 `SELECT system_identifier FROM pg_control_system()`，能返回一行才能使用这些入口与 `from_connection`。

## State 与 lifecycle

Plugin start 在 startup timeout 内建立 SeaORM pool 并检测方言，成功后发布 `DatabaseCapability`（方言与是否进程内库）与 `DatabaseConnection`；方言检测失败或超时、SQLite 内存库保活连接建立失败或 state 冲突时关闭新 pool 并启动失败，关闭的期限取剩余 startup 预算，不足 `database.release_ping_timeout` 时按它算，超时失败后关闭不会因预算归零而必然超时；关闭失败或超时时返回 `PluginError::Rollback`，`primary` 保留 state 冲突，关闭错误列在 `errors` 中。

handler 用 `AppCtxDatabase` 的 `ctx.db()?` 取连接（facade prelude 在 `seaorm-*` feature 下引入，等同 `ctx.require_state::<DatabaseConnection>()?`），`DbErr` 直接 `?` 转成 `AppErr`，按失败分类映射状态码与 code，原文不进响应：

```rust
use kxed_core::{AppCtx, AppErr};
use kxed_plugin_seaorm::sea_orm::ConnectionTrait;
use kxed_plugin_seaorm::AppCtxDatabase;

async fn archive_expired(ctx: AppCtx) -> Result<&'static str, AppErr> {
    let db = ctx.db()?;
    db.execute_unprepared("UPDATE tickets SET archived = 1 WHERE expires_at < CURRENT_TIMESTAMP")
        .await?;
    Ok("archived")
}
# fn main() {}
```

request acquire 不逐次 ping，只对空闲满 60 秒的池内连接在借出前 ping 一次，空闲期被服务端、代理或防火墙断开的连接因此不会借给业务；managed periodic probe 先探测再等待地负责 readiness。探测先在业务池上 ping；在 `database.health_check_timeout` 内拿不到池连接时，改用 ready 阶段建立的独立单连接探测池复查，由复查结果决定这次探测成败，所以业务把池占满不会让 readiness 转红，数据库本身无响应仍会。业务池 ping 遇到连接层错误（`ErrorCause.connection` 为真，池已关闭除外）时同样交给探测池复查：复查成功说明只是这条池内连接已死，这次探测计为成功，死连接在归还时被关闭。开启 `database.require_writable` 时，业务池与复查池的探测都改为查询只读状态，连到只读节点计为一次失败，日志 `kind = "read_only"`，所以主库被降为只读而不断开连接时 readiness 按阈值转红。业务池 ping 超时（拿不到连接，或拿到的连接不应答）而复查成功时，这次探测计为成功，同时 `kxed_database_pool_exhaustion_total` 加 1 并写 `pool_exhausted` 告警：池被负载占满与池被卡住的连接占满在探测上无法区分，摘掉 readiness 会在全部实例同时饱和时放大成整体不可用，所以只暴露指标，由告警规则按该计数的持续增长判断池被卡住。

连接归还池时先执行以 `database.release_ping_timeout` 为上限的归还检查，超时即硬关闭该连接，归还时已经半开的连接不会无限期占住池名额。

请求被取消时（例如 `server.http.handler_timeout` 到期或客户端断开），`db.begin()` 可能在 `BEGIN` 已发出、回复未到时被丢弃：SQLx 收到回复后才把事务计入深度，`Drop` 因此不排 ROLLBACK，服务端却已开了事务。这样的连接原样回池后，之后的 autocommit 写入会落进这个事务，连接关闭时一并回滚丢失，期间取得的行锁也不释放。归还检查按 backend 结束或丢弃这类连接：MySQL 与 TiDB 执行 `ROLLBACK`，事务外是空操作；PostgreSQL 执行 `SELECT now() = statement_timestamp(), pg_is_in_recovery()`，simple query 协议下事务外两个时刻相同，不同即关闭连接，不用 ROLLBACK 是因为它在事务外会产生 WARNING；SQLite 的 worker 自己回滚未确认的 `BEGIN`，只做 ping。开启 `database.require_writable` 时，归还检查同时发现只读节点并关闭连接。

MySQL 与 TiDB 上还有一种回包错位：SQLx 的 ping 与预处理在请求已发出、回包未到时被取消（例如健康探测在数据库冻结期间到期），不登记这份待读的回包，连接回池后每条语句读到的都是上一条语句的回复，`BEGIN` 读到不带事务标志的 OK 而报 `BeginFailed`，回给请求的是 500 `database_failed`，查询可能拿到别的请求的结果。所以归还检查在 `ROLLBACK` 之后再查一次本次递增的序号（开启 `database.require_writable` 时同一条语句一并读只读状态），读回的不是这个序号就按出错硬关闭连接。数据库冻结恢复后的第一批请求因此不会借到错位的连接。

第二个数据库写成 [具名连接](#具名连接)。plugin 之外的组件自建 SeaORM 连接池时用 `kxed_plugin_seaorm::bound_release(&mut options, limit, statement_timeout)` 装上同样的归还检查（含 MySQL 的回包错位检查，不含只读判定）与语句期限（`None` 不设期限）；SeaORM 每个 backend 只保留一个 `map_sqlx_*_pool_opts` 回调，之后再调用会替换它。

SQLx 0.9 在 `after_release` 通过后仍执行一次自带的归还 ping，它没有期限，`PoolOptions` 也没有关闭它的选项（`test_before_acquire` 只作用于 acquire），每次归还因此多一次数据库往返；归还在后台任务里完成，不阻塞请求。剩余窗口在归还检查与这次 ping 之间：检查刚得到应答、连接随即变成半开或数据库在这一刻停止应答时，SQLx 的 ping 会占住这个池名额，直到操作系统判定 TCP 断开。请求取消了执行中的语句时，归还检查要先读完该语句剩余的结果，所以慢库上归还检查的耗时接近被取消语句的剩余执行时间；期限默认取健康探测与 acquire 期限中较大者，不跟随更短的健康探测期限。

归还检查超时或出错（含回包错位）时连接被硬关闭，`kxed_database_release_close_total{reason="timeout"|"error"}` 加 1，SQLx 另写一条 `error from after_release` 的 `warn`；发现残留事务或只读节点时连接被正常关闭，分别记 `reason="transaction"` 与 `reason="read_only"`。硬关闭只断开客户端一侧，数据库仍在执行被取消的语句直到它结束或服务端发现断开，这段时间内服务端看到的连接数可以超过 `database.max_connections`；该计数持续增长说明语句经常在执行中被取消且数据库偏慢，应调大 `database.release_ping_timeout` 或调小 `database.statement_timeout`（默认 30s）限制语句在服务端的存续时间（MySQL 的 `max_execution_time` 只约束只读 `SELECT`），并按这部分余量预留服务端连接上限。执行中的语句卡在半开连接上时仍占用名额，直到操作系统判定 TCP 断开；服务端的 `statement_timeout` 对半开连接不起作用。

readiness 按连续失败 `database.health_check_failure_threshold` 次转红、一次成功恢复，降级的作用范围与 [kxed-plugin-redis](../redis/README.md) 的健康检查相同：只摘 LB 流量，不关闭 admission，也不触发 Resident 冷迁移。

shutdown 调用 SeaORM close，等待 lifecycle 总窗口的 10% 与 `database.release_ping_timeout` 加 250 ms 中较长者，不超过剩余 deadline。连接池关闭要等全部借出的连接归还：被取消语句的连接在归还检查读完剩余结果之前一直占着名额，最迟在归还检查期限处被硬关闭，所以关池等到这个期限之后；借出未还的连接会让它一直等下去，到期后记 `database close timed out`（字段 `pool` 是 `business` 或 `probe`，`in_use` 是此刻仍借出的连接数），其后 plugin 的 shutdown 共用剩下的期限。`kxed_plugin_seaorm::close_budget(&ctx, limit)` 给出同样的等待时长，自建连接池时传入 `bound_release` 用的期限。直接 package consumer 从 `AppState` 取得 `DatabaseConnection`，ORM query 和 entity API 继续由 SeaORM 提供。

## 具名连接

报表库、旧系统库这类第二个数据库写在 `database.connections.<name>` 下，由同一个 `SeaOrmPlugin` 管理，handler 用 `ctx.db_of("analytics")?` 取连接池：

```toml
[database]
url = "postgres://app@db/app"

[database.connections.analytics]
url = "postgres://report@warehouse/analytics"
max_connections = 5
```

```rust
use kxed_core::{AppCtx, AppErr};
use kxed_plugin_seaorm::sea_orm::ConnectionTrait;
use kxed_plugin_seaorm::AppCtxDatabase;

async fn refresh_report(ctx: AppCtx) -> Result<&'static str, AppErr> {
    let analytics = ctx.db_of("analytics")?;
    analytics.execute_unprepared("REFRESH MATERIALIZED VIEW daily_orders").await?;
    Ok("refreshed")
}
# fn main() {}
```

- 环境变量写法是 `KXED__DATABASE__CONNECTIONS__ANALYTICS__URL`。具名连接的 url 同样是 `SecretString`，校验、启动与健康检查的错误只带连接名，不带连接串。
- 只有 `url` 必填。`max_connections` 与 `min_connections` 不写时沿用 `database.*`；`startup_timeout`、`acquire_timeout`、`idle_timeout`、`max_lifetime`、`statement_timeout`、健康探测、归还检查与慢语句设置一律沿用 `database.*`；`require_writable` 与 `sqlite_journal_mode` 按本连接的 URL 判定，缺省关闭。
- `start` 在主连接之后、发布 state 之前逐个建池，共用 `database.startup_timeout`。任一具名连接建不起来时启动失败，已建的具名池与主池都被关闭，错误是 `named database \`<name>\` connection failed`。SQLite 内存库同样在池外保活一条连接。
- `ready` 之前每个具名连接都要应答一次，失败时启动失败。之后每个 `database.health_check_interval` 探测一次，失败写一条 `warn`（字段 `connection` 是连接名），恢复写 `info`，**不影响 readiness**：报表库这类从属库不可用时摘掉全部实例会让主业务一起停摆，用到它的请求自己得到 503 `database_unavailable`。
- shutdown 在同一个关池期限内关闭全部具名池，超时记 `database close timed out`（字段 `pool` 是 `named`）。
- `ctx.db_of(name)` 的名字不在配置里时是 500 `database_connection_missing`（`kxed_plugin_seaorm::DATABASE_CONNECTION_MISSING`）；没有注册 `SeaOrmPlugin` 时是 500 `state_not_registered`。`ctx.db_connections()?` 拿到全部具名连接，`names()` 列出名字。
- 每个具名连接每进程占 `max_connections` 个连接，不另建探测池；总连接数估算把它们加进上节的公式。语句耗时直方图 `kxed_database_query_duration_seconds` 同样装在具名连接上，与主连接共用序列；连接池 gauge 只导出主连接。
- 迁移、Seeder 与 `migrate` 命令只作用于主连接。具名连接的表结构由那个库的所有者维护。

具名连接与主连接一样没有进程内状态，N 个进程各自建池，连接数按进程数相乘。

### 读写分离

只读副本配成一个具名连接，再用 `database.read_connection` 指向它，只读查询改用 `ctx.read_db()?`：

```toml
[database]
url = "postgres://app@primary/app"
read_connection = "replica"

[database.connections.replica]
url = "postgres://app@replica/app"
```

- `ctx.read_db()?` 在配了 `read_connection` 时返回那个具名连接，没配时返回主库，代码不随部署改。名字不在 `database.connections` 里时 `config check` 与启动都以配置错误拒绝。
- sticky 只在一个 HTTP 请求之内：同一请求里调用过 `ctx.db()`（含 `ctx.transaction`）之后，`read_db` 返回主库，刚写入的行不会因复制延迟读不到；下一个请求重新取副本。Task、Cron、命令、WebSocket 连接任务与 `ctx.after_response` 的闭包不在请求作用域里，`read_db` 总是副本，写后要立即读到时直接用 `ctx.db()?`。
- 框架替你调用 `ctx.db()` 的地方同样触发 sticky：handler 参数里有 `Found<E>` 或 `FoundWithTrashed<E>` 时，提取器在主库上取行，这个请求之后的 `read_db` 都是主库。
- 不做查询自动分流：`ctx.db()?` 上的读照样走主库，只有显式调用 `read_db` 的查询走副本。副本落后于主库，读到的是复制延迟之前的数据。
- 副本与其他具名连接一样建池、探测与关池，不可用时不影响 readiness，用到它的请求得到 503 `database_unavailable`。

## 连接句柄

本 crate 收连接的公开入口都收 `&impl AsConnection`：`PaginateJson` 的三个方法、`#[tenant]` 与 `#[lock_version]` 生成的方法、`TenantInsert`、`TenantInsertMany` 与 `TenantUpdateMany` 的执行方法、`tenant::*_in`、`lock_version::update_checked`、`audit::soft_delete` 等三个批量函数与 `audit::add_columns`、`dialect`、`schema_current`、`lock_for_ddl`、`fence::FencedTable` 的 `claim` 与 `commit`，以及 `testing` 的 `FactoryBuilder::create` 与 `create_one`。`AsConnection` 由 `DatabaseConnection`、`DatabaseTransaction`、迁移里 `manager.get_connection()` 给出的连接与它们的 `Arc` 实现，`ctx.db()?`、`ctx.db_of(name)?` 返回的 `Arc` 与事务闭包里的 `txn` 直接写 `&db`、`&txn`。

SeaORM 自己的 `.all`、`.one`、`.exec` 与 `ActiveModelTrait::insert` 对 `ConnectionTrait` 泛型，传 `Arc` 时写 `&*db` 取出连接。`transaction(&db, ..)`、`migrate_serialized(&db, ..)` 这类收 `&DatabaseConnection` 的函数靠自动解引用，同样写 `&db`。

## 事务与冲突重试

`ctx.transaction(attempts, work)` 在 `ctx.db()` 上开一个事务执行 `work` 并提交。`work` 或提交得到 503 `database_busy` 时回滚并整段重放，最多执行 `attempts` 次，用尽时返回最后一次的错误；其余错误回滚后原样返回，不重放。具名连接写 `ctx.transaction_of("analytics", attempts, work)`，规则相同，名字没有配置时是 500 `database_connection_missing`；手里只有连接池时用自由函数 `kxed_plugin_seaorm::transaction(&db, attempts, work)`。

```rust
use kxed_core::{AppCtx, AppErr};
use kxed_plugin_seaorm::sea_orm::ConnectionTrait;
use kxed_plugin_seaorm::AppCtxDatabase;

async fn transfer(ctx: AppCtx) -> Result<&'static str, AppErr> {
    ctx.transaction(3, |txn| async move {
        txn.execute_unprepared("UPDATE accounts SET balance = balance - 10 WHERE id = 1").await?;
        txn.execute_unprepared("UPDATE accounts SET balance = balance + 10 WHERE id = 2").await?;
        Ok(())
    })
    .await?;
    Ok("transferred")
}
# fn main() {}
```

- 闭包收到 `Arc<DatabaseTransaction>`，语句写在 `&*txn` 上，`?` 照常把 `DbErr` 转成 `AppErr`。闭包每次重放都从头执行，事务之外的副作用（发消息、调外部接口、提交 Task）放到 `transaction` 返回之后；需要与事务同提交的 Task 用 `.within(&txn)`。闭包返回后事务句柄不能还被别处持有，否则 500。
- 重放的判据是 503 `database_busy`，即 [Config](#config) 里 `transient` 为真的错误：死锁、序列化冲突、锁等待超时与 SQLite BUSY/LOCKED，也包括语句超时与数据库资源耗尽。后两类重放多半同样失败，所以 `attempts` 取小值，通常是 3。连接类错误（503 `database_unavailable`）与执行期断连（504）不重放。
- 第 n 次重放前的退避基数是 10ms×2^(n-1)，最多 160ms，实际等待在基数的 50% 到 100% 之间随机取，两个相撞的事务不会按同一节奏重放后再次相撞。`ctx.transaction` 在等完退避会越过 `ctx.deadline()`（HTTP handler 期限或 Task 期限）时不再重放，返回这次的 `database_busy`；直接调用 `kxed_plugin_seaorm::transaction` 不看期限。`attempts` 为 0 时按 1 次算。SQLite 上事务以 `BEGIN IMMEDIATE` 开始，读后写的事务不会因为升级写锁得到 BUSY。

## 乐观锁

并发编辑同一条记录时，`#[lock_version]` 生成的 `model.update_checked(db)` 让后提交的人得到 409，而不是静默覆盖先提交的人。开启任一 `seaorm-*` facade feature 时写 `#[kxed::lock_version]`，泛型函数是 `kxed::lock_version::update_checked`：

```rust
use kxed_core::{AppCtx, AppErr};
use kxed_plugin_seaorm::sea_orm::{self, entity::prelude::*, ActiveValue::Set};
use kxed_plugin_seaorm::AppCtxDatabase;

#[kxed_plugin_seaorm::lock_version]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "articles")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub title: String,
    pub lock_version: i64,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}

/// `version` 是编辑表单读出记录时带下来的版本。
async fn rename(ctx: AppCtx, id: i64, version: i64, title: String) -> Result<Model, AppErr> {
    let db = ctx.db()?;
    let change = ActiveModel {
        id: Set(id),
        title: Set(title),
        lock_version: Set(version),
    };
    change.update_checked(&db).await
}
# fn main() {}
```

| 参数 | 默认 | 含义 |
|---|---|---|
| `column = "lock_version"` | `"lock_version"` | 版本列的字段名，字段类型写成字面 `i64`；建表时给它 `NOT NULL DEFAULT 0` |

- `model.update_checked(db)` 按主键更新：WHERE 带「版本等于 `model` 里的版本」，SET 把版本加一。版本不符或行已删除时是 409 `database_version_conflict`（`lock_version::VERSION_CONFLICT`），不写入，客户端重新读取再提交。
- `model` 的版本列要带读到的值：`Model::into_active_model()` 带出，或表单回传后 `Set`。版本列没有值时是 500，它是调用方的错误。
- `ActiveModelBehavior` 的 hook 照常调用，`#[audit]` 实体照常盖 updated_*；版本在 `before_save` 之后写入，hook 改不了它。
- 只有经 `update_checked` 的更新检查版本。`ActiveModel::update`、`update_many` 与原生 SQL 不检查也不加版本，要让它们参与并发检测就把版本加一写进同一条语句。
- 实体同时写了 `#[tenant]` 时，生成的方法是 `model.update_checked(&ctx, db)`，不传租户编译失败；两个宏先后不限。WHERE 同时带租户条件，SET 把租户列写回当前租户，行不在当前租户内与版本冲突是同一个结果，409 `database_version_conflict`。
- 泛型代码用 `lock_version::update_checked(db, model)` 与租户版本 `tenant::update_checked_in(&ctx, db, model)`。前者不带租户条件，不要用在 `#[tenant]` 实体上。

版本只存在数据库里，N 个进程读写同一行时的检测结果与一个进程相同。

## 业务表迁移

开启本 package 的 `migration` feature（facade 为 `seaorm-migration`，需同时开启某个 `seaorm-*` 数据库 feature）后，`kxed_plugin_seaorm::sea_orm_migration` 再导出与 `sea_orm` 同版本的 `sea-orm-migration`，不带它的 CLI。应用用 `MigratorTrait` 列出 `MigrationTrait` 实现，在启动时对连接或事务执行 `Migrator::up(&db, None)`；已执行的迁移记在 `seaql_migrations` 表里，重复启动不重做。

建业务表的写法是在注册时登记迁移：`SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("app.migrations"))`。服务进程的 `start` 连库、检测方言之后、发布 `DatabaseConnection` 之前串行执行迁移，迁移失败即启动失败并关池，应用代码不会拿到缺表的连接。

应用 binary 的命令进程（`./app <command>`）启动 plugin 时不自动迁移，迁移交给下面的命令，它们与服务进程的自动迁移用同一把锁。后四条是破坏性命令，终端上要确认，非交互环境要带 `--force`：

| 命令 | 作用 |
|---|---|
| `migrate status` | 列出全部迁移与状态（`applied`、`pending`），只读，不建 `seaql_migrations` 表 |
| `migrate up [--steps <n>]` | 执行最早的 n 个待执行迁移，缺省全部，列出本次执行的迁移 |
| `migrate down [--steps <n>]` | 从最近执行的迁移开始回滚 n 个，缺省 1，列出本次回滚的迁移 |
| `migrate reset` | 回滚全部已执行的迁移，等于步数取全部的 `migrate down` |
| `migrate refresh [--seed]` | 先 `migrate reset` 再 `migrate up`，逐行列出 `rolled back` 与 `migrated` 的迁移 |
| `migrate fresh [--seed]` | 不经 `down`：删掉业务表后执行全部迁移，列出 `migrated` 的迁移 |

`--seed` 在迁移完成后执行登记的 [Seeder](#seeder)，输出多出 `seeded` 行；没有登记 seeder 时命令在确认提示之前拒绝，不会先删表。迁移成功而 seeder 失败时，命令照常列出已完成的步骤，再报告 seeder 的错误。

`migrate reset` 与 `migrate refresh` 经 `MigrationTrait::down` 回滚，失败的报告方式与下文的 `migrate down` 相同。`migrate refresh` 的回滚与重新执行是先后两次取锁；回滚成功而重新执行失败时库停在已回滚状态，命令列出回滚掉的迁移后报错，修好迁移再运行 `migrate up`。

`migrate fresh` 给改写过迁移或迁移没有 `down` 的开发库用。它在迁移锁下删除当前库（PostgreSQL 为当前 schema）里名字不以 `kxed_` 开头的全部表与视图，连同 `seaql_migrations` 与 PostgreSQL 的 enum 类型，再执行全部迁移：

- 框架自己建的表都以 `kxed_` 开头且表名不可配置（Task 与 Cron 的 `kxed_task_*`、`kxed_cron_*`，`kxed_session_records`，`kxed_auth_*`），它们与其中的数据不受影响。排队中的 Task 仍会执行，引用了已删业务行的 Task 由应用自己处理。
- 不属于 `Migrator` 的其他表同样被删，与 Laravel `migrate:fresh` 删除全部表的行为一致。业务表不要以 `kxed_` 开头，否则 `fresh` 不删它，重跑迁移时建表失败。
- 并进 `Migrator` 的官方 plugin 迁移如果建的是 `kxed_` 开头的表（notify 的 `kxed_notifications`、`kxed_notify_outbox`、`kxed_notify_dead_letter`），`fresh` 不删这些表，它们的迁移用 `CREATE TABLE IF NOT EXISTS` 重跑成功，站内信、待投递与死信数据都留着。要连它们一起清空时用 `migrate reset` 或 `migrate refresh`，经各迁移的 `down` 删表。
- PostgreSQL 与 SQLite 上删表与迁移在一个事务里，失败时整体回滚。MySQL 与 TiDB 的 DDL 隐式提交，失败时已删的表不恢复，修好后重新运行。
- 这三条命令改的是全部进程共用的库。正在服务的进程会读到表不存在或数据清空，先停掉它们再运行。

`migrate down` 只能回滚实现了 `MigrationTrait::down` 的迁移，`down` 由应用自己写，通常是删掉 `up` 建的表或列。没有实现 `down` 的迁移让命令以 1 退出，报 `migration <name> has no down()`（`--json` 的 code 是 `migration_no_down`）。回滚中途失败时，PostgreSQL 与 SQLite 把这一次回滚整体撤回；MySQL 与 TiDB 的 DDL 隐式提交，失败之前回滚掉的迁移保持已回滚，命令先列出它们，再报告失败的迁移。失败之后连迁移状态也读不出来时，命令不列表，在错误里写明留下了哪些回滚未知，先运行 `migrate status` 确认再重试；`RollbackError::state_unknown` 是同一件事。

注册了 `SeaOrmPlugin` 但没有调用 `.migrate::<Migrator>(..)` 时，这些命令仍然出现，执行时报错并以 1 退出（422，`--json` 的 code 是 `migration_not_registered`）。`database.url` 是 SQLite 内存库时它们以 69 拒绝并报 `the database is process-local`：命令进程连到的是它自己的空库，迁移不会落到服务进程。应用自己读写数据库的命令在开头调用 `DatabaseCapability::require_shared(ctx)?` 得到同一个结论。应用自己的启动档命令要用到新表时，先运行 `migrate up`，或先启动一次服务。代码里经 state `SeaOrmMigrations` 调用同样的 `status`、`up`、`down`、`reset` 与 `fresh`（refresh 是 `reset` 之后再 `up`），`down` 与 `reset` 失败时返回 `RollbackError`，其中有失败的迁移名与留在库里的已回滚迁移。

`database.url` 是相对路径的 SQLite 文件（例如 `sqlite://app.sqlite?mode=rwc`）时按进程的工作目录解析。命令进程在另一个目录执行、该文件不存在时，`start` 不连库，以 69 退出并写出解析后的绝对路径，不新建一份空库；回到服务进程的工作目录执行，或把 URL 写成绝对路径。服务进程照常按 `mode=rwc` 建库。

迁移串行执行：一个进程取得锁并迁移，其余进程等锁，拿到锁时迁移已经记录，不再执行。锁名全集群一致，1 到 64 个字符，等待上限默认 60s，用 `MigrationLock::with_wait` 调整。各后端的取锁方式：

| 后端 | 方式 | 边界 |
|---|---|---|
| PostgreSQL | 迁移事务里先 `SET LOCAL lock_timeout`，再 `pg_advisory_xact_lock(hashtextextended(<锁名>, 0))` | 锁随事务提交或回滚释放；DDL 参与事务，迁移失败整体回滚 |
| MySQL、TiDB | 在迁移事务的同一条连接上 `GET_LOCK(<锁名>, <秒>)`，迁移后在这条连接上先结束事务再 `RELEASE_LOCK` | DDL 隐式提交，锁只保证串行、不保证原子，迁移要写成失败后可以重跑；TiDB 把等待上限限制在 1s 到 3600s |
| SQLite | `SqliteTransactionMode::Immediate` 事务，第一个进程持有写锁 | 排队上限是连接的 `busy_timeout`（sqlx 默认 5s），不受 `MigrationLock::with_wait` 约束 |

PostgreSQL、MySQL 与 TiDB 的锁挂在持锁进程的连接上。持锁进程崩溃或被杀时连接随之关闭，服务端释放锁，等锁的进程在 `with_wait` 内取得锁并执行迁移，每个迁移只执行一次；持锁进程被冻结（SIGSTOP、虚拟机暂停）时连接还在，锁一直被占，等锁的进程到期报错、启动失败，持锁进程恢复后照常完成迁移。两种情形由 `seaorm` 轮次的 `tests::backend::migration_process` 用真实子进程验证。

service 要拿着连接才能构造、所以在 `App::plugins_with` 的闭包里先用 `DatabaseConfig::connect` 建池的应用，把池交给 `SeaOrmPlugin::from_connection(db).migrate::<Migrator>(lock)`：迁移仍由 plugin 的 `start` 执行，服务进程自动迁移、命令进程不迁移，`migrate` 命令照常可用。闭包在服务进程与每条启动档命令里都执行，里面不要调用 `migrate_serialized`，也不要写初始数据，否则 `./app stat` 这样的只读命令也会改表结构；每个环境都要有的初始数据写成迁移，演示与开发数据写成 [Seeder](#seeder)（Fly 账户另有 [`fly` 命令](../../docs/FLY.md#账户运维命令)）。其他 package 提供的表（例如 `SeaOrmAccountService::migrations()` 返回的 Fly 账户表）并进应用自己的 `Migrator::migrations()`，与业务表在同一把锁下执行。

登记迁移的示例见 `examples/resident-sql/src/main.rs`。

不进 `Migrator`、每次启动都执行的幂等建表（Auth 记录表、账户表、Session 表与 Search 同步表）先调用 `schema_current(&db, &probes, &indexes)` 只读目录：`probes` 是逐表的 `SELECT <全部列> FROM <表> WHERE 1 = 0`，`indexes` 是全部索引名，返回 `true` 时跳过 DDL。PostgreSQL 的 `CREATE INDEX IF NOT EXISTS` 无事可做也先拿表锁，MySQL 的 `CREATE TABLE IF NOT EXISTS` 要等写事务的 metadata lock，跳过之后写事务持锁期间启动的进程不排队。确实要建时，PostgreSQL 在事务里先调用 `lock_for_ddl(&transaction, (key1, key2))`：它设 5s 的 `lock_timeout` 并取事务级 advisory lock，写事务持锁超过上限时启动失败，不让排在锁队列里的 DDL 阻塞后续写入。

### 滚动发布与迁移兼容

滚动发布时新版本的第一个进程在 `start` 里执行迁移，此后到旧进程全部下线之前，旧版本的代码一直在新的表结构上读写。每次发布的迁移都要让上一个版本照常运行，结构变化按「先加后删」分两次发布：

- 加列：新列可空或带默认值，旧版本不写它的 `INSERT` 照常成功；新代码读到旧版本写的行时按空值或默认值处理。加 `NOT NULL` 且没有默认值的列会让旧版本的插入失败。
- 删列、删表：第一次发布只让代码不再读写它（SeaORM 实体去掉这个字段），全部进程换成这一版之后，下一次发布的迁移再删。旧版本的实体按全部字段 `SELECT`，同一次发布里就删列，旧进程的查询会在列不存在时失败。
- 改名、改类型：第一次发布加新列并回填，代码写新旧两列、读新列；第二次发布只读写新列；第三次发布删旧列。不要在一个迁移里 `RENAME COLUMN`，旧版本按旧名读写会立即失败。
- 回填大表：迁移在迁移锁下串行执行，耗时长的回填让其他新进程等锁，超过 `with_wait` 时启动失败。迁移只做 DDL 与小量数据，大表回填放进 Task 分批执行。
- 回退：先回退代码，再在下一次发布里用 `migrate down` 回退结构；先回退结构时，已经是新版本的进程会读写不存在的列。

### 不经 plugin

测试或独立工具不注册 `SeaOrmPlugin` 时，对一个连接池调用 `migrate_serialized::<Migrator>(&db, lock)` 迁移，`down_serialized::<Migrator>(&db, lock, steps)` 回滚，取锁方式与上表相同。迁移之前要在同一事务里执行不属于任何迁移的步骤时用两段式写法：`SerializedMigration::begin(&db, lock)` 取锁，在 `transaction()` 上执行前置步骤，再 `up::<Migrator>()` 迁移、提交并释放锁。PostgreSQL 与 SQLite 上前置步骤与迁移原子提交；MySQL 与 TiDB 的 DDL 隐式提交，两段只在同一把锁下串行，失败后已执行的 DDL 不回滚，前置步骤与迁移都要写成可以重跑（例如 `IF NOT EXISTS`）。迁移失败与 `abort()` 都在返回前释放锁，下一个进程不必等 `with_wait` 给出的上限到期。前置步骤失败时调用 `abort()` 回滚并释放锁；直接丢弃时事务回滚，但 MySQL 与 TiDB 的锁留在归还连接池的那条连接上，直到连接关闭。

<!-- 不编译：Migrator 与 prepare 由应用定义 -->
```rust,ignore
use kxed_plugin_seaorm::{DatabaseConnection, MigrationLock, SerializedMigration};
use kxed_plugin_seaorm::sea_orm::DbErr;

async fn migrate(db: &DatabaseConnection) -> Result<(), DbErr> {
    let migration = SerializedMigration::begin(db, MigrationLock::new("app.migrations")).await?;
    if let Err(error) = prepare(migration.transaction()).await {
        migration.abort().await?;
        return Err(error);
    }
    migration.up::<Migrator>().await
}
```

## 路由模型绑定

handler 参数写 `Found(note): Found<Entity>`，按路径参数取一行，与 Laravel 的隐式路由模型绑定对应。普通实体要先写一行 `impl RouteBinding for Entity {}` 允许绑定；`#[tenant]` 与 `#[audit]` 实体不写，宏生成的实现只取当前租户的行、排除软删除行，手写会与它冲突、编译不过。

```rust
use kxed_core::Json;
use kxed_plugin_seaorm::sea_orm::{self, entity::prelude::*};
use kxed_plugin_seaorm::{Found, RouteBinding};

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
#[sea_orm(table_name = "notes")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub title: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}

impl RouteBinding for Entity {}

async fn show(Found(note): Found<Entity>) -> Json<Model> {
    Json(note)
}
# fn main() {}
```

| 情况 | 结果 |
|---|---|
| 行存在（租户实体还要属于当前租户） | handler 拿到 `Model` |
| 行不存在、属于别的租户，或是审计实体的软删除行 | 404 `not_found`，响应相同 |
| 路径参数不能解析成主键类型 | 400 `invalid_path` |
| 路由有多个参数，而实体没有指明取哪一个，或指明的参数不在其中 | 500 `invalid_path`，原因写进 `error` 日志 |
| 租户实体而身份不属于任何租户 | 403 `tenant_required` |
| 没有安装 `SeaOrmPlugin` | 500 `state_not_registered` |
| 数据库不可用 | 按 `DbErr` 分类，连接失败与超时是 503 |

- 查找规则：路由里有 `PARAM` 指明的参数就取它；否则路由只有一个参数时取这个唯一参数，`/notes/{id}` 与 `/teams/{team}/notes/{note}` 因此可以共用一个声明了 `PARAM = Some("note")` 的实体。多参数路由里找不到指明的参数时 500，不猜。普通实体在 impl 里写 `const PARAM: Option<&'static str> = Some("note");`，宏实体写 `#[tenant(param = "note")]` 或 `#[audit(param = "note")]`，两个宏叠加时只写在其中一个上。同一 handler 可以有多个 `Found`，各取自己的参数。
- 主键类型要实现 `FromStr`（`i64`、`i32`、`Uuid`、`String` 都可以），复合主键不支持。
- `#[audit]` 实体的 `Found` 排除软删除行，与 `audit::find_visible` 一致。恢复或查看已删除记录的 handler 写 `FoundWithTrashed(post): FoundWithTrashed<Entity>`，它只接受审计实体，租户实体照样只取当前租户的行。
- `Found` 只按主键（与租户）取行，不做授权，也不按父资源约束：`/teams/{team}/notes/{note}` 取到的 note 不一定属于 team。嵌套路由在 handler 里核对父键，不符时返回 `AppErr::not_found()`，或取到后调用 `ctx.authorize("view", &note)`。普通实体可以覆写 `RouteBinding::binding_query`，用 `ctx` 里的条件（例如只取当前用户的行）收窄查询；它拿不到其他路径参数。

```rust
use kxed_core::{AppErr, Json};
use kxed_plugin_seaorm::sea_orm::{self, entity::prelude::*};
use kxed_plugin_seaorm::{Found, RouteBinding};

pub mod team {
    use kxed_plugin_seaorm::sea_orm::{self, entity::prelude::*};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "teams")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}

    impl kxed_plugin_seaorm::RouteBinding for Entity {
        const PARAM: Option<&'static str> = Some("team");
    }
}

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
#[sea_orm(table_name = "team_notes")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub team_id: i64,
    pub title: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}

impl RouteBinding for Entity {
    const PARAM: Option<&'static str> = Some("note");
}

/// `GET /teams/{team}/notes/{note}`
async fn show(Found(team): Found<team::Entity>, Found(note): Found<Entity>) -> Result<Json<Model>, AppErr> {
    if note.team_id != team.id {
        return Err(AppErr::not_found());
    }
    Ok(Json(note))
}
# fn main() {}
```

## 分页

`PaginateJson` 给 `Entity::find()` 链加三个收尾方法，把查询结果换成一页 `kxed_core::Collection<Model>`。参数 `PageQuery`、`CursorQuery` 与响应 `{data, meta, links}` 的合同见 [pagination](../../crates/core/src/handler/pagination/README.md)。筛选、权限与租户条件照常写在 `find()` 链上，分页只是最后一步。

```rust
use kxed_core::{AppCtx, AppErr, Collection, CursorQuery, PageQuery};
use kxed_plugin_seaorm::sea_orm::{self, entity::prelude::*, QueryOrder};
use kxed_plugin_seaorm::{AppCtxDatabase, PaginateJson};

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
#[sea_orm(table_name = "notes")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub title: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}

async fn index(page: PageQuery, ctx: AppCtx) -> Result<Collection<Model>, AppErr> {
    let db = ctx.db()?;
    let notes = Entity::find().order_by_asc(Column::Id);
    notes.paginate_json(&db, &page).await
}

async fn feed(query: CursorQuery, ctx: AppCtx) -> Result<Collection<Model>, AppErr> {
    let db = ctx.db()?;
    Entity::find().cursor_json_desc(&db, &query, [Column::Id]).await
}
# fn main() {}
```

| 方法 | 行为 |
|---|---|
| `paginate_json(db, &page)` | 页码分页：先数总数，再取 `page.offset()` 起的 `page.per_page()` 条；超过最后一页时不查数据，`data` 为空 |
| `cursor_json(db, &query, by)` | 游标分页，按 `by` 升序；多取一条判断有没有下一页，不数总数 |
| `cursor_json_desc(db, &query, by)` | 同上，按 `by` 降序，例如最新的在前 |

- `paginate_json` 不替调用方排序：查询要自带 `order_by`，否则页与页之间的顺序不稳定。
- `by` 是 1 到 8 列的数组（`SortColumns`），组合必须唯一且各列非空，通常是排序列加主键，例如 `[Column::CreatedAt, Column::Id]`。空数组与 `Vec` 在编译期被拒绝，没有排序列的游标分页写不出来。查询自带的 `order_by` 被它替换。
- 响应里的行是实体的 `Model`。要换成视图类型时接 `.map(NoteView::from)`，分页信息不变。
- 游标来自客户端。`after` 的列数与 `by` 不同，或某个列值不是该列的字段类型（例如给 `i64` 主键传字符串、给时间列传不是 RFC 3339 的文本、传 `null`）时是 400 `invalid_page`，值不会进 SQL。`DateTime<Local>`、`Decimal` 与 JSON 字段不能做排序列，用它们时每个带 `after` 的请求都是 400。
- 游标只是编码，不防篡改：换一个合法的游标只会从别的位置开始读同一条查询，能读到什么仍由 `find()` 链上的条件决定。

SQLite 把时间列存成文本并按文本比较。游标里的时刻保留到纳秒并按写入时的同一格式绑定，所以翻页不重不漏；整体顺序是文本顺序，同一列里混用不同时区偏移的值时与时间顺序不一致，时间列统一用 `DateTimeUtc`。

## Seeder

演示与开发数据写成 `Seeder`，在注册时登记，由命令执行。服务进程启动时不执行 seeder，每个环境都必须有的数据写成迁移。

```rust
use kxed_core::AppErr;
use kxed_plugin_seaorm::sea_orm::ConnectionTrait;
use kxed_plugin_seaorm::{SeaOrmPlugin, Seed, Seeder};

struct DemoSeeder;

impl Seeder for DemoSeeder {
    async fn run(seed: &Seed<'_>) -> Result<(), AppErr> {
        let db = seed.db().await?;
        db.execute_unprepared("INSERT INTO notes (title) VALUES ('hello')")
            .await?;
        Ok(())
    }
}

fn plugin() -> SeaOrmPlugin {
    SeaOrmPlugin::new().seed::<DemoSeeder>()
}
# fn main() {}
```

只依赖 `kxed` 时 `use` 写成 `use kxed::plugins::seaorm::{SeaOrmPlugin, Seed, Seeder};`，`AppErr` 来自 `kxed::prelude::*`。

| 命令 | 作用 |
|---|---|
| `db seed [--class <NAME>]` | 按登记顺序执行全部 seeder，列出执行过的 seeder；`--class` 只执行类型名（不含模块路径）为 `NAME` 的那个。破坏性命令，非交互环境要带 `--force` |
| `migrate refresh --seed`、`migrate fresh --seed` | 迁移完成后执行全部 seeder，见[业务表迁移](#业务表迁移) |

- `seed.db()` 是本次运行的写事务，第一次调用时开启（SQLite 为 `BEGIN IMMEDIATE`），一次运行里的全部 seeder 共用它。全部成功后提交；任一 seeder 返回错误时回滚，后面的 seeder 不再执行，命令以该错误退出，库里不留这次运行写的数据。
- `seed.ctx()` 是命令进程的 `AppCtx`，用来读配置与取其他 plugin 的 state。经其他 service 写数据的 seeder（例如 `examples/fly-tenant/src/seed.rs` 经 Fly 账户管理面开户）不调用 `seed.db()`：那个 service 用自己的连接，不在这个事务里，回滚也撤不掉它；SQLite 上先开了写事务还会让它的写入一直等到超时。
- 审计实体在 seeder 里照[写入规则](#写入规则)写：`ActiveModel::insert` 或 `audit::insert_many_stamped(models)?.exec(db)`。
- 没有登记 seeder 时 `db seed` 报错并以 1 退出（422，`--json` 的 code 是 `seeder_not_registered`）；`--class` 的名字不存在时是 `seeder_not_found`，错误里列出已登记的名字。两种情况都在确认提示之前报出。`database.url` 是 SQLite 内存库时以 69 拒绝。
- `db seed` 不迁移，新库上先运行 `migrate up`。代码里经 state `Seeders` 的 `run(ctx, None)` 执行同一条路径。

seeder 没有进程内状态，N 个进程与一个进程的写法相同：它只在运行命令的那个进程里执行，写入的是全部进程共用的库。两个进程同时运行 `db seed` 时各有各的事务，框架不在它们之间加锁，能否重复执行由 seeder 自己保证：按唯一键先查后写，或依赖唯一约束让后到的那次失败回滚。

## 测试数据

`testing` feature（facade 的 `testing` feature 在开启 `seaorm-*` 时带上它）提供 `kxed_plugin_seaorm::testing`，只用于测试代码。只依赖 `kxed` 时在 `[dev-dependencies]` 的 `kxed` 上开 `testing`，写 `use kxed::plugins::seaorm::testing::{factory, Factory, TestDatabase};`。

`Factory` 给一个实体定义缺省数据，`factory::<F>()` 按它造数据：

<!-- 不编译：需要 testing feature，user 实体由应用定义 -->
```rust,ignore
use kxed_plugin_seaorm::sea_orm::ActiveValue::Set;
use kxed_plugin_seaorm::testing::{factory, Factory};

struct UserFactory;

impl Factory for UserFactory {
    type Entity = user::Entity;

    fn definition(n: u64) -> user::ActiveModel {
        user::ActiveModel {
            name: Set(format!("user-{n}")),
            suspended: Set(false),
            ..Default::default()
        }
    }
}

let users = factory::<UserFactory>()
    .count(50)
    .with(|user| user.suspended = Set(true))
    .create(&db)
    .await?;
```

- `definition(n)` 的 `n` 从 1 开始，在本进程的全部 factory 之间递增，不重复，用来拼用户名这类唯一列。它是进程内的计数：每个测试进程各从 1 开始，跨进程共用一个库时唯一列要另加区分。随机值由应用自己选库生成。
- `count(n)` 缺省 1；`with` 在 `definition` 的结果上改字段，可以多次调用，按顺序应用到每一条。
- `create(db)` 逐条 `ActiveModel::insert` 并返回写入后的 `Model`，审计实体因此照常盖章；`create_one(db)` 写一条；`make()` 只构造不写库。`db` 可以是连接或事务。

`TestDatabase` 给 PostgreSQL、MySQL 与 TiDB 上的每个测试一个独立的库。SQLite 不需要它：`sqlite::memory:` 下每次启动都是一个新库，`start` 自动迁移。

<!-- 不编译：需要 testing feature 与一个可以建库的数据库服务器 -->
```rust,ignore
use kxed_core::ConfigLoader;
use kxed_plugin_seaorm::testing::TestDatabase;

let database = TestDatabase::create(&admin_url).await?;
let config = ConfigLoader::testing().with_override("database.url", database.url())?;
// 用 config 启动被测应用：它连到这个空库，start 时自动迁移。
```

- `admin_url` 是有建库权限的 `postgres://`、`postgresql://` 或 `mysql://` 连接串，它自己指向的库不被改动。新库名是 `kxed_test_` 加 32 位十六进制，`url()` 只把连接串的库名换成它。
- 值被丢弃时删库并等删除完成；PostgreSQL 用 `DROP DATABASE ... WITH (FORCE)`（13 及以上）断开还连着的连接。`drop_database().await` 显式删除并返回结果。测试进程被杀掉时库会留下，按 `kxed_test_` 前缀清理。
- 环境变量 `KXED_TEST_SEAORM_KEEP_DATABASE` 设成非空值时丢弃不删库，用来查看失败用例留下的数据。
- 隔离单位是库，不是事务：被测代码里的事务、`.within` 与 Task 领取的行为和生产相同。并行的测试与并行的测试进程各建各的库，互不可见。

## 审计实体

`#[kxed_plugin_seaorm::audit]` 放在 `#[derive(DeriveEntityModel)]` 之前，为 `Model` 注入九个审计字段并实现 `audit::Audited`。开启任一 `seaorm-*` facade feature 时，`kxed::audit` 就是本 plugin 的 `audit` 模块与宏，也可以写 `#[kxed::audit]`。宏展开沿用 SeaORM 的 `sea_orm::` 路径，实体所在模块需要把 `sea_orm` 引入作用域，例如 `use kxed_plugin_seaorm::sea_orm;` 或 `use kxed::plugins::seaorm::sea_orm;`。

```rust
use kxed_plugin_seaorm::sea_orm::{self, entity::prelude::*};

#[kxed_plugin_seaorm::audit(id = Uuid)]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "tickets")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub title: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}
# fn main() {}
```

| 参数 | 默认 | 含义 |
|---|---|---|
| `id = i64`、`id = Uuid`、`id = String` | `i64` | `*_by_id` 字段类型，必须与 `audit.actor_id_type` 的 `bigint`、`uuid`、`varchar` 同族 |
| `behavior = false` | `true` | 不生成 `ActiveModelBehavior`，由应用自己的实现在 `before_save` 返回 `audit::before_save(self, insert)`，在 `before_delete` 返回 `audit::before_delete(self)` |
| `param = "post"` | 不写 | 多参数路由里 `Found` 取主键的路径参数名，见[路由模型绑定](#路由模型绑定) |
| `history` | 不写 | update 与删除写 `kxed_audit_log`，见[变更历史](#变更历史)；不能与 `behavior = false` 同时写 |

宏同时实现 `RouteBinding`：`Found<Entity>` 排除软删除行，`FoundWithTrashed<Entity>` 连软删除行一起取，实体上不再手写 `impl RouteBinding`。

注入的字段是 `created_at`、`updated_at`（`DateTimeUtc`），`created_by_id`、`updated_by_id`（id 类型），`created_by_type`、`updated_by_type`（`String`），以及可空的 `deleted_at`、`deleted_by_id`、`deleted_by_type`。列名固定为这九个 snake_case 名称，不受 `rename_all` 影响。`Model` 已声明其中任一字段时编译失败。默认生成的 `ActiveModelBehavior` 与手写实现（包括空 impl）冲突，需要其他 hook 逻辑时使用 `behavior = false`。

### 写入规则

- 盖章（`before_save`）与删除拒绝（`before_delete`）只挂在 `ActiveModelBehavior` 上，只有 `ActiveModel::insert`/`update`/`save`/`delete` 会调用它们。`Entity::insert(am).exec(db)`、`Entity::update(am).exec(db)`、`Entity::delete(am).exec(db)`、`Entity::delete_by_id(id).exec(db)`、`Entity::delete_many()` 与带 `on_conflict` 的 upsert 是 SeaORM 的 builder 方法，直接调用会绕开盖章与删除拒绝：insert 场景下未赋值的审计列落成 schema 默认值（时刻取当前时间、id 取零值、type 取空串，读回视为匿名操作者），delete 场景下物理删除不报错也不留痕迹。写审计实体只用 `ActiveModel::insert`/`update`/`delete` 或本节列出的 `audit::*` 包装函数，不直接调用上述 `Entity` builder。
- 操作者取 `audit::current_actor()`，按实体 id 类型转换：`i64` 对应 `BigInt`，`Uuid` 对应 `Uuid`，`String` 接受 1 到 255 字节的 subject。无法转换时写入返回 `DbErr::Custom`，不回落零值；没有登录用户的内部操作者写零值 id（`0`、nil uuid 或空串）。
- 时刻取 `audit::now()`，即应用时钟截到微秒，读回的值与写入值相等。
- `ActiveModel::insert` 把 created_* 与 updated_* 写成同一时刻和操作者，并把 deleted_* 置 NULL；调用方对这些字段的赋值被覆盖。
- `ActiveModel::update` 只写 updated_*，调用方对 created_* 与 deleted_* 的赋值不进入 SET。
- `ActiveModel::delete` 返回 `DbErr::Custom`；软删除用 `audit::soft_delete`，物理删除用 `audit::force_delete`。
- `insert_many` 与 `update_many` 同样不经过 `ActiveModelBehavior`，分别用 `audit::insert_many_stamped(models)?` 与 `audit::update_many_stamped(update)?` 包装后再 exec。`update_many_stamped` 在语句已给任一审计列赋值时（包括 `set(am)` 带入的 created_*、updated_* 与 deleted_*）返回 `DbErr::Custom`，批量更新只写业务列；软删除与恢复用下节的函数。

### 软删除与查询

| 函数 | 行为 |
|---|---|
| `audit::soft_delete::<E>(db, condition)` | 只命中 `deleted_at IS NULL` 的行，同一语句写 updated_* 与 deleted_*；已删除的行保留第一次的删除者 |
| `audit::restore::<E>(db, condition)` | 只命中已软删除的行，清空 deleted_* 并写 updated_* |
| `audit::force_delete::<E>(db, condition)` | 物理删除，不区分行是否已软删除 |
| `audit::prune_deleted::<E>(db, older_than, batch_size)` | 物理删除 `deleted_at` 早于 `audit::now() - older_than` 的软删除行，按主键升序每批至多 `batch_size` 行、每批一个事务，返回删除总数；`batch_size` 为 0 时 500 |
| `audit::find_visible::<E>()` | 附加 `deleted_at IS NULL` 的 `Select<E>` |
| `audit::find_deleted::<E>()` | 附加 `deleted_at IS NOT NULL` 的 `Select<E>` |

`E::find()` 不过滤已删除的行，读取未删除数据使用 `find_visible`。前四个函数的 `db` 收 [`AsConnection`](#连接句柄)，`&ctx.db()?` 与事务闭包里的 `&txn` 直接传入。`force_delete` 与 `prune_deleted` 不加租户条件：`#[tenant]` 实体的 `force_delete` 在条件里写 `Entity::tenant_condition(&ctx)?`，`prune_deleted` 是清理全部租户过期软删除行的维护操作，写法见 [定期清理软删除行](../../docs/AUDIT.md#定期清理软删除行)。

### 建表与启动检查

`audit::columns(dialect, kind)` 返回九列 `sea_query::ColumnDef`，`dialect` 取自 `kxed_plugin_seaorm::dialect(db).await?` 或 `ctx.db_dialect()?`：时刻列默认数据库当前 UTC 时间，id 列默认零值，类型列默认空串，deleted_* 可空。`kind` 取 `<E as Audited>::ID.actor_id_kind()`，与写入时的转换一致。bigint 与 uuid 的类型和默认值与框架内部表相同；字符串 id 在业务表固定为 `VARCHAR(255)`，与框架内部表的 `audit.actor_id_length`（默认 64）无关，两者列宽可以不同：超过 `audit.actor_id_length` 字节的 subject 能写入业务表，但写入框架内部表会被 `ActorIdMismatch` 拒绝。`Schema::create_table_from_entity` 推断的时刻与 uuid 列类型不同，审计实体建表使用 `audit::columns`。

已有业务表接入审计时在 migration 里调用 `audit::add_columns(db, table, kind).await?`，`db` 收 [`AsConnection`](#连接句柄)，常用的是 `manager.get_connection()`。九列在每种 backend 上都整体生效或整体失败：PostgreSQL、MySQL 与 TiDB 用一条 `ALTER TABLE`，SQLite 逐列 `ADD COLUMN` 并包在事务里（已在事务中则用 savepoint），中途冲突时表保持原样。SQLite、MySQL 与 TiDB 的 `ADD COLUMN` 只接受常量默认值，`add_columns` 在这些 backend 上把时刻列默认值写成迁移时刻（应用时钟）的字面量，存量行的 created_* 与 updated_* 因此是同一个迁移时刻、零值 id 与空串，之后绕开盖章的原始 insert 也取这个时刻。字面量与 SQLx 绑定 `DateTimeUtc` 的编码逐字一致，SQLite 上读回的值可以直接作为等值或 keyset 条件的参数。PostgreSQL 沿用 `audit::columns` 的定义。`dialect` 与 `add_columns` 在 SeaORM 的其他 backend 上返回 `DbErr::BackendNotSupported`。

`SeaOrmPlugin::start` 在连接数据库之前检查链接进二进制的全部审计实体。任一实体的 `id` 与 `audit.actor_id_type` 不同族时启动失败，错误列出表名与声明的 id 类型。

### 变更历史

`#[audit(history)]` 的实体每次 `model.update(db)`（含 `save`、`#[tenant]` 的 `update` 与 `update_checked`）、`soft_delete`、`restore` 与 `force_delete` 都在一个事务里读旧行、执行语句并写 `kxed_audit_log`，语句失败时日志一起回滚；列、`changes` 格式与不写历史的写法见 [变更历史](../../docs/AUDIT.md#变更历史)。字段上的 `#[audit(redact)]` 让该列在历史里只记列名；没写 `history` 时它是编译错误。[加密列](#加密列)（字段类型 `Encrypted<T>` 或 `Option<Encrypted<T>>`）不用写，同样只记列名。

```rust
use kxed_plugin_seaorm::sea_orm::{self, entity::prelude::*};

#[kxed_plugin_seaorm::audit(history)]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "customers")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub name: String,
    #[audit(redact)]
    pub id_number: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}
# fn main() {}
```

表经迁移建立，`audit::history_migrations()`（`migration` feature）放在应用 `Migrator::migrations()` 的最前面：

<!-- 不编译：m20260101_customers 是应用自己的迁移 -->
```rust,ignore
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        let mut migrations = audit::history_migrations();
        migrations.push(Box::new(m20260101_customers::Migration));
        migrations
    }
}
```

宏为这类实体生成固有的 `ActiveModel::update(db)` 与 `save(db)`，收 [`AsConnection`](#连接句柄)，优先于 `ActiveModelTrait` 的同名方法；带 `#[tenant]` 时沿用 `#[tenant]` 的同名方法。要与其他写入一起提交时放进 `ctx.transaction`，闭包会重放，先在闭包里 clone：`ctx.transaction(3, |txn| { let model = model.clone(); async move { Ok(model.update(&txn).await?) } })`。读回用 `audit::history::<customer::Entity>(&ctx.db()?, id).await?`，带 `#[tenant]` 的实体用 `audit::history_in::<E>(&ctx, &ctx.db()?, id).await?`，新的在前。

### 本地验证

- SQLite 场景用 `cargo test --locked -p kxed-plugin-seaorm --features sqlite,migration,testing` 运行，其中 `tests/migrate_command/` 是 `migrate` 与 `db seed` 命令，`tests/dev_data/` 是分页与 `Factory`。
- PostgreSQL、MySQL 与 TiDB 场景是 ignored 测试：把 `KXED_TEST_SEAORM_DATABASE_URL` 指向隔离测试库（本机测试库与变量见 [贡献指南](../../CONTRIBUTING.md#本地测试服务)），MySQL 与 TiDB 运行 `cargo test --locked -p kxed-plugin-seaorm --no-default-features --features mysql,migration,testing --lib --test audit -- --ignored`，PostgreSQL 把 feature 参数换成 `--features postgres,migration,testing`。`postgres` 是默认 feature，MySQL 系不关掉它时 PostgreSQL 专属用例会拿 MySQL URL 运行。
- `--lib` 带上归还检查、探测、启动取消、语句期限与并发迁移的真实库用例；`testing` feature 带上 `src/testing/` 里 `TestDatabase` 的隔离与删除、独立库上的 keyset 翻页与 `fresh`，这时 URL 的用户要有建库权限。
- 设置 `KXED_TEST_SEAORM_DIALECT`（`Postgres`、`MySql` 或 `TiDb`）时测试先断言 `dialect` 检测结果与之相同。测试会删除并重建 `kxed_audit_posts`、`kxed_audit_tickets`、`kxed_audit_notes`、`kxed_audit_legacy`、`kxed_history_docs` 与 `kxed_audit_log`。

## 加密列

手机号、证件号这类要在数据库里加密存放的列用字段类型 `Encrypted<T>`：列是 TEXT，内容是 `ctx.crypto()?` 输出的 base64url 密文，明文按 JSON 序列化。加解密由调用方显式写，不挂自动 hook。

```rust
use kxed_core::crypto::AppCtxCrypto;
use kxed_core::{AppCtx, AppErr};
use kxed_plugin_seaorm::sea_orm::{self, entity::prelude::*};
use kxed_plugin_seaorm::Encrypted;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "customers")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    #[sea_orm(column_type = "Text")]
    pub phone: Encrypted<String>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}

fn phone_of(ctx: &AppCtx, customer: &Model) -> Result<String, AppErr> {
    Ok(customer.phone.open(&ctx.crypto()?, "customers.phone")?)
}

fn sealed_phone(ctx: &AppCtx, phone: &str) -> Result<Encrypted<String>, AppErr> {
    Ok(Encrypted::seal(&ctx.crypto()?, "customers.phone", &phone.to_owned())?)
}
# fn main() {}
```

- `purpose` 由调用方按列取名，写成 `<表>.<列>` 时 `db rekey` 不用另传 `--purpose`。它进认证数据，一列的密文贴到另一列解不开。
- 加密只用当前 `app.key`，解密也认 `app.previous_keys` 里的旧 key。没有一把 key 解得开、内容被改或 `purpose` 不对时 `open` 返回 `CryptoError::Invalid`，`?` 成 `AppErr` 是 400 `decrypt_failed`，不 panic；库里的值解不开通常是删早了旧 key。
- 字段要写 `#[sea_orm(column_type = "Text")]`；可空列写 `Option<Encrypted<T>>`。密文不能用于等值查询、排序或唯一索引，同一明文每次加密结果都不同。

轮换 `app.key` 时，新 key 写进 `app.key`、旧 key 移进 `app.previous_keys` 并滚动重启全部进程之后，对每个加密列运行一次破坏性命令 `./app db rekey <entity> <column>`（`<entity>` 是表名）。它按 `--key` 指定的主键列（缺省 `id`，支持整数、UUID 与字符串主键）每页 500 行游标分页，只有旧 key 解得开的值按当前 key 重新加密，以库里仍是读到的那份密文为条件写回，输出 `rekeyed` 与 `unreadable`；重跑不再改写。每个加密列都输出 `unreadable 0` 之后再从 `app.previous_keys` 删掉旧 key。`#[audit(history)]` 的变更历史不记加密列的值，只记列名（经类型别名声明的加密列也一样），所以 `db rekey` 不处理 `kxed_audit_log`。

## 附件列

业务表要存上传的文件时，列用 JSON 值类型 `Attachment`（`key`、`mime`、`bytes`、`filename`），对象本身在对象存储里。需要 `object-store` feature（facade 写 `seaorm-object-store`，同时带上 `object-store` 与 `multipart`）。

<!-- 不编译：README 的 doctest 用默认 feature，没有 object-store 与 multipart -->
```rust,ignore
use kxed_core::{AppCtx, AppErr, FileRule, FormPart, Multipart};
use kxed_plugin_object_store::{AppCtxObjectStore, ObjectPath};
use kxed_plugin_seaorm::sea_orm::{self, entity::prelude::*};
use kxed_plugin_seaorm::Attachment;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "documents")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    #[sea_orm(column_type = "Json")]
    pub file: Attachment,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}

async fn receive(ctx: AppCtx, mut form: Multipart, id: i64) -> Result<Attachment, AppErr> {
    let rule = FileRule::new().max_bytes(5 << 20).max_fields(1);
    let stores = ctx.object_store()?;
    while let Some(part) = form.next_part(&rule).await? {
        if let FormPart::File(file) = part {
            return Attachment::store(&stores, &ObjectPath::from(format!("documents/{id}")), *file).await;
        }
    }
    Err(AppErr::bad_request("file is required"))
}
```

- `Attachment::store` 经 `FilePart::store` 写入，规则与失败语义见 [保存上传的文件](../object-store/README.md#保存上传的文件)。`path` 用服务端生成的 key，不要取自客户端文件名；`mime` 是按内容判定的类型，`filename` 是客户端自报的名字，只用于显示。
- `attachment.delete(&stores)` 删除对象，对象已不存在时同样成功，可重复调用；`delete` 之后 `get`、`head` 得到 404 `object_store_not_found`。
- 行删除不会级联到对象。删行的 service 在事务提交后提交一个 Task，由 Task 对每个旧值调用 `delete`，失败时 Task 重试。覆盖写入同名 key 时对象被替换，原值不再需要删除。
- 可空列写 `Option<Attachment>`，列类型 `Json`，`nullable`。附件值里没有访问权限，下发前先在业务里校验行的归属，再用 `download` 或 `inline` 按 `key` 与 `mime` 输出。

## 多租户作用域

多个租户共用一张表、靠租户列区分时，用 `#[kxed_plugin_seaorm::tenant]` 声明租户列，列名缺省 `tenant_id`，别的列名写 `#[kxed_plugin_seaorm::tenant(column = "team_id")]`。实体上与 SeaORM 同名的默认写法从此都要先给租户：`Entity::find(&ctx)?`、`draft.insert(&ctx, db)`，不带租户的 `Entity::find()` 编译失败。开启任一 `seaorm-*` facade feature 时也可以写 `#[kxed::tenant]`，泛型代码用的 `insert_in`、`update_in`、`delete_in` 写 `use kxed::tenant::{delete_in, insert_in, update_in};`，`E::scoped` 所在的 `TenantScoped` 随 `kxed::prelude::*` 引入。

```rust
use kxed_core::{AppCtx, AppErr};
use kxed_plugin_seaorm::sea_orm::{self, entity::prelude::*, ActiveValue::Set};
use kxed_plugin_seaorm::AppCtxDatabase;

#[kxed_plugin_seaorm::tenant]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "orders")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub tenant_id: String,
    pub title: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}

async fn titles(ctx: AppCtx) -> Result<String, AppErr> {
    let db = ctx.db()?;
    let orders = Entity::find(&ctx)?.all(&*db).await?;
    let titles: Vec<String> = orders.into_iter().map(|order| order.title).collect();
    Ok(titles.join("\n"))
}

async fn show(ctx: AppCtx, id: i64) -> Result<Option<Model>, AppErr> {
    let db = ctx.db()?;
    Ok(Entity::find_by_id(&ctx, id)?.one(&*db).await?)
}

async fn create(ctx: AppCtx) -> Result<String, AppErr> {
    let db = ctx.db()?;
    let draft = ActiveModel {
        title: Set("first".to_owned()),
        ..Default::default()
    };
    let order = draft.insert(&ctx, &db).await?;
    Ok(order.id.to_string())
}

async fn rename(ctx: AppCtx, id: i64) -> Result<(), AppErr> {
    let db = ctx.db()?;
    let change = ActiveModel {
        id: Set(id),
        title: Set("renamed".to_owned()),
        ..Default::default()
    };
    let order = change.update(&ctx, &db).await?;
    order.delete(&ctx, &db).await
}
# fn main() {}
```

不带租户的默认写法编译失败，`find` 与 `insert` 都要求租户参数：

```rust,compile_fail,E0061
use kxed_plugin_seaorm::sea_orm::{self, entity::prelude::*, DatabaseConnection};

#[kxed_plugin_seaorm::tenant]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "orders")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub tenant_id: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}

async fn every_tenant(db: &DatabaseConnection) -> Result<Vec<Model>, DbErr> {
    Entity::find().all(db).await
}
# fn main() {}
```

真要跨租户读写时（运维命令、全表统计、测试断言）显式写 trait 路径，例如 `<Entity as EntityTrait>::find()`、`ActiveModelTrait::insert(model, db)`。泛型代码（`E: EntityTrait`）本来就走 trait 方法，同样不带租户条件。

| 参数 | 含义 |
|---|---|
| `column = "team_id"` | `Model` 里租户字段的名字，可省略，缺省 `tenant_id`；字段类型写成字面 `i64`、`Uuid` 或 `String`，不接受 `Option` |
| `param = "order"` | 多参数路由里 `Found` 取主键的路径参数名，可省略，见[路由模型绑定](#路由模型绑定) |

宏放在 `#[derive(DeriveEntityModel)]` 之前，生成 `tenant::TenantScoped` 实现、只取当前租户行的 `RouteBinding` 与下表的同名固有方法，不注入字段也不生成 `ActiveModelBehavior`。它可以与 `#[audit]`、`#[lock_version]` 叠加，先后不限。`#[sea_orm(model_ex)]` 实体编译失败：它生成的 loader 直接调用 `Entity::find()`，不带租户条件。

### 租户从哪里来

每个方法与函数的第一个租户参数是 `&impl TenantSource`，租户只从可信来源取，路径、查询串与请求体里的值不能直接当作租户：

| 传入 | 租户 | 场合 |
|---|---|---|
| `&ctx`（`AppCtx`） | 路由 primary guard 身份的 `Identity::tenant()` | HTTP handler |
| `&tenant`（`CurrentTenant` extractor） | 同上，在提取阶段就失败 | handler 参数 |
| `&ws`（`Ws`） | 升级时认证出的身份（与 `ws.identity()` 相同）的租户，不复查登出与撤销 | WebSocket handler |
| `&ctx`（`ChannelCtx`） | 申请订阅的连接或请求的身份的租户 | `App::channel` 的频道规则 |
| `&request`（`RequestContext`） | 准入时认证出的 primary guard 身份的租户 | tower 中间件与自定义 extractor |
| `&self.who`（`TaskIdentity`） | Task payload 里发起方身份的租户 | 由 handler 用 `identity.for_task()` 交来身份的 Task |
| `&TenantId::trusted(value)?` | 应用给出的值 | Cron、运维命令这类没有任何身份的代码；`value` 取自命令参数时用 `?`（400），取自数据库或 Cron 读出的数据时写 `.map_err(AppErr::invariant)?`（`Settled` 的 500），见 [SPEC](../../docs/SPEC.md) |

取不到租户时在发出任何语句之前失败：没有身份 401 `unauthorized`，认证存储不可用 503 `authentication_unavailable`，身份不属于任何租户 403 `tenant_required`。身份的租户是字符串，按租户列类型转换，并且只认规范写法：`i64` 列接受 `7`，不接受 `007` 与 `+7`；`Uuid` 列只接受小写带连字符的写法；其余写法同样是 403 `tenant_required` 并写一条 `warn`。authz 与 Search 按字符串隔离租户，`007` 与 `7` 在那里是两个租户，这里不能把它们合并到同一个列值上。

路径里带租户的路由组另用 `kxed_core::tenant_route("tenant")` 这个 route layer：路径参数与身份的租户不一致时 403 `tenant_mismatch`，写法见 [AUTH](../../docs/AUTH.md)。

### 读写规则

| 写法 | 行为 |
|---|---|
| `Entity::find(&ctx)?` | 加租户条件的 `Select`；后续 `filter`、`count`、分页都与它取交集。泛型代码写 `E::scoped(&ctx)?`，是同一个查询 |
| `Entity::find_by_id(&ctx, id)?` | 按主键查当前租户的行，别的租户的主键读到 `None` |
| `model.insert(&ctx, db)` | 把租户列写成当前租户后插入，调用方给租户列的赋值被覆盖 |
| `model.update(&ctx, db)` | 按主键更新，WHERE 带租户条件，SET 把租户列写回当前租户；行不在当前租户内时 404 `not_found`，与主键不存在是同一个结果 |
| `model.save(&ctx, db)` | 主键有未赋值的列时按 `insert` 新建，否则按 `update` 更新，返回写入后的 `ActiveModel` |
| `model.delete(&ctx, db)` | `ActiveModel` 与 `Model` 上都有；按主键物理删除，WHERE 带租户条件，删不到时 404 `not_found` |
| `Entity::update_many(&ctx, \|update\| update.col_expr(..))?` | 闭包里写 `col_expr`、`set` 与 `filter`，返回带租户条件的 `TenantUpdateMany`，只有 `exec` 与 `exec_with_returning`；给租户列赋值时回 500，不发出语句；MySQL 与 TiDB 没有 RETURNING，`exec_with_returning` 回 500 `database_backend_unsupported`（`Settled`），不发出语句 |
| `Entity::delete_many(&ctx)?`、`Entity::delete_by_id(&ctx, id)?` | 带租户条件的批量与按主键删除 |
| `Entity::insert(&ctx, model)?`、`insert_many(&ctx, models)?` | 把租户列写成当前租户，返回 `TenantInsert`、`TenantInsertMany`，只有 `exec`、`exec_without_returning`、`exec_with_returning` 与下面两种冲突处理；与 SeaORM builder 一样不调用 `ActiveModelBehavior` |
| `Entity::insert(&ctx, model)?.on_conflict_update([Column::Id], [Column::Title])?` | 租户版 upsert：冲突行属于别的租户时不写入；更新列含租户列时回 500，不发出语句。PostgreSQL 与 SQLite 上 DO UPDATE 带租户条件，跳过时 `exec_without_returning` 返回 0；MySQL 与 TiDB 的 ON DUPLICATE KEY UPDATE 带不了 WHERE，每个更新列写成 `CASE WHEN tenant_id = VALUES(tenant_id) THEN VALUES(col) ELSE col END`，冲突行属于别的租户时写回原值。`on_conflict_do_nothing()` 在主键冲突时不写入，各后端都能执行；两者冲突时的结局见[冲突结局](#冲突结局) |
| `Entity::update(&ctx, model)?`、`delete(&ctx, model)?` | SeaORM 同名 builder，更新的把租户列写成当前租户，两者都带租户条件；与 SeaORM builder 一样不调用 `ActiveModelBehavior` |
| `Entity::tenant_condition(&ctx)?` | 带表名的租户条件 `Condition`，用于 join 查询与 `audit` 模块接受条件的函数 |
| `model.update_checked(&ctx, db)` | 同时写了 `#[lock_version]` 的实体才有：乐观锁更新，WHERE 带租户与版本条件，SET 把租户列写回当前租户；行不在当前租户内与版本冲突都是 409 `database_version_conflict`，见[乐观锁](#乐观锁) |

- `model.insert`、`update`、`save`、`delete` 照常调用 `ActiveModelBehavior` 的 hook。租户在 `before_save` 之后盖章，应用自己的 hook 改不了租户列。它们由 `tenant::insert_in`、`update_in`、`save_in`、`delete_in` 实现，泛型代码直接调用这几个函数，`update_many_in(&ctx, update)?` 是 `update_many` 的泛型版本（同样返回 `TenantUpdateMany`），`update_checked_in(&ctx, db, model)` 是 `update_checked` 的泛型版本。
- 写入后回读校验：`insert` 与 `update` 拿到数据库返回的行后比对租户列，被触发器、生成列或列默认值改到别的租户时回 500 并写 `error` 日志。语句此时已经执行，要让这一步可回滚就在事务里调用。
- `#[audit]` 实体的物理删除被 `before_delete` 拒绝，`model.delete(&ctx, db)` 不绕过它。软删除写 `audit::soft_delete::<Entity>(db, Entity::tenant_condition(&ctx)?.add(Column::Id.eq(id)))`，读未删除的行写 `audit::find_visible::<Entity>().filter(Entity::tenant_condition(&ctx)?)`。

这一层是查询构造时加的条件，不是数据库的行级安全。下面这些写法不带租户条件，要自己加 `tenant_condition`：显式的 trait 路径（`<Entity as EntityTrait>::find()` 等）与泛型代码（包括 `lock_version::update_checked`）、`find_related` 与 loader 加载的关联实体、`audit` 模块的泛型函数、`Statement` 原生 SQL。trait 路径上的 `insert(..).on_conflict(..)` upsert 会改写别的租户的冲突行，要用上表的 `on_conflict_update`；经 `QueryTrait::query()` 改写 `find`、`update`、`delete` 系列返回的底层语句同样不受保护。插入与批量更新返回的包装类型没有 `on_conflict`、`col_expr` 与 `set`，返回之后再追加冲突处理或赋值编译失败：

```rust,compile_fail,E0599
use kxed_core::{AppCtx, AppErr};
use kxed_plugin_seaorm::sea_orm::{self, entity::prelude::*, sea_query::Expr, UpdateMany};

#[kxed_plugin_seaorm::tenant]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "orders")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub tenant_id: String,
    pub title: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}

fn rename(ctx: &AppCtx) -> Result<(), AppErr> {
    let title = |update: UpdateMany<Entity>| update.col_expr(Column::Title, Expr::value("t"));
    let _moved = Entity::update_many(ctx, title)?.col_expr(Column::TenantId, Expr::value("globex"));
    Ok(())
}
# fn main() {}
```

MySQL 与 TiDB 的默认排序规则不区分大小写，字符串租户列在那里要建成 `utf8mb4_bin` 这类区分大小写的排序规则，或改用 `i64`、`Uuid` 租户列，否则 `Acme` 与 `acme` 命中同一批行。

租户作用域没有进程内状态：条件在每次调用时由身份现算，N 个进程的行为相同，隔离依据只有数据库里的租户列。

Fly 的 `DataScope::tenant(column, value)` 是同一条规则在 Panel Resource 上的实现，`kxed-livecell-fly` 不依赖本 package，两者各自生效。

本地验证：`cargo test --locked -p kxed-plugin-seaorm --features sqlite --test tenant` 在 SQLite 上运行；PostgreSQL、MySQL 与 TiDB 把上一节 ignored 命令里的 `--test audit` 换成 `--test tenant`，测试会删除并重建 `kxed_tenant_orders`、`kxed_tenant_invoices`、`kxed_tenant_ledgers` 与 `kxed_tenant_documents`。具名连接、事务重放与乐观锁的 SQLite 用例是 `--test named_connections`、`--test transaction` 与 `--test lock_version`。

### 冲突结局

`Entity::insert(&ctx, model)?` 与 `insert_many(&ctx, models)?` 接了 `on_conflict_update` 或 `on_conflict_do_nothing` 之后，冲突行属于别的租户、或主键已被占用时，各执行方法在不同后端上的结果如下。409 是 `database_unique_violation`，与没有冲突处理时撞上唯一约束的结果相同，对应 SeaORM `TryInsert` 的 `Conflicted`；表里的 500 是 `database_backend_unsupported`，与 SeaORM 的 `DbErr::BackendNotSupported` 同码；409 与 500 都是 `Settled`，`may_have_executed()` 为假。

| 执行方法 | PostgreSQL 与 SQLite | MySQL 与 TiDB |
|---|---|---|
| `TenantInsert::exec` | 409 | 返回成功：连接开着 `CLIENT_FOUND_ROWS`，跳过的冲突行也报 1 行，与写入分不清 |
| `TenantInsert::exec_without_returning` | 返回写入的行数，跳过时是 0 | 跳过时是 1，与写入相同；`on_conflict_update` 改写了同一租户的冲突行时是 2，新值与原值相同时是 1 |
| `TenantInsert::exec_with_returning` | 409；写入时返回写入的行 | 500，不发出语句：没有 RETURNING，按主键回读分不清新写入的行与已有的行 |
| `TenantInsertMany::exec` | 全部行被跳过时 409，写入了一部分时成功 | 同 `TenantInsert::exec` |
| `TenantInsertMany::exec_without_returning` | 返回写入的行数 | 各行按 `TenantInsert::exec_without_returning` 的计法相加 |
| `TenantInsertMany::exec_with_returning` | 只返回写入的行，全部行被跳过时 409 | 500，不发出语句；没有冲突处理时同样如此 |

MySQL 列的结局只看后端，不看连接是否支持 RETURNING：应用在 sea-orm 上打开 `mariadb-use-returning` 连接 MariaDB 时，带冲突处理的两个 `exec_with_returning` 同样 500、不发出语句，因为 ON DUPLICATE KEY UPDATE 把别的租户的冲突行写回原值后，RETURNING 可能把那一行当作写入的行返回。`TenantUpdateMany::exec_with_returning` 与没有冲突处理的 `TenantInsertMany::exec_with_returning` 只在连接没有 RETURNING 时拒绝，码相同。

`CASE WHEN tenant_id = VALUES(tenant_id) ...` 用的 `VALUES(col)` 在 MySQL 8.0.20 起弃用，每条 upsert 产生警告 1287；本仓库 `compose.yaml` 的 `mysql:8.4.11` 上 `seaorm` 轮次照常执行。MySQL 8.0.19 起的行别名写法 `INSERT ... AS new ON DUPLICATE KEY UPDATE col = new.col` 在 TiDB v8.5 上是语法错误（[pingcap/tidb#51650](https://github.com/pingcap/tidb/issues/51650)），而 SeaORM 对 MySQL 与 TiDB 都用 `DbBackend::MySql`，生成语句时分不开两者，所以保留 `VALUES(col)`。MySQL 移除这个函数时，`on_conflict_update` 会在执行期报语法错误，不会改写别的租户的行。

MySQL 与 TiDB 上的行数分不清写入与跳过：SQLx 建立 MySQL 连接时总是打开 `CLIENT_FOUND_ROWS`，值没变的冲突行也计 1 行。那里要知道这一行是否写入时，不加冲突处理直接执行并匹配 409，或在 `ctx.transaction(3, |txn| ..)` 里先 `Entity::find_by_id(&ctx, id)?.one(&txn).await?` 读出已有的行，再 `model.update(&ctx, &txn)` 或 `model.insert(&ctx, &txn)`。

`on_conflict_do_nothing` 的冲突目标只有主键。PostgreSQL 与 SQLite 上撞上别的唯一键（例如 `(tenant_id, slug)`）是 409；MySQL 与 TiDB 的 ON DUPLICATE KEY 对任一唯一键生效，那一行同样被跳过，`on_conflict_update` 在那里同样按任一唯一键冲突取值。要在各后端得到同一个结局，不加冲突处理直接执行：任一唯一键冲突在各后端都是 409，`model.insert(&ctx, &db)` 写入时返回写入的行。

## 慢语句与数据库指标

### 慢语句日志

`database.slow_statement_threshold` 缺省 `0s`，不写慢语句日志。设成 `1ms`..=`1m` 的值后，执行时间不短于它的语句由 SQLx 写一条日志，级别取 `database.slow_statement_level`（缺省 `warn`）：

```toml
[database]
slow_statement_threshold = "500ms"
```

| 字段 | 内容 |
|---|---|
| target | `sqlx::query` |
| message | `slow statement: execution time exceeded alert threshold` |
| `summary`、`db.statement` | SQL 文本，带占位符，不带绑定参数的值 |
| `elapsed`、`elapsed_secs` | 执行耗时 |
| `rows_affected`、`rows_returned` | 影响与返回的行数 |
| `slow_threshold` | 生效的阈值 |

只设阈值时低于阈值的语句不进日志。同时设 `database.sqlx_logging = true` 时，其余语句照旧按 `info` 打印。日志过滤器要放行 target `sqlx::query` 的对应级别，`RUST_LOG=info` 满足缺省的 `warn`；写了 `sqlx=off` 或 `sqlx::query=error` 这类指令时慢语句日志被挡掉。SQL 文本是应用自己写的语句，把值直接拼进 SQL 字符串（不用绑定参数）时这些值会随文本进日志。SQLite 没有语句期限（`database.statement_timeout` 不生效），慢语句日志是那里发现慢查询的唯一途径。

### 指标

| 指标 | 类型 | label | 含义 |
|---|---|---|---|
| `kxed_database_query_duration_seconds` | histogram | `operation`、`outcome` | 每条经 SeaORM 执行的语句的耗时，单位秒 |
| `kxed_database_pool_connections` | gauge | `state` | 业务池里的连接数，`state="in_use"` 是被业务代码借出的，`state="idle"` 是空闲的 |
| `kxed_database_pool_connection_limit` | gauge | 无 | 业务池的上限，即 `database.max_connections` |

- `operation` 取语句的首个关键字，归到 `select`、`insert`、`update`、`delete`、`other` 五个值；`WITH` 开头的 CTE、DDL 与 `PRAGMA` 是 `other`。`outcome` 是 `ok` 或 `error`。SQL 文本与绑定参数不进 label。
- 计入直方图的是 `ConnectionTrait` 的 `execute`、`query_one`、`query_all` 及其 `_raw` 版本，也就是实体 API 与 `Statement` 走的路径，事务里的语句同样计入。`execute_unprepared`、连接池自己的 ping、归还检查与健康探测池的语句不计入；开启 `database.require_writable` 时健康探测在业务池上的只读状态查询计为一条 `select`。
- 直方图装在 `DatabaseConfig::connect()` 返回的连接上，`SeaOrmPlugin::new()` 与交给 `SeaOrmPlugin::from_connection` 的 `connect()` 连接都带它。应用绕过 `connect()` 用 `sea_orm::Database::connect` 自建的池没有这项指标。
- facade 的 Prometheus exporter 没有配置桶，直方图按 summary 导出：同名的分位数序列（label `quantile`），以及加 `_sum` 与 `_count` 后缀的累计耗时与语句数。
- 两个 gauge 由健康探测在每个 `database.health_check_interval`（缺省 `30s`）读一次，是采样值不是峰值；读数发生在探测自己取连接之前，所以 `in_use` 只含业务代码的占用。正在归还途中的连接计在 `in_use` 里。

这些指标与日志都是每个进程自己的：N 个进程各有一组序列，由 Prometheus 按 `instance` 区分，没有经共享存储汇总的部分。全部进程对数据库的总连接数是各进程 `in_use` 与 `idle` 之和，再加每进程 1 条探测连接。

`deploy/observability/prometheus-overload.yaml` 有两条对应的告警：`KxedDatabasePoolNearLimit`（`in_use` 连续 10 分钟不低于上限的九成）与 `KxedDatabaseQueryLatencyHigh`（某一类语句的平均耗时连续 10 分钟超过 1 秒，每秒不到 0.05 条的类别不参与）。池被完全占满由原有的 `kxed_database_pool_exhaustion_total` 与 `KxedDatabasePoolSaturated` 报告。

API 文档在本地用 `cargo doc --locked -p kxed-plugin-seaorm --open` 生成。
