# kxed-plugin-seaorm

`kxed-plugin-seaorm` 是官方 SeaORM connection pool plugin，管理 startup、health probe 与 graceful close，并通过 `#[audit]` 为业务实体提供审计列与软删除。

```toml
[dependencies]
kxed-core = { git = "https://github.com/StringKe/kxed.git" }
kxed-plugin-seaorm = { git = "https://github.com/StringKe/kxed.git", default-features = false, features = ["postgres"] }
```

kxed 还没有发布到 crates.io，依赖写成 git 依赖，写法见[仓库 README 快速开始](../../README.md#快速开始)。`postgres` 与 `mysql` driver feature 在编译期引用 `sqlx-core` 补丁副本的标记，开它们时要照抄[依赖补丁](../../README.md#依赖补丁)的 `[patch.crates-io]`，漏掉时编译失败；`sqlite` 不需要补丁表；不带任何 driver feature 时同样编译失败。

数据库 features 为 `postgres`、`mysql` 和 `sqlite`。连接串使用未编译的 backend 时在建立 pool 前失败。re-export 的 `sea_orm` 固定带 `with-chrono`、`with-json` 与 `with-uuid`；实体需要 `rust_decimal::Decimal` 或 `time` crate 的日期时间类型时，开启本 package 的 `with-rust_decimal` 或 `with-time`，facade 对应 `seaorm-rust_decimal` 与 `seaorm-time`，它们只在同时开启某个 `seaorm-*` 数据库 feature 时生效。应用可直接注册 `SeaOrmPlugin`，或通过 `kxed::plugins::seaorm` 便利 re-export 使用。

## 后端

一级后端是 PostgreSQL、MySQL 与 TiDB，SQLite 用于单机与测试。TiDB Cloud 已实现（连接串见下），真实环境验证 UNKNOWN：证据只来自自建 TiDB v8.5.8（根 `compose.yaml` 的版本），而且早于结构重构，TLS、连接与事务限额的实际行为没有运行过，见 [已知问题](../../docs/KNOWN-ISSUES.md#缺少验证证据)。TiDB 走 MySQL 协议，使用 `mysql` feature 与 `mysql://` URL；SeaORM 对 TiDB 报告 `DbBackend::MySql`，所以方言靠 `kxed_plugin_seaorm::dialect(db).await?` 判断：MySQL 协议连接上它执行 `SELECT CAST(VERSION() AS CHAR) AS version`，版本串含 `-TiDB-` 时返回 `SqlDialect::TiDb`。`SeaOrmPlugin` 启动时做一次检测，结果经 `ctx.require_state::<DatabaseCapability>()?.dialect()` 读取。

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

`database.url` 使用 `SecretString`，startup 和 health 错误只返回稳定类别，不输出连接串或 credentials。连接、关闭失败与探测降级各记一条 `warn` 日志，字段 `kind` 是错误类别（如 `database`、`io`、`tls`、`pool_timeout`），`code` 是数据库错误码或 IO 错误种类，IO 与 TLS 错误另带系统描述 `detail`。数据库拒绝连接（例如端口未监听）时 SQLx 在 acquire 期限内退避重试，期满记为 `pool_timeout`，不带 `code` 与 `detail`；`io` 只来自拒绝连接以外的 IO 错误。探测日志里的 `timeout` 与 `pool_timeout` 都表示独立探测池在 `database.health_check_timeout` 内没有从数据库得到应答（拒绝连接、网络不可达或数据库过慢）。业务池占满本身不产生探测失败日志，另记一条 `kind = "pool_exhausted"` 的 `warn`。周期探测在未达到降级阈值的每次失败写 `warn`，达到阈值降级时写 `warn`，降级期间的后续失败写 `debug`，恢复写 `info`；这些日志带同样的 `kind` 与 `code` 字段。

`kxed_plugin_seaorm::ErrorCause::of(&DbErr)` 给出同样的 `kind`、`code`、`detail`，另有 `connection` 标出连接层故障：取不到连接、建连失败，SeaORM 包成 `Query`/`Exec` 的执行期 `io`、`tls`、`protocol`、`pool_timeout`、`pool_closed`、`worker_crashed`，以及服务端在执行中返回的连接类错误：SQLSTATE `08` 类，PostgreSQL `57P01`、`57P02`、`57P03`（服务端关停或尚未接受连接）、`57P05`（`idle_session_timeout` 断开）、`25P03`（`idle_in_transaction_session_timeout` 断开）与 `25006`（只读事务），MySQL 错误号 1053（服务端关停）、4031（空闲超时后服务端断开）、1290 与 1836（只读节点拒绝写入；1290 也用于 `--secure-file-priv` 等其他启动选项的拒绝），TiDB 错误号 9001、9002、9005（PD、TiKV 超时与 Region 不可用）。MySQL 与 TiDB 的这些错误号只带通用 SQLSTATE `HY000`，按错误号识别，`code` 字段仍是 SQLSTATE。依赖本 plugin 的组件据此把这类错误当作暂时不可用，而不是语句错误。

另一个独立字段 `transient` 标出连接仍可用、稍后重试同一语句可能成功的数据库错误：PostgreSQL SQLSTATE `57014`（语句被取消，含 `database.statement_timeout` 触发）、`55P03`（`lock_timeout`）、`40001`（序列化冲突）、`40P01`（死锁）、`53100`（磁盘满）、`53200`（内存不足）、`53400`（超出配置限制），MySQL 与 TiDB 错误号 3024（`max_execution_time` 超时）、1205（锁等待超时）、1213（死锁）、1317（语句被中断）、1038（排序内存不足）、1041（服务端内存不足），TiDB 错误号 9003（TiKV 繁忙）、9004（解锁超时）、9007（写冲突）、8022（事务重试失败）、8028（执行中 schema 变更）、8175（超出 `tidb_mem_quota_query`）、8176（超出实例内存上限），SQLite 扩展码 5、261、517、773（`SQLITE_BUSY` 族）与 6、262（`SQLITE_LOCKED` 族）。SQLite 的 `code` 字段是十进制扩展码，只在错误确实来自 SQLite 时按这组扩展码判断。`transient` 不影响 `connection`，健康探测的复查池只看 `connection`；按超时判定的错误对同一条慢语句是确定性的，调用方把它当作可重试时要另有发现手段。

handler 里对 SeaORM 的结果直接写 `?`，例如 `txn.commit().await?`：本 plugin 打开 `kxed-core` 的 `sea-orm` feature，`From<DbErr> for AppErr` 由 `kxed-core` 实现。分类口径：连接类 503 `database_unavailable`，锁与超时类 503 `database_busy`（两者 `class()` 为 `NotExecuted`），执行期断连 504 `database_connection_lost`（`Indeterminate`），唯一与外键冲突 409 `database_duplicate`、`database_foreign_key`，`RecordNotFound`、`RecordNotUpdated` 为 404 `database_not_found`（`Settled`），其余 500 `database_error`（`Indeterminate`，`may_have_executed()` 为真，只在幂等时重发）；响应文本固定，`DbErr` 原文不进响应与 Debug。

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
| `database.health_failure_threshold` | `3` | `1..=100`，连续失败达到该次数才降级 readiness |
| `database.release_ping_timeout` | `null` | `null` 或 `1ms`..=`5m`；连接归还检查的期限，`null` 取 `health_check_timeout` 与 `acquire_timeout` 中较大者 |
| `database.require_writable` | `false` | 只接受 `postgres:`/`postgresql:`/`mysql:` URL，SQLite 设置时启动前失败；开启后健康探测查询 PostgreSQL `pg_is_in_recovery()` 或 MySQL/TiDB `@@global.read_only`，连到只读节点算一次探测失败，归还检查发现只读节点时关闭该连接。URL 本来就指向只读副本时保持关闭 |
| `database.sqlx_logging` | `false` | 交给 SeaORM/SQLx 的 statement logging 开关 |
| `database.sqlite_journal_mode` | `null` | `null` 或 `delete`、`truncate`、`persist`、`memory`、`wal`、`off`；只接受 `sqlite:` URL，`null` 沿用 SQLite 默认与文件已有的模式 |

时长取 humantime 文本，例如 `500ms`、`30s`、`10m`；`1year` 按 365.25 天计。整数或带 `_ms`、`_secs` 后缀的旧键在启动前报错。`database` 下表外的 key 按 [配置合同](../../docs/CONFIGURATION.md) 的 typed section unknown-field 规则在启动前拒绝。

SQLite 内存库（`sqlite::memory:` 或带 `mode=memory` 的 URL）在最后一条连接关闭时销毁，而池按 `idle_timeout` 与 `max_lifetime` 回收连接时不考虑 `min_connections`。使用内存库时 plugin 在池外另持一条连接，库和数据保留到 plugin shutdown，池的回收设置照常生效。内存库只存在于本进程，不适合多进程共享数据。

每个进程对同一数据库最多占用 `database.max_connections + 1` 个连接，多出的 1 个是健康探测池。PostgreSQL 与 MySQL 的探测池按需建立；SQLite 下 SeaORM 建池时要查询 `sqlite_version()`，探测池在 ready 阶段就建连一次，这条连接空闲满 `database.idle_timeout` 后才释放。`sqlite::memory:` 每次解析都得到一个新的内存库，探测池连的不是业务库，业务池占满时的复查只能证明 SQLite driver 可用。Task 存储指向同一数据库时再加 `tasks.storage.max_connections`（默认 4）。N 个进程的总需求是 `N × (database.max_connections + 1 + tasks.storage.max_connections)`，N 按滚动升级峰值计（副本数加 `maxSurge`），这个总数加上运维与迁移连接必须低于数据库服务端上限（PostgreSQL `max_connections` 默认 100）。例如 5 个进程使用默认值共需 125 个连接，超过 PostgreSQL 默认上限，需下调 `database.max_connections` 或提高服务端上限。

多个进程共用一个 SQLite 文件时设置 `wal`：默认的 rollback journal 下，一个停在读事务里的进程（例如被冻结）会让其他进程的写入持续 BUSY，直到超过 SQLx 的 busy timeout 报错。`wal` 不适合网络文件系统，SQLite 要求 WAL 的所有进程在同一主机上。几个进程同时首次把同一文件切到 WAL 时，锁升级直接返回 `SQLITE_BUSY` 或 `SQLITE_LOCKED`，不经过 busy handler；`DatabaseConfig::connect()` 在 `database.startup_timeout` 内重试这两类错误，`SeaOrmPlugin` 建池走同一入口。

需要在 plugin 启动之前拿到连接的应用（例如先建账户 service 再组装 `App`）读 typed section 后调用 `connect()`：`repository.config::<DatabaseConfig>()?.connect().await?`，得到的连接池与 `SeaOrmPlugin` 按同一配置建出，含归还检查与语句期限。把它交给 `SeaOrmPlugin::from_connection(connection)` 注册：`start` 不再连库，直接用这个池检测方言并提供 `DatabaseConnection` state，健康探测（含复查池与 `require_writable`）和停机关池与 `SeaOrmPlugin::new()` 相同；后面照常接 `.migrate::<Migrator>(lock)`，迁移时机与 `migrate` 命令同[业务表迁移](#业务表迁移)。复查池与 SQLite 内存库判定按 `database.url` 建出，所以交进来的池必须连着同一个库：ready 时比对两边的库名（PostgreSQL 为 `current_database()`，MySQL 与 TiDB 为 `DATABASE()`，SQLite 为主库文件路径），不一致时以配置错误启动失败，错误文本不带 URL 与凭据；两个内存 SQLite 没有可比的库名，不做这项比对。不注册时这个池没有健康探测与 graceful close，由应用自己持有和关闭。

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

request acquire 不逐次 ping，只对空闲满 60 秒的池内连接在借出前 ping 一次，空闲期被服务端、代理或防火墙断开的连接因此不会借给业务；managed periodic probe 先探测再等待地负责 readiness。探测先在业务池上 ping；在 `database.health_check_timeout` 内拿不到池连接时，改用 ready 阶段建立的独立单连接探测池复查，由复查结果决定这次探测成败，所以业务把池占满不会让 readiness 转红，数据库本身无响应仍会。业务池 ping 遇到连接层错误（`ErrorCause.connection` 为真，池已关闭除外）时同样交给探测池复查：复查成功说明只是这条池内连接已死，这次探测计为成功，死连接在归还时被关闭。开启 `database.require_writable` 时，业务池与复查池的探测都改为查询只读状态，连到只读节点计为一次失败，日志 `kind = "read_only"`，所以主库被降为只读而不断开连接时 readiness 按阈值转红。业务池 ping 超时（拿不到连接，或拿到的连接不应答）而复查成功时，这次探测计为成功，同时 `kxed_database_pool_exhausted_total` 加 1 并写 `pool_exhausted` 告警：池被负载占满与池被卡住的连接占满在探测上无法区分，摘掉 readiness 会在全部实例同时饱和时放大成整体不可用，所以只暴露指标，由告警规则按该计数的持续增长判断池被卡住。

连接归还池时先执行以 `database.release_ping_timeout` 为上限的归还检查，超时即硬关闭该连接，归还时已经半开的连接不会无限期占住池名额。

请求被取消时（例如 `server.http.handler_timeout` 到期或客户端断开），`db.begin()` 可能在 `BEGIN` 已发出、回复未到时被丢弃：SQLx 收到回复后才把事务计入深度，`Drop` 因此不排 ROLLBACK，服务端却已开了事务。这样的连接原样回池后，之后的 autocommit 写入会落进这个事务，连接关闭时一并回滚丢失，期间取得的行锁也不释放。归还检查按 backend 结束或丢弃这类连接：MySQL 与 TiDB 执行 `ROLLBACK`，事务外是空操作；PostgreSQL 执行 `SELECT now() = statement_timestamp(), pg_is_in_recovery()`，simple query 协议下事务外两个时刻相同，不同即关闭连接，不用 ROLLBACK 是因为它在事务外会产生 WARNING；SQLite 的 worker 自己回滚未确认的 `BEGIN`，只做 ping。开启 `database.require_writable` 时，归还检查同时发现只读节点并关闭连接。

应用或其他 plugin 自建 SeaORM 连接池时用 `kxed_plugin_seaorm::bound_release(&mut options, limit, statement_timeout)` 装上同样的归还检查（不含只读判定）与语句期限（`None` 不设期限）；SeaORM 每个 backend 只保留一个 `map_sqlx_*_pool_opts` 回调，之后再调用会替换它。

SQLx 0.9 在 `after_release` 通过后仍执行一次自带的归还 ping，它没有期限，`PoolOptions` 也没有关闭它的选项（`test_before_acquire` 只作用于 acquire），每次归还因此多一次数据库往返；归还在后台任务里完成，不阻塞请求。剩余窗口在归还检查与这次 ping 之间：检查刚得到应答、连接随即变成半开或数据库在这一刻停止应答时，SQLx 的 ping 会占住这个池名额，直到操作系统判定 TCP 断开。请求取消了执行中的语句时，归还检查要先读完该语句剩余的结果，所以慢库上归还检查的耗时接近被取消语句的剩余执行时间；期限默认取健康探测与 acquire 期限中较大者，不跟随更短的健康探测期限。

归还检查超时或出错时连接被硬关闭，`kxed_database_release_closed_total{reason="timeout"|"error"}` 加 1，SQLx 另写一条 `error from after_release` 的 `warn`；发现残留事务或只读节点时连接被正常关闭，分别记 `reason="transaction"` 与 `reason="read_only"`。硬关闭只断开客户端一侧，数据库仍在执行被取消的语句直到它结束或服务端发现断开，这段时间内服务端看到的连接数可以超过 `database.max_connections`；该计数持续增长说明语句经常在执行中被取消且数据库偏慢，应调大 `database.release_ping_timeout` 或调小 `database.statement_timeout`（默认 30s）限制语句在服务端的存续时间（MySQL 的 `max_execution_time` 只约束只读 `SELECT`），并按这部分余量预留服务端连接上限。执行中的语句卡在半开连接上时仍占用名额，直到操作系统判定 TCP 断开；服务端的 `statement_timeout` 对半开连接不起作用。

readiness 按连续失败 `database.health_failure_threshold` 次转红、一次成功恢复，降级的作用范围与 [kxed-plugin-redis](../redis/README.md) 的健康检查相同：只摘 LB 流量，不关闭 admission，也不触发 Resident 冷迁移。

shutdown 调用 SeaORM close，等待 lifecycle 总窗口的 10% 与 `database.release_ping_timeout` 加 250 ms 中较长者，不超过剩余 deadline。连接池关闭要等全部借出的连接归还：被取消语句的连接在归还检查读完剩余结果之前一直占着名额，最迟在归还检查期限处被硬关闭，所以关池等到这个期限之后；借出未还的连接会让它一直等下去，到期后记 `database close timed out`，其后 plugin 的 shutdown 共用剩下的期限。`kxed_plugin_seaorm::close_budget(&ctx, limit)` 给出同样的等待时长，自建连接池时传入 `bound_release` 用的期限。直接 package consumer 从 `AppState` 取得 `DatabaseConnection` 或等价别名 `DatabasePool`，ORM query、transaction 和 entity API 继续由 SeaORM 提供。

## 业务表迁移

开启本 package 的 `migration` feature（facade 为 `seaorm-migration`，需同时开启某个 `seaorm-*` 数据库 feature）后，`kxed_plugin_seaorm::sea_orm_migration` 再导出与 `sea_orm` 同版本的 `sea-orm-migration`，不带它的 CLI。应用用 `MigratorTrait` 列出 `MigrationTrait` 实现，在启动时对连接或事务执行 `Migrator::up(&db, None)`；已执行的迁移记在 `seaql_migrations` 表里，重复启动不重做。

建业务表的写法是在注册时登记迁移：`SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("app.migrations"))`。服务进程的 `start` 连库、检测方言之后、发布 `DatabaseConnection` 之前串行执行迁移，迁移失败即启动失败并关池，应用代码不会拿到缺表的连接。

应用 binary 的命令进程（`./app <command>`）启动 plugin 时不自动迁移，迁移交给三条命令，它们与服务进程的自动迁移用同一把锁：

| 命令 | 作用 |
|---|---|
| `migrate status` | 列出全部迁移与状态（`applied`、`pending`），只读，不建 `seaql_migrations` 表 |
| `migrate up [--steps <n>]` | 执行最早的 n 个待执行迁移，缺省全部，列出本次执行的迁移 |
| `migrate down [--steps <n>]` | 从最近执行的迁移开始回滚 n 个，缺省 1，列出本次回滚的迁移；破坏性命令，非交互环境要带 `--force` |

`migrate down` 只能回滚实现了 `MigrationTrait::down` 的迁移，`down` 由应用自己写，通常是删掉 `up` 建的表或列。没有实现 `down` 的迁移让命令以 1 退出，报 `migration <name> has no down()`（`--json` 的 code 是 `migration_no_down`）。回滚中途失败时，PostgreSQL 与 SQLite 把这一次回滚整体撤回；MySQL 与 TiDB 的 DDL 隐式提交，失败之前回滚掉的迁移保持已回滚，命令先列出它们，再报告失败的迁移。失败之后连迁移状态也读不出来时，命令不列表，在错误里写明留下了哪些回滚未知，先运行 `migrate status` 确认再重试；`RollbackError::state_unknown` 是同一件事。

注册了 `SeaOrmPlugin` 但没有调用 `.migrate::<Migrator>(..)` 时，三条命令仍然出现，执行时报错并以 1 退出（422，`--json` 的 code 是 `migration_not_registered`）。`database.url` 是 SQLite 内存库时三条命令以 69 拒绝并报 `the database is process-local`：命令进程连到的是它自己的空库，迁移不会落到服务进程。应用自己读写数据库的命令在开头调用 `DatabaseCapability::require_shared(ctx)?` 得到同一个结论，`ctx.state::<DatabaseCapability>()` 的 `is_process_local()` 给出判定本身。应用自己的启动档命令要用到新表时，先运行 `migrate up`，或先启动一次服务。代码里经 state `SeaOrmMigrations` 调用同样的 `status`、`up`、`down`，`down` 失败时返回 `RollbackError`，其中有失败的迁移名与留在库里的已回滚迁移。

`database.url` 是相对路径的 SQLite 文件（例如 `sqlite://app.sqlite?mode=rwc`）时按进程的工作目录解析。命令进程在另一个目录执行、该文件不存在时，`start` 不连库，以 69 退出并写出解析后的绝对路径，不新建一份空库；回到服务进程的工作目录执行，或把 URL 写成绝对路径。服务进程照常按 `mode=rwc` 建库。

迁移串行执行：一个进程取得锁并迁移，其余进程等锁，拿到锁时迁移已经记录，不再执行。锁名全集群一致，1 到 64 个字符，等待上限默认 60s，用 `MigrationLock::wait` 调整。各后端的取锁方式：

| 后端 | 方式 | 边界 |
|---|---|---|
| PostgreSQL | 迁移事务里先 `SET LOCAL lock_timeout`，再 `pg_advisory_xact_lock(hashtextextended(<锁名>, 0))` | 锁随事务提交或回滚释放；DDL 参与事务，迁移失败整体回滚 |
| MySQL、TiDB | 在迁移事务的同一条连接上 `GET_LOCK(<锁名>, <秒>)`，迁移后在这条连接上先结束事务再 `RELEASE_LOCK` | DDL 隐式提交，锁只保证串行、不保证原子，迁移要写成失败后可以重跑；TiDB 把等待上限限制在 1s 到 3600s |
| SQLite | `SqliteTransactionMode::Immediate` 事务，第一个进程持有写锁 | 排队上限是连接的 `busy_timeout`（sqlx 默认 5s），不受 `MigrationLock::wait` 约束 |

service 要拿着连接才能构造、所以在 `App::plugins_with` 的闭包里先用 `DatabaseConfig::connect` 建池的应用，把池交给 `SeaOrmPlugin::from_connection(db).migrate::<Migrator>(lock)`：迁移仍由 plugin 的 `start` 执行，服务进程自动迁移、命令进程不迁移，三条 `migrate` 命令照常可用。闭包在服务进程与每条启动档命令里都执行，里面不要调用 `migrate_serialized`，也不要写初始数据，否则 `./app stat` 这样的只读命令也会改表结构；初始数据写成迁移，或写成运维命令（Fly 账户用 [`fly` 命令](../../docs/FLY.md#账户运维命令)）。其他 package 提供的表（例如 `SeaOrmAccountService::migrations()` 返回的 Fly 账户表）并进应用自己的 `Migrator::migrations()`，与业务表在同一把锁下执行。

登记迁移的示例见 `examples/resident-sql/src/main.rs`。

### 不经 plugin

测试或独立工具不注册 `SeaOrmPlugin` 时，对一个连接池调用 `migrate_serialized::<Migrator>(&db, lock)` 迁移，`down_serialized::<Migrator>(&db, lock, steps)` 回滚，取锁方式与上表相同。迁移之前要在同一事务里执行不属于任何迁移的步骤时用两段式写法：`SerializedMigration::begin(&db, lock)` 取锁，在 `transaction()` 上执行前置步骤，再 `up::<Migrator>()` 迁移、提交并释放锁。PostgreSQL 与 SQLite 上前置步骤与迁移原子提交；MySQL 与 TiDB 的 DDL 隐式提交，两段只在同一把锁下串行，失败后已执行的 DDL 不回滚，前置步骤与迁移都要写成可以重跑（例如 `IF NOT EXISTS`）。迁移失败与 `abort()` 都在返回前释放锁，下一个进程不必等 `lock.wait` 到期。前置步骤失败时调用 `abort()` 回滚并释放锁；直接丢弃时事务回滚，但 MySQL 与 TiDB 的锁留在归还连接池的那条连接上，直到连接关闭。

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
| `audit::find_visible::<E>()` | 附加 `deleted_at IS NULL` 的 `Select<E>` |
| `audit::find_deleted::<E>()` | 附加 `deleted_at IS NOT NULL` 的 `Select<E>` |

`E::find()` 不过滤已删除的行，读取未删除数据使用 `find_visible`。

### 建表与启动检查

`audit::columns(dialect, kind)` 返回九列 `sea_query::ColumnDef`，`dialect` 取自 `kxed_plugin_seaorm::dialect(db).await?` 或 `DatabaseCapability::dialect()`：时刻列默认数据库当前 UTC 时间，id 列默认零值，类型列默认空串，deleted_* 可空。`kind` 取 `<E as Audited>::ID.actor_id_kind()`，与写入时的转换一致。bigint 与 uuid 的类型和默认值与框架内部表相同；字符串 id 在业务表固定为 `VARCHAR(255)`，与框架内部表的 `audit.actor_id_length`（默认 64）无关，两者列宽可以不同：超过 `audit.actor_id_length` 字节的 subject 能写入业务表，但写入框架内部表会被 `ActorIdMismatch` 拒绝。`Schema::create_table_from_entity` 推断的时刻与 uuid 列类型不同，审计实体建表使用 `audit::columns`。

已有业务表接入审计时在 migration 里调用 `audit::add_columns(db, table, kind).await?`，`db` 是连接或事务（需实现 `TransactionTrait`）。九列在每种 backend 上都整体生效或整体失败：PostgreSQL、MySQL 与 TiDB 用一条 `ALTER TABLE`，SQLite 逐列 `ADD COLUMN` 并包在事务里（已在事务中则用 savepoint），中途冲突时表保持原样。SQLite、MySQL 与 TiDB 的 `ADD COLUMN` 只接受常量默认值，`add_columns` 在这些 backend 上把时刻列默认值写成迁移时刻（应用时钟）的字面量，存量行的 created_* 与 updated_* 因此是同一个迁移时刻、零值 id 与空串，之后绕开盖章的原始 insert 也取这个时刻。字面量与 SQLx 绑定 `DateTimeUtc` 的编码逐字一致，SQLite 上读回的值可以直接作为等值或 keyset 条件的参数。PostgreSQL 沿用 `audit::columns` 的定义。`dialect` 与 `add_columns` 在 SeaORM 的其他 backend 上返回 `DbErr::BackendNotSupported`。

`SeaOrmPlugin::start` 在连接数据库之前检查链接进二进制的全部审计实体。任一实体的 `id` 与 `audit.actor_id_type` 不同族时启动失败，错误列出表名与声明的 id 类型。

### 本地验证

SQLite 场景用 `cargo test --locked -p kxed-plugin-seaorm --features sqlite,migration` 运行。PostgreSQL、MySQL 与 TiDB 场景是 ignored 测试：把 `KXED_SEAORM_TEST_DATABASE_URL` 指向隔离测试库（本机测试库与变量见 [贡献指南](../../CONTRIBUTING.md#本地测试服务)），MySQL 与 TiDB 运行 `cargo test --locked -p kxed-plugin-seaorm --no-default-features --features mysql,migration --lib --test audit -- --ignored`，PostgreSQL 把 feature 参数换成 `--features postgres,migration`。`postgres` 是默认 feature，MySQL 系不关掉它时 PostgreSQL 专属用例会拿 MySQL URL 运行；`--lib` 带上归还检查、探测、启动取消、语句期限与并发迁移的真实库用例。设置 `KXED_SEAORM_TEST_DIALECT`（`Postgres`、`MySql` 或 `TiDb`）时测试先断言 `dialect` 检测结果与之相同。测试会删除并重建 `kxed_audit_posts`、`kxed_audit_tickets`、`kxed_audit_notes` 与 `kxed_audit_legacy`。

API 文档在本地用 `cargo doc --locked -p kxed-plugin-seaorm --open` 生成。
