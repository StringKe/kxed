# Task 存储协议

> [!NOTE]
> 本文定义 `kxed_runtime::task::storage::TaskStore`、`CronStore`、`GraphStore` 与 `DeadLetterStore` 的持久化协议及内置 SQL 实现细节。内置 `SqlTaskStore` 支持 SQLite、PostgreSQL、MySQL 与 TiDB；`RedisTaskStore` 支持 Redis 与 Valkey（键布局见 [REDIS.md](REDIS.md)）。业务层用法见 [TASK](TASK.md)。

核心协议不变量：

- **单一原子后端**：任务记录、Cron 计划、Map/MapReduce 子图与死信共用同一个原子存储与 `namespace`，存储选择与进程数量无关；共享队列的节点连接同一库与同一 `namespace`，自动分担执行与调度（未装存储的独立 `TaskPlugin` 或 `TaskService::new` 运行显式内存模式）。
- **逻辑过期与物理删除分离**：`inspect` 区分 `Found`、`Expired`（已过 `result_ttl` 处于宽限期，映射为 HTTP 410 `task_result_expired`，计 `kxed_task_result_read_total{outcome="expired"}`）与 `Absent`（404 `task_not_found`）；`prune(limit, grace)` 仅删除 `expires + grace` 到期的终态行，物理留存约 `2 × result_ttl`（实测见 [BENCH 第 2.1 节](../../../benchmark/docs/BENCH.md#21-有界资源) L40）。SQL 单条主键查询同时读出整行与数据库时钟，确保保留期内的记录对并发读者绝不误读为不存在。
- **自定义存储构件**：第三方实现复用 `CronScheduleId::from_bytes`、`CronOccurrenceId::new`、`storage::lease_ms`（1ms..=24h）与 `storage::retention_ms`（`>= 1ms`），实现 `hold_unexplained`、`clock` 与 `DeadLetterStore`，并严格按[优先级与队列](#优先级与队列)顺序返回领取结果（内置后端共用 `tests/storage_contract/` 合同测试套件）。

## facade 配置

当应用存在 Task 声明或 `durable` 事件订阅（或显式配置了存储）时，`App::new()` 按三档优先级自动选择后端（无声明的应用不建表）：

```mermaid
flowchart TD
    start["App::new() 启动（存在 Task 声明或 durable 订阅）"] --> explicit{"显式配置了 tasks.storage.url？"}
    explicit -->|"是"| tier1["第 1 档：连接 tasks.storage.url 指定的 SQL 或 Redis/Valkey"]
    explicit -->|"否"| db{"启用 seaorm-* 且 database.url 为非内存 SQL 库？"}
    db -->|"是"| tier2["第 2 档：复用业务库 database.url"]
    db -->|"否"| sqlite{"启用了 task-sqlite feature？"}
    sqlite -->|"是"| tier3["第 3 档：默认本地文件 sqlite://kxed-tasks.sqlite?mode=rwc"]
    sqlite -->|"否"| mem["回退：进程内存队列运行，启动输出 warn"]
```

| 配置键 | 环境变量 | 默认值与范围 |
| --- | --- | --- |
| `tasks.storage.url` | `KXED__TASKS__STORAGE__URL` | 未设时按上图推导；最长 8192 字节，须对应已编译驱动（命令进程遇不存在的相对路径 SQLite 不新建，以 69 退出） |
| `tasks.storage.namespace` | `KXED__TASKS__STORAGE__NAMESPACE` | `kxed`，1..=128 个 `[A-Za-z0-9._-]` 字符（区分大小写） |
| `tasks.storage.max_connections` | `KXED__TASKS__STORAGE__MAX_CONNECTIONS` | `4`，范围 1..=256 |
| `tasks.storage.startup_timeout` | `KXED__TASKS__STORAGE__STARTUP_TIMEOUT` | `10s`（`(0s, 300s]`），覆盖建连、迁移、健康检查、`name_census` 与 `backlog()` |
| `tasks.storage.connect_timeout` | `KXED__TASKS__STORAGE__CONNECT_TIMEOUT` | `5s`（`(0s, 300s]`），建连与取池期限；SQLite 上兼作写锁 `busy_timeout` |

驱动特性、失败阻断与多进程拓扑自检：

- **编译期驱动与 fail-closed**：SQL 对应 `task-sqlite`、`task-postgres`、`task-mysql`（同名 `seaorm-*` 自动隐含，独立包为 `storage-*`），Redis 对应 `task-redis` / `task-redis-tls`。缺驱动返 `FeatureDisabled`，连接失败或 schema 不符直接拒绝启动，绝不回退内存且不回显连接串；测试环境默认使用 `"sqlite::memory:"`，自定义存储经 `App::task_store` 注入。
- **拓扑分裂检测（`TaskStoreScope`）**：内存或相对路径 SQLite 在集群启动时直接拒绝（除非写入 `fabric.allow_process_local = ["task_storage"]`），运行期动态入群则写 warn 并置 `kxed_task_storage_degraded = 1`；显式内存模式跨节点可见，不判分裂。

## TaskService 接入

独立组装可使用 `TaskPlugin::with_sql_storage` / `with_redis_storage`，或自管连接池初始化后注入（`ActorIdKind` 须对齐 `[audit]` 配置）：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::audit::ActorIdKind;
use kxed_runtime::task::{TaskPlugin, TaskSettings};
use kxed_runtime::task::storage::SqlTaskStore;
use std::sync::Arc;

async fn tasks(database: sea_orm::DatabaseConnection) -> Result<TaskPlugin, kxed_runtime::task::storage::TaskStoreError> {
    let store = Arc::new(SqlTaskStore::new(database, "backend", ActorIdKind::BigInt).await?);
    Ok(TaskPlugin::new(TaskSettings::default()).with_storage(store))
}
```

- **启动检查与运行期隔离**：自建池在 `connect` 内用 advisory lock（[PostgreSQL 文档](https://www.postgresql.org/docs/18/explicit-locking.html)）幂等建表并验健康，注入存储在 `start` 按 `storage_startup_timeout` 检查。运行期存储故障统一按 `Unavailable` 退避重试、计 `kxed_task_storage_error_total`（触发 `KxedTaskStorageFailing`）并 30s 限频 warn，**不拉低 `/readyz`** 以免共享队列抖动导致全站 HTTP 断流。
- **数据源中断放大实测（`cargo xtask db-outage`）**：租期 6s 下注入 10..15s 断连（中断前提交 6 个长任务），仅中断前已在跑的 6 个任务因失租各被接管重跑一次，全场景 `Lost = 0`：

| 存储后端 | 场景数 | 每场景任务数 | 每场景执行次数 | Lost |
| --- | --- | --- | --- | --- |
| PostgreSQL、MySQL（N=1 / N=3） | 各 10 | 7 / 9 | 13 / 15 | 0 |
| Redis、Valkey（N=1 / N=3） | 10..40 | 9 / 15 | 14..15 / 21 | 0 |
| 仅断 Redis，Task 在 SQL 上 | 20 | 3 或 9 | 与任务数相同 | 0 |

- **优雅停机释放租约**：停机先在 `control_timeout` 内等在途 handler 返回补提终态，被打断的未完 attempt 写回未开始回 `Queued`，其余已领租约、重试等待与等待子任务的 root 全部主动 `release` 免等自然过期（预留 `control_timeout + poll_interval` 及后续插件四分之一窗口）。
- **亲和租约观察与交还上限**：带 `TaskAffinity` 转发执行的节点每 `min(lease_duration, 剩余租期) / 3` 调 `observe_lease` 核对租约，失租或遇到确定性损坏立即停跑；目标停机或首次核对不可用时交还记录（最多连续交还 8 次）；持久帧版本 `0, 4` 向下兼容读版本 `3`/`2`/`1`（升级策略见 [DESIGN.md](../../../docs/DESIGN.md)）。
- **双 lane 领取与共享轮询**：lane 0 领 Normal 与 child，lane 1 领图 root；立即任务写入 `min(本机 due, 存储时钟)` 防跨机时钟偏差漏领；长退避立即 `release` 让出槽位；本机准入满时 `release` 退避并计 `kxed_task_reject_total{scope="admission"}`；同进程全部结果等待者共享单个每批 64 ID 的 `settled_among` 轮询；PostgreSQL/MySQL 超 `control_timeout` 的在途写事务在后台 `connect_timeout` 内续提。
- **SQL 8 分支归并与锁序**：空轮询先做无锁 `LIMIT 1` 探测；有候选时按优先级与到期时刻归并，PostgreSQL/MySQL 用 `SKIP LOCKED`、TiDB 用 `NOWAIT`、SQLite 进组提交，并在 `kxed_task_graphs` 行锁（不锁 root 任务行）与 250ms 翻页预算下核对图并发与 `reorder_window`；写图按 `root -> 图行 -> child` 固定锁序防死锁，只读进度在 `REPEATABLE READ` 快照下无锁读取。
- **无法解释记录与异常分级隔离**：执行信封读写格式 7/6、兼容读格式 5；每 `lease_duration / 3` 采样存储时钟输出 `kxed_task_storage_clock_offset_seconds` 与跳变计数 `kxed_task_storage_clock_jump_total{direction="forward|backward"}`；关联取消令牌（linked token）在进程存活期同步取消至存储。异常记录隔离规则如下：

| 异常记录或扫描条件 | 隔离处置行为 | 指标或日志 |
| --- | --- | --- |
| 信封格式号未知（高于 7 或低于 5） | 不执行不结算，留租期自然到期；用 `task list/cancel --foreign-format` 处理 | `kxed_task_unexplained_records_total{outcome="foreign_format"}`，告警 `KxedTaskForeignFormatReleased` |
| 格式号认识但解码失败：第 1..4 次 vs 第 5 次 | 前 4 次保留租期等新版本；第 5 次结算为 `Failed(Unreadable)` | `outcome="held"` / `outcome="settled"` |
| Cron 计划或 SQL 候选单行损坏（`id` 与 `incarnation` 可读） | 进程内排除一个租期（Cron 计 `kxed_task_cron_corrupt_total`），同批其余照常推进 | error 日志带 `schedule_id` 或 `task_id` |
| Cron 扫描遇无法定位单行的错误 vs 领取/清理遇全局损坏 | Cron 暂停本机扫描一租期；领取/清理全局损坏退出执行器由 supervisor 报错 | `kxed_task_storage_error_total` |

## 持久 Cron

具备 `scheduling_enabled` 的节点每轮扫描 `cron_scan_limit` 条计划、每条至多推进 `cron_catch_up_limit` 步（支持 format 2..5 的 5/7 段与 `CRON_TZ=` 模板，见 [TASK 第 5 节](TASK.md#5-trigger-和-cron-occurrence)），在单事务内核对 `(incarnation, 预期游标)` 并写入游标、occurrence 与 Task。

### 计划记录状态机

同一 `CronScheduleId` 维护唯一记录，状态含 Active（`0`）、Cancelled（`1`）、Exhausted（`2`）：

| 起始状态 | 操作 | 条件 | 结果 |
| --- | --- | --- | --- |
| 不存在 / Cancelled(inc) | `register_cron` | 无 | Active，分配新 incarnation，游标置 `first_due` |
| Active 或 Exhausted | `register_cron` / `schedule_cron` | 触发集与载荷相同 / 不同 | 相同复用现有代次；不同返回 `IdempotencyConflict` |
| Active(inc, c) | `advance_cron(inc, c)` | `c <= 存储时钟` | 同事务写 occurrence 与 Task（跳过积压时仅推游标），耗尽转 Exhausted |
| Active 或 Exhausted(inc) | `cancel_cron(inc)` | 无 | 转 Cancelled(inc)，返回 `true` |
| 待认领或命名计划(inc, c) | `replace_cron(inc, c)` | 代次与游标未变 | 原子换新代次与模板（7 段认领或仅改策略沿用 `c`，否则从当前起算；高代次记录不被覆盖） |

`list_cron` 按 `kxed_cron_declared` 索引分页（PostgreSQL 若非 HOT 更新膨胀可执行 `REINDEX INDEX CONCURRENTLY kxed_cron_declared;`）；`cron_catalog` 跨声明列出全部活跃计划（含已删声明）。

## 连接与 schema

`SqlTaskStore::migrate` 维护 `kxed_task_records`、`kxed_cron_schedules`、`kxed_cron_occurrences`、`kxed_task_graphs`、`kxed_task_graph_children` 与 `kxed_task_control` 六张表及以 `namespace` 开头的 due、死信、租约、幂等、保留与部分格式索引（自动识别 `-TiDB-` 切换悲观锁与 `NOWAIT` 驱动）。缺失后加索引时按数据库执行在线补建：

| 数据库 | 索引补建方式 | 对线上并发写入的影响 |
| --- | --- | --- |
| SQLite | 迁移事务直接补建 | 补建期间本表写入等待 |
| PostgreSQL | 事务外专用连接执行 `CREATE INDEX CONCURRENTLY IF NOT EXISTS`（持会话级 advisory lock） | 读写不阻塞；超 `startup_timeout` 返 `Unavailable` 但服务端继续建完 |
| MySQL / TiDB | InnoDB 在线 [Online DDL](https://dev.mysql.com/doc/refman/8.0/en/innodb-online-ddl-operations.html)（[并发说明](https://dev.mysql.com/doc/refman/8.0/en/innodb-online-ddl-performance.html)）/ TiDB 异步 [DDL](https://docs.pingcap.com/tidb/stable/ddl-introduction/)（[事务说明](https://docs.pingcap.com/tidb/stable/transaction-overview/)） | 不阻塞并发 DML |

- **SQLite WAL 与组提交**：默认启用 WAL 与 `synchronous=FULL`（严禁放网络文件系统），进程内 FIFO 写闸将接纳、检查点、结算与领取合并为单批至多 64 项的 IMMEDIATE 事务（队列上限 1024 项 / 16MiB，导出 `kxed_task_group_commit_*`）。
- **连接级 5 秒超时保护**：框架不改数据库全局参数，仅在连接或事务级设置 5 秒超时（见 [PostgreSQL 超时](https://www.postgresql.org/docs/18/runtime-config-client.html)、[MySQL 超时](https://dev.mysql.com/doc/refman/8.0/en/server-system-variables.html)与[锁回滚](https://dev.mysql.com/doc/refman/8.0/en/innodb-error-handling.html)）：

| 数据库与连接来源 | 超时参数（均为 5s） | 生效范围 |
| --- | --- | --- |
| PostgreSQL（自建 / 注入） | `statement_timeout`、`lock_timeout`、`idle_in_transaction_session_timeout` | 自建池按 session 设置；注入池在事务内 `SET LOCAL` |
| MySQL / TiDB（自建 / 注入） | `wait_timeout`、`innodb_lock_wait_timeout`、`lock_wait_timeout`（TiDB 换为 `tidb_idle_transaction_timeout`） | 自建池建连设一次；注入池每事务设置（故注入的 MySQL 池须由 Task 独占） |

### 连接回池

基于 `third_party/sqlx-core` 补丁（硬关闭与有界回池探测，见 [`third_party/README.md`](../../../third_party/README.md#sqlx-core-090)），PostgreSQL 比较 `now()` 与 `statement_timestamp()`、MySQL 执行 `ROLLBACK` 并在主从只读报错后淘汰旧连接，超时或残留未结事务直接丢弃连接；建议 Linux 配置 `net.ipv4.tcp_retries2 = 8`（见 [deploy/README.md](../../../deploy/README.md)）。

### 控制面连接池闸门

自建 SQL 池限制只读查询与取消至多占半池连接（至少预留 1 个给前台操作），PostgreSQL / TiDB 带期限接纳至多占 `max_connections - 1` 个许可（满池超时返确定未写入的 `Overloaded`）。

## 审计列

业务表均含[审计字段](../../../docs/AUDIT.md)定义的九个审计列（升级自动补列，类型不符返 `SchemaMismatch`）：

| 存储操作 | `created_*` | `updated_*` | `deleted_*` |
| --- | --- | --- | --- |
| `admit`、Cron 触发、子任务追加 / `open_graph` | `TaskAdmission.actor` / root 创建者 | 同 `created_*` | NULL |
| `claim` / `release` / `renew` | 不变 | `scheduler` / 不变 / 不变 | 不变 |
| `checkpoint`、`finish`、图推进 / `cancel` | 不变 | 复制本行创建者 / 调用者（失败关子任务复制创建者） | 不变 |
| Cron 注册 / 推进 / 换代 / 取消 | 注册者（恢复保留原值） | 注册者 / `cron` / 认领者 / 调用者 | 仅取消写调用者与时刻 |
| `prune` 到期回收 | 物理删除 | 物理删除 | 物理删除 |

## 接纳与幂等

- **幂等键去重**：同声明、同键、同 32B 指纹在保留期内返回原 `TaskId`（异内容返 `IdempotencyConflict`；原记录进入 410 宽限期后重提将键改指新记录）。
- **组提交与带期限接纳**：SQLite / MySQL 组提交按 `Finish > Checkpoint > Claim > Admit` 排序（接纳限占半数份额，未开始即超期返 `Overloaded`）；PostgreSQL / TiDB 发出前超期返 `Overloaded`、事务回滚返 `Unavailable`、提交失联返 `CommitUnknown(TaskId)`。

## 租约与执行权

`claim` 递增 `generation`，`checkpoint` 校验 `(cp_generation, cp_attempt, cp_sequence)` 拦截迟到倒退写入。租约以服务端时钟为准（须开启 NTP slew），`task-sql-clock` 套件在真实容器跳变下验证以下五条不变量：

| 回归用例 | 时钟跳变 | 验证结论 |
| --- | --- | --- |
| `a_forward_jump_past_the_lease_hands_over_exactly_once` | 前跳越过租期 | 新代次接管恰好一次，旧 owner 结算被栅栏拒绝 |
| `a_backward_jump_neither_takes_over_early_nor_repeats_cron` | 向后回拨 | 不提前接管，Cron 不重复触发 |
| `a_forward_jump_past_the_result_ttl_reads_gone_then_not_found` | 前跳越过保留期 | 先读作 410 `task_result_expired`，回收后读作 404 |
| `a_forward_jump_over_missed_periods_fires_each_misfire_policy_by_contract` | 前跳越过 3.5 周期 | `CatchUp` 补 4 个、`Latest` 补 1 个、`Skip` 跳过 |
| `a_delayed_task_claimed_under_a_leading_storage_clock_runs_no_earlier_than_its_delay` | 存储时钟超前 10m | 立即被领走，但等满本机墙钟延迟才执行 handler |

## 终态、取消与保留

`finish_with` 在同一事务或脚本内原子写入终态、保留期与 `.then`/`.catch`/`failed` 后继（子结果受 root 保留期钉住）；`cancel` 仅改写非终态记录；回退上一版本前须排空在途任务与新增结果变体。

## 死信

`DeadLetterStore` 管理状态码 11 的死信记录，配套 `dead_census`、`foreign_format_records`、`admit_all`、`unfinished_named` 与 `cancel_pending` 批量运维接口：

| `DeadLetterStore` 方法 | 存储合同 |
| --- | --- |
| `list_dead(scan)` | 按 `(dead_unix_ms, id)` 升序分页读取未过期死信（`limit` 1..=256，支持按 `name` 过滤） |
| `requeue_dead(id, replacement)` | 原子删除旧死信并接纳新记录、迁移幂等键，并发重投仅一次返回 `true` |
| `purge_dead(ids, actor)` | 将 `expires` 置为当前时刻转入宽限期交 `prune` 物理回收 |

## 优先级与队列

`claim` 严格按优先级（High -> Normal -> Low）、`due_unix_ms` 与 `TaskId` 排序返回；队列分组在进程内按声明集合分别发起 `claim`，存储表不冗余保存队列名。

## 队列控制与互斥键

队列暂停（kind `1`）、并发覆盖（kind `2`）与维护模式（kind `3`）存为共享控制行（SQL `kxed_task_control` 表，Redis `:control` Hash）。互斥键 `exclusive` 保证同键至多单实例持租约运行：

| 存储后端 | 互斥落点 | 领取判定与释放 |
| --- | --- | --- |
| SQL | `kxed_task_control` kind `4` 行 | 排除已占用键，领后条件写抢占；未抢到的 `Queue` 交还、`Skip` 结算为 `Cancelled`；随续租延期、结算删除 |
| Redis/Valkey | `:exclusive` Hash + `:exclusive:until` ZSET | Lua 脚本原子判定并写占用，`Queue` 留队、`Skip` 进 `skipped` 结算为 `Cancelled` |

## 唯一键

接纳时检查持有者状态码是否处于阻挡区间（`UntilStarted <= 1`、`UntilFinished <= 5`）且未出 `period` 窗口；命中时返回原 `TaskId`（开启 `replace` 且旧记录处于 `0`/`1` 时同事务取消旧记录并接管）：

| 存储后端 | 唯一键落点 | 原子判定方式 |
| --- | --- | --- |
| SQL | `kxed_task_control` kind `5` 行 | `INSERT .. ON CONFLICT DO NOTHING` 加条件改指（过期行随 `prune` 清理） |
| Redis/Valkey | `:unique` Hash | `admit` 脚本内原子读取持有者状态并改指 |

## 限速与全局并发

`ClaimLimit`（主名与别名共享 16 位组标识）在领取阶段跨全集群核对窗口计数与并发名额，超限记录保持 `Queued` 不扣 attempt（SQL 存 `kxed_task_control` kind `6`/`7` 行，Redis 存 `:slots:<group>` ZSET 与 `:rate:<group>` Hash）。

## GraphStore 协议

- **分块追加与封口**：`open_graph` 冻结配额，`append_graph_children` 每批至多 64 条 / 1MiB 连续递增追加（重放同前缀幂等返回 `Existing`），`seal_graph` 封口后由 `checkpoint_graph_map` 保存 `<= 131072B` 的 mapper 状态。
- **流式归约与连带关闭**：`begin_graph_reduce` 进入归约，`graph_children` 每页 64 条只读快照拉取；root 失败、取消或超期时同事务分批关闭全部未完 child。

## 持久图执行

子任务 `TaskId` 由 `(root_id, incarnation, ordinal)` 确定性派生；图协调器从 `map_total_bytes` 预留内存，且仅在运行 mapper/reducer 时占用 `concurrency` 槽位、等待 child 期间让出槽位，确保单并发槽也不会死锁（阶段耗时导出 `kxed_task_graph_phase_seconds_total{phase}`）。

## 事务内接纳

`SqlTaskStore::admit_within` 在调用方事务内执行「1 条库身份查询 + 每条记录 1 条插入（带 `.key` 加 1 条预读）」：

- **四方言库身份核对**：PostgreSQL 核对库名、`system_identifier` 与表 OID；MySQL 核对 `@@server_uuid` 与 `DATABASE()`（须直连同一主库）；TiDB 核对 `DATABASE()` 与 `TIDB_TABLE_ID`；SQLite 核对 `pragma_database_list` 文件路径（须用 `BeginWrite::begin_write` 开启 IMMEDIATE 事务）。
- **错误边界**：异库或缺表返 500 `TransactionWrongDatabase`；断连或锁冲突返 503 `Unavailable`。

## 支持与已测版本

服务端版本低于下限时连接直接返回 `BackendMisconfigured` 拒绝启动（下限由 `cargo xtask services floor` 验证）：

| 后端 | 最低支持版本 | 已测下限与当前版本 | 版本下限依据 |
| --- | --- | --- | --- |
| SQLite | 内置 3.51.3 | 3.51.3 | `libsqlite3-sys` 0.37 静态内置编译，不依赖宿主机系统库 |
| PostgreSQL | 14 | 14-alpine、18.6 | 并发建索引依赖 14 引入的 `client_connection_check_interval` |
| MySQL | 8.0 | 8.0、8.4.11 | 领取依赖 `FOR UPDATE SKIP LOCKED` 与 `NOWAIT` |
| TiDB | v8.1 | v8.1.2、v8.5.8 | 依赖 `tidb_idle_transaction_timeout` 与悲观事务 |
| Redis / Valkey | 6.2 / 7.2 | Redis 6.2..8.10.1；Valkey 7.2..9.0.4 | 依赖 Lua `cjson`、`TIME` 与 `INFO` 的 `redis_mode` 字段 |

## 启动格式扫描耗时

SQLite 与 PostgreSQL 走部分索引零行扫描；MySQL 与 TiDB 扫描本 `namespace` 全表（实测斜率约 MySQL 1s/百万行、TiDB 0.6s/百万行），大表请将 `tasks.storage.startup_timeout` 设为预期扫描耗时的两倍以上（同步放大 K8s `startupProbe`，见 [deploy/k8s/README.md](../../../deploy/k8s/README.md)）：

| 本 namespace 行数 | MySQL 8.4 扫描估算 | 建议 `tasks.storage.startup_timeout` |
| --- | --- | --- |
| 100 万以内 / 500 万 | 1s 以内 / 约 5s | 默认 `10s` |
| 1000 万 / 5000 万 | 约 10s / 约 50s | `30s` / `120s` |

## 降级与回退

后加列与 `kxed_task_control` 表在回退后留存无害，但混跑期间旧节点不识别互斥键与队列暂停；回退旧二进制前须先执行 `purge_dead` 清空状态码 11 死信并等待新增失败变体过完保留期。

## 备份与恢复

SQL 备份须对全部六张 `kxed_*` 表取同一时刻的一致快照（Redis 见 [REDIS.md](REDIS.md)）；恢复后过期租约按接管重跑、Cron 按 misfire 策略恢复推进，快照后已执行过的任务会重跑一次，业务副作用须保持幂等。

## 扩容预期

多节点（N=1..10）共享数据源的吞吐扩展实测见 [当前性能结果](../../../docs/PERFORMANCE.md#33-task) 与 [性能与容量验收](../../../benchmark/docs/BENCH.md)。

## 验证

- **SQLite 默认套件**：运行 `cargo test --locked -p kxed-runtime --all-features --test task_storage_sql`。
- **真实 SQL 轮次**：通过 `cargo xtask services rounds --sql <pg|mysql> --only task-sql`（见 [贡献指南](../../../CONTRIBUTING.md#本地测试服务)）执行 `cargo nextest run --profile sql --locked -p kxed-runtime --all-features --run-ignored all --lib --test task_storage_sql -E '(binary(task_storage_sql) & !test(/^paused::/) & !test(/^server_clock::/) & !test(/^faults::blackholed::/) & !test(=process::worker::worker_entry)) | (kind(lib) & test(/^task::storage::sql::transaction::tests::/))'`。
- **容器暂停独立用例**：单独运行 `cargo test --locked -p kxed-runtime --all-features --test task_storage_sql paused:: -- --include-ignored`。
- **Redis / Valkey 与分区可靠性**：KV 套件运行 `cargo test --locked -p kxed-runtime --features task-redis,testing --test task_storage_redis -- --include-ignored --test-threads=1 --skip process::worker_entry`；跨节点与数据源断网接管由 `cargo xtask reliability` 的 `task-partition` 步验证（判据见 [RELIABILITY](../../../docs/RELIABILITY.md#t-ds-task-数据源分区)）。

实现依据：[SeaORM raw SQL](https://www.sea-ql.org/SeaORM/docs/basic-crud/raw-sql/)、[SeaORM 事务使用](https://github.com/SeaQL/sea-orm/blob/master/sea-orm-migration/src/migrator/exec.rs)、[SeaQuery 查询构建](https://github.com/SeaQL/sea-query/blob/master/README.md)、[PostgreSQL 数据库时间](https://www.postgresql.org/docs/18/functions-datetime.html)与 [SQLite WAL](https://www.sqlite.org/wal.html)。
