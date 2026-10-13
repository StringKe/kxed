---
type: rules
name: testing-contract
description: 测试必须证明的合同、禁止的断言方式和新增能力的覆盖要求
priority: high
---

测试只通过公开 API、编译结果、真实进程行为、协议 round-trip、状态、错误、metrics 或退出结果证明合同；禁止读源码文本、注释或函数拼写断言实现存在，禁止用生成 consumer source string 代替真实 package 验证。

- 新增配置进入 typed `ConfigSection`，覆盖 source precedence、错误脱敏和 fail-closed。
- 新增 Plugin 覆盖 dependency、readiness、task ownership、resident 归属、rollback（含 `start` 中途失败与被取消）、`begin_drain` 与 `drain` 两轮和 shutdown；实现 `check_config` 或 `check_type_config` 时证明同一份错误配置在 `config check` 预检与 `start` 中给出同一结论。
- 改动 Resident 或放置逻辑时覆盖归属唯一、`activate` 从存储重建、quorum 未成立时 `Unavailable`，多进程行为用真实进程证明 crash 与 SIGSTOP；网络分区用 `kxed-resident-orchestrator` docker 放置的 R10 证明（`docs/BENCH.md` 第 3.5 节），多机 ssh 放置的分区设 `KXED_BENCH_SSH_NETFILTER=1` 运行（`benchmark/aws/README.md`），没有运行时标 `UNKNOWN`。
- 新增不可信输入的解码入口时，同时在 `fuzz/src/lib.rs` 的 `TARGETS` 登记 fuzz target 并补种子。fuzz 发现的崩溃在所属 crate 补最小化输入单测，样本放进 `fuzz/regressions/<target>/`，由 `cargo xtask fuzz replay` 回放。
- 修复一类错误时搜索全部同模式位置。
- 只在 `services rounds` 等真实环境运行的 ignored 用例，缺必需变量时用 `expect` 或 `panic` 失败，不打印 UNKNOWN 后 return，否则缺环境会被计为通过。

时序用例约定：

- 真实存储用例不用本机 sleep 等存储时钟到期，改用公开 API 立即触发（renew 1ms、保留期 1ms），再在 `STORAGE_SETTLE`（30s）内用 `until_async` 轮询可观测结果；要证明「尚未到期」时，用同保留期的独立记录作因果见证，或断言接手者此刻领不到。
- 被测范围之外的期限用 `UNTESTED_LEASE`（1h）与 `UNTESTED_DEADLINE`（30s），`CommitUnknown` 用 `submit_idempotently` 按幂等键收敛。
- 等待事件的守护上限统一用 `EVENT_LIMIT`（55s，低于 nextest 的 60s），不逐个调大。
- `EVENT_LIMIT`、`STORAGE_SETTLE`、`UNTESTED_LEASE`、`UNTESTED_DEADLINE` 只在 `kxed_core::testing`（facade 经 `kxed::testing` 再导出）定义一次，测试 import 使用；`cargo xtask code-shape` 拒绝本地重定义与 55s 字面量副本，路径含 `tests` 目录的文件还不能写与这四个期限同值的 `const Duration`，也不能写 `timeout(Duration::from_*(..), settled(..))`；路径含 `tests` 目录、文件名为 `tests.rs` 或以 `_tests.rs` 结尾的文件不能写以 `let` 开头的 `Instant::now() + Duration::from_*(N)` 轮询期限，或第一个实参是字面量的裸 `timeout(` 与 `.recv_timeout(`，或实参含字面量的 `connect_timeout(`、`set_read_timeout(Some(..))` 与 `set_write_timeout(Some(..))`（秒级任意值，毫秒 ≥1000），也不能把 `.elapsed()` 或由 `let x = ...elapsed()` 赋值的变量用 `<`、`<=` 与字面量 `Duration` 比较（亚秒值同样拦，`while` 条件除外）；改用 `EVENT_LIMIT`、`STORAGE_SETTLE`、`geometric_midpoint` 或具名常量。源文件内联的 `#[cfg(test)] mod tests` 不在守卫范围内，同样遵守这条约定。
- 耗时上下界改为断言因果；只在区分相差 5 倍以上的两个期限时保留上界，并取两者的几何中点。
- 不用 tokio paused time 修真实库用例：运行时空闲时会自动跳过 timer，测不到真实存储的时钟。

harness 用 `kxed::testing::PluginHarness`（facade 或 `kxed-core` 的 `testing` feature）。
