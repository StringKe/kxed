# kxed 文档索引

本页汇总全仓库所有技术文档的查阅入口、自动化门禁规则映射与跨文档细节归属表。初次使用建议按「[上手教程](guide/README.md) -> [运行模型](MODEL.md) -> [Procedure 指南](PROCEDURE.md)」阅读；日常编码与排障可直接按下表检索。

```mermaid
flowchart LR
    start["1. 快速跑通<br/>README · guide/01"] --> model["2. 能力选型<br/>MODEL.md"]
    model --> proc["3. 编写业务接口<br/>PROCEDURE.md · COOKBOOK.md"]
    proc --> ref["4. 查配置与插件<br/>CONFIGURATION.md · REFERENCE.md"]
    ref --> ops["5. 部署与扩容<br/>OPERATIONS.md · SCALING.md"]
```

## 快速上手与日常检索

| 我想做什么 | 推荐入口 |
| --- | --- |
| 了解 kxed 核心特性并 3 步跑通最小服务 | [仓库 README](../README.md) |
| 搞懂 Procedure、Task、Event、Resident 各自适用什么业务场景 | [运行模型](MODEL.md) |
| 编写 `#[query]`、`#[mutation]`、`#[subscription]` 业务契约与生成客户端 | [Procedure 指南](PROCEDURE.md) |
| 动手跟随 28 篇独立可运行工程学会全部常用功能 | [上手教程](guide/README.md) |
| 用 `ai create` 生成定制 `AGENTS.md`，用 `ai describe` 导出应用契约图谱给 AI 代理 | [运维命令的 AI 辅助开发](guide/09-commands.md#ai-辅助开发ai-describe-与-ai-create)、[Inspect 插件](../plugins/inspect/README.md) |
| 用 `TestApp` 编写无需外部端口的 HTTP、Procedure、WebSocket、Task 与快照集成测试 | [HTTP 路由的自动化测试](guide/02-http.md#自动化测试)、[快照测试](guide/25-snapshot-tests.md)、[testing 说明](../crates/kxed/src/testing/README.md) |
| 查找倒计时、跨时区整点开赛、Webhook 去重、单设备互斥与双人复核写法 | [场景配方](COOKBOOK.md) |
| 查阅全部官方插件与内置能力的配置键、Feature 与合同索引 | [参考概览](REFERENCE.md)、[配置参考](CONFIGURATION.md) |
| 运行单功能演示或完整后台示例工程 | [示例目录](../examples/README.md) |
| 速查框架专有概念、类型定义与失败分类 | [术语表](GLOSSARY.md) |
| 确认框架能力边界与进程级缺省行为 | [产品规格第 1.1 节](SPEC.md#11-能力边界)、[进程缺省行为](CONFIGURATION.md#进程缺省行为) |
| 查阅跨进程互斥写法（命令单实例、请求去重、自定义锁、唯一任务） | [运维命令](guide/09-commands.md#写一条命令)、[任务去重](guide/04-tasks.md#去重与并发限制)、[Cache 句柄](../plugins/cache/README.md#cache-句柄) |

## 核心功能合同

| 模块与主题 | 主参考文档 |
| --- | --- |
| 公开 API 语义、错误分类、状态码映射与生命周期总规格 | [产品规格](SPEC.md) |
| Procedure 声明宏、REST 投影、`/_rpc` 协议、8 步流水线与多端生成 | [Procedure 指南](PROCEDURE.md) |
| 原生 HTTP 路由登记、`AppErr` 构造、分组中间件、上下文方法与 `TestApp` | [HTTP 参考](HTTP.md) |
| 原生 `Ws` 连接、`Socket::relay` 直转、跨进程推送广播、Presence 与探活 | [WebSocket 参考](WEBSOCKET.md) |
| Task 声明、提交、重试、Cron 调度、死信管理与多节点协调 | [Task 合同](../capabilities/task/docs/TASK.md)、[Task 存储协议](../capabilities/task/docs/STORAGE.md)、[Redis 存储](../capabilities/task/docs/REDIS.md) |
| Event 本机、全节点与持久订阅投递规则 | [Event 合同](../capabilities/event/docs/EVENT.md) |
| 在线连接位置索引、`push` 单播与 `broadcast` 广播 | [Presence 合同](../capabilities/presence/docs/PRESENCE.md) |
| Resident 一致性哈希归属、接管门控、fence 与串行邮箱 | [Resident 合同](../capabilities/resident/docs/RESIDENT.md) |
| 可撤销 Token、Cookie Session、JWT 与账户校验职责 | [认证合同](../plugins/auth/docs/AUTH.md) |
| 九个标准审计列、操作者 `Actor` 传播、`kxed_audit_log` 历史与软删除清理 | [审计字段](AUDIT.md) |
| Livecell 服务端组件、SDUI 通用组件与 Fly 多租户 CRUD 管理后台 | [Livecell](../plugins/livecell/engine/docs/LIVECELL.md)、[SDUI](../plugins/livecell/sdui/docs/SDUI.md)、[Fly 应用层](../plugins/livecell/fly/docs/FLY.md) |
| 全文检索、分析查询与业务表 Outbox 增量同步 | [检索与分析](../plugins/search/README.md)、[Search 同步](../plugins/search/docs/SYNC.md) |
| 持久化状态机、Sans-I/O 复式账本与 Raft 复制状态机 | [持久化状态机](../plugins/state-machine/README.md)、[复式账本](../plugins/ledger/README.md)、[共识插件](../plugins/consensus/README.md)、[共识账本示例](../examples/consensus-ledger/README.md) |
| 系统队列、报文与生命周期硬上限清单 | [容量与期限上限](LIMITS.md) |
| 安全防线、可信代理、密钥轮换、Webhook 验签与漏洞响应 | [安全说明](../SECURITY.md) |

## 部署、扩容与性能验收

| 运维与质量主题 | 主参考文档 |
| --- | --- |
| 部署拓扑选型、日常巡检、升级回滚与值班手册 | [运维概览](OPERATIONS.md)、[部署指南](../deploy/README.md) |
| 环境专项部署指南（Compose / EC2 / Kubernetes / 监控告警） | [Compose](../deploy/compose/README.md)、[EC2](../deploy/ec2/README.md)、[Kubernetes](../deploy/k8s/README.md)、[可观测性](../deploy/observability/README.md) |
| 从单进程平滑扩到多进程的配置改造与上线验收清单 | [扩容指南](SCALING.md) |
| 节点崩溃、进程冻结、网络分区与存储中断的故障恢复判据 | [可靠性场景](RELIABILITY.md) |
| 压测规范、容量门禁与最新实测吞吐延迟基线 | [性能与容量验收](../benchmark/docs/BENCH.md)、[当前性能结果](PERFORMANCE.md)、[benchmark 说明](../benchmark/README.md) |
| 行为测试分层与版本变更记录 | [测试目录](../tests/README.md)、[变更记录](../CHANGELOG.md) |

## 内部架构、扩展与品牌

| 架构与扩展主题 | 文档入口 |
| --- | --- |
| 核心架构权衡与底层机制设计 | [设计与取舍](DESIGN.md) |
| Workspace 目录职责、依赖方向与测试归属 | [仓库布局](LAYOUT.md) |
| 类型、方法、配置键、错误码、指标与命令命名规范 | [命名规范](NAMING.md) |
| Fabric 成员发现、全网状连接与内部帧传输设计 | [Fabric 实现设计](../crates/fabric/docs/FABRIC.md)、[Fabric 传输](../crates/fabric/docs/FABRIC-TRANSPORT.md) |
| 编写自定义 Plugin、Fly 业务后台与自定义 SDUI 组件 | [Plugin 指南](../crates/core/docs/PLUGIN.md)、[Fly 教程](../plugins/livecell/fly/docs/FLY-GUIDE.md)、[Fly 设计规范](../plugins/livecell/fly/docs/FLY-DESIGN.md)、[SDUI 扩展指南](../plugins/livecell/sdui/docs/LIVECELL-COMPONENT.md) |
| 代码贡献规范与 `0.0.x-alpha` 发布流程 | [贡献指南](../CONTRIBUTING.md)、[发布流程](RELEASING.md) |
| 官方 Logo、横幅、Favicon 与桌面端图标规范 | [品牌物料](brand/README.md) |

按子系统深入阅读时的推荐顺序：

- **Fabric 集群层**：[运行模型](MODEL.md) -> [Fabric 传输](../crates/fabric/docs/FABRIC-TRANSPORT.md) -> [设计与取舍](DESIGN.md) -> [性能与容量验收](../benchmark/docs/BENCH.md)。
- **Task 持久队列**：[Task 说明](../capabilities/task/README.md) -> [Task 存储协议](../capabilities/task/docs/STORAGE.md) -> [Redis 存储](../capabilities/task/docs/REDIS.md) -> [贡献指南](../CONTRIBUTING.md)。
- **Livecell 界面栈**：[Livecell](../plugins/livecell/engine/docs/LIVECELL.md) -> [SDUI](../plugins/livecell/sdui/docs/SDUI.md) -> [Fly 应用层](../plugins/livecell/fly/docs/FLY.md) -> [Fly 设计规范](../plugins/livecell/fly/docs/FLY-DESIGN.md) -> [SDUI 扩展指南](../plugins/livecell/sdui/docs/LIVECELL-COMPONENT.md)。

## 维护与交接

kxed 由单人维护。接手维护或做较大改动前先按下表建立上下文；目录树、链接、feature、配置键、指标、错误码、补丁清单与已删除 API 名由 `docs-check` 机械核对，文件形状由 `code-shape` 核对，依赖方向由 `manifest-check` 核对（详见 [命名规范](NAMING.md)），设计取舍与语义准确性由人工复核。

| 需要的上下文 | 入口 |
| --- | --- |
| 仓库约束、门禁与提交规范 | 根 `CLAUDE.md` 与 `.claude/rules/`、[贡献指南](../CONTRIBUTING.md) |
| 每个目录与 crate 的职责、依赖方向和测试归属 | [仓库布局](LAYOUT.md) |
| 命名规则、机械检查的出处与例外表 | [命名规范](NAMING.md) |
| 机制与取舍 | [设计与取舍](DESIGN.md) |
| 用户可见的行为变化 | [变更记录](../CHANGELOG.md) |
| 上游依赖补丁与删除条件 | [`third_party/README.md`](../third_party/README.md) |

`docs-check` 失败时按下表定位规则源码（以 `tools/xtask/src/docs_check/registry.rs` 的 `RULES` 为准，单测位于同名 `_tests.rs` 或 `tests/` 目录，新增规则漏登记时门禁直接失败）：

| 规则 | 源文件（`tools/xtask/src/docs_check/` 下） |
| --- | --- |
| 目录树与 LAYOUT 一致 | `layout.rs` |
| 链接、锚点、仓库路径与 feature 名 | `links.rs`、`slug.rs`、`code_paths.rs`、`features.rs` |
| 跨文档的节号引用带标题锚点，纯文本节号对得上目标标题 | `section_refs.rs` |
| 补丁表、补丁退役、副本与 vendor 浏览器构建的许可证 | `patches.rs`、`patch_retirement.rs`、`licenses.rs` |
| 根 README 对 kxed.dev 只链固定入口 | `site_links.rs` |
| 已删除 API 名、Rust 代码里的旧名（内部改名与公开改名表里的标识符、`Type::method` 旧路径）、改名表的链式条目 | `removed_names.rs`、`code_identifiers.rs` |
| 运维命令名、教程命令表、破坏性命令清单与命令保留名副本 | `command_names.rs`、`command_reserved.rs` |
| Rust 代码块接入 doctest | `snippets.rs` |
| Markdown 的 Rust 代码块不带 rustdoc 隐藏行 | `hidden_lines.rs` |
| 标「摘自」的不编译块与源文件一致 | `excerpts.rs` |
| full-backend 的 curl 带认证 | `curl.rs` |
| 告警数、打包依赖顺序、前置工具、指标与错误码 | `alerts.rs`、`releasing.rs`、`tools.rs`、`metrics.rs`、`codes.rs`、`sources.rs` |
| 集群一致键、散文里的配置键、跨键表与代码 `defaults()` 的缺省值、进程内数据面表 | `cluster_keys.rs`、`config_keys.rs`、`config_defaults.rs`、`process_local.rs` |
| 文档与示例里原生协议层 handler 中的业务写法 | `escape_hatch.rs` |
| 轮次命令副本 | `round_commands.rs` |
| 引用的报错原文 | `diagnostics.rs` |
| repo fixture 清单 | `fixtures.rs` |
| 官方 plugin 索引 | `plugin_index.rs` |
| `non_exhaustive` 清单 | `non_exhaustive.rs`、`config_fields.rs` |
| SPEC 错误类型表与 DESIGN session 后端取值对照枚举、SPEC 的 prelude 表、SPEC 的根路径表与模块表、prelude、`kxed::plugins`、facade 与 kxed-core 的根（含内联主题模块）及 plugins、capabilities 各 crate 根导出的类型在术语表里有条目 | `enum_tables.rs`、`prelude.rs`、`spec_modules.rs`、`glossary_coverage.rs` |
| 段落重复、细节归属、段落上限、教程页结构 | `repetition.rs`、`ownership.rs`、`paragraph_length.rs`、`guide_pages.rs` |
| 命名规范：例外表、开关状态词、文档与脚本文件名、环境变量、配置键、错误码、指标名、命令末段动词 | `naming_exceptions.rs`、`doc_names.rs`、`env_names.rs`、`config_names.rs`、`code_names.rs`、`metric_names.rs`、`command_verbs.rs` |
| 表格每行的单元格数等于表头列数、`docs/` 下每篇文档都在本索引登记 | `table_columns.rs`、`doc_index.rs` |
| 已发布文档不引用外部框架名作对照、纯文本代码块不画 ASCII 连线图 | `published_docs.rs` |
| 本表、贡献指南的规则模块表、打印的规则清单与规则模块一一对应 | `rule_tables.rs` |

## 细节归属

同一细节只在一份主参考里写完整，其他文档写名字加一句用途并链接主参考。变更行为时同步更新合同、教程与示例；删除失效内容，不保留旧修订记录或重复段落。

| 细节类别 | 主参考 | 其他文档的写法 |
| --- | --- | --- |
| 框架配置键（`server`、`dispatch`、`config`、`presence`、`tasks`、`fabric`、`residents`、`audit`，可选 feature 的 `server.*`、`static_files`、`telemetry`，以及 README 没有键表的 `livecell`、`fly`）的缺省值、环境变量与键间约束，`config check` 的报告与退出码，进程缺省行为 | [配置参考](CONFIGURATION.md) | 写键名或命令，后接「见配置参考某节」 |
| 官方 plugin 的配置键（`session`、`cache`、`redis`、`security`、`auth`、`authorization`、`database`、`search`、`object_store`、`templates`、`openapi`、`inspect`、`i18n`、`http_client`、`notify`、`features`、`ip`） | 对应 [官方插件总表](../plugins/README.md) 的键表；`auth.stateful.*` 是 [认证配置](../plugins/auth/docs/AUTH.md#配置) | 配置参考里这些键的行是索引，可写缺省值与用途，完整取值、范围与校验以 README 为准；同一个键在多份键表里写出的缺省值由 `docs-check` 核对一致 |
| 公开 API 语义、错误、上限常量、跨进程名字与改名、失败分类与 HTTP 映射 | [产品规格](SPEC.md) | 写 API 名加一句用途，再链接 |
| 运维命令的入口分发、两档、全局选项、输出形状与退出码，启动档改写的键与命令进程里各能力的结局 | [产品规格第 2 节](SPEC.md#2-应用依赖和入口) 与 [第 2.1 节](SPEC.md#21-命令进程) | 写命令名加一句用途，再链接；写法教程见 [运维命令](guide/09-commands.md) |
| 失败分类的一句话定义与重试判定 | [术语表的失败分类](GLOSSARY.md#失败分类) | 同上 |
| Resident 归属、fence、`max_call` 与 `max_reply` 上限 | [Resident](../capabilities/resident/docs/RESIDENT.md) | 同上 |
| 认证与撤销 | [认证](../plugins/auth/docs/AUTH.md) | 同上 |
| Livecell runtime、SDUI、Fly 合同 | [Livecell runtime](../plugins/livecell/engine/docs/LIVECELL.md)、[SDUI 组件](../plugins/livecell/sdui/docs/SDUI.md)、[Fly 应用层](../plugins/livecell/fly/docs/FLY.md) | 同上 |
| 执行语义的选择 | [运行模型](MODEL.md) | 不重述合同 |
| 机制与取舍 | [设计与取舍](DESIGN.md) | 只写 why，不重述规则 |
| 术语的一句话定义 | [术语表](GLOSSARY.md) | 不展开 |
| 命名规则、正反例与例外 | [命名规范](NAMING.md) | 写名字，规则只链接 |
| 操作步骤与可运行代码 | [上手教程](guide/README.md)、[Fly 教程](../plugins/livecell/fly/docs/FLY-GUIDE.md)、[SDUI 扩展指南](../plugins/livecell/sdui/docs/LIVECELL-COMPONENT.md) | 合同只链接；每篇教程先给可运行代码，代码由门禁 `guide-check` 步重建、编译、运行验证命令并执行教程里的测试，标文件的句式见[贡献指南](../CONTRIBUTING.md#本地门禁) |
| 部署步骤 | [部署指南](../deploy/README.md) 与各环境 README | 预检只写命令，结论链接配置参考 |
| crate 与目录 README | 本目录用途、依赖、最短运行方法和入口；plugin README 另是本 plugin 配置键表的主参考 | 配置键表以外不写合同细节 |
| 门禁与仓库流程 | [贡献指南](../CONTRIBUTING.md) | 不进产品文档 |
| 变更 | [变更记录](../CHANGELOG.md) 每条一行 | 只写结论与链接 |
| 有界资源上限与生命周期期限 | [容量与期限上限](LIMITS.md) | 写上限名加一句用途，再链接；验收判据留在 BENCH |
| 故障与恢复场景的流程与判据 | [可靠性场景](RELIABILITY.md) | 写场景名并链接 |
| 性能验收规范与实测数字 | [性能与容量验收](../benchmark/docs/BENCH.md) 写方法与阈值，[当前性能结果](PERFORMANCE.md) 写各场景最近一次的实测数字 | 规范不混入运行结果；其他文档写场景名并链接当前性能结果，不抄数字 |

合同文档的 `rust` 代码块由 crate 的 `src/lib.rs` 引入 doctest 编译，不能单独编译的写 `rust,ignore` 并在紧邻上一行写明理由，由 `docs-check` 自动核对。

下表登记独占细节与识别文本：`docs-check` 的 `ownership` 规则要求识别文本只出现在对应主参考中，其他文档的散文与表格一律改用链接引用。

| 细节 | 识别文本 | 主参考 |
| --- | --- | --- |
| 跨进程名字的缺省值 | `缺省取类型名或函数名`、`不带 crate 前缀` | `SPEC.md#712-跨进程名字与改名` |
| 配置预检的开启取值与退出码 | `EX_CONFIG`、`否则退出 78`、`以 78 退出`、`退出码 78` | `CONFIGURATION.md#配置预检` |
| Task 输入与结果上限 | `63,000`、`64,504` | `../capabilities/task/docs/TASK.md#1-封闭类型和声明` |
| Resident 托管依赖 Task 执行面 | `residents.hosting.enabled requires tasks.execution.enabled` | `CONFIGURATION.md#推导默认值与键间约束` |
| Resident 单帧上限 | `65024` | `../capabilities/resident/docs/RESIDENT.md#2-声明` |
| 停机期限之和与部署退出窗口余量 | `共 22`、`仍留 8 秒`、`3 秒 Fabric` | `SPEC.md#13-生命周期` |
| section 归属判定 | `的闭包里读过它` | `CONFIGURATION.md#section-的归属` |
| WebSocket 连接上的身份复查与活动续期 | `按认证记录复查`、`只用 WebSocket 的客户端` | `../plugins/auth/docs/AUTH.md#撤销与活动` |
| WebSocket 上每次身份检查的存储读取成本 | `两次认证存储读取` | `../plugins/auth/docs/AUTH.md#撤销与活动` |
| 复查间隔内的检查方式 | `只查本地到期` | `../plugins/auth/docs/AUTH.md#撤销与活动` |
| 运维命令各退出码的含义 | `存储或远程节点不可用`、`已回滚或停机` | `SPEC.md#2-应用依赖和入口` |
| browser-regression 的 `MORPH_RATIO` 逐批读数 | `首轮与走查修复后重跑各一次是`、`的完整 gate 一次是` | `../benchmark/docs/BENCH.md#39-性能面` |
| 命令进程里被拒绝的调用与进程内后端的结局 | `命令进程没有任何连接`、`不在命令进程自己的状态上执行函数体`、`只作用于命令进程自己的副本` | `SPEC.md#21-命令进程` |

Claude Code 的入口为根 `CLAUDE.md`，专项规则维护在 `.claude/` 目录中并链接本索引与对应主参考。
