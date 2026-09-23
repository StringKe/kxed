# Task 存储协议

`kxed_task::storage::TaskStore` 拥有持久任务记录的接纳、幂等、租约、终态和回收协议，并继承 `CronStore` 的计划协议与 `GraphStore` 的 Map/MapReduce 图协议。三者使用同一个事务存储。`SqlTaskStore` 使用 SeaORM 连接应用选择的数据源，支持 SQLite、PostgreSQL 和 MySQL。数据源选择与进程数量无关；共享工作的进程连接同一个数据库并使用同一个 namespace。

`TaskPlugin::with_storage(Arc<dyn TaskStore>)` 和 `TaskService::with_storage(settings, app_state, store).await` 为 `Normal`、`Map`、`MapReduce` 接通持久执行。`submit`、`submit_at`、`submit_after`、`lookup` 和 `TaskHandle` 使用相同 API。安装存储的进程按本机并发容量自动领取已注册声明的任务，共享相同数据库与 namespace 的新进程自动参与执行。

`TaskService::new` 和 facade 默认 assembly 使用进程内队列。持久模式支持三种 Task mode 的 Now、At、After、Cron、查询和取消，Normal handler 与图内 Normal child 使用同一重试执行路径。一次性任务的 linked `CancellationToken` 返回 `StorageUnsupported`；Cron 保持拒绝 linked cancellation 的选项约束。

## TaskService 接入

应用先准备 SeaORM 连接与 schema，再把存储注入唯一的 `TaskPlugin`。不增加第二个 TaskPlugin。连接池必须保留到 TaskPlugin 完成 drain 和 shutdown。

```rust
use kxed_task::{TaskPlugin, TaskSettings};
use kxed_task::storage::SqlTaskStore;
use std::sync::Arc;

fn tasks(database: sea_orm::DatabaseConnection) -> Result<TaskPlugin, kxed_task::storage::TaskStoreError> {
    let store = Arc::new(SqlTaskStore::new(database, "backend")?);
    Ok(TaskPlugin::new(TaskSettings::default()).with_storage(store))
}
```

TaskPlugin 在 start 检查存储健康，在整个 Plugin 图激活后才领取恢复任务。readiness 失败不会提前执行数据库里的业务。独立 `TaskService::with_storage` 创建后立即可执行，应用应在业务服务准备好之后调用。

公开句柄只返回数据库确认的状态和结果。接纳确认丢失返回 `TaskSubmitError::Storage(CommitUnknown(id))`，调用方可按 id 查询；有幂等键时也可重提同一个请求。存储调用失败进入各控制 API 的 `Storage` 错误，不把未知状态表示为 `NotFound`、成功或业务失败。结果确认前，drain 继续等待持久化执行者。关闭服务会停止本次执行，未提交终态的记录保留给后续进程恢复，不因停机写成业务取消。

重试检查点保存下一次 attempt 和绝对到期时间。相对总执行时限在首次接纳时冻结，恢复不重新计算。进程在提交检查点前失效时，同一次 attempt 可能再次执行；外部副作用仍须幂等。SIGSTOP 恢复后的本地业务 future 每次 poll 前校验租约，但框架不能抢占已进入的同步 poll，也不能撤销已经发出的外部请求。

`storage_lease_duration` 默认 30s，范围 1ms 到 24h，至少为 `control_deadline` 的三倍。`storage_poll_interval` 默认 100ms，大于 0 且不超过租期的三分之一。facade typed 配置键为 `tasks.storage.lease_duration` 和 `tasks.storage.poll_interval`。续租从请求发送前计时，响应耗时不会延长本地可执行窗口。

每个进程持有的 Normal 执行记录数不超过 `running_concurrency`、`ready_items` 和 `result_items` 的最小值。领取每批最多 64 条，每条输入信封最多 131072 字节；恢复进入现有 ready、result 容量池。已完成结果在数据库确认后释放本机容量。数据库中待执行记录的容量由数据源配额约束，`ready_items` 不限制数据库里的待执行总数。共享工作的执行进程应配置足够的输入与结果容量。

