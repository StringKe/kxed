# Task 存储协议

`kxed_task::storage::TaskStore` 拥有持久任务记录的接纳、幂等、租约、终态和回收协议。`SqlTaskStore` 使用 SeaORM 连接应用选择的数据源，支持 SQLite、PostgreSQL 和 MySQL。数据源选择与进程数量无关；共享工作的进程连接同一个数据库并使用同一个 namespace。

`SqlTaskStore` 可独立读写持久记录。当前 `TaskService` 与默认 assembly 仍使用进程内队列，创建存储实例不会改变它们的接纳或恢复行为。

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

租约有效期为 1 毫秒到 24 小时。有效期判断使用数据库时间，PostgreSQL 使用 `clock_timestamp()`。SQL 语句不把进程本机时间用于租约有效性判断。

调用方必须持续续租，在无法确认有效租约时停止该次执行，并在正常交接时调用 `release`。租约超时允许其他执行者接管；返回 `false` 表示调用方已经没有修改该记录的权限。存储原子条件写保护终态，不保证外部副作用只发生一次；业务使用稳定业务键、事务或外部系统的幂等能力处理重复执行。

## 终态、取消与保留

`finish` 只接受终态和编码结果。结果、状态、租约释放与保留期限在同一条条件更新中提交。完成与取消并发时只有一个终态生效，后续写入不能覆盖它。

`cancel` 对仍在执行或排队的记录提交 `Cancelled`，使租约失效。调用方据此停止 handler；存储不持有业务 future。对已有终态再次取消只返回当前状态，保留原结果。

保留期限从终态提交的数据库时间开始。到期后 `get` 返回 `None`，幂等键可以重新使用。`prune` 每次最多物理删除 64 条过期终态记录，不删除待执行或执行中记录。调用方定期运行 `prune`，数据库容量由应用的存储配额和保留策略约束。

schema 的记录格式为 `format_version = 1`。未知版本、非法声明、非法状态或租约关系返回 `CorruptRecord`，不按当前格式猜测解释。输入和结果是调用方拥有的编码信封，其版本验证也由调用方负责。

## 验证

`cargo test --locked -p kxed-task --all-features --test storage_sql` 默认对临时 SQLite 文件执行相同的公开协议测试。测试覆盖独立连接竞争、重连读取、幂等冲突、过期接管、旧租约拒绝、取消与完成竞争、保留回收、声明过滤、namespace 隔离和错误脱敏。

设置 `KXED_TEST_TASK_DATABASE_URL` 后，同一组测试连接指定的专用 PostgreSQL 或 MySQL 测试库。每个测试使用独立 namespace。测试连接验证不替代 `TaskService` 的真实进程重启与故障恢复验证。

实现依据通过 Context7 核对：[SeaORM raw SQL](https://www.sea-ql.org/SeaORM/docs/basic-crud/raw-sql/)、[PostgreSQL 数据库时间](https://www.postgresql.org/docs/18/functions-datetime.html)。SQLite 文件访问边界通过 Exa 核对：[SQLite WAL](https://www.sqlite.org/wal.html)。
