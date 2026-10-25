# Task 存储协议

`kxed_task::storage::TaskStore` 拥有持久任务记录的接纳、幂等、租约、终态和回收协议，并继承 `CronStore` 的计划协议与 `GraphStore` 的 Map/MapReduce 图协议。三者使用同一个原子存储。`SqlTaskStore` 使用 SeaORM，支持 SQLite、PostgreSQL、MySQL 和 TiDB（自建；TiDB Cloud 已实现，真实环境验证 UNKNOWN，见 [已知问题](../../docs/KNOWN-ISSUES.md#tidb-cloud)）；`RedisTaskStore` 使用 Fred，支持 Redis 和 Valkey。数据源选择与进程数量无关；共享工作的进程连接同一个数据库并使用同一个 namespace。

自定义实现使用与内置后端相同的公开构件：`CronScheduleId::from_bytes` 与 `CronOccurrenceId::new` 还原存储的 id，请求类型的 `validate` 校验输入，`storage::lease_ms`（`claim`、`renew`，1ms..=24h）与 `storage::retention_ms`（`finish`、`cancel`、Cron 保留期，至少 1ms）换算时长，越界返回 `InvalidRecord`。框架不对外发布一致性测试套件；SQLite、PostgreSQL、MySQL 与 Redis 后端共用 `tests/storage_contract/` 中由 `contract_cases!` 列出的接纳、检查点、无法解释计数、保留期、结算时接纳后继、Cron 与 Graph 合同用例，它们是自定义实现的行为参照。自定义实现还要提供 `hold_unexplained`（在有效租约下递增并返回计数，租约失效返回 `None`）、`clock`（存储时钟，unix 毫秒）与 `DeadLetterStore`（见[死信](#死信)），并按[优先级与队列](#优先级与队列)的顺序返回领取结果；死信与优先级的合同用例同样在这张清单里，死信按页重放的一轮边界（满页、坏记录、存储时钟落后应用主机）在 `tests/storage_contract/dead_letter_round/` 中，SQL 与 Redis 后端共用；`tests/storage_contract/` 收两个后端共用的全部场景，`storage_sql` 与 `storage_redis` 两个 target 各用一行 `#[path]` 引入它。

逻辑过期与物理删除分开。`inspect` 返回三种结论：`Inspection::Found`、`Inspection::Expired { expired_at_unix_ms }`（终态记录已过 `expires`、尚未删除）和 `Inspection::Absent`（从未存在或已被回收）；`get` 只对可见记录返回 `Some`。`prune(limit, grace)` 只删除 `expires + grace` 已到的终态记录，持久 runtime 传入 `result_ttl`，所以终态记录在过期后仍以 `Expired` 读出一个 `result_ttl`，物理留存最长约为 2×`result_ttl`（Redis 内存与 PostgreSQL 表大小的实测见 [BENCH 第 2.1 节](../../docs/BENCH.md#21-有界资源)的 L40）。服务层把 `Expired` 报成 `TaskLookupError::Expired`、`TaskStatusError::Expired` 与 `ResultReadError::ResultExpired`，HTTP 映射为 410 `task_result_expired`，结果读取计入 `kxed_task_result_read_total{outcome="expired"}`；已过期记录没有可比对的快照，`lookup_task` 不做类型校验。取消遇到已过期记录返回 `TaskControlError::NotFound`。404 `task_not_found` 只表示记录不存在或类型不符，宽限期内出现的 404 因此说明记录从未写入或存储丢失了它。

facade 的默认 assembly 为 `Normal`、`Map`、`MapReduce` 安装持久执行。`submit`（含 `.at`、`.after` 与 `.within` builder）、`lookup_task` 和 `TaskHandle` 使用相同 API。具备 execution 资格的进程按本机并发容量自动领取 Normal 任务；具备 scheduling 资格的进程扫描 Cron 和领取图根。共享相同数据库与 namespace 的新进程自动参与执行。

`TaskService::new` 和未安装存储的独立 `TaskPlugin` 提供显式内存执行。持久模式支持三种 Task mode 的 Now、At、After、Cron、查询和取消，Normal handler 与图内 Normal child 使用同一重试执行路径。一次性任务支持 linked `CancellationToken`；Cron 计划不绑定进程内 token，通过 `CronHandle::cancel` 取消计划。

## facade 配置

`App::new()` 从 typed `tasks.storage` 配置建立存储连接、初始化记录格式并检查健康。`tasks.storage.url` 没写时，开了 `seaorm-*` feature 且 `database.url` 指向 SQL 库（内存 SQLite 除外）就用业务库，没有 Task 声明与 durable 订阅者的应用不打开它、不在业务库里建表，否则默认 URL 为 `sqlite://kxed-tasks.sqlite?mode=rwc`，相对路径以进程工作目录为基准；命令进程遇到此前不存在的相对路径文件时不新建，以 69 退出并写出绝对路径。所有进程使用同一个配置规则，不根据进程数量选择或切换数据源。共享队列的实例必须使用应用配置的同一数据库与 namespace；应用负责选择可共享的持久数据源。

| 配置键 | 环境变量 | 默认值与范围 |
| --- | --- | --- |
| `tasks.storage.url` | `KXED__TASKS__STORAGE__URL` | 没写时，开了 `seaorm-*` feature 且 `database.url` 指向 SQL 库（内存 SQLite 除外）就用业务库，否则是 `sqlite://kxed-tasks.sqlite?mode=rwc`；最多 8192 字节，必须对应已编译驱动 |
| `tasks.storage.namespace` | `KXED__TASKS__STORAGE__NAMESPACE` | `kxed`，1..=128 个 ASCII 字母、数字或 `._-` |
| `tasks.storage.max_connections` | `KXED__TASKS__STORAGE__MAX_CONNECTIONS` | `4`，范围 1..=256 |
| `tasks.storage.startup_timeout` | `KXED__TASKS__STORAGE__STARTUP_TIMEOUT` | `10s`，大于 0 且不超过 300s，覆盖连接、schema 和健康检查；PostgreSQL 已有大表补建索引超过它时启动返回 `Unavailable`，补建会话关掉了客户端断开检查，服务端仍把索引建完，后续启动不从头重建（见[连接与 schema](#连接与-schema)）；注入存储在 start 时的健康检查、启动时的声明名字普查（`name_census`）与运行期 `TaskService::backlog()` 的整次普查同样使用这个预算（`TaskSettings::storage_startup_timeout`），`backlog()` 超过它返回 `TaskControlError::Timeout` |
| `tasks.storage.connect_timeout` | `KXED__TASKS__STORAGE__CONNECT_TIMEOUT` | `5s`，大于 0 且不超过 300s，用于连接与池获取 |

facade 始终编译 SQLite 驱动。feature `task-postgres` 和 `task-mysql` 分别追加 PostgreSQL 和 MySQL 驱动；`seaorm-postgres`、`seaorm-mysql` 同时启用对应的 Task 驱动。Redis 和 Valkey 使用 facade feature `task-redis`，独立 `kxed-task` 使用 `storage-redis`；TLS 追加 `task-redis-tls` 或 `storage-redis-tls`。独立 SQL assembly 使用 `storage-sqlite`、`storage-postgres` 或 `storage-mysql`。URL 的 scheme 受支持而对应 feature 没有打开时返回 `TaskStoreError::FeatureDisabled`，错误文本同时写出 `kxed-task` feature 与 facade feature 名；不认识的 scheme 返回 `UnsupportedBackend`。无效配置、未编译驱动、连接失败或 schema 不兼容会阻止启动，不回退到内存队列，错误不回显 URL。应用没有任何 Task 声明时，默认 assembly 不打开 Task 存储，也不要求配置它。

`TaskPlugin` 启动时提供 `storage::TaskStoreScope`：`locality()` 由配置判定（`Memory`、`SqliteInMemory`、`SqliteRelativePath`、`SqliteAbsolutePath`、`Shared`、`CallerDefined`），`clustered()` 读进程拓扑 latch。按进程分裂的承认由 `fabric.allow_process_local` 统一给出，列出 `task_storage` 即承认集群里相对路径或内存 SQLite 按进程分裂：启动不再拒绝，运行期加入集群也不 warn，`kxed_task_storage_degraded` 为 0。

相对路径或内存 SQLite 且未承认时，每个进程各有一份队列与结果，一个进程提交的 Task 在其他进程上查不到：启动时已在集群中（配置了 `fabric.seeds`）的进程在 TaskPlugin build 阶段拒绝启动，此时还没有连接存储；单进程启动后才被加入集群的进程不能因成员变化退出，在加入时写一条 warn，`is_degraded()` 变为 true，`kxed_task_storage_degraded` 为 1，readiness 不变。显式内存模式（`Memory`）经 Fabric 路由与 owner 查询跨进程可见，不按这条判据处理。绝对路径的 SQLite 不判降级，多个进程能否共享它由文件所在的存储决定，见[连接与 schema](#连接与-schema)。

连接配置字段越界返回 `TaskStoreError::InvalidConfig`，内容指名字段与要求（facade 在 `tasks` namespace 下报为 `storage.max_connections must be in 1..=256` 这类公开键）；服务端运行要求不满足返回 `BackendMisconfigured`。

`App::task_store(Arc<dyn TaskStore>)` 可注入应用管理的存储，覆盖默认连接创建。协议类型位于 `kxed::task::storage`。默认存储连接由 TaskPlugin 管理，在任务停止后关闭；注入的存储由调用方管理生命周期，框架不会关闭调用方的连接池。`tasks.storage.url = "sqlite::memory:"` 经过相同 SQL 执行路径，适合测试与临时 embedding，不保留重启数据；`kxed::testing::config()` 在 `tasks.storage.url` 与业务库都没写时用它代替缺省文件，`kxed::testing::TestApp::start` 在应用没有调用 `App::config` 时使用这份配置。

## TaskService 接入

独立 assembly 可使用 `TaskPlugin::with_sql_storage(SqlTaskStoreConfig)` 或 `TaskPlugin::with_redis_storage(RedisTaskStoreConfig)`，由 TaskPlugin 初始化并关闭连接；两种配置都用 `X::default()` 加逐字段的 `with_<字段>` 构造。Redis/Valkey 配置、运行要求和持久化边界见 [Redis/Valkey Task 存储](REDIS.md)。应用也可管理一个专用于 Task 的 SeaORM 连接池，先运行 `SqlTaskStore::migrate`，再通过 `with_storage` 注入唯一的 TaskPlugin。`migrate` 与 `new` 的 `ActorIdKind` 取应用 `[audit]` 配置的 `AuditConfig::actor_id_kind()`，两者必须相同，见[审计列](#审计列)。连接池必须保留到 TaskPlugin 完成 drain 和 shutdown。

```rust
use kxed_core::audit::ActorIdKind;
use kxed_task::{TaskPlugin, TaskSettings};
use kxed_task::storage::SqlTaskStore;
use std::sync::Arc;

async fn tasks(database: sea_orm::DatabaseConnection) -> Result<TaskPlugin, kxed_task::storage::TaskStoreError> {
    let store = Arc::new(SqlTaskStore::new(database, "backend", ActorIdKind::BigInt).await?);
    Ok(TaskPlugin::new(TaskSettings::default()).with_storage(store))
}
```

`SqlTaskStore::connect` 初始化 Task、Cron 与图 schema，并返回已通过健康检查的存储。表、索引与审计列齐备时只读取数据库目录，避免扩容启动重复执行 DDL，阻塞正在运行的 Task/Cron 事务。首次 PostgreSQL 初始化使用事务级 advisory lock，避免多个新进程同时创建系统目录对象时冲突；事务结束后自动释放。锁的语义见 [PostgreSQL 官方文档](https://www.postgresql.org/docs/18/explicit-locking.html)。独立 `TaskService::with_storage(settings, app_state, store).await` 创建后立即可执行，应用应在业务服务准备好之后调用。

TaskPlugin 在 start 检查存储健康，在整个 Plugin 图激活后才领取恢复任务。SQL 健康检查读完 namespace 的全部记录，耗时随行数增长。

| 存储来源 | 启动健康检查 | 超出预算 |
| --- | --- | --- |
| TaskPlugin 自建的 SQL 连接 | 已在 `connect` 内按 `startup_timeout` 完成，start 不再重复 | 按存储不可用拒绝启动 |
| 注入的存储（`TaskPlugin::with_storage`、`TaskService::with_storage`） | 在 `TaskSettings::storage_startup_timeout` 内检查，facade 取 `tasks.storage.startup_timeout`，不套用单次控制操作的 `control_timeout` | 按存储不可用拒绝启动 |

readiness 失败不会提前执行数据库里的业务，回滚会关闭自建连接。健康检查只在启动时执行一次。

运行期的驱动错误（认证失败、DNS、库不存在、只读副本、Redis 的 `NOPERM` 或 `OOM` 等）都按暂时的 `Unavailable` 退避重试，不改变 readiness，由 `kxed_task_storage_error_total` 与 `KxedTaskStorageFailing` 告警暴露。错误原因写入 warn 日志：SQL 存储的 `DbErr` 只记 `kind` 与 `code`（SQLSTATE 或 SQLite 扩展码），不含连接串与 SQL，Redis 与 Valkey 记驱动原文；每进程每 30 秒至多一条，期间其余错误降为 debug 并计入下一条的 `suppressed` 字段。读到损坏或格式不支持的记录时写 error 日志并带 `task_id`，元数据本身无法解析的 Redis 记录无法给出 id。

Task 存储故障不摘 readiness 是有意的取舍：提交按请求返回可重试错误，领取按存储间隔退避。默认 SQLite 或共享数据库故障时摘掉 readiness 会让全部副本同时下线，与 Task 无关的 HTTP 与 WebSocket 也一起不可用。承载业务主数据的 SeaORM 与 Redis plugin 则摘 readiness。

租约期内存储不可达会让 owner 失去租约，下一个 owner 按接管计一次 attempt（每个 attempt 至多 `MAX_TAKEOVERS` = 2 次接管），连续中断可能把任务结算为 `Lost`。`storage_lease_duration` 应大于预期的存储故障切换时间，排查时看 `kxed_task_settlement_ignore_total{reason="generation"}` 与下文的存储时钟指标。

`cargo xtask db-outage` 给出了单次中断的放大量。条件：租期 6s，中断持续 10 至 15s（停机或冻结到 `/readyz` 翻为 503 后才恢复），中断前提交 6 个 0.5 至 10s 的任务。

| 存储 | 场景数 | 每场景任务数 | 每场景执行次数 | Lost |
| --- | --- | --- | --- | --- |
| PostgreSQL、MySQL（N=1） | 各 10 | 7 | 13 | 0 |
| PostgreSQL、MySQL（N=3） | 各 10 | 9 | 15 | 0 |
| Redis、Valkey（N=1） | 10、40 | 9 | 15（Valkey 有 2 场景为 14） | 0 |
| Redis、Valkey（N=3） | 9、40 | 15 | 21 | 0 |
| 只断 Redis，Task 在 SQL 上 | 20 | 3 或 9 | 与任务数相同 | 0 |

中断前提交的 6 个任务每个多执行一次，其余任务只执行一次。原因是中断长于租期：本机按已确认的租期停止执行，已跑完的任务也提交不了终态。存储恢复后租约已过期，任务由任一进程接管并从头执行。中断期间没有进程能领取，所以单次中断只多一次接管，到不了 `Lost`。接管时 attempt 已达到重试上限加 `MAX_TAKEOVERS` 才结算 `Lost`：默认不重试的任务要在开始执行后被接管三次，即三次长于租期的中断都打断了它。

按续租协议，租期内恢复的中断不产生重复执行，上表没有覆盖这种场景。旧 owner 租约过期后不能再提交结果（见[租约与执行权](#租约与执行权)），这是 fencing 的前提，放大量因此只能靠调大 `storage_lease_duration` 降低，代价是进程崩溃后的接管等待同样变长。

默认 assembly 在 custom plugin 的业务 service 停止前完成 Task drain、取消和 join；drain 超时会报告错误，仍执行清理。shutdown 保留未提交终态的任务，完成本机执行清理后才关闭自建连接。

停机先等本机 handler 停下，再写回或释放记录，这段等待以 `control_timeout` 为界。超时记带 `task_id` 的 warn 后照常写回或释放，下一个 owner 的 attempt 可能与仍在运行的 handler 重叠。handler 已返回而终态尚未提交的任务在 `control_timeout` 内先提交终态。

公开句柄只返回数据库确认的状态和结果。接纳确认丢失返回 `TaskSubmitError::Storage(CommitUnknown(id))`，调用方可按 id 查询；有幂等键时也可重提同一个请求。存储调用失败进入各控制 API 的 `Storage` 错误，不把未知状态表示为 `NotFound`、成功或业务失败。

结果确认前，drain 继续等待持久化执行者。停机与 drain 按记录所处状态处理：

| 条件 | 行为 |
| --- | --- |
| 关闭服务打断正在执行的 attempt | 停止本次执行，attempt 写回未开始并回到 `Queued`；未提交终态的记录保留给后续进程恢复，不因停机写成业务取消 |
| handler 或 reducer 已经给出结果、终态提交正在重试 | 先在 `control_timeout` 内再提交一次终态；仍未确认时不写回未开始，记录保留已开始标记后 release，下一个 owner 按接管执行并把 attempt 加一 |
| 本机持有的其他租约（包括重试等待中的任务和等待 child 的 root） | 停机时都 release，其他进程不必等租约到期 |
| shutdown 等 dispatcher 超时而中止它 | 被丢弃的执行持有的租约仍在 shutdown 返回前 release，每次受 `control_timeout` 约束，之后才关闭自建连接 |
| 重试等待任务的下一次 attempt 晚于 drain 窗口 | drain 开始时就 release，保留已写入的重试检查点 |
| drain 开始后 | 本机不再领取 child；drain 前发出、之后才返回的领取也整批 release，不在 drain 中启动 handler、mapper 或 reducer |
| 等待 child 的 Map/MapReduce root，以及因图内存不足等待放回的 root | drain 开始后随即 release，由其他进程或重启后的本机继续协调，不把 drain 等到超时 |

drain 超时后 TaskPlugin 仍为这次 release 预留 `control_timeout` 加一个 `storage_poll_interval`（`TaskService::shutdown_reserve`），并为其后的 plugin 留出四分之一总窗口（至少 1s）。两份各不超过剩余关闭预算的一半，drain 窗口扣除其中较大的一份，始终保有另一半窗口。drain 超时后的清理至少得到 release 预留；留给后续 plugin 的一份至少保住一半，release 预留更大时清理可用满预留，后续 plugin 只剩其余部分。默认 assembly 的 Task 屏障用同样的划分，四分之一总窗口不按剩余预算的一半封顶。

shutdown 中交还租约与 join 远端执行这两段等待合计越过调用方期限不超过一个 `control_timeout`（默认 1s），零预算停机也在这段时间内完成 abort 之后的 join。

重试检查点保存下一次 attempt 和绝对到期时间。停机撞上尚未写入或尚未确认的重试检查点时，交还前按这次重试写回，不退回刚失败的 attempt，下一个 owner 照常等退避并从下一次 attempt 开始。相对总执行时限在首次接纳时冻结，恢复不重新计算。开始与重试检查点遇到超时、`Unavailable` 或 `CommitUnknown` 时，在领取时的本地租期内按 `storage_poll_interval` 与 `control_timeout` 中的较小值重试；整段租期仍失败才释放记录，所属 lane 按同一间隔退避后再领取。进程在提交检查点前失效时，同一次 attempt 可能再次执行；外部副作用仍须幂等。SIGSTOP 恢复后的本地业务 future 每次 poll 前校验租约；续租未确认时，挂起的业务 future 在本地租期到点即被撤销，不等下一次续租重试，但框架不能抢占已进入的同步 poll，也不能撤销已经发出的外部请求。

普通持久任务由取得存储租约的执行进程直接运行，新增执行实例通过同一数据库自动领取工作，不再按 Fabric 负载重复转发。声明 `TaskAffinity` 时保留亲和放置；跨进程请求同时携带完整租约。接收端必须连接同一任务存储，在首次 poll 业务 future 前核对租约、声明、输入与 attempt，执行期间继续观察租约和检查点。接收端不续租，也不提交终态；协调端失联后原租期仍会到期。

`observe_lease` 在同一次数据库快照中返回有效租约的剩余时间、任务声明与检查点。远端从查询发出前开始计算本地截止时间，网络耗时不会增加可执行窗口。

| 条件 | 接收端行为 | 协调端处理 |
| --- | --- | --- |
| 租约失效或 attempt 改变 | 立即停止远端 future | - |
| 执行中查询失败 | 沿用上次确认的截止时间，到期仍未确认才停止 | - |
| 首次核对遇到超时或 `Unavailable` | handler 一次也不运行，应答 `Interrupted` | 持久任务按目标停机交还记录、不计 attempt |
| 查询返回 `CorruptRecord` 等确定性错误（重读也不会得到有效租约） | 按租约已失处理：首次核对时应答 `Aborted`，执行中立即停止 | 按结果未知（`FailureClass::Indeterminate`）交给 `RetryPolicy`，不把同一 attempt 交还给同一个接收端 |

同一 attempt 连续交还的次数写在记录信封末尾，换 attempt 时清零。第 n 次交还延后 2^(n-1) 个存储重试间隔，至多 8 次（默认合计约 25.5s）。之后目标仍不可达按确定未执行（`NotExecuted`）、接收端停机打断按结果未知（`Indeterminate`）交给 `RetryPolicy`。`Interrupted` 应答不区分 handler 是否开始过，交还用尽后一律按结果未知处理。旧版本进程读取时忽略这个尾字段，改写记录时把次数清零。

SIGSTOP 恢复后先检查已观察到的截止时间。执行期间的观察间隔与协调端续租节奏相同，为 `storage_lease_duration` 的 1/3，且不超过剩余租期的 1/3：更密的读取拿不到新的截止时间，只会与本机续租争用同一个连接池。handler 完成时立即返回，不等下一次观察。取消或提前释放的传播因此最长滞后一个观察间隔，不能据此承诺外部副作用没有重叠窗口。

持久执行 frame 使用前缀 `0, 4`，后接含审计操作者、attempt 期限与 25 字节 trace context 的执行请求与租约。`0` 是禁止注册的业务键，未实现持久协议的接收端不能执行该帧；不将缺失租约降级为内存执行。接收端仍接受版本 `3`、`2` 与 `1` 的帧：版本 `3` 没有 trace context，接收端的 `task.run` span 另起一个 trace；版本 `2` 的执行请求另外没有 attempt 期限，接收端按 context deadline 或 `remote_execute_timeout` 计算执行时限；版本 `1` 另外没有操作者，按 `Actor::system()` 执行。只认识旧版本的接收端拒绝版本 `4` 帧，源端按结果未知交给 `RetryPolicy`，滚动升级期间的兼容方向见 [DESIGN.md](../../docs/DESIGN.md) 的「Trigger、Cron occurrence 和 routing」。输入声明上限扣除 `REQUEST_ENVELOPE_OVERHEAD`，覆盖声明名、执行上下文、幂等 key、亲和 key、审计操作者、attempt 期限、trace context 和租约的最大编码长度。

`storage_lease_duration` 默认 30s，范围 1ms 到 24h，至少为 `control_timeout` 的三倍。`storage_poll_interval` 默认 100ms，大于 0 且不超过租期的三分之一。facade typed 配置键为 `tasks.storage.lease_duration` 和 `tasks.storage.poll_interval`。

续租从请求发送前计时，响应耗时不会延长本地可执行窗口。持有租约的执行者在租期过去三分之一时续租；单次续租超过 `control_timeout`、返回 `Unavailable` 或确认丢失时不延长本地窗口，按 `storage_poll_interval` 与 `control_timeout` 中的较小值重试，直到已确认的租期耗尽才停止执行。存储确认租约已失效或返回其他错误时立即停止。

执行期间不按 `storage_poll_interval` 逐任务查询记录：开始执行时查询一次，之后只在收到该 TaskId 的完成提示时重新查询，其余时间的读写只有续租。本进程或经 Fabric 提示的取消因此立即停止执行；提示丢失（含停机超过期限而中止转发）、未注入 `TaskControlAdapter`，以及图 root 结束时在同一事务中关闭的子任务，由下一次续租返回租约失效发现，最迟约为租期的三分之一。这段窗口内 handler 可能继续运行，终态提交仍被 fencing 拒绝。PostgreSQL/MySQL 的 root 续租会等待同一 root 上正在进行的打开图、接纳 child 或 map 检查点事务，重试避免一次慢写入就撤销协调者；领取事务锁的是图行，不挡 root 续租。

持久领取分两个 lane，各自轮询并补充容量。lane 0 领取 Normal 声明，包含图子任务；lane 1 领取 Map/MapReduce 图根。接纳只唤醒其 Task mode 对应的 lane，本机与远端提示相同。空 lane 的候选读取要扫过另一 lane 的积压，因此不响应另一 lane 的接纳。到期时间晚于当前时间的接纳，包括 After、未来的 At 和 Cron 注册，不唤醒领取：此刻领取只会读到空集，并把下一次轮询推后一个完整间隔；到期后的任务由轮询领取。

接纳方按本机时钟决定是否唤醒，领取按存储时钟判断到期，两者必须对立即任务给出同一结论。非 scheduled 的接纳由存储写入 `min(本机 due, 存储时钟)`：SQL 在 INSERT 中用数据库时钟表达式取较小者，Redis/Valkey 在 Lua 中与服务器 `TIME` 比较。存储时钟落后本机时，唤醒的领取仍能立即读到新任务，不必等下一次轮询；存储时钟超前时保留本机值，执行端按本机时钟换算 due 时不会把立即任务当成未来任务再等待。scheduled 接纳的 due 原样写入，不唤醒领取，时钟偏差只影响它被轮询领取的时刻。该规则不改变表结构与记录格式。

时钟偏差对 delay 语义的影响：`run_at`、`.after(delay)`、重试退避与 `snooze_for` 的 due 都是写入方本机墙钟加时长，领取按存储时钟判断到期，执行端再按本机墙钟把 due 换成单调时刻等待。存储时钟超前本机 Δ 时，这些记录最多早 Δ 被领取，领到的进程持着租约（照常续租）等到本机 due 才运行 handler，所以不早于写入方本机时钟下的 delay 与 backoff；存储时钟落后 Δ 时最多晚 Δ 被领取。不同主机的墙钟之间仍有偏差，「不早于」以写入方的本机时钟为准。Cron occurrence 不同：计划时刻取自存储时钟，扫描在存储时钟下到期才接纳，接纳时 due 写成计划时刻与本机此刻的较小者，存储时钟超前本机（含前跳）时它不会持着租约再等一段时钟差。

执行记录完成提交后，所属 lane 立即继续领取以补充本机容量。重试检查点确认后，按退避长短区分：

| 条件 | 行为 |
| --- | --- |
| 退避长于存储重试间隔（`storage_poll_interval` 与 `control_timeout` 中的较小值） | 立即 release 记录，保留检查点写入的下一次 attempt 与到期时间；等待期间不占本机领取名额，到期后由任一进程照常领取 |
| 退避不长于这个间隔 | 留在本机等待 |

只有本机提交了终态的执行才发完成提示。记录交还而任务没有结束时（长退避重试、亲和目标停机交还、停机或失租交还，图 root 同样如此）不发，终态提交未确认由本机胜出时也不发。

领取到的记录进入本机准入时，按准入结果处理：

| 条件 | 行为 | 指标或日志 |
| --- | --- | --- |
| 本机准入时限内没拿到 ready、result 容量（例如入站远端执行占满了容量） | 记录随即 release，不发完成提示；所属 lane 按存储重试间隔退避后再领取，不立即重领，退避期间到达的接纳提示也不提前这次领取 | 计入 `kxed_task_reject_total{scope="admission"}`；写一条 warn（每 30 秒至多一条，其余计入下一条的 `suppressed`） |
| drain 或停机已关闭本机准入，准入中的记录返回 `Closed` 或准入超时 | 属于正常摘流：记录同样 release，lane 不退避 | 不计入拒绝、不写 warn |

批次领取到部分任务后，仍有空闲执行槽时立即继续领取，直到执行容量填满或存储返回空批次。一次领取可能由多轮各自提交的事务或脚本组成，例如 PostgreSQL/MySQL 的续领事务、Redis/Valkey 的逐声明脚本。已领到租约之后，如果后续某一轮失败，领取照常返回已领到的部分，交给本机执行；失败的那一轮计入 `kxed_task_storage_error_total{operation="claim"}`，并写一条 warn 日志。自定义存储可实现 `TaskStore::claim_rounds`，用 `ClaimedTasks::interrupted` 报告这种情况，用 `ClaimedTasks::contended` 报告有任务因其他事务持锁被跳过而没有领到；默认实现转发 `claim`，两者都不报告。

单次领取超过 `control_timeout` 时计为 `Unavailable` 存储错误，已发出的领取仍在后台完成。PostgreSQL 与 MySQL 上的终态提交（含 root 终态连带关闭图子任务）、图子任务写入与 Cron 推进同样如此：超过 `control_timeout` 时调用方只停止等待，事务体在后台继续执行到提交，不因调用方期限回滚。自建连接池上调用方放弃后的续跑以 `connect_timeout` 为限，事务体、提交与到期回滚共用从放弃时刻算起的同一个截止时刻。重试按 fence 读到已提交的结果：终态提交返回 false，图子任务写入返回 `Existing`，Cron 推进返回 false。

存储返回了领取结果时释放其中的租约。提交结果未知时无法得知领到哪些记录，租约按租期到期。这包括 PostgreSQL 与 MySQL 的 COMMIT 回复丢失、SQLite 批次提交结果未知、Redis/Valkey 领取脚本已执行而回复丢失：领取都返回 `Unavailable`，这一批至多 64 条记录显示为本进程持有却无人执行，推迟一个 `storage_lease_duration` 后由任一进程重新领取。不按 owner 批量释放，因为同一 owner 的其他租约仍在本机执行。

所属 lane 等后台领取结束后才发起下一次领取，存储变慢时每个 lane 最多一个领取在途。后台领取最多等待一个 `storage_lease_duration`：连接被静默丢弃而永不返回时，超过租期即放弃并按 `Unavailable` 结束，lane 恢复领取；此后才提交的租约按提交时的数据库时钟写入完整租期，无人执行，按租期回收。drain 开始后 lane 不再等已超过 `control_timeout` 的后台领取，后台领取也不计入 drain 等待的在途工作，因此短于租期的停机窗口不会被它耗尽；停机时仍未返回的后台领取随之放弃，它可能已提交的租约按租期回收。

领取、终态提交、cron 扫描与推进、图协调写入、关联取消读写或清理超时、返回 `Unavailable` 或 `CommitUnknown` 时，按 `storage_poll_interval` 与 `control_timeout` 中的较小值重试，不等待整轮 idle poll。清理成功而不满一批（64 条）时才按 `result_ttl` 与 60 秒中的较小值等待下一轮。同一扫描页中单条 Cron 计划推进的瞬时失败不影响其后的计划，连续两条瞬时失败才结束本轮。

facade 通过现有 Fabric 连接发送存储变更提示。只有接纳标记的批次轮转提示一个额外实例，避免所有成员同时争抢同一批记录；包含完成 TaskId 的批次发给其他活实例，唤醒可能位于任意节点的结果等待者。已到期的任务、图子任务和 Cron occurrence 在接纳确认后产生提示。通知只提示重新查询，不携带结果、租约或执行命令。

领取通知只有 dispatcher 消费，完成通知唤醒对应 TaskId 的结果等待者和父图，同一任务的多个等待者都能观察变更。重复提示合并为一次重新查询，最后一个等待者退出时回收本机订阅。发送队列最多缓冲 64 条提示，每批最多 64 条。同批接纳提示合并为一个接纳标记和一个 lane 位图，位图追加在通知帧末尾；没有位图的旧版本帧唤醒两个 lane。远端提示不再次转发。停机时 dispatcher 与关联取消收尾中提交的终态与取消也发提示：转发等它们结束、发完队列里剩余的提示才停止，整段受 shutdown 期限约束。

提示拥塞、断线、停机超过期限而中止转发、旧实例未接线或独立 assembly 未注入 `TaskControlAdapter::notify_storage` 时，原有 `storage_poll_interval` 轮询继续发现工作和结果。

结果等待者不各自轮询：同一实例在有等待者时运行一个共享轮询，每个 `storage_poll_interval` 用 `TaskStore::settled_among` 按批（每批最多 64 个 TaskId）读一次仍有人等待的任务，只唤醒已结束、记录不存在或不可解码的任务，被唤醒的等待者再各自读取结果；批量读取失败或超过 `control_timeout` 时唤醒这一批，由各等待者照常返回存储错误。存储读取量因此按实例与间隔计，不随等待者数量增长，跨进程完成的发现延迟仍不超过一个轮询间隔加一次读取。SQL 后端用一条语句完成批量读取，其他后端的默认实现逐个 `inspect`。通知不改变至少一次执行、租约 fencing 或存储故障处理，也不增加空闲实例的轮询频率。

Mapper 完成后，父图在首次查询进度前订阅已接纳子任务的完成提示。收齐当前剩余数量的提示时提前查询，否则等到原轮询期限再查询。只有存储确认全部子任务终态后才能进入汇总或 Reduce，提示本身不证明完成。订阅按每个子任务 1KiB 从进程图预算预留容量；预算不足时直接使用轮询，不等待额外内存。进入结果消费阶段前释放订阅和预留容量。

每个进程持有的 Normal 执行记录数不超过 `concurrency`、`ready_items` 和 `result_items` 的最小值。短退避的重试等待计入这个上限，长退避的重试等待已 release，不计入。领取每批最多 64 条，每条输入信封最多 131072 字节；恢复进入现有 ready、result 容量池。已完成结果在数据库确认后释放本机容量。数据库中待执行记录的容量由数据源配额约束，`ready_items` 不限制数据库里的待执行总数。共享工作的执行进程应配置足够的输入与结果容量。

SQL 领取在一个事务内完成选取、图配额核对和租约写入。候选来自一个有界窗口，读取量取决于窗口大小，不随积压量增长：

- 窗口由 8 个分支归并：Scheduled（状态码 0）按三个优先级各一个分支，`due_unix_ms <= now` 在每个分支内都是 `(namespace, state, priority, due_unix_ms, id)` 索引上的连续区间，未到期的高优先级积压不进入扫描；Queued（状态码 1）与四个执行中状态（2 到 5）各一个分支，分支内按 `(priority, due_unix_ms, id)` 有序读取。各分支再按 `priority, due_unix_ms, id` 归并，`priority` 列的码越小越先领取（High -1、Normal 0、Low 1）。
- 首页窗口大小是领取上限的 4 倍。
- 窗口内的候选被图配额或其他领取者挡住时，按 `(priority, due_unix_ms, id)` keyset 读取下一页：Scheduled 分支跳过码小于游标的优先级，等于游标的按 `(due_unix_ms, id)` 续读；混合分支用完整三元组续读。领满或某页不足窗口大小时停止。
- SQLite 与 PostgreSQL 用一条语句对整页候选取行，后续页窗口逐页翻倍，最多 64 或首页大小中的较大者。每页窗口读取的成本基本固定；并发领取者从队头开始扫描时，被其他进行中的领取事务锁住的行会挡住小窗口，固定大小时穿过它们的页数随行数线性增长。MySQL 每页最多分 4 批加锁，窗口保持首页大小。
- 图 child 的到期时间都是 0，TaskId 与 ordinal 无关，同一张图的候选在窗口中随机分布。预过滤确认某张图在途已满时，整张图的 child 都不可领；否则最早未完成 ordinal 加 `reorder_window` 之后的 child 不可领。同一次领取的后续页用 `(id, incarnation) NOT IN` 子查询在数据库内排除这些范围；子查询只按 child 表主键前缀 `(namespace, root_id, root_incarnation, ordinal)` 读取，不与外层关联。不排除时，每页只剩少量可领 child，图满时领取要翻完整张图的未完成 child，排在其后的 Normal 任务也要等翻页结束。单次领取最多排除 64 张图，其余图仍在进程内逐页过滤。

空轮询只在事务外做一次大小为 1 的无锁窗口读取，没有候选时不开启事务。窗口读出后，先按下文的图配额预过滤，再由各后端取回剩余候选：

- SQLite 的领取并入 group commit 的 IMMEDIATE 写事务，读取候选与写入租约之间没有其他写者。窗口是一条复合查询，顶层 `ORDER BY` 带字面 LIMIT，SQLite 归并各状态分段并在读满后停止。随后按主键取回候选整行。
- PostgreSQL 的每个状态分段各带 `ORDER BY ... LIMIT`，以走索引有序扫描。随后在候选键集合内执行 `ORDER BY priority, due_unix_ms, id LIMIT n FOR UPDATE SKIP LOCKED`。锁在满足 LIMIT 后停止，被其他事务持有的行直接跳过。
- MySQL 的窗口分段与 PostgreSQL 相同。MySQL 的排序加锁会锁住 filesort 读到的全部行，因此按候选主键分批 `FOR UPDATE SKIP LOCKED`，最多 4 批。
- TiDB 接受 `SKIP LOCKED` 语法，但会等待被持有的行而不是跳过。TiDB 的批次与 MySQL 相同，每批先整批 `FOR UPDATE NOWAIT`。遇到错误 3572（锁已被持有）时，TiDB 只回滚这一条语句，事务和已取得的锁都保留，随后逐个主键重试 `NOWAIT`，跳过仍返回 3572 的行。图行锁用同样的方式跳过被持有的图。

一条 UPDATE 写入整批租约，租期使用数据库时钟。每行比较 TaskId、incarnation、generation 与 format_version，不重复可领取条件，因为候选行从读取起就由行锁或 SQLite 写锁持有到提交。UPDATE 全部命中时直接由已读记录构造结果；否则按 TaskId 读回，只返回租约与本次写入一致的记录。同 owner 的并发领取也不会重复返回租约。

SQL 图候选按 child 的 `(namespace, task_id, task_incarnation)` 唯一键解析归属，每轮只统计候选所属的图，避免保留期内的已结束图放大领取成本。这项统计只在加锁前过滤候选，真正的配额核对在图行锁下进行。图行锁是 `kxed_task_graphs` 中这张图的记录行，不是 root 在 `kxed_task_records` 的任务行：root 的检查点、续租与结算写的是任务行，不与领取争用同一把锁，也不排在领取事务之后。

- 同批图子任务按父图分组，PostgreSQL/MySQL 用 `FOR UPDATE SKIP LOCKED` 按图主键一次锁住这些图行，并在同一条语句里读回图记录；随后无锁读取 root 任务行，只放行 root 仍在推进中的图。图行被其他事务持有时，本事务跳过整张图：同页其余候选继续取行领取，后续页用上述 `NOT IN` 子查询排除整张图，排在其后的任务不会因为反复挑到这张图的 child 而延迟或漏领。仍在推进的图被跳过且未领满时，本次调用以 2ms 起的指数退避最多重领 3 次；仍被锁住时返回的 `ClaimedTasks::contended` 为 `true`，dispatcher 在 `storage_retry_backoff` 后再领这条 lane，不等下一次轮询：触发这次领取的提示已被消费，root 随后的封口与检查点不会再发提示。重领出错时仍返回已提交的租约。root 仍在推进但图记录缺失的图按损坏隔离，与图行被持有区分。
- 图行锁持有到领取事务提交。MySQL 每页只推进几十个候选键，本页已有 child 经图行锁放行、还没领满且还有后续页时，先提交这批租约交还图行锁，再在新事务里从下一页接着领取剩余额度，沿用本次领取已确认挡住的图，不从首页重读；PostgreSQL 与 SQLite 整窗加锁、窗口逐页放大，在一个事务内翻页。有行锁的数据库（PostgreSQL、MySQL、TiDB）的单个领取事务翻页累计超过 250ms 且还有后续页时，同样提交已领到的租约、交还图行锁与 child 行锁，再在新事务里从下一页接着翻：慢库下一个事务不会持锁翻完全部页，同图的其他领取者与等 child 行锁的结算被挡的时间不超过这个预算加一页。续领事务至少推进一页，候选页读完即结束。一次调用已领到租约且累计超过 250ms 时不再续领或重领，直接返回已提交的租约，避免负载下逐事务累加的耗时超过调用方的 `control_timeout`；dispatcher 拿到非空结果会立即再次领取。Redis/Valkey 的多轮领取受同一预算约束，见 [REDIS.md](REDIS.md)。SQLite 的领取在 group commit 写事务内完成，不按预算拆分。
- SQLite 在领取事务持有的写锁下读取图记录与 root。
- 取得图行锁后，在新语句中读取 root 状态与领取统计。读已提交隔离下，这些语句能看到上一个图行锁持有者已提交的租约，读 root 任务行不等待正在写它的检查点或续租。root 在领取提交前结束时，结束事务关闭 child 的 UPDATE 等这次领取提交后关闭已领到的 child，执行者由下一次续租发现租约失效。MySQL 默认的 REPEATABLE READ 会沿用首次读取的快照，领取事务因此使用 READ COMMITTED。
- 每张图按到期时间、TaskId 顺序逐个扣减 `max_in_flight`，并检查相对最早未完成 ordinal 的 `reorder_window`。

领取统计只包含最早未完成 ordinal 与在途数，读取量与图的 child 总数无关。租约只发给 `最早未完成 ordinal + reorder_window` 之前的 child，而最早未完成 ordinal 只增不减，所以持有租约的 child 都落在它之后的一个 `reorder_window` 内。领取按 ordinal 范围分段读取：从已知的结束前缀开始，每段 128 个（`reorder_window` 更大时按窗口），找到第一个未完成 child 后再读到它之后一个窗口为止。

每个 `SqlTaskStore` 在进程内记住每张图已确认全部结束的前缀长度。child 终态不可逆，这个值总是真实前缀的下界，各进程分别记录，不需要同步，也不写入数据库；进程重启或记录超过 4096 张图被清空时，下一次领取从 ordinal 0 读起。已结束的 child 因此只在越过它的那次领取中读一次。

图行锁下的核对只检查读到的范围：范围内缺失、越界或格式不符的 child，以及读到链接末尾时末尾与 `emitted` 不一致，都判定这张图损坏，按下文的损坏隔离跳过整张图。整图完整性由进度、reduce 与结算的整图统计核对。每段的读法与下面的整图统计相同：PostgreSQL 读回 child 链接与任务状态两条单表结果，MySQL 与 SQLite 用一条带 ordinal 范围的聚合语句，每张图每段只返回一行，用条数与首尾 ordinal 核对范围内没有缺失。逐行读回的解码与执行 child 的 handler 争用同一进程的 CPU，单核实例上会直接降低 MapReduce 吞吐。

图归属、图配额和图子任务分页都由只带常量键的单表语句读取，不使用从 child 到任务记录的关联子查询。所有索引都以 namespace 开头。新 namespace 或近空表的 ANALYZE 会让 PostgreSQL 把 namespace 条件估计为 1 行，这时关联子查询或连接可能为每个 child 选择只带 namespace 条件的唯一索引，逐行扫描整个 namespace。单表语句在同样的统计下至多扫描一次 namespace，不随候选或 child 数放大。

进度、reduce 与结算使用的整图 child 统计包括每张图的 child 数、最大 ordinal、损坏计数、在途数与最早未完成 ordinal，按数据库分两种读法：

- PostgreSQL 用两条单表语句读取 child 链接与任务状态，在进程内配对。
- MySQL 与 SQLite 用一条语句完成：child 表按 `(namespace, id)` 主键左连接任务记录，再按 root 分组聚合。这两种数据库对全主键等值连接总是走主键，不受 namespace 统计影响；每次统计只返回每张图一行，不需要把整图 child 读回进程。

PostgreSQL/MySQL 的领取路径只用 SKIP LOCKED 加锁，UPDATE 只作用于本事务已锁的行，因此不会等待其他事务，也不会形成锁等待环：领取按 child 行 -> 图行加锁，两步都不等待。打开图、接纳 child、封口、map 检查点与进入 reduce 仍通过阻塞的 root 任务行锁遵循 root -> 图行 -> child 锁序，锁等待后重新核对租约与 fence；它们写图行时才与领取者互斥。这些图事务与结束、取消事务在 MySQL 与 TiDB 上同样使用 READ COMMITTED：锁等待后的租约核对、图记录与 child 列表必须读到等待期间其他事务的提交，TiDB 的 REPEATABLE READ 普通读停在事务开始时的快照，会放过已被接管或已结束的 root，结束事务也会漏关刚提交的 child。`graph_progress` 与 `graph_children` 只读，在 REPEATABLE READ 只读事务里用同一快照核对租约与 fence 后读取，不取 root 锁，不与 emit、检查点和续租互相排队。SQLite 在 WAL 读事务里用同一快照读取，不进进程内写闸、不写行也不同步落盘，高频进度轮询不会与写入争用写锁。两者都先在控制面闸门取许可再开事务，许可持有到事务结束，慢读占不满连接池，见[连接与 schema](#连接与-schema) 的控制面闸门。

ready、running、result 指标描述本机容量。started、terminal 和耗时指标描述本次领取后的本机执行。`kxed_task_cancel_total` 记录取消请求得到的 `Cancelled` 或 `TooLate` 答复，重复调用也计数；停机清理和租约撤销不计入取消请求。`kxed_task_result_read_total` 记录结果读取的成功和错误分类。数据库积压量和已确认完成量应从持久记录统计，不能直接用这些本机指标代替；按声明统计的未完成积压由 `TaskService::backlog()` 读出，整次普查受 `tasks.storage.startup_timeout` 约束，不受 `tasks.control_timeout` 约束。

`kxed_task_graph_phase_seconds_total{phase}` 和 `kxed_task_graph_phase_observations_total{phase}` 记录持久图各阶段已结束执行的累计墙钟时间与次数。固定阶段为 `prepare`、`map`、`children`、`reduce` 和 `settle`，依次覆盖恢复和容量检查、Mapper 与接纳及检查点、等待子任务终态、Map 汇总或 Reducer、根结果持久提交。阶段包含自身的容量等待与存储往返，失败或取消也计入已开始阶段；不同图可以重叠，累计时间不能当作进程 CPU 时间或整批耗时。

后台存储失败按固定 operation 标签进入 `kxed_task_storage_error_total`，包含 claim、renew、checkpoint、finish、inspect、release、prune、cron、graph、cancel、health 和 record。瞬时错误不会被当成业务终态。已领取的记录遇到非暂时错误时只停止这条记录：本机无法解释它（格式损坏、声明或上限与本版本不符），或存储对它的续租、检查点、图操作、结果提交返回损坏、冲突或非法记录。执行器不释放它的租约，租约到期后由任一进程重试，因此每个租期最多重试一次；`record` 计数加一，错误日志带 `task_id`，本机继续领取其他任务、推进 Cron 与清理。

已领到租约之后才发现无法解释的记录（信封解不开，或声明、mode、上限与本版本不符）在租约下记一次 `TaskStore::hold_unexplained`。计数写在记录上（SQL 的 `unexplained` 列，Redis/Valkey 记录元数据的同名字段），租约失效时不计。

执行信封的第一个字节是格式号（`kxed_task::storage::ENVELOPE_FORMAT`），解码按它分派：本格式（格式 7）、前一个格式（格式 6，没有业务进度）与再前一个格式（格式 5，重试策略不带 `RetryPolicy::steps` 的退避表）都读得懂；格式 5 按格式 6 的结构读出，没有业务进度的记录在下一次检查点或结算写回格式 6，所以升级前提交、升级后才到期的延迟 Task 照常执行。其他格式号的记录由更新的 binary 或更早的 binary 写入，留给读得懂它的版本，不进入上面的计数；格式号本身被写坏成读不懂的值时同样按这条处理，不会结算。

| 条件 | 行为 | 指标或日志 |
| --- | --- | --- |
| 信封格式号读不懂（更新的版本，或格式 5 之前的版本写入） | 不执行、不计 attempt、不调 `hold_unexplained`、不结算，保留租约到期后交给其他进程；每个租期最多领取一次。混跑期间读不懂对方格式的一侧停在这里，需要整批替换；`N=1` 时没有进程会接手，用 `task list --foreign-format` 列出、`task cancel --foreign-format --force` 批量结束（`TaskStore::foreign_format_records`） | `outcome="foreign_format"`，写带 `record_format` 与 `binary_format` 的 error 日志，告警 `KxedTaskForeignFormatReleased` |
| 格式号读得懂，第 1 到 4 次 | 保留租约到期，留给声明可能更新的版本 | `kxed_task_unexplained_records_total{outcome="held"}` |
| 格式号读得懂，第 5 次（`MAX_UNEXPLAINED_CLAIMS`） | 以 `Failed` 终态、`TaskFailure::Unreadable` 结果和 `result_ttl` 保留期提交，此后按普通终态回收 | `outcome="settled"`，写 error 日志 |
| 领取阶段就解析失败的行（下文的 SQL 候选隔离与 Redis 隔离集合） | 没有可信的类型与租约，不计数也不写终态，维持按租期隔离 | - |

Cron 计划与领取结果的异常按能否定位到单条记录处理：

| 条件 | 行为 | 指标或日志 |
| --- | --- | --- |
| Cron 计划无法解释或推进 | 只跳过这一条，一个租期内不再尝试；游标不推进，本机扫描时按 `(id, incarnation)` 排除，不占用 `cron_scan_limit`。每个进程最多同时排除 `MAX_CRON_SCAN_EXCLUDED`（1024）条，超出的计划每轮重试 | 日志带 `schedule_id`；超出排除上限的计划每轮记日志 |
| 扫描页里内容无法解码、但 `id` 与 `incarnation` 可读的到期行 | store 放进 `CronDue::corrupt` 按行上报，不让整次扫描失败；本机把它们并入同一张排除表一个租期，同一页的其余计划照常推进，损坏行修复后下一次重扫即恢复触发。损坏行占用它所在扫描页的 `limit` 名额 | `kxed_task_cron_corrupt_total` 加一，写带 `schedule_id` 与 `incarnation` 的 error 日志 |
| Cron 扫描本身返回非暂时错误（包括读不出 `id` 或 `incarnation` 的行），无法定位到单条计划 | 本机 Cron 暂停一个存储租期后重扫，期间不推进任何计划；普通领取、图领取与清理照常运行 | `cron` 计数加一，写 error 日志 |
| 领取返回的记录多于请求的 `limit` | 多出的记录立即释放租约，执行槽计数不超过容量 | `claim` 计数加一，写 error 日志 |
| SQL 领取读到内容无法解码、但 `id` 与 `incarnation` 可读的候选行，或图行锁下核对失败的图 | 只隔离这一行或这张图，同一次领取越过它继续领取其余记录。`SqlTaskStore` 在进程内把它们从领取条件中排除一个领取租期（`TaskClaim::lease_for`），最多排除 1024 条任务行和 64 张图，超出的每次领取重新发现并跳过；不改动记录，修复后到期即恢复领取 | 写带 `task_id` 或 `root_id` 的 error 日志 |
| 领取窗口读不出 `id` 或 `incarnation` 的行，或清理返回格式损坏（无法定位到单条记录） | 执行器退出 | 通过 Plugin supervisor 报告失败 |

第三方 store 用 `CronDue::new(now, schedules).with_corrupt(keys)` 构造结果；不按行上报的 store 让扫描返回 `CorruptRecord`，退回整次暂停。健康检查仍对未知 `format_version` 返回 `CorruptRecord`。Redis 存储能定位到单条损坏的领取候选或到期条目，把它移入隔离集合后照常返回，见 [REDIS.md](REDIS.md)。指标不包含 TaskId、输入、结果或连接串。

持久执行面的每次存储调用还按同一组 operation 标签（不含 `record`）进入 `kxed_task_storage_operation_total`（成功返回的次数）与 `kxed_task_storage_operation_seconds_total`（全部调用的累计墙钟时间，包括失败和被调用方超时丢弃的调用）。两者之比是平均单次耗时，数据库变慢时它先于错误计数上升。`get`、`inspect` 与 `observe_lease` 归入 `inspect`，Cron 与图的全部调用分别归入 `cron` 与 `graph`，`hold_unexplained` 归入 `checkpoint`，存储时钟采样归入 `health`；接纳写入与启动健康检查不计入，接纳失败见 `kxed_task_reject_total`。

持久 runtime 每 `storage_lease_duration / 3` 用 `TaskStore::clock` 采样一次存储时钟。`kxed_task_storage_clock_offset_seconds` 是最近一次采样的存储时钟减本机墙钟（秒，可为负）。相邻两次采样之间存储时钟的走动与本机单调时钟相差超过 1 秒加两次往返时，`kxed_task_storage_clock_jump_total{direction="forward|backward"}` 加一并写 warn。采样失败只计 `kxed_task_storage_error_total{operation="health"}`，不影响领取。

linked token 的接纳与后续监听由持久 runtime 持有，丢弃提交 future 或 TaskHandle 不会移除已登记的关联。首次接纳的 token 是 canonical linkage，重复幂等提交不会替换或合并 token。token 触发后，runtime 向共享存储提交取消；瞬时失败和确认丢失会重试，已经确认的终态不会被覆盖。

| 条件 | 监听行为 | 指标或日志 |
| --- | --- | --- |
| 停机前 token 已触发 | 在 `control_timeout` 内继续提交取消 | - |
| 停机时 token 未触发 | 监听随停机结束 | - |
| dispatcher 因非暂时错误停止 | 与停机相同；尚未取出的关联接纳返回 `Closed` | - |
| 监听的查询或取消遇到非暂时错误（格式损坏、记录类型与提交时不符等） | 只结束这一条监听并释放关联容量，本机继续接纳和领取其他任务 | `record` 计数加一，错误日志带 `task_id` |
| 记录确认存在 | 不按 `storage_poll_interval` 查询，只在收到该 TaskId 的完成提示或 token 触发时查询或提交取消；提示丢失时每个存储租期兜底查询一次，终态由此发现后监听结束 | - |
| 接纳返回 `CommitUnknown` | 继续按 `storage_poll_interval` 以 id 查询，记录出现即恢复关联；一个存储租期内记录始终不可见时按未提交处理，监听结束并释放结果槽位，此后才可见的记录不再随该 token 取消 | - |

内置后端保证调用方期限到期后，尚未发出的接纳不会再落地。PostgreSQL/MySQL 在期限内仍拿不到池连接时，语句不会发出。Redis/Valkey 断线时命令排在 fred 的重连队列里，调用方一旦放弃，这些命令就被丢弃，重连后不会再写出（`third_party/fred` 补丁，随 kxed 一起生效，见[依赖补丁](#依赖补丁)）。

剩下的情况是命令已经写进 socket，却在一个存储租期之后才到达服务器。只有网络分区期间、内核在重传旧连接的数据时才会出现，框架无法从服务器侧识别这种迟到。

每个提交进程最多持有 `result_items` 个关联，包含正在接纳的请求与未结束的监听。待接纳请求的编码信封还受 `ready_bytes` 限制。容量等待受 `admission_timeout` 限制，并响应预取消。请求确认完成、已取消、去重到其他 TaskId 或确定未接纳时释放关联容量；提交结果未知且尚未观察到记录时继续保留关联，防止迟到提交丢失取消。

token 是提交进程内的信号，进程退出后无法继续观察它，也不序列化 token。已提交到数据库的取消跨进程、跨重启保留。关闭提交进程不会取消仍存活的持久任务；需要在关闭前确认取消时，应等待 `TaskHandle::cancel().await` 返回。关联监听与接纳操作由同一个 Task runtime 监督，shutdown 会回收全部监听，不留下后台任务。

## 持久 Cron

`schedule_cron` 持久保存具体 Task 实例、UTC 表达式和执行选项，返回 `CronHandle<T>`。`lookup_cron::<T>(id).await` 在内存模式和持久模式下都是异步入口；持久模式直接读取数据库，重启后无需先在本机重新注册同一计划。句柄的 `cancel` 和 `occurrences` 可由任意连接相同存储的进程调用。

`CronScheduleId` 按声明、版本、表达式字面展开、输入和选项派生，字面展开与 day-of-week 换算的关系见 SPEC 7.5。模板中 crontab 换算后触发集合与字面展开不同的 5 field 表达式保存原文（format 3），每次读取时按 crontab 解释，其余保存 7 field 字面展开；其中与这类 5 field 表达式共享 id 的 7 field 模板带 format 4 标记，其余为 format 2。数字 day-of-week 的 7 field 计划只经 `CronSchedule::parse_normalized` 或旧版本节点的 admission 进入，`CronSchedule::parse` 拒绝这种写法；模板读取一律按引擎编号解释 6、7 field 的数字星期。带 `CRON_TZ=` 时区前缀的计划保存原文（format 5），id 由时区规范名加字面展开派生，不支持时区的版本读到时按损坏拒绝。换算之前的版本只写 format 2，读取时 format 2 与 format 4 都按引擎语义触发、互相接受，注册路径据格式区分待认领的旧记录。

同内容重复注册返回已有代次，不重置游标；已有记录的模板字节不同，但触发集合、载荷与选项相同时同样返回已有代次，因此按字面判定换算的版本对 `*/2`、`1-7` 这类等价星期写法写下的 format 3 原文或 format 4 标记可继续使用。取消后重建使用相同 id 和新的随机 incarnation，已取消记录的模板由重建内容替换；旧句柄、旧扫描结果和迟到取消不能修改新代次。每个 occurrence 的 TaskId 从计划 id、incarnation 和 UTC scheduled instant 稳定派生。

数据库时钟决定首次触发和到期扫描。具备 `scheduling_enabled` 的进程在 Plugin 图激活后自动扫描已注册声明的计划。每轮最多扫描 `cron_scan_limit` 条计划，每条最多推进 `cron_catch_up_limit` 步；尚未处理的积压保留在游标中，按模板的 misfire 策略补跑（`CatchUp`）、合并成最后一次（`Latest`）或跳过（`Skip`），见 SPEC 7.5。进程全部停止后再启动，也从最后一次已提交的游标继续；唯一例外是 5 field 调用认领 format 2 旧记录时改用 crontab 语义重新起算，见 SPEC 7.5。每个 occurrence 的相对执行时限在本次持久接纳时冻结，不从错过的 scheduled instant 扣除超时。

`advance_cron` 原子检查计划代次与预期游标，推进游标、写 occurrence 关联并接纳 Task。SQL 使用事务并在失败时回滚；Redis/Valkey 使用 Lua，在第一次写入前检查代次、游标和冲突。多个调度进程竞争同一游标只有一个成功。调度事务不依赖 HRW、节点选主或长期计划租约；生成的 Task 按普通持久任务的租约协议执行。唯一 occurrence 不等于 handler 副作用只执行一次。`CronAdvance.admit` 为 `false` 时是一次跳过：条件与推进相同，只把游标从 `scheduled_unix_ms` 移到 `next_due_unix_ms`，不写 occurrence、不接纳 `task`，也不检查 `task.id` 是否已被占用；`task` 只用于比对声明。

`latest_cron_occurrence(id, incarnation)` 返回这一代次计划时刻最晚的 occurrence，不按任务保留期过滤，`CronOverlap` 据此经 `settled_among` 判断上一次是否结束。SQL 是一条 `ORDER BY scheduled_at DESC LIMIT 1` 查询；Redis/Valkey 对 `:occurrences:<id>:<incarnation>` 做一次 `ZREVRANGEBYLEX ... LIMIT 0 1`。自定义存储不实现时，默认实现按 `cron_occurrences` 逐页翻到最后一页，代价与保留期内的 occurrence 数成正比。

注册或事务提交确认丢失返回 `CronCommitUnknown(CronScheduleId)`。认领旧记录时，读时钟和编码等可失败的准备都在替换旧代次之前完成。替换经 `replace_cron` 以读到的代次和游标为条件，在一次提交里把旧代次换成新模板与新 incarnation，中间没有已取消状态：读到旧游标之后若有其他进程按旧代次推进了游标，替换不生效，认领重读记录后再按新游标认领，因此新代次的起点不依赖旧 occurrence 是否仍在保留期内，同一 scheduled instant 不会在新代次再触发一次。多个进程并发认领时只有一方替换生效，其余方重读到的是胜方已完整写入的新代次：写法相同则返回该代次，胜方沿用的旧游标和积压保持不变；另一进程以不同写法先完成替换时返回确定的 `IdempotencyConflict`。替换确认丢失返回 `CronCommitUnknown`，重试相同注册返回已提交的代次。调用方按计划 id 查询或重试相同注册；后台按数据库游标继续，不能因为没收到确认就重新创建已接纳的 Task。`CronScheduleError`、`CronLookupError`、`CronControlError` 和 `CronReadError` 的 `Storage` 分支保留存储错误。

### 计划记录状态机

同一 `CronScheduleId` 在存储中只有一条记录，状态由 incarnation、模板字节、`state` 与游标 `next_due` 决定：Active（`state = 0`，有游标）、Exhausted（`state = 2`，表达式耗尽）、Cancelled（`state = 1`）。待认领指记录保存的是 format 2 字节，而同 id 的当前调用会写 format 3 或 format 4。所有写操作都以读到的 incarnation 为条件，条件不符时不写入并返回 `false` 或 `None`。

| 起始状态 | 操作 | 条件 | 结果 |
| --- | --- | --- | --- |
| 不存在 | `register_cron` | 无 | Active，新 incarnation，游标为 `first_due` |
| Active 或 Exhausted | `register_cron`、`schedule_cron` | 模板相同，或触发集合、载荷与选项相同 | 不变，返回现有代次 |
| Active 或 Exhausted | `register_cron`、`schedule_cron` | 语义不同 | `IdempotencyConflict`，不变 |
| Active(inc, c) | `advance_cron(inc, c)` | `c` 不晚于数据库时钟 | 同一次提交写 occurrence 与 Task，游标推进到下一触发点，耗尽时变为 Exhausted |
| Active(inc, c) | `advance_cron(inc, c)` | 条件同上，但 Task id 已有记录 | `IdempotencyConflict`，不变；调度进程把该计划排除一个租期，不中断其他计划 |
| Active(inc, c) | `advance_cron(inc, c)`，`admit = false` | `c` 不晚于数据库时钟 | 游标移到给定的下一游标，不写 occurrence 与 Task，下一游标为空时变为 Exhausted |
| Active 或 Exhausted(inc) | `cancel_cron(inc)` | 无 | Cancelled(inc)，返回 `true` |
| 待认领 Active 或 Exhausted(inc, c) | `replace_cron(inc, c)` | incarnation 与游标都未变 | 新 incarnation 与新模板，不经过 Cancelled；7 field 沿用 `c`，5 field 从认领时刻之后起算 |
| 命名 Active 或 Exhausted(inc, c) | `declare_cron` 经 `replace_cron(inc, c)` | 模板不同，incarnation 与游标都未变 | 新 incarnation 与新模板，不经过 Cancelled，游标从替换时刻之后的首个触发点起算 |
| Cancelled(inc) | `register_cron` | 无 | Active，新 incarnation，模板换成重建内容，游标为 `first_due` |

`schedule_cron` 先读记录再决定写法。读到待认领记录时以读到的 `(inc, c)` 调用 `replace_cron`；返回 `None` 时重读，重读只可能看到三种后继：旧代次被推进，按新游标再认领；并发认领方的新代次，写法相同返回该代次，不同则冲突；已取消，按重建从现在起算。由此得到两条不变量：同一 scheduled instant 在所有代次中至多推进一次，因为新代次的起点不早于旧代次最后一次提交的游标；7 field 认领在没有取消介入时保留旧游标，停机积压不丢失。

模板的尾字段依次是名字、App 标记、`App::cron` 代次（u64）、misfire 与 overlap（各一个字节，0 是缺省策略），只写到最后一个非缺省字段为止：缺省策略的未命名模板字节不变，解码时按缺几个尾字段补零，代次非零而没有 App 标记、或策略字节不认识时按损坏拒绝。`declare_cron` 的命名计划写名字，`declare_app_cron`（`App::cron` 的入口）再写 App 标记和代次（缺省是构建时刻，`tasks.cron.generation` 非零时取它，见 SPEC 第 7.5 节）。命名计划的 id 由声明、版本与名字派生，与其余尾字段无关，扫描者按模板里的名字重算 id 校验记录；未命名计划在策略非缺省时把策略再混入内容 id。

两份模板只差 App 标记、代次或策略时替换沿用读到的游标 `c`，其余替换从替换时刻之后的首个触发点起算。读到的记录带 App 标记且代次高于这次声明时原样返回，不写入：滚动发布中重启的旧版本进程不改写新版本的计划。它同样先读后写：模板相同返回现有代次；模板不同时以读到的 `(inc, c)` 调用 `replace_cron`，返回 `None` 时重读；记录不存在或已取消时 `register_cron`，并发注册方先写入导致 `IdempotencyConflict` 时重读后改走替换。连续 8 轮落空返回 `AdmissionTimeout`。

带年份字段、已经耗尽的命名计划过了保留期之后读作不存在，而 `register_cron` 对这条尚未回收的未取消记录仍按模板不同报 `IdempotencyConflict`；这时改内容的声明连续落空，返回 `AdmissionTimeout`，直到终态回收删掉这一行。没有年份字段的计划不会耗尽，不受影响。

`list_cron(CronList { task_type, after, limit })` 按 id 升序返回一类声明下 Active 的记录，`limit` 取 1..=256（`MAX_CRON_SCHEDULE_PAGE`），`after` 之后开始。SQL 按 `(namespace, kind, name, version, state = 0, id > after)` 查询，`ORDER BY id LIMIT limit`，由覆盖谓词与排序的 `kxed_cron_declared (namespace, kind, name, version, state, id)` 索引服务，每页只读本声明的 Active 行；已有表启动时按后加索引补建（PostgreSQL 用 `CREATE INDEX CONCURRENTLY`）；表级幂等约束的旧版宽索引布局不补建后加索引，这类表上的 `list_cron` 与启动对账扫描本声明的记录，手工建索引的语句见 [UPGRADING 的 cron-list-index](../../docs/UPGRADING.md#cron-list-index)。

这条查询的执行计划：

- TiDB 的聚簇主键 `(id, namespace)` 能保持 `ORDER BY id` 的顺序，优化器会把 `after` 之后的一页估成主键范围扫描加逐行过滤，读到的行随其他声明与 namespace 的计划数增长。所以 TiDB 上这条查询带注释形式的提示 `/*+ USE_INDEX(kxed_cron_schedules, kxed_cron_declared) */`，旧版布局上索引不存在时提示只产生警告。
- `task-sql` 轮次的 `cron_named::plan` 用例在新建的库里让四个 namespace 共用一张表、本 namespace 另有其他声明的计划，对同形查询执行 `EXPLAIN`：MySQL 与 TiDB 上 600 个计划的首页与 `after` 之后的页、PostgreSQL 上一万个计划的这两页都选用 `kxed_cron_declared`。
- PostgreSQL 在几千行的表上按代价改走 `kxed_cron_expiry` 加排序。PostgreSQL 没有索引提示，计划只按代价选：每次推进游标都改写 `next_due`，它在 `kxed_cron_due` 里，这类更新不是 HOT，每个索引都多一条旧条目，只靠 vacuum 回收，回收后的空页也不还给文件。`kxed_cron_declared` 膨胀严重时（共用测试库上曾到每页不足两行）观察到过改选主键 `(id, namespace)` 的范围扫描，按 id 顺序读到 `LIMIT` 为止，读到的行随其他计划数增长。2026-10-24 在同一个库上（45675 行，`kxed_cron_declared` 64801 页，主键 42886 页）对全部 908 个声明的首页与从中位 id 开始的一页执行 `EXPLAIN`，都选用 `kxed_cron_declared`，没有复现这种退化，所以查询形状不变，退化时按下面的运维步骤修复：
  - 核对：对列举慢的声明执行与 `list_cron` 同形的 `EXPLAIN (ANALYZE, BUFFERS) SELECT * FROM kxed_cron_schedules WHERE namespace = '<namespace>' AND kind = <kind> AND name = '<name>' AND version = 1 AND state = 0 ORDER BY id LIMIT 256`，计划里出现 `kxed_cron_schedules_pkey` 而不是 `kxed_cron_declared`，且 `pg_relation_size('kxed_cron_declared')` 远大于行数所需，就是这种情形。
  - 修复：`REINDEX INDEX CONCURRENTLY kxed_cron_declared;` 重建索引，期间不阻塞读写，完成后用同一条 `EXPLAIN` 确认改回 `kxed_cron_declared`；主键同样膨胀时一并 `REINDEX TABLE CONCURRENTLY kxed_cron_schedules;`。
  - 预防：计划多且触发频繁的库调低这张表的 autovacuum 阈值，例如 `ALTER TABLE kxed_cron_schedules SET (autovacuum_vacuum_scale_factor = 0.01, autovacuum_vacuum_threshold = 1000);`，让旧条目在页分裂之前被回收。
- PostgreSQL 上一万个运行期命名计划旁的启动对账与逐页列举各在 `tasks.storage.startup_timeout`（缺省 10s）内完成，本机实测整条用例 13 到 20 秒，含建计划。

`cron_catalog(CronCatalog { tasks, after, limit })` 是运维列表的一页：Active 记录按 id 升序，不论本 binary 是否还有它的声明。`tasks` 为 `None` 时列全部；给出名字表（1 到 `MAX_STORE_DECLARATIONS` 个合法名字）时只列存储名字在其中的记录，不比对键与版本，主名、别名与遗留名都按名字匹配。这个方法没有默认实现：按声明逐个读看不到遗留记录，自定义存储要能跨声明枚举。SQL 后端用一条查询取全局前 `limit` 条，条件是 `(namespace, state = 0, id > after)` 加可选的 `name IN (tasks)`，不走 `kxed_cron_declared` 的声明前缀，计划很多时的执行计划没有核对，记为 UNKNOWN。Redis/Valkey 读跨声明索引 `:cron-catalog`，见 [REDIS.md](REDIS.md)。

Redis/Valkey 为每个声明另维护一个字典序索引 ZSET `:cron-index:<声明摘要>`（分数全为 0，成员是 Active 计划的 id），与就绪集合 `:cron-ready:<声明摘要>` 在同一次脚本里增删；`list` 用 `ZRANGEBYLEX (<after> + LIMIT 0 <limit>` 取一页，每页代价 O(log M + limit)，读到已不是 Active 的成员时移出索引。索引成员少于就绪集合时（升级前写入的计划），每次 `list` 脚本只按就绪集合的名次补一批至多 512 个成员并返回未完成，进度记在 `:cron-backfill:<声明摘要>`，Rust 侧重发直到补齐再分页；补齐的总代价仍与该声明的 Active 计划数 M 成正比，分摊到 ⌈M / 512⌉ 次脚本，单次脚本的阻塞时间有上界。

`TaskService::cron_schedules` 用它列出计划；`TaskService::retire_undeclared_app_crons` 在 `App::cron` 启动对账时按每个已注册声明逐页读它、逐页处理，对带 App 标记、这次不再声明且代次不高于本进程代次的记录以读到的代次调用 `cancel_cron`。持久计划数没有上限，对账的总代价是 ⌈M / 256⌉ 次 `list` 加每条被取消记录一次 `cancel_cron`，与全部声明的 Active 计划总数成正比；Redis 单次脚本的阻塞时间只与页大小或回填批量有关。

`CronHandle::cancel` 以句柄绑定的 incarnation 调用 `cancel_cron`。命中未取消的该代次返回 `Cancelled`。落空时，绑定待认领旧代次或命名计划的句柄重读记录：记录未取消且已是其他代次（被认领换代，或取消后以同 id 重建）返回 `Superseded`，表示计划仍在触发；其余情况返回 `AlreadyCancelled`。绑定当前格式代次的句柄落空时总是返回 `AlreadyCancelled`。

取消与触发争夺同一计划行。取消提交后，后续事务不能再创建该代次的 occurrence；已经提交的 Task 保持自己的执行、取消和结果生命周期。drain 停止新的 Cron 扫描并等待已开始的存储操作；shutdown 保留计划供其他进程或后续启动继续调度。

计划取消或表达式耗尽后，计划记录按 `result_ttl` 保留。`occurrences` 按 UTC scheduled instant 分页，单页最多 32 条，只列出对应代次中仍处于任务保留期内的记录。TaskId 被底层调用方复用时，关联中的 Task incarnation 防止把新任务列为旧 occurrence。

持久模式允许在尚无调度进程时注册计划；数据库确认接纳不表示已有可用执行者。模板、积压 occurrence 与结果总量由数据源配额约束，`cron_schedules` 和 `cron_occurrences` 是内存模式的容量。持久调度的单轮内存和扫描量有界，新增执行进程会自动领取已生成的任务。

## 连接与 schema

选择 `storage-sqlite`、`storage-postgres` 或 `storage-mysql` feature。它们均包含 `storage-sql`，后者提供 SQL adapter；应用也可以使用已有的 SeaORM 驱动 feature，不依赖 `kxed-plugin-seaorm`。

SQL adapter 由一套共享算法和每种数据库的 `Driver` 组成。接纳、领取窗口与分页、图配额、Cron、结算和保留回收只有一份实现。`Driver` 只提供以下差异：数据库时钟表达式、DDL 类型与索引声明方式、行锁语义、领取窗口分段写法、领取候选的取回方式、child 统计的读法、领取隔离级别、事务超时设置、LIMIT 写法、冲突插入的行数语义、目录查询和迁移互斥。SQLite 与 MySQL 的 `Driver` 还持有 group commit，SQLite 另有进程内写闸。四种实现位于 `src/storage/sql/driver/` 下的 `sqlite/`、`pgsql.rs`、`mysql.rs` 和 `tidb.rs`。

TiDB 使用 MySQL 协议、`storage-mysql` feature 和 `mysql://` URL。SeaORM 把它报告为 MySQL，因此 `new`、`migrate` 与 `connect` 会在 MySQL 协议连接上执行一次 `VERSION()`，版本含 `-TiDB-` 时选用 TiDB `Driver`。TiDB `Driver` 与 MySQL 共用列类型、索引声明、目录查询和加锁事务（领取、图写入、结束与取消）的 READ COMMITTED 隔离，只有四处不同：

- 领取和图行锁用上述 `NOWAIT` 路径。
- 审计列默认值写 `CURRENT_TIMESTAMP(6)`，因为 TiDB 不接受 `DEFAULT (UTC_TIMESTAMP(6))`。SQLx 连接的会话时区是 `+00:00`，所以该值就是 UTC。
- 快照读事务不声明 `READ ONLY`，因为 TiDB 对它返回 1235。REPEATABLE READ 本身已是一致快照。
- 会话上限额外设置 `tidb_idle_transaction_timeout`，因为 TiDB 的 `wait_timeout` 不终止事务内的空闲连接。

`FOR UPDATE` 只在悲观事务模式下读取时加锁，所以 `tidb_txn_mode` 不是 `pessimistic` 时，存储返回 `InvalidConfig`。TiDB 默认使用悲观模式。领取租期使用 TiDB server 的时钟，多个 TiDB server 须由 NTP 同步。TiDB Cloud 使用同一个 URL 形式，加 `ssl-mode=VERIFY_IDENTITY` 校验服务端证书；Dedicated 集群另加 `ssl-ca=<CA 文件路径>`。单行受 TiDB `txn-entry-size-limit`（默认 6 MiB）限制。Task 输入信封上限是 131072 字节，编码结果上限低于 `MAX_REMOTE_ENCODED_BYTES`（63 KiB），一行记录远低于这个限制。

TiDB 的语句编译耗时不是常数：同一 TiDB 上其他会话大量执行 DDL（schema 版本十几秒内升高约 800）、主机 CPU 饱和时，同一秒内各 namespace 的语句 Compile_time 都曾达到 0.3s 到 0.94s，其中一次续租 UPDATE 为 0.53s，执行本身只有几毫秒。用慢日志（`tidb_slow_log_threshold` 50ms，`information_schema.slow_query` 的 `Compile_time`）在单机 unistore 上复测：8 个会话循环建库、建表、加索引、加列与删库（约每秒数十次 DDL），同时以每秒约 10 次发出续租形状的 UPDATE，80s 内续租的 `Compile_time` 最大 0.041s；把 TiDB 容器限制到 0.3 个 CPU 再测 40s，最大 0.073s。没有复现 0.5s 以上的编译，触发条件记为同一时刻整台 TiDB 的编译被拖慢（DDL 密集与 CPU 争用同时出现），不是续租语句本身的计划问题。因此 TiDB 上 `control_timeout`（续租单次期限）不得低于 1s（缺省值），亚秒的 `control_timeout` 不保证续租在期限内确认，要求续租必须在一个 `control_timeout` 内确认的场景（例如用例里的 400ms 期限）需要把租期放大到能容纳连续数次未确认；生产缺省租期 30s 与 `control_timeout` 1s 可容约 20s 连续未确认，不受影响。

SQLite 把 LIMIT 写成字面量，因为绑定的 LIMIT 参数每次换值都会让缓存语句重新 prepare。PostgreSQL 与 MySQL 绑定 LIMIT 参数。

声明过滤与 Cron 扫描的排除条件按平衡树组合，表达式深度随条数对数增长，1024 个声明或 1024 条排除都在 SQLite 的 `SQLITE_MAX_EXPR_DEPTH`（1000）以内。领取窗口的 8 个分支各绑定一次全部声明，声明上限 `MAX_STORE_DECLARATIONS`（1024）让单条语句约 2.5 万个绑定参数，低于 SQLite 3.32 起的 32766 与 PostgreSQL、MySQL 的 65535；声明之外的命名空间、游标与 child 排除条件另有余量，编译期断言保证分支数乘声明上限不超过 SQLite 上限减 4096。

`SqlTaskStore::migrate(&database, actor_id).await` 建立 `kxed_task_records`、`kxed_cron_schedules`、`kxed_cron_occurrences`、`kxed_task_graphs`、`kxed_task_graph_children` 及其索引，每张表带九个审计列。`kxed_task_records` 与 `kxed_cron_schedules` 的 `name VARCHAR(512)` 存 Task 的声明名 `T::NAME`，`kxed_task_graphs` 的 `child_name` 存子 Task 的声明名，与 `kind`、`version` 一起确定一类声明。`kxed_task_records` 另有 `cp_generation`、`cp_attempt`、`cp_sequence`、`unexplained`、`dead_unix_ms`、`priority` 与 `exclusive_mode` 七个 `BIGINT NOT NULL DEFAULT 0` 列，分别保存最近一次检查点的租约代次、attempt、写序号、无法解释的领取次数、进入死信的数据库时刻、优先级码（0 即 Normal）与互斥处置方式（0 是 `Queue`，1 是 `Skip`），以及可空列 `exclusive_key VARCHAR(128)`（互斥键）。`migrate` 还建立共享控制表 `kxed_task_control`，见「队列控制与互斥键」一节。

默认 assembly 通过 `connect` 完成初始化，支持多个进程同时首次启动。使用应用管理连接时，由应用在注入前调用 `migrate`。

迁移不删除已有数据；已有表缺少审计列或这些后加列时只追加这些列（整数列只探测是否存在，不比对类型），先补列再补建建在这些列上的后加索引，不改动其他列和已有索引；已有表上的 due 索引保持旧的列序，领取结果不变，只是 Scheduled 积压的扫描不按优先级分段；审计列类型与 `actor_id` 不符，或表上还留着改名前的列时返回 `SchemaMismatch`，不执行 DDL，状态清单见 [审计列](#审计列)。`health().await` 检查数据库时钟、表访问和记录格式。

`kxed_task_records` 在主键 `(id, namespace)` 之外有以下索引，格式索引只在 SQLite 与 PostgreSQL 上建：

- `(namespace, state, priority, due_unix_ms, id)` 供领取窗口的 Scheduled 与 Queued 分段使用。
- 死信索引 `(namespace, state, dead_unix_ms, id)` 只收录 `state = 11` 的记录，死信列表按死信时刻翻页；MySQL 与 TiDB 上是以同样列开头的全索引。
- 租约索引 `(namespace, state, lease_until, id)` 只收录 `lease_until > 0` 的记录，供领取窗口的执行中分段接管过期租约。
- 唯一索引 `(namespace, idempotency)` 只收录带幂等键的记录。
- 保留索引 `(namespace, expires, id)` 只收录 `expires > 0` 的终态记录，回收按到期时间有序读取。
- 格式索引 `(namespace)` 只收录 `format_version <> 1`（当前格式以外）的记录，供 `health` 的格式扫描使用。扫描带同一字面谓词，正常时索引为空，扫描不读任何记录行。

主键以 id 开头，其余索引在 SQLite 与 PostgreSQL 上都是部分索引；没有格式索引时格式扫描读整张表，共享表上任一 namespace 启动都要读完所有 namespace 的行。格式索引不能收录全部记录：以 namespace 开头的全索引会让领取、接纳和结算语句的 `namespace = ? AND format_version = 1` 两个等值条件完整命中，新 namespace 统计下 PostgreSQL 会用它代替 due 索引，领取退化为扫描整个 namespace。部分索引的谓词与 `format_version = 1` 互斥，这些语句选不中它。当前格式升级时，谓词字面量与迁移一起改。

主键以 id 开头、due 索引只收录未结束状态，都是为了新 namespace 的统计过期时 PostgreSQL 不选错计划。主键以 namespace 开头时，领取窗口走主键与走 due 索引的估价几乎相同，选择随统计翻转，走主键时每个状态分支都逐行扫描整个 namespace；due 索引收录全部记录时，按主键读取 child 状态的语句又会误选 due 索引的 skip scan，成本随两次 autovacuum 之间积累的死条目增长，因为 `state` 是索引列，状态更新都不是 HOT。已有部署的旧表启动时不改，PostgreSQL 上的在线迁移见 [UPGRADING](../../docs/UPGRADING.md#task-postgres-index-key)。

MySQL 与 TiDB 不支持部分索引，不建格式索引。那里幂等、due、租约、保留索引都收录全部记录并以 namespace 开头，格式扫描只读本 namespace，耗时随本 namespace 的记录数线性增长，不读其他 namespace 的行。改以 `format_version` 开头的 `(format_version, namespace)` 全索引同样会被领取的两个等值条件命中，且新 namespace 下 index dive 与 TiDB 统计对它和 due 索引给出的行数估计相同，不能排除它被选中。

Running、Mapping、WaitingChildren 与 Reducing 只由领取写入，行上一直带着领取时写下的正 `lease_until`，直到释放或结束才清零。领取窗口在这四个分段带上字面谓词 `lease_until > 0`，按租约索引只读租约已过期的行。只走 due 索引时，这些分段的每一行都满足 `due_unix_ms <= now`，数据库要逐行回表检查 `lease_until`，读取量随集群内执行中的任务数增长。

SQLite 和 PostgreSQL 把租约、幂等和保留索引建成部分索引，格式索引只收录旧格式记录，因此无幂等键的接纳只写记录、主键和 due 索引。同步提交每多改一棵 B-tree 就多写一页。MySQL 不支持部分索引，这三个索引收录全部记录。

缺租约索引或（SQLite 与 PostgreSQL 上）格式索引、其余索引齐全的表在迁移时补建缺少的索引，不改动其他索引。

| 数据库 | 补建方式 | 对运行中写入的影响 |
| --- | --- | --- |
| SQLite | 迁移时补建 | 补建期间该表的写入等待索引建立完成 |
| PostgreSQL | 在迁移事务外用一条专用连接执行 `CREATE INDEX CONCURRENTLY IF NOT EXISTS`，细节见下文 | 补建期间该表照常读写 |
| MySQL | 在线 DDL，不随迁移事务回滚；DDL 隐式提交，InnoDB 新增二级索引默认 in-place（[Online DDL Operations](https://dev.mysql.com/doc/refman/8.0/en/innodb-online-ddl-operations.html)、[Online DDL Performance and Concurrency](https://dev.mysql.com/doc/refman/8.0/en/innodb-online-ddl-performance.html)） | 允许并发 DML，只在开始与结束时短暂取排他元数据锁 |
| TiDB | 在线 DDL，不随迁移事务回滚；DDL 自动提交，由 DDL owner 作为异步任务执行（[Transactions](https://docs.pingcap.com/tidb/stable/transaction-overview/)、[DDL 执行原理](https://docs.pingcap.com/tidb/stable/ddl-introduction/)） | 不阻塞其他会话的 DML |

PostgreSQL 的专用连接取消语句与锁等待上限，并把 `client_connection_check_interval` 设为 0（不受服务器、库或角色级配置影响；PostgreSQL 14 以下没有这个参数）。它以 `pg_try_advisory_lock` 轮询取得与迁移锁同一把的会话级 advisory lock：排队等锁的语句带着快照，`CONCURRENTLY` 要等这些快照结束，两边会互等。上一次被中断留下的同名 INVALID 索引先 `DROP INDEX CONCURRENTLY` 再建；`pg_stat_progress_create_index` 显示该表上正有索引在构建时不删除，启动返回 `Unavailable`，构建结束后再启动即可。建完显式释放锁并关闭连接。

PostgreSQL 补建计入 `startup_timeout`：大表上到期时启动返回 `Unavailable`，丢弃这条连接不会中止服务端正在执行的 `CONCURRENTLY`，索引建完即生效。之后启动的进程轮询到锁释放，复查目录时索引已存在，不再重建。

大表可以在升级前手工执行同样的语句预先建好（会话的 `client_connection_check_interval` 非 0 时，执行语句的客户端断开会中止构建）。手工预建先在同一会话执行 `SELECT pg_advisory_lock(1803052388, 1952543595)` 取迁移锁（会话结束时释放），或只在没有进程启动时执行：启动进程的角色不是 superuser 也没有 `pg_read_all_stats` 时，在 `pg_stat_progress_create_index` 里只看得到同一角色的构建，看不到的构建会被当作中断残留删掉。迁移复查到有效索引就不做 DDL：`CREATE INDEX CONCURRENTLY IF NOT EXISTS kxed_task_lease ON kxed_task_records (namespace, state, lease_until, id) WHERE lease_until > 0` 与 `CREATE INDEX CONCURRENTLY IF NOT EXISTS kxed_task_other_format ON kxed_task_records (namespace) WHERE format_version <> 1`。

MySQL 与 TiDB 没有迁移锁，另一个进程先建好同一索引会让本进程的 `CREATE INDEX` 失败，复查目录到索引已存在即视为成功。TiDB 的 DDL 由后台作业推进，另一个进程的同名作业还没完成时本进程已收到 1061（重复索引名），目录里却还没有这个索引；目录仍缺失而错误码是 1061（补列时是 1060 重复列名）时，每 100ms 重发一次，直到目录可见，或对方作业取消后自己建成。这段等待与迁移解除的锁等待上限一样不设期限，`connect` 由 `startup_timeout` 截止。其他错误在目录仍缺失时返回 `Unavailable`。

表级唯一约束 `(namespace, idempotency)` 加 `(namespace, state, lease_until, id)`、`(namespace, state, expires, id)` 两个完整索引的表也视为 schema 完整。迁移不在这类已有表上增删索引，因为大表上的索引 DDL 会长时间阻塞运行中的写入。这类表的 due 索引收录全部记录且以 namespace 开头，格式扫描同样只读本 namespace，不需要格式索引。查询在这类表上照常可用，但每次接纳仍修改 6 棵 B-tree。

`connect` 为 SQLite 文件启用 WAL，并保留 `synchronous=FULL`，使结果查询不阻塞写入，同时保持每次提交的同步落盘。SQLite 连接是本进程内的 worker 线程，连接池取用前不做 ping。内存 SQLite 使用 SQLite 支持的内存日志模式。直接注入 SeaORM 连接时，由调用方配置日志与同步策略；SQLx 不设置 `journal_mode`，未显式配置的新文件使用 rollback journal。多个进程共享同一个 SQLite 文件时应同样启用 WAL：rollback journal 下，一个停在读取中的进程（例如被 SIGSTOP）持有 SHARED 锁，其他进程的提交与新读取会一直 busy，直到该进程恢复或退出。

SQLite 同一时刻只有一个写者，同一进程的接纳、执行检查点、结算和领取写入因此合并提交。每批最多 64 项，在一个 IMMEDIATE 事务中只提交一次。单项的逻辑错误只作用于该项：图 root 的结算和领取使用 savepoint，接纳、检查点和其他结算依靠 SQLite 的语句级回滚。数据库错误让整批回滚，没有逻辑错误的项都返回 `Unavailable`。提交结果未知时，接纳、检查点和结算返回 `CommitUnknown`，领取返回 `Unavailable`。`IdempotencyConflict` 可能来自同批尚未提交的行，批次回滚或提交结果未知时改为 `Unavailable`，调用方重试后得到确定结论。批次在独立 task 中执行，调用方超时或取消不会中断已开始的事务。

等待合并的写入队列最多 1024 项、合计 16 MiB（每项按输入、检查点或结果字节数加 256 字节计），队列满时新写入直接被拒绝且确定没有写入：接纳返回 `Overloaded`，结算、检查点与领取返回 `Unavailable`（见下文 SQLite 一节）；空队列总会接纳一项，单项上限的信封不会被字节上限永远拒绝。批次拿到写闸后先丢弃调用方已放弃（回复端已关闭）的写入，它们不执行也不占这一轮落盘；接纳、检查点和结算的调用方此前已按提交结果未知处理，领取从未写入租约，不会留下无人释放的租约。磁盘同步卡住期间积压的写入因此有上界，恢复后也不再逐批补写已被放弃的记录。

所有 SQLite 写入先在进程内写闸上按 FIFO 排队，再向 SQLite 请求写锁。SQLite busy handler 的退避轮询会让某个写者反复错过锁，进程内排队避免这种情况。调用方超时放弃续租、释放、回收或 Cron 推进时，sqlx 的 SQLite worker 仍会把已发出的语句跑完，写锁到那时才释放；写闸因此与语句一起留在独立任务里，语句结束后才交还，下一批 group commit 不会在仍被占用的写锁上进 busy handler。调用方放弃整个写事务（Cron 推进与注册、取消结算、图写入）或等待其提交与回滚时同样如此：回滚或提交在独立任务里跑完后才交还写闸。写闸只排序同一进程的写入，其他进程仍在 SQLite 写锁上竞争。

namespace 长度为 1 到 128 字节，只允许 ASCII 字母、数字、`.`、`_`、`-`，比较区分大小写。namespace 隔离记录、TaskId 和幂等键，不替代业务权限或数据库账户权限。独立测试、应用和环境使用不同 namespace。SQLite 文件由调用方选择；跨主机共享使用支持该访问方式的数据源，不把 SQLite WAL 文件放在网络文件系统上。

Task、Cron 和 Graph 的 SQL 事务只包含框架存储操作，不运行业务 handler。各数据库的事务上限如下，框架不修改数据库全局参数。

| 数据库与连接池 | 上限 | 设置时机与范围 |
| --- | --- | --- |
| PostgreSQL，`connect` 创建 | 5s 的 `statement_timeout`、`lock_timeout` 和 `idle_in_transaction_session_timeout` | 每条连接建立时按 session 设置，事务外的续租、释放、检查点和租约观察同样受限 |
| PostgreSQL，注入 | 同上 | 只在每个事务开始时用 `SET LOCAL` 设置，事务外语句沿用该连接池自己的设置 |
| MySQL，`connect` 创建 | 5s 的 `wait_timeout`、`innodb_lock_wait_timeout` 与 `lock_wait_timeout` | 每条连接建立时设置一次，事务开始不再多一次往返 |
| MySQL，注入 | 同上 | 每个事务开始时设置；这些值在事务结束后仍保留，因此注入的 MySQL 连接池必须专用于 Task |
| TiDB | 在 MySQL 的基础上另加 `tidb_idle_transaction_timeout`，不设 `lock_wait_timeout` | 与 MySQL 相同 |

PostgreSQL 的 session 级设置让外部事务持有行锁时，事务外语句最多等 5s，被回池探测关闭的连接也不会在服务端继续等锁并累积后端进程。MySQL 的 `lock_wait_timeout` 约束元数据锁：并发 DDL 期间语句最多等 5s，不会一直排在 MDL 之后。`wait_timeout` 会断开空闲超过 5s 的连接，所以 `connect` 创建的 MySQL 连接池只对空闲 1s 以上的连接在取出前 ping。

迁移需要等待其他进程补建大表索引。PostgreSQL 在迁移事务内用 `SET LOCAL` 取消语句与锁等待上限，事务外补建索引的专用连接在会话上取消、用完关闭。MySQL 在固定于一条连接的迁移事务里临时放开 `lock_wait_timeout`，迁移结束（包括失败）后恢复全部 session 上限再交还连接。

超时或连接断开返回存储错误，提交阶段失联仍按确认未知处理。

### 连接回池

调用方超时丢弃的查询会把连接交回 sqlx 连接池。上游 sqlx-core 在回池时 ping 一次，关闭连接时走优雅关闭，两者都不设期限。数据库主机不回 RST 地失联时，它们要等内核 TCP 重传耗尽才结束，期间一直占着一个池名额，默认 4 个名额很快耗尽。

`connect` 创建的 PostgreSQL 与 MySQL 连接池在回池时做一次以 `connect_timeout` 为期限的探测：

| 数据库 | 回池探测 | 判定关闭的条件 |
| --- | --- | --- |
| PostgreSQL | 比较 `now()` 与 `statement_timestamp()` | 两者不同说明连接上还开着事务 |
| MySQL | 执行 `ROLLBACK` | 结束同类残留事务，事务外执行是空操作；早于最近一次只读报告建立的连接同样关闭 |

回池的每个分支都有界，依据是 `third_party/sqlx-core` 的补丁：

| 回池时的情况 | 处理 |
| --- | --- |
| 连接池已关闭 | 直接丢弃连接，不发关闭报文，也不等写缓冲写出 |
| 连接超过最大寿命 | 同上，超龄判定在探测之前，连接状态未经检查 |
| 探测判定关闭，或探测超时、出错 | 同上 |
| 探测通过 | 直接回池，不再追加 ping：探测本身已排空被放弃语句的回复并证明连接可用 |

每次回池因此只多一次有期限的往返，名额最晚在一个 `connect_timeout` 后放出。刚交还的连接已被探测证明可用，PostgreSQL 与 MySQL 的连接池只对空闲 1s 以上的连接在取出前探活，热连接不为每次借用多付一次往返。补丁的回归用例是 `faults::blackholed` 的两条黑洞用例，由 `cargo xtask services rounds --only task-sql-blackhole` 运行；补丁内容与删除条件见 [`third_party/README.md`](../../third_party/README.md#sqlx-core-090)。

TLS 连接的优雅关闭在没有待写数据时立即返回。sqlx-core 0.9.0 的 rustls 套接字在 flush 时即使没有待写数据也会等服务端回包，被放弃的语句仍在执行或连接黑洞时关闭永远不返回、名额放不出；仓库因此在 `third_party/sqlx-core` 中打了补丁，flush 与 shutdown 只写出待发送的 TLS 记录。

事务的 BEGIN 仍在独立任务中执行，期限取 `connect_timeout` 与调用方期限（`admit_by`、`cancel_by`）中较早的一个。到期后连接经上述探测关闭或清理，不会带着服务器端事务回池，调用方已放弃的 BEGIN 也随之退出 sqlx 的连接等待队列。SQLite 与注入的连接池不设这个期限，因为回池时没有同样的清理，BEGIN 只能等它完成。

sqlx 不提供 TCP keepalive 或 `TCP_USER_TIMEOUT` 设置，已经发出的请求在黑洞连接上的失败时间仍由内核决定：Linux 由 `net.ipv4.tcp_retries2` 控制，默认 15 约为 15 分钟，部署时建议调为 8（约 100 秒），见 [deploy/README.md](../../deploy/README.md)。

### 依赖补丁

上文 `third_party/fred` 的重连队列丢弃随 kxed 一起生效：副本改名为 `kxed-fred`，是根 `[workspace.dependencies]` 里的 path 依赖，应用经 git 依赖使用 kxed 或 kxed-task 时一并解析到副本，不需要任何配置，也不会解析到上游 fred。

SQL 存储依赖仓库内 `third_party/sqlx-core` 的补丁副本：回池时硬关闭、TLS flush 与 shutdown 不等服务端回包、关池时放弃 `min_connections` 维护的建连与退避，逐项缺陷、回归测试与删除条件见 [third_party/README.md](../../third_party/README.md)。补丁经根 `Cargo.toml` 的 `[patch.crates-io]` 生效。sqlx-core 是 sea-orm 的传递依赖，Cargo 只读取根 workspace 的补丁表，所以启用 PostgreSQL 或 MySQL 存储的应用要在自己的根 `Cargo.toml` 按[仓库 README](../../README.md#依赖补丁) 照抄这一项；默认组合与 SQLite 不需要。漏抄时依赖副本的 crate 引用的编译期标记 `REQUIRES_KXED_PATCH_CRATES_IO_IN_ROOT_CARGO_TOML` 在上游 sqlx-core 里不存在，编译直接失败，不会静默拿到上游行为。

主从切换后旧主会进入只读，DNS 改指新主之前建立的连接仍连着旧主。sqlx 默认的连接寿命是 30 分钟，这段时间里写入会一直得到只读错误，并被折叠为 `Unavailable`。为此，SQL 存储在遇到只读错误时记下时刻：MySQL 认 1290 与 1836，PostgreSQL 认 SQLSTATE 25006。`connect` 创建的 PostgreSQL 与 MySQL 连接池在回池时直接关闭早于这一时刻建立的连接，下一次取连接会重新解析地址。因此旧连接最晚在下一次回池时重建，不需要缩短连接寿命。这个时刻由进程内的所有连接池共用，其他池因此多出的代价只是一次重连。DNS 仍指向只读节点期间，每次写入失败后，回池的连接都会被关闭并重建。注入的连接池不安装回池探测，需要应用自行设置连接寿命。

`connect` 创建的 SQL 连接池带一道控制面闸门，下列操作同时最多占 `max_connections - max(1, max_connections / 2)` 条连接，至少 1 条：`get`、`inspect`、`settled_among` 与 `cancel`（status、result 读取与取消），以及后台读 `observe_lease`、`graph_progress`、`graph_children`、`clock_unix_ms`、`get_cron`、`scan_cron` 与 `cron_occurrences`。续租、领取与结算不经闸门。高频轮询排队等闸门，等待计入调用方的控制期限。

| 条件 | 闸门与许可分配 |
| --- | --- |
| 闸门至少 2 个许可 | 其中 1 个只给前台的读取与取消，后台读只能取其余许可，等待 child 的 root 再多也占不满闸门 |
| 闸门只有 1 个许可（`max_connections` 为 2） | 前台与后台共用这 1 个 |
| `max_connections = 1` | 闸门与连接池同为 1 条，接纳不设许可，预留不出连接：后台读不进闸门、直接排在连接池上，其余经闸门的操作同时只有 1 个在途，续租、领取与结算最多排在一个经闸门的在途操作之后 |
| 应用注入的连接池 | 容量未知，不设闸门，也不截断已发出的 BEGIN，没有这项保证，见[接纳与幂等](#接纳与幂等) |

许可跟连接走。读取的语句与取消提交后的尾读连同许可在独立任务里执行，取消与图读取的许可随 BEGIN 进入事务。调用方到期放弃后，许可等在途语句跑完、事务回滚或提交结束才交还，重发拿不到放弃者仍占着连接的许可。调用方放弃后取消仍在独立任务里续跑到提交，续跑期限到期才随事务回滚。

`connect` 创建的 PostgreSQL 与 MySQL 连接池上，放弃后的续跑与回滚以 `connect_timeout` 为限，取消的事务体、提交、到期回滚与尾读共用从放弃时刻算起的同一个截止时刻，不逐层各续一个。黑洞连接上回复丢失时，许可在放弃后最多再占一个 `connect_timeout`，到期即交还，连接由回池探测关闭，取消与图读取都是如此。

领取前的空队列预读只在后台读可取的许可有空余时执行并占用一个，占满时跳过预读直接进入领取事务。

PostgreSQL 与 TiDB 上带期限的接纳另经一道接纳许可，同时至多 `max_connections - 1` 个，许可随事务持有到提交或回滚结束。期限内取不到许可返回确定未写入的 `Overloaded`，接纳洪峰因此占不满连接池。不带期限的读写在连接池上等连接超时时按池的状态分类：池已满且没有空闲连接时语句没有发出，返回确定未写入的 `Overloaded`；池未满时的超时来自新建连接失败，返回 `Unavailable`。`connect` 自建池上 BEGIN 的本地期限到期按同一判据分类。后台的领取、续租、检查点、结算、清理与 Cron 扫描把两者一样按 `storage_retry_backoff` 退避。控制面闸门与接纳许可各自留出至少 1 条连接，两者同时占满时，续租、领取与结算等其中一个在途操作结束。SQLite 与 MySQL 的接纳走 group commit，不经接纳许可，队列份额见[接纳与幂等](#接纳与幂等)。

租约过期不会释放数据库事务锁。PostgreSQL/MySQL 依靠服务端超时回滚暂停进程留下的空闲事务，接管时间还包含数据库锁释放和轮询时间。SQLite 没有独立数据库服务端，暂停进程持有的文件写锁只能在该进程恢复或终止后释放；SQLite 下不承诺在写锁持有者持续 SIGSTOP 时接管。`kxed::testing::TestCluster::stop` 与 `cargo xtask` 的多进程场景因此在 SIGSTOP 之后检查节点是否持有共享 SQLite 文件的写锁（Linux 读 `/proc/locks`，macOS 用 `fcntl(F_GETLK)`），持锁就放行片刻再冻结；Linux 与 macOS 之外的系统直接冻结，冻结落在写锁窗口时其余节点的 Task 写入挂到 `resume`。该边界依据 [PostgreSQL 事务超时](https://www.postgresql.org/docs/18/runtime-config-client.html)、[MySQL session 超时](https://dev.mysql.com/doc/refman/8.0/en/server-system-variables.html)与[锁等待回滚](https://dev.mysql.com/doc/refman/8.0/en/innodb-error-handling.html)。

## 审计列

五张表都带[审计字段](../../docs/AUDIT.md)定义的九个审计列，id 列类型由 `SqlTaskStoreConfig.actor_id` 决定。这个字段不属于 `tasks.storage`，TaskPlugin 在连接前用 `[audit]` 配置覆盖它；直接构造 `SqlTaskStore` 时由调用方传入同一个值：`SqlTaskStoreConfig::default().with_url(..).with_actor_id(kind)`。存储只写入参数与记录中携带的操作者，不读取当前异步作用域，SQLite 与 MySQL 的 group commit 在独立 task 中执行也不影响写入的操作者。

| 写入 | `created_*` | `updated_*` | `deleted_*` |
| --- | --- | --- | --- |
| `admit`、Cron occurrence 与图子任务的记录 INSERT | `TaskAdmission.actor` | 同 `created_*` | NULL |
| 图子任务关联与 Cron occurrence 关联 INSERT | 对应 Task 的 `TaskAdmission.actor` | 同 `created_*` | NULL |
| `open_graph` 写图记录 | root 的 `created_by_*` | 同 `created_*` | NULL |
| `claim`、`release` | 不变 | `Actor::scheduler()` | 不变 |
| `renew` | 不变 | 不变 | 不变 |
| `checkpoint`、`finish`、`open_graph` 恢复 root 阶段、图计数、`seal_graph`、`checkpoint_graph_map`、`begin_graph_reduce` | 不变 | 复制本行 `created_by_*`，时刻为当前时间 | 不变 |
| `cancel` 及其连带关闭的子任务 | 不变 | 调用者 | 不变 |
| root 以失败、取消或 deadline 结束时连带关闭的子任务 | 不变 | 复制各子任务的 `created_by_*` | 不变 |
| `register_cron` 新建计划 | 注册者 | 注册者 | NULL |
| `register_cron` 恢复已取消的计划 | 保留原值 | 注册者 | 置 NULL |
| `advance_cron` 推进计划 | 不变 | `Actor::cron()` | 不变 |
| `replace_cron` 认领旧代次 | 保留原值 | 认领者 | 不变 |
| `cancel_cron` | 不变 | 调用者 | 调用者与当前时间 |
| `prune` 与过期回收 | 物理删除 | 物理删除 | 物理删除 |

Task 记录不软删除，取消只改写更新者。Cron 计划的取消是软删除，计划是否已取消仍由 `state` 判定，读取不按 `deleted_at` 过滤。恢复后读回的 `CronAdmission.actor` 仍是最初的注册者。

`StoredTask.admission.actor` 与 `StoredCronSchedule.admission.actor` 从 `created_by_*` 还原：`created_by_type` 为空串的迁移回填行还原为 `Actor::system()`，id 为零值的行还原为 `Actor::anonymous(type)`。操作者的 subject 不能无损转换为配置的 id 类型时（例如 BigInt 下的 `alice`），写入在发出任何语句前返回 `InvalidRecord`，不写零值。

`migrate` 与 `connect` 先读目录，区分四种状态：

- 表、索引与审计列都齐全：只读目录，不执行 DDL。
- 已有表缺少审计列：逐列执行 `ALTER TABLE ... ADD COLUMN`。存量行的 `created_at` 与 `updated_at` 回填为迁移时刻，`*_by_id` 为零值，`*_by_type` 为空串，`deleted_*` 为 NULL。PostgreSQL 的时刻默认值是 `CURRENT_TIMESTAMP`，补列在 advisory lock 事务内执行，锁内的 ALTER 失败直接返回 `Unavailable`。MySQL 与 SQLite 的 ADD COLUMN 只接受常量默认值，时刻写成由数据库时钟换算的字面量；两者没有迁移锁，另一个进程先加上同一列会让本进程的 ALTER 失败，复查到该列已存在即视为成功并继续补其余列；复查到该列仍缺失时，MySQL 与 TiDB 的 1060 按补建索引的方式重发，其余返回 `Unavailable`。
- 已有审计列的类型与 `actor_id` 不符：写一条带表名、列名、实际类型和期望类型的 error 日志，返回 `SchemaMismatch`，不执行任何 DDL。
- 表上还是 `kxed_task_records.due_unix_ms`、`dead_unix_ms` 或 `kxed_task_control.until_unix_ms` 改名前以 `_millis` 结尾的列：写一条带表名、旧列名与现名的 error 日志，返回 `SchemaMismatch`，不执行任何 DDL，也不补现名列，表里不会出现新旧两列并存。按 [UPGRADING 的 duration-suffixes](../../docs/UPGRADING.md#duration-suffixes) 停掉全部进程、改列名后再启动。

类型比较忽略大小写。PostgreSQL 按 `format_type` 报告的规范名比较，MySQL 按 `DATA_TYPE` 加长度或精度比较，SQLite 按声明类型比较。

## 接纳与幂等

`admit` 接收 TaskId、声明名字/version/kind（声明不带版本号，`version` 恒为 1，只是记录格式里保留的一列，store 原样存取并参与同一声明的等值匹配，不表达兼容范围）、编码输入、到期时间和 frozen-options fingerprint，返回存储确认的 TaskId。TaskId 和幂等键在 namespace 内唯一。没有幂等键时，各个 TaskId 对应独立记录。

幂等键是 32 字节摘要。调用方先把业务键与声明名字纳入摘要，避免不同声明共享业务字符串时互相冲突。相同键、声明和 fingerprint 返回原 TaskId；内容不一致返回 `IdempotencyConflict`。fingerprint 由调用方对输入和冻结的执行选项计算。存储不解释业务 payload，也不替调用方推断等价选项。

幂等键在原记录过期后可以重用。重用只把键改指新记录：原记录失去幂等键但保留到 prune 的宽限期结束，期间按 id 读仍是 `Expired`（410），不会因为同键重提提前读成不存在。同 TaskId 的过期记录则直接被新记录替换。

SQL 接纳先直接插入，TaskId 或幂等键已存在时不写入。插入成功即返回。冲突时先把同幂等键的过期终态记录的幂等键置空、删除同 TaskId 的过期终态记录，再插入一次；仍冲突时读取已有记录比对。MySQL 与 TiDB 的 `ON DUPLICATE KEY UPDATE` 在冲突时报告的受影响行数有歧义，因此插入不带冲突子句，按唯一约束错误（MySQL 1062）判定冲突；撞键只撤销这一条语句，所在事务继续。插入语句取不到数据库连接时没有发出，接纳返回 `Unavailable`。

SQLite 与 MySQL 的接纳、检查点与结算合并在 group commit 队列里（一批最多 64 条），队列共 1024 条、16 MiB。SQLite 同一时刻只有一个批次，在进程内写闸下开 IMMEDIATE 事务，领取也入组。MySQL 至多 `max(max_connections / 2, 1)` 个批次并发，各占一条池连接、各开一个 READ COMMITTED 事务，批次内其余写入按 task id 排序取行锁，接纳按幂等键与 id 排在最后；领取不入组，按 `SKIP LOCKED` 各自开事务。MySQL 批次因数据库错误（含死锁与锁等待超时）整体回滚时，出错的一项返回它的错误，其余项各开事务逐项重做；`connect` 自建池上每项写入、提交与重做以 `connect_timeout` 加 5s 为限，超时的批次不发 COMMIT，按回滚结算，注入的连接池不设这个期限。接纳最多占其中一半条数与一半字节，其余保留给结算、检查点与领取；出队按 Finish、Checkpoint、Claim、Admit 的优先级排序，同类保持先进先出。接纳洪泛因此不会饿住完成结算与开始检查点。队列满或接纳超过自己的份额时，接纳返回 `Overloaded`（结算、检查点与领取仍按 `Unavailable` 重试），确定没有写入，可以直接重试，并计入 `kxed_task_reject_total{reason="overload"}`，与存储故障的 `reason="storage"` 分开。

`TaskStore::admit_by(task, deadline)` 带调用方期限：SQLite 与 MySQL 队列中的接纳到期时若还没有开始执行，会被标记取消、之后不会写入，返回 `Overloaded`；已经开始执行的接纳到期返回 `CommitUnknown`，语义同下。SQLite 的接纳在批次取得写闸后算开始；MySQL 的批次取得池连接并开事务后才判断，等连接期间到期的接纳仍确定未写入，整批都是带期限的接纳时 BEGIN 最晚等到其中最晚的期限。

PostgreSQL 与 TiDB 先在期限内取接纳许可（`connect` 创建的连接池）与连接，并开一个 READ COMMITTED 事务，再执行接纳。等许可、等连接或等 BEGIN 时到期，语句还没有发出，返回 `Overloaded`；之后到期返回 `CommitUnknown`。事务内的语句在 COMMIT 之前失败（只读、死锁、序列化冲突、锁等待超时、连接中断）时事务回滚，确定未写入，返回 `Unavailable`；COMMIT 失败与期限到期仍返回 `CommitUnknown`。`cancel_by` 按同样的两段划分到期结果。这样连接池耗尽时，调用方得到的是确定未写入的结论。

`connect` 创建的 PostgreSQL、MySQL 与 TiDB 连接池上，独立任务里的 BEGIN（MySQL 是批次的 BEGIN）在同一期限结束，被打断的连接由回池探测清理。注入的连接池没有这道探测，截断 BEGIN 会让连接带着服务器端事务回池，所以 BEGIN 继续在后台等到取得连接并完成后回滚：调用方仍按期限得到 `Overloaded`，但放弃的 BEGIN 在 sqlx 的公平队列里仍排在之后的续租、结算与领取前面，注入连接池的容量须为这类积压留出余量；MySQL 上这类积压至多是批次通道数。

PostgreSQL 与 TiDB 的代价是每次带期限的接纳多出 BEGIN 与 COMMIT 两次往返。MySQL 的批次事务不用 REPEATABLE READ，因为清理与插入取得的间隙锁会持有到提交，并发接纳之间会互相死锁。Redis/Valkey 使用默认实现，到期一律返回 `CommitUnknown`。

接纳写入与后续确认之间可能发生连接中断。`CommitUnknown(TaskId)` 表示无法确定提交结果，不能当成未接纳。调用方保留该 TaskId，以相同声明、fingerprint 和幂等键重试。数据库错误不包含连接串、SQL、输入、结果或底层错误文本。

初始状态为 `Queued` 或 `Scheduled`。输入与结果分别最多 131072 字节。声明 kind 必须大于 31，version 为 1（大于 0 的校验只拒绝损坏记录），名字 `name` 为不含空白或 NUL 的 ASCII 字符串，长度不超过 256 字节。

## 租约与执行权

`claim` 只选择到期且租约空闲或过期的记录，并按调用方支持的声明过滤。未知声明和被图容量或重排窗口阻塞的子任务不会占用批次名额。单次请求包含 1 到 1024 个声明，最多返回 64 条记录。SQL 候选按到期时间、TaskId 排序；Redis/Valkey 按声明轮转，并在声明内部按可领取时间与 TaskId 排序。领取时原子复查图配额，并发竞争可能使返回数量小于请求上限。

每次成功取得租约都递增 generation。续租、释放和完成提交同时比较 TaskId、incarnation、owner、generation、非终态和有效期。每次新建记录生成独立的 incarnation，防止终态清理后相同 TaskId 和 owner 使历史租约重新生效。相同 owner 重新接管也不能复用旧 generation。旧 owner 在租约过期后不能续租或提交结果，即使还没有其他进程接管。

`checkpoint` 在有效租约下原子保存编码输入、下一次到期时间和非终态，不能改写声明、fingerprint 或提交终态。`TaskCheckpoint::attempt` 是写入方的 attempt，`TaskCheckpoint::sequence` 是同一租约内按发起顺序递增的写序号，重发同一检查点时不变。Redis/Valkey 会在同一租约内拒绝 attempt 或写序号小于已写入值的检查点，并返回 false：调用方已经放弃、但早先写进 socket 的 begin，可能在之后提交的 retry 检查点后面才到达，拒绝它是为了不让 attempt 倒退；停机交还写的 interrupt 与 begin 属于同一 attempt，只能靠写序号判定先后，迟到的 begin 若覆盖 interrupt，记录会回到已开始，下一个 owner 多计一次接管。换租约后，这两个比较重新开始。SQL 后端用同一规则：UPDATE 条件要求 `cp_generation` 与当前代次不同，或 `cp_attempt` 与 `cp_sequence` 都不大于本次写入，并在同一语句里写下这三列；零行时的确认查询同时比对三列，MySQL 把重复写入报告为零行时仍能确认。`inspect` 读取声明、状态、结果和租约，不加载输入信封。`observe_lease` 只读取匹配的有效租约，并返回当前检查点供实际执行端确认 attempt。排队与等待重试的记录也可持有有效租约。

租约有效期为 1 毫秒到 24 小时。有效期判断使用数据库时间，SQL 语句不把进程本机时间用于租约有效性判断。持有者只按本机单调时钟记本地期限，因此租约协议依赖存储时钟单调、不跳变。存储时钟（数据库服务器，或 Redis/Valkey 主节点的 `TIME`）向前跳过剩余租期时，全部在跑的租约同时过期，其他进程以新 generation 接管并按接管计一次 attempt；原 owner 的 handler 继续运行到下一次续租返回 Lost，重叠至多约三分之一个租期，它的终态提交被 fence 拒绝，重复执行仍在至少一次语义之内，但每次跳变消耗一次接管额度，多次跳变可使任务结算为 `Lost`。时钟向后跳会让崩溃 owner 的租约晚同样时长才被回收。存储主机与主从切换目标须由 NTP 以 slew 方式同步，不做 step 校时；跳变由 `kxed_task_storage_clock_jump_total{direction}` 与 `kxed_task_storage_clock_offset_seconds` 暴露，采样方式见 [TaskService 接入](#taskservice-接入)一节的存储时钟说明。数据库时钟写成无关联标量子查询，每条语句只求值一次。PostgreSQL 的时钟来自 VOLATILE 函数 `clock_timestamp()`，只有写成这种子查询才能界定索引范围。

存储时钟跳变的行为由 `server_clock` 用例在真实服务器上证明：用例起一个带时钟偏移的专用 PostgreSQL、MySQL 或 TiDB 容器，运行中改写偏移文件让服务器墙钟跳变，单调时钟不受影响。PostgreSQL 与 MySQL 镜像用 libfaketime 读偏移文件；偏移文件经临时文件加 rename 原子替换：libfaketime 每次取时间都重读该文件，读到截断后的空文件会让数据库进程直接退出。

tidb-server 是静态链接的 Go 程序，时间经 vDSO 取得、不经 libc，libfaketime 对它无效。`tidb-faketime` 镜像（`compose.tools.yaml`）在构建时把 tidb-server 里的 vDSO 符号名改成不存在的名字，Go 运行时因此回退到真实的 `clock_gettime` 系统调用；启动器 `faketime-go` 用 seccomp user notification 截获 `CLOCK_REALTIME` 的调用，写回加上偏移文件秒数的时间，`CLOCK_MONOTONIC` 放行。偏移文件格式、原子替换与其他两个镜像相同。TiDB 另有一处与时钟相关的行为：schema 有效期按本机墙钟计，墙钟前跳超过 `--lease`（默认 45s）后，到下一次 schema 重载之前写事务提交返回 8027「Information schema is out of date」，存储按 `Unavailable` 处理，重载完成后自动恢复，默认 lease 下实测约 20s；`tidb-faketime` 镜像默认 `--lease=3s` 缩短这段不可用，`jump` 在存储时钟越过跳变量后再等一次写入成功才断言。生产的 TiDB 前跳时钟后，领取、续租与结算在这段时间内按 `Unavailable` 退避，不丢记录。

| 用例 | 跳变 | 断言 |
| --- | --- | --- |
| `a_forward_jump_past_the_lease_hands_over_exactly_once` | 向前越过剩余租期 | 另一进程以新 generation 接管且只接管一次，原 owner 的终态提交被 fence 拒绝 |
| `a_backward_jump_neither_takes_over_early_nor_repeats_cron` | 向后 | 不提前接管，Cron 不重复触发已提交的 occurrence |
| `a_forward_jump_past_the_result_ttl_reads_gone_then_not_found` | 向前越过结果保留期 | 结果先读成 410 `task_result_expired`，回收后读成 404 |
| `a_forward_jump_over_missed_periods_fires_each_misfire_policy_by_contract` | 向前越过 3 个半周期，再越过下一个触发点 5 秒 | 第一次跳变后 `CatchUp` 按时刻逐个补跑 4 个积压，`Latest` 只触发最后一个，`Skip`（落后超过 `cron_misfire_grace`）不触发，三者游标都移到下一个触发点；第二次跳变落在宽限期内，三种策略都触发这个时刻 |
| `a_delayed_task_claimed_under_a_leading_storage_clock_runs_no_earlier_than_its_delay` | 向前 10 分钟后提交 5 秒 delay 的任务 | 存储时钟下立即被领取；领取之后、本机时钟下 delay 到点之前 handler 不运行，到点后成功一次 |

这组用例由 `cargo xtask services rounds --only task-sql-clock` 在 PostgreSQL、MySQL 与 TiDB 上运行（`--sql pg|mysql|tidb`），TiDB 的租期取 TiDB server 的时钟。

调用方必须持续续租，在无法确认有效租约时停止该次执行，并在正常交接时调用 `release`。租约超时允许其他执行者接管；返回 `false` 表示调用方已经没有修改该记录的权限。没有 owner 的记录只能是 `Scheduled` 或 `Queued`：`release` 让等待重试的 `Scheduled` 保持不变，其余状态回到 `Queued`；领取把这两种状态改为 `Running`，接管过期租约时保留 root 当前的图阶段；`open_graph` 每次打开都把 root 状态恢复为图阶段对应的 `Mapping`、`WaitingChildren` 或 `Reducing`，两种后端一致。runtime 在 mapper 与 reducer 运行前、mapper 检查点之后对 root 调用 `checkpoint` 记录或清除接管计数用的 started，`status` 取 root 当前阶段对应的状态，因此存储必须接受这三种非终态。存储原子条件写保护终态，不保证外部副作用只发生一次；业务使用稳定业务键、事务或外部系统的幂等能力处理重复执行。

## 终态、取消与保留

`finish` 只接受终态和编码结果。结果、状态、租约释放与保留期限在同一事务中提交。完成与取消并发时只有一个终态生效，后续写入不能覆盖它。图根任务结束时，同一事务关闭尚未结束的子任务，使用 `GraphDefinition::cancelled_child_result` 保存的子任务结果编码。

`finish_with(lease, status, result, retention, followers)` 与 `finish` 相同，另外在赢得结算时接纳 `followers`：`.then` 与 `.catch` 的后继和 `NormalTask::failed` 的钩子记录。它们是新 TaskId、不带幂等键的立即任务，接纳规则与 `admit` 相同。`SqlTaskStore` 把终态更新与全部后继的插入放在同一个事务里，`RedisTaskStore` 在同一个 `finish` 脚本里写入，租约已失效时终态与后继都不写；提交结果未知时整笔按 `CommitUnknown` 交给调用方，调用方用同一租约重试只会得到 `false`，再按读回的终态判定是否是自己那一次。自定义存储的缺省实现先 `finish` 再逐条 `admit`，两步之间崩溃会丢后继，要保证至少一次时覆盖它；包装存储要转发这个方法。

`cancel` 对仍在执行或排队的记录提交 `Cancelled`，使租约失效。调用方据此停止 handler；存储不持有业务 future。对已有终态再次取消只返回当前状态，保留原结果。

保留期限从终态提交的数据库时间开始。普通任务到期后 `get` 返回 `None`，`inspect` 在宽限期内返回 `Expired`，物理回收后返回 `Absent`，幂等键可以重新使用。图内子任务还受 root 保留期保护：root 非终态或仍在保留期内时，子任务结果不会提前消失。`prune` 的一次预算由过期 Task、occurrence 关联、过期计划、图关联与图状态共同使用，一次最多回收 64 个逻辑记录或关联；Redis/Valkey 的索引键随所属记录一起清理。图关联回收后才能删除对应子任务记录，旧 incarnation 不会关联到复用 TaskId 的新记录。持久 TaskService 自动分批回收，直接使用存储协议的调用方自行定期运行 `prune`。

schema 的记录格式为 `format_version = 1`。未知版本、非法声明、非法状态或租约关系返回 `CorruptRecord`，不按当前格式猜测解释。输入和结果是调用方拥有的编码信封，其版本验证也由调用方负责：runtime 的执行信封最高是格式 7（`ENVELOPE_FORMAT`），带着 `.then` 与 `.catch` 的后继、提交方的 request id 与 `RetryPolicy::steps` 的退避表；写过 `TaskCtx::checkpoint` 的记录写格式 7 并带上业务进度，其余记录仍写格式 6，这两种格式与退避表加入之前的格式 5 都照常读出；其他格式号的记录在领取时不执行、不结算，见上文 TaskService 接入一节的无法解释记录表。执行信封格式变化的 release 不能与上一版混跑：上一版读不懂新格式，升级与回退都整批替换；回退前先让待执行与重试中的 Task 跑完。

## 死信

声明了 `dead_letter` 的 Normal Task 最终失败（含重试用尽、不可重试的业务错误、panic、attempt 超时、编解码失败与无法解释的记录）或接管用尽结算为 `Lost` 时，runtime 以 `finish(lease, TaskStatus::Dead, result, dead_letter_retention)` 提交，结果与 `Failed` 相同。`Dead` 是状态码 11 的终态，取消、deadline 与图 child 不进入死信。存储实现另外满足 `DeadLetterStore`：

| 方法 | 合同 |
|------|------|
| `list_dead(scan)` | 只返回本 namespace 中未过保留期的死信，按 `(dead_unix_ms, id)` 升序，从 `after` 之后开始，最多 `limit`（1..=256）条；`name` 有值时只列这一声明 |
| `requeue_dead(id, replacement)` | 在一次原子写入里删除仍是死信的 `id` 并接纳 `replacement`，死信上的幂等键随之指向新记录；`id` 已不是死信时返回 `false`，不写入。并发重投同一死信只有一次返回 `true` |
| `purge_dead(ids, actor)` | 把仍是死信的记录的 `expires` 改为当前时刻并记更新者，返回作用条数；之后由 `prune` 按终态记录回收，宽限期内读作 `Expired` |

`TaskStore::dead_census()` 与 `list_dead` 同一范围按 `(key, name, version)` 计数，返回 `DeadCount`，只含条数大于 0 的组。缺省实现逐页翻完 `list_dead`；SQL 用一条走死信部分索引的 `GROUP BY`；Redis/Valkey 按名次分页读 `:dead` 集合，每次脚本至多读 512 条，代价与死信总数成正比，页与页之间死信仍在流转，计数是近似快照。包装存储转发给内层存储，才能用上后端的聚合。`TaskService::dead_census` 把它按名字合并，供 `task` 运维命令与 `stat` 使用。

`TaskStore::foreign_format_records(readable, limit)` 返回本 namespace 内未结束、输入非空且首字节不在 `readable` 里的记录（`ForeignFormatRecord`：id、声明、状态与格式号），至多 `limit` 条，runtime 不调用它。SQL 用 `SUBSTR(input, 1, 1)` 按字节比较并按 id 排序；Redis/Valkey 与状态普查一样按 ready 集合分页，逐条读记录元数据里写入输入时记下的格式号，凑满即停，见 [REDIS.md](REDIS.md#原子操作与恢复)。缺省实现返回 `UnsupportedBackend`，包装存储要转发给内层。`TaskService::foreign_format_records` 以本 binary 读得懂的格式调用它，供 `task list --foreign-format` 与 `task cancel --foreign-format --force` 使用；批量取消逐页重取，取消后的记录不再列出。

`TaskStore::admit_all(tasks, deadline)` 是 `#[doc(hidden)]` 的内部方法，`TaskService::submit_all` 经它在 `deadline` 前一次写入整批接纳：全成或全不成，返回的 id 与 `tasks` 同序，唯一键或幂等键命中已有记录时是那一条的 id；结论未知时返回 `CommitUnknown`，带第一条不带唯一键与幂等键的记录的 id（只可能是新写入的，读它即知整批是否写入；整批都带键时取第一条）。SQL 在一个 READ COMMITTED 事务里写入，不进 group commit 批次：整批都不带唯一键与幂等键时按每条语句 256 行的多行 INSERT 写入，1000 条只有 4 次往返，少插了行（id 已被占用）按 `IdempotencyConflict` 回滚；否则逐条执行与 `admit` 相同的语句，任一条失败整个事务回滚；Redis/Valkey 在一次脚本里先只读核对每一条（含批内同 id 或同幂等键而接纳不同）会不会冲突或损坏，全部通过才逐条写入，脚本出错时一个键都没写。缺省实现返回 `UnsupportedBackend`，包装存储要转发给内层。

`TaskStore::unfinished_named(name, limit)` 是 `#[doc(hidden)]` 的内部方法，返回本 namespace 内声明名为 `name`（任意版本）、尚未结束的完整记录（含输入），至多 `limit` 条，runtime 不调用它。SQL 按 `name` 与 `state < 6` 过滤并按 id 排序；Redis/Valkey 先从声明普查里挑出同名声明，按 ready 集合分页取未结束的 id，凑满即停，再逐条读回记录，结果是近似快照。缺省实现返回 `UnsupportedBackend`，包装存储要转发给内层。facade 的 durable 订阅启动扫描经 `TaskService::unfinished_inputs` 用它读 `kxed.event.durable` 的在途记录，存储不支持时只扫死信。

`TaskStore::cancel_pending(targets, limit, retention, actor)` 取消至多 `limit`（1..=64）条属于 `targets` 声明、状态为 `Scheduled` 或 `Queued` 且不是图 child 的记录，每条写入与它的声明成对的取消结果，返回取消的 id 与上界之外是否还有，runtime 不调用它。状态在写入时重新核对：读出候选之后被领取的记录不动，图 child 由 root 的结算关闭；`Queued` 的图 root（交还租约后回到队列）照常取消，连带关闭它的 child。SQL 先无锁读出 `limit + 1` 个候选（排除 `kxed_task_graph_children` 里登记的 child），再逐条执行带 `state IN (0, 1)` 条件的取消；Redis/Valkey 与状态普查一样按 ready 集合分页挑候选，逐条在取消脚本里核对状态与 `parent`。缺省实现返回 `UnsupportedBackend`，包装存储要转发给内层。`TaskService::cancel_pending` 把名字与队列解析成声明后按页调用它，供 `task cancel --all` 使用。

`TaskService::requeue_dead` 先读死信，新记录沿用声明、输入、幂等键、指纹与优先级，attempt 从 0 开始，不带原截止时刻，审计创建者是调用方的当前操作者；旧 TaskId 此后读作 `Absent`。SQL 的死信行写入 `dead_unix_ms` 并由死信索引列出，Redis/Valkey 的键见 [REDIS.md](REDIS.md)。

## 优先级与队列

`TaskAdmission::priority` 随记录持久化，`claim` 在同一批声明内先返回高优先级，同级按 `due_unix_ms` 与 TaskId。自定义实现须保持这一顺序，否则 dispatcher 会先执行低优先级任务。队列分组只在进程内生效：dispatcher 为本进程消费的每个队列各发一次 `claim`，声明列表只含这个队列的类型，存储不保存队列名。

## 队列控制与互斥键

队列暂停、并发覆盖与应用维护状态是共享控制行，主键是 namespace 加 `(kind, name)`，经 `TaskStore::control_rows`、`put_control` 与 `delete_control` 读写。SQL 存在 `kxed_task_control`（`namespace`、`kind`、`name`、`state`、`until_unix_ms`、`payload`）；Redis/Valkey 的键见 [REDIS.md](REDIS.md)。`until_unix_ms` 按存储时钟写入，0 表示不过期，读取只返回未到期的行；到期的 SQL 行随 `prune` 删除，Redis 行在读取时删除。缺省实现没有共享控制面：`control_rows` 返回空，写入返回 `UnsupportedBackend`，包装存储要转发这三个方法。

| kind | name | state | payload |
| --- | --- | --- | --- |
| `QueuePause`（1） | 队列名 | 1 | 空 |
| `QueueConcurrency`（2） | 队列名 | 覆盖后的并发数 | 空 |
| `Maintenance`（3） | `app` | 0 | 维护参数的编码，由 `TaskService::maintenance` 解释 |

每个进程按 `storage_poll_interval` 读一次控制行并应用到本机队列计数器，写入方在写入后立即应用。暂停的队列不再领取、不再开始执行，已在执行的照常完成；读取失败时保持上一次应用的状态，存储不可用不会让暂停的队列恢复领取。

`TaskAdmission::exclusive` 随记录持久化。同一 namespace 内同键的记录同一时刻至多一条持有租约在执行：

| 后端 | 占用的落点 | 领取时的判定 |
| --- | --- | --- |
| SQL | `kxed_task_control` 里 kind 4、name 为键的一行，`payload` 是持有者 TaskId，`state` 是它的租约 generation，`until_unix_ms` 随租约续期 | 领取条件排除键被别的记录占用的候选；领到租约后逐条用一条条件 UPDATE（或首次 INSERT 后读回）取占用，没取到的 `Queue` 记录立即交还租约，`Skip` 记录放进 `ClaimedTasks::skipped` |
| Redis/Valkey | `:exclusive` Hash，field 是键，值记持有者与它的租约到期时刻 | 领取脚本在同一次执行里判定并写入占用，被占用的 `Queue` 候选留在 ready 集合里，`Skip` 候选写租约后放进 `skipped` |

占用随结算与交还删除，随续租延长；持有者崩溃或停止续租时占用在它的租约到期后让出，到期的占用 SQL 随终态记录的清理删除，Redis/Valkey 在读取控制行时删除。续租时占用已归别的记录（上一次续占用失败、占用先于租约到期后被同键记录取走）的，`renew` 返回 `false`，执行方按租约失效撤销。`claim` 不带 `skipped`，被跳过的记录在那里交还租约；dispatcher 用 `claim_rounds`，持 `skipped` 的租约把它们结算为 `Cancelled`，handler 不运行。SQL 的 `exclusive_key` 列没有索引：领取条件按控制表主键查占用，不按记录表的键查找。

## 唯一键

`TaskAdmission::unique` 是 `UniqueKey { digest, policy }`，`digest` 由 Task 名字与业务键派生，只在接纳时生效，读回的记录不带它。同一 namespace 内同键已有记录的状态码不大于 `UniqueKey::last_blocking_code()`（`UntilStarted` 为 1，`UntilFinished` 为 5）时，`admit` 返回那一条的 TaskId 而不写入；否则写入新记录并把键改指它。判定只看持有者记录此刻的状态，结算、取消、死信与清理都不回头改键。

| 后端 | 落点 | 判定 |
| --- | --- | --- |
| SQL | `kxed_task_control` 里 kind 5、name 为摘要十六进制的一行，`payload` 是最近接纳的持有者，`until_unix_ms` 为 0 | 带唯一键的接纳总在自己的事务里、不进 group commit：先 `INSERT .. ON CONFLICT DO NOTHING`，读回持有者，持有者仍挡住时返回它；否则以 `payload = 旧持有者` 为条件改指自己，再写记录，至多 4 轮。并发接纳在主键上排队，后到者读到先到者提交的持有者。持有者已结束或已回收的行随 `prune` 删除：终态记录清完积压的那一轮，沿主键顺序看至多 `limit` 行唯一键，删掉其中持有者不再挡住的，下一轮从上次停下的位置接着看，翻到末尾后从头再来；游标在进程内存里，重启后从头开始 |
| Redis/Valkey | `:unique` Hash，field 是摘要，值是持有者 TaskId | `admit` 脚本在同一次执行里读持有者记录并判定，写入新记录时改指它；`delete_task` 删除仍指向被回收记录的条目 |

`TaskService` 拿到与这次 `TaskAdmission::id` 不同的 TaskId 时就是同键的已有记录，`.await` 返回它的 handle。

## 限速与全局并发

`TaskClaim::limits` 是这次领取里声明了 `rate` 或 `global_concurrency` 的 `ClaimLimit { group, declarations, rate, global_concurrency }`，`group` 是声明主名的键，主名与别名记录共用一份限额，存储里以 `group` 的 16 位十六进制命名。领到租约才算开始执行：名额随租约续期，结算与交还时让出，持有者崩溃后在租约到期时让出；限速是固定窗口，窗口从这一窗第一次领取时按存储时钟算起。超限的记录不领取，保持 `Queued`、不改 due、不计 attempt。

| 后端 | 落点 | 判定 |
| --- | --- | --- |
| SQL | `kxed_task_control` 里 kind 6、name 为 `<group>#<序号>` 的名额行（与互斥占用同一套续期与交还），kind 7、name 为 `<group>` 的计数行（`state` 是本窗口已开始的条数，`until_unix_ms` 是窗口结束时刻） | 先用一条无锁读确认带限额的声明有候选，没有时这一轮不读名额行与计数行，空闲轮询的读次数与限额数无关；有候选时读余量（空闲名额与本窗口剩余次数的较小者），余量为 0 的声明这一轮不领，其余声明按各自余量单独领取；领到后逐条取名额，再以一条条件 UPDATE 计数，没取到的交还租约与已取的名额。取名额时已占序号放进哈希集合，挑空位是 O(名额数) 的内存比较，正常只写一行，只有并发领取者抢先时才再试下一个空位。到期的名额行与计数行随 `prune` 删除 |
| Redis/Valkey | `:slots:<group>` ZSET 以租约到期时刻为分数记持有者，`:rate:<group>` Hash 记 `until` 与 `count` 并随窗口结束过期 | 领取脚本扫一个声明的 ready 集合前先删掉到期名额、算出余量，余量为 0 时跳过这个声明；领到的记录在同一次脚本里登记名额与计数，记录的 `slots` 字段指回名额集合，续租时更新分数，结算与交还时删除 |

自定义存储不处理 `limits` 时限额不生效；包装存储转发 `TaskClaim` 原样即可。

## GraphStore 协议

`GraphStore` 保存 TaskService 图协调器的状态。`open_graph` 在有效 root 租约内冻结 mode、子任务声明、结果容量、图容量、并发上限和重排窗口。后续执行者读取原容量；mode、子任务声明或结果编码合同改变时返回 `IdempotencyConflict`。图归属同时包含 root TaskId 和 incarnation。

`append_graph_children` 在一次存储操作中原子写入一批普通 Task 记录、ordinal/key 关联和容量计数，`append_graph_child` 等同只含一个子任务的批次。一批最多 `GRAPH_APPEND_BATCH`（64）个子任务，输入与 key 合计不超过 `GRAPH_APPEND_BATCH_BYTES`（1 MiB），ordinal 在批内连续递增，key 与 TaskId 在批内互不相同；空批或违反这些条件返回 `InvalidRecord`。ordinal 从 0 连续递增；与已有记录相交的子任务必须与同 ordinal 的记录在 key、TaskId 与初始输入上完全相同，全部相同时返回 `Existing`，不再创建任务。新子任务只能是批次的连续后缀，且从图当前的已接纳数开始，写入后返回 `Inserted`。key 按 UTF-8 字节比较，大小写、尾部空格与 NUL 不会因数据库 collation 合并。不同输入、顺序或 key 返回冲突；`Fenced`、`Capacity`、`Sealed` 与冲突都拒绝整批，不留下本批任何 Task，也不消耗 ordinal。SQL 在一个事务内锁定 root、批量查询已有关联、用多行 INSERT 写入任务与关联并一次更新计数；Redis/Valkey 用一次 Lua 调用先校验整批再写入，因为脚本错误不会回滚已经执行的写命令。

`batch_progress(root)` 按 root TaskId 读批次进度，不要求租约：返回 `BatchProgress`（已接纳总数、是否封口、成功、失败与取消的子任务数），记录不存在或不是图 root 时返回 `None`。SQL 按子任务关联与记录状态分组计数：沿关联表主键前缀 `(namespace, root_id, root_incarnation)` 取这一批的关联，再按记录表主键逐条关联状态，每次读取是 O(已接纳子任务数) 的索引读，10 万个子任务的批次每读一次进度就聚合 10 万行，轮询进度的间隔按批次规模放宽；Redis/Valkey 在子任务结算时累加成功与失败数，取消数由已结束总数推出。缺省实现返回 `UnsupportedBackend`，包装存储要转发它。

`seal_graph` 校验已接纳总数并禁止新的子任务，封口之后仍允许相同子任务重放。`checkpoint_graph_map` 要求已经封口并匹配总数，将阶段推进为 `Waiting`；MapReduce 同时保存不超过 131072 字节的 mapper 完成态，Map 不保存 reducer 状态。重复检查点必须一致，不能把 `Reducing` 降回 `Waiting`。保存的是可重建的业务值，不是 Rust future 栈。

图操作的返回值在所有后端一致。`Ok(false)` 只表示 root 租约已失效，协调者据此放弃租约，由接手者按存储中的阶段继续。持有有效租约却违反阶段前提是调用方的协议错误，返回 `InvalidRecord`：未封口就 `checkpoint_graph_map`，mapper 状态与模式不符，Map 图、仍在 map 阶段或仍有未结束子任务时 `begin_graph_reduce`，以及结束条件未满足时提交成功终态。与已记录事实不一致的重放返回 `IdempotencyConflict`：`seal_graph` 或 `checkpoint_graph_map` 的总数与已接纳总数不同，Mapping 之后重复检查点的 mapper 状态不同。两类错误都不写入，协调者停止这条记录，不重试。

子任务使用普通 Task 租约和终态协议。`claim` 在同一存储原子操作中校验整张图的有效子租约数与最早未完成 ordinal，所有进程共享 `max_in_flight` 和 `reorder_window`。root 的暂时失联不阻止子任务执行；root 已结束后禁止领取其子任务。

所有子任务提交终态后，`begin_graph_reduce` 才能把 MapReduce 推进为 `Reducing`。`graph_children` 按 ordinal 分页，单页最多 64 条，读取不会消费结果。重启后的 reducer 可以从保存的 mapper 完成态和相同结果序列重新执行。`graph_progress` 返回图状态与终态子任务数；缺失记录或不连续的结果页返回 `CorruptRecord`。协调者每个轮询间隔对每个 root 调用一次 `graph_progress`，SQL 后端上它与 `graph_children` 在 REPEATABLE READ 只读事务里读取，同一快照内核对租约与 fence，不取 root 锁：被进度读取持有的 root 不会让领取者跳过整张图，进度读取也不排在领取事务之后。

图修改和读取均校验有效 root 租约。旧 owner 被 fencing 后，写入不会生效，读取不会交出可继续执行的状态。图根成功提交要求 mapper 检查点与全部子任务终态都已存在，MapReduce 还要求进入 `Reducing`。失败、取消或 deadline 终态会在事务中取消其未完成子任务，按子任务主键分批关闭，不扫描或锁住 namespace 内的其他记录。子任务结果仍保留到 root 不再需要它，随后与图状态一起有界回收。

## 持久图执行

持久 mapper 与 reducer 使用原有 `MapCtx`、`ReduceCtx` 和 handler 声明。子任务的 TaskId 从 root TaskId、root incarnation 和 ordinal 派生，重放仍指向同一条记录。mapper 检查点尚未提交时，恢复会重新调用 map；业务必须产生相同 ordinal、key 与输入序列。同一次 map 调用的重复 key 仍返回 `DuplicateKey`，恢复时不同的序列返回存储冲突并停止执行。`MapCtx::emit_children` 先在本机校验整批，再按 `GRAPH_APPEND_BATCH` 与字节预算分块调用 `append_graph_children`，每块一次存储往返；`emit_child` 是单个子任务的同一路径。某块失败时前面的块已经持久接纳，重放按相同序列重新提交会复用这些记录。`emit_child`、`emit_children` 与 `seal` 的存储写入在独立任务中完成：业务丢弃这些 future（例如用 `timeout` 包住 `emit_child`）时，已发出的写入仍会结束并推进 mapper 的已接纳计数，后续调用排在它之后，按提交后的状态继续。

mapper 成功且已 seal 后，MapReduce 把修改后的 Task 值编码为检查点。编码上限使用该 Task 的 `MAX_ENCODED_INPUT_BYTES`，超限以 `TaskFailure::MapperStateTooLarge { limit }` 结束。未 seal 返回 `MapNotSealed`。恢复到 `Waiting` 或 `Reducing` 时不再调用 map，reducer 从该检查点和按 ordinal 排列的完整子结果重新开始。读取子结果不删除持久记录。mapper、reducer 的外部副作用可能重复，不能把唯一终态提交理解为业务只执行一次。

图协调器和 Normal child 分开领取。协调器数量不超过 `result_items`，领取前按 Task 输入与结果声明、子任务声明、最大 key 集合和单条子结果读取预算预留 `map_total_bytes`。预算不足时保留任务在数据库队列中，不先领取再等待内存。声明不能装入配置容量时，实例和 Cron 准入返回 `TooLarge`。领取时的预留按本机 `per_root_children` 计算；旧图冻结的 `max_children` 更大时，接管进程在打开图后按冻结容量从 `map_total_bytes` 补足预留。池暂时占满时隔一个存储轮询间隔放回 root，由有余量的进程接手，本机执行器继续运行。冻结容量所需预留超过本机 `map_total_bytes` 时，本机任何时候都容纳不下：进程写一条带 `task_id`、所需字节与 `map_total_bytes` 的 warn，释放领取时的预留，持有 root 一个 `storage_lease_duration` 后再放回，避免与本机领取反复开写事务；drain 开始时这两种等待都立即结束并放回 root。集群所有进程都下调了容量时 root 会一直如此轮转，直到设置了 deadline 的任务按 `DeadlineExceeded` 结束，或调高某个进程的 `map_total_bytes`。

Map 汇总和 Reduce 按 ordinal 读取最多 64 条子结果。预取先从同一个 `map_total_bytes` 池申请额外页面预算，覆盖输入信封、结果和记录开销；可用预算不足时缩小页面，池已满时使用基础预算逐条读取。消费完页面或结束执行时释放预取预算，不等待额外内存而阻塞其他 root。页面进入本机缓冲后，每次交付仍检查本地租约有效性；最终结果提交继续由存储端 fencing 决定。

图协调器不占用 Normal ready/result 槽。只有 mapper 与 reducer 正在执行时占用 `concurrency`，等待子任务时释放执行槽；Normal handler 使用相同执行限流。因而 `concurrency = ready_items = result_items = 1` 仍能完成包含多个子任务的图。持久模式的提交不要求本机具备 scheduling 资格；只有具备该资格的进程领取图根，所有执行者按共享图配额领取子任务。

图存储请求遇到暂时不可用或提交结果未知时，在有效租约内重试相同操作，不把存储故障交给 mapper 当作业务失败。租约撤销停止业务 future；非暂时存储错误只停止这个 root，按上文的 `record` 规则持有租约到期。TaskService 输入信封和 Cron 模板采用格式 2，显式保存 mode；不支持的信封格式或不匹配的注册 mode 会被拒绝。

## 事务内接纳

`SqlTaskStore::admit_within(&connection, admission)` 在调用方的 sea-orm 连接或事务里执行与 `admit` 相同的插入与幂等比对，提交权在调用方。表名不带库与 schema 限定，插入落在调用方连接自己解析到的那张表上，所以写入前先比较一次[库身份](../../docs/GLOSSARY.md#db-identity)，与账户表的 `delete_user_within` 同一比法。

库身份的取法：PostgreSQL 取 `current_database()`、`pg_control_system()` 的 `system_identifier` 与 `to_regclass('kxed_task_records')` 的 OID（按连接的 search_path 解析），MySQL 取 `@@server_uuid` 与 `DATABASE()`，TiDB 的 `server_uuid` 是固定全零值，改取 `DATABASE()` 与 `information_schema.TABLES` 里集群内唯一的 `TIDB_TABLE_ID`，SQLite 取 `pragma_database_list` 里主库的文件路径；一侧取不到身份（MySQL 连接没选库）按别的库拒绝，只有两侧都是内存 SQLite 时不比对、只靠错误码判定。本 store 一侧在健康检查（`connect` 建表之后、注入的存储在 start 时）取一次并缓存，MySQL 协议的连接这时多查一次 `VERSION()` 区分 TiDB；调用方一侧每次接纳多一条查询；同一次 `emit(..).within(..)` 的全部投递记录写进同一个事务，只在第一条前查询一次。

连接的后端与本 store 不同、库身份不同（另一个库里残留同名 Task 表时插入本会成功，也在这里拦下），或语句在调用方连接上因缺表、缺 schema、无权限被拒（SQLite 码 1，SQLSTATE 类 `42` 与 `3F000`）时返回 `TransactionWrongDatabase`：连接不在本 store 的库上，语句确定没有执行；业务连接与 store 都固定连在同一台服务器时，重试也不会成功。

PostgreSQL 的 `system_identifier` 与 MySQL 的 `@@server_uuid` 区分服务器，另一台服务器上的同名库按别的库拒绝。所以事务内接纳要求业务事务与 Task 表固定连在同一台 MySQL 服务器上：`database.url` 经代理（ProxySQL、HAProxy 前置的 Galera 或 PXC、组复制多主）按连接分发到多台服务器时，事务落在与缓存身份不同的节点就返回 `TransactionWrongDatabase`，结果随连接分配随机出现，改为直连同一台主库。PostgreSQL 流复制的各节点共用同一个 `system_identifier`，连接角色被收回 `pg_control_system()` 的执行权限（缺省对所有角色开放）时取不到身份，store 一侧的健康检查随之失败。TiDB 没有可查的集群标识：两个 TiDB 集群上同名的库按同样迁移顺序建了 Task 表时 `TIDB_TABLE_ID` 可能相同，两边身份一致，接纳写进调用方连接所在的那个集群，没有进程领取。这种情况由部署保证：业务库连接与 `tasks.storage.url` 指向同一个集群。内存 SQLite 没有文件路径，只按被拒语句的错误码判定。身份查询让接纳在调用方事务里先读后写，SQLite 上 deferred 事务因此可能在升级写锁时 BUSY，调用方用 `BeginWrite::begin_write` 以 IMMEDIATE 开始事务。

其余语句失败（断连、传输错误、锁等待与死锁）报 `Unavailable`，不报 `CommitUnknown`，因为调用方的提交或回滚才决定结局。调用方给出幂等键时（`.key(..)`，含 `emit(..).key(..).within(..)`），同一事务里可能重复提交同一键，所以每条记录先在事务内读回同键的已有行，读到就不再插入，避免唯一索引冲突让 PostgreSQL 中止调用方的事务；不带 `.key` 的 `emit(..).within(..)` 的幂等键由新事件 id 派生，库里不存在同键记录，跳过这次读。

事务内的语句数因此是：库身份查询 1 条，加上每条记录 1 条插入，调用方给出幂等键时每条再多 1 条预读。插入撞上已有的 id 或幂等键时才按[接纳与幂等](#接纳与幂等)的形状清理过期记录、再插入并读回。

MySQL 调用方事务默认 REPEATABLE READ，按不存在的键清理会取间隙锁并持有到提交，所以常见路径上不做清理：新记录的插入只取插入意向锁，不同调用方事务的并发接纳互不等待。撞键之后的清理仍会取间隙锁，同一 id 或同一幂等键在两个调用方事务里并发接纳时可能死锁；InnoDB 回滚其中一方的整个事务，接纳返回 `Unavailable`，应用重做整个事务。

`ctx.submit(task).within(&txn)` 在它之上做与 `submit` 相同的声明、trigger、options 校验与有界编码，见 [README](README.md#事务内提交)。namespace 由 store 决定。

## 支持与已测版本

| 后端 | 已测版本 | 最低版本与依据 |
| --- | --- | --- |
| SQLite | 3.51.3（`libsqlite3-sys` 0.37 内置编译，不用系统库） | 随二进制内置，不另设下限 |
| PostgreSQL | 18.6（根 `compose.yaml`） | 迁移读 `pg_stat_progress_create_index`（12 起）；`SKIP LOCKED` 与 `ON CONFLICT DO NOTHING` 要求 9.5 起；`client_connection_check_interval` 是 14 起的可选项。12 至 17 未实测，UNKNOWN |
| MySQL | 8.4.11（根 `compose.yaml`） | 领取用 `FOR UPDATE SKIP LOCKED` 与 `NOWAIT`，要求 8.0.1 起；8.0 未实测，UNKNOWN |
| TiDB | v8.5.8（根 `compose.yaml`） | 要求悲观事务模式，会话设置 `tidb_idle_transaction_timeout`；更早版本未实测，UNKNOWN |
| Redis | 8.10.1（根 `compose.yaml`） | 依赖 Lua `cjson` 与 `TIME`、`INFO` 的 `redis_mode` 字段；7.x 及更早未实测，UNKNOWN |
| Valkey | 9.0.4（根 `compose.yaml`）；db-outage 记录另测 8.1.10 | 同 Redis；8.0 及更早未实测，UNKNOWN |

表中未实测的版本区间登记在 [已知问题](../../docs/KNOWN-ISSUES.md#backend-version-floor)。

## 启动格式扫描耗时

`health` 的格式扫描在 SQLite 与 PostgreSQL 上走只收录旧格式记录的部分索引，正常时不读记录行，耗时与表大小无关。MySQL 与 TiDB 没有部分索引，扫描读完本 namespace 的全部记录，耗时随行数线性增长。

下表是本机实测：单个 namespace 的 `kxed_task_records`，表已建好，`connect` 只读目录再做健康检查。每格是 3 次中的最小值到最大值。

| 行数 | MySQL 8.4 `connect` | MySQL `health` | TiDB v8.5 `connect` | TiDB `health` |
| --- | --- | --- | --- | --- |
| 10 万 | 91 至 123ms | 78 至 114ms | 56 至 63ms | 43 至 45ms |
| 100 万 | 0.92 至 1.03s | 0.90 至 0.99s | 0.57 至 0.81s | 0.49 至 0.60s |

环境：macOS 27.0、Apple M5 Max、OrbStack，根 `compose.yaml` 的 `kxed-test-mysql` 与 `kxed-test-tidb`（单进程 unistore），数据库与进程同机，没有网络往返。生产库的磁盘与缓冲池命中率不同，按这个斜率估算时留出余量：MySQL 约每百万行 1s，TiDB 约每百万行 0.6s。

按行数选 `tasks.storage.startup_timeout`：

| 本 namespace 行数 | MySQL 估算 | 建议 `startup_timeout` |
| --- | --- | --- |
| 100 万以内 | 1s 以内 | 默认 10s |
| 500 万 | 约 5s | 默认 10s，恰为两倍 |
| 1000 万 | 约 10s | 30s |
| 5000 万 | 约 50s | 120s |

`startup_timeout` 不低于预期扫描时间的两倍。它只约束 Task 存储这一步，进程在全部 Plugin start 完成后才应答 `/healthz`。Kubernetes `startupProbe` 的 `failureThreshold × periodSeconds` 必须大于各启动步骤 `startup_timeout` 之和，见 [deploy/k8s/README.md](../../deploy/k8s/README.md)：参考部署给 60 秒，三项默认各 10 秒合计 30 秒，覆盖 500 万行以内的表；调大 `tasks.storage.startup_timeout` 时同步调大 `failureThreshold`，否则 kubelet 在扫描完成前重启容器。

## 降级与回退

新版本在已有表上追加的四个整数列有默认值，旧 binary 不读也不写它们：旧进程写检查点时不更新 `cp_*`，新进程按代次比较，换租约后重新计，混跑期间旧进程的检查点不受倒退保护，`unexplained` 计数也只由新进程累加。结果信封新增的 `FailedNotExecuted`、`FailedIndeterminate` 与 `FailedUnreadable` 变体追加在尾部，旧 binary 读到这三种结果时解码失败，按 `ResultReadError::Codec` 返回；回退前应等这类终态过了 `result_ttl`。`dead_unix_ms` 与 `priority` 两列同样有默认值；旧 binary 领取时不看 `priority`，读到状态码 11 的死信记录按 `CorruptRecord` 处理，回退前应清理死信（`purge_dead` 后等宽限期回收）。`exclusive_key` 与 `exclusive_mode` 两列和 `kxed_task_control` 表只由新 binary 读写：混跑期间旧进程照常领取带互斥键的记录，不查也不取占用，同键的记录可能在旧进程上与新进程并行执行，队列暂停与并发覆盖也只在新进程上生效；依赖互斥的提交等全部进程升级后再用。回退时旧 binary 不认识这两列与控制表，记录照常领取，控制表留着无害。记录格式 `format_version` 没有变化；将来升级格式时，旧 binary 的健康检查对新格式返回 `CorruptRecord` 并拒绝启动，回退窗口以新格式记录全部回收为界。

## 备份与恢复

需要一起备份的表是 `kxed_task_records`、`kxed_cron_schedules`、`kxed_cron_occurrences`、`kxed_task_graphs`、`kxed_task_graph_children` 与 `kxed_task_control`，必须取同一时刻的一致快照，否则图关联与子任务记录可能互相缺失，健康检查或领取会按 `CorruptRecord` 隔离。恢复后租约按数据库时钟判断：快照里仍持有租约的记录在租期到期后由任一进程接管，按接管计一次 attempt；`due` 已过的 Scheduled 记录与 Cron 积压在恢复后立即领取，Cron 积压按计划的 misfire 策略补跑、合并或跳过，每轮推进量受 `cron_catch_up_limit` 约束。恢复把检查点退回到快照时刻，快照之后已经执行过的 attempt 会再执行一次，外部副作用仍须幂等。Redis/Valkey 用 AOF 或 RDB 恢复，同样只保证恢复到的那一刻的一致性，见 [REDIS.md](REDIS.md)。

## 扩容预期

共享数据源的 N=1/2/4/8/10 吞吐最近一次记录在 [2026-10-07 AWS 记录](../../docs/verification/2026-10-07-aws-e386.md#共享数据源的-task)（`e3868034`，已含 MySQL group commit）：N=10 相对 N=1，Normal 在 PostgreSQL 为 5.97 倍、MySQL 5.44 倍、Redis 8.49 倍、Valkey 8.68 倍；MapReduce 在 PostgreSQL 为 4.82 倍、Redis 7.88 倍、Valkey 8.00 倍，MySQL 只有 1.93 倍（N=4 为 1.51 倍）。MySQL MapReduce 的扩容比 group commit 之前的 `cb9cede9`（N=10 约 2.5 倍）更差，原因与规避方法见 [已知问题](../../docs/KNOWN-ISSUES.md) 的 `task-mysql-group-commit-throughput`。倍率只代表所标 revision，规划容量时以在自己的数据源上实测为准。

## 验证

`cargo test --locked -p kxed-task --all-features --test storage_sql` 默认对临时 SQLite 文件执行相同的公开协议测试。测试覆盖独立连接竞争、重连读取、幂等冲突、过期接管、旧租约拒绝、取消与完成竞争、保留回收、声明过滤、namespace 隔离和错误脱敏。

设置 `KXED_TEST_TASK_DATABASE_URL` 后，同一组测试连接指定的专用 PostgreSQL 或 MySQL 测试库；本机测试库由仓库根 `compose.yaml` 提供，变量由 `cargo xtask services env --sql <pg|mysql>` 生成，见 [贡献指南](../../CONTRIBUTING.md#本地测试服务)。每个测试使用独立 namespace。TaskService 测试覆盖重试进度、启动屏障、跨实例取消、结果提交确认和 drain；Unix 下启动独立测试进程，验证 SIGKILL 接管、SIGSTOP 恢复时的旧租约保护，以及多个进程自动领取同一数据库中的任务。Fabric 网络分区由 `cargo xtask reliability` 的 `task-partition` 步验证：三个进程共享一个数据源，切断进程 2 与其余进程之间的 Fabric 后提交 Normal 与 MapReduce，docker 放置下各 512 个 Task 全部完成、结果校验一致、恢复后 Fabric 重新汇合，见 [2026-10-04 Linux 记录](../../docs/verification/2026-10-04-65070a3a-linux.md)。同一步还运行数据源分区（T-DS，判据见 [RELIABILITY](../../docs/RELIABILITY.md#t-ds-task-数据源分区)）：只切断一个进程与数据源之间的 TCP，验证接管前旧 handler 已撤销、每个 TaskId 只有一次已提交的外部副作用，以及恢复后终态不变。两种分区在 PostgreSQL、MySQL、TiDB、Redis 与 Valkey 上都 PASS，见 [f81f68ee 记录](../../docs/verification/2026-10-13-f81f68ee-r49-r2.md)。多机 ssh 放置下的分区没有运行记录，为 UNKNOWN，登记与解除条件见 [已知问题](../../docs/KNOWN-ISSUES.md#task-partition-ssh)。

Redis/Valkey 独立后端测试使用 `cargo test --locked -p kxed-task --features storage-redis --test storage_redis -- --include-ignored --test-threads=1 --skip process::worker_entry`，设置专用 `KXED_TEST_TASK_REDIS_URL` 和可重启的 `KXED_TEST_TASK_REDIS_CONTAINER`；本机由根 `compose.yaml` 的 `task` profile 提供 `kxed-task-test-redis` 与 `kxed-task-test-valkey`，每轮重建，变量由 `cargo xtask services env --kv <redis|valkey>` 生成。测试包含 Task/Cron/Graph 协议、SIGKILL/SIGSTOP 接管和 AOF 重启；详细运行要求见 [Redis/Valkey Task 存储](REDIS.md)。

只在真实数据库上有意义的用例（行锁、会话等待上限、连接池耗尽、PostgreSQL 并发建索引、MySQL 锁等待上限）标为 `#[ignore]`，默认 SQLite 运行里计为 ignored，不再以打印 SKIP 后返回的方式计为通过；这些用例在变量缺失或落到 SQLite 时直接失败，只适用于部分后端的用例在其他后端上同样 panic，由 `services rounds` 按后端排除。

持久化改动分别对专用 PostgreSQL 与 MySQL 测试库执行 `cargo nextest run --profile sql --locked -p kxed-task --all-features --run-ignored all --lib --test storage_sql -E '(binary(storage_sql) & !test(/^paused::/) & !test(/^server_clock::/) & !test(/^faults::blackholed::/) & !test(=process::worker::worker_entry)) | (kind(lib) & test(/^storage::sql::transaction::tests::/))'`，同时覆盖服务端回收失联客户端事务锁的行为。两种后端分别报告结果，一种失败仍要运行另一种。

统一入口是 `cargo xtask services rounds --sql <pg|mysql> --only task-sql`，它另外按后端排除只适用于其他后端的用例；存储时钟跳变与连接回池黑洞各自成轮（`task-sql-clock`、`task-sql-blackhole`），见上文「连接回池」与租约一节。

冻结测试另外设置可暂停的专用容器 `KXED_TEST_TASK_DATABASE_CONTAINER`（名字以 `kxed-` 开头，本机是 `kxed-test-pg` 或 `kxed-test-mysql`，`services env` 随 `--sql` 一并输出），再单独执行 `cargo test --locked -p kxed-task --all-features --test storage_sql paused:: -- --include-ignored`；Redis/Valkey 的同名用例随上面的串行命令运行。用例在冻结期间用短期限取消 BEGIN、读取和批量查询，恢复后要求受冲击的连接池读回另一连接池新提交的记录。sqlx 在 BEGIN 回复前被取消时不计事务深度，所以 SQL 存储在独立任务中开启事务，否则连接会带着服务器端事务回池：MySQL 之后的读停在旧快照，写不提交；冻结超过 `connect_timeout` 时独立任务放弃 BEGIN，连接由回池探测关闭或清理。设置 `KXED_TEST_TASK_DATABASE_URL` 指向 PostgreSQL 时，单元测试 `postgres_released_connection_never_carries_an_uncounted_transaction` 验证回池探测关闭带着事务的连接。冻结会让同库其他用例超时，不与完整测试并行运行。

共享数据源的 N=1/2/4/8/10 完成吞吐和资源验证由 `benchmark/` 中的 `kxed-task-orchestrator` 承担。

远端执行测试覆盖终态租约重放、同一 owner 下的旧 attempt、缺少共享存储、取消不合作 handler、协调端退出后的恢复，以及远端执行进程 SIGSTOP 后的过期租约保护。满额 wire 测试同时填满声明名、上下文、幂等 key、亲和 key、审计操作者与租约，验证完整请求仍符合 frame 上限；版本 `1` 帧解码为没有操作者的请求。

Cron 测试覆盖独立连接并发注册与触发、事务中途失败回滚、取消重建后的旧代次拒绝、提交确认丢失、分页与有界清理、重启补跑和 Plugin 启动屏障。独立进程测试验证 Cron executor 的 SIGKILL 恢复、调度进程 SIGSTOP 期间由其他进程触发，以及多个进程竞争计划并分担生成的任务。旧记录认领由交错模型测试覆盖：两个 TaskService 或一个 TaskService 与一个按扫描结果推进游标的调度方，在同一旧记录上执行认领、取消、重建与推进，测试在每次存储调用前暂停并穷举两方全部可达交错，要求每次结果都能按上文状态机线性化，且无重复 occurrence、无丢失积压、取消结局正确。SQL 与 Redis/Valkey 运行同一模型。

审计列测试覆盖各写入路径写下的 `created_*`、`updated_*`、`deleted_*` 与读回的操作者，BigInt、UUID、VARCHAR 三种 id 类型，旧表补列后存量行读回 `Actor::system()`，类型不符时返回 `SchemaMismatch` 且不执行 DDL，三个改名前的列逐个改回旧名后启动返回 `SchemaMismatch`、error 日志点名表与旧列且现名列没有被补上，以及无法转换的 subject 返回 `InvalidRecord`。补列时 ALTER 失败的三种处理（无迁移锁且列已存在、无迁移锁且列仍缺失、持有迁移锁）由 `--lib` 单元测试在临时 SQLite 文件上验证，迁移锁分支用只替换迁移锁的 SQLite 驱动构造。改动表结构的用例在独立的 SQLite 文件、PostgreSQL schema 或 MySQL database 中运行，测试账户需要 `CREATE SCHEMA` 或 `CREATE DATABASE` 权限。

GraphStore 测试覆盖封口后重放、输入冲突、按字节比较 key、准入容量、跨连接共享并发配额、候选截断前的重排窗口筛选、阶段与 mapper 完成态恢复、旧租约拒绝、root 与子任务原子结束、分页完整性、TaskId 复用和有界回收。TaskService 测试覆盖单槽执行、单数据库连接下多个图的持续执行、延时与 Cron 图、检查点确认丢失、取消、deadline、内存预留，以及无法提交的记录只停止自身、租约到期后重试一次。独立进程验证 mapper 在 seal 前后被 SIGKILL、reducer 读取部分结果后被 SIGKILL、mapper/reducer 在 SIGSTOP 后接管与旧 owner 恢复，以及新增进程分担图内子任务。

实现依据：[SeaORM raw SQL](https://www.sea-ql.org/SeaORM/docs/basic-crud/raw-sql/)、[SeaORM 事务使用](https://github.com/SeaQL/sea-orm/blob/master/sea-orm-migration/src/migrator/exec.rs)、[SeaQuery 查询构建](https://github.com/SeaQL/sea-query/blob/master/README.md)、[PostgreSQL 数据库时间](https://www.postgresql.org/docs/18/functions-datetime.html)。SQLite 文件访问边界依据：[SQLite WAL](https://www.sqlite.org/wal.html)。
