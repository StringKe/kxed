# kxed 文档

第一次用 kxed，先[启动一个服务](guide/01-start.md)，再[写一个可用 REST 和 RPC 调用的接口](guide/02-procedures.md)。已有项目可以查[能力与 Cargo 特性](reference/CAPABILITIES.md)，按功能找到编译开关和注册方式。旧项目换到当前源码时看[特性迁移与升级检查](how-to/UPGRADING.md)。

## 从业务问题开始

| 要做的事 | 动手做 | 查规则 |
| --- | --- | --- |
| 让应用提供 HTTP、长连接和内部接口 | [接口测试](guide/18-http.md) · [聊天室](guide/24-websocket.md) · [独立 JSON-RPC](guide/32-jsonrpc-listener.md) | [Procedure](reference/PROCEDURE.md) · [HTTP](reference/HTTP.md) · [WebSocket](reference/WEBSOCKET.md) · [TCP 与 UDP](reference/TCP-UDP.md) |
| 给用户登录，限制能读到的数据 | [账号](guide/08-accounts.md) · [签发令牌](../examples/oauth-provider/README.md) | [认证与授权](../crates/plugins/docs/AUTH-SETUP.md) · [跨站同步](../crates/plugins/docs/AUTH-SYNC.md) · [审计](reference/AUDIT.md) |
| 写入、检索、导入和统计数据 | [数据库](guide/05-database.md) · [全文检索](guide/09-search.md) · [预聚合](guide/30-rollups.md) | [事务](../crates/plugins/docs/SEAORM.md) · [批量写入](../crates/plugins/docs/BATCH-INGEST.md) · [分析](../crates/plugins/docs/ANALYTICS.md) |
| 安排后台工作，给在线或离线用户发消息 | [排队](guide/10-tasks.md) · [定时执行](guide/11-cron.md) · [通知](guide/13-notifications.md) | [运行时](../crates/runtime/README.md) · [领域事件](../crates/plugins/docs/DOMAIN-EVENTS.md) · [可靠推送](../crates/plugins/docs/RELIABLE-PUSH.md) |
| 在多个节点上维护房间状态 | [房间](guide/14-residents.md) · [双实例](guide/16-cluster.md) | [状态归属](concepts/README.md) · [故障恢复](../crates/runtime/docs/RESIDENT.md) |
| 构建管理后台 | [Fly 教程](../crates/livecell/docs/FLY-GUIDE.md) · [多租户示例](../examples/fly-tenant/README.md) | [Livecell](../crates/livecell/README.md) · [表单与表格](../crates/livecell/docs/SDUI.md) · [Fly](../crates/livecell/docs/FLY.md) |
| 交付网页、桌面应用或小游戏 | [前端开发](guide/31-frontend-vite.md) · [小游戏联调](../examples/minigame-sandbox/README.md) | [客户端与宿主](../clients/README.md) · [npm 包](how-to/NPM-PACKAGES.md) · [版本分发](../crates/plugins/docs/DELIVERY.md) |
| 上线、扩容和定位故障 | [运行检查](how-to/OPERATIONS.md) · [扩容](how-to/SCALING.md) · [排错](guide/troubleshooting.md) | [部署](../deploy/README.md) · [安全](../SECURITY.md) · [容量](reference/LIMITS.md) · [错误码](reference/ERRORS.md) |

## 按阅读目的查找

- [教程](guide/README.md)给出完整工程和预期输出。[示例](../examples/README.md)可以直接从仓库运行。
- [操作指南](how-to/README.md)说明如何在现有项目上做变更、验证和恢复。
- [参考手册](reference/README.md)按[配置键](reference/CONFIGURATION.md#配置键)、[公开接口](reference/SPEC.md)、[插件](../crates/plugins/docs/README.md)和[术语](reference/GLOSSARY.md)查找。
- [运行模型](concepts/README.md)说明任务、事件、推送和有状态对象的区别。[框架设计](concepts/DESIGN.md)说明实现与取舍。
- [客户端与页面设计](design/README.md)解释跨端执行、调试记录的归属，并列出后台与移动端布局画板。
- [维护手册](maintainers/README.md)覆盖仓库结构、验证与发布。改动前读[贡献指南](../CONTRIBUTING.md)。

## 各张入口表查什么

仓库里有几张入口表，各自回答不同的问题。

| 你手上有什么 | 查哪张表 |
| --- | --- |
| 一件要做的业务，还没选定功能 | 本页的[从业务问题开始](#从业务问题开始) |
| 一个常见意图，例如限流、排队、发邮件，想知道 kxed 有没有现成的 | [意图对照](reference/INTENT-INDEX.md)列最常用的几十项，每次写代码前扫一眼。没查到再看完整的[能力全景](reference/CAPABILITY-MAP.md) |
| 已经选定功能，要知道开哪个 Cargo 特性 | [能力与 Cargo 特性](reference/CAPABILITIES.md) |
| 一个官方插件的名字 | [插件清单](../crates/plugins/docs/README.md) |
| 一个包名，或想知道该依赖哪个包 | [按用途找 crate](../crates/README.md) |
| 接口返回的错误码 | [按错误码排查](reference/ERRORS.md) |
| 一个现象，例如启动失败、页面不更新，没有错误码 | [常见问题](guide/troubleshooting.md) |

插件、任务和页面的手册放在各自的包里，其余手册放在 `docs/`。要新增或移动文档，先看[选择位置](maintainers/WRITING.md#选择位置)。

[项目首页](../README.md) · [变更记录](../CHANGELOG.md) · [报告漏洞](../SECURITY.md#报告漏洞)
