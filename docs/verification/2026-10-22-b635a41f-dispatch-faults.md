# 2026-10-22 本机 b635a41f dispatch 执行进程在调用途中被杀或冻结

`kxed-dispatch-orchestrator --faults`（[D-F](../RELIABILITY.md#d-f-dispatch-执行进程故障)）在本机两个真实 App 进程上运行四次，SIGKILL 与 SIGSTOP 两轮全部 PASS，没有修改框架代码。

| 项 | 结论 |
| --- | --- |
| D-F SIGKILL 轮 | PASS，4/4 |
| D-F SIGSTOP 轮 | PASS，4/4 |
| 编译与静态检查 | PASS |

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | 运行在 `b635a41f` 加本次改动的工作区上，改动提交后的第一个提交即本记录所在提交 |
| 主机 | macOS 27.0.1，Apple M5 Max，arm64，18 核，128 GiB；其他会话同时占用 CPU，开跑时 1 分钟负载约 10 |
| 工具链 | rustc 1.98.1（48a229cea），cargo 1.98.1 |
| binary | `cargo build --locked --release -p kxed-bench --bin kxed-dispatch-orchestrator`；第 4 次运行用提交的源码，SHA-256 `0a9fd41c590e94cdde83856edb88e032d130e0131414414fd1bc30988c511aec`；前 3 次用同一份源码 `cargo fmt` 之前的构建，SHA-256 `3de14853f0ed08bcf0345064d95c914c659e4595f855ab21d09f4ffce77d7a83` |
| 放置 | 本机放置（不设 `KXED_BENCH_LAUNCHER`），两个 App 进程各 1 个 Tokio 线程，Task 存储为各自的 `sqlite::memory:` |

## 负载规模

每轮新起一个两进程集群：进程 0 是唯一执行进程，进程 1 设 `tasks.execution.enabled = false` 只发起调用，两者 `dispatch.timeout` 为 3000ms。每轮 8 次在途调用，故障后的探测调用每 100ms 一次、上限 30s，每次调用的期限余量 1s。

## 结果

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `cargo check --locked -p kxed-bench --bin kxed-dispatch-orchestrator` | PASS | |
| `cargo xtask code-shape`、`cargo xtask docs-check` | PASS | |
| `./target/release/kxed-dispatch-orchestrator --faults`，第 1 次 | PASS | 输出 `DISPATCH_FAULTS PASS` |
| 同上，第 2 次 | PASS | |
| 同上，第 3 次 | PASS | |
| 同上，第 4 次 | PASS | 1 分钟负载约 12 |

四次运行的 `DISPATCH_FAULT` 一致：

| 轮 | 在途调用结局 | 在途调用最长耗时 | 故障到全部返回 | 冻结期间的探测 | 收敛 |
| --- | --- | --- | --- | --- | --- |
| SIGKILL | 8 次全部 `dispatch_interrupted`（`Indeterminate`） | 7 至 8ms | 0 至 1ms | 不适用 | 第 1 次探测即 `dispatch_no_executor`（`NotExecuted`） |
| SIGSTOP | 8 次全部 `dispatch_interrupted`（`Indeterminate`） | 1478 至 1489ms | 1478 至 1482ms | `dispatch_no_executor`（`NotExecuted`），0ms | SIGCONT 后第 6 至 7 次探测、508 至 612ms 回到原执行进程成功 |

SIGKILL 后内核关闭执行进程的连接，Fabric session 随即断开，在途调用立即以 `dispatch_interrupted` 返回。SIGSTOP 时连接仍在，Fabric 约 1.48s 后判定对端失联并关闭 session，早于 3s 的 `dispatch.timeout`，所以在途调用同样是 `dispatch_interrupted` 而不是 `dispatch_timeout`；冻结进程同时退出执行候选，冻结期间的新调用立即得到确定未执行的 `dispatch_no_executor`。四次运行中没有一次在途调用被报告为 `NotExecuted` 或 `Settled`。

第 1 次运行的原始行：

```text
DISPATCH_FAULT {"executor_pid":69969,"fault":"sigkill","frozen_probe":null,"in_flight":8,"in_flight_codes":{"dispatch_interrupted":8},"in_flight_returned_after_fault_ms":1,"max_in_flight_elapsed_ms":7,"settle_ms":0,"settle_probes":1,"settled":{"class":"NotExecuted","code":"dispatch_no_executor","pid":null}}
DISPATCH_FAULT {"executor_pid":70033,"fault":"sigstop","frozen_probe":{"class":"NotExecuted","code":"dispatch_no_executor","elapsed_ms":0},"in_flight":8,"in_flight_codes":{"dispatch_interrupted":8},"in_flight_returned_after_fault_ms":1482,"max_in_flight_elapsed_ms":1489,"settle_ms":508,"settle_probes":6,"settled":{"class":null,"code":null,"pid":70033}}
```

## 限制

| 项 | 状态 | 原因 |
| --- | --- | --- |
| `dispatch_timeout` 结局 | SKIP | 这两种故障下 Fabric 约 1.5s 判定失联，早于 3s 期限，在途调用不会走到期限；期限本身由 `crates/kxed/tests/integration/dispatch_deadline.rs` 的进程内用例覆盖 |
| docker 与多机 ssh 放置 | SKIP | 判据只看调用方的错误码、分类与耗时，不比较跨进程时刻，本机放置足以证明 |
| 完整 gate、真实库轮次 | SKIP | 只改 `benchmark/` 与文档，`cargo xtask services rounds --affected` 不选中轮次 |