ready、running、result 指标描述本机容量。started、terminal 和耗时指标描述本次领取后的本机执行；租约失效可产生本机取消计数，数据库任务仍由其他进程接管。数据库积压量和已确认完成量应从持久记录统计，不能直接用这些本机指标代替。

后台存储失败按固定 operation 标签进入 `kxed_task_storage_errors_total`，包含 claim、renew、checkpoint、finish、inspect、release、prune、cron 和 graph。瞬时错误不会被当成业务终态，格式损坏导致执行器退出并通过 Plugin supervisor 报告失败。指标不包含 TaskId、输入、结果或连接串。

## 持久 Cron

`schedule_cron` 持久保存具体 Task 实例、UTC 表达式和执行选项，返回 `CronHandle<T>`。`lookup_schedule::<T>(id).await` 在内存模式和持久模式下都是异步入口；持久模式直接读取数据库，重启后无需先在本机重新注册同一计划。句柄的 `cancel` 和 `occurrences` 可由任意连接相同存储的进程调用。

`CronScheduleId` 按声明、版本、规范化表达式、输入和选项派生。同内容重复注册返回已有代次，不重置游标。取消后重建使用相同 id 和新的随机 incarnation；旧句柄、旧扫描结果和迟到取消不能修改新代次。每个 occurrence 的 TaskId 从计划 id、incarnation 和 UTC scheduled instant 稳定派生。

数据库时钟决定首次触发和到期扫描。具备 `scheduling_enabled` 的进程在 Plugin 图激活后自动扫描已注册声明的计划。每轮最多扫描 `cron_scan_limit` 条计划，每条最多补跑 `cron_catch_up_limit` 个到期 occurrence；尚未补跑的部分保留在游标中。进程全部停止后再启动，也从最后一次已提交的游标继续。每个 occurrence 的相对执行时限在本次持久接纳时冻结，不从错过的 scheduled instant 扣除超时。

`advance_cron` 在同一事务中检查计划代次与预期游标，推进游标、写 occurrence 关联并接纳 Task。任一写入失败都会回滚，多个调度进程竞争同一游标只有一个成功。调度事务不依赖 HRW、节点选主或长期计划租约；生成的 Task 按普通持久任务的租约协议执行。唯一 occurrence 不等于 handler 副作用只执行一次。

注册或事务提交确认丢失返回 `CronCommitUnknown(CronScheduleId)`。调用方按计划 id 查询或重试相同注册；后台按数据库游标继续，不能因为没收到确认就重新创建已接纳的 Task。`CronScheduleError`、`CronLookupError`、`CronControlError` 和 `CronReadError` 的 `Storage` 分支保留存储错误。

取消与触发争夺同一计划行。取消提交后，后续事务不能再创建该代次的 occurrence；已经提交的 Task 保持自己的执行、取消和结果生命周期。drain 停止新的 Cron 扫描并等待已开始的存储操作；shutdown 保留计划供其他进程或后续启动继续调度。

计划取消或表达式耗尽后，计划记录按 `result_ttl` 保留。`occurrences` 按 UTC scheduled instant 分页，单页最多 32 条，只列出对应代次中仍处于任务保留期内的记录。TaskId 被底层调用方复用时，关联中的 Task incarnation 防止把新任务列为旧 occurrence。

持久模式允许在尚无调度进程时注册计划；数据库确认接纳不表示已有可用执行者。模板、积压 occurrence 与结果总量由数据源配额约束，`cron_schedules` 和 `cron_occurrences` 是内存模式的容量。持久调度的单轮内存和扫描量有界，新增执行进程会自动领取已生成的任务。

## 连接与 schema

选择 `storage-sqlite`、`storage-postgres` 或 `storage-mysql` feature。它们均包含 `storage-sql`，后者提供 SQL adapter；应用也可以复用已有 SeaORM 连接和驱动 feature，不依赖 `kxed-plugin-seaorm`。

