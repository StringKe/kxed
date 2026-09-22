# Task 存储协议

`kxed_task::storage::TaskStore` 拥有持久任务记录的接纳、幂等、租约、终态和回收协议。`SqlTaskStore` 使用 SeaORM 连接应用选择的数据源，支持 SQLite、PostgreSQL 和 MySQL。数据源选择与进程数量无关；共享工作的进程连接同一个数据库并使用同一个 namespace。

`TaskPlugin::with_storage(Arc<dyn TaskStore>)` 和 `TaskService::with_storage(settings, app_state, store).await` 为 `NormalTask` 接通持久执行。`submit`、`submit_at`、`submit_after`、`lookup` 和 `TaskHandle` 使用相同 API。安装存储的进程按本机并发容量自动领取已注册声明的任务，共享相同数据库与 namespace 的新进程自动参与执行。

`TaskService::new` 和 facade 默认 assembly 使用进程内队列。持久模式支持 NormalTask 的 Now、At、After、重试、查询和取消；Map、MapReduce、Cron 注册和 linked `CancellationToken` 返回明确的 `StorageUnsupported`，不会以进程内记录替代持久接纳。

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

每个进程持有的执行记录数不超过 `running_concurrency`、`ready_items` 和 `result_items` 的最小值。领取每批最多 64 条，每条输入信封最多 131072 字节；恢复进入现有 ready、result 容量池。已完成结果在数据库确认后释放本机容量。数据库中待执行记录的容量由数据源配额约束，`ready_items` 不限制数据库里的待执行总数。共享工作的执行进程应配置足够的输入与结果容量。

ready、running、result 指标描述本机容量。started、terminal 和耗时指标描述本次领取后的本机执行；租约失效可产生本机取消计数，数据库任务仍由其他进程接管。数据库积压量和已确认完成量应从持久记录统计，不能直接用这些本机指标代替。

后台存储失败按固定 operation 标签进入 `kxed_task_storage_errors_total`，包含 claim、renew、checkpoint、finish、inspect、release 和 prune。瞬时错误不会被当成业务终态，格式损坏导致执行器退出并通过 Plugin supervisor 报告失败。指标不包含 TaskId、输入、结果或连接串。

## 连接与 schema

选择 `storage-sqlite`、`storage-postgres` 或 `storage-mysql` feature。它们均包含 `storage-sql`，后者提供 SQL adapter；应用也可以复用已有 SeaORM 连接和驱动 feature，不依赖 `kxed-plugin-seaorm`。

部署前调用 `SqlTaskStore::migrate(&database).await` 建立 `kxed_task_records` 及其索引。迁移由一个部署入口执行，不由每个 worker 竞争执行。迁移不删除已有数据，不修改已有表结构。应用使用 `SqlTaskStore::new(database, namespace)` 构造存储，然后调用 `health().await` 检查数据库时钟、表访问和记录格式。

namespace 长度为 1 到 128 字节，只允许 ASCII 字母、数字、`.`、`_`、`-`，比较区分大小写。namespace 隔离记录、TaskId 和幂等键，不替代业务权限或数据库账户权限。独立测试、应用和环境使用不同 namespace。SQLite 文件由调用方选择；跨主机共享使用支持该访问方式的数据源，不把 SQLite WAL 文件放在网络文件系统上。

## 接纳与幂等

`admit` 接收 TaskId、声明 identity/version/kind、编码输入、到期时间和 frozen-options fingerprint，返回存储确认的 TaskId。TaskId 和幂等键在 namespace 内唯一。没有幂等键时，各个 TaskId 对应独立记录。

幂等键是 32 字节摘要。调用方先把业务键与声明 identity 纳入摘要，避免不同声明共享业务字符串时互相冲突。相同键、声明和 fingerprint 返回原 TaskId；内容不一致返回 `IdempotencyConflict`。fingerprint 由调用方对输入和冻结的执行选项计算。存储不解释业务 payload，也不替调用方推断等价选项。

接纳写入与后续确认之间可能发生连接中断。`CommitUnknown(TaskId)` 表示无法确定提交结果，不能当成未接纳。调用方保留该 TaskId，以相同声明、fingerprint 和幂等键重试。数据库错误不包含连接串、SQL、输入、结果或底层错误文本。

