# 2026-10-05 MySQL 持久 Task 判别试验

[2026-10-04 本机 43b2dbe8](2026-10-04-43b2dbe8-local.md) 第 3.6 节的 MySQL 持久 Task 5 次 FAIL 根因为 UNKNOWN，解决条件是在不与其他负载共用的 MySQL 上区分实例提交延迟与代码因素。本记录在专用 MySQL 容器上做三项判别：提交 fsync、`storage_poll_interval` 是否限制扩容、行锁等待来自哪类事务。

## 环境

- binary：`kxed-task-orchestrator` release，源码为 `fix/S2` 分支 `ce6e9835`（`43b2dbe8` 之后加入连接池过载分类、`KXED_TASK_BENCH_NODES`/`KXED_TASK_BENCH_REPS`）。
- 主机：macOS M5 Max，18 核；OrbStack docker 18 CPU。运行期间本机还有其他会话的编译与测试，load average 17.6 至 48.1。
- MySQL：专用容器 `mysql:8.4.11`（镜像源 `pkg.sup-any.com/dockerhub/library/mysql:8.4.11`），`--cpuset-cpus 12-15`，`127.0.0.1:25390`，库 `kxed_bench`，`innodb_buffer_pool_size=128M`、`max_connections=151`，与仓库 `compose.yaml` 的 `mysql` 相同；开启 `events_statements_history`、`events_transactions_history_long` consumer。
- 每轮命令：`KXED_TASK_BENCH_NODES=<n> KXED_TASK_BENCH_REPS=1 KXED_TASK_BENCH_SUSTAINED_MS=5000 kxed-task-orchestrator`，本机放置；运行期间每 0.5s 采样一次 `performance_schema.data_lock_waits`。

## 结果

| 轮次 | 容器设置 | N | Normal 批次 /s | admission p50 / p95 ms | Normal 稳态 /s | MapReduce 稳态 /s | COMMIT 平均 ms | 结局 |
| --- | --- | ---: | ---: | --- | ---: | ---: | ---: | --- |
| 1 | `flush_log_at_trx_commit=1`、`sync_binlog=1` | 4 | 158.3 | 566 / 819 | 154.0 | 232.6 | 6.62 | `DURABLE_TASKS UNKNOWN single N=4` |
| 2 | `flush_log_at_trx_commit=2`、`sync_binlog=0`，重建 | 4 | 283.3 | 222 / 495 | 367.0 | 365.4 | 0.31 | `UNKNOWN single N=4` |
| 3 | 同第 2 轮，加锁行状态采样 | 4 | | 186 / 337 | | | 0.30 | `UNKNOWN single N=4` |
| 4 | 同第 2 轮，`KXED_TASK_BENCH_POLL_INTERVAL_MS=100` | 1、4 | | N=4：70 / 221 | N=4：277.6 | N=4：427.0 | 0.22 | 第一次在 N=4 FAIL（`task storage is overloaded`），重跑 PASS |
| 5 | 同第 2 轮，`KXED_TASK_BENCH_POLL_INTERVAL_MS=10` | 1、4 | | N=4：95 / 256 | N=4：452.6 | N=4：416.6 | 0.22 | PASS |

- 提交 fsync：关掉逐提交 fsync 后，N=4 的 admission p50 由 566ms 降到 186 至 222ms，回到 PostgreSQL 记录的 86 至 214ms 量级，Normal 稳态吞吐为 2.4 倍，MapReduce 稳态为 1.6 倍。第 1 轮 COMMIT 平均 6.62ms、最长 230.7ms，`Innodb_os_log_fsyncs` 7,460 次。N=4 时每个进程 4 条连接，每次接纳是 BEGIN、INSERT、COMMIT 三次往返，128 个在途提交在接纳许可前排队，单次提交的 fsync 时间按排队长度放大成数百毫秒的 admission 延迟。判定：`43b2dbe8` 记录中 MySQL 的 admission 300 至 830ms 与 FAIL 主要来自共用 VM 上的提交 fsync，不是 kxed 事务内语句数。第 2 轮起的设置改变了耐久性，只用于判别，不作为门禁 PASS 证据。
- 轮询间隔：MapReduce N=4 的 children 阶段合计在 100ms 轮询下为 15.4s，10ms 下为 18.3s；N=1 为 56.4s 与 52.0s；稳态 MapReduce N=4 为 427.0/s 与 416.6/s。10ms 轮询没有带来提升，`storage_poll_interval` 默认 100ms 不是 MySQL MapReduce 扩容的限制因素，不改默认值，也不引入自适应轮询。
- 行锁等待：第 1 轮 333 次、合计 5.75s；第 2 轮 925 次、合计 9.58s。被阻塞的语句都是 `kxed_task_records` 主键上的 `X,REC_NOT_GAP` 记录锁，绝大多数是 attempt 开始时的检查点 `UPDATE ... SET input, due_unix_millis, state = 2, cp_*`，少量是结算 `UPDATE ... SET state = 6`。持锁事务都是领取事务：采样时已开始 0.2 至 1.05s，`trx_rows_modified` 为 0 或 1，持有 2 至 6 个记录锁，当前语句是领取窗口读或图 child 统计读。被锁的行在采样时已是 Running（`state = 2`）的 Normal 任务与图 child，另有少量 Queued 行和 `kxed_task_graphs` 行。sqlx 用预编译语句执行，`events_statements_history` 不带 SQL 文本，持锁事务里是哪一条语句锁住了已不可领取的行，本次没有取到。

## 结论与未决项

- MySQL 持久 Task 在本机的 FAIL 以提交 fsync 为主因，属于环境；轮询间隔已排除。
- 领取事务持有已转为 Running 的记录行锁、让 attempt 检查点等待，是次要的串行点。加锁语句为 UNKNOWN，`storage/sql/graph/transaction.rs` 与领取 SQL 本次不改。解决条件：在 MySQL 上对领取事务的每条加锁读逐条计时并读回 `data_locks`（例如用 general log 或把领取语句改为文本协议后重采），确定后把该语句移出领取事务或收窄加锁范围，再用同一判别试验复测。
- `629ed117` 的对照 binary 不支持 `KXED_TASK_BENCH_NODES`，完整矩阵在当前负载下运行时间过长，本次没有跑，记 UNKNOWN。