部署前调用 `SqlTaskStore::migrate(&database).await` 建立 `kxed_task_records`、`kxed_cron_schedules`、`kxed_cron_occurrences`、`kxed_task_graphs`、`kxed_task_graph_children` 及其索引。迁移由一个部署入口执行，不由每个 worker 竞争执行。迁移不删除已有数据，不修改已有表结构。应用使用 `SqlTaskStore::new(database, namespace)` 构造存储，然后调用 `health().await` 检查数据库时钟、表访问和记录格式。

namespace 长度为 1 到 128 字节，只允许 ASCII 字母、数字、`.`、`_`、`-`，比较区分大小写。namespace 隔离记录、TaskId 和幂等键，不替代业务权限或数据库账户权限。独立测试、应用和环境使用不同 namespace。SQLite 文件由调用方选择；跨主机共享使用支持该访问方式的数据源，不把 SQLite WAL 文件放在网络文件系统上。

## 接纳与幂等

`admit` 接收 TaskId、声明 identity/version/kind、编码输入、到期时间和 frozen-options fingerprint，返回存储确认的 TaskId。TaskId 和幂等键在 namespace 内唯一。没有幂等键时，各个 TaskId 对应独立记录。

幂等键是 32 字节摘要。调用方先把业务键与声明 identity 纳入摘要，避免不同声明共享业务字符串时互相冲突。相同键、声明和 fingerprint 返回原 TaskId；内容不一致返回 `IdempotencyConflict`。fingerprint 由调用方对输入和冻结的执行选项计算。存储不解释业务 payload，也不替调用方推断等价选项。

接纳写入与后续确认之间可能发生连接中断。`CommitUnknown(TaskId)` 表示无法确定提交结果，不能当成未接纳。调用方保留该 TaskId，以相同声明、fingerprint 和幂等键重试。数据库错误不包含连接串、SQL、输入、结果或底层错误文本。

初始状态为 `Queued` 或 `Scheduled`。输入与结果分别最多 131072 字节。声明 kind 必须大于 31，version 大于 0，identity 为不含空白或 NUL 的 ASCII 字符串，长度不超过 256 字节。

## 租约与执行权

`claim` 只选择到期且租约空闲或过期的记录，并按调用方支持的声明过滤。未知声明和被图容量或重排窗口阻塞的子任务不会占用批次名额。单次请求包含 1 到 4096 个声明，最多返回 64 条记录。候选记录按到期时间、TaskId 排序；领取时在事务内复查图配额，并发竞争可能使返回数量小于请求上限。

每次成功取得租约都递增 generation。续租、释放和完成提交同时比较 TaskId、incarnation、owner、generation、非终态和有效期。每次新建记录生成独立的 incarnation，防止终态清理后相同 TaskId 和 owner 使历史租约重新生效。相同 owner 重新接管也不能复用旧 generation。旧 owner 在租约过期后不能续租或提交结果，即使还没有其他进程接管。

`checkpoint` 在有效租约下原子保存编码输入、下一次到期时间和非终态，不能改写声明、fingerprint 或提交终态。`inspect` 读取声明、状态、结果和租约，不加载输入信封。排队与等待重试的记录也可持有有效租约。

租约有效期为 1 毫秒到 24 小时。有效期判断使用数据库时间，PostgreSQL 使用 `clock_timestamp()`。SQL 语句不把进程本机时间用于租约有效性判断。

调用方必须持续续租，在无法确认有效租约时停止该次执行，并在正常交接时调用 `release`。租约超时允许其他执行者接管；返回 `false` 表示调用方已经没有修改该记录的权限。存储原子条件写保护终态，不保证外部副作用只发生一次；业务使用稳定业务键、事务或外部系统的幂等能力处理重复执行。

## 终态、取消与保留

`finish` 只接受终态和编码结果。结果、状态、租约释放与保留期限在同一事务中提交。完成与取消并发时只有一个终态生效，后续写入不能覆盖它。图根任务结束时，同一事务关闭尚未结束的子任务，使用 `GraphDefinition::cancelled_child_result` 保存的子任务结果编码。

`cancel` 对仍在执行或排队的记录提交 `Cancelled`，使租约失效。调用方据此停止 handler；存储不持有业务 future。对已有终态再次取消只返回当前状态，保留原结果。

