---
type: skills
name: bench-gate
description: 运行 release 性能与 N>=10 多进程门禁，并按证据规则更新 docs/BENCH.md
---

性能或 Fabric hot path 变化必须运行，并保留原始输出。

```bash
cargo build --locked --release -p kxed-bench --bins
./target/release/kxed-gates
KXED_N=10 ./target/release/kxed-orchestrator
./target/release/kxed-resident-orchestrator
```

## 证据规则

只有与当前 revision、工作树、机器和命令对应的 release 原始结果才能更新 `docs/BENCH.md` 的 `PASS` 或 `FAIL`。debug 数字、历史 artifact 或单对 socket benchmark 不能替代完整门禁。没有当前 revision 的 release 原始输出时，性能状态是 `UNKNOWN`。

## 资产边界

`benchmark/` 直接链接当前产品代码，属于根 workspace 并使用根 `Cargo.lock`。它不保存替代 runtime、传输原型或第二份 lockfile。N=1 与 N>1 使用同一应用源码和 API，测量 throughput、latency、allocation、queue bytes、backpressure、Task graph、fan-out 和 graceful shutdown。

bin 入口：`src/bin/gates.rs` 单进程功能与性能 gate，`src/bin/node.rs` 多进程被测 backend，`src/bin/orchestrator.rs` N=1 与 N>1 编排，`src/bin/resident_node.rs` resident 多进程被测 backend，`src/bin/resident_orchestrator.rs` resident 多进程 harness R0-R5（3 个真实 `kxed-resident-node` 进程，见 `docs/BENCH.md` 第 3.5 节）。固定预算和阈值以 `docs/BENCH.md` 为准。

## Done means

三个 release binary（`kxed-gates`、`kxed-orchestrator`、`kxed-resident-orchestrator`）均运行完成，输出逐项对照 `docs/BENCH.md` 的阈值，`docs/BENCH.md` 的状态与本次原始输出一致。
