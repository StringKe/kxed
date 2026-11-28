---
description: 测试必须证明的合同、每个用例要守住的行为、禁止的断言方式、同步原语的 loom 模型和新增能力的覆盖要求
---
测试只通过公开 API、编译结果、真实进程行为、协议 round-trip、状态、错误、metrics 或退出结果证明合同；禁止读源码文本、注释或函数拼写断言实现存在，禁止用生成 consumer source string 代替真实 package 验证。

- 新增配置进入 typed `ConfigSection`，覆盖 source precedence、错误脱敏和 fail-closed。
- 新增 Plugin 覆盖 dependency、readiness、task ownership、resident 归属、rollback（含 `start` 中途失败与被取消）、`begin_drain` 与 `drain` 两轮和 shutdown；实现 `check_config` 或 `check_type_config` 时证明同一份错误配置在 `config check` 预检与 `start` 中给出同一结论。
- 改动 Resident 或放置逻辑时覆盖归属唯一、`activate` 从存储重建、quorum 未成立时 `Unavailable`，多进程行为用真实进程证明 crash 与 SIGSTOP；网络分区用 `kxed-resident-orchestrator` docker 放置的 R10 证明（`benchmark/docs/BENCH.md` 第 3.5 节），多机 ssh 放置的分区设 `KXED_BENCH_SSH_NETFILTER=1` 运行（`benchmark/aws/README.md`），没有运行时标 `UNKNOWN`。
- 新增不可信输入的解码入口时，同时在 `fuzz/src/lib.rs` 的 `TARGETS` 登记 fuzz target 并补种子。fuzz 发现的崩溃在所属 crate 补最小化输入单测，样本放进 `fuzz/regressions/<target>/`，由 `cargo xtask fuzz replay` 回放。
- 修复一类错误时搜索全部同模式位置。
- 只在 `services rounds` 等真实环境运行的 ignored 用例，缺必需变量时用 `expect` 或 `panic` 失败，不打印 UNKNOWN 后 return，否则缺环境会被计为通过。

每个用例必须守住一条预期行为：行为不变时它不用改，行为回退时它一定失败，其他情况下都不失败。下面几类用例要删掉，或者改写成断言行为的形式，清理步骤见 `prune-tests` skill：

- 守着已删除的代码：例如断言删掉的功能、API 或旧路径仍然不存在。把它们加回来是一次决定，不是回退。仓库要求的旧名零命中检查交给 `cargo xtask docs-check` 与 `code-shape` 的机械规则。
- 什么也守不住：
  - 断言类型系统已经保证的事。
  - mock 了被测单元，再断言 mock 的返回值。
  - 断言 std、tokio、serde 这类依赖自身的行为。
- 绑定实现：
  - 期望值用与实现同一套逻辑算出。
  - 断言私有字段、`pub(crate)` 的内部状态、内部调用顺序，或调了哪个 helper。
- 副本：与另一个用例守同一条行为。四类存储共用的合同用例放进 `storage_contract` 由各后端各跑一遍，不在单个后端再写一份同样的断言。

下面几类守的是合同，不按上面几条删：

- wire、存储与客户端生成的 golden 字节。
- trybuild 与 `compile_fail` 对宏报错的断言，它们守的是宏的报错行为。
- xtask 门禁规则自己的用例。
- `kxed::testing` 以及各 crate 的 `testing` feature 是给应用用的公开测试支持，属于产品代码。

只为被删用例存在的生产代码一起删掉，例如 `#[doc(hidden)]` 的测试入口和只给测试读的访问器。保留下来的用例如果还在用这类入口，先改成经公开 API 触发；做不到时保留入口，并在 CHANGELOG 里登记。

