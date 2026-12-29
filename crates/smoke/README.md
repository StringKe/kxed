# 真实进程测试

在仓库根目录运行 `cargo test --locked -p kxed-smoke`，检查进程启动、信号退出、配置错误和命令退出码。该包仅用于仓库内部测试。下表中的进程用例要求 Unix，其他平台可能显示零个用例。

| 要复现的问题 | 选择的测试目标 | 核对点 |
| --- | --- | --- |
| 启动、端口冲突、信号与插件失败 | [`--test process`](tests/process.rs) | 进程真实退出、状态码、错误输出和耗时 |
| 多实例成员和节点故障 | [`--test cluster`](tests/cluster.rs) | 节点互见，暂停期间不响应，恢复后探针可用，重启后 PID 更新 |
| 跨节点 WebSocket 推送 | [`--test realtime`](tests/realtime.rs) | 排除发送连接时其他连接仍能收到广播。断开指定用户后各节点连接都关闭 |
| 命令行输出和存储变化 | [`--test cli`](tests/cli/main.rs) | 同时检查退出码、结构化输出和再次查询后的状态 |

只测处理函数或局部配置时用 [`TestApp`](../../docs/reference/TESTING.md)。跨进程测试不能依赖主测试进程的虚拟时钟与事件捕获。

## 进程故障注入覆盖

`tests/process.rs` 单独启动主二进制，通过 `AddrFile` 核对 PID 和实际地址。正常启动后验证 `/readyz`、`/healthz`、`/hi` 返回 200，发送 SIGTERM 后检查正常退出。端口冲突用例会预先占用端口，检查启动失败的原因。

| 环境变量 / Feature | 注入行为与断言结果 |
| --- | --- |
| `SMOKE_STALL=start` / `drain` | 卡住对应生命周期钩子：启动期收到 SIGTERM 必须回滚并正常退出；停机卡住时第二个 SIGTERM 须在 5 秒内强制非零退出 |
| `SMOKE_STALL=fail` / `fail-drain` | 就绪后令托管协程报错：进程须自行停机并以非零码退出，且首个 SIGTERM 不打断排空 |
| `SMOKE_STALL=misconfigured` | 令插件 `check_config` 失败：验证 `config check`、`serve` 与启动档命令统一被预检拦截 |
| `SMOKE_SECURITY` | 挂载 `SecurityPlugin`，复用同一套子进程断言验证官方安全插件配置预检 |
| `--features fabric-failure` + `SMOKE_FABRIC_FAILURE` | 就绪后经 `FabricHandle::inject_task_failure` 模拟网格后台协程崩溃，断言进程自动停机并输出 `plugin failed terminally`（由 `cargo xtask fabric-failure-smoke` 调用） |
| `--features task-postgres,task-mysql,task-redis` | `tests/cli/storage_outage.rs` 将存储指向拒绝连接或黑洞端口，验证 `task list` 与启动档命令以退出码 69 结束且 `--json` 输出合规 |

另附辅助二进制 `without_main`（`src/bin/without_main.rs`），用于验证绕过 `#[kxed::main]` 直接调用 `App::run` 时传入 CLI 子命令会以退出码 64 拒绝并给出修复提示。

## 内置业务与命令测试面

主二进制同时挂载了供 `tests/cli/` 与 `tests/realtime.rs` 跨进程断言的最小声明：

| 模块文件 | 挂载的路由、任务与命令 | 验证目标 |
| --- | --- | --- |
| `src/ledger.rs` | 死信任务 `Settle`/`Refund`、重试无死信任务 `Remind`、事件 `Settled`（三种订阅）及对应触发路由 | `task list/show/cancel`、`task dead list/retry/purge`、`event list`、`routes`，以及双进程共享存储下的 `down`/`up` 与队列暂停同步 |
| `src/limits.rs` | 队列任务 `Narrow`、全局单并发 `Serial`、限速任务 `Metered`（`2/1h`）及状态查询路由 | `task queue update --concurrency` 动态调并发，以及双进程合计 `global_concurrency` 与 `rate` 配额 |
| `src/main.rs`、`src/realtime.rs` | 命名计划 `smoke-new-year`；原始 WebSocket 聊天室 `/realtime/chat` | `cron list/run`；真实进程下的 `broadcast(..).except(..)` 与 `disconnect_user` |
| `src/commands.rs` | `smoke greet`、`smoke settle`、`smoke hold`、`smoke crash`、`smoke refuse`、`smoke read`、`smoke identity` | 离线/启动档切换、信号中断退出码 130、panic/不可用退出码，以及环境变量 `fabric.psk` 不泄漏进命令进程 |
| `src/settings.rs`、`src/probe.rs` | 配置段 `smoke`（含敏感字段 `token`）；按 `SMOKE_PROBE` 条件挂载的 `ProbePlugin` | `config show` 敏感字段脱敏，以及插件命令/路由/`/stat` 段仅在注册后暴露 |

## 本地运行与关联门禁

按问题选一条命令。存储断连用例使用测试端口模拟故障，不需要让已有数据库停机。

```bash
cargo test --locked -p kxed-smoke --test process
cargo test --locked -p kxed-smoke --test cluster --test realtime
cargo test --locked -p kxed-smoke --test cli cron
cargo test --locked -p kxed-smoke --features fabric-failure
cargo test --locked -p kxed-smoke --features task-postgres,task-mysql,task-redis --test cli storage_outage
```

排查定时计划时，`cron` 用例同时比较手动执行前后的计划游标。排查集群故障时，先记录各节点的 `log_path`、地址和 PID，重启后按新地址重试。进程清理会移除临时目录，需要保存的诊断信息在用例结束前取出。

零配置默认端口冒烟由 `cargo xtask default-process-smoke` 执行，带压测流量的滚动停机由 `cargo xtask shutdown-load` 执行，HTTP 吞吐基线对照见 [`benchmark/`](../../benchmark/README.md) 与 [`BENCH.md`](../../benchmark/docs/BENCH.md)。
