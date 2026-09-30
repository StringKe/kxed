# 2026-09-30 AWS 控制机 docker 放置 Resident R0-R10

`kxed-resident-orchestrator` 在 AWS 控制机上以 docker 放置连续运行 3 次，3 次都输出 `RESIDENT PASS`，退出码 0。每次都完整执行 R0-R10，其中 R10 注入五种 Fabric 网络分区，R2 与 R3 冻结并恢复 owner，R4 用 SIGKILL 杀掉 owner。判据见 [BENCH 第 3.5 节](../BENCH.md#35-resident-多进程门禁)。

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | `d2b20bf0` |
| binary | `amazonlinux:2023` 构建容器内 `cargo build --release --locked -p kxed-bench --bin kxed-resident-orchestrator --bin kxed-resident-node`；SHA-256 orchestrator `592822f1e417b2cce2f4067f20d2d8a068e1396731d210b6cba85c2f3ecf46b8`，node `5c34e3c25a913e1e408df659b0856138ec5701697648ed6aa5c17142e4a322c8` |
| 机器 | ap-south-1a 控制机 c7gd.2xlarge（8 vCPU），Docker 25.0.14 |
| 放置 | `KXED_BENCH_LAUNCHER=docker`，实例镜像 `amazonlinux:2023`，3 个容器分别绑定 cpuset 1、2、3，bridge 网络 `172.29.77.0/24`，binary 与共享目录以同路径挂载 |
| 分区 | `KXED_BENCH_DOCKER_NETFILTER_IMAGE` 为基于 `amazonlinux:2023` 安装 `iptables-nft` 的本地镜像 |
| 控制进程 | 以 root 运行。实例容器使用 `--pid=host` 且以 root 运行，非 root 控制进程发 SIGSTOP 会得到 `EPERM` |

## R10 结果

每行依次列出三次运行的值。接管耗时是切断到接任者第一次成功执行调用的区间，单位 ms。`isolated_executed` 是被隔离进程在切断后执行的调用数，全部发生在多数派接管之前。

| 平面 | 方向 | 少数派 degraded（ms） | 接管（ms） | isolated_executed | refused |
| --- | --- | --- | --- | --- | --- |
| session | 双向 | 2,875 / 2,924 / 2,872 | 19,936-20,068 / 20,064-20,065 / 20,339 | 1 / 1 / 1 | 132 / 133 / 134 |
| gossip | 双向 | 1,042 / 1,195 / 1,249 | 5,516-5,648 / 6,262-6,299 / 5,579-5,713 | 82 / 132 / 118 | 219 / 217 / 217 |
| 两者 | 双向 | 1,358 / 1,567 / 1,200 | 6,064-6,196 / 6,328-6,463 / 6,033-6,167 | 0 / 0 / 0 | 215 / 212 / 214 |
| 两者 | 只切 owner 入站 | 993 / 1,620 / 1,251 | 20,647-20,648 / 20,455-20,493 / 20,196 | 0 / 0 / 0 | 133 / 133 / 134 |
| gossip | 只丢 owner 发出 | 5,373 / 5,777 / 5,829 | 7,106-7,107 / 7,336-7,468 / 7,493 | 257 / 302 / 286 | 210 / 207 / 209 |

- 只切 session 与只切入站两个场景经静默排除接管，接管都晚于切断后 15s。多数派进程的 `silent_peers` 与 `excluded_peers` 在窗口内都达到 1。
- 其余三个场景按 gossip 判死接管，约 5.5 至 7.5s。
- 三次运行的账本都没有回退或重复，没有 409，同一 key 的 fence 严格递增。

## 其他场景

| 场景 | 三次运行 |
| --- | --- |
| R2 SIGSTOP 接管 | 5,778 / 6,016 / 5,779ms |
| R4 SIGKILL 接管 | 5,832 / 6,261 / 5,482ms |
| R7 冻结 owner 的迟到写入 | 接管 6,412 / 6,333 / 6,342ms，每次 1 个 handler 跑完，fence CAS 拒绝 1 次 |

R6 的 `/readyz` 断言未开启（`KXED_RESIDENT_READYZ` 未设置），只断言了 quorum 丢失后的 degraded。R8、R9、R5 均 PASS。

## 结论

5 个 R10 分区场景在 AWS 上 3/3 PASS，没有发现框架缺陷。3 个容器共享一台主机内核，分区用 netfilter 在各自网络命名空间内丢包。多机之间的物理网络分区与间接连通分区仍为 `UNKNOWN`，与 [RESIDENT.md](../RESIDENT.md) 的验证状态一致。

运行结束后，docker 网络 `kxed-c7`、netfilter 镜像与 `amazonlinux:2023` 镜像已删除，运行目录已移入 `/data/.trash/c7`。
