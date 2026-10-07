# 2026-10-07 Linux reliability（3ec6ce33）

在本机 OrbStack 的 Linux VM 里，以 root 特权容器对 `3ec6ce33` 运行 `cargo xtask reliability` 全部 8 步。`mixed-cluster` 在判据修正后于 `77d0ebe4` 复跑，该提交相对 `3ec6ce33` 只改了 `tools/xtask/src/mixed_cluster` 与 `docs/BENCH.md`，被测 binary 的源码相同。

结论：8 步全部 PASS。

| 步骤 | revision | 耗时 | 判定 | 关键结果 |
| --- | --- | --- | --- | --- |
| `resident-orchestrator` | `3ec6ce33` | 1006s | PASS | 3 次都输出 `RESIDENT PASS`；R10 五种分区（session、gossip、both 双向，both 入向，gossip 出向）与 R11 间接连通分区都执行，没有 `partition=SKIP` |
| `task-partition` | `3ec6ce33` | 19s | PASS | Normal 与 MapReduce 完成，被隔离进程恢复后 `healed=true` |
| `db-outage` | `3ec6ce33` | 317s | PASS | 全部格子 PASS |
| `disk-full` | `3ec6ce33` | 1s | PASS | `PASS: disk-full` |
| `slow-disk` | `3ec6ce33` | 41s | PASS | N=1 与 N=3 各 3 轮冻结约 4000ms，`commit_unknown landed` 等于拒绝数、`replaced=0`，解冻后 8 至 167ms 恢复 |
| `rooms-cluster` | `3ec6ce33` | 52s | PASS | `PASS: rooms-cluster` |
| `fly-cluster` | `3ec6ce33` | 14s | PASS | `PASS: fly-cluster` |
| `mixed-cluster` | `77d0ebe4` | 230s | PASS | N=3 三个节点各做 SIGSTOP 与 SIGKILL；push 的 504 `push_unconfirmed` 共 12 次计为确认未知，`commit_unknown landed=0 replaced=0`，Cron 每 6s 6 次，房间 `settled unknown` 收敛到 0 |

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | `3ec6ce33`（`mixed-cluster` 为 `77d0ebe4`），本机 `git clone` 后检出该提交，工作树干净 |
| VM | OrbStack，Docker 29.4.0，内核 `7.0.14-orbstack-00380-ga7e0a2dc9535` aarch64，18 vCPU；开跑时 1 分钟 load average 1.45 |
| 控制容器 | `kxed-bench-controller:local`（Debian、rustc 1.98.1），`--privileged --network host --pid host`，挂载 `/var/run/docker.sock`；容器内另装 `procps` 与 `e2fsprogs` |
| 放置与变量 | 同 [2026-10-04 Linux 记录](2026-10-04-65070a3a-linux.md) 的 `KXED_BENCH_*` docker 放置；Task 分区用本轮专用的 `postgres:18.6-alpine` 容器，接在 `kxed-bench-lan`（172.29.77.250），运行后删除 |

## 运行中的问题

- 第一次运行时，控制容器镜像缺 `kill` 与 `mkfs.ext4`：`slow-disk` 记 UNKNOWN（needs mkfs.ext4），`mixed-cluster`、`rooms-cluster`、`fly-cluster` 报 `could not run kill`。2026-10-04 记录写明容器内要另装 `procps` 与 `e2fsprogs`，补装后这 4 步重跑。这是环境准备遗漏，与被测代码无关。
- 补装后的第一次 `mixed-cluster` 报 2 条 push 返回 504 `push_unconfirmed`。这是 `PushError::Unconfirmed` 的合同结局（候选进程被 SIGSTOP 时等不到确认，帧可能已送达，见 [SCALING](../SCALING.md)），判据此前只接受 push 的 404 离线。`77d0ebe4` 把它计为确认未知并同步 [BENCH 第 3.5 节 C6](../BENCH.md)，复跑 PASS。

## 命令

```bash
# 控制容器内，/src 为检出目标提交的独立克隆
apt-get install -y procps e2fsprogs
cargo build --locked --release -p kxed-bench --bins
cargo xtask reliability                                   # 3ec6ce33，8 步
cargo xtask reliability --only slow-disk                   # 3ec6ce33，补装工具后
cargo xtask reliability --only rooms-cluster               # 同上
cargo xtask reliability --only fly-cluster                 # 同上
cargo xtask reliability --only mixed-cluster               # 77d0ebe4，判据修正后
```
