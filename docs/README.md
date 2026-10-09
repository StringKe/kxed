# kxed 文档

kxed 使用同一份 Rust 业务代码、同一个 binary 和同一套 API 运行一个或多个进程。本文按使用目的组织文档，并规定各类文档的职责。

## 开始使用

| 目的 | 文档 |
| --- | --- |
| 了解功能并运行最小 HTTP 应用 | [仓库 README](../README.md) |
| 逐步编写 HTTP、WebSocket、Task、Cron、Resident 与登录 | [上手教程](GUIDE.md) |
| 理解请求、任务、事件和有状态实体的区别 | [运行模型](MODEL.md) |
| 配置进程、Task 数据源和框架容量 | [配置参考](CONFIGURATION.md) |
| 运行完整应用或单项示例 | [示例目录](../examples/README.md) |
| 查术语 | [术语表](GLOSSARY.md) |
| 查看用户可见的行为变化 | [变更记录](../CHANGELOG.md) |
| 升级时按破坏性变化逐项迁移 | [升级指南](UPGRADING.md) |
| 从一个进程扩到多个进程 | [扩容指南](SCALING.md) |
| 查影响应用的已知问题与仓库验证缺口 | [已知问题](KNOWN-ISSUES.md) |
| 选型前确认哪些能力内置、可选或不做 | [产品规格第 1.1 节](SPEC.md#11-能力边界) |
| 阅读英文版 README、上手教程与运行模型 | [English](en/README.md) |

## 功能合同

| 主题 | 文档 |
| --- | --- |
| 公开 API、执行语义、错误和生命周期 | [产品规格](SPEC.md) |
| Task、Cron、Map 和 MapReduce 的存储与恢复 | [Task 存储协议](../capabilities/task/STORAGE.md) |
| Task 的 Redis 与 Valkey 存储 | [Redis 存储](../capabilities/task/REDIS.md) |
| Resident 的归属、接管、fence 和失败语义 | [Resident](RESIDENT.md) |
| 可撤销 token、session、JWT 与业务账户的职责 | [认证](AUTH.md) |
| 审计列、统一 actor id 与操作者作用域 | [审计字段](AUDIT.md) |
| Livecell 生命周期、浏览器事件、协议与多进程恢复 | [Livecell runtime](LIVECELL.md) |
| 字段、动作、表格、分页、详情与布局 | [SDUI 组件](SDUI.md) |
| Resource、CRUD、自定义动作、关联与 SeaORM | [Fly 应用层](FLY.md) |
| 全文检索、分析查询与各引擎能力 | [Search](../plugins/search/README.md) |
| 业务表到检索引擎的 outbox 同步、重建与乱序 | [Search 同步](../plugins/search/SYNC.md) |
| 容量、deadline 与 release 性能阈值 | [性能与容量验收](BENCH.md) |
| 信任边界、密钥与依赖安全 | [安全说明](../SECURITY.md) |

## 开发与扩展

| 目的 | 文档 |
| --- | --- |
| 理解内部结构与设计取舍 | [实现设计](DESIGN.md) |
| 设计 Panel、Dashboard、Manager 和 Admin 页面 | [Fly 设计规范](FLY-DESIGN.md) |
| 定位职责、依赖方向和测试归属 | [仓库布局](LAYOUT.md) |
| 理解 Fabric 的内部传输 | [Fabric transport](FABRIC-TRANSPORT.md) |
| 编写第三方 Plugin | [Plugin 指南](PLUGIN.md) |
| 从零实现 Fly CRUD 应用 | [Fly 教程](FLY-GUIDE.md) |
| 扩展字段、列、详情、Widget 和浏览器插件 | [SDUI 扩展指南](LIVECELL-COMPONENT.md) |
| 修改仓库并运行验证 | [贡献指南](../CONTRIBUTING.md) |
| 发布版本与 crate | [发布流程](RELEASING.md) |
| 查找设计参考来源 | [外部参考](REFERENCES.md) |

## 部署与验证

部署入口是 [部署指南](../deploy/README.md)。各环境分别维护 [Compose](../deploy/compose/README.md)、[EC2](../deploy/ec2/README.md)、[Kubernetes](../deploy/k8s/README.md) 和 [可观测性](../deploy/observability/README.md) 操作说明。

[测试目录](../tests/README.md) 说明行为验证的归属。[benchmark README](../benchmark/README.md) 说明性能程序的运行方法。[验收记录](verification/README.md) 保存与具体 revision、机器和命令绑定的结果，不能用来推断其他 revision 已通过。

## 维护与交接

kxed 由单人维护。接手维护或做较大改动前，按下表取得上下文；这些文档由 `docs-check`、`code-shape` 与 `manifest-check` 核对，与代码保持一致。

| 需要的上下文 | 入口 |
| --- | --- |
| 仓库约束、门禁与提交规范 | 根 `CLAUDE.md` 与 `AGENTS.md`（由 `.stdai/standards/` 生成）、[贡献指南](../CONTRIBUTING.md) |
| 每个目录与 crate 的职责、依赖方向和测试归属 | [仓库布局](LAYOUT.md) |
| 机制与取舍 | [实现设计](DESIGN.md) |
| 尚未发布的破坏性变化与迁移方式 | [变更记录](../CHANGELOG.md) 的 Unreleased 与 [升级指南](UPGRADING.md) |
| 影响应用的已知问题与仓库验证缺口 | [已知问题](KNOWN-ISSUES.md) |
| 某个 revision 实际跑过哪些验证 | [验收记录](verification/README.md) |
| 上游依赖补丁与删除条件 | [`third_party/README.md`](../third_party/README.md) |

按子系统的阅读顺序：

- Fabric：[运行模型](MODEL.md) -> [Fabric transport](FABRIC-TRANSPORT.md) -> [实现设计](DESIGN.md) 的 Fabric 章节 -> [性能与容量验收](BENCH.md) 的多进程门禁。
- Task 存储：[Task README](../capabilities/task/README.md) -> [Task 存储协议](../capabilities/task/STORAGE.md) -> [Redis 存储](../capabilities/task/REDIS.md) -> [贡献指南](../CONTRIBUTING.md) 的本地测试服务与真实库轮次。
- Livecell：[Livecell runtime](LIVECELL.md) -> [SDUI 组件](SDUI.md) -> [Fly 应用层](FLY.md) -> [Fly 设计规范](FLY-DESIGN.md) -> [SDUI 扩展指南](LIVECELL-COMPONENT.md)。

## 文档职责

| 文档类型 | 内容 | 维护方式 |
| --- | --- | --- |
| README | 用途、依赖、最短运行方法和后续入口 | 根 README 介绍产品；子目录 README 介绍本目录 |
| 教程与操作指南 | 前提、步骤、可运行示例、预期结果和故障处理 | 按使用顺序编写，链接详细合同；[上手教程](GUIDE.md) 与 [Fly 教程](FLY-GUIDE.md) 的代码由门禁 `guide-check` 步重建、编译并运行验证命令，[SDUI 扩展指南](LIVECELL-COMPONENT.md) 第 1 节的工程同样重建并编译，标文件的句式见[贡献指南](../CONTRIBUTING.md#本地门禁) |
| 英文版 | `en/` 下的 README、GUIDE 与 MODEL | 只翻译散文，标题层级与编号、代码块与中文版一致，由 `docs-check` 核对 |
| 升级指南与变更记录 | 破坏性变化的迁移步骤；CHANGELOG 每条一行加链接 | CHANGELOG 的破坏性变化条目必须链接 UPGRADING 的小节 |
| 已知问题 | 分两部分：影响应用的未修复缺陷与缺少验证证据的项目，以及仓库自己的测试与验证轮次还欠的工作；每行写影响和解除条件 | 修复或补齐证据后删除对应行 |
| 产品与 API 合同 | 行为、输入输出、默认值、限制和失败语义 | 描述当前接口，不记录实现过程；`rust` 代码块由 crate 的 `src/lib.rs` 引入 doctest 编译，不能单独编译的写 `rust,ignore` 并在 fence 上一行写理由，由 `docs-check` 核对 |
| 设计 | 所有权、机制、约束和选择理由 | 解释实现如何满足合同，链接配置与操作说明 |
| 验收规范 | 检查方法、固定阈值和判定条件 | 不混入某次运行的结果 |
| 验收记录 | revision、环境、命令、结果、原始输出和限制 | 保留历史身份，明确证据适用范围 |

同一细节由一处主文档维护，其他文档链接引用。变更行为时同步合同、相关教程和示例；移动章节时同步 Markdown 链接、锚点与 AI reference。删除失效内容，不追加修改过程、工作日志或重复副本。

AI 规则源位于 `.stdai/standards/`，只同步到 Claude Code 与 Codex。规则保存执行约束，reference 指向本索引和相关合同，不复制整份产品文档。带 stdagent marker 的文件通过 `stdagent sync --strict` 生成。
