# kxed 文档

第一次用 kxed，先[启动一个服务](guide/01-start.md)，再[给便签添加读写接口](guide/02-procedures.md)。已有项目可以直接查下表。

| 目的 | 入口 |
| --- | --- |
| 跟着写一个可运行的项目 | [上手教程](guide/README.md) · [示例工程](../examples/README.md) |
| 解决一个具体问题 | [操作指南](how-to/README.md) · [按症状排错](guide/troubleshooting.md) |
| 查参数、默认值、返回值和错误 | [参考手册](reference/README.md) · [配置键](reference/CONFIGURATION.md#配置键) · [错误码](reference/ERRORS.md) · [术语](reference/GLOSSARY.md) |
| 理解运行方式和设计取舍 | [运行模型](concepts/README.md) · [框架设计](concepts/DESIGN.md) |
| 修改框架、验证或发布 | [维护手册](maintainers/README.md) · [贡献指南](../CONTRIBUTING.md) |

## 常用入口

| 主题 | 动手做 | 查规则 |
| --- | --- | --- |
| 接口 | [HTTP 路由](guide/18-http.md) · [实时连接](guide/24-websocket.md) | [Procedure](reference/PROCEDURE.md) · [HTTP](reference/HTTP.md) · [WebSocket](reference/WEBSOCKET.md) |
| 登录与数据 | [认证](guide/07-auth.md) · [数据库](guide/05-database.md) | [插件](../crates/plugins/docs/README.md) · [审计](reference/AUDIT.md) |
| 后台执行 | [任务](guide/10-tasks.md) · [事件](guide/12-events.md) · [房间](guide/14-residents.md) | [运行时](../crates/runtime/README.md) |
| 界面 | [管理后台](../crates/livecell/docs/FLY-GUIDE.md) · [Vite](guide/31-frontend-vite.md) | [Livecell](../crates/livecell/README.md) · [组件](../crates/livecell/docs/SDUI.md) |
| 上线 | [部署](how-to/OPERATIONS.md) · [扩容](how-to/SCALING.md) | [安全](../SECURITY.md) · [容量限制](reference/LIMITS.md) |

[项目首页](../README.md) · [变更记录](../CHANGELOG.md) · [报告漏洞](../SECURITY.md#报告漏洞)
