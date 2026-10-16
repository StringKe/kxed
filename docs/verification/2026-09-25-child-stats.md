# 2026-09-25 SQL 领取的 child 统计

## 代码与环境

基线为 `f979a1958dbb3533181e56b53e238fd51ea6af88`。对照实现为 `8afb9916295444969cfd270873fa968f4a13d297`：MySQL 与 SQLite 的 child 统计改为 child 表按主键左连接任务记录后按 root 聚合，PostgreSQL 保留两条单表语句。业务 API、wire 编码与持久化格式未变。

两份 `kxed-task-orchestrator` release binary 的 sha256：基线 `312b8fcc03912323a95b4bd5f718bb5c10d333d794f4a3c412b1cbf0064459db`，对照 `41e7c15a59a66f37def82946231b71fef6b28b9b4d877aadf8c7f36d338aa221`。

宿主为 Apple M5 Max、18 核、macOS 27.0，Rust 1.98.0。MySQL 8.4.11 运行在 OrbStack 容器中，开启 binlog，`sync_binlog=1`，`innodb_flush_log_at_trx_commit=1`，buffer pool 128 MiB。本机每次提交平均 4.5ms。运行发生在 2026-09-25，时区 Asia/Dubai。

负载为 `kxed-task-orchestrator` 默认配置：N 取 1、2、4、8、10，每个 N 重复 3 次；16 个 root，每个 32 个 child，partition 512，每个 child 4,000,000 次整数迭代；每个 App 1 个 Tokio worker thread，并发 8，`per_root_in_flight` 8，poll 100ms；稳态窗口 3000ms、预热 1000ms，`normal_in_flight` 128。

## 命令与结果

```bash
cargo build --locked --release -p kxed-bench --bin kxed-task-orchestrator
KXED_TASK_BENCH_DATABASE_URL=mysql://... ./target/release/kxed-task-orchestrator
```

基线与对照交替各运行 2 次完整矩阵。

| N | MapReduce 固定批次，child/s，基线 -> 对照 | 稳态，child/s，基线 -> 对照 |
| --- | --- | --- |
| 1 | 124.3 -> 130.6（+5.1%） | 135.8 -> 141.7（+4.3%） |
| 2 | 215.0 -> 233.4（+8.6%） | 219.8 -> 243.2（+10.6%） |
| 4 | 313.2 -> 328.5（+4.9%） | 314.2 -> 352.2（+12.1%） |
| 8 | 391.4 -> 446.6（+14.1%） | 401.8 -> 461.5（+14.9%） |
| 10 | 401.4 -> 453.6（+13.0%） | 411.2 -> 462.7（+12.5%） |

每个 N 下，对照的每一次结果都高于基线的每一次结果。Normal 不经过图统计，差异在噪声内。

基线的全量语句日志：一次完整矩阵中，child 链接读取 99,951 次、返回 7,766,238 行，child 状态读取 55,805 次、返回 7,423,680 行，平均每次约 78 行和 133 行。对照的 EXPLAIN 显示 MySQL 以主键 range 读取 child、以主键 eq_ref 读取任务记录；SQLite 在 ANALYZE 前后都走两张表的主键。

| 检查 | 结果 |
| --- | --- |
| `storage_sql` SQLite、MySQL、PostgreSQL | PASS |
| 两组 release 矩阵的结果计数与 namespace 清理校验 | PASS |

## 覆盖边界

本机提交延迟低于 AWS，读取成本在总耗时中的占比不同；AWS 上的恢复幅度、PostgreSQL 与 SQLite 的吞吐变化为 `UNKNOWN`。MySQL MapReduce map 阶段中 root 锁等待与读取成本的拆分同样为 `UNKNOWN`。此记录不替代 D 门禁或完整仓库门禁。

## 归因：SQL 领取修复的代价