初始状态为 `Queued` 或 `Scheduled`。输入与结果分别最多 131072 字节。声明 kind 必须大于 31，version 大于 0，identity 为不含空白或 NUL 的 ASCII 字符串，长度不超过 256 字节。

## 租约与执行权

`claim` 只选择到期且租约空闲或过期的记录，并按调用方支持的声明过滤。未知声明不会占用批次名额。单次请求包含 1 到 4096 个声明，最多返回 64 条记录。候选记录按到期时间、TaskId 排序；并发竞争可能使返回数量小于请求上限。

每次成功取得租约都递增 generation。续租、释放和完成提交同时比较 TaskId、incarnation、owner、generation、非终态和有效期。每次新建记录生成独立的 incarnation，防止终态清理后相同 TaskId 和 owner 使历史租约重新生效。相同 owner 重新接管也不能复用旧 generation。旧 owner 在租约过期后不能续租或提交结果，即使还没有其他进程接管。

`checkpoint` 在有效租约下原子保存编码输入、下一次到期时间和非终态，不能改写声明、fingerprint 或提交终态。`inspect` 读取声明、状态、结果和租约，不加载输入信封。排队与等待重试的记录也可持有有效租约。

租约有效期为 1 毫秒到 24 小时。有效期判断使用数据库时间，PostgreSQL 使用 `clock_timestamp()`。SQL 语句不把进程本机时间用于租约有效性判断。

调用方必须持续续租，在无法确认有效租约时停止该次执行，并在正常交接时调用 `release`。租约超时允许其他执行者接管；返回 `false` 表示调用方已经没有修改该记录的权限。存储原子条件写保护终态，不保证外部副作用只发生一次；业务使用稳定业务键、事务或外部系统的幂等能力处理重复执行。

## 终态、取消与保留

`finish` 只接受终态和编码结果。结果、状态、租约释放与保留期限在同一条条件更新中提交。完成与取消并发时只有一个终态生效，后续写入不能覆盖它。

`cancel` 对仍在执行或排队的记录提交 `Cancelled`，使租约失效。调用方据此停止 handler；存储不持有业务 future。对已有终态再次取消只返回当前状态，保留原结果。

保留期限从终态提交的数据库时间开始。到期后 `get` 和 `inspect` 返回 `None`，幂等键可以重新使用。`prune` 每次最多物理删除 64 条过期终态记录，不删除待执行或执行中记录。持久 TaskService 自动分批回收过期结果，直接使用存储协议的调用方自行定期运行 `prune`。

schema 的记录格式为 `format_version = 1`。未知版本、非法声明、非法状态或租约关系返回 `CorruptRecord`，不按当前格式猜测解释。输入和结果是调用方拥有的编码信封，其版本验证也由调用方负责。

## 验证

`cargo test --locked -p kxed-task --all-features --test storage_sql` 默认对临时 SQLite 文件执行相同的公开协议测试。测试覆盖独立连接竞争、重连读取、幂等冲突、过期接管、旧租约拒绝、取消与完成竞争、保留回收、声明过滤、namespace 隔离和错误脱敏。

设置 `KXED_TEST_TASK_DATABASE_URL` 后，同一组测试连接指定的专用 PostgreSQL 或 MySQL 测试库。每个测试使用独立 namespace。TaskService 测试覆盖重试进度、启动屏障、跨实例取消、结果提交确认和 drain；Unix 下启动独立测试进程，验证 SIGKILL 接管、SIGSTOP 恢复时的旧租约保护，以及多个进程自动领取同一数据库中的任务。网络分区行为为 UNKNOWN，需在隔离网络故障环境中验证。

实现依据通过 Context7 核对：[SeaORM raw SQL](https://www.sea-ql.org/SeaORM/docs/basic-crud/raw-sql/)、[PostgreSQL 数据库时间](https://www.postgresql.org/docs/18/functions-datetime.html)。SQLite 文件访问边界通过 Exa 核对：[SQLite WAL](https://www.sqlite.org/wal.html)。
