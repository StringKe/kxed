# 参考手册

先用[能力与 Cargo 特性](CAPABILITIES.md)选编译开关。已经知道类型名时，查[术语](GLOSSARY.md)或[主包导出表](SPEC.md#公开名字与-prelude)。

| 要查什么 | 文档 |
| --- | --- |
| 接口的参数、权限与返回格式 | [Procedure](PROCEDURE.md) · [HTTP](HTTP.md) · [WebSocket](WEBSOCKET.md) |
| 启动时读取的文件、环境变量和默认值 | [配置参考](CONFIGURATION.md) |
| 错误码、HTTP 状态与重试 | [按错误码排查](ERRORS.md) · [失败分类](SPEC.md#12-有界接纳和错误语义) |
| API 导出、执行顺序和停机 | [产品规格](SPEC.md) |
| 队列、报文和超时上限 | [容量与限制](LIMITS.md) |
| 操作者、软删除和历史记录 | [审计字段](AUDIT.md) |
| 类型名和缩写 | [术语表](GLOSSARY.md) |

## 按模块查

| 模块 | 入口 |
| --- | --- |
| 协议适配与调用方 | [独立监听](HTTP.md#独立-http-监听) · [JSON-RPC](../../crates/plugins/docs/RPC-JSONRPC.md) · [gRPC](../../crates/plugins/docs/RPC-GRPC.md) · [MCP](../../crates/plugins/docs/RPC-MCP.md) · [客户端](../../crates/plugins/docs/RPC.md) |
| 后台执行 | [Task 与 Cron](../../crates/runtime/docs/TASK.md) · [存储](../../crates/runtime/docs/STORAGE.md) · [Event](../../crates/runtime/docs/EVENT.md) |
| 状态和推送 | [Resident](../../crates/runtime/docs/RESIDENT.md) · [Presence](../../crates/runtime/docs/PRESENCE.md) |
| 身份与权限 | [认证](../../crates/plugins/docs/AUTH.md) · [授权](../../crates/plugins/docs/AUTHZ.md) · [Session](../../crates/plugins/docs/SESSION.md) |
| 第三方登录和统一身份 | [客户端](../../crates/plugins/docs/OAUTH.md) · [授权服务器](../../crates/plugins/docs/OAUTH-PROVIDER.md) · [总台与子站](../../crates/plugins/docs/AUTH-SYNC.md) |
| 消息投递 | [Outbox](../../crates/plugins/docs/OUTBOX.md) · [Webhook](../../crates/plugins/docs/WEBHOOK.md) · [通知](../../crates/plugins/docs/NOTIFY.md) |
| 数据和外部服务 | [SeaORM](../../crates/plugins/docs/SEAORM.md) · [缓存](../../crates/plugins/docs/CACHE.md) · [全部插件](../../crates/plugins/docs/README.md) |
| 服务端页面 | [Livecell](../../crates/livecell/docs/LIVECELL.md) · [SDUI](../../crates/livecell/docs/SDUI.md) · [Fly](../../crates/livecell/docs/FLY.md) |
| 客户端与资源 | [跨端宿主](../../clients/README.md) · [Web SSR](../../crates/plugins/docs/WEB-SSR.md) · [分发](../../crates/plugins/docs/DELIVERY.md) |
| 开发工具 | [宏](../../crates/macros/README.md) · [TestApp](../../crates/kxed/src/testing/README.md) · [命令](../guide/04-commands.md#内建命令) |

[文档首页](../README.md) · [操作指南](../how-to/README.md) · [运行模型](../concepts/README.md)
