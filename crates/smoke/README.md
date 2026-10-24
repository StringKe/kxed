# kxed-smoke

`kxed-smoke` 是进程级验证 crate，不是发布的 framework package。它只有一个 binary：用 `#[kxed::main]` 入口和 `kxed::App` 注册 `GET /hi`，经 `App::run` 启动完整 facade runtime，收到 SIGTERM 或 Ctrl-C 后关闭。

`tests/process.rs` 把这个 binary 作为真实子进程启动：HTTP 绑定一个空闲端口，业务 TCP、UDP 与 Fabric 绑定 `127.0.0.1:0`。`/readyz` 返回 200 之后还要 `/pid` 等于子进程 pid 才算就绪，端口被其他进程占走时换端口重启。测试要求 `/readyz`、`/healthz`、`/hi` 返回 200 与预期 body，未注册路径返回 404，SIGTERM 后退出码为 0。设置 `SMOKE_STALL=start` 或 `drain` 时 binary 额外注册一个卡在对应 hook 的 plugin：启动期收到 SIGTERM 必须回滚并以 0 退出，停机卡住时第二个 SIGTERM 必须在 5 秒内以非零码退出。`SMOKE_STALL=fail` 让一个 managed task 在 ready 之后失败，进程必须自行停机并以非零码退出；`fail-drain` 另外卡住 drain，停机中的第一个 SIGTERM 不得强制退出。`SMOKE_STALL=misconfigured` 让这个 plugin 的 `check_config` 失败：`config check`、`serve` 与启动档命令的退出码都必须是 78。`SMOKE_SECURITY` 设置时 binary 注册 `SecurityPlugin`（`kxed` 的 `security` feature），用同一组断言验证官方 plugin 的配置判定。它是 workspace 测试，由 `cargo xtask gate` 的 `test` 步骤运行。

binary 同时承载命令层的真实进程验证所需的声明，`tests/cli/` 用同一个 binary 执行命令并断言 stdout、stderr 与退出码：

| 声明 | 源码 | 用途 |
|---|---|---|
| 带 `dead_letter` 的 Task `Settle` 与 `Refund`（`POST /smoke/refund/{order}` 提交）；`POST /smoke/ledger/{open\|closed}` 开关，关闭时两者直接进死信；`GET /smoke/ledger` 返回 `Settle` 的执行计数 | `src/ledger.rs` | `task dead list/retry/purge` 的闭环，命令重放的 Task 由服务进程执行；`purge --all --name` 只清一个声明 |
| `POST /smoke/settle/{order}` 提交，`/smoke/settle/{order}/later` 延后 1 小时提交 | `src/ledger.rs` | `task list`、`task show`、`task cancel` |
| `reminders` 队列里带重试、不带死信的 Task `Remind`（`POST /smoke/remind/{order}` 提交），`GET /smoke/ledger` 的 `reminded` 是它的执行计数 | `src/ledger.rs` | 两个服务进程共用一份存储时，`down`、`up` 与 `task queue pause/resume` 在一处执行、两个进程都生效；「重试缺死信」告警在 `config check` 与 `serve` 下一致 |
| `narrow` 队列里停在闸门上的 Task `Narrow` 、声明 `global_concurrency = 1` 的 `Serial` 与声明 `rate = "2/1h"` 的 `Metered`（`POST /smoke/narrow/{order}`、`/smoke/serial/{order}`、`/smoke/metered/{order}` 提交，`POST /smoke/gate/{open\|closed}` 开关闸门），`GET /smoke/limits` 返回同时执行数、峰值、`Serial` 的执行起止时刻与本进程开始执行的 `Metered` 条数，`GET /smoke/queues/{name}` 返回队列当前生效的并发 | `src/limits.rs` | `task queue update --concurrency` 由命令进程写下后运行中的服务进程收紧与放开；两个服务进程合计同时只执行一条 `Serial`，一个窗口合计只开始 2 条 `Metered` |
| `App::cron_named("smoke-new-year", "0 0 0 1 1 *", ..)` | `src/main.rs` | `cron list`、`cron run` |
| Event `Settled` 与 `once`、`every_process`、`durable` 三个订阅，`POST /smoke/events/{order}` 发布；WebSocket 路由 `/smoke/ws` | `src/ledger.rs` | `event list`、`routes` |
| 应用命令 `smoke greet <name> [--times <n>] [--shout]`（离线）、`smoke settle <order>`、`smoke hold`（停在执行中等待信号） | `src/commands.rs` | 离线与启动档、参数校验、`--env`、130 退出码 |
| 只给出一种失败结局的命令：`smoke crash`（命令体 panic）、`smoke refuse`（返回 503）、`smoke read <path>`（离线，读不到文件时错误经 `?` 返回） | `src/commands.rs` | 退出码 70 与 69、`error:` 行带出 `?` 的原因；`SMOKE_STALL=start` 或 `drain` 下的 `smoke hold` 验证启动期信号的 130 与第二个信号的强制退出 |
| 启动档命令 `smoke identity`：报告命令进程的配置仓库里还有没有 `fabric.psk` 与 `fabric.psk_accept` | `src/commands.rs` | 经环境变量给出的集群 PSK 不进命令进程 |
| 应用配置段 `smoke`：`greeting`（缺省 `hello`）与 secret 字段 `token` | `src/settings.rs` | `config show` 脱敏、`config check` |
| `SMOKE_PROBE` 设置时注册 `ProbePlugin`：plugin 命令 `probe ping`、`Plugin::routes` 声明的 `GET /smoke/probe`、`/stat` 段落 `probe` | `src/probe.rs` | 命令与路由只在 owner plugin 注册时出现 |

