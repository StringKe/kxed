# 2026-09-29 全能力混合负载下逐一 crash 与 SIGSTOP

`cargo xtask mixed-cluster` 连续 10 次 PASS。full-backend 在 N=1 与 N=3 下持续承受 Task、Event、push、广播、房间计分与 Cron 负载，每个进程依次经历 SIGSTOP 与 SIGKILL。每次恢复后各项检查都成立：

- 负载没有出现 200、503、连接失败与离线 push 以外的应答。
- 接纳的持久 Task 全部成功。
- 房间没有重复入账。
- Cron 在全集群只由一个进程触发，且没有停摆。
- WebSocket 跨进程 push、TCP 与 UDP 都可用。
- 日志里没有 panic。

判据见 [BENCH 第 3.5 节](../BENCH.md#35-resident-多进程门禁) C6 段落。

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | `6b873ecf` 加本记录同一 commit 中的 `tools/xtask/src/mixed_cluster/` |
| 机器 | macOS 本机，debug 构建的 `kxed-full-backend`，回环网络 |
| Task 存储 | 进程共用一个 SQLite 文件，租期 3s，轮询 50ms |

## 运行

```bash
for i in {1..10}; do cargo xtask mixed-cluster; done
```

10 次都输出 `PASS: mixed-cluster`，每次约 4 分钟。每次运行有 N=1 的 3 个检查点，以及 N=3 的 7 个检查点：基线加 3 个进程各做 SIGSTOP 与 SIGKILL。

## 观测

| 项 | 10 次运行中的值 |
| --- | --- |
| Cron 6s 触发次数 | 100 个检查点全部为 6 |
| Task 提交与 Event 发射的 503 或连接失败 | 0 |
| push 与广播的 503 | 每次运行累计 77 到 219 次，全部在 N=3 故障窗口内 |
| N=1 push 离线（404 `NoRoute`） | 探测 uid 没有连接时出现，约占 push 负载一半 |
| N=3 push 离线 | 0 |
| 单个检查点内接纳后验证成功的 Task | 1 到 2495 个，全部 `succeeded`，没有 `lost` |
| 负载请求最慢耗时 | 99ms |

负载在发信号前把目标进程移出投递列表，因此 Task 提交与 Event 发射没有打到被冻结或被杀的进程。push 与广播的 503 来自存活进程向故障进程上的连接投递。

N=3 下 push 给没有连接的 uid 返回 200，N=1 下返回 404 `NoRoute`。原因是多进程时本机不知道 uid 在别的进程上是否有连接，只能按 presence 路由投递。这两种应答都符合 push 的合同。

## 结论

- 没有发现框架缺陷。
- 本记录只覆盖本机回环与 debug 构建。网络分区属于 C7，不在本记录范围内。
