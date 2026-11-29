# 进程级运行时验证

本目录说明零环境单进程运行时冒烟门禁，统一入口为 `cargo xtask default-process-smoke`。该命令以空环境变量构建并启动真实的 `examples/full-backend` 与 `examples/hello` 子进程，不受调用方 shell 的 `KXED_*`、`ROLE` 或绑定地址变量干扰。

```bash
cargo xtask default-process-smoke
```

## 顺序断言阶段

运行前要求默认监听端口空闲，启动后按以下顺序执行端到端断言：

| 阶段 | 被测进程 | 核心操作与通过判据 |
| --- | --- | --- |
| 1. 端口监听 | `full-backend` | `examples/full-backend/config/` 声明的 `127.0.0.1:8080`、`9443`、`9444`、`7900`、`7901` 全部返回 `AddrInUse` 且本机可达 |
| 2. 全协议往返 | `full-backend` | 调用 `protocol-smoke`（不带 `--wait-for-cron`）验证 HTTP、WebSocket、TCP、UDP、立即与延迟 Task、MapReduce、Event 与 Presence |
| 3. 动态 Cron 注册 | `full-backend` | 持 operator JWT 调用 `POST /cron/tick` 创建每秒触发计划（刚就绪时的 503 在 10s 内自动重试，不等待整分 `:00/:30` 静态心跳） |
| 4. Resident 计分结算 | `full-backend` | 提交 `/rooms/default-smoke` 计分，20s 内房间快照前缀为 `round=1 pending=0 settled=7`；`/metrics` 满足 `kxed_resident_tick_total>0`、`kxed_resident_tick_error_total=0`、`kxed_placement_primed=1` 与 `kxed_resident_call_total{outcome="ok"}>=3` |
| 5. Cron 触发确认 | `full-backend` | 35s 内 `/metrics` 满足 `kxed_task_cron_occurrence_total{outcome="accepted"}>0` 且 `kxed_task_start_total{mode="normal",trigger="cron"}>0` |
| 6. 单节点拓扑指标 | `full-backend` | `/metrics` 上 `kxed_fabric_live_nodes=1` 且 `kxed_fabric_sessions=0` |
| 7. 维护切换与停机 | `full-backend`、`hello` | `hello` 验证默认 HTTP 响应体、无 Task 声明下的 `down --force`（落盘 `kxed-maintenance` 且 `/` 回 503）与 `up`（恢复 200）；随后两进程收到 SIGTERM 均在 20s 内以退出码 0 结束 |

## 职责边界

- 单进程范围：本门禁只覆盖 `N=1` 零环境进程的默认端口、协议往返与停机行为，不启动第二节点。
- 跨节点 Resident 接管：owner 的 `SIGKILL` 与 `SIGSTOP` 接管由 `kxed-resident-orchestrator` 验证（见 [BENCH 第 3.5 节](../../benchmark/docs/BENCH.md#35-resident-多进程门禁)）。
- 业务集群与故障注入：多进程业务连续性与底层故障由 `cargo xtask rooms-cluster`、`mixed-cluster`、`fly-cluster`、`db-outage`、`disk-full` 与 `slow-disk` 覆盖（见 [xtask 命令说明](../../tools/xtask/README.md)）。