第二个 binary `without_main`（`src/bin/without_main.rs`）自建 runtime 直接调 `App::run`，不经 `#[kxed::main]`：`tests/cli/without_main.rs` 带本 App 的命令词启动它，要求进程以 64 结束、stderr 指向 `#[kxed::main]` 且没有启动服务。`Cargo.toml` 的 `default-run` 保持 `cargo run -p kxed-smoke` 启动主 binary。

management 监听与地址文件由测试经环境变量给出（`KXED__SERVER__MANAGEMENT__BIND=127.0.0.1:0`、`KXED__SERVER__ADDR_FILE`），`stat --remote` 从地址文件读回实际端口。

`fabric-failure` feature 给 binary 加一个 Fabric 自有 task 失败的注入入口：feature 打开且设置 `SMOKE_FABRIC_FAILURE=<原因>` 时，binary 在 ready 后约 200 ms 经 `FabricHandle::inject_task_failure` 记录一次失败，这条路径与真实的 mesh、membership 循环退出相同。默认构建不含这段代码，`kxed-fabric` 的 `testing` feature 也不会进入默认依赖图，所以生产配置下不可达。feature 打开时 `tests/process.rs` 多一个用例，要求进程不等信号自行停机、以非零码退出，日志含 `plugin failed terminally` 与 `fabric: <原因>`；gate 的 `test` 步骤以 `--all-features` 运行，因此包含它。`cargo xtask fabric-failure-smoke` 以同一 feature 构建正式 binary 并单独执行同样的判定。

`task-postgres`、`task-mysql` 与 `task-redis` feature 只把对应的 Task 存储驱动编进 binary，不改变默认行为。打开后 `tests/cli/storage_outage.rs` 把存储 URL 指向回环上一个已关闭的端口和一个只监听不应答的端口，要求 `task list` 与启动档命令 `smoke settle` 以 69 结束、stdout 为空、`--json` 的错误文档写出 `exit` 69。用例不需要真实的库；gate 的 `test` 步骤以 `--all-features` 运行，因此包含三种后端。

```text
cargo test --locked -p kxed-smoke
cargo test --locked -p kxed-smoke --features fabric-failure
cargo test --locked -p kxed-smoke --features task-postgres,task-mysql,task-redis --test cli storage_outage
cargo run --locked -p kxed-smoke
```

`cargo run` 按零配置默认绑定启动，绑定地址用 `KXED__SERVER__HTTP__BIND` 等 `KXED__*` 环境变量覆盖。零环境变量、默认端口的进程 smoke 由 `cargo xtask default-process-smoke` 负责，带负载的 SIGTERM 停机与滚动替换由 `cargo xtask shutdown-load` 负责。kxed 与原生 Axum 的 HTTP 吞吐对照属于 [`benchmark/`](../../benchmark/README.md) 的 `kxed-gates --http-control`，运行与判读见 [`BENCH.md`](../../docs/BENCH.md)。

`publish = false` 因为它只服务本仓库的进程验证，不承载 stable framework 合同；产品 API 与合同由 `kxed-core`、`kxed` 与各 capability crate 定义。
