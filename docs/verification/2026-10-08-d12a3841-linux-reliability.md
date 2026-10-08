# 2026-10-08 Linux reliability（d12a3841）

在本机 OrbStack 的 Linux VM 里，以 root 特权容器对 `d12a3841` 运行 `cargo xtask reliability` 全部 8 步，一次运行，工作树干净。这一 revision 含 `1b2a8ae1` 之后的 Resident 改动（本机调用重试熵、期限与 reply 分配，`2d121409` 的 `Activate` 分类）、`b39db02c` 与 `e1f690e0` 的 supervisor 关停时序修复，以及 `d12a3841` 冻结前避开 SQLite 写锁的判据修正。

结论：8 步全部 PASS。

| 步骤 | 耗时 | 判定 | 关键结果 |
| --- | --- | --- | --- |
| `resident-orchestrator` | 1012s | PASS | 3 次都输出 `RESIDENT PASS`，R0-R11 全部执行，R10 五种分区与 R11 间接连通分区都没有 `partition=SKIP` |
| `task-partition` | 22s | PASS | Normal 与 MapReduce 完成，被隔离进程恢复后 `healed=true` |
| `db-outage` | 307s | PASS | 全部格子 PASS |
| `slow-disk` | 41s | PASS | N=1 与 N=3 冻结后恢复，`commit_unknown` 按原键收敛 |
| `disk-full` | 1s | PASS | `PASS: disk-full` |
| `mixed-cluster` | 230s | PASS | N=1 与 N=3 每个节点各做 SIGSTOP 与 SIGKILL，`commit_unknown landed=0 replaced=0`，Cron 每 6s 6 次，房间落账收敛，push 的 `push_unconfirmed` 计为确认未知 |
| `rooms-cluster` | 52s | PASS | `PASS: rooms-cluster` |
| `fly-cluster` | 26s | PASS | `PASS: fly-cluster` |

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | `d12a3841`，本机 `git clone` 后检出该提交 |
| VM | OrbStack，Docker 29.4.0，内核 `7.0.14-orbstack-00380-ga7e0a2dc9535` aarch64，18 vCPU |
| 控制容器 | `kxed-bench-controller:local`（Debian、rustc 1.98.1），`--privileged --network host --pid host`，挂载 `/var/run/docker.sock`，容器内另装 `procps` 与 `e2fsprogs` |
| 放置与变量 | 同 [2026-10-04 Linux 记录](2026-10-04-65070a3a-linux.md) 的 `KXED_BENCH_*` docker 放置；Task 分区用本轮专用的 `postgres:18.6-alpine` 容器（`kxed-bench-lan`，172.29.77.250），运行后删除 |

上一份 [3ec6ce33 记录](2026-10-07-3ec6ce33-linux-reliability.md) 之后、本记录之前，`8d8292fa` 上的一次运行 mixed-cluster 在 N=3 冻结时房间落账停在 7（期望 16）。原因是被冻结的进程正持有共用 SQLite 库的 WAL 写锁，存活进程的写入一直等锁；`d12a3841` 让 C2、C3、C6 冻结前避开写锁窗口（[BENCH 第 3.5 节 C2](../BENCH.md)），本记录是修正后的首次完整运行。

## 命令

```bash
# 控制容器内，/src 为检出 d12a3841 的独立克隆
apt-get install -y procps e2fsprogs
cargo build --locked --release -p kxed-bench --bins
for step in resident-orchestrator task-partition db-outage slow-disk disk-full mixed-cluster rooms-cluster fly-cluster; do
  cargo xtask reliability --only "$step"
done
```
