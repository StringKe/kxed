# 2026-09-25 PostgreSQL 领取跳过被锁 root

## 代码与环境

基线 binary 与 [图读取快照](2026-09-25-graph-read-snapshot.md) 的对照 binary 相同，sha256 `8be20e1715dd81c9fc94aea17ebe0643f5e0c226d6ab4253335903fa6490e8aa`，构建自 `28950622aad8fb27c8a6f3b3cc65e494f004e980` 加上 `c6715fcb` 的快照读改动。对照 binary 构建自 `3b99e99` 加上本次领取改动，sha256 `fd74ebcd0a562288f9ecf9e47512ad0c25573311571c5cb2a4c9ab3909fa3be4`。领取改动有三项：锁住的候选因 root 被其他事务锁住而被整图拒绝时，同页其余候选继续取行；被跳过的 root 在本次领取的后续页整图排除；PostgreSQL 与 SQLite 的后续页窗口逐页翻倍到 64。`c6715fc` 到 `3b99e99` 之间进入该 binary 的其他改动是 work 准入、Resident、linked 监听与 Fly Panel，不在本负载的领取路径上。两份 binary 都在 Amazon Linux 2023 aarch64 容器中用 Rust 1.98.0 构建。业务 API、wire 编码与持久化格式未变。

AWS 环境、PostgreSQL 18.6 配置与负载同图读取快照记录：控制机兼数据库机 c7gd.2xlarge，10 台 c7gd.medium 测试机经 ssh launcher 运行 worker；N 取 1、2、4、8、10，每个 N 重复 3 次，16 个 root，每个 32 个 child。运行时间为 2026-09-25 14:39 至 15:17 UTC。

## 命令与结果

```bash
CARGO_TARGET_DIR=/target cargo build --locked --release -p kxed-bench --bin kxed-task-orchestrator
KXED_TASK_BENCH_DATABASE_URL=postgres://... KXED_BENCH_LAUNCHER=ssh KXED_BENCH_SSH_HOSTS=10.50.0.11,...,10.50.0.20 KXED_BENCH_SSH_USER=ec2-user KXED_BENCH_SSH_BINARY_DIR=... ./kxed-task-orchestrator
```

基线与对照交替各运行 5 次完整矩阵，每次运行前在所有测试机设置不同的 `ns_last_pid`。

| 运行 | 基线 | 对照 |
| --- | --- | --- |
| 1 | FAIL：N=10 `kxed_task_storage_errors_total{operation="claim"}` 1 | PASS |
| 2 | FAIL：N=10 `operation="claim"` 2 | PASS |
| 3 | FAIL：N=10 `operation="claim"` 1 | PASS |
| 4 | PASS | PASS |
| 5 | FAIL：N=8，6 个 worker 各报告 `operation="claim"` 1 | PASS |

MapReduce 吞吐，child/s，失败的 N 没有数据：

| N | 固定批次，基线 | 固定批次，对照 | 稳态，基线 | 稳态，对照 |
| --- | --- | --- | --- | --- |
| 1 | 71.7 至 114.7，中位 102.5 | 88.8 至 112.6，中位 110.0 | 101.7 至 111.3，中位 111.0 | 99.3 至 120.0，中位 102.0 |
| 2 | 177.6 至 220.2，中位 208.2 | 182.0 至 219.1，中位 211.0 | 177.0 至 233.7，中位 196.7 | 183.7 至 223.3，中位 206.3 |
| 4 | 267.4 至 374.9，中位 300.7 | 343.1 至 416.0，中位 363.5 | 244.3 至 415.7，中位 271.3 | 313.3 至 436.0，中位 330.0 |
| 8 | 279.7 至 449.2，中位 328.7（4 次） | 403.3 至 637.9，中位 606.3 | 203.3 至 474.0，中位 347.3（4 次） | 326.3 至 647.0，中位 512.3 |
| 10 | 418.0（1 次） | 379.3 至 638.5，中位 409.3 | 402.3（1 次） | 312.3 至 636.3，中位 325.3 |

Normal 固定批次在 N=10 只有基线第 4 次的 1073.6 Task/s，对照 5 次为 1057.7 至 1085.5，中位 1064.8。

诊断用 binary 在同一环境记录每页耗时：慢领取为 650 至 700ms，由 8 至 10 页组成，每页约 45ms，其中窗口准入读取 20 至 35ms。页内锁住的唯一候选是某张图的 child，该图 root 被其他领取者锁住，整页被跳过，下一页又挑到同一张图的 child。

| 检查 | 结果 |
| --- | --- |
| 新用例 `children_of_a_root_locked_elsewhere_do_not_delay_later_ready_tasks`，4096 个 child 排在就绪任务之前、root 被其他事务锁住 | 去掉同页继续取行时在 PostgreSQL 18 上 FAIL（领取返回空）；对照在 PostgreSQL 18 与 MySQL 8.4 上 PASS |
| `storage_sql` 与 `kxed-task` lib，SQLite、MySQL 8.4、PostgreSQL 18 | PASS |
| 10 次矩阵的结果计数与 namespace 清理校验 | PASS |

## 覆盖边界

对照 5 次无失败，基线 5 次有 4 次失败；样本数有限，不能证明失败率为 0。N=10 的 MapReduce 吞吐仍低于 N=8，且在两个 binary 中都呈双峰，原因与 [图读取快照](2026-09-25-graph-read-snapshot.md) 记录的过期统计计划有关，本次未处理。MySQL 与 SQLite 的吞吐变化未在 AWS 测量，为 `UNKNOWN`。此记录不替代 D 门禁或完整仓库门禁。

## 归因：被锁 root 挡住领取

本节由原性能分析文档并入。

候选统计改为单表语句之后的交替 A/B 中，PostgreSQL 矩阵仍间歇出现 `operation="claim"` 错误，多在 N=8 与 N=10。逐页计时显示慢领取为 650 至 700ms，由 8 至 10 页组成，每页约 45ms。执行槽只剩 1 个时每页只锁 1 行；这一行常是某张图的 child，而该图 root 正被其他领取者锁住，整页因此被跳过，下一页又挑到同一张图的 child，`CONTENDED_RETRIES` 再把整次扫描重复。本机把 4096 个 child 排在一个就绪任务之前并锁住 root，旧实现的领取直接返回空，就绪任务被饿死。修复让领取在同页继续对其余候选取行，并把被跳过的 root 在本次领取的后续页整图排除。交替 5 次中基线 4 次 FAIL，修复 5 次全部 PASS，N=8 MapReduce 固定批次中位数从 328.7 升到 606.3 child/s。
