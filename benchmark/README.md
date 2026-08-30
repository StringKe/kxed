# benchmark

本目录包含当前 `kxed` 产品实现的 release 性能、容量和多进程行为门禁。所有 binary 都属于根 Cargo workspace，使用根 `Cargo.lock`，直接链接当前 `kxed`、`kxed-fabric` 和 `kxed-presence` 实现。

```bash
cargo build --locked --release -p kxed-bench --bins
./target/release/kxed-gates
KXED_N=10 ./target/release/kxed-orchestrator
```

`kxed-gates` 运行单进程、双端和 framework 门禁，随后完成 N=1/2/4/8/10 容量 sweep。F0 用一个真实 `App` 验证统一 config、plugin readiness、lifecycle、security header、memory session 和 JWT identity。F1 覆盖 immediate Job acceptance 到业务完成，F2 覆盖 delayed admission、可重试 cancel 和到期执行，F3 覆盖 MapReduce ordered reduce、主动取消、全 runtime partition 上限和本地零序列化。Job 与 MapReduce 门禁从公开 `/metrics` 复核最终资源归零和 outcome counter。

`kxed-node` 是多进程节点，`kxed-orchestrator` 编排真实 OS 进程。门槛、固定参数、结果语义和证据边界以 [`../docs/BENCH.md`](../docs/BENCH.md) 为准。

本目录不保存传输选型原型。新增 benchmark 必须调用产品公开或内部稳定实现，使用 release build，输出可机器判定的 PASS/FAIL，并为资源上限、退出路径和测量环境提供可复现证据。
