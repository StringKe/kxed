# kxed 文档

kxed 使用同一份 Rust 业务代码、同一个 binary 和同一套 API 运行一个或多个进程。本文按使用目的组织文档，并规定各类文档的职责。

## 开始使用

| 目的 | 文档 |
| --- | --- |
| 了解功能并运行最小 HTTP 应用 | [仓库 README](../README.md) |
| 按主题编写 HTTP、WebSocket、Task、Cron、Resident 与登录，每篇是独立工程 | [上手教程](guide/README.md) |
| 理解请求、任务、事件和有状态实体的区别 | [运行模型](MODEL.md) |
| 配置进程、Task 数据源和框架容量 | [配置参考](CONFIGURATION.md) |
| 运行完整应用或单项示例 | [示例目录](../examples/README.md) |
| 查术语 | [术语表](GLOSSARY.md) |
| 查看用户可见的行为变化 | [变更记录](../CHANGELOG.md) |
| 升级时按破坏性变化逐项迁移 | [升级指南](UPGRADING.md) |
| 从一个进程扩到多个进程 | [扩容指南](SCALING.md) |
| 查各场景当前的吞吐、延迟与资源占用 | [当前性能结果](PERFORMANCE.md) |
| 查影响应用的已知问题与仓库验证缺口 | [已知问题](KNOWN-ISSUES.md) |
| 选型前确认哪些能力内置、可选或不做 | [产品规格第 1.1 节](SPEC.md#11-能力边界) |
| 阅读英文版 README、上手教程与运行模型 | [English](en/README.md) |
| 查进程级缺省行为（日志、监听、panic 策略、入口与停机） | [配置参考的进程缺省行为](CONFIGURATION.md#进程缺省行为) |
| 跨进程互斥：命令单实例用 Cache 的 `run_exclusive`，防重复提交用 `insert_if_absent` 按时间窗去重，锁跨越闭包表达不了的流程时用底层原语 `try_lock` 与 `CacheLock`，同一件事的 Task 只跑一份用互斥键 | [运维命令的写一条命令](guide/09-commands.md#写一条命令)、[后台任务的去重与并发限制](guide/04-tasks.md#去重与并发限制)、[Cache 句柄](../plugins/cache/README.md#cache-句柄) |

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
| 有界资源与生命周期期限：每个上限的数值、超限时的行为与实现来源 | [容量与期限上限](LIMITS.md) |
| 进程崩溃、冻结、网络分区与数据源中断等故障场景的流程与判据 | [可靠性场景](RELIABILITY.md) |
| 信任边界、密钥与依赖安全 | [安全说明](../SECURITY.md) |

## 开发与扩展

| 目的 | 文档 |
| --- | --- |
| 理解内部结构与设计取舍 | [实现设计](DESIGN.md) |
| 设计 Panel、Dashboard、Manager 和 Admin 页面 | [Fly 设计规范](FLY-DESIGN.md) |
| 定位职责、依赖方向和测试归属 | [仓库布局](LAYOUT.md) |
| 给类型、方法、配置键、错误码、指标、命令和文件起名 | [命名规范](NAMING.md) |
| 理解 Fabric 的内部传输 | [Fabric transport](FABRIC-TRANSPORT.md) |
| 评估 Fabric 重构候选与验证条件 | [Fabric 重构评估](FABRIC-REVIEW.md) |
| 对照外部框架的性能架构 | [性能架构对照调研](PERF-ARCHITECTURE-SURVEY.md) |
| 编写第三方 Plugin | [Plugin 指南](PLUGIN.md) |
| 从零实现 Fly CRUD 应用 | [Fly 教程](FLY-GUIDE.md) |
| 扩展字段、列、详情、Widget 和浏览器插件 | [SDUI 扩展指南](LIVECELL-COMPONENT.md) |
| 修改仓库并运行验证 | [贡献指南](../CONTRIBUTING.md) |
| 发布版本与 crate | [发布流程](RELEASING.md) |
| 查找设计参考来源 | [外部参考](REFERENCES.md) |

## 部署与验证

部署入口是 [部署指南](../deploy/README.md)。各环境分别维护 [Compose](../deploy/compose/README.md)、[EC2](../deploy/ec2/README.md)、[Kubernetes](../deploy/k8s/README.md) 和 [可观测性](../deploy/observability/README.md) 操作说明。

[测试目录](../tests/README.md) 说明行为验证的归属。[benchmark README](../benchmark/README.md) 说明性能程序的运行方法。[当前性能结果](PERFORMANCE.md) 汇总各场景最近一次实测的数字，每个数字注明来源记录与 revision。[验收记录](verification/README.md) 保存与具体 revision、机器和命令绑定的结果，不能用来推断其他 revision 已通过。

## 维护与交接

kxed 由单人维护。接手维护或做较大改动前，按下表取得上下文。机器核对只覆盖可比对的事实：目录树、链接、feature、配置键、指标、错误码、补丁清单、发布顺序与已删除 API 名由 `docs-check` 核对，文件形状由 `code-shape` 核对，依赖方向由 `manifest-check` 核对，能机械判定的命名规则分布在这三步里（出处见 [命名规范](NAMING.md)）；设计取舍、已知问题与 rustdoc 的语义靠人工复核。

| 需要的上下文 | 入口 |
| --- | --- |
| 仓库约束、门禁与提交规范 | 根 `CLAUDE.md` 与 `AGENTS.md`（由 `.stdai/standards/` 生成）、[贡献指南](../CONTRIBUTING.md) |
| 每个目录与 crate 的职责、依赖方向和测试归属 | [仓库布局](LAYOUT.md) |
| 命名规则、机械检查的出处与例外表 | [命名规范](NAMING.md) |
| 机制与取舍 | [实现设计](DESIGN.md) |
| 尚未发布的破坏性变化与迁移方式 | [变更记录](../CHANGELOG.md) 的 Unreleased 与 [升级指南](UPGRADING.md) |
| 影响应用的已知问题与仓库验证缺口 | [已知问题](KNOWN-ISSUES.md) |
| 故障场景按能力、故障与后端的运行证据 | [故障矩阵](FAULT-MATRIX.md) |
| 某个 revision 实际跑过哪些验证 | [验收记录](verification/README.md) |
| 上游依赖补丁与删除条件 | [`third_party/README.md`](../third_party/README.md) |

`docs-check` 失败时按下表找对应规则的实现，规则清单以 `tools/xtask/src/docs_check/registry.rs` 的 `RULES` 为准，通过时逐条打印并注明规则模块，用例在同名 `_tests.rs`，没有时在 `tests/` 目录。表里的源文件与该目录下的规则模块一一对应，新增规则漏登记时 `docs-check` 失败：

| 规则 | 源文件（`tools/xtask/src/docs_check/` 下） |
| --- | --- |
| 目录树与 LAYOUT 一致 | `layout.rs` |
| 链接、锚点、仓库路径与 feature 名 | `links.rs`、`slug.rs`、`code_paths.rs`、`features.rs` |
| 跨文档的节号引用带标题锚点，纯文本节号对得上目标标题 | `section_refs.rs` |
| 补丁表、补丁退役与编译期标记使用方、副本与 vendor 浏览器构建的许可证 | `patches.rs`、`patch_retirement.rs`、`patch_markers.rs`、`licenses.rs` |
| 已删除 API 名、Rust 代码里的旧名（内部改名与公开改名表里的标识符、`Type::method` 旧路径）、改名表的链式条目、升级指南到现行小节的链接与重复的迁移行 | `removed_names.rs`、`code_identifiers.rs`、`upgrading_links.rs`、`upgrading_duplicates.rs` |
| 运维命令名、教程命令表、破坏性命令清单与命令保留名副本 | `command_names.rs`、`command_reserved.rs` |
| Rust 代码块接入 doctest | `snippets.rs` |
| 标「摘自」的不编译块与源文件一致 | `excerpts.rs` |
| 英文版与原文对应 | `translations.rs` |
| full-backend 的 curl 带认证 | `curl.rs` |
| 告警数、CHANGELOG 破坏性变化与迁移措辞条目到 UPGRADING 的链接、CHANGELOG 条目长度、引入提交、发布顺序、前置工具、指标与错误码 | `alerts.rs`、`changelog.rs`、`upgrading.rs`、`upgrading_history.rs`、`upgrading_trace.rs`、`releasing.rs`、`tools.rs`、`metrics.rs`、`codes.rs`、`sources.rs` |
| 提交哈希可达 | `commits.rs` |
| 集群一致键、散文里的配置键、跨键表与代码 `defaults()` 的缺省值、进程内数据面表 | `cluster_keys.rs`、`config_keys.rs`、`config_defaults.rs`、`process_local.rs` |
| 轮次命令副本 | `round_commands.rs` |
| 引用的报错原文 | `diagnostics.rs` |
| repo fixture 清单 | `fixtures.rs` |
| 官方 plugin 索引 | `plugin_index.rs` |
| `non_exhaustive` 清单 | `non_exhaustive.rs`、`config_fields.rs` |
| SPEC 错误类型表与 DESIGN session 后端取值对照枚举、SPEC 的 prelude 表、SPEC 的根路径表与模块表、CHANGELOG 新增名字的出处、prelude、`kxed::plugins`、facade 与 kxed-core 的根（含内联主题模块）及 plugins、capabilities 各 crate 根导出的类型在术语表里有条目 | `enum_tables.rs`、`prelude.rs`、`spec_modules.rs`、`changelog_names.rs`、`glossary_coverage.rs` |
| 段落重复、细节归属、段落上限、教程页结构 | `repetition.rs`、`ownership.rs`、`paragraph_length.rs`、`guide_pages.rs` |
| 故障矩阵的证据格、验收记录里没有结论的行到已知问题的链接、验收记录索引与矩阵链到的记录、记录的代码身份与提交标题里的哈希可达、首跑失败的写法、已知问题的行锚点 | `fault_matrix.rs`、`verification_unknowns.rs`、`verification_index.rs`、`verification_counts.rs`、`verification_claims.rs`、`known_issues.rs` |
| 命名规范：例外表、开关状态词、文档与脚本文件名、环境变量、配置键、错误码、指标名、命令末段动词 | `naming_exceptions.rs`、`doc_names.rs`、`env_names.rs`、`config_names.rs`、`code_names.rs`、`metric_names.rs`、`command_verbs.rs` |
| 表格每行的单元格数等于表头列数、`docs/` 下每篇文档都在本索引登记 | `table_columns.rs`、`doc_index.rs` |
| 本表、贡献指南的规则模块表、打印的规则清单与规则模块一一对应 | `rule_tables.rs` |

按子系统的阅读顺序：

- Fabric：[运行模型](MODEL.md) -> [Fabric transport](FABRIC-TRANSPORT.md) -> [实现设计](DESIGN.md) 的 Fabric 章节 -> [性能与容量验收](BENCH.md) 的多进程门禁 -> [Fabric 重构评估](FABRIC-REVIEW.md)。
- Task 存储：[Task README](../capabilities/task/README.md) -> [Task 存储协议](../capabilities/task/STORAGE.md) -> [Redis 存储](../capabilities/task/REDIS.md) -> [贡献指南](../CONTRIBUTING.md) 的本地测试服务与真实库轮次。
- Livecell：[Livecell runtime](LIVECELL.md) -> [SDUI 组件](SDUI.md) -> [Fly 应用层](FLY.md) -> [Fly 设计规范](FLY-DESIGN.md) -> [SDUI 扩展指南](LIVECELL-COMPONENT.md)。

## 细节归属

同一细节只在一份主参考里写完整，其他文档写名字加一句用途，再链接主参考。变更行为时同步合同、相关教程和示例；移动章节时同步 Markdown 链接、锚点与 AI reference。删除失效内容，不追加修改过程、工作日志或重复副本。

| 细节类别 | 主参考 | 其他文档的写法 |
| --- | --- | --- |
| 框架配置键（`server`、`dispatch`、`config`、`presence`、`tasks`、`fabric`、`residents`、`audit`，可选 feature 的 `server.*`、`static_files`、`telemetry`，以及 README 没有键表的 `livecell`、`fly`）的缺省值、环境变量与键间约束，`config check` 的报告与退出码，进程缺省行为 | [配置参考](CONFIGURATION.md) | 写键名或命令，后接「见配置参考某节」 |
| 官方 plugin 的配置键（`session`、`cache`、`redis`、`security`、`auth`、`authorization`、`database`、`search`、`object_store`、`templates`、`openapi`、`inspect`、`i18n`、`http_client`、`notify`、`features`） | 对应 [plugin README](../plugins/README.md) 的键表；`auth.stateful.*` 是 [认证配置](AUTH.md#配置) | 配置参考里这些键的行是索引，可写缺省值与用途，完整取值、范围与校验以 README 为准；同一个键在多份键表里写出的缺省值由 `docs-check` 核对一致 |
| 公开 API 语义、错误、上限常量、跨进程名字与改名、失败分类与 HTTP 映射 | [产品规格](SPEC.md) | 写 API 名加一句用途，再链接 |
| 运维命令的入口分发、两档、全局选项、输出形状与退出码，启动档改写的键与命令进程里各能力的结局 | [产品规格第 2 节](SPEC.md#2-应用依赖和入口) 与 [第 2.1 节](SPEC.md#21-命令进程) | 写命令名加一句用途，再链接；写法教程见 [运维命令](guide/09-commands.md) |
| 失败分类的一句话定义与重试判定 | [术语表的失败分类](GLOSSARY.md#失败分类) | 同上 |
| Resident 归属、fence、`max_call` 与 `max_reply` 上限 | [Resident](RESIDENT.md) | 同上 |
| 认证与撤销 | [认证](AUTH.md) | 同上 |
| Livecell runtime、SDUI、Fly 合同 | [Livecell runtime](LIVECELL.md)、[SDUI 组件](SDUI.md)、[Fly 应用层](FLY.md) | 同上 |
| 执行语义的选择 | [运行模型](MODEL.md) | 不重述合同 |
| 机制与取舍 | [实现设计](DESIGN.md) | 只写 why，不重述规则 |
| 术语的一句话定义 | [术语表](GLOSSARY.md) | 不展开 |
| 命名规则、正反例与例外 | [命名规范](NAMING.md) | 写名字，规则只链接 |
| 操作步骤与可运行代码 | [上手教程](guide/README.md)、[Fly 教程](FLY-GUIDE.md)、[SDUI 扩展指南](LIVECELL-COMPONENT.md) | 合同只链接；每篇教程先给可运行代码，代码由门禁 `guide-check` 步重建、编译、运行验证命令并执行教程里的测试，标文件的句式见[贡献指南](../CONTRIBUTING.md#本地门禁) |
| 部署步骤 | [部署指南](../deploy/README.md) 与各环境 README | 预检只写命令，结论链接配置参考 |
| crate 与目录 README | 本目录用途、依赖、最短运行方法和入口；plugin README 另是本 plugin 配置键表的主参考 | 配置键表以外不写合同细节 |
| 门禁与仓库流程 | [贡献指南](../CONTRIBUTING.md) | 不进产品文档 |
| 英文版 | `en/` 下的 README、`guide/` 与 MODEL | 只翻译散文，标题层级与编号、代码块与中文版一致，由 `docs-check` 核对 |
| 升级与变更 | [升级指南](UPGRADING.md) 写迁移步骤，[变更记录](../CHANGELOG.md) 每条一行 | CHANGELOG 的破坏性变化条目必须链接 UPGRADING 的小节 |
| 有界资源上限与生命周期期限 | [容量与期限上限](LIMITS.md) | 写上限名加一句用途，再链接；验收判据留在 BENCH |
| 故障与恢复场景的流程与判据 | [可靠性场景](RELIABILITY.md) | [故障矩阵](FAULT-MATRIX.md) 只写各场景的运行状态并链接 |
| 已知问题 | [已知问题](KNOWN-ISSUES.md)，每行写影响和解除条件 | 修复或补齐证据后删除对应行 |
| 验收规范与验收记录 | [性能与容量验收](BENCH.md) 写方法与阈值，[当前性能结果](PERFORMANCE.md) 写各场景最近一次的实测数字，[验收记录](verification/README.md) 写某次运行 | 规范不混入运行结果；其他文档写场景名并链接当前性能结果，不抄数字；记录保留 revision 与适用范围 |

合同文档的 `rust` 代码块由 crate 的 `src/lib.rs` 引入 doctest 编译，不能单独编译的写 `rust,ignore` 并在 fence 上一行写理由，由 `docs-check` 核对。

下表登记容易被抄走的细节句与常量。`docs-check` 的 `ownership` 规则要求识别文本出现在主参考里，并且在主参考之外的散文与表格中不出现（代码块不算），其他位置改成链接。

| 细节 | 识别文本 | 主参考 |
| --- | --- | --- |
| 跨进程名字的缺省值 | `缺省取类型名或函数名`、`不带 crate 前缀` | `SPEC.md#712-跨进程名字与改名` |
| 配置预检的开启取值与退出码 | `EX_CONFIG`、`否则退出 78`、`以 78 退出`、`退出码 78` | `CONFIGURATION.md#配置预检` |
| Task 输入与结果上限 | `63,000`、`64,504` | `SPEC.md#71-封闭类型和声明` |
| Resident 托管依赖 Task 执行面 | `residents.hosting.enabled requires tasks.execution.enabled` | `CONFIGURATION.md#推导默认值与键间约束` |
| Resident 单帧上限 | `65024` | `RESIDENT.md#2-声明` |
| 停机期限之和与部署退出窗口余量 | `共 17`、`仍留 3 秒`、`3 秒 Fabric` | `SPEC.md#13-生命周期` |
| section 归属判定 | `的闭包里读过它` | `CONFIGURATION.md#section-的归属` |
| WebSocket 连接上的身份复查与活动续期 | `按认证记录复查`、`只用 WebSocket 的客户端` | `AUTH.md#撤销与活动` |
| WebSocket 上每次身份检查的存储读取成本 | `两次认证存储读取` | `AUTH.md#撤销与活动` |
| 复查间隔内的检查方式 | `只查本地到期` | `AUTH.md#撤销与活动` |
| 运维命令各退出码的含义 | `存储或远程节点不可用`、`已回滚或停机` | `SPEC.md#2-应用依赖和入口` |
| browser-regression 的 `MORPH_RATIO` 逐批读数 | `首轮与走查修复后重跑各一次是`、`的完整 gate 一次是` | `BENCH.md#39-性能面` |
| 命令进程里被拒绝的调用与进程内后端的结局 | `命令进程没有任何连接`、`不在命令进程自己的状态上执行函数体`、`只作用于命令进程自己的副本` | `SPEC.md#21-命令进程` |

AI 规则源位于 `.stdai/standards/`，只同步到 Claude Code 与 Codex。规则保存执行约束，reference 指向本索引和相关合同，不复制整份产品文档。带 stdagent marker 的文件通过 `stdagent sync --strict` 生成。
