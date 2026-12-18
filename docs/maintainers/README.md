# 维护手册

动手前先按[贡献指南](../../CONTRIBUTING.md)确认受影响的包和检查范围。接口或默认值有变化时，用[文档联动表](WRITING.md#哪些改动要一起写)找齐使用者能看到的入口。

## 按改动找维护入口

| 改动 | 先看哪里 | 交付时核对什么 |
| --- | --- | --- |
| 拆包、加依赖、移动源码 | [仓库布局](LAYOUT.md)和[各包职责](../../crates/README.md) | 依赖方向、公开导出、[上游补丁](../../third_party/README.md)及打包顺序 |
| 新增 Cargo 特性、插件或配置 | [插件开发](../../crates/core/docs/PLUGIN.md)、[现有插件](../../crates/plugins/docs/README.md)、[命名规范](NAMING.md) | [能力索引](../reference/CAPABILITIES.md)能找到入口，[配置参考](../reference/CONFIGURATION.md)有默认值、限制与环境变量 |
| 改接口或修复边界行为 | [规格](../reference/SPEC.md)、[错误参考](../reference/ERRORS.md) | 用调用者能观察到的输入和结果说明变化。成功、拒绝与恢复分别核对 |
| 调整页面、客户端或图片 | [客户端](../../clients/README.md)、[设计资料](../design/README.md)、[品牌资源](../brand/README.md) | 说明由谁实现、如何接入、哪些设计仍需宿主完成 |
| 写教程或示例 | [文档写法与检查](WRITING.md) | 从空工程执行，核对预期输出和失败路径，再从[文档首页](../README.md)检查能否找到 |
| 修改性能关键路径 | [测量方法](../../benchmark/docs/BENCH.md)、[历史数据](PERFORMANCE.md) | 同机对照、完整参数、适用的门槛以及无法比较的项 |
| 改停机、接管或升级行为 | [故障与恢复测试](RELIABILITY.md)、[部署恢复](../../deploy/RECOVERY.md) | 核对已接收的写入、探针状态、恢复时间和新旧版本兼容性 |

## 验证与发布

从[测试入口](../../tests/README.md)选择用例。[仓库工具](../../tools/README.md)和 [xtask 命令](../../tools/xtask/README.md)说明如何单独复验。准备发布时，先按[变更记录](../../CHANGELOG.md)检查升级影响，再对同一提交走完[发布流程](RELEASING.md)。
