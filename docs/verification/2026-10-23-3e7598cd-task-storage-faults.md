# 2026-10-23 本机 3e7598cd Task 存储故障用例与 Task、Resident、Event、Cache 轮次的全后端补跑

| 项 | 结论 |
| --- | --- |
| Redis 与 Valkey 上的 Task 存储轮次（含繁忙、写满、drain、墙钟与两进程队列控制） | PASS，各 154 个存储用例加 3 个进程用例；Valkey 首跑遇主机休眠，见「过程中的失败」 |
| PostgreSQL、MySQL、TiDB 上的 Task 存储轮次（含 `.within` 进程崩溃） | PASS，分别 414、407、408 个用例 |
| 三个 SQL 后端的冻结与服务器时钟轮次 | PASS |
| 五个后端的 durable Event 轮次 | PASS |
| 三个 SQL 后端的 Resident 存储中断轮次 | PASS |
| Redis 与 Valkey 上的 Cache 与 Security 共享后端轮次 | PASS |
| SQLite 与进程内用例、fuzz 检查 | PASS |

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | `3e7598cd`；运行时工作区只有本记录与它登记的三份文档未提交，代码与这个提交一致 |
| 主机 | macOS 27.0，arm64；其他会话同时编译与运行测试；08:43 至 09:20（+04:00）主机休眠，见「过程中的失败」 |
| 工具链 | rustc 1.98.1；fuzz workspace 为 nightly 1.101.0（2026-09-30） |
| 服务 | OrbStack；`compose.yaml` 的 `pg`、`mysql`、`tidb`、`redis`，`task` profile 的 `task-redis`（Redis 8.10.1）与 `task-valkey`（Valkey 9.0.4），`compose.tools.yaml` 的 `netfilter`、`valkey-faketime`、新增的 `redis-faketime` 与三个 SQL faketime 镜像 |

## 结果

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `task-kv` redis | PASS，354.6s | `storage_redis` 154 个，含 `overload::`、`memory::`、`drain::`、改为因果见证的 `lifecycle::`、`process::`、`late_writes::` 与起 `redis-faketime` 的 `clock_jump::`；kxed-smoke 的 `control::redis_` 3 个 |
| `task-kv` valkey | PASS，475.4s | 复跑，同上，墙钟用例起 `valkey-faketime` |
| `task-sql` pg | PASS，96.7s | 414 个，含 `process::within::` 2 个 |
| `task-sql` mysql | PASS，64.0s | 407 个，含 `process::within::` 2 个 |
| `task-sql` tidb | PASS，72.6s | 408 个，含 `process::within::` 2 个 |
| `task-sql-pause` pg、mysql、tidb | PASS，54.4s、55.6s、56.0s | 各 2 个 |
| `task-sql-clock` pg、mysql、tidb | PASS，11.2s、16.2s、9.0s | 各 5 个 |
| `event-durable` pg、mysql、tidb | PASS，7.2s、10.3s、7.0s | 各 6 个非中断用例与 1 个 `outage_` 用例 |
| `event-durable` redis、valkey | PASS，7.9s、8.4s | 各 5 个非中断用例与 1 个 `outage_` 用例 |
| `resident-sql` pg、mysql、tidb | PASS，36.0s、36.7s、18.5s | 各 3 个 |
| `cache` redis、valkey | PASS，43.6s、19.7s | `webhook_replay::` 1 个、`cli_exclusive_redis` 2 个、cache 的 lib 76 个与 `redis` 21 个 |
| `security-shared` pg、valkey | PASS，1.5s、1.7s | 各 7 个；pg 目标连共享 Redis，墙钟用例起 `redis-faketime`，valkey 目标起 `valkey-faketime` |
| SQLite 上的 `storage_sql` 进程与 drain 用例 | PASS | `cargo test --locked -p kxed-task --all-features --test storage_sql process::` 21 个（含 `process::within::` 2 个与 `process::cron`），`-- faults::drain faults::shutdown` 9 个 |
| `start_cancel` | PASS | `cargo nextest run --locked -p kxed-task --all-features -E 'test(/start_cancel/)'` 2 个 |
| `fuzz-check` 与 fuzz 种子 | PASS | `cargo xtask gate --only fuzz-check`；`fuzz/` 下 `cargo test --locked --test seeds` 2 个，`task_redis_meta` 的两条种子被接受 |
| xtask 单测与 `code-shape` | PASS | `cargo test --locked -p xtask` 845 个 |

