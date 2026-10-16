# 2026-09-25 PostgreSQL 图读取快照

## 代码与环境

基线 binary 构建自 `099b171eda6518e13423ff054d258da0a6264c3b`。对照实现为 `c6715fcb0b30c1f329aaf0e7ce12afe93e7e65f2`：`graph_progress` 与 `graph_children` 在 PostgreSQL 与 MySQL 上改为 REPEATABLE READ 只读事务，同一快照内核对租约与 fence 后读取，不取 root 锁。对照 binary 构建自 `28950622aad8fb27c8a6f3b3cc65e494f004e980` 加上该改动，构建后源码只经过 rustfmt 格式化。`099b171` 到 `2895062` 之间只改动 Event 基准驱动与文档，不进入 `kxed-task-orchestrator`。业务 API、wire 编码与持久化格式未变。

两份 `kxed-task-orchestrator` release binary 的 sha256：基线 `a4744321f20f72a6cfde5e995ac4397f868528ac20dae95c16b246e20b0379d5`，对照 `8be20e1715dd81c9fc94aea17ebe0643f5e0c226d6ab4253335903fa6490e8aa`。两者都在 Amazon Linux 2023 aarch64 容器中用 Rust 1.98.0 构建。

AWS ap-south-1a。控制机兼数据库机为 c7gd.2xlarge（8 vCPU、16 GiB），PostgreSQL 18.6（`postgres:18.6-alpine` 容器），数据目录在 instance store，`shared_buffers` 128 MB，`synchronous_commit` on，`max_connections` 100，`autovacuum_naptime` 1min，开启 `pg_stat_statements`。10 台 c7gd.medium（1 vCPU）测试机经 ssh launcher 运行 worker，机器之间走内网。运行时间为 2026-09-25 12:12 至 13:01 UTC。

负载为 `kxed-task-orchestrator` 默认配置：N 取 1、2、4、8、10，每个 N 重复 3 次；16 个 root，每个 32 个 child，partition 512，每个 child 4,000,000 次整数迭代；每个 App 1 个 Tokio worker thread，并发 8，`per_root_in_flight` 8，poll 100ms；稳态窗口 3000ms、预热 1000ms，`normal_in_flight` 128。

## 命令与结果

```bash
CARGO_TARGET_DIR=/target cargo build --locked --release -p kxed-bench --bin kxed-task-orchestrator
KXED_TASK_BENCH_DATABASE_URL=postgres://... KXED_BENCH_LAUNCHER=ssh KXED_BENCH_SSH_HOSTS=10.50.0.11,...,10.50.0.20 KXED_BENCH_SSH_USER=ec2-user KXED_BENCH_SSH_BINARY_DIR=... ./kxed-task-orchestrator
```

基线与对照交替各运行 5 次完整矩阵。每次运行前在所有测试机设置不同的 `ns_last_pid`，每个 N 结束后读取并重置 `pg_stat_statements`。

| 运行 | 基线 | 对照 |
| --- | --- | --- |
| 1 | PASS | PASS |
| 2 | PASS | FAIL：N=8 `kxed_task_storage_errors_total{operation="claim"}` 1 |
| 3 | PASS | PASS |
| 4 | FAIL：N=10 `operation="claim"` 1 | PASS |
| 5 | FAIL：N=10 `operation="claim"` 2 | PASS |

MapReduce 吞吐，child/s，失败的 N 没有数据：

