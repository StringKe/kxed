# 已知问题

本文列出当前版本已知但未修复的缺陷，以及缺少验证证据的项目。修复或补齐证据后从这里删除，变化记进 [CHANGELOG](../CHANGELOG.md)。性能与容量的证据边界另见 [BENCH 第 1.1 节](BENCH.md#11-证据边界)。

## 未修复缺陷

| 编号 | 现象 | 影响范围 | 规避方法 |
|---|---|---|---|
| task-result-404-after-redis-stop | `cargo xtask db-outage` 的 TiDB N=1「Redis stop」格：Redis 恢复后，一个状态已读为 `succeeded` 的 Task 在 4ms 后读结果返回 404 `task_not_found`；同一格复跑 PASS，`read_not_found`、`reply_mismatch` 与时钟跳变计数都是 0。Task 记录在 TiDB，Redis 只承担限流与 session，与 [B645 记录](verification/2026-10-04-b645-task-storage.md)中 Valkey 后端的瞬时 404 形状相同。根因 UNKNOWN，见 [2026-10-06 本机记录](verification/2026-10-06-29290e3b-local.md#第-35-节-c4cargo-xtask-db-outage) | 只观察到一次，Task 存储为 TiDB 且同进程依赖的 Redis 刚恢复；其他后端与 N=3 没有出现 | 读结果得到 404 而状态已是 `succeeded` 时短暂退避后再读。复现：`KXED_DB_OUTAGE_NETFILTER_IMAGE=kxed-test-netfilter:local cargo xtask db-outage tidb` 循环运行；解除条件是失败时保留该 Task 的 TiDB 记录与结果读路径日志，定位根因后修复 |
| fabric-noise-large-payload | Fabric 加密后，本机配对测量的 16KiB 往返为加密前 `629ed117` 的 0.56 至 0.64 倍（窗口 32 与 256），16KiB Event 在 N=8 与 N=10 为 0.76 至 0.83 倍，N=2 不降（1.04 至 1.14 倍），64B 不变。差异来自 Noise record 层对大载荷的加密成本，单发布者向 N-1 个对端各加密一次，N 越大发布端越重。AWS 多机数据 [2026-10-02 cb9cede9](verification/2026-10-02-aws-cb9c.md) 早于加密，不含这一成本 | 载荷接近 16KiB 的 Fabric 往返与 Event 扇出，N 较大时更明显 | 大载荷走对象存储，Event 与 Task 只传引用；容量规划不使用 `cb9cede9` 的 16KiB 数字。数字与运行方式见 [2026-10-06 本机 d841b260](verification/2026-10-06-d841b260-perf-local.md) |
| task-mysql-group-commit-throughput | MySQL group commit 每 Task 的 redo fsync 降到基线的 0.54 至 0.62 倍，但 Normal N=1 吞吐只有基线的 0.65 至 0.76 倍：批次至多占连接池的一半（默认 4 条连接用 2 条通道，`capabilities/task/src/storage/sql/group/mod.rs`），同一批次内的语句在一条连接上依次执行，本机上限制 N=1 的是按批次串行的往返而不是提交 fsync。记录见 [2026-10-06 本机 d841b260](verification/2026-10-06-d841b260-perf-local.md) | MySQL 后端的 N=1 Task 提交吞吐 | 增大连接池让批次通道随之增加；N>1 是否同样受限 UNKNOWN，缺少多进程对照 |
| clock-sensitive-tests-under-load | 并发编译与测试占满 4 个核时，依赖真实时钟的用例按放宽后的期限通过，而不是按原期限：`crates/kxed/src/tests/dispatch*.rs` 的版本回落与 drop panic 用例改为先等 mesh 会话与 credit 就绪，`capabilities/task/tests/storage_sql/` 的 `claim_locking` 两个用例租约放宽到 60s，`cron_service.rs` 的跨实例取消放宽提交期限，`crates/fabric/src/handle/tests/settlement.rs` 的两个 settlement 用例与 `plugins/auth/src/tests/password.rs` 的 Argon2 收尾等待放宽等待时间，`.config/nextest.toml` 的 trybuild UI 用例终止上限放宽到 600s。这些提交的信息写作「4 核 CI」，实际指本机 4 核满载，仓库没有托管 CI | 这些用例证明因果与合同，不证明在负载下的时延上界 | 时延上界以 [BENCH](BENCH.md) 的性能门禁为准，不从这些用例推断 |

## 缺少验证证据

下列项目的行为由代码与合同定义，但缺少真实环境的运行证据，状态记 UNKNOWN。UNKNOWN 不等于 FAIL，也不能当作 PASS 使用。

| 项目 | 状态 | 已有证据 | 缺少的条件 | 解除方法 |
|---|---|---|---|---|
| Search 的 TiDB Cloud Lake 引擎（`search-lake`） | UNKNOWN | 本地 stub 上的协议与解码测试通过 | TiDB Cloud Lake 的连接串 | 设 `KXED_TEST_SEARCH_LAKE_URL` 运行 `cargo test --locked -p kxed-plugin-search --features lake --test search lake -- --include-ignored` |
| Task 存储接 TiDB Cloud（TLS、连接与事务限额、乐观事务默认行为） | UNKNOWN | 自建 TiDB v8.5.6 上 `cargo xtask services rounds --sql tidb` 的 task-sql、auth、fly 等轮次通过 | TiDB Cloud 集群的连接串 | 设 `KXED_TEST_TASK_DATABASE_URL` 运行 storage_sql、auth、fly 套件与 `cargo xtask db-outage` 的 TiDB 可执行部分 |
| TiDB server 时钟跳变下的 Task 租约 | UNKNOWN | PostgreSQL 与 MySQL 的 `task-sql-clock` 轮次用 faketime 镜像覆盖存储时钟跳变；领取租期取 TiDB server 的时钟，合同见 [Task 存储协议](../capabilities/task/STORAGE.md) | 可以注入时钟偏移的 TiDB 镜像，`task-sql-clock` 目前只在 PostgreSQL 与 MySQL 上运行 | 给 TiDB 补 faketime 镜像并把 `task-sql-clock` 扩到 `--sql tidb`；部署上多个 TiDB server 须由 NTP 同步 |
| MySQL 默认落盘设置下持久 Task 的 N≥4 扩容倍率 | UNKNOWN | [2026-10-05 判别试验](verification/2026-10-05-mysql-task-probe.md)把本机 N≥4 接纳延迟的主因定位为提交 fsync；group commit 在 N=1 减少约 40% 的 fsync | 不与其他负载共用的 MySQL（AWS 或专用主机），`innodb_flush_log_at_trx_commit=1`、`sync_binlog=1` | 在该实例上运行 `KXED_TASK_BENCH_NODES=1,4,10` 的 `kxed-task-orchestrator`，按 [BENCH 第 3.6 节](BENCH.md#36-共享数据源的持久-task-门禁) 判定 |
| 超过 32 个活进程 | UNKNOWN | 合同规定超限时放置面 fail-closed，其余协议面照常服务，见 [扩容指南](SCALING.md#32-个活进程上限) | N>32 的多进程运行与性能门禁 | 不在支持范围内；提高上限需要重新设计全网状 session 与放置探针并重跑性能门禁 |