真实库轮次的命令形如 `cargo xtask services rounds --<sql|kv> <后端> --only <轮次>`，每条都在容器锁与编译槽内运行，单条不超过 10 分钟。

## 新增用例的判据

- 繁忙：专用实例的 `busy-reply-threshold` 调到 50ms，另一个连接跑只读忙循环；PING 回 `BUSY` 后，期限 30s 的 `admit_by` 立即返回 `Overloaded`，记录读不到，`SCRIPT KILL` 后同一幂等键重提只落一条。`CLIENT PAUSE ALL` 3s 期间，期限 0.5s 的 `admit_by` 在两者的几何中点之前返回 `CommitUnknown`，暂停结束后同键重提返回已落地的那一条，另一个 id 读不到。
- 写满：`--maxmemory 16mb` 加 noeviction 的一次性容器里，命名空间之外的填充键按 1 MiB、64 KiB、4 KiB、64 B 逐级写到被拒，接纳返回 `Overloaded` 且记录读不到，健康检查仍通过；删掉填充键后同一个 store 不重连就接纳、领取并结算成功。`allkeys-lru` 实例上 `connect` 返回 `BackendMisconfigured`，运行中改成 `volatile-lru` 时健康检查返回同一错误，改回 noeviction 后恢复。
- `.within` 进程崩溃：子进程在调用方事务里接纳后写下 TaskId，父进程 SIGKILL 它。没提交时记录不存在，另一个 worker 跑完同样延后到期的见证任务后仍不存在、日志里没有这个 id；提交后另一个 worker 恰好开始并结束一次，被杀的进程没有执行它。
- start 被取消：Redis 端口只接受连接不应答，两个池连接都停在握手里时丢弃 boot 并 shutdown，两条连接都读到 EOF、运行时存活任务回到 boot 前的数量、之后没有新连接。另一个连接占着 SQLite 写锁时 start 停在建表，取消后放开锁，同一份配置再次启动并执行一个 Task。
- 时序见证：`lifecycle::` 等存储时钟越过到期时刻再过 5 个轮询间隔，读元数据的 `generation` 仍为 0；`process::` 的子进程放行后先停机再写完成数；`drain::` 以带已取消令牌的提交变成 `Closed` 作为停机已开始的见证再放行。

## 未运行

上一份收口记录的代码身份是 `359ed484`。按 `tools/xtask/src/services/affected.rs` 的触发路径，`359ed484..3e7598cd` 改过 `Cargo.lock` 与 `crates/core/`，全部 28 个轮次都受影响。上面「结果」表跑过的组合是 `task-sql`、`task-sql-pause`、`task-sql-clock`、`resident-sql` 的 pg、mysql、tidb，`task-kv`、`cache` 的 redis、valkey，`event-durable` 的五个后端，`security-shared` 的 pg 与 valkey；其余轮次逐轮列在下表。