| N | 固定批次，基线 | 固定批次，对照 | 稳态，基线 | 稳态，对照 |
| --- | --- | --- | --- | --- |
| 1 | 78.9 至 113.2，中位 102.4 | 107.6 至 117.6，中位 109.4 | 93.3 至 117.0，中位 108.3 | 92.3 至 120.0，中位 100.3 |
| 2 | 194.9 至 222.8，中位 197.1 | 201.9 至 223.3，中位 207.6 | 189.0 至 227.7，中位 197.3 | 189.3 至 229.7，中位 196.7 |
| 4 | 276.3 至 380.6，中位 294.5 | 241.6 至 339.7，中位 294.1 | 225.3 至 399.7，中位 256.7 | 224.0 至 327.0，中位 271.7 |
| 8 | 306.5 至 439.0，中位 401.0 | 276.0 至 431.1，中位 389.5 | 208.3 至 451.3，中位 444.0 | 222.0 至 473.7，中位 435.8 |
| 10 | 284.0 至 445.2，中位 286.8 | 256.0 至 482.6，中位 264.0 | 192.7 至 453.0，中位 298.3 | 182.0 至 436.3，中位 200.3 |

阻塞的 root 锁语句（`SELECT id … FOR UPDATE`）在 `pg_stat_statements` 中的次数与累计耗时：

| N | 基线次数 | 对照次数 | 基线累计 | 对照累计 |
| --- | --- | --- | --- | --- |
| 8 | 3,344 至 4,066 | 790 至 1,125 | 25.6 至 47.7s | 2.4 至 4.3s |
| 10 | 2,884 至 4,010 | 780 至 1,120 | 35.6 至 78.6s | 4.6 至 7.3s |

对照第 2 次在 N=8 失败，该语句未进入累计耗时前 20，也没有 N=10，对照范围来自其余 4 次。

测量间隙在同一数据库用回滚事务执行 child 状态读取：新 namespace 下 `EXPLAIN (ANALYZE, BUFFERS)` 选择 `kxed_task_due` 索引，估价 6.21，96 行 6.7ms、757 个 buffer；同一语句走主键时估价 81.80，0.5ms、457 个 buffer。

| 检查 | 结果 |
| --- | --- |
| `storage_sql` 与 `kxed-task` lib，SQLite、MySQL 8.4、PostgreSQL 18 | PASS |
| 新用例 `graph_reads_do_not_wait_for_a_root_locked_elsewhere` 在 PostgreSQL 上换回 root 锁读取 | FAIL（2s 超时），恢复快照读后 PASS |
| 10 次矩阵的结果计数与 namespace 清理校验 | PASS |

## 覆盖边界

失败率在 5 次样本内不能区分两个 binary。领取超过 `control_deadline` 的具体语句未捕获，为 `UNKNOWN`。MySQL 的吞吐变化未在 AWS 测量，为 `UNKNOWN`。此记录不替代 D 门禁或完整仓库门禁。

## 归因：root 锁读取改快照

本节由原性能分析文档并入，数据见上文各表。

协调者每 100ms 对每个 root 调用一次 `graph_progress`，此前它与 `graph_children` 都先取阻塞的 root `FOR UPDATE`。领取对 root 使用 `FOR UPDATE SKIP LOCKED`，被进度读取持有的 root 会让整张图在这一轮被跳过；进度读取也要排在持有 root 的领取事务之后。改动后两者在 REPEATABLE READ 只读事务里读取，同一快照内先核对租约与 fence，不取 root 锁。打开图、接纳、封口、检查点与进入 reduce 仍取 root 锁，SQLite 不变。领取后来改为锁图记录行，见 [2026-10-02 `cb9cede9` 记录](2026-10-02-aws-cb9c.md#归因sql-领取修复的代价)。

root 锁次数减少约 70% 至 80%，锁累计耗时减少约 90%。吞吐变化落在双峰范围之内：N=10 固定批次改动前为 284.0 至 445.2，改动后为 256.0 至 482.6。失败的矩阵在失败的 N 没有吞吐，中位数只来自完成的运行。两个 binary 都出现过领取超过 1s 的 `control_timeout`，记为 `operation="claim"` 存储错误，D4 判为 FAIL，都发生在 N≥8；失败率不能区分两个 binary。这批运行没有开启 `auto_explain`，超过期限的具体语句为 UNKNOWN。双峰的来源见 [2026-09-29 PostgreSQL 领取计划双峰](2026-09-29-aws-b633-6d3ac394.md#归因postgresql-的双峰吞吐)。
