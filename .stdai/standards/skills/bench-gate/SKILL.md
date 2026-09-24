---
type: skills
name: bench-gate
description: 运行 release 性能与 N>=10 多进程门禁，按 docs/BENCH.md 判定并保存独立验收记录
---

性能或 Fabric hot path 变化必须运行。读取终端结果并提炼指标，不创建或提交原始日志、逐条输出副本或日志摘要文件。

```bash
cargo build --locked --release -p kxed-bench --bins
./target/release/kxed-gates
KXED_N=10 ./target/release/kxed-orchestrator
./target/release/kxed-resident-orchestrator
./target/release/kxed-task-orchestrator
./target/release/kxed-event-orchestrator
```

`kxed-task-orchestrator` 需要 `KXED_TASK_BENCH_DATABASE_URL` 指向专用 PostgreSQL、MySQL、Redis 或 Valkey 数据源，四种后端分别运行。Redis/Valkey 使用 AOF `always` 和 `noeviction`。它用同一 binary 和业务 handler 验证 N=1/2/4/8/10 的持久完成吞吐、有序 MapReduce、进程参与和资源消耗，并在进程退出后清理独立 namespace。

## 证据规则

只有实际执行、与当前 revision、工作树、机器和命令对应的 release 结果才能判定 `PASS` 或 `FAIL`。阈值由 `docs/BENCH.md` 维护，实际结果按 `docs/verification/README.md` 汇总配置、指标、退出码和限制。debug 数字、历史 artifact 或单对 socket benchmark 不能替代完整门禁。没有当前 revision 的运行证据时，性能状态是 `UNKNOWN`。

## 资产边界

`benchmark/` 直接链接当前产品代码，属于根 workspace 并使用根 `Cargo.lock`。它不保存替代 runtime、传输原型或第二份 lockfile。N=1 与 N>1 使用同一应用源码和 API，测量 throughput、latency、allocation、queue bytes、backpressure、Task graph、fan-out 和 graceful shutdown。

bin 入口：`src/bin/gates/main.rs` 单进程功能与性能 gate，`src/bin/node/main.rs` 多进程被测 backend，`src/bin/orchestrator/main.rs` N=1 与 N>1 编排，`src/bin/resident_node/main.rs` resident 多进程被测 backend，`src/bin/resident_orchestrator/main.rs` resident 多进程 harness R0-R9（3 个真实 `kxed-resident-node` 进程，见 `docs/BENCH.md` 第 3.5 节）。固定预算和阈值以 `docs/BENCH.md` 为准。

`src/bin/task_orchestrator/main.rs` 是持久 Task 的真实 App 性能 harness，固定负载、资源设置和证据边界见 `docs/BENCH.md` 第 3.6 节。

`src/bin/event_orchestrator/main.rs` 用真实 App 进程测量 N=1/2/4/8/10 的传播和实际监听回调，覆盖多发布者、多载荷、慢监听者、队列容量、panic、崩溃重入与排空。固定负载和计数口径见 `docs/BENCH.md` 第 3.7 节。

## Done means

五个 release binary（`kxed-gates`、`kxed-orchestrator`、`kxed-resident-orchestrator`、`kxed-task-orchestrator`、`kxed-event-orchestrator`）均运行完成，持久 Task 的 PostgreSQL、MySQL、Redis 与 Valkey 结果分别记录。输出逐项对照 `docs/BENCH.md` 的阈值，验收记录与原始输出一致，不向规范追加执行流水账。