| 轮次 | 状态 | 原因 |
| --- | --- | --- |
| `task-sql-blackhole` pg、mysql、tidb | UNKNOWN | 本轮新增的存储故障用例不在黑洞轮次里，按单条 10 分钟与容器锁的时间约束没有运行；最近一次 PASS 与缺口登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#first-backend-rounds) |
| `seaorm` pg、mysql、tidb | UNKNOWN | 由 `Cargo.lock` 与 `crates/core/` 变化触发，本记录只验证 Task 存储与共用它的 Resident、Event、Cache；本 goal 批内的运行登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#goal-backlog-pending-record) |
| `seaorm-replica` pg | UNKNOWN | 同上，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#goal-backlog-pending-record) |
| `auth` pg、mysql、tidb | UNKNOWN | 同上，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#goal-backlog-pending-record) |
| `auth-sql-pause` pg、mysql、tidb | UNKNOWN | 同上；mysql 上最近一次 PASS 的缺口另见 [first-backend-rounds](../KNOWN-ISSUES.md#first-backend-rounds)，本 goal 批内的运行登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#goal-backlog-pending-record) |
| `auth-sql-blackhole` pg、mysql、tidb | UNKNOWN | 同上一行，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#first-backend-rounds) 与 [goal-backlog-pending-record](../KNOWN-ISSUES.md#goal-backlog-pending-record) |
| `fly` pg、mysql、tidb | UNKNOWN | 由 `Cargo.lock` 与 `crates/core/` 变化触发，没有在 `3e7598cd` 上运行，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#goal-backlog-pending-record) |
| `session-sql` pg、mysql、tidb | UNKNOWN | 同上，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#goal-backlog-pending-record) |
| `search-db` pg、mysql、tidb | UNKNOWN | 同上，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#goal-backlog-pending-record) |
| `search-sync` pg、mysql、tidb | UNKNOWN | 同上，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#goal-backlog-pending-record) |
| `notify` pg、mysql、tidb | UNKNOWN | 同上，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#goal-backlog-pending-record) |
| `features` pg、mysql、tidb | UNKNOWN | 同上，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#goal-backlog-pending-record) |
| `settings` pg、mysql、tidb | UNKNOWN | 同上，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#goal-backlog-pending-record) |
| `session` pg | UNKNOWN | 同上，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#goal-backlog-pending-record) |
| `redis` pg、valkey | UNKNOWN | 同上，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#goal-backlog-pending-record) |
| `plugin-stack` pg | UNKNOWN | 同上，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#goal-backlog-pending-record) |
| `upload-s3` rustfs | UNKNOWN | 同上，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#goal-backlog-pending-record) |
| `search-engines` | UNKNOWN | 同上，需要额外的 compose profile，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#goal-backlog-pending-record) |
| `redis-cluster` pg | UNKNOWN | 同上，需要额外的 compose profile，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#goal-backlog-pending-record) |
| `redis-sentinel` pg | UNKNOWN | 同上，需要额外的 compose profile，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#goal-backlog-pending-record) |
| 完整 `cargo xtask gate`、release、verify-all 与 reliability | UNKNOWN | 本记录只跑定向命令，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#release-and-verify-all) |

## 过程中的失败

| 项 | 状态 | 说明 |
| --- | --- | --- |
| `task-kv` valkey 首跑 | FAIL -> PASS | `paused::cancelled_calls_during_pause_do_not_hide_terminal_records` 第 3 轮把 70349 条已结束记录读成过期或不存在。`pmset -g log` 记下 08:43 到 09:20 主机休眠，这一轮正跑在其间；唤醒后虚拟机校时让 Valkey 的墙钟一次前跳约半小时，超过用例 300s 的保留期，与 [Redis 存储](../../capabilities/task/REDIS.md#原子操作与恢复)写明的墙钟前跳行为一致。主机不再休眠后在 `3e7598cd` 上复跑 PASS，即上表的 valkey 一行 |
| 写满用例第一版 | FAIL -> PASS | 未提交的第一版只用 1 MiB 填充块，大块被拒后查询缓冲释放，余量够小写入，接纳成功；改为逐级缩小填充块后在 Redis 与 Valkey 上各连续运行 4 次 PASS，提交 `64ea983b` 里是修正后的用例 |
| fuzz 种子第一版 | FAIL -> PASS | 未提交的第一版种子 `kind` 取 7，低于声明 kind 的下限 32，解码按损坏记录拒绝；提交 `64ea983b` 里取 100，种子被接受 |
