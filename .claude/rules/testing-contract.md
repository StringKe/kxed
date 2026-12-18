---
description: 测试合同、无效用例判定、loom 建模与时序因果约定
---
测试只通过公开 API、编译结果、真实进程行为、协议 round-trip、状态、错误、metrics 或退出码证明合同；禁止读源码文本/注释断言实现，禁止用拼接 consumer source string 代替真实 package 验证。harness 使用 `kxed::testing::PluginHarness`。

按[测试目录](../../tests/README.md)选择最接近使用入口的用例。文档里的可执行工程走[教程检查](../../docs/maintainers/WRITING.md#验证)和 [README 消费者](../../CONTRIBUTING.md#readme-consumer)。记录结果时注明使用的包来源、特性和后端，区分编译通过、接纳成功与最终写入。

## 覆盖要求

- 新增配置进入 typed `ConfigSection`，覆盖 source precedence、错误脱敏与 fail-closed；实现 `check_config`/`check_type_config` 时证明 `config check` 与 `start` 结论一致。
- 新增 Plugin 覆盖 dependency、readiness、task/resident 归属、rollback（含 `start` 中途失败与取消）、`begin_drain`/`drain` 两轮与 shutdown。
- 改动 Resident/放置逻辑须用真实进程覆盖归属唯一、`activate` 重建、无 quorum `Unavailable`、crash 与 SIGSTOP；网络分区见 `benchmark/docs/BENCH.md` 第 3.5 节，未运行标 `UNKNOWN`。
- 新增不可信输入解码入口须在 `fuzz/src/lib.rs` 登记 target 并补种子；崩溃样本入 `fuzz/regressions/<target>/` 并补最小化单测。
- 修一类错误须搜索全部同模式位置；真实环境 `#[ignore]` 用例缺变量时 `expect`/`panic` 失败，不打印 `UNKNOWN` 后 return。

## 用例有效性

每个用例须守住一条可回退的外部行为（清理流程见 `prune-tests` skill）：删去守已删除代码、测类型系统/第三方库/mock 返回值、绑定私有实现或重复的用例，并同步删除只为其存在的测试入口（`storage_contract` 统一承接多后端共用合同；golden 字节、trybuild/`compile_fail`、xtask 规则自测与公开 `testing` feature 保留）。

## 同步原语 loom 建模

自写 `compare_exchange`/`fetch_update` 或 Acquire/Release 配对的计数器/额度/槽位用 `loom` 建模（放 `#[cfg(all(test, kxed_loom))] mod loom_model`，禁用 `cfg(loom)` 由 `code-shape` 强制；依赖挂 `[target.'cfg(kxed_loom)'.dependencies]`）。每个新模型须做一次变异验证并记录结果，增删模型同步更新 `tools/xtask/src/gate/loom.rs` 的 `BASELINE`。

## 时序约定

- 共享期限常量与禁字面量等待由 `cargo xtask code-shape` 强制（内联 `#[cfg(test)]` 同样遵守）。
- 真实存储用例不用本机 sleep 等时钟到期，也不用 tokio paused time；改用公开 API 触发后在 `STORAGE_SETTLE` 内用 `until_async` 轮询，耗时断言改写为因果或 5 倍以上差值的几何中点。
