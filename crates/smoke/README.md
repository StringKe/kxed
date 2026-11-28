# 进程级冒烟验证（`kxed-smoke`）

`kxed-smoke` 是仓库内部的真实子进程冒烟测试包（`publish = false`，不对外发布），用于验证 `#[kxed::main]` 启动、信号优雅停机、故障回滚、配置预检以及全套内建与自定义 CLI 子命令的真实退出码。

## 进程故障注入覆盖

`tests/process.rs` 将主二进制作为独立操作系统子进程启动（全部监听绑定 `127.0.0.1:0` 并通过 `AddrFile` 核对 PID 与端口），除验证 `/readyz`、`/healthz`、`/hi` 200 与 SIGTERM 零码退出外，还通过环境变量注入生命周期故障：

| 环境变量 / Feature | 注入行为与断言结果 |
| --- | --- |
| `SMOKE_STALL=start` / `drain` | 卡住对应生命周期钩子：启动期收到 SIGTERM 必须回滚并正常退出；停机卡住时第二个 SIGTERM 须在 5 秒内强制非零退出 |
| `SMOKE_STALL=fail` / `fail-drain` | 就绪后令托管协程报错：进程须自行停机并以非零码退出，且首个 SIGTERM 不打断排空 |
| `SMOKE_STALL=misconfigured` | 令插件 `check_config` 失败：验证 `config check`、`serve` 与启动档命令统一被预检拦截 |
| `SMOKE_SECURITY` | 挂载 `SecurityPlugin`，复用同一套子进程断言验证官方安全插件配置预检 |
| `--features fabric-failure` + `SMOKE_FABRIC_FAILURE` | 就绪后经 `FabricHandle::inject_task_failure` 模拟网格后台协程崩溃，断言进程自动停机并输出 `plugin failed terminally`（由 `cargo xtask fabric-failure-smoke` 与 `gate` 调用） |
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

```bash
cargo test --locked -p kxed-smoke
cargo test --locked -p kxed-smoke --features fabric-failure
cargo test --locked -p kxed-smoke --features task-postgres,task-mysql,task-redis --test cli storage_outage
cargo run --locked -p kxed-smoke
```

零配置默认端口冒烟由 `cargo xtask default-process-smoke` 执行，带压测流量的滚动停机由 `cargo xtask shutdown-load` 执行，HTTP 吞吐基线对照见 [`benchmark/`](../../benchmark/README.md) 与 [`BENCH.md`](../../benchmark/docs/BENCH.md)。
