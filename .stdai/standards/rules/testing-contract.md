---
type: rules
name: testing-contract
description: 测试必须证明的合同、禁止的断言方式和新增能力的覆盖要求
priority: high
---

测试只通过公开 API、编译结果、真实进程行为、协议 round-trip、状态、错误、metrics 或退出结果证明合同。禁止读取产品源码文本、注释或函数拼写来断言实现存在，禁止用生成 consumer source string 代替真实 package 和行为验证。

- 新增配置进入 typed `ConfigSection`，覆盖 source precedence、错误脱敏和 fail-closed。
- 新增 Plugin 覆盖 dependency、readiness、task ownership、rollback 和 shutdown。
- 修复一类错误时搜索全部同模式位置。

harness 用 `kxed::testing::PluginHarness`（facade `testing` feature 或 `kxed-core` testing feature）。
