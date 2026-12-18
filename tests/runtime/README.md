# 验证默认启动与退出

在支持 SIGTERM 的系统上，从仓库根目录运行下列命令。它依次启动 `full-backend`、`hello`，最后离线检查 `fly-tenant` 的配置。

```bash
cargo xtask default-process-smoke
```

## 启动前

命令先检查本机回环端口，再构建示例。`full-backend` 和 `hello` 分别在临时工作目录启动，清除继承的环境变量，退出后重新检查端口能否绑定。默认端口见 [full-backend 配置](../../examples/full-backend/config/)。

| 协议 | 默认端口 | 指定起始端口后的偏移 |
| --- | --- | --- |
| HTTP 与 WebSocket | TCP 8080 | 0 |
| 业务 TCP | TCP 9443 | 1 |
| 业务 UDP | UDP 9444 | 2 |
| Fabric 会话 | TCP 7900 | 3 |
| Fabric 成员发现 | UDP 7901 | 4 |

端口被占用时可以为这次运行另选起始端口，避免影响正在运行的服务。

```bash
KXED_SMOKE_PORT_BASE=28080 cargo xtask default-process-smoke
```

[端口分配](../../tools/xtask/src/support/smoke_ports.rs)接受 `1024..=49127`，给默认进程、两个 Livecell 节点和两个 Task 节点共留 25 个连续端口。本命令只用前 5 个。设置后会注入监听地址，若要核对默认配置，释放默认端口后取消该变量再运行。

## 运行时检查

若进程已启动后检查失败，[测试程序](../../tools/xtask/src/default_process_smoke/mod.rs)会清理子进程并输出日志末尾。先根据首个失败的协议或指标定位，保留命令输出，临时目录在退出后会被回收。

### full-backend

| 检查 | 通过条件 |
| --- | --- |
| 1. 端口监听 | 端口可达，尝试再次绑定时返回 `AddrInUse` |
| 2. 全协议往返 | 调用 `protocol-smoke`（不带 `--wait-for-cron`）验证 HTTP、WebSocket、TCP、UDP、立即与延迟 Task、MapReduce、Event 与 Presence |
| 3. 动态 Cron 注册 | 持 operator JWT 调用 `POST /cron/tick` 创建每秒触发计划（刚就绪时的 503 在 10s 内自动重试，不等待整分 `:00/:30` 静态心跳） |
| 4. Resident 计分结算 | 向 `POST /rooms/default-smoke/score` 提交 7 分，20s 内房间快照前缀为 `round=1 pending=0 settled=7`。`/metrics` 满足 `kxed_resident_tick_total>0`、`kxed_resident_tick_error_total=0`、`kxed_placement_primed=1` 与 `kxed_resident_call_total{outcome="ok"}>=3` |
| 5. Cron 触发确认 | 35s 内 `/metrics` 满足 `kxed_task_cron_occurrence_total{outcome="accepted"}>0` 且 `kxed_task_start_total{mode="normal",trigger="cron"}>0` |
| 6. 单节点拓扑指标 | `/metrics` 上 `kxed_fabric_live_nodes=1` 且 `kxed_fabric_sessions=0` |
| 7. 停机 | 进程收到 SIGTERM 后 20 秒内以退出码 0 结束，端口可以复用 |

### hello

1. 请求 `/`，应收到 200 和 `hello from kxed`。
2. 执行 `down --force`，确认写入 `kxed-maintenance`，再次请求应收到 503。
3. 执行 `up`，确认恢复 200。发送 SIGTERM，进程应在 20 秒内以退出码 0 结束。

### fly-tenant

测试程序提供 SQLite 地址和临时的 `KXED__FLY__ACCOUNTS__TOTP_KEY`，`config check` 应成功。移除密钥后应失败，报错中要指出缺少的键。这一步不连接数据库，也不启动 Fly 服务。

## 终局失败

单独运行 `cargo xtask fabric-failure-smoke`，它会构建带 `fabric-failure` 特性的 `kxed-smoke`，并在就绪后注入一次 Fabric 任务故障。子进程须在 20 秒内自行以非零状态退出，日志须包含注入、终局失败及其来源和原因。仅有非零退出码无法通过[检查](../../tools/xtask/src/fabric_failure_smoke.rs)。

## 多节点测试

以上两条命令只验证单节点。按故障类型选择其他检查。

- `cargo xtask livecell-cluster-smoke` 与 `cargo xtask task-cluster-smoke` 分别验证双节点的会话重挂和共享任务存储接管。
- 节点被 `SIGKILL` 终止或被 `SIGSTOP` 暂停后的接管见 [Resident 多进程验证](../../benchmark/docs/BENCH.md#35-resident-多进程门禁)。
- 测试业务连续性用 `cargo xtask rooms-cluster`、`mixed-cluster` 或 `fly-cluster`。注入数据库断连和磁盘故障用 `db-outage`、`disk-full` 或 `slow-disk`。参数见 [xtask 命令说明](../../tools/xtask/README.md)。
