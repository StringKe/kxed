# benchmark

本目录提供 kxed 的 release 性能、容量和多进程行为验证。所有 binary 属于根 Cargo workspace，使用根 `Cargo.lock`，链接当前产品实现。

## 运行

```bash
cargo build --locked --release -p kxed-bench --bins
./target/release/kxed-gates
KXED_N=10 ./target/release/kxed-orchestrator
./target/release/kxed-resident-orchestrator
```

| 入口 | 用途 | 验收方法 |
|---|---|---|
| `kxed-gates` | 单进程、双端、framework 与 N=1/2/4/8/10 容量验证 | [B/F/C 门禁](../docs/BENCH.md#3-release-性能门禁) |
| `kxed-orchestrator` | 编排 `kxed-node`，验证 Fabric 的真实多进程行为 | [O 门禁](../docs/BENCH.md#34-多进程-fabric-门禁) |
| `kxed-resident-orchestrator` | 编排 `kxed-resident-node`，验证租约、接管、fence 和退出 | [R 门禁](../docs/BENCH.md#35-resident-多进程门禁) |
| `kxed-task-orchestrator` | 验证共享数据源下 Task 与 MapReduce 的完成吞吐和实例分担 | [D 门禁](../docs/BENCH.md#36-共享数据源的持久-task-门禁) |

持久 Task 门禁需要专用 PostgreSQL 或 MySQL 测试库。设置 `KXED_TASK_BENCH_DATABASE_URL` 后运行 `./target/release/kxed-task-orchestrator`，两种数据库分别验收。每轮使用独立 namespace，进程退出后清理该 namespace 的记录。

## 编排与诊断

| 环境变量 | 用途 |
|---|---|
| `KXED_N` | Fabric 编排的进程数，正式容量验收使用 10 |
| `KXED_NODE_BIN` | 覆盖 Fabric 节点 binary 路径，默认与 orchestrator 同目录 |
| `KXED_RESIDENT_NODE_BIN` | 覆盖 Resident 节点 binary 路径，默认与 orchestrator 同目录 |
| `KXED_RESIDENT_READYZ` | 设为 `1` 时增加 quorum 降级后的 readiness 检查 |
| `KXED_TASK_BENCH_DATABASE_URL` | 持久 Task 专用测试库连接串 |

Resident 编排失败会保留并打印临时目录。`node-<index>-<generation>.log` 保存进程 stderr，`store/` 保存带 fence 的实体状态。网络分区不在该门禁内。

阈值、负载、资源统计范围、完整命令与输出格式由 [性能与容量验收](../docs/BENCH.md) 维护，已执行结果保存在 [验收记录](../docs/verification/README.md)。新增 benchmark 必须调用产品公开或稳定的内部实现，使用 release build，以退出码和 PASS/FAIL 输出判定结果。
