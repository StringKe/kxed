# 验证默认启动与退出

在支持 SIGTERM 的系统上，从仓库根目录运行下列命令。它依次启动 `full-backend`、`hello`，最后离线检查 `fly-tenant` 的配置。

```bash
cargo xtask default-process-smoke
```

## 启动前

确认 `127.0.0.1` 上的 `8080`、`9443`、`9444`、`7900` 和 `7901` 端口空闲。端口来自 [full-backend 配置](../../examples/full-backend/config/)。

## 运行时检查

默认清空示例进程的环境变量。端口被占用时，可设置 `KXED_SMOKE_PORT_BASE`，改用从该值开始的 5 个连续端口。此时测试会为进程设置监听地址。

### full-backend

| 检查 | 通过条件 |
| --- | --- |
| 1. 端口监听 | 端口可达，尝试再次绑定时返回 `AddrInUse` |
| 2. 全协议往返 | 调用 `protocol-smoke`（不带 `--wait-for-cron`）验证 HTTP、WebSocket、TCP、UDP、立即与延迟 Task、MapReduce、Event 与 Presence |
| 3. 动态 Cron 注册 | 持 operator JWT 调用 `POST /cron/tick` 创建每秒触发计划（刚就绪时的 503 在 10s 内自动重试，不等待整分 `:00/:30` 静态心跳） |
| 4. Resident 计分结算 | 提交 `/rooms/default-smoke` 计分，20s 内房间快照前缀为 `round=1 pending=0 settled=7`；`/metrics` 满足 `kxed_resident_tick_total>0`、`kxed_resident_tick_error_total=0`、`kxed_placement_primed=1` 与 `kxed_resident_call_total{outcome="ok"}>=3` |
| 5. Cron 触发确认 | 35s 内 `/metrics` 满足 `kxed_task_cron_occurrence_total{outcome="accepted"}>0` 且 `kxed_task_start_total{mode="normal",trigger="cron"}>0` |
| 6. 单节点拓扑指标 | `/metrics` 上 `kxed_fabric_live_nodes=1` 且 `kxed_fabric_sessions=0` |
| 7. 停机 | 进程收到 SIGTERM 后 20 秒内以退出码 0 结束，端口可以复用 |

### hello

1. 请求 `/`，应收到 200 和 `hello from kxed`。
2. 执行 `down --force`，确认写入 `kxed-maintenance`，再次请求应收到 503。
3. 执行 `up`，确认恢复 200。发送 SIGTERM，进程应在 20 秒内以退出码 0 结束。

### fly-tenant

提供 SQLite 地址和 `KXED__FLY__ACCOUNTS__TOTP_KEY`，`config check` 应成功。移除密钥后应失败，报错中要指出缺少的键。

## 多节点测试

这条命令只验证单节点。按故障类型选择其他检查。

- 节点被 `SIGKILL` 终止或被 `SIGSTOP` 暂停后的接管见 [Resident 多进程验证](../../benchmark/docs/BENCH.md#35-resident-多进程门禁)。
- 测试业务连续性用 `cargo xtask rooms-cluster`、`mixed-cluster` 或 `fly-cluster`。注入数据库断连和磁盘故障用 `db-outage`、`disk-full` 或 `slow-disk`。参数见 [xtask 命令说明](../../tools/xtask/README.md)。