保留期限从终态提交的数据库时间开始。普通任务到期后 `get` 和 `inspect` 返回 `None`，幂等键可以重新使用。图内子任务还受 root 保留期保护：root 非终态或仍在保留期内时，子任务结果不会提前消失。`prune` 的一次预算由过期 Task、occurrence 关联、过期计划、图关联与图状态共同使用，总删除数最多 64 行。图关联回收后才能删除对应子任务记录，旧 incarnation 不会关联到复用 TaskId 的新记录。持久 TaskService 自动分批回收，直接使用存储协议的调用方自行定期运行 `prune`。

schema 的记录格式为 `format_version = 1`。未知版本、非法声明、非法状态或租约关系返回 `CorruptRecord`，不按当前格式猜测解释。输入和结果是调用方拥有的编码信封，其版本验证也由调用方负责。

## GraphStore 协议

`GraphStore` 保存 TaskService 图协调器的状态。`open_graph` 在有效 root 租约内冻结 mode、子任务声明、结果容量、图容量、并发上限和重排窗口。后续执行者读取原容量；mode、子任务声明或结果编码合同改变时返回 `IdempotencyConflict`。图归属同时包含 root TaskId 和 incarnation。

`append_graph_child` 原子写入普通 Task 记录、ordinal/key 关联和容量计数。ordinal 从 0 连续递增；相同 ordinal、key、TaskId 与初始输入的重放返回 `Existing`，不再创建任务。key 按 UTF-8 字节比较，大小写、尾部空格与 NUL 不会因数据库 collation 合并。不同输入、顺序或 key 返回冲突；容量拒绝不留下 Task 或消耗 ordinal。

`seal_graph` 校验已接纳总数并禁止新的子任务，封口之后仍允许相同子任务重放。`checkpoint_graph_map` 要求已经封口并匹配总数，将阶段推进为 `Waiting`；MapReduce 同时保存不超过 131072 字节的 mapper 完成态，Map 不保存 reducer 状态。重复检查点必须一致，不能把 `Reducing` 降回 `Waiting`。保存的是可重建的业务值，不是 Rust future 栈。

子任务使用普通 Task 租约和终态协议。`claim` 在同一 root 行锁下校验整张图的有效子租约数与最早未完成 ordinal，所有进程共享 `max_in_flight` 和 `reorder_window`。root 的暂时失联不阻止子任务执行；root 已结束后禁止领取其子任务。

所有子任务提交终态后，`begin_graph_reduce` 才能把 MapReduce 推进为 `Reducing`。`graph_children` 按 ordinal 分页，单页最多 64 条，读取不会消费结果。重启后的 reducer 可以从保存的 mapper 完成态和相同结果序列重新执行。`graph_progress` 返回图状态与终态子任务数；缺失记录或不连续的结果页返回 `CorruptRecord`。

图修改和读取均校验有效 root 租约。旧 owner 被 fencing 后，写入不会生效，读取不会交出可继续执行的状态。图根成功提交要求 mapper 检查点与全部子任务终态都已存在，MapReduce 还要求进入 `Reducing`。失败、取消或 deadline 终态会在事务中取消其未完成子任务。子任务结果仍保留到 root 不再需要它，随后与图状态一起有界回收。

## 持久图执行

持久 mapper 与 reducer 使用原有 `MapContext`、`ReduceContext` 和 handler 声明。子任务的 TaskId 从 root TaskId、root incarnation 和 ordinal 派生，重放仍指向同一条记录。mapper 检查点尚未提交时，恢复会重新调用 map；业务必须产生相同 ordinal、key 与输入序列。同一次 map 调用的重复 key 仍返回 `DuplicateKey`，恢复时不同的序列返回存储冲突并停止执行。

mapper 成功且已 seal 后，MapReduce 把修改后的 Task 值编码为检查点。编码上限使用该 Task 的 `MAX_ENCODED_INPUT_BYTES`，超限以 `TaskFailure::MapperStateTooLarge { limit }` 结束。未 seal 返回 `MapNotSealed`。恢复到 `Waiting` 或 `Reducing` 时不再调用 map，reducer 从该检查点和按 ordinal 排列的完整子结果重新开始。读取子结果不删除持久记录。mapper、reducer 的外部副作用可能重复，不能把唯一终态提交理解为业务只执行一次。

