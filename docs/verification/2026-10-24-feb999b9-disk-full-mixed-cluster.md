# 2026-10-24 本机 feb999b996 disk-full 的 mysql-binlog 与 tidb 后端、mixed-cluster 的 Event 发射 503 与 504

| 项 | 结论 |
| --- | --- |
| `cargo xtask disk-full` 全部 7 个后端，含新增的 `mysql-binlog` 与 `tidb` | PASS |
| `cargo xtask mixed-cluster`，写锁窗口里 Event 发射的 503 与 504 两条对账判据 | PASS |

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | main 上的 `feb999b996`（disk-full）与它的父提交 `c71bb833c7`（mixed-cluster）。「结果」一节运行在拣选前的分支提交 `254898757a` 上（rebase 到本地 main `92636e0c` 之后，工作区干净），它的 `tools/xtask/src/disk_full`、`db_outage/docker` 与 `mixed_cluster` 与 `feb999b996` 相同，只差合入时并进 `c71bb833c7` 的一处 clippy `manual_inspect` 改写（持锁等待改用 `inspect`），改写之后的代码见「复跑」一节；`mixed-cluster` 另在 rebase 之前、基点为 `99c55eb2` 的分支提交上连续运行两次，那时的 `tools/xtask/` 与 `254898757a` 相同 |
| 主机 | macOS 27.0.1，Apple M5 Max，18 逻辑核，128 GiB；其他会话同时编译并运行真实库轮次与 db-outage |
| 容器 | OrbStack 2.2.4，Docker 29.8.2；`postgres:18.6-alpine`、`mysql:8.4.11`、`pingcap/pd:v8.5.8`、`pingcap/tikv:v8.5.8`、`pingcap/tidb:v8.5.8`、`redis:8.10.1-alpine`、`valkey/valkey:8.1.10-alpine` 经 `KXED_SERVICES_REGISTRY` 镜像源 |
| 工具 | `sqlite3` 3.54.1（Homebrew） |

## 结果

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `cargo xtask disk-full` | PASS，211s | 7 个后端依次 PASS；各后端的数字见下一行起 |
| `disk-full sqlite`、`pg`、`mysql`、`redis`、`valkey` | PASS | 立即报错形态：sqlite 不吸收，3 次带 TaskId 的 504 全部 replaced；pg 吸收 13 次、mysql 吸收 30 次后 3 次 503；redis 与 valkey 吸收 1 次后 3 次带 TaskId 的 504，全部 replaced；最慢一次拒绝 2ms，释放后 206ms 内恢复 |
| `disk-full mysql-binlog` | PASS，66s | 阻塞形态：吸收 1 次后 3 次带 TaskId 的 504，每次 5002ms（admission 期限 5s）；释放空间后 44932ms 恢复，MySQL 下一次重试 binlog 写入时卡住的提交落盘，`task_commit_unknown landed=3 replaced=0` |
| `disk-full tidb` | PASS，124s | PD、TiKV 与 TiDB 三个容器，TiKV 数据卷 512 MiB 填到剩余 16 MiB（`reserve-space` 32 MiB）：吸收 540 次（约 55s，TiKV 下一轮磁盘检查之前）后 3 次带 TaskId 的 504，每次 5002ms；释放后 46215ms 恢复，`landed=3 replaced=0` |
| `cargo xtask mixed-cluster` | PASS，327s | N=1 一次持锁：发射 503 共 11 条、确认未知 3 条，随后检查 `resent=3 rejected_empty=11`，账本 652 个 action 各恰好一行；N=3 一次持锁：503 共 30 条、确认未知 1 条，`resent=1 rejected_empty=30`；两段的写锁检查 Cron 6s 内各 6 次，之后的 SIGSTOP 与 SIGKILL 各段照常 PASS |
| `cargo xtask mixed-cluster` 在 rebase 之前连续两次 | PASS，299s 与 304s | 写锁检查的 `resent` 与 `rejected_empty`：第一次 N=1 为 2 与 12、N=3 为 1 与 14；第二次 N=1 为 3 与 11、N=3 为 1 与 29 |

## 过程中的失败

| 运行 | 结果 | 原因与处理 |
| --- | --- | --- |
| `mixed-cluster`，持锁 8s 跨过 busy 期限 | FAIL -> PASS，`c71bb833c7` | 三次持锁只得到 503：SQLite 在等写锁时第一批之后的写入一直排队，第一批里只有每 50ms 一次的 Task 领取，发射的接纳总在排队里到期。改为持锁 4s，并在持锁期间另开 6 个线程不停发射，让第一批里出现发射的接纳 |
| `mixed-cluster`，写锁之后立即进检查点 | FAIL -> PASS，`c71bb833c7` | 写锁之后的检查报 `Cron fired 9 times in 6s`：持锁期间到期的 Cron occurrence 在释放后补发，落进检查的 6s 计数窗口。改为两种结局齐了之后等 6s 再进检查点 |
| `disk-full tidb` 首跑，卷填到零字节 | FAIL -> PASS，`feb999b996` | TiKV 的 raft engine 写不进而进程退出（`failed to write to raft engine ... StorageFull`），释放空间时容器已停止，那是停机。改为只填到剩余空间低于 `reserve-space`，由 TiKV 的磁盘保护拒写 |

## 未运行

| 项 | 状态 | 原因 |
| --- | --- | --- |
| `cargo xtask services rounds` | SKIP | 改动只在 `tools/xtask/` 的 `disk_full`、`db_outage/docker` 与 `mixed_cluster` 和文档 |
| gate 与 release | SKIP | 只跑了 `cargo test --locked -p xtask`、`code-shape` 与 `docs-check` |

## 复跑

2026-10-25 在 main 的 `9cedcefb3b` 上复跑，工作区干净，`tools/xtask/src/disk_full`、`db_outage/docker` 与 `mixed_cluster` 与 `feb999b996` 相同；开跑前 1 分钟负载低于 9。

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `cargo xtask mixed-cluster` | PASS，317s | N=1 写锁检查 `resent=2 rejected_empty=12`，N=3 为 `resent=3 rejected_empty=56`；两段写锁检查 Cron 6s 内各 6 次，之后的 SIGSTOP 与 SIGKILL 各段 PASS |
| `cargo xtask disk-full` | PASS，215s | 7 个后端依次 PASS：pg 吸收 12 次、mysql 吸收 30 次后 3 次 503；sqlite、redis、valkey 3 次带 TaskId 的 504 全部 replaced；`mysql-binlog` 每次拒绝 5003ms，44953ms 恢复，`landed=3`；`tidb` 吸收 501 次后每次 5002ms，45098ms 恢复，`landed=3` |
