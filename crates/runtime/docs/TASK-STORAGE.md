# Task 存储协议

[运行时](../README.md)

任务、Cron、MapReduce 子图和死信共用一个存储后端。多个进程要共享持久队列、互相接管任务，须连接同一个库并使用相同的 `namespace`。[选择存储](#facade-配置) · [检查实际后端和恢复任务](#检查实际后端和恢复任务) · [提交与查询](TASK.md)

## facade 配置

在应用的 `config` 目录中创建 `tasks.toml`，把 `backend`、`url` 和 `namespace` 写在 `[storage]` 下。对应环境变量为 `KXED__TASKS__STORAGE__BACKEND`、`KXED__TASKS__STORAGE__URL` 和 `KXED__TASKS__STORAGE__NAMESPACE`。主包先看 `backend`，再按下表[解析连接地址](../../kxed/src/server/config/tasks/storage/resolve.rs)。

| `backend` | 选库顺序 | 缺少地址时 |
| --- | --- | --- |
| `"memory"` | 始终用进程内存，忽略存储 URL | 无需驱动，进程退出即丢失 |
| `"sql"`，别名 `"database"` | 显式 SQL 地址，省略 `url` 才尝试复用业务库 | 编入 `task-sqlite` 时可用默认文件，否则报错 |
| `"redis"`，别名 `"valkey"` | 非空的 `tasks.storage.url` 优先，省略或留空时读 `redis.url` | 两者都没有则报错。见 [Redis 和 Valkey](TASK-REDIS.md#接入) |
| 省略 | 有 `tasks.storage.url` 时按协议选驱动。没有时尝试复用业务库，不会单凭 `redis.url` 选择 Redis | 编入 `task-sqlite` 时用默认文件，否则用进程内存 |

SQLite 使用 `task-sqlite`，PostgreSQL 使用 `task-postgres`，MySQL 与 TiDB 使用 `task-mysql`。这三个特性都包含 `task-sql`。默认文件为工作目录下的 `sqlite://kxed-tasks.sqlite?mode=rwc`。已选定的后端缺驱动、地址协议不匹配或启动时连接失败会报错，不会改连其他库。

### 复用业务库

复用 `database.url` 需要同时编入 `task-sql` 和至少一种 `seaorm-sqlite`、`seaorm-postgres`、`seaorm-mysql` 特性，并为目标库启用对应的 Task 驱动。业务地址须指向文件型 SQLite 或受支持的 SQL 服务器。内存 SQLite 和默认的 `kxed-tasks.sqlite` 都不参与复用。要让框架选业务库，删除各来源中的 `tasks.storage.url` 键，不能用空串占位。

例如，应用已经配置 PostgreSQL 业务库时，给 `kxed` 同时启用 `seaorm-postgres` 与 `task-postgres`，在 `tasks.toml` 写入以下内容。将 `orders` 换成同一应用所有实例共用的命名空间。

```toml
[storage]
backend = "sql"
namespace = "orders"
```

如果只启用 `seaorm-postgres`，上述配置会因缺少 Task SQL 支持而报错。这个构建若同时省略 `backend` 和 `url`，普通任务会落到进程内存。仅增加 `task-sqlite` 也无法连接 PostgreSQL。

应用声明了 Task 或 `#[on(E, durable)]` 订阅者时才会在沿用的业务库里打开完整任务存储。两种声明都没有时，沿用的业务库只承载维护控制表。独立命令进程要查看已有队列，可显式指定非默认的持久 SQL 地址或 Redis 地址。需要[事务内接纳](#事务内接纳)时，业务写入和任务必须落到同一 SQL 库。

应用也可以用 `App::task_store` 注入自定义存储。独立的 `TaskPlugin` 或 `TaskService::new` 未装存储时使用内存。见[主包组装逻辑](../../kxed/src/assembly/default.rs)。

### 检查实际后端和恢复任务

在服务使用的工作目录、配置和环境变量下运行同一个二进制文件。

```bash
./app config check
./app config show tasks
./app about
```

1. 核对 `about` 的 `features`、`config_files` 和 `task_storage`。`task_storage` 显示协议名、进程内存 `memory`、自定义存储 `custom` 或未打开存储 `not opened`。这些命令离线运行，不能证明连通性，也不能区分同一协议下的不同库。URL 会脱敏，需另外核对实际端点、库名、SQLite 路径和 `namespace`。
2. 若普通任务意外落到内存，先检查 `backend = "memory"`、环境覆盖和缺失的 Task 驱动。启动日志中的 `Tasks run in memory and are lost on restart` 也会提示这一风险。`#[on(E, durable)]` 要求持久存储，内存模式和内存 SQLite 均无法通过该项预检。
3. 已打开持久库时，用 `./app task list` 查看未完成任务，`./app cron list` 查看计划。跨节点核对同一个已知且未过期的任务，可在各节点执行 `./app task show <TaskId>`。命令进程看不到服务进程的内存队列或内存 SQLite，返回 `task_shared_storage_required` 并以 69 退出。相对路径 SQLite 文件不存在时，命令也会拒绝新建空库。先核对服务工作目录和挂载卷。
4. 发现连错库时，先停止向旧队列提交新任务，核对未完成任务、计划和已产生的业务副作用。进程内存或内存 SQLite 中的任务要在旧进程退出前处理。文件型 SQLite 要保留原文件和一致备份。切换配置不会迁移旧记录。改正驱动、地址和命名空间后重启，用目标库中已知的任务核对各节点。确需补交时先按业务幂等键确认未完成，避免重复执行。

### 集群预检

| 实际存储 | `task_storage` 预检与恢复边界 |
| --- | --- |
| 进程内存 | Fabric 可把查询和控制请求路由到任务所属进程。允许普通任务随集群启动，`TaskStoreScope::is_degraded()` 为假。所属进程退出后，其他实例无法从内存接管 |
| 内存 SQLite 或相对路径 SQLite | 集群启动时默认拒绝。运行中才加入集群时会告警，`kxed_task_storage_degraded` 变为 1。内存库随进程消失，相对路径按工作目录解析，磁盘文件可以保留，但不同实例可能读写不同文件 |
| 绝对路径 SQLite | 这项预检只看路径。不同主机上的相同绝对路径仍可能指向不同文件，多机部署用共享 SQL 服务器或 Redis |

只有明确允许各进程独立维护 SQLite 队列时，才设 `fabric.allow_process_local = ["task_storage"]`。这会放行预检并使上述指标保持 0，不会共享数据。选择 `fabric.discovery.mode = "storage"` 时还必须有共享控制存储。见[集群预检用例](../tests/task/storage_sql/storage_scope.rs)与[存储发现检查](../../kxed/src/assembly/peer_discovery.rs)。

### 结果过期与删除

| `inspect` | 判定 | HTTP |
| --- | --- | --- |
| `Found` | 记录仍有效 | 正常返回 |
| `Expired` | 超过 `result_ttl`，仍在宽限期 | 410 `task_result_expired` |
| `Absent` | 找不到记录 | 404 `task_not_found` |

SQL 用一次主键查询读取记录和数据库时钟。过期查询计入 `kxed_task_result_read_total{outcome="expired"}`。`prune(limit, grace)` 只在 `expires + grace` 后删终态行，[实测留存](../../../benchmark/docs/BENCH.md#21-有界资源)约为 `2 × result_ttl`。

等待结果时，`settled_among` 批量轮询任务状态。SQL 存储把这类轮询计入后台读取，连接池为前台查询预留的许可仍可用于 `inspect`。只有一条连接时，轮询直接在连接池排队。

### 自定义后端

实现 `TaskStore`、`CronStore`、`GraphStore` 和 `DeadLetterStore`，覆盖 `hold_unexplained`、`clock` 与[领取顺序](#优先级与队列)。对照 [存储测试](../tests/task/storage_contract/) 验证。

- 用 `CronScheduleId::from_bytes` 和 `CronOccurrenceId::new` 生成标识。
- `storage::lease_ms` 允许 1ms 到 24h，`storage::retention_ms` 至少 1ms。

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

- **启动**。自建池在 `connect` 内用 [advisory lock](https://www.postgresql.org/docs/18/explicit-locking.html) 幂等建表并检查健康。注入存储在 `start` 阶段按 `storage_startup_timeout` 检查。
- **运行期故障**。按 `Unavailable` 退避重试，计 `kxed_task_storage_error_total` 并触发 `KxedTaskStorageFailing`。每 30s 最多写一条 warn。`/readyz` 保持可用，避免共享队列故障中断全站 HTTP。
- **数据源中断放大实测（`cargo xtask db-outage`）**：租期 6s 下注入 10..15s 断连（中断前提交 6 个长任务），仅中断前已在跑的 6 个任务因失租各被接管重跑一次，全场景 `Lost = 0`：

| 存储后端 | 场景数 | 每场景任务数 | 每场景执行次数 | Lost |
| --- | --- | --- | --- | --- |
| PostgreSQL、MySQL（N=1 / N=3） | 各 10 | 7 / 9 | 13 / 15 | 0 |
| Redis、Valkey（N=1 / N=3） | 10..40 | 9 / 15 | 14..15 / 21 | 0 |
| 仅断 Redis，Task 在 SQL 上 | 20 | 3 或 9 | 与任务数相同 | 0 |

- **优雅停机释放租约**：停机先在 `control_timeout` 内等在途 handler 返回补提终态，被打断的未完 attempt 写回未开始回 `Queued`，其余已领租约、重试等待与等待子任务的 root 全部主动 `release` 免等自然过期（预留 `control_timeout + poll_interval` 及后续插件四分之一窗口）。
- **亲和租约**。接收 `TaskAffinity` 转发的节点每 `min(lease_duration, 剩余租期) / 3` 调用 `observe_lease`。失租或确认记录损坏时立即停止执行。
- **交还**。目标停机或首次核对不可用时交还记录，最多连续 8 次。
- **领取**。lane 0 领取 Normal 和 child，lane 1 领取图 root。立即任务写入 `min(本机 due, 存储时钟)`，避免跨机时钟偏差导致漏领。
- **退避**。长退避立即 `release` 让出槽位。本机准入已满时 `release` 并退避，计 `kxed_task_reject_total{scope="admission"}`。
- **等待结果**。同进程等待者共享一次 `settled_among` 轮询，每批 64 个 ID。PostgreSQL 和 MySQL 的在途写事务超过 `control_timeout` 后，在后台继续尝试提交，限时 `connect_timeout`。
- **SQL 领取**。先用无锁 `LIMIT 1` 探测。有候选时将 8 个分支按优先级与到期时刻归并。PostgreSQL 和 MySQL 用 `SKIP LOCKED`，TiDB 用 `NOWAIT`，SQLite 用组提交。
- **图并发**。核对并发与 `reorder_window` 时只锁 `kxed_task_graphs` 的图行，root 任务行保持可用。翻页预算为 250ms。
- **图锁顺序**。写图按 `root -> 图行 -> child` 加锁防止死锁。只读进度在 `REPEATABLE READ` 快照下无锁读取。MySQL 和 TiDB 在领取阶段取得图行锁后，用 `FOR UPDATE` 重新核对窗口内的关联和子任务租约，防止把锁前的快照与新的子任务数混用。
- **执行信封**。读写格式 7/6，兼容读取格式 5，升级方式见[框架设计](../../../docs/concepts/DESIGN.md)。进程存活期间，关联取消令牌（linked token）的取消会同步至存储。
- **存储时钟**。每 `lease_duration / 3` 采样一次，导出 `kxed_task_storage_clock_offset_seconds` 和跳变计数 `kxed_task_storage_clock_jump_total{direction="forward|backward"}`。

| 异常记录或扫描条件 | 隔离处置行为 | 指标或日志 |
| --- | --- | --- |
| 信封格式号未知（高于 7 或低于 5） | 不执行不结算，留租期自然到期；用 `task list/cancel --foreign-format` 处理 | `kxed_task_unexplained_records_total{outcome="foreign_format"}`，告警 `KxedTaskForeignFormatReleased` |
| 格式号认识但解码失败：第 1..4 次 vs 第 5 次 | 前 4 次保留租期等新版本；第 5 次结算为 `Failed(Unreadable)` | `outcome="held"` / `outcome="settled"` |
| Cron 计划或 SQL 候选单行损坏（`id` 与 `incarnation` 可读） | 进程内排除一个租期（Cron 计 `kxed_task_cron_corrupt_total`），同批其余照常推进 | error 日志带 `schedule_id` 或 `task_id` |
| Cron 扫描遇无法定位单行的错误 vs 领取/清理遇全局损坏 | Cron 暂停本机扫描一租期；领取/清理全局损坏退出执行器由 supervisor 报错 | `kxed_task_storage_error_total` |

## 持久 Cron

启用 `scheduling_enabled` 的节点每轮扫描 `cron_scan_limit` 条计划，每条最多推进 `cron_catch_up_limit` 步。

每条计划在同一事务内核对 `(incarnation, 预期游标)`，再写入游标、occurrence 和 Task。format 2..5 支持 5 段、7 段和 `CRON_TZ=` 模板。见 [TASK 第 5 节](TASK.md#5-trigger-和-cron-occurrence)。

### 计划记录状态机

同一 `CronScheduleId` 维护唯一记录，状态含 Active（`0`）、Cancelled（`1`）、Exhausted（`2`）：

| 起始状态 | 操作 | 条件 | 结果 |
| --- | --- | --- | --- |
| 不存在 / Cancelled(inc) | `register_cron` | 无 | Active，分配新 incarnation，游标置 `first_due` |
| Active 或 Exhausted | `register_cron` / `schedule_cron` | 触发集与载荷相同 / 不同 | 相同复用现有代次；不同返回 `IdempotencyConflict` |
| Active(inc, c) | `advance_cron(inc, c)` | `c <= 存储时钟` | 同事务写 occurrence 与 Task（跳过积压时仅推游标），耗尽转 Exhausted |
| Active 或 Exhausted(inc) | `cancel_cron(inc)` | 无 | 转 Cancelled(inc)，返回 `true` |
| 待认领或命名计划(inc, c) | `replace_cron(inc, c)` | 代次与游标未变 | 原子换新代次与模板（7 段认领或仅改策略沿用 `c`，否则从当前起算；高代次记录不被覆盖） |

`list_cron` 按声明分页。默认表的分页索引为 `kxed_cron_schedules_declared`。PostgreSQL 上非 HOT 更新造成索引膨胀时，可执行 `REINDEX INDEX CONCURRENTLY kxed_cron_schedules_declared;`。使用自定义表名时，先核对数据库中的实际索引名。`cron_catalog` 跨声明列出全部活跃计划，包含已删除声明的计划。

## 连接与 schema

SQLite 内存库只在进程内生效。默认缓存设置下，`sqlite:events?mode=memory` 让同名任务连接池共享表和数据。`sqlite::memory:` 和 `sqlite:?mode=memory` 各自建库，同一个池的连接共享数据，不同池彼此隔离。最后一条连接关闭后数据就会消失，不能用于持久订阅。

`SqlTaskStore::migrate` 维护六张表。

- 任务和控制表为 `kxed_task_records`、`kxed_task_control`。
- 定时任务表为 `kxed_cron_schedules`、`kxed_cron_occurrences`。
- 任务图表为 `kxed_task_graphs`、`kxed_task_graph_children`。

用 `with_table_prefix` 或 `with_tables` 自定义表名时，`SqlTaskStore::tables()` 保留配置中的大小写。PostgreSQL 按建表语句的规则将未加引号的名称转为小写。例如前缀 `Tenant_B` 对应 `tenant_b_task_records`。读写和索引补建都使用同一张表。

克隆 `SqlTaskStore` 后可以给副本换一组表名。两个实例仍共用连接池和写入队列。组提交按表配置分批，每个批次只写入提交方指定的表。任务图进度、异常记录和互斥占用的本地索引也分别维护。

due、死信、租约、幂等、保留和部分格式索引均以 `namespace` 开头。缺失索引按数据库在线补建。同名的幂等索引若不唯一、键列不同或条件更窄，启动返回 `SchemaMismatch` 且不改动该索引，删掉后重启即可补建。识别到 `-TiDB-` 时自动切换到悲观锁和 `NOWAIT`。

| 数据库 | 索引补建方式 | 对线上并发写入的影响 |
| --- | --- | --- |
| SQLite | 迁移事务直接补建 | 补建期间本表写入等待 |
| PostgreSQL | 事务外专用连接执行 `CREATE INDEX CONCURRENTLY IF NOT EXISTS`（持会话级 advisory lock） | 读写不阻塞；超 `startup_timeout` 返 `Unavailable` 但服务端继续建完 |
| MySQL / TiDB | InnoDB 在线 [Online DDL](https://dev.mysql.com/doc/refman/8.0/en/innodb-online-ddl-operations.html)（[并发说明](https://dev.mysql.com/doc/refman/8.0/en/innodb-online-ddl-performance.html)）/ TiDB 异步 [DDL](https://docs.pingcap.com/tidb/stable/ddl-introduction/)（[事务说明](https://docs.pingcap.com/tidb/stable/transaction-overview/)） | 不阻塞并发 DML |

启动检查同时核对表名和索引名。MySQL 和 TiDB 在目标表上补建缺失索引，保留其他表的同名索引。SQLite 和 PostgreSQL 同一命名空间内的索引名不能重复。若名称被其他表占用，启动返回 `CorruptRecord`。先核对索引用途，解决重名后再启动。

多实例同时补建时，TiDB 可能在索引可见之前返回 1061。任务存储等到当前库的目标表出现该索引再校验。遇到 8028 时，只有目录里仍缺少该索引才重试。连接启动仍受 `startup_timeout` 限制，等待超时返回 `Unavailable`。

- **SQLite WAL 与组提交**：默认启用 WAL 与 `synchronous=FULL`。WAL 靠同一台主机的共享内存协调读写，数据库文件不能放在网络文件系统上。进程内 FIFO 写闸将接纳、检查点、结算与领取合并为单批至多 64 项的 IMMEDIATE 事务（队列上限 1024 项 / 16MiB，导出 `kxed_task_group_commit_*`）。
- **超时保护**。5 秒超时只作用于连接或事务，保留数据库全局参数。

配置前核对 [PostgreSQL 超时](https://www.postgresql.org/docs/18/runtime-config-client.html)或 [MySQL 超时](https://dev.mysql.com/doc/refman/8.0/en/server-system-variables.html)。

MySQL 遇到锁等待超时后，按[锁回滚规则](https://dev.mysql.com/doc/refman/8.0/en/innodb-error-handling.html)判断受影响的语句与事务。

| 数据库与连接来源 | 超时参数（均为 5s） | 生效范围 |
| --- | --- | --- |
| PostgreSQL（自建 / 注入） | `statement_timeout`、`lock_timeout`、`idle_in_transaction_session_timeout` | 自建池按 session 设置；注入池在事务内 `SET LOCAL` |
| MySQL / TiDB（自建 / 注入） | `wait_timeout`、`innodb_lock_wait_timeout`、`lock_wait_timeout`（TiDB 换为 `tidb_idle_transaction_timeout`） | 自建池建连设一次；注入池每事务设置（故注入的 MySQL 池须由 Task 独占） |

### 连接回池

[`third_party/sqlx-core` 补丁](../../../third_party/README.md#sqlx-core-091)限制回池检查时长。超时或仍有未结束的事务时，直接关闭连接。

- PostgreSQL 比较 `now()` 与 `statement_timestamp()`。
- MySQL 执行 `ROLLBACK`。主从切换后遇到只读错误，淘汰旧连接。
- Linux 建议配置 `net.ipv4.tcp_retries2 = 8`，见[部署说明](../../../deploy/README.md)。

### 控制面连接池闸门

自建 SQL 池限制只读查询与取消至多占半池连接（至少预留 1 个给前台操作），PostgreSQL / TiDB 带期限接纳至多占 `max_connections - 1` 个许可（满池超时返确定未写入的 `Overloaded`）。

## 审计列

业务表均含[审计字段](../../../docs/reference/AUDIT.md)定义的九个审计列（升级自动补列，类型不符返 `SchemaMismatch`）：

| 存储操作 | `created_*` | `updated_*` | `deleted_*` |
| --- | --- | --- | --- |
| `admit`、Cron 触发、子任务追加 / `open_graph` | `TaskAdmission.actor` / root 创建者 | 同 `created_*` | NULL |
| `claim` / `release` / `renew` | 不变 | `scheduler` / 不变 / 不变 | 不变 |
| `checkpoint`、`finish`、图推进 / `cancel` | 不变 | 复制本行创建者 / 调用者（失败关子任务复制创建者） | 不变 |
| Cron 注册 / 推进 / 换代 / 取消 | 注册者（恢复保留原值） | 注册者 / `cron` / 认领者 / 调用者 | 仅取消写调用者与时刻 |
| `prune` 到期回收 | 物理删除 | 物理删除 | 物理删除 |

## 接纳与幂等

[批量提交](TASK.md#批量提交)在 SQL 中共用一个事务，在 Redis 中共用一次脚本。唯一键命中时，返回的句柄可指向已存在的任务。同一批内依次应用冲突策略，含 `Replace` 的顺序会影响最终保留的任务。

自定义存储的 `TaskStore::admit_all` 默认返回 `UnsupportedBackend`。实现时应在给定期限内整批写入，按输入顺序返回任务 ID。任一项冲突导致整批拒绝时，不留下该批的新增记录。若确认丢失，返回 `CommitUnknown` 并携带可核对的任务 ID，调用方先查记录再决定是否重试。见[跨后端批量接纳测试](../tests/task/storage_contract/submit_all.rs)。

- **幂等键去重**：同声明、同键、同 32B 指纹在保留期内返回原 `TaskId`（异内容返 `IdempotencyConflict`；原记录进入 410 宽限期后重提将键改指新记录）。
- **组提交**。SQLite 按 `Finish > Checkpoint > Claim > Admit` 排序。MySQL 单独领取，交还租约与结算的优先级相同。两种后端都为已接纳的任务保留至少一半队列容量。TiDB 仅在交还租约时使用组提交，可通过 `kxed_task_group_commit_*` 查看批次和写入数。
- **交还租约**。MySQL 与 TiDB 可以一次交还多个不同任务的租约。数据库按命名空间、任务 ID、记录代次、持有者和领取序号核对每条仍有效的租约。更新条数少于请求数时，先回滚，再逐条交还并分别返回结果。队列满时直接逐条写入。
- **带期限接纳**。SQLite 和 MySQL 的接纳在开始执行前超期时返回 `Overloaded`。PostgreSQL 和 TiDB 在发出前超期时返回 `Overloaded`，事务回滚时返回 `Unavailable`，提交失联时返回 `CommitUnknown(TaskId)`。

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

同一 namespace 的实例从 SQL `kxed_task_control` 表或 Redis `:control` Hash 同步共享控制行。`(kind, name)` 决定作用对象。控制行由对应接口管理，直接改存储会绕过参数检查和本机唤醒。

| `ControlKind` | `kind` | `name` 和作用 |
| --- | --- | --- |
| `QueuePause` | `1` | 队列名，停止领取该队列的任务 |
| `QueueConcurrency` | `2` | 队列名，`state` 覆盖队列并发配置 |
| `Maintenance` | `3` | `app`，保存应用维护状态 |
| `PeerSeed` | `8` | 集群和节点标识，记录[存储发现](FABRIC-TRANSPORT.md)使用的种子地址 |
| `CronPause` | `9` | 计划 ID，[暂停该计划](TASK.md#暂停和恢复计划)的自动触发，恢复时删除 |

`exclusive` 对同一业务键的执行加互斥租约。即使控制行暂停了后续领取，也要等在途执行结束或租约到期才能释放占用。

SQL 存储按任务 ID、实例号、持有者和领取序号核对互斥键与全局并发名额。任务过期后，即使新任务复用同一 ID 和领取序号，旧任务也不能释放或延长新任务的占用。

| 存储后端 | 互斥落点 | 领取判定与释放 |
| --- | --- | --- |
| SQL | `kxed_task_control` kind `4` 行 | 排除已占用键，领后条件写抢占；未抢到的 `Queue` 交还、`Skip` 结算为 `Cancelled`；随续租延期、结算删除 |
| Redis/Valkey | `:exclusive` Hash + `:exclusive:until` ZSET | Lua 脚本原子判定并写占用，`Queue` 留队、`Skip` 进 `skipped` 结算为 `Cancelled` |

## 唯一键

接纳时检查持有者状态码是否处于阻挡区间（`UntilStarted <= 1`、`UntilFinished <= 5`）且未出 `period` 窗口；命中时返回原 `TaskId`（开启 `replace` 且旧记录处于 `0`/`1` 时同事务取消旧记录并接管）：

| 存储后端 | 唯一键落点 | 原子判定方式 |
| --- | --- | --- |
| SQL | `kxed_task_control` kind `5` 行 | 插入冲突时保留原行，再按条件改指。MySQL 和 TiDB 用 `FOR UPDATE` 读取唯一键和对应任务的当前状态。过期行随 `prune` 清理 |
| Redis/Valkey | `:unique` Hash | `admit` 脚本内原子读取持有者状态并改指 |

## 限速与全局并发

`ClaimLimit`（主名与别名共享 16 位组标识）在领取阶段跨全集群核对窗口计数与并发名额，超限记录保持 `Queued` 不扣 attempt（SQL 存 `kxed_task_control` kind `6`/`7` 行，Redis 存 `:slots:<group>` ZSET 与 `:rate:<group>` Hash）。

## GraphStore 协议

- **分块追加与封口**：`open_graph` 冻结配额，`append_graph_children` 每批至多 64 条 / 1MiB 连续递增追加（重放同前缀幂等返回 `Existing`），`seal_graph` 封口后由 `checkpoint_graph_map` 保存 `<= 131072B` 的 mapper 状态。
- **流式归约与连带关闭**：`begin_graph_reduce` 进入归约，`graph_children` 每页 64 条只读快照拉取；root 失败、取消或超期时同事务分批关闭全部未完 child。

## 持久图执行

子任务 `TaskId` 由 `(root_id, incarnation, ordinal)` 确定性派生。

图协调器从 `map_total_bytes` 预留内存。仅运行 mapper 或 reducer 时占用 `concurrency` 槽位，等待 child 时让出槽位，单槽也可运行。阶段耗时见 `kxed_task_graph_phase_seconds_total{phase}`。

## 事务内接纳

`SqlTaskStore::admit_within` 在调用方事务内先查一次库身份，防止误写其他库里的同名任务表。新记录执行 1 条插入，带 `.key` 的记录多 1 条预读。MySQL 和 TiDB 预读命中时会锁定并复核当前记录，避免把事务快照中已过期的任务 ID 交给调用方。另一事务先提交同一个键时，插入冲突后同样按当前记录核对声明和指纹。

| 数据库 | 身份核对项 | 事务要求 |
| --- | --- | --- |
| PostgreSQL | 库名、`system_identifier`、表 OID | 同库同表 |
| MySQL | `@@server_uuid` 和 `DATABASE()` | 直连同一主库 |
| TiDB | `DATABASE()` 和 `TIDB_TABLE_ID` | 同库同表 |
| SQLite | `pragma_database_list` 文件路径 | 用 `BeginWrite::begin_write` 开启 IMMEDIATE 事务 |

异库或缺表返回 500 `TransactionWrongDatabase`。断连或锁冲突返回 503 `Unavailable`。

## 支持与已测版本

服务端版本低于下限时连接直接返回 `BackendMisconfigured` 拒绝启动（下限由 `cargo xtask services floor` 验证）：

| 后端 | 最低支持版本 | 已测下限与当前版本 | 版本下限依据 |
| --- | --- | --- | --- |
| SQLite | 内置 3.54.1 | 3.54.1 | `libsqlite3-sys` 0.39 静态内置编译，不依赖宿主机系统库 |
| PostgreSQL | 14 | 14-alpine、18.6 | 并发建索引依赖 14 引入的 `client_connection_check_interval` |
| MySQL | 8.0 | 8.0、8.4.11 | 领取依赖 `FOR UPDATE SKIP LOCKED` 与 `NOWAIT` |
| TiDB | v8.1 | v8.1.2、v8.5.8 | 依赖 `tidb_idle_transaction_timeout` 与悲观事务 |
| Redis / Valkey | 6.2 / 7.2 | Redis 6.2..8.10.1；Valkey 7.2..9.0.4 | 依赖 Lua `cjson`、`TIME` 与 `INFO` 的 `redis_mode` / `server_mode` 字段 |

## 启动格式扫描耗时

SQLite 与 PostgreSQL 使用部分索引，扫描 0 行。MySQL 和 TiDB 扫描本 `namespace` 的全部行，每百万行实测分别约 1s 和 0.6s。

大表的 `tasks.storage.startup_timeout` 至少设为预计扫描耗时的两倍。同步放宽 [K8s `startupProbe`](../../../deploy/k8s/README.md)。

| 本 namespace 行数 | MySQL 8.4 扫描估算 | 建议 `tasks.storage.startup_timeout` |
| --- | --- | --- |
| 100 万以内 / 500 万 | 1s 以内 / 约 5s | 默认 `10s` |
| 1000 万 / 5000 万 | 约 10s / 约 50s | `30s` / `120s` |

## 降级与回退

后加列与 `kxed_task_control` 表在回退后留存无害，但混跑期间旧节点不识别互斥键与队列暂停；回退旧二进制前须先执行 `purge_dead` 清空状态码 11 死信并等待新增失败变体过完保留期。

## 备份与恢复

SQL 备份须对全部六张 `kxed_*` 表取同一时刻的一致快照（Redis 见[用 Redis 存储任务](TASK-REDIS.md)）；恢复后过期租约按接管重跑、Cron 按 misfire 策略恢复推进，快照后已执行过的任务会重跑一次，业务副作用须保持幂等。

## 扩容预期

多节点（N=1..10）共享数据源的吞吐扩展实测见 [当前性能结果](../../../docs/maintainers/PERFORMANCE.md#33-task) 与 [性能与容量验收](../../../benchmark/docs/BENCH.md)。

## 验证

- **SQLite 默认套件**：运行 `cargo test --locked -p kxed-runtime --all-features --test task_storage_sql`。
- **SQL**。按[本地测试服务](../../../CONTRIBUTING.md#本地测试服务)启动数据库，运行 `cargo xtask services rounds --sql <pg|mysql> --only task-sql`，覆盖存储接口和事务。
- **容器暂停独立用例**：单独运行 `cargo test --locked -p kxed-runtime --all-features --test task_storage_sql paused:: -- --include-ignored`。
- **Redis 和 Valkey**。运行 [KV 容器测试](TASK-REDIS.md#验证与依据)。
- **跨节点接管**。`cargo xtask reliability` 的 `task-partition` 步骤验证数据源断网后的接管，见[判据](../../../docs/maintainers/RELIABILITY.md#t-ds-task-数据源分区)。

| 实现依据 | 文档 |
| --- | --- |
| SQL 执行与事务 | [SeaORM raw SQL](https://www.sea-ql.org/SeaORM/docs/basic-crud/raw-sql/) · [SeaORM 事务使用](https://github.com/SeaQL/sea-orm/blob/master/sea-orm-migration/src/migrator/exec.rs) |
| 构建查询 | [SeaQuery](https://github.com/SeaQL/sea-query/blob/master/README.md) |
| 数据库行为 | [PostgreSQL 数据库时间](https://www.postgresql.org/docs/18/functions-datetime.html) · [SQLite WAL](https://www.sqlite.org/wal.html) |
