---
type: rules
name: testing-contract
description: 测试必须证明的合同、禁止的断言方式和新增能力的覆盖要求
priority: high
---

测试只通过公开 API、编译结果、真实进程行为、协议 round-trip、状态、错误、metrics 或退出结果证明合同；禁止读源码文本、注释或函数拼写断言实现存在，禁止用生成 consumer source string 代替真实 package 验证。

- 新增配置进入 typed `ConfigSection`，覆盖 source precedence、错误脱敏和 fail-closed。
- 新增 Plugin 覆盖 dependency、readiness、task ownership、resident 归属、rollback（含 `start` 中途失败与被取消）、`begin_drain` 与 `drain` 两轮和 shutdown。
- 改动 Resident 或放置逻辑时覆盖归属唯一、`activate` 从存储重建、quorum 未成立时 `Unavailable`，多进程行为用真实进程证明 crash 与 SIGSTOP；网络分区用 `kxed-resident-orchestrator` docker 放置的 R10 证明（`docs/BENCH.md` 第 3.5 节），多机 ssh 放置的分区标 `UNKNOWN`。
- 新增不可信输入的解码入口时，同时在 `fuzz/src/lib.rs` 的 `TARGETS` 登记 fuzz target 并补种子。fuzz 发现的崩溃在所属 crate 补最小化输入单测，样本放进 `fuzz/regressions/<target>/`，由 `cargo xtask fuzz replay` 回放。
- 修复一类错误时搜索全部同模式位置。

harness 用 `kxed::testing::PluginHarness`（facade 或 `kxed-core` 的 `testing` feature）。