本节由原性能分析文档并入。之后各 revision 上的复测按时间分别并入 [2026-09-27 AWS](2026-09-27-aws.md#归因sql-领取修复后的-aws-复测)、[2026-09-27 `0bcf2b0d`](2026-09-27-aws-0bcf2b0.md#归因1d3c0249-的-mysql-回退)、[2026-09-27 `4ce8a5ab`](2026-09-27-aws-4ce8a5a.md#归因mysql-领取分段聚合) 与 [2026-10-02 `cb9cede9`](2026-10-02-aws-cb9c.md#归因sql-领取修复的代价) 四份记录。

[2026-09-24 AWS](2026-09-24-aws.md#归因sql-领取) 的修复让 PostgreSQL 矩阵从 FAIL 变为 PASS，存储错误为 0，但 MySQL 与 SQLite 的吞吐下降。下表在同一 AWS 环境、相同负载与配置下对照同日较早的 binary。MySQL 两个 binary 之间的产品代码差异只有图候选统计改写；SQLite 的较早数据来自更早一次构建，其间还有其他 Task 改动。

| 测量 | 较早 binary | 最终 binary | 最终 / 较早 |
| --- | ---: | ---: | ---: |
| MySQL Normal N=1，Task/s | 109.00 | 102.40 | 0.939 |
| MySQL Normal N=10，Task/s | 790.38 | 731.94 | 0.926 |
| MySQL MapReduce N=1，child/s | 105.92 | 80.87 | 0.763 |
| MySQL MapReduce N=4，child/s | 372.13 | 182.74 | 0.491 |
| MySQL MapReduce N=10，child/s | 385.53 | 236.37 | 0.613 |
| SQLite F1d，Task/s，10 台均值 | 1,602 | 1,469 | 0.917 |
| SQLite F3，child/s，10 台均值 | 354.1 | 274.5 | 0.775 |
| SQLite F2 接纳，Task/s，10 台均值 | 1,150 | 912 | 0.793 |

较早 binary 的 PostgreSQL 矩阵因领取超时没有完成，无法给出同口径对照；最终 binary 的 PostgreSQL N=1 Normal 与 MapReduce 分别为 125.07 Task/s 和 116.43 child/s。较早的 MySQL 结果只有一次完整矩阵，SQLite 为同样 10 台机器的均值。

本机 MySQL 8.4 的全量语句日志给出了分项成本。表中最终 binary 在一次领取里读两遍整图 child：root 锁之前的配额预过滤读一遍，锁住 root 之后的配额核对再读一遍。一次完整矩阵中，child 链接读取 99,951 次、返回 7,766,238 行，child 状态读取 55,805 次、返回 7,423,680 行，平均每次约 78 行和 133 行。root 锁持有到领取事务提交，这些读取与进程内解码直接延长同一张图其他 child 的领取与结算等待。

MySQL 与 SQLite 随后改为一条聚合语句：child 表按主键左连接任务记录，再按 root 分组，每张图只返回一行。EXPLAIN 显示 MySQL 以主键 range 读取 child、以主键 eq_ref 读取任务记录，4 张图读 128 个 child 与 128 条任务记录；SQLite 在 ANALYZE 前后都走两张表的主键。PostgreSQL 保留两条单表语句。

本记录的本机对照在 Docker 中的 MySQL 8.4.11 上进行，binlog 与每次提交刷盘均开启，改动前后的 release binary 交替各运行 2 次：

| N | MapReduce 固定批次，child/s，改动前 -> 改动后 | 稳态，child/s，改动前 -> 改动后 |
| --- | --- | --- |
| 1 | 124.3 -> 130.6（+5.1%） | 135.8 -> 141.7（+4.3%） |
| 2 | 215.0 -> 233.4（+8.6%） | 219.8 -> 243.2（+10.6%） |
| 4 | 313.2 -> 328.5（+4.9%） | 314.2 -> 352.2（+12.1%） |
| 8 | 391.4 -> 446.6（+14.1%） | 401.8 -> 461.5（+14.9%） |
| 10 | 401.4 -> 453.6（+13.0%） | 411.2 -> 462.7（+12.5%） |

每个 N 下，改动后的每一次结果都高于改动前的每一次结果。Normal 不经过图统计，差异在噪声内。