自写的同步原语与无锁结构用 [loom](https://docs.rs/loom/latest/loom/) 检查线程交错下的不变量，不靠循环运行或加负载碰运气。门禁按 `LOOM_MAX_PREEMPTIONS=3` 运行，所以覆盖的是每处至多 3 次抢占的交错，不是全部交错；单个模型默认 1000 个分支上限（`LOOM_MAX_BRANCHES`），超限时 loom 自己 panic，缩小并发规模而不是放宽上限。适用范围：

- 用 `compare_exchange`、`fetch_update`，或按 Acquire 与 Release 配对的计数器、额度与槽位，例如 `crates/kxed/src/runtime/operations.rs` 的连接计数与 drain 标志、`crates/kxed/src/protocol/http/body_budget.rs`、`plugins/livecell/engine/src/runtime/upload/budget.rs`。
- 并发 flaky 的根因落在这类结构上时，先补 loom 模型复现，再修。

写法：

- cfg 名是 `kxed_loom`，不用 `loom`：tokio 在 `cfg(loom)` 下关掉 `net`，依赖图里的 tokio-tungstenite 随之编译失败。
- 依赖写成 `[target.'cfg(kxed_loom)'.dependencies]` 的 `loom = { workspace = true }`，不是 dev 依赖：lib 被别的 crate 编译时 `RUSTFLAGS` 同样打开这个 cfg，dev 依赖在那时不可见，`loom::sync` 解析失败。
- crate 内放一个 `sync` 模块，按 `cfg(kxed_loom)` 在 `loom::sync` 与 `std::sync`（或 parking_lot）之间切换；锁在 loom 下包成与 parking_lot 同形的 API，生产代码一处写法两边通用。
- 用例放进 `#[cfg(all(test, kxed_loom))] mod loom_model`，以 `loom::model` 包住，驱动真实的生产类型，不测复制出来的实现。与 tokio、IO 或时钟缠在一起的协议，把只含原子与锁的核心抽成小结构、时间作为参数注入后再建模。
- loom 的原子没有 const 构造，不能放进 `static`；静态限频这类结构改成实例，`static` 入口只在 `cfg(not(kxed_loom))` 下编译。
- 每个模型写完做一次变异验证：临时改错原子操作的顺序或把读改写拆成 load 加 store，确认用例失败后还原。变异验证的结果写进提交说明或汇报，逐条注明做过还是没做。
- 门禁步骤是 `cargo xtask gate --only loom`：对 manifest 里用 `[target.'cfg(kxed_loom)'.dependencies]` 声明了 loom 的成员逐个运行 `RUSTFLAGS="--cfg kxed_loom" LOOM_MAX_PREEMPTIONS=3 cargo test --locked --release --lib -p <成员> loom_model`，构建目录是 `target/loom`，单成员超过 900s 时按进程组结束 cargo 与它派生的测试二进制并 FAIL。成员清单与每个成员的用例数基线在 `tools/xtask/src/gate/loom.rs` 的 `BASELINE`：成员掉出清单、用例数少于基线、有用例被 `#[ignore]` 或过滤成 0 都判 FAIL，增删模型时同步改基线。
- `cfg(kxed_loom)` 已在 workspace 的 `unexpected_cfgs` 里登记，普通构建与 clippy 不受影响。

loom 只建模 std 线程与它替换掉的同步类型。tokio 运行时、async 调度、IO 与存储时钟仍按本文其他条款，用真实进程、协议与存储用例证明。Relaxed 的单线程内重排 loom 也覆盖不全。

时序用例约定：

- 真实存储用例不用本机 sleep 等存储时钟到期，改用公开 API 立即触发（renew 1ms、保留期 1ms），再在 `STORAGE_SETTLE`（30s）内用 `until_async` 轮询可观测结果；要证明「尚未到期」时，用同保留期的独立记录作因果见证，或断言接手者此刻领不到。
- 被测范围之外的期限用 `UNTESTED_LEASE`（1h）与 `UNTESTED_DEADLINE`（30s），`CommitUnknown` 用 `submit_idempotently` 按幂等键收敛。
- 等待事件的守护上限统一用 `EVENT_LIMIT`（55s，低于 nextest 的 60s），不逐个调大。
- `EVENT_LIMIT`、`STORAGE_SETTLE`、`UNTESTED_LEASE`、`UNTESTED_DEADLINE` 只在 `kxed_core::testing`（facade 经 `kxed::testing` 再导出）定义一次，测试 import 使用；`cargo xtask code-shape` 拒绝本地重定义与 55s 字面量副本，路径含 `tests` 目录的文件还不能写与这四个期限同值的 `const Duration`，也不能写 `timeout(Duration::from_*(..), settled(..))`；路径含 `tests` 目录、文件名为 `tests.rs` 或以 `_tests.rs` 结尾的文件不能写以 `let` 开头的 `Instant::now() + Duration::from_*(N)` 轮询期限，或第一个实参是字面量的裸 `timeout(` 与 `.recv_timeout(`，或实参含字面量的 `connect_timeout(`、`set_read_timeout(Some(..))` 与 `set_write_timeout(Some(..))`（秒级任意值，毫秒 ≥1000），也不能把 `.elapsed()` 或由 `let x = ...elapsed()` 赋值的变量用 `<`、`<=` 与字面量 `Duration` 比较（亚秒值同样拦，`while` 条件除外）；改用 `EVENT_LIMIT`、`STORAGE_SETTLE`、`geometric_midpoint` 或具名常量。源文件内联的 `#[cfg(test)] mod tests` 不在守卫范围内，同样遵守这条约定。
- 耗时上下界改为断言因果；只在区分相差 5 倍以上的两个期限时保留上界，并取两者的几何中点。
- 不用 tokio paused time 修真实库用例：运行时空闲时会自动跳过 timer，测不到真实存储的时钟。

harness 用 `kxed::testing::PluginHarness`（facade 或 `kxed-core` 的 `testing` feature）。