图协调器和 Normal child 分开领取。协调器数量不超过 `result_items`，领取前按 Task 输入与结果声明、子任务声明、最大 key 集合和单条子结果读取预算预留 `graph_total_bytes`。预算不足时保留任务在数据库队列中，不先领取再等待内存。声明不能装入配置容量时，实例和 Cron 准入返回 `TooLarge`。接管进程还必须有足够容量承载旧图冻结的配额。

图协调器不占用 Normal ready/result 槽。只有 mapper 与 reducer 正在执行时占用 `running_concurrency`，等待子任务时释放执行槽；Normal handler 使用相同执行限流。因而 `running_concurrency = ready_items = result_items = 1` 仍能完成包含多个子任务的图。持久模式的提交不要求本机具备 scheduling 资格；只有具备该资格的进程领取图根，所有执行者按共享图配额领取子任务。

图存储请求遇到暂时不可用或提交结果未知时，在有效租约内重试相同操作，不把存储故障交给 mapper 当作业务失败。租约撤销停止业务 future；非暂时存储错误由 supervisor 报告。TaskService 输入信封和 Cron 模板采用格式 2，显式保存 mode；不支持的信封格式或不匹配的注册 mode 会被拒绝。

## 验证

`cargo test --locked -p kxed-task --all-features --test storage_sql` 默认对临时 SQLite 文件执行相同的公开协议测试。测试覆盖独立连接竞争、重连读取、幂等冲突、过期接管、旧租约拒绝、取消与完成竞争、保留回收、声明过滤、namespace 隔离和错误脱敏。

设置 `KXED_TEST_TASK_DATABASE_URL` 后，同一组测试连接指定的专用 PostgreSQL 或 MySQL 测试库。每个测试使用独立 namespace。TaskService 测试覆盖重试进度、启动屏障、跨实例取消、结果提交确认和 drain；Unix 下启动独立测试进程，验证 SIGKILL 接管、SIGSTOP 恢复时的旧租约保护，以及多个进程自动领取同一数据库中的任务。网络分区行为为 UNKNOWN，需在隔离网络故障环境中验证。

Cron 测试覆盖独立连接并发注册与触发、事务中途失败回滚、取消重建后的旧代次拒绝、提交确认丢失、分页与有界清理、重启补跑和 Plugin 启动屏障。独立进程测试验证 Cron executor 的 SIGKILL 恢复、调度进程 SIGSTOP 期间由其他进程触发，以及多个进程竞争计划并分担生成的任务。

GraphStore 测试覆盖封口后重放、输入冲突、按字节比较 key、准入容量、跨连接共享并发配额、候选截断前的重排窗口筛选、阶段与 mapper 完成态恢复、旧租约拒绝、root 与子任务原子结束、分页完整性、TaskId 复用和有界回收。TaskService 测试覆盖单槽执行、延时与 Cron 图、检查点确认丢失、取消、deadline、内存预留及损坏记录停止执行。独立进程验证 mapper 在 seal 前后被 SIGKILL、reducer 读取部分结果后被 SIGKILL、mapper/reducer 在 SIGSTOP 后接管与旧 owner 恢复，以及新增进程分担图内子任务。

实现依据通过 Context7 核对：[SeaORM raw SQL](https://www.sea-ql.org/SeaORM/docs/basic-crud/raw-sql/)、[SeaORM 事务使用](https://github.com/SeaQL/sea-orm/blob/master/sea-orm-migration/src/migrator/exec.rs)、[SeaQuery 查询构建](https://github.com/SeaQL/sea-query/blob/master/README.md)、[PostgreSQL 数据库时间](https://www.postgresql.org/docs/18/functions-datetime.html)。SQLite 文件访问边界通过 Exa 核对：[SQLite WAL](https://www.sqlite.org/wal.html)。
